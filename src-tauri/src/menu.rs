//! macOS menu bar. Tauri's default one has File › Close Window on ⌘W; skein needs ⌘W (and ⌘T,
//! ⌘K, ⌘F…) for its tabs, so the menu holds only the app (with Check for Updates…, SKEIN-57, as
//! Kairo's), File › New Window (⌘N, SKEIN-19; the family's, STYLE.md "Windows"), Edit and Window
//! items. Edit's Copy and Paste send the native copy and paste events, which xterm.js handles
//! (paste then goes through the multi-line check in the UI). Linux has no menu bar: the page
//! has the menu behind a button in its header (ui/src/lib/appMenu.ts, SKEIN-63).

/// File › New Window's id (and the Dock menu's, SKEIN-19).
pub const NEW_WINDOW: &str = "new-window";
/// Skein › Check for Updates…'s id (SKEIN-57; `windows::check_updates`).
#[cfg(target_os = "macos")]
pub const CHECK_UPDATES: &str = "check-updates";

#[cfg(target_os = "macos")]
pub fn build<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{AboutMetadata, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    // The About panel, as Kairo's (SKEIN-58; owner, 2026-12-18): macOS shows "Version <version>
    // (<short_version>)", so the build number goes in the parentheses, not the version a second
    // time. No credits here: the panel then reads Credits.rtf from the bundle (macos/Credits.rtf,
    // tauri.macos.conf.json): centred, small, a link, readable in dark mode. No copyright.
    let pkg = app.package_info();
    let about = AboutMetadata {
        name: Some(pkg.name.clone()),
        version: Some(pkg.version.to_string()),
        short_version: Some(env!("BUILD_NUMBER").to_string()),
        ..Default::default()
    };
    // Check for Updates… right after About, as Kairo's (SKEIN-57; oculus menu.rs).
    let check_updates = MenuItemBuilder::with_id(CHECK_UPDATES, "Check for Updates…").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Skein")
        .about(Some(about))
        .item(&check_updates)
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
