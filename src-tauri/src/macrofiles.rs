//! Settings › Macros (SKEIN-13, docs/macros/PLAN.md): the macro files and the aliases for the
//! editor, saving and deleting them, Import… and Export… (the panels opened here, so the page
//! never names a path), and Run on the current tab.

use crate::hosts::Hosts;
use serde::Serialize;
use skein::macros::{self, Alias, Macro, MacroFile, Store};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// A file picked for Import… is small; anything larger is not a macro file.
const MAX_IMPORT_BYTES: u64 = 512 * 1024;

fn store(state: &Hosts) -> Result<&Store, String> {
    state.macro_store.as_ref().ok_or_else(|| "Skein has no config folder for macros".into())
}

/// The editor's list changed: the host list (warnings) and every terminal re-read the macros.
fn changed(app: &AppHandle) {
    let _ = app.emit("hosts-changed", ());
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroList {
    files: Vec<MacroFile>,
    aliases: Vec<Alias>,
    /// Problems in aliases.toml, as the host list shows them.
    alias_warnings: Vec<String>,
    /// What the split of an old macros.toml did, this run.
    split_note: Option<String>,
}

#[tauri::command]
pub fn macros_list(state: State<'_, Hosts>) -> Result<MacroList, String> {
    let store = store(&state)?;
    let all = store.load();
    Ok(MacroList {
        files: store.files(),
        aliases: all.aliases,
        alias_warnings: all.warnings.into_iter().filter(|w| w.starts_with("aliases.toml")).collect(),
        split_note: state.split_note.lock().unwrap().clone(),
    })
}

/// Saves a macro; `file`: the one it was read from (None for a new macro). Returns its file.
#[tauri::command]
pub fn macro_save(state: State<'_, Hosts>, app: AppHandle, file: Option<String>, item: Macro) -> Result<String, String> {
    let saved = store(&state)?.save(file.as_deref(), &item)?;
    changed(&app);
    Ok(saved)
}

#[tauri::command]
pub fn macro_delete(state: State<'_, Hosts>, app: AppHandle, file: String) -> Result<(), String> {
    store(&state)?.delete(&file)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn aliases_save(state: State<'_, Hosts>, app: AppHandle, aliases: Vec<Alias>) -> Result<(), String> {
    store(&state)?.save_aliases(&aliases)?;
    changed(&app);
    Ok(())
}

/// The starter macros there from the first run (SKEIN-38, owner 2026-12-15): at start, those
/// this machine has not been offered yet are added, a name in use left alone.
pub fn seed_starter(app: &AppHandle) {
    let hosts = app.state::<Hosts>();
    let Ok(store) = store(&hosts) else { return };
    match store.seed_starter(&macros::starter()) {
        Ok(added) if !added.is_empty() => changed(app),
        Ok(_) => {}
        Err(e) => eprintln!("skein: starter macros: {e}"),
    }
}

/// A starter macro (SKEIN-35) and whether a macro of that name is there already.
#[derive(Serialize)]
pub struct Starter {
    #[serde(rename = "macro")]
    item: Macro,
    present: bool,
}

/// Settings › Macros › Restore starter macros: the set this system offers, each marked when a
/// macro of its name exists; the missing ones (deleted) can be added back.
#[tauri::command]
pub fn macros_starter(state: State<'_, Hosts>) -> Result<Vec<Starter>, String> {
    let taken: Vec<String> = store(&state)?.files().into_iter().filter_map(|f| f.item.map(|m| m.name)).collect();
    Ok(macros::starter().into_iter().map(|m| Starter { present: taken.contains(&m.name), item: m }).collect())
}

/// Adds the starter macros picked, by name, one file each; a name already in use is left as it
/// is (never overwritten). Returns the names added.
#[tauri::command]
pub fn macros_add_starter(state: State<'_, Hosts>, app: AppHandle, names: Vec<String>) -> Result<Vec<String>, String> {
    let store = store(&state)?;
    let taken: Vec<String> = store.files().into_iter().filter_map(|f| f.item.map(|m| m.name)).collect();
    let mut added = Vec::new();
    for m in macros::starter().into_iter().filter(|m| names.contains(&m.name) && !taken.contains(&m.name)) {
        store.save(None, &m)?;
        added.push(m.name);
    }
    if !added.is_empty() {
        changed(&app);
    }
    Ok(added)
}

#[derive(Serialize)]
pub struct Imported {
    /// The files written, in order.
    files: Vec<String>,
    /// What was left out, and names changed because they were taken.
    notes: Vec<String>,
}

/// Import…: the Open panel as a sheet on the Settings window; a macro file, or an old
/// macros.toml with several. A name already in use gets " 2", " 3"…
#[tauri::command]
pub async fn macro_import(window: WebviewWindow, state: State<'_, Hosts>, app: AppHandle) -> Result<Option<Imported>, String> {
    use tauri_plugin_dialog::DialogExt;
    let store = store(&state)?.clone();
    let picked = window.dialog().file().set_parent(&window).set_title("Import a macro").add_filter("Macro", &["toml"]).blocking_pick_file();
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_IMPORT_BYTES {
        return Err("that is not a macro file".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| "that file is not text".to_string())?;
    let (found, mut notes) = macros::parse_import(&text)?;
    let taken: Vec<String> = store.files().into_iter().filter_map(|f| f.item.map(|m| m.name)).collect();
    let mut files = Vec::new();
    for mut m in found {
        let wanted = m.name.clone();
        let mut n = 2;
        while taken.contains(&m.name) || files.iter().any(|(_, name): &(String, String)| *name == m.name) {
            m.name = format!("{wanted} {n}");
            n += 1;
        }
        if m.name != wanted {
            notes.push(format!("{wanted:?} was taken: imported as {:?}", m.name));
        }
        let file = store.save(None, &m)?;
        files.push((file, m.name));
    }
    changed(&app);
    Ok(Some(Imported { files: files.into_iter().map(|(f, _)| f).collect(), notes }))
}

/// Export…: the Save panel as a sheet, offering `<file>.toml`; the macro's file is copied there.
#[tauri::command]
pub async fn macro_export(window: WebviewWindow, state: State<'_, Hosts>, file: String) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let text = store(&state)?.read(&file)?;
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Export the macro")
        .set_file_name(format!("{file}.toml"))
        .add_filter("Macro", &["toml"])
        .blocking_save_file();
    let Some(picked) = picked else { return Ok(false) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Run on the current tab: the macro as it stands in the editor (saved or not), checked, sent to
/// the terminal window used last, which comes forward and runs it on its current tab.
#[tauri::command]
pub fn macro_test(app: AppHandle, item: Macro) -> Result<(), String> {
    macros::check_macro(&item)?;
    let w = crate::windows::current(&app).ok_or("no terminal window is open")?;
    let _ = w.unminimize();
    let _ = w.set_focus();
    app.emit_to(w.label(), "macro-test", item).map_err(|e| e.to_string())
}
