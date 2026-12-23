/**
 * Updates (SKEIN-57, as Kairo's OCU-56): where the update dialog is, and the new version the title
 * bar's chip offers. The backend finds, downloads and installs (src-tauri/src/updates.rs);
 * `UpdateDialog.svelte`, mounted once in each terminal window, draws `updates.step`.
 *
 * The dialog opens from Skein › Check for Updates… (a check runs first) or from the chip (the
 * update is known already). Install and Restart downloads and installs, then restarts the way
 * Quit exits: with several connected terminals the window asks first, and Cancel leaves the
 * update installed for the next start.
 */

/** A new version of Skein, from its GitHub releases (updates.rs `UpdateInfo`). */
export interface UpdateInfo {
  version: string;
  /** The version running now. */
  current: string;
  /** The release notes, plain text (empty when there are none). */
  notes: string;
  /** The day it was published, `YYYY-MM-DD`. */
  date: string | null;
  /** Linux: the system installs it once Skein is closed (src-tauri/src/apt.rs). */
  waits?: boolean;
}

/** Linux: whether the system looks after Skein's updates, and the version waiting (apt.rs). */
export interface SystemUpdates {
  managed: boolean;
  update: UpdateInfo | null;
}

/** How much of an update has come, in bytes; `total` is null when the server did not say. */
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
}

export type UpdateStep =
  | { kind: 'closed' }
  | { kind: 'checking' }
  /** Nothing newer: `version` is the one running. */
  | { kind: 'latest'; version: string }
  | { kind: 'available'; info: UpdateInfo }
  /** `total` is null when the server did not say how much is coming. */
  | { kind: 'downloading'; info: UpdateInfo; downloaded: number; total: number | null }
  | { kind: 'installing'; info: UpdateInfo }
  /** Installed; Quit's question may be asked before the restart. */
  | { kind: 'restarting'; info: UpdateInfo }
  /** Installed, but the restart was cancelled: the new version starts next time. */
  | { kind: 'installed'; info: UpdateInfo }
  | { kind: 'error'; title: string; message: string };

const MB = 1024 * 1024;

/** "Downloading 4.2 of 18.4 MB", or "Downloading 4.2 MB" when the size is not known. */
export function downloadText(downloaded: number, total: number | null): string {
  const mb = (n: number) => (n / MB).toFixed(1);
  return total ? `Downloading ${mb(downloaded)} of ${mb(total)} MB` : `Downloading ${mb(downloaded)} MB`;
}

/** How far a download is, 0 to 1 (0 when the size is not known). */
export function downloadFraction(downloaded: number, total: number | null): number {
  return total ? Math.min(1, downloaded / total) : 0;
}

/** A command's failure, as the page shows it. */
const messageOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Off = () => void;

/** What the store asks of the backend: Tauri's in the app, a fake in the tests. */
export interface UpdateBackend {
  /** The version running now (the bundle's, as the updater compares it). */
  version(): Promise<string>;
  /** Look for a new version now; null when this one is the latest. */
  check(): Promise<UpdateInfo | null>;
  /** Download and install the update the last check found; this window hears the progress. */
  install(): Promise<void>;
  /** Restart into the update just installed, asking as Quit asks. */
  restart(): Promise<void>;
  /** What the system knows of a new version (Linux); nothing on macOS. */
  system(): Promise<SystemUpdates>;
  /** The daily check found a new version (every window). */
  onAvailable(f: (info: UpdateInfo) => void): Promise<Off>;
  /** Skein › Check for Updates…, aimed at this window. */
  onMenuCheck(f: () => void): Promise<Off>;
  /** The update this window installs: how much has come. */
  onProgress(f: (p: UpdateProgress) => void): Promise<Off>;
  /** The update this window installs has come whole and is being installed. */
  onInstalling(f: () => void): Promise<Off>;
  /** The restart was cancelled (Quit's question answered Cancel). */
  onRestartCancelled(f: () => void): Promise<Off>;
}

/** The app's backend: the commands and events of updates.rs and windows.rs. */
const tauriBackend: UpdateBackend = {
  // The bundle's version (tauri.conf.json), the one the updater compares (Rust's `app_version` is
  // the core crate's: the same in a release, not in a test build made with --config).
  async version() {
    const { getVersion } = await import('@tauri-apps/api/app');
    return getVersion();
  },
  async check() {
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<UpdateInfo | null>('update_check');
  },
  async install() {
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke('update_install');
  },
  async restart() {
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke('update_restart');
  },
  async system() {
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<SystemUpdates>('update_system');
  },
  async onAvailable(f) {
    const { listen } = await import('@tauri-apps/api/event');
    return listen<UpdateInfo>('update-available', (e) => f(e.payload));
  },
  async onMenuCheck(f) {
    const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
    return getCurrentWebviewWindow().listen('menu-check-updates', () => f());
  },
  async onProgress(f) {
    const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
    return getCurrentWebviewWindow().listen<UpdateProgress>('update-progress', (e) => f(e.payload));
  },
  async onInstalling(f) {
    const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
    return getCurrentWebviewWindow().listen('update-installing', () => f());
  },
  async onRestartCancelled(f) {
    const { listen } = await import('@tauri-apps/api/event');
    return listen('restart-cancelled', () => f());
  },
};

export class UpdateStore {
  step = $state<UpdateStep>({ kind: 'closed' });
  /** The new version the daily check found, for the title bar's chip: null once the dialog
   *  installs it or the user puts it off (Later), until the next launch's check finds it again. */
  offered = $state<UpdateInfo | null>(null);
  /** Which check is current: one closed (Cancel, Escape) or overtaken is ignored when it ends. */
  private checkId = 0;

  constructor(private backend: UpdateBackend = tauriBackend) {}

  /** The update is on its way in: the dialog cannot be closed. */
  get busy(): boolean {
    const k = this.step.kind;
    return k === 'downloading' || k === 'installing' || k === 'restarting';
  }

  /** Skein › Check for Updates…: ask now. While an update installs, the dialog stays as it is. */
  async check(): Promise<void> {
    if (this.busy) return;
    const id = ++this.checkId;
    this.step = { kind: 'checking' };
    try {
      const info = await this.backend.check();
      if (id !== this.checkId || this.step.kind !== 'checking') return;
      if (info) {
        this.step = { kind: 'available', info };
      } else {
        const version = await this.backend.version().catch(() => '');
        if (id !== this.checkId || this.step.kind !== 'checking') return;
        this.step = { kind: 'latest', version };
      }
    } catch (e) {
      if (id !== this.checkId || this.step.kind !== 'checking') return;
      this.step = { kind: 'error', title: 'Skein could not check for updates.', message: messageOf(e) };
    }
  }

  /** The chip: the dialog with the update it offers, without a new check. */
  showOffered(): void {
    if (this.busy || !this.offered) return;
    this.step = { kind: 'available', info: this.offered };
  }

  /** Later, OK, Cancel or Escape. Later puts the offered update off, so its chip goes too. */
  close(): void {
    if (this.busy) return;
    // One the system installs (Linux) keeps its chip: it is there until Skein is closed.
    if (this.step.kind === 'available' && !this.step.info.waits) this.offered = null;
    this.step = { kind: 'closed' };
  }

  /** Install and Restart. */
  async install(): Promise<void> {
    if (this.step.kind !== 'available' || this.step.info.waits) return;
    const info = this.step.info;
    this.offered = null;
    this.step = { kind: 'downloading', info, downloaded: 0, total: null };
    try {
      await this.backend.install();
    } catch (e) {
      this.step = { kind: 'error', title: `Skein ${info.version} could not be installed.`, message: messageOf(e) };
      return;
    }
    // The dialog steps aside while Quit's question may be asked (in the app's own dialog).
    this.step = { kind: 'restarting', info };
    try {
      await this.backend.restart();
    } catch {
      this.step = { kind: 'installed', info };
    }
  }

  /** `update-progress`. */
  progress(downloaded: number, total: number | null): void {
    if (this.step.kind === 'downloading') this.step = { ...this.step, downloaded, total };
  }

  /** `update-installing`: the download is complete. */
  installing(): void {
    if (this.step.kind === 'downloading') this.step = { kind: 'installing', info: this.step.info };
  }

  /** `restart-cancelled`: Quit's question was answered Cancel. */
  restartCancelled(): void {
    if (this.step.kind === 'restarting') this.step = { kind: 'installed', info: this.step.info };
  }

  /** `update-available`: the daily check found a new version. */
  available(info: UpdateInfo): void {
    this.offered = info;
  }

  /** Hear the backend; returns what stops it. */
  async listen(): Promise<Off> {
    const b = this.backend;
    const offs = [
      await b.onAvailable((info) => this.available(info)),
      await b.onMenuCheck(() => void this.check()),
      await b.onProgress((p) => this.progress(p.downloaded, p.total)),
      await b.onInstalling(() => this.installing()),
      await b.onRestartCancelled(() => this.restartCancelled()),
    ];
    // Linux: a window that opens asks once; the backend tells it again every ten minutes.
    void b.system().then((s) => { if (s?.update) this.available(s.update); }).catch(() => {});
    return () => offs.forEach((off) => off());
  }
}

/** One per window. */
export const updates = new UpdateStore();
