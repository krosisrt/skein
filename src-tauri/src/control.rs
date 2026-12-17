//! The control socket's app side (SKEIN-2; `skein::control` has the protocol). `skein list`
//! and `skein run` come in on the socket; the tabs live in the main window, so this asks it
//! (`control-list`, `control-run` events) and waits for its `control_reply`, as login prompts do.
//!
//! What is checked here, before the window sees anything: the host is an alias of the ssh
//! config (else exit 4), `--host` only with a new tab, the text is not empty. The window decides
//! the rest: a new local tab runs at once; an open tab or a remote host gets the confirmation
//! sheet, unless the host's own `run_without_asking` is set (`trusted` in the event).

use serde::Serialize;
use skein::control::{self, Request, Response, Run, Server};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::hosts::Hosts;

/// How long `skein list` waits for the window.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `skein run` waits: the sheet waits for the user, then a new tab for its prompt.
const RUN_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Control {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, Sender<Response>>>,
    server: Mutex<Option<Server>>,
}

/// What the window gets for `skein run`.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunEvent {
    id: u64,
    tab: String,
    host: Option<String>,
    cwd: Option<String>,
    enter: bool,
    text: String,
    /// Hosts whose own settings say "don't ask again"; for an open tab, its host decides.
    trusted: Vec<String>,
}

#[derive(Clone, Serialize)]
struct ListEvent {
    id: u64,
}

/// Starts the socket; without it Skein works as before, only other apps cannot reach it.
pub fn start(app: &AppHandle) {
    let handle = app.clone();
    let handler: control::Handler = Arc::new(move |req| handle_request(&handle, req));
    let path = control::socket_path();
    match Server::start(&path, handler) {
        Ok(s) => *app.state::<Control>().server.lock().unwrap() = Some(s),
        Err(e) => eprintln!("skein: the control socket {} could not be opened: {e}", path.display()),
    }
}

fn handle_request(app: &AppHandle, req: Request) -> Response {
    let hosts = app.state::<Hosts>();
    match req {
        Request::List => {
            let resp = ask_window(app, LIST_TIMEOUT, |id| app.emit_to(crate::windows::current(app).map(|w| w.label().to_string()).unwrap_or_else(|| "main".into()).as_str(), "control-list", ListEvent { id }));
            if resp.code != control::OK {
                return resp;
            }
            let tabs = resp.data.unwrap_or_else(|| serde_json::json!([]));
            Response::ok(Some(serde_json::json!({
                "version": skein::VERSION,
                "api": control::API,
                "hosts": hosts.control_hosts(),
                "tabs": tabs,
            })))
        }
        Request::Window => {
            let handle = app.clone();
            match app.run_on_main_thread(move || {
                let _ = crate::windows::window_new(handle, None);
            }) {
                Ok(()) => Response::ok(None),
                Err(e) => Response::err(control::FAILED, e.to_string()),
            }
        }
        Request::Run(run) => {
            if let Err(resp) = check_run(&run, &|alias: &str| hosts.has_alias(alias)) {
                return resp;
            }
            let trusted: Vec<String> = hosts.settings().map(|s| s.hosts.keys().filter(|a| s.runs_without_asking(a)).cloned().collect()).unwrap_or_default();
            let Run { tab, host, cwd, enter, text } = run;
            ask_window(app, RUN_TIMEOUT, |id| {
                let event = RunEvent { id, tab: tab.clone(), host: host.clone(), cwd: cwd.clone(), enter, text: text.clone(), trusted: Vec::clone(&trusted) };
                app.emit_to(crate::windows::current(app).map(|w| w.label().to_string()).unwrap_or_else(|| "main".into()).as_str(), "control-run", event)
            })
        }
    }
}

/// What is wrong with a run before the window is asked; `known` tells config aliases.
fn check_run(run: &Run, known: &dyn Fn(&str) -> bool) -> Result<(), Response> {
    if run.text.trim().is_empty() {
        return Err(Response::err(control::FAILED, "no text to run"));
    }
    if run.tab != "new" && run.host.is_some() {
        return Err(Response::err(control::FAILED, "--host goes with --tab new; an open tab is already on its host"));
    }
    if let Some(h) = &run.host {
        if !known(h) {
            return Err(Response::err(control::UNKNOWN, format!("no host '{h}' in the ssh config")));
        }
    }
    Ok(())
}

/// Sends an event with a fresh id to the window and waits for its `control_reply`.
fn ask_window(app: &AppHandle, timeout: Duration, emit: impl FnOnce(u64) -> tauri::Result<()>) -> Response {
    let state = app.state::<Control>();
    let id = state.next.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    state.pending.lock().unwrap().insert(id, tx);
    if let Err(e) = emit(id) {
        state.pending.lock().unwrap().remove(&id);
        return Response::err(control::FAILED, format!("Skein's window could not be asked: {e}"));
    }
    let reply = rx.recv_timeout(timeout);
    state.pending.lock().unwrap().remove(&id);
    reply.unwrap_or_else(|_| Response::err(control::FAILED, "Skein's window did not answer in time"))
}

/// The window's answer to a `control-list` or `control-run`.
#[tauri::command]
pub fn control_reply(state: State<'_, Control>, id: u64, code: i32, error: Option<String>, data: Option<serde_json::Value>) {
    if let Some(tx) = state.pending.lock().unwrap().remove(&id) {
        let _ = tx.send(Response { code, error, data });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tab: &str, host: Option<&str>, text: &str) -> Run {
        Run { tab: tab.into(), host: host.map(str::to_string), cwd: None, enter: true, text: text.into() }
    }

    #[test]
    fn runs_are_checked_before_the_window_is_asked() {
        let known = |a: &str| a == "gitea";
        assert!(check_run(&run("new", None, "ls"), &known).is_ok());
        assert!(check_run(&run("new", Some("gitea"), "ls"), &known).is_ok());
        assert!(check_run(&run("3", None, "ls"), &known).is_ok());
        assert_eq!(check_run(&run("new", Some("nope"), "ls"), &known).unwrap_err().code, control::UNKNOWN);
        assert_eq!(check_run(&run("3", Some("gitea"), "ls"), &known).unwrap_err().code, control::FAILED);
        assert_eq!(check_run(&run("new", None, "  \n"), &known).unwrap_err().code, control::FAILED);
    }
}
