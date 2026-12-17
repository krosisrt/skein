//! Open Logs in Kairo (SKEIN-8, DESIGN §11): the right-clicked terminal's session logs handed to
//! Kairo, the family's reader. Agreed with Kairo's session (oculus OCU-37, 2026-12-13): on macOS
//! `open -a <Kairo.app> <files…>` (Kairo takes `RunEvent::Opened`); on Linux `kairo <files…>`
//! (its single-instance plugin passes them on). Kairo grants them for reading only.
//!
//! The item shows only when the installed Kairo says it opens text files: CFBundleDocumentTypes
//! with plain text or `.log` in Kairo.app's Info.plist, or `text/plain` in its desktop entry
//! (`Kairo.desktop`, as Tauri's deb names it after the product; `kairo.desktop` too). Before
//! Kairo's side lands, nothing shows.

use crate::sessions::Sessions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::State;

/// Info.plist (XML) that declares plain text or `.log` among the documents it opens.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist_opens_text(xml: &str) -> bool {
    xml.contains("CFBundleDocumentTypes") && (xml.contains("public.plain-text") || xml.contains("<string>log</string>"))
}

/// A .desktop file whose MimeType has text/plain.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn desktop_opens_text(text: &str) -> bool {
    text.lines().any(|l| l.trim_start().strip_prefix("MimeType=").is_some_and(|m| m.split(';').any(|t| t.trim() == "text/plain")))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Kairo.app (macOS), if it is installed and opens text files.
#[cfg(target_os = "macos")]
fn kairo() -> Option<PathBuf> {
    let mut apps = vec![PathBuf::from("/Applications/Kairo.app")];
    if let Some(h) = home() {
        apps.push(h.join("Applications/Kairo.app"));
    }
    apps.into_iter().find(|app| {
        let plist = app.join("Contents/Info.plist");
        // plutil reads binary and XML plists alike.
        Command::new("/usr/bin/plutil")
            .args(["-convert", "xml1", "-o", "-"])
            .arg(&plist)
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success() && plist_opens_text(&String::from_utf8_lossy(&o.stdout)))
    })
}

/// Kairo's desktop entry: Tauri's deb names it after the product (`Kairo.desktop`, measured by
/// Kairo's session in its deb of run 47651); the lower-case name too, for other packagings.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const DESKTOP_ENTRIES: [&str; 2] = ["applications/Kairo.desktop", "applications/kairo.desktop"];

/// The `kairo` command (Linux), if Kairo's desktop entry says it opens text files.
#[cfg(not(target_os = "macos"))]
fn kairo() -> Option<PathBuf> {
    let mut data: Vec<PathBuf> = Vec::new();
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(d) => data.push(d),
        None => data.extend(home().map(|h| h.join(".local/share"))),
    }
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data.extend(dirs.split(':').map(PathBuf::from));
    let declared = data
        .iter()
        .flat_map(|d| DESKTOP_ENTRIES.iter().map(move |e| d.join(e)))
        .any(|f| std::fs::read_to_string(f).is_ok_and(|t| desktop_opens_text(&t)));
    if !declared {
        return None;
    }
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join("kairo")).find(|p| p.is_file())
}

/// Whether the terminal menu offers Open Logs in Kairo.
#[tauri::command]
pub fn kairo_can_open() -> bool {
    kairo().is_some()
}

/// Hands Kairo every text log of the session `log_path` belongs to (its parts, its debug file;
/// never the recordings). Only a log inside Skein's logs folder. Returns how many files.
#[tauri::command]
pub fn logs_open_in_kairo(state: State<'_, Sessions>, log_path: String) -> Result<usize, String> {
    let root = state.log_cfg.as_ref().ok_or("no logs folder")?.root.canonicalize().map_err(|e| e.to_string())?;
    let log = Path::new(&log_path).canonicalize().map_err(|e| format!("the log: {e}"))?;
    if !log.starts_with(&root) || log.extension().is_none_or(|x| x != "log") {
        return Err("not one of Skein's logs".into());
    }
    let files = skein::logging::session_files(&log);
    if files.is_empty() {
        return Err("this session has no log files".into());
    }
    open_in_kairo(&files)?;
    Ok(files.len())
}

/// Hands Kairo these files (the log browser's Text, SKEIN-53, and the menu's Open Logs).
pub fn open_in_kairo(files: &[PathBuf]) -> Result<(), String> {
    let app = kairo().ok_or("Kairo is not installed, or cannot open files yet")?;
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("/usr/bin/open");
        c.arg("-a").arg(&app);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = Command::new(&app);
    let mut child = cmd
        .args(files)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start Kairo: {e}"))?;
    // `open` returns at once; a first `kairo` runs on: either way, reaped in the background.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kairo_says_it_opens_text_files() {
        let plist = r#"<plist><dict><key>CFBundleDocumentTypes</key><array><dict>
            <key>LSItemContentTypes</key><array><string>public.plain-text</string></array>
            <key>CFBundleTypeRole</key><string>Viewer</string></dict></array></dict></plist>"#;
        assert!(plist_opens_text(plist));
        let by_ext = "<key>CFBundleDocumentTypes</key><array><dict><key>CFBundleTypeExtensions</key><array><string>log</string></array></dict></array>";
        assert!(plist_opens_text(by_ext));
        assert!(!plist_opens_text("<key>CFBundleName</key><string>Kairo</string>"));
        assert!(desktop_opens_text("[Desktop Entry]\nName=Kairo\nExec=kairo %F\nMimeType=text/markdown;text/plain;\n"));
        assert!(!desktop_opens_text("[Desktop Entry]\nMimeType=text/markdown;\n"));
        assert!(!desktop_opens_text("[Desktop Entry]\n# MimeType=text/plain;\nExec=kairo\n"));
        // Kairo's deb installs Kairo.desktop (Tauri names it after the product).
        assert!(DESKTOP_ENTRIES.contains(&"applications/Kairo.desktop"));
    }
}
