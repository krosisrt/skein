//! FTP and FTPS (SKEIN-41, docs/ftp/PROPOSAL.md): a file host's files over FTP. The ssh config
//! cannot describe an FTP host, so Skein speaks the protocol itself, with suppaftp on tokio.
//!
//! [`Ftp`] answers the calls of [`crate::sftp::Remote`] with the same arguments and the same
//! [`Entry`], [`Exists`] and [`Failure`], so the app can hold either behind one enum.
//!
//! - One connection browses, behind a lock. Each upload or download opens a connection of its own
//!   for as long as it runs: FTP moves one file at a time on a connection, and the list must
//!   answer meanwhile.
//! - Transfers are binary (`TYPE I`): no line ending is ever changed.
//! - FTPS uses rustls with the ring provider and Skein's own certificate check. A certificate is
//!   accepted when the system's authorities vouch for it for this host, or when it is the one the
//!   user trusted before (its SHA-256 fingerprint, pinned). Any other stops the connection with
//!   [`FtpConnectError::Certificate`], so the user is asked: never accepted silently.
//! - Plain FTP sends the password and the files in clear. It is offered (owner, 2026-12-15); the
//!   app says so where it is chosen.

use crate::sftp::{base_name, join, local_target, numbered, other, sort, Entry, Exists, Failure};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use suppaftp::list::{ListParser, PosixPexQuery};
use suppaftp::tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream};
use suppaftp::types::{FileType, Response};
use suppaftp::{FtpError, FtpResult, Mode, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// A control connection, plain or TLS: one type for both, TLS or not decided at connect.
type Stream = AsyncRustlsFtpStream;

const CHUNK: usize = 64 * 1024;
/// A TCP connection (or a name lookup) that takes longer is not coming.
const CONNECT_SECS: u64 = 15;
/// One command's answer, and one chunk of a transfer.
const REQUEST_SECS: u64 = 30;
/// A whole folder listing, which a large folder on a slow link needs.
const LIST_SECS: u64 = 120;
/// The `NOOP` that tells a dead control connection from a failed data connection, and a `QUIT`.
const PROBE_SECS: u64 = 5;
/// How long an active-mode data connection from the server is waited for.
const ACTIVE_SECS: u64 = 30;

/// Runs one suppaftp call on a [`Conn`] within `secs`. A failure that ends the control connection
/// (it closed, it stopped answering, the server said 421) is remembered in the connection's
/// `ended`, and every later call fails at once with that reason. Gives the call's own
/// `FtpResult`, so a caller can tell "the server said no" from "the connection is gone".
macro_rules! on {
    ($conn:expr, $secs:expr, $op:ident ( $($arg:expr),* $(,)? )) => {{
        let c: &mut Conn = $conn;
        match c.gone() {
            Some(e) => Err(e),
            None => match tokio::time::timeout(Duration::from_secs($secs), c.s.$op($($arg),*)).await {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(e)) => Err(c.check(e).await),
                Err(_) => Err(c.timed_out()),
            },
        }
    }};
}

// ----- What to connect to -----

/// How an FTP connection is encrypted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tls {
    /// Plain FTP: the password and the files go in clear.
    None,
    /// `AUTH TLS` on the usual port, 21: FTPS as most servers offer it.
    #[default]
    Explicit,
    /// TLS from the first byte, on port 990: older servers.
    Implicit,
}

/// The usual port for `tls`: 990 for implicit TLS, else 21.
pub fn default_port(tls: Tls) -> u16 {
    if tls == Tls::Implicit {
        990
    } else {
        21
    }
}

/// An FTP host's fields, as the connection store keeps them in its params (SKEIN-40,
/// docs/connections/PLAN.md P4). The password is not here: it is in the keychain (D8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawParams")]
pub struct FtpParams {
    pub host: String,
    /// 21, or 990 for implicit TLS, when the params do not say.
    pub port: u16,
    pub user: String,
    /// Explicit TLS when the params do not say: plain FTP only when it is chosen.
    pub tls: Tls,
    /// Passive data connections (`EPSV`, else `PASV`), true when the params do not say; active
    /// ones (`EPRT`, `PORT`) only on request, since they fail behind most NATs.
    pub passive: bool,
    /// The folder to open in, absolute or under the login folder; none: the login folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// How file names are encoded: UTF-8 (none, `utf-8`), or `latin1` for old servers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

/// [`FtpParams`] as written, before the defaults and the checks.
#[derive(Deserialize)]
struct RawParams {
    host: String,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    user: String,
    #[serde(default)]
    tls: Tls,
    #[serde(default = "passive_default")]
    passive: bool,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    encoding: Option<String>,
}

fn passive_default() -> bool {
    true
}

impl TryFrom<RawParams> for FtpParams {
    type Error = String;

    fn try_from(r: RawParams) -> Result<FtpParams, String> {
        let p = FtpParams {
            host: r.host,
            port: r.port.unwrap_or(default_port(r.tls)),
            user: r.user,
            tls: r.tls,
            passive: r.passive,
            start: r.start.filter(|s| !s.is_empty()),
            encoding: r.encoding.filter(|s| !s.is_empty()),
        };
        p.check()?;
        Ok(p)
    }
}

impl FtpParams {
    /// Whether the fields can make a connection: a host and a user name with no space or control
    /// character in the host, none in the rest (a line break would end an FTP command early), a
    /// port, an encoding Skein knows.
    pub fn check(&self) -> Result<(), String> {
        if self.host.is_empty() || self.host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("{:?} is not a host", self.host));
        }
        if self.port == 0 {
            return Err("0 is not a port".into());
        }
        if self.user.is_empty() || self.user.chars().any(char::is_control) {
            return Err(format!("{:?} is not a user name", self.user));
        }
        if let Some(s) = &self.start {
            if s.chars().any(char::is_control) {
                return Err(format!("{s:?} is not a folder"));
            }
        }
        if let Some(e) = &self.encoding {
            latin1(e).ok_or_else(|| format!("{e:?} is not an encoding Skein knows (utf-8 or latin1)"))?;
        }
        Ok(())
    }

    fn latin1(&self) -> bool {
        self.encoding.as_deref().and_then(latin1).unwrap_or(false)
    }
}

/// Whether the encoding named `name` is Latin-1 (true) or UTF-8 (false); None for another.
fn latin1(name: &str) -> Option<bool> {
    match name.to_ascii_lowercase().as_str() {
        "utf-8" | "utf8" => Some(false),
        "latin1" | "latin-1" | "iso-8859-1" => Some(true),
        _ => None,
    }
}

/// Latin-1 file names, for servers older than UTF-8: each byte is the character of that number.
#[derive(Debug)]
struct Latin1;

impl suppaftp::Encoding for Latin1 {
    fn decode(&self, bytes: &[u8]) -> String {
        bytes.iter().map(|b| char::from(*b)).collect()
    }

    fn encode(&self, text: &str) -> std::io::Result<Vec<u8>> {
        text.chars()
            .map(|c| u8::try_from(u32::from(c)).map_err(|_| std::io::Error::new(ErrorKind::InvalidInput, format!("{c:?} cannot be written in Latin-1"))))
            .collect()
    }
}

// ----- Why a connection failed -----

/// Why [`Ftp::connect`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FtpConnectError {
    /// The server refused the login: its own words.
    Login(String),
    /// The server's certificate is not one Skein may accept. The app asks the user, as for an
    /// ssh host key, showing the fingerprint (lowercase hex pairs with colons) that Trust pins.
    /// `changed`: a certificate was pinned for this host and the server now shows another.
    Certificate { fingerprint: String, reason: String, changed: bool },
    Other(String),
}

impl std::fmt::Display for FtpConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FtpConnectError::Login(said) => write!(f, "the server refused the login: {said}"),
            FtpConnectError::Certificate { fingerprint, reason, changed: false } => {
                write!(f, "the server's certificate is not trusted: {reason} (SHA-256 {fingerprint})")
            }
            FtpConnectError::Certificate { fingerprint, reason, changed: true } => {
                write!(f, "the server's certificate is not the one trusted before: {reason} (SHA-256 {fingerprint})")
            }
            FtpConnectError::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for FtpConnectError {}

/// The server's words in a reply, without the reply codes.
fn said(r: &Response) -> String {
    let text = String::from_utf8_lossy(&r.body);
    let lines: Vec<&str> = text.lines().map(|l| without_code(l.trim())).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        format!("the server answered {}", r.status.code())
    } else {
        lines.join(" ")
    }
}

fn without_code(line: &str) -> &str {
    let b = line.as_bytes();
    if b.len() >= 4 && b[..3].iter().all(u8::is_ascii_digit) && (b[3] == b' ' || b[3] == b'-') {
        line[4..].trim()
    } else if b.len() == 3 && b.iter().all(u8::is_ascii_digit) {
        ""
    } else {
        line
    }
}

/// A suppaftp error in words: the server's own when it answered.
fn words(e: &FtpError) -> String {
    match e {
        FtpError::UnexpectedResponse(r) => said(r),
        FtpError::ConnectionError(io) => match io.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => {
                "the server closed the connection".into()
            }
            _ => io.to_string(),
        },
        FtpError::SecureError(s) => format!("TLS: {s}"),
        FtpError::BadResponse => "the server's answer could not be read".into(),
        FtpError::InvalidAddress(a) => format!("the server gave an address that is not one: {a}"),
        FtpError::DataConnectionAlreadyOpen => "a transfer is still open on this connection".into(),
    }
}

fn fail(e: FtpError) -> Failure {
    Failure::Other(words(&e))
}

/// The server said no (a 4xx or 5xx reply) and the connection still stands: "no such file",
/// "permission denied". 421 closes the connection, so it is not one.
fn refused(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if r.status.code() >= 400 && r.status.code() != 421)
}

fn timed_out(what: &str) -> FtpError {
    FtpError::ConnectionError(std::io::Error::new(ErrorKind::TimedOut, what.to_string()))
}

/// `fut` within `secs`, a timeout being an error like the others.
async fn within<T>(secs: u64, fut: impl Future<Output = FtpResult<T>>) -> FtpResult<T> {
    tokio::time::timeout(Duration::from_secs(secs), fut).await.unwrap_or_else(|_| Err(timed_out("the server did not answer in time")))
}

// ----- Certificates -----

/// A certificate's SHA-256 fingerprint as Skein shows and pins it: lowercase hex pairs joined by
/// colons (`3f:a0:…`).
pub fn fingerprint(der: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, der);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// Two fingerprints are the same, whatever their case and colons.
fn same_fingerprint(a: &str, b: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| *c != ':' && !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    !bare(a).is_empty() && bare(a) == bare(b)
}

/// The crypto provider, named: test builds carry aws-lc-rs too (through libunftp), and rustls
/// would not choose between two. rustls 0.23.48 marks ring's provider deprecated because it has
/// no post-quantum key exchange; aws-lc-rs has one, at the price of a C build (aws-lc-sys) in
/// the app. FTPS servers offering it are rare, so ring stays.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// The check against the system's trusted authorities, read once; None when there are none.
fn system_roots() -> Option<Arc<WebPkiServerVerifier>> {
    static ROOTS: OnceLock<Option<Arc<WebPkiServerVerifier>>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let mut store = RootCertStore::empty();
            store.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            WebPkiServerVerifier::builder_with_provider(Arc::new(store), provider()).build().ok()
        })
        .clone()
}

/// Why the certificate check refused a server, for [`FtpConnectError::Certificate`].
#[derive(Clone, Debug)]
struct Refusal {
    fingerprint: String,
    reason: String,
}

/// Skein's certificate check: the system's authorities for this host name, or the pinned
/// fingerprint. A refusal is written to `refused` for `connect` to report. The handshake's
/// signatures are checked by rustls's own functions with the ring provider's algorithms, so a
/// pinned certificate also proves the server holds its key.
#[derive(Debug)]
struct Check {
    roots: Option<Arc<WebPkiServerVerifier>>,
    pin: Option<String>,
    algorithms: WebPkiSupportedAlgorithms,
    refused: Arc<Mutex<Option<Refusal>>>,
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fingerprint = fingerprint(end_entity.as_ref());
        if self.pin.as_deref().is_some_and(|p| same_fingerprint(p, &fingerprint)) {
            return Ok(ServerCertVerified::assertion());
        }
        let e = match &self.roots {
            Some(v) => match v.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
                Ok(ok) => return Ok(ok),
                Err(e) => e,
            },
            None => rustls::Error::General("this computer's trusted authorities could not be read".into()),
        };
        let reason = refusal_words(&e, server_name);
        *self.refused.lock().unwrap_or_else(|p| p.into_inner()) = Some(Refusal { fingerprint, reason });
        Err(e)
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Why the system's authorities refused a certificate, in words.
fn refusal_words(e: &rustls::Error, name: &ServerName<'_>) -> String {
    use rustls::CertificateError as C;
    match e {
        rustls::Error::InvalidCertificate(c) => match c {
            C::UnknownIssuer => "no authority this computer trusts vouches for it (it may be self-signed)".into(),
            C::NotValidForName | C::NotValidForNameContext { .. } => format!("it is made out to another name than {}", name.to_str()),
            C::Expired | C::ExpiredContext { .. } => "it has expired".into(),
            C::NotValidYet | C::NotValidYetContext { .. } => "it is not valid yet".into(),
            C::Revoked => "it has been revoked".into(),
            C::BadSignature => "its signature does not hold".into(),
            C::InvalidPurpose | C::InvalidPurposeContext { .. } => "it is not made for a server".into(),
            // webpki's own errors come as Other; a self-signed certificate made as an authority
            // (openssl req -x509, many NAS boxes) is the usual one.
            other if format!("{other:?}").contains("CaUsedAsEndEntity") => "it is self-signed (an authority's own certificate, used as a server's)".into(),
            other => format!("it did not pass the check ({other})"),
        },
        rustls::Error::General(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The TLS side of a connection: Skein's check (with `pin`), the ring provider, TLS 1.2 or 1.3.
/// Data connections reuse it, and with it the control connection's session, which servers that
/// guard their data ports require.
async fn tls_connector(pin: Option<&str>, refused: Arc<Mutex<Option<Refusal>>>) -> Result<AsyncRustlsConnector, FtpConnectError> {
    // Reading the system's authorities touches files or the keychain: off the async threads.
    let roots = tokio::task::spawn_blocking(system_roots).await.unwrap_or(None);
    let provider = provider();
    let check = Check { roots, pin: pin.map(str::to_string), algorithms: provider.signature_verification_algorithms, refused };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| FtpConnectError::Other(format!("TLS: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(check))
        .with_no_client_auth();
    Ok(AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(config))))
}

// ----- Listings -----

/// The `mode` bits of a file's kind, as a POSIX `st_mode` (and so SFTP) has them.
fn kind_bits(e: &Entry) -> u32 {
    if e.link {
        0o120000
    } else if e.dir {
        0o040000
    } else {
        0o100000
    }
}

/// An `MLSD` line (RFC 3659 facts, then the name) as an entry; None for the folder itself and
/// its parent (`type=cdir`, `type=pdir`). A line without facts is a name.
fn from_mlsd(line: &str) -> Option<Entry> {
    let (facts, name) = match line.strip_prefix(' ') {
        Some(name) => ("", name),
        None => match line.find("; ") {
            Some(i) => (&line[..i], &line[i + 2..]),
            None => ("", line.trim()),
        },
    };
    if name.is_empty() {
        return None;
    }
    let mut e = Entry { name: name.to_string(), dir: false, link: false, size: 0, modified: None, mode: None };
    let mut perm = None;
    for fact in facts.split(';') {
        let Some((k, v)) = fact.split_once('=') else { continue };
        match k.trim().to_ascii_lowercase().as_str() {
            "type" => match v.to_ascii_lowercase().as_str() {
                "cdir" | "pdir" => return None,
                "dir" => e.dir = true,
                t if t == "link" || t.starts_with("os.unix=slink") || t.starts_with("os.unix=symlink") => e.link = true,
                _ => {}
            },
            "size" => e.size = v.parse().unwrap_or(0),
            "modify" => e.modified = mlsx_time(v),
            "unix.mode" => perm = u32::from_str_radix(v, 8).ok(),
            _ => {}
        }
    }
    e.mode = perm.map(|m| (m & 0o7777) | kind_bits(&e));
    Some(e)
}

/// An `MLSD` time (`YYYYMMDDHHMMSS[.sss]`, UTC) in seconds since 1970.
fn mlsx_time(v: &str) -> Option<u64> {
    let whole = v.split('.').next()?;
    if whole.len() != 14 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = chrono::NaiveDateTime::parse_from_str(whole, "%Y%m%d%H%M%S").ok()?;
    u64::try_from(t.and_utc().timestamp()).ok()
}

/// A `LIST` line as an entry, read as `ls -l` (POSIX) or as Windows servers write it (DOS). A
/// line neither reads is still an entry, its name the line itself and its size 0, so a server
/// with its own format shows its files rather than an empty folder. `ls`'s `total` line is not
/// an entry.
fn from_list(line: &str) -> Option<Entry> {
    let l = line.trim_end();
    if l.trim().is_empty() || l.strip_prefix("total ").is_some_and(|n| n.trim().bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let found = ListParser::parse_posix(l).map(|f| (f, true)).or_else(|_| ListParser::parse_dos(l).map(|f| (f, false)));
    let Ok((f, posix)) = found else {
        return Some(Entry { name: l.trim().to_string(), dir: false, link: false, size: 0, modified: None, mode: None });
    };
    let modified = f.modified().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs()).filter(|s| *s > 0);
    let mut e = Entry { name: f.name().to_string(), dir: f.is_directory(), link: f.is_symlink(), size: f.size() as u64, modified, mode: None };
    if posix {
        let who = [PosixPexQuery::Owner, PosixPexQuery::Group, PosixPexQuery::Others];
        let bits = who.iter().fold(0u32, |m, w| (m << 3) | (u32::from(f.can_read(*w)) << 2) | (u32::from(f.can_write(*w)) << 1) | u32::from(f.can_execute(*w)));
        e.mode = Some(bits | kind_bits(&e));
    }
    Some(e)
}

/// A listing's lines as entries, `.` and `..` left out.
fn entries(lines: &[String], mlsd: bool) -> Vec<Entry> {
    lines
        .iter()
        .filter_map(|l| if mlsd { from_mlsd(l) } else { from_list(l) })
        .filter(|e| e.name != "." && e.name != "..")
        .collect()
}

/// A path's folder and last part (`/a/b` → `/a`, `b`).
fn parent_and_name(path: &str) -> (&str, &str) {
    let path = path.trim_end_matches('/');
    match path.rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some((dir, name)) => (dir, name),
        None => (".", path),
    }
}

/// Where a passive data connection goes: the `PASV` reply's address, unless it is a private or
/// unspecified one while the server is reached at a public one (a server behind NAT that
/// gives its inside address); then the server's own address with the reply's port.
fn passive_target(reply: SocketAddr, server: IpAddr) -> SocketAddr {
    let inside = |ip: IpAddr| match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified(),
        IpAddr::V6(v) => v.is_loopback() || v.is_unspecified(),
    };
    if reply.ip().is_unspecified() || (inside(reply.ip()) && !inside(server)) {
        SocketAddr::new(server, reply.port())
    } else {
        reply
    }
}

// ----- One connection -----

/// What a server offers, from `FEAT`.
#[derive(Clone, Copy, Debug, Default)]
struct Feats {
    /// `MLST` and `MLSD`: listings in facts, not in `ls` text.
    mlst: bool,
    size: bool,
    epsv: bool,
    utf8: bool,
}

/// What is at a path.
enum Kind {
    Dir,
    File(u64),
}

/// One logged-in control connection, and what its server offers.
struct Conn {
    s: Stream,
    feats: Feats,
    /// Why the connection cannot be used any more; None while it stands.
    ended: Arc<Mutex<Option<String>>>,
}

/// The TCP connection to `host`: each of its addresses in turn.
async fn dial(host: &str, port: u16) -> Result<TcpStream, String> {
    let wait = Duration::from_secs(CONNECT_SECS);
    let addrs = tokio::time::timeout(wait, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| format!("{host}: the name did not resolve in {CONNECT_SECS} s"))?
        .map_err(|e| format!("{host}: {e}"))?;
    let mut last = format!("{host}: no address");
    for a in addrs {
        match tokio::time::timeout(wait, TcpStream::connect(a)).await {
            Ok(Ok(t)) => {
                let _ = t.set_nodelay(true);
                return Ok(t);
            }
            Ok(Err(e)) => last = format!("{a}: {e}"),
            Err(_) => last = format!("{a}: no answer in {CONNECT_SECS} s"),
        }
    }
    Err(last)
}

/// Opens a connection and logs in: TLS as `p` says, the user's encoding, binary transfers,
/// passive or active data connections. `no_mlst`: list with `LIST` whatever the server offers.
async fn open(p: &FtpParams, password: &str, pin: Option<&str>, no_mlst: bool) -> Result<Conn, FtpConnectError> {
    use FtpConnectError::Other;
    p.check().map_err(Other)?;
    let tcp = dial(&p.host, p.port).await.map_err(Other)?;
    let server = tcp.peer_addr().map_err(|e| Other(e.to_string()))?.ip();
    let refused: Arc<Mutex<Option<Refusal>>> = Arc::new(Mutex::new(None));
    // A TLS failure is the certificate check's when it refused; the server's otherwise.
    let tls_failed = |e: FtpError| match refused.lock().unwrap_or_else(|p| p.into_inner()).take() {
        Some(r) => FtpConnectError::Certificate { fingerprint: r.fingerprint, reason: r.reason, changed: pin.is_some() },
        None if refused_tls(&e) => Other(format!("the server does not offer TLS (FTPS): {}", words(&e))),
        None => Other(words(&e)),
    };
    let s = match p.tls {
        Tls::None => within(REQUEST_SECS, Stream::connect_with_stream(tcp)).await.map_err(|e| Other(words(&e)))?,
        Tls::Explicit => {
            let s = within(REQUEST_SECS, Stream::connect_with_stream(tcp)).await.map_err(|e| Other(words(&e)))?;
            let tls = tls_connector(pin, refused.clone()).await?;
            within(REQUEST_SECS, s.into_secure(tls, &p.host)).await.map_err(tls_failed)?
        }
        Tls::Implicit => {
            let tls = tls_connector(pin, refused.clone()).await?;
            within(REQUEST_SECS, Stream::connect_secure_implicit_with_stream(tcp, tls, &p.host)).await.map_err(tls_failed)?
        }
    };
    let mut s = if p.passive {
        s.passive_stream_builder(move |reply| Box::pin(async move { TcpStream::connect(passive_target(reply, server)).await.map_err(FtpError::ConnectionError) }))
    } else {
        s.active_mode(Duration::from_secs(ACTIVE_SECS))
    };
    let latin1 = p.latin1();
    if latin1 {
        s.set_encoding(Latin1).await;
    }
    match within(REQUEST_SECS, s.login(p.user.as_str(), password)).await {
        Ok(()) => {}
        Err(FtpError::UnexpectedResponse(r)) if (500..600).contains(&r.status.code()) => return Err(FtpConnectError::Login(said(&r))),
        Err(e) => return Err(Other(words(&e))),
    }
    if p.tls == Tls::Implicit {
        // Explicit TLS asks for protected data connections as it starts (suppaftp's
        // into_secure); implicit TLS asks here. A server that protects them anyway may refuse.
        let _ = within(REQUEST_SECS, s.custom_command("PBSZ 0", &[Status::CommandOk])).await;
        let _ = within(REQUEST_SECS, s.custom_command("PROT P", &[Status::CommandOk])).await;
    }
    let feats = match within(REQUEST_SECS, s.feat()).await {
        Ok(f) => {
            let has = |name: &str| f.keys().any(|k| k.eq_ignore_ascii_case(name));
            Feats { mlst: has("MLST") && !no_mlst, size: has("SIZE"), epsv: has("EPSV"), utf8: has("UTF8") }
        }
        Err(_) => Feats::default(),
    };
    if feats.utf8 && !latin1 {
        // Some servers (IIS) send UTF-8 names only once asked; one that says no keeps its own.
        let _ = within(REQUEST_SECS, s.opts("UTF8", Some("ON"))).await;
    }
    within(REQUEST_SECS, s.transfer_type(FileType::Binary)).await.map_err(|e| Other(format!("binary transfers (TYPE I): {}", words(&e))))?;
    if p.passive && (feats.epsv || server.is_ipv6()) {
        s.set_mode(Mode::ExtendedPassive);
    }
    Ok(Conn { s, feats, ended: Arc::new(Mutex::new(None)) })
}

/// The server refused `AUTH TLS`: it offers no FTPS.
fn refused_tls(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if r.status.code() >= 500)
}

impl Conn {
    fn ended(&self) -> Option<String> {
        self.ended.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Ends the connection for good, with why (the first reason stays).
    fn end(&self, why: &str) {
        let mut e = self.ended.lock().unwrap_or_else(|p| p.into_inner());
        if e.is_none() {
            *e = Some(why.to_string());
        }
    }

    /// The error every call gets once the connection has ended.
    fn gone(&self) -> Option<FtpError> {
        self.ended().map(|why| FtpError::ConnectionError(std::io::Error::new(ErrorKind::NotConnected, why)))
    }

    /// A call got no answer in time: the control connection may answer it later, out of step,
    /// so it is not used again.
    fn timed_out(&self) -> FtpError {
        const WHY: &str = "the server did not answer in time";
        self.end(WHY);
        timed_out(WHY)
    }

    /// After a call failed: whether the control connection still stands. A closed or unreadable
    /// one (or a data connection's failure that left a reply unread) fails a `NOOP`, and the
    /// connection ends; a 421 ends it at once.
    async fn check(&mut self, e: FtpError) -> FtpError {
        let dead = match &e {
            FtpError::UnexpectedResponse(r) => r.status.code() == 421,
            FtpError::ConnectionError(_) | FtpError::BadResponse | FtpError::SecureError(_) => {
                !matches!(tokio::time::timeout(Duration::from_secs(PROBE_SECS), self.s.noop()).await, Ok(Ok(())))
            }
            FtpError::InvalidAddress(_) | FtpError::DataConnectionAlreadyOpen => false,
        };
        if dead {
            self.end(&words(&e));
        }
        e
    }

    /// Says goodbye; a server that does not answer is left.
    async fn quit(&mut self) {
        if self.gone().is_none() {
            let _ = tokio::time::timeout(Duration::from_secs(PROBE_SECS), self.s.quit()).await;
        }
        self.end("the connection was closed");
    }

    /// A folder's entries as the server lists them: links not followed, in the server's order.
    async fn list_raw(&mut self, path: &str) -> Result<Vec<Entry>, Failure> {
        // Into the folder, then list it: a path as LIST's argument is a pattern on some servers.
        on!(self, REQUEST_SECS, cwd(path)).map_err(fail)?;
        let mlsd = self.feats.mlst;
        let lines = if mlsd { on!(self, LIST_SECS, mlsd(None)) } else { on!(self, LIST_SECS, list(None)) }.map_err(fail)?;
        Ok(entries(&lines, mlsd))
    }

    /// What is at `path`, None when nothing is: `MLST` where the server has it, else a folder
    /// if `CWD` goes in, else a file if `SIZE` answers, else what its folder's listing says.
    async fn stat(&mut self, path: &str) -> Result<Option<Kind>, Failure> {
        if self.feats.mlst {
            match on!(self, REQUEST_SECS, mlst(Some(path))) {
                Ok(line) => {
                    let line = line.trim_start();
                    let kind = line.split(';').find_map(|f| f.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("type")).map(|(_, v)| v.to_ascii_lowercase()));
                    let size = line.split(';').find_map(|f| f.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("size")).and_then(|(_, v)| v.parse().ok()));
                    return Ok(Some(match kind.as_deref() {
                        Some("dir" | "cdir" | "pdir") => Kind::Dir,
                        Some(t) if t.starts_with("os.unix=slink") || t.starts_with("os.unix=symlink") || t == "link" => {
                            if on!(self, REQUEST_SECS, cwd(path)).is_ok() {
                                Kind::Dir
                            } else {
                                Kind::File(size.unwrap_or(0))
                            }
                        }
                        _ => Kind::File(size.unwrap_or(0)),
                    }));
                }
                Err(e) if refused(&e) => return Ok(None),
                Err(e) => return Err(fail(e)),
            }
        }
        match on!(self, REQUEST_SECS, cwd(path)) {
            Ok(()) => return Ok(Some(Kind::Dir)),
            Err(e) if !refused(&e) => return Err(fail(e)),
            Err(_) => {}
        }
        match on!(self, REQUEST_SECS, size(path)) {
            Ok(n) => return Ok(Some(Kind::File(n as u64))),
            Err(e) if !refused(&e) => return Err(fail(e)),
            Err(_) if self.feats.size => return Ok(None),
            Err(_) => {}
        }
        let (dir, name) = parent_and_name(path);
        Ok(self.list_raw(dir).await.ok().and_then(|l| l.into_iter().find(|e| e.name == name)).map(|e| if e.dir { Kind::Dir } else { Kind::File(e.size) }))
    }

    async fn exists(&mut self, path: &str) -> Result<bool, Failure> {
        Ok(self.stat(path).await?.is_some())
    }

    /// Where a remote target goes under `exists`: its path, or None to skip.
    async fn target(&mut self, dir: &str, name: &str, exists: Exists) -> Result<Option<String>, Failure> {
        let p = join(dir, name);
        if !self.exists(&p).await? {
            return Ok(Some(p));
        }
        match exists {
            Exists::Ask => Err(Failure::Exists(name.into())),
            Exists::Replace => Ok(Some(p)),
            Exists::Skip => Ok(None),
            Exists::Keep => {
                for n in 2.. {
                    let q = join(dir, &numbered(name, n));
                    if !self.exists(&q).await? {
                        return Ok(Some(q));
                    }
                }
                unreachable!()
            }
        }
    }

    /// Deletes a file, or a folder with everything in it. The path's kind comes from its
    /// folder's listing, so a link is removed as a link, never followed into.
    async fn remove(&mut self, path: &str) -> Result<(), Failure> {
        let (parent, name) = parent_and_name(path);
        if name.is_empty() || name == "." || name == ".." {
            return Err(other("not a file name"));
        }
        let listed = self.list_raw(parent).await?.into_iter().find(|e| e.name == name);
        let dir = match listed {
            Some(e) => e.dir && !e.link,
            // Not listed (a hidden name on a server whose LIST leaves them out).
            None => matches!(self.stat(path).await?, Some(Kind::Dir)),
        };
        if !dir {
            return on!(self, REQUEST_SECS, rm(path)).map_err(fail);
        }
        // Depth first, without recursion in async: a stack of folders, emptied then removed.
        let mut stack = vec![(path.to_string(), false)];
        while let Some((dir, seen)) = stack.pop() {
            if seen {
                on!(self, REQUEST_SECS, rmdir(dir.as_str())).map_err(fail)?;
                continue;
            }
            stack.push((dir.clone(), true));
            for e in self.list_raw(&dir).await? {
                let p = join(&dir, &e.name);
                if e.dir && !e.link {
                    stack.push((p, false));
                } else {
                    on!(self, REQUEST_SECS, rm(p.as_str())).map_err(fail)?;
                }
            }
        }
        Ok(())
    }

    /// The total size of a file or folder (links not followed inside a folder).
    async fn size_of(&mut self, path: &str) -> Result<u64, Failure> {
        let dir = match self.stat(path).await? {
            None => return Err(other(format!("{path}: no such file or folder"))),
            Some(Kind::File(n)) => return Ok(n),
            Some(Kind::Dir) => path.to_string(),
        };
        let mut total = 0u64;
        let mut stack = vec![dir];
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

    /// Uploads a local file or folder to the remote path `target` (chosen already).
    async fn upload(&mut self, local: &Path, target: &str, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<(), Failure> {
        if !local.is_dir() {
            self.put(local, target, 0, progress, stop).await?;
            return Ok(());
        }
        if !self.exists(target).await? {
            on!(self, REQUEST_SECS, mkdir(target)).map_err(fail)?;
        }
        let mut sent = 0u64;
        let mut stack = vec![(local.to_path_buf(), target.to_string())];
        while let Some((from, to)) = stack.pop() {
            for e in std::fs::read_dir(&from).map_err(other)?.flatten() {
                let Some(n) = e.file_name().to_str().map(str::to_string) else { continue };
                let p = e.path();
                let q = join(&to, &n);
                let t = e.file_type().map_err(other)?;
                if t.is_dir() {
                    if !self.exists(&q).await? {
                        on!(self, REQUEST_SECS, mkdir(q.as_str())).map_err(fail)?;
                    }
                    stack.push((p, q));
                } else if t.is_file() {
                    sent += self.put(&p, &q, sent, progress, stop).await?;
                }
            }
        }
        Ok(())
    }

    /// Sends one file in chunks. Stopped, the part the server got is deleted.
    async fn put(&mut self, from: &Path, to: &str, before: u64, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<u64, Failure> {
        let mut src = tokio::fs::File::open(from).await.map_err(other)?;
        let mut dst = on!(self, REQUEST_SECS, put_with_stream(to)).map_err(fail)?;
        let wait = Duration::from_secs(REQUEST_SECS);
        let mut buf = vec![0u8; CHUNK];
        let mut n = 0u64;
        loop {
            if stop.load(Ordering::Relaxed) {
                // The server keeps what it got once the data connection closes: then it goes.
                let _ = tokio::time::timeout(wait, dst.finish()).await;
                let _ = on!(self, REQUEST_SECS, rm(to));
                return Err(Failure::Stopped);
            }
            let k = src.read(&mut buf).await.map_err(other)?;
            if k == 0 {
                break;
            }
            match tokio::time::timeout(wait, dst.write_all(&buf[..k])).await {
                Ok(Ok(())) => {}
                // The server closed the data connection; its reply says why ("disk full").
                Ok(Err(e)) => {
                    return Err(match tokio::time::timeout(Duration::from_secs(PROBE_SECS), dst.finish()).await {
                        Ok(Err(fe)) => fail(fe),
                        _ => other(e),
                    })
                }
                Err(_) => return Err(other("the server stopped taking data")),
            }
            n += k as u64;
            progress(before + n);
        }
        match tokio::time::timeout(wait, dst.finish()).await {
            Ok(r) => r.map_err(fail)?,
            Err(_) => return Err(other("the server did not confirm the upload")),
        }
        Ok(n)
    }

    /// Downloads a remote file or folder to the local path `target` (chosen already).
    async fn download(&mut self, remote: &str, target: &Path, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<(), Failure> {
        match self.stat(remote).await? {
            None => Err(other(format!("{remote}: no such file or folder"))),
            Some(Kind::File(_)) => self.get(remote, target, 0, progress, stop).await.map(|_| ()),
            Some(Kind::Dir) => {
                std::fs::create_dir_all(target).map_err(other)?;
                let mut got = 0u64;
                let mut stack = vec![(remote.to_string(), target.to_path_buf())];
                while let Some((from, to)) = stack.pop() {
                    for e in self.list_raw(&from).await? {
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
                            got += self.get(&p, &q, got, progress, stop).await?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Receives one file in chunks. Stopped, the local part is deleted.
    async fn get(&mut self, from: &str, to: &Path, before: u64, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<u64, Failure> {
        let mut src = on!(self, REQUEST_SECS, retr_as_stream(from)).map_err(fail)?;
        let mut dst = tokio::fs::File::create(to).await.map_err(other)?;
        let wait = Duration::from_secs(REQUEST_SECS);
        let mut buf = vec![0u8; CHUNK];
        let mut n = 0u64;
        loop {
            if stop.load(Ordering::Relaxed) {
                drop(dst);
                let _ = std::fs::remove_file(to);
                // Closing the data connection ends the transfer; the connection is left after.
                drop(src);
                return Err(Failure::Stopped);
            }
            let k = match tokio::time::timeout(wait, src.read(&mut buf)).await {
                Ok(r) => r.map_err(other)?,
                Err(_) => return Err(other("the server stopped sending")),
            };
            if k == 0 {
                break;
            }
            dst.write_all(&buf[..k]).await.map_err(other)?;
            n += k as u64;
            progress(before + n);
        }
        match tokio::time::timeout(wait, src.finish()).await {
            Ok(r) => r.map_err(fail)?,
            Err(_) => return Err(other("the server did not confirm the download")),
        }
        dst.flush().await.map_err(other)?;
        Ok(n)
    }
}

// ----- The host -----

/// An FTP host's files: the browsing connection, and what it takes to open the transfers' own.
pub struct Ftp {
    params: FtpParams,
    /// Each transfer logs in again with it; it lives as long as the connection, in memory only.
    password: String,
    pin: Option<String>,
    home: String,
    browse: tokio::sync::Mutex<Conn>,
    /// The browsing connection's: why it ended, readable without waiting for the lock.
    ended: Arc<Mutex<Option<String>>>,
    no_mlst: AtomicBool,
}

impl Ftp {
    /// Connects and logs in. `password` is the account's (from the keychain or the login
    /// dialog); `pin` the fingerprint of the certificate the user trusted for this host, if
    /// any. The folder the browser opens in is `start` when given (it must exist), else the one
    /// the login starts in.
    pub async fn connect(params: &FtpParams, password: &str, pin: Option<&str>) -> Result<Ftp, FtpConnectError> {
        let mut c = open(params, password, pin, false).await?;
        if let Some(start) = &params.start {
            on!(&mut c, REQUEST_SECS, cwd(start.as_str())).map_err(|e| FtpConnectError::Other(format!("{start}: {}", words(&e))))?;
        }
        let home = match on!(&mut c, REQUEST_SECS, pwd()) {
            Ok(p) => p,
            Err(_) if c.gone().is_none() => params.start.clone().filter(|s| s.starts_with('/')).unwrap_or_else(|| "/".into()),
            Err(e) => return Err(FtpConnectError::Other(words(&e))),
        };
        let ended = c.ended.clone();
        Ok(Ftp {
            params: params.clone(),
            password: password.to_string(),
            pin: pin.map(str::to_string),
            home,
            browse: tokio::sync::Mutex::new(c),
            ended,
            no_mlst: AtomicBool::new(false),
        })
    }

    /// Lists with `LIST` from now on, even when the server offers `MLSD`, as on a server without
    /// it: the tests' way to the `LIST` reader.
    #[doc(hidden)]
    pub async fn without_mlst(&self) {
        self.no_mlst.store(true, Ordering::Relaxed);
        self.browse.lock().await.feats.mlst = false;
    }

    /// The folder the browser opens in.
    pub async fn home(&self) -> Result<String, Failure> {
        Ok(self.home.clone())
    }

    /// A folder's path as the server resolves it (a typed path, `..`, a link): into it, then
    /// where that is. A relative path is under the home folder.
    pub async fn canonical(&self, path: &str) -> Result<String, Failure> {
        let path = if path.starts_with('/') { path.to_string() } else { join(&self.home, path) };
        let mut c = self.browse.lock().await;
        on!(&mut c, REQUEST_SECS, cwd(path.as_str())).map_err(fail)?;
        on!(&mut c, REQUEST_SECS, pwd()).map_err(fail)
    }

    /// A folder's entries: folders first, then by name (case aside); `.` and `..` left out.
    pub async fn list(&self, path: &str) -> Result<Vec<Entry>, Failure> {
        let mut c = self.browse.lock().await;
        let mut out = c.list_raw(path).await?;
        // A link to a folder opens as one.
        for e in out.iter_mut().filter(|e| e.link) {
            if on!(&mut c, REQUEST_SECS, cwd(join(path, &e.name))).is_ok() {
                e.dir = true;
            }
        }
        sort(&mut out);
        Ok(out)
    }

    pub async fn exists(&self, path: &str) -> bool {
        self.browse.lock().await.exists(path).await.unwrap_or(false)
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), Failure> {
        let mut c = self.browse.lock().await;
        on!(&mut c, REQUEST_SECS, mkdir(path)).map_err(fail)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), Failure> {
        let mut c = self.browse.lock().await;
        if c.exists(to).await? {
            return Err(Failure::Exists(base_name(to).into()));
        }
        on!(&mut c, REQUEST_SECS, rename(from, to)).map_err(fail)
    }

    /// Deletes a file, or a folder with everything in it.
    pub async fn remove(&self, path: &str) -> Result<(), Failure> {
        self.browse.lock().await.remove(path).await
    }

    /// Opens a connection for one transfer, as the browsing one was opened.
    async fn transfer(&self) -> Result<Conn, Failure> {
        open(&self.params, &self.password, self.pin.as_deref(), self.no_mlst.load(Ordering::Relaxed)).await.map_err(|e| Failure::Other(e.to_string()))
    }

    /// Uploads a local file or folder into the remote folder `dir`, on a connection of its own.
    /// `progress` gets the bytes sent so far. Returns the remote path, or None when skipped.
    pub async fn upload(&self, local: &Path, dir: &str, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<String>, Failure> {
        let name = local.file_name().and_then(|n| n.to_str()).ok_or_else(|| other("not a file name"))?.to_string();
        let target = self.browse.lock().await.target(dir, &name, exists).await?;
        let Some(target) = target else { return Ok(None) };
        let mut t = self.transfer().await?;
        let done = t.upload(local, &target, progress, stop).await;
        t.quit().await;
        done.map(|()| Some(target))
    }

    /// Downloads a remote file or folder into the local folder `dir`, on a connection of its
    /// own (a copy that keeps both when the name is taken, as browsers do, unless `exists` says
    /// otherwise). Returns the local path, or None when skipped.
    pub async fn download(&self, remote: &str, dir: &Path, exists: Exists, progress: &(dyn Fn(u64) + Sync), stop: &AtomicBool) -> Result<Option<PathBuf>, Failure> {
        let name = base_name(remote);
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(other("not a file name"));
        }
        let Some(target) = local_target(dir, name, exists)? else { return Ok(None) };
        let mut t = self.transfer().await?;
        let done = t.download(remote, &target, progress, stop).await;
        t.quit().await;
        done.map(|()| Some(target))
    }

    /// The total size of a remote file or folder, for a transfer's progress.
    pub async fn size_of(&self, path: &str) -> Result<u64, Failure> {
        self.browse.lock().await.size_of(path).await
    }

    /// Keeps the browsing connection open: many servers drop one idle for a minute or more. The
    /// app sends it every 30 s while the host's files are open.
    pub async fn noop(&self) -> Result<(), Failure> {
        let mut c = self.browse.lock().await;
        on!(&mut c, REQUEST_SECS, noop()).map_err(fail)
    }

    /// Whether the browsing connection has ended, and why.
    pub fn ended(&self) -> Option<String> {
        self.ended.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Ends the browsing connection (`QUIT`).
    pub async fn close(&self) {
        self.browse.lock().await.quit().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the dialog says of a self-signed certificate: an authority's own one (openssl req -x509,
    /// many NAS boxes) and a plain one (SKEIN-41's look found the first shown as webpki's name).
    #[test]
    fn a_self_signed_certificate_is_called_so() {
        // Each its own name: rcgen gives every certificate the same one, and webpki would take
        // the unrelated root for the issuer.
        let made = |dns: &str, cn: &str, ca: bool| {
            let mut p = rcgen::CertificateParams::new(vec![dns.to_string()]).unwrap();
            p.distinguished_name = rcgen::DistinguishedName::new();
            p.distinguished_name.push(rcgen::DnType::CommonName, cn);
            if ca {
                p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            }
            p.self_signed(&rcgen::KeyPair::generate().unwrap()).unwrap()
        };
        // An unrelated authority, so the verifier has a root to be built with.
        let mut roots = RootCertStore::empty();
        roots.add(made("other.lan", "Other Authority", true).der().clone()).unwrap();
        let v = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build().unwrap();
        let name = ServerName::try_from("nas.local").unwrap();
        let words = |ca: bool| {
            let cert = made("nas.local", "nas.local", ca);
            let e = v.verify_server_cert(cert.der(), &[], &name, &[], UnixTime::now()).unwrap_err();
            refusal_words(&e, &name)
        };
        let (ca, plain) = (words(true), words(false));
        assert!(ca.starts_with("it is self-signed"), "{ca}");
        assert!(plain.contains("it may be self-signed"), "{plain}");
    }

    fn params(json: &str) -> Result<FtpParams, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    #[test]
    fn params_take_defaults() {
        let p = params(r#"{"host":"nas.lan","user":"backup"}"#).unwrap();
        assert_eq!((p.port, p.tls, p.passive, p.start.as_deref(), p.encoding.as_deref()), (21, Tls::Explicit, true, None, None));
        let p = params(r#"{"host":"nas.lan","user":"backup","tls":"implicit"}"#).unwrap();
        assert_eq!((p.port, p.tls), (990, Tls::Implicit));
        let p = params(r#"{"host":"10.0.0.5","user":"cam","tls":"none","port":2121,"passive":false,"start":"/dcim","encoding":"latin1"}"#).unwrap();
        assert_eq!((p.port, p.tls, p.passive, p.start.as_deref()), (2121, Tls::None, false, Some("/dcim")));
        assert!(p.latin1());
        let p = params(r#"{"host":"h","user":"u","start":"","encoding":""}"#).unwrap();
        assert_eq!((p.start, p.encoding), (None, None));
        // Extra fields of the store's params are not the FTP client's business.
        assert!(params(r#"{"host":"h","user":"u","icon":"hard-drive"}"#).is_ok());
    }

    /// The store exports and imports params as JSON: these names, `tls` in lowercase, no empty
    /// `start` or `encoding`.
    #[test]
    fn params_as_json() {
        let p = params(r#"{"host":"nas.lan","user":"backup","tls":"implicit"}"#).unwrap();
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v, serde_json::json!({"host":"nas.lan","port":990,"user":"backup","tls":"implicit","passive":true}));
        assert_eq!(serde_json::from_value::<FtpParams>(v).unwrap(), p);
        let p = FtpParams { start: Some("/srv".into()), encoding: Some("latin1".into()), tls: Tls::None, ..p };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!((v["tls"].as_str(), v["start"].as_str(), v["encoding"].as_str()), (Some("none"), Some("/srv"), Some("latin1")));
        assert_eq!(serde_json::from_value::<FtpParams>(v).unwrap(), p);
    }

    #[test]
    fn params_are_checked() {
        for bad in [
            r#"{"host":"","user":"u"}"#,
            r#"{"host":"a b","user":"u"}"#,
            "{\"host\":\"a\\nb\",\"user\":\"u\"}",
            r#"{"host":"h","user":""}"#,
            r#"{"host":"h"}"#,
            "{\"host\":\"h\",\"user\":\"u\\r\\nDELE x\"}",
            r#"{"host":"h","user":"u","port":0}"#,
            r#"{"host":"h","user":"u","encoding":"shift-jis"}"#,
            r#"{"host":"h","user":"u","tls":"ssl"}"#,
            r#"{"user":"u"}"#,
        ] {
            assert!(params(bad).is_err(), "{bad}");
        }
        let p = FtpParams { host: "h".into(), port: 21, user: "u".into(), tls: Tls::None, passive: true, start: Some("a\0".into()), encoding: None };
        assert!(p.check().is_err());
    }

    #[test]
    fn a_list_line_that_cannot_be_read_is_still_an_entry() {
        let e = from_list("Some server's own format: report.pdf").unwrap();
        assert_eq!(e, Entry { name: "Some server's own format: report.pdf".into(), dir: false, link: false, size: 0, modified: None, mode: None });
        assert_eq!(from_list("total 12"), None);
        assert_eq!(from_list("   "), None);
    }

    #[test]
    fn list_lines_posix_and_dos() {
        let d = from_list("drwxr-x--- 2 user group 4096 Nov 5 13:46 photos").unwrap();
        assert!(d.dir && !d.link, "{d:?}");
        assert_eq!((d.name.as_str(), d.mode), ("photos", Some(0o040750)));
        let f = from_list("-rw-r--r-- 1 1000 1000 1234 Jan 10 2024 a b.txt").unwrap();
        assert_eq!((f.name.as_str(), f.size, f.mode), ("a b.txt", 1234, Some(0o100644)));
        assert!(f.modified.is_some());
        let l = from_list("lrwxrwxrwx 1 user group 7 Nov 5 13:46 current -> v1.2").unwrap();
        assert!(l.link && !l.dir);
        assert_eq!(l.name, "current");
        let w = from_list("10-19-20  03:19PM       <DIR>          pub").unwrap();
        assert!(w.dir && w.mode.is_none());
        assert_eq!(w.name, "pub");
        let w = from_list("04-08-14  03:09PM                  403 readme.txt").unwrap();
        assert_eq!((w.name.as_str(), w.size, w.dir), ("readme.txt", 403, false));
        let lines: Vec<String> = ["total 3", "drwxr-xr-x 2 u g 4096 Nov 5 13:46 .", "drwxr-xr-x 2 u g 4096 Nov 5 13:46 ..", "?? odd"].map(String::from).to_vec();
        assert_eq!(entries(&lines, false).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["?? odd"]);
    }

    #[test]
    fn mlsd_lines() {
        let f = from_mlsd("type=file;size=1234;modify=20240110120000.123;UNIX.mode=0644; a; b.txt").unwrap();
        assert_eq!((f.name.as_str(), f.size, f.dir, f.mode, f.modified), ("a; b.txt", 1234, false, Some(0o100644), Some(1_704_888_000)));
        let d = from_mlsd("Type=dir;Modify=20201019151930; photos").unwrap();
        assert!(d.dir && d.mode.is_none());
        assert_eq!(from_mlsd("type=cdir;modify=20201019151930; /home/u").map(|e| e.name), None);
        assert_eq!(from_mlsd("type=pdir; ..").map(|e| e.name), None);
        let l = from_mlsd("type=OS.unix=slink:/srv/v1;size=7; current").unwrap();
        assert!(l.link);
        assert_eq!(from_mlsd(" bare name").unwrap().name, "bare name");
        assert_eq!(from_mlsd("no facts at all").unwrap().name, "no facts at all");
        assert_eq!(mlsx_time("2024011012000"), None);
    }

    #[test]
    fn fingerprints() {
        // SHA-256 of "abc" (FIPS 180-2's example).
        let fp = fingerprint(b"abc");
        assert_eq!(fp, "ba:78:16:bf:8f:01:cf:ea:41:41:40:de:5d:ae:22:23:b0:03:61:a3:96:17:7a:9c:b4:10:ff:61:f2:00:15:ad");
        assert!(same_fingerprint(&fp.to_uppercase(), &fp));
        assert!(same_fingerprint(&fp.replace(':', ""), &fp));
        assert!(!same_fingerprint(&fingerprint(b"abd"), &fp));
        assert!(!same_fingerprint("", ""));
    }

    #[test]
    fn the_servers_words() {
        let r = Response::new(Status::NotLoggedIn, b"530 Login incorrect.\r\n".to_vec());
        assert_eq!(said(&r), "Login incorrect.");
        let r = Response::new(Status::FileUnavailable, b"550-No such file\r\n550 or folder\r\n".to_vec());
        assert_eq!(said(&r), "No such file or folder");
        assert_eq!(said(&Response::new(Status::NotLoggedIn, b"530\r\n".to_vec())), "the server answered 530");
        assert!(refused(&FtpError::UnexpectedResponse(r)));
        assert!(!refused(&FtpError::UnexpectedResponse(Response::new(Status::NotAvailable, b"421 Bye".to_vec()))));
    }

    #[test]
    fn passive_addresses() {
        let public: IpAddr = "203.0.113.9".parse().unwrap();
        let lan: IpAddr = "192.168.1.20".parse().unwrap();
        let inside: SocketAddr = "10.0.0.5:50000".parse().unwrap();
        assert_eq!(passive_target(inside, public), "203.0.113.9:50000".parse().unwrap());
        assert_eq!(passive_target(inside, lan), inside);
        assert_eq!(passive_target("0.0.0.0:4000".parse().unwrap(), lan), "192.168.1.20:4000".parse().unwrap());
        let other: SocketAddr = "198.51.100.7:4000".parse().unwrap();
        assert_eq!(passive_target(other, public), other);
    }

    #[test]
    fn paths() {
        assert_eq!(parent_and_name("/a/b"), ("/a", "b"));
        assert_eq!(parent_and_name("/a/"), ("/", "a"));
        assert_eq!(parent_and_name("/"), (".", ""));
        assert_eq!(parent_and_name("x"), (".", "x"));
    }

    #[test]
    fn latin1_names() {
        use suppaftp::Encoding;
        assert_eq!(Latin1.decode(b"caf\xe9.txt"), "café.txt");
        assert_eq!(Latin1.encode("café.txt").unwrap(), b"caf\xe9.txt");
        assert!(Latin1.encode("日本").is_err());
    }

    /// The app runs these in its async commands, which must be sendable between threads.
    #[test]
    fn the_calls_can_move_between_threads() {
        fn send<T: Send>(_: T) {}
        let quiet = |_: u64| {};
        let _ = |f: &Ftp, p: &Path, s: &AtomicBool| {
            send(f.list("/"));
            send(f.canonical(".."));
            send(f.exists("/a"));
            send(f.mkdir("/a"));
            send(f.rename("/a", "/b"));
            send(f.remove("/a"));
            send(f.size_of("/a"));
            send(f.noop());
            send(f.close());
            send(f.upload(p, "/", Exists::Ask, &quiet, s));
            send(f.download("/a", p, Exists::Ask, &quiet, s));
        };
        send(Ftp::connect(&params(r#"{"host":"h","user":"u"}"#).unwrap(), "pw", None));
    }
}
