//! The log browser (DESIGN §10, SKEIN-53): a host folder's files gathered into sessions, with
//! when each started and ended, its size and whether it is still being written; a session's
//! recordings for replay; deleting one.
//!
//! A session's files share a stem, `YYYY-MM-DD_HHMMSS_<tab>` ([`super::SessionLog::create`]):
//! `<stem>.log` and `<stem>.cast`, the parts after a size limit `<stem>_pN.log` / `.cast`, and a
//! debug connection's `<stem>.ssh-debug.log`. Other files (a host's `transfers.log`) are not
//! sessions.

use super::debug;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A host's folder in the logs folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostLogs {
    /// The folder's name: the host alias as the files were named (`local` for local shells).
    pub host: String,
    pub sessions: usize,
    pub bytes: u64,
    /// The newest write, ms since the epoch.
    pub latest: i64,
}

/// One session's files.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogSession {
    pub host: String,
    /// `YYYY-MM-DD_HHMMSS_<tab>`: the session within its host's folder.
    pub stem: String,
    /// The tab's label as the files were named.
    pub tab: String,
    /// When it started, ms since the epoch: the text log's header, else the file name.
    pub started: i64,
    /// When it ended, from the text log's last line; None while open, or when it stopped
    /// without writing one (the app was killed).
    pub ended: Option<i64>,
    /// How it ended: `exit 0`, `signal TERM`, `app quit`.
    pub how: Option<String>,
    /// The newest write, ms since the epoch.
    pub last_write: i64,
    /// `user@host` from the header (`ssh -G`), when known.
    pub user_host: Option<String>,
    pub bytes: u64,
    /// Text parts (1 unless it reached the size limit).
    pub parts: u32,
    pub has_text: bool,
    pub has_cast: bool,
    pub has_debug: bool,
    /// One of its files is still being written: the session is open.
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Cast,
    Debug,
}

#[derive(Default)]
struct Files {
    text: Vec<(u32, PathBuf)>,
    cast: Vec<(u32, PathBuf)>,
    debug: Option<PathBuf>,
    bytes: u64,
    latest: Option<SystemTime>,
}

impl Files {
    fn all(&self) -> impl Iterator<Item = &PathBuf> {
        self.text.iter().map(|(_, p)| p).chain(self.cast.iter().map(|(_, p)| p)).chain(self.debug.iter())
    }
}

/// A file name as (stem, part, kind), or None when it is not a session's file.
fn parse_name(name: &str) -> Option<(&str, u32, Kind)> {
    let (s, kind) = if let Some(s) = name.strip_suffix(debug::SUFFIX) {
        (s, Kind::Debug)
    } else if let Some(s) = name.strip_suffix(".log") {
        (s, Kind::Text)
    } else {
        (name.strip_suffix(".cast")?, Kind::Cast)
    };
    let (stem, part) = match s.rsplit_once("_p") {
        Some((b, n)) if kind != Kind::Debug && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => (b, n.parse().ok()?),
        _ => (s, 1),
    };
    started_from_name(stem)?;
    Some((stem, part, kind))
}

/// The start a stem names, in local time (to the second).
fn started_from_name(stem: &str) -> Option<DateTime<Utc>> {
    let head = stem.get(..17)?;
    if stem.as_bytes().get(17) != Some(&b'_') || stem.len() < 19 {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(head, "%Y-%m-%d_%H%M%S").ok()?;
    Local.from_local_datetime(&naive).earliest().map(|t| t.with_timezone(&Utc))
}

/// A host folder's session files, by stem.
fn scan(dir: &Path) -> io::Result<BTreeMap<String, Files>> {
    let mut out: BTreeMap<String, Files> = BTreeMap::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let Ok(name) = e.file_name().into_string() else { continue };
        let Some((stem, part, kind)) = parse_name(&name) else { continue };
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let f = out.entry(stem.to_string()).or_default();
        f.bytes += meta.len();
        if let Ok(m) = meta.modified() {
            f.latest = Some(f.latest.map_or(m, |l| l.max(m)));
        }
        match kind {
            Kind::Text => f.text.push((part, e.path())),
            Kind::Cast => f.cast.push((part, e.path())),
            Kind::Debug => f.debug = Some(e.path()),
        }
    }
    for f in out.values_mut() {
        f.text.sort();
        f.cast.sort();
    }
    Ok(out)
}

/// A folder or stem name as the listing gave it: no separators, not hidden, not `..`.
pub fn plain_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', '\0'])
}

fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The hosts that have sessions, the most recently written first.
pub fn hosts(root: &Path) -> io::Result<Vec<HostLogs>> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for e in entries {
        let e = e?;
        let Ok(name) = e.file_name().into_string() else { continue };
        if !plain_name(&name) || !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = scan(&e.path()) else { continue };
        if files.is_empty() {
            continue;
        }
        out.push(HostLogs {
            host: name,
            sessions: files.len(),
            bytes: files.values().map(|f| f.bytes).sum(),
            latest: files.values().filter_map(|f| f.latest).max().map(ms).unwrap_or(0),
        });
    }
    out.sort_by(|a, b| b.latest.cmp(&a.latest).then_with(|| a.host.cmp(&b.host)));
    Ok(out)
}

/// A host's sessions, the newest first. `open`: the files of sessions still open.
pub fn sessions(root: &Path, host: &str, open: &HashSet<PathBuf>) -> io::Result<Vec<LogSession>> {
    if !plain_name(host) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a host folder"));
    }
    let dir = root.join(host);
    let files = match scan(&dir) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out: Vec<LogSession> = files.iter().map(|(stem, f)| session(host, stem, f, open)).collect();
    out.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.stem.cmp(&a.stem)));
    Ok(out)
}

fn session(host: &str, stem: &str, f: &Files, open: &HashSet<PathBuf>) -> LogSession {
    let (started, user_host) = f.text.first().and_then(|(_, p)| read_head(p)).map(|h| parse_header(&h)).unwrap_or((None, None));
    let end = f.text.last().and_then(|(_, p)| read_tail(p, 4096)).and_then(|t| parse_end(&t));
    let started = started.or_else(|| started_from_name(stem)).map(|t| t.timestamp_millis()).unwrap_or(0);
    LogSession {
        host: host.to_string(),
        stem: stem.to_string(),
        tab: stem.get(18..).unwrap_or(stem).to_string(),
        started,
        ended: end.as_ref().map(|(_, at)| at.timestamp_millis()),
        how: end.map(|(how, _)| how),
        last_write: f.latest.map(ms).unwrap_or(started),
        user_host,
        bytes: f.bytes,
        parts: f.text.len().max(f.cast.len()) as u32,
        has_text: !f.text.is_empty(),
        has_cast: !f.cast.is_empty(),
        has_debug: f.debug.is_some(),
        open: f.all().any(|p| open.contains(p)),
    }
}

fn read_head(p: &Path) -> Option<String> {
    let mut buf = vec![0; 1024];
    let n = File::open(p).ok()?.read(&mut buf).ok()?;
    String::from_utf8_lossy(&buf[..n]).lines().next().map(str::to_string)
}

fn read_tail(p: &Path, max: u64) -> Option<String> {
    let mut f = File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The text log's first line ([`super::header_line`]): when it started, and `user@host`.
pub fn parse_header(line: &str) -> (Option<DateTime<Utc>>, Option<String>) {
    if !line.starts_with("# skein ") {
        return (None, None);
    }
    let fields = || line.split(" · ");
    let started = fields()
        .find_map(|p| p.strip_prefix("started "))
        .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|t| t.with_timezone(&Utc));
    let user_host = fields()
        .find_map(|p| p.strip_prefix("host "))
        .and_then(|h| h.split_once(" ("))
        .and_then(|(_, r)| r.strip_suffix(')'))
        .map(str::to_string);
    (started, user_host)
}

/// The closing line ([`super::SessionLog::finish`]) in the end of a text log: how and when.
pub fn parse_end(tail: &str) -> Option<(String, DateTime<Utc>)> {
    let line = tail.lines().rev().find(|l| l.starts_with("# skein: session ended ("))?;
    let (how, at) = line.strip_prefix("# skein: session ended (")?.rsplit_once(") at ")?;
    let at = DateTime::parse_from_rfc3339(at.trim()).ok()?.with_timezone(&Utc);
    Some((how.to_string(), at))
}

fn session_files(root: &Path, host: &str, stem: &str) -> io::Result<Files> {
    if !plain_name(host) || !plain_name(stem) || started_from_name(stem).is_none() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a session of the logs folder"));
    }
    scan(&root.join(host))?
        .remove(stem)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "this session has no files any more"))
}

/// A session's recordings, in part order.
pub fn recordings(root: &Path, host: &str, stem: &str) -> io::Result<Vec<PathBuf>> {
    Ok(session_files(root, host, stem)?.cast.into_iter().map(|(_, p)| p).collect())
}

/// A session's text logs, in part order, then its debug file: what a reader opens.
pub fn texts(root: &Path, host: &str, stem: &str) -> io::Result<Vec<PathBuf>> {
    let f = session_files(root, host, stem)?;
    Ok(f.text.into_iter().map(|(_, p)| p).chain(f.debug).collect())
}

/// Any one file of the session (to show it in the file manager): its first text log if any.
pub fn first_file(root: &Path, host: &str, stem: &str) -> io::Result<PathBuf> {
    let f = session_files(root, host, stem)?;
    let first = f.all().next().cloned();
    first.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no files"))
}

/// Deletes every file of a session, never one still open. Returns how many were removed.
pub fn delete(root: &Path, host: &str, stem: &str, open: &HashSet<PathBuf>) -> io::Result<usize> {
    let f = session_files(root, host, stem)?;
    if f.all().any(|p| open.contains(p)) {
        return Err(io::Error::other("the session is still open: close its tab first"));
    }
    let files: Vec<&PathBuf> = f.all().collect();
    for p in &files {
        std::fs::remove_file(p)?;
    }
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HEAD: &str = "# skein 0.4.8 · host web1 (root@192.0.2.10) · started 2026-12-17T18:10:34.354Z · 142x28";

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn names() {
        assert_eq!(parse_name("2026-12-17_221034_web1.log"), Some(("2026-12-17_221034_web1", 1, Kind::Text)));
        assert_eq!(parse_name("2026-12-17_221034_web1_p3.cast"), Some(("2026-12-17_221034_web1", 3, Kind::Cast)));
        assert_eq!(parse_name("2026-12-17_221034_web1.ssh-debug.log"), Some(("2026-12-17_221034_web1", 1, Kind::Debug)));
        assert_eq!(parse_name("2026-12-13_195314_proxmox-2.log"), Some(("2026-12-13_195314_proxmox-2", 1, Kind::Text)));
        assert_eq!(parse_name("transfers.log"), None, "a host's transfers are not a session");
        assert_eq!(parse_name("2026-12-17_221034_.log"), None, "no tab");
        assert_eq!(parse_name("2026-12-17_221034_web1.txt"), None);
        assert!(plain_name("web1") && !plain_name("..") && !plain_name("a/b") && !plain_name(".hidden") && !plain_name(""));
    }

    #[test]
    fn header_and_end() {
        let (started, uh) = parse_header(HEAD);
        assert_eq!(started.unwrap().timestamp_millis(), 1797531034354);
        assert_eq!(uh.as_deref(), Some("root@192.0.2.10"));
        assert_eq!(parse_header("# skein 0.4.8 · host local · started 2026-12-17T18:10:34.354Z · 80x24").1, None);
        assert_eq!(parse_header("hello"), (None, None));
        let tail = "2026-12-17T18:20:00.000Z $ exit\n# skein: session ended (exit 0) at 2026-12-17T18:20:01.500Z\n";
        let (how, at) = parse_end(tail).unwrap();
        assert_eq!((how.as_str(), at.timestamp_millis()), ("exit 0", 1797531601500));
        assert_eq!(parse_end("2026-12-17T18:20:00.000Z $ ls\n"), None, "still open");
    }

    #[test]
    fn sessions_hosts_and_delete() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("web1");
        fs::create_dir(&dir).unwrap();
        // An ended session in two parts, with a debug file.
        write(&dir, "2026-12-17_221034_web1.log", &format!("{HEAD}\nline\n# skein: continued in part 2\n"));
        write(&dir, "2026-12-17_221034_web1.cast", "{\"version\":2}\n");
        write(&dir, "2026-12-17_221034_web1_p2.log", "# skein 0.4.8 · host web1 · part 2\nmore\n# skein: session ended (exit 0) at 2026-12-17T18:20:01.500Z\n");
        write(&dir, "2026-12-17_221034_web1_p2.cast", "{\"version\":2}\n");
        write(&dir, "2026-12-17_221034_web1.ssh-debug.log", "debug1: x\n");
        // An open session, newer.
        let open_log = write(&dir, "2026-12-17_231000_web1-2.log", "# skein 0.4.8 · host web1 · started 2026-12-17T19:10:00.000Z · 80x24\n");
        let open_cast = write(&dir, "2026-12-17_231000_web1-2.cast", "{\"version\":2}\n");
        write(&dir, "transfers.log", "2026-12-17T18:00:00Z\tup\t/x\t1\tok\n");
        fs::create_dir(root.path().join("empty")).unwrap();

        let open: HashSet<PathBuf> = [open_log, open_cast].into_iter().collect();
        let list = sessions(root.path(), "web1", &open).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].stem, "2026-12-17_231000_web1-2", "newest first");
        assert!(list[0].open && list[0].ended.is_none());
        let s = &list[1];
        assert_eq!((s.tab.as_str(), s.parts, s.has_text, s.has_cast, s.has_debug, s.open), ("web1", 2, true, true, true, false));
        assert_eq!(s.started, 1797531034354);
        assert_eq!((s.how.as_deref(), s.ended), (Some("exit 0"), Some(1797531601500)));
        assert_eq!(s.user_host.as_deref(), Some("root@192.0.2.10"));

        let hs = hosts(root.path()).unwrap();
        assert_eq!(hs.len(), 1, "a folder with no sessions is not listed");
        assert_eq!((hs[0].host.as_str(), hs[0].sessions), ("web1", 2));

        let casts = recordings(root.path(), "web1", &s.stem).unwrap();
        assert_eq!(casts.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["2026-12-17_221034_web1.cast", "2026-12-17_221034_web1_p2.cast"]);
        assert_eq!(texts(root.path(), "web1", &s.stem).unwrap().len(), 3, "both parts and the debug file");
        assert!(recordings(root.path(), "../web1", &s.stem).is_err());
        assert!(recordings(root.path(), "web1", "../../etc").is_err());

        assert!(delete(root.path(), "web1", "2026-12-17_231000_web1-2", &open).is_err(), "never an open session");
        assert_eq!(delete(root.path(), "web1", &s.stem, &open).unwrap(), 5);
        assert!(dir.join("transfers.log").exists());
        assert_eq!(sessions(root.path(), "web1", &open).unwrap().len(), 1);
        assert!(sessions(root.path(), "nowhere", &open).unwrap().is_empty());
    }
}
