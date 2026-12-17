/**
 * Text fields hold names, patterns and colours, not prose: macOS autocorrect, capitals and
 * spelling would change them (Mac check of b6a7a9b: "green" became "Green", an unknown colour).
 * Turned off for every input and textarea of a window as it gains focus; password fields are
 * left as they are.
 */
export function plainInputs(doc: Document = document) {
  doc.addEventListener(
    'focusin',
    (e) => {
      const el = e.target;
      if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return;
      if (el instanceof HTMLInputElement && el.type === 'password') return;
      el.setAttribute('autocorrect', 'off');
      el.setAttribute('autocapitalize', 'off');
      el.setAttribute('autocomplete', 'off');
      el.spellcheck = false;
    },
    true,
  );
}
