<script lang="ts">
  /** A Lucide icon by name; nothing for an unknown name. */
  import { iconNode } from './lucide.svelte';

  let {
    name,
    size = 15,
    color = 'currentColor',
    strokeWidth = 2,
  }: { name: string | null | undefined; size?: number; color?: string; strokeWidth?: number } = $props();
  const node = $derived(iconNode(name));
</script>

{#if node}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} stroke-width={strokeWidth} stroke-linecap="round"
    stroke-linejoin="round" aria-hidden="true">
    {#each node as [tag, attrs], i (i)}
      <svelte:element this={tag} {...attrs} />
    {/each}
  </svg>
{/if}
