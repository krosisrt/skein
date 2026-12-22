//! The folder a local tab is in, and the files its output names (SKEIN-61): for Copy Current Path,
//! Show in Finder and Open in the terminal's menu.
//!
//! The folder comes from the system, by process id, not from the shell: zsh on macOS reports its
//! folder (OSC 7) in Apple's Terminal only. The gap: inside tmux or screen the shell belongs to a
//! server elsewhere, and what is found is the folder the client was started in.
//!
//! A path in the output is text a program printed: it is offered only if it exists, shown in full
//! before anything is done with it, never run, and never put on a command line but as an absolute
//! path.

use std::path::{Component, Path, PathBuf};

/// The current folder of a process, if the system tells (ours, and still running).
#[cfg(target_os = "macos")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: the buffer is a proc_vnodepathinfo of the size given.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if n != size {
        return None;
    }
    // SAFETY: vip_path is MAXPATHLEN bytes in one piece (libc writes it as an array of arrays).
    let path = &info.pvi_cdir.vip_path;
    let bytes = unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), std::mem::size_of_val(path)) };
    let end = bytes.iter().position(|b| *b == 0)?;
    (end > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..end])))
}

#[cfg(target_os = "linux")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    // A deleted folder reads as "/x (deleted)": no such folder, no answer.
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok().filter(|p| p.is_dir())
}

/// The user's home, for `~`.
pub fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

/// How many words on each side of the one pointed at may belong to its path ("My File.txt").
const WORDS: usize = 6;
/// A line longer than this is no listing of files; only the part around the pointer is read.
const LONGEST: usize = 4096;

/// The existing file or folder `text` names, as a full path: absolute, under `~`, or in `cwd`.
/// Quotes, brackets, a sentence's punctuation and a compiler's `:12:5` are taken off when the
/// text as it stands names nothing.
pub fn resolve(text: &str, cwd: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.len() > LONGEST || text.chars().any(char::is_control) {
        return None;
    }
    let mut tried = Vec::new();
    let mut s = text;
    loop {
        for t in [s.to_string(), unescape(s)] {
            if !tried.contains(&t) {
                if let Some(p) = existing(&t, cwd, home) {
                    return Some(p);
                }
                tried.push(t);
            }
        }
        // One layer at a time: `(src/main.rs:12:5),` is main.rs in the end, `a:1` may be a file.
        let next = peel(s);
        if next.len() == s.len() || next.is_empty() {
            return None;
        }
        s = next;
    }
}

/// The path at character `col` of a line of output: the longest run of words around it that names
/// something, so a name with spaces is found too.
pub fn at(line: &str, col: usize, cwd: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }
    let (from, to) = (col.saturating_sub(LONGEST / 8), (col + LONGEST / 8).min(chars.len()));
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for i in from..=to {
        let space = i == to || chars.get(i).is_none_or(|c| c.is_whitespace());
        match (space, start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                words.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    let here = words.iter().position(|(a, b)| (*a..*b).contains(&col))?;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for a in here.saturating_sub(WORDS)..=here {
        for b in here..(here + WORDS + 1).min(words.len()) {
            spans.push((a, b));
        }
    }
    // The longest first; of the same length, the one that starts nearest.
    spans.sort_by_key(|(a, b)| (std::cmp::Reverse(b - a), here - a));
    spans.into_iter().find_map(|(a, b)| {
        let text: String = chars[words[a].0..words[b].1].iter().collect();
        // Of several words, only a name as it stands or in quotes: "see a.txt," is not one.
        if a != b && existing(&unquote(&text), cwd, home).is_none() && existing(&unescape(&text), cwd, home).is_none() {
            return None;
        }
        resolve(&text, cwd, home)
    })
}

fn existing(text: &str, cwd: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    // "..." and a lone "/" are punctuation far more often than folders.
    if text.chars().all(|c| matches!(c, '.' | '/')) {
        return None;
    }
    let p = if let Some(rest) = text.strip_prefix("file://") {
        // file:///x or file://this-host/x
        let path = &rest[rest.find('/')?..];
        PathBuf::from(percent(path)?)
    } else if text == "~" {
        home?.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home?.join(rest)
    } else if text.starts_with('/') {
        PathBuf::from(text)
    } else {
        cwd?.join(text)
    };
    // A link counts even if it leads nowhere: Finder can show it.
    std::fs::symlink_metadata(&p).ok()?;
    tidy(&p)
}

/// The path without `.` and `..`. Those are followed by the system (a folder may be a link); the
/// rest stays as typed.
fn tidy(p: &Path) -> Option<PathBuf> {
    let p = if p.components().any(|c| c == Component::ParentDir) { std::fs::canonicalize(p).ok()? } else { p.components().collect() };
    p.is_absolute().then_some(p)
}

fn unquote(s: &str) -> String {
    for q in ['"', '\'', '`'] {
        if s.len() > 1 && s.starts_with(q) && s.ends_with(q) {
            return s[1..s.len() - 1].to_string();
        }
    }
    s.to_string()
}

/// `My\ File` as the shell writes it.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or('\\') } else { c });
    }
    out
}

fn percent(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok())?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|s| !s.chars().any(char::is_control))
}

/// One layer less: a `:12` at the end, a mark before or after.
fn peel(s: &str) -> &str {
    if let Some((head, n)) = s.rsplit_once(':') {
        if !head.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            return head;
        }
    }
    let after = |c: char| matches!(c, '"' | '\'' | '`' | ')' | ']' | '}' | '>' | ',' | ';' | ':' | '.' | '!' | '?' | '*' | '=' | '@' | '|' | '’' | '”' | '…');
    let before = |c: char| matches!(c, '"' | '\'' | '`' | '(' | '[' | '{' | '<' | '‘' | '“');
    if let Some(t) = s.strip_suffix(after) {
        return t;
    }
    if let Some(t) = s.strip_prefix(before) {
        return t;
    }
    // --out=dist/app.js
    match s.split_once('=') {
        Some((k, v)) if !k.contains('/') => v,
        _ => s,
    }
}

/// Endings whose default app runs them or acts on them: never opened from the output.
const ACTS: &[&str] = &[
    "app", "command", "tool", "terminal", "workflow", "action", "scpt", "scptd", "applescript", "pkg", "mpkg", "dmg", "iso", "jar", "jnlp", "sh", "bash",
    "zsh", "fish", "csh", "ksh", "py", "pyw", "rb", "pl", "php", "ps1", "bat", "cmd", "exe", "msi", "com", "scr", "vbs", "desktop", "run", "appimage", "deb",
    "rpm", "webloc", "inetloc", "fileloc", "url", "prefpane", "saver", "mobileconfig", "kext", "plugin", "bundle", "service", "shortcut", "ipa", "xip", "vsix",
];

/// Whether Open is offered: a plain file that its app shows. Not a folder or an app, not a script
/// or a program, by what a link leads to as well as by its own name.
pub fn may_open(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let acts = |p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ACTS.contains(&e.to_ascii_lowercase().as_str()));
    let Ok(real) = std::fs::canonicalize(p) else { return false };
    let Ok(m) = std::fs::metadata(&real) else { return false };
    m.is_file() && m.permissions().mode() & 0o111 == 0 && !acts(p) && !acts(&real)
}

/// Whether a folder can be opened in Finder as a folder: a name with an ending may be an app or
/// another bundle, which opening would start; those are shown selected instead.
pub fn plain_folder(p: &Path) -> bool {
    std::fs::canonicalize(p).is_ok_and(|real| real.is_dir() && real.extension().is_none()) && p.extension().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tree() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let d = std::fs::canonicalize(t.path()).unwrap();
        std::fs::create_dir_all(d.join("src/deep")).unwrap();
        for f in ["src/main.rs", "My File.txt", "a", "notes.md", "it's.txt", "odd:3", "src/deep/x=y"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        (t, d)
    }

    #[test]
    fn a_process_tells_its_folder() {
        let here = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        assert_eq!(cwd_of(std::process::id()).map(|p| std::fs::canonicalize(p).unwrap()), Some(here));
        assert_eq!(cwd_of(u32::MAX), None);
        let (_t, d) = tree();
        let mut c = std::process::Command::new("sleep").arg("5").current_dir(d.join("src")).spawn().unwrap();
        assert_eq!(cwd_of(c.id()).map(|p| std::fs::canonicalize(p).unwrap()), Some(d.join("src")));
        c.kill().unwrap();
        c.wait().unwrap();
    }

    #[test]
    fn text_becomes_a_full_path_only_if_it_exists() {
        let (_t, d) = tree();
        let r = |s: &str| resolve(s, Some(&d), Some(&d.join("src")));
        let main = Some(d.join("src/main.rs"));
        for s in ["src/main.rs", " src/main.rs ", "./src/main.rs", "src/main.rs:12:5", "(src/main.rs:12),", "\"src/main.rs\"", "~/main.rs", "--file=src/main.rs", "src/deep/../main.rs", "src/main.rs."] {
            assert_eq!(r(s), main, "{s}");
        }
        assert_eq!(r(d.join("src/main.rs").to_str().unwrap()), main);
        assert_eq!(r(&format!("file://web1{}/My%20File.txt", d.display())), Some(d.join("My File.txt")));
        assert_eq!(r("My\\ File.txt"), Some(d.join("My File.txt")));
        assert_eq!(r("src/"), Some(d.join("src")));
        assert_eq!(r("~"), Some(d.join("src")));
        // A file really named so wins over the line number read into it.
        assert_eq!(r("odd:3"), Some(d.join("odd:3")));
        assert_eq!(r("src/deep/x=y"), Some(d.join("src/deep/x=y")));
        for s in ["", "nope.txt", "src/nope.rs:3", "a\nb", ":", "...", "file://", "file:///%zz", "~nobody/x"] {
            assert_eq!(r(s), None, "{s:?}");
        }
        assert_eq!(resolve("src/main.rs", None, None), None);
    }

    #[test]
    fn the_path_under_the_pointer() {
        let (_t, d) = tree();
        let f = |line: &str, word: &str| {
            let col = line[..line.find(word).unwrap()].chars().count() + 1;
            at(line, col, Some(&d), None)
        };
        assert_eq!(f("  --> src/main.rs:12:5", "main"), Some(d.join("src/main.rs")));
        assert_eq!(f("-rw-r--r--  1 me  staff  1 Dec 22 23:00 My File.txt", "File"), Some(d.join("My File.txt")));
        assert_eq!(f("-rw-r--r--  1 me  staff  1 Dec 22 23:00 My File.txt", "My"), Some(d.join("My File.txt")));
        assert_eq!(f("cat 'My File.txt'", "File"), Some(d.join("My File.txt")));
        assert_eq!(f("notes.md    src    it's.txt", "it"), Some(d.join("it's.txt")));
        assert_eq!(f("é — see notes.md, then src", "notes"), Some(d.join("notes.md")));
        assert_eq!(f("nothing here", "nothing"), None);
        assert_eq!(at("notes.md  x", 9, Some(&d), None), None, "a space");
        assert_eq!(at("notes.md", 80, Some(&d), None), None, "past the end");
    }

    #[test]
    fn only_a_plain_file_is_opened() {
        let (_t, d) = tree();
        assert!(may_open(&d.join("notes.md")));
        assert!(!may_open(&d.join("src")) && !may_open(&d.join("none")));
        for f in ["x.command", "x.APP", "x.webloc", "x.sh", "x.py"] {
            std::fs::write(d.join(f), "x").unwrap();
            assert!(!may_open(&d.join(f)), "{f}");
        }
        // A program with an innocent name, and an innocent link to a script.
        std::fs::set_permissions(d.join("a"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(d.join("x.command"), d.join("read-me.txt")).unwrap();
        assert!(!may_open(&d.join("a")) && !may_open(&d.join("read-me.txt")));
        // An app is a folder: never opened as one, not through a link either.
        std::fs::create_dir(d.join("Evil.app")).unwrap();
        std::os::unix::fs::symlink(d.join("Evil.app"), d.join("docs")).unwrap();
        assert!(plain_folder(&d.join("src")) && !plain_folder(&d.join("Evil.app")) && !plain_folder(&d.join("docs")));
    }
}
