//! What is known about the machine before a Scan walks it: the commands a
//! Step can start, and the directory each tool keeps its cache in.
//!
//! A tool is asked only when it is in the one directory a Step's `PATH`
//! names, [`STEP_PATH`], so nothing elsewhere on the user's `PATH` ever
//! runs. One that is not there, or that gives no usable answer, falls back
//! to the environment variable it documents, then to the detector's default.
//!
//! Some clean commands, such as `go clean -cache`, name no path: the tool
//! looks its directory up again when it runs. [`cleaned_dir`] asks the same
//! question just before such a Step, so both answers come from one place.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use leteo_core::adapters::{ccache, go_env, nuget_locals, yarn};
use leteo_core::detectors::hugging_face;
use leteo_core::domain::{
    HostContext, Settings, CCACHE_DIR, COMPOSER_CACHE, GEM_USER_DIR, GO_BUILD_CACHE, GO_MOD_CACHE,
    HF_HUB, NUGET_PACKAGES, PIP_CACHE, PNPM_STORE, POETRY_CACHE, PUB_CACHE, UV_CACHE, YARN_CACHE,
};

use super::is_executable;
use crate::adapters::process::{self, STEP_PATH};

/// How long one tool may take to say where its cache is, however many
/// commands that needs.
const ASK_TIMEOUT: Duration = Duration::from_secs(5);

/// Variables every question is asked with, so that asking downloads nothing
/// and prints no first-run banner. None of them changes a tool's answer.
const QUIET_ENV: [(&str, &str); 5] = [
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
    ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false"),
    ("DOTNET_NOLOGO", "1"),
    ("GOTOOLCHAIN", "local"),
];

/// Directories of home that hold many programs' files. A cache path that is
/// or holds one is not that tool's alone, so it is never used.
const SHARED_DIRS: [&str; 3] = [".cache", ".config", ".local/share"];

/// The machine the tools are asked on. Plain data, so a test names its own
/// program directory and environment.
#[derive(Debug, Clone)]
pub(crate) struct Machine {
    /// The directory whose executables a Step can start.
    bin: PathBuf,
    /// The environment the fallbacks are read from.
    env: BTreeMap<OsString, OsString>,
    /// The home directory, resolved.
    home: PathBuf,
    /// How long each tool may take.
    timeout: Duration,
}

impl Machine {
    /// This machine: [`STEP_PATH`], the process environment and `home`.
    pub(crate) fn here(home: &Path) -> Self {
        Self {
            bin: PathBuf::from(STEP_PATH),
            env: env::vars_os().collect(),
            home: home.to_path_buf(),
            timeout: ASK_TIMEOUT,
        }
    }

    /// The value of the variable `name`, unless it is unset or empty.
    fn var(&self, name: &str) -> Option<&OsStr> {
        self.env
            .get(OsStr::new(name))
            .map(OsString::as_os_str)
            .filter(|value| !value.is_empty())
    }

    /// The variable `name` as a path, by the rules a tool's own answer is
    /// read by: one absolute path.
    fn path_var(&self, name: &str) -> Option<PathBuf> {
        go_env::path(self.var(name)?.to_str()?)
    }

    /// The user's configuration directory.
    fn config_home(&self) -> PathBuf {
        self.path_var("XDG_CONFIG_HOME")
            .unwrap_or_else(|| self.home.join(".config"))
    }

    /// `dir`, a cache path a tool or a variable named, as the walk would
    /// reach it: under the resolved home when it is under `$HOME`. `None`
    /// when it is or holds home or one of its [`SHARED_DIRS`].
    fn own_dir(&self, dir: PathBuf) -> Option<PathBuf> {
        let dir = match self.var("HOME").map(|home| dir.strip_prefix(home)) {
            Some(Ok(rest)) => self.home.join(rest),
            _ => dir,
        };
        let shared = SHARED_DIRS
            .iter()
            .any(|shared| self.home.join(shared).starts_with(&dir));
        (!shared).then_some(dir)
    }
}

/// One tool that keeps a cache the user can move.
struct Tool {
    /// The [`HostContext::tool_paths`] key its directory goes under.
    key: &'static str,
    /// The detector that reads it.
    detector: &'static str,
    /// Its program name.
    program: &'static str,
    /// The arguments of its clean command when that command names no path.
    clean: Option<&'static [&'static str]>,
    /// Whether its clean command may only be offered once it has answered:
    /// one that names no path, or a yarn that must be yarn 1.
    must_answer: bool,
    /// Asks it for its directory.
    ask: fn(&Question<'_>) -> Result<PathBuf, String>,
    /// The directory its documented environment variables name.
    fallback: fn(&Machine) -> Option<PathBuf>,
}

/// Every tool asked, one per [`HostContext::tool_paths`] key.
const TOOLS: &[Tool] = &[
    Tool {
        key: PNPM_STORE,
        detector: "pnpm",
        program: "pnpm",
        clean: None,
        must_answer: false,
        ask: |q| q.path(&["store", "path"], go_env::path),
        fallback: |m| {
            let data = || Some(m.path_var("XDG_DATA_HOME")?.join("pnpm"));
            Some(m.path_var("PNPM_HOME").or_else(data)?.join("store"))
        },
    },
    Tool {
        key: YARN_CACHE,
        detector: "yarn",
        program: "yarn",
        clean: None,
        must_answer: true,
        ask: ask_yarn,
        fallback: |m| m.path_var("YARN_CACHE_FOLDER"),
    },
    Tool {
        key: UV_CACHE,
        detector: "uv",
        program: "uv",
        clean: None,
        must_answer: false,
        ask: |q| q.path(&["cache", "dir"], go_env::path),
        fallback: |m| m.path_var("UV_CACHE_DIR"),
    },
    Tool {
        key: PIP_CACHE,
        detector: "pip",
        program: "pip",
        clean: None,
        must_answer: false,
        ask: |q| q.path(&["cache", "dir"], go_env::path),
        fallback: |m| m.path_var("PIP_CACHE_DIR"),
    },
    Tool {
        key: POETRY_CACHE,
        detector: "poetry",
        program: "poetry",
        clean: None,
        must_answer: false,
        ask: ask_poetry,
        fallback: |m| m.path_var("POETRY_CACHE_DIR"),
    },
    Tool {
        key: GO_BUILD_CACHE,
        detector: "go-build",
        program: "go",
        clean: Some(&["clean", "-cache"]),
        must_answer: true,
        ask: |q| q.path(&["env", "GOCACHE"], go_env::path),
        fallback: |m| m.path_var("GOCACHE"),
    },
    Tool {
        key: GO_MOD_CACHE,
        detector: "go-mod",
        program: "go",
        clean: Some(&["clean", "-modcache"]),
        must_answer: true,
        ask: |q| q.path(&["env", "GOMODCACHE"], go_env::path),
        fallback: |m| {
            m.path_var("GOMODCACHE").or_else(|| {
                // go keeps modules under the first entry of a GOPATH list.
                let first = env::split_paths(m.var("GOPATH")?).next()?;
                Some(go_env::path(first.to_str()?)?.join("pkg/mod"))
            })
        },
    },
    Tool {
        key: NUGET_PACKAGES,
        detector: "nuget-packages",
        program: "dotnet",
        clean: Some(&["nuget", "locals", "global-packages", "--clear"]),
        must_answer: true,
        ask: |q| {
            q.path(
                &["nuget", "locals", "global-packages", "--list"],
                nuget_locals::global_packages,
            )
        },
        fallback: |m| m.path_var("NUGET_PACKAGES"),
    },
    Tool {
        key: CCACHE_DIR,
        detector: "ccache",
        program: "ccache",
        clean: Some(&["-C"]),
        must_answer: true,
        ask: |q| q.path(&["-k", "cache_dir"], ccache::cache_dir),
        fallback: |m| m.path_var("CCACHE_DIR"),
    },
    Tool {
        key: GEM_USER_DIR,
        detector: "ruby-gems",
        program: "gem",
        clean: Some(&["cleanup", "--user-install"]),
        must_answer: true,
        ask: |q| q.path(&["env", "user_gemhome"], go_env::path),
        // No variable names the user-install directory itself.
        fallback: |_| None,
    },
    Tool {
        key: COMPOSER_CACHE,
        detector: "composer-cache",
        program: "composer",
        clean: Some(&["clear-cache"]),
        must_answer: true,
        ask: ask_composer,
        fallback: |m| {
            m.path_var("COMPOSER_CACHE_DIR")
                .or_else(|| Some(m.path_var("COMPOSER_HOME")?.join("cache")))
        },
    },
    Tool {
        key: PUB_CACHE,
        detector: "pub-cache",
        program: "dart",
        clean: Some(&["pub", "cache", "clean", "-f"]),
        must_answer: true,
        ask: ask_dart,
        fallback: |m| m.path_var("PUB_CACHE"),
    },
];

/// Builds the command that runs a program with these arguments.
type Build<'a> = &'a (dyn Fn(&Path, &[&str]) -> Command + Sync);

/// One tool being asked, with the time and the environment it has for it.
struct Question<'a> {
    machine: &'a Machine,
    program: &'static str,
    build: Build<'a>,
    cancel: Option<&'a AtomicBool>,
    asked: Instant,
}

impl Question<'_> {
    /// What the tool prints when run with `args`, within what is left of
    /// [`Machine::timeout`].
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut command = (self.build)(&self.machine.bin.join(self.program), args);
        command.envs(QUIET_ENV);
        let left = self.machine.timeout.saturating_sub(self.asked.elapsed());
        process::run_command(self.program, command, left, self.cancel).map_err(|e| e.to_string())
    }

    /// The path `parse` reads from what the tool prints when run with
    /// `args`.
    fn path(&self, args: &[&str], parse: fn(&str) -> Option<PathBuf>) -> Result<PathBuf, String> {
        parse(&self.run(args)?)
            .ok_or_else(|| format!("{} {} named no usable path", self.program, args.join(" ")))
    }
}

/// yarn 1's cache folder. Yarn 2 and later have neither `cache dir` nor
/// `--cache-folder`, so they are refused by their version.
fn ask_yarn(q: &Question<'_>) -> Result<PathBuf, String> {
    if !yarn::is_classic(&q.run(&["--version"])?) {
        return Err("it is not yarn 1, so it cannot clean a cache by path".to_owned());
    }
    q.path(&["cache", "dir"], go_env::path)
}

/// poetry's cache directory. `poetry config` creates its config file when it
/// is missing, which a Scan must not, and without one only the environment
/// can have moved the cache; so it is not asked then.
fn ask_poetry(q: &Question<'_>) -> Result<PathBuf, String> {
    let config = q
        .machine
        .path_var("POETRY_CONFIG_DIR")
        .unwrap_or_else(|| q.machine.config_home().join("pypoetry"));
    if !config.join("config.toml").is_file() {
        return Err("it has no config file, and asking would create one".to_owned());
    }
    q.path(&["config", "cache-dir"], go_env::path)
}

/// Composer's cache directory. `composer config --global` creates
/// `config.json` and `auth.json` in Composer's home when they are missing,
/// so it is asked only when both exist.
///
/// `composer clear-cache` also clears the files, repo and vcs caches, each of
/// which can be configured outside the cache directory; then the command
/// would clean a directory nobody was shown, so that is an error too.
fn ask_composer(q: &Question<'_>) -> Result<PathBuf, String> {
    let m = q.machine;
    let home = m.path_var("COMPOSER_HOME").unwrap_or_else(|| {
        let xdg = m.config_home().join("composer");
        let legacy = m.home.join(".composer");
        if !xdg.is_dir() && legacy.is_dir() {
            legacy
        } else {
            xdg
        }
    });
    if !["config.json", "auth.json"]
        .iter()
        .all(|file| home.join(file).is_file())
    {
        return Err("it has no global config, and asking would create one".to_owned());
    }
    let dir = q.path(&["config", "--global", "cache-dir"], go_env::path)?;
    for part in ["cache-files-dir", "cache-repo-dir", "cache-vcs-dir"] {
        let inside = q.path(&["config", "--global", part], go_env::path)?;
        if !inside.starts_with(&dir) {
            return Err(format!("its {part} is outside its cache-dir"));
        }
    }
    Ok(dir)
}

/// The pub cache. dart has no command that prints it: it is `PUB_CACHE` as
/// set, else `~/.pub-cache`, so that rule is applied here and nothing runs.
fn ask_dart(q: &Question<'_>) -> Result<PathBuf, String> {
    match q.machine.env.get(OsStr::new("PUB_CACHE")) {
        None => Ok(q.machine.home.join(".pub-cache")),
        Some(_) => q
            .machine
            .path_var("PUB_CACHE")
            .ok_or_else(|| "PUB_CACHE is not an absolute path".to_owned()),
    }
}

impl Tool {
    /// Asks this tool, through commands `build` makes, where its cache is
    /// now.
    fn answer(
        &self,
        machine: &Machine,
        build: Build<'_>,
        cancel: Option<&AtomicBool>,
    ) -> Result<PathBuf, String> {
        let dir = (self.ask)(&Question {
            machine,
            program: self.program,
            build,
            cancel,
            asked: Instant::now(),
        })?;
        let named = dir.display().to_string();
        machine
            .own_dir(dir)
            .ok_or_else(|| format!("{named} holds more than its cache"))
    }
}

/// `program` with `args` as a Scan asks it: in `/`, with [`STEP_PATH`] as its
/// `PATH` and the rest of the user's environment, whose variables may be
/// what moved the cache.
fn scan_command(program: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.args(args).current_dir("/").env("PATH", STEP_PATH);
    command
}

/// What a Scan knows about `machine`.
///
/// Its commands are the executables in the one directory a Step's `PATH`
/// names. Each of [`TOOLS`] that is among them and whose detector `settings`
/// enable is asked where its cache is, all at once and each for at most
/// [`ASK_TIMEOUT`], ending early once `cancel` is set. For any other tool,
/// and for one that fails, the environment variable it documents is used,
/// if it names an absolute path. With neither, the detector uses its
/// default. A failure is logged and never fails the Scan.
///
/// A tool that [`must_answer`](Tool::must_answer) and did not is left out of
/// the commands, so its Item falls back to removing the directory shown: a
/// command is offered only when [`cleaned_dir`] can confirm it later.
///
/// `HF_HOME` gives the Hugging Face hub cache; nothing is run for it.
pub(super) fn host_context(
    machine: &Machine,
    settings: &Settings,
    cancel: &AtomicBool,
) -> HostContext {
    let mut host = HostContext {
        commands: commands(&machine.bin),
        ..HostContext::default()
    };
    let answers = thread::scope(|scope| {
        let asked: Vec<_> = TOOLS
            .iter()
            .map(|tool| {
                let ask = settings.detector_enabled(tool.detector)
                    && host.has_command(tool.program)
                    && !cancel.load(Ordering::Relaxed);
                ask.then(|| {
                    thread::Builder::new()
                        .name(format!("leteo-ask-{}", tool.key))
                        .spawn_scoped(scope, || tool.answer(machine, &scan_command, Some(cancel)))
                })
            })
            .collect();
        asked
            .into_iter()
            .map(|asked| {
                asked.map(|spawned| match spawned.map(|handle| handle.join()) {
                    Ok(Ok(answer)) => answer,
                    Ok(Err(_)) => Err("asking it panicked".to_owned()),
                    Err(e) => Err(format!("could not start a thread: {e}")),
                })
            })
            .collect::<Vec<_>>()
    });
    for (tool, answer) in TOOLS.iter().zip(answers) {
        let dir = match answer {
            Some(Ok(dir)) => Some(dir),
            Some(Err(e)) => {
                if !cancel.load(Ordering::Relaxed) {
                    eprintln!("[leteo] {} not asked for its cache: {e}", tool.program);
                }
                if tool.must_answer {
                    host.commands.remove(tool.program);
                }
                None
            }
            None => None,
        };
        let dir = dir.or_else(|| machine.own_dir((tool.fallback)(machine)?));
        if let Some(dir) = dir {
            host.tool_paths.insert(tool.key.to_owned(), dir);
        }
    }
    if let Some(hub) = hugging_face::hub_dir(machine.var("HF_HOME").map(Path::new)) {
        host.tool_paths.insert(HF_HUB.to_owned(), hub);
    }
    host
}

/// The names of the executable files in `bin`; none when it cannot be read.
fn commands(bin: &Path) -> std::collections::BTreeSet<String> {
    fs::read_dir(bin)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| is_executable(&entry.path()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// The directory the clean command `argv` would clean if it ran now on
/// `machine`, asked of the tool through commands `build` makes; `None` when
/// `argv` names what it removes itself, so there is nothing to ask.
///
/// It fails closed: a tool whose clean command names no path, run with other
/// arguments than the ones known here, is an error.
pub(crate) fn cleaned_dir(
    machine: &Machine,
    argv: &[String],
    build: Build<'_>,
) -> Option<Result<PathBuf, String>> {
    let (program, args) = argv.split_first()?;
    let name = Path::new(program).file_name()?;
    let mut tools = TOOLS
        .iter()
        .filter(|tool| tool.clean.is_some() && name == tool.program)
        .peekable();
    tools.peek()?;
    let tool = tools.find(|tool| tool.clean.is_some_and(|clean| clean == args));
    Some(match tool {
        Some(tool) => tool.answer(machine, build, None),
        None => Err(format!("{} does not say what it cleans", argv.join(" "))),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::AtomicU32;

    use super::*;

    /// A fresh machine with an empty program directory and home, and only
    /// `HOME` set.
    fn machine() -> Machine {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = if Path::new("/dev/shm").is_dir() {
            PathBuf::from("/dev/shm")
        } else {
            env::temp_dir()
        };
        let root = base.join(format!(
            "leteo-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        let home = fs::canonicalize(root.join("home")).unwrap();
        Machine {
            bin: root.join("bin"),
            env: BTreeMap::from([("HOME".into(), home.clone().into_os_string())]),
            home,
            timeout: Duration::from_secs(5),
        }
    }

    impl Machine {
        fn set(mut self, name: &str, value: &str) -> Self {
            self.env.insert(name.into(), value.into());
            self
        }

        /// Installs a fake `name` that runs `body` with `sh`. `install`
        /// writes the executable, so no thread of this process ever holds it
        /// open for writing while another one starts it.
        fn install(self, name: &str, body: &str) -> Self {
            let source = self.home.join(format!(".fake-{name}"));
            fs::write(&source, format!("#!/usr/bin/sh\n{body}\n")).unwrap();
            let status = Command::new("/usr/bin/install")
                .args(["-m", "755"])
                .args([&source, &self.bin.join(name)])
                .status()
                .unwrap();
            assert!(status.success());
            self
        }

        fn host(&self) -> HostContext {
            host_context(self, &Settings::default(), &AtomicBool::new(false))
        }

        fn cleaned(&self, argv: &[&str]) -> Option<Result<PathBuf, String>> {
            let argv: Vec<String> = argv.iter().map(ToString::to_string).collect();
            cleaned_dir(self, &argv, &scan_command)
        }
    }

    fn path<'a>(host: &'a HostContext, key: &str) -> Option<&'a str> {
        host.tool_path(key).and_then(Path::to_str)
    }

    #[test]
    fn the_commands_are_the_executables_of_the_steps_path_only() {
        let m = machine().install("gio", "").set("PATH", "/usr/bin:/bin");
        fs::write(m.bin.join("readme"), "not a command").unwrap();
        fs::create_dir(m.bin.join("subdir")).unwrap();
        std::os::unix::fs::symlink(m.bin.join("gio"), m.bin.join("link")).unwrap();
        std::os::unix::fs::symlink(m.bin.join("gone"), m.bin.join("dangling")).unwrap();

        let host = m.host();

        assert_eq!(
            host.commands,
            BTreeSet::from(["gio".to_owned(), "link".to_owned()])
        );
        assert!(host.tool_paths.is_empty(), "{:?}", host.tool_paths);
        assert_eq!(Machine::here(Path::new("/h")).bin, Path::new(STEP_PATH));
    }

    #[test]
    fn hf_home_moves_the_hub_without_running_anything() {
        let host = machine().set("HF_HOME", "/data/hf").host();
        assert_eq!(path(&host, HF_HUB), Some("/data/hf/hub"));
    }

    /// Each fake answers only the exact arguments its real tool documents.
    #[test]
    fn every_installed_tool_is_asked_with_its_own_arguments() {
        let only = |args: &str, prints: &str| {
            format!("[ \"$*\" = '{args}' ] && echo '{prints}' || exit 3")
        };
        let m = machine()
            .install("pnpm", &only("store path", "/data/pnpm/v10"))
            .install("uv", &only("cache dir", "/data/uv"))
            .install("pip", &only("cache dir", "/data/pip"))
            .install("poetry", &only("config cache-dir", "/data/poetry"))
            .install("ccache", &only("-k cache_dir", "/data/ccache"))
            .install("gem", &only("env user_gemhome", "/data/gem/3.4.0"))
            .install(
                "dotnet",
                &only(
                    "nuget locals global-packages --list",
                    "global-packages: /data/nuget/",
                ),
            )
            .install(
                "yarn",
                "case \"$*\" in --version) echo 1.22.22;; 'cache dir') echo /data/yarn/v6;; *) exit 3;; esac",
            )
            .install(
                "go",
                "case \"$*\" in 'env GOCACHE') echo /data/gob;; 'env GOMODCACHE') echo /data/gom;; *) exit 3;; esac",
            )
            .install("dart", "exit 3");
        let config = m.home.join(".config/pypoetry");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("config.toml"), "").unwrap();

        let host = m.host();

        for (key, want) in [
            (PNPM_STORE, "/data/pnpm/v10"),
            (UV_CACHE, "/data/uv"),
            (PIP_CACHE, "/data/pip"),
            (POETRY_CACHE, "/data/poetry"),
            (CCACHE_DIR, "/data/ccache"),
            (GEM_USER_DIR, "/data/gem/3.4.0"),
            (NUGET_PACKAGES, "/data/nuget"),
            (YARN_CACHE, "/data/yarn/v6"),
            (GO_BUILD_CACHE, "/data/gob"),
            (GO_MOD_CACHE, "/data/gom"),
        ] {
            assert_eq!(path(&host, key), Some(want), "{key}");
        }
        let pub_cache = m.home.join(".pub-cache");
        assert_eq!(host.tool_path(PUB_CACHE), Some(pub_cache.as_path()));
        for program in ["yarn", "go", "dotnet", "ccache", "gem", "dart"] {
            assert!(host.has_command(program), "{program}");
        }
    }

    #[test]
    fn a_question_runs_in_root_with_the_steps_path() {
        let m = machine().install("uv", "echo \"$PWD$PATH/$GOTOOLCHAIN\"");
        assert_eq!(path(&m.host(), UV_CACHE), Some("//usr/bin/local"));
    }

    #[test]
    fn a_tool_that_is_not_installed_uses_its_variable_when_it_is_absolute() {
        let vars = [
            ("PNPM_HOME", "/d/pnpm", PNPM_STORE, "/d/pnpm/store"),
            ("XDG_DATA_HOME", "/d/x", PNPM_STORE, "/d/x/pnpm/store"),
            ("YARN_CACHE_FOLDER", "/d/yarn", YARN_CACHE, "/d/yarn"),
            ("UV_CACHE_DIR", "/d/uv", UV_CACHE, "/d/uv"),
            ("PIP_CACHE_DIR", "/d/pip", PIP_CACHE, "/d/pip"),
            ("POETRY_CACHE_DIR", "/d/po", POETRY_CACHE, "/d/po"),
            ("GOCACHE", "/d/gob", GO_BUILD_CACHE, "/d/gob"),
            ("GOMODCACHE", "/d/gom", GO_MOD_CACHE, "/d/gom"),
            ("GOPATH", "/d/go:/d/b", GO_MOD_CACHE, "/d/go/pkg/mod"),
            ("NUGET_PACKAGES", "/d/nu", NUGET_PACKAGES, "/d/nu"),
            ("CCACHE_DIR", "/d/cc", CCACHE_DIR, "/d/cc"),
            ("COMPOSER_CACHE_DIR", "/d/co", COMPOSER_CACHE, "/d/co"),
            ("COMPOSER_HOME", "/d/ch", COMPOSER_CACHE, "/d/ch/cache"),
            ("PUB_CACHE", "/d/pub", PUB_CACHE, "/d/pub"),
        ];
        for (name, value, key, want) in vars {
            let host = machine().set(name, value).host();
            assert_eq!(path(&host, key), Some(want), "{name}");
            for bad in ["", "relative/dir", "~/x", "/d/../x", "/d\n/e"] {
                let host = machine().set(name, bad).host();
                assert_eq!(path(&host, key), None, "{name}={bad:?}");
            }
        }
    }

    #[test]
    fn a_failed_slow_or_unreadable_answer_falls_back_and_drops_a_command_that_needs_one() {
        for body in [
            "exit 1",
            "sleep 5",
            "echo",
            "echo relative",
            "echo /a; echo /b",
        ] {
            let mut m = machine()
                .install("ccache", body)
                .install("uv", body)
                .set("CCACHE_DIR", "/d/cc")
                .set("UV_CACHE_DIR", "/d/uv");
            m.timeout = Duration::from_millis(300);
            let started = Instant::now();

            let host = m.host();

            assert!(started.elapsed() < Duration::from_secs(3), "{body}");
            assert_eq!(path(&host, CCACHE_DIR), Some("/d/cc"), "{body}");
            assert_eq!(path(&host, UV_CACHE), Some("/d/uv"), "{body}");
            assert!(!host.has_command("ccache"), "{body}");
            // uv's own command names the path, so it needs no answer.
            assert!(host.has_command("uv"), "{body}");
        }
    }

    #[test]
    fn a_cancelled_scan_stops_asking() {
        let m = machine().install("uv", "sleep 5");
        let started = Instant::now();
        let cancel = &AtomicBool::new(false);
        thread::scope(|scope| {
            let asked = scope.spawn(move || host_context(&m, &Settings::default(), cancel));
            thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::Relaxed);
            assert!(asked.join().unwrap().tool_paths.is_empty());
        });
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_disabled_detectors_tool_is_never_run_but_its_variable_still_counts() {
        let m = machine().set("UV_CACHE_DIR", "/d/uv");
        let ran = m.home.join("ran");
        let m = m.install("uv", &format!("touch '{}'", ran.display()));
        let settings = Settings {
            disabled_detectors: vec!["uv".to_owned()],
            ..Settings::default()
        };

        let host = host_context(&m, &settings, &AtomicBool::new(false));

        assert_eq!(path(&host, UV_CACHE), Some("/d/uv"));
        assert!(!ran.exists());
    }

    #[test]
    fn yarn_2_is_dropped_so_its_cache_is_removed_as_a_tree() {
        let m = machine().install("yarn", "echo 4.5.0");
        let host = m.host();
        assert!(!host.has_command("yarn"));
        assert_eq!(path(&host, YARN_CACHE), None);
    }

    #[test]
    fn a_path_that_holds_more_than_the_cache_is_never_used() {
        let m = machine();
        let home = m.home.clone();
        for dir in [
            home.join(".cache"),
            home.join(".local"),
            home.clone(),
            PathBuf::from("/"),
        ] {
            let dir = dir.to_str().unwrap().to_owned();
            let m = machine();
            let m = Machine {
                home: home.clone(),
                ..m
            }
            .set("PIP_CACHE_DIR", &dir)
            .install("ccache", &format!("echo '{dir}'"));
            let host = m.host();
            assert_eq!(path(&host, PIP_CACHE), None, "{dir}");
            assert_eq!(path(&host, CCACHE_DIR), None, "{dir}");
            assert!(!host.has_command("ccache"), "{dir}");
        }
    }

    #[test]
    fn a_path_under_a_symlinked_home_is_named_under_the_resolved_one() {
        let m = machine().install("uv", "echo /link/home/.cache/uv");
        let m = m.set("HOME", "/link/home");
        let want = m.home.join(".cache/uv");
        assert_eq!(m.host().tool_path(UV_CACHE), Some(want.as_path()));
    }

    #[test]
    fn poetry_and_composer_are_not_asked_when_that_would_create_their_config() {
        let m = machine();
        let ran = m.home.join("ran");
        let touch = format!("touch '{}'", ran.display());
        let m = m.install("poetry", &touch).install("composer", &touch);
        let host = m.host();
        assert!(!ran.exists());
        assert!(!host.has_command("composer"));
    }

    /// A machine whose Composer has a global config and reports `files` as
    /// its files cache.
    fn with_composer(files: &str) -> Machine {
        let m = machine().install(
            "composer",
            &format!(
                "case \"$*\" in \
                 'config --global cache-dir') echo /d/co;; \
                 'config --global cache-files-dir') echo {files};; \
                 'config --global cache-repo-dir') echo /d/co/repo;; \
                 'config --global cache-vcs-dir') echo /d/co/vcs;; \
                 *) exit 3;; esac"
            ),
        );
        let config = m.home.join(".config/composer");
        fs::create_dir_all(&config).unwrap();
        for file in ["config.json", "auth.json"] {
            fs::write(config.join(file), "{}").unwrap();
        }
        m
    }

    #[test]
    fn composer_is_offered_only_when_every_cache_it_clears_is_inside_the_one_shown() {
        let host = with_composer("/d/co/files").host();
        assert_eq!(path(&host, COMPOSER_CACHE), Some("/d/co"));
        assert!(host.has_command("composer"));

        let host = with_composer("/elsewhere/files").host();
        assert!(!host.has_command("composer"));
    }

    #[test]
    fn a_clean_command_that_names_no_path_is_asked_again() {
        let m = machine()
            .install("go", "[ \"$*\" = 'env GOCACHE' ] && echo /d/gob || exit 3")
            .set("PUB_CACHE", "/d/pub");
        let ok = |dir: &str| Some(Ok(PathBuf::from(dir)));
        assert_eq!(m.cleaned(&["go", "clean", "-cache"]), ok("/d/gob"));
        assert_eq!(m.cleaned(&["/usr/bin/go", "clean", "-cache"]), ok("/d/gob"));
        assert_eq!(
            m.cleaned(&["dart", "pub", "cache", "clean", "-f"]),
            ok("/d/pub")
        );
        for argv in [
            &["go", "clean", "-modcache"][..],
            &["go", "clean"],
            &["ccache", "-C"],
        ] {
            assert!(matches!(m.cleaned(argv), Some(Err(_))), "{argv:?}");
        }
        for argv in [
            &["uv", "cache", "clean", "--cache-dir", "/d/uv"][..],
            &["rm", "-rf", "--one-file-system", "--", "/d"],
            &[],
        ] {
            assert_eq!(m.cleaned(argv), None, "{argv:?}");
        }
    }
}
