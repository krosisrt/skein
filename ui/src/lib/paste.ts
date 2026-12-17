/**
 * Multi-line paste asks first (DESIGN §3): a newline in pasted text runs a command. Returns the
 * number of lines that would run, or 0 when the paste can go straight through.
 */
export function linesToConfirm(text: string): number {
  const normalized = text.replace(/\r\n?/g, '\n');
  if (!normalized.includes('\n')) return 0;
  return normalized.replace(/\n$/, '').split('\n').length;
}

/** The first lines, for the confirmation's preview. */
export function preview(text: string, max = 5): string[] {
  const lines = text.replace(/\r\n?/g, '\n').replace(/\n$/, '').split('\n');
  return lines.length > max ? [...lines.slice(0, max), `… ${lines.length - max} more`] : lines;
}
