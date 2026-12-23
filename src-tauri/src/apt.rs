//! Updates on Linux (SKEIN-64): Skein's own updater is macOS's; here the system installs a new version, from
//! an apt repository, while Skein is closed. This asks apt what it already knows (`apt-cache policy`: no
//! network, no rights needed) so that the page can say a version is waiting: the same event and chip
//! as macOS's updates (updates.rs), with `waits` set.
//!
//! Quiet where that is not so: Skein run from an AppImage or a build folder, or installed from a file
//! with no repository behind it.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use tauri::{AppHandle, Emitter};

use crate::updates::UpdateInfo;

const PACKAGE: &str = "skein";
const BINARY: &str = "/usr/bin/skein";

/// What `apt-cache policy <package>` says, as far as it matters here.
#[derive(Debug, PartialEq)]
struct Policy {
    candidate: Option<String>,
    /// A repository offers the package, not only the installed copy's record.
    repository: bool,
}

fn parse(text: &str) -> Policy {
    let candidate = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Candidate:"))
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "(none)")
        .map(str::to_string);
    let repository = text
        .lines()
        .any(|l| l.split_whitespace().nth(1).is_some_and(|w| w.starts_with("http://") || w.starts_with("https://")));
    Policy { candidate, repository }
}

/// `1.10.2` as numbers. None for anything else: a test version is never offered.
fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|p| p.parse().ok()).collect()
}

fn newer(candidate: &str, running: &str) -> bool {
    matches!((numbers(candidate), numbers(running)), (Some(c), Some(r)) if c > r)
}

/// The system looks after this copy's updates, and the version waiting, if there is one.
#[derive(serde::Serialize, Clone, Debug, Default, PartialEq)]
pub struct SystemUpdates {
    pub managed: bool,
    pub update: Option<UpdateInfo>,
}

fn read(policy: &Policy, running: &str) -> SystemUpdates {
    let update = policy.candidate.as_deref().filter(|c| policy.repository && newer(c, running)).map(|c| UpdateInfo {
        version: c.to_string(),
        current: running.to_string(),
        notes: String::new(),
        date: None,
        waits: true,
    });
    SystemUpdates { managed: policy.repository, update }
}

/// This process is the packaged program, also when its file has just been replaced under it.
fn packaged() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        let exe = exe.to_string_lossy();
        Path::new(exe.trim_end_matches(" (deleted)")) == Path::new(BINARY)
    })
}

pub fn look(app: &AppHandle) -> SystemUpdates {
    if !cfg!(target_os = "linux") || !packaged() {
        return SystemUpdates::default();
    }
    // LC_ALL=C: apt translates these words.
    match Command::new("apt-cache").args(["policy", PACKAGE]).env("LC_ALL", "C").output() {
        Ok(o) if o.status.success() => {
            read(&parse(&String::from_utf8_lossy(&o.stdout)), &app.package_info().version.to_string())
        }
        _ => SystemUpdates::default(), // no apt here
    }
}

/// For a window that opens, and Settings › General › Updates.
#[tauri::command]
pub async fn update_system(app: AppHandle) -> SystemUpdates {
    look(&app)
}

/// Every ten minutes, tell every window what waits (`update-available`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn start_background_checks(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(600));
        if let Some(info) = look(&app).update {
            let _ = app.emit("update-available", info);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAITING: &str = "skein:\n  Installed: 1.0.0\n  Candidate: 1.0.1\n  Version table:\n     1.0.1 500\n         -1 https://gitea.home.example/api/packages/x/debian stable/main amd64 Packages\n *** 1.0.0 100\n        100 /var/lib/dpkg/status\n";
    const FROM_A_FILE: &str = "skein:\n  Installed: 1.0.0\n  Candidate: 1.0.0\n  Version table:\n *** 1.0.0 100\n        100 /var/lib/dpkg/status\n";

    #[test]
    fn a_newer_version_in_a_repository_waits() {
        let s = read(&parse(WAITING), "1.0.0");
        assert!(s.managed);
        let u = s.update.expect("1.0.1 waits");
        assert_eq!((u.version.as_str(), u.current.as_str(), u.waits), ("1.0.1", "1.0.0", true));
        assert_eq!(serde_json::to_value(&u).unwrap()["waits"], true);
    }

    #[test]
    fn nothing_waits_once_it_runs_or_without_a_repository() {
        assert_eq!(read(&parse(WAITING), "1.0.1"), SystemUpdates { managed: true, update: None });
        assert_eq!(read(&parse(FROM_A_FILE), "1.0.0"), SystemUpdates::default());
        assert_eq!(read(&parse(FROM_A_FILE), "0.9.0"), SystemUpdates::default());
        assert_eq!(read(&parse(""), "1.0.0"), SystemUpdates::default());
        assert_eq!(parse("x:\n  Installed: (none)\n  Candidate: (none)\n").candidate, None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("1.10.0", "1.9.3"));
        assert!(newer("1.0.1", "1.0.0"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("0.9.9", "1.0.0"));
        assert!(!newer("1.0.1-ci.1", "1.0.0"));
    }
}
