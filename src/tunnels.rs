//! Tunnels (SKEIN-23, docs/tunnels/PLAN.md): port forwards a user starts and stops without a
//! terminal tab. They are kept in `tunnels.toml` beside hosts.toml, one `[[tunnel]]` table each:
//!
//! ```toml
//! [[tunnel]]
//! host = "prod-db-1"
//! name = "postgres"
//! local = "5432"            # or remote = "3000", or socks = "1080"; "addr:port" binds an address
//! to = "localhost:5432"     # where it leads (not for socks)
//! at_start = true           # started when Skein starts (docs/next/tunnels-next.md)
//! keep_up = true            # a dropped connection is made again
//! ```
//!
//! A host's tunnels run on one background connection of Skein's own (a control master, D2: the
//! system `ssh`), started with the first of them: `ClearAllForwardings=yes` leaves the config's own
//! forwards to the terminal tabs, and each tunnel is added and removed on it with `-O forward` and
//! `-O cancel`, without a new login. Those control commands run with `-F /dev/null`: they only
//! talk to the socket, and read with the config they would ask for the host's forwards too.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One saved tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tunnel {
    /// The ssh config alias (or `user@host`) it runs through.
    pub host: String,
    /// Unique for its host.
    pub name: String,
    /// `-L`: the port opened on this computer, `port` or `addr:port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    /// `-R`: the port opened on the server, `port` or `addr:port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// `-D`: a SOCKS proxy on this computer, `port` or `addr:port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks: Option<String>,
    /// Where `local` and `remote` lead: `host:port` (seen from the server for `local`, from this
    /// computer for `remote`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Started when Skein starts (SKEIN-29); left out of the file when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_start: bool,
    /// When its connection drops, Skein makes it again (SKEIN-29): `then` says when.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_up: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Local,
    Remote,
    Socks,
}

impl Tunnel {
    /// Its kind and the port it opens; exactly one of `local`, `remote`, `socks` is set.
    pub fn kind(&self) -> Result<(Kind, &str), String> {
        match (&self.local, &self.remote, &self.socks) {
            (Some(l), None, None) => Ok((Kind::Local, l)),
            (None, Some(r), None) => Ok((Kind::Remote, r)),
            (None, None, Some(s)) => Ok((Kind::Socks, s)),
            (None, None, None) => Err("say which port it opens: local, remote or socks".into()),
            _ => Err("only one of local, remote and socks".into()),
        }
    }

    /// The `ssh` flag and its argument: `("-L", "127.0.0.1:5432:localhost:5432")`. A local or
    /// SOCKS port with no address listens on 127.0.0.1 only; a remote one is left to the server
    /// (its `GatewayPorts`, loopback by default).
    pub fn forward(&self) -> Result<(&'static str, String), String> {
        check_name(&self.name)?;
        check_host(&self.host)?;
        let (kind, listen) = self.kind()?;
        let (addr, port) = split_listen(listen)?;
        let bind = |default: Option<&str>| match addr.or(default) {
            Some(a) if a.contains(':') => format!("[{a}]:{port}"),
            Some(a) => format!("{a}:{port}"),
            None => port.to_string(),
        };
        let to = || -> Result<String, String> {
            let to = self.to.as_deref().filter(|t| !t.trim().is_empty()).ok_or("say where it leads: host:port")?;
            let (h, p) = split_target(to)?;
            Ok(if h.contains(':') { format!("[{h}]:{p}") } else { format!("{h}:{p}") })
        };
        match kind {
            Kind::Local => Ok(("-L", format!("{}:{}", bind(Some("127.0.0.1")), to()?))),
            Kind::Remote => Ok(("-R", format!("{}:{}", bind(None), to()?))),
            Kind::Socks => {
                if self.to.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                    return Err("a SOCKS proxy leads anywhere: leave \"to\" empty".into());
                }
                Ok(("-D", bind(Some("127.0.0.1"))))
            }
        }
    }

    /// What it does, in words: "localhost:5432 → db:5432", "SOCKS on localhost:1080".
    pub fn describe(&self) -> String {
        let to = self.to.clone().unwrap_or_default();
        let here = |l: &str| if l.contains(':') { l.to_string() } else { format!("localhost:{l}") };
        match self.kind() {
            Ok((Kind::Local, l)) => format!("{} → {to}", here(l)),
            Ok((Kind::Remote, r)) => format!("server {} → {to}", if r.contains(':') { r.to_string() } else { format!("port {r}") }),
            Ok((Kind::Socks, s)) => format!("SOCKS on {}", here(s)),
            Err(e) => e,
        }
    }
}

/// Checks a whole list: each tunnel, and names unique per host.
pub fn check_all(tunnels: &[Tunnel]) -> Result<(), String> {
    for (i, t) in tunnels.iter().enumerate() {
        t.forward().map_err(|e| format!("tunnel {:?}: {e}", t.name))?;
        if tunnels[..i].iter().any(|o| o.host == t.host && o.name == t.name) {
            return Err(format!("{} has two tunnels named {:?}", t.host, t.name));
        }
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("a tunnel needs a name".into());
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err("a name is one line of at most 64 characters".into());
    }
    Ok(())
}

/// A host as `ssh` takes it: an alias or `user@host`, never an option.
fn check_host(host: &str) -> Result<(), String> {
    if host.is_empty() || host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{host:?} is not a host"));
    }
    Ok(())
}

fn port(p: &str) -> Result<u16, String> {
    match p.trim().parse::<u16>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!("{p:?} is not a port (1 to 65535)")),
    }
}

/// `"5432"`, `"0.0.0.0:5432"`, `"[::1]:5432"` → (address, port).
fn split_listen(s: &str) -> Result<(Option<&str>, u16), String> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (a, p) = rest.split_once("]:").ok_or(format!("{s:?}: write [address]:port"))?;
        return Ok((Some(a), port(p)?));
    }
    match s.rsplit_once(':') {
        Some((a, p)) if !a.is_empty() && !a.contains(':') => Ok((Some(check_addr(a)?), port(p)?)),
        Some(_) => Err(format!("{s:?}: write port, address:port or [address]:port")),
        None => Ok((None, port(s)?)),
    }
}

/// `"db:5432"`, `"[fe80::1]:22"` → (host, port).
fn split_target(s: &str) -> Result<(&str, u16), String> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once("]:").ok_or(format!("{s:?}: write [address]:port"))?;
        return Ok((h, port(p)?));
    }
    let (h, p) = s.rsplit_once(':').ok_or(format!("{s:?}: write host:port"))?;
    if h.is_empty() || h.contains(':') {
        return Err(format!("{s:?}: write host:port or [address]:port"));
    }
    Ok((check_addr(h)?, port(p)?))
}

fn check_addr(a: &str) -> Result<&str, String> {
    if a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*')) {
        Ok(a)
    } else {
        Err(format!("{a:?} is not a host name or address"))
    }
}

// ----- tunnels.toml -----

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    tunnel: Vec<Tunnel>,
}

/// The saved tunnels and what was wrong with the file. A missing file is no tunnels; one that
/// does not read is reported and gives none (it is never written over: Save refuses then).
pub fn load(path: &Path) -> (Vec<Tunnel>, Option<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str::<File>(&text) {
            Ok(f) => {
                let problem = check_all(&f.tunnel).err();
                (f.tunnel, problem.map(|p| format!("tunnels.toml: {p}")))
            }
            Err(e) => (Vec::new(), Some(format!("tunnels.toml: {}", e.message()))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
        Err(e) => (Vec::new(), Some(format!("tunnels.toml: {e}"))),
    }
}

/// Writes the list (checked first); an empty list removes the file.
pub fn save(path: &Path, tunnels: &[Tunnel]) -> Result<(), String> {
    check_all(tunnels)?;
    if tunnels.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let text = toml::to_string(&File { tunnel: tunnels.to_vec() }).map_err(|e| e.to_string())?;
    crate::settings::write_private(path, &text)
}

/// A host renamed (SKEIN-40, decision 4): its tunnels follow. A file that does not read is left
/// alone.
pub fn rename_host(path: &Path, old: &str, new: &str) -> Result<(), String> {
    let (mut list, problem) = load(path);
    if problem.is_some() || !list.iter().any(|t| t.host == old) {
        return Ok(());
    }
    for t in list.iter_mut().filter(|t| t.host == old) {
        t.host = new.to_string();
    }
    save(path, &list)
}

// ----- keep up (SKEIN-29) -----

/// The waits before each new try of a keep-up tunnel, in seconds (a tab's auto-reconnect's,
/// `exit.ts` RECONNECT_DELAYS), then every 60 s for as long as Skein runs (choice 2).
const KEEP_UP_DELAYS: [u64; 5] = [1, 2, 5, 10, 30];
const KEEP_UP_TAIL: u64 = 60;

/// The wait before try `attempt` (1 for the first new try).
pub fn next_delay(attempt: u32) -> Duration {
    let i = attempt.max(1) as usize - 1;
    Duration::from_secs(KEEP_UP_DELAYS.get(i).copied().unwrap_or(KEEP_UP_TAIL))
}

/// A failure that trying again cannot mend, in words, from ssh's last line: a refused login and
/// a host key ssh would not take. Retrying those hammers the server (fail2ban, account lockouts)
/// for nothing. Everything else is tried again: a name that does not resolve (just after a
/// wake, DNS is often not back), a timeout, a reset, a port in use.
pub fn final_failure(ssh_line: &str) -> Option<&'static str> {
    let l = ssh_line.to_lowercase();
    if l.contains("permission denied") || l.contains("too many authentication failures") || l.contains("no more authentication methods") {
        Some("needs your login: start it to sign in")
    } else if l.contains("host key verification failed") || l.contains("remote host identification has changed") {
        Some("the host key changed or is not known: start it to check")
    } else {
        None
    }
}

/// What a tunnel does after its connection or its forward failed.
#[derive(Debug, PartialEq, Eq)]
pub enum Then {
    /// Try again: the try's number and the wait before it.
    Retry { attempt: u32, wait: Duration },
    /// Stay failed; `words` replace ssh's reason when it is final for a keep-up tunnel.
    Fail { words: Option<&'static str> },
}

/// `tries`: the new tries already made since it last ran.
pub fn then(keep_up: bool, tries: u32, ssh_line: &str) -> Then {
    if !keep_up {
        return Then::Fail { words: None };
    }
    match final_failure(ssh_line) {
        Some(words) => Then::Fail { words: Some(words) },
        None => Then::Retry { attempt: tries + 1, wait: next_delay(tries + 1) },
    }
}

// ----- the connection -----

/// Who answers the connection's login (docs/next/tunnels-next.md, choice 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    /// Skein's askpass, which may open the dialog: a tunnel someone started, or one started with
    /// Skein (the user just opened it).
    Asked,
    /// A new try with a stored secret and nobody to ask: the keychain answers once, and one
    /// password try only (askpass is quiet: a second prompt gets no answer).
    StoredOnly,
    /// A new try without a stored secret: ssh asks nothing (agent and keys only), so a login that
    /// needs someone fails at once, without a password sent.
    Nobody,
}

/// The master's command line: no terminal, no command, the config's forwards cleared.
/// `config`: an ssh config file for `-F` (tests); none reads the user's own, as a tab does.
pub fn master_args(host: &str, sock: &Path, config: Option<&Path>, login: Login) -> Vec<String> {
    master_args_with(host, sock, config, login, &[])
}

/// [`master_args`] with a Skein-only host's fields as `-o` options first (`crate::connect`;
/// checked by [`Master::start_with`]).
pub fn master_args_with(host: &str, sock: &Path, config: Option<&Path>, login: Login, options: &[(String, String)]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if let Some(c) = config {
        a.extend(["-F".into(), c.display().to_string()]);
    }
    a.extend(["-N", "-M", "-S"].map(String::from));
    a.push(sock.display().to_string());
    for (k, v) in options {
        a.extend(["-o".into(), format!("{k}={v}")]);
    }
    for o in ["ControlPersist=no", "ClearAllForwardings=yes", "ExitOnForwardFailure=yes", "ServerAliveInterval=15", "ServerAliveCountMax=3"] {
        a.extend(["-o".into(), o.into()]);
    }
    let ask: &[&str] = match login {
        Login::Asked => &["BatchMode=no"],
        Login::StoredOnly => &["BatchMode=no", "NumberOfPasswordPrompts=1"],
        Login::Nobody => &["BatchMode=yes"],
    };
    for o in ask {
        a.extend(["-o".into(), (*o).into()]);
    }
    a.push(host.into());
    a
}

/// A control command for the master at `sock`: `check`, `exit`, or `forward`/`cancel` with the
/// tunnel's flag and argument.
pub fn control_args(sock: &Path, host: &str, op: &str, forward: Option<(&str, &str)>) -> Vec<String> {
    let mut a: Vec<String> = ["-F", "/dev/null", "-S"].map(String::from).to_vec();
    a.push(sock.display().to_string());
    a.extend(["-O".into(), op.into()]);
    if let Some((flag, spec)) = forward {
        a.extend([flag.into(), spec.into()]);
    }
    a.push(host.into());
    a
}

/// A host's background connection.
pub struct Master {
    child: Child,
    pub host: String,
    pub sock: PathBuf,
    /// The last of what ssh wrote to stderr: why a login or the connection failed.
    stderr: Arc<Mutex<String>>,
}

const STDERR_KEEP: usize = 4096;

impl Master {
    /// Starts `ssh` for `host` with its control socket at `sock`. `env` carries Skein's askpass
    /// (DESIGN §8): there is no terminal to ask in.
    pub fn start(host: &str, sock: &Path, config: Option<&Path>, env: &[(String, String)], login: Login) -> Result<Master, String> {
        Self::start_with(host, sock, config, env, login, &[])
    }

    /// [`Master::start`] for a host Skein runs with its own fields (`crate::connect`).
    pub fn start_with(host: &str, sock: &Path, config: Option<&Path>, env: &[(String, String)], login: Login, options: &[(String, String)]) -> Result<Master, String> {
        check_host(host)?;
        for (k, v) in options {
            if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric()) || v.chars().any(|c| c.is_control()) {
                return Err(format!("ssh option {k:?}: not one"));
            }
        }
        let mut child = Command::new("ssh")
            .args(master_args_with(host, sock, config, login, options))
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ssh: {e}"))?;
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let keep = stderr.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut k = keep.lock().unwrap_or_else(|p| p.into_inner());
                    k.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if k.len() > STDERR_KEEP {
                        let cut = k.len() - STDERR_KEEP;
                        let cut = (cut..k.len()).find(|i| k.is_char_boundary(*i)).unwrap_or(k.len());
                        k.drain(..cut);
                    }
                }
            });
        }
        Ok(Master { child, host: host.into(), sock: sock.into(), stderr })
    }

    /// Waits until the connection is up (`-O check` answers), it ends (its error), or `timeout`
    /// passes (a login nobody answers), checking `cancelled` as it goes.
    pub fn wait_ready(&mut self, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let until = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                return Err(self.failure(status.code()));
            }
            if self.sock.exists() && self.control("check", None).is_ok() {
                return Ok(());
            }
            if cancelled() {
                self.kill();
                return Err("stopped".into());
            }
            if Instant::now() >= until {
                self.kill();
                return Err("no answer: the connection did not come up".into());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// Whether the connection has ended, and why.
    pub fn ended(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(self.failure(status.code())),
            Ok(None) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    /// Adds a tunnel. Returns what ssh printed (the port the server chose for `remote = "0"`).
    pub fn forward(&self, t: &Tunnel) -> Result<String, String> {
        let (flag, spec) = t.forward()?;
        self.control("forward", Some((flag, &spec)))
    }

    pub fn cancel(&self, t: &Tunnel) -> Result<(), String> {
        let (flag, spec) = t.forward()?;
        self.control("cancel", Some((flag, &spec))).map(|_| ())
    }

    /// Ends the connection: `-O exit`, then a kill if it is still there a second later.
    pub fn stop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let _ = self.control("exit", None);
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                let _ = std::fs::remove_file(&self.sock);
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.kill();
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.sock);
    }

    fn control(&self, op: &str, forward: Option<(&str, &str)>) -> Result<String, String> {
        let out = Command::new("ssh")
            .args(control_args(&self.sock, &self.host, op, forward))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("ssh: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(control_error(op, &String::from_utf8_lossy(&out.stderr)))
        }
    }

    /// Why the connection ended, from ssh's last words.
    fn failure(&self, code: Option<i32>) -> String {
        let err = self.stderr.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let line = last_line(&err);
        if !line.is_empty() {
            line
        } else {
            match code {
                Some(c) => format!("ssh ended (exit {c})"),
                None => "ssh was stopped".into(),
            }
        }
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.control("exit", None);
            self.kill();
        }
    }
}

/// A control command's failure in words: ssh's lines (the reason comes before the last one,
/// "muxclient: master forward request failed"), led by what it means for a forward.
fn control_error(op: &str, stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let said = if lines.is_empty() { format!("ssh -O {op} failed") } else { lines.join("; ") };
    if op == "forward" && said.to_lowercase().contains("forward") && said.to_lowercase().contains("fail") {
        format!("the port could not be opened (in use, or not allowed): {said}")
    } else {
        said
    }
}

/// The last line worth showing (ssh ends with the reason; `Warning:` lines before it).
fn last_line(text: &str) -> String {
    text.lines().map(str::trim).rev().find(|l| !l.is_empty()).unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(local: Option<&str>, remote: Option<&str>, socks: Option<&str>, to: Option<&str>) -> Tunnel {
        Tunnel {
            host: "prod-db-1".into(),
            name: "x".into(),
            local: local.map(Into::into),
            remote: remote.map(Into::into),
            socks: socks.map(Into::into),
            to: to.map(Into::into),
            at_start: false,
            keep_up: false,
        }
    }

    #[test]
    fn a_tunnel_becomes_the_ssh_flag_it_means() {
        let f = |x: Tunnel| x.forward().unwrap();
        assert_eq!(f(t(Some("5432"), None, None, Some("localhost:5432"))), ("-L", "127.0.0.1:5432:localhost:5432".into()));
        assert_eq!(f(t(Some("0.0.0.0:8080"), None, None, Some("web:80"))), ("-L", "0.0.0.0:8080:web:80".into()));
        assert_eq!(f(t(Some("[::1]:8080"), None, None, Some("[fe80::1]:80"))), ("-L", "[::1]:8080:[fe80::1]:80".into()));
        assert_eq!(f(t(None, Some("3000"), None, Some("localhost:3000"))), ("-R", "3000:localhost:3000".into()));
        assert_eq!(f(t(None, None, Some("1080"), None)), ("-D", "127.0.0.1:1080".into()));
    }

    #[test]
    fn what_is_refused() {
        let e = |x: Tunnel| x.forward().unwrap_err();
        assert!(e(t(None, None, None, None)).contains("local, remote or socks"));
        assert!(e(t(Some("1"), Some("2"), None, Some("a:1"))).contains("only one"));
        assert!(e(t(Some("70000"), None, None, Some("a:1"))).contains("not a port"));
        assert!(e(t(Some("0"), None, None, Some("a:1"))).contains("not a port"));
        assert!(e(t(Some("5432"), None, None, None)).contains("where it leads"));
        assert!(e(t(Some("5432"), None, None, Some("nohost"))).contains("host:port"));
        assert!(e(t(Some("5432"), None, None, Some("a b:1"))).contains("not a host"));
        assert!(e(t(None, None, Some("1080"), Some("a:1"))).contains("leave"));
        let mut bad = t(Some("1"), None, None, Some("a:1"));
        bad.host = "-oProxyCommand=x".into();
        assert!(bad.forward().unwrap_err().contains("not a host"));
        bad.host = "h".into();
        bad.name = " ".into();
        assert!(bad.forward().unwrap_err().contains("name"));
    }

    #[test]
    fn says_what_it_does() {
        assert_eq!(t(Some("5432"), None, None, Some("db:5432")).describe(), "localhost:5432 → db:5432");
        assert_eq!(t(None, Some("3000"), None, Some("localhost:3000")).describe(), "server port 3000 → localhost:3000");
        assert_eq!(t(None, None, Some("1080"), None).describe(), "SOCKS on localhost:1080");
    }

    #[test]
    fn the_file_reads_back_as_written_and_names_are_unique_per_host() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tunnels.toml");
        assert_eq!(load(&path), (Vec::new(), None));
        let list = vec![t(Some("5432"), None, None, Some("localhost:5432")), Tunnel { name: "socks".into(), ..t(None, None, Some("1080"), None) }];
        save(&path, &list).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[[tunnel]]") && text.contains("local = \"5432\""), "{text}");
        assert_eq!(load(&path), (list.clone(), None));
        let dup = vec![list[0].clone(), list[0].clone()];
        assert!(save(&path, &dup).unwrap_err().contains("two tunnels"));
        let mut other = list[0].clone();
        other.host = "other".into();
        save(&path, &[list[0].clone(), other]).unwrap();
        save(&path, &[]).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "[[tunnel]]\nhost = 1\n").unwrap();
        let (none, problem) = load(&path);
        assert!(none.is_empty() && problem.unwrap().starts_with("tunnels.toml:"));
    }

    #[test]
    fn a_refused_forward_says_why_in_words() {
        let ssh = "mux_client_forward: forwarding request failed: Port forwarding failed\nmuxclient: master forward request failed\n";
        let e = control_error("forward", ssh);
        assert!(e.starts_with("the port could not be opened") && e.contains("Port forwarding failed"), "{e}");
        assert_eq!(control_error("check", ""), "ssh -O check failed");
        assert_eq!(control_error("cancel", "a\n\nb\n"), "a; b");
    }

    #[test]
    fn the_command_lines() {
        let sock = Path::new("/tmp/skein/t-1");
        let m = master_args("prod", sock, None, Login::Asked);
        assert_eq!(m[..4], ["-N", "-M", "-S", "/tmp/skein/t-1"]);
        assert!(m.windows(2).any(|w| w == ["-o", "ClearAllForwardings=yes"]));
        assert!(m.windows(2).any(|w| w == ["-o", "ControlPersist=no"]));
        assert!(m.windows(2).any(|w| w == ["-o", "BatchMode=no"]));
        assert_eq!(m.last().unwrap(), "prod");
        let has = |l: Login, o: &str| master_args("prod", sock, None, l).windows(2).any(|w| w == ["-o", o]);
        assert!(has(Login::StoredOnly, "BatchMode=no") && has(Login::StoredOnly, "NumberOfPasswordPrompts=1"));
        assert!(has(Login::Nobody, "BatchMode=yes") && !has(Login::Nobody, "BatchMode=no"));
        assert!(!has(Login::Asked, "NumberOfPasswordPrompts=1"));
        assert_eq!(
            control_args(sock, "prod", "forward", Some(("-L", "127.0.0.1:1:a:2"))),
            ["-F", "/dev/null", "-S", "/tmp/skein/t-1", "-O", "forward", "-L", "127.0.0.1:1:a:2", "prod"]
        );
        assert_eq!(control_args(sock, "prod", "check", None), ["-F", "/dev/null", "-S", "/tmp/skein/t-1", "-O", "check", "prod"]);
        // A Skein-only host (SKEIN-40): its fields as options, before the host.
        let m = master_args_with("nas", sock, None, Login::Asked, &[("HostName".into(), "10.0.0.5".into())]);
        assert_eq!(m[4..6], ["-o", "HostName=10.0.0.5"]);
        assert_eq!(m.last().unwrap(), "nas");
    }

    #[test]
    fn at_start_and_keep_up_are_written_only_when_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tunnels.toml");
        let off = t(Some("5432"), None, None, Some("localhost:5432"));
        let on = Tunnel { name: "on".into(), at_start: true, keep_up: true, ..off.clone() };
        save(&path, &[off.clone(), on.clone()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("at_start = true").count(), 1, "{text}");
        assert_eq!(text.matches("keep_up = true").count(), 1, "{text}");
        assert!(!text.contains("false"), "{text}");
        assert_eq!(load(&path), (vec![off, on], None));
        // Written by hand.
        std::fs::write(&path, "[[tunnel]]\nhost = \"h\"\nname = \"n\"\nsocks = \"1080\"\nkeep_up = true\n").unwrap();
        let (list, problem) = load(&path);
        assert!(problem.is_none() && list[0].keep_up && !list[0].at_start);
    }

    #[test]
    fn keep_up_waits_longer_after_each_try_then_every_minute() {
        let secs: Vec<u64> = (1..=8).map(|a| next_delay(a).as_secs()).collect();
        assert_eq!(secs, [1, 2, 5, 10, 30, 60, 60, 60]);
        assert_eq!(next_delay(0).as_secs(), 1);
        assert_eq!(next_delay(10_000).as_secs(), 60);
    }

    #[test]
    fn a_refused_login_and_a_changed_host_key_are_not_tried_again() {
        let fin = |l: &str| final_failure(l).is_some();
        assert!(fin("alice@db: Permission denied (publickey,password)."));
        assert!(fin("Received disconnect from 10.0.0.1 port 22:2: Too many authentication failures"));
        assert!(fin("Host key verification failed."));
        assert!(fin("@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"));
        assert!(final_failure("Permission denied (publickey).").unwrap().starts_with("needs your login"));
        assert!(!fin("ssh: Could not resolve hostname db: nodename nor servname provided, or not known"));
        assert!(!fin("ssh: connect to host db port 22: Operation timed out"));
        assert!(!fin("Connection reset by 10.0.0.1 port 22"));
        assert!(!fin("Timeout, server db not responding."));
        assert!(!fin("connect to host db port 22: Connection refused"));
        assert!(!fin("the port could not be opened (in use, or not allowed): Port forwarding failed"));
        assert!(!fin("ssh ended (exit 255)"));
    }

    #[test]
    fn what_a_tunnel_does_after_a_failure() {
        assert_eq!(then(false, 0, "Connection reset"), Then::Fail { words: None });
        assert_eq!(then(true, 0, "Connection reset"), Then::Retry { attempt: 1, wait: Duration::from_secs(1) });
        assert_eq!(then(true, 2, "Connection reset"), Then::Retry { attempt: 3, wait: Duration::from_secs(5) });
        assert_eq!(then(true, 40, "Could not resolve hostname x"), Then::Retry { attempt: 41, wait: Duration::from_secs(60) });
        assert!(matches!(then(true, 3, "Permission denied (password)."), Then::Fail { words: Some(w) } if w.contains("login")));
        assert_eq!(then(false, 3, "Permission denied (password)."), Then::Fail { words: None });
    }
}
