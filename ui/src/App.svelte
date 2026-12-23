<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Icon from '$lib/Icon.svelte';
  import TerminalPane from '$lib/TerminalPane.svelte';
  import { modKey, platform } from '$lib/platform';
  import { matchShortcut, type Action } from '$lib/shortcuts';
  import { linesToConfirm, preview } from '$lib/paste';
  import { broadcastTargets, handedOffSessions, tabs, type PaneRef, type Tab, type TabKind } from '$lib/tabs.svelte';
  import { parse as parseWorkspace, serialize as serializeWorkspace, WORKSPACE_KEY, type SavedTab } from '$lib/workspace';
  import { LAYOUTS, layoutOf, restorePanes, serializePanes, type Hit, type LayoutName, type Rect, type Side } from '@krosis/theme-kit';
  import HostList from '$lib/HostList.svelte';
  import HostInfo from '$lib/HostInfo.svelte';
  import Palette from '$lib/Palette.svelte';
  import { duration, noticeText, type Notice } from '$lib/notices';
  import TitleStatus from '$lib/TitleStatus.svelte';
  import UpdateDialog from '$lib/UpdateDialog.svelte';
  import { updates } from '$lib/updates.svelte';
  import { counts, sshCommand, whoOf, type BarMenu } from '$lib/titleBar';
  import { fireText, type Fire } from '$lib/triggers';
  import FilesPanel from '$lib/FilesPanel.svelte';
  import FilesTab from '$lib/FilesTab.svelte';
  import LogsPanel from '$lib/LogsPanel.svelte';
  import ReplayTab from '$lib/ReplayTab.svelte';
  import { clock, dayLabel, hostFolder, type LogSession } from '$lib/logs';
  import MacroPanel from '$lib/MacroPanel.svelte';
  import { requestMacroOpen } from '$lib/macroOpen';
  import type { Snippet } from '$lib/snippets';
  import { shellQuote } from '$lib/files';
  import { DEBUG_LEVELS } from '$lib/debuglog';
  import TunnelEditor from '$lib/TunnelEditor.svelte';
  import { addressOf, isOn, tunnels, waitWords, type TunnelData, type TunnelInfo } from '$lib/tunnels.svelte';
  import PaneMenu from './lib/PaneMenu.svelte';
  import { withAll, type MenuItem } from './lib/sidebarFold';
  import { menuPath, underHome, type LocalPaths } from './lib/localPaths';
  import HostEditor from '$lib/HostEditor.svelte';
  import SyncReview from '$lib/SyncReview.svelte';
  import SplitPicker from '$lib/SplitPicker.svelte';
  import { confirmAction, setAsker, type Question as DialogQuestion } from '$lib/dialog';
  import type { Command } from '$lib/palette';
  import { appMenu } from '$lib/appMenu';
  import { hosts, NO_FOLDER, routeLine, runsHere, type FtpParams, type Host, type Kind } from '$lib/hosts.svelte';
  import { paintInterface, setMode, ui, watchInterface } from '$lib/interface.svelte';
  import { watchCustomSchemes } from '$lib/customSchemes.svelte';
  import { layoutMove } from '$lib/motion.svelte';
  import { AppMenu, beginDrag, drag as kitDrag, fadeMotion, heightMotion, Segmented, SplitButton, SplitView, TabRow, WindowButtons, type DragSource, type Verdict } from '@krosis/theme-kit/svelte';
  import type { InterfaceMode } from '@krosis/theme-kit';
  import { listTabs, needsConfirm, withCwd, type ControlRun } from '$lib/control';
  import type { Macro } from '$lib/macros';
  import { isAdopt, windowInit, workspaceKey, type Adopt } from '$lib/window';
  import { hitTest } from '@krosis/theme-kit';

  const os = platform(navigator.userAgent);
  const mod = modKey(os);
  // Menus show ⌘D and ⌘⇧D (SKEIN-10: 1Password takes ⌘\ on the owner's Mac); ⌘\ works too.
  const rightKey = `${mod}D`;
  const downKey = os === 'mac' ? '⌘⇧D' : 'Ctrl+Shift+-';
  // The split button's layouts, also in the palette (theme-kit TK9).
  const LAYOUT_NAMES: LayoutName[] = ['single', 'cols2', 'cols3', 'rows2', 'grid', 'mainRight', 'mainBelow'];
  const LAYOUT_LABELS: Record<LayoutName, string> = {
    single: 'single pane',
    cols2: 'two columns',
    cols3: 'three columns',
    rows2: 'two rows',
    grid: 'grid 2 × 2',
    mainRight: 'main and two on the right',
    mainBelow: 'main and two below',
  };

  let version = $state('');
  onMount(async () => {
    try {
      version = await invoke<string>('app_version');
    } catch {
      version = ''; // outside Tauri (a plain browser): no backend to ask
    }
    restoreWorkspace();
    void hosts.load();
    void hosts.watch();
    // The at-start tunnels (SKEIN-29) once this window can ask for their logins.
    void watchPrompts().then(() => tunnels.launch());
    void watchControl();
    void watchReceived();
    void guardClose();
    void watchQuit();
    void answerRecent();
    setAsker(ask);
    // Updates (SKEIN-57): Check for Updates…, the daily check's chip, the download's progress.
    try {
      await updates.listen();
      if (windowInit().check_updates) void updates.check();
    } catch {
      /* outside Tauri */
    }
  });

  // Per-viewer conveniences, kept in the browser's storage (may be unavailable).
  function stored(key: string, fallback: string): string {
    try {
      return localStorage.getItem(key) ?? fallback;
    } catch {
      return fallback;
    }
  }
  function store(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* private window, blocked storage: not kept */
    }
  }

  // ---------------------------------------------------------------------------
  // Host list (⌘B) and host details
  // ---------------------------------------------------------------------------
  let hostsOpen = $state(stored('skein.hostsOpen', '1') === '1');
  let infoHost = $state<Host | null>(null);
  /** The ssh config editor: `{ host: null }` adds a host. */
  let editing = $state<{ host: Host | null; kind?: Kind; folder?: string | null } | null>(null);
  /** The sync's review sheet (SKEIN-40). */
  let reviewOpen = $state(false);

  /** The host list's + (SKEIN-40, docs/connections/PLAN.md "Interface"): always shown. */
  function addMenuItems(): MenuItem[] {
    const review = hosts.list.review?.length ?? 0;
    return [
      { label: 'New SSH Host…', run: () => (editing = { host: null }) },
      // The other kinds (SKEIN-46), always kept in Skein.
      { label: 'New mosh Host…', run: () => (editing = { host: null, kind: 'mosh' }) },
      { label: 'New Local Shell…', run: () => (editing = { host: null, kind: 'local' }) },
      { label: 'New Command…', run: () => (editing = { host: null, kind: 'command' }) },
      // A file host (SKEIN-41): opens as a Files tab.
      { label: 'New FTP Host…', run: () => (editing = { host: null, kind: 'ftp' }) },
      { label: 'New Folder…', rule: true, run: () => void newFolder() },
      { label: 'Quick Connect…', hint: `${mod}K`, run: () => openConnect() },
      ...(review ? [{ label: `Review Changes (${review})…`, rule: true, run: () => (reviewOpen = true) }] : []),
      {
        label: 'Sync with ~/.ssh/config Now',
        rule: !review,
        run: () => void invoke('store_sync_now').catch((e) => console.error('store_sync_now failed:', e)),
      },
      { label: 'Connections Settings…', run: () => openSettings('connections') },
    ];
  }

  // ----- Folders (SKEIN-62): kept in Skein, `~/.ssh/config` never written -----

  let hostList: HostList | undefined = $state();

  /** Asks for a folder's name until `use` takes it (its error is shown) or the user cancels. */
  async function askFolder(title: string, text: string, ok: string, value: string, use: (name: string) => Promise<unknown>) {
    for (let said = text; ; ) {
      const name = await ask({ title, text: said, input: true, value, ok });
      if (name === null) return;
      try {
        return await use(name);
      } catch (e) {
        said = e instanceof Error ? e.message : String(e);
        value = name;
      }
    }
  }
  const newFolder = () => askFolder('New Folder', 'It stays in the list while it is empty.', 'Create', '', (name) => invoke('folder_create', { name }));
  function moveHost(h: Host, folder: string | null) {
    void hosts.move(h, folder).catch((e) => say(`${h.alias} was not moved: ${e}`));
  }
  /** Move to Folder ▸: the folders, the one it is in marked. */
  function moveItems(h: Host): MenuItem[] {
    const names = hosts.folderNames();
    const row = (label: string, folder: string | null): MenuItem => ({
      label: `${h.group === folder ? '✓ ' : ''}${label}`,
      disabled: h.group === folder,
      run: () => moveHost(h, folder),
    });
    return [
      row('None', null),
      ...names.map((n, i) => ({ ...row(n, n), rule: i === 0 })),
      {
        label: 'New Folder…',
        rule: true,
        run: () =>
          void askFolder(`Move ${h.title ?? h.alias} to a New Folder`, 'The name of the folder.', 'Move', '', async (name) => {
            await invoke('folder_create', { name });
            await hosts.move(h, name.trim());
          }),
      },
      ...(h.moved
        ? [{ label: 'Follow the SSH Config', rule: true, run: () => void invoke('conn_follow', { id: h.id }).catch((e) => say(`${h.alias} was not moved: ${e}`)) }]
        : []),
    ];
  }
  /** A folder heading's own entries, or (null) the space's under the list. */
  function folderItems(name: string | null): MenuItem[] {
    const make = { label: 'New Folder…', run: () => void newFolder() };
    if (name === null) return [make];
    const here = { label: 'New Host Here…', rule: true, run: () => (editing = { host: null, folder: name === NO_FOLDER ? null : name }) };
    if (name === NO_FOLDER) return [here, make];
    const count = hosts.list.hosts.filter((h) => h.group === name).length;
    return [
      here,
      make,
      {
        label: 'Rename Folder…',
        rule: true,
        run: () =>
          void askFolder(`Rename “${name}”`, 'In Skein only: headings in ~/.ssh/config stay as they are.', 'Rename', name, async (to) => {
            const now = await invoke<string>('folder_rename', { name, to });
            hostList?.folderRenamed(name, now);
          }),
      },
      {
        label: count ? 'Delete Folder…' : 'Delete Folder',
        run: async () => {
          const [what, them] = count === 1 ? ['Its host moves', 'it'] : [`Its ${count} hosts move`, 'them'];
          if (count && (await ask({ title: `Delete the folder “${name}”?`, text: `${what} to “${NO_FOLDER}”. No host is deleted, and ~/.ssh/config stays as it is. The folder’s own settings (warning, look, macros) no longer apply to ${them}.`, input: false, ok: 'Delete Folder' })) === null) return;
          await invoke('folder_delete', { name }).catch((e) => say(`Not deleted: ${e}`));
        },
      },
    ];
  }

  function toggleHosts() {
    layoutMove('base'); // the terminals measure once the list has slid (STYLE.md, Motion)
    hostsOpen = !hostsOpen;
    store('skein.hostsOpen', hostsOpen ? '1' : '0');
  }

  /** Sessions open now, for the host list's status line. */
  const runningSessions = $derived(tabs.tabs.filter((t) => t.state === 'running').length);

  const openCounts = $derived.by(() => {
    const counts: Record<string, number> = {};
    for (const t of tabs.tabs) if (t.target && t.state !== 'idle') counts[t.target] = (counts[t.target] ?? 0) + 1;
    return counts;
  });

  /** How a Files tab reaches its host (SKEIN-41): ftp or ftps for a file host or a typed
   *  ftp:// / ftps://, sftp for the others. */
  function filesVia(target: string | null): 'ftp' | 'ftps' | 'sftp' {
    const typed = /^(ftps?):\/\//i.exec(target ?? '');
    if (typed) return typed[1].toLowerCase() as 'ftp' | 'ftps';
    const h = target ? hosts.find(target) : undefined;
    if (h?.kind === 'ftp') return (h.params as FtpParams | null)?.tls === 'none' ? 'ftp' : 'ftps';
    return 'sftp';
  }

  /** A plain (unencrypted) FTP target: a saved FTP host without TLS, or a typed ftp:// (SKEIN-41). */
  function plainFtp(target: string | null): boolean {
    return filesVia(target) === 'ftp';
  }

  /** A Files tab (SKEIN-41): the host's files in a pane tab of their own, no terminal (an account
   *  with no shell, or browsing alone). */
  function openFilesTab(target: string) {
    const h = hosts.find(target);
    tabs.open('files', target, `${h?.title ?? target} · Files`, h?.tabColor ?? null);
  }

  function connectHost(h: Host, side: Side | null = null) {
    // A file host (FTP, SKEIN-41) opens a Files tab.
    if (h.kind === 'ftp') return openFilesTab(h.alias);
    // A local shell profile or a command (SKEIN-46) opens as a local tab running it.
    if (runsHere(h.kind)) return openSession('local', h.alias, h.title ?? h.alias, h.tabColor, side);
    openSession('ssh', h.alias, h.alias, h.tabColor, side);
  }

  // ----- Debug mode (SKEIN-17, DESIGN §11): ssh's -v…, a connection of its own, its output in a
  // panel under the terminal. Started from a host's right-click menu or ⌘K (owner, 2026-12-13).
  let debugAsk = $state<{ target: string; level: number; error: string } | null>(null);
  let debugFocus: HTMLInputElement | undefined = $state();
  function askDebug(target: string) {
    connectOpen = false;
    hostMenu = null;
    debugAsk = { target, level: 1, error: '' };
    void tick().then(() => debugFocus?.focus());
  }
  function connectDebug() {
    const a = debugAsk;
    if (!a) return;
    const target = a.target.trim();
    if (!target || /\s/.test(target) || target.startsWith('-')) {
      a.error = 'A host: an alias, or user@host:port.';
      return;
    }
    debugAsk = null;
    const h = hosts.list.hosts.find((x) => x.alias === target);
    const t = tabs.open('ssh', target, target, h?.tabColor ?? null, { pane: tabs.focus });
    t.debug = a.level;
  }
  function closeDebugAsk() {
    debugAsk = null;
    focusTerminal();
  }

  // ---------------------------------------------------------------------------
  // Interface: system, dark or light, and the accent (theme-kit TK3: hosts.toml [app], set in
  // Settings › Appearance or the palette). The terminal colours follow it unless a host fixes them.
  $effect(() => paintInterface());
  onMount(() => watchInterface());
  // The user's own colour schemes (TK5): read now, and again when Settings saves or deletes one.
  onMount(() => {
    const un = watchCustomSchemes();
    return () => void un.then((f) => f());
  });

  // ----- Notices (SKEIN-27): an OS notification when a background tab's command ends -----
  async function osNotify(t: Tab, n: Notice) {
    try {
      const { isPermissionGranted, requestPermission, sendNotification } = await import('@tauri-apps/plugin-notification');
      let ok = await isPermissionGranted();
      if (!ok) ok = (await requestPermission()) === 'granted';
      if (!ok) return;
      sendNotification({ title: `${t.title} · ${noticeText(n)}`, body: n.command || t.title });
    } catch (e) {
      console.warn(`notification: ${e}`);
    }
  }
  /** A highlight trigger asks for an OS notification: "host · rule", the line under it. */
  async function triggerNotify(t: Tab, f: Fire) {
    try {
      const { isPermissionGranted, requestPermission, sendNotification } = await import('@tauri-apps/plugin-notification');
      let ok = await isPermissionGranted();
      if (!ok) ok = (await requestPermission()) === 'granted';
      if (!ok) return;
      sendNotification(fireText(t.title, f));
    } catch (e) {
      console.warn(`notification: ${e}`);
    }
  }
  /** "Notify When Done" for a tab: over its host's setting until the tab closes. */
  function toggleNotify(key: number) {
    const t = tabs.byKey(key);
    if (t) t.notify = t.notify ? undefined : true;
  }

  // ----- Beside the terminals, on the right: the Files panel (SKEIN-24), the macro list
  // (SKEIN-30, once "Snippets") or the session logs (SKEIN-53), one at a time. Files and Logs
  // open from the toolbar, the list from the button at the right of a pane's macro bar; each
  // from a shortcut and the palette (owner, 2026-12-17: no switch in the panel's header, no
  // second toolbar button for macros) -----
  const SIDE_PANEL = 'skein.sidePanel';
  type SidePanel = 'files' | 'macros' | 'logs';
  let sidePanel = $state<SidePanel | null>(readSidePanel());
  const filesOpen = $derived(sidePanel === 'files');
  const macrosOpen = $derived(sidePanel === 'macros');
  const logsOpen = $derived(sidePanel === 'logs');
  function readSidePanel(): SidePanel | null {
    try {
      const v = localStorage.getItem(SIDE_PANEL);
      if (v === 'files' || v === 'macros' || v === 'logs') return v;
      if (v === 'snippets') return 'macros'; // before 2026-12-17
      // Before SKEIN-30 only Files had the place.
      return localStorage.getItem('skein.filesOpen') === '1' ? 'files' : null;
    } catch {
      return null;
    }
  }
  function showSide(panel: SidePanel | null) {
    sidePanel = panel;
    try {
      localStorage.setItem(SIDE_PANEL, panel ?? '');
    } catch {
      /* not kept */
    }
    if (!panel) void tick().then(focusTerminal);
  }
  function toggleFiles(open: boolean) {
    showSide(open ? 'files' : sidePanel === 'files' ? null : sidePanel);
  }
  function toggleMacroList(open: boolean) {
    showSide(open ? 'macros' : sidePanel === 'macros' ? null : sidePanel);
  }
  function toggleLogs(open: boolean) {
    showSide(open ? 'logs' : sidePanel === 'logs' ? null : sidePanel);
  }
  /** The host folder the Logs panel starts on: the focused tab's log's, else its host's. */
  const logsHost = $derived.by(() => {
    const t = tabs.current;
    if (!t) return null;
    const folder = hostFolder(t.logPath);
    if (folder) return folder;
    if (t.kind === 'local') return t.target || 'local';
    return t.target?.replace(/^.*@/, '').replace(/:\d+$/, '') || null;
  });
  /** A session's replay (SKEIN-53) in a tab of the focused pane; the same session's tab again
   *  if one is open. */
  function openReplay(s: LogSession) {
    const open = tabs.tabs.find((t) => t.kind === 'replay' && t.replay?.host === s.host && t.replay.stem === s.stem && tabs.paneOf(t.key) !== null);
    if (open) {
      tabs.focusTab(open.key);
      return;
    }
    const day = dayLabel(s.started, Date.now());
    const t = tabs.open('replay', s.host, `${s.tab} · ${day === 'Today' ? '' : `${day} `}${clock(s.started)}`, hosts.find(s.host)?.tabColor ?? null);
    t.replay = { host: s.host, stem: s.stem };
  }
  /** The list button on a pane's macro bar: the list is the focused tab's, so a press in another
   *  pane focuses that one (the list follows it) rather than closing the list. */
  function macroListFrom(key: number) {
    if (macrosOpen && tabs.current?.key !== key) tabs.focusTab(key);
    else toggleMacroList(!macrosOpen);
  }
  /** A click in the macro list: as ⌘K runs a macro (every broadcast tab that has it). */
  function runSnippet(name: string) {
    if (!runMacroEverywhere(name) && tabs.current) panes[tabs.current.key]?.runMacroNamed(name);
    focusTerminal();
  }
  async function typeSnippet(s: Snippet): Promise<string | null> {
    const pane = tabs.current ? panes[tabs.current.key] : undefined;
    if (!pane) return 'There is no tab to type into.';
    return pane.typeMacro(s.macro);
  }
  /** A click on an alias in the macro list (SKEIN-49): its text typed into the focused tab. */
  function typeAliasText(text: string): string | null {
    const pane = tabs.current ? panes[tabs.current.key] : undefined;
    if (!pane) return 'There is no tab to type into.';
    return pane.typeText(text);
  }
  /** Settings › Macros on a macro, or on a new draft (Save Selection as Macro, a recording). */
  function editMacro(req: Parameters<typeof requestMacroOpen>[0]) {
    void requestMacroOpen(req).catch((e) => console.error('open the macro failed:', e));
  }
  /** Save Selection as Macro (SKEIN-30): a draft with one `send` step, the selection's lines
   *  joined by Enter. Applies to this tab's host when it is an ssh tab. */
  function selectionAsMacro(key: number, text: string) {
    const t = tabs.byKey(key);
    const lines = text.replace(/\r\n?/g, '\n').replace(/\n+$/, '');
    if (!lines) return;
    const first = lines.split('\n')[0].trim().split(/\s+/).slice(0, 2).join(' ');
    editMacro({
      draft: {
        name: first || 'selection',
        bar: false,
        steps: [{ send: `${lines.replaceAll('\n', '\r')}\r` }],
        ...(t?.kind === 'ssh' && t.target ? { hosts: [t.target] } : {}),
      },
    });
  }
  /** cd here: typed into the focused terminal, without Enter (the user runs it). */
  function cdHere(path: string) {
    const t = tabs.current;
    if (!t) return;
    void panes[t.key]?.pasteText(`cd ${shellQuote(path)}`);
    void tick().then(focusTerminal);
  }

  // ----- Tunnels (SKEIN-23): the sidebar's section, their menu, the editor, ⌘K -----
  onMount(() => {
    const un = tunnels.watch();
    return () => void un.then((f) => f());
  });
  let tunnelMenu = $state<{ t: TunnelInfo; x: number; y: number } | null>(null);
  /** The editor: the tunnel edited (null: a new one), and a new one's host. */
  let tunnelEdit = $state<{ old: TunnelData | null; host: string } | null>(null);
  function editTunnel(old: TunnelData | null, host = '') {
    hostMenu = null;
    tunnelMenu = null;
    connectOpen = false;
    tunnelEdit = { old, host };
  }
  function tunnelRun(t: TunnelInfo, go: boolean) {
    void (go ? tunnels.start(t) : tunnels.stop(t)).catch((e) => say(`Tunnel ${t.name}: ${e}`));
  }
  function tunnelMenuItems(t: TunnelInfo) {
    const on = isOn(t);
    const address = addressOf(t);
    return withAll([
      { label: on ? 'Stop' : 'Start', run: () => tunnelRun(t, !on) },
      ...(address ? [{ label: `Copy Address (${address})`, run: () => void clipboardWrite(address) }] : []),
      { label: 'Edit…', rule: true, disabled: on, run: () => editTunnel(t) },
      {
        label: 'Delete…',
        run: () =>
          void ask({ title: `Delete the tunnel “${t.name}”?`, text: `${t.describe}, through ${t.host}.${on ? ' It is stopped first.' : ''}`, input: false, ok: 'Delete' }).then(
            (yes) => {
              if (yes !== null) void tunnels.remove(t).catch((e) => say(`Not deleted: ${e}`));
            },
          ),
      },
    ]);
  }
  function setTheme(t: InterfaceMode) {
    void setMode(t).catch((e) => console.warn(`appearance: ${e}`));
  }

  /** Gives the keys back to the current tab's terminal, unless Settings covers it: keys must
   *  never reach a shell the user cannot see (Mac re-check of 2a9c848: typing after a Settings
   *  dialog ran in the hidden shell and went into its log). */
  function focusTerminal() {
    if (!tabs.current) return;
    panes[tabs.current.key]?.focus();
  }

  /** After a dialog: back to what had the focus before it, if still on screen; else the terminal. */
  function restoreFocus(prev: Element | null) {
    const usable = prev instanceof HTMLElement && prev.isConnected && prev !== document.body && !prev.closest('.xterm');
    if (usable) prev.focus();
    else focusTerminal();
  }

  /** Each tab's terminal pane, by tab key. */
  const panes: Record<number, TerminalPane | undefined> = $state({});

  // ---------------------------------------------------------------------------
  // Macro bar (the ⚡ icon): shown under every tab, or hidden
  // ---------------------------------------------------------------------------
  let macroBar = $state(stored('skein.macroBar', '0') === '1');
  function toggleMacroBar() {
    macroBar = !macroBar;
    store('skein.macroBar', macroBar ? '1' : '0');
    // Keys go back to the terminal, not to the icon (Mac check: Enter toggled the bar again).
    focusTerminal();
  }
  // ---------------------------------------------------------------------------
  // Workspace restore (DESIGN §11): the tabs reopen at start
  // ---------------------------------------------------------------------------
  let restored = false;
  /** This window's workspace (SKEIN-19: each window its own; the first keeps the old key). */
  const wsKey = workspaceKey(WORKSPACE_KEY);
  function restoreWorkspace() {
    // A new window starts fresh: a local shell, or the tab it was opened for.
    const init = windowInit();
    const w = init.fresh ? null : parseWorkspace(stored(wsKey, ''));
    const model = w
      ? restorePanes<PaneRef, SavedTab>(w, (t) => {
          const tab = tabs.restored(t.kind, t.target, t.title, t.target ? (hosts.find(t.target)?.tabColor ?? null) : null);
          tab.deferred = true;
          tab.state = 'idle';
          return { id: String(tab.key) };
        })
      : null;
    if (model) tabs.restore(model);
    else if (isAdopt(init.adopt)) adopt(init.adopt);
    else newLocalTab();
    restored = true;
  }
  /** Opens a session handed over by another window (Copy to New Window, a dropped tab). */
  function adopt(a: Adopt, where: Parameters<typeof tabs.open>[4] = {}) {
    const t = tabs.open(a.session.kind, a.session.target, a.session.title, a.session.color, where);
    // A live session: attached by its pane, not opened again; it keeps its title.
    if (a.kind === 'move') {
      t.adopted = { sessionId: a.sessionId, screen: a.screen, logPath: a.logPath, logError: a.logError, user: a.user, debugPath: a.debugPath ?? null, route: a.route };
      if (a.debug) t.debug = a.debug;
      t.title = a.session.title;
    }
  }
  /** A tab dropped on this window from another: placed where the pointer let go. */
  async function watchReceived() {
    try {
      const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
      await getCurrentWebviewWindow().listen<{ adopt: unknown; x: number; y: number }>('tab-received', ({ payload }) => {
        if (!isAdopt(payload.adopt)) return;
        const hit = hitTest(document, payload.x, payload.y);
        if (!hit) adopt(payload.adopt);
        else if (hit.zone === 'row') adopt(payload.adopt, { pane: hit.paneId, index: hit.index });
        else if (hit.zone === 'centre') adopt(payload.adopt, { pane: hit.paneId });
        else adopt(payload.adopt, { pane: hit.paneId, side: hit.zone });
        void tick().then(focusTerminal);
      });
    } catch {
      /* outside Tauri */
    }
  }
  /** Closing a window with several connected sessions asks first (SKEIN-19, as Close Others);
   *  a window emptied by moving its tabs away closes without a word. */
  async function guardClose() {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      await getCurrentWindow().onCloseRequested(async (event) => {
        const open = tabs.tabs.filter((t) => t.state === 'running' || t.state === 'starting');
        if (open.length < 2) return;
        const ok = await confirmAction(`Close this window and its ${open.length} terminals?`, open.map((t) => t.title).join(', '), 'Close');
        if (!ok) event.preventDefault();
      });
    } catch {
      /* outside Tauri */
    }
  }
  /** This window's connected terminals, kept current in Rust: Quit asks once for every window's
   *  (SKEIN-19 step 10; `windows::request_quit`). */
  let reported = '';
  $effect(() => {
    const titles = tabs.tabs.filter((t) => t.state === 'running' || t.state === 'starting').map((t) => t.title);
    const key = JSON.stringify(titles);
    if (key === reported) return;
    reported = key;
    void invoke('window_sessions', { titles }).catch(() => {});
  });
  /** Quit with several connected terminals in all: the one question, asked here (the current
   *  window); Rust quits on the answer. Install and Restart (SKEIN-57) asks the same way. */
  async function watchQuit() {
    try {
      const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
      const w = getCurrentWebviewWindow();
      await w.listen<string[]>('quit-requested', async ({ payload }) => {
        const ok = await confirmAction(`Quit Skein and its ${payload.length} terminals?`, payload.join(', '), 'Quit');
        void invoke(ok ? 'quit_confirm' : 'quit_cancel').catch(() => {});
      });
      await w.listen<string[]>('restart-requested', async ({ payload }) => {
        const ok = await confirmAction(`Restart Skein and close its ${payload.length} terminals?`, payload.join(', '), 'Restart');
        void invoke(ok ? 'quit_confirm' : 'quit_cancel').catch(() => {});
      });
    } catch {
      /* outside Tauri */
    }
  }
  /** A new window (⌘N, ⌘⇧N, the palette), or one opened for a tab. */
  function newWindow(a?: Adopt) {
    void invoke('window_new', { adopt: a ?? null }).catch((e) => say(`Could not open a window: ${e}`));
  }
  /** Hands a live session to another window (Move to New Window, a tab dragged out; SKEIN-19):
   *  its output is held, it is sent with its screen and scrollback, and this tab goes only once
   *  the other window says it has it. Without that within 10 s the session stays here. It never
   *  reconnects. */
  async function handOver(key: number, send: (a: Adopt) => Promise<unknown>) {
    const t = tabs.byKey(key);
    const pane = panes[key];
    if (!t || !pane || t.kind === 'files' || t.kind === 'replay' || t.sessionId === null || t.state !== 'running') {
      say('Only a connected session can move: Copy to New Window opens a new one.');
      return;
    }
    const id = t.sessionId;
    const { screen, user } = pane.handOver();
    const a: Adopt = {
      kind: 'move',
      session: { kind: t.kind, target: t.target, title: t.title, color: t.color },
      sessionId: id,
      screen,
      logPath: t.logPath,
      logError: t.logError,
      user,
      debug: t.debug,
      debugPath: t.debugPath,
      route: t.route,
    };
    let done = false;
    let un = () => {};
    try {
      const { listen } = await import('@tauri-apps/api/event');
      un = await listen<number>('session-adopted', ({ payload }) => {
        if (payload !== id || done) return;
        done = true;
        handedOffSessions.add(id);
        t.handedOff = true;
        tabs.remove(key);
        void tick().then(focusTerminal);
      });
      await invoke('session_hold', { id });
      await send(a);
    } catch (e) {
      done = true;
      un();
      void invoke('session_release', { id }).catch(() => {});
      say(`The session could not move: ${e}`);
      return;
    }
    setTimeout(() => {
      un();
      if (done) return;
      done = true;
      void invoke('session_release', { id }).catch(() => {});
      say('The new window did not take the session: it stays here.');
    }, 10_000);
  }
  function moveToNewWindow(key: number) {
    void handOver(key, (a) => invoke('window_new', { adopt: a }));
  }
  /** A tab let go outside the window: into the window under the pointer, or a new one there. */
  function dropOutside(s: DragSource, e: PointerEvent) {
    if (s.kind !== 'tab' || covered()) return;
    // A Files tab or a replay has no session to hand over to another window (SKEIN-41, 53): it stays.
    const kind = tabs.byKey(Number(s.id))?.kind;
    if (kind === 'files' || kind === 'replay') return;
    void handOver(Number(s.id), (a) => invoke('window_drop_tab', { adopt: a, x: e.clientX, y: e.clientY }));
  }
  /** Copy to New Window: the same host (or a local shell) in a new window; this tab stays. */
  function copyToNewWindow(key: number) {
    const t = tabs.byKey(key);
    if (t && (t.kind === 'ssh' || t.kind === 'local')) newWindow({ kind: 'copy', session: { kind: t.kind, target: t.target, title: againTitle(t), color: t.color } });
  }
  $effect(() => {
    const text = serializeWorkspace(
      serializePanes(tabs.model, (r) => {
        const t = tabs.byKey(Number(r.id));
        // A replay (SKEIN-53) is not kept: it is opened again from the Logs panel.
        return t && t.kind !== 'replay' ? { kind: t.kind, target: t.target, title: t.title } : null;
      }),
    );
    if (restored) store(wsKey, text);
  });

  // ---------------------------------------------------------------------------
  // Broadcast (DESIGN §11): what is typed in one tab goes to every included tab
  // ---------------------------------------------------------------------------
  function toggleBroadcast() {
    layoutMove('base'); // the banner slides in or out and the panes move with it
    tabs.setBroadcast(!tabs.broadcast);
    focusTerminal();
  }

  function broadcastFrom(key: number, data: string) {
    for (const t of broadcastTargets(tabs.tabs, key)) panes[t.key]?.inject(data);
  }

  /** Runs a macro in the current tab, and with broadcast on in every included tab that has it.
   *  Returns true when broadcast took it. */
  function runMacroEverywhere(name: string): boolean {
    const from = tabs.current;
    if (!tabs.broadcast || !from?.inBroadcast) return false;
    panes[from.key]?.runMacroNamed(name);
    for (const t of broadcastTargets(tabs.tabs, from.key)) {
      if (panes[t.key]?.macroList().some((m) => m.name === name)) panes[t.key]?.runMacroNamed(name);
    }
    return true;
  }

  // What the banner counts: sessions, and the panes they are in.
  const broadcastCount = $derived(tabs.broadcast ? tabs.tabs.filter((t) => t.inBroadcast && t.state === 'running').length : 0);
  const broadcastPanes = $derived(
    tabs.broadcast ? tabs.panes.filter((p) => tabs.tabsOf(p).some((t) => t.inBroadcast && t.state === 'running')).length : 0,
  );

  const currentMacros = $derived(tabs.current ? (panes[tabs.current.key]?.macroList() ?? []) : []);
  const currentAliases = $derived(tabs.current ? (panes[tabs.current.key]?.aliasList() ?? []) : []);

  // ---------------------------------------------------------------------------
  // Settings (⌘,): highlighting, macros, secrets
  // ---------------------------------------------------------------------------
  // A window of its own (owner, 2026-11-20, as Kairo's): opened, or brought forward on a section.
  function openSettings(section?: string) {
    void invoke('open_settings', { section: section ?? null }).catch((e) => console.error('open_settings failed:', e));
  }
  const recentLines = () => (tabs.current ? (panes[tabs.current.key]?.recentLines(200) ?? []) : []);

  /** The settings window's rule preview asks for the current tab's last lines. */
  async function answerRecent() {
    try {
      const { listen, emitTo } = await import('@tauri-apps/api/event');
      await listen('settings-recent-request', () => void emitTo('settings', 'settings-recent', recentLines()));
    } catch {
      /* outside Tauri */
    }
  }

  const commands: Command[] = $derived([
    { id: 'settings', label: 'Settings', hint: `${mod},`, run: () => openSettings() },
    { id: 'appearance', label: 'Appearance settings: colours, fonts', run: () => openSettings('appearance') },
    { id: 'highlight', label: 'Highlight rules', run: () => openSettings('highlight') },
    { id: 'split-right', label: 'Move tab to a new pane on the right', hint: rightKey, run: () => splitKey('right') },
    { id: 'split-down', label: 'Move tab to a new pane below', hint: downKey, run: () => splitKey('down') },
    ...(tabs.current ? [{ id: 'split-with', label: 'Split with another terminal or host…', run: () => openPicker('right') }] : []),
    { id: 'even', label: 'Even pane sizes', run: () => tabs.even() },
    ...(tabs.current
      ? [{ id: 'notify', label: tabs.current.notify ? 'Stop notifying when done (this tab)' : 'Notify when done (this tab)', run: () => tabs.current && toggleNotify(tabs.current.key) }]
      : []),
    { id: 'debug', label: 'Connect with debug (ssh -v)…', run: () => askDebug(tabs.current?.kind === 'ssh' ? (tabs.current.target ?? '') : '') },
    { id: 'tunnel-new', label: 'New tunnel…', run: () => editTunnel(null, tabs.current?.kind === 'ssh' ? (tabs.current.target ?? '') : '') },
    ...(tabs.current?.kind === 'ssh' && tabs.current.target
      ? [{ id: 'files-tab', label: `Open Files of ${tabs.current.target} in a Tab`, run: () => tabs.current?.target && openFilesTab(tabs.current.target) }]
      : []),
    ...tunnels.list.map((t) => {
      const on = isOn(t);
      return { id: `tunnel:${t.host}:${t.name}`, label: `${on ? 'Stop' : 'Start'} tunnel: ${t.name} on ${t.host}`, run: () => tunnelRun(t, !on) };
    }),
    ...LAYOUT_NAMES.map((n) => ({ id: `layout:${n}`, label: `Layout: ${LAYOUT_LABELS[n]}`, run: () => applyLayoutNow(n) })),
    { id: 'broadcast', label: tabs.broadcast ? 'Stop broadcast' : 'Broadcast input to all tabs', run: () => toggleBroadcast() },
    { id: 'macro-bar', label: macroBar ? 'Hide macro bar' : 'Show macro bar', run: () => toggleMacroBar() },
    ...(tabs.current ? [{ id: 'record', label: 'Record macro in this tab', run: () => tabs.current && panes[tabs.current.key]?.startRecording() }] : []),
    { id: 'macro-list', label: macrosOpen ? 'Hide the macro list' : 'Show the macro list', hint: os === 'mac' ? '⌘⇧S' : '', run: () => toggleMacroList(!macrosOpen) },
    { id: 'logs', label: logsOpen ? 'Hide session logs' : 'Show session logs', hint: os === 'mac' ? '⌘⇧L' : '', run: () => toggleLogs(!logsOpen) },
    ...currentMacros.map((m) => ({
      id: `macro:${m.name}`,
      label: `Run macro ${m.name}`,
      run: () => {
        if (!runMacroEverywhere(m.name) && tabs.current) panes[tabs.current.key]?.runMacroNamed(m.name);
      },
    })),
    { id: 'new-window', label: 'New window', hint: `${mod}N`, run: () => newWindow() },
    { id: 'new-local', label: 'New local tab', hint: `${mod}T`, run: () => newLocalTab(), beside: (s: Side) => openSession('local', null, 'shell', null, s) },
    { id: 'hosts', label: hostsOpen ? 'Hide host list' : 'Show host list', hint: `${mod}B`, run: () => toggleHosts() },
    { id: 'theme-system', label: 'Appearance: follow the system', run: () => setTheme('system') },
    { id: 'theme-dark', label: 'Appearance: dark', run: () => setTheme('dark') },
    { id: 'theme-light', label: 'Appearance: light', run: () => setTheme('light') },
    ...(tabs.current
      ? [{ id: 'close', label: `Close ${tabs.current.title}`, hint: `${mod}W`, run: () => tabs.current && closeTab(tabs.current.key) }]
      : []),
  ]);

  // ---------------------------------------------------------------------------
  // Tabs
  // ---------------------------------------------------------------------------

  function newLocalTab() {
    tabs.open('local', null, 'shell'); // renamed after the shell (zsh, bash…) once it starts
  }

  /** Closes one session's tab (⌘W, its ×). */
  function closeTab(key: number) {
    tabs.remove(key); // the terminal's onDestroy closes its session
    void tick().then(focusTerminal);
  }

  /** Closes the other tabs of a session's pane (its menu); asks when several are connected
   *  (owner, 2026-11-30, SKEIN-9). */
  async function closeOthers(key: number) {
    const others = tabs.others(key).map((k) => tabs.byKey(k)).filter((t): t is Tab => !!t);
    const open = others.filter((t) => t.state === 'running' || t.state === 'starting');
    if (open.length > 1 && !(await confirmAction(`Close ${open.length} terminals?`, open.map((t) => t.title).join(', '), 'Close'))) return;
    const pane = tabs.paneOf(key);
    if (pane) tabs.removeMany(pane, others.map((t) => t.key));
    void tick().then(focusTerminal);
  }

  // ---------------------------------------------------------------------------
  // Panes with their own tabs (DESIGN §11, SKEIN-18; theme-kit TK9): ⌘\ right, ⌘⇧\ down (Linux:
  // Ctrl+Shift+\ and -); ⌘⌥ arrows move between panes; layouts from the split button
  // ---------------------------------------------------------------------------
  /** The height of a pane's tab row (theme-kit's --bar-height). */
  const ROW = 26;
  /** Below this a column (or row) of the window folds behind a "+N" strip (Kairo's, owner). */
  const MIN_FOLD = 260;

  /** The base title of a session opened again: the host, or "shell". */
  const againTitle = (t: Tab) => {
    if (t.kind === 'replay') return t.title.replace(/ \(\d+\)$/, '');
    if (t.kind === 'local') return t.target ? t.title : 'shell';
    return t.target?.replace(/^.*@/, '').replace(/:\d+$/, '') ?? t.title;
  };

  /** ⌘\ and ⌘⇧\: the current tab to a new pane on that side; a pane's only tab opens its host
   *  again beside it (owner, 2026-12-13). */
  function splitKey(side: 'right' | 'down') {
    const cur = tabs.current;
    if (!cur) return;
    const pane = tabs.focus;
    const alone = tabs.tabsOf(pane).length === 1;
    if (!hasRoom(pane, side, alone ? undefined : cur.key)) return void tick().then(focusTerminal);
    if (alone) {
      const t = tabs.open(cur.kind, cur.target, againTitle(cur), cur.color, { pane, side });
      if (cur.replay) t.replay = { ...cur.replay }; // the same session's replay (SKEIN-53)
    } else tabs.splitOut(cur.key, pane, side);
    void tick().then(focusTerminal);
  }

  function applyLayoutNow(name: LayoutName) {
    tabs.layout(name);
    void tick().then(focusTerminal);
  }

  // ---------------------------------------------------------------------------
  // Different sessions side by side (SKEIN-9): the split picker, ⌘Enter in the palette, dragging
  // ---------------------------------------------------------------------------
  /** A short message over the terminal, gone by itself. */
  let notice = $state('');
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  function say(text: string) {
    notice = text;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = ''), 4000);
  }

  const areaSize = () => ({ w: areaEl?.clientWidth ?? 0, h: areaEl?.clientHeight ?? 0 });
  /** Whether a new pane fits beside `pane` (with `moving`: that session's tab moving there);
   *  says so when it does not. */
  function hasRoom(pane: string, side: Side, moving?: number): boolean {
    if (tabs.room(pane, side, areaSize(), moving)) return true;
    say('No room for another pane there.');
    return false;
  }

  /** A new session: a tab of a pane (the focused one unless told), or a new pane beside it. */
  function openSession(kind: TabKind, target: string | null, title: string, color: string | null, side: Side | null, pane = tabs.focus, replay?: Tab['replay']) {
    if (side && !hasRoom(pane, side)) return void tick().then(focusTerminal);
    const t = side ? tabs.open(kind, target, title, color, { pane, side }) : tabs.open(kind, target, title, color, { pane });
    if (replay) t.replay = { ...replay }; // the same session's replay (SKEIN-53)
  }

  /** An open terminal moved into a new pane beside `pane` (the picker's "move here"). */
  function movePane(key: number, pane: string, side: Side) {
    if (hasRoom(pane, side, key)) tabs.splitOut(key, pane, side);
    void tick().then(focusTerminal);
  }

  /** What the picker was opened for: the pane, and its session for "X again". Null: closed. */
  let picker = $state<{ pane: string; key: number } | null>(null);
  let pickerSide = $state<'right' | 'down'>('right');
  const pickerTab = $derived(picker ? tabs.byKey(picker.key) : undefined);
  const pickerOpen = $derived(picker ? tabs.tabs.filter((t) => t.key !== picker!.key) : []);
  function openPicker(side: 'right' | 'down') {
    if (!tabs.current) return;
    connectOpen = false;
    pickerSide = side;
    picker = { pane: tabs.focus, key: tabs.current.key };
  }
  function closePicker(refocus: boolean) {
    picker = null;
    if (refocus) focusTerminal();
  }
  /** Runs a picker choice for the pane it was opened on. */
  function pick(run: (pane: string, side: Side) => void) {
    if (picker) run(picker.pane, pickerSide);
  }

  /** Something covers the terminals: a drop there would be blind. */
  const covered = () => !!(login || question || pasteAsk || runSheet || editing || infoHost);

  /** A host from the list starts a drag (theme-kit's, as a tab's; Ctrl+click is the menu). */
  function dragHost(e: PointerEvent, h: Host | null) {
    if (os === 'mac' && e.ctrlKey) return;
    beginDrag(e, { kind: 'host', id: h?.alias ?? '', label: h ? (h.title ?? h.alias) : 'Local shell', colour: h?.tabColor ?? null, data: h });
  }

  const sideWords: Record<Side, string> = { left: 'New pane on the left', right: 'New pane on the right', up: 'New pane above', down: 'New pane below' };

  /** Whether a place under a dragged tab or host takes it, and what it would do. */
  function checkDrop(s: DragSource, hit: Hit): Verdict | null {
    if (covered()) return null;
    if (s.kind === 'tab') {
      const key = Number(s.id);
      const from = tabs.paneOf(key);
      const alone = from === hit.paneId && tabs.tabsOf(hit.paneId).length === 1;
      if (hit.zone === 'row') return alone ? null : { ok: true };
      if (hit.zone === 'centre') return from === hit.paneId ? null : { ok: true, label: 'Move here' };
      if (alone) return null;
      const ok = tabs.room(hit.paneId, hit.zone, areaSize(), key);
      return { ok, label: ok ? sideWords[hit.zone] : 'No room' };
    }
    if (s.kind === 'host') {
      if (hit.zone === 'row') return { ok: true };
      if (hit.zone === 'centre') return { ok: true, label: `Open ${s.label} here` };
      const ok = tabs.room(hit.paneId, hit.zone, areaSize());
      return { ok, label: ok ? sideWords[hit.zone] : 'No room' };
    }
    return null;
  }

  function applyDrop(s: DragSource, hit: Hit) {
    if (s.kind === 'tab') {
      const key = Number(s.id);
      if (hit.zone === 'row') tabs.moveTab(key, hit.paneId, hit.index);
      else if (hit.zone === 'centre') tabs.moveTab(key, hit.paneId);
      else tabs.splitOut(key, hit.paneId, hit.zone);
    } else if (s.kind === 'host') {
      const h = s.data as Host | null;
      const kind = h ? 'ssh' : 'local';
      const target = h ? h.alias : null;
      const title = h ? h.alias : 'shell';
      const color = h ? h.tabColor : null;
      if (hit.zone === 'row') tabs.open(kind, target, title, color, { pane: hit.paneId, index: hit.index });
      else if (hit.zone === 'centre') tabs.open(kind, target, title, color, { pane: hit.paneId });
      else tabs.open(kind, target, title, color, { pane: hit.paneId, side: hit.zone });
    }
    void tick().then(focusTerminal);
  }

  /** A tab picked in its row: its pane gets the keys. */
  function selectTab(key: number) {
    tabs.focusTab(key);
    if (!covered()) void tick().then(focusTerminal);
  }

  /** A tab's tooltip: its title and how it stands. */
  function tabTooltip(t: Tab): string {
    if (t.kind === 'files') return `${t.title}\nFiles on ${t.target ?? ''}`;
    if (t.kind === 'replay') return `${t.title}\nReplay of a session logged on ${t.target ?? ''}`;
    const via = t.route?.length ? ` via ${t.route.join(', ')}` : '';
    return `${t.title}: ${stateLabel[t.state]}${t.target ? `\n${t.target}${via}` : ''}`;
  }

  // A host's right-click menu (the host list; Pin / Unpin: theme-kit TK11, owner 2026-12-13).
  let hostMenu = $state<{ host: Host; x: number; y: number } | null>(null);
  function hostMenuItems(h: Host, x: number, y: number) {
    const pinned = hosts.isPinned(h.alias);
    // Expand All / Collapse All after, as every sidebar menu (SKEIN-36).
    return withAll([
      ...(h.state && h.state !== 'in_step' ? [{ label: 'Review…', run: () => (reviewOpen = true) }] : []),
      // What the kind can do: a file host opens as files only (SKEIN-41); files, ssh's debug and
      // tunnels are ssh's and mosh's, not a local shell's or a command's (SKEIN-46).
      ...(h.kind === 'ftp'
        ? [{ label: 'Open Files', run: () => openFilesTab(h.alias) }]
        : [
            { label: 'Connect', run: () => connectHost(h) },
            { label: 'Connect in a New Pane on the Right', run: () => connectHost(h, 'right') },
            ...(runsHere(h.kind)
              ? []
              : [
                  { label: 'Open Files', run: () => openFilesTab(h.alias) },
                  { label: 'Connect with Debug…', run: () => askDebug(h.alias) },
                  { label: 'Add Tunnel…', run: () => editTunnel(null, h.alias) },
                ]),
          ]),
      { label: pinned ? 'Unpin' : 'Pin', rule: true, run: () => (pinned ? hosts.unpin(h.alias) : hosts.pin(h.alias)) },
      ...(h.id ? [{ label: 'Move to Folder', hint: '▸', run: () => (sideMenu = { items: moveItems(h), x, y }) }] : []),
      { label: 'Details and Settings…', run: () => (infoHost = h) },
    ]);
  }
  // A menu of the sidebar's own: a heading's, the space under the list's (SKEIN-36); the title
  // bar's too (SKEIN-44).
  let sideMenu = $state<{ items: MenuItem[]; x: number; y: number } | null>(null);

  // ----- The title bar (SKEIN-44): its pieces open menus -----

  /** The group's warning on the session that has the keys: the bar takes its colour. */
  const barWarn = $derived(ui.titleBar !== 'name' ? (tabs.current?.warn ?? null) : null);
  function reconnectTab(key: number) {
    panes[key]?.reconnect();
  }
  /** The host list's entry for an ssh tab, for Details and Settings. */
  function hostOf(t: Tab): Host | undefined {
    if (t.kind !== 'ssh' || !t.target) return undefined;
    const { host } = whoOf(t.target);
    return hosts.list.hosts.find((h) => h.alias === host);
  }
  function noticeWords(t: Tab): string {
    const n = t.notice;
    if (!n) return '';
    return n.kind === 'trigger' ? `trigger “${n.command}” acted` : noticeText({ ...n, kind: n.kind });
  }
  function barMenuItems(kind: BarMenu): MenuItem[] {
    const t = tabs.current;
    const c = counts(tabs.tabs, tunnels.list);
    const down = (): MenuItem[] => [
      ...c.down.map((x) => ({
        label: `Reconnect ${x.title}`,
        hint: stateLabel[x.state],
        run: () => {
          selectTab(x.key);
          reconnectTab(x.key);
        },
      })),
      ...(c.down.length > 1 ? [{ label: 'Reconnect All', rule: true, run: () => c.down.forEach((x) => reconnectTab(x.key)) }] : []),
    ];
    const notices = (): MenuItem[] => c.notices.map((x) => ({ label: x.title, hint: noticeWords(x), run: () => selectTab(x.key) }));
    const tunnelItems = (): MenuItem[] =>
      c.tunnels.problems.map((u) =>
        u.state === 'failed'
          ? { label: `Start ${u.name}`, hint: `failed, ${u.host}`, run: () => tunnelRun(u, true) }
          : {
              // Its own menu is in the host list's Tunnels section.
              label: u.name,
              hint: waitWords(u, Date.now()),
              run: () => {
                if (!hostsOpen) toggleHosts();
              },
            },
      );
    const sessionItems = (): MenuItem[] =>
      tabs.tabs.map((x) => ({ label: x.title, hint: x.key === t?.key ? 'shown' : stateLabel[x.state], run: () => selectTab(x.key) }));
    const offered = updates.offered;
    const update = (): MenuItem[] => (offered ? [{ label: `Skein ${offered.version}: Install…`, run: () => updates.showOffered() }] : []);
    switch (kind) {
      case 'host': {
        if (!t) return [];
        const since = t.connectedAt ? `Connected for ${duration(Date.now() - t.connectedAt)}` : stateLabel[t.state];
        const items: MenuItem[] = [{ label: since, disabled: true, run: () => {} }];
        if (t.state === 'disconnected' || t.state === 'failed' || t.state === 'closed') items.push({ label: 'Reconnect', run: () => reconnectTab(t.key) });
        if (t.kind === 'ssh' && t.target) {
          const target = t.target;
          const { user, host } = whoOf(target, t.user ?? '');
          items.push({ label: 'Copy user@host', rule: true, run: () => void clipboardWrite(user ? `${user}@${host}` : host) });
          items.push({ label: 'Copy the ssh Command', run: () => void clipboardWrite(sshCommand(target)) });
        }
        if (t.kind === 'local') items.push(...folderEntries(barLocal));
        else if (t.remoteCwd) items.push({ label: 'Show in Files', rule: true, run: () => toggleFiles(true) });
        const h = hostOf(t);
        if (h) items.push({ label: 'Details and Settings…', rule: !t.remoteCwd, run: () => (infoHost = h) });
        return items;
      }
      case 'command': {
        if (!t?.running) return [];
        const command = t.running.command;
        return [
          { label: `Running for ${duration(Date.now() - t.running.since)}`, disabled: true, run: () => {} },
          { label: `${t.notify ? '✓ ' : ''}Notify When Done`, rule: true, run: () => toggleNotify(t.key) },
          ...(command ? [{ label: 'Copy the Command', run: () => void clipboardWrite(command) }] : []),
          // Skein guessed wrong that it still runs (a prompt it does not know, SKEIN-48).
          { label: 'Dismiss', hint: 'not running', rule: true, run: () => panes[t.key]?.dismissRunning() },
        ];
      }
      case 'sessions':
        return sessionItems();
      case 'down':
        return down();
      case 'notices':
        return notices();
      case 'tunnels':
        return tunnelItems();
      case 'update':
        return update();
      case 'problems': {
        // The chips merged into one (a narrow bar): every list, each after a line.
        // With no problem, the update's chip merged with the sessions' count (SKEIN-57).
        const parts = [down(), notices(), tunnelItems(), update(), c.problems === 0 ? sessionItems() : []].filter((p) => p.length);
        return parts.flatMap((p, i) => p.map((item, j) => (i > 0 && j === 0 ? { ...item, rule: true } : item)));
      }
    }
  }
  function showBarMenu(kind: BarMenu, at: { x: number; y: number }) {
    // The update's chip opens the update dialog, not a menu (SKEIN-57, as Kairo's).
    if (kind === 'update') {
      updates.showOffered();
      return;
    }
    const open = () => {
      const items = barMenuItems(kind);
      if (items.length) sideMenu = { items, x: at.x, y: at.y };
    };
    const t = tabs.current;
    const pane = t ? panes[t.key] : undefined;
    if (kind === 'host' && t?.kind === 'local' && pane) {
      void pane.localPaths().then((local) => {
        barLocal = local;
        open();
      });
    } else open();
  }
  /** The folder of the local tab whose menu the title bar opens (SKEIN-61). */
  let barLocal: LocalPaths | null = null;

  // The right-click menu of a terminal or a tab (SKEIN-5).
  let paneMenu = $state<{ key: number; x: number; y: number; selection: string; local: LocalPaths | null } | null>(null);
  const openMenu = $derived(paneMenu && tabs.tabs.some((t) => t.key === paneMenu!.key) ? paneMenu : null);

  function showPaneMenu(key: number, x: number, y: number) {
    tabs.focusTab(key);
    const selection = panes[key]?.selection() ?? '';
    const open = (local: LocalPaths | null) => (paneMenu = { key, x, y, selection, local });
    const pane = panes[key];
    if (tabs.byKey(key)?.kind !== 'local' || !pane) {
      open(null);
      return;
    }
    // A local tab's menu names its folder and the path under the pointer (SKEIN-61): asked first,
    // so the menu does not grow under the pointer; a slow disk does not keep it from opening.
    const asked = ++menuAsked;
    const late = new Promise<null>((r) => setTimeout(() => r(null), 250));
    void Promise.race([pane.localPaths({ x, y }), late]).then((local) => {
      if (asked === menuAsked) open(local);
    });
  }
  let menuAsked = 0;

  // A local tab's folder and paths (SKEIN-61).
  const showIn = os === 'mac' ? 'Show in Finder' : 'Show in the File Manager';
  function showLocal(path: string, inside: boolean) {
    void invoke('local_show', { path, inside }).catch((e) => say(`Not shown: ${e}`));
  }
  function folderEntries(local: LocalPaths | null): MenuItem[] {
    const cwd = local?.cwd;
    if (!cwd) return [];
    return [
      { label: 'Copy Current Path', hint: menuPath(underHome(cwd, local.home), 28), rule: true, run: () => void clipboardWrite(cwd) },
      { label: os === 'mac' ? 'Show Current Folder in Finder' : 'Show Current Folder in the File Manager', run: () => showLocal(cwd, true) },
    ];
  }
  function pathEntries(local: LocalPaths | null): MenuItem[] {
    const path = local?.path;
    if (!path) return [];
    return [
      { label: menuPath(underHome(path, local.home)), rule: true, disabled: true, run: () => {} },
      { label: 'Copy Full Path', run: () => void clipboardWrite(path) },
      { label: showIn, run: () => showLocal(path, false) },
      ...(local.mayOpen ? [{ label: 'Open', run: () => void invoke('local_open', { path }).catch((e) => say(`Not opened: ${e}`)) }] : []),
    ];
  }
  /** The title bar's folder was clicked: the Files panel, or for a local tab Finder. */
  async function showFolder() {
    const t = tabs.current;
    if (t?.kind !== 'local') {
      toggleFiles(true);
      return;
    }
    const cwd = (await panes[t.key]?.localPaths())?.cwd;
    if (cwd) showLocal(cwd, true);
  }
  function closePaneMenu(refocus: boolean) {
    paneMenu = null;
    if (refocus) void tick().then(focusTerminal);
  }
  function splitPane(key: number, side: 'right' | 'down') {
    tabs.focusTab(key);
    splitKey(side);
  }
  // Open Logs in Kairo (SKEIN-8): offered when the installed Kairo opens text files (asked again
  // whenever this window comes forward: Kairo may have been installed or updated meanwhile).
  let kairoOpens = $state(false);
  function checkKairo() {
    void invoke<boolean>('kairo_can_open').then((ok) => (kairoOpens = ok)).catch(() => (kairoOpens = false));
  }
  onMount(() => {
    checkKairo();
    window.addEventListener('focus', checkKairo);
    return () => window.removeEventListener('focus', checkKairo);
  });
  function openLogsInKairo(key: number) {
    const t = tabs.byKey(key);
    if (!t?.logPath) return;
    void invoke<number>('logs_open_in_kairo', { logPath: t.logPath })
      .then((n) =>
        say(`Opened ${n === 1 ? 'the log' : `${n} log files`} of ${t.title} in Kairo. A line joins the log a second after it is shown; the one being typed, after Return.`),
      )
      .catch((e) => say(`Not opened in Kairo: ${e}`));
  }

  function menuItems(m: { key: number; selection: string; local: LocalPaths | null }) {
    // A Files tab has no terminal: its menu is the tab's own (SKEIN-41).
    const kind = tabs.byKey(m.key)?.kind;
    if (kind === 'files' || kind === 'replay') return [{ label: 'Close', hint: `${mod}W`, run: () => closeTab(m.key) }];
    const logged = !!tabs.byKey(m.key)?.logPath;
    return [
      { label: 'Copy', hint: `${mod}C`, disabled: !m.selection, run: () => void clipboardWrite(m.selection) },
      { label: 'Paste', hint: `${mod}V`, run: () => void clipboardRead().then((text) => panes[m.key]?.pasteText(text)) },
      // As Kairo's group (SKEIN-50). ⌘A is xterm's own on macOS; on Linux Ctrl+A is the shell's.
      { label: 'Select All', hint: os === 'mac' ? '⌘A' : undefined, run: () => panes[m.key]?.selectAll() },
      ...pathEntries(m.local),
      ...folderEntries(m.local),
      { label: 'Save Selection as Macro…', rule: true, disabled: !m.selection.trim(), run: () => selectionAsMacro(m.key, m.selection) },
      panes[m.key]?.recording()
        ? { label: 'Stop Recording', run: () => panes[m.key]?.stopRecording() }
        : { label: 'Record Macro…', run: () => panes[m.key]?.startRecording() },
      { label: 'Move to New Pane on the Right', hint: rightKey, rule: true, run: () => splitPane(m.key, 'right') },
      { label: 'Move to New Pane Below', hint: downKey, run: () => splitPane(m.key, 'down') },
      { label: 'Split with…', run: () => void tick().then(() => openPicker('right')) },
      { label: 'Move to New Window', rule: true, run: () => moveToNewWindow(m.key) },
      { label: 'Copy to New Window', run: () => copyToNewWindow(m.key) },
      { label: `${tabs.byKey(m.key)?.notify ? '✓ ' : ''}Notify When Done`, rule: true, run: () => toggleNotify(m.key) },
      ...(kairoOpens && logged ? [{ label: 'Open Logs in Kairo', rule: true, run: () => openLogsInKairo(m.key) }] : []),
      { label: 'Close Others', rule: true, disabled: tabs.others(m.key).length === 0, run: () => void closeOthers(m.key) },
      { label: 'Close', hint: `${mod}W`, run: () => closeTab(m.key) },
    ];
  }

  /** Where each pane is (SplitView's), to put its active terminal under its tab row. */
  let placed = $state(new Map<string, Rect>());
  let areaEl: HTMLElement | undefined = $state();

  // ⌘K palette: the 🔍 icon, first in the toolbar, opens it over the bar (owner, 2026-11-20: a
  // fixed box in the middle took too much room from the tabs).
  let connectOpen = $state(false);

  function openConnect() {
    connectOpen = true;
  }

  function closeConnect(refocus = true) {
    connectOpen = false;
    if (refocus) focusTerminal();
  }

  /** Connects to typed text (an alias, host, user@host or user@host:port; `ftp://` or `ftps://`
   *  opens a Files tab on that FTP server, SKEIN-41); returns an error. */
  function connectTarget(text: string, side: Side | null = null): string {
    const target = text.trim();
    if (!target || /\s/.test(target) || target.startsWith('-')) return 'Type an ssh alias or user@host:port';
    if (/^ftps?:\/\/[^/\s]+/i.test(target)) {
      openFilesTab(target);
      return '';
    }
    const host = target.replace(/^.*@/, '').replace(/^\[([^\]]+)\].*$/, '$1').replace(/:\d+$/, '');
    openSession('ssh', target, host || target, hosts.find(target)?.tabColor ?? null, side);
    return '';
  }

  // ---------------------------------------------------------------------------
  // Multi-line paste confirmation (DESIGN §3, "Input")
  // ---------------------------------------------------------------------------
  let pasteAsk = $state<{ lines: number; preview: string[]; resolve: (ok: boolean) => void } | null>(null);
  let pasteOk: HTMLButtonElement | undefined = $state();

  function confirmPaste(text: string): Promise<boolean> {
    const lines = linesToConfirm(text);
    if (lines === 0) return Promise.resolve(true);
    return new Promise((resolve) => {
      pasteAsk = { lines, preview: preview(text), resolve };
      void tick().then(() => pasteOk?.focus());
    });
  }

  function answerPaste(ok: boolean) {
    pasteAsk?.resolve(ok);
    pasteAsk = null;
  }

  // ---------------------------------------------------------------------------
  // Questions from a tab: a macro's {{ask:Label}}, a secret's first use on a host
  // ---------------------------------------------------------------------------
  type Question = DialogQuestion;
  let question = $state<(Question & { value: string; resolve: (v: string | null) => void }) | null>(null);
  let questionFocus: HTMLElement | undefined = $state();

  let questionReturn: Element | null = null;

  function ask(q: Question): Promise<string | null> {
    return new Promise((resolve) => {
      if (!question) questionReturn = document.activeElement;
      question?.resolve(null);
      question = { ...q, value: q.value ?? '', resolve };
      void tick().then(() => {
        questionFocus?.focus();
        // A name to edit (Rename…): its part before the extension selected, as Finder does.
        if (q.input && q.value && questionFocus instanceof HTMLInputElement) {
          const dot = q.value.lastIndexOf('.');
          questionFocus.setSelectionRange(0, dot > 0 ? dot : q.value.length);
        }
      });
    });
  }

  function answer(ok: boolean) {
    question?.resolve(ok ? question.value : null);
    question = null;
    restoreFocus(questionReturn);
    questionReturn = null;
  }

  // ---------------------------------------------------------------------------
  // Login prompts from ssh (DESIGN §8): skein's dialog, one at a time
  // ---------------------------------------------------------------------------
  interface LoginPrompt {
    id: number;
    /** What asks: ssh, or ftp / ftps for a file host (SKEIN-41). */
    via?: string;
    alias: string;
    prompt: string;
    kind: 'hostkey' | 'confirm' | 'notice' | 'password' | 'passphrase' | 'other';
    canRemember: boolean;
  }
  let loginQueue = $state<LoginPrompt[]>([]);
  const login = $derived(loginQueue[0] ?? null);
  let loginValue = $state('');
  let loginRemember = $state(false);
  let loginFocus: HTMLElement | undefined = $state();
  let loginReturn: Element | null = null;

  function queuePrompt(p: LoginPrompt) {
    if (loginQueue.some((q) => q.id === p.id)) return;
    if (loginQueue.length === 0) loginReturn = document.activeElement;
    loginQueue = [...loginQueue, p];
    if (loginQueue.length === 1) void tick().then(() => loginFocus?.focus());
  }

  async function watchPrompts() {
    try {
      // This window's own: a global listen() would also hear prompts sent to other windows.
      const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
      await getCurrentWebviewWindow().listen<LoginPrompt>('askpass-prompt', (e) => queuePrompt(e.payload));
      // Asked before this page listened (a Files tab restored in front asks as it loads, SKEIN-41).
      for (const p of await invoke<LoginPrompt[]>('askpass_waiting')) queuePrompt(p);
    } catch {
      /* outside Tauri */
    }
  }

  async function answerLogin(answer: string | null) {
    const p = loginQueue[0];
    if (!p) return;
    try {
      await invoke('askpass_answer', { id: p.id, answer, remember: answer !== null && loginRemember });
    } catch (err) {
      console.error('askpass_answer failed:', err);
    }
    loginValue = '';
    loginRemember = false;
    loginQueue = loginQueue.slice(1);
    if (loginQueue.length) void tick().then(() => loginFocus?.focus());
    else restoreFocus(loginReturn);
  }

  // ---------------------------------------------------------------------------
  // `skein list` / `skein run` from other apps (SKEIN-2; src-tauri/src/control.rs), for
  // Kairo's "Run in Skein ▸". A new local tab runs at once; anything else shows the sheet
  // first, unless its host's own settings say "don't ask again" (run_without_asking).
  interface RunSheet {
    where: string;
    host: string | null;
    text: string;
    enter: boolean;
    resolve: (choice: 'run' | 'trust' | null) => void;
  }
  let runSheets = $state<RunSheet[]>([]);
  const runSheet = $derived(runSheets[0] ?? null);
  let runTrust = $state(false);
  let runFocus: HTMLElement | undefined = $state();
  let runReturn: Element | null = null;

  async function controlReply(id: number, code: number, error: string | null = null, data: unknown = null) {
    try {
      await invoke('control_reply', { id, code, error, data });
    } catch (err) {
      console.error('control_reply failed:', err);
    }
  }

  async function watchControl() {
    try {
      // Sent to the current window only (SKEIN-19). A global listen() hears an event sent to any
      // window (Tauri 2), so every window would run it.
      const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow');
      const here = getCurrentWebviewWindow();
      await here.listen<{ id: number }>('control-list', (e) => void controlReply(e.payload.id, 0, null, listTabs(tabs.tabs)));
      await here.listen<ControlRun>('control-run', (e) => void controlRun(e.payload));
      // Settings › Macros' Run on the current tab (SKEIN-13): sent to this window only.
      await here.listen<Macro>('macro-test', ({ payload }) => {
        const t = tabs.current;
        const pane = t ? panes[t.key] : undefined;
        if (pane) pane.runMacroNow(payload);
        else say('There is no tab here to run the macro on.');
      });
    } catch {
      /* outside Tauri */
    }
  }

  /** Brings the window forward for `skein run`. macOS (14+) may refuse while the calling app
   *  keeps the focus (cooperative activation: the caller should yield to com.skein.desktop
   *  first); then a sheet that waits for an answer bounces the Dock icon, so it is not left
   *  unseen behind the caller. */
  async function bringToFront(attention: boolean) {
    try {
      const { getCurrentWindow, UserAttentionType } = await import('@tauri-apps/api/window');
      const w = getCurrentWindow();
      await w.unminimize();
      await w.show();
      await w.setFocus();
      if (!attention) return;
      await new Promise((r) => setTimeout(r, 300));
      if (!(await w.isFocused())) await w.requestUserAttention(UserAttentionType.Informational);
    } catch (err) {
      console.error('bring the window forward:', err);
    }
  }

  function askRun(where: string, host: string | null, text: string, enter: boolean): Promise<'run' | 'trust' | null> {
    return new Promise((resolve) => {
      if (runSheets.length === 0) runReturn = document.activeElement;
      runSheets = [...runSheets, { where, host, text, enter, resolve }];
      if (runSheets.length === 1) void tick().then(() => runFocus?.focus());
    });
  }

  function answerRun(choice: 'run' | null) {
    const sheet = runSheets[0];
    if (!sheet) return;
    sheet.resolve(choice === 'run' && runTrust && sheet.host ? 'trust' : choice);
    runTrust = false;
    runSheets = runSheets.slice(1);
    if (runSheets.length) void tick().then(() => runFocus?.focus());
    else restoreFocus(runReturn);
  }

  /** The pane of a tab just added: it mounts on the next render. */
  async function paneFor(key: number, limit = 5000): Promise<TerminalPane | undefined> {
    const start = Date.now();
    while (!panes[key] && Date.now() - start < limit) await new Promise((r) => setTimeout(r, 50));
    return panes[key];
  }

  const canTakeText = (key: number) => tabs.tabs.some((t) => t.key === key && (t.state === 'running' || t.state === 'starting'));

  async function controlRun(r: ControlRun) {
    const isNew = r.tab === 'new';
    const open = isNew ? undefined : tabs.tabs.find((t) => String(t.key) === r.tab);
    if (!isNew && (!open || !canTakeText(open.key))) {
      return controlReply(r.id, 4, `no open tab ${r.tab} (skein list shows the open tabs)`);
    }
    const host = open ? (open.kind === 'ssh' ? open.target : null) : r.host;
    // A new local shell starts in --cwd; anywhere else a cd goes first, and the sheet shows it.
    const text = isNew && host === null ? r.text : withCwd(r.cwd, r.text);
    const confirm = needsConfirm(isNew, host, r.trusted);
    await bringToFront(confirm);
    if (confirm) {
      const where = open ? `the open tab “${open.title}”` : `a new tab on ${host}`;
      const choice = await askRun(where, host, text, r.enter);
      if (choice === null) return controlReply(r.id, 2, 'refused in Skein');
      if (choice === 'trust' && host) {
        try {
          await invoke('host_setting_set', { alias: host, key: 'run_without_asking', value: true });
        } catch (err) {
          console.error(`run_without_asking for ${host}:`, err);
        }
      }
      if (open && !canTakeText(open.key)) return controlReply(r.id, 4, `tab ${r.tab} closed meanwhile`);
    }
    let key: number;
    if (open) {
      key = open.key;
      tabs.focusTab(key);
    } else {
      const h = host ? hosts.list.hosts.find((x) => x.alias === host) : undefined;
      // A local shell profile or a command of the store (SKEIN-46) opens as a local tab running it.
      const t = !host
        ? tabs.open('local', null, 'shell')
        : runsHere(h?.kind)
          ? tabs.open('local', host, h?.title ?? host, h?.tabColor ?? null)
          : tabs.open('ssh', host, host, h?.tabColor ?? null);
      if (!host && r.cwd) t.cwd = r.cwd;
      key = t.key;
    }
    const pane = await paneFor(key);
    if (!pane) return controlReply(r.id, 1, 'the tab did not open');
    const err = await pane.runFromApp(text, r.enter, isNew);
    return controlReply(r.id, err ? 1 : 0, err);
  }


  // ---------------------------------------------------------------------------
  // Shortcuts (⌘ on macOS, Ctrl+Shift on Linux), taken before xterm sees them.
  // ---------------------------------------------------------------------------
  async function run(action: Action) {
    const pane = tabs.current ? panes[tabs.current.key] : undefined;
    switch (action.type) {
      case 'newTab':
        newLocalTab();
        break;
      case 'newWindow':
        newWindow();
        break;
      case 'closeTab':
        if (tabs.current) closeTab(tabs.current.key);
        break;
      case 'palette':
        if (connectOpen) closeConnect();
        else openConnect();
        break;
      case 'hosts':
        toggleHosts();
        break;
      case 'find':
        pane?.openFind();
        break;
      case 'files':
        toggleFiles(!filesOpen);
        break;
      case 'macroList':
        toggleMacroList(!macrosOpen);
        break;
      case 'logs':
        toggleLogs(!logsOpen);
        break;
      case 'split':
        splitKey(action.dir === 'col' ? 'down' : 'right');
        break;
      case 'movePane':
        tabs.move(action.to);
        void tick().then(focusTerminal);
        break;
      case 'settings':
        openSettings();
        break;
      case 'copy': {
        const text = pane?.selection();
        if (text) await clipboardWrite(text);
        break;
      }
      case 'paste': {
        const text = await clipboardRead();
        if (text) await pane?.pasteText(text);
        break;
      }
      case 'tab':
        tabs.select(action.index);
        break;
      case 'nextTab':
        tabs.step(1);
        break;
      case 'prevTab':
        tabs.step(-1);
        break;
    }
  }

  /** The update dialog is up (SKEIN-57): it takes the keys, after the dialogs below. */
  const updateShown = $derived(updates.step.kind !== 'closed' && updates.step.kind !== 'restarting');

  function onWindowKey(e: KeyboardEvent) {
    if (kitDrag.source) return; // the drag takes the keys (Esc cancels it)
    if (login) {
      if (e.key === 'Escape') {
        e.preventDefault();
        void answerLogin(null);
      }
      return;
    }
    if (question) {
      if (e.key === 'Escape') {
        e.preventDefault();
        answer(false);
      }
      return;
    }
    if (debugAsk) {
      if (e.key === 'Escape') {
        e.preventDefault();
        closeDebugAsk();
      }
      return;
    }
    if (tunnelEdit) return; // the editor takes its own keys
    if (pasteAsk) {
      if (e.key === 'Escape') {
        e.preventDefault();
        answerPaste(false);
      }
      return;
    }
    if (updateShown) return; // its own keys (UpdateDialog)
    const action = matchShortcut(e, os);
    if (!action) return;
    paneMenu = null;
    picker = null;
    e.preventDefault();
    e.stopPropagation();
    // Holding ⌘T or ⌘W must not open or close a run of tabs.
    if (e.repeat && (action.type === 'newTab' || action.type === 'closeTab')) return;
    void run(action);
  }

  // Linux copy and paste go through the clipboard plugin: WebKitGTK may refuse navigator.clipboard.
  async function clipboardWrite(text: string) {
    try {
      const { writeText } = await import('@tauri-apps/plugin-clipboard-manager');
      await writeText(text);
    } catch (err) {
      console.error('copy failed:', err);
      say(`Couldn't copy: ${err}`); // not silent (SKEIN-50, as Kairo OCU-54)
    }
  }

  async function clipboardRead(): Promise<string> {
    try {
      const { readText } = await import('@tauri-apps/plugin-clipboard-manager');
      return (await readText()) ?? '';
    } catch (err) {
      console.error('paste failed:', err);
      say(`Couldn't paste: ${err}`);
      return '';
    }
  }

  // ---------------------------------------------------------------------------
  // Top bar: drag the window from its empty parts, double-click to maximise (as Oculus).
  //
  // Neither `ondblclick` nor `e.detail` works: `startDragging()` hands the gesture to the OS
  // on the first mousedown, which swallows the dblclick and restarts the click count. So the
  // clicks are timed here.
  // ---------------------------------------------------------------------------
  let lastDownAt = 0;
  let lastDownPos = { x: 0, y: 0 };

  async function onBarMouseDown(e: MouseEvent) {
    if (e.button !== 0) return;
    // Buttons, tabs and the connect box keep their own behaviour.
    if ((e.target as HTMLElement).closest('button, input, [role="tab"], .tk-winbtns, .tk-menu')) return;

    const now = performance.now();
    const isDouble =
      now - lastDownAt < 450 && Math.hypot(e.clientX - lastDownPos.x, e.clientY - lastDownPos.y) < 6;
    lastDownAt = isDouble ? 0 : now; // so a triple-click doesn't toggle again
    lastDownPos = { x: e.clientX, y: e.clientY };

    // Gated by capabilities/default.json: an unpermitted call rejects, so log it.
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      if (isDouble) await getCurrentWindow().toggleMaximize();
      else await getCurrentWindow().startDragging();
    } catch (err) {
      console.error('Top-bar window action failed:', err);
    }
  }

  async function windowAction(action: 'minimize' | 'toggleMaximize' | 'close' | 'fullscreen') {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      const w = getCurrentWindow();
      if (action === 'fullscreen') await w.setFullscreen(!(await w.isFullscreen()));
      else await w[action]();
    } catch (err) {
      console.error(`Window ${action} failed:`, err);
    }
  }


  // ----- Linux: the menu behind the header's button (SKEIN-63; lib/appMenu.ts) -----
  const MENU_LAYOUTS = LAYOUT_NAMES.map((name) => ({ name, label: LAYOUTS[name].label }));
  const menuGroups = $derived(
    os === 'mac'
      ? []
      : appMenu(
          {
            tab: !!tabs.current,
            hosts: hostsOpen,
            files: filesOpen,
            logs: logsOpen,
            macroBar,
            macroList: macrosOpen,
            broadcast: tabs.broadcast,
            layout: layoutOf(tabs.model.tree),
          },
          MENU_LAYOUTS,
          runMenuItem,
        ),
  );
  /** Entries that are one of the shortcuts' actions; the rest are palette commands or below. */
  const MENU_ACTIONS: Record<string, Action> = {
    connect: { type: 'palette' },
    'close-tab': { type: 'closeTab' },
    copy: { type: 'copy' },
    paste: { type: 'paste' },
    find: { type: 'find' },
    files: { type: 'files' },
  };
  function runMenuItem(id: string) {
    const action = MENU_ACTIONS[id];
    if (action) void run(action);
    else if (id === 'close-window') void windowAction('close');
    else if (id === 'quit') void invoke('quit_app').catch((e) => say(`Could not quit: ${e}`));
    else if (id === 'fullscreen') void windowAction('fullscreen');
    else if (id === 'minimise') void windowAction('minimize');
    else if (id === 'maximise') void windowAction('toggleMaximize');
    else if (id === 'about') openSettings('about');
    else commands.find((c) => c.id === id)?.run();
  }
  /** F10 is the terminal's (htop, mc) while it has the focus. */
  const menuKeyFree = () => !document.activeElement?.closest('.xterm') && !document.querySelector('.tk-backdrop');

  const stateLabel: Record<string, string> = {
    idle: 'not connected yet: click to connect',
    starting: 'connecting',
    running: 'connected',
    closed: 'closed',
    disconnected: 'disconnected',
    failed: 'failed',
  };

  // The toolbar's actions after split, in order (STYLE.md, Top bar: Settings last).
  const actions = [
    { icon: 'broadcast', label: 'Broadcast input to selected tabs', key: '' },
    { icon: 'macros', label: 'Macro bar', key: '' },
    { icon: 'files', label: 'Files', key: '' },
    { icon: 'logs', label: 'Session logs', key: '' },
    { icon: 'settings', label: 'Settings', key: ',' },
  ] as const;
</script>

<!-- The split button (theme-kit TK9): its main part is ⌘\, its arrow the layouts; the picker
     ("Split with…", SKEIN-9) opens from the palette and a pane's menu, under it. -->
{#snippet splitControls()}
  <div class="connect-anchor">
    <SplitButton
      onsplit={() => splitKey('right')}
      splitLabel="New Pane on the Right"
      ondown={() => splitKey('down')}
      {rightKey}
      {downKey}
      current={layoutOf(tabs.model.tree)}
      onlayout={applyLayoutNow}
      oneven={() => {
        tabs.even();
        focusTerminal();
      }}
    />
    {#if pickerTab}
      <SplitPicker
        bind:side={pickerSide}
        from={pickerTab}
        open={pickerOpen}
        onsame={() => pick((pane, s) => openSession(pickerTab.kind, pickerTab.target, againTitle(pickerTab), pickerTab.color, s, pane, pickerTab.replay))}
        onmove={(key) => pick((pane, s) => movePane(key, pane, s))}
        onhost={(h) => pick((pane, s) => openSession('ssh', h.alias, h.alias, h.tabColor, s, pane))}
        onlocal={() => pick((pane, s) => openSession('local', null, 'shell', null, s, pane))}
        onclose={closePicker}
      />
    {/if}
  </div>
{/snippet}

<svelte:window onkeydowncapture={onWindowKey} />

<div class="app">
  <!-- The single top bar (DESIGN §2a): window-button space, host list, tabs, connect box, actions.
       One mousedown handler on the bar; it skips buttons and tabs by a target check. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header
    class="top-bar tk-topbar"
    class:tk-mac={os === 'mac'}
    class:warn={!!barWarn}
    style:--bar-warn={barWarn?.colour ?? null}
    onmousedown={onBarMouseDown}
  >
    {#if os !== 'mac'}
      <WindowButtons
        onclose={() => void windowAction('close')}
        onminimise={() => void windowAction('minimize')}
        onmaximise={() => void windowAction('toggleMaximize')}
      />
      <AppMenu groups={menuGroups} keyboard="f10" allowkey={menuKeyFree} />
    {/if}
    <div class="bar-side bar-left">
    <!-- The tabs are in each pane now (SKEIN-18). The bar's middle says where you are, what
         runs there and what needs you (SKEIN-44); Appearance › Interface › Title bar. -->
    <TitleStatus
      tab={tabs.current ?? null}
      all={tabs.tabs}
      tunnels={tunnels.list}
      update={updates.offered?.version ?? null}
      mode={ui.titleBar}
      onmenu={showBarMenu}
      onfiles={() => void showFolder()}
    />
    </div>

    <div class="bar-side bar-right">
    <div class="actions tk-bar-actions" aria-label="Actions">
      <!-- The sidebar toggle first, as Kairo's (STYLE.md, Top bar; owner, 2026-12-13). -->
      <button
        class="tk-icon-btn"
        class:tk-on={hostsOpen}
        aria-label="Host list ({mod}B)"
        title="Host list ({mod}B)"
        aria-pressed={hostsOpen}
        onclick={toggleHosts}
      >
        <Icon name="sidebar" />
      </button>
      <!-- Then connect (the palette from M2). Opens a box over the bar, leftwards. -->
      <div class="connect-anchor">
        <button
          class="tk-icon-btn"
          class:tk-on={connectOpen}
          aria-label="Connect, run a macro… ({mod}K)"
          title="Connect, run a macro… ({mod}K)"
          aria-expanded={connectOpen}
          onclick={() => (connectOpen ? closeConnect() : openConnect())}
        >
          <Icon name="search" />
        </button>
        {#if connectOpen}
          <Palette {commands} {mod} onhost={(h, side) => connectHost(h, side)} ondebug={(h) => askDebug(h.alias)} ontarget={connectTarget} onclose={closeConnect} />
        {/if}
      </div>
      {@render splitControls()}
      {#each actions as a (a.icon)}
        {@const title = a.key ? `${a.label} (${mod}${a.key})` : a.label}
        {#if a.icon === 'broadcast'}
          <button class="tk-icon-btn" class:tk-on={tabs.broadcast} class:tk-danger-on={tabs.broadcast} aria-label={title} {title} aria-pressed={tabs.broadcast} onclick={toggleBroadcast}
            ><Icon name={a.icon} /></button
          >
        {:else if a.icon === 'macros'}
          <button class="tk-icon-btn" class:tk-on={macroBar} aria-label={title} {title} aria-pressed={macroBar} onclick={toggleMacroBar}
            ><Icon name={a.icon} /></button
          >
        {:else if a.icon === 'files'}
          {@const ftitle = `Files (${os === 'mac' ? '⌘⇧F' : 'Ctrl+Shift+Alt+F'})`}
          <button class="tk-icon-btn" class:tk-on={filesOpen} aria-label={ftitle} title={ftitle} aria-pressed={filesOpen} onclick={() => toggleFiles(!filesOpen)}
            ><Icon name={a.icon} /></button
          >
        {:else if a.icon === 'logs'}
          {@const ltitle = `Session logs (${os === 'mac' ? '⌘⇧L' : 'Ctrl+Shift+Alt+L'})`}
          <button class="tk-icon-btn" class:tk-on={logsOpen} aria-label={ltitle} title={ltitle} aria-pressed={logsOpen} onclick={() => toggleLogs(!logsOpen)}
            ><Icon name={a.icon} /></button
          >
        {:else if a.icon === 'settings'}
          <button class="tk-icon-btn" aria-label={title} {title} onclick={() => openSettings()}
            ><Icon name={a.icon} /></button
          >
        {/if}
      {/each}
    </div>
    </div>
  </header>

  <div class="body">
  <HostList bind:this={hostList} foldermenu={folderItems} onmove={moveHost} open={hostsOpen} {mod} {version} sessions={runningSessions} {openCounts} onconnect={(h) => connectHost(h)} oninfo={(h) => (infoHost = h)} onlocal={newLocalTab} onadd={(x, y) => (sideMenu = { items: addMenuItems(), x, y })} onreview={() => (reviewOpen = true)}
    ondrag={dragHost} onmenu={(h, x, y) => (hostMenu = { host: h, x, y })}
    ontunnelmenu={(t, x, y) => (tunnelMenu = { t, x, y })} onaddtunnel={() => editTunnel(null)}
    onsidemenu={(items, x, y) => (sideMenu = { items, x, y })} />
  <div class="main-col">
  <main class="terminal-area" class:broadcasting={tabs.broadcast} class:idle={tabs.tabs.length === 0}>
    {#if tabs.broadcast}
      <!-- The family's error banner (STYLE.md, Banners; owner, 2026-12-13): a mode that changes
           where typing goes. -->
      <div class="broadcast-banner tk-banner tk-error" role="status" transition:heightMotion>
        <Icon name="broadcast" size={13} />
        <span class="tk-banner-text"
          >Broadcast: what you type goes to {broadcastPanes <= 1
            ? `${broadcastCount} ${broadcastCount === 1 ? 'session' : 'sessions'}`
            : `${broadcastCount} sessions in ${broadcastPanes} panes`}</span
        >
        <button class="tk-btn" onclick={toggleBroadcast}>Stop</button>
      </div>
    {/if}
    <div class="panes" bind:this={areaEl}>
    <!-- The terminals stay mounted in one flat layer, keyed by session: unmounting one closes
         its session (SKEIN-18). Each pane's active one sits under its pane's tab row; the
         split view above them draws the tab rows, dividers, +N strips and drop targets, and
         lets the pointer through everywhere else. -->
    {#each tabs.tabs as tab (tab.key)}
      {@const paneId = tabs.shown.get(tab.key)}
      {@const r = paneId ? placed.get(paneId) : undefined}
      {#if tab.kind === 'replay'}
        <ReplayTab
          {tab}
          active={tabs.current?.key === tab.key}
          shown={!!r}
          rect={r ?? null}
          inset={ROW}
          framed={!!r && tabs.panes.length > 1}
          onfocused={() => tabs.focusTab(tab.key)}
        />
      {:else if tab.kind === 'files'}
        <FilesTab
          {tab}
          active={tabs.current?.key === tab.key}
          shown={!!r}
          rect={r ?? null}
          inset={ROW}
          framed={!!r && tabs.panes.length > 1}
          {mod}
          copy={(text) => void clipboardWrite(text)}
          onfocused={() => tabs.focusTab(tab.key)}
        />
      {:else}
      <TerminalPane
        {tab}
        active={tabs.current?.key === tab.key}
        shown={!!r}
        rect={r ?? null}
        inset={ROW}
        framed={!!r && tabs.panes.length > 1}
        onfocused={() => tabs.focusTab(tab.key)}
        onmenu={(x, y) => showPaneMenu(tab.key, x, y)}
        {os}
        {confirmPaste}
        {ask}
        showBar={macroBar}
        listOpen={macrosOpen && tabs.current?.key === tab.key}
        onlist={() => macroListFrom(tab.key)}
        onbroadcast={(data) => broadcastFrom(tab.key, data)}
        onrunmacro={runMacroEverywhere}
        onnotify={(n) => void osNotify(tab, n)}
        ontrigger={(f) => void triggerNotify(tab, f)}
        bind:this={panes[tab.key]}
      />
      {/if}
    {/each}
    <SplitView
      tree={tabs.model.tree}
      focus={tabs.focus}
      minFold={MIN_FOLD}
      bind:placed
      onfocus={(p) => {
        tabs.focusPane(p);
        void tick().then(focusTerminal);
      }}
      onratio={(path, ratio) => tabs.setRatio(path, ratio)}
      oneven={(path) => tabs.even(path)}
      check={checkDrop}
      ondrop={applyDrop}
      ondropoutside={dropOutside}
    >
      {#snippet pane(id: string)}
        {@const p = tabs.model.panes[id]}
        {@const shownTab = p?.activeId ? tabs.byKey(Number(p.activeId)) : undefined}
        <!-- The active tab takes its terminal's own background (each host's scheme). -->
        <div class="pane-row" style:--tk-pane-bg={shownTab?.bg || null}>
        <TabRow
          paneId={id}
          tabs={p?.tabs ?? []}
          activeId={p?.activeId ?? null}
          label={(r: PaneRef) => tabs.byKey(Number(r.id))?.title ?? ''}
          title={(r: PaneRef) => {
            const t = tabs.byKey(Number(r.id));
            return t ? tabTooltip(t) : '';
          }}
          colour={(r: PaneRef) => tabs.byKey(Number(r.id))?.color ?? null}
          onselect={(r: PaneRef) => selectTab(Number(r.id))}
          onclose={(r: PaneRef) => closeTab(Number(r.id))}
          oncontextmenu={(r: PaneRef, at) => showPaneMenu(Number(r.id), at.x, at.y)}
          onnew={() => {
            tabs.open('local', null, 'shell', null, { pane: id });
            void tick().then(focusTerminal);
          }}
          newLabel="New local shell here ({mod}T)"
          onclosepane={() => tabs.closeEmptyPane(id)}
        >
          {#snippet tab(r: PaneRef)}
            {@const t = tabs.byKey(Number(r.id))}
            {#if t}
              <span class="mark" class:ssh={t.kind === 'ssh'} style:background={t.color ?? undefined}></span>
              <span
                class="tab-title"
                class:ended={t.state !== 'running' && t.state !== 'starting' && t.state !== 'idle'}
                class:idle={t.state === 'idle'}>{t.title}</span
              >
              <!-- A command ended (or went quiet) while the tab was in the background (SKEIN-27), or
                   a highlight trigger acted there (a bell). -->
              {#if t.notice}
                {@const n = t.notice}
                {#if n.kind === 'trigger'}
                  <span class="tab-notice trigger" title="Trigger “{n.command}” acted" aria-label="Trigger {n.command} acted"
                    ><Icon name="bell" size={10} strokeWidth={2.5} /></span
                  >
                {:else}
                  <span
                    class="tab-notice {n.kind}"
                    title="{noticeText({ ...n, kind: n.kind })}{n.command ? `: ${n.command}` : ''}"
                    aria-label={noticeText({ ...n, kind: n.kind })}
                    >{n.kind === 'failed' ? (n.exit ?? '!') : n.kind === 'quiet' ? '' : '✓'}</span
                  >
                {/if}
              {/if}
              <!-- Every session is logged (D7): only a tab that is NOT logged is marked. -->
              {#if t.state === 'running' && (t.logFailed || !t.logPath)}
                <span class="unlogged" class:failed={t.logFailed} title={t.logFailed ? `Log stopped: ${t.logError}` : `Not logged: ${t.logError ?? ''}`} aria-label="Not logged">○</span>
              {/if}
              {#if t.kind === 'files' && plainFtp(t.target)}
                <!-- Plain FTP (SKEIN-41): the password and the files travel unencrypted. -->
                <span class="unencrypted" title="Unencrypted: plain FTP sends the password and the files in clear" aria-label="Unencrypted">⚠︎</span>
              {/if}
              {#if tabs.broadcast && (t.kind === 'ssh' || t.kind === 'local')}
                <button
                  class="bc-toggle"
                  class:in={t.inBroadcast}
                  aria-label={t.inBroadcast ? `Leave ${t.title} out of broadcast` : `Include ${t.title} in broadcast`}
                  title={t.inBroadcast ? 'Receives broadcast input: click to leave it out' : 'Left out of broadcast: click to include'}
                  onpointerdown={(e) => e.stopPropagation()}
                  onclick={(e) => {
                    e.stopPropagation();
                    t.inBroadcast = !t.inBroadcast;
                    focusTerminal();
                  }}><Icon name={t.inBroadcast ? 'on' : 'off'} size={11} /></button
                >
              {/if}
            {/if}
          {/snippet}
        </TabRow>
        </div>
        {#if !p?.tabs.length}
          {@const again = tabs.current}
          <div class="pane-empty">
            <p>Open in this pane</p>
            <div class="pane-empty-actions">
              <button class="tk-btn" onclick={() => openSession('local', null, 'shell', null, null, id)}>Local shell</button>
              {#if again && again.kind === 'ssh'}
                <button class="tk-btn" onclick={() => openSession('ssh', again.target, againTitle(again), again.color, null, id)}>{againTitle(again)} again</button>
              {/if}
            </div>
            <p class="pane-empty-hint">or drag a host here</p>
          </div>
        {/if}
      {/snippet}
    </SplitView>
    </div>
    {#if notice}<p class="notice" role="status">{notice}</p>{/if}
    {#if tabs.tabs.length === 0}
      <!-- The family's empty state (STYLE.md, Empty states). -->
      <div class="empty tk-empty" title="Skein{version ? ` ${version}` : ''}">
        <Icon name="terminal" size={32} strokeWidth={1.5} />
        <p>No sessions.<br />{mod}T opens a local shell, {mod}K connects.</p>
      </div>
    {/if}

    {#if tunnelMenu}
      {#key tunnelMenu}
        <PaneMenu
          x={tunnelMenu.x}
          y={tunnelMenu.y}
          items={tunnelMenuItems(tunnelMenu.t)}
          onclose={(refocus) => {
            tunnelMenu = null;
            if (refocus) void tick().then(focusTerminal);
          }}
        />
      {/key}
    {/if}

    {#if tunnelEdit}
      <TunnelEditor
        old={tunnelEdit.old}
        host={tunnelEdit.host}
        onclose={() => {
          tunnelEdit = null;
          focusTerminal();
        }}
      />
    {/if}

    {#if sideMenu}
      {#key sideMenu}
        <PaneMenu
          x={sideMenu.x}
          y={sideMenu.y}
          items={sideMenu.items}
          onclose={(refocus) => {
            sideMenu = null;
            if (refocus) void tick().then(focusTerminal);
          }}
        />
      {/key}
    {/if}
    {#if hostMenu}
      {#key hostMenu}
        <PaneMenu
          x={hostMenu.x}
          y={hostMenu.y}
          items={hostMenuItems(hostMenu.host, hostMenu.x, hostMenu.y)}
          onclose={(refocus) => {
            hostMenu = null;
            if (refocus) void tick().then(focusTerminal);
          }}
        />
      {/key}
    {/if}
    {#if openMenu}
      {#key openMenu}
        <PaneMenu x={openMenu.x} y={openMenu.y} items={menuItems(openMenu)} onclose={closePaneMenu} />
      {/key}
    {/if}

    {#if pasteAsk}
      <div class="modal-back tk-backdrop">
        <div class="modal tk-dialog-box" role="alertdialog" aria-modal="true" aria-labelledby="paste-title">
          <h2 id="paste-title">Paste {pasteAsk.lines} {pasteAsk.lines === 1 ? 'line' : 'lines'}?</h2>
          <p>Pasted lines can run as commands: a shell without bracketed paste runs each one as it arrives.</p>
          <pre>{pasteAsk.preview.join('\n')}</pre>
          <div class="modal-buttons tk-dialog-actions">
            <button class="tk-btn tk-dialog" onclick={() => answerPaste(false)}>Cancel</button>
            <button class="tk-btn tk-dialog tk-primary" bind:this={pasteOk} onclick={() => answerPaste(true)}>Paste</button>
          </div>
        </div>
      </div>
    {/if}

    {#if login}
      <div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
        <form
          class="modal tk-dialog-box"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby="login-title"
          onsubmit={(e) => {
            e.preventDefault();
            void answerLogin(login.kind === 'hostkey' ? 'yes' : login.kind === 'confirm' ? '' : loginValue);
          }}
        >
          <h2 id="login-title">{login.via ?? 'ssh'} {login.alias}</h2>
          <pre>{login.prompt.trim()}</pre>
          {#if login.kind === 'hostkey' || login.kind === 'confirm'}
            <div class="modal-buttons tk-dialog-actions">
              <button class="tk-btn tk-dialog" type="button" onclick={() => answerLogin(login.kind === 'hostkey' ? 'no' : null)}>No</button>
              <button type="submit" class="tk-btn tk-dialog tk-primary" bind:this={loginFocus}>{login.kind === 'hostkey' ? 'Yes, connect' : 'Yes'}</button>
            </div>
          {:else}
            <input class="question-input" type="password" bind:value={loginValue} bind:this={loginFocus} aria-label={login.prompt} autocomplete="off" />
            {#if login.canRemember}
              <label class="remember"><input type="checkbox" bind:checked={loginRemember} /> Remember in the keychain</label>
            {/if}
            <div class="modal-buttons tk-dialog-actions">
              <button class="tk-btn tk-dialog" type="button" onclick={() => answerLogin(null)}>Cancel</button>
              <button type="submit" class="tk-btn tk-dialog tk-primary">Log in</button>
            </div>
          {/if}
        </form>
      </div>
    {/if}

    {#if runSheet}
      <div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
        <form
          class="modal tk-dialog-box"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby="run-title"
          onsubmit={(e) => {
            e.preventDefault();
            answerRun('run');
          }}
          onkeydown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              answerRun(null);
            }
          }}
        >
          <h2 id="run-title">Run in {runSheet.where}?</h2>
          <p>Another app asks Skein to type this{runSheet.host ? ` on ${runSheet.host}` : ''}{runSheet.enter ? ' and press Enter' : ''}:</p>
          <pre>{runSheet.text}</pre>
          {#if runSheet.host}
            <label class="remember"><input type="checkbox" bind:checked={runTrust} /> Don't ask again for {runSheet.host}</label>
          {/if}
          <div class="modal-buttons tk-dialog-actions">
            <!-- Cancel has the focus: a stray Enter must not run anything. -->
            <button class="tk-btn tk-dialog" type="button" bind:this={runFocus} onclick={() => answerRun(null)}>Cancel</button>
            <button type="submit" class="tk-btn tk-dialog tk-primary">Run</button>
          </div>
        </form>
      </div>
    {/if}

    {#if question}
      <div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
        <form
          class="modal tk-dialog-box"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby="question-title"
          onsubmit={(e) => {
            e.preventDefault();
            answer(true);
          }}
        >
          <h2 id="question-title">{question.title}</h2>
          <p>{question.text}</p>
          {#if question.input}
            <input class="question-input" bind:value={question.value} bind:this={questionFocus} spellcheck="false" />
          {/if}
          <div class="modal-buttons tk-dialog-actions">
            <button class="tk-btn tk-dialog" type="button" onclick={() => answer(false)}>Cancel</button>
            {#if question.input}
              <button type="submit" class="tk-btn tk-dialog tk-primary">{question.ok ?? 'OK'}</button>
            {:else}
              <button type="submit" class="tk-btn tk-dialog tk-primary" bind:this={questionFocus}>{question.ok ?? 'Send'}</button>
            {/if}
          </div>
        </form>
      </div>
    {/if}

    {#if debugAsk}
      <div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
        <form
          class="modal tk-dialog-box"
          role="dialog"
          aria-modal="true"
          aria-labelledby="debug-title"
          onsubmit={(e) => {
            e.preventDefault();
            connectDebug();
          }}
        >
          <h2 id="debug-title">Connect with Debug</h2>
          <p>
            A connection of its own, not shared with other tabs. ssh's debug output shows in a panel under the terminal,
            coloured by severity, and is kept with the session's logs.
          </p>
          <label class="debug-field">
            <span>Host</span>
            <input class="question-input" bind:value={debugAsk.target} bind:this={debugFocus} spellcheck="false" placeholder="alias or user@host:port" />
          </label>
          {#if debugAsk.error}<p class="debug-error">{debugAsk.error}</p>{/if}
          <div class="debug-level">
            <Segmented
              label="Debug level"
              bind:value={debugAsk.level}
              options={DEBUG_LEVELS.map((l) => ({ value: l.level as number, label: l.flag }))}
            />
            <span class="debug-what">{DEBUG_LEVELS[debugAsk.level - 1]?.what}</span>
          </div>
          <div class="modal-buttons tk-dialog-actions">
            <button class="tk-btn tk-dialog" type="button" onclick={closeDebugAsk}>Cancel</button>
            <button type="submit" class="tk-btn tk-dialog tk-primary">Connect</button>
          </div>
        </form>
      </div>
    {/if}

    {#if editing}
      <HostEditor
        host={editing.host}
        initialKind={editing.kind}
        initialFolder={editing.folder}
        onclose={() => {
          editing = null;
          infoHost = null;
          focusTerminal();
        }}
      />
    {/if}


    {#if reviewOpen}
      <SyncReview
        onclose={() => {
          reviewOpen = false;
          focusTerminal();
        }}
      />
    {/if}

    {#if infoHost}
      <HostInfo host={infoHost} onclose={() => (infoHost = null)} onconnect={(h) => connectHost(h)} onedit={(h) => (editing = { host: h })} onhost={(h) => (infoHost = h)} onreview={() => (reviewOpen = true)} />
    {/if}
  </main>

  {#if tabs.current}
    {@const t = tabs.current}
    <footer class="status-bar">
      {#if t.kind === 'files'}
        <!-- A Files tab has no session to report (SKEIN-41): how it reaches the host. -->
        <span class="st st-files">● {filesVia(t.target)} {t.target}: files{plainFtp(t.target) ? ', unencrypted' : ''}</span>
      {:else if t.kind === 'replay'}
        <!-- A replay (SKEIN-53): which session, recorded. -->
        <span class="st st-files">▶ replay of {t.title}</span>
      {:else}
        <span class="st st-{t.state}">● {t.kind === 'ssh' ? `${hosts.find(t.target ?? '')?.kind === 'mosh' ? 'mosh' : 'ssh'} ${t.target}` : (t.target ?? 'local shell')}: {t.endText ?? stateLabel[t.state]}</span>
      {/if}
      {#if t.kind === 'ssh' && t.route?.length}
        <!-- The way there (SKEIN-26; DESIGN §2a drew it): you → bastion-1 → prod-db-1. -->
        <span class="route" title={routeLine(t.route, t.target ?? '')}>
          {#each ['you', ...t.route, t.target ?? ''] as hop, i (i)}{#if i}<span class="arrow">{' → '}</span>{/if}{hop}{/each}
        </span>
      {/if}
      {#if t.logFailed}
        <span class="log not-logged" title="{t.logError} ({t.logPath})">log stopped: {t.logError}</span>
      {:else if t.logPath}
        <span class="log" title={t.logPath}><bdi>logged · {t.logPath}</bdi></span>
      {:else if t.logError}
        <span class="log not-logged" title={t.logError}>not logged: {t.logError}</span>
      {:else}
        <span class="log"></span>
      {/if}
      {#if t.kind === 'ssh' || t.kind === 'local'}<span class="size">{t.cols}×{t.rows}</span>{/if}
    </footer>
  {/if}
  </div>
  {#if filesOpen}
    <FilesPanel
      host={tabs.current?.kind === 'ssh' ? (tabs.current.target ?? null) : null}
      cwd={tabs.current?.remoteCwd ?? null}
      {mod}
      onclose={() => toggleFiles(false)}
      oncd={cdHere}
      copy={(text) => void clipboardWrite(text)}
    />
  {:else if macrosOpen}
    <MacroPanel
      here={currentMacros.map((m) => m.name)}
      hereAliases={currentAliases}
      aliasHost={tabs.current ? (panes[tabs.current.key]?.aliasHost() ?? null) : null}
      tabLabel={tabs.current ? (tabs.current.kind === 'ssh' ? (tabs.current.target ?? tabs.current.title) : tabs.current.kind === 'local' ? 'Local shell' : tabs.current.title) : null}
      {os}
      {mod}
      onrun={runSnippet}
      ontype={typeSnippet}
      ontypetext={typeAliasText}
      onedit={(file) => editMacro({ file })}
      oneditaliases={() => editMacro({ aliases: true })}
      onnew={() => openSettings('macros')}
      onclose={() => toggleMacroList(false)}
    />
  {:else if logsOpen}
    <LogsPanel host={logsHost} {os} onreplay={openReplay} onclose={() => toggleLogs(false)} />
  {/if}
  </div>
</div>

<!-- While something is dragged, a layer takes the pointer, so no motion reaches a program that
     reads the mouse; theme-kit draws the ghost and the targets. -->
{#if kitDrag.source}
  <div class="drag-layer" aria-hidden="true"></div>
{/if}

<!-- Check for Updates… and the update's chip (SKEIN-57). -->
<UpdateDialog onclosed={() => void tick().then(focusTerminal)} />

<style>
  .app {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  /* theme-kit's .tk-topbar draws the bar (STYLE.md, Top bar). */
  .top-bar {
    /* Its own layer above the terminal area: the palette's results drop over the broadcast
       banner (z 6) and the host details (z 8), not under them (owner, 2026-11-20). */
    position: relative;
    z-index: 15;
    -webkit-user-select: none;
  }
  /* A session of a group that warns (SKEIN-44, `warn = true`): the bar leans towards the group's
     colour, as the terminal's tint does. Skein's own: Kairo has no host groups (owner,
     2026-12-15; theme-kit STYLE.md "Where the apps differ"). */
  .top-bar.warn {
    background: color-mix(in srgb, var(--bar-warn, var(--danger)) 16%, var(--bg-toolbar));
    border-bottom-color: color-mix(in srgb, var(--bar-warn, var(--danger)) 55%, var(--border-divider));
  }

  .tab-title.ended {
    color: var(--text-tertiary);
    font-style: italic;
  }
  .mark {
    flex: none;
    width: 3px;
    height: 12px;
    border-radius: 2px;
    background: var(--group-local);
  }
  .mark.ssh {
    background: var(--text-tertiary); /* group colours arrive with groups (M2) */
  }
  /* Inside a pane's tab (theme-kit's TabRow, SKEIN-18): the host's mark, the title, ○, broadcast. */
  .tab-title {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* The bar keeps the title (the focused session's) and the toolbar. */
  .unlogged,
  .mark {
    flex-shrink: 0;
  }
  /* A notice on the tab (SKEIN-27): green check done, the exit code in red, an amber dot quiet
     (macOS's system colours, as the tunnels' dots: theme-kit has no status tokens). Its own
     class: `.notice` is the status toast below, whose box (absolute, padded, bordered) the
     tab's check took on and hung over the tab strip's edge. */
  .tab-notice {
    flex: none;
    margin-left: 4px;
    font-size: 10px;
    font-weight: 600;
    line-height: 1;
  }
  .tab-notice.done {
    color: #34c759;
  }
  .tab-notice.failed {
    color: var(--danger);
  }
  /* A trigger acted: macOS's system blue (the accent is grey in some themes, Slate's). */
  .tab-notice.trigger {
    display: inline-flex;
    color: #0a84ff;
  }
  .tab-notice.quiet {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #ff9500;
  }
  .unlogged {
    font-size: 11px;
    line-height: 1;
    color: var(--text-tertiary);
  }
  .unlogged.failed {
    color: var(--group-staging);
  }
  .unencrypted {
    font-size: 11px;
    line-height: 1;
    color: var(--danger);
  }


  .bar-side {
    display: flex;
    align-items: center;
    gap: 6px;
    align-self: stretch;
  }
  .bar-left {
    flex: 1 1 0;
    min-width: 0;
  }
  .bar-right {
    flex: 0 0 auto;
    justify-content: flex-end;
    margin-left: 12px;
  }

  .connect-anchor {
    position: relative;
    display: flex;
  }


  .actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .body {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .main-col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .terminal-area {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  /* With sessions, each pane paints its own background: one surface per region. */
  .terminal-area.idle {
    background: var(--bg-code);
  }
  .empty p {
    margin: 0;
    line-height: 1.5;
  }

  /* A bar under the terminal: theme-kit's --bar-height, border included (STYLE.md, Bars). */
  .status-bar {
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 16px;
    height: var(--bar-height);
    min-height: var(--bar-height);
    padding: 0 12px;
    background: var(--bg-toolbar);
    border-top: 1px solid var(--border-divider);
    font-size: 11px;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
  .st-running,
  .st-files {
    color: var(--text-secondary);
  }
  /* The way there (SKEIN-26): the hops in the status text, the arrows dimmer. */
  .route {
    flex: none;
    max-width: 40%;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-secondary);
  }
  .route .arrow {
    color: var(--text-tertiary);
  }
  .st-disconnected,
  .st-failed {
    color: var(--group-staging);
  }
  .log {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    /* Keep the file name visible: ellipsis at the start of a long path. */
    direction: rtl;
    text-align: left;
  }
  .not-logged {
    direction: ltr;
    color: var(--group-staging);
  }
  .size {
    color: var(--text-tertiary);
    font-variant-numeric: tabular-nums;
  }

  /* theme-kit draws the dialogs (.tk-backdrop, .tk-dialog-box, .tk-dialog-actions and
     .tk-btn.tk-dialog; STYLE.md, Dialogs and popovers); over Settings' confirmations too. */
  .modal-back {
    z-index: 1000;
  }
  .modal p {
    margin: 0 0 10px;
    color: var(--text-secondary);
  }
  .modal pre {
    margin: 0;
    padding: 8px 10px;
    max-height: 160px;
    overflow: auto;
    background: var(--bg-code);
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-all;
  }
  .remember {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: -4px 0 12px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .debug-field {
    display: block;
  }
  .debug-field > span {
    display: block;
    margin-bottom: 4px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .debug-error {
    margin: -6px 0 10px;
    color: var(--danger);
    font-size: 12px;
  }
  .debug-level {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 14px;
  }
  .debug-what {
    font-size: 12px;
    color: var(--text-tertiary);
  }
  .question-input {
    width: 100%;
    height: 30px;
    margin-bottom: 12px;
    padding: 0 8px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font: inherit;
    box-sizing: border-box;
  }

  /* Over the top of the terminal area (the panes move down by the bar's height); theme-kit's
     .tk-banner draws it. */
  .broadcast-banner {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    z-index: 6;
    height: var(--bar-height);
  }
  /* The tint over an opaque ground: it lies over the terminal, which must not show through. */
  .broadcast-banner.tk-banner.tk-error {
    background:
      linear-gradient(color-mix(in srgb, var(--danger) 14%, transparent), color-mix(in srgb, var(--danger) 14%, transparent)),
      var(--bg-app);
  }

  .bc-toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    /* Beside ×, away from where a click selects the tab (Mac check of fe98c1c). */
    margin-left: 2px;
    padding: 0 2px;
    background: transparent;
    border: none;
    color: var(--text-tertiary);
    font-size: 11px;
    line-height: 1;
  }
  .bc-toggle.in {
    color: var(--danger);
  }
  /* The banner sits above the terminal, not over its first row. */
  .panes {
    position: absolute;
    inset: 0;
  }
  .terminal-area.broadcasting .panes {
    top: var(--bar-height);
  }
  /* With the banner sliding in or out (STYLE.md, Motion). */
  .panes {
    transition: top var(--motion-base, 200ms) var(--ease-standard, ease);
  }
  /* The split view lies over the terminals: its tab rows, dividers, +N strips, lists and drop
     targets take the pointer; everywhere else it goes through to the terminal (SKEIN-18). */
  .panes :global(.tk-splitview) {
    position: absolute;
    inset: 0;
    z-index: 2;
    pointer-events: none;
    /* The active tab joins the terminal under it. */
    --tk-pane-bg: var(--bg-code);
  }
  .panes :global(.tk-tabrow),
  .panes :global(.tk-split-divider),
  .panes :global(.tk-fold-strip),
  .panes :global(.tk-tabrow-list),
  .pane-empty {
    pointer-events: auto;
  }
  .pane-row {
    display: contents;
  }
  /* An empty pane (a layout made it): what to open there. */
  .pane-empty {
    position: absolute;
    inset: var(--bar-height, 26px) 0 0 0;
    display: grid;
    place-content: center;
    gap: 8px;
    background: var(--bg-code);
    color: var(--text-secondary);
    font-size: 12px;
    text-align: center;
  }
  .pane-empty p {
    margin: 0;
  }
  .pane-empty-actions {
    display: flex;
    justify-content: center;
    gap: 6px;
  }
  .pane-empty-hint {
    color: var(--text-tertiary);
    font-size: 11px;
  }
  /* Over everything while something is dragged, so the pointer reaches no terminal. */
  .drag-layer {
    position: fixed;
    inset: 0;
    z-index: 60;
    cursor: grabbing;
  }
  .notice {
    position: absolute;
    bottom: 12px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 7;
    margin: 0;
    padding: 5px 12px;
    background: var(--bg-raised);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    font-size: 12px;
  }
  .tab-title.idle {
    opacity: 0.55;
    font-style: italic;
  }
</style>
