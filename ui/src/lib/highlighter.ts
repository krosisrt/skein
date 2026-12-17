/**
 * Highlighting on a live terminal (DESIGN §7): matches are drawn as xterm.js decorations on the
 * rows in view and on new rows as they arrive. The bytes are never changed, so full-screen apps
 * and the logs see the original output.
 *
 * xterm.js decorations can set a cell's foreground and background colour; underline is drawn as
 * a border on the decoration's element, which xterm.js does not show on the alternate screen
 * (full-screen apps: Mac check of aa3eaeb), so there it is colour only. Bold and italic cannot be drawn by a decoration: they
 * are kept in the rules and shown as "not drawn" in the editor.
 *
 * Each pass has a time budget: a rule that takes more than SLOW_MS in one pass is switched off
 * for this terminal and reported.
 */
import type { IDecoration, IDisposable, IMarker, Terminal } from '@xterm/xterm';
import { compileRules, hex6, joinRows, matchLine, mix, resolveColour, segments, type Cell, type Compiled, type Rule } from './highlight';

const SLOW_MS = 40;
/** Logical lines remembered with their decorations; older ones are dropped beyond this. */
const MAX_LINES = 4000;

interface Entry {
  /** The rows' plain text: a change means the line is matched again. */
  key: string;
  markers: IMarker[];
  decorations: IDecoration[];
}

export class Highlighter {
  private compiled: Compiled[] = [];
  private version = 0;
  private entries = new Map<IMarker, Entry & { version: number }>();
  private frame = 0;
  private disposables: IDisposable[] = [];
  private off = new Set<number>();

  /** `onSlow(name)`: a rule was switched off for taking too long. */
  constructor(
    private term: Terminal,
    private onSlow: (name: string) => void = () => {},
  ) {
    const schedule = () => this.schedule();
    this.disposables.push(
      term.onWriteParsed(schedule),
      term.onScroll(schedule),
      term.onResize(() => this.clear()),
      term.buffer.onBufferChange(() => this.clear()),
    );
  }

  /** New rules: everything is drawn again. Returns the rules whose pattern does not compile. */
  setRules(rules: Rule[]): { name: string; error: string }[] {
    const { compiled, errors } = compileRules(rules);
    this.compiled = compiled;
    this.off.clear();
    this.version++;
    this.clear();
    return errors;
  }

  /** The terminal's colours changed: the rule colours that name a slot are drawn again. */
  redraw() {
    this.version++;
    this.clear();
  }

  dispose() {
    cancelAnimationFrame(this.frame);
    this.clear();
    this.disposables.forEach((d) => d.dispose());
  }

  private clear() {
    for (const [marker, e] of this.entries) {
      e.decorations.forEach((d) => d.dispose());
      e.markers.forEach((m) => m.dispose());
      marker.dispose();
    }
    this.entries.clear();
    this.schedule();
  }

  private schedule() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.pass();
    });
  }

  /** Draws the logical lines that touch the rows in view and changed since last time. */
  private pass() {
    const term = this.term;
    if (this.compiled.length === 0 || term.rows === 0) return;
    const buf = term.buffer.active;
    const fullscreen = buf.type === 'alternate';
    const top = buf.viewportY;
    const bottom = Math.min(top + term.rows, buf.length);

    // The entries still alive, by the absolute row their first marker is on.
    const byRow = new Map<number, [IMarker, Entry & { version: number }]>();
    for (const [marker, e] of this.entries) {
      if (marker.isDisposed || marker.line < 0) {
        this.drop(marker, e);
        continue;
      }
      byRow.set(marker.line, [marker, e]);
    }

    const timings: number[] = [];
    let y = top;
    while (y > 0 && buf.getLine(y)?.isWrapped) y--;
    const cursorAbs = buf.baseY + buf.cursorY;
    const cell = buf.getNullCell();
    while (y < bottom) {
      // One logical line: this row and the rows wrapped onto it. Its plain text says whether
      // it changed; the cells are read only when it did.
      const raw: string[] = [];
      let end = y;
      do {
        const line = buf.getLine(end);
        if (!line) break;
        raw.push(line.translateToString(false));
        end++;
      } while (end < buf.length && buf.getLine(end)?.isWrapped);
      const key = raw.join('\n');
      const known = byRow.get(y);
      if (!known || known[1].key !== key || known[1].version !== this.version) {
        if (known) this.drop(known[0], known[1]);
        if (key.trim()) {
          const rows: Cell[][] = [];
          for (let r = y; r < end; r++) {
            const line = buf.getLine(r)!;
            const cells: Cell[] = [];
            for (let x = 0; x < term.cols; x++) {
              const c = line.getCell(x, cell);
              cells.push(c ? { chars: c.getChars(), width: c.getWidth() } : { chars: '', width: 1 });
            }
            rows.push(cells);
          }
          this.draw(y, key, rows.length, joinRows(rows), fullscreen, cursorAbs, timings);
        }
      }
      y = end;
    }

    // The time budget.
    timings.forEach((ms, i) => {
      if (ms > SLOW_MS && !this.off.has(i)) {
        this.off.add(i);
        this.onSlow(this.compiled[i].rule.name);
      }
    });
    if (this.off.size > 0) {
      const slow = new Set([...this.off].map((i) => this.compiled[i]));
      this.compiled = this.compiled.filter((c) => !slow.has(c));
      this.off.clear();
      this.version++;
    }
    this.trim();
  }

  private draw(y: number, key: string, rowCount: number, logical: ReturnType<typeof joinRows>, fullscreen: boolean, cursorAbs: number, timings: number[]) {
    const term = this.term;
    const spans = matchLine(logical.text, this.compiled, fullscreen, timings);
    // A line with no match keeps one marker, so it is not matched again until it changes.
    const markers: IMarker[] = [];
    for (let r = 0; r < (spans.length ? rowCount : 1); r++) {
      const m = term.registerMarker(y + r - cursorAbs);
      if (!m) {
        markers.forEach((x) => x.dispose());
        return;
      }
      markers.push(m);
    }
    const decorations: IDecoration[] = [];
    const theme = term.options.theme ?? {};
    const themeFg = hex6(theme.foreground) ?? '#d8dce4';
    const themeBg = hex6(theme.background) ?? '#14161a';
    for (const span of spans) {
      const style = this.compiled[span.rule].rule.style ?? {};
      let fg = resolveColour(style.fg, theme as Record<string, unknown>);
      if (style.dim) fg = mix(fg ?? themeFg, themeBg, 0.45);
      const bg = resolveColour(style.bg, theme as Record<string, unknown>);
      for (const seg of segments(span, logical, rowCount, term.cols)) {
        const at = { marker: markers[seg.row], x: seg.x, width: seg.width };
        if (fg || bg) {
          const d = term.registerDecoration({ ...at, foregroundColor: fg, backgroundColor: bg, layer: 'bottom' });
          if (d) decorations.push(d);
        }
        if (style.underline) {
          // Its own decoration, above the text and without colours, so it never covers a glyph.
          const colour = fg ?? themeFg;
          const d = term.registerDecoration({ ...at, layer: 'top' });
          if (d) {
            d.onRender((el) => {
              el.style.pointerEvents = 'none';
              el.style.boxSizing = 'border-box';
              el.style.borderBottom = `1px solid ${colour}`;
            });
            decorations.push(d);
          }
        }
      }
    }
    this.entries.set(markers[0], { key, markers, decorations, version: this.version });
  }

  private drop(marker: IMarker, e: Entry) {
    e.decorations.forEach((d) => d.dispose());
    e.markers.forEach((m) => m.dispose());
    marker.dispose();
    this.entries.delete(marker);
  }

  /** Keeps the remembered lines bounded: the ones furthest above the view go first. */
  private trim() {
    if (this.entries.size <= MAX_LINES) return;
    const sorted = [...this.entries].sort((a, b) => a[0].line - b[0].line);
    for (const [m, e] of sorted.slice(0, this.entries.size - MAX_LINES)) this.drop(m, e);
  }
}
