<script lang="ts">
  /**
   * A Lucide icon to pick: a search box and a grid of matches (a few suggestions when the box is
   * empty). Hosts (HostInfo) and macros (Settings › Macros, SKEIN-39) share it.
   */
  import LucideIcon from './LucideIcon.svelte';
  import { searchIcons } from './lucide.svelte';

  let {
    value = '',
    suggested,
    onpick,
  }: {
    /** The icon chosen now ('' for none): its button is marked. */
    value?: string;
    /** Shown while nothing is typed. */
    suggested: string[];
    onpick: (name: string) => void;
  } = $props();

  let query = $state('');
  const hits = $derived(searchIcons(query, 40));
</script>

<input class="icon-search" bind:value={query} placeholder="Find a Lucide icon: server, database…" spellcheck="false" aria-label="Find an icon" />
<div class="icon-grid">
  {#each query ? hits : suggested as name (name)}
    <button type="button" class:on={name === value} onclick={() => onpick(name)} title={name} aria-label="Icon {name}">
      <LucideIcon {name} size={16} />
    </button>
  {:else}
    <span class="none">No icon named like “{query}”.</span>
  {/each}
</div>

<style>
  .icon-search {
    height: 26px;
    padding: 0 8px;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    font: inherit;
  }
  .icon-grid {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    max-height: 120px;
    overflow-y: auto;
  }
  .icon-grid button {
    width: 28px;
    height: 28px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    color: var(--text-secondary);
    border: 1px solid transparent;
    border-radius: 5px;
  }
  .icon-grid button:hover {
    background: var(--bg-item-hover);
  }
  .icon-grid button.on {
    border-color: var(--text-tertiary);
  }
  .none {
    color: var(--text-tertiary);
    font-size: 12px;
  }
</style>
