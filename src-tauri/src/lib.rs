//! skein's Tauri app: the window, and (from M1) the commands and the session registry
//! (docs/DESIGN.md §3). Everything that does not need a window lives in the `skein` crate.

mod apt;
mod appearance;
pub mod cli;
mod connections;
mod control;
mod dock;
mod dragout;
mod files;
mod hosts;
mod kairo;
mod localpaths;
mod logs;
mod macrofiles;
mod menu;
mod prompts;
mod sessions;
mod sshwrite;
mod tunnels;
mod updates;
mod windows;

use sessions::Sessions;
use skein::logging::{retention, LogConfig};
use std::collections::HashSet;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Windows;

/// Whether a webview may navigate to `url`: only the app's own pages (as Oculus).
fn is_app_url(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                // The Vite dev server.
                || cfg!(debug_assertions) && matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
        }
        _ => false,
    }
}

/// The core crate's version, shown in the window.
#[tauri::command]
fn app_version() -> &'static str {
    skein::VERSION
}

/// Settings › About: the version, the build and where skein keeps its files.
#[derive(serde::Serialize)]
struct AboutInfo {
    version: &'static str,
    /// `YYYYMMDD.<commit count>` of the commit built (build.rs).
    build: &'static str,
    /// The folder of hosts.toml, highlight.toml, macros/ and aliases.toml.
    config_dir: Option<String>,
    log_dir: Option<String>,
}

#[tauri::command]
fn about_info(hosts: tauri::State<'_, hosts::Hosts>, sessions: tauri::State<'_, Sessions>) -> AboutInfo {
    AboutInfo {
        version: skein::VERSION,
        build: env!("BUILD_NUMBER"),
        config_dir: hosts.settings_path.as_ref().and_then(|p| p.parent()).map(|p| p.display().to_string()),
        log_dir: sessions.log_cfg.as_ref().map(|c| c.root.display().to_string()),
    }
}

/// The settings window (owner, 2026-11-20: separate, as Kairo's; theme-kit §4a): opened, or
/// shown and brought forward, on a section.
#[tauri::command]
fn open_settings(app: tauri::AppHandle, section: Option<String>) -> Result<(), String> {
    use tauri::Emitter;
    let section = section.filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric()));
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        if let Some(s) = &section {
            let _ = app.emit_to("settings", "settings-section", s.clone());
        }
        return w.set_focus().map_err(|e| e.to_string());
    }
    let url = match &section {
        Some(s) => format!("settings.html?section={s}"),
        None => "settings.html".to_string(),
    };
    let builder = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url.into()))
        .title("Skein Settings")
        .inner_size(860.0, 640.0)
        .center()
        .resizable(false);
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true).transparent(true);
    // Elsewhere the page's own header has the close button (SKEIN-63).
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    let window = builder.build().map_err(|e| e.to_string())?;
    appearance::apply_saved_material(&app, &window);
    Ok(())
}

/// Removes old logs (DESIGN §10) at start and then hourly, keeping open sessions' files.
fn start_retention(app: &tauri::AppHandle) {
    let handle = app.clone();
    std::thread::Builder::new()
        .name("log-retention".into())
        .spawn(move || loop {
            let state = handle.state::<Sessions>();
            if let Some(cfg) = &state.log_cfg {
                let open: HashSet<_> = state.open_log_files().into_iter().collect();
                match retention::prune(&cfg.root, &retention::Retention::default(), &open, std::time::SystemTime::now()) {
                    Ok(r) if r.removed > 0 => eprintln!("skein: removed {} old log files ({} bytes)", r.removed, r.freed),
                    Ok(_) => {}
                    Err(e) => eprintln!("skein: log retention failed: {e}"),
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        })
        .expect("could not start the log retention thread");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu::build);
    builder
        .manage(Sessions::new(LogConfig::default_root().map(LogConfig::with_root)))
        .manage(hosts::Hosts::new())
        .manage(prompts::Prompts::default())
        .manage(sshwrite::Plans::default())
        .manage(control::Control::default())
        .manage(tunnels::Tunnels::default())
        .manage(files::Files::default())
        .manage(updates::Updates::default())
        // File › New Window (⌘N) and, later, the Dock's (SKEIN-19); Skein › Check for Updates…
        // (SKEIN-57).
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == menu::NEW_WINDOW {
                let _ = windows::window_new(app.clone(), None);
            }
            #[cfg(target_os = "macos")]
            if id == menu::CHECK_UPDATES {
                windows::check_updates(app);
            }
        })
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(windows::saved_state()).build())
        .plugin(tauri_plugin_notification::init())
        // New versions from the GitHub releases (updates.rs, SKEIN-57); its settings are in
        // tauri.conf.json.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("navigation-guard")
                .on_navigation(|_webview, url| is_app_url(url))
                .build(),
        )
        .setup(|app| {
            // Every terminal window open at the last quit comes back (SKEIN-19); the list is kept
            // in windows.json beside hosts.toml.
            let kept = app.state::<hosts::Hosts>().settings_path.as_ref().and_then(|p| p.parent()).map(|d| d.join("windows.json"));
            app.manage(Windows::load(kept));
            for label in app.state::<Windows>().labels() {
                windows::build(app.handle(), &label, windows::WindowInit::default())?;
            }
            // The Dock icon's New Window (macOS; nothing elsewhere).
            dock::install(app.handle());
            start_retention(app.handle());
            // An old macros.toml becomes one file per macro (SKEIN-13), before the watch starts.
            app.state::<hosts::Hosts>().split_macros();
            // The starter macros, there from the first run (SKEIN-38).
            macrofiles::seed_starter(app.handle());
            hosts::start_watching(app.handle());
            hosts::refresh_routes(app.handle());
            prompts::start(app.handle());
            // `skein list` / `skein run` from other apps (SKEIN-2).
            control::start(app.handle());
            // A new version, looked for after launch and once a day (SKEIN-57; macOS: the only
            // release with an update archive).
            #[cfg(target_os = "macos")]
            updates::start_background_checks(app.handle().clone());
            // Linux: the system installs a new version (apt.rs); the windows only say that one waits.
            #[cfg(target_os = "linux")]
            apt::start_background_checks(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_version,
            about_info,
            open_settings,
            sessions::session_open,
            sessions::session_write,
            sessions::session_ack,
            sessions::session_resize,
            sessions::session_close,
            sessions::session_hold,
            sessions::session_attach,
            sessions::session_release,
            sessions::session_send_secret,
            sessions::debug_read,
            prompts::askpass_answer,
            prompts::askpass_waiting,
            prompts::secrets_status,
            prompts::secret_set,
            prompts::secret_delete,
            prompts::secret_exists,
            sshwrite::ssh_write_status,
            sshwrite::ssh_write_enable,
            sshwrite::ssh_plan_add,
            sshwrite::ssh_plan_edit,
            sshwrite::ssh_apply,
            sshwrite::ssh_plan_drop,
            sshwrite::ssh_plan_write,
            sshwrite::ssh_plan_put_back,
            sshwrite::ssh_plan_remove,
            connections::conn_create,
            connections::conn_update,
            connections::conn_move,
            connections::conn_follow,
            connections::folder_create,
            connections::folder_rename,
            connections::folder_delete,
            connections::conn_delete,
            connections::conn_resolve,
            connections::conn_recents,
            connections::store_info,
            connections::store_sync_now,
            connections::store_export,
            connections::store_import,
            sessions::log_root,
            hosts::hosts_list,
            hosts::host_effective,
            hosts::host_routes,
            hosts::host_settings,
            hosts::host_setting_set,
            hosts::group_setting_set,
            hosts::rules_list,
            hosts::rules_save,
            hosts::host_macros,
            hosts::pinned_set,
            appearance::appearance_settings,
            appearance::defaults_setting_set,
            appearance::app_setting_set,
            appearance::fonts_list,
            appearance::schemes_list,
            appearance::scheme_save,
            appearance::scheme_delete,
            appearance::scheme_pick_file,
            appearance::scheme_export,
            appearance::themes_list,
            appearance::theme_save,
            appearance::theme_delete,
            appearance::theme_pick_file,
            appearance::theme_export,
            control::control_reply,
            windows::window_new,
            windows::window_drop_tab,
            windows::window_sessions,
            windows::quit_confirm,
            windows::quit_app,
            windows::quit_cancel,
            updates::update_check,
            updates::update_install,
            updates::update_restart,
            apt::update_system,
            macrofiles::macros_list,
            macrofiles::macro_save,
            macrofiles::macro_delete,
            macrofiles::aliases_save,
            macrofiles::macro_import,
            macrofiles::macro_export,
            macrofiles::macro_test,
            macrofiles::macros_starter,
            macrofiles::macros_add_starter,
            files::files_open,
            files::files_list,
            files::files_canonical,
            files::files_mkdir,
            files::files_rename,
            files::files_remove,
            files::files_close,
            files::files_upload,
            files::files_upload_pick,
            files::files_download,
            files::files_stop,
            files::files_reveal,
            localpaths::local_paths,
            localpaths::local_show,
            localpaths::local_open,
            files::files_drag_out,
            files::files_download_dir,
            files::files_choose_download_dir,
            files::files_osc7_setup,
            kairo::kairo_can_open,
            kairo::logs_open_in_kairo,
            logs::logs_hosts,
            logs::logs_sessions,
            logs::logs_recording,
            logs::logs_open_text,
            logs::logs_reveal,
            logs::logs_delete,
            tunnels::tunnels_list,
            tunnels::tunnel_save,
            tunnels::tunnel_delete,
            tunnels::tunnel_start,
            tunnels::tunnel_stop,
            tunnels::tunnels_launch,
        ])
        .build(tauri::generate_context!())
        .expect("error while building skein")
        .run(|app, event| {
            // Quitting (⌘Q, the last window closed): finish every open session's log first.
            match event {
                // Windows closing on the way out stay in windows.json, to come back.
                tauri::RunEvent::ExitRequested { .. } => {
                    app.state::<Windows>().quitting.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                tauri::RunEvent::Exit => {
                    app.state::<Sessions>().shutdown_all();
                    // Tunnels end with Skein (owner, 2026-12-13, SKEIN-23).
                    app.state::<tunnels::Tunnels>().shutdown_all();
                    app.state::<files::Files>().shutdown_all(app);
                    // Install and Restart (SKEIN-57): the new version starts, in front.
                    #[cfg(target_os = "macos")]
                    if app.state::<Windows>().restarting() {
                        windows::relaunch(app);
                    }
                }
                _ => {}
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_stays_in_the_app() {
        let ok = |s: &str| is_app_url(&tauri::Url::parse(s).unwrap());
        assert!(ok("tauri://localhost/index.html"));
        assert!(ok("http://tauri.localhost/"));
        assert!(!ok("https://example.com/"));
        assert!(!ok("file:///etc/passwd"));
    }

    #[test]
    fn version_comes_from_the_core() {
        assert_eq!(app_version(), skein::VERSION);
    }

    /// A command in generate_handler! but missing from build.rs or the capability is refused by
    /// the ACL at run time ("Command … not allowed by ACL"), which only a real window shows: TK3
    /// shipped its four Appearance commands that way. The three lists must name the same commands.
    #[test]
    fn every_command_is_declared_and_allowed() {
        use std::collections::BTreeSet;
        let lib = include_str!("lib.rs");
        let start = lib.find("generate_handler![").expect("generate_handler!") + 18;
        let end = start + lib[start..].find(']').unwrap();
        let handled: BTreeSet<String> = lib[start..end]
            .split(',')
            .map(|s| s.trim().rsplit("::").next().unwrap().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let build = include_str!("../build.rs");
        let start = build.find(".commands(&[").expect(".commands(&[") + 12;
        let end = start + build[start..].find(']').unwrap();
        let declared: BTreeSet<String> = build[start..end]
            .split(',')
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let allowed: BTreeSet<String> = cap["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str()?.strip_prefix("allow-"))
            .map(|p| p.replace('-', "_"))
            .collect();

        assert_eq!(handled, declared, "generate_handler! vs build.rs AppManifest::commands");
        assert_eq!(handled, allowed, "generate_handler! vs capabilities/default.json allow-*");
    }
}
