//! End to end: a real `ssh` asks skein's helper, which asks the server (DESIGN §8, §13).
//!
//! Needs an sshd that takes passwords, named by `SKEIN_TEST_SSHD=host:port:user:password`.
//! The CI starts one in the rust job's container (a throwaway user); without the
//! variable the tests say so and pass.

use skein::askpass::{Kind, Request, Server};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

struct Sshd {
    host: String,
    port: String,
    user: String,
    password: String,
}

fn sshd() -> Option<Sshd> {
    let Ok(v) = std::env::var("SKEIN_TEST_SSHD") else {
        // CI sets SKEIN_REQUIRE_SSHD: there a missing sshd is a failure, not a skip.
        assert!(std::env::var_os("SKEIN_REQUIRE_SSHD").is_none(), "SKEIN_REQUIRE_SSHD is set but SKEIN_TEST_SSHD is not");
        return None;
    };
    let mut p = v.splitn(4, ':').map(str::to_string);
    Some(Sshd { host: p.next()?, port: p.next()?, user: p.next()?, password: p.next()? })
}

/// Runs `ssh … echo askpass-ok` with skein's askpass; `answer` answers each prompt.
fn run(s: &Sshd, answer: impl Fn(&Request) -> Option<String> + Send + Sync + 'static) -> (bool, String, Vec<Request>) {
    let tmp = tempfile::tempdir().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let server = Server::start(
        tmp.path(),
        Arc::new(move |r: Request| {
            seen2.lock().unwrap().push(r.clone());
            if r.token != "t0ken" {
                return None;
            }
            answer(&r)
        }),
    )
    .unwrap();
    let known = tmp.path().join("known_hosts");
    let out = Command::new("ssh")
        .args(["-F", "/dev/null", "-p", &s.port])
        .args(["-o", "StrictHostKeyChecking=ask", "-o", &format!("UserKnownHostsFile={}", known.display())])
        .args(["-o", "PreferredAuthentications=password", "-o", "PubkeyAuthentication=no", "-o", "NumberOfPasswordPrompts=2"])
        .args(["-o", "ConnectTimeout=10", "-o", "BatchMode=no"])
        .arg(format!("{}@{}", s.user, s.host))
        .arg("echo askpass-ok")
        .env("SSH_ASKPASS", env!("CARGO_BIN_EXE_skein-askpass"))
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("DISPLAY", ":0")
        .env(skein::askpass::ENV_SOCKET, &server.socket)
        .env(skein::askpass::ENV_TOKEN, "t0ken")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        eprintln!("ssh stderr: {}", String::from_utf8_lossy(&out.stderr));
    }
    let seen = seen.lock().unwrap().clone();
    (out.status.success(), stdout, seen)
}

#[test]
fn host_key_then_password_through_skein() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let password = s.password.clone();
    let (ok, stdout, seen) = run(&s, move |r| match r.kind {
        Kind::HostKey => Some("yes".into()),
        Kind::Password => Some(password.clone()),
        _ => None,
    });
    let kinds: Vec<Kind> = seen.iter().map(|r| r.kind).collect();
    assert!(ok, "ssh failed; prompts seen: {seen:?}");
    assert_eq!(stdout.trim(), "askpass-ok");
    assert_eq!(kinds, [Kind::HostKey, Kind::Password], "{seen:?}");
    assert!(seen[1].prompt.contains("password"), "{:?}", seen[1].prompt);
}

#[test]
fn a_wrong_password_asks_again_and_no_answer_gives_up() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    // Wrong first, then nothing: ssh asks twice (NumberOfPasswordPrompts=2) and fails.
    let count = Arc::new(Mutex::new(0));
    let c2 = count.clone();
    let (ok, stdout, seen) = run(&s, move |r| match r.kind {
        Kind::HostKey => Some("yes".into()),
        Kind::Password => {
            let mut n = c2.lock().unwrap();
            *n += 1;
            (*n == 1).then(|| "wrong-password".to_string())
        }
        _ => None,
    });
    assert!(!ok, "logged in with a wrong password? {stdout}");
    let passwords = seen.iter().filter(|r| r.kind == Kind::Password).count();
    assert_eq!(passwords, 2, "{seen:?}");
}

#[test]
fn a_refused_host_key_stops_before_any_password() {
    let Some(s) = sshd() else {
        eprintln!("SKEIN_TEST_SSHD not set: skipped (CI sets it)");
        return;
    };
    let (ok, _, seen) = run(&s, |r| match r.kind {
        Kind::HostKey => Some("no".into()),
        _ => Some("should-not-be-asked".into()),
    });
    assert!(!ok);
    assert!(seen.iter().all(|r| r.kind != Kind::Password), "{seen:?}");
}
