//! A local tab's folder and the paths in its output (SKEIN-61): the commands behind Copy Current
//! Path, Show in Finder and Open. The rules are the core's (`skein::localpath`).

use crate::sessions::Sessions;
use serde::Serialize;
use skein::localpath;
use std::path::{Path, PathBuf};
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPaths {
    /// The folder the session is in.
    cwd: Option<String>,
    /// The home, to show paths with `~`.
    home: Option<String>,
    /// The file or folder the text names, in full; it exists.
    path: Option<String>,
    /// Open is offered for it.
    may_open: bool,
}

/// Where a session is, and what `text` names there: at character `col` of it (a line of output),
/// or the whole of it (a selection).
#[tauri::command(async)]
pub fn local_paths(state: State<'_, Sessions>, id: u32, text: Option<String>, col: Option<usize>) -> Result<LocalPaths, String> {
    let cwd = state.get(id)?.cwd();
    let home = localpath::home();
    let found = text.and_then(|t| match col {
        Some(c) => localpath::at(&t, c, cwd.as_deref(), home.as_deref()),
        None => localpath::resolve(&t, cwd.as_deref(), home.as_deref()),
    });
    Ok(LocalPaths {
        home: home.map(|p| p.display().to_string()),
        cwd: cwd.map(|p| p.display().to_string()),
        may_open: found.as_deref().is_some_and(localpath::may_open),
        path: found.map(|p| p.display().to_string()),
    })
}

/// Shows a path in Finder: a plain folder opened when `inside`, anything else selected in its
/// folder, so an app is never started. On Linux the folder in the file manager.
#[tauri::command(async)]
pub fn local_show(path: String, inside: bool) -> Result<(), String> {
    let p = known(&path)?;
    let inside = inside && localpath::plain_folder(&p);
    #[cfg(target_os = "macos")]
    let args: Vec<std::ffi::OsString> = if inside { vec![p.into()] } else { vec!["-R".into(), p.into()] };
    #[cfg(not(target_os = "macos"))]
    let args: Vec<std::ffi::OsString> = vec![if inside { p } else { p.parent().map(Path::to_path_buf).unwrap_or(p) }.into()];
    start(args)
}

/// Opens a file with its default app; refused for what would run (`localpath::may_open`).
#[tauri::command(async)]
pub fn local_open(path: String) -> Result<(), String> {
    let p = known(&path)?;
    if !localpath::may_open(&p) {
        return Err("Skein does not open apps, scripts or programs: show it in its folder".into());
    }
    start(vec![p.into()])
}

fn known(path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if !p.is_absolute() || std::fs::symlink_metadata(p).is_err() {
        return Err(format!("{path} is not there any more"));
    }
    Ok(p.to_path_buf())
}

fn start(args: Vec<std::ffi::OsString>) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    let mut cmd = std::process::Command::new(opener);
    let inherited: Vec<(String, String)> = std::env::vars().collect();
    for (k, v) in skein::pty::appimage_env_fixes(&inherited) {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    let mut child = cmd.args(args).spawn().map_err(|e| format!("{opener}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
