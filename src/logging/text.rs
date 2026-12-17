//! The text log's screen model (DESIGN §10): terminal output in, plain lines out.
//!
//! A small terminal screen is kept (cursor, wrapping, scroll region, erase, insert/delete), and
//! a line goes to the log when it **leaves the screen**: it scrolls off the top, the screen is
//! cleared, or the session ends. So a line is written as it was last shown: a progress bar
//! (even one redrawn with cursor-up) once, at its final state, and a command line as the shell
//! left it, not as it was mid-edit.
//!
//! **When output goes quiet** ([`TextCleaner::settle`], 2026-12-13), the rows above the line
//! being edited are written too and stay on screen marked as written, so a reader following the
//! file (Kairo) sees everything up to the prompt. The cursor has left those rows downward, so
//! they are final; a row redrawn later (a multi-line progress display that stalled) is written
//! again when it leaves.
//!
//! **Shell suggestions are never logged.** Tools like zsh-autosuggestions draw a suggestion
//! (often an old command from history) to the right of the cursor and erase it when you type
//! or press Enter. When the screen is cleared or the session ends, the row being edited is cut
//! at the edit cursor, along with the rows it wraps onto, so a suggestion still shown then is
//! dropped. Rows the cursor has left downward are final.
//!
//! Full-screen apps (the alternate screen: `vim`, `less`, `htop`) are not written; one marker
//! line says the app ran, and the `.cast` recording keeps the exact output. Colours are dropped.
//! Lines carry the time they were last written to (a command line: about when Enter was pressed).

use chrono::{DateTime, Utc};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

/// A logical line longer than this is written in pieces, so memory stays bounded.
const MAX_LINE_CHARS: usize = 64 * 1024;
/// The second cell of a double-width character.
const SPACER: char = '\0';

/// Marker written when a full-screen app takes the screen.
pub const FULLSCREEN_MARK: &str = "[skein: full-screen app; its output is in the .cast recording]";

/// A finished line and when it was last written to on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub shown: Option<DateTime<Utc>>,
}

/// Turns terminal output into finished lines.
pub struct TextCleaner {
    parser: Parser,
    screen: Screen,
}

impl TextCleaner {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self { parser: Parser::new(), screen: Screen::new(cols.max(1) as usize, rows.max(1) as usize) }
    }

    /// Feeds output shown at `now`; returns the lines that left the screen, in order.
    pub fn feed(&mut self, bytes: &[u8], now: DateTime<Utc>) -> Vec<TextLine> {
        self.screen.now = now;
        self.parser.advance(&mut self.screen, bytes);
        std::mem::take(&mut self.screen.out)
    }

    /// The terminal was resized.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.screen.resize(cols.max(1) as usize, rows.max(1) as usize);
    }

    /// The session ended: the lines still on the screen (the row being edited cut at the cursor).
    pub fn finish(&mut self) -> Vec<TextLine> {
        if !self.screen.alt {
            self.screen.flush_screen();
        }
        self.screen.flush_pending();
        std::mem::take(&mut self.screen.out)
    }

    /// Output went quiet: the rows above the line being edited, not written yet. They stay on
    /// screen, marked as written. Nothing while a full-screen app holds the screen.
    pub fn settle(&mut self) -> Vec<TextLine> {
        if !self.screen.alt {
            self.screen.settle();
        }
        std::mem::take(&mut self.screen.out)
    }

    /// Whether a full-screen app holds the screen now.
    pub fn in_fullscreen(&self) -> bool {
        self.screen.alt
    }
}

#[derive(Clone, Default)]
struct Row {
    cells: Vec<char>,
    /// Zero-width characters (combining marks, ZWJ, variation selectors) after a cell.
    extras: Vec<(usize, char)>,
    /// The row continues on the next one (soft wrap).
    wrapped: bool,
    /// Already in the log (rows above a full-screen app, or settled while output was quiet): not
    /// written again unless something is drawn on it.
    logged: bool,
    shown: Option<DateTime<Utc>>,
}

impl Row {
    fn is_blank(&self) -> bool {
        self.cells.iter().all(|c| *c == ' ' || *c == SPACER)
    }

    fn text(&self, upto: Option<usize>) -> String {
        let end = upto.unwrap_or(self.cells.len()).min(self.cells.len());
        let mut s = String::with_capacity(end);
        for (i, c) in self.cells[..end].iter().enumerate() {
            if *c != SPACER {
                s.push(*c);
            }
            for (_, x) in self.extras.iter().filter(|(col, _)| *col == i) {
                s.push(*x);
            }
        }
        s.truncate(s.trim_end().len());
        s
    }

    fn set(&mut self, x: usize, c: char, now: DateTime<Utc>) {
        if self.cells.len() <= x {
            self.cells.resize(x + 1, ' ');
        }
        // The time the row was last written: a command line carries the time of its last
        // keystroke's echo (about when Enter was pressed), not of its first letter.
        if c != ' ' && c != SPACER {
            self.shown = Some(now);
        }
        self.cells[x] = c;
        self.extras.retain(|(col, _)| *col != x);
    }

    fn erase(&mut self, from: usize, to: usize) {
        let to = to.min(self.cells.len());
        if from >= to {
            return;
        }
        if to == self.cells.len() {
            self.cells.truncate(from);
        } else {
            self.cells[from..to].iter_mut().for_each(|c| *c = ' ');
        }
        self.extras.retain(|(col, _)| *col < from || *col >= to);
        if self.is_blank() {
            self.shown = None;
        }
    }
}

struct Screen {
    cols: usize,
    rows: usize,
    grid: VecDeque<Row>,
    x: usize,
    y: usize,
    /// The next print wraps first (the cursor sits in the last column).
    wrap_next: bool,
    top: usize,
    bottom: usize,
    autowrap: bool,
    insert: bool,
    saved: (usize, usize),
    alt: bool,
    alt_saved: (usize, usize),
    /// Where the cursor was after the last print or move along a row: the end of what the shell
    /// has drawn. A shell suggestion sits to its right. Absolute jumps (CUP) don't change it.
    edit: Option<(usize, usize)>,
    /// The start of a soft-wrapped line whose rows already left the screen.
    pending: Option<TextLine>,
    out: Vec<TextLine>,
    now: DateTime<Utc>,
}

impl Screen {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            grid: (0..rows).map(|_| Row::default()).collect(),
            x: 0,
            y: 0,
            wrap_next: false,
            top: 0,
            bottom: rows - 1,
            autowrap: true,
            insert: false,
            saved: (0, 0),
            alt: false,
            alt_saved: (0, 0),
            edit: None,
            pending: None,
            out: Vec::new(),
            now: DateTime::<Utc>::UNIX_EPOCH,
        }
    }

    fn mark_edit(&mut self) {
        self.edit = Some((self.y, self.x));
    }

    /// After a move down: a row the cursor has left downward is final, not being edited.
    fn moved_down(&mut self) {
        if self.edit.is_some_and(|(ey, _)| self.y > ey) {
            self.edit = None;
        }
    }

    // ----- writing lines -----

    /// A row leaves the screen: write it (joined with its soft-wrapped start, if any).
    fn commit(&mut self, row: Row, upto: Option<usize>) {
        if row.logged {
            self.flush_pending();
            return;
        }
        let text = row.text(upto);
        let line = match self.pending.take() {
            Some(mut p) => {
                p.text.push_str(&text);
                if p.shown.is_none() {
                    p.shown = row.shown;
                }
                p
            }
            None => TextLine { text, shown: row.shown },
        };
        if row.wrapped && upto.is_none() && line.text.len() < MAX_LINE_CHARS {
            self.pending = Some(line);
        } else {
            self.out.push(line);
        }
    }

    fn flush_pending(&mut self) {
        if let Some(p) = self.pending.take() {
            self.out.push(p);
        }
    }

    /// Writes what is on the screen, as the screen is about to be cleared (or the session
    /// ended). The row being edited is cut at the edit cursor, and the rows it wraps onto are
    /// dropped: a shell suggestion may be showing there.
    fn flush_screen(&mut self) {
        let last = (0..self.rows).rev().find(|&r| !self.grid[r].is_blank() && !self.grid[r].logged);
        let Some(last) = last else {
            self.flush_pending();
            return;
        };
        let (ey, ex) = self.edit.unwrap_or((usize::MAX, 0));
        let mut r = 0;
        while r <= last {
            let mut row = std::mem::take(&mut self.grid[r]);
            if r == ey {
                // The rows this one wraps onto hold only what follows the cursor: skip them.
                let mut wraps = row.wrapped;
                while wraps && r < last {
                    r += 1;
                    wraps = self.grid[r].wrapped;
                }
                row.wrapped = false;
                self.commit(row, Some(ex));
            } else {
                self.commit(row, None);
            }
            r += 1;
        }
        self.flush_pending();
        for row in self.grid.iter_mut() {
            *row = Row::default();
        }
        self.edit = None;
    }

    /// Writes the rows above the line being edited (the cursor's, or the edit row if the cursor
    /// went up to redraw), keeping them on screen marked as written. A long line wrapping onto
    /// the edited row is part of it and waits.
    fn settle(&mut self) {
        let mut top = self.edit.map_or(self.y, |(ey, _)| ey.min(self.y)).min(self.rows - 1);
        while top > 0 && self.grid[top - 1].wrapped {
            top -= 1;
        }
        for r in 0..top {
            if !self.grid[r].logged {
                let row = self.grid[r].clone();
                self.commit(row, None);
                self.grid[r].logged = true;
            }
        }
        self.flush_pending();
    }

    // ----- movement -----

    fn linefeed(&mut self) {
        self.wrap_next = false;
        if self.y == self.bottom {
            self.scroll_up(1);
            // The edited row moved up with the scroll; the cursor is below it now.
            if self.edit.is_some_and(|(ey, _)| ey < self.y) {
                self.edit = None;
            }
        } else if self.y < self.rows - 1 {
            self.y += 1;
            self.moved_down();
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let row = self.grid.remove(self.top).unwrap_or_default();
            if self.top == 0 && !self.alt {
                self.commit(row, None);
            }
            self.grid.insert(self.bottom, Row::default());
            self.edit = self.edit.and_then(|(ey, ex)| ey.checked_sub(1).map(|y| (y, ex)));
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            self.grid.remove(self.bottom);
            self.grid.insert(self.top, Row::default());
        }
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        // Fewer rows: the top rows go (as a terminal pushes them to its scrollback), keeping
        // the cursor's row on screen.
        while self.grid.len() > rows {
            if self.y > 0 {
                let row = self.grid.pop_front().unwrap_or_default();
                if !self.alt {
                    self.commit(row, None);
                }
                self.y -= 1;
                self.edit = self.edit.and_then(|(ey, ex)| ey.checked_sub(1).map(|y| (y, ex)));
            } else {
                self.grid.pop_back();
            }
        }
        while self.grid.len() < rows {
            self.grid.push_back(Row::default());
        }
        // Columns: rows keep their text (a narrower window must not lose what was shown).
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bottom = rows - 1;
        self.x = self.x.min(cols - 1);
        self.y = self.y.min(rows - 1);
        self.wrap_next = false;
    }

    fn print_char(&mut self, c: char) {
        let width = c.width().unwrap_or(0);
        if width == 0 {
            // Combining mark: belongs to the cell before the cursor.
            let col = if self.wrap_next { self.x } else { self.x.saturating_sub(1) };
            let now = self.now;
            let row = &mut self.grid[self.y];
            if row.cells.len() > col {
                row.extras.push((col, c));
                row.shown.get_or_insert(now);
            }
            return;
        }
        if self.wrap_next || (width == 2 && self.x + 1 >= self.cols && self.autowrap) {
            if self.autowrap {
                self.grid[self.y].wrapped = true;
                self.x = 0;
                self.linefeed();
            }
            self.wrap_next = false;
        }
        let now = self.now;
        let x = self.x;
        let row = &mut self.grid[self.y];
        if self.insert && x < row.cells.len() {
            for _ in 0..width {
                row.cells.insert(x, ' ');
            }
            row.extras.iter_mut().filter(|(col, _)| *col >= x).for_each(|(col, _)| *col += width);
        }
        row.logged = false;
        row.set(x, c, now);
        if width == 2 {
            row.set(x + 1, SPACER, now);
        }
        self.x += width;
        if self.x >= self.cols {
            self.x = self.cols - 1;
            self.wrap_next = self.autowrap;
        }
        self.mark_edit();
        if self.grid[self.y].cells.len() >= MAX_LINE_CHARS {
            // Output with no line breaks at all: write it in pieces.
            let row = std::mem::take(&mut self.grid[self.y]);
            self.commit(row, None);
            self.x = 0;
        }
    }

    fn set_alt(&mut self, on: bool, save_cursor: bool) {
        if on == self.alt {
            return;
        }
        if on {
            // The rows before the app (usually its command line) are written now, so the
            // marker follows them; they stay on screen for when the app exits.
            let (ey, ex) = self.edit.unwrap_or((self.y, self.x));
            let ey = ey.min(self.rows - 1);
            let mut r = 0;
            while r <= ey {
                if !self.grid[r].logged {
                    let mut row = self.grid[r].clone();
                    let upto = (r == ey).then_some(ex);
                    if upto.is_some() {
                        row.wrapped = false;
                    }
                    if !row.text(upto).is_empty() {
                        self.commit(row, upto);
                    }
                    self.grid[r].logged = true;
                }
                r += 1;
            }
            self.flush_pending();
            self.out.push(TextLine { text: FULLSCREEN_MARK.to_string(), shown: Some(self.now) });
            if save_cursor {
                self.alt_saved = (self.x, self.y);
            }
            self.alt = true;
        } else {
            self.alt = false;
            if save_cursor {
                (self.x, self.y) = self.alt_saved;
            }
            self.edit = None;
            self.wrap_next = false;
        }
    }
}

fn param(params: &Params, i: usize, default: usize) -> usize {
    match params.iter().nth(i).and_then(|p| p.first()) {
        Some(&0) | None => default,
        Some(&n) => n as usize,
    }
}

impl Perform for Screen {
    fn print(&mut self, c: char) {
        if !self.alt {
            self.print_char(c);
        }
    }

    fn execute(&mut self, byte: u8) {
        if self.alt {
            return;
        }
        match byte {
            b'\n' | 0x0b | 0x0c => self.linefeed(),
            // A carriage return alone does not move the edit point: lines end with CR LF, and
            // a shell redrawing its line prints it again after the CR anyway.
            b'\r' => {
                self.x = 0;
                self.wrap_next = false;
            }
            0x08 => {
                self.x = self.x.saturating_sub(1);
                self.wrap_next = false;
                self.mark_edit();
            }
            b'\t' => {
                self.x = ((self.x / 8 + 1) * 8).min(self.cols - 1);
                self.mark_edit();
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if self.alt || !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => self.saved = (self.x, self.y),
            b'8' => (self.x, self.y) = (self.saved.0.min(self.cols - 1), self.saved.1.min(self.rows - 1)),
            b'D' => self.linefeed(),
            b'E' => {
                self.x = 0;
                self.linefeed();
            }
            b'M' => {
                if self.y == self.top {
                    self.scroll_down(1);
                } else {
                    self.y = self.y.saturating_sub(1);
                }
            }
            b'c' => {
                self.flush_screen();
                let (c, r) = (self.cols, self.rows);
                *self = Screen { out: std::mem::take(&mut self.out), now: self.now, ..Screen::new(c, r) };
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        if intermediates == b"?" {
            if matches!(action, 'h' | 'l') {
                let on = action == 'h';
                for p in params.iter() {
                    match p.first() {
                        Some(1049) => self.set_alt(on, true),
                        Some(1047 | 47) => self.set_alt(on, false),
                        Some(7) if !self.alt => self.autowrap = on,
                        _ => {}
                    }
                }
            }
            return;
        }
        if self.alt || !intermediates.is_empty() {
            return;
        }
        let n = param(params, 0, 1);
        match action {
            'A' => {
                let min = if self.y >= self.top { self.top } else { 0 };
                self.y = self.y.saturating_sub(n).max(min);
                self.wrap_next = false;
            }
            'B' | 'e' => {
                let max = if self.y <= self.bottom { self.bottom } else { self.rows - 1 };
                self.y = (self.y + n).min(max);
                self.wrap_next = false;
                self.moved_down();
            }
            'C' | 'a' => {
                self.x = (self.x + n).min(self.cols - 1);
                self.wrap_next = false;
                self.mark_edit();
            }
            'D' => {
                self.x = self.x.saturating_sub(n);
                self.wrap_next = false;
                self.mark_edit();
            }
            'E' => {
                self.y = (self.y + n).min(self.bottom.max(self.y));
                self.x = 0;
                self.wrap_next = false;
                self.moved_down();
            }
            'F' => {
                self.y = self.y.saturating_sub(n).max(if self.y >= self.top { self.top } else { 0 });
                self.x = 0;
                self.wrap_next = false;
            }
            'G' | '`' => {
                self.x = (n - 1).min(self.cols - 1);
                self.wrap_next = false;
                self.mark_edit();
            }
            'd' => {
                self.y = (n - 1).min(self.rows - 1);
                self.wrap_next = false;
                self.moved_down();
            }
            'H' | 'f' => {
                self.y = (param(params, 0, 1) - 1).min(self.rows - 1);
                self.x = (param(params, 1, 1) - 1).min(self.cols - 1);
                self.wrap_next = false;
                self.moved_down();
            }
            'J' => match param(params, 0, 0) {
                // Erase below; from the home position it clears the screen (`clear`).
                0 if self.x == 0 && self.y == 0 => self.flush_screen(),
                0 => {
                    let x = self.x;
                    self.grid[self.y].erase(x, usize::MAX);
                    self.grid[self.y].wrapped = false;
                    self.grid.iter_mut().skip(self.y + 1).for_each(|r| *r = Row::default());
                }
                1 => {
                    let y = self.y;
                    self.grid.iter_mut().take(y).for_each(|r| *r = Row::default());
                    let x = self.x;
                    self.grid[self.y].erase(0, x + 1);
                }
                2 => self.flush_screen(),
                _ => {} // 3: the terminal's own scrollback
            },
            'K' => {
                let x = self.x;
                let row = &mut self.grid[self.y];
                match param(params, 0, 0) {
                    0 => {
                        row.erase(x, usize::MAX);
                        row.wrapped = false;
                    }
                    1 => row.erase(0, x + 1),
                    _ => {
                        row.erase(0, usize::MAX);
                        row.wrapped = false;
                    }
                }
            }
            'X' => {
                let x = self.x;
                self.grid[self.y].erase(x, x + n);
            }
            'P' => {
                let x = self.x;
                let row = &mut self.grid[self.y];
                if x < row.cells.len() {
                    let end = (x + n).min(row.cells.len());
                    row.cells.drain(x..end);
                    let k = end - x;
                    row.extras.retain(|(c, _)| *c < x || *c >= end);
                    row.extras.iter_mut().filter(|(c, _)| *c >= end).for_each(|(c, _)| *c -= k);
                }
            }
            '@' => {
                let x = self.x;
                let row = &mut self.grid[self.y];
                if x < row.cells.len() {
                    for _ in 0..n {
                        row.cells.insert(x, ' ');
                    }
                    row.extras.iter_mut().filter(|(c, _)| *c >= x).for_each(|(c, _)| *c += n);
                }
            }
            'L' if (self.top..=self.bottom).contains(&self.y) => {
                for _ in 0..n.min(self.bottom - self.y + 1) {
                    self.grid.remove(self.bottom);
                    self.grid.insert(self.y, Row::default());
                }
            }
            'M' if (self.top..=self.bottom).contains(&self.y) => {
                for _ in 0..n.min(self.bottom - self.y + 1) {
                    self.grid.remove(self.y);
                    self.grid.insert(self.bottom, Row::default());
                }
            }
            'S' => self.scroll_up(n),
            'T' => self.scroll_down(n),
            'r' => {
                let top = param(params, 0, 1) - 1;
                let bottom = param(params, 1, self.rows).min(self.rows) - 1;
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    (self.x, self.y) = (0, 0);
                }
            }
            's' => self.saved = (self.x, self.y),
            'u' => (self.x, self.y) = (self.saved.0.min(self.cols - 1), self.saved.1.min(self.rows - 1)),
            'h' | 'l' if param(params, 0, 0) == 4 => self.insert = action == 'h',
            _ => {} // SGR (colours) and the rest: no text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean_sized(cols: u16, rows: u16, chunks: &[&[u8]]) -> Vec<String> {
        let mut c = TextCleaner::new(cols, rows);
        let now = Utc::now();
        let mut out: Vec<String> = chunks.iter().flat_map(|b| c.feed(b, now)).map(|l| l.text).collect();
        out.extend(c.finish().into_iter().map(|l| l.text));
        out
    }

    fn clean(chunks: &[&[u8]]) -> Vec<String> {
        clean_sized(80, 24, chunks)
    }

    #[test]
    fn plain_lines_with_crlf() {
        assert_eq!(clean(&[b"one\r\ntwo\r\n"]), ["one", "two"]);
    }

    #[test]
    fn colours_are_removed() {
        assert_eq!(clean(&[b"\x1b[1;31merror\x1b[0m: bad\r\n"]), ["error: bad"]);
    }

    #[test]
    fn progress_bar_is_written_once_as_last_shown() {
        assert_eq!(clean(&[b"  0%\r 50%\r100% done\r\n"]), ["100% done"]);
    }

    #[test]
    fn redraw_with_erase_line() {
        assert_eq!(clean(&[b"downloading big.iso\r\x1b[Kdone\r\n"]), ["done"]);
        assert_eq!(clean(&[b"abcdef\rxy\r\n"]), ["xycdef"]);
    }

    #[test]
    fn multi_line_progress_redrawn_with_cursor_up() {
        // docker pull style: two bars, redrawn in place.
        let out = clean(&[b"a: 10%\r\nb: 10%\r\n", b"\x1b[2Aa: 100%\r\nb: 100%\r\n", b"$ "]);
        assert_eq!(out, ["a: 100%", "b: 100%", "$"]);
    }

    #[test]
    fn backspace_and_tab() {
        assert_eq!(clean(&[b"abc\x08\x08XY\r\n"]), ["aXY"]);
        assert_eq!(clean(&[b"a\tb\r\n"]), ["a       b"]);
    }

    #[test]
    fn utf8_split_across_chunks() {
        let s = "héllo → ✓\r\n".as_bytes();
        let (a, b) = s.split_at(2);
        assert_eq!(clean(&[a, b]), ["héllo → ✓"]);
    }

    #[test]
    fn wide_and_combining_characters() {
        assert_eq!(clean(&["日本語 ok\r\ne\u{301}\r\n".as_bytes()]), ["日本語 ok", "e\u{301}"]);
    }

    #[test]
    fn fullscreen_app_leaves_one_marker() {
        let out = clean(&[
            b"$ vim notes\r\n",
            b"\x1b[?1049h\x1b[2J\x1b[Hhello in vim\r\n~\r\n~\r\n",
            b"\x1b[?1049l$ echo back\r\nback\r\n",
        ]);
        assert_eq!(out, ["$ vim notes", FULLSCREEN_MARK, "$ echo back", "back"]);
    }

    #[test]
    fn unfinished_line_is_kept_at_the_end() {
        assert_eq!(clean(&[b"line\r\nprompt$ "]), ["line", "prompt$"]);
    }

    #[test]
    fn soft_wrapped_line_is_one_line() {
        let long = "x".repeat(25);
        assert_eq!(clean_sized(10, 5, &[long.as_bytes(), b"\r\n"]), [long]);
    }

    #[test]
    fn lines_scroll_off_in_order() {
        let out = clean_sized(20, 3, &[b"1\r\n2\r\n3\r\n4\r\n5\r\n"]);
        assert_eq!(out, ["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn very_long_lines_are_split() {
        let long = vec![b'x'; MAX_LINE_CHARS + 10];
        let out = clean_sized(80, 24, &[&long, b"\r\n"]);
        assert_eq!(out.iter().map(|l| l.len()).sum::<usize>(), MAX_LINE_CHARS + 10);
        assert!(out.iter().all(|l| l.len() <= MAX_LINE_CHARS + 80));
    }

    /// Found on the Mac (d8d4b1a): after Enter, zsh moves down with CUD (ESC[1B) and CR, no LF.
    /// The command line must stay, and the output go on the next line.
    #[test]
    fn zsh_cursor_down_after_enter() {
        let out = clean(&[
            "~ ❯ clear; stty size".as_bytes(),
            b"\x1b[?1l\x1b>\x1b[?2004l\x1b[1B\r",
            b"52 188\r\n",
            "~ ❯ ".as_bytes(),
        ]);
        assert_eq!(out, ["~ ❯ clear; stty size", "52 188", "~ ❯"]);
    }

    /// Found on the Mac (d8d4b1a), privacy: zsh-autosuggestions draws an old command in grey
    /// after the cursor; it must never reach the log.
    #[test]
    fn shell_suggestions_are_not_logged() {
        // 27 characters of suggestion, then the cursor goes back over them.
        let ghost = b"\x1b[90ms -la /home/me/secret-token\x1b[39m\x1b[27D";
        // Typed "l", suggestion shown, typed "s": zsh redraws "s" and the rest of the ghost,
        // then on Enter erases it (EL) and moves down.
        let accepted: Vec<&[u8]> = vec![b"$ l", ghost, b"s\x1b[90m -la /home/me/secret-token\x1b[39m\x1b[26D", b"\x1b[K", b"\x1b[1B\r", b"file\r\n"];
        assert_eq!(clean(&accepted), ["$ ls", "file"]);

        // The tab is closed while a suggestion shows.
        assert_eq!(clean(&[b"out\r\n$ l", ghost]), ["out", "$ l"]);

        // Ctrl+L (zsh clear-screen) while a suggestion shows: CUP home, then ED 2.
        assert_eq!(clean(&[b"out\r\n$ l", ghost, b"\x1b[H\x1b[2J$ "]), ["out", "$ l", "$"]);

        // A suggestion long enough to wrap onto the next row, then the session ends.
        let mut wrap = b"$ g".to_vec();
        wrap.extend_from_slice(b"\x1b[90m");
        wrap.extend_from_slice("it push --force origin main && echo ".repeat(4).as_bytes());
        wrap.extend_from_slice(b"\x1b[39m\x1b[3A\x1b[120D\x1b[3C");
        assert_eq!(clean_sized(40, 10, &[b"before\r\n", &wrap]), ["before", "$ g"]);
    }

    #[test]
    fn clear_keeps_what_was_shown() {
        let out = clean(&[b"a\r\nb\r\n$ clear\r\n", b"\x1b[H\x1b[2J", b"$ "]);
        assert_eq!(out, ["a", "b", "$ clear", "$"]);
        let out = clean(&[b"a\r\n$ clear\r\n", b"\x1b[H\x1b[J", b"$ "]);
        assert_eq!(out, ["a", "$ clear", "$"]);
    }

    #[test]
    fn a_narrower_window_keeps_the_text() {
        let mut c = TextCleaner::new(40, 5);
        let now = Utc::now();
        let mut out = c.feed(b"a fairly long line of text here\r\n", now);
        c.resize(10, 5);
        out.extend(c.feed(b"next\r\n", now));
        out.extend(c.finish());
        let text: Vec<String> = out.into_iter().map(|l| l.text).collect();
        assert_eq!(text, ["a fairly long line of text here", "next"]);
    }

    /// Found on the Mac (c21c582): a command typed slowly was stamped with its first letter's time.
    #[test]
    fn a_line_carries_the_time_it_was_last_written() {
        let mut c = TextCleaner::new(20, 3);
        let t1 = DateTime::<Utc>::from_timestamp(1_000, 0).unwrap();
        let t2 = DateTime::<Utc>::from_timestamp(1_060, 0).unwrap();
        let mut out = c.feed(b"$ l", t1);
        out.extend(c.feed(b"s\r\n", t2));
        out.extend(c.finish());
        assert_eq!(out[0], TextLine { text: "$ ls".into(), shown: Some(t2) });
    }

    fn texts(lines: Vec<TextLine>) -> Vec<String> {
        lines.into_iter().map(|l| l.text).collect()
    }

    /// Found on the Mac (2026-12-13): Kairo following the log showed nothing of the last screen
    /// (`date`, `pwd` at the prompt) until it scrolled off. Quiet output writes the rows above
    /// the prompt, once.
    #[test]
    fn quiet_output_writes_the_rows_above_the_prompt_once() {
        let mut c = TextCleaner::new(40, 5);
        let now = Utc::now();
        assert!(c.feed(b"$ date\r\nSun Dec 13\r\n$ ", now).is_empty());
        assert_eq!(texts(c.settle()), ["$ date", "Sun Dec 13"]);
        assert!(c.settle().is_empty(), "settled rows are not written twice");
        // They scroll off later and the session ends: no second copy.
        let mut rest = c.feed(b"pwd\r\n/tmp\r\n$ \r\n\r\n\r\n$ ", now);
        rest.extend(c.finish());
        assert_eq!(texts(rest), ["$ pwd", "/tmp", "$", "", "", "$"]);
    }

    /// A settled row drawn on again is written again, as last shown, when it leaves.
    #[test]
    fn a_settled_row_redrawn_is_written_again() {
        let mut c = TextCleaner::new(40, 5);
        let now = Utc::now();
        c.feed(b"a  0%\r\nb  0%\r\n", now);
        assert_eq!(texts(c.settle()), ["a  0%", "b  0%"]);
        let mut rest = c.feed(b"\x1b[2Aa 100%\r\nb 100%\r\n", now);
        rest.extend(c.finish());
        assert_eq!(texts(rest), ["a 100%", "b 100%"]);
    }

    /// Settling never writes the line being typed, its suggestion, a command line wrapping onto
    /// the cursor's row, or a full-screen app.
    #[test]
    fn settle_leaves_the_line_being_edited() {
        let now = Utc::now();
        let ghost = b"\x1b[90ms -la /home/me/secret-token\x1b[39m\x1b[27D";
        let mut c = TextCleaner::new(80, 6);
        c.feed(b"out\r\n$ l", now);
        c.feed(ghost, now);
        assert_eq!(texts(c.settle()), ["out"]);
        assert_eq!(texts(c.finish()), ["$ l"]);

        let mut c = TextCleaner::new(10, 6);
        c.feed(b"out\r\n$ echo 12345678", now);
        assert_eq!(texts(c.settle()), ["out"]);
        assert_eq!(texts(c.finish()), ["$ echo 12345678"]);

        let mut c = TextCleaner::new(80, 6);
        let before = texts(c.feed(b"$ top\r\n\x1b[?1049h", now));
        assert_eq!(before, ["$ top", FULLSCREEN_MARK]);
        c.feed(b"load 1.0\r\nproc\r\n", now);
        assert!(c.settle().is_empty());
    }

    #[test]
    fn lines_carry_the_time_they_were_shown() {
        let mut c = TextCleaner::new(20, 3);
        let t1 = DateTime::<Utc>::from_timestamp(1_000, 0).unwrap();
        let t2 = DateTime::<Utc>::from_timestamp(2_000, 0).unwrap();
        let mut out = c.feed(b"first\r\n", t1);
        out.extend(c.feed(b"second\r\n", t2));
        out.extend(c.finish());
        assert_eq!(out[0], TextLine { text: "first".into(), shown: Some(t1) });
        assert_eq!(out[1].shown, Some(t2));
    }
}
