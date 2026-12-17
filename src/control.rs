//! The control socket (SKEIN-2): other apps run text in Skein through the `skein` command line,
//! never through this socket directly (the interface agreed with Kairo, oculus card OCU-13).
//!
//! - The app runs the **server** ([`Server`]) at [`socket_path`]: `$XDG_RUNTIME_DIR/skein/control.sock`
//!   on Linux, `$TMPDIR/skein/control.sock` on macOS (a per-user folder there). The folder is
//!   700 and must belong to us, the socket 600; anything else is refused ([`check_dir`]), on
//!   both sides, so no other user can listen in or ask.
//! - `skein list` and `skein run` are the **client** ([`call`]): one request per connection,
//!   one line of JSON each way.
//!
//! The answer's `code` is the command's exit code: [`OK`], [`REFUSED`], [`UNKNOWN`] or
//! [`FAILED`]; [`NOT_RUNNING`] is the client's own, when nothing answers.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The interface's version, in `skein list`'s `"api"`. Kairo gates on it; raise it only for a
/// change that breaks callers.
pub const API: u32 = 1;

pub const OK: i32 = 0;
/// Something else went wrong (the answer's `error` says what).
pub const FAILED: i32 = 1;
/// The user said no in the confirmation sheet.
pub const REFUSED: i32 = 2;
/// Skein is installed but not running (nothing listens on the socket).
pub const NOT_RUNNING: i32 = 3;
/// No such host in the ssh config, or no such open tab.
pub const UNKNOWN: i32 = 4;

/// The longest request accepted: the text to run is in it.
pub const MAX_REQUEST: u64 = 1024 * 1024;

/// What a caller asks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    /// Hosts and open tabs.
    List,
    /// Runs `text` in a tab.
    Run(Run),
    /// A new terminal window (`skein --new-window`: the Linux launcher's New Window, SKEIN-19).
    Window,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// `"new"`, or an open tab's id from `skein list`.
    pub tab: String,
    /// A new tab on this ssh config alias; none is a local shell. Only with `tab = "new"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The folder to run in: a new local tab starts there; elsewhere a `cd` goes first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Press Enter after the text (`--no-enter` turns it off).
    pub enter: bool,
    pub text: String,
}

/// The envelope on the wire: the caller's API version and the request.
#[derive(Debug, Serialize, Deserialize)]
struct Envelope {
    api: u32,
    #[serde(flatten)]
    request: Request,
}

/// The app's answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Response {
    pub fn ok(data: Option<serde_json::Value>) -> Self {
        Response { code: OK, error: None, data }
    }
    pub fn err(code: i32, error: impl Into<String>) -> Self {
        Response { code, error: Some(error.into()), data: None }
    }
}

/// The folder for the socket: `$XDG_RUNTIME_DIR/skein`, else the temporary folder's
/// `skein` (per-user on macOS), and `skein-<uid>` in a shared one (Linux without a runtime dir).
pub fn socket_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()) {
        return d.join("skein");
    }
    let tmp = std::env::temp_dir();
    if cfg!(target_os = "macos") {
        tmp.join("skein")
    } else {
        tmp.join(format!("skein-{}", uid()))
    }
}

pub fn socket_path() -> PathBuf {
    socket_dir().join("control.sock")
}

fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The socket's folder must be ours and closed to others (700), or a socket in it could be
/// someone else's.
pub fn check_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(dir)?;
    if !m.is_dir() || m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} must be a folder of this user with mode 700", dir.display()),
        ));
    }
    Ok(())
}

/// Handles one request; called on the connection's own thread, so it may wait (for the user).
pub type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

pub struct Server {
    pub socket: PathBuf,
}

impl Server {
    /// Listens at `socket` (its folder created 700 if missing). If another Skein already
    /// answers there, refuses: that one keeps the socket.
    pub fn start(socket: &Path, handler: Handler) -> std::io::Result<Server> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let dir = socket.parent().ok_or_else(|| std::io::Error::other("the socket path has no folder"))?;
        std::fs::DirBuilder::new().mode(0o700).recursive(true).create(dir)?;
        check_dir(dir)?;
        if socket.exists() {
            if UnixStream::connect(socket).is_ok() {
                return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another Skein is already running"));
            }
            std::fs::remove_file(socket)?; // left by a Skein that did not exit cleanly
        }
        let listener = UnixListener::bind(socket)?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        std::thread::Builder::new().name("control".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let handler = handler.clone();
                let _ = std::thread::Builder::new().name("control-conn".into()).spawn(move || {
                    let _ = serve(stream, &handler);
                });
            }
        })?;
        Ok(Server { socket: socket.to_path_buf() })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn serve(stream: UnixStream, handler: &Handler) -> std::io::Result<()> {
    // Only the request has a deadline; the answer may wait for the user's decision.
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new(stream.try_clone()?).take(MAX_REQUEST).read_line(&mut line)?;
    let response = match serde_json::from_str::<Envelope>(line.trim_end()) {
        Ok(e) if e.api != API => Response::err(FAILED, format!("this Skein speaks api {API}, the caller {}", e.api)),
        Ok(e) => handler(e.request),
        Err(e) => Response::err(FAILED, format!("bad request: {e}")),
    };
    let mut out = stream;
    let mut text = serde_json::to_string(&response).map_err(std::io::Error::other)?;
    text.push('\n');
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Why [`call`] got no answer.
#[derive(Debug)]
pub enum CallError {
    /// Nothing listens: Skein is not running.
    NotRunning,
    Other(String),
}

/// The client's side: sends `request` to the app at `socket` and waits for its answer.
pub fn call(socket: &Path, request: &Request) -> Result<Response, CallError> {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    if let Some(dir) = socket.parent() {
        match check_dir(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == NotFound => return Err(CallError::NotRunning),
            Err(e) => return Err(CallError::Other(e.to_string())),
        }
    }
    let mut s = match UnixStream::connect(socket) {
        Ok(s) => s,
        Err(e) if matches!(e.kind(), NotFound | ConnectionRefused) => return Err(CallError::NotRunning),
        Err(e) => return Err(CallError::Other(format!("{}: {e}", socket.display()))),
    };
    let envelope = Envelope { api: API, request: request.clone() };
    let mut text = serde_json::to_string(&envelope).map_err(|e| CallError::Other(e.to_string()))?;
    text.push('\n');
    s.write_all(text.as_bytes()).map_err(|e| CallError::Other(e.to_string()))?;
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).map_err(|e| CallError::Other(e.to_string()))?;
    if reply.is_empty() {
        return Err(CallError::Other("Skein closed the connection without an answer".into()));
    }
    serde_json::from_str(reply.trim_end()).map_err(|e| CallError::Other(format!("bad answer: {e}")))
}

/// `cd` into `dir` first, for text run in a tab that is already open or remote: single quotes,
/// as POSIX shells and fish read them.
pub fn with_cwd(cwd: Option<&str>, text: &str) -> String {
    match cwd {
        Some(dir) if !dir.is_empty() => format!("cd -- '{}' && {text}", dir.replace('\'', r"'\''")),
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn run(tab: &str, text: &str) -> Request {
        Request::Run(Run { tab: tab.into(), host: None, cwd: None, enter: true, text: text.into() })
    }

    #[test]
    fn wire_format() {
        let e = Envelope { api: 1, request: run("new", "ls") };
        assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"api":1,"op":"run","tab":"new","enter":true,"text":"ls"}"#);
        let e = Envelope { api: 1, request: Request::List };
        assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"api":1,"op":"list"}"#);
        assert_eq!(serde_json::to_string(&Response::err(UNKNOWN, "no tab 9")).unwrap(), r#"{"code":4,"error":"no tab 9"}"#);
    }

    #[test]
    fn a_round_trip() {
        let d = temp();
        let sock = d.path().join("skein").join("control.sock");
        let handler: Handler = Arc::new(|req| match req {
            Request::List => Response::ok(Some(serde_json::json!({ "tabs": [] }))),
            Request::Run(r) if r.tab == "9" => Response::err(UNKNOWN, "no tab 9"),
            Request::Run(r) => Response::ok(Some(serde_json::json!(r.text))),
            Request::Window => Response::ok(None),
        });
        let server = Server::start(&sock, handler).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&sock), 0o600);
        assert_eq!(mode(sock.parent().unwrap()), 0o700);

        assert_eq!(call(&sock, &Request::List).unwrap().data, Some(serde_json::json!({ "tabs": [] })));
        assert_eq!(call(&sock, &run("new", "echo 'hi'\nls")).unwrap().data, Some(serde_json::json!("echo 'hi'\nls")));
        assert_eq!(call(&sock, &run("9", "x")).unwrap().code, UNKNOWN);

        // A second app does not take the socket over.
        let again = Server::start(&sock, Arc::new(|_| Response::ok(None)));
        assert_eq!(again.err().unwrap().kind(), std::io::ErrorKind::AddrInUse);

        drop(server);
        assert!(!sock.exists());
        assert!(matches!(call(&sock, &Request::List), Err(CallError::NotRunning)));
    }

    #[test]
    fn not_running_when_nothing_is_there() {
        let d = temp();
        assert!(matches!(call(&d.path().join("skein/control.sock"), &Request::List), Err(CallError::NotRunning)));
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let d = temp();
        let sock = d.path().join("s").join("control.sock");
        std::fs::create_dir(d.path().join("s")).unwrap();
        std::fs::set_permissions(d.path().join("s"), std::fs::Permissions::from_mode(0o700)).unwrap();
        drop(UnixListener::bind(&sock).unwrap()); // bound, then closed: the file stays
        assert!(sock.exists());
        let _server = Server::start(&sock, Arc::new(|_| Response::ok(None))).unwrap();
        assert_eq!(call(&sock, &Request::List).unwrap().code, OK);
    }

    #[test]
    fn an_open_folder_is_refused() {
        let d = temp();
        let dir = d.path().join("open");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sock = dir.join("control.sock");
        assert!(Server::start(&sock, Arc::new(|_| Response::ok(None))).is_err());
        assert!(matches!(call(&sock, &Request::List), Err(CallError::Other(_))));
    }

    #[test]
    fn bad_requests_and_other_api_versions() {
        let d = temp();
        let sock = d.path().join("skein").join("control.sock");
        let _server = Server::start(&sock, Arc::new(|_| Response::ok(None))).unwrap();
        let raw = |text: &str| {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.write_all(text.as_bytes()).unwrap();
            let mut reply = String::new();
            BufReader::new(s).read_line(&mut reply).unwrap();
            serde_json::from_str::<Response>(reply.trim_end()).unwrap()
        };
        assert!(raw("{\"api\":2,\"op\":\"list\"}\n").error.unwrap().contains("api 1"));
        assert!(raw("hello\n").error.unwrap().starts_with("bad request"));
        assert!(raw("{\"api\":1,\"op\":\"format\"}\n").error.unwrap().starts_with("bad request"));
    }

    #[test]
    fn cd_first() {
        assert_eq!(with_cwd(None, "make"), "make");
        assert_eq!(with_cwd(Some("/srv/app"), "make"), "cd -- '/srv/app' && make");
        assert_eq!(with_cwd(Some("/tmp/it's"), "ls"), r"cd -- '/tmp/it'\''s' && ls");
    }
}
