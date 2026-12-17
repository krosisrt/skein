//! Watching the ssh config files (DESIGN §4): the host list refreshes when any file read
//! changes, including included ones. Folders are watched (editors replace files by rename),
//! and only events for the files of interest count.

use notify_debouncer_mini::notify::RecursiveMode;
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

/// Keeps the watch alive; dropping it stops watching.
pub struct ConfigWatch {
    _debouncer: Debouncer<notify_debouncer_mini::notify::RecommendedWatcher>,
}

/// Calls `on_change` (from a background thread) when one of `files` is written, created,
/// removed or replaced. `dirs` are also watched for new files (an `Include` glob's folder).
pub fn watch<F>(files: &[PathBuf], dirs: &[PathBuf], on_change: F) -> Result<ConfigWatch, String>
where
    F: Fn() + Send + 'static,
{
    let wanted: HashSet<PathBuf> = files.iter().cloned().collect();
    let watched_dirs: HashSet<PathBuf> = dirs.iter().cloned().collect();
    let mut debouncer = new_debouncer(Duration::from_millis(300), move |res: DebounceEventResult| {
        if let Ok(events) = res {
            let relevant = events.iter().any(|e| {
                wanted.contains(&e.path) || e.path.parent().is_some_and(|p| watched_dirs.contains(p))
            });
            if relevant {
                on_change();
            }
        }
    })
    .map_err(|e| e.to_string())?;

    let mut folders: HashSet<PathBuf> = files.iter().filter_map(|f| f.parent().map(PathBuf::from)).collect();
    folders.extend(dirs.iter().cloned());
    for dir in folders.into_iter().filter(|d| d.is_dir()) {
        debouncer.watcher().watch(&dir, RecursiveMode::NonRecursive).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(ConfigWatch { _debouncer: debouncer })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_change_to_a_watched_file_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config");
        std::fs::write(&cfg, "Host a\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _w = watch(std::slice::from_ref(&cfg), &[], move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(&cfg, "Host a\nHost b\n").unwrap();
        rx.recv_timeout(Duration::from_secs(5)).expect("no change reported");
    }

    #[test]
    fn other_files_in_the_folder_are_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config");
        std::fs::write(&cfg, "Host a\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _w = watch(&[cfg], &[], move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(tmp.path().join("known_hosts"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
    }
}
