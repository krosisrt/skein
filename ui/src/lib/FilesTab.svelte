<script lang="ts">
  /**
   * A Files tab (SKEIN-41, docs/ftp/PROPOSAL.md F2): a host's files in a pane tab of its own,
   * with no terminal under it, for an account that has no shell or for browsing alone. It is
   * placed as a terminal is, by its pane's rect under the tab row (TerminalPane), and stays
   * mounted while hidden so its connection, folder and transfers are kept.
   */
  import FilesPanel from './FilesPanel.svelte';
  import type { Tab } from './tabs.svelte';

  let {
    tab,
    active,
    shown,
    rect,
    inset = 0,
    framed,
    mod,
    copy,
    onfocused,
  }: {
    tab: Tab;
    active: boolean;
    shown: boolean;
    rect: { x: number; y: number; w: number; h: number } | null;
    inset?: number;
    framed: boolean;
    mod: string;
    copy: (text: string) => void;
    onfocused: () => void;
  } = $props();
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="files-tab"
  class:shown
  class:focused={framed && active}
  style:left={rect ? `${rect.x * 100}%` : null}
  style:top={rect ? `calc(${rect.y * 100}% + ${inset}px)` : null}
  style:width={rect ? `${rect.w * 100}%` : null}
  style:height={rect ? `calc(${rect.h * 100}% - ${inset}px)` : null}
  onpointerdown={onfocused}
>
  <FilesPanel host={tab.target} cwd={null} {mod} inTab showing={shown} onclose={() => {}} oncd={() => {}} {copy} />
</div>

<style>
  /* As a terminal's pane: laid out always, visible only when its tab is shown. */
  .files-tab {
    position: absolute;
    inset: 0;
    display: flex;
    visibility: hidden;
    background: var(--bg-sidebar);
  }
  .files-tab.shown {
    visibility: visible;
    z-index: 1;
  }
</style>
