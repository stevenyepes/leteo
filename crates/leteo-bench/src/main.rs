//! `leteo-bench [--cold] <path>` times the std walker against `du -sxb` and
//! `du -sxB1` on one target, checks its totals against du's, and prints the
//! OQ1 criteria. Each walker run is its own child process
//! (`--contestant std <path>`), so its `VmHWM` is its own.
//!
//! Every contestant runs under coreutils `timeout`, so a run that passes the
//! 10-minute cap is killed and recorded as capped rather than stalling the
//! bench. The wrapper adds one exec to every contestant alike, and wall time
//! is taken in the parent around the whole process, so process start-up
//! counts for du as much as for the walker.

use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use leteo_bench::{peak_rss_kb, walk_std};

type Res<T> = Result<T, Box<dyn Error>>;

const WARM_ROUNDS: usize = 5;
const COLD_ROUNDS: usize = 3;
const SANDWICH_ATTEMPTS: usize = 3;
/// 300 MB is 300 × 10⁶ B; `VmHWM` is in kB (KiB), so the ceiling is 292 969 kB.
const RSS_CEILING_KB: u64 = 292_969;
const SPEED_RATIO: f64 = 1.5;
const DROP_CACHES: &str = "sync; echo 3 | sudo tee /proc/sys/vm/drop_caches";
const GNU_TIME: &str = "/usr/bin/time";
/// The per-run cap from the hypothesis (§7): one contestant run, not a round.
const CAP: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, PartialEq)]
enum Contestant {
    Std,
    DuApparent,
    DuDisk,
}

const ALL: [Contestant; 3] = [Contestant::Std, Contestant::DuApparent, Contestant::DuDisk];

impl Contestant {
    fn name(self) -> &'static str {
        match self {
            Contestant::Std => "std",
            Contestant::DuApparent => "du -sxb",
            Contestant::DuDisk => "du -sxB1",
        }
    }
}

/// One run of one contestant. du fills only the byte field its flag selects.
/// A capped run has no values, and its `wall_ms` is the cap, a lower bound.
#[derive(Default)]
struct Sample {
    wall_ms: f64,
    capped: bool,
    rss_kb: Option<u64>,
    apparent: Option<u64>,
    disk: Option<u64>,
    entries: Option<u64>,
    errors: Option<u64>,
}

fn main() -> Res<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [flag, name, path] if flag == "--contestant" && name == "std" => child(path),
        [flag, path] if flag == "--cold" => parent(path, true),
        [path] => parent(path, false),
        _ => Err("usage: leteo-bench [--cold] <path>".into()),
    }
}

/// Child mode: one walk, then one machine-readable line.
fn child(path: &str) -> Res<()> {
    let start = Instant::now();
    let t = walk_std(Path::new(path))?;
    let walk_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "RESULT apparent={} disk={} entries={} errors={} walk_ms={walk_ms:.1} vmhwm_kb={}",
        t.apparent,
        t.disk,
        t.entries,
        t.errors,
        peak_rss_kb()?
    );
    Ok(())
}

fn field(line: &str, key: &str) -> Option<u64> {
    line.split_whitespace()
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
        .and_then(|v| v.parse().ok())
}

/// Runs `program args…` under `timeout`, killing the whole process group at
/// [`CAP`]. Returns the output and the wall time, or `None` if it was capped.
fn capped_output(program: &OsStr, args: &[&OsStr]) -> Res<(Option<Output>, f64)> {
    let start = Instant::now();
    let out = Command::new("timeout")
        .args(["-s", "KILL", &CAP.as_secs().to_string()])
        .arg(program)
        .args(args)
        .output()?;
    let elapsed = start.elapsed();
    // Exit codes cannot tell `timeout`'s kill from a child killed by the OOM
    // killer (both 137), so the clock decides.
    Ok((
        (elapsed < CAP).then_some(out),
        elapsed.as_secs_f64() * 1000.0,
    ))
}

fn capped() -> Sample {
    Sample {
        wall_ms: CAP.as_secs_f64() * 1000.0,
        capped: true,
        ..Sample::default()
    }
}

fn run(c: Contestant, path: &str) -> Res<Sample> {
    if c == Contestant::Std {
        let exe = env::current_exe()?;
        let args = ["--contestant", "std", path].map(OsStr::new);
        let (Some(out), wall_ms) = capped_output(exe.as_os_str(), &args)? else {
            return Ok(capped());
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line = stdout
            .lines()
            .find(|l| l.starts_with("RESULT"))
            .ok_or_else(|| format!("std child failed: {}", String::from_utf8_lossy(&out.stderr)))?;
        return Ok(Sample {
            wall_ms,
            capped: false,
            rss_kb: field(line, "vmhwm_kb"),
            apparent: field(line, "apparent"),
            disk: field(line, "disk"),
            entries: field(line, "entries"),
            errors: field(line, "errors"),
        });
    }
    let flag = if c == Contestant::DuApparent {
        "-sxb"
    } else {
        "-sxB1"
    };
    let timed = Path::new(GNU_TIME).exists();
    let du_args = ["du", flag, path].map(OsStr::new);
    let (out, wall_ms) = if timed {
        let mut args = vec![OsStr::new("-v")];
        args.extend(du_args);
        capped_output(OsStr::new(GNU_TIME), &args)?
    } else {
        capped_output(du_args[0], &du_args[1..])?
    };
    let Some(out) = out else {
        return Ok(capped());
    };
    // du exits non-zero on permission errors under `/`; its stdout total still stands.
    let stdout = String::from_utf8_lossy(&out.stdout);
    let bytes = stdout
        .split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("du printed no total")?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let errors = stderr.lines().filter(|l| l.starts_with("du:")).count() as u64;
    let rss_kb = stderr
        .lines()
        .find_map(|l| l.trim().strip_prefix("Maximum resident set size (kbytes):"))
        .and_then(|v| v.trim().parse().ok());
    let mut s = Sample {
        wall_ms,
        rss_kb,
        errors: Some(errors),
        ..Sample::default()
    };
    if c == Contestant::DuApparent {
        s.apparent = Some(bytes);
    } else {
        s.disk = Some(bytes);
    }
    Ok(s)
}

fn opt(v: Option<u64>) -> String {
    v.map_or_else(|| "-".to_string(), |v| v.to_string())
}

fn wall(s: &Sample) -> String {
    if s.capped {
        format!(">{:.0}", s.wall_ms)
    } else {
        format!("{:.1}", s.wall_ms)
    }
}

/// Rule 2 on medians that may be capped. A capped median is a lower bound,
/// so a ratio with a capped numerator can only prove FAIL, and one with a
/// capped denominator can only prove PASS.
fn speed_verdict(ratio: f64, std_capped: bool, du_capped: bool) -> &'static str {
    match (ratio <= SPEED_RATIO, std_capped, du_capped) {
        (_, true, true) => "not determinable — both medians hit the cap",
        (true, false, _) => "PASS",
        (false, _, false) => "FAIL",
        _ => "not determinable — a capped median bounds the ratio the wrong way",
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn parent(path: &str, cold: bool) -> Res<()> {
    let label = if env::var("HOME").ok().as_deref() == Some(path) {
        "$HOME"
    } else {
        path
    };
    let fs_type = Command::new("stat")
        .args(["-f", "-c", "%T", path])
        .output()?;
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")?;
    println!(
        "target={label} fs={} threads={} kernel={} cache={}",
        String::from_utf8_lossy(&fs_type.stdout).trim(),
        std::thread::available_parallelism().map_or(1, |n| n.get()),
        kernel.trim(),
        if cold { "cold" } else { "warm" }
    );
    if !Path::new(GNU_TIME).exists() {
        println!("du rss: n/a (install the 'time' package)");
    }

    let rounds = if cold { COLD_ROUNDS } else { WARM_ROUNDS };
    if !cold {
        for c in ALL {
            run(c, path)?;
        }
        println!("warm-up: 1 discarded pass of every contestant");
    }
    let mut samples: Vec<(Contestant, Sample)> = Vec::new();
    println!(
        "{:<6}{:<10}{:>10}{:>10}{:>16}{:>16}{:>10}{:>8}",
        "round", "who", "wall_ms", "rss_kb", "apparent", "disk", "entries", "errors"
    );
    for round in 0..rounds {
        for i in 0..ALL.len() {
            let c = ALL[(i + round) % ALL.len()];
            if cold {
                print!("drop caches, then press Enter:  {DROP_CACHES}\n> ");
                io::stdout().flush()?;
                io::stdin().lock().read_line(&mut String::new())?;
            }
            let s = run(c, path)?;
            println!(
                "{:<6}{:<10}{:>10}{:>10}{:>16}{:>16}{:>10}{:>8}",
                round + 1,
                c.name(),
                wall(&s),
                opt(s.rss_kb),
                opt(s.apparent),
                opt(s.disk),
                opt(s.entries),
                opt(s.errors)
            );
            samples.push((c, s));
        }
    }

    let cap_ms = CAP.as_secs_f64() * 1000.0;
    let mut med = [0.0; 3];
    for (k, c) in ALL.into_iter().enumerate() {
        let capped = samples.iter().filter(|(w, s)| *w == c && s.capped).count();
        let walls: Vec<f64> = samples
            .iter()
            .filter(|(w, _)| *w == c)
            .map(|(_, s)| s.wall_ms)
            .collect();
        let lo = walls.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = walls.iter().copied().fold(0.0, f64::max);
        med[k] = median(walls);
        let peak = samples
            .iter()
            .filter(|(w, _)| *w == c)
            .filter_map(|(_, s)| s.rss_kb)
            .max();
        println!(
            "summary {:<9} median={:.1}ms min={lo:.1} max={hi:.1} peak_rss_kb={} capped={capped}",
            c.name(),
            med[k],
            opt(peak)
        );
    }

    // S1 — the live-tree sandwich: du → std → du back to back, accepted only
    // when both du runs agree, and never with a tolerance. Each measure gets
    // its own sandwich, so "the same round" (hypothesis §3.2) is read per
    // measure. One sandwich spanning both measures is a window of four du runs
    // (~17 s on `$HOME`) that a live home directory never held still for; per
    // measure, it settled within two attempts. After SANDWICH_ATTEMPTS drifting
    // windows the row is "not determinable", never a pass.
    for du in [Contestant::DuApparent, Contestant::DuDisk] {
        let pick = |s: &Sample| {
            if du == Contestant::DuApparent {
                s.apparent
            } else {
                s.disk
            }
        };
        let mut verdict = String::new();
        for attempt in 1..=SANDWICH_ATTEMPTS {
            let before = pick(&run(du, path)?);
            let walker = pick(&run(Contestant::Std, path)?);
            let after = pick(&run(du, path)?);
            let (Some(before), Some(walker), Some(after)) = (before, walker, after) else {
                verdict = format!("not determinable — a run hit the {} s cap", CAP.as_secs());
                break;
            };
            if before == after {
                verdict = format!(
                    "{} (attempt {attempt}: std {walker} vs du {before})",
                    if walker == before { "PASS" } else { "FAIL" },
                );
                break;
            }
            verdict = format!(
                "not determinable — tree not quiescent (du drifted by {} bytes; \
                 last: du {before} → std {walker} → du {after})",
                before.abs_diff(after)
            );
        }
        println!("S1 exactness vs {}: {verdict}", du.name());
    }

    let ratio = med[0] / med[1];
    println!(
        "S2 speed: median(std)/median(du -sxb) = {ratio:.3} (≤ {SPEED_RATIO}) {}; vs du -sxB1 = {:.3}",
        speed_verdict(ratio, med[0] >= cap_ms, med[1] >= cap_ms),
        med[0] / med[2]
    );
    let std_runs = || samples.iter().filter(|(w, _)| *w == Contestant::Std);
    let peak = std_runs().filter_map(|(_, s)| s.rss_kb).max();
    let capped = std_runs().filter(|(_, s)| s.capped).count();
    // A missing VmHWM never reads as green: it fails, unless a capped run
    // explains it, and then the row cannot be decided.
    let verdict = match peak {
        Some(kb) if kb > RSS_CEILING_KB => "FAIL",
        Some(_) if capped == 0 => "PASS",
        _ if capped > 0 => "not determinable — a capped run has no VmHWM",
        _ => "FAIL",
    };
    println!(
        "S3 memory: std peak VmHWM = {} kB (≤ {RSS_CEILING_KB}) {verdict}",
        opt(peak)
    );
    Ok(())
}
