//! The session registry and its commands (DESIGN §3). Output reaches the UI through one raw
//! `ipc::Channel` per session (an `ArrayBuffer` in JS); the end comes through a second, JSON
//! channel. The log is written by the core before the UI sees a byte.

use serde::{Deserialize, Serialize};
use skein::logging::debug::{self, DebugFile};
use skein::logging::{LogConfig, LogMeta, SessionLog};
use crate::hosts::Hosts;
use crate::prompts::Prompts;
use skein::secrets::{Keychain, Store};
use skein::pty::{Event, Exit, Session, Size, Spec, Target};
use skein::sshconfig::effective;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::State;

/// Where a session's output and events go: the channels of the window showing it. While the
/// session moves to another window (SKEIN-19, Move to New Window or a dragged tab) they are held
/// here, then sent on to that window's channels. The held output stays small: with nothing
/// acknowledged, flow control stops the reader (skein::pty).
struct Sink {
    output: Channel<InvokeResponseBody>,
    events: Channel<SessionEvent>,
    held: Option<(Vec<u8>, Vec<SessionEvent>)>,
}

impl Sink {
    fn send(&mut self, ev: Event) {
        let event = match ev {
            Event::Output(bytes) => {
                match &mut self.held {
                    Some((held, _)) => held.extend_from_slice(&bytes),
                    None => {
                        let _ = self.output.send(InvokeResponseBody::Raw(bytes));
                    }
                }
                return;
            }
            Event::LogPart(p) => SessionEvent::Log { path: p.display().to_string() },
            Event::LogFailed(message) => SessionEvent::LogError { message },
            Event::Exit(x) => SessionEvent::Exit(x),
        };
        match &mut self.held {
            Some((_, events)) => events.push(event),
            None => {
                let _ = self.events.send(event);
            }
        }
    }

    /// Sends what was held to the channels now set, and stops holding.
    fn flush(&mut self) {
        if let Some((bytes, events)) = self.held.take() {
            if !bytes.is_empty() {
                let _ = self.output.send(InvokeResponseBody::Raw(bytes));
            }
            for e in events {
                let _ = self.events.send(e);
            }
        }
    }
}

#[derive(Default)]
pub struct Sessions {
    next: AtomicU32,
    map: Mutex<HashMap<u32, Arc<Session>>>,
    /// Each session's channels (SKEIN-19: a session can move to another window).
    sinks: Mutex<HashMap<u32, Arc<Mutex<Sink>>>>,
    /// The askpass environment of sessions that use skein's prompts, to forget their token.
    askpass_env: Mutex<HashMap<u32, Vec<(String, String)>>>,
    /// Debug connections' files (SKEIN-17), read by the panel under the terminal.
    debug: Mutex<HashMap<u32, DebugFile>>,
    /// Each ssh session's row in the store's history (SKEIN-40), closed with it.
    history: Mutex<HashMap<u32, i64>>,
    /// None when no data folder could be found: sessions then run unlogged and say so.
    pub log_cfg: Option<LogConfig>,
}

impl Sessions {
    pub fn new(log_cfg: Option<LogConfig>) -> Self {
        Self {
            next: AtomicU32::new(1),
            map: Mutex::default(),
            sinks: Mutex::default(),
            askpass_env: Mutex::default(),
            debug: Mutex::default(),
            history: Mutex::default(),
            log_cfg,
        }
    }

    pub fn get(&self, id: u32) -> Result<Arc<Session>, String> {
        self.map.lock().unwrap().get(&id).cloned().ok_or_else(|| format!("no session {id}"))
    }

    /// The app is quitting: end every session and finish its log now.
    pub fn shutdown_all(&self) {
        let sessions: Vec<_> = self.map.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in sessions {
            s.shutdown();
        }
    }

    /// The log files of sessions still open (kept by retention).
    pub fn open_log_files(&self) -> Vec<std::path::PathBuf> {
        let map = self.map.lock().unwrap();
        let mut files: Vec<_> = map.values().filter_map(|s| s.log_paths()).flat_map(|(t, c)| [t, c]).collect();
        files.extend(self.debug.lock().unwrap().values().map(|d| d.path().to_path_buf()));
        files
    }
}

/// What to open: a local shell, or ssh to what was typed (an alias or `user@host:port`).
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum OpenRequest {
    /// `cwd`: where the shell starts (`skein run --cwd`, SKEIN-2); home when unset or not a folder.
    /// `profile`: a local shell profile or a command of the store (SKEIN-46), by name.
    Local {
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        profile: Option<String>,
    },
    /// `debug`: 1 to 3 connects in debug mode (SKEIN-17: ssh's `-v`…, a connection of its
    /// own, the output in its own file); 0 or absent, a plain connection.
    Ssh {
        target: String,
        #[serde(default)]
        debug: u8,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    id: u32,
    /// The tab's label.
    title: String,
    /// The text log, or None when unlogged.
    log_path: Option<String>,
    /// Why there is no log, when there isn't one.
    log_error: Option<String>,
    /// The remote user (`ssh -G`), or the local one: a macro's `{{user}}`.
    user: String,
    /// A debug connection's file (SKEIN-17), read with `debug_read`.
    debug_path: Option<String>,
    /// The jump hosts on the way, you first (SKEIN-26); empty for a direct host or a local shell.
    route: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SessionEvent {
    Exit(Exit),
    /// The log moved on to a new part (size limit): the status bar shows this path now.
    Log { path: String },
    /// The log could not be written: the tab shows it is no longer logged.
    LogError { message: String },
}

// A Tauri command's arguments are the IPC call's fields; a struct would only rename them.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn session_open(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    hosts: State<'_, Hosts>,
    prompts: State<'_, Prompts>,
    request: OpenRequest,
    tab: String,
    cols: u16,
    rows: u16,
    output: Channel<InvokeResponseBody>,
    events: Channel<SessionEvent>,
) -> Result<SessionInfo, String> {
    // Per-host settings (DESIGN §6): logging on or off, extra -o options.
    let settings = hosts.settings().unwrap_or_default();
    let mut askpass_env = Vec::new();
    let mut debug_level = 0u8;
    let mut route: Vec<String> = Vec::new();
    let (mut spec, host, title, user_host) = match &request {
        // A local shell profile or a command (SKEIN-46): as its fields say, logged under its name.
        OpenRequest::Local { profile: Some(name), .. } if !name.is_empty() => {
            let (spec, c) = hosts.spec_for(name)?;
            let title = c.title.clone().unwrap_or_else(|| c.name.clone());
            (spec, c.name, title, None)
        }
        // A mosh host (SKEIN-46): mosh with its fields through --ssh; ssh -G with the same says
        // who and where, as for ssh.
        OpenRequest::Ssh { target, .. } if is_mosh(&hosts, target) => {
            let t = Target::parse(target)?;
            let (spec, _) = hosts.spec_for(&t.host)?;
            let resolved_g = effective::resolve_with(&t.host, &hosts.run_options(&t.host)).ok();
            let user_host = resolved_g.as_ref().and_then(|e| e.user_host());
            route = resolved_g.map(|e| effective::chain_from(&e, &effective::resolve).labels()).unwrap_or_default();
            (spec, t.host.clone(), t.label(), user_host)
        }
        OpenRequest::Local { cwd, .. } => {
            let mut spec = Spec::local_shell();
            if let Some(dir) = cwd.as_deref().map(std::path::PathBuf::from).filter(|d| d.is_dir()) {
                spec.cwd = Some(dir);
            }
            (spec, "local".to_string(), shell_name(), None)
        }
        OpenRequest::Ssh { target, debug } => {
            let t = Target::parse(target)?;
            debug_level = (*debug).min(3);
            let resolved = hosts.resolve(&settings, &t.host);
            // A host Skein runs itself (SKEIN-40, skein::connect): its fields first, so they win.
            let own = hosts.run_options(target);
            let mut options: Vec<(String, String)> = own.clone();
            let extra: Vec<(String, String)> = resolved
                .iter()
                .find(|r| r.key == "ssh_options")
                .and_then(|r| r.value.as_object())
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default();
            options.extend(extra);
            // Keep-alive (DESIGN §6), unless the host's own ssh options set it.
            if let Some(n) = resolved.iter().find(|r| r.key == "keepalive").and_then(|r| r.value.as_u64()) {
                if n > 0 && !options.iter().any(|(k, _)| k.eq_ignore_ascii_case("ServerAliveInterval")) {
                    options.push(("ServerAliveInterval".into(), n.to_string()));
                }
            }
            // Debug mode opens a connection of its own (debug::ssh_args); the first -o given wins
            // in ssh, so the host's own sharing options must not come before it.
            if debug_level > 0 {
                options.retain(|(k, _)| !k.eq_ignore_ascii_case("ControlMaster") && !k.eq_ignore_ascii_case("ControlPath"));
            }
            // user@hostname for the log header; a failure here is not a reason not to connect.
            let resolved_g = effective::resolve_with(target, &own).ok();
            let user_host = resolved_g.as_ref().and_then(|e| e.user_host());
            // The way there (SKEIN-26): the tab's tooltip and the status bar show it.
            route = resolved_g.map(|e| effective::chain_from(&e, &effective::resolve).labels()).unwrap_or_default();
            let mut spec = Spec::ssh_with(&t, &options)?;
            // Login prompts in skein's dialog, or answered from the keychain (DESIGN §8).
            let value = |k: &str| resolved.iter().find(|r| r.key == k).and_then(|r| r.value.as_str().map(str::to_string));
            let secret = value("login_secret").filter(|s| !s.is_empty());
            if secret.is_some() || value("prompts").as_deref() == Some("dialog") {
                // Without the socket the prompts stay in the terminal, as plain ssh.
                match prompts.env_for(&t.host, secret, window.label()) {
                    Ok(env) => {
                        askpass_env = env;
                        spec.env.extend(askpass_env.iter().cloned());
                    }
                    Err(e) => eprintln!("skein: prompts stay in the terminal: {e}"),
                }
            }
            (spec, t.host.clone(), t.label(), user_host)
        }
    };
    let log_on = hosts
        .resolve(&settings, &host)
        .iter()
        .find(|r| r.key == "log")
        .and_then(|r| r.value.as_bool())
        .unwrap_or(true);
    let tab = if tab.trim().is_empty() { title.clone() } else { tab };
    let user = match &user_host {
        Some(uh) => uh.split('@').next().unwrap_or_default().to_string(),
        None => std::env::var("USER").unwrap_or_default(),
    };
    let size = Size { cols, rows };
    let (debug_host, debug_tab) = (host.clone(), tab.clone());

    let (log, log_error) = match &state.log_cfg {
        _ if !log_on => (None, Some("logging is off for this host (settings)".to_string())),
        Some(cfg) => {
            let meta = LogMeta { host, tab, user_host, cols, rows };
            match SessionLog::create(cfg.clone(), meta) {
                Ok(l) => (Some(l), None),
                Err(e) => (None, Some(format!("could not create the log: {e}"))),
            }
        }
        None => (None, Some("no data folder for logs".to_string())),
    };

    // Debug mode (SKEIN-17): the file beside the session's logs, Skein's own lines first, then
    // ssh's (-E), and how it ended.
    let debug_file = match (&request, debug_level) {
        (OpenRequest::Ssh { target, .. }, 1..) => {
            let root = state.log_cfg.as_ref().map(|c| c.root.clone()).ok_or("debug mode needs the logs folder, and there is none")?;
            let path = debug::path_for(&root, &debug_host, &debug_tab, log.as_ref().map(|l| l.paths().0));
            let file = DebugFile::create(path).map_err(|e| format!("could not create the debug file: {e}"))?;
            spec.insert_before_destination(debug::ssh_args(debug_level, file.path()));
            let _ = file.note(&debug::header(env!("CARGO_PKG_VERSION"), target, debug_level));
            let _ = file.note(&match effective::raw_with(target, &hosts.run_options(target)) {
                Ok(g) => g.lines().map(|l| format!("ssh -G: {l}")).collect::<Vec<_>>().join("\n"),
                Err(e) => format!("ssh -G failed: {e}"),
            });
            let _ = file.note(&format!("command: {}", debug::command_line(&spec.program, &spec.args)));
            if !askpass_env.is_empty() {
                prompts.note_to(&askpass_env, file.clone());
            }
            Some(file)
        }
        _ => None,
    };

    let sink = Arc::new(Mutex::new(Sink { output, events, held: None }));
    let to = sink.clone();
    let noted = debug_file.clone();
    let session = Session::spawn(&spec, size, log, move |ev| {
        if let (Some(d), Event::Exit(x)) = (&noted, &ev) {
            let _ = d.note(&debug::exit_note(x.code, x.signal.as_deref()));
        }
        to.lock().unwrap().send(ev)
    })
    .map_err(|e| {
        prompts.forget(&askpass_env);
        format!("could not start {}: {e}", spec.program)
    })?;

    let log_path = session.log_paths().map(|(t, _)| t.display().to_string());
    let id = state.next.fetch_add(1, Ordering::Relaxed);
    // History (D7: which host, when; never output or keystrokes): Quick connect's recents.
    let opened = match &request {
        OpenRequest::Ssh { target, .. } => Some(target.as_str()),
        OpenRequest::Local { profile: Some(p), .. } if !p.is_empty() => Some(p.as_str()),
        OpenRequest::Local { .. } => None,
    };
    if let Some(row) = opened.and_then(|t| hosts.record_open(t)) {
        state.history.lock().unwrap().insert(id, row);
    }
    state.map.lock().unwrap().insert(id, Arc::new(session));
    state.sinks.lock().unwrap().insert(id, sink);
    if !askpass_env.is_empty() {
        state.askpass_env.lock().unwrap().insert(id, askpass_env);
    }
    let debug_path = debug_file.as_ref().map(|d| d.path().display().to_string());
    if let Some(d) = debug_file {
        state.debug.lock().unwrap().insert(id, d);
    }
    Ok(SessionInfo { id, title, log_path, log_error, user, debug_path, route })
}

/// Input from the terminal: keystrokes, paste. Never logged (D7).
#[tauri::command]
pub fn session_write(state: State<'_, Sessions>, id: u32, data: String) -> Result<(), String> {
    state.get(id)?.write(data.as_bytes()).map_err(|e| e.to_string())
}

/// Output processed by xterm.js (flow control: skein::pty module docs).
#[tauri::command]
pub fn session_ack(state: State<'_, Sessions>, id: u32, bytes: u64) {
    if let Ok(s) = state.get(id) {
        s.ack(bytes);
    }
}

#[tauri::command]
pub fn session_resize(state: State<'_, Sessions>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    state.get(id)?.resize(Size { cols, rows }).map_err(|e| e.to_string())
}

/// Closes a tab's session: ends the program if it still runs, and forgets it.
#[tauri::command]
pub fn session_close(state: State<'_, Sessions>, prompts: State<'_, Prompts>, hosts: State<'_, Hosts>, id: u32) {
    if let Some(s) = state.map.lock().unwrap().remove(&id) {
        s.kill();
    }
    if let Some(row) = state.history.lock().unwrap().remove(&id) {
        hosts.record_close(row);
    }
    state.sinks.lock().unwrap().remove(&id);
    state.debug.lock().unwrap().remove(&id);
    if let Some(env) = state.askpass_env.lock().unwrap().remove(&id) {
        prompts.forget(&env);
    }
}

fn sink(state: &Sessions, id: u32) -> Result<Arc<Mutex<Sink>>, String> {
    state.sinks.lock().unwrap().get(&id).cloned().ok_or_else(|| format!("no session {id}"))
}

/// A session is moving to another window (SKEIN-19): its output waits until that window
/// attaches (or the move is called off).
#[tauri::command]
pub fn session_hold(state: State<'_, Sessions>, id: u32) -> Result<(), String> {
    let s = sink(&state, id)?;
    let mut s = s.lock().unwrap();
    if s.held.is_none() {
        s.held = Some((Vec::new(), Vec::new()));
    }
    Ok(())
}

/// A window takes a session over: its channels from now on, after what was held meanwhile.
#[tauri::command]
pub fn session_attach(
    state: State<'_, Sessions>,
    id: u32,
    output: Channel<InvokeResponseBody>,
    events: Channel<SessionEvent>,
) -> Result<(), String> {
    let s = sink(&state, id)?;
    let mut s = s.lock().unwrap();
    s.output = output;
    s.events = events;
    s.flush();
    Ok(())
}

/// The move was called off (the new window never attached): the old window gets it all back.
#[tauri::command]
pub fn session_release(state: State<'_, Sessions>, id: u32) -> Result<(), String> {
    sink(&state, id)?.lock().unwrap().flush();
    Ok(())
}

/// A macro's `{{secret:name}}` (DESIGN §8): from the keychain straight to the session; the UI
/// never sees it, and logs hold output only.
#[tauri::command]
pub fn session_send_secret(state: State<'_, Sessions>, id: u32, name: String) -> Result<(), String> {
    let session = state.get(id)?;
    let value = Keychain.get(&name)?.ok_or_else(|| format!("no secret named {name:?} in the keychain"))?;
    session.write(value.as_bytes()).map_err(|e| e.to_string())
}

/// New lines of a debug connection's file (SKEIN-17), from byte `from`; the panel asks again
/// with `next`. From 0, a long file gives its end. By path, not by session: the panel reads
/// the last lines after the session has closed, and across a reconnect (a new file). Only a
/// debug file inside the logs folder is read.
#[derive(Serialize)]
pub struct DebugRead {
    lines: Vec<String>,
    next: u64,
}

#[tauri::command]
pub fn debug_read(state: State<'_, Sessions>, path: String, from: u64) -> Result<DebugRead, String> {
    let root = state.log_cfg.as_ref().ok_or("no logs folder")?.root.canonicalize().map_err(|e| e.to_string())?;
    let file = std::path::Path::new(&path).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(&root) || !file.to_string_lossy().ends_with(debug::SUFFIX) {
        return Err("not a debug file of Skein's".into());
    }
    let (lines, next) = debug::read_lines(&file, from).map_err(|e| e.to_string())?;
    Ok(DebugRead { lines, next })
}

/// The folder holding the logs, for the status bar.
#[tauri::command]
pub fn log_root(state: State<'_, Sessions>) -> Option<String> {
    state.log_cfg.as_ref().map(|c| c.root.display().to_string())
}

/// Whether `target` names a mosh host of the store (SKEIN-46).
fn is_mosh(hosts: &Hosts, target: &str) -> bool {
    Target::parse(target).ok().and_then(|t| hosts.connection(&t.host)).is_some_and(|c| c.kind == "mosh")
}

fn shell_name() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|s| s.rsplit('/').next().map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "sh".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect() -> (Channel<InvokeResponseBody>, Arc<Mutex<Vec<u8>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let ch = Channel::new(move |body| {
            if let InvokeResponseBody::Raw(bytes) = body {
                g.lock().unwrap().extend(bytes);
            }
            Ok(())
        });
        (ch, got)
    }

    /// SKEIN-19: a session moving to another window loses nothing and sends nothing twice.
    #[test]
    fn a_held_session_sends_what_it_held_to_the_window_that_takes_it() {
        let (old, old_got) = collect();
        let mut sink = Sink { output: old, events: Channel::new(|_| Ok(())), held: None };
        sink.send(Event::Output(b"before ".to_vec()));
        sink.held = Some((Vec::new(), Vec::new()));
        sink.send(Event::Output(b"while ".to_vec()));
        let (new, new_got) = collect();
        sink.output = new;
        sink.flush();
        sink.send(Event::Output(b"after".to_vec()));
        assert_eq!(&*old_got.lock().unwrap(), b"before ");
        assert_eq!(&*new_got.lock().unwrap(), b"while after");
    }

    #[test]
    fn a_move_called_off_gives_the_old_window_everything_back() {
        let (old, old_got) = collect();
        let mut sink = Sink { output: old, events: Channel::new(|_| Ok(())), held: Some((Vec::new(), Vec::new())) };
        sink.send(Event::Output(b"kept".to_vec()));
        assert!(old_got.lock().unwrap().is_empty());
        sink.flush();
        assert_eq!(&*old_got.lock().unwrap(), b"kept");
    }
}
