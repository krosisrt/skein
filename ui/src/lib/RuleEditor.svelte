<script lang="ts">
  /**
   * The highlight rule editor (DESIGN §7): the sets, their rules, syntax errors at once, and a
   * live preview over sample text or the last 200 lines of the current tab.
   *
   * Built-in sets are read-only; "Copy to edit" makes the user's copy under the same name, and
   * "Restore built-in" removes it again. Saved to highlight.toml through `rules_save`.
   *
   * A rule may also act when it matches (triggers.ts): the "When it matches" row; the preview
   * marks the lines it would act on with a bell.
   */
  import Icon from './Icon.svelte';
  import { onMount, tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { MORE_COLOURS } from '@krosis/theme-kit';
  import { ColourSwatch } from '@krosis/theme-kit/svelte';
  import { compilePattern, compileRules, isColour, matchLine, resolveColour, type Rule, type RuleSet } from './highlight';
  import { darkTheme } from './theme';
  import { confirmAction } from './dialog';
  import { EVERY_S, hasAction, triggerError, triggerTags, type Trigger } from './triggers';
  import { SOUNDS, playSound, unlockSound } from './sound';

  const palette = darkTheme as Record<string, unknown>;
  /** The colours a rule may name, which follow the host's scheme (SKEIN-56): the picker's
   *  Terminal row, shown in the preview theme's colours. */
  const TERMINAL = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white']
    .flatMap((c) => [c, `bright_${c}`])
    .sort((a, b) => Number(a.startsWith('bright_')) - Number(b.startsWith('bright_')))
    .concat(['foreground', 'background'])
    .map((name) => ({ name, hex: resolveColour(name, palette) ?? '#808080' }));

  /** The current tab's last lines; from the main window, so it may take a moment. */
  let { recent }: { recent: () => Promise<string[]> } = $props();
  let tabLines = $state<string[]>([]);
  async function showTab() {
    source = 'tab';
    tabLines = await recent();
  }

  const SAMPLE = [
    '2026-11-20T10:31:02Z web-1 nginx[812]: 10.0.4.17 - "GET /api/v1/hosts HTTP/1.1" 200 512',
    '2026-11-20T10:31:04Z web-1 nginx[812]: 10.0.4.17 - "POST /login HTTP/1.1" 401 37',
    'Nov 20 10:31:09 db-1 postgres[1201]: ERROR:  duration: 1532.4 ms  statement: select 1',
    'Nov 20 10:31:11 db-1 sshd[2201]: Failed password for invalid user admin from 203.0.113.9',
    'kernel: WARNING: CPU: 3 PID: 0 at net/core/dev.c:4567',
    'request 3f2b9c1e-6a4d-4e1b-9f00-7a1c2d3e4f50 via fe80::1 see https://example.net/docs',
    'web-7f9c   0/1   CrashLoopBackOff   12 (2m ago)   3h',
    'postgres=# select pid, state from pg_stat_activity;',
  ].join('\n');

  let sets = $state<RuleSet[]>([]);
  let warnings = $state<string[]>([]);
  let selected = $state('base');
  let draft = $state<Rule[] | null>(null); // null: viewing, not editing
  let saveError = $state('');
  let saving = $state(false);
  let newName = $state<string | null>(null);
  let source = $state<'sample' | 'tab'>('sample');
  let sample = $state(SAMPLE);

  const current = $derived(sets.find((s) => s.name === selected));
  const rules = $derived(draft ?? current?.rules ?? []);
  const errors = $derived(
    rules.map((r) => (r.name.trim() ? '' : 'needs a name') || compilePattern(r.pattern).error || colourError(r) || triggerError(r.trigger) || ''),
  );
  const dirty = $derived(draft !== null && JSON.stringify(draft) !== JSON.stringify(current?.rules ?? []));
  const previewLines = $derived(source === 'sample' ? sample.split('\n') : tabLines);
  const preview = $derived.by(() => {
    const { compiled } = compileRules(rules);
    const acting = compiled.filter((c) => hasAction(c.rule.trigger));
    return previewLines.map((text) => {
      const bell = acting.some((c) => {
        c.re.lastIndex = 0;
        return c.re.test(text);
      });
      const spans = matchLine(text, compiled);
      const lineStyle = spans.find((s) => s.line);
      const parts: { text: string; style: string }[] = [];
      let at = 0;
      for (const s of spans.filter((x) => !x.line)) {
        if (s.start > at) parts.push({ text: text.slice(at, s.start), style: '' });
        parts.push({ text: text.slice(s.start, s.end), style: css(compiled[s.rule].rule) });
        at = s.end;
      }
      if (at < text.length || parts.length === 0) parts.push({ text: text.slice(at) || ' ', style: '' });
      return { parts, style: lineStyle ? css(compiled[lineStyle.rule].rule) : '', bell };
    });
  });

  onMount(load);
  onMount(loadMacroNames);

  /** The macros a trigger may run, by name (Settings › Macros' files). */
  let macroNames = $state<string[]>([]);
  async function loadMacroNames() {
    try {
      const list = await invoke<{ files: { macro: { name: string } | null }[] }>('macros_list');
      macroNames = list.files.flatMap((f) => (f.macro ? [f.macro.name] : [])).sort((a, b) => a.localeCompare(b));
    } catch {
      macroNames = [];
    }
  }
  /** The menu's macros, with the rule's own even if it is gone (so it shows, and can be changed). */
  function macroChoices(r: Rule): string[] {
    const m = r.trigger?.macro;
    return m && !macroNames.includes(m) ? [...macroNames, m] : macroNames;
  }

  async function load() {
    try {
      const r = await invoke<{ sets: RuleSet[]; warnings: string[] }>('rules_list');
      sets = r.sets;
      warnings = r.warnings;
      if (!sets.some((s) => s.name === selected) && sets.length) selected = sets[0].name;
    } catch (e) {
      warnings = [String(e)];
    }
  }

  function colourError(r: Rule): string {
    for (const c of [r.style?.fg, r.style?.bg]) if (c && !isColour(c)) return `${c} is not a #rgb or #rrggbb colour or a palette name (red, bright_black…)`;
    return '';
  }

  function css(r: Rule): string {
    const s = r.style ?? {};
    return [
      s.fg && `color:${resolveColour(s.fg, palette) ?? s.fg}`,
      s.bg && `background:${resolveColour(s.bg, palette) ?? s.bg}`,
      s.bold && 'font-weight:700',
      s.italic && 'font-style:italic',
      s.underline && 'text-decoration:underline',
      s.dim && 'opacity:.6',
    ]
      .filter(Boolean)
      .join(';');
  }

  async function pick(name: string) {
    if (dirty && !(await confirmAction('Unsaved changes', `Discard the changes to “${selected}”?`, 'Discard'))) return;
    selected = name;
    draft = null;
    saveError = '';
  }

  function edit() {
    draft = structuredClone($state.snapshot(current?.rules ?? [])) as Rule[];
  }

  let listEl: HTMLOListElement | undefined = $state();

  function addRule() {
    draft = [...(draft ?? []), { name: 'new rule', pattern: '', style: { fg: 'yellow' } }];
    // Show the new rule and put the cursor in its pattern (Mac check: it was below the fold).
    void tick().then(() => {
      const last = listEl?.lastElementChild as HTMLElement | null;
      last?.scrollIntoView({ block: 'nearest' });
      last?.querySelector<HTMLInputElement>('input.pattern')?.focus();
    });
  }

  function move(i: number, by: number) {
    if (!draft) return;
    const j = i + by;
    if (j < 0 || j >= draft.length) return;
    const d = [...draft];
    [d[i], d[j]] = [d[j], d[i]];
    draft = d;
  }

  function remove(i: number) {
    if (draft) draft = draft.filter((_, k) => k !== i);
  }

  /** Empty colour and false flags are left out, as the file would hold them. */
  function clean(r: Rule): Rule {
    const s = r.style ?? {};
    const style = Object.fromEntries(Object.entries(s).filter(([, v]) => v !== '' && v !== false && v !== undefined));
    const out: Rule = { name: r.name.trim(), pattern: r.pattern };
    if (Object.keys(style).length) out.style = style;
    if (r.scope === 'line') out.scope = 'line';
    if (r.enabled === false) out.enabled = false;
    if (r.fullscreen === false) out.fullscreen = false;
    if (hasAction(r.trigger)) {
      const t = r.trigger;
      out.trigger = {
        ...(t.notify ? { notify: true } : {}),
        ...(t.sound ? { sound: t.sound } : {}),
        ...(t.macro ? { macro: t.macro } : {}),
        ...(t.every_s !== undefined ? { every_s: t.every_s } : {}),
      };
    }
    return out;
  }

  async function save() {
    if (!draft || errors.some(Boolean)) return;
    saving = true;
    saveError = '';
    try {
      await invoke('rules_save', { name: selected, rules: draft.map(clean) });
      draft = null;
      await load();
    } catch (e) {
      saveError = String(e);
    } finally {
      saving = false;
    }
  }

  async function removeSet() {
    if (!current) return;
    const what = current.origin === 'changed' ? `Restore Skein's “${current.name}” set? Your changes to it are removed.` : `Delete the set “${current.name}”?`;
    if (!(await confirmAction(current.origin === 'changed' ? 'Restore built-in' : 'Delete set', what, current.origin === 'changed' ? 'Restore' : 'Delete'))) return;
    try {
      await invoke('rules_save', { name: current.name, rules: null });
      draft = null;
      await load();
    } catch (e) {
      saveError = String(e);
    }
  }

  async function createSet() {
    const name = (newName ?? '').trim();
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(name)) {
      saveError = 'A set name is letters, digits, - and _';
      return;
    }
    if (sets.some((s) => s.name === name)) {
      saveError = `There is already a set “${name}”`;
      return;
    }
    try {
      await invoke('rules_save', { name, rules: [] });
      newName = null;
      saveError = '';
      await load();
      selected = name;
      draft = [];
      addRule();
    } catch (e) {
      saveError = String(e);
    }
  }

  const originLabel = { builtin: 'built-in', changed: 'changed', user: 'yours' } as const;

  function setStyle(r: Rule, key: 'fg' | 'bg', value: string) {
    r.style = { ...(r.style ?? {}), [key]: value.trim() || undefined };
  }
  function setFlag(r: Rule, key: 'bold' | 'italic' | 'underline' | 'dim', value: boolean) {
    r.style = { ...(r.style ?? {}), [key]: value || undefined };
  }
  /** Changes part of a rule's trigger; a trigger left with nothing to do goes. */
  function setTrigger(r: Rule, patch: Partial<Trigger>) {
    const t: Trigger = { ...(r.trigger ?? {}), ...patch };
    if (!t.notify) delete t.notify;
    if (!t.sound) delete t.sound;
    if (!t.macro) delete t.macro;
    if (t.every_s === undefined) delete t.every_s;
    r.trigger = hasAction(t) ? t : undefined;
  }
  /** "at most every N s": the default (30) is left out of the file. */
  function everyValue(v: string): number | undefined {
    const n = Math.round(Number(v));
    return !v.trim() || !Number.isFinite(n) || n === EVERY_S ? undefined : n;
  }
</script>

<div class="editor">
  <aside class="sets">
    <h3>Rule sets</h3>
    {#each sets as s (s.name)}
      <button class="set" class:on={s.name === selected} onclick={() => pick(s.name)}>
        <span>{s.name}</span><span class="origin origin-{s.origin}">{originLabel[s.origin]}</span>
      </button>
    {/each}
    {#if newName === null}
      <button class="add" onclick={() => (newName = '')}>New set</button>
    {:else}
      <!-- svelte-ignore a11y_autofocus -->
      <input
        class="new-name"
        bind:value={newName}
        placeholder="name, then Enter"
        autofocus
        onkeydown={(e) => {
          if (e.key === 'Enter') void createSet();
          if (e.key === 'Escape') newName = null;
        }}
      />
    {/if}
    <p class="hint">A host uses the sets in its <code>highlight_sets</code> setting (default: base).</p>
  </aside>

  <section class="rules">
    {#if current}
      <div class="head">
        <h3>{current.name} <span class="origin origin-{current.origin}">{originLabel[current.origin]}</span></h3>
        <div class="head-buttons">
          {#if draft === null}
            <button onclick={edit}>{current.origin === 'builtin' ? 'Copy to edit' : 'Edit'}</button>
            {#if current.origin !== 'builtin'}
              <button onclick={removeSet}>{current.origin === 'changed' ? 'Restore built-in' : 'Delete set'}</button>
            {/if}
          {:else}
            <button onclick={addRule}>Add rule</button>
            <button onclick={() => ((draft = null), (saveError = ''))}>Cancel</button>
            <button class="primary" disabled={saving || !dirty || errors.some(Boolean)} onclick={save}>Save</button>
          {/if}
        </div>
      </div>
      {#if saveError}<p class="error">{saveError}</p>{/if}
      {#each warnings as w (w)}<p class="error">{w}</p>{/each}

      <ol class="list" bind:this={listEl}>
        {#each rules as r, i (i)}
          <li class:off={r.enabled === false}>
            {#if draft}
              <div class="row">
                <input type="checkbox" checked={r.enabled !== false} onchange={(e) => (r.enabled = e.currentTarget.checked ? undefined : false)} title="Enabled" aria-label="Enabled" />
                <input class="name" bind:value={r.name} aria-label="Name" />
                <input class="pattern" bind:value={r.pattern} aria-label="Pattern" spellcheck="false" placeholder="regex, e.g. (?i)\berror\b" />
                <button onclick={() => move(i, -1)} aria-label="Move up" title="Move up (earlier rules win)"><Icon name="moveUp" size={12} /></button>
                <button onclick={() => move(i, 1)} aria-label="Move down" title="Move down"><Icon name="moveDown" size={12} /></button>
                <button onclick={() => remove(i)} aria-label="Remove rule" title="Remove"><Icon name="close" size={12} /></button>
              </div>
              <div class="row style">
                <select value={r.scope ?? 'match'} onchange={(e) => (r.scope = e.currentTarget.value === 'line' ? 'line' : undefined)} aria-label="Scope">
                  <option value="match">colour the match</option>
                  <option value="line">colour the line</option>
                </select>
                {#each ['fg', 'bg'] as const as k (k)}
                  <span class="colour">
                    {k === 'fg' ? 'text' : 'background'}
                    <ColourSwatch
                      label={k === 'fg' ? 'Text colour' : 'Background colour'}
                      value={r.style?.[k] ?? null}
                      more={MORE_COLOURS}
                      terminal={TERMINAL}
                      defaultLabel="None"
                      defaultNote={k === 'fg' ? "the terminal's own text colour" : 'no background'}
                      onchange={(v) => setStyle(r, k, v ?? '')}
                    />
                  </span>
                {/each}
                {#each ['underline', 'dim', 'bold', 'italic'] as const as f (f)}
                  <label><input type="checkbox" checked={!!r.style?.[f]} onchange={(e) => setFlag(r, f, e.currentTarget.checked)} /> {f}</label>
                {/each}
                <label title="Also while vim, less or htop has the screen">
                  <input type="checkbox" checked={r.fullscreen !== false} onchange={(e) => (r.fullscreen = e.currentTarget.checked ? undefined : false)} /> in full-screen apps
                </label>
              </div>
              <!-- Triggers: what the rule does when it matches (never in full-screen apps). -->
              <div class="row style trigger">
                <span class="when">When it matches:</span>
                <label title="An OS notification, for a tab you are not looking at">
                  <input type="checkbox" checked={!!r.trigger?.notify} onchange={(e) => setTrigger(r, { notify: e.currentTarget.checked })} /> notify
                </label>
                <label>
                  sound
                  <select value={r.trigger?.sound ?? ''} onchange={(e) => setTrigger(r, { sound: e.currentTarget.value || undefined })} aria-label="Sound">
                    <option value="">none</option>
                    {#each SOUNDS as snd (snd)}<option value={snd}>{snd}</option>{/each}
                  </select>
                </label>
                <button
                  class="play"
                  disabled={!r.trigger?.sound}
                  onclick={() => {
                    unlockSound();
                    playSound(r.trigger?.sound);
                  }}
                  aria-label="Play the sound"
                  title="Play"><Icon name="play" size={11} /></button
                >
                <label title="Run in the tab where the line showed; a secret in it asks every time">
                  run macro
                  <select value={r.trigger?.macro ?? ''} onchange={(e) => setTrigger(r, { macro: e.currentTarget.value || undefined })} aria-label="Macro">
                    <option value="">none</option>
                    {#each macroChoices(r) as m (m)}<option value={m}>{m}</option>{/each}
                  </select>
                </label>
                <label title="The least time between two actions of this rule in one tab; the matches in between are counted">
                  at most every
                  <input
                    class="every"
                    type="number"
                    min="1"
                    max="3600"
                    disabled={!hasAction(r.trigger)}
                    value={r.trigger?.every_s ?? EVERY_S}
                    onchange={(e) => setTrigger(r, { every_s: everyValue(e.currentTarget.value) })}
                    aria-label="At most every, seconds"
                  />
                  s
                </label>
              </div>
            {:else}
              <div class="row view">
                <span class="name">{r.name}</span>
                <code class="pattern" style={css(r)}>{r.pattern}</code>
                {#if r.scope === 'line'}<span class="tag">line</span>{/if}
                {#if r.fullscreen === false}<span class="tag">not in full-screen apps</span>{/if}
                {#each triggerTags(r.trigger) as tag (tag)}<span class="tag acts"><Icon name="bell" size={9} /> {tag}</span>{/each}
                {#if r.enabled === false}<span class="tag">off</span>{/if}
              </div>
            {/if}
            {#if errors[i]}<p class="error">{errors[i]}</p>{/if}
          </li>
        {:else}
          <li class="empty">No rules yet.</li>
        {/each}
      </ol>
      <p class="hint">
        JavaScript regex; a leading <code>(?i)</code> ignores case. A colour comes from the family's set, or is a terminal colour
        (<code>red</code>, <code>bright_black</code>, <code>foreground</code>…) that follows the host's theme. The first rule wins where matches overlap. The terminal
        draws colours and underline (no underline in full-screen apps: xterm.js hides decoration elements on the alternate
        screen); bold and italic show here only (xterm.js decorations cannot draw them).
      </p>
    {/if}
  </section>

  <section class="preview">
    <div class="head">
      <h3>Preview</h3>
      <div class="head-buttons">
        <button class:on={source === 'sample'} onclick={() => (source = 'sample')}>Sample text</button>
        <button class:on={source === 'tab'} onclick={showTab} title="Reads them again">This tab, last 200 lines</button>
      </div>
    </div>
    {#if source === 'sample'}
      <textarea bind:value={sample} spellcheck="false" aria-label="Sample text"></textarea>
    {/if}
    <pre class="out" class:bells={preview.some((l) => l.bell)}>{#each preview as line, n (n)}<div class="pline" style={line.style}>{#if line.bell}<span class="bell-mark" title="A trigger acts on this line"><Icon name="bell" size={10} /></span>{/if}{#each line.parts as p, k (k)}<span style={p.style}>{p.text}</span>{/each}</div>{/each}</pre>
  </section>
</div>

<style>
  .editor {
    display: grid;
    grid-template-columns: 180px minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr) minmax(160px, 38%);
    gap: 0 16px;
    height: 100%;
    min-height: 0;
  }
  .sets {
    grid-row: 1 / 3;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: auto;
    border-right: 1px solid var(--border-divider);
    padding-right: 12px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-tertiary);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }
  .head h3 {
    margin: 0;
    text-transform: none;
    font-size: 14px;
    color: var(--text-primary);
    letter-spacing: 0;
  }
  /* theme-kit §4c: 22 px in pages, on the field surface; the primary one in the accent. */
  button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 22px;
    padding: 0 10px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    font: inherit;
    font-size: 12px;
  }
  button:hover:not(:disabled) {
    background: var(--bg-item-hover);
  }
  button:disabled {
    opacity: 0.5;
  }
  button.primary {
    background: var(--accent);
    color: var(--on-accent);
    border-color: var(--accent);
  }
  button.on {
    background: var(--bg-item-active);
  }
  .set {
    display: flex;
    justify-content: space-between;
    align-items: center;
    background: transparent;
    border-color: transparent;
    text-align: left;
  }
  .set.on {
    background: var(--bg-item-active);
  }
  .add {
    margin-top: 8px;
  }
  .origin {
    font-size: 10px;
    color: var(--text-tertiary);
    font-weight: 400;
  }
  .origin-changed {
    color: var(--group-staging);
  }
  .hint {
    font-size: 11px;
    color: var(--text-tertiary);
    line-height: 1.45;
  }
  input,
  select,
  textarea {
    height: 26px;
    padding: 0 6px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
    font-size: 12px;
  }
  input[type='color'] {
    width: 26px;
    padding: 1px;
  }
  .new-name {
    margin-top: 8px;
  }
  .rules {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: auto;
  }
  .rules > .head {
    position: sticky;
    top: 0;
    z-index: 1;
    padding: 2px 0 6px;
    background: var(--bg-app);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
  }
  .head-buttons {
    display: flex;
    gap: 6px;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .list li {
    padding: 6px 8px;
    border: 1px solid var(--border-divider);
    border-radius: 6px;
    background: var(--bg-sidebar);
  }
  .list li.off {
    opacity: 0.6;
  }
  .list li.empty {
    color: var(--text-tertiary);
    font-size: 12px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .row + .row {
    margin-top: 6px;
  }
  .row .name {
    width: 130px;
    font-size: 12px;
  }
  .row .pattern {
    flex: 1;
    min-width: 200px;
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .view code.pattern {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row button {
    width: 22px;
    padding: 0;
  }
  .style {
    font-size: 11px;
    color: var(--text-tertiary);
  }
  .style label,
  .style .colour {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .tag {
    font-size: 10px;
    color: var(--text-tertiary);
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    padding: 0 4px;
  }
  .tag.acts {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--accent-line);
  }
  .trigger .when {
    color: var(--text-secondary);
  }
  .trigger .every {
    width: 56px;
  }
  .row .play {
    width: 20px;
    height: 20px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  /* A trigger acts on the line: a bell in a gutter the lines make room for. */
  .out.bells .pline {
    position: relative;
    padding-left: 16px;
  }
  .bell-mark {
    position: absolute;
    left: 0;
    top: 0.25em;
    display: inline-flex;
    color: #0a84ff;
  }
  .error {
    margin: 4px 0 0;
    font-size: 11px;
    color: var(--group-prod);
  }
  .preview {
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding-top: 10px;
    border-top: 1px solid var(--border-divider);
  }
  textarea {
    height: 64px;
    padding: 6px;
    font-family: var(--font-mono);
    resize: vertical;
    margin-bottom: 6px;
  }
  .out {
    flex: 1;
    min-height: 0;
    overflow: auto;
    margin: 0;
    padding: 8px;
    background: var(--bg-code);
    color: var(--text-primary);
    border: 1px solid var(--border-divider);
    border-radius: 6px;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.4;
  }
</style>
