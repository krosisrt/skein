/**
 * Fuzzy matching for the ⌘K palette: the query's characters must appear in order. Scores
 * favour a match at the start, at word starts (after - . _ @ space /) and consecutive runs.
 * Returns null for no match, else a score (higher is better) and the matched positions.
 */
export interface FuzzyMatch {
  score: number;
  positions: number[];
}

const BOUNDARY = /[\s\-._@/:]/;

export function fuzzy(query: string, text: string): FuzzyMatch | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 0, positions: [] };
  const t = text.toLowerCase();
  // A plain substring is the best kind of match.
  const at = t.indexOf(q);
  if (at >= 0) {
    const positions = Array.from({ length: q.length }, (_, i) => at + i);
    const start = at === 0 ? 50 : BOUNDARY.test(t[at - 1]) ? 30 : 0;
    return { score: 100 + start + q.length * 4 - t.length * 0.1, positions };
  }
  const positions: number[] = [];
  let score = 0;
  let ti = 0;
  let prev = -2;
  for (const ch of q) {
    const found = t.indexOf(ch, ti);
    if (found < 0) return null;
    if (found === prev + 1) score += 6;
    if (found === 0 || BOUNDARY.test(t[found - 1])) score += 8;
    score += 1;
    positions.push(found);
    prev = found;
    ti = found + 1;
  }
  return { score: score - t.length * 0.1, positions };
}

/** Items ranked by their best field; items with no match are dropped. */
export function rank<T>(query: string, items: T[], fields: (item: T) => string[]): { item: T; match: FuzzyMatch; field: number }[] {
  const out: { item: T; match: FuzzyMatch; field: number }[] = [];
  for (const item of items) {
    const fs = fields(item);
    let best: { match: FuzzyMatch; field: number } | undefined;
    for (let i = 0; i < fs.length; i++) {
      const m = fuzzy(query, fs[i]);
      // The first field (the name) counts a little more than the others.
      if (m && (best === undefined || m.score - i * 5 > best.match.score - best.field * 5)) best = { match: m, field: i };
    }
    if (best) out.push({ item, match: best.match, field: best.field });
  }
  return out.sort((a, b) => b.match.score - b.field * 5 - (a.match.score - a.field * 5));
}
