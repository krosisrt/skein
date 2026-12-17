//! End to end: tunnels on Skein's own connection (SKEIN-23, docs/tunnels/PLAN.md) against a real
//! sshd, the one the askpass test uses (`SKEIN_TEST_SSHD=host:port:user:password`, started by the
//! CI). It proves what the design rests on:
//! - a master started with `ClearAllForwardings=yes` does not open the config's `LocalForward`;
//! - `-O forward` (run with `-F /dev/null`) adds a local, a SOCKS and a remote forward that carry
//!   data, a taken port is refused with ssh's reason, and `-O cancel` closes one;
//! - `-O exit` ends the connection;
//! - keep up (SKEIN-29): a master killed under its tunnels ends, and a new one with the same
//!   tunnels carries data again; a new try with nobody to ask fails at once (one password try
//!   with a stored secret, none without).
//!
//! Without the variable the test says so and passes (CI sets SKEIN_REQUIRE_SSHD).

use skein::askpass::{Kind, Request, Server};
use skein::tunnels::{Login, Master, Tunnel};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

struct Sshd {
    host: String,
    port: String,
    user: String,
    password: String,
}

fn sshd() -> Option<Sshd> {
    let Ok(v) = std::env::var("SKEIN_TEST_SSHD") else {
        assert!(std::env::var_os("SKEIN_REQUIRE_SSHD").is_none(), "SKEIN_REQUIRE_SSHD is set but SKEIN_TEST_SSHD is not");
        return None;
    };
    let mut p = v.splitn(4, ':').map(str::to_string);
    Some(Sshd { host: p.next()?, port: p.next()?, user: p.next()?, password: p.next()? })
}

/// A port nothing listens on (bound, then let go).
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// An echo server on 127.0.0.1: what a tunnel leads to.
fn echo_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut buf = [0u8; 256];
                while let Ok(n) = c.read(&mut buf) {
                    if n == 0 || c.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// Connects to `port` (retrying while the forward comes up), sends a word, expects it back.
fn echoes_through(port: u16) -> bool {
    for _ in 0..20 {
        if let Ok(mut c) = TcpStream::connect(("127.0.0.1", port)) {
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            if c.write_all(b"skein-tunnel").is_err() {
                return false;
            }
            let mut buf = [0u8; 12];
            return c.read_exact(&mut buf).is_ok() && &buf == b"skein-tunnel";
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn refused(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_err()
}

/// Through a SOCKS5 proxy on `socks` to 127.0.0.1:`to`, then the echo.
fn echoes_through_socks(socks: u16, to: u16) -> bool {
    let Ok(mut c) = TcpStream::connect(("127.0.0.1", socks)) else { return false };
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reply = [0u8; 10];
    let [hi, lo] = to.to_be_bytes();
    c.write_all(&[5, 1, 0]).is_ok()
        && c.read_exact(&mut reply[..2]).is_ok()
        && reply[..2] == [5, 0]
        && c.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, hi, lo]).is_ok()
        && c.read_exact(&mut reply).is_ok()
        && reply[1] == 0
        && c.write_all(b"skein-tunnel").is_ok()
        && {
            let mut buf = [0u8; 12];
            c.read_exact(&mut buf).is_ok() && &buf == b"skein-tunnel"
        }
}

fn tunnel(name: &str, host: &str) -> Tunnel {
    Tunnel { host: host.into(), name: name.into(), local: None, remote: None, socks: None, to: None, at_start: false, keep_up: false }
}

#[test]
fn tunnels_on_skeins_own_connection() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let echo = echo_server();
    let from_config = free_port();

    // The host as a user's config would have it, with a forward of its own that the master must
    // leave alone.
    let config = tmp.path().join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host tunneltest\n  HostName {}\n  Port {}\n  User {}\n  LocalForward 127.0.0.1:{from_config} 127.0.0.1:{echo}\n  \
             StrictHostKeyChecking no\n  UserKnownHostsFile {}\n  PreferredAuthentications password\n  PubkeyAuthentication no\n",
            s.host,
            s.port,
            s.user,
            tmp.path().join("known_hosts").display()
        ),
    )
    .unwrap();

    // The password through Skein's askpass, as the app does for a tunnel (no terminal to ask in).
    let password = s.password.clone();
    let server = Server::start(
        tmp.path(),
        Arc::new(move |r: Request| (r.token == "t0ken" && r.kind == Kind::Password).then(|| password.clone())),
    )
    .unwrap();
    let env = vec![
        ("SSH_ASKPASS".to_string(), env!("CARGO_BIN_EXE_skein-askpass").to_string()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        ("DISPLAY".into(), ":0".into()),
        (skein::askpass::ENV_SOCKET.into(), server.socket.display().to_string()),
        (skein::askpass::ENV_TOKEN.into(), "t0ken".into()),
    ];

    let sock = tmp.path().join("t-1");
    let mut master = Master::start("tunneltest", &sock, Some(&config), &env, Login::Asked).unwrap();
    master.wait_ready(Duration::from_secs(30), &|| false).expect("the connection comes up");
    assert!(refused(from_config), "ClearAllForwardings=yes: the config's LocalForward must not be opened");

    // Local: this computer's port → the echo server, as seen from the server.
    let local_port = free_port();
    let local = Tunnel { local: Some(local_port.to_string()), to: Some(format!("127.0.0.1:{echo}")), ..tunnel("local", "tunneltest") };
    master.forward(&local).expect("-O forward -L");
    assert!(echoes_through(local_port), "data through the local forward");
    assert!(refused(from_config), "-F /dev/null: -O forward must not bring the config's forward");

    // A port another program holds is refused, with ssh's reason, and the connection stays.
    let holder = TcpListener::bind("127.0.0.1:0").unwrap();
    let held = holder.local_addr().unwrap().port();
    let taken = Tunnel { local: Some(held.to_string()), to: Some(format!("127.0.0.1:{echo}")), ..tunnel("taken", "tunneltest") };
    let err = master.forward(&taken).unwrap_err();
    assert!(err.starts_with("the port could not be opened"), "{err}");
    assert!(master.ended().is_none(), "a refused forward does not end the connection");
    drop(holder);

    // SOCKS.
    let socks_port = free_port();
    let socks = Tunnel { socks: Some(socks_port.to_string()), ..tunnel("socks", "tunneltest") };
    master.forward(&socks).expect("-O forward -D");
    assert!(echoes_through_socks(socks_port, echo), "data through the SOCKS proxy");

    // Remote: a port on the server (the same machine here) → the echo server, seen from here.
    let remote_port = free_port();
    let remote = Tunnel { remote: Some(remote_port.to_string()), to: Some(format!("127.0.0.1:{echo}")), ..tunnel("remote", "tunneltest") };
    master.forward(&remote).expect("-O forward -R");
    assert!(echoes_through(remote_port), "data through the remote forward");

    // Cancel closes one, the others stay.
    master.cancel(&local).expect("-O cancel -L");
    std::thread::sleep(Duration::from_millis(300));
    assert!(refused(local_port), "the cancelled forward is closed");
    assert!(echoes_through_socks(socks_port, echo), "the SOCKS proxy is still there");
    assert!(master.ended().is_none());

    // Exit ends the connection and its forwards.
    master.stop();
    std::thread::sleep(Duration::from_millis(300));
    assert!(refused(socks_port) && refused(remote_port), "everything closed with the connection");
}

#[test]
fn a_login_that_fails_says_why() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host tunneltest\n  HostName {}\n  Port {}\n  User {}\n  StrictHostKeyChecking no\n  UserKnownHostsFile {}\n  \
             PreferredAuthentications password\n  PubkeyAuthentication no\n  NumberOfPasswordPrompts 1\n",
            s.host,
            s.port,
            s.user,
            tmp.path().join("known_hosts").display()
        ),
    )
    .unwrap();
    let server = Server::start(tmp.path(), Arc::new(|r: Request| (r.kind == Kind::Password).then(|| "wrong".to_string()))).unwrap();
    let env = vec![
        ("SSH_ASKPASS".to_string(), env!("CARGO_BIN_EXE_skein-askpass").to_string()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        ("DISPLAY".into(), ":0".into()),
        (skein::askpass::ENV_SOCKET.into(), server.socket.display().to_string()),
        (skein::askpass::ENV_TOKEN.into(), "t0ken".into()),
    ];
    let mut master = Master::start("tunneltest", &tmp.path().join("t-1"), Some(&config), &env, Login::Asked).unwrap();
    let err = master.wait_ready(Duration::from_secs(30), &|| false).unwrap_err();
    assert!(err.to_lowercase().contains("permission denied"), "{err}");
}

/// The test host's config, password logins only.
fn config_file(s: &Sshd, dir: &std::path::Path) -> std::path::PathBuf {
    let config = dir.join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host tunneltest\n  HostName {}\n  Port {}\n  User {}\n  StrictHostKeyChecking no\n  UserKnownHostsFile {}\n  \
             PreferredAuthentications password\n  PubkeyAuthentication no\n",
            s.host,
            s.port,
            s.user,
            dir.join("known_hosts").display()
        ),
    )
    .unwrap();
    config
}

/// Skein's askpass for a tunnel, answering with `answer` and counting the prompts.
fn askpass(dir: &std::path::Path, answer: Option<String>) -> (Server, Vec<(String, String)>, Arc<std::sync::Mutex<u32>>) {
    let asked = Arc::new(std::sync::Mutex::new(0u32));
    let a2 = asked.clone();
    let server = Server::start(
        dir,
        Arc::new(move |r: Request| {
            if r.kind == Kind::Password {
                *a2.lock().unwrap() += 1;
            }
            (r.token == "t0ken" && r.kind == Kind::Password).then(|| answer.clone()).flatten()
        }),
    )
    .unwrap();
    let env = vec![
        ("SSH_ASKPASS".to_string(), env!("CARGO_BIN_EXE_skein-askpass").to_string()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        ("DISPLAY".into(), ":0".into()),
        (skein::askpass::ENV_SOCKET.into(), server.socket.display().to_string()),
        (skein::askpass::ENV_TOKEN.into(), "t0ken".into()),
    ];
    (server, env, asked)
}

#[test]
fn a_kept_up_tunnel_comes_back_on_a_new_connection() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let config = config_file(&s, tmp.path());
    let (_server, env, _) = askpass(tmp.path(), Some(s.password.clone()));
    let echo = echo_server();
    let port = free_port();
    let t = Tunnel { local: Some(port.to_string()), to: Some(format!("127.0.0.1:{echo}")), keep_up: true, ..tunnel("kept", "tunneltest") };

    let mut first = Master::start("tunneltest", &tmp.path().join("t-1"), Some(&config), &env, Login::Asked).unwrap();
    first.wait_ready(Duration::from_secs(30), &|| false).expect("the first connection comes up");
    first.forward(&t).expect("-O forward");
    assert!(echoes_through(port));

    // The connection drops (a crash, a dead network): the watch sees it end.
    let killed = std::process::Command::new("kill").args(["-9", &first.pid().to_string()]).status().unwrap();
    assert!(killed.success());
    let mut why = None;
    for _ in 0..50 {
        why = first.ended();
        if why.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let why = why.expect("the killed master is seen as ended");
    assert!(skein::tunnels::final_failure(&why).is_none(), "a dropped connection is tried again: {why}");
    std::thread::sleep(Duration::from_millis(300));
    assert!(refused(port), "the forward went with its connection");

    // The new try: a new master (with the stored secret only), the same tunnel, data again.
    let (_server2, env2, asked) = askpass(tmp.path(), Some(s.password.clone()));
    let mut second = Master::start("tunneltest", &tmp.path().join("t-2"), Some(&config), &env2, Login::StoredOnly).unwrap();
    second.wait_ready(Duration::from_secs(30), &|| false).expect("the new connection comes up");
    second.forward(&t).expect("the same forward on the new connection");
    assert!(echoes_through(port), "data flows again");
    assert_eq!(*asked.lock().unwrap(), 1, "the stored secret, once");
    second.stop();
}

#[test]
fn a_new_try_with_nobody_to_ask_fails_at_once() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let config = config_file(&s, tmp.path());

    // A wrong stored secret: one password try, not three, then the final failure.
    let (_server, env, asked) = askpass(tmp.path(), Some("wrong".into()));
    let started = std::time::Instant::now();
    let mut m = Master::start("tunneltest", &tmp.path().join("t-1"), Some(&config), &env, Login::StoredOnly).unwrap();
    let err = m.wait_ready(Duration::from_secs(60), &|| false).unwrap_err();
    assert!(skein::tunnels::final_failure(&err).is_some(), "{err}");
    assert_eq!(*asked.lock().unwrap(), 1, "NumberOfPasswordPrompts=1");
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());

    // No stored secret: BatchMode, askpass never asked, no password sent.
    let (_server2, env2, asked2) = askpass(tmp.path(), Some(s.password.clone()));
    let started = std::time::Instant::now();
    let mut m = Master::start("tunneltest", &tmp.path().join("t-2"), Some(&config), &env2, Login::Nobody).unwrap();
    let err = m.wait_ready(Duration::from_secs(60), &|| false).unwrap_err();
    assert!(err.to_lowercase().contains("permission denied"), "{err}");
    assert_eq!(*asked2.lock().unwrap(), 0, "BatchMode=yes: nothing asked");
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
}
