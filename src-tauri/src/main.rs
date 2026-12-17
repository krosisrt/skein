// Prevents an additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Run by ssh as SSH_ASKPASS (DESIGN §8): answer one prompt through the running app, no window.
    if let Some(code) = skein::askpass::helper_main() {
        std::process::exit(code);
    }
    // `skein --version` and, with SKEIN-2, `skein list` / `skein run` (cli.rs).
    if let Some(code) = skein_gui_lib::cli::main() {
        std::process::exit(code);
    }
    skein_gui_lib::run()
}
