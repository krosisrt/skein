//! SFTP (SKEIN-24, docs/sftp/PLAN.md): a host's files over the system `ssh`'s sftp subsystem.
//! `ssh -s <host> sftp` is the pipe (D2: the user's whole config, agents and logins, as for the
//! tabs); Skein speaks the protocol over its stdin and stdout with russh-sftp's client.
//!
//! Remote paths are POSIX strings (`/var/log`); local ones `Path`s. Transfers copy in chunks,
//! report their progress and stop when asked; a target that exists is a choice
//! ([`Exists`]), never overwritten silently.

use russh_sftp::client::SftpSession;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

/// One entry of a remote folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    /// Seconds since 1970, when the server says.
    pub modified: Option<u64>,
    /// The mode bits, when the server says.
    pub mode: Option<u32>,
}

/// What to do when the target of a transfer exists already.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Exists {
    /// Stop with [`Failure::Exists`], so the user is asked.
    Ask,
    Replace,
    /// `name 2.ext`, `name 3.ext`…
    Keep,
    Skip,
}

/// Why a step failed.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The target exists (with [`Exists::Ask`]): its name.
    Exists(String),
    Stopped,
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Exists(n) => write!(f, "{n} exists already"),
            Failure::Stopped => write!(f, "stopped"),
            Failure::Other(e) => f.write_str(e),
        }
    }
}

pub(crate) fn other(e: impl std::fmt::Display) -> Failure {
    Failure::Other(e.to_string())
}

/// A folder's order in the Files panel: folders first, then by name (case aside). FTP lists in
/// the same order (`crate::ftp`, SKEIN-41).
pub(crate) fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

// ----- The shell reporting its directory (SKEIN-37) -----

/// The first line of what Skein adds to a shell's startup file: how it knows the lines are there.
pub const OSC7_MARK: &str = "# Added by Skein: report the current directory (OSC 7), for its Files panel to follow.";

/// The startup file under the home and the lines that make `shell` (a login shell's name, `bash`
/// or `zsh`) report its directory at each prompt; None for another shell.
pub fn osc7_lines(shell: &str) -> Option<(&'static str, String)> {
    let body = match shell {
        "bash" => (
            ".bashrc",
            r#"__skein_osc7() { printf '\033]7;file://%s%s\033\\' "$HOSTNAME" "$PWD"; }
case ";${PROMPT_COMMAND};" in *";__skein_osc7;"*) ;; *) PROMPT_COMMAND="__skein_osc7${PROMPT_COMMAND:+;$PROMPT_COMMAND}" ;; esac"#,
        ),
        "zsh" => (
            ".zshrc",
            r#"__skein_osc7() { printf '\033]7;file://%s%s\033\\' "$HOST" "$PWD" }
autoload -Uz add-zsh-hook && add-zsh-hook precmd __skein_osc7"#,
        ),
        _ => return None,
    };
    Some((body.0, format!("{OSC7_MARK}\n{}\n", body.1)))
}

/// The login shell's name (`bash`) of the user whose home is `home`, from the text of the host's
/// `/etc/passwd` (`name:x:uid:gid:gecos:home:shell`).
pub fn login_shell(passwd: &str, home: &str) -> Option<String> {
    let home = home.trim_end_matches('/');
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() >= 7 && f[5].trim_end_matches('/') == home).then(|| base_name(f[6].trim()).to_string()).filter(|s| !s.is_empty())
    })
}

/// What [`Remote::setup_osc7`] did.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "done", rename_all = "lowercase")]
pub enum Osc7Setup {
    /// The lines were added to `file`.
    Added { file: String },
    /// `file` had them already.
    There { file: String },
}

/// A startup file read before an append: anything larger is not one Skein should touch.
const RC_MAX: u64 = 1024 * 1024;

/// The ssh command line: the sftp subsystem, keep-alive, a login that may ask (askpass).
/// `config`: an ssh config file (tests); none reads the user's own.
pub fn ssh_args(host: &str, config: Option<&Path>) -> Result<Vec<String>, String> {
    ssh_args_with(host, config, &[])
}

/// [`ssh_args`] with a Skein-only host's fields as `-o` options first (`crate::connect`).
pub fn ssh_args_with(host: &str, config: Option<&Path>, options: &[(String, String)]) -> Result<Vec<String>, String> {
    if host.is_empty() || host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{host:?} is not a host"));
    }
    let mut a: Vec<String> = Vec::new();
    if let Some(c) = config {
        a.extend(["-F".into(), c.display().to_string()]);
    }
    a.push("-s".into());
    for (k, v) in options {
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric()) || v.chars().any(|c| c.is_control()) {
            return Err(format!("ssh option {k:?}: not one"));
        }
        a.extend(["-o".into(), format!("{k}={v}")]);
    }
    for o in ["BatchMode=no", "ServerAliveInterval=15", "ServerAliveCountMax=3"] {
        a.extend(["-o".into(), o.into()]);
    }
    a.extend([host.into(), "sftp".into()]);
    Ok(a)
}

/// A remote path joined with a name.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The last part of a remote path.
pub fn base_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// `name 2.ext`, `name 3.ext`…: the `n`th name for a copy that keeps both.
pub fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} {n}.{ext}"),
        _ => format!("{name} {n}"),
    }
}

/// A host's files: the ssh process and the SFTP session over it.
pub struct Remote {
    session: SftpSession,
    child: Mutex<Option<Child>>,
    stderr: Arc<Mutex<String>>,
}

const CHUNK: usize = 64 * 1024;
const LOGIN_WAIT_SECS: u64 = 330;
const REQUEST_SECS: u64 = 30;

impl Remote {
    /// Starts `ssh -s <host> sftp` with `env` (Skein's askpass, DESIGN §8) and opens the session.
    pub async fn connect(host: &str, config: Option<&Path>, env: &[(String, String)]) -> Result<Remote, String> {
        Self::connect_with(host, config, env, &[]).await
    }

    /// [`Remote::connect`] for a host Skein runs with its own fields (`crate::connect`).
    pub async fn connect_with(host: &str, config: Option<&Path>, env: &[(String, String)], options: &[(String, String)]) -> Result<Remote, String> {
        let mut child = Command::new("ssh")
            .args(ssh_args_with(host, config, options)?)
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("ssh: {e}"))?;
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let keep = stderr.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut k = keep.lock().unwrap_or_else(|p| p.into_inner());
                    k.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if k.len() > 4096 {
                        let cut = (k.len() - 4096..k.len()).find(|i| k.is_char_boundary(*i)).unwrap_or(0);
                        k.drain(..cut);
                    }
                }
            });
        }
        let (Some(out), Some(inp)) = (child.stdout.take(), child.stdin.take()) else {
            return Err("ssh: no pipes".into());
        };
        // The first request waits for the login (Skein's dialog waits 300 s for an answer); the
        // others get 30 s each.
        let cfg = russh_sftp::client::Config { request_timeout_secs: LOGIN_WAIT_SECS, ..Default::default() };
        match SftpSession::new_with_config(tokio::io::join(out, inp), cfg).await {
            Ok(session) => {
                session.set_timeout(REQUEST_SECS);
                Ok(Remote { session, child: Mutex::new(Some(child)), stderr })
            }
            Err(e) => {
                // ssh's own reason (a refused login, an unknown host) says more than the protocol's.
                let _ = child.wait().await;
                let said = last_line(&stderr.lock().unwrap_or_else(|p| p.into_inner()));
                Err(if said.is_empty() { format!("sftp: {e}") } else { said })
            }
        }
    }

    /// The folder a login starts in.
    pub async fn home(&self) -> Result<String, Failure> {
        self.session.canonicalize(".").await.map_err(other)
    }

    pub async fn canonical(&self, path: &str) -> Result<String, Failure> {
        self.session.canonicalize(path).await.map_err(other)
    }

    /// A folder's entries: folders first, then by name (case aside); `.` and `..` left out.
    pub async fn list(&self, path: &str) -> Result<Vec<Entry>, Failure> {
        let dir = self.session.read_dir(path).await.map_err(other)?;
        let mut out: Vec<Entry> = dir
            .map(|e| {
                let m = e.metadata();
                let name = e.file_name();
                Entry { name, dir: m.is_dir(), link: m.is_symlink(), size: m.size.unwrap_or(0), modified: m.mtime.map(u64::from), mode: m.permissions }
            })
            .filter(|e| e.name != "." && e.name != "..")
            .collect();
        // A link to a folder opens as one.
        for e in out.iter_mut().filter(|e| e.link) {
            if let Ok(m) = self.session.metadata(join(path, &e.name)).await {
                e.dir = m.is_dir();
            }
        }
        sort(&mut out);
        Ok(out)
    }

    pub async fn exists(&self, path: &str) -> bool {
        self.session.try_exists(path).await.unwrap_or(false)
    }

    /// A small text file's contents (at most `max` bytes, else an error).
    pub async fn read_text(&self, path: &str, max: u64) -> Result<String, Failure> {
        let m = self.session.metadata(path).await.map_err(other)?;
        if m.size.unwrap_or(0) > max {
            return Err(other(format!("{path} is larger than {max} bytes")));
        }
        let bytes = self.session.read(path).await.map_err(other)?;
        String::from_utf8(bytes).map_err(|_| other(format!("{path} is not text")))
    }

    /// Adds `text` at the end of the file at `path`, created when missing.
    pub async fn append(&self, path: &str, text: &str) -> Result<(), Failure> {
        use russh_sftp::protocol::OpenFlags;
        let mut f = self
            .session
            .open_with_flags(path, OpenFlags::WRITE | OpenFlags::APPEND | OpenFlags::CREATE)
            .await
            .map_err(other)?;
        f.write_all(text.as_bytes()).await.map_err(other)?;
        f.shutdown().await.map_err(other)?;
        Ok(())
    }

    /// Makes the login shell report its directory at each prompt (SKEIN-37: the Files panel's
    /// "Set it up", asked first): the lines of [`osc7_lines`] at the end of `~/.bashrc` or
    /// `~/.zshrc`, unless they are there already. The shell is the login shell `/etc/passwd`
    /// gives for this home.
    pub async fn setup_osc7(&self) -> Result<Osc7Setup, String> {
        let home = self.home().await.map_err(|e| e.to_string())?;
        let passwd = self.read_text("/etc/passwd", RC_MAX).await.map_err(|e| format!("/etc/passwd: {e}"))?;
        let shell = login_shell(&passwd, &home).ok_or("Skein cannot tell this account's login shell (it is not in /etc/passwd)")?;
        let (rc, lines) = osc7_lines(&shell).ok_or_else(|| format!("Skein can set this up for bash and zsh; this account's shell is {shell}"))?;
        let path = join(&home, rc);
        let file = format!("~/{rc}");
        let before = if self.exists(&path).await { self.read_text(&path, RC_MAX).await.map_err(|e| e.to_string())? } else { String::new() };
        if before.contains(OSC7_MARK) {
            return Ok(Osc7Setup::There { file });
        }
        let lead = if before.is_empty() || before.ends_with("\n\n") { "" } else if before.ends_with('\n') { "\n" } else { "\n\n" };
        self.append(&path, &format!("{lead}{lines}")).await.map_err(|e| e.to_string())?;
        Ok(Osc7Setup::Added { file })
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), Failure> {
        self.session.create_dir(path).await.map_err(other)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), Failure> {
        if self.exists(to).await {
            return Err(Failure::Exists(base_name(to).into()));
        }
        self.session.rename(from, to).await.map_err(other)
    }

    /// Deletes a file, or a folder with everything in it.
    pub async fn remove(&self, path: &str) -> Result<(), Failure> {
        let m = self.session.symlink_metadata(path).await.map_err(other)?;
        if !m.is_dir() {
            return self.session.remove_file(path).await.map_err(other);
        }
        // Depth first, without recursion in async: a stack of folders, emptied then removed.
        let mut stack = vec![(path.to_string(), false)];
        while let Some((dir, seen)) = stack.pop() {
            if seen {
                self.session.remove_dir(&dir).await.map_err(other)?;
                continue;
            }
            stack.push((dir.clone(), true));
            for e in self.list_raw(&dir).await? {
                let p = join(&dir, &e.name);
                if e.dir && !e.link {
                    stack.push((p, false));
                } else {
                    self.session.remove_file(&p).await.map_err(other)?;
                }
            }
        }
        Ok(())
    }

    /// As [`Remote::list`], links not followed.
    async fn list_raw(&self, path: &str) -> Result<Vec<Entry>, Failure> {
        let dir = self.session.read_dir(path).await.map_err(other)?;
        Ok(dir
            .map(|e| {
                let m = e.metadata();
                Entry { name: e.file_name(), dir: m.is_dir(), link: m.is_symlink(), size: m.size.unwrap_or(0), modified: None, mode: None }
            })
            .filter(|e| e.name != "." && e.name != "..")
            .collect())
    }

    /// Where a remote target goes under `exists`: its path, or None to skip.
    async fn remote_target(&self, dir: &str, name: &str, exists: Exists) -> Result<Option<String>, Failure> {
        let p = join(dir, name);
        if !self.exists(&p).await {
            return Ok(Some(p));
        }
        match exists {
            Exists::Ask => Err(Failure::Exists(name.into())),
            Exists::Replace => Ok(Some(p)),
            Exists::Skip => Ok(None),
            Exists::Keep => {
                for n in 2.. {
                    let q = join(dir, &numbered(name, n));
                    if !self.exists(&q).await {
                        return Ok(Some(q));
                    }
                }
                unreachable!()
            }
        }
    }

    /// Uploads a local file or folder into the remote folder `dir`. `progress` gets the bytes
    /// sent so far. Returns the remote path, or None when skipped.
    pub async fn upload(&self, local: &Path, dir: &str, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<String>, Failure> {
        let name = local.file_name().and_then(|n| n.to_str()).ok_or_else(|| other("not a file name"))?.to_string();
        let Some(target) = self.remote_target(dir, &name, exists).await? else { return Ok(None) };
        let mut sent = 0u64;
        if local.is_dir() {
            if !self.exists(&target).await {
                self.mkdir(&target).await?;
            }
            let mut stack = vec![(local.to_path_buf(), target.clone())];
            while let Some((from, to)) = stack.pop() {
                for e in std::fs::read_dir(&from).map_err(other)?.flatten() {
                    let Some(n) = e.file_name().to_str().map(str::to_string) else { continue };
                    let p = e.path();
                    let q = join(&to, &n);
                    let t = e.file_type().map_err(other)?;
                    if t.is_dir() {
                        if !self.exists(&q).await {
                            self.mkdir(&q).await?;
                        }
                        stack.push((p, q));
                    } else if t.is_file() {
                        sent += self.put_file(&p, &q, sent, progress, stop).await?;
                    }
                }
            }
        } else {
            self.put_file(local, &target, 0, progress, stop).await?;
        }
        Ok(Some(target))
    }

    async fn put_file(&self, from: &Path, to: &str, before: u64, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<u64, Failure> {
        let mut src = tokio::fs::File::open(from).await.map_err(other)?;
        let mut dst = self.session.create(to).await.map_err(other)?;
        let mut buf = vec![0u8; CHUNK];
        let mut n = 0u64;
        loop {
            if stop.load(Ordering::Relaxed) {
                drop(dst);
                let _ = self.session.remove_file(to).await;
                return Err(Failure::Stopped);
            }
            let k = src.read(&mut buf).await.map_err(other)?;
            if k == 0 {
                break;
            }
            dst.write_all(&buf[..k]).await.map_err(other)?;
            n += k as u64;
            progress(before + n);
        }
        dst.shutdown().await.map_err(other)?;
        Ok(n)
    }

    /// Downloads a remote file or folder into the local folder `dir` (a copy that keeps both
    /// when the name is taken, as browsers do, unless `exists` says otherwise). Returns the
    /// local path, or None when skipped.
    pub async fn download(&self, remote: &str, dir: &Path, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<PathBuf>, Failure> {
        let name = base_name(remote);
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(other("not a file name"));
        }
        let Some(target) = local_target(dir, name, exists)? else { return Ok(None) };
        let m = self.session.metadata(remote).await.map_err(other)?;
        let mut got = 0u64;
        if m.is_dir() {
            std::fs::create_dir_all(&target).map_err(other)?;
            let mut stack = vec![(remote.to_string(), target.clone())];
            while let Some((from, to)) = stack.pop() {
                for e in self.list(&from).await? {
                    // A name from the server never leaves the folder it is put in.
                    if e.name.contains('/') || e.name == "." || e.name == ".." {
                        continue;
                    }
                    let p = join(&from, &e.name);
                    let q = to.join(&e.name);
                    if e.dir && !e.link {
                        std::fs::create_dir_all(&q).map_err(other)?;
                        stack.push((p, q));
                    } else if !e.link {
                        got += self.get_file(&p, &q, got, progress, stop).await?;
                    }
                }
            }
        } else {
            self.get_file(remote, &target, 0, progress, stop).await?;
        }
        Ok(Some(target))
    }

    async fn get_file(&self, from: &str, to: &Path, before: u64, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<u64, Failure> {
        let mut src = self.session.open(from).await.map_err(other)?;
        let mut dst = tokio::fs::File::create(to).await.map_err(other)?;
        let mut buf = vec![0u8; CHUNK];
        let mut n = 0u64;
        loop {
            if stop.load(Ordering::Relaxed) {
                drop(dst);
                let _ = std::fs::remove_file(to);
                return Err(Failure::Stopped);
            }
            let k = src.read(&mut buf).await.map_err(other)?;
            if k == 0 {
                break;
            }
            dst.write_all(&buf[..k]).await.map_err(other)?;
            n += k as u64;
            progress(before + n);
        }
        dst.flush().await.map_err(other)?;
        Ok(n)
    }

    /// The total size of a remote file or folder, for a transfer's progress.
    pub async fn size_of(&self, path: &str) -> Result<u64, Failure> {
        let m = self.session.metadata(path).await.map_err(other)?;
        if !m.is_dir() {
            return Ok(m.size.unwrap_or(0));
        }
        let mut total = 0u64;
        let mut stack = vec![path.to_string()];
        while let Some(dir) = stack.pop() {
            for e in self.list_raw(&dir).await? {
                if e.dir && !e.link {
                    stack.push(join(&dir, &e.name));
                } else if !e.link {
                    total += e.size;
                }
            }
        }
        Ok(total)
    }

    /// Whether the connection has ended, and why.
    pub fn ended(&self) -> Option<String> {
        let mut c = self.child.lock().unwrap_or_else(|p| p.into_inner());
        match c.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(_))) | None => {
                let said = last_line(&self.stderr.lock().unwrap_or_else(|p| p.into_inner()));
                Some(if said.is_empty() { "the connection ended".into() } else { said })
            }
            _ => None,
        }
    }

    /// Ends the session and its ssh.
    pub async fn close(&self) {
        let _ = self.session.close().await;
        let child = self.child.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(mut c) = child {
            let _ = c.kill().await;
        }
    }
}

/// The total size of a local file or folder.
pub fn local_size(path: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(path) else { return 0 };
    if m.is_file() {
        return m.len();
    }
    if !m.is_dir() {
        return 0;
    }
    std::fs::read_dir(path).map(|d| d.flatten().map(|e| local_size(&e.path())).sum()).unwrap_or(0)
}

/// Where a local target goes under `exists`.
pub(crate) fn local_target(dir: &Path, name: &str, exists: Exists) -> Result<Option<PathBuf>, Failure> {
    let p = dir.join(name);
    if !p.exists() {
        return Ok(Some(p));
    }
    match exists {
        Exists::Ask => Err(Failure::Exists(name.into())),
        Exists::Replace => Ok(Some(p)),
        Exists::Skip => Ok(None),
        Exists::Keep => Ok((2..).map(|n| dir.join(numbered(name, n))).find(|q| !q.exists())),
    }
}

fn last_line(text: &str) -> String {
    text.lines().map(str::trim).rev().find(|l| !l.is_empty()).unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_shell_from_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\npg:x:1001:1001:Postgres,,,:/home/pg:/usr/bin/zsh\nweb:x:1002:1002::/srv/web/:/bin/sh\nbad line\n";
        assert_eq!(login_shell(passwd, "/home/pg").as_deref(), Some("zsh"));
        assert_eq!(login_shell(passwd, "/root").as_deref(), Some("bash"));
        assert_eq!(login_shell(passwd, "/srv/web").as_deref(), Some("sh"));
        assert_eq!(login_shell(passwd, "/home/nobody"), None);
    }

    #[test]
    fn the_lines_for_bash_and_zsh() {
        let (rc, bash) = osc7_lines("bash").unwrap();
        assert_eq!(rc, ".bashrc");
        assert!(bash.starts_with(OSC7_MARK) && bash.contains("PROMPT_COMMAND") && bash.contains(r"\033]7;file://"), "{bash}");
        assert!(bash.ends_with('\n'));
        let (rc, zsh) = osc7_lines("zsh").unwrap();
        assert_eq!(rc, ".zshrc");
        assert!(zsh.contains("add-zsh-hook precmd __skein_osc7"), "{zsh}");
        assert!(osc7_lines("fish").is_none() && osc7_lines("sh").is_none());
    }

    #[test]
    fn the_command_line() {
        assert_eq!(
            ssh_args("prod", None).unwrap(),
            ["-s", "-o", "BatchMode=no", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "prod", "sftp"]
        );
        assert!(ssh_args("-oProxyCommand=x", None).is_err());
        assert!(ssh_args("a b", None).is_err());
        assert_eq!(ssh_args("h", Some(Path::new("/c"))).unwrap()[..2], ["-F", "/c"]);
        let o = [("HostName".to_string(), "10.0.0.5".to_string())];
        let a = ssh_args_with("nas", None, &o).unwrap();
        assert_eq!(a[..3], ["-s", "-o", "HostName=10.0.0.5"]);
        assert_eq!(a[a.len() - 2..], ["nas", "sftp"]);
        assert!(ssh_args_with("nas", None, &[("Bad Key".to_string(), "v".to_string())]).is_err());
    }

    #[test]
    fn paths_and_names() {
        assert_eq!(join("/var/log", "syslog"), "/var/log/syslog");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(base_name("/var/log/"), "log");
        assert_eq!(base_name("a.txt"), "a.txt");
        assert_eq!(numbered("dump.sql", 2), "dump 2.sql");
        assert_eq!(numbered("dump.tar.gz", 3), "dump.tar 3.gz");
        assert_eq!(numbered(".bashrc", 2), ".bashrc 2");
        assert_eq!(numbered("Makefile", 2), "Makefile 2");
    }

    #[test]
    fn a_local_target_that_exists_is_a_choice() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "x").unwrap();
        std::fs::write(tmp.path().join("a 2.txt"), "x").unwrap();
        assert_eq!(local_target(tmp.path(), "a.txt", Exists::Ask), Err(Failure::Exists("a.txt".into())));
        assert_eq!(local_target(tmp.path(), "a.txt", Exists::Keep).unwrap(), Some(tmp.path().join("a 3.txt")));
        assert_eq!(local_target(tmp.path(), "a.txt", Exists::Skip).unwrap(), None);
        assert_eq!(local_target(tmp.path(), "a.txt", Exists::Replace).unwrap(), Some(tmp.path().join("a.txt")));
        assert_eq!(local_target(tmp.path(), "new.txt", Exists::Ask).unwrap(), Some(tmp.path().join("new.txt")));
    }
}
