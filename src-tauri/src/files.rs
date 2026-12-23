//! The Files panel (SKEIN-24, docs/sftp/PLAN.md): one SFTP connection per host
//! (`skein::sftp::Remote`, the system ssh's sftp subsystem), shared by every window, opened the
//! first time the panel shows that host (its login in Skein's dialog, in that window).
//! Transfers run in the background and tell every window how they go (`files-transfer`).

use crate::hosts::Hosts;
use crate::prompts::Prompts;
use serde::{Deserialize, Serialize};
use skein::askpass::Kind;
use skein::ftp::{Ftp, FtpConnectError, FtpParams, Tls};
use skein::secrets::{Keychain, Store as _};
use skein::sftp::{self, Entry, Exists, Failure, Remote};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::async_runtime::Mutex as AsyncMutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

struct Conn {
    remote: Arc<Fs>,
    env: Vec<(String, String)>,
}

/// A host's files: over the system ssh's SFTP (SKEIN-24), or FTP / FTPS for a file host
/// (SKEIN-41). Both answer the same calls, so the panel and the Files tabs do not care which.
pub(crate) enum Fs {
    Sftp(Remote),
    Ftp(Ftp),
}

impl Fs {
    async fn home(&self) -> Result<String, Failure> {
        match self {
            Fs::Sftp(r) => r.home().await,
            Fs::Ftp(f) => f.home().await,
        }
    }
    async fn canonical(&self, path: &str) -> Result<String, Failure> {
        match self {
            Fs::Sftp(r) => r.canonical(path).await,
            Fs::Ftp(f) => f.canonical(path).await,
        }
    }
    async fn list(&self, path: &str) -> Result<Vec<Entry>, Failure> {
        match self {
            Fs::Sftp(r) => r.list(path).await,
            Fs::Ftp(f) => f.list(path).await,
        }
    }
    async fn mkdir(&self, path: &str) -> Result<(), Failure> {
        match self {
            Fs::Sftp(r) => r.mkdir(path).await,
            Fs::Ftp(f) => f.mkdir(path).await,
        }
    }
    async fn rename(&self, from: &str, to: &str) -> Result<(), Failure> {
        match self {
            Fs::Sftp(r) => r.rename(from, to).await,
            Fs::Ftp(f) => f.rename(from, to).await,
        }
    }
    async fn remove(&self, path: &str) -> Result<(), Failure> {
        match self {
            Fs::Sftp(r) => r.remove(path).await,
            Fs::Ftp(f) => f.remove(path).await,
        }
    }
    async fn upload(&self, local: &std::path::Path, dir: &str, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<String>, Failure> {
        match self {
            Fs::Sftp(r) => r.upload(local, dir, exists, progress, stop).await,
            Fs::Ftp(f) => f.upload(local, dir, exists, progress, stop).await,
        }
    }
    async fn download(&self, remote: &str, dir: &std::path::Path, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<PathBuf>, Failure> {
        match self {
            Fs::Sftp(r) => r.download(remote, dir, exists, progress, stop).await,
            Fs::Ftp(f) => f.download(remote, dir, exists, progress, stop).await,
        }
    }
    async fn size_of(&self, path: &str) -> Result<u64, Failure> {
        match self {
            Fs::Sftp(r) => r.size_of(path).await,
            Fs::Ftp(f) => f.size_of(path).await,
        }
    }
    /// The shell setup (SKEIN-37) is for an ssh host's shell; an FTP server has none.
    async fn setup_osc7(&self) -> Result<sftp::Osc7Setup, String> {
        match self {
            Fs::Sftp(r) => r.setup_osc7().await,
            Fs::Ftp(_) => Err("an FTP host has no shell to set up".into()),
        }
    }
    fn ended(&self) -> Option<String> {
        match self {
            Fs::Sftp(r) => r.ended(),
            Fs::Ftp(f) => f.ended(),
        }
    }
    async fn close(&self) {
        match self {
            Fs::Sftp(r) => r.close().await,
            Fs::Ftp(f) => f.close().await,
        }
    }
}

/// A host's slot: its connection, once open. Locked while it logs in, so a second request for
/// that host waits for the same login, and other hosts go on.
type Slot = Arc<AsyncMutex<Option<Conn>>>;

#[derive(Default)]
pub struct Files {
    conns: Mutex<HashMap<String, Slot>>,
    stops: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    next: AtomicU64,
}

impl Files {
    fn slot(&self, host: &str) -> Slot {
        self.conns.lock().unwrap().entry(host.to_string()).or_default().clone()
    }

    /// Quitting: every connection closed.
    pub fn shutdown_all(&self, app: &AppHandle) {
        let slots: Vec<Slot> = self.conns.lock().unwrap().drain().map(|(_, s)| s).collect();
        for slot in slots {
            let conn = tauri::async_runtime::block_on(async { slot.lock().await.take() });
            if let Some(c) = conn {
                tauri::async_runtime::block_on(c.remote.close());
                app.state::<Prompts>().forget(&c.env);
            }
        }
    }
}

/// The host's connection, opened (or opened again, if it ended) when needed: FTP / FTPS for a
/// file host or a typed ftp:// (SKEIN-41), SFTP over the system ssh otherwise.
async fn remote(app: &AppHandle, window: &str, host: &str) -> Result<Arc<Fs>, String> {
    let slot = app.state::<Files>().slot(host);
    let mut conn = slot.lock().await;
    if let Some(c) = conn.as_ref() {
        if c.remote.ended().is_none() {
            return Ok(c.remote.clone());
        }
    }
    if let Some(old) = conn.take() {
        app.state::<Prompts>().forget(&old.env);
    }
    if let Some((params, id)) = ftp_target(app, host)? {
        let f = Arc::new(Fs::Ftp(connect_ftp(app, window, host, &params, id.as_deref()).await?));
        *conn = Some(Conn { remote: f.clone(), env: Vec::new() });
        keep_alive(Arc::downgrade(&f));
        return Ok(f);
    }
    let env = crate::tunnels::login_env(app, &app.state::<Hosts>(), host, window);
    // A host Skein runs itself (SKEIN-40): its fields as options.
    let options = app.state::<Hosts>().run_options(host);
    match Remote::connect_with(host, None, &env, &options).await {
        Ok(r) => {
            let r = Arc::new(Fs::Sftp(r));
            *conn = Some(Conn { remote: r.clone(), env });
            Ok(r)
        }
        Err(e) => {
            app.state::<Prompts>().forget(&env);
            Err(e)
        }
    }
}

fn failed(e: Failure) -> String {
    e.to_string()
}

/// An FTP target's fields, and its connection's id when it is a saved file host: a typed
/// `ftp://` / `ftps://user@host:port/folder`, or a host of the store whose kind is ftp.
fn ftp_target(app: &AppHandle, host: &str) -> Result<Option<(FtpParams, Option<String>)>, String> {
    if let Some(p) = ftp_url(host) {
        return Ok(Some((p?, None)));
    }
    app.state::<Hosts>().with_store(|s| match s.by_name(host)? {
        Some(c) if c.kind == "ftp" => {
            let p: FtpParams = serde_json::from_value(c.params.clone()).map_err(|e| format!("{host}'s FTP fields: {e}"))?;
            Ok(Some((p, Some(c.id))))
        }
        _ => Ok(None),
    })
}

/// `ftp://user@host:port/folder` (plain FTP) or `ftps://…` (FTPS; implicit on port 990) as
/// fields; None when it is no such address. The user is `anonymous` when none is given.
fn ftp_url(text: &str) -> Option<Result<FtpParams, String>> {
    let lower = text.to_ascii_lowercase();
    let (tls, rest) = if lower.starts_with("ftps://") {
        (Tls::Explicit, &text[7..])
    } else if lower.starts_with("ftp://") {
        (Tls::None, &text[6..])
    } else {
        return None;
    };
    let (authority, start) = match rest.find('/') {
        Some(i) => (&rest[..i], Some(rest[i..].to_string()).filter(|p| p != "/")),
        None => (rest, None),
    };
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (u.to_string(), h),
        None => ("anonymous".to_string(), authority),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') || h.ends_with(']') => match p.parse::<u16>() {
            Ok(n) => (h.trim_start_matches('[').trim_end_matches(']').to_string(), Some(n)),
            Err(_) => return Some(Err(format!("{p:?} is not a port"))),
        },
        _ => (hostport.trim_start_matches('[').trim_end_matches(']').to_string(), None),
    };
    let tls = if tls == Tls::Explicit && port == Some(990) { Tls::Implicit } else { tls };
    let json = serde_json::json!({ "host": host, "port": port.unwrap_or_else(|| skein::ftp::default_port(tls)), "user": user, "tls": tls, "start": start });
    Some(serde_json::from_value::<FtpParams>(json).map_err(|e| e.to_string()).and_then(|p| p.check().map(|_| p)))
}

/// Asks in Skein's dialog off the async workers (it waits for the user).
async fn ask(app: &AppHandle, window: &str, via: &'static str, alias: &str, prompt: String, kind: Kind, remember: bool) -> Option<(String, bool)> {
    let (app, window, alias) = (app.clone(), window.to_string(), alias.to_string());
    tauri::async_runtime::spawn_blocking(move || crate::prompts::ask(&app, &window, via, &alias, &prompt, kind, remember)).await.ok().flatten()
}

/// Logs in to an FTP host (SKEIN-41): the password from the keychain when one is kept, else
/// asked (Remember in keychain); a certificate Skein may not accept is shown with its fingerprint
/// and trusted only when the user says so (pinned for a saved host, for this session for a typed
/// one), as an ssh host key.
async fn connect_ftp(app: &AppHandle, window: &str, host: &str, p: &FtpParams, id: Option<&str>) -> Result<Ftp, String> {
    let hosts = app.state::<Hosts>();
    let cred = |role: &str| id.and_then(|i| hosts.with_store(|s| s.credential(i, role)).ok().flatten());
    let mut pin = cred("cert_pin");
    let mut stored = cred("password").and_then(|name| Keychain.get(&name).ok().flatten());
    let who = format!("{}@{}", p.user, p.host);
    // The dialog's title: the saved host's name, or who logs in where for a typed address.
    let (via, title) = (if p.tls == Tls::None { "ftp" } else { "ftps" }, if id.is_some() { host } else { who.as_str() });
    let mut password: Option<(String, bool)> = None;
    let mut said: Option<String> = None;
    for _ in 0..5 {
        let pw = match (&password, stored.take()) {
            (Some((pw, _)), _) => pw.clone(),
            (None, Some(s)) => s,
            (None, None) => {
                let prompt = match &said {
                    Some(e) => format!("{who}: the server refused the login ({e}). Password:"),
                    None if p.tls == Tls::None => format!("Password for {who} (plain FTP: it is sent unencrypted):"),
                    None => format!("Password for {who}:"),
                };
                // Only a saved host keeps its password (a typed address has nowhere to say so).
                let a = ask(app, window, via, title, prompt, Kind::Password, id.is_some()).await.ok_or("no password: not connected")?;
                password = Some(a.clone());
                a.0
            }
        };
        match Ftp::connect(p, &pw, pin.as_deref()).await {
            Ok(f) => {
                if let (Some((pw, true)), Some(i)) = (&password, id) {
                    let name = format!("ftp-{}", skein::logging::safe_name(host));
                    match Keychain.set(&name, pw) {
                        Ok(()) => {
                            let _ = hosts.with_store(|s| s.set_credential(i, "password", Some(&name)));
                        }
                        Err(e) => eprintln!("skein: could not keep {host}'s password in the keychain: {e}"),
                    }
                }
                return Ok(f);
            }
            Err(FtpConnectError::Login(e)) => {
                said = Some(e);
                password = None;
            }
            Err(FtpConnectError::Certificate { fingerprint, reason, changed }) => {
                // A saved host keeps the trust (pinned); a typed address, for this connection only.
                let scope = if id.is_some() { "for this host" } else { "for this connection" };
                let prompt = if changed {
                    format!("WARNING: {title}'s FTPS certificate is not the one you trusted before: {reason}. Someone may be in between.\nSHA-256 {fingerprint}\nTrust this one instead, {scope}?")
                } else {
                    format!("{title}'s FTPS certificate is not trusted: {reason}.\nSHA-256 {fingerprint}\nTrust it {scope}?")
                };
                match ask(app, window, via, title, prompt, Kind::HostKey, false).await {
                    Some((yes, _)) if yes.trim().eq_ignore_ascii_case("yes") => {
                        if let Some(i) = id {
                            let _ = hosts.with_store(|s| s.set_credential(i, "cert_pin", Some(&fingerprint)));
                        }
                        pin = Some(fingerprint);
                    }
                    _ => return Err("the certificate was not trusted: not connected".into()),
                }
            }
            Err(FtpConnectError::Other(e)) => return Err(e),
        }
    }
    Err("not connected: too many tries".into())
}

/// FTP servers drop an idle session after a minute or so: a NOOP every 30 s while the
/// connection is kept (SKEIN-41).
fn keep_alive(f: std::sync::Weak<Fs>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let Some(fs) = f.upgrade() else { return };
            let Fs::Ftp(ftp) = &*fs else { return };
            if ftp.ended().is_some() || ftp.noop().await.is_err() {
                return;
            }
        }
    });
}

/// Opens the host's files: the folder its login starts in.
#[tauri::command]
pub async fn files_open(window: WebviewWindow, app: AppHandle, host: String) -> Result<String, String> {
    remote(&app, window.label(), &host).await?.home().await.map_err(failed)
}

#[tauri::command]
pub async fn files_list(window: WebviewWindow, app: AppHandle, host: String, path: String) -> Result<Vec<Entry>, String> {
    remote(&app, window.label(), &host).await?.list(&path).await.map_err(failed)
}

/// A path as the server resolves it (a typed path, `..`, a link).
#[tauri::command]
pub async fn files_canonical(window: WebviewWindow, app: AppHandle, host: String, path: String) -> Result<String, String> {
    remote(&app, window.label(), &host).await?.canonical(&path).await.map_err(failed)
}

#[tauri::command]
pub async fn files_mkdir(window: WebviewWindow, app: AppHandle, host: String, path: String) -> Result<(), String> {
    remote(&app, window.label(), &host).await?.mkdir(&path).await.map_err(failed)
}

#[tauri::command]
pub async fn files_rename(window: WebviewWindow, app: AppHandle, host: String, from: String, to: String) -> Result<(), String> {
    remote(&app, window.label(), &host).await?.rename(&from, &to).await.map_err(failed)
}

#[tauri::command]
pub async fn files_remove(window: WebviewWindow, app: AppHandle, host: String, path: String) -> Result<(), String> {
    remote(&app, window.label(), &host).await?.remove(&path).await.map_err(failed)
}

/// The panel is closed for that host: its connection ends.
#[tauri::command]
pub async fn files_close(app: AppHandle, files: State<'_, Files>, host: String) -> Result<(), String> {
    let slot = files.conns.lock().unwrap().remove(&host);
    let conn = match slot {
        Some(s) => s.lock().await.take(),
        None => None,
    };
    if let Some(c) = conn {
        c.remote.close().await;
        app.state::<Prompts>().forget(&c.env);
    }
    Ok(())
}

/// How a transfer goes, to every window.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    id: u64,
    host: String,
    /// What is copied (the first file's or folder's name, "+ n more").
    name: String,
    up: bool,
    done: u64,
    total: u64,
    /// running, done, failed, stopped.
    state: &'static str,
    error: Option<String>,
    /// A download's local path (Reveal), an upload's remote folder (Refresh).
    path: Option<String>,
    /// What it moves on the host, for the transfers log (SKEIN-41); not sent to the page.
    #[serde(skip)]
    remote: String,
}

fn emit(app: &AppHandle, t: &Transfer) {
    let _ = app.emit("files-transfer", t.clone());
}

fn start(files: &Files) -> (u64, Arc<AtomicBool>) {
    let id = files.next.fetch_add(1, Ordering::Relaxed) + 1;
    let stop = Arc::new(AtomicBool::new(false));
    files.stops.lock().unwrap().insert(id, stop.clone());
    (id, stop)
}

fn label(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} + {} more", rest.len()),
    }
}

/// Uploads local files or folders (dropped on the panel, or picked) into the remote folder `dir`.
/// `exists`: what to do with a name already there (the panel asked first). Returns the
/// transfer's id; its progress comes as `files-transfer`.
#[tauri::command]
pub async fn files_upload(window: WebviewWindow, app: AppHandle, files: State<'_, Files>, host: String, dir: String, paths: Vec<String>, exists: Exists) -> Result<u64, String> {
    let r = remote(&app, window.label(), &host).await?;
    let locals: Vec<PathBuf> = paths.iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    if locals.is_empty() {
        return Err("nothing to upload".into());
    }
    let names: Vec<String> = locals.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    let total: u64 = locals.iter().map(|p| sftp::local_size(p)).sum();
    let (id, stop) = start(&files);
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let remote = sftp::join(&dir, &label(&names));
        let mut t = Transfer { id, host, name: label(&names), up: true, done: 0, total, state: "running", error: None, path: Some(dir.clone()), remote };
        emit(&app2, &t);
        let before = AtomicU64::new(0);
        let last = Mutex::new(Instant::now());
        let mut result = Ok(());
        for p in &locals {
            let base = before.load(Ordering::Relaxed);
            let progress = |n: u64| {
                let mut l = last.lock().unwrap();
                if l.elapsed() >= Duration::from_millis(150) {
                    *l = Instant::now();
                    let mut u = t.clone();
                    u.done = base + n;
                    emit(&app2, &u);
                }
            };
            match r.upload(p, &dir, exists, &progress, &stop).await {
                Ok(_) => {
                    before.fetch_add(sftp::local_size(p), Ordering::Relaxed);
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        finish(&app2, &mut t, before.load(Ordering::Relaxed), result);
    });
    Ok(id)
}

/// Upload…: the Open panel (files, several at once), then as a drop.
#[tauri::command]
pub async fn files_upload_pick(window: WebviewWindow, app: AppHandle, files: State<'_, Files>, host: String, dir: String) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = window.dialog().file().set_parent(&window).set_title("Upload to the host").blocking_pick_files();
    let Some(picked) = picked else { return Ok(None) };
    let paths: Vec<String> = picked.into_iter().filter_map(|f| f.into_path().ok()).map(|p| p.display().to_string()).collect();
    files_upload(window, app, files, host, dir, paths, Exists::Keep).await.map(Some)
}

/// The system's Downloads folder. A Linux desktop without xdg-user-dirs names none ("unknown path",
/// SKEIN-64): then `~/Downloads`, as browsers do.
fn system_downloads(app: &AppHandle) -> Result<PathBuf, String> {
    downloads_or_home(app.path().download_dir().ok(), app.path().home_dir().ok())
}

fn downloads_or_home(named: Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf, String> {
    named.or_else(|| home.map(|h| h.join("Downloads"))).ok_or_else(|| "this system has no home folder".to_string())
}

/// Where Download saves (SKEIN-43): `[app] download_dir` when one is chosen, else the system's
/// Downloads folder. A chosen folder that is not there (a disk unplugged) is an error, never a
/// silent save somewhere else.
fn download_dir(app: &AppHandle) -> Result<PathBuf, String> {
    match app.state::<Hosts>().settings().ok().and_then(|s| s.app.download_dir) {
        Some(p) => {
            let p = PathBuf::from(p);
            if p.is_dir() {
                Ok(p)
            } else {
                Err(format!("the download folder {} is not there: choose another in Settings › General, or go back to Downloads", p.display()))
            }
        }
        None => system_downloads(app),
    }
}

/// Where Download saves, for Settings › General.
#[derive(Serialize)]
pub struct DownloadDir {
    path: String,
    /// The path to show: under the home as `~/…`.
    shown: String,
    /// A folder the user chose (else the system's Downloads).
    chosen: bool,
    /// The chosen folder is not there.
    missing: bool,
}

#[tauri::command]
pub fn files_download_dir(app: AppHandle) -> Result<DownloadDir, String> {
    let home = app.path().home_dir().ok().map(|h| h.display().to_string());
    let shown = |p: &str| match home.as_deref().and_then(|h| p.strip_prefix(h)) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => p.to_string(),
    };
    match app.state::<Hosts>().settings().ok().and_then(|s| s.app.download_dir) {
        Some(p) => Ok(DownloadDir { missing: !std::path::Path::new(&p).is_dir(), shown: shown(&p), path: p, chosen: true }),
        None => {
            let p = system_downloads(&app)?.display().to_string();
            Ok(DownloadDir { shown: shown(&p), path: p, chosen: false, missing: false })
        }
    }
}

/// Settings › General's Choose…: the folder picked becomes where Download saves.
#[tauri::command]
pub async fn files_choose_download_dir(window: WebviewWindow, app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = window.dialog().file().set_parent(&window).set_title("Downloads go to").blocking_pick_folder();
    let Some(dir) = picked.and_then(|f| f.into_path().ok()) else { return Ok(None) };
    let dir = dir.display().to_string();
    let hosts = app.state::<Hosts>();
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    skein::settings::set_app_value(path, "download_dir", Some(&dir))?;
    let _ = app.emit("hosts-changed", ());
    Ok(Some(dir))
}

/// The Files panel's "Set it up…" (SKEIN-37), once the user said yes: the host's login shell
/// reports its directory (OSC 7) from its next session on; lines added to ~/.bashrc or ~/.zshrc.
#[tauri::command]
pub async fn files_osc7_setup(window: WebviewWindow, app: AppHandle, host: String) -> Result<sftp::Osc7Setup, String> {
    let r = remote(&app, window.label(), &host).await?;
    r.setup_osc7().await
}

/// Downloads remote files or folders (the panel's selection, one transfer): into the download
/// folder (`download_dir`; a name taken keeps both), or, with `ask`, into a folder the user
/// picks. Returns the transfer's id, or None when cancelled.
#[tauri::command]
pub async fn files_download(window: WebviewWindow, app: AppHandle, files: State<'_, Files>, host: String, paths: Vec<String>, ask: bool) -> Result<Option<u64>, String> {
    if paths.is_empty() {
        return Err("nothing to download".into());
    }
    let r = remote(&app, window.label(), &host).await?;
    let dir = if ask {
        use tauri_plugin_dialog::DialogExt;
        let picked = window.dialog().file().set_parent(&window).set_title("Download into").blocking_pick_folder();
        match picked.and_then(|f| f.into_path().ok()) {
            Some(p) => p,
            None => return Ok(None),
        }
    } else {
        download_dir(&app)?
    };
    let mut sizes = Vec::with_capacity(paths.len());
    for p in &paths {
        sizes.push(r.size_of(p).await.map_err(failed)?);
    }
    let total: u64 = sizes.iter().sum();
    let names: Vec<String> = paths.iter().map(|p| sftp::base_name(p).to_string()).collect();
    let (id, stop) = start(&files);
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let remote = match paths.len() {
            1 => paths[0].clone(),
            n => format!("{} + {} more", paths[0], n - 1),
        };
        let mut t = Transfer { id, host, name: label(&names), up: false, done: 0, total, state: "running", error: None, path: None, remote };
        emit(&app2, &t);
        let before = AtomicU64::new(0);
        let last = Mutex::new(Instant::now());
        let mut result = Ok(());
        let mut first: Option<PathBuf> = None;
        for (path, size) in paths.iter().zip(&sizes) {
            let base = before.load(Ordering::Relaxed);
            let progress = |n: u64| {
                let mut l = last.lock().unwrap();
                if l.elapsed() >= Duration::from_millis(150) {
                    *l = Instant::now();
                    let mut u = t.clone();
                    u.done = base + n;
                    emit(&app2, &u);
                }
            };
            match r.download(path, &dir, Exists::Keep, &progress, &stop).await {
                Ok(p) => {
                    if first.is_none() {
                        first = p;
                    }
                    before.fetch_add(*size, Ordering::Relaxed);
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        // Reveal shows the first file (the others sit beside it).
        t.path = first.map(|p| p.display().to_string());
        finish(&app2, &mut t, before.load(Ordering::Relaxed), result);
    });
    Ok(Some(id))
}

/// One file or folder of a drag out of the panel (SKEIN-42). Read by the macOS drag only.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct DragItem {
    pub path: String,
    pub dir: bool,
}

/// Drag out to Finder or the desktop (SKEIN-42, owner 2026-12-15): the panel's selection, pulled
/// out of the list while the button is still down, becomes a native drag of file promises; each
/// is downloaded where it is dropped (`promise_download`). macOS; elsewhere an error says so.
#[tauri::command]
pub fn files_drag_out(window: WebviewWindow, host: String, items: Vec<DragItem>) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    crate::dragout::start(&window, host, items)
}

/// A promise of a drag out kept (SKEIN-42): downloads `remote` (a file or a folder) to exactly
/// `target`, the place the drop gave, as a transfer of its own in the panel's footer. Finder may
/// have given another name (one taken there): then it is fetched beside and renamed. macOS only.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) async fn promise_download(app: &AppHandle, window: &str, host: &str, remote_path: &str, target: &std::path::Path) -> Result<(), String> {
    let r = remote(app, window, host).await?;
    let dir = target.parent().ok_or("no folder to drop into")?.to_path_buf();
    let name = target.file_name().and_then(|n| n.to_str()).ok_or("no name to drop as")?.to_string();
    let size = r.size_of(remote_path).await.map_err(failed)?;
    let (id, stop) = start(&app.state::<Files>());
    let mut t = Transfer { id, host: host.to_string(), name: name.clone(), up: false, done: 0, total: size, state: "running", error: None, path: None, remote: remote_path.to_string() };
    emit(app, &t);
    let last = Mutex::new(Instant::now());
    let progress = |n: u64| {
        let mut l = last.lock().unwrap();
        if l.elapsed() >= Duration::from_millis(150) {
            *l = Instant::now();
            let mut u = t.clone();
            u.done = n;
            emit(app, &u);
        }
    };
    let result = if name == sftp::base_name(remote_path) {
        r.download(remote_path, &dir, Exists::Replace, &progress, &stop).await.map(|_| ())
    } else {
        let tmp = dir.join(format!(".skein-drop-{id}"));
        let got = match std::fs::create_dir(&tmp) {
            Ok(()) => r.download(remote_path, &tmp, Exists::Replace, &progress, &stop).await,
            Err(e) => Err(Failure::Other(e.to_string())),
        };
        let moved = got.and_then(|p| match p {
            Some(p) => std::fs::rename(&p, target).map_err(|e| Failure::Other(e.to_string())),
            None => Ok(()),
        });
        let _ = std::fs::remove_dir_all(&tmp);
        moved
    };
    t.path = Some(target.display().to_string());
    let ok = result.is_ok();
    let why = result.as_ref().err().map(|e| e.to_string());
    finish(app, &mut t, if ok { size } else { 0 }, result);
    match why {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

fn finish(app: &AppHandle, t: &mut Transfer, done: u64, result: Result<(), Failure>) {
    app.state::<Files>().stops.lock().unwrap().remove(&t.id);
    t.done = done;
    match result {
        Ok(()) => t.state = "done",
        Err(Failure::Stopped) => t.state = "stopped",
        Err(e) => {
            t.state = "failed";
            t.error = Some(e.to_string());
        }
    }
    emit(app, t);
    log_transfer(app, t);
}

/// The transfer's line in the host's transfers log (SKEIN-41, owner 2026-12-15): paths, size and
/// result, never contents. Not logged when logging has no folder; a failed write is only said.
fn log_transfer(app: &AppHandle, t: &Transfer) {
    let Some(root) = app.state::<crate::sessions::Sessions>().log_cfg.as_ref().map(|c| c.root.clone()) else { return };
    let result = match (t.state, &t.error) {
        ("failed", Some(e)) => format!("failed: {e}"),
        (s, _) => s.to_string(),
    };
    if let Err(e) = skein::logging::log_transfer(&root, &t.host, t.up, &t.remote, t.done, &result) {
        eprintln!("skein: transfers log of {}: {e}", t.host);
    }
}

#[tauri::command]
pub fn files_stop(files: State<'_, Files>, id: u64) {
    if let Some(s) = files.stops.lock().unwrap().get(&id) {
        s.store(true, Ordering::Relaxed);
    }
}

/// Shows a downloaded file in Finder (selected) or the file manager (its folder).
#[tauri::command]
pub fn files_reveal(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    // Only what the user downloaded: a path inside a folder they could pick, never a command.
    if !p.is_absolute() || !p.exists() {
        return Err("no such file".into());
    }
    reveal(&p)
}

/// Shows a file selected in Finder, or its folder in the file manager; a folder, opened.
pub fn reveal(p: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let r = if p.is_dir() {
        std::process::Command::new("/usr/bin/open").arg(p).spawn()
    } else {
        std::process::Command::new("/usr/bin/open").arg("-R").arg(p).spawn()
    };
    #[cfg(not(target_os = "macos"))]
    let r = std::process::Command::new("xdg-open").arg(if p.is_dir() { p } else { p.parent().unwrap_or(p) }).spawn();
    r.map(|mut c| {
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_go_under_the_home_when_the_system_names_no_folder() {
        let home = || Some(std::path::PathBuf::from("/home/me"));
        assert_eq!(super::downloads_or_home(None, home()).unwrap(), std::path::PathBuf::from("/home/me/Downloads"));
        assert_eq!(super::downloads_or_home(Some("/data/dl".into()), home()).unwrap(), std::path::PathBuf::from("/data/dl"));
        assert!(super::downloads_or_home(None, None).is_err());
    }

    #[test]
    fn a_typed_ftp_address_becomes_its_fields() {
        let p = ftp_url("ftps://backup@10.20.0.12/volume1/backup").unwrap().unwrap();
        assert_eq!((p.host.as_str(), p.port, p.user.as_str(), p.tls), ("10.20.0.12", 21, "backup", Tls::Explicit));
        assert_eq!(p.start.as_deref(), Some("/volume1/backup"));
        // Port 990 is implicit FTPS; plain ftp:// is unencrypted; no user is anonymous.
        assert_eq!(ftp_url("ftps://nas:990").unwrap().unwrap().tls, Tls::Implicit);
        let plain = ftp_url("FTP://cam:2121/").unwrap().unwrap();
        assert_eq!((plain.tls, plain.port, plain.user.as_str(), plain.start), (Tls::None, 2121, "anonymous", None));
        assert!(ftp_url("ftp://cam:port").unwrap().is_err());
        assert!(ftp_url("sftp://host").is_none() && ftp_url("prod-db-1").is_none());
    }
}

