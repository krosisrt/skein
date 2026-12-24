<script lang="ts">
  /**
   * Settings › Appearance (theme-kit DESIGN §4a, TK3): tabs of two columns, built from the
   * package's components. The interface and accent go to hosts.toml `[app]`; the terminal
   * colours, font and size to `[defaults]`, under every group and host (DESIGN §6). Changes
   * apply at once: the main window is the preview.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import {
    activeSlot,
    BUILTIN_SCHEMES,
    contentOpacity,
    formatScheme,
    hasOverrides,
    importSchemes,
    OPACITY_STEP,
    opacityAvailable,
    placeThemeSchemes,
    schemesNamed,
    type TextStrength,
    type Theme,
    type ThemeColours,
    windowOpacity,
    type AnsiName,
    type ContentColors,
    type InstalledFont,
    type Overrides,
    resolve,
    type Scheme,
    schemeId,
    shownScheme,
    textPicks,
    uniqueSchemeId,
    useBundledFont,
    withBundled,
  } from '@krosis/theme-kit';
  import {
    AnsiGrid,
    ColourField,
    FontPicker,
    FontSample,
    InterfaceTab,
    Palette256,
    Range,
    SchemeSelect,
    Segmented,
    Tabs,
    TextPicks,
    YourSchemes,
  } from '@krosis/theme-kit/svelte';
  import { appearance, hasMaterial, interfaceOptions, setAccent, setMode, setOpacity, setStrength, setTitleBar, takeApp, ui } from '$lib/interface.svelte';
  import { platform } from '$lib/platform';
  import { flashSaved } from '$lib/saved.svelte';
  import { contentColors, dimInactive, SKEIN_DEFAULTS, SKEIN_DIM_INACTIVE, terminalSetting } from '$lib/theme';
  import { customList, customSchemes, loadCustomSchemes, watchCustomSchemes } from '$lib/customSchemes.svelte';
  import ThemesTab from './ThemesTab.svelte';

  const os = platform(navigator.userAgent) === 'mac' ? 'macos' : 'linux';

  interface Resolved {
    key: string;
    value: unknown;
  }

  let colours = $state<ContentColors>(contentColors(undefined));
  /** `[defaults.terminal] dim_inactive` (TK5): kept beside the colours, written with them. */
  let dim = $state(SKEIN_DIM_INACTIVE);
  let font = $state('JetBrains Mono');
  let size = $state(13);
  /** The installed fonts plus the ones Skein ships (Cascadia Code and Mono, theme-kit 0.3.1). */
  let installed = $state<InstalledFont[]>(withBundled([]));
  let error = $state('');
  let tab = $state('interface');
  let cell = $state<number | null>(null);
  let show256 = $state(false);
  /** `[defaults]` still has M2's `theme`: removed with the first write of the colours. */
  let legacyTheme = false;

  const shown = $derived(appearance());
  const slot = $derived(activeSlot(colours, shown));
  // The user's own schemes (TK5) resolve too; a deleted one falls back to Graphite, `missing`.
  const scheme = $derived(resolve(colours, shown, { custom: customSchemes.byId }));
  const overrides = $derived<Overrides>(colours[slot].overrides ?? {});
  const SLOT_LABEL = { dark: 'dark interface', light: 'light interface', fixed: 'every interface' };

  // A shipped font is loaded only once chosen (a choice, not a default), here for the sample.
  $effect(() => void useBundledFont(font));

  const TABS = [
    { id: 'interface', label: 'Interface' },
    { id: 'colours', label: 'Colours' },
    { id: 'palette', label: 'Palette' },
    { id: 'fonts', label: 'Fonts' },
    { id: 'window', label: 'Window' },
    // Themes last (owner, 2026-12-13, both apps: "weird that themes is the first tab").
    { id: 'themes', label: 'Themes' },
  ];

  // ----- Reading -----

  async function load() {
    try {
      const v = await invoke<{ app: Parameters<typeof takeApp>[0]; defaults: Resolved[]; legacy_theme: boolean }>(
        'appearance_settings',
      );
      const get = (k: string) => v.defaults.find((r) => r.key === k)?.value;
      takeApp(v.app);
      colours = contentColors(get('terminal'));
      dim = dimInactive(get('terminal'));
      const f = get('font');
      font = typeof f === 'string' && f ? f : 'JetBrains Mono';
      const s = Number(get('font_size'));
      size = s >= 6 && s <= 48 ? s : 13;
      legacyTheme = v.legacy_theme;
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    void load();
    void invoke<InstalledFont[]>('fonts_list')
      .then((f) => (installed = withBundled(f)))
      .catch(() => {});
    // Hand edits and the other window; not the echo of our own writes, which would undo a
    // colour still being dragged.
    const un = listen('hosts-changed', () => {
      if (!timer && Date.now() - lastWrite > 1000) void load();
    });
    const unSchemes = watchCustomSchemes();
    return () => {
      void un.then((f) => f());
      void unSchemes.then((f) => f());
    };
  });

  // ----- Writing: colours in [defaults.terminal], after a short pause (a dragged colour
  // fires many times) -----

  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastWrite = 0;

  function save() {
    clearTimeout(timer);
    timer = setTimeout(() => void write(), 250);
  }

  async function write() {
    timer = undefined;
    lastWrite = Date.now();
    // The whole table is written, so the fade goes with it (only when it is not Skein's own).
    const value = { ...terminalSetting(colours), ...(dim !== SKEIN_DIM_INACTIVE ? { dim_inactive: dim } : {}) };
    try {
      await invoke('defaults_setting_set', { key: 'terminal', value: Object.keys(value).length ? value : null });
      if (legacyTheme) {
        await invoke('defaults_setting_set', { key: 'theme', value: null });
        legacyTheme = false;
      }
      error = '';
      flashSaved();
    } catch (e) {
      error = String(e);
    }
    lastWrite = Date.now();
  }

  async function setDefault(key: 'font' | 'font_size', value: string | number | null) {
    lastWrite = Date.now();
    try {
      await invoke('defaults_setting_set', { key, value });
      flashSaved();
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  function update(fn: (o: Overrides) => void) {
    const o: Overrides = JSON.parse(JSON.stringify(overrides));
    fn(o);
    colours[slot] = { ...colours[slot], overrides: o };
    save();
  }

  type Named = 'background' | 'foreground' | 'cursor' | 'selection';
  function setColour(name: Named, hex: string | undefined) {
    update((o) => {
      if (hex === undefined) delete o[name];
      else o[name] = hex;
    });
  }
  function setAnsi(name: AnsiName, hex: string) {
    update((o) => (o.ansi = { ...o.ansi, [name]: hex }));
  }
  function resetAnsi() {
    update((o) => delete o.ansi);
  }
  function setCell(n: number, hex: string | undefined) {
    update((o) => {
      const p = { ...o.palette };
      if (hex === undefined) delete p[n];
      else p[n] = hex;
      o.palette = p;
    });
  }
  /** Another scheme for a slot clears that slot's changes (theme-kit DESIGN §4). */
  function setScheme(which: 'light' | 'dark' | 'fixed', id: string) {
    colours[which] = { scheme: id };
    save();
  }

  function fail(e: unknown) {
    error = String(e);
  }

  // ----- Your schemes (theme-kit T4, TK5, TK13): the shared YourSchemes control does the
  // buttons and the notes; these do the files and say what happened. -----

  const isCustom = $derived(Object.hasOwn(customSchemes.byId, colours[slot].scheme));

  /** Names a new file may not take: built-ins, and every file already in the folder. */
  function takenIds(): string[] {
    return [...Object.keys(BUILTIN_SCHEMES), ...Object.keys(customSchemes.byId), ...Object.keys(customSchemes.problems)];
  }

  /** Put a scheme to use: for every interface when one scheme is set, else for the one it pairs with. */
  function use(s: Scheme): 'light' | 'dark' | 'fixed' {
    const which = colours.follow === 'fixed' ? 'fixed' : s.appearance;
    setScheme(which, s.id);
    return which;
  }

  /**
   * Import (as Kairo's): the Open panel as a sheet on this window (`scheme_pick_file`, which reads
   * only the file picked, 2 MB at most); theme-kit reads the formats (`importSchemes`).
   */
  async function importScheme(): Promise<string | null> {
    const file = await invoke<{ name: string; text: string } | null>('scheme_pick_file');
    if (!file) return null;
    const found = importSchemes(file.text, file.name);
    if (!found.length) throw new Error('no colour scheme in that file');
    const taken = takenIds();
    const saved: Scheme[] = [];
    for (const r of found) {
      const id = uniqueSchemeId(r.scheme.id, taken);
      taken.push(id);
      const s: Scheme = { ...r.scheme, id };
      await invoke('scheme_save', { id, text: formatScheme(s) });
      saved.push(s);
    }
    await loadCustomSchemes();
    const first = saved[0];
    if (saved.length === 1 && first) return `Imported “${first.name}”. It is now in use (${SLOT_LABEL[use(first)]}).`;
    return `Imported ${saved.length} schemes: choose one in Colours.`;
  }

  /** Save as scheme: the colours shown, with the changes made here, as a scheme of the user's own. */
  async function saveScheme(name: string): Promise<string> {
    const id = uniqueSchemeId(schemeId(name), takenIds());
    await invoke('scheme_save', { id, text: formatScheme(shownScheme(scheme, overrides, id, name)) });
    await loadCustomSchemes();
    setScheme(slot, id);
    return `Saved “${name}”. It is now in use (${SLOT_LABEL[slot]}).`;
  }

  /**
   * Export… (SKEIN-12): the colours shown, as Save as would keep them, to a file the user picks
   * (the Save panel is Rust's, `scheme_export`). With changes made here, the file is named
   * "<scheme> (changed)", so it never passes for the scheme itself.
   */
  async function exportScheme(): Promise<string | null> {
    const name = hasOverrides(overrides) ? `${scheme.name} (changed)` : scheme.name;
    const s = shownScheme(scheme, overrides, schemeId(name), name);
    return (await invoke<boolean>('scheme_export', { id: s.id, text: formatScheme(s) })) ? `Exported “${name}”.` : null;
  }

  async function deleteScheme(): Promise<string> {
    const id = colours[slot].scheme;
    const name = scheme.name;
    await invoke('scheme_delete', { id });
    // Every slot that used it goes back to Skein's own for that slot. A host or group that
    // names it falls back to Graphite, marked not found in its settings.
    let changed = false;
    for (const which of ['light', 'dark', 'fixed'] as const) {
      if (colours[which].scheme === id) {
        colours[which] = { scheme: SKEIN_DEFAULTS[which].scheme };
        changed = true;
      }
    }
    if (changed) save();
    await loadCustomSchemes();
    return `Deleted “${name}”.`;
  }

  // ----- Window: the terminal's opacity (theme-kit T10) -----

  /** Whether the material can show now: macOS, and the interface in the OS's own mode. */
  const seeThrough = $derived(opacityAvailable(shown, interfaceOptions()));
  const followsWindow = $derived(typeof colours.opacity !== 'number');
  const terminalOpacity = $derived(contentOpacity(colours.opacity, shown, interfaceOptions()));

  function setFollowsWindow(follows: boolean) {
    colours.opacity = follows ? 'window' : windowOpacity(shown, interfaceOptions());
    save();
  }

  // ----- Themes (theme-kit TK12, SKEIN-12): the whole look in one file -----

  /** The look as it is now, as a theme (its custom schemes embedded, so the file stands alone). */
  function currentTheme(id: string, name: string): Theme {
    const c: ThemeColours = JSON.parse(
      JSON.stringify({ follow: colours.follow, light: colours.light, dark: colours.dark, fixed: colours.fixed, minContrast: colours.minContrast }),
    );
    if (colours.palette256) c.palette256 = colours.palette256;
    if (colours.opacity !== undefined) c.opacity = colours.opacity;
    return {
      id,
      name,
      interface: { mode: ui.mode, accent: ui.accent, opacity: ui.opacity, strength: ui.strength as TextStrength },
      colours: c,
      fonts: { mono: font, monoSize: size },
      schemes: schemesNamed(c, customSchemes.byId),
    };
  }

  /** Applying a theme: its schemes among the user's own (the same colours reused, a taken name
   *  renamed), then what it holds, all at once; the rest stays as it is. */
  async function applyTheme(theme: Theme) {
    const placed = placeThemeSchemes(theme, customSchemes.byId);
    for (const s of placed.save) await invoke('scheme_save', { id: s.id, text: formatScheme(s) });
    if (placed.save.length) await loadCustomSchemes();
    const i = theme.interface;
    changeInterface({ mode: i.mode, opacity: i.opacity, strength: i.strength, accent: i.accent });
    const c = placed.colours;
    if (c) {
      const next: ContentColors = { ...colours };
      if (c.follow) next.follow = c.follow;
      for (const s of ['light', 'dark', 'fixed'] as const) {
        const slot = c[s];
        if (slot) next[s] = slot;
      }
      if (c.minContrast !== undefined) next.minContrast = c.minContrast;
      if (c.palette256) next.palette256 = c.palette256;
      if (c.opacity !== undefined) next.opacity = c.opacity;
      colours = next;
      clearTimeout(timer);
      await write();
    }
    if (theme.fonts.mono) {
      font = theme.fonts.mono;
      await setDefault('font', font);
    }
    if (theme.fonts.monoSize) {
      size = Math.min(48, Math.max(6, Math.round(theme.fonts.monoSize)));
      await setDefault('font_size', size);
    }
    if (error) throw new Error(error);
  }

  /** The Interface tab (theme-kit's): one or more of the four values changed. */
  function changeInterface(c: { mode?: typeof ui.mode; opacity?: number; strength?: number; accent?: string }) {
    if (c.mode !== undefined) void setMode(c.mode).catch(fail);
    if (c.opacity !== undefined) void setOpacity(c.opacity).catch(fail);
    if (c.strength !== undefined) void setStrength(c.strength).catch(fail);
    if (c.accent !== undefined) void setAccent(c.accent).catch(fail);
  }
</script>

<div class="appearance">
  {#if error}<p class="error">{error}</p>{/if}
  <Tabs tabs={TABS} bind:selected={tab} label="Appearance">
    {#snippet panel(id)}
      {#if id === 'themes'}
        <ThemesTab current={currentTheme} onapply={applyTheme} />
      {:else if id === 'interface'}
        <InterfaceTab
          mode={ui.mode}
          opacity={ui.opacity}
          strength={ui.strength}
          accent={ui.accent}
          osDark={ui.osDark}
          material={hasMaterial}
          onchange={changeInterface}
        />
        <p class="hint">
          System follows macOS or the desktop. The terminal follows too, unless Colours sets one scheme for every
          interface or a host has its own.
        </p>
        <!-- One place for opacity (owner, 2026-12-13, both apps): the terminal's beside the window's. -->
        <div class="cols">
          <section>
            <h3>Terminal opacity</h3>
            <label class="check">
              <input
                type="checkbox"
                checked={followsWindow}
                disabled={!seeThrough}
                onchange={(e) => setFollowsWindow(e.currentTarget.checked)}
              />
              Same as the window
            </label>
            <Range
              label="Terminal opacity"
              step={OPACITY_STEP}
              value={terminalOpacity}
              disabled={!seeThrough || followsWindow}
              format={(v) => `${v} %`}
              onchange={(v) => {
                colours.opacity = v;
                save();
              }}
            />
            <p class="hint">
              {#if !hasMaterial}
                This system has no window transparency.
              {:else if !seeThrough}
                Opaque while the appearance differs from the system.
              {:else}
                How much of the desktop shows through the terminal; the window's own is above.
              {/if}
            </p>
          </section>
          <!-- SKEIN-44: what the title bar shows beside the search field (`[app] title_bar`). -->
          <section>
            <h3>Title bar</h3>
            <label class="field" for="title-bar">Shows</label>
            <select id="title-bar" value={ui.titleBar} onchange={(e) => void setTitleBar(e.currentTarget.value).catch((err) => (error = String(err)))}>
              <option value="full">The host and what needs you</option>
              <option value="session">The host</option>
              <option value="window">What needs you in the window</option>
              <option value="name">The session's name</option>
            </select>
            <p class="hint">
              What needs you: sessions that dropped, notices not seen yet, tunnels that are down. The search field shows
              in every choice while there is room for it; the shell's folder and the running command are in the status bar.
            </p>
          </section>
        </div>
      {:else if id === 'colours'}
        <div class="cols">
          <section>
            <h3>Scheme</h3>
            <Segmented
              label="Terminal colours"
              value={colours.follow}
              options={[
                { value: 'interface', label: 'Follow the interface' },
                { value: 'fixed', label: 'One scheme' },
              ]}
              onchange={(f: 'interface' | 'fixed') => {
                colours.follow = f;
                save();
              }}
            />
            {#if colours.follow === 'interface'}
              <label class="field" for="scheme-dark">With a dark interface</label>
              <SchemeSelect id="scheme-dark" value={colours.dark.scheme} custom={customList()} appearance="dark" onchange={(s) => setScheme('dark', s)} />
              <label class="field" for="scheme-light">With a light interface</label>
              <SchemeSelect id="scheme-light" value={colours.light.scheme} custom={customList()} appearance="light" onchange={(s) => setScheme('light', s)} />
            {:else}
              <label class="field" for="scheme-fixed">Scheme</label>
              <SchemeSelect id="scheme-fixed" value={colours.fixed.scheme} custom={customList()} onchange={(s) => setScheme('fixed', s)} />
            {/if}
            {#if scheme.missing}
              <p class="warn">“{colours[slot].scheme}” is not found; the terminal shows {scheme.name}.</p>
            {/if}
            <p class="hint">
              Every host uses these unless its group or its own settings say otherwise (Host settings, or
              <code>[host."…".terminal]</code> in <code>hosts.toml</code>).
            </p>

            <!-- Beside the scheme pickers (owner, 2026-12-13: moved from Palette, both apps). -->
            <YourSchemes
              scheme={scheme.name}
              canDelete={isCustom}
              problems={customSchemes.problems}
              onimport={importScheme}
              onsave={saveScheme}
              onexport={exportScheme}
              ondelete={deleteScheme}
            />
          </section>
          <section>
            <h3>Adjust <span class="sub">{scheme.name}, {SLOT_LABEL[slot]}</span></h3>
            <div class="colour-row">
              <label for="colour-background">Background</label>
              <ColourField
                id="colour-background"
                value={scheme.background}
                overridden={overrides.background !== undefined}
                onchange={(h) => setColour('background', h)}
                onreset={() => setColour('background', undefined)}
              />
            </div>
            <div class="colour-row">
              <label for="colour-text">Text</label>
              <ColourField
                id="colour-text"
                value={scheme.foreground}
                against={scheme.background}
                overridden={overrides.foreground !== undefined}
                onchange={(h) => setColour('foreground', h)}
                onreset={() => setColour('foreground', undefined)}
              />
            </div>
            <TextPicks
              picks={textPicks(scheme.scheme, scheme.background)}
              background={scheme.background}
              value={scheme.foreground}
              onchange={(h) => setColour('foreground', h)}
            />
            <div class="colour-row">
              <label for="colour-cursor">Cursor</label>
              <ColourField
                id="colour-cursor"
                value={scheme.cursor}
                against={scheme.background}
                overridden={overrides.cursor !== undefined}
                onchange={(h) => setColour('cursor', h)}
                onreset={() => setColour('cursor', undefined)}
              />
            </div>
            <div class="colour-row">
              <label for="colour-selection">Selection</label>
              <ColourField
                id="colour-selection"
                value={scheme.selection}
                overridden={overrides.selection !== undefined}
                onchange={(h) => setColour('selection', h)}
                onreset={() => setColour('selection', undefined)}
              />
            </div>
            <h4>Minimum contrast</h4>
            <Segmented
              label="Minimum contrast"
              value={colours.minContrast}
              options={[
                { value: 1, label: 'Off' },
                { value: 3, label: '3:1' },
                { value: 4.5, label: '4.5:1' },
                { value: 7, label: '7:1' },
              ]}
              onchange={(m: number) => {
                colours.minContrast = m;
                save();
              }}
            />
            <p class="hint">Text the programs colour too dimly is lightened or darkened to reach it.</p>
          </section>
        </div>
      {:else if id === 'palette'}
        <div class="cols">
          <section>
            <h3>Colours 0–15 <span class="sub">{scheme.name}</span></h3>
            <AnsiGrid colours={scheme.ansi} overridden={Object.keys(overrides.ansi ?? {}) as AnsiName[]} onchange={setAnsi} />
            {#if Object.keys(overrides.ansi ?? {}).length}
              <button type="button" class="link" onclick={resetAnsi}>Reset 0–15 to the scheme</button>
            {/if}

          </section>
          <section>
            <h3>Colours 16–255</h3>
            <Segmented
              label="Colours 16 to 255"
              value={colours.palette256 ?? 'standard'}
              options={[
                { value: 'standard', label: 'Standard' },
                { value: 'generated', label: 'From the scheme' },
              ]}
              onchange={(m: 'standard' | 'generated') => {
                colours.palette256 = m;
                save();
              }}
            />
            <p class="hint">
              Standard is xterm's table, as most programs expect. From the scheme blends the cube and greys from its
              colours.
            </p>
            {#if show256}
              <Palette256
                colours={scheme.palette}
                edited={scheme.edited}
                bind:selected={cell}
                onchange={(n, h) => setCell(n, h)}
                onreset={(n) => setCell(n, undefined)}
              />
            {:else}
              <button type="button" class="link" onclick={() => (show256 = true)}>Show colours 16–255</button>
            {/if}
          </section>
        </div>
      {:else if id === 'window'}
        <div class="cols">
          <section>
            <h3>Inactive split</h3>
            <Range
              label="Dim inactive split"
              min={0}
              max={60}
              step={5}
              value={Math.round(dim * 100)}
              format={(v) => (v ? `${v} %` : 'Off')}
              onchange={(v) => {
                dim = v / 100;
                save();
              }}
            />
            <p class="hint">How far a pane fades while another pane of the same tab has the keys.</p>
          </section>
          <section>
            <h3>Group tint</h3>
            <p class="hint">
              A group's sessions can lean towards the group's colour, so production looks different at a glance. Set it
              per group in Host settings.
            </p>
          </section>
        </div>
      {:else}
        <div class="cols">
          <section>
            <h3>Terminal font</h3>
            <FontPicker
              label="Terminal font"
              value={font}
              kind="mono"
              {installed}
              platform={os}
              onchange={(f) => {
                font = f;
                void setDefault('font', f);
              }}
            />
            <label class="field" for="font-size">Size</label>
            <input
              id="font-size"
              class="size"
              type="number"
              min="8"
              max="32"
              value={size}
              onchange={(e) => {
                const n = Math.round(Number(e.currentTarget.value));
                if (n >= 8 && n <= 32) {
                  size = n;
                  void setDefault('font_size', n);
                }
              }}
            />
            <p class="hint">A host or group can set its own font and size (Host settings).</p>
          </section>
          <section>
            <h3>Sample</h3>
            <FontSample family={font} kind="mono" {size} background={scheme.background} foreground={scheme.foreground} />
          </section>
        </div>
      {/if}
    {/snippet}
  </Tabs>
</div>

<style>
  /* theme-kit's components draw with --tk-* (its README's mapping for skein). */
  .appearance {
    --tk-fg: var(--text-primary);
    --tk-fg-2: var(--text-secondary);
    --tk-fg-3: var(--text-tertiary);
    --tk-field: var(--bg-raised);
    --tk-line: var(--border-subtle);
    --tk-hover: var(--bg-item-hover);
    --tk-accent: var(--accent);
    --tk-on-accent: var(--on-accent);
    --tk-base: var(--bg-app);
    --tk-mono: var(--font-mono);
    --tk-text: var(--font-system);
    font-size: 12px;
    color: var(--text-primary);
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 24px;
    padding-top: 14px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  h3 {
    margin: 0 0 2px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-primary);
  }
  h4 {
    margin: 8px 0 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-secondary);
  }
  .sub {
    font-weight: 400;
    color: var(--text-tertiary);
  }
  .colour-row {
    display: grid;
    grid-template-columns: 7em 1fr;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }
  .colour-row label {
    color: var(--text-secondary);
  }
  .field {
    margin-top: 4px;
    color: var(--text-secondary);
  }
  .hint {
    margin: 2px 0 0;
    font-size: 11px;
    line-height: 1.45;
    color: var(--text-tertiary);
  }
  .warn {
    margin: 0;
    color: var(--group-staging);
  }
  .error {
    margin: 0 0 8px;
    color: var(--group-prod);
  }
  .size {
    width: 72px;
    padding: 4px 6px;
    background: var(--bg-raised);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    color: var(--text-primary);
    font: inherit;
  }
  .link {
    align-self: flex-start;
    padding: 0;
    background: none;
    border: 0;
    color: var(--text-secondary);
    text-decoration: underline;
    cursor: pointer;
  }
  code {
    font-family: var(--font-mono);
    font-size: 11px;
  }
</style>
