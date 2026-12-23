//! Updates (SKEIN-57, as Kairo's OCU-56: oculus docs/updater/SPEC.md): a new version of Skein
//! from its public GitHub releases, found, downloaded and installed in place through Tauri's
//! updater plugin.
//!
//! Only the plugin's Rust API is used; the pages call the commands here. The plugin reads
//! `latest.json` from the endpoint in tauri.conf.json and checks the archive it downloads against
//! the public key there before it replaces the app. The page asks with `update_check`, installs
//! with `update_install` and restarts with `update_restart`. On macOS (the only system whose
//! release carries an update archive; owner, 2026-12-18) a check also runs 10 s after launch and
//! then once a day while Settings › General › Updates allows it, and tells every window
//! `update-available`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_updater::{Update, UpdaterExt};

/// What the page shows of an update.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct UpdateInfo {
    /// The new version.
    pub version: String,
    /// The version running now.
    pub current: String,
    /// The release notes, as plain text (empty when the release has none).
    pub notes: String,
    /// The day it was published, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Linux: the system installs it once Skein is closed (apt.rs); there is nothing to install from here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

impl UpdateInfo {
    fn of(u: &Update) -> Self {
        UpdateInfo {
            version: u.version.clone(),
            current: u.current_version.clone(),
            notes: u.body.clone().unwrap_or_default(),
            date: u.date.map(|d| d.date().to_string()),
            waits: false,
        }
    }
}

/// What the last check found, kept for `update_install`.
#[derive(Default)]
pub struct Updates {
    pending: Mutex<Option<Update>>,
    /// Set while an update downloads and installs.
    installing: AtomicBool,
    /// The version installed while this one runs, waiting for a restart: the daily check does not
    /// offer it again.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    installed: Mutex<Option<String>>,
}

/// Ask the endpoint now; an update found is kept for `update_install`.
async fn find(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    let info = update.as_ref().map(UpdateInfo::of);
    *app.state::<Updates>().pending.lock().unwrap() = update;
    Ok(info)
}

/// Skein › Check for Updates…: the new version, or None when this one is the latest.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    find(&app).await
}

/// `update-progress`: how much of the update has come, in bytes (`total` when the server said).
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
struct DownloadProgress {
    downloaded: u64,
    total: Option<u64>,
}

/// At most this often the page hears how a download goes.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// A download's progress, told to the page only when it shows: at a new whole percent (any chunk
/// when the size is unknown), at most every `PROGRESS_EVERY`, and always at the end. A download
/// comes in thousands of chunks, and an event for each would only keep the page busy.
#[derive(Default)]
struct Progress {
    downloaded: u64,
    shown_at: Option<Instant>,
    shown_percent: Option<u64>,
}

impl Progress {
    /// Count a chunk; true when the page should hear the new total.
    fn add(&mut self, chunk: usize, total: Option<u64>, now: Instant) -> bool {
        self.downloaded += chunk as u64;
        let done = total.is_some_and(|t| self.downloaded >= t);
        let percent = total.filter(|&t| t > 0).map(|t| self.downloaded * 100 / t);
        let too_soon = self.shown_at.is_some_and(|at| now.duration_since(at) < PROGRESS_EVERY);
        let same_percent = percent.is_some() && percent == self.shown_percent;
        if !done && (too_soon || same_percent) {
            return false;
        }
        self.shown_at = Some(now);
        self.shown_percent = percent;
        true
    }
}

/// Download the update the last check found, check its signature and install it in place of
/// this app, which runs on until `update_restart`. The calling window hears `update-progress`
/// while it downloads and `update-installing` once the download is complete.
#[tauri::command]
pub async fn update_install(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    if app.state::<Updates>().installing.swap(true, Ordering::SeqCst) {
        return Err("An update is being installed already.".into());
    }
    let result = install(&app, window.label()).await;
    app.state::<Updates>().installing.store(false, Ordering::SeqCst);
    result
}

async fn install(app: &AppHandle, label: &str) -> Result<(), String> {
    let pending = app.state::<Updates>().pending.lock().unwrap().take();
    let update = pending.ok_or("There is no update to install. Check for updates again.")?;
    let mut progress = Progress::default();
    update
        .download_and_install(
            |chunk, total| {
                if progress.add(chunk, total, Instant::now()) {
                    let p = DownloadProgress { downloaded: progress.downloaded, total };
                    let _ = app.emit_to(label, "update-progress", p);
                }
            },
            || {
                let _ = app.emit_to(label, "update-installing", ());
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    *app.state::<Updates>().installed.lock().unwrap() = Some(update.version.clone());
    Ok(())
}

/// Restart into the update just installed. Asked as Quit asks (`windows::request_restart`): with
/// several connected terminals the current window asks first; if it is cancelled, every window
/// hears `restart-cancelled`.
#[tauri::command]
pub fn update_restart(app: AppHandle) {
    crate::windows::request_restart(&app);
}

/// The first check after launch waits this long, so it does not compete with the windows opening.
#[cfg(target_os = "macos")]
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// Then a check is due once a day; the thread wakes every hour to see whether it is.
#[cfg(target_os = "macos")]
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
#[cfg(target_os = "macos")]
const WAKE_EVERY: Duration = Duration::from_secs(60 * 60);

/// macOS: look for an update after launch and then once a day, by the clock on the wall (a Mac
/// asleep does not count down a thread's sleep), while Settings › General › Updates allows it.
#[cfg(target_os = "macos")]
pub fn start_background_checks(app: AppHandle) {
    let started = std::thread::Builder::new().name("update-checks".into()).spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        let mut last: Option<std::time::SystemTime> = None;
        loop {
            let due = last.is_none_or(|t| t.elapsed().map_or(true, |e| e >= CHECK_EVERY));
            if due && background_check(&app) {
                last = Some(std::time::SystemTime::now());
            }
            std::thread::sleep(WAKE_EVERY);
        }
    });
    if let Err(e) = started {
        eprintln!("skein: could not start the update checks: {e}");
    }
}

/// One check nobody asked for: an update found is offered to every window (`update-available`);
/// a failure (offline, say) is only logged. False when the setting is off or an update is being
/// installed, so the check is still due.
#[cfg(target_os = "macos")]
fn background_check(app: &AppHandle) -> bool {
    // Read now, not at launch: the setting may have changed since. An unreadable hosts.toml
    // does not stop the check (the setting is on unless it says otherwise).
    let wanted = app.state::<crate::hosts::Hosts>().settings().map_or(true, |s| s.app.checks_updates());
    let updates = app.state::<Updates>();
    if !wanted || updates.installing.load(Ordering::SeqCst) {
        return false;
    }
    match tauri::async_runtime::block_on(find(app)) {
        Ok(Some(info)) => {
            let installed = updates.installed.lock().unwrap().clone();
            if installed.as_deref() != Some(info.version.as_str()) {
                let _ = app.emit("update-available", info);
            }
        }
        Ok(None) => {}
        Err(e) => eprintln!("skein: update check failed: {e}"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_reads_these_names() {
        let info = UpdateInfo {
            version: "0.5.0".into(),
            current: "0.4.10".into(),
            notes: "Fixes.".into(),
            date: Some("2026-12-18".into()),
            waits: false,
        };
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            serde_json::json!({ "version": "0.5.0", "current": "0.4.10", "notes": "Fixes.", "date": "2026-12-18" })
        );
        let p = DownloadProgress { downloaded: 10, total: None };
        assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::json!({ "downloaded": 10, "total": null }));
    }

    #[test]
    fn progress_is_told_at_each_new_percent_at_most_every_100_ms() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut p = Progress::default();
        // The first chunk shows.
        assert!(p.add(1_000, Some(100_000), ms(0)));
        // A new percent, but too soon.
        assert!(!p.add(1_000, Some(100_000), ms(50)));
        // Late enough, and 2 % now.
        assert!(p.add(0, Some(100_000), ms(150)));
        // Late enough, but still 2 %.
        assert!(!p.add(500, Some(100_000), ms(400)));
        assert!(p.add(500, Some(100_000), ms(500)));
        assert_eq!(p.downloaded, 3_000);
    }

    #[test]
    fn the_end_of_a_download_always_shows() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        assert!(p.add(99_990, Some(100_000), t0));
        assert!(p.add(10, Some(100_000), t0 + Duration::from_millis(1)));
    }

    #[test]
    fn with_no_size_known_any_chunk_may_show_at_most_every_100_ms() {
        let t0 = Instant::now();
        let mut p = Progress::default();
        assert!(p.add(10, None, t0));
        assert!(!p.add(10, None, t0 + Duration::from_millis(20)));
        assert!(p.add(10, None, t0 + Duration::from_millis(120)));
        assert_eq!(p.downloaded, 30);
    }
}
