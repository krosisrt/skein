/**
 * The app's own question dialog, for components that need a yes or no. `window.confirm()` does
 * nothing in macOS's WKWebView (it returns false at once: Mac check of aa3eaeb), so skein never
 * uses it. App.svelte registers the dialog at start.
 */
export interface Question {
  title: string;
  text: string;
  /** A text field: the answer is its value. */
  input: boolean;
  /** The confirming button's label. */
  ok?: string;
  /** The text field's starting value (Rename). */
  value?: string;
}

type Asker = (q: Question) => Promise<string | null>;
let asker: Asker | null = null;

export function setAsker(fn: Asker) {
  asker = fn;
}

/** Asks for a line of text in the app's dialog (Rename…); null when cancelled. */
export async function askText(title: string, text: string, value = '', ok = 'OK'): Promise<string | null> {
  if (!asker) return null;
  return asker({ title, text, input: true, ok, value });
}

/** Asks in the app's dialog; resolves true when confirmed. */
export async function confirmAction(title: string, text: string, ok = 'OK'): Promise<boolean> {
  if (!asker) return false;
  return (await asker({ title, text, input: false, ok })) !== null;
}
