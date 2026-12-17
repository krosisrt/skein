//! The log browser's commands (DESIGN §10, SKEIN-53; owner, 2026-12-17): the right-hand Logs
//! panel lists a host's sessions, replays a recording in a tab, opens the text in Kairo (else
//! the default app), shows the files in Finder and deletes a session. A session is named by its
//! host folder and stem, as the listing gave them; never by a path from the page.

use crate::sessions::Sessions;
use skein::logging::browse::{self, HostLogs, LogSession};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tauri::State;

/// The most a replay reads (every part together): a longer recording plays with
/// `asciinema play`.
const REPLAY_MAX: u64 = 64 * 1024 * 1024;

fn root(state: &Sessions) -> Result<PathBuf, String> {
    state.log_cfg.as_ref().map(|c| c.root.clone()).ok_or_else(|| "no logs folder".into())
}

fn open_files(state: &Sessions) -> HashSet<PathBuf> {
    state.open_log_files().into_iter().collect()
}

/// The hosts with logs, the most recently written first.
#[tauri::command]
pub fn logs_hosts(state: State<'_, Sessions>) -> Result<Vec<HostLogs>, String> {
    browse::hosts(&root(&state)?).map_err(|e| e.to_string())
}

/// A host's sessions, the newest first.
#[tauri::command]
pub fn logs_sessions(state: State<'_, Sessions>, host: String) -> Result<Vec<LogSession>, String> {
    browse::sessions(&root(&state)?, &host, &open_files(&state)).map_err(|e| e.to_string())
}

/// A session's recordings, each part's text in order, for the replay tab to parse.
#[tauri::command]
pub fn logs_recording(state: State<'_, Sessions>, host: String, stem: String) -> Result<Vec<String>, String> {
    let parts = browse::recordings(&root(&state)?, &host, &stem).map_err(|e| e.to_string())?;
    if parts.is_empty() {
        return Err("this session has no recording".into());
    }
    let size: u64 = parts.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
    if size > REPLAY_MAX {
        return Err(format!(
            "the recording is {} MB, too long to replay here: `asciinema play {}` plays it",
            size / (1024 * 1024),
            parts[0].display()
        ));
    }
    parts
        .iter()
        .map(|p| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string()))
        .collect()
}

/// The session's text logs (its parts, its debug file) in Kairo when it is installed, else in
/// the system's default app. Says which.
#[tauri::command]
pub fn logs_open_text(state: State<'_, Sessions>, host: String, stem: String) -> Result<String, String> {
    let files = browse::texts(&root(&state)?, &host, &stem).map_err(|e| e.to_string())?;
    if files.is_empty() {
        return Err("this session has no text log".into());
    }
    if crate::kairo::kairo_can_open() {
        crate::kairo::open_in_kairo(&files)?;
        return Ok("Kairo".into());
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("/usr/bin/open");
        c.args(&files);
        c
    };
    // xdg-open takes one file: the first part.
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(&files[0]);
        c
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not open the log: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok("the default app".into())
}

/// Shows a session's files in Finder (the file manager on Linux); without a session, the
/// host's folder; without a host, the logs folder.
#[tauri::command]
pub fn logs_reveal(state: State<'_, Sessions>, host: Option<String>, stem: Option<String>) -> Result<(), String> {
    let root = root(&state)?;
    let path = match (host, stem) {
        (Some(h), Some(s)) => browse::first_file(&root, &h, &s).map_err(|e| e.to_string())?,
        (Some(h), None) if browse::plain_name(&h) => root.join(h),
        (None, _) => root,
        _ => return Err("not a folder of the logs".into()),
    };
    if !path.exists() {
        return Err("no such folder".into());
    }
    crate::files::reveal(&path)
}

/// Deletes a session's files (text, recording, parts, debug file); never an open session's.
#[tauri::command]
pub fn logs_delete(state: State<'_, Sessions>, host: String, stem: String) -> Result<usize, String> {
    browse::delete(&root(&state)?, &host, &stem, &open_files(&state)).map_err(|e| e.to_string())
}
