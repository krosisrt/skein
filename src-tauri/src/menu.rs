//! macOS menu bar. Tauri's default one has File › Close Window on ⌘W; skein needs ⌘W (and ⌘T,
//! ⌘K, ⌘F…) for its tabs, so the menu holds only the app, File › New Window (⌘N, SKEIN-19; the
//! family's, STYLE.md "Windows"), Edit and Window items. Edit's Copy
//! and Paste send the native copy and paste events, which xterm.js handles (paste then goes
//! through the multi-line check in the UI). Linux has no menu bar (decorations are off).

/// File › New Window's id (and the Dock menu's, SKEIN-19).
pub const NEW_WINDOW: &str = "new-window";

#[cfg(target_os = "macos")]
pub fn build<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let app_menu = SubmenuBuilder::new(app, "Skein")
        .about(None)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let new_window = MenuItemBuilder::with_id(NEW_WINDOW, "New Window").accelerator("CmdOrCtrl+N").build(app)?;
    let file = SubmenuBuilder::new(app, "File").item(&new_window).build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().separator().fullscreen().build()?;
    MenuBuilder::new(app).items(&[&app_menu, &file, &edit, &window]).build()
}
