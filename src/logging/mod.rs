//! Session logs (DESIGN §10): output only, never keystrokes (D7). Each session writes two files
//! as the output arrives, independently of the window:
//! - `.log`: plain text, colour and cursor codes removed, an optional UTC stamp per line; a line
//!   is written when it leaves the screen, or once output has been quiet for a moment;
//! - `.cast`: asciicast v2, the exact output with timing.
//!
//! Files are 600 and folders 700. A new pair (`_p2`, `_p3`…) starts at the size limit.
//! [`retention`] removes old files.

pub mod browse;
pub mod cast;
pub mod debug;
pub mod retention;
pub mod text;

use cast::{CastEnv, CastHeader, CastWriter};
use chrono::{DateTime, Local, Utc};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use text::{TextCleaner, TextLine};

/// Where and how sessions are logged.
#[derive(Clone, Debug)]
pub struct LogConfig {
    /// The logs folder, `<data dir>/skein/logs` by default.
    pub root: PathBuf,
    /// A UTC stamp at the start of each text line.
    pub timestamps: bool,
    /// A new pair of files starts when either file reaches this size.
    pub size_limit: u64,
}

impl LogConfig {
    /// `<data dir>/skein/logs`: `~/Library/Application Support` on macOS, `~/.local/share` on Linux.
    pub fn default_root() -> Option<PathBuf> {
        dirs::data_dir().map(|d| d.join("skein").join("logs"))
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root, timestamps: true, size_limit: 50 * 1024 * 1024 }
    }
}

/// What the files are named after and what the header says. No secrets, no environment.
#[derive(Clone, Debug)]
pub struct LogMeta {
    /// The host alias, or "local" for a local shell.
    pub host: String,
    /// The tab's label.
    pub tab: String,
    /// `user@hostname` from `ssh -G`, when known.
    pub user_host: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

/// One session's log: the text file and the recording.
pub struct SessionLog {
    cfg: LogConfig,
    meta: LogMeta,
    /// Path without the extension; parts after the first add `_pN`.
    base: PathBuf,
    part: u32,
    text: BufWriter<File>,
    cast: CastWriter<BufWriter<File>>,
    cast_bytes: u64,
    text_bytes: u64,
    cleaner: TextCleaner,
    part_start: Instant,
    text_path: PathBuf,
    cast_path: PathBuf,
    /// The footer is written: later output (a session still draining) is not.
    finished: bool,
}

impl SessionLog {
    /// Creates the files under `cfg.root/{host}/{yyyy}-{mm}-{dd}_{HHMMSS}_{tab}`.
    pub fn create(cfg: LogConfig, meta: LogMeta) -> io::Result<Self> {
        let now = Local::now();
        let dir = cfg.root.join(safe_name(&meta.host));
        create_private_dir(&dir)?;
        let stem = format!("{}_{}", now.format("%Y-%m-%d_%H%M%S"), safe_name(&meta.tab));
        let base = unique_base(&dir, &stem);
        let (text, cast, text_path, cast_path) = open_part(&base, 1, &meta, now.with_timezone(&Utc))?;
        let cleaner = TextCleaner::new(meta.cols, meta.rows);
        let mut log = Self {
            cfg,
            meta,
            base,
            part: 1,
            text,
            cast,
            cast_bytes: 0,
            text_bytes: 0,
            cleaner,
            part_start: Instant::now(),
            text_path,
            cast_path,
            finished: false,
        };
        log.text.flush()?;
        Ok(log)
    }

    /// The files being written now.
    pub fn paths(&self) -> (&Path, &Path) {
        (&self.text_path, &self.cast_path)
    }

    /// Appends output. Both files are flushed, so a crash loses at most the line in progress.
    /// Returns the new text file's path when this output started a new part.
    pub fn output(&mut self, bytes: &[u8]) -> io::Result<Option<PathBuf>> {
        if self.finished {
            return Ok(None);
        }
        let t = self.part_start.elapsed().as_secs_f64();
        self.cast.output(t, bytes)?;
        self.cast_bytes += bytes.len() as u64 + 16;
        let lines = self.cleaner.feed(bytes, Utc::now());
        self.write_lines(&lines)?;
        self.text.flush()?;
        self.cast.flush()?;
        if self.cast_bytes.max(self.text_bytes) >= self.cfg.size_limit {
            self.rotate()?;
            return Ok(Some(self.text_path.clone()));
        }
        Ok(None)
    }

    /// Output went quiet: writes the text lines above the line being edited (see
    /// [`TextCleaner::settle`]), so the file holds everything up to the prompt.
    pub fn settle(&mut self) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        let lines = self.cleaner.settle();
        if lines.is_empty() {
            return Ok(());
        }
        self.write_lines(&lines)?;
        self.text.flush()
    }

    /// Records a terminal resize in the recording.
    pub fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.meta.cols = cols;
        self.meta.rows = rows;
        self.cleaner.resize(cols, rows);
        let t = self.part_start.elapsed().as_secs_f64();
        self.cast.resize(t, cols, rows)?;
        self.cast.flush()
    }

    /// Writes what is still on the screen and a closing line, then flushes. Only the first
    /// call writes (the app's exit and the session's own end may both call it).
    pub fn finish(&mut self, how: &str) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let lines = self.cleaner.finish();
        self.write_lines(&lines)?;
        writeln!(self.text, "# skein: session ended ({how}) at {}", stamp(Utc::now()))?;
        self.text.flush()?;
        self.cast.flush()
    }

    /// Writes finished lines, each stamped with when it was first shown (or now, for a blank
    /// line).
    fn write_lines(&mut self, lines: &[TextLine]) -> io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let now = Utc::now();
        for l in lines {
            if self.cfg.timestamps {
                let ts = stamp(l.shown.unwrap_or(now));
                writeln!(self.text, "{ts} {}", l.text)?;
                self.text_bytes += ts.len() as u64 + 1;
            } else {
                writeln!(self.text, "{}", l.text)?;
            }
            self.text_bytes += l.text.len() as u64 + 1;
        }
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.part += 1;
        writeln!(self.text, "# skein: continued in part {}", self.part)?;
        self.text.flush()?;
        let (text, cast, tp, cp) = open_part(&self.base, self.part, &self.meta, Utc::now())?;
        self.text = text;
        self.cast = cast;
        self.text_path = tp;
        self.cast_path = cp;
        self.cast_bytes = 0;
        self.text_bytes = 0;
        self.part_start = Instant::now();
        Ok(())
    }
}

type Part = (BufWriter<File>, CastWriter<BufWriter<File>>, PathBuf, PathBuf);

fn open_part(base: &Path, part: u32, meta: &LogMeta, start: DateTime<Utc>) -> io::Result<Part> {
    let name = base.file_name().and_then(|n| n.to_str()).unwrap_or("session");
    let name = if part == 1 { name.to_string() } else { format!("{name}_p{part}") };
    let text_path = base.with_file_name(format!("{name}.log"));
    let cast_path = base.with_file_name(format!("{name}.cast"));

    let mut text = BufWriter::new(create_private_file(&text_path)?);
    writeln!(text, "{}", header_line(meta, start, part))?;

    let header = CastHeader {
        version: 2,
        width: meta.cols,
        height: meta.rows,
        timestamp: start.timestamp(),
        title: &meta.tab,
        env: CastEnv { term: "xterm-256color" },
    };
    let cast = CastWriter::new(BufWriter::new(create_private_file(&cast_path)?), &header)?;
    Ok((text, cast, text_path, cast_path))
}

/// The text file's first line: version, host, user and host, start, size (DESIGN §10).
pub fn header_line(meta: &LogMeta, start: DateTime<Utc>, part: u32) -> String {
    let mut h = format!("# skein {} · host {}", crate::VERSION, meta.host);
    if let Some(uh) = &meta.user_host {
        h.push_str(&format!(" ({uh})"));
    }
    h.push_str(&format!(" · started {} · {}x{}", stamp(start), meta.cols, meta.rows));
    if part > 1 {
        h.push_str(&format!(" · part {part}"));
    }
    h
}

fn stamp(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// One line of a host's transfers log (SKEIN-41, owner 2026-12-15: a Files tab has no terminal
/// output to log, so each transfer is recorded): when (UTC), which way, what (remote paths, never
/// contents), its bytes and how it ended, tab-separated.
pub fn transfer_line(at: DateTime<Utc>, up: bool, remote: &str, bytes: u64, result: &str) -> String {
    let clean = |s: &str| s.replace(['\n', '\r', '\t'], " ");
    format!("{}\t{}\t{}\t{}\t{}\n", stamp(at), if up { "up" } else { "down" }, clean(remote), bytes, clean(result))
}

/// Adds a line to `<root>/<host>/transfers.log` (beside the host's session logs), the file only
/// the user can read, as the session logs.
pub fn append_transfer(root: &Path, host: &str, line: &str) -> io::Result<()> {
    let dir = root.join(safe_name(host));
    std::fs::create_dir_all(&dir)?;
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(dir.join("transfers.log"))?.write_all(line.as_bytes())
}

/// A transfer's line, stamped now, added to the host's transfers log.
pub fn log_transfer(root: &Path, host: &str, up: bool, remote: &str, bytes: u64, result: &str) -> io::Result<()> {
    append_transfer(root, host, &transfer_line(Utc::now(), up, remote, bytes, result))
}

/// A file or folder name from a host alias or tab label: no separators, no leading dots,
/// nothing but letters, digits and `._-@`.
pub fn safe_name(s: &str) -> String {
    // A repeated tab's "(2)" becomes "-2" (it was `host__3_`).
    let numbered;
    let s = match s.strip_suffix(')').and_then(|r| r.rsplit_once(" (")) {
        Some((base, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
            numbered = format!("{base}-{n}");
            numbered.as_str()
        }
        _ => s,
    };
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@') { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_start_matches('.');
    let cleaned: String = cleaned.chars().take(80).collect();
    if cleaned.is_empty() {
        "session".into()
    } else {
        cleaned
    }
}

/// `dir/stem`, or `dir/stem-2`… when a session started in the same second had that name.
fn unique_base(dir: &Path, stem: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 { stem.to_string() } else { format!("{stem}-{n}") };
        let base = dir.join(&name);
        if !base.with_file_name(format!("{name}.log")).exists()
            && !base.with_file_name(format!("{name}.cast")).exists()
        {
            return base;
        }
        n += 1;
    }
}

/// A session's text files, from the path of any of its text logs (SKEIN-8, "Open Logs in
/// Kairo"): the first `.log`, its size-limit parts (`_p2`, `_p3`… in order) and, for a debug
/// connection, its `.ssh-debug.log`. Never the `.cast` recordings. Only files that exist.
pub fn session_files(text_log: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (text_log.parent(), text_log.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let stem = name.strip_suffix(debug::SUFFIX).or_else(|| name.strip_suffix(".log")).unwrap_or(name);
    // `<base>_pN`: the base is the first part's name.
    let base = match stem.rsplit_once("_p") {
        Some((b, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => b,
        _ => stem,
    };
    let mut parts: Vec<(u32, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let Some(n) = e.file_name().to_str().map(str::to_string) else { continue };
            let Some(rest) = n.strip_prefix(base) else { continue };
            let part = if rest == ".log" {
                Some(1)
            } else if rest == debug::SUFFIX {
                Some(u32::MAX)
            } else {
                rest.strip_prefix("_p").and_then(|r| r.strip_suffix(".log")).and_then(|d| d.parse::<u32>().ok()).filter(|n| *n >= 2)
            };
            if let Some(p) = part.filter(|_| e.file_type().is_ok_and(|t| t.is_file())) {
                parts.push((p, e.path()));
            }
        }
    }
    parts.sort();
    parts.into_iter().map(|(_, p)| p).collect()
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

fn create_private_file(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_is_one_line_with_no_contents() {
        let at = DateTime::parse_from_rfc3339("2026-12-15T21:30:00Z").unwrap().with_timezone(&Utc);
        assert_eq!(
            transfer_line(at, false, "/var/log/syslog", 1024, "done"),
            "2026-12-15T21:30:00.000Z\tdown\t/var/log/syslog\t1024\tdone\n"
        );
        // A name with a tab or a newline cannot break the line.
        assert_eq!(transfer_line(at, true, "/srv/a\tb\nc", 0, "failed: no\nspace").lines().count(), 1);
        let tmp = tempfile::tempdir().unwrap();
        append_transfer(tmp.path(), "nas ftp", "one\n").unwrap();
        append_transfer(tmp.path(), "nas ftp", "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(tmp.path().join("nas_ftp").join("transfers.log")).unwrap(), "one\ntwo\n");
    }

    fn meta() -> LogMeta {
        LogMeta { host: "prod-db-1".into(), tab: "prod-db-1 (2)".into(), user_host: Some("pg@db1.example".into()), cols: 120, rows: 40 }
    }

    #[test]
    fn a_sessions_text_files_in_order_never_the_recordings() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        for f in [
            "2026-12-13_150324_prod.log",
            "2026-12-13_150324_prod.cast",
            "2026-12-13_150324_prod_p2.log",
            "2026-12-13_150324_prod_p2.cast",
            "2026-12-13_150324_prod_p10.log",
            "2026-12-13_150324_prod.ssh-debug.log",
            "2026-12-13_150324_prod-2.log",
            "2026-12-13_150324_prod_px.log",
        ] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let names = |from: &str| -> Vec<String> {
            session_files(&d.join(from)).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        let want = ["2026-12-13_150324_prod.log", "2026-12-13_150324_prod_p2.log", "2026-12-13_150324_prod_p10.log", "2026-12-13_150324_prod.ssh-debug.log"];
        assert_eq!(names("2026-12-13_150324_prod_p10.log"), want);
        assert_eq!(names("2026-12-13_150324_prod.log"), want);
        assert_eq!(names("2026-12-13_150324_prod.ssh-debug.log"), want);
        assert!(session_files(&d.join("nope").join("x.log")).is_empty());
    }

    #[test]
    fn writes_both_files_with_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.timestamps = false;
        let mut log = SessionLog::create(cfg, meta()).unwrap();
        log.output(b"\x1b[32mok\x1b[0m\r\n").unwrap();
        log.resize(100, 30).unwrap();
        log.output(b"prompt$ ").unwrap();
        log.finish("exit 0").unwrap();
        let (tp, cp) = log.paths();
        assert!(tp.starts_with(tmp.path().join("prod-db-1")));
        assert!(tp.file_name().unwrap().to_str().unwrap().ends_with("_prod-db-1-2.log"), "{}", tp.display());

        let text = std::fs::read_to_string(tp).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("# skein ") && lines[0].contains("host prod-db-1 (pg@db1.example)"));
        assert!(lines[0].ends_with("120x40"));
        assert_eq!(lines[1], "ok");
        assert_eq!(lines[2], "prompt$");
        assert!(lines[3].starts_with("# skein: session ended (exit 0)"));

        let cast = std::fs::read_to_string(cp).unwrap();
        let ev: Vec<serde_json::Value> = cast.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(ev[0]["width"], 120);
        assert_eq!(ev[1][1], "o");
        assert_eq!(ev[1][2], "\x1b[32mok\x1b[0m\r\n");
        assert_eq!(ev[2][1], "r");
        assert_eq!(ev[2][2], "100x30");
    }

    #[cfg(unix)]
    #[test]
    fn files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let log = SessionLog::create(LogConfig::with_root(tmp.path().to_path_buf()), meta()).unwrap();
        let (tp, cp) = log.paths();
        for p in [tp, cp] {
            assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let dir = tp.parent().unwrap();
        assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn timestamps_prefix_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = SessionLog::create(LogConfig::with_root(tmp.path().to_path_buf()), meta()).unwrap();
        log.output(b"hello\r\n").unwrap();
        log.finish("exit 0").unwrap(); // lines reach the file as they leave the screen
        let text = std::fs::read_to_string(log.paths().0).unwrap();
        let line = text.lines().nth(1).unwrap();
        // 2026-11-20T09:31:02.123Z hello
        assert_eq!(line.len(), 24 + 1 + 5, "{line}");
        assert!(line.ends_with("Z hello"));
    }

    #[test]
    fn rotates_at_the_size_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.size_limit = 1000;
        cfg.timestamps = false;
        let mut log = SessionLog::create(cfg, meta()).unwrap();
        let first = log.paths().0.to_path_buf();
        for i in 0..40 {
            log.output(format!("line {i:03} padding padding\r\n").as_bytes()).unwrap();
        }
        log.finish("exit 0").unwrap();
        let last = log.paths().0.to_path_buf();
        assert_ne!(first, last);
        assert!(last.to_str().unwrap().contains("_p"));
        // Every line is in exactly one part.
        let mut all = Vec::new();
        for e in std::fs::read_dir(first.parent().unwrap()).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "log") {
                let t = std::fs::read_to_string(&p).unwrap();
                all.extend(t.lines().filter(|l| l.starts_with("line ")).map(String::from));
            }
        }
        all.sort();
        assert_eq!(all.len(), 40);
    }

    /// The text file can outgrow the recording (per-line stamps on short lines): it rotates on
    /// its own size too (found on the Mac: 80 MB text parts beside 55 MB recordings).
    #[test]
    fn text_file_respects_the_size_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.size_limit = 4000;
        let mut log = SessionLog::create(cfg, meta()).unwrap();
        let mut rotated = Vec::new();
        for i in 0..400 {
            if let Some(p) = log.output(format!("{i}\r\n").as_bytes()).unwrap() {
                rotated.push(p);
            }
        }
        log.finish("exit 0").unwrap();
        assert!(!rotated.is_empty());
        assert_eq!(rotated.last().unwrap(), log.paths().0, "output() reports the file now written");
        let dir = log.paths().0.parent().unwrap().to_path_buf();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let len = std::fs::metadata(&p).unwrap().len();
            // The last part also takes the screen's remaining rows when the session ends.
            assert!(len < 4000 + 1000, "{} is {len} bytes", p.display());
        }
    }

    #[test]
    fn same_second_sessions_do_not_collide() {
        let tmp = tempfile::tempdir().unwrap();
        let a = SessionLog::create(LogConfig::with_root(tmp.path().to_path_buf()), meta()).unwrap();
        let b = SessionLog::create(LogConfig::with_root(tmp.path().to_path_buf()), meta()).unwrap();
        assert_ne!(a.paths().0, b.paths().0);
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_name("..hidden"), "hidden");
        assert_eq!(safe_name("user@host:22"), "user@host_22");
        assert_eq!(safe_name("buildbox (3)"), "buildbox-3");
        assert_eq!(safe_name("notes (draft)"), "notes__draft_");
        assert_eq!(safe_name(""), "session");
    }
}
