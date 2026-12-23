//! Terminal windows (SKEIN-19, docs/windows/PLAN.md): `main`, `main-2`, `main-3`, … Each is its
//! own workspace (its panes and tabs, kept by its page under its own storage key) over the same
//! session registry, hosts and settings. The labels of the open windows are kept in
//! `windows.json` beside hosts.toml, so every window comes back at start. The shape is Kairo's
//! (oculus `src-tauri/src/windows.rs`), as the family's windows behave alike (STYLE.md, Windows).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub fn is_main(label: &str) -> bool {
    label == "main" || label.starts_with("main-")
}

/// What a window's page starts with, as `window.__SKEIN_INIT__`.
#[derive(serde::Serialize, Default)]
pub struct WindowInit {
    /// Start with a new local shell rather than the workspace saved under this label: a label is
    /// reused once its window has closed, so a new window must not inherit an old one's tabs.
    pub fresh: bool,
    /// A tab to open there (Copy to New Window; Move to New Window: a session handed over). The
    /// page defines its shape; it passes through here untouched.
    pub adopt: Option<serde_json::Value>,
    /// Run Check for Updates once the page has loaded (SKEIN-57): the menu item was chosen with no
    /// terminal window open, and an event sent now would find no page.
    pub check_updates: bool,
}

pub struct Windows {
    /// Open terminal windows, in opening order.
    labels: Mutex<Vec<String>>,
    /// Terminal windows by when they were last focused, most recent first.
    recent: Mutex<Vec<String>>,
    /// Set while the app exits, so windows closing on the way out stay for the next start.
    pub quitting: AtomicBool,
    /// Each window's connected terminals (their titles), as its page reports them: Quit asks
    /// once for all of them (step 10).
    live: Mutex<HashMap<String, Vec<String>>>,
    /// The window showing Quit's question, while it does.
    asking: Mutex<Option<String>>,
    /// This quit is a restart into an update just installed (`request_restart`, SKEIN-57).
    restart: AtomicBool,
    /// `windows.json`; None without a config folder (the windows are then not kept).
    path: Option<PathBuf>,
}

impl Windows {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut labels: Vec<String> = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();
        labels.retain(|l| is_main(l));
        labels.dedup();
        if labels.is_empty() {
            labels.push("main".into());
        }
        Windows {
            labels: Mutex::new(labels),
            recent: Mutex::default(),
            quitting: AtomicBool::new(false),
            live: Mutex::default(),
            asking: Mutex::default(),
            restart: AtomicBool::new(false),
            path,
        }
    }

    pub fn labels(&self) -> Vec<String> {
        self.labels.lock().unwrap().clone()
    }

    /// The app is exiting to restart into an update (SKEIN-57).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn restarting(&self) -> bool {
        self.restart.load(Ordering::SeqCst) && self.quitting.load(Ordering::SeqCst)
    }

    fn update(&self, f: impl FnOnce(&mut Vec<String>)) {
        let mut labels = self.labels.lock().unwrap();
        let before = labels.clone();
        f(&mut labels);
        if *labels == before {
            return;
        }
        let Some(path) = &self.path else { return };
        let tmp = path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_string(&*labels) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

/// The lowest free label: `main`, then `main-2`, `main-3`, …
fn next_label(taken: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|n| if n == 1 { "main".to_string() } else { format!("main-{n}") })
        .find(|l| !taken(l))
        .expect("an unused label")
}

fn main_windows(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows().into_values().filter(|w| is_main(w.label())).collect()
}

/// The terminal window the user is working in: the focused one, else the one focused last, else
/// any (`skein run` and `skein list` answer through it).
pub fn current(app: &AppHandle) -> Option<WebviewWindow> {
    let windows = main_windows(app);
    if let Some(w) = windows.iter().find(|w| w.is_focused().unwrap_or(false)) {
        return Some(w.clone());
    }
    let recent = app.state::<Windows>().recent.lock().unwrap().clone();
    recent
        .iter()
        .find_map(|l| windows.iter().find(|w| w.label() == l))
        .or_else(|| windows.first())
        .cloned()
}

/// Opens a new terminal window (with a tab to adopt, or a new local shell).
pub fn open_new(app: &AppHandle, adopt: Option<serde_json::Value>) -> tauri::Result<WebviewWindow> {
    let label = next_label(|l| app.get_webview_window(l).is_some());
    build(app, &label, WindowInit { fresh: true, adopt, ..Default::default() })
}

/// Skein › Check for Updates… (SKEIN-57): the window in use shows the check and its answer; with
/// none open (only Settings, say), a new one opens and checks once its page has loaded.
#[cfg(target_os = "macos")]
pub fn check_updates(app: &AppHandle) {
    match current(app) {
        Some(w) => {
            let _ = w.unminimize();
            let _ = w.set_focus();
            let _ = app.emit_to(w.label(), "menu-check-updates", ());
        }
        None => {
            let label = next_label(|l| app.get_webview_window(l).is_some());
            let init = WindowInit { fresh: true, check_updates: true, ..Default::default() };
            match build(app, &label, init) {
                Ok(w) => {
                    let _ = w.set_focus();
                }
                Err(e) => eprintln!("skein: could not open a window: {e}"),
            }
        }
    }
}

/// Creates the terminal window `label`. One bar at the top holds the title and the toolbar
/// (DESIGN §2a): on macOS the window buttons are drawn over its left end (`TitleBarStyle::
/// Overlay`, as Oculus); on Linux the system decorations are off and the bar draws its own. Its
/// size and position come back from tauri-plugin-window-state when it has been open before
/// (SKEIN-10, as Kairo); otherwise it is offset from the window in use, the way new windows
/// cascade on macOS.
pub fn build(app: &AppHandle, label: &str, init: WindowInit) -> tauri::Result<WebviewWindow> {
    let script = format!(
        "window.__SKEIN_INIT__ = {};",
        serde_json::to_string(&init).unwrap_or_else(|_| "{}".into())
    );
    let cascade = current(app).and_then(|w| {
        let scale = w.scale_factor().ok()?;
        let pos = w.outer_position().ok()?.to_logical::<f64>(scale);
        Some((pos.x + 28.0, pos.y + 28.0))
    });
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Skein")
        .inner_size(1200.0, 780.0)
        .min_inner_size(640.0, 400.0)
        .resizable(true)
        .initialization_script(&script);
    let builder = match cascade {
        Some((x, y)) => builder.position(x, y),
        None => builder.center(),
    };
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .transparent(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    let window = builder.build()?;
    crate::appearance::apply_saved_material(app, &window);
    save_geometry_on_change(&window);
    forget_when_closed(&window);
    track_focus(&window);
    app.state::<Windows>().update(|labels| {
        if !labels.iter().any(|l| l == label) {
            labels.push(label.to_string());
        }
    });
    Ok(window)
}

/// What is kept of a window between runs: everything but whether the system draws its frame. That is
/// the app's choice (`build`), and a state saved by a version whose settings window had a frame
/// would bring it back (as Kairo's, OCU-65).
pub fn saved_state() -> tauri_plugin_window_state::StateFlags {
    use tauri_plugin_window_state::StateFlags;
    StateFlags::all() & !StateFlags::DECORATIONS
}

/// tauri-plugin-window-state only writes its file on a clean exit, so a crash or a kill loses the
/// sizes. Kairo's answer (oculus windows.rs): save shortly after a move or a resize, one write for
/// the flood of events a drag makes.
fn save_geometry_on_change(window: &WebviewWindow) {
    use std::sync::Arc;
    use tauri_plugin_window_state::AppHandleExt;

    let handle = window.app_handle().clone();
    let pending = Arc::new(AtomicBool::new(false));
    window.on_window_event(move |event| {
        if !matches!(event, tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)) {
            return;
        }
        if pending.swap(true, Ordering::SeqCst) {
            return; // a write is already planned
        }
        let handle = handle.clone();
        let pending = pending.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            pending.store(false, Ordering::SeqCst);
            // On the main thread: save_window_state holds the plugin's lock while it reads the
            // windows' frames, which the main thread answers; from a worker it deadlocks (Kairo).
            let inner = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                let _ = inner.save_window_state(saved_state());
            });
        });
    });
}

/// A window closed by the user leaves the list; one closed while the app quits stays, to come
/// back at the next start.
fn forget_when_closed(window: &WebviewWindow) {
    let handle = window.app_handle().clone();
    let label = window.label().to_string();
    window.on_window_event(move |event| {
        if !matches!(event, tauri::WindowEvent::Destroyed) {
            return;
        }
        let windows = handle.state::<Windows>();
        windows.live.lock().unwrap().remove(&label);
        let others = main_windows(&handle).iter().any(|w| w.label() != label);
        if others && !windows.quitting.load(Ordering::SeqCst) {
            windows.update(|labels| labels.retain(|l| *l != label));
        }
    });
}

fn track_focus(window: &WebviewWindow) {
    let handle = window.app_handle().clone();
    let label = window.label().to_string();
    window.on_window_event(move |event| {
        let windows = handle.state::<Windows>();
        let mut recent = windows.recent.lock().unwrap();
        match event {
            tauri::WindowEvent::Focused(true) => {
                recent.retain(|l| *l != label);
                recent.insert(0, label.clone());
            }
            tauri::WindowEvent::Destroyed => recent.retain(|l| *l != label),
            _ => {}
        }
    });
}

/// ⌘N, ⌘⇧N, File › New Window, the Dock's and the launcher's New Window, a tab's Copy or Move to
/// New Window: a new window, focused. Returns its label.
#[tauri::command]
pub fn window_new(app: AppHandle, adopt: Option<serde_json::Value>) -> Result<String, String> {
    let w = open_new(&app, adopt).map_err(|e| e.to_string())?;
    let _ = w.set_focus();
    Ok(w.label().to_string())
}

// ---------- Quit (step 10) ----------
// Closing one window asks about its own terminals (its page does). Quit asks once for all the
// windows: each page reports its connected terminals here as they change, and the question is
// shown in the current window. On macOS every way of quitting (the app menu's Quit, the Dock
// tile's Quit, logging out) reaches `request_quit` through the app delegate (dock.rs). Linux
// has no Quit: the app ends when its last window closes, and that window asks.

/// A window's page reports its connected terminals (their titles).
#[tauri::command]
pub fn window_sessions(window: WebviewWindow, titles: Vec<String>) {
    if is_main(window.label()) {
        window.state::<Windows>().live.lock().unwrap().insert(window.label().to_string(), titles);
    }
}

/// What Quit asks about: every connected terminal, window by window in opening order; None
/// when there are fewer than two (as for closing one window).
fn quit_question(labels: &[String], live: &HashMap<String, Vec<String>>) -> Option<Vec<String>> {
    let titles: Vec<String> = labels.iter().filter_map(|l| live.get(l)).flatten().cloned().collect();
    (titles.len() >= 2).then_some(titles)
}

/// Quit was asked for: true when the app may quit now. Otherwise the current window asks
/// (`quit-requested`, with the terminals' titles; `restart-requested` for a restart into an
/// update) and its page answers `quit_confirm` or `quit_cancel`; asked again meanwhile, that
/// window comes forward again.
pub fn request_quit(app: &AppHandle) -> bool {
    let windows = app.state::<Windows>();
    if windows.quitting.load(Ordering::SeqCst) {
        return true;
    }
    let question = quit_question(&windows.labels(), &windows.live.lock().unwrap());
    let Some(titles) = question else {
        windows.quitting.store(true, Ordering::SeqCst);
        return true;
    };
    let mut asking = windows.asking.lock().unwrap();
    let target = asking.as_deref().and_then(|l| app.get_webview_window(l));
    let (window, ask) = match target {
        Some(w) => (w, false),
        None => match current(app) {
            Some(w) => (w, true),
            None => {
                windows.quitting.store(true, Ordering::SeqCst);
                return true;
            }
        },
    };
    let _ = window.unminimize();
    let _ = window.set_focus();
    if ask {
        let event = if windows.restart.load(Ordering::SeqCst) { "restart-requested" } else { "quit-requested" };
        if app.emit_to(window.label(), event, titles).is_err() {
            windows.quitting.store(true, Ordering::SeqCst);
            return true;
        }
        *asking = Some(window.label().to_string());
    }
    false
}

/// Restart into an update just installed (updates.rs, SKEIN-57): asked as Quit asks, once for
/// every window's connected terminals; with nothing to ask, or once the answer is yes, the new
/// version starts. Cancelled, every window hears `restart-cancelled`.
pub fn request_restart(app: &AppHandle) {
    app.state::<Windows>().restart.store(true, Ordering::SeqCst);
    if request_quit(app) {
        restart_now(app);
    }
}

/// Exits, and the exit starts the app again: the exit events run first (the sessions' logs are
/// finished, the window-state plugin saves). macOS: `relaunch`, from lib.rs's RunEvent::Exit.
fn restart_now(app: &AppHandle) {
    app.state::<Windows>().quitting.store(true, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    app.exit(0);
    #[cfg(not(target_os = "macos"))]
    app.request_restart();
}

/// macOS: start Skein again, in front, as this one exits to restart into an update (SKEIN-57).
/// Tauri's own restart (2.12.7) runs `open -n -g`, which left the new Skein behind the other apps
/// (the Mac test, 2026-12-18), although the user had just chosen Install and Restart. `open`
/// passes this process's environment and arguments on. Not in a bundle (a dev build): Tauri's.
#[cfg(target_os = "macos")]
pub fn relaunch(app: &AppHandle) {
    if let Some(bundle) = std::env::current_exe().ok().and_then(|exe| app_bundle(&exe)) {
        let started = std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&bundle)
            .arg("--args")
            .args(std::env::args_os().skip(1))
            .stdin(std::process::Stdio::null())
            .output();
        match started {
            Ok(o) if o.status.success() => return,
            Ok(o) => eprintln!("skein: could not start again: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => eprintln!("skein: could not start again: {e}"),
        }
    }
    tauri::process::restart(&app.env());
}

/// The `….app` that holds the binary `exe` (`….app/Contents/MacOS/<binary>`); None outside one.
#[cfg(any(target_os = "macos", test))]
fn app_bundle(exe: &std::path::Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    if macos.file_name()? != "MacOS" || contents.file_name()? != "Contents" {
        return None;
    }
    contents.parent().map(std::path::Path::to_path_buf)
}

/// Quit chosen in the page's menu (Linux, SKEIN-63): asked once for every window's connected
/// terminals, as the menu bar's Quit is on macOS; with nothing to ask, it exits.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    if request_quit(&app) {
        app.exit(0);
    }
}

/// The question was answered Quit (or Restart): end every session and exit, or restart into the
/// update just installed.
#[tauri::command]
pub fn quit_confirm(app: AppHandle) {
    let windows = app.state::<Windows>();
    *windows.asking.lock().unwrap() = None;
    if windows.restart.load(Ordering::SeqCst) {
        restart_now(&app);
        return;
    }
    windows.quitting.store(true, Ordering::SeqCst);
    app.exit(0);
}

/// The question was answered Cancel: nothing quits. A restart into an update is put off: the
/// update is installed already, and starts the next time Skein opens.
#[tauri::command]
pub fn quit_cancel(app: AppHandle) {
    let windows = app.state::<Windows>();
    *windows.asking.lock().unwrap() = None;
    if windows.restart.swap(false, Ordering::SeqCst) {
        let _ = app.emit("restart-cancelled", ());
    }
}

// ---------- A tab dropped outside its window (Kairo's, the same family behaviour) ----------
// The page reports where the pointer let go, in its own (client) coordinates. The screen point
// is worked out here from the window's own position rather than taken from the page's
// `screenX`, which WebKitGTK does not get right. Everything is in logical points, each window
// converted with its own scale. On Wayland a window does not know where it is: every position
// reads 0, so a drop there opens a window at the usual place and never finds another one.

/// A terminal window's frame on screen, in logical points.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub label: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// The window under `(x, y)`: of the frames that hold it, the one focused most recently (the one
/// on top); a window never focused comes after those that were.
pub fn window_at(frames: &[Frame], recent: &[String], x: f64, y: f64) -> Option<String> {
    frames
        .iter()
        .filter(|f| f.holds(x, y))
        .min_by_key(|f| recent.iter().position(|l| *l == f.label).unwrap_or(usize::MAX))
        .map(|f| f.label.clone())
}

#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DropOutcome {
    /// Into another open window, which places it where the pointer is.
    Moved,
    /// Into a new window opened at the pointer.
    Opened,
}

/// What a window hears when a tab is dropped on it from another: the tab, and the point in its
/// own client coordinates.
#[derive(serde::Serialize, Clone)]
struct ReceivedTab {
    adopt: serde_json::Value,
    x: f64,
    y: f64,
}

fn frame_of(w: &WebviewWindow, inner: bool) -> Option<Frame> {
    let scale = w.scale_factor().ok()?;
    let (pos, size) = if inner {
        (w.inner_position().ok()?, w.inner_size().ok()?)
    } else {
        (w.outer_position().ok()?, w.outer_size().ok()?)
    };
    let pos = pos.to_logical::<f64>(scale);
    let size = size.to_logical::<f64>(scale);
    Some(Frame { label: w.label().to_string(), x: pos.x, y: pos.y, width: size.width, height: size.height })
}

/// A tab of the calling window was let go at `(x, y)`, outside its page. Over another terminal
/// window it moves there; anywhere else it opens in a new window under the pointer.
#[tauri::command]
pub fn window_drop_tab(app: AppHandle, window: WebviewWindow, adopt: serde_json::Value, x: f64, y: f64) -> Result<DropOutcome, String> {
    let page = frame_of(&window, true).ok_or("the window's position is unknown")?;
    let (sx, sy) = (page.x + x, page.y + y);
    let others: Vec<(Frame, WebviewWindow)> = main_windows(&app)
        .into_iter()
        .filter(|w| w.label() != window.label())
        .filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .filter_map(|w| Some((frame_of(&w, false)?, w)))
        .collect();
    let frames: Vec<Frame> = others.iter().map(|(f, _)| f.clone()).collect();
    let recent = app.state::<Windows>().recent.lock().unwrap().clone();
    if let Some(label) = window_at(&frames, &recent, sx, sy) {
        let target = others.into_iter().find(|(f, _)| f.label == label).map(|(_, w)| w).ok_or("window gone")?;
        let inner = frame_of(&target, true).ok_or("the window's position is unknown")?;
        let _ = target.set_focus();
        app.emit_to(target.label(), "tab-received", ReceivedTab { adopt, x: sx - inner.x, y: sy - inner.y })
            .map_err(|e| e.to_string())?;
        return Ok(DropOutcome::Moved);
    }
    let w = open_new(&app, Some(adopt)).map_err(|e| e.to_string())?;
    // The pointer lands on the new window's title bar, near its left end.
    let _ = w.set_position(tauri::LogicalPosition::new(sx - 120.0, sy - 14.0));
    let _ = w.set_focus();
    Ok(DropOutcome::Opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_main_then_numbered_and_reused() {
        assert_eq!(next_label(|_| false), "main");
        assert_eq!(next_label(|l| l == "main"), "main-2");
        assert_eq!(next_label(|l| l == "main" || l == "main-2"), "main-3");
        assert_eq!(next_label(|l| l == "main-2"), "main");
        assert!(is_main("main-7") && !is_main("settings"));
    }

    #[test]
    fn the_open_windows_are_kept_and_read_back() {
        let dir = std::env::temp_dir().join(format!("skein-windows-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("windows.json");
        let w = Windows::load(Some(path.clone()));
        assert_eq!(w.labels(), vec!["main"]);
        w.update(|l| l.push("main-2".into()));
        let again = Windows::load(Some(path.clone()));
        assert_eq!(again.labels(), vec!["main", "main-2"]);
        std::fs::write(&path, r#"["settings", "main-3", "main-3"]"#).unwrap();
        assert_eq!(Windows::load(Some(path)).labels(), vec!["main-3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_bundle_of_the_running_binary() {
        let b = |s: &str| app_bundle(std::path::Path::new(s)).map(|p| p.display().to_string());
        assert_eq!(b("/Applications/Skein.app/Contents/MacOS/skein").as_deref(), Some("/Applications/Skein.app"));
        assert_eq!(b("/tmp/x/Skein Test.app/Contents/MacOS/skein").as_deref(), Some("/tmp/x/Skein Test.app"));
        assert_eq!(b("/home/me/skein/target/debug/skein"), None);
        assert_eq!(b("skein"), None);
    }

    #[test]
    fn quit_asks_once_about_every_window_s_terminals() {
        let labels: Vec<String> = ["main", "main-2", "main-3"].map(String::from).to_vec();
        let mut live = HashMap::new();
        live.insert("main-2".to_string(), vec!["prod".to_string()]);
        // One terminal in all: Quit does not ask, as closing a window with one does not.
        assert_eq!(quit_question(&labels, &live), None);
        live.insert("main".to_string(), vec!["zsh".to_string()]);
        live.insert("main-3".to_string(), vec![]);
        // A window that has closed no longer counts (its entry is gone, its label too).
        live.insert("main-9".to_string(), vec!["gone".to_string()]);
        assert_eq!(quit_question(&labels, &live), Some(vec!["zsh".to_string(), "prod".to_string()]));
    }

    #[test]
    fn a_drop_lands_on_the_window_on_top() {
        let f = |label: &str, x: f64| Frame { label: label.into(), x, y: 0.0, width: 100.0, height: 100.0 };
        let frames = [f("main", 0.0), f("main-2", 50.0)];
        let recent = vec!["main-2".to_string(), "main".to_string()];
        assert_eq!(window_at(&frames, &recent, 60.0, 10.0).as_deref(), Some("main-2"));
        assert_eq!(window_at(&frames, &recent, 10.0, 10.0).as_deref(), Some("main"));
        assert_eq!(window_at(&frames, &recent, 500.0, 10.0), None);
    }
}
