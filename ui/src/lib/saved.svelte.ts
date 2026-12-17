/**
 * The settings window's "Saved" note (theme-kit §4a): shown for a moment after a change is
 * written, since changes apply at once and there is no Save button.
 */
export const savedNote = $state({ on: false });
let timer: ReturnType<typeof setTimeout> | undefined;

export function flashSaved() {
  savedNote.on = true;
  clearTimeout(timer);
  timer = setTimeout(() => (savedNote.on = false), 1500);
}
