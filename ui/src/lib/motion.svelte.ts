/**
 * Layout moves (SKEIN-3; theme-kit STYLE.md "Motion": a change that costs work settles once).
 * The family's transitions themselves (fadeMotion, heightMotion, tabMotion) come from
 * `@krosis/theme-kit/svelte`; this is what only Skein needs.
 *
 * A terminal measures its cells and re-flows its text on every size change; while the host list
 * slides that would be every frame. During a layout move the panes keep their size, and each
 * re-measures once when the move is over.
 */
import { motionDuration } from '@krosis/theme-kit/svelte';
import type { MotionSpeed } from '@krosis/theme-kit';

/** Layout moves in progress; terminals re-measure when it is back to 0. */
export const layoutMotion = $state({ moving: 0 });

/**
 * Marks a layout move of `speed` that starts now (the host list sliding, the broadcast banner):
 * terminals hold their size until it ends. A timer, not `transitionend`: a 0 ms move (reduced
 * motion) fires no event, and a move cut short by another fires none for the first.
 */
export function layoutMove(speed: MotionSpeed = 'base'): void {
  const ms = motionDuration(speed);
  if (ms === 0) return;
  layoutMotion.moving++;
  setTimeout(() => {
    layoutMotion.moving = Math.max(0, layoutMotion.moving - 1);
  }, ms + 40);
}
