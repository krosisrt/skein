//! Log retention (DESIGN §10): files are removed after `max_age`, or oldest first while the
//! folder is over `max_total` bytes, whichever comes first. Files of a session still open are
//! never removed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub struct Retention {
    pub max_age: Duration,
    pub max_total: u64,
}

impl Default for Retention {
    /// 90 days, 5 GB.
    fn default() -> Self {
        Self { max_age: Duration::from_secs(90 * 86_400), max_total: 5 * 1024 * 1024 * 1024 }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct PruneReport {
    pub removed: usize,
    pub freed: u64,
    pub kept_bytes: u64,
}

struct LogFile {
    path: PathBuf,
    modified: SystemTime,
    len: u64,
}

/// Removes old `.log` and `.cast` files under `root`, then empty host folders. `open` lists the
/// files of sessions still running; `now` is passed in so tests need not change file times.
pub fn prune(root: &Path, policy: &Retention, open: &HashSet<PathBuf>, now: SystemTime) -> std::io::Result<PruneReport> {
    let mut files = Vec::new();
    collect(root, &mut files, 0)?;
    files.sort_by_key(|f| f.modified); // oldest first
    let mut total: u64 = files.iter().map(|f| f.len).sum();
    let mut report = PruneReport::default();
    for f in &files {
        if open.contains(&f.path) {
            continue;
        }
        let age = now.duration_since(f.modified).unwrap_or_default();
        if (age > policy.max_age || total > policy.max_total) && std::fs::remove_file(&f.path).is_ok() {
            total -= f.len;
            report.removed += 1;
            report.freed += f.len;
        }
    }
    report.kept_bytes = total;
    remove_empty_dirs(root)?;
    Ok(report)
}

fn collect(dir: &Path, out: &mut Vec<LogFile>, depth: u8) -> std::io::Result<()> {
    if depth > 2 {
        return Ok(()); // root/{host}/file: nothing deeper is ours
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        if ft.is_dir() {
            collect(&path, out, depth + 1)?;
        } else if ft.is_file() && path.extension().is_some_and(|x| x == "log" || x == "cast") {
            if let Ok(md) = entry.metadata() {
                out.push(LogFile { path, modified: md.modified().unwrap_or(SystemTime::UNIX_EPOCH), len: md.len() });
            }
        }
    }
    Ok(())
}

fn remove_empty_dirs(root: &Path) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(root) else { return Ok(()) };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false) {
            let _ = std::fs::remove_dir(&p);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(root: &Path, host: &str, name: &str, len: usize) -> PathBuf {
        let d = root.join(host);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, vec![b'x'; len]).unwrap();
        p
    }

    #[test]
    fn removes_files_past_max_age_except_open_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let a = file(tmp.path(), "h1", "a.log", 10);
        let b = file(tmp.path(), "h1", "a.cast", 10);
        let other = file(tmp.path(), "h1", "notes.txt", 10);
        let open: HashSet<PathBuf> = [b.clone()].into();
        let later = SystemTime::now() + Duration::from_secs(100 * 86_400);
        let r = prune(tmp.path(), &Retention::default(), &open, later).unwrap();
        assert_eq!(r.removed, 1);
        assert!(!a.exists());
        assert!(b.exists(), "an open session's file is kept");
        assert!(other.exists(), "only .log and .cast are touched");
    }

    #[test]
    fn removes_oldest_first_over_max_total() {
        let tmp = tempfile::tempdir().unwrap();
        let old = file(tmp.path(), "h1", "old.log", 600);
        std::thread::sleep(Duration::from_millis(20));
        let new = file(tmp.path(), "h2", "new.log", 600);
        let policy = Retention { max_age: Duration::from_secs(86_400), max_total: 1000 };
        let r = prune(tmp.path(), &policy, &HashSet::new(), SystemTime::now()).unwrap();
        assert_eq!(r, PruneReport { removed: 1, freed: 600, kept_bytes: 600 });
        assert!(!old.exists() && new.exists());
        assert!(!tmp.path().join("h1").exists(), "the emptied host folder is removed");
    }

    #[test]
    fn missing_root_is_fine() {
        let tmp = tempfile::tempdir().unwrap();
        let r = prune(&tmp.path().join("nope"), &Retention::default(), &HashSet::new(), SystemTime::now()).unwrap();
        assert_eq!(r, PruneReport::default());
    }
}
