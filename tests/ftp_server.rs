//! End to end: FTP and FTPS (SKEIN-41, docs/ftp/PROPOSAL.md) against libunftp, an FTP server in
//! the test's own process, on a free port of 127.0.0.1 over a temporary folder, so CI
//! needs no server installed. Every step the Files panel uses, with MLSD and with LIST, in
//! passive and in active mode; then FTPS, explicit and implicit, with a self-signed certificate:
//! refused until pinned, accepted pinned, refused again (as changed) under another pin.

use async_trait::async_trait;
use libunftp::options::ActivePassiveMode;
use libunftp::ServerBuilder;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use skein::ftp::{Ftp, FtpConnectError, FtpParams, Tls};
use skein::sftp::{join, Exists, Failure};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use unftp_core::auth::{AuthenticationError, Authenticator, Credentials, Principal};
use unftp_sbe_fs::Filesystem;

const USER: &str = "skein";
const PASSWORD: &str = "s3cret pass";

/// The server's one account.
#[derive(Debug)]
struct OneUser;

#[async_trait]
impl Authenticator for OneUser {
    async fn authenticate(&self, username: &str, creds: &Credentials) -> Result<Principal, AuthenticationError> {
        if username == USER && creds.password.as_deref() == Some(PASSWORD) {
            Ok(Principal { username: username.to_string() })
        } else {
            Err(AuthenticationError::BadPassword)
        }
    }
}

/// A self-signed certificate (for localhost and 127.0.0.1) and its files for libunftp.
struct Cert {
    der: Vec<u8>,
    key_der: Vec<u8>,
    cert_file: PathBuf,
    key_file: PathBuf,
    /// Worked out here rather than with Skein's own function: SHA-256, hex pairs, colons.
    fingerprint: String,
}

fn cert(dir: &Path) -> Cert {
    let c = rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
    let cert_file = dir.join("server.pem");
    let key_file = dir.join("server.key");
    std::fs::write(&cert_file, c.cert.pem()).unwrap();
    std::fs::write(&key_file, c.signing_key.serialize_pem()).unwrap();
    let der = c.cert.der().to_vec();
    let fingerprint = ring::digest::digest(&ring::digest::SHA256, &der).as_ref().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
    Cert { der, key_der: c.signing_key.serialize_der(), cert_file, key_file, fingerprint }
}

struct Server {
    addr: SocketAddr,
    root: tempfile::TempDir,
}

/// libunftp on a free port over a new temporary folder (its `/`), passive and active data
/// connections both; FTPS when `tls` is given. `session_reuse`: data connections must resume
/// the control connection's TLS session (libunftp's default, and vsftpd's).
async fn serve(tls: Option<&Cert>, session_reuse: bool) -> Server {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().to_path_buf();
    let mut b = ServerBuilder::with_authenticator(Box::new(move || Filesystem::new(dir.clone()).unwrap()), Arc::new(OneUser))
        .active_passive_mode(ActivePassiveMode::ActiveAndPassive);
    if let Some(c) = tls {
        b = b.ftps(c.cert_file.clone(), c.key_file.clone()).ftps_session_reuse(session_reuse);
    }
    let server = Arc::new(b.build().unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let server = server.clone();
            tokio::spawn(async move {
                let _ = server.service(s).await;
            });
        }
    });
    Server { addr, root }
}

/// The params as the connection store would hold them.
fn params(addr: SocketAddr, tls: Tls, passive: bool) -> FtpParams {
    serde_json::from_value(serde_json::json!({ "host": "127.0.0.1", "port": addr.port(), "user": USER, "tls": tls, "passive": passive })).unwrap()
}

async fn connect(addr: SocketAddr, tls: Tls, pin: Option<&str>) -> Arc<Ftp> {
    Arc::new(Ftp::connect(&params(addr, tls, true), PASSWORD, pin).await.unwrap_or_else(|e| panic!("connects: {e}")))
}

fn refused(r: Result<Ftp, FtpConnectError>) -> FtpConnectError {
    match r {
        Ok(_) => panic!("connected, but should not have"),
        Err(e) => e,
    }
}

/// Waits (at most 10 s) until `flag` is up.
async fn until(flag: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !flag.load(Ordering::SeqCst) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Every step the Files panel uses, in a folder `work` under the login folder (`root` on disk).
async fn panel_steps(f: Arc<Ftp>, root: &Path) {
    let none = AtomicBool::new(false);
    let quiet = |_: u64| {};
    let tmp = tempfile::tempdir().unwrap();
    let home = f.home().await.unwrap();
    assert_eq!(home, "/");
    let base = join(&home, "work");
    f.mkdir(&base).await.unwrap();
    assert!(root.join("work").is_dir());
    assert!(f.exists(&base).await);

    // Upload a file and a folder.
    let local = tmp.path().join("up");
    std::fs::create_dir_all(local.join("sub")).unwrap();
    std::fs::write(local.join("a.txt"), b"hello").unwrap();
    std::fs::write(local.join("sub").join("b.bin"), vec![7u8; 200_000]).unwrap();
    let sent = AtomicU64::new(0);
    let file = f.upload(&local.join("a.txt"), &base, Exists::Ask, &|n| sent.store(n, Ordering::Relaxed), &none).await.unwrap();
    assert_eq!(file.as_deref(), Some(join(&base, "a.txt").as_str()));
    assert_eq!(sent.load(Ordering::Relaxed), 5);
    assert_eq!(std::fs::read(root.join("work/a.txt")).unwrap(), b"hello");
    f.upload(&local, &base, Exists::Ask, &quiet, &none).await.unwrap();
    assert_eq!(std::fs::read(root.join("work/up/sub/b.bin")).unwrap(), vec![7u8; 200_000], "binary, unchanged");

    // The listing: folders first, then by name; sizes and times.
    let list = f.list(&base).await.unwrap();
    let names: Vec<(&str, bool)> = list.iter().map(|e| (e.name.as_str(), e.dir)).collect();
    assert_eq!(names, [("up", true), ("a.txt", false)]);
    assert_eq!(list[1].size, 5);
    assert!(list[1].modified.is_some(), "{:?}", list[1]);
    assert_eq!(f.size_of(&join(&base, "up")).await.unwrap(), 200_005);
    assert_eq!(f.size_of(&join(&base, "a.txt")).await.unwrap(), 5);
    assert!(f.exists(&join(&base, "a.txt")).await);
    assert!(!f.exists(&join(&base, "nothing.txt")).await);
    assert_eq!(f.canonical("work/up").await.unwrap(), "/work/up");

    // A target that exists: asked, kept both, skipped or replaced.
    let again = f.upload(&local.join("a.txt"), &base, Exists::Ask, &quiet, &none).await;
    assert_eq!(again, Err(Failure::Exists("a.txt".into())));
    let kept = f.upload(&local.join("a.txt"), &base, Exists::Keep, &quiet, &none).await.unwrap();
    assert_eq!(kept.as_deref(), Some(join(&base, "a 2.txt").as_str()));
    assert_eq!(f.upload(&local.join("a.txt"), &base, Exists::Skip, &quiet, &none).await.unwrap(), None);
    std::fs::write(local.join("a.txt"), b"hello again").unwrap();
    let replaced = f.upload(&local.join("a.txt"), &base, Exists::Replace, &quiet, &none).await.unwrap();
    assert_eq!(replaced.as_deref(), Some(join(&base, "a.txt").as_str()));
    assert_eq!(std::fs::read(root.join("work/a.txt")).unwrap(), b"hello again");
    let folder = f.upload(&local, &base, Exists::Keep, &quiet, &none).await.unwrap();
    assert_eq!(folder.as_deref(), Some(join(&base, "up 2").as_str()));
    assert_eq!(std::fs::read(root.join("work/up 2/sub/b.bin")).unwrap().len(), 200_000);

    // Download a file, then the folder whole.
    let down = tmp.path().join("down");
    std::fs::create_dir_all(&down).unwrap();
    let got = f.download(&join(&base, "a.txt"), &down, Exists::Ask, &quiet, &none).await.unwrap().unwrap();
    assert_eq!(std::fs::read(&got).unwrap(), b"hello again");
    assert_eq!(f.download(&join(&base, "a.txt"), &down, Exists::Ask, &quiet, &none).await, Err(Failure::Exists("a.txt".into())));
    let got = f.download(&join(&base, "up"), &down, Exists::Keep, &quiet, &none).await.unwrap().unwrap();
    assert_eq!(got, down.join("up"));
    assert_eq!(std::fs::read(got.join("a.txt")).unwrap(), b"hello");
    assert_eq!(std::fs::read(got.join("sub").join("b.bin")).unwrap(), vec![7u8; 200_000]);
    let second = f.download(&join(&base, "up"), &down, Exists::Keep, &quiet, &none).await.unwrap().unwrap();
    assert_eq!(second, down.join("up 2"));

    // The list answers while a file moves: the transfer has a connection of its own. The
    // upload waits in its progress call until the browsing connection has listed.
    let big = local.join("big.bin");
    std::fs::write(&big, vec![1u8; 3_000_000]).unwrap();
    let moving = Arc::new(AtomicBool::new(false));
    let listed = Arc::new(AtomicBool::new(false));
    let up = {
        let (f, big, base, moving, listed) = (f.clone(), big.clone(), base.clone(), moving.clone(), listed.clone());
        tokio::spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            let wait = |_: u64| {
                moving.store(true, Ordering::SeqCst);
                while !listed.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            f.upload(&big, &base, Exists::Ask, &wait, &AtomicBool::new(false)).await
        })
    };
    until(&moving).await;
    assert!(f.list(&base).await.is_ok(), "the list answers while a file moves");
    f.noop().await.unwrap();
    listed.store(true, Ordering::SeqCst);
    up.await.unwrap().unwrap();
    assert_eq!(std::fs::metadata(root.join("work/big.bin")).unwrap().len(), 3_000_000);
    f.remove(&join(&base, "big.bin")).await.unwrap();

    // Stopped mid-way: the partial file is gone, on the server and here.
    let stop = AtomicBool::new(false);
    let cut = f.upload(&big, &base, Exists::Ask, &|n| stop.store(n > 0, Ordering::Relaxed), &stop).await;
    assert_eq!(cut, Err(Failure::Stopped));
    assert!(!f.exists(&join(&base, "big.bin")).await);
    assert!(!root.join("work/big.bin").exists());
    std::fs::write(root.join("work/big.bin"), vec![2u8; 3_000_000]).unwrap();
    let stop = AtomicBool::new(false);
    let cut = f.download(&join(&base, "big.bin"), &down, Exists::Ask, &|n| stop.store(n > 0, Ordering::Relaxed), &stop).await;
    assert_eq!(cut, Err(Failure::Stopped));
    assert!(!down.join("big.bin").exists());

    // Rename (refused onto a name that exists), delete a folder with its contents.
    assert_eq!(f.rename(&join(&base, "a 2.txt"), &join(&base, "a.txt")).await, Err(Failure::Exists("a.txt".into())));
    f.rename(&join(&base, "a 2.txt"), &join(&base, "c.txt")).await.unwrap();
    assert!(root.join("work/c.txt").is_file());
    f.remove(&join(&base, "c.txt")).await.unwrap();
    assert!(!root.join("work/c.txt").exists());
    f.remove(&base).await.unwrap();
    assert!(!root.join("work").exists());
    assert!(!f.exists(&base).await);
    assert!(f.ended().is_none());
    f.close().await;
    assert!(f.ended().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_login_and_a_wrong_password() {
    let s = serve(None, true).await;
    let f = connect(s.addr, Tls::None, None).await;
    assert_eq!(f.home().await.unwrap(), "/");
    f.noop().await.unwrap();
    assert!(f.ended().is_none());
    f.close().await;
    assert!(f.ended().is_some());
    assert_eq!(f.noop().await.map_err(|_| ()), Err(()), "a closed connection is not used again");

    match refused(Ftp::connect(&params(s.addr, Tls::None, true), "wrong", None).await) {
        FtpConnectError::Login(said) => assert!(!said.is_empty()),
        e => panic!("{e:?}"),
    }
    // FTPS asked of a server without it: said in words, not a certificate question.
    match refused(Ftp::connect(&params(s.addr, Tls::Explicit, true), PASSWORD, None).await) {
        FtpConnectError::Other(e) => assert!(e.contains("TLS"), "{e}"),
        e => panic!("{e:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_folder() {
    let s = serve(None, true).await;
    std::fs::create_dir_all(s.root.path().join("backup/daily")).unwrap();
    let mut p = params(s.addr, Tls::None, true);
    p.start = Some("backup/daily".into());
    assert_eq!(Ftp::connect(&p, PASSWORD, None).await.unwrap().home().await.unwrap(), "/backup/daily");
    p.start = Some("/missing".into());
    match refused(Ftp::connect(&p, PASSWORD, None).await) {
        FtpConnectError::Other(e) => assert!(e.starts_with("/missing"), "{e}"),
        e => panic!("{e:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_over_ftp_with_mlsd() {
    let s = serve(None, true).await;
    panel_steps(connect(s.addr, Tls::None, None).await, s.root.path()).await;
}

/// As on a server without MLSD: `LIST`'s `ls -l` lines, read by suppaftp's parser.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_over_ftp_with_list() {
    let s = serve(None, true).await;
    let f = connect(s.addr, Tls::None, None).await;
    f.without_mlst().await;
    panel_steps(f, s.root.path()).await;
}

/// Active mode: the server connects back for each data connection (`EPRT`/`PORT`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn active_mode() {
    let s = serve(None, true).await;
    let f = Ftp::connect(&params(s.addr, Tls::None, false), PASSWORD, None).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("act.txt"), b"active").unwrap();
    let none = AtomicBool::new(false);
    f.upload(&tmp.path().join("act.txt"), "/", Exists::Ask, &|_| {}, &none).await.unwrap();
    assert_eq!(f.list("/").await.unwrap().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["act.txt"]);
    let down = tmp.path().join("down");
    std::fs::create_dir_all(&down).unwrap();
    let got = f.download("/act.txt", &down, Exists::Ask, &|_| {}, &none).await.unwrap().unwrap();
    assert_eq!(std::fs::read(got).unwrap(), b"active");
}

/// A file there and back over the connection `f`, on the server's disk at `root`.
async fn round_trip(f: &Ftp, root: &Path) {
    let tmp = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(tmp.path().join("secret.bin"), &data).unwrap();
    let none = AtomicBool::new(false);
    f.upload(&tmp.path().join("secret.bin"), "/", Exists::Ask, &|_| {}, &none).await.unwrap();
    assert_eq!(std::fs::read(root.join("secret.bin")).unwrap(), data);
    let entries = f.list("/").await.unwrap();
    assert!(entries.iter().any(|e| e.name == "secret.bin" && e.size == 300_000), "{entries:?}");
    let down = tmp.path().join("down");
    std::fs::create_dir_all(&down).unwrap();
    let got = f.download("/secret.bin", &down, Exists::Ask, &|_| {}, &none).await.unwrap().unwrap();
    assert_eq!(std::fs::read(got).unwrap(), data);
}

/// Explicit FTPS (`AUTH TLS`) with a self-signed certificate; data connections resume the control
/// connection's TLS session, as the server requires.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ftps_explicit_asks_then_pins() {
    let certs = tempfile::tempdir().unwrap();
    let c = cert(certs.path());
    let s = serve(Some(&c), true).await;
    let p = params(s.addr, Tls::Explicit, true);

    match refused(Ftp::connect(&p, PASSWORD, None).await) {
        FtpConnectError::Certificate { fingerprint, reason, changed } => {
            assert_eq!(fingerprint, c.fingerprint);
            assert!(!reason.is_empty());
            assert!(!changed);
        }
        e => panic!("{e:?}"),
    }
    let f = Ftp::connect(&p, PASSWORD, Some(&c.fingerprint)).await.unwrap();
    round_trip(&f, s.root.path()).await;
    f.close().await;

    let other = cert(tempfile::tempdir().unwrap().path());
    match refused(Ftp::connect(&p, PASSWORD, Some(&other.fingerprint)).await) {
        FtpConnectError::Certificate { fingerprint, changed, .. } => {
            assert_eq!(fingerprint, c.fingerprint);
            assert!(changed, "a pinned certificate that changed says so");
        }
        e => panic!("{e:?}"),
    }
}

/// Implicit FTPS: libunftp offers only explicit, so a front on its own port speaks TLS from the
/// first byte and relays the control connection to libunftp over libunftp's own TLS (`AUTH TLS`).
/// Data connections go to libunftp directly, protected as the client's `PROT P` asks; they cannot
/// resume the front's TLS session, so the server does not require it here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ftps_implicit_through_a_tls_front() {
    let certs = tempfile::tempdir().unwrap();
    let c = cert(certs.path());
    let s = serve(Some(&c), false).await;
    let front = implicit_front(s.addr, &c).await;
    let p = params(front, Tls::Implicit, true);

    match refused(Ftp::connect(&p, PASSWORD, None).await) {
        FtpConnectError::Certificate { fingerprint, changed: false, .. } => assert_eq!(fingerprint, c.fingerprint),
        e => panic!("{e:?}"),
    }
    let f = Ftp::connect(&p, PASSWORD, Some(&c.fingerprint)).await.unwrap();
    round_trip(&f, s.root.path()).await;
    f.close().await;
}

/// TLS from the first byte on a port of its own, the control connection relayed to `server`.
async fn implicit_front(server: SocketAddr, c: &Cert) -> SocketAddr {
    let provider = Arc::new(ring_provider());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(c.key_der.clone()));
    let config = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(c.der.clone())], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let upstream = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCert(provider.signature_verification_algorithms)))
        .with_no_client_auth();
    let upstream = tokio_rustls::TlsConnector::from(Arc::new(upstream));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, upstream) = (acceptor.clone(), upstream.clone());
            tokio::spawn(async move {
                let Ok(mut client) = acceptor.accept(tcp).await else { return };
                let mut up = BufReader::new(TcpStream::connect(server).await.unwrap());
                let greeting = reply(&mut up).await;
                up.get_mut().write_all(b"AUTH TLS\r\n").await.unwrap();
                assert!(reply(&mut up).await.starts_with("234"));
                let Ok(mut up) = upstream.connect(ServerName::try_from("localhost").unwrap(), up.into_inner()).await else { return };
                client.write_all(greeting.as_bytes()).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut up).await;
            });
        }
    });
    addr
}

/// One FTP reply, all its lines.
async fn reply(r: &mut BufReader<TcpStream>) -> String {
    let mut all = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.unwrap() == 0 {
            return all;
        }
        all.push_str(&line);
        let b = line.as_bytes();
        if b.len() >= 4 && b[..3].iter().all(u8::is_ascii_digit) && b[3] == b' ' {
            return all;
        }
    }
}

#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The front's own check of libunftp's certificate: none (both are the test's).
#[derive(Debug)]
struct AnyCert(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AnyCert {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0)
    }

    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}
