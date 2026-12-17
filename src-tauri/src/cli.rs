//! The `skein` command line: the same binary as the window (DESIGN §12). Installed as
//! `/usr/bin/skein` by the `.deb` and `Skein.app/Contents/MacOS/skein` on macOS.
//!
//! `skein list` and `skein run` talk to the running app over its control socket
//! (`skein::control`, SKEIN-2): the interface agreed with Kairo on oculus card OCU-13. Exit
//! codes: 0 done, 2 refused by the user, 3 Skein not running, 4 unknown host or tab, 1 any other
//! failure, 64 a command line skein does not understand.
//!
//! No arguments starts the window. So does macOS's old `-psn_…` argument from Finder.

use skein::control::{self, CallError, Request, Run};
use std::io::Write;

/// Exit code for a command line skein does not understand (sysexits `EX_USAGE`).
pub const EXIT_USAGE: i32 = 64;

const HELP: &str = "\
Usage: skein                 open the Skein window
       skein list            the ssh config's hosts and the open tabs, as JSON
       skein run --tab new|<id> [--host <alias>] [--cwd <dir>] [--no-enter] -- <text>
                             run <text> in a new tab (a local shell, or ssh to <alias>)
                             or in an open tab; Skein asks first, except in a new local tab
       skein --new-window    a new Skein window (starts Skein if it is not running)
       skein --version       print the version
       skein --help          this text

Exit codes: 0 done, 1 failed, 2 refused in Skein, 3 Skein is not running,
4 no such host or tab, 64 usage.
";

/// What a command line asks for.
#[derive(Debug, PartialEq)]
enum Command {
    Version,
    Help,
    Call(Request),
    /// A new window in the running app, or the app itself when it is not running (SKEIN-19).
    NewWindow,
}

/// Runs a command-line request. `None` means: no command, start the window.
pub fn dispatch(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Option<i32> {
    dispatch_to(&control::socket_path(), args, out, err)
}

fn dispatch_to(socket: &std::path::Path, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Option<i32> {
    let first = args.first()?;
    if first.starts_with("-psn_") {
        return None;
    }
    let code = match parse(args) {
        Ok(Command::Version) => {
            let _ = writeln!(out, "Skein {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(Command::Help) => {
            let _ = out.write_all(HELP.as_bytes());
            0
        }
        Ok(Command::Call(req)) => call(socket, &req, out, err),
        // Not running: start it (its windows come back); running: a new window there.
        Ok(Command::NewWindow) => match control::call(socket, &Request::Window) {
            Err(CallError::NotRunning) => return None,
            Ok(resp) => resp.code,
            Err(CallError::Other(e)) => {
                let _ = writeln!(err, "skein: {e}");
                control::FAILED
            }
        },
        Err(msg) => {
            let _ = writeln!(err, "skein: {msg}\n\n{HELP}");
            EXIT_USAGE
        }
    };
    Some(code)
}

fn call(socket: &std::path::Path, req: &Request, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match control::call(socket, req) {
        Ok(resp) => {
            if let Some(e) = &resp.error {
                let _ = writeln!(err, "skein: {e}");
            }
            if let (Request::List, Some(data)) = (req, &resp.data) {
                let _ = writeln!(out, "{data}");
            }
            resp.code
        }
        Err(CallError::NotRunning) => {
            let _ = writeln!(err, "skein: Skein is not running");
            control::NOT_RUNNING
        }
        Err(CallError::Other(e)) => {
            let _ = writeln!(err, "skein: {e}");
            control::FAILED
        }
    }
}

fn parse(args: &[String]) -> Result<Command, String> {
    let (first, rest) = args.split_first().ok_or("no command")?;
    match first.as_str() {
        "--version" | "-V" | "version" => Ok(Command::Version),
        "--help" | "-h" | "help" => Ok(Command::Help),
        "--new-window" | "new-window" if rest.is_empty() => Ok(Command::NewWindow),
        "list" if rest.is_empty() => Ok(Command::Call(Request::List)),
        "list" => Err(format!("list takes no arguments, got '{}'", rest[0])),
        "run" => parse_run(rest).map(|r| Command::Call(Request::Run(r))),
        other => Err(format!("unknown command '{other}'")),
    }
}

fn parse_run(args: &[String]) -> Result<Run, String> {
    let (mut tab, mut host, mut cwd, mut enter) = (None, None, None, true);
    let mut it = args.iter();
    let mut text = None;
    fn value(it: &mut std::slice::Iter<'_, String>, name: &str) -> Result<String, String> {
        it.next().cloned().ok_or(format!("{name} needs a value"))
    }
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tab" => tab = Some(value(&mut it, "--tab")?),
            "--host" => host = Some(value(&mut it, "--host")?),
            "--cwd" => cwd = Some(value(&mut it, "--cwd")?),
            "--no-enter" => enter = false,
            "--" => {
                text = Some(it.by_ref().cloned().collect::<Vec<_>>().join(" "));
                break;
            }
            other => return Err(format!("run: unknown option '{other}' (the text goes after --)")),
        }
    }
    let tab = tab.ok_or("run needs --tab new or --tab <id>")?;
    let text = text.ok_or("run needs the text after --")?;
    if text.trim().is_empty() {
        return Err("run: the text after -- is empty".into());
    }
    if tab != "new" && host.is_some() {
        return Err("run: --host goes with --tab new".into());
    }
    Ok(Run { tab, host, cwd, enter, text })
}

/// [`dispatch`] on the process's own arguments and streams.
pub fn main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    dispatch(&args, &mut std::io::stdout(), &mut std::io::stderr())
}

#[cfg(test)]
mod tests {
    use super::*;
    use skein::control::{Response, Server};
    use std::sync::{Arc, Mutex};

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    fn run_at(socket: &std::path::Path, args: &[&str]) -> (Option<i32>, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = dispatch_to(socket, &strings(args), &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    fn run(args: &[&str]) -> (Option<i32>, String, String) {
        run_at(std::path::Path::new("/nonexistent/skein/control.sock"), args)
    }

    #[test]
    fn no_arguments_open_the_window() {
        assert_eq!(run(&[]).0, None);
        assert_eq!(run(&["-psn_0_12345"]).0, None);
    }

    #[test]
    fn version_and_help() {
        let (code, out, _) = run(&["--version"]);
        assert_eq!(code, Some(0));
        assert_eq!(out, format!("Skein {}\n", env!("CARGO_PKG_VERSION")));
        assert_eq!(run(&["-h"]).0, Some(0));
        assert!(run(&["help"]).1.starts_with("Usage: skein"));
    }

    #[test]
    fn usage_errors() {
        for args in [
            &["frobnicate"][..],
            &["list", "x"],
            &["run"],
            &["run", "--tab", "new"],
            &["run", "--tab", "new", "--", " "],
            &["run", "--", "ls"],
            &["run", "--tab", "3", "--host", "gitea", "--", "ls"],
            &["run", "--tab"],
            &["run", "--tab", "new", "ls"],
        ] {
            let (code, out, err) = run(args);
            assert_eq!(code, Some(EXIT_USAGE), "{args:?}");
            assert!(out.is_empty() && err.starts_with("skein: "), "{args:?}: {err}");
        }
    }

    #[test]
    fn run_is_parsed() {
        let parsed = |a: &[&str]| parse(&strings(a)).unwrap();
        assert_eq!(
            parsed(&["run", "--tab", "new", "--host", "gitea", "--cwd", "/srv", "--no-enter", "--", "git", "status", "--short"]),
            Command::Call(Request::Run(Run {
                tab: "new".into(),
                host: Some("gitea".into()),
                cwd: Some("/srv".into()),
                enter: false,
                text: "git status --short".into(),
            }))
        );
        // Everything after -- is text, options included; a multi-line argument stays whole.
        assert_eq!(
            parsed(&["run", "--tab", "7", "--", "echo a\necho b", "--tab"]),
            Command::Call(Request::Run(Run { tab: "7".into(), host: None, cwd: None, enter: true, text: "echo a\necho b --tab".into() }))
        );
    }

    #[test]
    fn not_running_is_3() {
        let (code, _, err) = run(&["list"]);
        assert_eq!(code, Some(control::NOT_RUNNING));
        assert!(err.contains("not running"));
        assert_eq!(run(&["run", "--tab", "new", "--", "ls"]).0, Some(control::NOT_RUNNING));
    }

    #[test]
    fn the_app_answers() {
        // A private folder of our own (src-tauri has no tempfile); removed at the end.
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("skein-cli-test-{}-{nanos}", std::process::id()));
        let sock = dir.join("skein").join("control.sock");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let _server = Server::start(
            &sock,
            Arc::new(move |req| {
                log.lock().unwrap().push(req.clone());
                match req {
                    Request::List => Response::ok(Some(serde_json::json!({ "api": 1, "tabs": [] }))),
                    Request::Run(r) if r.tab == "9" => Response::err(control::UNKNOWN, "no open tab 9"),
                    Request::Run(r) if r.host.as_deref() == Some("prod") => Response::err(control::REFUSED, "refused in Skein"),
                    Request::Run(_) => Response::ok(None),
                    Request::Window => Response::ok(None),
                }
            }),
        )
        .unwrap();
        let (code, out, _) = run_at(&sock, &["list"]);
        assert_eq!((code, out.as_str()), (Some(0), "{\"api\":1,\"tabs\":[]}\n"));
        // SKEIN-19: a new window in the running app.
        assert_eq!(run_at(&sock, &["--new-window"]).0, Some(0));
        let (code, out, err) = run_at(&sock, &["run", "--tab", "new", "--", "ls"]);
        assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "", ""));
        let (code, _, err) = run_at(&sock, &["run", "--tab", "9", "--", "ls"]);
        assert_eq!((code, err.as_str()), (Some(control::UNKNOWN), "skein: no open tab 9\n"));
        assert_eq!(run_at(&sock, &["run", "--tab", "new", "--host", "prod", "--", "ls"]).0, Some(control::REFUSED));
        assert_eq!(seen.lock().unwrap().len(), 5);
        drop(_server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SKEIN-19: the launcher's New Window starts Skein when it is not running.
    #[test]
    fn new_window_starts_skein_when_it_is_not_running() {
        let sock = std::env::temp_dir().join(format!("skein-cli-none-{}", std::process::id())).join("control.sock");
        assert_eq!(run_at(&sock, &["--new-window"]).0, None);
    }
}
