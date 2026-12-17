//! Tunnels in the app (SKEIN-23, docs/tunnels/PLAN.md; SKEIN-29, docs/next/tunnels-next.md): the
//! Tunnels panel's commands, and each host's background connection (`skein::tunnels::Master`)
//! with the forwards running on it.
//!
//! A host's first tunnel started opens its connection (its login asked in Skein's dialog, in the
//! window that started it); the others are added to it. A tunnel stopped is cancelled; the last
//! one closes the connection. A connection that ends marks its tunnels failed, with ssh's
//! reason, except a keep-up tunnel's: it waits (longer after each try, `core::then`) and is
//! started again, on a connection whose login nobody is asked for (`quiet_env`). A refused login
//! and a changed host key are not tried again. The at-start tunnels start when the first window
//! is ready to ask for a login (`tunnels_launch`). Quit closes them all. Every change is told to
//! every window (`tunnels-changed`).

use crate::hosts::Hosts;
use crate::prompts::Prompts;
use serde::Serialize;
use skein::tunnels::{self as core, Login, Master, Then, Tunnel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// How long the login may take (Skein's dialog waits 300 s for an answer).
const LOGIN_WAIT: Duration = Duration::from_secs(320);
/// How often a running connection is checked.
const WATCH_EVERY: Duration = Duration::from_secs(2);

/// Where a tunnel stands.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Run {
    Stopped,
    Starting,
    Running,
    /// A keep-up tunnel waiting for its next try: the try's number, when it starts (ms since
    /// 1970), and why the last one failed.
    Reconnecting { attempt: u32, at: u64, error: String },
    Failed { error: String },
}

/// Starting, running or waiting for a new try: someone wants it up, and its host's connection
/// stays open for it.
fn wanted(r: &Run) -> bool {
    matches!(r, Run::Starting | Run::Running | Run::Reconnecting { .. })
}

/// A host's connection: none yet while it starts.
struct Conn {
    master: Option<Arc<Mutex<Master>>>,
    /// Its askpass registration, forgotten when it ends.
    env: Vec<(String, String)>,
    id: u64,
}

#[derive(Default)]
pub struct Tunnels {
    runs: Mutex<HashMap<(String, String), Run>>,
    conns: Mutex<HashMap<String, Conn>>,
    next: AtomicU64,
    /// A keep-up tunnel's new tries since it last ran.
    tries: Mutex<HashMap<Key, u32>>,
    /// The at-start tunnels were started (once, by the first window ready).
    launched: AtomicBool,
    /// Skein is quitting: nothing starts any more.
    quitting: AtomicBool,
}

type Key = (String, String);

impl Tunnels {
    fn set(&self, key: &Key, run: Run) {
        self.runs.lock().unwrap().insert(key.clone(), run);
    }

    fn run(&self, key: &Key) -> Run {
        self.runs.lock().unwrap().get(key).cloned().unwrap_or(Run::Stopped)
    }

    /// The tunnels of `host` in `state`.
    fn of(&self, host: &str, pick: impl Fn(&Run) -> bool) -> Vec<String> {
        self.runs.lock().unwrap().iter().filter(|((h, _), r)| h == host && pick(r)).map(|((_, n), _)| n.clone()).collect()
    }

    /// Quitting: every connection closed now, and no new try after (choice 3: tunnels end with
    /// Skein, keep-up ones too).
    pub fn shutdown_all(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let conns: Vec<Conn> = self.conns.lock().unwrap().drain().map(|(_, c)| c).collect();
        for c in conns {
            if let Some(m) = c.master {
                m.lock().unwrap().stop();
            }
        }
    }

    fn quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }
}

fn file(hosts: &Hosts) -> Result<PathBuf, String> {
    let p = hosts.settings_path.as_ref().ok_or("no config folder")?;
    Ok(p.parent().ok_or("no config folder")?.join("tunnels.toml"))
}

/// The saved tunnel `key`, if it still is.
fn saved(app: &AppHandle, key: &Key) -> Option<Tunnel> {
    let path = file(&app.state::<Hosts>()).ok()?;
    core::load(&path).0.into_iter().find(|t| t.host == key.0 && t.name == key.1)
}

fn changed(app: &AppHandle) {
    let _ = app.emit("tunnels-changed", ());
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A tunnel and where it stands, for the panel.
#[derive(Serialize)]
pub struct TunnelView {
    #[serde(flatten)]
    tunnel: Tunnel,
    describe: String,
    #[serde(flatten)]
    run: Run,
}

#[derive(Serialize)]
pub struct TunnelsView {
    tunnels: Vec<TunnelView>,
    /// tunnels.toml does not read (it is never written over then).
    problem: Option<String>,
}

#[tauri::command]
pub fn tunnels_list(hosts: State<'_, Hosts>, state: State<'_, Tunnels>) -> Result<TunnelsView, String> {
    let (list, problem) = core::load(&file(&hosts)?);
    let tunnels = list
        .into_iter()
        .map(|t| {
            let run = state.run(&(t.host.clone(), t.name.clone()));
            TunnelView { describe: t.describe(), tunnel: t, run }
        })
        .collect();
    Ok(TunnelsView { tunnels, problem })
}

/// Adds a tunnel, or replaces the one named `old` (`[host, name]`). A running one is not edited.
#[tauri::command]
pub fn tunnel_save(app: AppHandle, hosts: State<'_, Hosts>, state: State<'_, Tunnels>, old: Option<(String, String)>, tunnel: Tunnel) -> Result<(), String> {
    let path = file(&hosts)?;
    let (mut list, problem) = core::load(&path);
    if let Some(p) = problem.filter(|_| path.exists()) {
        return Err(format!("{p}: fix the file first; it is not written over"));
    }
    tunnel.forward()?;
    match &old {
        Some(key) => {
            if wanted(&state.run(key)) {
                return Err("Stop the tunnel before changing it.".into());
            }
            let at = list.iter().position(|t| t.host == key.0 && t.name == key.1).ok_or("that tunnel is no longer in tunnels.toml")?;
            list[at] = tunnel;
            state.runs.lock().unwrap().remove(key);
            state.tries.lock().unwrap().remove(key);
        }
        None => list.push(tunnel),
    }
    core::save(&path, &list)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn tunnel_delete(app: AppHandle, hosts: State<'_, Hosts>, state: State<'_, Tunnels>, host: String, name: String) -> Result<(), String> {
    let path = file(&hosts)?;
    let (mut list, problem) = core::load(&path);
    if let Some(p) = problem {
        return Err(format!("{p}: fix the file first; it is not written over"));
    }
    stop(&app, &state, &host, &name);
    list.retain(|t| !(t.host == host && t.name == name));
    core::save(&path, &list)?;
    state.runs.lock().unwrap().remove(&(host, name));
    changed(&app);
    Ok(())
}

/// Stops a tunnel; a keep-up one waiting for a new try stops trying.
#[tauri::command]
pub fn tunnel_stop(app: AppHandle, state: State<'_, Tunnels>, host: String, name: String) {
    stop(&app, &state, &host, &name);
    changed(&app);
}

/// Starts a tunnel by hand: its login may be asked in `window`, and a keep-up one counts its
/// tries from the start again.
#[tauri::command]
pub fn tunnel_start(window: WebviewWindow, app: AppHandle, state: State<'_, Tunnels>, host: String, name: String) -> Result<(), String> {
    state.tries.lock().unwrap().remove(&(host.clone(), name.clone()));
    start(&app, &host, &name, window.label(), false)
}

/// The first window ready to ask for a login (its `askpass-prompt` listener is up) starts the
/// at-start tunnels, once per run of Skein; their login may be asked there (choice 1: you just
/// opened Skein).
#[tauri::command]
pub fn tunnels_launch(window: WebviewWindow, app: AppHandle, hosts: State<'_, Hosts>, state: State<'_, Tunnels>) {
    if state.launched.swap(true, Ordering::SeqCst) {
        return;
    }
    let Ok(path) = file(&hosts) else { return };
    for t in core::load(&path).0.into_iter().filter(|t| t.at_start) {
        if let Err(error) = start(&app, &t.host, &t.name, window.label(), false) {
            state.set(&(t.host, t.name), Run::Failed { error });
            changed(&app);
        }
    }
}

/// Starts a tunnel: on its host's connection, opened first if there is none, its login asked in
/// `window`, or, `quiet` (a keep-up tunnel's new try), asked of nobody.
fn start(app: &AppHandle, host: &str, name: &str, window: &str, quiet: bool) -> Result<(), String> {
    let state = app.state::<Tunnels>();
    if state.quitting() {
        return Err("Skein is quitting".into());
    }
    let key = (host.to_string(), name.to_string());
    let tunnel = saved(app, &key).ok_or("that tunnel is no longer in tunnels.toml")?;
    tunnel.forward()?;
    if matches!(state.run(&key), Run::Running | Run::Starting) {
        return Ok(());
    }
    state.set(&key, Run::Starting);
    changed(app);

    let mut conns = state.conns.lock().unwrap();
    match conns.get(host) {
        // Up: add it now.
        Some(Conn { master: Some(m), .. }) => {
            let (m, app) = (m.clone(), app.clone());
            std::thread::spawn(move || {
                let r = m.lock().unwrap().forward(&tunnel);
                finish_forward(&app, &key, r);
            });
        }
        // Starting: the connection takes it when it is up.
        Some(Conn { master: None, .. }) => {}
        None => {
            let id = state.next.fetch_add(1, Ordering::Relaxed);
            let hosts = app.state::<Hosts>();
            let (env, login) = if quiet { quiet_env(app, &hosts, host) } else { (login_env(app, &hosts, host, window), Login::Asked) };
            conns.insert(host.to_string(), Conn { master: None, env: env.clone(), id });
            let (app, host) = (app.clone(), host.to_string());
            std::thread::Builder::new()
                .name(format!("tunnel-{host}"))
                .spawn(move || connect(&app, &host, id, &env, login))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The host's `login_secret`, if it names one.
fn secret_of(hosts: &Hosts, host: &str) -> Option<String> {
    let settings = hosts.settings().unwrap_or_default();
    hosts
        .resolve(&settings, host)
        .iter()
        .find(|r| r.key == "login_secret")
        .and_then(|r| r.value.as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
}

/// The askpass environment for the host's login (DESIGN §8): its keychain secret if it has one,
/// else Skein's dialog. Without the askpass socket, only a login that asks nothing works.
pub(crate) fn login_env(app: &AppHandle, hosts: &Hosts, host: &str, window: &str) -> Vec<(String, String)> {
    app.state::<Prompts>().env_for(host, secret_of(hosts, host), window).unwrap_or_else(|e| {
        eprintln!("skein: tunnel login for {host} without Skein's dialog: {e}");
        Vec::new()
    })
}

/// A new try's login, with nobody there to ask (choice 1): the host's stored secret, once, if it
/// has one; else ssh asks nothing at all (agent and keys only).
fn quiet_env(app: &AppHandle, hosts: &Hosts, host: &str) -> (Vec<(String, String)>, Login) {
    let prompts = app.state::<Prompts>();
    match secret_of(hosts, host).map(|s| prompts.env_for(host, Some(s), "")) {
        Some(Ok(env)) => {
            prompts.quiet(&env);
            (env, Login::StoredOnly)
        }
        _ => (Vec::new(), Login::Nobody),
    }
}

fn finish_forward(app: &AppHandle, key: &Key, r: Result<String, String>) {
    let state = app.state::<Tunnels>();
    // Stopped meanwhile: leave it stopped.
    if state.run(key) == Run::Starting {
        match r {
            Ok(_) => {
                state.tries.lock().unwrap().remove(key);
                state.set(key, Run::Running);
            }
            // A port in use is tried again for a keep-up tunnel, as a dropped connection.
            Err(error) => failed(app, key, error.clone(), &error),
        }
    }
    changed(app);
}

/// A tunnel that was starting or running failed: `error` to show, `why` ssh's own line. A keep-up
/// one waits and is started again, unless that cannot help (`core::then`).
fn failed(app: &AppHandle, key: &Key, error: String, why: &str) {
    let state = app.state::<Tunnels>();
    let keep_up = !state.quitting() && saved(app, key).is_some_and(|t| t.keep_up);
    let tries = state.tries.lock().unwrap().get(key).copied().unwrap_or(0);
    match core::then(keep_up, tries, why) {
        Then::Fail { words } => {
            state.tries.lock().unwrap().remove(key);
            let error = match words {
                Some(w) => format!("{w} ({why})"),
                None => error,
            };
            state.set(key, Run::Failed { error });
        }
        Then::Retry { attempt, wait } => {
            state.tries.lock().unwrap().insert(key.clone(), attempt);
            let at = now_ms() + wait.as_millis() as u64;
            state.set(key, Run::Reconnecting { attempt, at, error });
            let (app, key) = (app.clone(), key.clone());
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                let state = app.state::<Tunnels>();
                // Stopped, deleted or started by hand meanwhile: this try is no longer wanted.
                if !matches!(state.run(&key), Run::Reconnecting { at: a, .. } if a == at) {
                    return;
                }
                if let Err(error) = start(&app, &key.0, &key.1, "", true) {
                    if !state.quitting() {
                        state.tries.lock().unwrap().remove(&key);
                        state.set(&key, Run::Failed { error });
                        changed(&app);
                    }
                }
            });
        }
    }
}

/// The host's connection: up, then its waiting tunnels added, then watched until it ends or its
/// last tunnel stops.
fn connect(app: &AppHandle, host: &str, id: u64, env: &[(String, String)], login: Login) {
    let state = app.state::<Tunnels>();
    let mine = || state.conns.lock().unwrap().get(host).is_some_and(|c| c.id == id);
    // The connection failed (`why`: ssh's line): its starting and running tunnels with it. One
    // that is no longer the host's (stopped, replaced) has none.
    let fail_all = |error: String, why: String| {
        app.state::<Prompts>().forget(env);
        if !mine() {
            return;
        }
        state.conns.lock().unwrap().remove(host);
        for n in state.of(host, |r| matches!(r, Run::Starting | Run::Running)) {
            failed(app, &(host.to_string(), n), error.clone(), &why);
        }
        changed(app);
    };

    let dir = skein::control::socket_dir();
    if let Err(e) = private_dir(&dir) {
        let e = format!("the tunnels' folder {}: {e}", dir.display());
        return fail_all(e.clone(), e);
    }
    let sock = dir.join(format!("t-{}-{id}", std::process::id()));
    // A host Skein runs itself (SKEIN-40): its fields as options.
    let options = app.state::<crate::hosts::Hosts>().run_options(host);
    let mut master = match Master::start_with(host, &sock, None, env, login, &options) {
        Ok(m) => m,
        Err(e) => return fail_all(e.clone(), e),
    };
    let waiting = || !state.of(host, |r| *r == Run::Starting).is_empty();
    if let Err(e) = master.wait_ready(LOGIN_WAIT, &|| !waiting() || !mine()) {
        if !waiting() {
            // Every tunnel was stopped while it started.
            if mine() {
                state.conns.lock().unwrap().remove(host);
            }
            app.state::<Prompts>().forget(env);
            return changed(app);
        }
        return fail_all(e.clone(), e);
    }
    let master = Arc::new(Mutex::new(master));
    match state.conns.lock().unwrap().get_mut(host) {
        Some(c) if c.id == id => c.master = Some(master.clone()),
        _ => {
            master.lock().unwrap().stop();
            return;
        }
    }

    // The tunnels that waited for it.
    let hosts = app.state::<Hosts>();
    let list = file(&hosts).map(|p| core::load(&p).0).unwrap_or_default();
    for n in state.of(host, |r| *r == Run::Starting) {
        let key = (host.to_string(), n);
        let r = match list.iter().find(|t| t.host == key.0 && t.name == key.1) {
            Some(t) => master.lock().unwrap().forward(t),
            None => Err("that tunnel is no longer in tunnels.toml".into()),
        };
        finish_forward(app, &key, r);
    }

    // Watched until it ends, or no tunnel wants it any more (stop() closes it then).
    loop {
        if !mine() {
            return;
        }
        if state.of(host, wanted).is_empty() {
            close(app, host);
            return;
        }
        if let Some(why) = master.lock().unwrap().ended() {
            return fail_all(format!("connection lost: {why}"), why);
        }
        std::thread::sleep(WATCH_EVERY);
    }
}

/// Stops one tunnel, and its new tries; the host's connection closes with its last.
fn stop(app: &AppHandle, state: &Tunnels, host: &str, name: &str) {
    let key = (host.to_string(), name.to_string());
    let was = state.run(&key);
    state.set(&key, Run::Stopped);
    state.tries.lock().unwrap().remove(&key);
    if was == Run::Running {
        let master = state.conns.lock().unwrap().get(host).and_then(|c| c.master.clone());
        if let (Some(m), Some(t)) = (master, saved(app, &key)) {
            let _ = m.lock().unwrap().cancel(&t);
        }
    }
    if state.of(host, wanted).is_empty() {
        close(app, host);
    }
}

/// Closes the host's connection, if it is up.
fn close(app: &AppHandle, host: &str) {
    let state = app.state::<Tunnels>();
    let conn = state.conns.lock().unwrap().remove(host);
    if let Some(c) = conn {
        if let Some(m) = c.master {
            m.lock().unwrap().stop();
        }
        app.state::<Prompts>().forget(&c.env);
    }
}

/// The sockets' folder: ours, 700 (as the control socket's, `skein::control::check_dir`).
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().mode(0o700).recursive(true).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    skein::control::check_dir(dir)
}
