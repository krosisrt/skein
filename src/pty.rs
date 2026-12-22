//! Sessions: the system `ssh`, or the login shell, in a pseudo-terminal (D2). Never an SSH
//! library for terminals. See DESIGN §3, "A session's life".
//!
//! A reader thread takes the PTY's bytes; a forwarder thread batches them (up to 16 KB, or
//! every 8 ms) and hands each batch first to the session's log, then to the sink (the UI).
//! The log is written here, so it does not depend on the window.
//!
//! **Flow control.** The UI acknowledges bytes once xterm.js has processed them ([`Session::ack`]).
//! While more than [`FLOW_HIGH`] bytes are unacknowledged, the forwarder waits, the bounded
//! channel fills, the reader stops reading, and the kernel blocks the program: a `cat` of a huge
//! file runs at the speed the terminal can show it, as in any terminal, and xterm.js never has
//! to drop data. If no acknowledgement comes for [`FLOW_STALL`] (a hidden or hung WebView), the
//! forwarder goes on regardless, so the log never stops for the window.

use crate::logging::SessionLog;
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::io::{Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Batches handed to the sink: at most this many bytes…
pub const BATCH_BYTES: usize = 16 * 1024;
/// …or whatever arrived within this time of the first byte.
pub const BATCH_WINDOW: Duration = Duration::from_millis(8);
/// Unacknowledged bytes above which output waits for the UI.
pub const FLOW_HIGH: u64 = 2 * 1024 * 1024;
/// How long output waits for an acknowledgement before going on without one.
pub const FLOW_STALL: Duration = Duration::from_secs(1);
/// Reader→forwarder chunks held at most (each up to 64 KB).
const READ_QUEUE: usize = 32;
/// Output quiet this long: the text log writes what is above the prompt (`SessionLog::settle`).
pub const SETTLE_AFTER: Duration = Duration::from_secs(1);

/// Bytes sent to the UI and not yet acknowledged.
#[derive(Default)]
struct Flow {
    unacked: Mutex<u64>,
    acked: Condvar,
}

impl Flow {
    /// Waits while the UI is behind, but never longer than FLOW_STALL without progress.
    fn wait_for_room(&self) {
        let mut unacked = self.unacked.lock().unwrap_or_else(|p| p.into_inner());
        while *unacked > FLOW_HIGH {
            let before = *unacked;
            let (guard, timeout) = self.acked.wait_timeout(unacked, FLOW_STALL).unwrap_or_else(|p| p.into_inner());
            unacked = guard;
            if timeout.timed_out() && *unacked >= before {
                // No progress: the UI is hidden or stuck. Stop counting until it acknowledges again.
                *unacked = 0;
                break;
            }
        }
    }

    fn sent(&self, n: usize) {
        *self.unacked.lock().unwrap_or_else(|p| p.into_inner()) += n as u64;
    }

    fn ack(&self, n: u64) {
        let mut unacked = self.unacked.lock().unwrap_or_else(|p| p.into_inner());
        *unacked = unacked.saturating_sub(n);
        self.acked.notify_all();
    }
}

/// What to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<std::path::PathBuf>,
}

impl Spec {
    /// The user's login shell (`$SHELL -l`, `/bin/sh` if unset), in the home folder.
    pub fn local_shell() -> Self {
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        Self { program: shell, args: vec!["-l".into()], env: term_env(), cwd: dirs::home_dir() }
    }

    /// Any program in the PTY (SKEIN-46: a local shell profile, a command, mosh): its words as
    /// they are, no shell between; `env` added to the terminal's own; home when `cwd` is none.
    pub fn program(program: &str, args: &[String], env: &[(String, String)], cwd: Option<std::path::PathBuf>) -> Self {
        let mut all = term_env();
        all.extend(env.iter().cloned());
        Self { program: program.to_string(), args: args.to_vec(), env: all, cwd: cwd.or_else(dirs::home_dir) }
    }

    /// `ssh` to a destination from [`Target`].
    pub fn ssh(target: &Target) -> Self {
        Self::ssh_with(target, &[]).expect("no options to refuse")
    }

    /// `ssh` with extra `-o Key=Value` options from skein's per-host settings (DESIGN §6:
    /// passed on the command line, never written to the ssh config). A key must be a plain
    /// keyword and a value one line, or the whole spec is refused.
    pub fn ssh_with(target: &Target, options: &[(String, String)]) -> Result<Self, String> {
        let mut args = Vec::new();
        for (k, v) in options {
            if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric()) || !k.starts_with(|c: char| c.is_ascii_alphabetic()) {
                return Err(format!("ssh option {k:?}: not a keyword"));
            }
            if v.chars().any(|c| c.is_control()) {
                return Err(format!("ssh option {k}: the value must be one line"));
            }
            args.push("-o".into());
            args.push(format!("{k}={v}"));
        }
        if let Some(port) = target.port {
            args.push("-p".into());
            args.push(port.to_string());
        }
        args.push(target.destination());
        Ok(Self { program: "ssh".into(), args, env: term_env(), cwd: dirs::home_dir() })
    }

    /// Adds arguments just before the destination, the last one (debug mode, SKEIN-17:
    /// `crate::logging::debug::ssh_args`).
    pub fn insert_before_destination(&mut self, extra: Vec<String>) {
        let at = self.args.len().saturating_sub(1);
        self.args.splice(at..at, extra);
    }
}

/// What an AppImage's launcher added to skein's environment, undone for the programs skein
/// starts (DESIGN §12). The AppImage runtime sets `APPIMAGE`, `APPDIR`, `ARGV0` and `OWD`; its
/// AppRun hooks point GTK, GIO, GDK and `XDG_DATA_DIRS` (and sometimes `PATH` and
/// `LD_LIBRARY_PATH`) into the mounted image, and force `GDK_BACKEND=x11`. A login shell or
/// `ssh` that inherited them would load the image's libraries and modules, not the system's.
///
/// Returns what to change: `None` removes the variable, `Some` sets the cleaned value. Empty
/// outside an AppImage (both `APPIMAGE` and `APPDIR` must be set).
pub fn appimage_env_fixes(vars: &[(String, String)]) -> Vec<(String, Option<String>)> {
    let get = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let (Some(_), Some(appdir)) = (get("APPIMAGE"), get("APPDIR")) else { return vec![] };
    let appdir = appdir.trim_end_matches('/');
    if appdir.is_empty() {
        return vec![];
    }
    let inside = |p: &str| p == appdir || p.starts_with(&format!("{appdir}/"));
    let mut out = Vec::new();
    for (k, v) in vars {
        if matches!(k.as_str(), "APPIMAGE" | "APPDIR" | "ARGV0" | "OWD" | "GDK_BACKEND") {
            out.push((k.clone(), None));
        } else if v.split(':').any(inside) {
            let kept: Vec<&str> = v.split(':').filter(|p| !p.is_empty() && !inside(p)).collect();
            out.push((k.clone(), if kept.is_empty() { None } else { Some(kept.join(":")) }));
        }
    }
    out
}

fn term_env() -> Vec<(String, String)> {
    vec![("TERM".into(), "xterm-256color".into()), ("COLORTERM".into(), "truecolor".into())]
}

/// An ssh destination typed by the user: a config alias, `host`, `user@host` or
/// `user@host:port` (DESIGN §4, quick connect).
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl Target {
    /// Parses what was typed. Refuses anything ssh could read as an option (a leading `-`),
    /// whitespace and control characters, so text from the palette can never add arguments.
    pub fn parse(input: &str) -> Result<Self, String> {
        let s = input.trim();
        if s.is_empty() {
            return Err("empty destination".into());
        }
        if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("a destination has no spaces".into());
        }
        let (user, rest) = match s.rsplit_once('@') {
            Some((u, r)) if !u.is_empty() => (Some(u.to_string()), r),
            Some(_) => return Err("empty user before @".into()),
            None => (None, s),
        };
        // host:port; an IPv6 literal goes in brackets: [::1]:22
        let (host, port) = if let Some(r) = rest.strip_prefix('[') {
            let (h, after) = r.split_once(']').ok_or("missing ] after an IPv6 address")?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p.parse::<u16>().map_err(|_| format!("bad port {p:?}"))?),
                None if after.is_empty() => None,
                None => return Err(format!("unexpected {after:?} after ]")),
            };
            (h.to_string(), port)
        } else {
            match rest.split_once(':') {
                Some((h, p)) => (h.to_string(), Some(p.parse::<u16>().map_err(|_| format!("bad port {p:?}"))?)),
                None => (rest.to_string(), None),
            }
        };
        if host.is_empty() {
            return Err("empty host".into());
        }
        if host.starts_with('-') || user.as_deref().is_some_and(|u| u.starts_with('-')) {
            return Err("a destination cannot start with -".into());
        }
        Ok(Self { user, host, port })
    }

    /// What ssh is given: `user@host`, or `host`.
    pub fn destination(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }

    /// A short label for the tab.
    pub fn label(&self) -> String {
        self.host.clone()
    }
}

/// Terminal size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl From<Size> for PtySize {
    fn from(s: Size) -> Self {
        PtySize { rows: s.rows.max(1), cols: s.cols.max(1), pixel_width: 0, pixel_height: 0 }
    }
}

/// How a session ended.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Exit {
    /// The exit code; 255 from ssh means the connection failed or dropped.
    pub code: u32,
    /// The signal that ended it, if any.
    pub signal: Option<String>,
}

/// What the sink receives.
#[derive(Debug, PartialEq)]
pub enum Event {
    Output(Vec<u8>),
    /// The log started a new part; this is its text file.
    LogPart(std::path::PathBuf),
    /// The log could not be written (sent once): the session goes on, unlogged from here.
    LogFailed(String),
    Exit(Exit),
}

/// A running session.
pub struct Session {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    log: Option<Arc<Mutex<SessionLog>>>,
    flow: Arc<Flow>,
    pid: Option<u32>,
}

impl Session {
    /// Starts `spec` in a new PTY of `size`. Output goes to `log` (if any), then to `sink`,
    /// from a background thread; the last event is always `Event::Exit`.
    pub fn spawn<F>(spec: &Spec, size: Size, log: Option<SessionLog>, mut sink: F) -> std::io::Result<Self>
    where
        F: FnMut(Event) + Send + 'static,
    {
        let pair = native_pty_system().openpty(size.into()).map_err(other)?;
        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        let inherited: Vec<(String, String)> = std::env::vars().collect();
        for (k, v) in appimage_env_fixes(&inherited) {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            }
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        if let Some(d) = &spec.cwd {
            cmd.cwd(d);
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(other)?;
        // Our copy of the slave must close, or the reader never sees the end.
        drop(pair.slave);

        let pid = child.process_id();
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader().map_err(other)?;
        let writer = pair.master.take_writer().map_err(other)?;
        let log = log.map(|l| Arc::new(Mutex::new(l)));

        let flow = Arc::new(Flow::default());
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(READ_QUEUE);
        std::thread::Builder::new().name("pty-read".into()).spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break, // EOF, or EIO on Linux once the child is gone
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        })?;

        let flog = log.clone();
        let fflow = flow.clone();
        std::thread::Builder::new().name("pty-forward".into()).spawn(move || {
            let mut log_failed = false;
            let mut emit = |batch: Vec<u8>| {
                // The log first: it never waits for the window.
                let mut new_part = None;
                let mut failure = None;
                if let Some(l) = &flog {
                    match l.lock().unwrap_or_else(|p| p.into_inner()).output(&batch) {
                        Ok(p) => new_part = p,
                        Err(e) if !log_failed => {
                            log_failed = true;
                            eprintln!("skein: log write failed: {e}");
                            failure = Some(e.to_string());
                        }
                        Err(_) => {}
                    }
                }
                fflow.wait_for_room();
                fflow.sent(batch.len());
                sink(Event::Output(batch));
                if let Some(p) = new_part {
                    sink(Event::LogPart(p));
                }
                if let Some(e) = failure {
                    sink(Event::LogFailed(e));
                }
            };
            // Waits for output; once it has been quiet for SETTLE_AFTER, settles the text log
            // and waits without a timeout until more comes.
            let mut quiet = true;
            'outer: loop {
                let first = if quiet {
                    match rx.recv() {
                        Ok(b) => b,
                        Err(_) => break,
                    }
                } else {
                    match rx.recv_timeout(SETTLE_AFTER) {
                        Ok(b) => b,
                        Err(RecvTimeoutError::Timeout) => {
                            // A failed write here fails the next output's too, which reports it.
                            if let Some(l) = &flog {
                                let _ = l.lock().unwrap_or_else(|p| p.into_inner()).settle();
                            }
                            quiet = true;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                };
                quiet = false;
                let mut batch = first;
                let deadline = Instant::now() + BATCH_WINDOW;
                while batch.len() < BATCH_BYTES {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(left) {
                        Ok(more) => batch.extend_from_slice(&more),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            emit(batch);
                            break 'outer;
                        }
                    }
                }
                emit(batch);
            }
            let exit = wait_exit(child.as_mut());
            if let Some(l) = &flog {
                let how = match &exit.signal {
                    Some(s) => format!("signal {s}"),
                    None => format!("exit {}", exit.code),
                };
                let _ = l.lock().unwrap_or_else(|p| p.into_inner()).finish(&how);
            }
            sink(Event::Exit(exit));
        })?;

        Ok(Self {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(killer),
            log,
            flow,
            pid,
        })
    }

    /// Sends input (keystrokes, paste) to the program. Never logged (D7).
    pub fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        let mut w = self.writer.lock().unwrap_or_else(|p| p.into_inner());
        w.write_all(bytes)?;
        w.flush()
    }

    /// The UI has processed `bytes` of output (flow control, see the module docs).
    pub fn ack(&self, bytes: u64) {
        self.flow.ack(bytes);
    }

    /// Resizes the PTY (ssh passes it on to the remote) and records it in the log.
    pub fn resize(&self, size: Size) -> std::io::Result<()> {
        self.master.lock().unwrap_or_else(|p| p.into_inner()).resize(size.into()).map_err(other)?;
        if let Some(l) = &self.log {
            l.lock().unwrap_or_else(|p| p.into_inner()).resize(size.cols, size.rows)?;
        }
        Ok(())
    }

    /// The log files being written now (text, recording).
    pub fn log_paths(&self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        self.log.as_ref().map(|l| {
            let l = l.lock().unwrap_or_else(|p| p.into_inner());
            let (t, c) = l.paths();
            (t.to_path_buf(), c.to_path_buf())
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// The folder this session is in now (SKEIN-61): that of the program in the foreground (a
    /// shell started in the shell), or, when the system does not tell (sudo's), the shell's own.
    pub fn cwd(&self) -> Option<std::path::PathBuf> {
        #[cfg(unix)]
        let front = self.master.lock().unwrap_or_else(|p| p.into_inner()).process_group_leader().and_then(|p| u32::try_from(p).ok());
        #[cfg(not(unix))]
        let front = None;
        front.into_iter().chain(self.pid).find_map(crate::localpath::cwd_of)
    }

    /// The app is quitting: ends the program and finishes the log now, without waiting for
    /// the forwarder (the process may exit before it runs). Found on the Mac: ⌘Q lost the text
    /// log's last screen and footer.
    pub fn shutdown(&self) {
        // The footer first, then the kill: killed first, the forwarder could see the exit and
        // write its own footer before this one (a race CI caught).
        if let Some(l) = &self.log {
            if let Err(e) = l.lock().unwrap_or_else(|p| p.into_inner()).finish("app quit") {
                eprintln!("skein: could not finish a log: {e}");
            }
        }
        self.kill();
    }

    /// Ends the program (the forwarder then reports its exit).
    pub fn kill(&self) {
        let _ = self.killer.lock().unwrap_or_else(|p| p.into_inner()).kill();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill();
    }
}

fn wait_exit(child: &mut (dyn Child + Send + Sync)) -> Exit {
    match child.wait() {
        Ok(st) => Exit { code: st.exit_code(), signal: st.signal().map(str::to_string) },
        Err(_) => Exit { code: u32::MAX, signal: None },
    }
}

fn other(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

#[cfg(all(test, unix))]
mod tests {
    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn appimage_env_is_undone_for_children() {
        let vars = env(&[
            ("APPIMAGE", "/home/u/Skein.AppImage"),
            ("APPDIR", "/tmp/.mount_SkeinAb12"),
            ("ARGV0", "./Skein.AppImage"),
            ("OWD", "/home/u"),
            ("GDK_BACKEND", "x11"),
            ("XDG_DATA_DIRS", "/tmp/.mount_SkeinAb12/usr/share:/usr/local/share:/usr/share"),
            ("PATH", "/tmp/.mount_SkeinAb12/usr/bin:/usr/bin:/bin"),
            ("GDK_PIXBUF_MODULE_FILE", "/tmp/.mount_SkeinAb12/usr/lib/loaders.cache"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_SkeinAb12/usr/lib:"),
            ("HOME", "/home/u"),
            ("NOT_INSIDE", "/tmp/.mount_SkeinAb12-other/x"),
        ]);
        let mut got = super::appimage_env_fixes(&vars);
        got.sort();
        let s = |k: &str, v: Option<&str>| (k.to_string(), v.map(str::to_string));
        let mut want = vec![
            s("APPDIR", None),
            s("APPIMAGE", None),
            s("ARGV0", None),
            s("GDK_BACKEND", None),
            s("GDK_PIXBUF_MODULE_FILE", None),
            s("LD_LIBRARY_PATH", None),
            s("OWD", None),
            s("PATH", Some("/usr/bin:/bin")),
            s("XDG_DATA_DIRS", Some("/usr/local/share:/usr/share")),
        ];
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn outside_an_appimage_nothing_changes() {
        // APPDIR alone (set by some other tool) is not an AppImage.
        let vars = env(&[("APPDIR", "/opt/x"), ("PATH", "/opt/x/bin:/usr/bin"), ("GDK_BACKEND", "wayland")]);
        assert!(super::appimage_env_fixes(&vars).is_empty());
    }

    use super::*;
    use crate::logging::{LogConfig, LogMeta};

    const SIZE: Size = Size { cols: 80, rows: 24 };

    fn sh(script: &str) -> Spec {
        Spec { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], env: term_env(), cwd: None }
    }

    /// Runs a session to its end; returns all output and the exit.
    fn run(spec: &Spec, log: Option<SessionLog>, input: Option<&[u8]>) -> (Vec<u8>, Exit) {
        let (tx, rx) = mpsc::channel();
        let s = Session::spawn(spec, SIZE, log, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        if let Some(i) = input {
            s.write(i).unwrap();
        }
        collect(&rx, s)
    }

    fn collect(rx: &mpsc::Receiver<Event>, s: Session) -> (Vec<u8>, Exit) {
        let mut out = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("session did not end") {
                Event::Output(b) => out.extend(b),
                Event::LogPart(_) | Event::LogFailed(_) => {}
                Event::Exit(x) => {
                    drop(s);
                    return (out, x);
                }
            }
        }
    }

    #[test]
    fn output_and_exit_code() {
        let (out, exit) = run(&sh("printf hello; exit 3"), None, None);
        assert_eq!(String::from_utf8_lossy(&out), "hello");
        assert_eq!(exit, Exit { code: 3, signal: None });
    }

    #[test]
    fn input_reaches_the_program() {
        let (out, exit) = run(&sh("read l; echo \"got:$l\""), None, Some(b"abc\r"));
        assert!(String::from_utf8_lossy(&out).contains("got:abc"), "{:?}", String::from_utf8_lossy(&out));
        assert_eq!(exit.code, 0);
    }

    #[test]
    fn term_is_set() {
        let (out, _) = run(&sh("printf '%s %s' \"$TERM\" \"$COLORTERM\""), None, None);
        assert_eq!(String::from_utf8_lossy(&out), "xterm-256color truecolor");
    }

    #[test]
    fn resize_reaches_the_program() {
        let (tx, rx) = mpsc::channel();
        // Waits for a line on stdin, so the resize happens before stty runs.
        let s = Session::spawn(&sh("read go; stty size"), SIZE, None, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        s.resize(Size { cols: 100, rows: 30 }).unwrap();
        s.write(b"\r").unwrap();
        let (out, _) = collect(&rx, s);
        assert!(String::from_utf8_lossy(&out).contains("30 100"), "{:?}", String::from_utf8_lossy(&out));
    }

    #[test]
    fn kill_ends_the_session() {
        let (tx, rx) = mpsc::channel();
        let s = Session::spawn(&sh("sleep 30"), SIZE, None, move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        s.kill();
        let (_, exit) = collect(&rx, s);
        assert!(exit.signal.is_some() || exit.code != 0, "{exit:?}");
    }

    #[test]
    fn missing_program_fails_to_spawn_or_exits_nonzero() {
        let spec = Spec { program: "/nonexistent/skein-test".into(), args: vec![], env: vec![], cwd: None };
        let (tx, rx) = mpsc::channel();
        match Session::spawn(&spec, SIZE, None, move |e| {
            let _ = tx.send(e);
        }) {
            Err(_) => {}
            Ok(s) => assert_ne!(collect(&rx, s).1.code, 0),
        }
    }

    /// DESIGN §14 M1: the log is complete after a large burst of output. 200 000 numbered
    /// lines (~10 MB through the PTY); the 100 MB run is the UI's check on the Mac.
    #[test]
    fn log_is_complete_after_a_large_burst() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.timestamps = false;
        let meta = LogMeta { host: "local".into(), tab: "burst".into(), user_host: None, cols: 80, rows: 24 };
        let log = SessionLog::create(cfg, meta).unwrap();
        let script = "awk 'BEGIN { for (i = 0; i < 200000; i++) print \"line \" i \" padding-padding-padding\" }'";
        let (out, exit) = run(&sh(script), Some(log), None);
        assert_eq!(exit.code, 0);
        let shown = String::from_utf8_lossy(&out).lines().filter(|l| l.starts_with("line ")).count();
        assert_eq!(shown, 200_000, "the sink saw every line");

        let dir = tmp.path().join("local");
        let mut text = String::new();
        let mut parts = 0;
        let mut entries: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in entries.iter().filter(|p| p.extension().is_some_and(|x| x == "log")) {
            parts += 1;
            text.push_str(&std::fs::read_to_string(p).unwrap());
        }
        assert_eq!(parts, 1, "10 MB stays under the 50 MB part size");
        let logged: Vec<&str> = text.lines().filter(|l| l.starts_with("line ")).collect();
        assert_eq!(logged.len(), 200_000, "the text log has every line");
        assert_eq!(logged[0], "line 0 padding-padding-padding");
        assert_eq!(logged[199_999], "line 199999 padding-padding-padding");
        assert!(text.lines().last().unwrap().starts_with("# skein: session ended (exit 0)"));

        let cast_path = entries.iter().find(|p| p.extension().is_some_and(|x| x == "cast")).unwrap();
        let cast = std::fs::read_to_string(cast_path).unwrap();
        let mut replay = String::new();
        for l in cast.lines().skip(1) {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            if v[1] == "o" {
                replay.push_str(v[2].as_str().unwrap());
            }
        }
        assert_eq!(replay.as_bytes(), &out[..], "the recording replays exactly what was shown");
    }

    /// Without acknowledgements the output still arrives (after the stall timeout), and the log
    /// is complete: a hidden window never stops a session.
    #[test]
    fn output_goes_on_without_acks() {
        let (out, exit) = run(&sh("head -c 6000000 /dev/zero | tr '\\0' x; echo"), None, None);
        assert_eq!(exit.code, 0);
        assert_eq!(out.iter().filter(|b| **b == b'x').count(), 6_000_000);
    }

    /// With prompt acknowledgements no stall happens: 6 MB arrives well under the stall timeouts.
    #[test]
    fn acks_keep_output_flowing() {
        let (tx, rx) = mpsc::channel();
        let s = Arc::new(Mutex::new(None::<Arc<Session>>));
        let s2 = s.clone();
        let session = Arc::new(
            Session::spawn(&sh("head -c 6000000 /dev/zero | tr '\\0' x; echo"), SIZE, None, move |e| {
                if let Event::Output(b) = &e {
                    if let Some(sess) = s2.lock().unwrap().as_ref() {
                        sess.ack(b.len() as u64);
                    }
                }
                let _ = tx.send(e);
            })
            .unwrap(),
        );
        *s.lock().unwrap() = Some(session.clone());
        let started = Instant::now();
        let mut n = 0;
        while let Event::Output(b) = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            n += b.iter().filter(|c| **c == b'x').count();
        }
        assert_eq!(n, 6_000_000);
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
        *s.lock().unwrap() = None;
    }

    #[test]
    fn flow_waits_until_acked() {
        let f = Arc::new(Flow::default());
        f.sent((FLOW_HIGH + 1) as usize);
        let f2 = f.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            f2.ack(FLOW_HIGH);
        });
        let started = Instant::now();
        f.wait_for_room();
        let waited = started.elapsed();
        t.join().unwrap();
        assert!(waited >= Duration::from_millis(90) && waited < FLOW_STALL, "{waited:?}");
    }

    #[test]
    fn flow_gives_up_on_a_silent_ui() {
        let f = Flow::default();
        f.sent((FLOW_HIGH * 2) as usize);
        let started = Instant::now();
        f.wait_for_room();
        assert!(started.elapsed() >= FLOW_STALL);
        assert_eq!(*f.unacked.lock().unwrap(), 0);
    }

    /// Found on the Mac (2026-12-13): a session still running, its output quiet; the text log
    /// has the lines above the prompt without waiting for them to scroll off.
    #[test]
    fn quiet_output_reaches_the_log() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.timestamps = false;
        let meta = LogMeta { host: "local".into(), tab: "quiet".into(), user_host: None, cols: 80, rows: 24 };
        let log = SessionLog::create(cfg, meta).unwrap();
        let (tx, rx) = mpsc::channel();
        let s = Session::spawn(&sh("echo settled-line; sleep 30"), SIZE, Some(log), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains("settled-line") {
            if let Event::Output(b) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                seen.extend(b);
            }
        }
        let (text_path, _) = s.log_paths().unwrap();
        let deadline = Instant::now() + SETTLE_AFTER + Duration::from_secs(5);
        let text = loop {
            let text = std::fs::read_to_string(&text_path).unwrap();
            if text.lines().any(|l| l == "settled-line") || Instant::now() > deadline {
                break text;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(text.lines().any(|l| l == "settled-line"), "{text}");
        assert!(!text.contains("# skein: session ended"), "the session is still running: {text}");
        s.shutdown();
        let text = std::fs::read_to_string(&text_path).unwrap();
        assert_eq!(text.lines().filter(|l| *l == "settled-line").count(), 1, "{text}");
    }

    /// Quitting the app with a session open: the log has the last screen and the footer at once.
    #[test]
    fn shutdown_finishes_the_log() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = LogConfig::with_root(tmp.path().to_path_buf());
        cfg.timestamps = false;
        let meta = LogMeta { host: "local".into(), tab: "quit".into(), user_host: None, cols: 80, rows: 24 };
        let log = SessionLog::create(cfg, meta).unwrap();
        let (tx, rx) = mpsc::channel();
        let s = Session::spawn(&sh("echo before-quit; sleep 30"), SIZE, Some(log), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        // Wait until the output has been through the log.
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains("before-quit") {
            if let Event::Output(b) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                seen.extend(b);
            }
        }
        let (text_path, _) = s.log_paths().unwrap();
        s.shutdown();
        let text = std::fs::read_to_string(&text_path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"before-quit"), "{text}");
        assert!(lines.last().unwrap().starts_with("# skein: session ended (app quit)"), "{text}");
        // The forwarder's own finish (after the kill) does not write a second footer.
        drop(s);
        std::thread::sleep(Duration::from_millis(300));
        let again = std::fs::read_to_string(&text_path).unwrap();
        assert_eq!(again.matches("# skein: session ended").count(), 1, "{again}");
    }

    #[test]
    fn ssh_spec_from_target() {
        let t = Target::parse("deploy@db1.example:2222").unwrap();
        let s = Spec::ssh(&t);
        assert_eq!(s.program, "ssh");
        assert_eq!(s.args, ["-p", "2222", "deploy@db1.example"]);
        assert_eq!(Spec::ssh(&Target::parse("prod-db-1").unwrap()).args, ["prod-db-1"]);
    }

    #[test]
    fn ssh_options_from_settings() {
        let t = Target::parse("prod-db-1").unwrap();
        let s = Spec::ssh_with(&t, &[("ServerAliveInterval".into(), "15".into())]).unwrap();
        assert_eq!(s.args, ["-o", "ServerAliveInterval=15", "prod-db-1"]);
        assert!(Spec::ssh_with(&t, &[("Proxy Command".into(), "x".into())]).is_err());
        assert!(Spec::ssh_with(&t, &[("-oX".into(), "x".into())]).is_err());
        assert!(Spec::ssh_with(&t, &[("User".into(), "a\nHost evil".into())]).is_err());
    }

    #[test]
    fn debug_arguments_go_just_before_the_destination() {
        let t = Target::parse("deploy@db1.example:2222").unwrap();
        let mut s = Spec::ssh_with(&t, &[("ServerAliveInterval".into(), "15".into())]).unwrap();
        s.insert_before_destination(vec!["-vv".into(), "-E".into(), "/l/x.log".into()]);
        assert_eq!(s.args, ["-o", "ServerAliveInterval=15", "-p", "2222", "-vv", "-E", "/l/x.log", "deploy@db1.example"]);
    }
}

#[cfg(test)]
mod target_tests {
    use super::Target;

    #[test]
    fn parses_quick_connect_forms() {
        let t = |s: &str| Target::parse(s).unwrap();
        assert_eq!(t("prod-db-1"), Target { user: None, host: "prod-db-1".into(), port: None });
        assert_eq!(t("root@10.0.0.5"), Target { user: Some("root".into()), host: "10.0.0.5".into(), port: None });
        assert_eq!(t("a@b:22"), Target { user: Some("a".into()), host: "b".into(), port: Some(22) });
        assert_eq!(t("[::1]:2200"), Target { user: None, host: "::1".into(), port: Some(2200) });
        assert_eq!(t("u@[fe80::1]"), Target { user: Some("u".into()), host: "fe80::1".into(), port: None });
        // The last @ splits: user names may hold @ (domain accounts).
        assert_eq!(t("me@corp.example@jump"), Target { user: Some("me@corp.example".into()), host: "jump".into(), port: None });
    }

    #[test]
    fn refuses_what_could_become_an_option() {
        for bad in ["-oProxyCommand=evil", "-p", "x@-oProxyCommand=y", "-u@h", "host name", "a\nb", "", "@h", "h:99999", "h:", "[::1"] {
            assert!(Target::parse(bad).is_err(), "{bad:?} should be refused");
        }
    }
}
