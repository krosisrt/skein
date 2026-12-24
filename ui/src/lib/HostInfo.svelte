<script lang="ts">
  /**
   * One host: what OpenSSH will use (ssh -G), and skein's own settings with where each value
   * comes from (DESIGN §6, HostSettings mockup). A few settings can be changed here; a value
   * set on the host can be reset to what the groups and defaults say.
   */
  import { invoke } from '@tauri-apps/api/core';
  import type { Host } from './hosts.svelte';
  import LucideIcon from './LucideIcon.svelte';
  import { iconNode } from './lucide.svelte';
  import IconPicker from './IconPicker.svelte';
  import { MORE_COLOURS, schemeGroups } from '@krosis/theme-kit';
  import { ColourSwatch } from '@krosis/theme-kit/svelte';
  import { describeTerminal, TINTS } from './theme';
  import { customList } from './customSchemes.svelte';

  import { agoText, envText, ftpUrl, hosts, ownerText, runsHere, runsText, stateText, type FtpParams, type LocalParams } from './hosts.svelte';
  import { confirmAction } from './dialog';

  let {
    host,
    onclose,
    onconnect,
    onedit,
    onhost,
    onreview,
    onfolder,
  }: {
    host: Host;
    onclose: () => void;
    onconnect: (h: Host) => void;
    onedit: (h: Host) => void;
    /** The sync's review sheet (SKEIN-40). */
    onreview?: () => void;
    /** A jump host on the route that is in the list: its own panel (SKEIN-26). */
    onhost?: (h: Host) => void;
    /** The host's folder: its own panel. */
    onfolder?: (name: string) => void;
  } = $props();

  // OSC 133 for the remote's shell (SKEIN-27; owner 2026-12-13: Skein offers the lines, the user
  // pastes them). C: the command's output starts; D;<exit>: it ended; A: the prompt.
  /** A file host's security, in words (SKEIN-41). */
  const FTP_SECURITY: Record<string, string> = { explicit: 'FTPS (TLS)', implicit: 'FTPS, implicit TLS', none: 'FTP, unencrypted' };
  const BASH_133 = `PS0='\\[\\e]133;C\\a\\]'\nPROMPT_COMMAND='printf "\\e]133;D;%s\\a\\e]133;A\\a" "$?"'"\${PROMPT_COMMAND:+;$PROMPT_COMMAND}"`;
  const ZSH_133 = `autoload -Uz add-zsh-hook\n_skein_c() { print -n '\\e]133;C\\a' }\n_skein_d() { print -n "\\e]133;D;$?\\a\\e]133;A\\a" }\nadd-zsh-hook preexec _skein_c\nadd-zsh-hook precmd _skein_d`;

  interface Effective {
    options: [string, string][];
    /** The jump hosts, you first, nested (SKEIN-26). */
    route: string[];
    proxyCommand: boolean;
    userHost: string | null;
  }
  interface Resolved {
    key: string;
    value: unknown;
    origin: { kind: 'builtin' | 'defaults' | 'host' } | { kind: 'group'; name: string };
  }

  // ----- Source (SKEIN-40): where the host's ssh fields live, and the moves between owners.
  // A move that writes ~/.ssh/config shows its diff here first (D6).
  let move = $state<{ id: number; diff: string; label: string } | null>(null);
  let moveError = $state('');
  let moving = $state(false);
  async function planMove(command: string, args: Record<string, unknown>, label: string) {
    moveError = '';
    moving = true;
    try {
      const p = await invoke<{ id: number; diff: string }>(command, { id: host.id, ...args });
      move = { ...p, label };
    } catch (e) {
      moveError = String(e);
    } finally {
      moving = false;
    }
  }
  async function writeMove() {
    if (!move) return;
    moving = true;
    moveError = '';
    try {
      await invoke('ssh_apply', { id: move.id });
      move = null;
      await hosts.load();
      const now = hosts.find(host.alias);
      if (now) onhost?.(now);
      else onclose();
    } catch (e) {
      moveError = String(e);
      move = null;
    } finally {
      moving = false;
    }
  }
  function dropMove() {
    if (move) void invoke('ssh_plan_drop', { id: move.id }).catch(() => {});
    move = null;
  }
  async function removeOwn() {
    if (!(await confirmAction(`Remove ${host.alias}?`, 'It is removed from Skein; its history stays. Nothing in ~/.ssh/config changes.', 'Remove'))) return;
    try {
      await invoke('conn_delete', { id: host.id });
      onclose();
    } catch (e) {
      moveError = String(e);
    }
  }
  const offTitle = 'Writing ~/.ssh/config is off (Settings › Connections)';

  let effective = $state<Effective | null>(null);
  let effectiveError = $state('');
  let settings = $state<Resolved[]>([]);
  let settingsError = $state('');
  let showAll = $state(false);

  const KEY_LINES = ['user', 'hostname', 'port', 'proxyjump', 'identityfile', 'controlmaster', 'serveraliveinterval'];

  async function load() {
    effective = null;
    effectiveError = '';
    // A local shell or a command (SKEIN-46) has no ssh -G, nor a file host (SKEIN-41).
    if (!runsHere(host.kind) && host.kind !== 'ftp') {
      try {
        effective = await invoke<Effective>('host_effective', { target: host.alias });
      } catch (err) {
        effectiveError = String(err);
      }
    }
    await loadSettings();
  }

  async function loadSettings() {
    try {
      settings = await invoke<Resolved[]>('host_settings', { alias: host.alias });
      settingsError = '';
    } catch (err) {
      settingsError = String(err);
    }
  }

  $effect(() => {
    void host.alias;
    void load();
  });

  function get(key: string): Resolved | undefined {
    return settings.find((s) => s.key === key);
  }

  // ----- Terminal colours: one scheme for this host, or what the groups and Appearance say -----
  const hasLegacyTheme = $derived(hosts.list.warnings.some((w) => w.includes(`[host."${host.alias}"]: theme =`)));
  /** The host's own scheme (`terminal = { follow = "fixed", fixed = "…" }`), or "". */
  const hostScheme = $derived.by(() => {
    const t = get('terminal');
    if (t?.origin.kind !== 'host') return '';
    const v = t.value as { follow?: string; fixed?: string };
    return v.follow === 'fixed' && v.fixed ? v.fixed : '';
  });
  const inheritedColours = $derived.by(() => {
    const t = get('terminal');
    return t?.origin.kind === 'group' ? `As group ${t.origin.name}` : 'As Appearance settings';
  });
  function setHostScheme(id: string) {
    void set('terminal', id ? { follow: 'fixed', fixed: id } : null);
  }

  // ----- The group's tint (theme-kit TK5): `[group.name] terminal_tint`, for every host in it -----

  /** The tint this host gets now, as a string for the menu; "" for none. */
  const tintNow = $derived.by(() => {
    const v = Number(get('terminal_tint')?.value);
    return Number.isFinite(v) && v > 0 ? String(v) : '';
  });
  /** The colour it leans to: the tab colour, else the folder's. */
  const tintColour = $derived(
    (get('tab_color')?.value as string | undefined) ??
      hosts.folder(host.group)?.color ??
      null,
  );
  async function setGroupTint(v: string) {
    if (!host.group) return;
    try {
      await invoke('group_setting_set', { group: host.group, key: 'terminal_tint', value: v ? Number(v) : null });
      await loadSettings();
    } catch (err) {
      settingsError = String(err);
    }
  }

  // ----- The group's warning (SKEIN-44): `[group.name] warn = true` colours the title bar -----

  /** Whether the group warns: what this host gets, unless the host itself says otherwise. */
  const groupWarns = $derived(get('warn')?.value === true);
  async function setGroupWarn(on: boolean) {
    if (!host.group) return;
    try {
      await invoke('group_setting_set', { group: host.group, key: 'warn', value: on ? true : null });
      await loadSettings();
    } catch (err) {
      settingsError = String(err);
    }
  }

  function originText(r: Resolved): string {
    return r.origin.kind === 'group' ? `group ${r.origin.name}` : r.origin.kind;
  }

  /** A colour this host sets itself, or null: it takes the group's, the defaults' or none, and
   *  the picker shows Default (STYLE.md "Colours", SKEIN-56). */
  function own(key: string): string | null {
    const r = get(key);
    return r?.origin.kind === 'host' && typeof r.value === 'string' ? r.value : null;
  }
  /** What Default means for a colour: where an inherited one comes from, else `none`. */
  function inherited(key: string, none: string): string {
    const r = get(key);
    if (!r || r.origin.kind === 'host') return none;
    return `${originText(r)}'s colour`;
  }

  async function set(key: string, value: unknown) {
    try {
      await invoke('host_setting_set', { alias: host.alias, key, value });
      // M2's `theme` is replaced by `terminal` (theme-kit TK3): writing or resetting the colours
      // drops the old key too, or it would come back on a reset.
      if (key === 'terminal' && hasLegacyTheme) await invoke('host_setting_set', { alias: host.alias, key: 'theme', value: null });
      await loadSettings();
    } catch (err) {
      settingsError = String(err);
    }
  }

  function show(v: unknown, key = ''): string {
    if (key === 'terminal') return describeTerminal(v);
    if (Array.isArray(v)) return v.join(', ');
    if (v && typeof v === 'object') return Object.entries(v).map(([k, x]) => `${k}=${x}`).join(' ');
    return String(v);
  }

  // Host list look (owner, 2026-11-20): a Lucide icon, its colour, the name's colour.
  const SUGGESTED = ['server', 'database', 'hard-drive', 'cloud', 'container', 'router', 'shield', 'cpu', 'monitor', 'laptop', 'globe', 'box'];
  // As the host list shows it: hosts.toml over the config's `#:` line (Mac check of c4ecea2).
  const view = $derived(hosts.find(host.alias) ?? host);
  const currentIcon = $derived(view.icon ?? '');

  const shownOptions = $derived(
    effective ? (showAll ? effective.options : effective.options.filter(([k]) => KEY_LINES.includes(k))) : [],
  );
  const route = $derived(effective ? ['you', ...effective.route, host.alias] : []);

  // The clipboard plugin, as the terminal's copy (WebKitGTK may refuse navigator.clipboard). The
  // button shows a check for a moment, as Kairo's.
  let copied = $state(false);
  async function copy(text: string) {
    try {
      const { writeText } = await import('@tauri-apps/plugin-clipboard-manager');
      await writeText(text);
      copied = true;
      setTimeout(() => (copied = false), 1200);
    } catch (err) {
      console.error('copy failed:', err);
    }
  }
</script>

<!-- theme-kit's info panel (TK10): the family's surface, edge and soft shadow; the values on its
     grid. Where it sits is Skein's: over the terminal, which would rewrap if pushed aside. -->
<aside class="drawer tk-info-panel tk-over tk-edge-right" aria-label="Host {host.alias}">
  <header>
    <div>
      <h2>{host.alias}</h2>
      <p class="sub">{host.file && host.line ? `${host.file}:${host.line}` : ownerText(host.owner)}{host.aliases.length ? ` · also ${host.aliases.join(', ')}` : ''}</p>
    </div>
    <button class="x" onclick={onclose} aria-label="Close"><LucideIcon name="x" size={14} /></button>
  </header>

  {#each host.notes as n (n)}
    <p class="note">{n}</p>
  {/each}

  <button class="connect tk-btn tk-dialog tk-primary" onclick={() => onconnect(host)}>{host.kind === 'ftp' ? 'Open Files' : 'Connect'}</button>

  <h3>Source</h3>
  <dl class="tk-info-grid">
    <div class="tk-info-item tk-wide">
      <dt>Kept in</dt>
      <dd>{ownerText(host.owner)}</dd>
    </div>
    {#if host.file && host.line}
      <div class="tk-info-item tk-wide">
        <dt>{host.state === 'missing' ? 'Was in' : 'Block'}</dt>
        <dd class="tk-mono tk-sel" title="{host.file}:{host.line}">{host.file}:{host.line}</dd>
      </div>
    {/if}
    {#if host.lastOpened}
      <div class="tk-info-item">
        <dt>Last opened</dt>
        <dd title={host.lastOpened}>{agoText(host.lastOpened)}</dd>
      </div>
    {/if}
  </dl>
  {#if host.state && host.state !== 'in_step'}
    <p class="tk-info-msg">{stateText(host)} <button class="link" onclick={() => onreview?.()}>Review…</button></p>
  {/if}
  {#if move}
    <p class="tk-info-msg">{move.label}: Skein will write exactly this, back the file up and check it with <code>ssh -G</code>.</p>
    <pre class="move-diff">{#each move.diff.split('\n') as l, i (i)}<span class:add={l.startsWith('+')} class:del={l.startsWith('-') && !l.startsWith('---')}>{l}
</span>{/each}</pre>
    <div class="moves">
      <button class="tk-btn" onclick={dropMove}>Cancel</button>
      <button class="tk-btn tk-primary" disabled={moving} onclick={writeMove}>Write</button>
    </div>
  {:else if host.id && host.state !== 'missing'}
    <div class="moves">
      {#if host.owner === 'skein'}
        <button class="tk-btn" onclick={() => onedit(host)}>Edit…</button>
        {#if (host.kind ?? 'ssh') === 'ssh'}
          <button class="tk-btn" disabled={moving || !hosts.writes} title={hosts.writes ? 'Write its block into ~/.ssh/config.d/skein.conf' : offTitle}
            onclick={() => planMove('ssh_plan_write', {}, 'Also Write to ~/.ssh/config')}>Also Write to ~/.ssh/config…</button
          >
        {/if}
        <button class="tk-btn" onclick={removeOwn}>Remove…</button>
      {:else if host.owner === 'written'}
        <button class="tk-btn" disabled={!hosts.writes} title={hosts.writes ? '' : offTitle} onclick={() => onedit(host)}>Edit…</button>
        <button class="tk-btn" disabled={moving || !hosts.writes} title={hosts.writes ? 'Its block leaves ~/.ssh/config; Skein keeps the host' : offTitle}
          onclick={() => planMove('ssh_plan_remove', { delete: false }, 'Keep in Skein Only')}>Keep in Skein Only…</button
        >
        <button class="tk-btn" disabled={moving || !hosts.writes} title={hosts.writes ? 'Its block and the host go' : offTitle}
          onclick={() => planMove('ssh_plan_remove', { delete: true }, 'Remove')}>Remove…</button
        >
      {:else if hosts.writes}
        <button class="link" onclick={() => onedit(host)}>Edit in ~/.ssh/config…</button>
      {/if}
    </div>
  {:else if !host.id && hosts.writes}
    <button class="link" onclick={() => onedit(host)}>Edit in ~/.ssh/config…</button>
  {/if}
  {#if moveError}<p class="tk-info-msg tk-error">{moveError}</p>{/if}

  {#if runsHere(host.kind)}
    <h3>Runs</h3>
    <dl class="tk-info-grid">
      <div class="tk-info-item tk-wide">
        <dt>{host.kind === 'command' ? 'Command' : 'Shell'}</dt>
        <dd class="tk-mono tk-sel">{runsText(host.kind, host.params)}</dd>
      </div>
      {#if envText((host.params as LocalParams | null)?.env)}
        <div class="tk-info-item tk-wide">
          <dt>Environment</dt>
          <dd class="tk-mono tk-sel env">{envText((host.params as LocalParams | null)?.env)}</dd>
        </div>
      {/if}
    </dl>
  {:else if host.kind === 'ftp'}
    {@const fp = host.params as FtpParams | null}
    <!-- A file host (SKEIN-41): its own fields, no ssh. -->
    <h3>FTP</h3>
    {#if fp}
      <dl class="tk-info-grid">
        <div class="tk-info-item tk-wide">
          <dt>Address</dt>
          <dd class="tk-mono tk-sel">{ftpUrl(fp)}</dd>
        </div>
        <div class="tk-info-item">
          <dt>Security</dt>
          <dd class:plain={fp.tls === 'none'}>{FTP_SECURITY[fp.tls] ?? fp.tls}</dd>
        </div>
        <div class="tk-info-item">
          <dt>Mode</dt>
          <dd>{fp.passive === false ? 'active' : 'passive'}</dd>
        </div>
        <div class="tk-info-item">
          <dt>Names</dt>
          <dd>{fp.encoding === 'latin1' ? 'Latin-1' : 'UTF-8'}</dd>
        </div>
        <div class="tk-info-item">
          <dt>Opens in</dt>
          <dd class="tk-mono tk-sel">{fp.start || 'the login folder'}</dd>
        </div>
      </dl>
      <p class="tk-info-msg">The password is asked when it connects, and kept in the keychain if you say so.</p>
    {/if}
  {:else}
  <h3>{host.kind === 'mosh' ? 'OpenSSH (ssh -G), as mosh starts it' : 'OpenSSH (ssh -G)'}</h3>
  {#if effectiveError}
    <p class="tk-info-msg tk-error">{effectiveError}</p>
  {:else if !effective}
    <p class="tk-info-msg">Reading…</p>
  {:else}
    <dl class="tk-info-grid ssh">
      <div class="tk-info-item tk-wide">
        <dt>Route</dt>
        <dd class="tk-mono tk-sel" title={route.join(' → ')}>
          {#each route as hop, i (i)}
            {@const known = i > 0 && i < route.length - 1 ? hosts.find(hop) : undefined}
            {#if i}<span class="tk-dim">{' → '}</span>{/if}{#if known && onhost}<button class="hop" onclick={() => onhost(known)} title="{hop}'s details">{hop}</button>{:else}{hop}{/if}
          {/each}
          {#if effective.proxyCommand && route.length === 2}<span class="tk-dim">{' (through a proxy command)'}</span>{/if}
        </dd>
      </div>
      {#each shownOptions as [k, v], i (k + i)}
        <div class="tk-info-item">
          <dt title={k}>{k}</dt>
          <dd class="tk-mono tk-sel" title={v}>{v}</dd>
          {#if k === 'hostname'}
            <button class="tk-copy-btn" onclick={() => copy(v)} title="Copy the host name" aria-label="Copy the host name">
              <LucideIcon name={copied ? 'check' : 'copy'} size={12} />
            </button>
          {/if}
        </div>
      {/each}
    </dl>
    <button class="link" onclick={() => (showAll = !showAll)}>
      {showAll ? 'Show the main values' : `Show all ${effective.options.length} values`}
    </button>
  {/if}
  {/if}

  <h3>Skein</h3>
  {#if settingsError}
    <p class="tk-info-msg tk-error">{settingsError}</p>
  {/if}
  <div class="edit">
    <div class="field">
      <span>Tab colour</span>
      <ColourSwatch
        label="Tab colour"
        value={own('tab_color')}
        more={MORE_COLOURS}
        defaultLabel="Default"
        defaultNote={inherited('tab_color', 'no tab colour')}
        onchange={(v) => set('tab_color', v)}
      />
    </div>
    <div class="look">
      <span>Host list</span>
      <div class="look-body">
        <div class="look-row">
          <span class="preview" title="How the host list shows it">
            {#if currentIcon && iconNode(currentIcon)}
              <LucideIcon name={currentIcon} size={16} color={view.iconColor ?? view.tabColor ?? 'currentColor'} />
            {/if}
            <span style:color={view.textColor || null}>{view.title ?? host.alias}</span>
          </span>
          {#if get('icon')?.origin.kind === 'host'}<button class="link" onclick={() => set('icon', null)} title="Back to the config's or the group's">reset icon</button>{/if}
        </div>
        <IconPicker value={currentIcon} suggested={SUGGESTED} onpick={(name) => set('icon', name)} />
        <div class="look-row">
          <span class="mini">Icon
            <ColourSwatch
              label="Icon colour"
              value={own('icon_color')}
              more={MORE_COLOURS}
              defaultLabel="Default"
              defaultNote={inherited('icon_color', 'the tab colour')}
              onchange={(v) => set('icon_color', v)}
            />
          </span>
          <span class="mini">Name
            <ColourSwatch
              label="Name colour"
              value={own('text_color')}
              more={MORE_COLOURS}
              defaultLabel="Default"
              defaultNote={inherited('text_color', 'the normal text colour')}
              onchange={(v) => set('text_color', v)}
            />
          </span>
        </div>
      </div>
    </div>
    <!-- A file host has no terminal (SKEIN-41): its tab colour and look only. -->
    {#if host.kind !== 'ftp'}
    <label>
      <span>Terminal colours</span>
      <select value={hostScheme} onchange={(e) => setHostScheme(e.currentTarget.value)}>
        <option value="">{inheritedColours}</option>
        {#each schemeGroups(customList(), { current: hostScheme || undefined }) as g (g.label)}
          <optgroup label={g.label}>
            {#each g.options as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
          </optgroup>
        {/each}
      </select>
    </label>
    {#if host.group}
      <label>
        <span>Group tint</span>
        <select value={tintNow} disabled={!tintColour} onchange={(e) => setGroupTint(e.currentTarget.value)}>
          {#each TINTS as t (t.value)}<option value={t.value}>{t.label}</option>{/each}
          {#if tintNow && !TINTS.some((t) => t.value === tintNow)}<option value={tintNow}>{Math.round(Number(tintNow) * 100)} %</option>{/if}
        </select>
        <!-- Inside the field, so the grid keeps the note under its menu. -->
        <span class="tint-note">
          {#if tintColour}
            Every session of “{host.group}” leans towards <span class="swatch" style:background={tintColour}></span> the
            group's colour.
          {:else}
            “{host.group}” has no colour to lean towards: give it one in Folder Settings.
          {/if}
        </span>
      </label>
      <label class="check">
        <input type="checkbox" checked={groupWarns} onchange={(e) => setGroupWarn(e.currentTarget.checked)} />
        <span>Warn in the title bar: “{host.group}” colours it and shows its name</span>
      </label>
      {#if onfolder}
        <button class="link folder-link" onclick={() => host.group && onfolder(host.group)}>Folder Settings for “{host.group}”…</button>
      {/if}
    {/if}
    <label>
      <span>Font size</span>
      <input
        type="number"
        min="8"
        max="32"
        value={Number(get('font_size')?.value ?? 13)}
        onchange={(e) => set('font_size', Math.round(Number(e.currentTarget.value)))}
      />
    </label>
    <label class="check">
      <input type="checkbox" checked={get('log')?.value !== false} onchange={(e) => set('log', e.currentTarget.checked)} />
      <span>Log sessions</span>
    </label>
    <label class="check">
      <input
        type="checkbox"
        checked={get('confirm_paste')?.value !== false}
        onchange={(e) => set('confirm_paste', e.currentTarget.checked)}
      />
      <span>Confirm multi-line paste</span>
    </label>
    <label class="check">
      <input
        type="checkbox"
        checked={get('run_without_asking')?.value !== true}
        onchange={(e) => set('run_without_asking', !e.currentTarget.checked)}
      />
      <span>Ask before another app runs text here (skein run)</span>
    </label>
    <label class="check">
      <input type="checkbox" checked={get('reconnect')?.value === 'auto'} onchange={(e) => set('reconnect', e.currentTarget.checked ? 'auto' : 'manual')} />
      <span>Reconnect when the connection drops</span>
    </label>
    <!-- Notices (SKEIN-27): a background tab's command ended or went quiet. -->
    <label>
      <span>When a command ends in the background</span>
      <select value={String(get('notices')?.value ?? 'badge')} onchange={(e) => set('notices', e.currentTarget.value)}>
        <option value="badge">Mark the tab</option>
        <option value="notify">Mark the tab and notify</option>
        <option value="off">Nothing</option>
      </select>
    </label>
    <!-- Triggers (docs/next/triggers.md): off keeps the highlight colours. -->
    <label class="check">
      <input type="checkbox" checked={get('triggers')?.value !== false} onchange={(e) => set('triggers', e.currentTarget.checked)} />
      <span>Highlight triggers act here (notify, sound, macro)</span>
    </label>
    <!-- SKEIN-37 (owner, 2026-12-15): off unless asked for, per host or group. -->
    <label class="check">
      <input type="checkbox" checked={get('folder_setup')?.value === true} onchange={(e) => set('folder_setup', e.currentTarget.checked)} />
      <span>Files panel may offer to set up this host's shell to report its folder</span>
    </label>
    <details class="osc133">
      <summary>Exact ends and exit codes (shell integration)</summary>
      <p class="muted small">
        Without it, Skein knows a command ended when the prompt comes back. A shell that reports its commands (OSC 133)
        gives exact ends and the exit code. Paste these at the end of the remote's startup file; Skein installs nothing
        there.
      </p>
      <p class="muted small">bash, <code>~/.bashrc</code>:</p>
      <pre class="tk-mono">{BASH_133}</pre>
      <p class="muted small">zsh, <code>~/.zshrc</code>:</p>
      <pre class="tk-mono">{ZSH_133}</pre>
    </details>
    <label>
      <span>Keep-alive (seconds, 0: as ssh config)</span>
      <input
        type="number"
        min="0"
        max="3600"
        value={Number(get('keepalive')?.value ?? 0)}
        onchange={(e) => {
          const n = Math.max(0, Math.round(Number(e.currentTarget.value)));
          void set('keepalive', n > 0 ? n : null);
        }}
      />
    </label>
    {/if}
  </div>
  <table>
    <tbody>
      {#each settings as r (r.key)}
        <tr>
          <th>{r.key}</th>
          <td>{show(r.value, r.key)}</td>
          <td class="origin origin-{r.origin.kind}">{originText(r)}</td>
          <td>
            {#if r.origin.kind === 'host'}
              <button class="link" onclick={() => set(r.key, null)} title="Use the group's or default value">reset</button>
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
  <p class="muted small">Stored in Skein's hosts.toml, never in ~/.ssh/config. Changes apply to new connections (Enter reconnects a tab).</p>
</aside>

<style>
  /* The surface, padding, edge and shadow are theme-kit's (.tk-info-panel .tk-edge-right); it
     floats over the terminal, so its surface is solid (.tk-over, theme-kit 0.8.1, SKEIN-33). */
  .drawer.tk-info-panel {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 8;
    width: min(400px, 92%);
    overflow-y: auto;
  }
  /* Plain FTP sends the password unencrypted (SKEIN-41). */
  .plain {
    color: var(--danger);
  }
  /* ssh -G keys are long single words (serveraliveinterval): wider labels than Kairo's. */
  /* A jump host that is in the list: a link to its own panel (SKEIN-26). */
  .hop {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent-line, var(--accent));
    font: inherit;
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .ssh {
    --tk-info-label-width: 150px;
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }
  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
  .sub {
    margin: 2px 0 0;
    color: var(--text-tertiary);
    font-size: 11px;
    word-break: break-all;
  }
  .x {
    width: 26px;
    height: 26px;
    background: transparent;
    border: none;
    border-radius: var(--radius-sm, 4px);
    color: var(--text-tertiary);
  }
  .x:hover {
    background: var(--bg-item-hover);
  }
  .note {
    margin: 8px 0 0;
    padding: 6px 8px;
    background: var(--bg-app);
    border-radius: 5px;
    color: var(--text-secondary);
  }
  /* The primary action: the accent (theme-kit §4c). */
  /* theme-kit's primary button (STYLE.md, Controls). */
  .connect {
    margin-top: 12px;
  }
  h3 {
    margin: 18px 0 6px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-tertiary);
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }
  .env {
    white-space: pre-wrap;
  }
  .moves {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
  }
  .move-diff {
    max-height: 200px;
    overflow: auto;
    margin: 6px 0 0;
    padding: 6px 8px;
    background: var(--bg-code);
    border: 1px solid var(--border-divider);
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 11px;
    line-height: 1.45;
  }
  .move-diff .add {
    color: var(--group-ok, #7fcf95);
  }
  .move-diff .del {
    color: var(--group-prod);
  }
  .link {
    margin-top: 6px;
    padding: 0;
    background: none;
    border: none;
    color: var(--text-tertiary);
    text-decoration: underline;
    font-size: 12px;
  }
  .edit {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px 12px;
    margin-bottom: 10px;
  }
  .edit label {
    display: flex;
    flex-direction: column;
    gap: 3px;
    color: var(--text-tertiary);
  }
  .edit label.check {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    color: var(--text-primary);
  }
  .edit select,
  .edit input[type='number'] {
    height: 26px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    padding: 0 6px;
  }
  .edit input[type='color'] {
    width: 48px;
    height: 26px;
    padding: 0;
    background: none;
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th,
  td {
    padding: 3px 4px;
    text-align: left;
    vertical-align: top;
    border-top: 1px solid var(--border-divider);
  }
  th {
    font-weight: 500;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
  td {
    word-break: break-word;
  }
  .origin {
    color: var(--text-tertiary);
    white-space: nowrap;
    font-size: 11px;
  }
  .origin-host {
    color: var(--text-primary);
  }
  .muted {
    color: var(--text-tertiary);
  }
  .folder-link {
    grid-column: 1 / -1;
    justify-self: start;
    margin-top: 0;
  }
  .tint-note {
    font-size: 11px;
    color: var(--text-tertiary);
  }
  .swatch {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 2px;
    vertical-align: -1px;
  }
  .small {
    font-size: 11px;
    margin-top: 10px;
  }
  .tk-info-msg {
    margin: 0;
    word-break: break-word;
  }
  .look {
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .look > span {
    color: var(--text-tertiary);
  }
  /* A colour setting (SKEIN-56): its name over the field, as a label's. */
  .edit .field {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 3px;
    color: var(--text-tertiary);
  }
  .look-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .look-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .preview {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 8px;
    background: var(--bg-sidebar);
    border-radius: 5px;
    font-size: 13px;
  }
  .mini {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-tertiary);
  }
</style>
