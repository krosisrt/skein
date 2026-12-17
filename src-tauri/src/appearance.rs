//! Settings › Appearance (theme-kit TK3, DESIGN §6): the interface and accent (`[app]`), the
//! terminal colours, font and size in `[defaults]` of `hosts.toml`, the installed fonts, and the
//! user's own colour schemes (`schemes/`, TK5).
//! Every write emits `hosts-changed`, so the main window redraws at once (it is the preview).

use crate::hosts::Hosts;
use serde::Serialize;
use skein::schemes::{self, SchemeFile};
use skein::settings::{self, App, Resolved};
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

#[derive(Serialize)]
pub struct AppearanceView {
    app: App,
    /// skein's values and `[defaults]`: `terminal`, `font`, `font_size` …
    defaults: Vec<Resolved>,
    /// `[defaults]` still has M2's `theme` (read into `terminal`): the first write of the
    /// colours removes it.
    legacy_theme: bool,
}

#[tauri::command]
pub fn appearance_settings(hosts: State<'_, Hosts>) -> Result<AppearanceView, String> {
    let s = hosts.settings()?;
    Ok(AppearanceView { defaults: s.resolve_defaults(), legacy_theme: s.defaults.theme.is_some(), app: s.app })
}

/// One `[defaults]` setting (`value: null` removes it).
#[tauri::command]
pub fn defaults_setting_set(
    hosts: State<'_, Hosts>,
    app: AppHandle,
    key: String,
    value: Option<serde_json::Value>,
) -> Result<(), String> {
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_defaults_value(path, &key, value.as_ref())?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

/// `appearance`, `accent`, `window_opacity` or `text_strength` in `[app]` (`value: null` goes
/// back to skein's own).
#[tauri::command]
pub fn app_setting_set(hosts: State<'_, Hosts>, app: AppHandle, key: String, value: Option<String>) -> Result<(), String> {
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_app_value(path, &key, value.as_deref())?;
    if key == "window_opacity" || key == "appearance" {
        apply_material_everywhere(&app);
    }
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

// ----- The user's own colour schemes (theme-kit T4, TK5; skein::schemes) -----

/// `schemes/` beside hosts.toml.
fn schemes_dir(hosts: &Hosts) -> Result<std::path::PathBuf, String> {
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    Ok(path.parent().ok_or("no config folder")?.join("schemes"))
}

/// Every scheme file, as text. Whether one is a scheme is the page's to judge (theme-kit).
#[tauri::command]
pub fn schemes_list(hosts: State<'_, Hosts>) -> Result<Vec<SchemeFile>, String> {
    Ok(schemes::list(&schemes_dir(&hosts)?))
}

/// Writes `<id>.toml` (the id checked first) and tells both windows (`schemes-changed`).
#[tauri::command]
pub fn scheme_save(hosts: State<'_, Hosts>, app: AppHandle, id: String, text: String) -> Result<(), String> {
    schemes::save(&schemes_dir(&hosts)?, &id, &text).map_err(|e| e.to_string())?;
    let _ = app.emit("schemes-changed", ());
    Ok(())
}

#[tauri::command]
pub fn scheme_delete(hosts: State<'_, Hosts>, app: AppHandle, id: String) -> Result<(), String> {
    schemes::delete(&schemes_dir(&hosts)?, &id).map_err(|e| e.to_string())?;
    let _ = app.emit("schemes-changed", ());
    Ok(())
}

/// A file offered for import may be a whole Windows Terminal `settings.json`.
const MAX_IMPORT_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Serialize)]
pub struct PickedFile {
    name: String,
    text: String,
}

/// Import… (as Kairo's): the Open panel, attached to the calling window as a sheet; the picked
/// file's name and text go to the page. Nothing else of the disk is opened: no folder is
/// granted, and the file is only read, once.
#[tauri::command]
pub async fn scheme_pick_file(window: WebviewWindow) -> Result<Option<PickedFile>, String> {
    pick_text_file(&window, "Import a colour scheme")
}

/// The Open panel, attached to `window`; the picked file's name and text (2 MB at most).
fn pick_text_file(window: &WebviewWindow, title: &str) -> Result<Option<PickedFile>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = window.dialog().file().set_parent(window).set_title(title).blocking_pick_file();
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("that is not a file".into());
    }
    if meta.len() > MAX_IMPORT_BYTES {
        return Err("that file is too large".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| "that file is not text".to_string())?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Some(PickedFile { name, text }))
}

/// A scheme file is a few kilobytes; anything near this is not one.
const MAX_EXPORT_BYTES: usize = 256 * 1024;

/// Export… (SKEIN-12): the Save panel, attached to the calling window as a sheet, offering
/// `<id>.toml`; the page's text (theme-kit's `formatScheme`) is written where the user chose.
/// The page never names a path. False when the panel was cancelled.
#[tauri::command]
pub async fn scheme_export(window: WebviewWindow, id: String, text: String) -> Result<bool, String> {
    save_text_file(&window, "Export the colour scheme", "Colour scheme", &id, &text)
}

/// The Save panel, attached to `window`, offering `<id>.toml`; writes `text` where the user
/// chose. False when cancelled.
fn save_text_file(window: &WebviewWindow, title: &str, kind: &str, id: &str, text: &str) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    if !export_name_ok(id) {
        return Err("not a file name Skein offers".into());
    }
    if text.len() > MAX_EXPORT_BYTES {
        return Err("too large".into());
    }
    let picked = window
        .dialog()
        .file()
        .set_parent(window)
        .set_title(title)
        .set_file_name(format!("{id}.toml"))
        .add_filter(kind, &["toml"])
        .blocking_save_file();
    let Some(picked) = picked else { return Ok(false) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A file name the page may suggest: theme-kit's scheme ids (lower case, digits, `-`).
fn export_name_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

// ----- Themes (theme-kit TK12, SKEIN-12): the whole look in one file, `themes/` -----

/// `themes/` beside hosts.toml: one file per theme, named as schemes are (`skein::schemes`).
fn themes_dir(hosts: &Hosts) -> Result<std::path::PathBuf, String> {
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    Ok(path.parent().ok_or("no config folder")?.join("themes"))
}

/// Every theme file, as text; whether one reads is the page's to judge (theme-kit's readTheme).
#[tauri::command]
pub fn themes_list(hosts: State<'_, Hosts>) -> Result<Vec<SchemeFile>, String> {
    Ok(schemes::list(&themes_dir(&hosts)?))
}

/// Writes `themes/<id>.toml` and tells the windows (`themes-changed`).
#[tauri::command]
pub fn theme_save(hosts: State<'_, Hosts>, app: AppHandle, id: String, text: String) -> Result<(), String> {
    if text.len() > MAX_EXPORT_BYTES {
        return Err("too large to be a theme".into());
    }
    schemes::save(&themes_dir(&hosts)?, &id, &text).map_err(|e| e.to_string())?;
    let _ = app.emit("themes-changed", ());
    Ok(())
}

#[tauri::command]
pub fn theme_delete(hosts: State<'_, Hosts>, app: AppHandle, id: String) -> Result<(), String> {
    schemes::delete(&themes_dir(&hosts)?, &id).map_err(|e| e.to_string())?;
    let _ = app.emit("themes-changed", ());
    Ok(())
}

/// Import…: the Open panel as a sheet, as for a scheme; only the file picked is read, once.
#[tauri::command]
pub async fn theme_pick_file(window: WebviewWindow) -> Result<Option<PickedFile>, String> {
    pick_text_file(&window, "Import a theme")
}

/// Export…: the Save panel offering `<id>.toml`; the page never names a path.
#[tauri::command]
pub async fn theme_export(window: WebviewWindow, id: String, text: String) -> Result<bool, String> {
    save_text_file(&window, "Export the theme", "Theme", &id, &text)
}

/// The macOS material behind a window (theme-kit §4d, as Kairo), or none for a matte window:
/// the page then paints an opaque ground. Nothing on Linux.
pub fn apply_material(window: &WebviewWindow, matte: bool) {
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{apply_vibrancy, clear_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};
        let _ = if matte {
            clear_vibrancy(window).map(|_| ())
        } else {
            apply_vibrancy(window, NSVisualEffectMaterial::Sidebar, Some(NSVisualEffectState::Active), None)
        };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, matte);
}

/// Whether `[app] window_opacity` asks for an opaque window. A file that cannot be read keeps
/// the default (the material).
fn saved_matte(app: &AppHandle) -> bool {
    app.state::<Hosts>().settings().map(|s| s.app.matte()).unwrap_or(false)
}

/// `[app] appearance` as the system's theme: Light or Dark, or none for System (and for a file
/// that cannot be read).
fn saved_theme(app: &AppHandle) -> Option<tauri::Theme> {
    match app.state::<Hosts>().settings().ok()?.app.appearance.as_deref() {
        Some("light") => Some(tauri::Theme::Light),
        Some("dark") => Some(tauri::Theme::Dark),
        _ => None,
    }
}

/// A new window takes the saved material, and the app the saved appearance: the system then
/// draws its own parts to match the page (the window frame and its buttons, menus, and the
/// material itself). Without it a Light interface on a dark system had a dark window frame and
/// had to be opaque, the material being the system's.
pub fn apply_saved_material(app: &AppHandle, window: &WebviewWindow) {
    app.set_theme(saved_theme(app));
    apply_material(window, saved_matte(app));
}

/// Every window takes the saved material, and the app the saved appearance: after a setting
/// changes, here or by a hand edit of hosts.toml. Window calls belong on the main thread; the file watcher is not on it.
pub fn apply_material_everywhere(app: &AppHandle) {
    let matte = saved_matte(app);
    let theme = saved_theme(app);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        handle.set_theme(theme);
        for window in handle.webview_windows().values() {
            apply_material(window, matte);
        }
    });
}

#[derive(Clone, Serialize)]
pub struct InstalledFont {
    family: String,
    monospace: bool,
}

/// The installed font families (theme-kit `InstalledFont`): WebKit cannot list them. Read once,
/// off the main thread; a family is monospace when any of its faces is.
#[tauri::command]
pub async fn fonts_list() -> Result<Vec<InstalledFont>, String> {
    static FONTS: OnceLock<Vec<InstalledFont>> = OnceLock::new();
    if let Some(f) = FONTS.get() {
        return Ok(f.clone());
    }
    let list = tauri::async_runtime::spawn_blocking(scan).await.map_err(|e| e.to_string())?;
    Ok(FONTS.get_or_init(|| list).clone())
}

fn scan() -> Vec<InstalledFont> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut by_name: std::collections::BTreeMap<String, InstalledFont> = Default::default();
    for face in db.faces() {
        // The English name when there is one, else the first.
        let name = face
            .families
            .iter()
            .find(|(_, lang)| *lang == fontdb::Language::English_UnitedStates)
            .or(face.families.first())
            .map(|(n, _)| n.trim().to_string());
        let Some(family) = name.filter(|n| !n.is_empty() && !n.starts_with('.')) else { continue };
        let e = by_name.entry(family.to_lowercase()).or_insert(InstalledFont { family, monospace: false });
        // Only parsed for a monospaced face not yet known good: most faces skip it.
        if face.monospaced && !e.monospace {
            e.monospace = db.with_face_data(face.id, draws_code).unwrap_or(false);
        }
    }
    by_name.into_values().collect()
}

/// A face fit for a terminal: outlines (not bitmap-only, such as macOS's "GB18030 Bitmap") for
/// the letters, digits and brackets code is made of. The Mac check (2026-11-23) found bitmap
/// faces, which are no coding fonts, in the "Installed" list.
fn draws_code(data: &[u8], index: u32) -> bool {
    struct Nothing;
    impl ttf_parser::OutlineBuilder for Nothing {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }
    let Ok(face) = ttf_parser::Face::parse(data, index) else { return false };
    "aM0{".chars().all(|c| {
        face.glyph_index(c)
            .is_some_and(|g| face.outline_glyph(g, &mut Nothing).is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::export_name_ok;

    #[test]
    fn an_export_offers_only_a_scheme_id_as_its_file_name() {
        for ok in ["graphite", "solarized-dark", "my-scheme-2"] {
            assert!(export_name_ok(ok), "{ok}");
        }
        for bad in ["", "../x", "a/b", "Graphite", "x.toml", "a b", &"x".repeat(201)] {
            assert!(!export_name_ok(bad), "{bad:?}");
        }
    }
}
