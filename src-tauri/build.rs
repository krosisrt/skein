fn main() {
    // BUILD_NUMBER = YYYYMMDD.<commit count>, from HEAD's commit date (as Kairo): the same on
    // every machine that builds the commit. Shown in Settings › About.
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
    };
    // A shallow clone counts only the commits it has (release builds said <date>.1 until
    // SKEIN-58): its count is unknown, so 0 and a warning in the build log, never a plausible 1.
    let shallow = git(&["rev-parse", "--is-shallow-repository"]).as_deref() == Some("true");
    if shallow {
        println!("cargo:warning=a shallow clone: the build number's commit count is unknown (fetch the whole history)");
    }
    let count = if shallow { None } else { git(&["rev-list", "--count", "HEAD"]) }.unwrap_or_else(|| "0".into());
    let date = git(&["log", "-1", "--format=%cd", "--date=format:%Y%m%d"])
        .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_else(|| "00000000".into());
    println!("cargo:rustc-env=BUILD_NUMBER={date}.{count}");

    // Declaring the app's commands makes Tauri generate an `allow-<command>` permission for
    // each, and stops granting every command to every window: capabilities/*.json list
    // exactly what each window may call (as Oculus).
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&[
                "app_version",
                "about_info",
                "session_open",
                "session_write",
                "session_ack",
                "session_resize",
                "session_close",
                "log_root",
                "hosts_list",
                "host_effective",
                "host_routes",
                "host_settings",
                "host_setting_set",
                "group_setting_set",
                "rules_list",
                "rules_save",
                "host_macros",
                "session_send_secret",
                "debug_read",
                "askpass_answer",
                "askpass_waiting",
                "secrets_status",
                "secret_set",
                "secret_delete",
                "secret_exists",
                "ssh_write_status",
                "ssh_write_enable",
                "ssh_plan_add",
                "ssh_plan_edit",
                "ssh_apply",
                "ssh_plan_drop",
                "ssh_plan_write",
                "ssh_plan_put_back",
                "ssh_plan_remove",
                "conn_create",
                "conn_update",
                "conn_move",
                "conn_follow",
                "folder_create",
                "folder_rename",
                "folder_delete",
                "conn_delete",
                "conn_resolve",
                "conn_recents",
                "store_info",
                "store_sync_now",
                "store_export",
                "store_import",
                "open_settings",
                "appearance_settings",
                "defaults_setting_set",
                "app_setting_set",
                "fonts_list",
                "schemes_list",
                "scheme_save",
                "scheme_delete",
                "scheme_pick_file",
                "scheme_export",
                "themes_list",
                "theme_save",
                "theme_delete",
                "theme_pick_file",
                "theme_export",
                "control_reply",
                "pinned_set",
                "window_new",
                "window_drop_tab",
                "session_hold",
                "session_attach",
                "session_release",
                "window_sessions",
                "quit_confirm",
                "quit_app",
                "quit_cancel",
                "update_check",
                "update_install",
                "update_restart",
                "update_system",
                "macros_list",
                "macro_save",
                "macro_delete",
                "aliases_save",
                "macro_import",
                "macro_export",
                "macro_test",
                "macros_starter",
                "macros_add_starter",
                "files_open",
                "files_list",
                "files_canonical",
                "files_mkdir",
                "files_rename",
                "files_remove",
                "files_close",
                "files_upload",
                "files_upload_pick",
                "files_download",
                "files_stop",
                "files_reveal",
                "local_paths",
                "local_show",
                "local_open",
                "files_drag_out",
                "files_download_dir",
                "files_choose_download_dir",
                "files_osc7_setup",
                "kairo_can_open",
                "logs_open_in_kairo",
                "logs_hosts",
                "logs_sessions",
                "logs_recording",
                "logs_open_text",
                "logs_reveal",
                "logs_delete",
                "tunnels_list",
                "tunnel_save",
                "tunnel_delete",
                "tunnel_start",
                "tunnel_stop",
                "tunnels_launch",
            ])),
    )
    .expect("failed to run tauri-build")
}
