import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { CategoryResult, ProbeReading, ScanItem, ScanReport } from '../lib/scan';
import { resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import { getSelection, resetSelection, setItemSelected } from '../state/selection';
import { Containers } from './Containers';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/',
  fsType: 'ext4',
  encrypted: false,
  used: '20 GB',
  free: '30 GB',
};
const navigate = vi.fn();
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const HOUR_SECS = 3_600;
const nowSecs = () => Math.floor(Date.now() / 1000);

// As crates/leteo-core/src/detectors/docker.rs lists them.
const DATA_ROOT = '/var/lib/docker';
const DOCKER = '/usr/bin/docker --host unix:///var/run/docker.sock';
const GATED_NOTE =
  'The socket is root-only, so this runs as root through polkit. It prunes the whole ' +
  "daemon's unused images, stopped containers, networks and build cache. Volumes are kept.";
const DAEMON_DOWN =
  'Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?';
const LEFTOVER: ProbeReading = {
  label: 'Docker data root, /var/lib/docker',
  sizeBytes: 3_400_000_000,
};

function dockerItem(label: string, args: string[], changes: Partial<ScanItem> = {}): ScanItem {
  const argv = [...DOCKER.split(' '), ...args];
  return {
    path: DATA_ROOT,
    category: 'containers',
    safety: 'your-call',
    clean: { kind: 'tool-command', argv },
    sizeBytes: 1_000_000_000,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'docker',
    label,
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: argv.join(' '),
    ...changes,
  };
}

const PRUNES: readonly ScanItem[] = [
  dockerItem('Build cache', ['builder', 'prune', '-f'], {
    safety: 'regenerates',
    sizeBytes: 2_100_000_000,
  }),
  dockerItem('Dangling images', ['image', 'prune', '-f'], {
    safety: 'regenerates',
    sizeBytes: 0,
    sizeComplete: false,
    note: 'Counted in Unused images: docker system df does not size dangling images apart.',
  }),
  dockerItem('Unused images', ['image', 'prune', '-a', '-f'], {
    sizeBytes: 5_300_000_000,
    note: 'Pulled again when next needed, so not there offline.',
  }),
  dockerItem('Stopped containers', ['container', 'prune', '-f'], {
    sizeBytes: 310_000_000,
    note: 'Their writable layers and logs are lost.',
  }),
  dockerItem('Volumes', ['volume', 'prune', '-f'], {
    sizeBytes: 1_200_000_000,
    note: 'Hold data. Only anonymous volumes are pruned, so less may be freed than shown.',
  }),
];

const GATED: ScanItem = {
  ...dockerItem('Docker', []),
  clean: { kind: 'privileged', op: { op: 'docker-prune', all: true } },
  sizeBytes: 4_096,
  sizeComplete: false,
  note: GATED_NOTE,
  command: '/usr/bin/docker system prune --force --all',
};

function docker(changes: Partial<CategoryResult> = {}): CategoryResult {
  const items = changes.items ?? [];
  const readings = changes.readings ?? [];
  return {
    id: 'docker',
    category: 'containers',
    label: 'Docker',
    items,
    readings,
    totalBytes: [...items, ...readings].reduce((total, entry) => total + entry.sizeBytes, 0),
    error: null,
    denied: null,
    ...changes,
  };
}

// As crates/leteo-core/src/detectors/podman.rs and libvirt.rs list them.
const STORAGE = '/home/u/.local/share/containers/storage';

function podmanItem(label: string, args: string[], changes: Partial<ScanItem> = {}): ScanItem {
  const argv = ['/usr/bin/podman', ...args];
  return dockerItem(label, [], {
    path: STORAGE,
    detector: 'podman',
    clean: { kind: 'tool-command', argv },
    command: argv.join(' '),
    ...changes,
  });
}

const PODMAN_PRUNES: readonly ScanItem[] = [
  podmanItem('Dangling images and build cache', ['image', 'prune', '-f'], {
    safety: 'regenerates',
    sizeBytes: 0,
    sizeComplete: false,
  }),
  podmanItem('Unused images', ['image', 'prune', '-a', '-f']),
  podmanItem('Stopped containers', ['container', 'prune', '-f']),
  podmanItem('Volumes', ['volume', 'prune', '-f']),
];

function podman(changes: Partial<CategoryResult> = {}): CategoryResult {
  return docker({ id: 'podman', label: 'Podman', ...changes });
}

const VM_NOTE = "A virtual machine's whole disk. Everything on it is lost.";
const ROOT_OWNED = 'Root-owned: Leteo never removes it. Run the command yourself.';
const SESSION_IMAGE = '/home/u/.local/share/libvirt/images/arch-test.qcow2';
const SYSTEM_IMAGE = '/var/lib/libvirt/images/win11.qcow2';

function image(path: string, id: string, label: string, argv: string[]): ScanItem {
  return dockerItem(label, [], {
    path,
    detector: id,
    clean: { kind: 'tool-command', argv },
    command: argv.join(' '),
    note: VM_NOTE,
  });
}

const SESSION: ScanItem = image(SESSION_IMAGE, 'libvirt-session', 'libvirt image', [
  '/usr/bin/virsh',
  '--connect',
  'qemu:///session',
  'vol-delete',
  SESSION_IMAGE,
]);
const SYSTEM: ScanItem = {
  ...image(SYSTEM_IMAGE, 'libvirt-system', 'libvirt system image', [
    'sudo',
    'virsh',
    '--connect',
    'qemu:///system',
    'vol-delete',
    SYSTEM_IMAGE,
  ]),
  sizeBytes: 64_000_000_000,
  unavailable: ROOT_OWNED,
};

const session = () => docker({ id: 'libvirt-session', label: 'libvirt image', items: [SESSION] });
const system = (changes: Partial<CategoryResult> = {}) =>
  docker({
    id: 'libvirt-system',
    label: 'libvirt system image',
    items: [SYSTEM],
    denied: 'permission-denied',
    ...changes,
  });

const BUILD_OUTPUT: CategoryResult = {
  id: 'cargo-target',
  category: 'build-artifacts',
  label: 'Rust build output',
  items: [],
  readings: [],
  totalBytes: 0,
  error: null,
  denied: null,
};

function report(categories: CategoryResult[]): ScanReport {
  return {
    volume: {
      uuid: volume.id,
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 1_000_000_000_000,
      usedBytes: 600_000_000_000,
      availBytes: 300_000_000_000,
      mounts: [{ target: '/', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: true,
    },
    categories,
    denied: [],
    unclaimedBytes: 0,
    durationMs: 900,
    scannedAt: nowSecs(),
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

// Serves `scan` as the Volume's cached Scan and loads it, which seeds the selection.
async function loadReport(scan: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

function toggles(): HTMLElement[] {
  return screen.queryAllByRole('button', { name: /^(Include|Exclude) / });
}

// The row whose badge reads `label`.
function rowOf(label: string): HTMLElement {
  const badge = screen
    .getAllByText(label)
    .find((element) => element.classList.contains('category-table__badge'));
  const item = badge?.closest('li');
  if (!item) throw new Error(`no row badged ${label}`);
  return item;
}

describe('Containers', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    navigate.mockClear();
    vi.restoreAllMocks();
  });

  it('shows the title of the rail entry', () => {
    render(<Containers volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { level: 1, name: 'Containers' })).toBeInTheDocument();
  });

  describe('when the probe succeeds', () => {
    it('shows each prune command verbatim, and Dangling images as a lower bound', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      const table = screen.getByRole('region', { name: 'Containers' });
      for (const item of PRUNES) {
        expect(within(table).getByText(item.command)).toBeInTheDocument();
      }
      expect(rowOf('Dangling images')).toHaveTextContent('≥ 0 B');
    });

    it('badges each row with its kind, emerald or amber by its safety', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      for (const item of PRUNES) {
        const tone = item.safety === 'regenerates' ? 'emerald' : 'amber';
        expect(within(rowOf(item.label)).getByText(item.label)).toHaveClass(
          `category-table__badge--${tone}`,
        );
      }
    });

    it('lets each of the five, which share one path, be ticked on its own', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      const errors = vi.spyOn(console, 'error');
      render(<Containers volume={volume} onNavigate={navigate} />);

      const rows = toggles();
      expect(rows).toHaveLength(PRUNES.length);
      for (const toggle of rows) {
        expect(toggle).toBeEnabled();
        expect(toggle).toHaveAttribute('aria-pressed', 'false');
      }

      const volumes = screen.getByRole('button', { name: `Include Volumes at ${DATA_ROOT}` });
      fireEvent.click(volumes);
      expect([...getSelection()]).toEqual([`${DATA_ROOT}\0docker\0Volumes`]);
      expect(toggles().filter((toggle) => toggle.getAttribute('aria-pressed') === 'true')).toEqual([
        screen.getByRole('button', { name: `Exclude Volumes at ${DATA_ROOT}` }),
      ]);

      const keyWarnings = errors.mock.calls.filter((call) =>
        call.some((arg) => typeof arg === 'string' && /same key/.test(arg)),
      );
      expect(keyWarnings).toEqual([]);
    });

    it('selects all ticks the emerald prunes only, each by its own key', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);

      fireEvent.click(screen.getByRole('button', { name: 'Select all' }));
      expect([...getSelection()].sort()).toEqual([
        `${DATA_ROOT}\0docker\0Build cache`,
        `${DATA_ROOT}\0docker\0Dangling images`,
      ]);
    });

    it('ticks no row for a bare shared path, which names none of them', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      act(() => setItemSelected(PRUNES[0], true));
      expect([...getSelection()]).toEqual([DATA_ROOT]);
      render(<Containers volume={volume} onNavigate={navigate} />);

      for (const toggle of toggles()) {
        expect(toggle).toHaveAttribute('aria-pressed', 'false');
      }
    });

    it('groups the rows by Kind', async () => {
      await loadReport(report([docker({ items: [...PRUNES] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Kind' }));
      for (const item of PRUNES) {
        expect(screen.getByRole('heading', { name: item.label })).toBeInTheDocument();
      }
    });
  });

  describe('when the socket is root-only', () => {
    const denied = () => report([docker({ items: [GATED], denied: 'permission-denied' })]);

    it('shows the gated prune with its lock and note', async () => {
      await loadReport(denied());
      render(<Containers volume={volume} onNavigate={navigate} />);
      const row = rowOf('Docker');
      expect(row.querySelector('.category-table__badge svg')).not.toBeNull();
      expect(within(row).getByText(/Gated/)).toBeInTheDocument();
      expect(within(row).getByText(GATED_NOTE)).toBeInTheDocument();
      expect(within(row).getByText(GATED.command)).toBeInTheDocument();
    });

    it('says only the gated prune is offered, not that the size is not counted', async () => {
      await loadReport(denied());
      render(<Containers volume={volume} onNavigate={navigate} />);
      const list = screen.getByRole('list', { name: 'Not measured' });
      expect(list).toHaveTextContent(/root-only/);
      expect(list).toHaveTextContent(/only the gated prune is offered/);
      expect(list).not.toHaveTextContent(/is not counted/);
      expect(list).toHaveTextContent(
        'Docker — its socket is root-only, so only the gated prune is offered.',
      );
    });

    it('keeps the socket copy to a permission denial, not an unreadable one', async () => {
      await loadReport(report([docker({ items: [GATED], denied: 'unreadable' })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      const list = screen.getByRole('list', { name: 'Not measured' });
      expect(list).not.toHaveTextContent(/socket is root-only/);
      expect(list).toHaveTextContent('Docker — unreadable, so its size is not counted.');
    });

    it('keeps the socket copy to Docker, not another detector of the Category', async () => {
      const podman = docker({ id: 'podman', label: 'Podman', denied: 'permission-denied' });
      await loadReport(report([podman]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      const list = screen.getByRole('list', { name: 'Not measured' });
      expect(list).not.toHaveTextContent(/socket is root-only/);
      expect(list).toHaveTextContent('Podman — permission denied, so its size is not counted.');
    });

    it('lets the gated prune be opted in, and shows its Will run line as gated', async () => {
      await loadReport(denied());
      render(<Containers volume={volume} onNavigate={navigate} />);
      const [toggle] = toggles();
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
      expect(toggle).toBeEnabled();

      fireEvent.click(toggle);
      expect(toggle).toHaveAttribute('aria-pressed', 'true');
      expect([...getSelection()]).toEqual([DATA_ROOT]);

      const willRun = screen.getByRole('region', { name: 'Will run' });
      const line = within(willRun).getByRole('listitem');
      expect(line).toHaveTextContent(GATED.command);
      expect(line.querySelector('svg')).not.toBeNull();
      expect(line).toHaveTextContent(/Gated/);
      expect(within(willRun).queryByText(/not available yet/i)).toBeNull();
    });
  });

  describe('when the daemon cannot be reached', () => {
    it('says Docker could not be measured, and lists the data root as a reading', async () => {
      await loadReport(report([docker({ error: DAEMON_DOWN, readings: [LEFTOVER] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);

      const alert = screen.getByRole('alert');
      expect(
        within(alert).getByRole('heading', { name: "Couldn't measure Docker" }),
      ).toBeInTheDocument();
      expect(within(alert).getByText(DAEMON_DOWN)).toBeInTheDocument();

      const readings = screen.getByRole('region', { name: 'Readings' });
      expect(within(readings).getByText(LEFTOVER.label)).toBeInTheDocument();
      expect(within(readings).getByText(formatBytes(LEFTOVER.sizeBytes))).toHaveClass('mono');
      expect(toggles()).toEqual([]);
      expect(screen.queryByRole('region', { name: 'Containers' })).not.toBeInTheDocument();
    });

    it('shows only the alert when no data root was walked', async () => {
      await loadReport(report([docker({ error: DAEMON_DOWN })]));
      render(<Containers volume={volume} onNavigate={navigate} />);

      const alert = screen.getByRole('alert');
      expect(
        within(alert).getByRole('heading', { name: "Couldn't measure Docker" }),
      ).toBeInTheDocument();
      expect(within(alert).getByText(DAEMON_DOWN)).toBeInTheDocument();
      expect(
        screen.queryByRole('heading', { name: 'No container or VM data measured on this Volume' }),
      ).not.toBeInTheDocument();
      expect(screen.queryByRole('region', { name: 'Readings' })).not.toBeInTheDocument();
      expect(screen.queryByRole('region', { name: 'Containers' })).not.toBeInTheDocument();
    });
  });

  describe('when a result reports two readings with one label', () => {
    it('lists both, without a duplicate key', async () => {
      const second: ProbeReading = { ...LEFTOVER, sizeBytes: 1_700_000_000 };
      await loadReport(report([docker({ readings: [LEFTOVER, second] })]));
      const errors = vi.spyOn(console, 'error');
      render(<Containers volume={volume} onNavigate={navigate} />);

      const readings = screen.getByRole('region', { name: 'Readings' });
      expect(within(readings).getAllByText(LEFTOVER.label)).toHaveLength(2);
      expect(within(readings).getByText(formatBytes(LEFTOVER.sizeBytes))).toBeInTheDocument();
      expect(within(readings).getByText(formatBytes(second.sizeBytes))).toBeInTheDocument();
      const keyWarnings = errors.mock.calls.filter((call) =>
        call.some(
          (arg) => typeof arg === 'string' && /same key|Encountered two children/.test(arg),
        ),
      );
      expect(keyWarnings).toEqual([]);
    });
  });

  describe('when Docker is not installed', () => {
    it('shows the leftover reading, with no error and no table', async () => {
      await loadReport(report([docker({ readings: [LEFTOVER] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);

      const readings = screen.getByRole('region', { name: 'Readings' });
      expect(within(readings).getByText(LEFTOVER.label)).toBeInTheDocument();
      expect(within(readings).getByText(formatBytes(LEFTOVER.sizeBytes))).toBeInTheDocument();
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(screen.queryByRole('region', { name: 'Containers' })).not.toBeInTheDocument();
      expect(toggles()).toEqual([]);
      expect(
        screen.queryByRole('heading', { name: 'No container or VM data measured on this Volume' }),
      ).not.toBeInTheDocument();
    });
  });

  describe('with Podman beside Docker', () => {
    const both = () =>
      report([docker({ items: [...PRUNES] }), podman({ items: [...PODMAN_PRUNES] })]);

    it('lets each Podman prune be ticked alone, apart from the Docker one of its kind', async () => {
      await loadReport(both());
      render(<Containers volume={volume} onNavigate={navigate} />);
      expect(toggles()).toHaveLength(PRUNES.length + PODMAN_PRUNES.length);
      for (const toggle of toggles()) {
        expect(toggle).toBeEnabled();
        expect(toggle).toHaveAttribute('aria-pressed', 'false');
      }

      fireEvent.click(screen.getByRole('button', { name: `Include Volumes at ${STORAGE}` }));
      expect([...getSelection()]).toEqual([`${STORAGE}\0podman\0Volumes`]);
      const willRun = screen.getByRole('region', { name: 'Will run' });
      expect(within(willRun).getByRole('listitem')).toHaveTextContent(
        '/usr/bin/podman volume prune -f',
      );
    });

    it('groups the two engines apart, though they share labels', async () => {
      await loadReport(both());
      render(<Containers volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Kind' }));
      const lists = ['Volumes', 'Podman · Volumes'].map((name) =>
        screen.getByRole('list', { name }),
      );
      expect(within(lists[0]).getByRole('listitem')).toHaveTextContent(DATA_ROOT);
      expect(within(lists[1]).getByRole('listitem')).toHaveTextContent(STORAGE);
    });

    it('says Podman could not be measured, beside the Docker rows', async () => {
      const storage = { label: `Podman storage, ${STORAGE}`, sizeBytes: 2_000_000_000 };
      await loadReport(
        report([
          docker({ items: [...PRUNES] }),
          podman({ error: 'podman exited with status 125', readings: [storage] }),
        ]),
      );
      render(<Containers volume={volume} onNavigate={navigate} />);
      const alert = screen.getByRole('alert');
      expect(
        within(alert).getByRole('heading', { name: "Couldn't measure Podman" }),
      ).toBeInTheDocument();
      const readings = screen.getByRole('region', { name: 'Readings' });
      expect(within(readings).getByText(storage.label)).toBeInTheDocument();
      expect(toggles()).toHaveLength(PRUNES.length);
    });
  });

  describe('with libvirt images', () => {
    it('lets a session image be opted in, amber and never by Select all', async () => {
      await loadReport(report([session()]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      const badge = within(rowOf('libvirt image')).getByText('libvirt image');
      expect(badge).toHaveClass('category-table__badge--amber');
      expect(screen.getByRole('button', { name: 'Select all' })).toBeDisabled();
      expect(within(rowOf('libvirt image')).queryByRole('button', { name: /^Copy/ })).toBeNull();

      fireEvent.click(screen.getByRole('button', { name: `Include ${SESSION_IMAGE}` }));
      const willRun = screen.getByRole('region', { name: 'Will run' });
      expect(within(willRun).getByText(SESSION.command)).toBeInTheDocument();
    });

    it('refuses a system image, says why, and offers its command to copy', async () => {
      const writeText = vi.fn(async () => undefined);
      vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
      try {
        await loadReport(report([session(), system()]));
        render(<Containers volume={volume} onNavigate={navigate} />);
        const row = rowOf('libvirt system image');
        const toggle = within(row).getByRole('button', { name: `Include ${SYSTEM_IMAGE}` });
        expect(toggle).toBeDisabled();
        expect(toggle).toHaveAccessibleDescription(ROOT_OWNED);

        // Once, and whole: the usual command line cuts a long one short.
        expect(within(row).getByText(SYSTEM.command)).toHaveClass('category-view__snippet');
        await act(async () => {
          fireEvent.click(
            within(row).getByRole('button', {
              name: `Copy the command to run yourself for ${SYSTEM_IMAGE}`,
            }),
          );
        });
        expect(writeText).toHaveBeenCalledWith(SYSTEM.command);
        expect(within(row).getByRole('status')).toHaveTextContent('Copied');
        expect([...getSelection()]).toEqual([]);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it('offers no command to run for a system image the user protected', async () => {
      await loadReport(report([system({ items: [{ ...SYSTEM, protected: true }] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      const row = rowOf('libvirt system image');
      expect(within(row).queryByRole('button', { name: /^Copy/ })).toBeNull();
      expect(within(row).getByText(SYSTEM.command)).toHaveClass('category-table__command');
    });

    it('says root owns the listed images, not that their size is not counted', async () => {
      await loadReport(report([system()]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      expect(screen.getByRole('list', { name: 'Not measured' })).toHaveTextContent(
        'libvirt system image — permission denied: root owns these, so Leteo lists them but cannot remove them.',
      );
    });

    it('says the size is not counted when a denial lists no image', async () => {
      await loadReport(report([system({ items: [] })]));
      render(<Containers volume={volume} onNavigate={navigate} />);
      expect(screen.getByRole('list', { name: 'Not measured' })).toHaveTextContent(
        'libvirt system image — permission denied, so its size is not counted.',
      );
    });
  });

  describe('when there is nothing to show', () => {
    it.each([
      ['no Docker result', [BUILD_OUTPUT]],
      ['an empty Docker result', [docker(), BUILD_OUTPUT]],
    ])('says no container or VM data was measured, for %s', async (_, categories) => {
      await loadReport(report(categories));
      render(<Containers volume={volume} onNavigate={navigate} />);
      expect(
        screen.getByRole('heading', { name: 'No container or VM data measured on this Volume' }),
      ).toBeInTheDocument();
      expect(screen.queryByRole('region', { name: 'Readings' })).not.toBeInTheDocument();
      expect(screen.queryByRole('region', { name: 'Containers' })).not.toBeInTheDocument();
      expect(screen.queryByText(/nothing to free/i)).not.toBeInTheDocument();
    });
  });
});
