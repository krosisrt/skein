<script lang="ts">
  /**
   * One tab's terminal: xterm.js wired to a backend session (DESIGN §3, "A session's life").
   * Output arrives as raw bytes on a Channel; input goes back through `session_write`, in order,
   * one call at a time. When the session ends, Enter reconnects.
   */
  import { onDestroy, onMount, untrack } from 'svelte';
  import Icon from './Icon.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import { iconNode } from './lucide.svelte';
  import DebugPanel from './DebugPanel.svelte';
  import { osc7Path, titleCwd } from './files';
  import { lineAt, underHome, type LocalPaths } from './localPaths';
  import { CommandWatch, ECHO_MS, echoTarget, noticeConfig, showsEcho, type Notice } from './notices';
  import { commandText } from './titleBar';
  import { windowFocus } from './focus.svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import { SearchAddon } from '@xterm/addon-search';
  import { SerializeAddon } from '@xterm/addon-serialize';
  import { Unicode11Addon } from '@xterm/addon-unicode11';
  import { WebglAddon } from '@xterm/addon-webgl';
  import { autoReconnect, endMessage, endState, failureHint, reconnectDelay, RECONNECT_MAX, type Exit } from './exit';
  import { matchShortcut } from './shortcuts';
  import type { Platform } from './platform';
  import { handedOffSessions, tabs, uniqueTitle, type Tab } from './tabs.svelte';
  import { atOpacity, contentOpacity, useBundledFont } from '@krosis/theme-kit';
  import {
    contentColors,
    dimInactive,
    resolveTerminal,
    searchDecorations,
    SKEIN_DIM_INACTIVE,
    terminalOptions,
    tintedBackground,
  } from './theme';
  import { hosts } from './hosts.svelte';
  import { appearance, hasMaterial, interfaceOptions, ui } from './interface.svelte';
  import { customSchemes } from './customSchemes.svelte';
  import { layoutMotion } from './motion.svelte';
  import { Highlighter } from './highlighter';
  import { TriggerMatcher, TriggerWatcher, type Fire } from './triggers';
  import { playSound, unlockSound } from './sound';
  import { rulesFor, type RuleSet } from './highlight';
  import { atLoginPrompt, pasteData } from './control';
  import { isMenuPress, opensMenu } from './paneMenu';
  import { aliasInput, awaitsEcho, LineTracker, matchKeys, MacroError, parseKeys, resolveSend, runMacro, showKeys, type Alias, type Macro, type Vars } from './macros';
  import { typeRefusal, withoutFinalEnter } from './snippets';
  import { Recorder, recordedName } from './recorder';
  import { requestMacroOpen } from './macroOpen';

  let {
    tab,
    active,
    os,
    confirmPaste,
    showBar = false,
    listOpen = false,
    onlist,
    covered = false,
    ask,
    onbroadcast,
    onrunmacro,
    shown = false,
    rect = null,
    framed = false,
    inset = 0,
    onfocused,
    onmenu,
    onclosepane,
    onheaddrag,
    onnotify,
    ontrigger,
  }: {
    tab: Tab;
    active: boolean;
    os: Platform;
    /** Asks the user about a multi-line paste; resolves true to paste. */
    confirmPaste: (text: string) => Promise<boolean>;
    /** The macro bar under the terminal (the toolbar's ⚡ toggles it for every tab). */
    showBar?: boolean;
    /** The macro list beside the terminals shows this tab's macros (its button on the bar, on). */
    listOpen?: boolean;
    /** The button at the right of the bar: the macro list (every macro and alias, searchable). */
    onlist?: () => void;
    /** Settings covers the terminal: it must not take the keys (they would reach a shell the
     *  user cannot see, and its log). */
    covered?: boolean;
    /** Asks the user something (a macro's {{ask:…}}, a secret's first use); null: cancelled. */
    ask: (q: { title: string; text: string; input: boolean }) => Promise<string | null>;
    /** Broadcast is on and this tab is included: what it sends, for the other tabs. */
    onbroadcast?: (data: string) => void;
    /** A macro started here; true when the app ran it in the broadcast tabs instead. */
    onrunmacro?: (name: string) => boolean;
    /** Its tab is the one showing (with its split partners). */
    shown?: boolean;
    /** Its place in the terminal area, as fractions (splits); null: hidden. */
    rect?: { x: number; y: number; w: number; h: number } | null;
    /** It shares the area with other panes: the focused one gets an outline. */
    framed?: boolean;
    /** Pixels at the top left to the pane's tab row (SKEIN-18: the rect is the whole pane). */
    inset?: number;
    /** xterm took the keys (a click in this pane). */
    onfocused?: () => void;
    /** A right-click on the terminal asks for Skein's menu at that point. */
    onmenu?: (x: number, y: number) => void;
    /** The pane's × (splits only). */
    onclosepane?: () => void;
    /** A notice for this tab that asks for an OS notification (SKEIN-27). */
    onnotify?: (n: Notice) => void;
    /** A highlight trigger that notifies matched here, in a tab not being looked at. */
    ontrigger?: (f: Fire) => void;
    /** A press on the pane's title: it may become a drag (SKEIN-9). */
    onheaddrag?: (e: PointerEvent) => void;
  } = $props();

  interface SessionInfo {
    id: number;
    title: string;
    logPath: string | null;
    logError: string | null;
    user: string;
    debugPath: string | null;
    route: string[];
  }

  let host: HTMLDivElement;
  let term: Terminal;
  let fit: FitAddon;
  let search: SearchAddon;
  /** The screen and scrollback as text, to hand a live session to another window (SKEIN-19). */
  let serializer: SerializeAddon;
  let resizeObserver: ResizeObserver | undefined;
  let highlighter: Highlighter | undefined;
  /** A highlight rule switched off for being too slow (DESIGN §7), shown under the terminal. */
  let slowRule = $state('');
  // ----- Triggers (docs/next/triggers.md): highlight rules that notify, play a sound, run a macro -----
  /** A trigger switched off in this tab for matching too often. */
  let floodRule = $state('');
  const triggerMatcher = new TriggerMatcher((name) => (floodRule = name));
  let triggerWatcher: TriggerWatcher | undefined;
  /** The rules that act, as last set: the watcher starts again only when they change. */
  let triggerKey = '';
  /** A rule here plays a sound: typing lets the page's audio start (WebKit's rule). */
  let triggerSounds = false;
  /** Debug mode's panel is open (folded: only its head shows). */
  let debugOpen = $state(true);
  /** The terminal theme's background, also behind the pane's padding (Mac check: a light host
   *  sat in a dark frame). */
  let paneBg = $state('');
  let ended = false;
  // The last output, to explain some failures (see onExit).
  let tail = '';
  const decoder = new TextDecoder();

  // Find bar (⌘F / Ctrl+Shift+F).
  let finding = $state(false);
  let query = $state('');
  let findInput: HTMLInputElement | undefined = $state();
  let resultText = $state('');

  onMount(() => {
    term = new Terminal({
      allowProposedApi: true, // unicode11 and search decorations
      // Set once: where the window has a material the background may be see-through at any time
      // (theme-kit §4b; without it the glyphs get a dark halo).
      allowTransparency: hasMaterial,
      // skein's own colours for the interface shown, until the host's settings are read.
      theme: terminalOptions(undefined, appearance()).theme,
      fontFamily: "'JetBrains Mono', ui-monospace, Menlo, 'DejaVu Sans Mono', monospace",
      fontSize: 13,
      lineHeight: 1.15,
      scrollback: 10000,
      cursorBlink: true,
      macOptionIsMeta: false,
    });
    fit = new FitAddon();
    search = new SearchAddon();
    term.loadAddon(fit);
    term.loadAddon(search);
    serializer = new SerializeAddon();
    term.loadAddon(serializer);
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = '11';
    term.open(host);
    loadWebgl();
    // OSC 133, a shell reporting its commands (SKEIN-27): exact ends, with the exit code. `B`
    // marks where the prompt ends; at `C` the command is what follows it (the cursor has moved
    // to the next line by then, so the line at the cursor is empty).
    term.parser.registerOscHandler(133, (data) => {
      const code = data.split(';')[0];
      if (code === 'B') {
        const b = term.buffer.active;
        promptEnd = { y: b.baseY + b.cursorY, x: b.cursorX };
      }
      const n = watch.osc133(Date.now(), data, code === 'C' ? typedCommand() : screenBefore());
      syncRunning();
      if (n) notice(n);
      return true;
    });
    // OSC 7, the shell's current directory (`file://host/path`): the Files panel follows it
    // (SKEIN-24). Only read, never acted on here.
    let osc7Seen = false;
    term.parser.registerOscHandler(7, (data) => {
      const p = osc7Path(data);
      // A local tab's folder is asked of the system (SKEIN-61).
      if (p && tab.kind === 'ssh') {
        osc7Seen = true;
        tab.remoteCwd = p;
      }
      return true;
    });
    // Without OSC 7, the title stock bash sets at each prompt, "user@host: ~/dir" (SKEIN-37; a
    // `~` is put under the home by the Files panel). OSC 7, once seen, wins.
    term.onTitleChange((title) => {
      if (osc7Seen || tab.kind !== 'ssh') return;
      const p = titleCwd(title);
      if (p) tab.remoteCwd = p;
    });
    highlighter = new Highlighter(term, (name) => (slowRule = name));
    triggerWatcher = new TriggerWatcher(term, triggerMatcher, onTrigger);
    term.textarea?.addEventListener('focus', () => onfocused?.());

    // App shortcuts are handled by the window; xterm must not also send them to the shell.
    term.attachCustomKeyEventHandler((e) => {
      if (matchShortcut(e, os) !== null) return false;
      if (e.type === 'keydown' && !e.repeat) {
        const m = macros.find((x) => x.keys && keyCache(x.keys) && matchKeys(e, keyCache(x.keys)!));
        if (m) {
          e.preventDefault();
          trigger(m);
          return false;
        }
      }
      return true;
    });
    term.onData(onInput);
    term.onBinary(onInput);
    term.onResize(({ cols, rows }) => {
      tab.cols = cols;
      tab.rows = rows;
      scheduleResize();
    });
    search.onDidChangeResults(({ resultIndex, resultCount }) => {
      resultText = resultCount === 0 ? 'no matches' : `${resultIndex + 1} of ${resultCount}`;
    });

    resizeObserver = new ResizeObserver(() => refit());
    resizeObserver.observe(host);
    refit();
    settingsReady = applySettings();
    // A session handed over by another window is attached, not opened (SKEIN-19).
    if (tab.adopted) void settingsReady.then(() => attach());
    else if (!tab.deferred) void settingsReady.then(() => connect());
    void watchSettings();
  });

  // ----- Per-host settings (DESIGN §6): colours, font, size, paste confirmation -----

  let confirmMultiline = true;
  let unlistenSettings: (() => void) | undefined;
  /** The host's `terminal` (theme-kit, TK3), font and size, as last read. */
  let terminalSetting: unknown = undefined;
  let fontFamily: string | undefined;
  let fontSize: number | undefined;
  /** How far this pane fades while another pane of its split has the focus (TK5). */
  let dim = $state(SKEIN_DIM_INACTIVE);
  /** The background drawn: the scheme's, leaned towards the group's colour (TK5 tint). */
  let drawnBg = $state('');
  /** The host's `terminal_tint` and `tab_color`, as last read. */
  let tintAmount: unknown = undefined;
  let tabColour: string | null = null;

  /** The tint's colour: the host's tab colour, else its folder's (Folder Settings, or the heading's line). */
  function tintColour(): string | null {
    if (tabColour) return tabColour;
    if (tab.kind !== 'ssh') return null;
    const alias = settingsAlias();
    const group = hosts.list.hosts.find((h) => h.alias === alias)?.group;
    return hosts.folder(group)?.color || null;
  }

  /** Colours for the interface shown, font and size; again when the interface changes. */
  function paintColours() {
    if (!term) return;
    const shown = appearance();
    // The terminal opacity (theme-kit T10): its own, or the window's; 100 where no material shows.
    const opacity = contentOpacity(contentColors(terminalSetting).opacity, shown, interfaceOptions());
    const resolved = resolveTerminal(terminalSetting, shown, customSchemes.byId);
    drawnBg = tintedBackground(resolved.background, tintColour(), tintAmount);
    const o = terminalOptions(terminalSetting, shown, fontFamily, fontSize, opacity, {
      custom: customSchemes.byId,
      background: drawnBg,
    });
    term.options.theme = o.theme;
    term.options.minimumContrastRatio = o.minimumContrastRatio;
    term.options.drawBoldTextInBrightColors = o.drawBoldTextInBrightColors;
    if (o.fontFamily) term.options.fontFamily = o.fontFamily;
    if (o.fontSize) term.options.fontSize = o.fontSize;
    // xterm's own background is transparent below 100 %: the pane paints the scheme colour once.
    paneBg = atOpacity(drawnBg, opacity);
    tab.bg = paneBg; // the pane's tab row joins its active tab to this (SKEIN-18)
    highlighter?.redraw();
  }
  $effect(() => {
    appearance(); // System / Light / Dark, and the OS switching
    void ui.opacity; // the window opacity, which the terminal follows unless it has its own
    void customSchemes.byId; // the user's own schemes (TK5): read, saved, imported, deleted
    void hosts.list; // the group colours a tint leans to
    untrack(() => {
      paintColours();
      // The list can come after the settings: the title bar's warning follows the colour too.
      const colour = tab.warn ? tintColour() : null;
      if (tab.warn && tab.warn.colour !== colour) tab.warn = { ...tab.warn, colour };
    });
  });

  /** The settings key: the alias for ssh tabs (its host part), "local" for local shells, a
   *  profile's or command's own name (SKEIN-46). */
  function settingsAlias(): string {
    if (tab.kind === 'local') return tab.target || 'local';
    if (!tab.target) return 'local';
    return tab.target.replace(/^.*@/, '').replace(/^\[([^\]]+)\].*$/, '$1').replace(/:\d+$/, '');
  }

  async function applySettings() {
    try {
      const resolved = await invoke<{ key: string; value: unknown; origin?: { kind: string; name?: string } }[]>('host_settings', {
        alias: settingsAlias(),
      });
      const get = (k: string) => resolved.find((r) => r.key === k)?.value;
      terminalSetting = get('terminal');
      const size = Number(get('font_size'));
      fontSize = size >= 6 && size <= 48 ? size : undefined;
      const font = get('font');
      const family = typeof font === 'string' && font ? font : undefined;
      // A font Skein ships (Cascadia, theme-kit 0.3.1) is loaded only when chosen, and before
      // xterm sees the name: xterm measures a cell when the family changes, so the faces must be
      // in by then. Skein's default stack does not name Cascadia, so nothing loads unasked.
      await useBundledFont(family);
      fontFamily = family;
      dim = dimInactive(terminalSetting);
      tintAmount = get('terminal_tint');
      tabColour = typeof get('tab_color') === 'string' ? (get('tab_color') as string) : null;
      // `warn` (SKEIN-44): the title bar takes the tint's colour and names the group that set it
      // (the host's heading when the host or [defaults] did).
      const warn = resolved.find((r) => r.key === 'warn');
      if (warn?.value === true) {
        const heading = tab.kind === 'ssh' ? (hosts.list.hosts.find((h) => h.alias === settingsAlias())?.group ?? null) : null;
        tab.warn = { label: warn.origin?.kind === 'group' ? (warn.origin.name ?? heading) : heading, colour: tintColour() };
      } else if (tab.warn) tab.warn = null;
      paintColours();
      confirmMultiline = get('confirm_paste') !== false;
      reconnectMode = get('reconnect');
      noticesMode = typeof get('notices') === 'string' ? (get('notices') as string) : 'badge';
      watch.cfg = noticeConfig(get('notice_after_s'), get('notice_quiet_s'), get('prompt'));
      // The tab's mark follows the host's colour, a removed one too (it kept the old colour).
      tab.color = typeof get('tab_color') === 'string' ? (get('tab_color') as string) : null;
      refit();
      const { sets } = await invoke<{ sets: RuleSet[] }>('rules_list');
      const rules = rulesFor(sets, get('highlight_sets'));
      const errors = highlighter?.setRules(rules) ?? [];
      for (const e of errors) console.warn(`highlight rule ${e.name}: ${e.error}`);
      slowRule = '';
      // `triggers = false` here: the colours stay, nothing acts.
      const acting = get('triggers') === false ? [] : rules.filter((r) => r.enabled !== false && r.trigger);
      const key = JSON.stringify(acting);
      if (key !== triggerKey) {
        triggerKey = key;
        triggerMatcher.setRules(acting);
        triggerWatcher?.resync();
        triggerSounds = acting.some((r) => !!r.trigger?.sound);
        floodRule = '';
      }
      const hm = await invoke<{ macros: Macro[]; aliases: Alias[] }>('host_macros', { alias: settingsAlias() });
      macros = hm.macros;
      aliases = hm.aliases;
    } catch (err) {
      console.warn('host settings unavailable:', err);
    }
  }

  async function watchSettings() {
    try {
      const { listen } = await import('@tauri-apps/api/event');
      unlistenSettings = await listen('hosts-changed', () => void applySettings());
    } catch {
      /* outside Tauri */
    }
  }

  onDestroy(() => {
    clearInterval(noticeTimer);
    folderTimers.forEach(clearTimeout);
    resizeObserver?.disconnect();
    unlistenSettings?.();
    highlighter?.dispose();
    triggerWatcher?.dispose();
    cancelReconnect();
    // A session handed over to another window lives on there.
    if (tab.sessionId !== null && !tab.handedOff && !handedOffSessions.has(tab.sessionId)) void invoke('session_close', { id: tab.sessionId });
    term?.dispose();
  });

  // Becoming the visible tab: fit to the space and take the keyboard.
  $effect(() => {
    if (active && term) {
      refit();
      takeFocus();
    }
  });

  // A restored session connects when its tab is first shown (with its split partners).
  $effect(() => {
    if (shown && term && tab.deferred) {
      tab.deferred = false;
      void settingsReady.then(() => connect());
    }
  });

  // A new size from the split: fit again.
  $effect(() => {
    void rect?.w;
    void rect?.h;
    if (shown && term) queueMicrotask(refit);
  });
  let settingsReady: Promise<void> = Promise.resolve();

  /** WebGL renderer when the WebView offers it; xterm's DOM renderer otherwise (DESIGN §2). */
  function loadWebgl() {
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch (err) {
      console.warn('WebGL renderer unavailable, using the DOM renderer:', err);
    }
  }

  /** A size change during a layout move (the host list sliding): measured once it is over. */
  let refitPending = false;
  $effect(() => {
    if (layoutMotion.moving === 0 && refitPending) {
      refitPending = false;
      untrack(refit);
    }
  });

  function refit() {
    if (!term || host.clientWidth === 0 || host.clientHeight === 0) return;
    if (layoutMotion.moving > 0) {
      refitPending = true;
      return;
    }
    try {
      fit.fit();
    } catch {
      /* not laid out yet */
    }
  }

  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  function scheduleResize() {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      if (tab.sessionId !== null && !ended) {
        void invoke('session_resize', { id: tab.sessionId, cols: term.cols, rows: term.rows }).catch(() => {});
      }
    }, 60);
  }

  // ----- Reconnect (`reconnect = "auto"`, DESIGN §6) -----

  let reconnectMode: unknown = 'manual';
  let connectedAt = 0;
  let attempt = 0;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let countdownTimer: ReturnType<typeof setInterval> | undefined;

  function cancelReconnect() {
    clearTimeout(reconnectTimer);
    clearInterval(countdownTimer);
    reconnectTimer = undefined;
    countdownTimer = undefined;
  }

  function scheduleReconnect() {
    const delay = reconnectDelay(attempt);
    attempt++;
    let left = delay;
    const say = () => term.write(`\r\x1b[2K\x1b[2m[reconnecting in ${left} s (try ${attempt} of ${RECONNECT_MAX}): Enter now, Esc stops]\x1b[0m`);
    say();
    countdownTimer = setInterval(() => {
      left--;
      if (left > 0) say();
    }, 1000);
    reconnectTimer = setTimeout(() => {
      cancelReconnect();
      term.write('\r\n');
      void connect();
    }, delay * 1000);
  }

  /** This pane's screen and scrollback, and the session's user, for the window it moves to. */
  export function handOver(): { screen: string; user: string } {
    return { screen: serializer.serialize(), user: sessionUser };
  }

  /** Takes over a session another window handed over: its screen first, then its output from
   *  here on (the backend held it meanwhile), then this pane's size for the PTY. */
  async function attach() {
    const a = tab.adopted;
    if (!a) return;
    ended = false;
    unacked = 0;
    tab.sessionId = a.sessionId;
    tab.logPath = a.logPath;
    tab.logError = a.logError;
    tab.debugPath = a.debugPath ?? null;
    tab.route = a.route ?? [];
    sessionUser = a.user;
    tab.user = a.user;
    tab.state = 'running';
    term.write(a.screen);
    const output = new Channel<ArrayBuffer>();
    output.onmessage = (buf) => {
      const bytes = new Uint8Array(buf);
      term.write(bytes, () => acknowledge(bytes.length));
      const text = decoder.decode(bytes, { stream: true });
      tail = (tail + text).slice(-2048);
      for (const l of outputListeners) l(text);
    };
    const events = new Channel<({ kind: 'exit' } & Exit) | { kind: 'log'; path: string } | { kind: 'logerror'; message: string }>();
    events.onmessage = (ev) => {
      if (ev.kind === 'log') tab.logPath = ev.path;
      else if (ev.kind === 'logerror') {
        tab.logFailed = true;
        tab.logError = ev.message;
      } else onExit(ev);
    };
    try {
      await invoke('session_attach', { id: a.sessionId, output, events });
      tab.adopted = undefined;
      connectedAt = Date.now();
      tab.connectedAt = connectedAt;
      // The window it left drops its tab once it hears this.
      const { emit } = await import('@tauri-apps/api/event');
      await emit('session-adopted', a.sessionId);
      scheduleResize();
    } catch (err) {
      ended = true;
      tab.state = 'failed';
      tab.endText = String(err);
    }
  }

  async function connect() {
    cancelReconnect();
    ended = false;
    macroError = ''; // the last session's
    unacked = 0;
    tab.logFailed = false;
    tab.state = 'starting';
    tab.endText = null;
    tab.cols = term.cols;
    tab.rows = term.rows;
    let exitedEarly: Exit | null = null;

    const output = new Channel<ArrayBuffer>();
    output.onmessage = (buf) => {
      const bytes = new Uint8Array(buf);
      term.write(bytes, () => acknowledge(bytes.length));
      const text = decoder.decode(bytes, { stream: true });
      tail = (tail + text).slice(-2048);
      for (const l of outputListeners) l(text);
    };
    const events = new Channel<({ kind: 'exit' } & Exit) | { kind: 'log'; path: string } | { kind: 'logerror'; message: string }>();
    events.onmessage = (ev) => {
      if (ev.kind === 'log') {
        tab.logPath = ev.path;
        return;
      }
      if (ev.kind === 'logerror') {
        tab.logFailed = true;
        tab.logError = ev.message;
        return;
      }
      if (tab.sessionId === null) exitedEarly = ev; // before session_open returned
      else onExit(ev);
    };

    // A local tab with a target runs a profile or a command of the store (SKEIN-46).
    const request =
      tab.kind === 'local' ? { kind: 'local', cwd: tab.cwd ?? null, profile: tab.target ?? null } : { kind: 'ssh', target: tab.target, debug: tab.debug ?? 0 };
    try {
      const info = await invoke<SessionInfo>('session_open', {
        request,
        tab: tab.kind === 'local' && !tab.target ? '' : tab.title, // local: the backend names it after the shell
        cols: term.cols,
        rows: term.rows,
        output,
        events,
      });
      tab.sessionId = info.id;
      if (tab.kind === 'local' && tab.title.startsWith('shell')) {
        tab.title = uniqueTitle(info.title, tabs.tabs.filter((t) => t.key !== tab.key).map((t) => t.title));
      }
      tab.logPath = info.logPath;
      tab.logError = info.logError;
      if (tab.debug) tab.debugPath = info.debugPath;
      tab.route = info.route;
      sessionUser = info.user;
      tab.user = info.user;
      tab.state = 'running';
      connectedAt = Date.now();
      tab.connectedAt = connectedAt;
      if (exitedEarly) onExit(exitedEarly);
      folderSoon();
    } catch (err) {
      ended = true;
      tab.state = 'failed';
      tab.endText = String(err);
      term.write(`\r\n\x1b[31m${String(err)}\x1b[0m\r\n\x1b[2mPress Enter to try again.\x1b[0m\r\n`);
    }
  }

  // Flow control: tell the backend what xterm has processed, in batches (skein::pty docs).
  const ACK_EVERY = 128 * 1024;
  let unacked = 0;
  function acknowledge(n: number) {
    unacked += n;
    if (unacked >= ACK_EVERY && tab.sessionId !== null) {
      const bytes = unacked;
      unacked = 0;
      void invoke('session_ack', { id: tab.sessionId, bytes }).catch(() => {});
    }
  }

  function onExit(exit: Exit) {
    ended = true;
    running?.stop.abort(SESSION_ENDED);
    tab.state = endState(tab.kind, exit);
    tab.endText = endMessage(tab.state, exit);
    const close = os === 'mac' ? '⌘W' : 'Ctrl+Shift+W';
    const ran = connectedAt ? Date.now() - connectedAt : 0;
    connectedAt = 0;
    tab.connectedAt = null;
    watch.stop();
    syncRunning();
    // A session that stayed up a minute starts a fresh run of tries.
    if (ran >= 60_000) attempt = 0;
    const retry = autoReconnect(tab.kind, tab.state, reconnectMode, ran, attempt);
    // With a reconnect coming, its countdown is the one hint (Mac check of fe98c1c).
    term.write(retry ? `\r\n\x1b[2m[${tab.endText}.]\x1b[0m\r\n` : `\r\n\x1b[2m[${tab.endText}. Enter reconnects, ${close} closes the tab.]\x1b[0m\r\n`);
    const hint = failureHint(tab.kind, exit, tail, os, tab.route ?? []);
    if (hint) term.write(`\x1b[33m${hint}\x1b[0m\r\n`);
    // Debug mode: ssh writes its own messages to the debug file (-E), not here (the Mac look).
    if (tab.debug && tab.state !== 'closed') term.write(`\x1b[2m[ssh's own messages are in the debug panel below.]\x1b[0m\r\n`);
    tail = '';
    if (tab.sessionId !== null) {
      void invoke('session_close', { id: tab.sessionId });
      tab.sessionId = null;
    }
    if (retry) scheduleReconnect();
    else attempt = 0;
  }

  // Input: one write in flight at a time, so keystrokes arrive in order.
  let pending = '';
  let writing = false;
  /** Keys typed while an Enter waits for its line's echo (`holdForEcho`): sent after it, in order. */
  let held: string[] | null = null;
  function onInput(data: string) {
    if (held) held.push(data);
    else input(data, false);
  }
  /** An Enter that would expand an alias, typed before the remote echoed the line (fast typing:
   *  the echo is a round trip behind), waits until the screen shows the line, up to ECHO_MS; a
   *  line that never shows (a password) then goes as typed. What is typed meanwhile follows it. */
  async function holdForEcho(data: string) {
    held = [];
    const until = Date.now() + ECHO_MS;
    while (!ended && Date.now() < until && awaitsEcho(data, line, aliasContext())) await new Promise((r) => setTimeout(r, 15));
    const after = held;
    held = null;
    if (ended) return; // an Enter typed for the shell must not reconnect
    input(data, true);
    for (const d of after) onInput(d);
  }
  function aliasContext() {
    return { aliases, fullscreen: term.buffer.active.type === 'alternate', screenBefore: screenBefore() };
  }
  function input(data: string, waited: boolean) {
    if (triggerSounds) unlockSound();
    if (ended) {
      if (data === '\r') reconnect();
      else if (data === '\x1b' && reconnectTimer) {
        cancelReconnect();
        attempt = 0;
        term.write('\r\x1b[2K\x1b[2m[automatic reconnect stopped: Enter reconnects]\x1b[0m\r\n');
      }
      return;
    }
    const ctx = aliasContext();
    if (!waited && awaitsEcho(data, line, ctx)) {
      void holdForEcho(data);
      return;
    }
    watchKeys(data);
    const typedBefore = line.clean ? line.line : null;
    const before = ctx.screenBefore;
    const instead = aliasInput(data, line, ctx);
    if (recorder) {
      recorder.key(data, { screenBefore: before, fullscreen: ctx.fullscreen, loginPrompt: atLoginPrompt(tail), sent: instead ?? data, typed: typedBefore });
      recState = { lines: recorder.lines, leftOut: recorder.leftOut, paused: recorder.paused };
    }
    pending += instead ?? data;
    void flushInput();
    if (tabs.broadcast && tab.inBroadcast) onbroadcast?.(instead ?? data);
  }

  /** Input from broadcast (another tab): sent as is, no aliases; this tab's line copy is
   *  unsure from now on. */
  export function inject(data: string) {
    if (ended || tab.sessionId === null) return;
    watchKeys(data);
    line.typed('\x1b');
    pending += data;
    void flushInput();
  }

  /** Keys about to be sent, typed here, from another tab or by a macro: an Enter starts a command
   *  for notices and the title bar (SKEIN-27, 44), another key typed at a prompt ends the one
   *  running (SKEIN-48). The line as the screen shows it, never the keys (D7). */
  function watchKeys(data: string) {
    const alt = term.buffer.active.type === 'alternate';
    if (data.includes('\r')) {
      watch.enter(Date.now(), screenBefore(), alt);
      folderSoon();
    } else {
      const n = watch.typing(Date.now(), lineToCursor(), alt);
      if (n) notice(n);
    }
    syncRunning();
  }

  /** A macro from this tab's keys or bar: the app may run it in every broadcast tab. */
  function trigger(m: Macro) {
    if (onrunmacro?.(m.name)) return;
    void startMacro(m);
  }

  // ----- Aliases (DESIGN §9): what was typed since Enter, and the screen to check it against -----

  let aliases = $state.raw<Alias[]>([]);
  const line = new LineTracker();

  /** The cursor's logical line, up to the cursor. */
  function screenBefore(): string {
    const buf = term.buffer.active;
    let y = buf.baseY + buf.cursorY;
    let text = buf.getLine(y)?.translateToString(false, 0, buf.cursorX) ?? '';
    while (y > 0 && buf.getLine(y)?.isWrapped) {
      y--;
      text = (buf.getLine(y)?.translateToString(false) ?? '') + text;
    }
    return text;
  }

  /** What the running macro has sent since its last Enter, to know when the screen shows it. */
  let macroLine = '';
  /** Text from skein itself (a macro): queued with the keystrokes, in order. Each Enter in it
   *  starts a command as a typed one does, once the screen shows its line (SKEIN-48). */
  async function sendText(text: string) {
    if (ended || tab.sessionId === null) throw new MacroError('the session has ended');
    line.typed('\x1b'); // the line is no longer what was typed
    const parts = text.split('\r');
    for (let i = 0; i < parts.length; i++) {
      if (i > 0) {
        await echoed(macroLine);
        watchKeys('\r');
        macroLine = '';
        pending += '\r';
      }
      if (parts[i]) watchKeys(parts[i]);
      macroLine += parts[i];
      pending += parts[i];
      await flushInput();
    }
  }

  /** Before an Enter Skein sends (a macro, `skein run`): waits, up to ECHO_MS, until the screen
   *  shows `sent` (what was sent since the last Enter), so the command is read from the screen
   *  as for a typed Enter (D7). Not held when the shell reports its commands (OSC 133), a
   *  full-screen program has the screen, or what the screen will show cannot be known. */
  async function echoed(sent: string) {
    const want = watch.reports || term.buffer.active.type === 'alternate' ? null : echoTarget(sent);
    if (!want) return;
    const until = Date.now() + ECHO_MS;
    while (!ended && Date.now() < until && !showsEcho(screenBefore(), want)) await new Promise((r) => setTimeout(r, 15));
  }

  // ----- Macros (DESIGN §9) -----

  let macros = $state<Macro[]>([]);
  let running = $state<{ name: string; stop: AbortController } | null>(null);
  let macroError = $state('');
  /** Why a macro was stopped, when it was not the user. */
  const SESSION_ENDED = 'the session has ended';
  // The bar closed from the toolbar closes in every tab: a macro's old error (often a session
  // that ended) no longer holds it open in the others. A later error still shows.
  $effect(() => {
    if (!showBar) macroError = '';
  });
  let sessionUser = '';
  const outputListeners = new Set<(text: string) => void>();

  // ----- Notices (SKEIN-27, docs/next/notices.md) -----
  const watch = new CommandWatch();
  let noticesMode = 'badge';
  outputListeners.add(() => watch.output(Date.now()));
  /** The cursor's line up to the cursor, for the prompt check: a right prompt (Powerlevel10k,
   *  starship, fish) is drawn after the cursor, so the whole line would not end like a prompt
   *  (SKEIN-48). */
  function lineToCursor(): string {
    const buf = term.buffer.active;
    return buf.getLine(buf.baseY + buf.cursorY)?.translateToString(false, 0, buf.cursorX) ?? '';
  }
  /** A command ended (or went quiet): marked on the tab when it is in the background, which is
   *  not shown or in a window that is not focused (owner, 2026-12-13); an OS notification too
   *  when the tab or its host asks. */
  function notice(n: Notice) {
    if (noticesMode === 'off' && tab.notify !== true) return;
    if (shown && windowFocus.focused) return;
    tab.notice = { ...n, at: Date.now() };
    if (tab.notify ?? noticesMode === 'notify') onnotify?.(n);
  }
  const noticeTimer = setInterval(() => {
    if (!term) return;
    const n = watch.tick(Date.now(), lineToCursor(), term.buffer.active.type === 'alternate');
    syncRunning();
    if (n) notice(n);
  }, 1000);

  // ----- The title bar's "what runs here" (SKEIN-44) -----

  /** Where the prompt ended (OSC 133 `B`), to read the command at `C`. */
  let promptEnd: { y: number; x: number } | null = null;
  /** The command typed after the prompt, up to the end of its line (wrapped lines included);
   *  the line at the cursor when the shell sent no `B`. */
  function typedCommand(): string {
    const b = term.buffer.active;
    const at = promptEnd;
    promptEnd = null;
    if (!at) return screenBefore();
    let y = at.y;
    let text = b.getLine(y)?.translateToString(true, at.x) ?? '';
    while (b.getLine(y + 1)?.isWrapped) {
      y++;
      text += b.getLine(y)?.translateToString(true) ?? '';
    }
    return text.trim() || screenBefore();
  }
  /** The watch's command on the tab, without its prompt; none once the session has ended. */
  function syncRunning() {
    const c = ended ? null : watch.current;
    if (!c) {
      if (tab.running) tab.running = null;
    } else if (tab.running?.since !== c.since) {
      tab.running = { command: commandText(c.command, watch.cfg.prompt), since: c.since };
    }
  }

  /** The title bar's Dismiss (SKEIN-48): what Skein took for a running command is forgotten,
   *  for when it is wrong (a prompt it does not know). Nothing is sent to the session. */
  export function dismissRunning() {
    watch.forget();
    syncRunning();
  }

  /** Connects an ended session again, as Enter in it does (the title bar's Reconnect). */
  export function reconnect() {
    if (!ended || tab.state === 'starting') return;
    term.write('\r\n');
    void connect();
  }
  // Looked at: the mark goes.
  $effect(() => {
    if (shown && windowFocus.focused && tab.notice) tab.notice = null;
  });

  /** A highlight trigger matched here: its actions. Paused while a macro runs in this tab, so
   *  the macro's own output cannot fire it again. */
  function onTrigger(f: Fire) {
    if (running || ended) return;
    const t = f.rule.trigger;
    const looking = shown && windowFocus.focused;
    // No OS notification for the tab being looked at (choice 3a); the sound and macro still run.
    if (t.notify && !looking) ontrigger?.(f);
    if (t.sound) playSound(t.sound);
    if (t.macro) void triggerMacro(t.macro, f.rule.name);
    if (!looking) tab.notice = { kind: 'trigger', exit: null, ranMs: 0, command: f.rule.name, at: Date.now() };
  }
  /** Macros a trigger named that do not exist: said once each. */
  const missingMacros = new Set<string>();
  /** A trigger's macro, found by name among the host's macros, else among all of them. Never
   *  broadcast; a secret in it asks every time (choice 2a). */
  async function triggerMacro(name: string, rule: string) {
    let m = macros.find((x) => x.name === name);
    if (!m) {
      try {
        const list = await invoke<{ files: { macro: Macro | null }[] }>('macros_list');
        m = list.files.map((f) => f.macro).find((x): x is Macro => !!x && x.name === name);
      } catch {
        /* said below */
      }
    }
    if (!m) {
      if (!missingMacros.has(name)) {
        missingMacros.add(name);
        macroError = `Trigger “${rule}”: there is no macro named “${name}”.`;
      }
      return;
    }
    void startMacro(m, rule);
  }
  const parsedKeys = new Map<string, ReturnType<typeof parseKeys>>();
  function keyCache(spec: string) {
    if (!parsedKeys.has(spec)) parsedKeys.set(spec, parseKeys(spec));
    return parsedKeys.get(spec);
  }
  /** Secrets confirmed for this host in this run of the app (DESIGN §8: ask the first time). */
  const confirmedSecrets = new Set<string>();

  /** What a macro's placeholders take in this tab: {{host}}, {{user}}, {{clipboard}}, {{ask:…}}. */
  function macroVars(m: Macro): Vars {
    return {
      host: settingsAlias(),
      user: sessionUser,
      clipboard: async () => {
        try {
          const { readText } = await import('@tauri-apps/plugin-clipboard-manager');
          return (await readText()) ?? '';
        } catch {
          return '';
        }
      },
      ask: (label) => ask({ title: m.name, text: label, input: true }),
    };
  }

  /** `trigger`: the rule that started it (a secret then asks every time). */
  async function startMacro(m: Macro, trigger?: string) {
    if (running) return;
    macroError = '';
    const stop = new AbortController();
    running = { name: m.name, stop };
    macroLine = '';
    try {
      await runMacro(
        m,
        {
          ...macroVars(m),
          send: sendText,
          sendSecret: async (name) => {
            const host = settingsAlias();
            // A trigger's macro asks every time: the remote writes the line that runs it, so any
            // program there could print it (choice 2a).
            if (trigger || !confirmedSecrets.has(name)) {
              const text = trigger
                ? `The trigger “${trigger}” runs ${m.name}: send the secret “${name}” to ${host}?`
                : `Send the secret “${name}” to ${host}?`;
              const ok = await ask({ title: m.name, text, input: false });
              if (ok === null) throw new MacroError(`${m.name}: the secret was not sent`);
              if (!trigger) confirmedSecrets.add(name);
            }
            await flushInput();
            if (stop.signal.aborted || tab.sessionId === null) throw new MacroError('the session has ended');
            // What the screen shows of a secret is not known here: the next Enter is not held.
            macroLine = '';
            await invoke('session_send_secret', { id: tab.sessionId, name });
          },
          onOutput: (cb) => {
            outputListeners.add(cb);
            return () => outputListeners.delete(cb);
          },
        },
        stop.signal,
      );
    } catch (e) {
      macroError = stop.signal.reason === SESSION_ENDED ? `${m.name}: ${SESSION_ENDED}` : e instanceof Error ? e.message : String(e);
    } finally {
      running = null;
      takeFocus();
    }
  }

  // ----- Called by the app: the palette lists and runs macros -----

  export function macroList(): Macro[] {
    return macros;
  }

  export function runMacroNamed(name: string) {
    const m = macros.find((x) => x.name === name);
    if (m) void startMacro(m);
  }

  /** The macro list's Type (⌥-click, SKEIN-30): the macro's text typed into this tab without
   *  the final Enter, so the line can be changed before it runs. Only a macro of `send` steps
   *  without a secret. Returns why it was not typed, or null (typed, or the user cancelled an
   *  {{ask:…}}). */
  export async function typeMacro(m: Macro): Promise<string | null> {
    const refused = typeRefusal(m);
    if (refused) return refused;
    if (ended || tab.sessionId === null || tab.state !== 'running') return 'the tab is not running';
    if (term.buffer.active.type === 'alternate') return 'a full-screen program is running in this tab';
    let text = '';
    for (const step of m.steps) {
      if (!('send' in step)) continue;
      const parts = await resolveSend(step.send, macroVars(m));
      if (parts === null) return null;
      for (const p of parts) {
        if ('secret' in p) return typeRefusal({ ...m, steps: [{ send: '{{secret:x}}' }] });
        text += p.text;
      }
    }
    inject(withoutFinalEnter(text));
    takeFocus();
    return null;
  }

  /** The aliases that expand in this tab, the one that wins for each word (SKEIN-49: Snippets
   *  lists them first). */
  export function aliasList(): Alias[] {
    return aliases;
  }

  /** The host an alias for "this host only" names (`hosts = [...]` in aliases.toml), as the
   *  aliases of this tab are looked up. */
  export function aliasHost(): string {
    return settingsAlias();
  }

  /** A click on an alias in Snippets (SKEIN-49): its text typed into this tab, without Enter.
   *  Returns why it was not typed, or null. */
  export function typeText(text: string): string | null {
    if (ended || tab.sessionId === null || tab.state !== 'running') return 'the tab is not running';
    if (term.buffer.active.type === 'alternate') return 'a full-screen program is running in this tab';
    inject(text);
    takeFocus();
    return null;
  }

  // ----- Recording a macro (SKEIN-30): this tab's typed lines, in memory until Stop -----

  let recorder: Recorder | null = null;
  let recState = $state<{ lines: number; leftOut: number; paused: boolean } | null>(null);

  export function recording(): boolean {
    return recorder !== null;
  }

  export function startRecording() {
    if (recorder || ended) return;
    recorder = new Recorder();
    recState = { lines: 0, leftOut: 0, paused: false };
    takeFocus();
  }

  /** Stops and opens what was recorded in Settings › Macros as a new draft (nothing saved). */
  export function stopRecording() {
    const r = recorder;
    recorder = null;
    recState = null;
    takeFocus();
    if (!r || !r.steps.length) return;
    void requestMacroOpen({
      draft: {
        name: recordedName(),
        bar: false,
        steps: r.steps,
        ...(tab.kind === 'ssh' ? { hosts: [settingsAlias()] } : { where: 'local' as const }),
      },
    }).catch((e) => (macroError = `the recording could not be opened: ${e}`));
  }

  export function discardRecording() {
    recorder = null;
    recState = null;
    takeFocus();
  }

  /** Settings › Macros' Run on the current tab: the macro as it stands in the editor (SKEIN-13). */
  export function runMacroNow(m: Macro) {
    void startMacro(m);
  }

  async function flushInput() {
    if (writing || tab.sessionId === null) return;
    writing = true;
    try {
      while (pending && tab.sessionId !== null) {
        const data = pending;
        pending = '';
        await invoke('session_write', { id: tab.sessionId, data });
      }
    } catch (err) {
      console.error('session_write failed:', err);
    } finally {
      writing = false;
    }
  }

  /** Text from another app (`skein run`, SKEIN-2), after the sheet if one was due. A new tab
   *  (`fresh`) first waits for its shell: output, then 400 ms of quiet. Refuses, with the
   *  reason, when the tab is not running, a full-screen program has it, or it waits at a login
   *  question (the text would be the answer). Sent as is (no aliases, no broadcast); Skein logs
   *  output only, so it reaches the log only as the shell's echo. Returns null when sent. */
  export async function runFromApp(text: string, enter: boolean, fresh: boolean): Promise<string | null> {
    if (fresh) {
      const ready = await settled(fresh && tab.kind === 'ssh' ? 60_000 : 15_000);
      if (!ready) return 'the new tab did not show a prompt in time; nothing was sent';
    }
    if (ended || tab.sessionId === null || tab.state !== 'running') return 'the tab is not running';
    if (term.buffer.active.type === 'alternate') return 'a full-screen program is running in that tab; nothing was sent';
    if (atLoginPrompt(tail)) return 'the tab is waiting at a login question; nothing was sent';
    const data = pasteData(text, false, term.modes.bracketedPasteMode);
    inject(data);
    if (enter) {
      // The Enter once the screen shows the line, so the command is read as for a typed Enter
      // (SKEIN-48).
      await echoed(data);
      inject('\r');
    }
    return null;
  }

  /** Resolves true once the session runs, has printed something and then been quiet. */
  function settled(limit: number): Promise<boolean> {
    return new Promise((resolve) => {
      const start = Date.now();
      let last = 0;
      const seen = (_: string) => (last = Date.now());
      outputListeners.add(seen);
      if (tail) last = Date.now();
      const timer = setInterval(() => {
        const now = Date.now();
        const done = tab.state === 'running' && last > 0 && now - last >= 400;
        if (done || ended || now - start > limit) {
          clearInterval(timer);
          outputListeners.delete(seen);
          resolve(done);
        }
      }, 100);
    });
  }

  // Native paste (⌘V through the Edit menu): multi-line text asks first.
  async function onPasteEvent(e: ClipboardEvent) {
    const text = e.clipboardData?.getData('text/plain') ?? '';
    // One line, or this host does not ask: xterm pastes it.
    if (!confirmMultiline || (!text.includes('\n') && !text.includes('\r'))) return;
    e.preventDefault();
    e.stopPropagation();
    await pasteText(text);
  }

  // ----- Called by the app (shortcuts) -----

  export async function pasteText(text: string) {
    if (!text) return;
    if (confirmMultiline && /[\r\n]/.test(text) && !(await confirmPaste(text))) {
      takeFocus();
      return;
    }
    term.paste(text); // bracketed paste when the remote asked for it
    takeFocus();
  }

  // Right-click (SKEIN-5), before xterm sees it: the press must not reach the program or change
  // the selection that Copy takes.
  const takesMenu = (e: MouseEvent) => opensMenu(term?.modes.mouseTrackingMode ?? 'none', e.shiftKey);
  function onMenuPress(e: MouseEvent) {
    if (isMenuPress(e, os) && takesMenu(e)) e.stopPropagation();
  }
  function onMenu(e: MouseEvent) {
    if (!takesMenu(e)) return;
    e.preventDefault();
    e.stopPropagation();
    onmenu?.(e.clientX, e.clientY);
  }

  // ----- A local tab's folder and paths (SKEIN-61) -----

  /** The line of output at a point of the window, and the character there. */
  function outputAt(x: number, y: number) {
    const r = term?.element?.querySelector('.xterm-screen')?.getBoundingClientRect();
    if (!r || x < r.left || y < r.top || x >= r.right || y >= r.bottom) return null;
    const row = Math.floor(((y - r.top) / r.height) * term.rows);
    return lineAt(term.buffer.active, term.buffer.active.viewportY + row, Math.floor(((x - r.left) / r.width) * term.cols));
  }

  /** Where a local tab is, and the file that the selection, else the text at a point, names. */
  export async function localPaths(at?: { x: number; y: number }): Promise<LocalPaths | null> {
    const id = tab.sessionId;
    if (tab.kind !== 'local' || id === null || ended) return null;
    const ask = (text: string | null, col: number | null) => invoke<LocalPaths>('local_paths', { id, text, col }).catch(() => null);
    const selected = at ? selection().trim() : '';
    const under = at ? outputAt(at.x, at.y) : null; // before waiting: the output may move on
    let found = selected ? await ask(selected, null) : null;
    if (!found?.path) found = await ask(under?.text ?? null, under?.col ?? null);
    if (found?.cwd) tab.remoteCwd = underHome(found.cwd, found.home);
    return found;
  }

  /** The title bar's folder: asked again after an Enter, once a `cd` has had time to act, and
   *  once more for a slower one. */
  let folderTimers: ReturnType<typeof setTimeout>[] = [];
  function folderSoon() {
    if (tab.kind !== 'local') return;
    folderTimers.forEach(clearTimeout);
    folderTimers = [250, 1500].map((ms) => setTimeout(() => void localPaths(), ms));
  }

  /** ⌘-click (Ctrl on Linux) on a path in a local tab shows it in Finder; it never opens it. */
  function onPathClick(e: MouseEvent) {
    if (e.button !== 0 || !(os === 'mac' ? e.metaKey : e.ctrlKey) || tab.kind !== 'local' || !takesMenu(e)) return;
    void localPaths({ x: e.clientX, y: e.clientY }).then((p) => {
      if (p?.path) return invoke('local_show', { path: p.path, inside: false });
    });
  }

  /** The menu's Select All (SKEIN-50): the whole buffer, scrollback too, as xterm's ⌘A. */
  export function selectAll() {
    term?.selectAll();
    takeFocus();
  }

  export function selection(): string {
    return term?.hasSelection() ? term.getSelection() : '';
  }

  export function focus() {
    takeFocus();
  }

  function takeFocus() {
    if (!covered) term?.focus();
  }

  /** The last `n` lines of the scrollback, wrapped rows joined (the rule editor's preview). */
  export function recentLines(n = 200): string[] {
    if (!term) return [];
    const buf = term.buffer.active;
    const out: string[] = [];
    for (let y = 0; y < buf.length; y++) {
      const line = buf.getLine(y);
      if (!line) continue;
      const text = line.translateToString(true);
      if (line.isWrapped && out.length) out[out.length - 1] += text;
      else out.push(text);
    }
    while (out.length && !out[out.length - 1].trim()) out.pop();
    return out.slice(-n);
  }

  export function openFind() {
    finding = true;
    const sel = selection();
    if (sel && !sel.includes('\n')) query = sel;
    queueMicrotask(() => findInput?.select());
  }

  function find(backwards = false) {
    if (!query) {
      search.clearDecorations();
      resultText = '';
      return;
    }
    const opts = { decorations: searchDecorations, incremental: !backwards };
    if (backwards) search.findPrevious(query, opts);
    else search.findNext(query, opts);
  }

  function closeFind() {
    finding = false;
    search.clearDecorations();
    resultText = '';
    takeFocus();
  }

  function onFindKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      find(e.shiftKey);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      closeFind();
    }
  }
</script>

<div
  class="pane"
  class:shown
  class:focused={framed && active}
  class:framed
  style:background={paneBg || null}
  style:left={rect ? `${rect.x * 100}%` : null}
  style:top={rect ? `calc(${rect.y * 100}% + ${inset}px)` : null}
  style:width={rect ? `${rect.w * 100}%` : null}
  style:height={rect ? `calc(${rect.h * 100}% - ${inset}px)` : null}
  style:--debug-h={tab.debug ? (debugOpen ? 'var(--debug-height)' : 'var(--bar-height)') : null}
>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="xterm-host" class:with-bar={showBar || !!running || !!macroError || !!recState} bind:this={host} onpastecapture={onPasteEvent}
    onmousedowncapture={onMenuPress} oncontextmenucapture={onMenu} onclickcapture={onPathClick}></div>

  {#if framed && !active && dim > 0}
    <!-- An inactive split fades towards its background (theme-kit TK5): the background colour on
         top at `dim`, which mixes every pixel that far towards it. Clicks go through. -->
    <div class="dim" style:background={drawnBg || null} style:opacity={dim}></div>
  {/if}

  {#if tab.debug}
    <DebugPanel path={tab.debugPath ?? null} level={tab.debug} bind:open={debugOpen} />
  {/if}

  <!-- The pane head is gone (SKEIN-18): the pane's tab row shows the title, the broadcast toggle
       and the ×, and is where a tab is dragged from. -->

  {#if showBar || running || macroError || recState}
    <div class="macro-bar" class:recording={!!recState} aria-label="Macros">
      <!-- What scrolls when the macros overflow; the list button stays at the right, outside. -->
      <div class="bar-items">
      {#if recState}
        <span class="rec-dot" aria-hidden="true">●</span>
        <span class="rec-text">
          Recording · {recState.lines === 1 ? '1 line' : `${recState.lines} lines`}{recState.paused ? ' · paused in a full-screen program' : ''}
        </span>
        {#if recState.leftOut}
          <span class="rec-note">
            {recState.leftOut === 1 ? '1 line typed with echo off was left out' : `${recState.leftOut} lines typed with echo off were left out`}: it asks for it instead
          </span>
        {/if}
        <span class="rec-grow"></span>
        <button class="tk-btn tk-primary" onclick={stopRecording} title="Open it in Settings › Macros, to read and save">Stop</button>
        <button class="tk-btn" onclick={discardRecording}>Discard</button>
      {:else if running}
        <span class="running">▶ {running.name}…</span>
        <button class="tk-btn" onclick={() => running?.stop.abort()}>Stop</button>
      {:else if showBar}
        {#each macros.filter((m) => m.bar) as m (m.name)}
          {@const icon = m.icon && ui.macroBar !== 'label' && iconNode(m.icon) ? m.icon : null}
          <button
            class="tk-btn"
            class:icon-only={icon && ui.macroBar === 'icon'}
            onclick={() => trigger(m)}
            title={m.keys ? `${m.name} (${showKeys(m.keys, os)})` : m.name}
            aria-label={m.name}
          >
            {#if icon}<LucideIcon name={icon} size={13} color={m.color ?? 'currentColor'} />{/if}
            {#if !icon || ui.macroBar !== 'icon'}<span style:color={icon ? null : (m.color ?? null)}>{m.name}</span>{/if}
          </button>
        {:else}
          <span class="none">No macros on the bar for this host: Settings › Macros, “Show on the bar”.</span>
        {/each}
      {/if}
      {#if macroError}
        <span class="macro-error">{macroError}</span>
        <button onclick={() => (macroError = '')} aria-label="Dismiss"><Icon name="close" size={12} /></button>
      {/if}
      </div>
      {#if showBar && !recState && !running && onlist}
        {@const ltitle = `All macros and aliases (${os === 'mac' ? '⌘⇧S' : 'Ctrl+Shift+Alt+S'})`}
        <!-- At the right end (owner, 2026-12-17): every macro and alias, in the list beside the
             terminals. On while the list shows this tab's. -->
        <button class="tk-icon-btn tk-small list" class:tk-on={listOpen} aria-pressed={listOpen} aria-label={ltitle} title={ltitle} onclick={onlist}
          ><Icon name="library" /></button
        >
      {/if}
    </div>
  {/if}

  {#if slowRule}
    <div class="notice" role="status">
      Highlight rule “{slowRule}” was switched off in this tab: it took too long.
      <button onclick={() => (slowRule = '')} aria-label="Dismiss"><Icon name="close" size={12} /></button>
    </div>
  {/if}
  {#if floodRule}
    <div class="notice" role="status">
      Trigger “{floodRule}” was switched off in this tab: it matched more than 100 times in a minute.
      <button onclick={() => (floodRule = '')} aria-label="Dismiss"><Icon name="close" size={12} /></button>
    </div>
  {/if}

  {#if finding}
    <div class="find" role="search">
      <input
        bind:this={findInput}
        bind:value={query}
        oninput={() => find()}
        onkeydown={onFindKey}
        placeholder="Find in scrollback"
        aria-label="Find in scrollback"
        spellcheck="false"
      />
      <span class="find-count">{resultText}</span>
      <button onclick={() => find(true)} aria-label="Previous match" title="Previous (Shift+Enter)"><Icon name="up" size={13} /></button>
      <button onclick={() => find()} aria-label="Next match" title="Next (Enter)"><Icon name="down" size={13} /></button>
      <button onclick={closeFind} aria-label="Close find" title="Close (Esc)"><Icon name="close" size={13} /></button>
    </div>
  {/if}
</div>

<style>
  /* Every pane stays laid out (hidden ones only invisible), so xterm keeps its size. */
  /* The pane paints the terminal's background (inline, at the terminal opacity) once; the title
     strip and the macro bar are tints over it, never a second surface (theme-kit §4b). */
  .pane {
    position: absolute;
    inset: 0;
    visibility: hidden;
    background: var(--bg-code);
    --pane-tint: rgb(128 128 128 / 0.12);
    --pane-tint-strong: rgb(128 128 128 / 0.3);
    /* Debug mode's panel (SKEIN-17): its height when open; --debug-h is what it takes now
       (set inline on a debug tab, the head only when folded). */
    --debug-height: clamp(120px, 38%, 360px);
    --debug-h: 0px;
  }
  .pane.shown {
    visibility: visible;
    z-index: 1;
  }
  .xterm-host {
    position: absolute;
    inset: 6px 4px calc(4px + var(--debug-h)) 10px;
    /* While a layout move holds the terminal's size, it must not spill over a pane beside it. */
    overflow: hidden;
  }
  /* Over the terminal, its head and macro bar; under the notices (5). */
  .dim {
    position: absolute;
    inset: 0;
    z-index: 4;
    pointer-events: none;
  }
  .xterm-host :global(.xterm) {
    height: 100%;
  }
  /* xterm.css paints the viewport #000; the rows rarely fill the host exactly, so the rest
     would show as a black strip. */
  .xterm-host :global(.xterm-viewport) {
    /* Transparent: the pane behind paints the terminal's background (a second layer here would
       double the opacity). */
    background-color: transparent !important;
  }

  .xterm-host.with-bar {
    bottom: calc(var(--bar-height) + 4px + var(--debug-h));
  }
  .macro-bar {
    position: absolute;
    left: 0;
    right: 0;
    bottom: var(--debug-h);
    /* theme-kit's --bar-height, border included (STYLE.md, Bars); its .tk-btn buttons are 22 px. */
    box-sizing: border-box;
    height: var(--bar-height);
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 6px 0 10px;
    background: var(--pane-tint);
    border-top: 1px solid var(--border-divider);
    font-size: 12px;
    z-index: 3;
  }
  .bar-items {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 6px;
    overflow-x: auto;
  }
  /* theme-kit's .tk-btn (STYLE.md, Controls). */
  .macro-bar button {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  /* SKEIN-39: an icon alone is a square button. */
  .macro-bar button.icon-only {
    padding-inline: 4px;
    min-width: 22px;
    justify-content: center;
  }
  /* Recording (SKEIN-30): the bar in the danger tint, as broadcast's banner. */
  .macro-bar.recording {
    background: color-mix(in srgb, var(--group-prod) 16%, var(--pane-tint));
    border-top-color: color-mix(in srgb, var(--group-prod) 45%, transparent);
  }
  .rec-dot {
    color: var(--group-prod);
    animation: rec-blink 1.2s ease-in-out infinite;
  }
  @keyframes rec-blink {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .rec-dot {
      animation: none;
    }
  }
  .rec-text {
    color: var(--text-primary);
  }
  .rec-note {
    color: var(--text-secondary);
  }
  .rec-grow {
    flex: 1;
  }
  .macro-bar .none {
    color: var(--text-tertiary);
  }

  .macro-bar .running {
    color: var(--text-primary);
  }
  .macro-error {
    color: var(--group-prod);
  }
  .notice {
    position: absolute;
    left: 12px;
    bottom: calc(var(--bar-height) + 10px);
    z-index: 5;
    padding: 4px 6px 4px 10px;
    background: var(--bg-raised);
    color: var(--group-staging);
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    font-size: 12px;
  }
  .notice button {
    background: transparent;
    color: var(--text-secondary);
    border: none;
  }

  .find {
    position: absolute;
    top: 8px;
    right: 18px;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px;
    background: var(--bg-raised);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md, 8px);
    box-shadow: var(--shadow-popover);
  }
  .find input {
    width: 220px;
    height: 26px;
    padding: 0 8px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
    font-size: 12px;
  }
  .find-count {
    min-width: 64px;
    font-size: 11px;
    color: var(--text-tertiary);
    text-align: center;
  }
  .find button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    background: transparent;
    color: var(--text-secondary);
    border: none;
    border-radius: 5px;
  }
  .find button:hover {
    background: var(--bg-item-hover);
  }
</style>
