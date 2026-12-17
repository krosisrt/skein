//! Debug mode for a connection (SKEIN-17, DESIGN §11): ssh's own `-v`, `-vv` or `-vvv` output,
//! written by ssh itself with `-E <file>` (so it stays out of the terminal, the `.log` and the
//! `.cast`), plus Skein's own lines for that connection, each starting `skein: `: the `ssh -G`
//! result, the command line, the askpass prompts' wording (never an answer) and how it ended.
//!
//! The file sits beside the session's logs, `<stem>.ssh-debug.log` (600, in the host's 700
//! folder), so §10's retention removes it with them. It holds no keystrokes (D7), but `-vvv`
//! names key files, fingerprints and the server's banner: it is the user's to keep or delete.

use super::{create_private_dir, safe_name};
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const SUFFIX: &str = ".ssh-debug.log";
/// Skein's own lines start with this; the panel marks them "skein".
pub const MARK: &str = "skein: ";
/// The most the panel is given at once: the end of a longer file.
pub const READ_MAX: u64 = 2 * 1024 * 1024;

/// Where a debug connection's file goes: beside the session's text log (`<stem>.log` →
/// `<stem>.ssh-debug.log`), or, unlogged, under `root/<host>/` with a log's name.
pub fn path_for(root: &Path, host: &str, tab: &str, beside: Option<&Path>) -> PathBuf {
    if let Some(log) = beside {
        let name = log.file_name().and_then(|n| n.to_str()).unwrap_or("session.log");
        let stem = name.strip_suffix(".log").unwrap_or(name);
        return log.with_file_name(format!("{stem}{SUFFIX}"));
    }
    let dir = root.join(safe_name(host));
    let stem = format!("{}_{}", chrono::Local::now().format("%Y-%m-%d_%H%M%S"), safe_name(tab));
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}{SUFFIX}") } else { format!("{stem}-{n}{SUFFIX}") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// ssh's arguments for a debug connection, before the destination: the level, the file, and a
/// connection of its own (with connection sharing, a tab reusing one would show only the
/// multiplexer's lines).
pub fn ssh_args(level: u8, file: &Path) -> Vec<String> {
    let mut a = vec![format!("-{}", "v".repeat(level.clamp(1, 3) as usize))];
    a.extend(["-E".into(), file.display().to_string()]);
    a.extend(["-o".into(), "ControlMaster=no".into(), "-o".into(), "ControlPath=none".into()]);
    a
}

/// Skein's first lines in the file.
pub fn header(version: &str, target: &str, level: u8) -> String {
    let level = level.clamp(1, 3);
    format!(
        "Skein {version}: debug connection to {target}, level {level} (ssh -{v}), {now}\n\
         A connection of its own (ControlMaster=no, ControlPath=none): nothing shared with other tabs.\n\
         This file holds no keystrokes, but it names key files, fingerprints and the server's banner.",
        v = "v".repeat(level as usize),
        now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S %z"),
    )
}

/// The command line as a shell would take it (arguments with spaces or quotes quoted).
pub fn command_line(program: &str, args: &[String]) -> String {
    let quote = |a: &str| {
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_=.,:/@%+".contains(c)) {
            a.to_string()
        } else {
            format!("'{}'", a.replace('\'', "'\\''"))
        }
    };
    std::iter::once(program).chain(args.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ")
}

/// How the connection ended, as the tab will show it (DESIGN §3, "A session's life").
pub fn exit_note(code: u32, signal: Option<&str>) -> String {
    match (code, signal) {
        (_, Some(s)) => format!("ssh ended by signal {s}"),
        (0, None) => "ssh ended (exit 0): the session closed normally".into(),
        (255, None) => "ssh ended (exit 255): the connection failed or dropped".into(),
        (c, None) => format!("ssh ended (exit {c}): the remote command's own exit code"),
    }
}

/// A debug connection's file, which ssh appends to and Skein notes in.
#[derive(Clone, Debug)]
pub struct DebugFile {
    path: PathBuf,
}

impl DebugFile {
    /// Creates the file (600; its folder 700), empty.
    pub fn create(path: PathBuf) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        let mut o = OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends Skein's own lines, each marked `skein: `, in one write (ssh appends too).
    pub fn note(&self, text: &str) -> io::Result<()> {
        let mut out = String::new();
        for line in text.lines() {
            out.push_str(MARK);
            out.push_str(line.trim_end());
            out.push('\n');
        }
        if out.is_empty() {
            return Ok(());
        }
        OpenOptions::new().append(true).open(&self.path)?.write_all(out.as_bytes())
    }
}

/// The whole lines added since byte `from`, and where the next read starts. From 0, a file
/// larger than [`READ_MAX`] is read from its last [`READ_MAX`] bytes, at a line's start. A
/// line still being written waits for its end.
pub fn read_lines(path: &Path, from: u64) -> io::Result<(Vec<String>, u64)> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut start = from.min(len);
    let mut skip_partial = false;
    if from == 0 && len > READ_MAX {
        start = len - READ_MAX;
        skip_partial = true;
    }
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.take(READ_MAX).read_to_end(&mut buf)?;
    let mut begin = 0;
    if skip_partial {
        begin = buf.iter().position(|b| *b == b'\n').map_or(buf.len(), |i| i + 1);
    }
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
        return Ok((Vec::new(), start + begin as u64));
    };
    if end < begin {
        return Ok((Vec::new(), start + begin as u64));
    }
    let text = String::from_utf8_lossy(&buf[begin..end]);
    let lines = text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
    Ok((lines, start + end as u64 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_sits_beside_the_session_log() {
        let root = Path::new("/logs");
        let log = Path::new("/logs/prod-db-1/2026-12-13_150000_prod-db-1.log");
        assert_eq!(path_for(root, "prod-db-1", "prod-db-1", Some(log)), Path::new("/logs/prod-db-1/2026-12-13_150000_prod-db-1.ssh-debug.log"));
        let unlogged = path_for(root, "prod-db-1", "prod-db-1 (2)", None);
        let name = unlogged.file_name().unwrap().to_str().unwrap();
        assert!(unlogged.starts_with("/logs/prod-db-1") && name.ends_with("_prod-db-1-2.ssh-debug.log"), "{name}");
        // Retention (§10) takes .log files: this one goes with the others.
        assert_eq!(unlogged.extension().unwrap(), "log");
    }

    #[test]
    fn ssh_args_set_the_level_the_file_and_no_shared_connection() {
        let f = Path::new("/l/x.ssh-debug.log");
        assert_eq!(ssh_args(2, f), ["-vv", "-E", "/l/x.ssh-debug.log", "-o", "ControlMaster=no", "-o", "ControlPath=none"]);
        assert_eq!(ssh_args(9, f)[0], "-vvv");
        assert_eq!(ssh_args(0, f)[0], "-v");
    }

    #[test]
    fn notes_and_ssh_lines_read_back_in_order_whole_lines_only() {
        let dir = tempfile::tempdir().unwrap();
        let d = DebugFile::create(dir.path().join("h").join("x.ssh-debug.log")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.path()).unwrap().permissions().mode() & 0o777, 0o600);
        }
        d.note("debug level 2\nssh -G: user pg").unwrap();
        // ssh's own lines, the last one not finished yet.
        OpenOptions::new().append(true).open(d.path()).unwrap().write_all(b"debug1: Reading configuration data\r\ndebug2: resol").unwrap();
        let (lines, next) = read_lines(d.path(), 0).unwrap();
        assert_eq!(lines, ["skein: debug level 2", "skein: ssh -G: user pg", "debug1: Reading configuration data"]);
        let (none, same) = read_lines(d.path(), next).unwrap();
        assert!(none.is_empty() && same == next);
        OpenOptions::new().append(true).open(d.path()).unwrap().write_all(b"ve\n").unwrap();
        assert_eq!(read_lines(d.path(), next).unwrap().0, ["debug2: resolve"]);
    }

    #[test]
    fn skeins_own_lines() {
        let h = header("0.4.0", "prod-db-1", 2);
        assert!(h.starts_with("Skein 0.4.0: debug connection to prod-db-1, level 2 (ssh -vv), "), "{h}");
        assert!(h.contains("ControlMaster=no"));
        let args: Vec<String> = ["-vv", "-E", "/a b/x.log", "-o", "it's", "prod"].map(String::from).to_vec();
        assert_eq!(command_line("ssh", &args), r"ssh -vv -E '/a b/x.log' -o 'it'\''s' prod");
        assert_eq!(exit_note(255, None), "ssh ended (exit 255): the connection failed or dropped");
        assert_eq!(exit_note(0, Some("SIGHUP")), "ssh ended by signal SIGHUP");
    }

    #[test]
    fn a_long_file_is_read_from_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.ssh-debug.log");
        let line = "debug3: ".to_string() + &"x".repeat(91) + "\n"; // 100 bytes
        let n = (READ_MAX / 100 + 50) as usize;
        std::fs::write(&p, line.repeat(n)).unwrap();
        let (lines, next) = read_lines(&p, 0).unwrap();
        assert_eq!(next, (line.len() * n) as u64);
        assert!(lines.len() < n && lines.len() >= (READ_MAX / 100) as usize - 1);
        assert!(lines.iter().all(|l| l.len() == 99), "whole lines only");
    }
}
