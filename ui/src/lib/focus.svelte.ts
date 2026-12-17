/**
 * Whether this window has the focus (SKEIN-27: a tab in a window that is not focused is in the
 * background, owner 2026-12-13). One state for the window, kept by its focus and blur events.
 */
export const windowFocus = $state({ focused: typeof document === 'undefined' ? true : document.hasFocus() });

if (typeof window !== 'undefined') {
  window.addEventListener('focus', () => (windowFocus.focused = true));
  window.addEventListener('blur', () => (windowFocus.focused = false));
}
