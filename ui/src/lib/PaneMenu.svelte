<script lang="ts">
  /** A terminal's right-click menu. It takes the keys while open, so none reach the shell. */
  import { onMount } from 'svelte';
  import { placeMenu } from './paneMenu';

  interface Item {
    label: string;
    hint?: string;
    disabled?: boolean;
    /** A line above it. */
    rule?: boolean;
    run: () => void;
  }
  let { x, y, up = false, items, onclose }: { x: number; y: number; /** Opens above the point: from the status bar. */ up?: boolean; items: Item[]; onclose: (refocus: boolean) => void } = $props();

  let menu: HTMLDivElement;
  let pos = $state({ x: 0, y: 0 });

  onMount(() => {
    pos = placeMenu({ x, y, up }, { w: menu.offsetWidth, h: menu.offsetHeight }, { w: innerWidth, h: innerHeight });
    menu.focus();
    // A right-click reaches the window while another app is in front, and the menu opens there;
    // the first click on an item would then only bring the window forward. Bring it now
    // (SKEIN-50, as Kairo OCU-54).
    if (!document.hasFocus()) void raise();
  });

  async function raise() {
    try {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      await getCurrentWindow().setFocus();
    } catch {
      /* the menu still works, from a second click */
    }
  }

  function choose(item: Item) {
    onclose(true);
    item.run();
  }

  function onkeydown(e: KeyboardEvent) {
    const all = [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === 'ArrowDown') all[(i + 1) % all.length]?.focus();
    else if (e.key === 'ArrowUp') all[i <= 0 ? all.length - 1 : i - 1]?.focus();
    else if (e.key === 'Escape' || e.key === 'Tab') onclose(true);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<svelte:window
  onkeydowncapture={(e) => {
    // The terminal may take the focus back after the right-click (SKEIN-10: Esc did not close
    // the menu): Esc closes it wherever the focus is, and never reaches the terminal; the arrows
    // bring the focus into it.
    if (menu.contains(document.activeElement)) return;
    if (e.key === 'Escape') onclose(true);
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const all = [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
      (e.key === 'ArrowDown' ? all[0] : all[all.length - 1])?.focus();
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }}
  onpointerdowncapture={(e) => {
    if (!menu.contains(e.target as globalThis.Node)) onclose(false);
  }}
  onblur={() => onclose(false)}
  onresize={() => onclose(false)}
/>

<div class="pane-menu tk-popover" role="menu" aria-label="Pane" tabindex="-1" bind:this={menu} style:left="{pos.x}px" style:top="{pos.y}px"
  {onkeydown} oncontextmenu={(e) => e.preventDefault()}>
  {#each items as item, i (i)}
    {#if item.rule}<div class="rule"></div>{/if}
    <button class="tk-list-row" role="menuitem" disabled={item.disabled} onclick={() => choose(item)}>
      <span>{item.label}</span>{#if item.hint}<kbd>{item.hint}</kbd>{/if}
    </button>
  {/each}
</div>

<style>
  .pane-menu {
    position: fixed;
    z-index: 25;
    min-width: 190px;
    max-width: 360px;
    /* A long list (Move to Folder) scrolls inside the window. */
    max-height: calc(100vh - 8px);
    overflow-y: auto;
    /* theme-kit's .tk-popover draws it, .tk-list-row its items (STYLE.md, Dialogs and popovers). */
    outline: none;
  }
  button > span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  button {
    display: flex;
    justify-content: space-between;
    gap: 20px;
    width: 100%;
    background: transparent;
    color: var(--text-primary);
    border: none;
    text-align: left;
  }
  button:not(:disabled):hover,
  button:focus-visible {
    background: var(--accent);
    color: var(--on-accent);
    outline: none;
  }
  button:disabled {
    opacity: 0.45;
  }
  kbd {
    font: inherit;
    opacity: 0.65;
  }
  .rule {
    height: 1px;
    margin: 4px 6px;
    background: var(--border-divider);
  }
</style>
