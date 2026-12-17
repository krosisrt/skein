//! The user's own colour schemes (theme-kit DESIGN T4, TK5; as Kairo's `schemes.rs`): one TOML
//! file each in `schemes/` beside hosts.toml (`<config dir>/skein/schemes`: `~/Library/Application
//! Support` on macOS, `~/.config` on Linux). The page reads and writes them as text; what a
//! scheme is, and whether a file is one, is theme-kit's business (`readScheme`,
//! `importSchemes`). Import reads the picked file in the page, so nothing here opens a path the
//! page names: every path is built from an id checked by [`valid_id`].

use serde::Serialize;
use std::io;
use std::path::{Path, PathBuf};

/// A scheme file is a few hundred bytes; anything much larger is not one.
pub const MAX_SCHEME_BYTES: u64 = 64 * 1024;
const MAX_SCHEMES: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SchemeFile {
    /// The file name without `.toml`.
    pub id: String,
    pub text: String,
}

/// An id is a file name the page chose: lower-case letters, digits and `-` only, so it can
/// never name a path.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
}

fn scheme_path(dir: &Path, id: &str) -> io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("not a scheme name: {id:?}")));
    }
    Ok(dir.join(format!("{id}.toml")))
}

/// Every scheme file in `dir`, by id. A missing folder is an empty list; files that are not
/// schemes (by content) are the page's to refuse, files that could not be ours are skipped.
pub fn list(dir: &Path) -> Vec<SchemeFile> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<SchemeFile> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("toml") {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_string();
            let meta = e.metadata().ok()?;
            if !valid_id(&id) || !meta.is_file() || meta.len() > MAX_SCHEME_BYTES {
                return None;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            Some(SchemeFile { id, text })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.truncate(MAX_SCHEMES);
    out
}

/// Writes `<id>.toml`, creating the folder. Written beside the file, then renamed over it: a
/// crash leaves the old scheme or the new.
pub fn save(dir: &Path, id: &str, text: &str) -> io::Result<()> {
    let path = scheme_path(dir, id)?;
    if text.len() as u64 > MAX_SCHEME_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the scheme is too large"));
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{id}.toml.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Removes `<id>.toml`; one already gone is fine.
pub fn delete(dir: &Path, id: &str) -> io::Result<()> {
    match std::fs::remove_file(scheme_path(dir, id)?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_can_never_name_a_path() {
        for ok in ["nord", "my-dracula-2", "a"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "../x", "a/b", "a.b", "Nord", "-x", "a b", ".hidden"] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert!(!valid_id(&"x".repeat(65)));
    }

    #[test]
    fn saves_lists_and_deletes_in_its_folder_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = &tmp.path().join("schemes");
        assert!(list(dir).is_empty(), "no folder yet: an empty list");
        save(dir, "nord", "name = \"Nord\"\n").unwrap();
        save(dir, "a-first", "x = 1\n").unwrap();
        save(dir, "nord", "name = \"Nord 2\"\n").unwrap();
        assert!(save(dir, "../escape", "x").is_err());
        assert!(!tmp.path().join("escape.toml").exists());
        assert!(save(dir, "big", &"x".repeat(70_000)).is_err());
        // Not schemes: another extension, a name the page could not have chosen, a folder.
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::write(dir.join("Not An Id.toml"), "x").unwrap();
        std::fs::create_dir(dir.join("folder.toml")).unwrap();

        let found = list(dir);
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a-first", "nord"]);
        assert_eq!(found[1].text, "name = \"Nord 2\"\n");
        assert!(!dir.join(".nord.toml.tmp").exists());

        delete(dir, "nord").unwrap();
        delete(dir, "nord").unwrap(); // already gone: fine
        assert!(delete(dir, "../notes").is_err());
        assert_eq!(list(dir).len(), 1);
        assert!(dir.join("notes.txt").exists());
    }
}
