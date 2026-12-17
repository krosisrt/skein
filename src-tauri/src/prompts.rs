//! Login prompts and stored secrets (DESIGN §8): the askpass server, the dialog's round trip,
//! and the keychain commands. See `skein::askpass` for the helper and the socket.
//!
//! An ssh session gets askpass only when its host has a `login_secret` or `prompts = "dialog"`;
//! otherwise prompts stay in the terminal, as plain ssh shows them.
//!
//! Answers:
//! - a password or passphrase prompt, for a host with a stored secret: from the keychain, once
//!   per connection (a second prompt means it was wrong: the dialog asks);
//! - a host-key question, a confirmation and anything else: always the dialog;
//! - a notice (`SSH_ASKPASS_PROMPT=none`): nothing to answer.

use serde::Serialize;
use skein::askpass::{self, Kind, Request, Server, Source};
use skein::secrets::{Keychain, Store};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

/// How long a dialog waits for the user before ssh is told there is no answer.
const DIALOG_TIMEOUT: Duration = Duration::from_secs(300);

struct Ctx {
    alias: String,
    secret: Option<String>,
    /// The window whose tab opened the session: its prompts are asked there (SKEIN-19).
    window: String,
    /// The stored secret was sent once on this connection.
    used: bool,
    /// Nobody is there to ask (a keep-up tunnel's new try, SKEIN-29): the keychain still answers
    /// once, a prompt that would open the dialog gets no answer.
    quiet: bool,
    /// A debug connection's file (SKEIN-17): each prompt's wording and where it was answered
    /// are noted there, never the answer.
    debug: Option<skein::logging::debug::DebugFile>,
}

pub struct Reply {
    answer: String,
    remember: bool,
}

#[derive(Default)]
pub struct Prompts {
    server: Mutex<Option<Server>>,
    /// Why askpass or the keychain cannot be used, if so.
    pub server_error: Mutex<Option<String>>,
    keychain_error: Mutex<Option<String>>,
    sessions: Mutex<HashMap<String, Ctx>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    /// The questions not answered yet, with the window each was sent to: a window that starts
    /// listening late (a Files tab restored in front asks as the page loads) fetches them.
    waiting: Mutex<HashMap<u64, (String, PromptEvent)>>,
    next: AtomicU64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptEvent {
    id: u64,
    /// What asks, before the host in the dialog's title: "ssh", "ftp" or "ftps".
    via: &'static str,
    alias: String,
    prompt: String,
    kind: Kind,
    /// "Remember in keychain" is offered.
    can_remember: bool,
}

/// Starts the askpass server; prompts reach the window as `askpass-prompt` events.
pub fn start(app: &AppHandle) {
    let state = app.state::<Prompts>();
    *state.keychain_error.lock().unwrap() = Keychain.available().err();
    let handle = app.clone();
    let handler: askpass::Handler = Arc::new(move |req| answer(&handle, req));
    match Server::start(&askpass::runtime_dir(), handler) {
        Ok(s) => *state.server.lock().unwrap() = Some(s),
        Err(e) => *state.server_error.lock().unwrap() = Some(format!("the askpass socket could not be opened: {e}")),
    }
}

impl Prompts {
    /// The environment for an ssh session that uses skein's prompts; registers its token.
    pub fn env_for(&self, alias: &str, secret: Option<String>, window: &str) -> Result<Vec<(String, String)>, String> {
        let server = self.server.lock().unwrap();
        let server = server.as_ref().ok_or_else(|| self.server_error.lock().unwrap().clone().unwrap_or_default())?;
        // In an AppImage, our own path is inside its mount, which ssh (started with the
        // AppImage's environment undone, `skein::pty::appimage_env_fixes`) cannot run on its
        // own: the image file itself sets up and runs the helper.
        let exe = match std::env::var_os("APPIMAGE").filter(|_| std::env::var_os("APPDIR").is_some()) {
            Some(image) => std::path::PathBuf::from(image),
            None => std::env::current_exe().map_err(|e| format!("skein's own path: {e}"))?,
        };
        let token = askpass::token().map_err(|e| e.to_string())?;
        self.sessions.lock().unwrap().insert(token.clone(), Ctx { alias: alias.to_string(), secret, window: window.to_string(), used: false, quiet: false, debug: None });
        Ok(vec![
            ("SSH_ASKPASS".into(), exe.display().to_string()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (askpass::ENV_SOCKET.into(), server.socket.display().to_string()),
            (askpass::ENV_TOKEN.into(), token),
        ])
    }

    /// Notes this session's prompts in its debug file (SKEIN-17).
    pub fn note_to(&self, env: &[(String, String)], file: skein::logging::debug::DebugFile) {
        if let Some((_, t)) = env.iter().find(|(k, _)| k == askpass::ENV_TOKEN) {
            if let Some(ctx) = self.sessions.lock().unwrap().get_mut(t) {
                ctx.debug = Some(file);
            }
        }
    }

    /// This session's prompts never open the dialog (SKEIN-29).
    pub fn quiet(&self, env: &[(String, String)]) {
        if let Some((_, t)) = env.iter().find(|(k, _)| k == askpass::ENV_TOKEN) {
            if let Some(ctx) = self.sessions.lock().unwrap().get_mut(t) {
                ctx.quiet = true;
            }
        }
    }

    /// A session ended: its token answers nothing more.
    pub fn forget(&self, env: &[(String, String)]) {
        if let Some((_, t)) = env.iter().find(|(k, _)| k == askpass::ENV_TOKEN) {
            self.sessions.lock().unwrap().remove(t);
        }
    }
}

fn answer(app: &AppHandle, req: Request) -> Option<String> {
    let state = app.state::<Prompts>();
    let is_login = matches!(req.kind, Kind::Password | Kind::Passphrase);
    let (alias, secret, from_store, window, debug) = {
        let mut sessions = state.sessions.lock().unwrap();
        let ctx = sessions.get_mut(&req.token)?;
        let debug = ctx.debug.clone();
        if let Some(d) = &debug {
            let _ = d.note(&format!("askpass ({:?}): {}", req.kind, req.prompt));
        }
        let src = askpass::source(req.kind, ctx.secret.is_some(), ctx.used);
        if src == Source::Nothing {
            if let Some(d) = &debug {
                let _ = d.note("askpass: not asked (an empty answer)");
            }
            return Some(String::new());
        }
        if src == Source::Keychain {
            ctx.used = true;
        }
        if src == Source::Dialog && ctx.quiet {
            if let Some(d) = &debug {
                let _ = d.note("askpass: not asked (nobody there: a tunnel's new try)");
            }
            return None;
        }
        (ctx.alias.clone(), ctx.secret.clone(), src == Source::Keychain, ctx.window.clone(), debug)
    };
    let note = |what: &str| {
        if let Some(d) = &debug {
            let _ = d.note(&format!("askpass: {what}"));
        }
    };
    if from_store {
        match secret.as_deref().map(|n| Keychain.get(n)) {
            Some(Ok(Some(v))) => {
                note("answered from the keychain");
                return Some(v);
            }
            Some(Err(e)) => eprintln!("skein: keychain: {e}"),
            _ => {}
        }
    }

    let keychain_ok = state.keychain_error.lock().unwrap().is_none();
    let reply = dialog(app, &window, "ssh", &alias, &req.prompt, req.kind, is_login && keychain_ok);
    note(if reply.is_some() { "answered in Skein's dialog" } else { "no answer (cancelled, or the dialog timed out)" });
    let reply = reply?;
    if reply.remember && is_login && keychain_ok {
        let name = secret.unwrap_or_else(|| login_name(&alias));
        match Keychain.set(&name, &reply.answer) {
            Ok(()) => remember_setting(app, &alias, &name),
            Err(e) => eprintln!("skein: could not store {name} in the keychain: {e}"),
        }
    }
    Some(reply.answer)
}

/// Asks in Skein's dialog, in `window` (or the current one if it has closed), and waits for the
/// answer (300 s at most). None: cancelled, timed out, or no window to ask in.
fn dialog(app: &AppHandle, window: &str, via: &'static str, alias: &str, prompt: &str, kind: Kind, can_remember: bool) -> Option<Reply> {
    let state = app.state::<Prompts>();
    let id = state.next.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    state.pending.lock().unwrap().insert(id, tx);
    let event = PromptEvent { id, via, alias: alias.to_string(), prompt: prompt.to_string(), kind, can_remember };
    // Each page listens for its own prompts only.
    let Some(target) = app.get_webview_window(window).or_else(|| crate::windows::current(app)) else {
        state.pending.lock().unwrap().remove(&id);
        return None;
    };
    state.waiting.lock().unwrap().insert(id, (target.label().to_string(), event.clone()));
    if app.emit_to(target.label(), "askpass-prompt", event).is_err() {
        state.pending.lock().unwrap().remove(&id);
        state.waiting.lock().unwrap().remove(&id);
        return None;
    }
    let reply = rx.recv_timeout(DIALOG_TIMEOUT).ok();
    state.pending.lock().unwrap().remove(&id);
    state.waiting.lock().unwrap().remove(&id);
    reply
}

/// A question for a login with no askpass behind it (FTP, SKEIN-41), titled `via` and `alias`: a
/// password (`Kind::Password`; "Remember in keychain" offered when `remember` and the keychain
/// works) or a yes/no (`Kind::HostKey`, `Kind::Confirm`). Gives the answer and whether to remember
/// it; None when cancelled. It blocks: call it off the async runtime's workers (`spawn_blocking`).
pub fn ask(app: &AppHandle, window: &str, via: &'static str, alias: &str, prompt: &str, kind: Kind, remember: bool) -> Option<(String, bool)> {
    let keychain_ok = app.state::<Prompts>().keychain_error.lock().unwrap().is_none();
    let offer = remember && keychain_ok && matches!(kind, Kind::Password | Kind::Passphrase);
    dialog(app, window, via, alias, prompt, kind, offer).map(|r| (r.answer, r.remember && offer))
}

/// The keychain name for a host's login: `login-<alias>`, with other characters as `-`.
fn login_name(alias: &str) -> String {
    let clean: String = alias.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@') { c } else { '-' }).collect();
    format!("login-{clean}")
}

/// Points the host's `login_secret` at the entry just stored, if it did not name one yet.
fn remember_setting(app: &AppHandle, alias: &str, name: &str) {
    let hosts = app.state::<crate::hosts::Hosts>();
    let Some(path) = &hosts.settings_path else { return };
    let current = hosts.settings().ok().and_then(|s| s.hosts.get(alias).and_then(|h| h.login_secret.clone()));
    if current.as_deref() != Some(name) {
        if let Err(e) = skein::settings::set_host_value(path, alias, "login_secret", Some(&serde_json::json!(name))) {
            eprintln!("skein: could not set login_secret for {alias}: {e}");
        }
        let _ = app.emit("hosts-changed", ());
    }
}

/// The questions sent to this window and not answered yet, oldest first: what a page that
/// started listening late has missed (the page skips the ones it has).
#[tauri::command]
pub fn askpass_waiting(window: tauri::WebviewWindow, state: State<'_, Prompts>) -> Vec<PromptEvent> {
    let mut out: Vec<PromptEvent> = state.waiting.lock().unwrap().values().filter(|(w, _)| w == window.label()).map(|(_, e)| e.clone()).collect();
    out.sort_by_key(|e| e.id);
    out
}

/// The dialog's answer; `answer: null` gives ssh no answer.
#[tauri::command]
pub fn askpass_answer(state: State<'_, Prompts>, id: u64, answer: Option<String>, remember: bool) {
    let tx = state.pending.lock().unwrap().remove(&id);
    if let (Some(tx), Some(answer)) = (tx, answer) {
        let _ = tx.send(Reply { answer, remember });
    }
    // No answer: dropping the sender wakes the waiting prompt with nothing.
}

/// Whether secrets can be used: `null` when they can, else why not.
#[tauri::command]
pub fn secrets_status(state: State<'_, Prompts>) -> Option<String> {
    state.keychain_error.lock().unwrap().clone()
}

/// Stores a secret in the keychain; it is never shown again, only replaced or deleted.
#[tauri::command]
pub fn secret_set(name: String, value: String) -> Result<(), String> {
    Keychain.set(&name, &value)
}

#[tauri::command]
pub fn secret_delete(name: String) -> Result<(), String> {
    Keychain.delete(&name)
}

/// Whether a secret of that name is stored (its value is not returned).
#[tauri::command]
pub fn secret_exists(name: String) -> Result<bool, String> {
    Ok(Keychain.get(&name)?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_names_are_valid_secret_names() {
        assert_eq!(login_name("prod-db-1"), "login-prod-db-1");
        assert_eq!(login_name("odd name/x"), "login-odd-name-x");
        assert!(skein::macros::is_secret_name(&login_name("odd name/x")));
    }
}
