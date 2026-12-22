//! Hosts from `~/.ssh/config` (DESIGN §4). skein reads `Host` blocks only to build the host
//! list; what applies to a host always comes from OpenSSH itself (`ssh -G`, [`effective`]).
//!
//! - `Include` is followed (relative to `~/.ssh`, globs, sorted, at most 16 deep, as OpenSSH).
//! - A block whose names are all concrete is a **host**; one with `*`, `?` or `!` is a
//!   **pattern** (shown apart, applied through `ssh -G`). `Match` blocks are listed, not read.
//! - **Groups:** a decorated comment (`# ===== Bare hosts =====`, `## Prod`, `# --- ITA ---`)
//!   starts a section for the hosts below it; a host in an included file with no section is
//!   grouped by the file's name (`config.d/prod.conf` → "prod"). Other comments right above a
//!   block, or inside it, are the host's notes.
//! - The display name is the block's first name that is not an IP address
//!   (`Host 10.0.0.33 git.example.lan` → "git.example.lan"); the others are listed as aliases.

pub mod effective;
pub mod watch;
pub mod write;

use std::path::{Path, PathBuf};

/// OpenSSH's limit on nested `Include`.
const MAX_INCLUDE_DEPTH: usize = 16;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEntry {
    /// The name to connect with and show.
    pub alias: String,
    /// The block's other names.
    pub aliases: Vec<String>,
    pub file: PathBuf,
    /// 1-based line of the `Host` line.
    pub line: usize,
    /// The section or file group, if any.
    pub group: Option<String>,
    /// Comments above or inside the block.
    pub notes: Vec<String>,
    /// Options as written in the block (keyword as written, value), for display only.
    pub options: Vec<(String, String)>,
    /// The `#:` line above the block (DESIGN §4a): title, icon, icon_color, text_color, tags.
    pub meta: std::collections::BTreeMap<String, String>,
}

/// A heading's `#: group` line (DESIGN §4a).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMeta {
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternBlock {
    pub patterns: Vec<String>,
    pub file: PathBuf,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchBlock {
    pub criteria: String,
    pub file: PathBuf,
    pub line: usize,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfig {
    pub hosts: Vec<HostEntry>,
    pub patterns: Vec<PatternBlock>,
    pub matches: Vec<MatchBlock>,
    /// Every file read (the main one and the included ones), for watching.
    pub files: Vec<PathBuf>,
    /// Problems worth showing (an unreadable include, too deep a nesting).
    pub warnings: Vec<String>,
    /// The headings' `#: group` lines, by section name.
    pub group_meta: Vec<GroupMeta>,
}

/// `~/.ssh` and `~/.ssh/config`.
pub fn default_paths() -> Option<(PathBuf, PathBuf)> {
    let ssh = dirs::home_dir()?.join(".ssh");
    let config = ssh.join("config");
    Some((ssh, config))
}

/// Reads the user's config. A missing file is an empty config, not an error.
pub fn load(config: &Path, ssh_dir: &Path) -> SshConfig {
    let mut out = SshConfig::default();
    let mut parser = Parser { ssh_dir, out: &mut out };
    parser.file(config, 0);
    // A name defined twice: OpenSSH uses the first block; list it once.
    let mut seen = std::collections::HashSet::new();
    out.hosts.retain(|h| seen.insert(h.alias.clone()));
    // A file included twice repeats its warnings; show each once.
    let mut seen = std::collections::HashSet::new();
    out.warnings.retain(|w| seen.insert(w.clone()));
    out
}

struct Parser<'a> {
    ssh_dir: &'a Path,
    out: &'a mut SshConfig,
}

/// What the parser is inside of.
enum Block {
    None,
    Host(usize),
    Other,
}

impl Parser<'_> {
    fn file(&mut self, path: &Path, depth: usize) {
        if depth > MAX_INCLUDE_DEPTH {
            self.out.warnings.push(format!("{}: Include nested too deep", path.display()));
            return;
        }
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && depth == 0 => return,
            Err(e) => {
                self.out.warnings.push(format!("{}: {e}", path.display()));
                return;
            }
        };
        if !self.out.files.iter().any(|f| f == path) {
            self.out.files.push(path.to_path_buf());
        }
        let file_group = (depth > 0).then(|| file_group(path)).flatten();
        let mut section: Option<String> = None;
        let mut comments: Vec<String> = Vec::new(); // contiguous, right above the next line
        let mut block = Block::None;
        // The `#:` line waiting for its Host line (DESIGN §4a).
        let mut meta: std::collections::BTreeMap<String, String> = Default::default();

        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                comments.clear();
                meta.clear();
                continue;
            }
            if let Some(c) = line.strip_prefix('#') {
                if let Some(m) = c.strip_prefix(':') {
                    let at = format!("{}:{}", path.display(), i + 1);
                    let m = m.trim();
                    if m == "group" || m.starts_with("group ") {
                        match &section {
                            Some(name) => {
                                let g = parse_group_meta(name, &m[5..], &at, &mut self.out.warnings);
                                self.out.group_meta.retain(|x| x.name != g.name);
                                self.out.group_meta.push(g);
                            }
                            None => self.out.warnings.push(format!("{at}: a #: group line belongs under a heading")),
                        }
                    } else {
                        meta = parse_host_meta(m, &at, &mut self.out.warnings);
                    }
                    continue;
                }
                if is_block_marker(c) {
                    // `# >>> generated >>>` / `# <<< generated <<<`: a section does not run past
                    // the block it is in (found on the Mac: a host after the end marker joined
                    // the block's last section).
                    section = None;
                    comments.clear();
                    block = Block::None;
                } else if let Some(title) = section_title(c) {
                    section = Some(title);
                    comments.clear();
                    block = Block::None; // a heading ends the notes of the block above
                } else if let Block::Host(h) = block {
                    if comments.is_empty() && is_inside(raw) {
                        self.out.hosts[h].notes.push(c.trim().to_string());
                        continue;
                    }
                    comments.push(c.trim().to_string());
                } else {
                    comments.push(c.trim().to_string());
                }
                continue;
            }
            let Some((keyword, args)) = split_directive(line) else { continue };
            match keyword.to_ascii_lowercase().as_str() {
                "host" => {
                    let names = tokens(&args);
                    if names.iter().any(|n| is_pattern(n)) || names.is_empty() {
                        self.out.patterns.push(PatternBlock { patterns: names, file: path.to_path_buf(), line: i + 1 });
                        block = Block::Other;
                    } else {
                        let alias = names.iter().find(|n| !is_ip(n)).unwrap_or(&names[0]).clone();
                        let aliases = names.iter().filter(|n| **n != alias).cloned().collect();
                        self.out.hosts.push(HostEntry {
                            alias,
                            aliases,
                            file: path.to_path_buf(),
                            line: i + 1,
                            group: section.clone().or_else(|| file_group.clone()),
                            notes: std::mem::take(&mut comments),
                            options: Vec::new(),
                            meta: std::mem::take(&mut meta),
                        });
                        block = Block::Host(self.out.hosts.len() - 1);
                    }
                    comments.clear();
                }
                "match" => {
                    self.out.matches.push(MatchBlock { criteria: args.clone(), file: path.to_path_buf(), line: i + 1 });
                    block = Block::Other;
                    comments.clear();
                }
                "include" => {
                    for pattern in tokens(&args) {
                        for inc in self.expand_include(&pattern) {
                            self.file(&inc, depth + 1);
                        }
                    }
                    comments.clear();
                }
                _ => {
                    if let Block::Host(h) = block {
                        // Leftover comments between options belong to the host too.
                        let notes = std::mem::take(&mut comments);
                        let host = &mut self.out.hosts[h];
                        host.notes.extend(notes);
                        host.options.push((keyword, args));
                    }
                    comments.clear();
                }
            }
        }
    }

    /// An `Include` argument: `~` expanded, relative to `~/.ssh`, glob-expanded and sorted.
    fn expand_include(&mut self, pattern: &str) -> Vec<PathBuf> {
        let expanded = if let Some(rest) = pattern.strip_prefix("~/") {
            match dirs::home_dir() {
                Some(h) => h.join(rest),
                None => return Vec::new(),
            }
        } else if Path::new(pattern).is_absolute() {
            PathBuf::from(pattern)
        } else {
            self.ssh_dir.join(pattern)
        };
        let Some(pat) = expanded.to_str() else { return Vec::new() };
        match glob::glob(pat) {
            Ok(paths) => {
                let mut v: Vec<PathBuf> = paths.filter_map(Result::ok).filter(|p| p.is_file()).collect();
                v.sort();
                // OpenSSH skips it without a word; the host list says so (owner, 2026-11-20).
                if v.is_empty() {
                    self.out.warnings.push(format!("Include {pattern}: matches no file, ssh skips it"));
                }
                v
            }
            Err(e) => {
                self.out.warnings.push(format!("Include {pattern}: {e}"));
                Vec::new()
            }
        }
    }
}

/// `keyword args` or `keyword=args`.
fn split_directive(line: &str) -> Option<(String, String)> {
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let keyword = &line[..end];
    let rest = line[end..].trim_start_matches(|c: char| c.is_whitespace());
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    Some((keyword.to_string(), rest.to_string()))
}

/// Arguments split on whitespace, with "double quotes" kept together.
fn tokens(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in args.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_pattern(name: &str) -> bool {
    name.contains(['*', '?', '!'])
}

fn is_ip(name: &str) -> bool {
    name.parse::<std::net::IpAddr>().is_ok()
}

/// A comment indented under a `Host` line counts as inside the block.
fn is_inside(raw: &str) -> bool {
    raw.starts_with(|c: char| c.is_whitespace())
}

/// The text of a decorated comment used as a heading, or None for a plain comment.
/// `===== Bare hosts =====` → "Bare hosts"; `## Prod` → "Prod"; `--- ITA ---` → "ITA".
fn section_title(comment: &str) -> Option<String> {
    let deco = |c: char| matches!(c, '=' | '-' | '#' | '*' | '~' | '>' | '<');
    let t = comment.trim();
    let lead = t.chars().take_while(|c| deco(*c)).count();
    if lead < 1 || (lead < 3 && !comment.starts_with('#')) {
        return None;
    }
    // A single extra '#' (## Prod) or a run of 3+ decoration characters.
    if !(comment.starts_with('#') || lead >= 3) {
        return None;
    }
    let title = t.trim_matches(|c: char| deco(c) || c.is_whitespace());
    // Generated-block markers (>>> … >>>) are not sections.
    if t.starts_with(">>>") || t.starts_with("<<<") || title.is_empty() {
        return None;
    }
    Some(title.to_string())
}

/// `key=value` words of a `#:` line; a value may be double-quoted (`\"` inside). A word without
/// `=` is a flag (`collapsed`) with the value "true".
fn meta_words(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            return Ok(out);
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c.is_whitespace() {
                break;
            }
            key.push(c);
            chars.next();
        }
        if chars.peek() != Some(&'=') {
            out.push((key, "true".into()));
            continue;
        }
        chars.next();
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next()),
                    '"' => {
                        closed = true;
                        break;
                    }
                    c => value.push(c),
                }
            }
            if !closed {
                return Err(format!("{key}: a quote is not closed"));
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                value.push(c);
                chars.next();
            }
        }
        out.push((key, value));
    }
}

/// A Lucide icon's name (`hard-drive`), as hosts and macros take it.
pub(crate) fn is_icon_name(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `#rgb` or `#rrggbb`.
pub(crate) fn is_hex_colour(v: &str) -> bool {
    v.strip_prefix('#').is_some_and(|h| (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A host's `#:` line; problems go to `warnings` and leave that key out.
fn parse_host_meta(text: &str, at: &str, warnings: &mut Vec<String>) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let words = match meta_words(text) {
        Ok(w) => w,
        Err(e) => {
            warnings.push(format!("{at}: #: {e}"));
            return out;
        }
    };
    for (k, v) in words {
        let ok = match k.as_str() {
            "title" => !v.trim().is_empty(),
            "icon" => is_icon_name(&v),
            "icon_color" | "text_color" => is_hex_colour(&v),
            "tags" => v.split(',').all(|t| !t.is_empty() && !t.contains(char::is_whitespace)),
            _ => {
                warnings.push(format!("{at}: #: unknown key {k:?} (title, icon, icon_color, text_color, tags)"));
                continue;
            }
        };
        if ok {
            out.insert(k, v);
        } else {
            warnings.push(format!("{at}: #: {k}={v:?} is not valid"));
        }
    }
    out
}

/// A heading's `#: group` line.
fn parse_group_meta(name: &str, text: &str, at: &str, warnings: &mut Vec<String>) -> GroupMeta {
    let mut g = GroupMeta { name: name.to_string(), ..GroupMeta::default() };
    let words = match meta_words(text) {
        Ok(w) => w,
        Err(e) => {
            warnings.push(format!("{at}: #: group: {e}"));
            return g;
        }
    };
    for (k, v) in words {
        match k.as_str() {
            "icon" if is_icon_name(&v) => g.icon = Some(v),
            "color" if is_hex_colour(&v) => g.color = Some(v),
            "collapsed" if v == "true" => g.collapsed = true,
            "icon" | "color" | "collapsed" => warnings.push(format!("{at}: #: group {k}={v:?} is not valid")),
            _ => warnings.push(format!("{at}: #: group: unknown key {k:?} (icon, color, collapsed)")),
        }
    }
    g
}

/// Start and end markers of a generated block: `>>> name >>>`, `<<< name <<<`.
fn is_block_marker(comment: &str) -> bool {
    let t = comment.trim();
    t.starts_with(">>>") || t.starts_with("<<<")
}

/// `config.d/prod.conf` → "prod". Skein's own file is no group: where a host is saved says
/// nothing about where it belongs (SKEIN-60).
fn file_group(path: &Path) -> Option<String> {
    if path.ends_with(write::SKEIN_FILE) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    (!stem.is_empty()).then(|| stem.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, text).unwrap();
        p
    }

    /// Shaped like a real config: sections as decorated comments, a generated
    /// block between markers, several names per block, notes inside blocks.
    const OWNER_LIKE: &str = "\
# git over SSH to Gitea (kept from the previous config)
Host 10.0.0.33 git.example.lan
    User gitea
    IdentitiesOnly yes

# >>> ssh-profiles (generated -- edit THAT, not this block) >>>

# ===== Proxmox host =====
Host proxmox
    HostName 10.0.0.10
    User root

# ===== Bare hosts =====
Host gpu1 10.0.0.36
    HostName 10.0.0.36
Host coder 10.0.0.44 coder.example.lan
    # root login is disabled on coder; use sudo
    HostName 10.0.0.44
    User me

# ===== Remote site =====
Host edge-gw
    # dropbear 2018.76 predates ed25519: password only
    HostName 192.0.2.1
    HostKeyAlgorithms +ssh-rsa

# <<< ssh-profiles <<<

Host after-block
    HostName 10.9.9.9

Host *
    ServerAliveInterval 30
";

    #[test]
    fn owner_shaped_config() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = write(tmp.path(), "config", OWNER_LIKE);
        let c = load(&cfg, tmp.path());
        let names: Vec<&str> = c.hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, ["git.example.lan", "proxmox", "gpu1", "coder", "edge-gw", "after-block"]);

        let gitea = &c.hosts[0];
        assert_eq!(gitea.aliases, ["10.0.0.33"]);
        assert_eq!(gitea.group, None);
        assert_eq!(gitea.notes, ["git over SSH to Gitea (kept from the previous config)"]);
        assert_eq!(gitea.line, 2);

        assert_eq!(c.hosts[1].group.as_deref(), Some("Proxmox host"));
        assert_eq!(c.hosts[2].group.as_deref(), Some("Bare hosts"));
        let coder = &c.hosts[3];
        assert_eq!(coder.group.as_deref(), Some("Bare hosts"));
        assert_eq!(coder.aliases, ["10.0.0.44", "coder.example.lan"]);
        assert_eq!(coder.notes, ["root login is disabled on coder; use sudo"]);
        assert_eq!(coder.options[0], ("HostName".to_string(), "10.0.0.44".to_string()));
        assert_eq!(c.hosts[4].group.as_deref(), Some("Remote site"));
        assert_eq!(c.hosts[4].notes.len(), 1);
        assert_eq!(c.hosts[5].group, None, "the block's end marker ends its last section");

        assert_eq!(c.patterns.len(), 1);
        assert_eq!(c.patterns[0].patterns, ["*"]);
        assert_eq!(c.files, [cfg]);
        assert!(c.warnings.is_empty());
    }

    #[test]
    fn skeins_own_file_is_no_group_but_its_headings_are() {
        let tmp = tempfile::tempdir().unwrap();
        let ssh = tmp.path();
        let cfg = write(ssh, "config", "Include config.d/*.conf\n");
        write(ssh, "config.d/skein.conf", "Host nas\n## Lab\nHost web1\n");
        write(ssh, "config.d/work.conf", "Host db-1\n");
        let c = load(&cfg, ssh);
        let got: Vec<(&str, Option<&str>)> = c.hosts.iter().map(|h| (h.alias.as_str(), h.group.as_deref())).collect();
        assert_eq!(got, [("nas", None), ("web1", Some("Lab")), ("db-1", Some("work"))]);
    }

    #[test]
    fn include_globs_are_sorted_and_grouped_by_file() {
        let tmp = tempfile::tempdir().unwrap();
        let ssh = tmp.path();
        let cfg = write(ssh, "config", "Include config.d/*.conf\nHost main-box\n  HostName 10.0.0.1\n");
        write(ssh, "config.d/b-staging.conf", "Host stage-1\n");
        write(ssh, "config.d/a-prod.conf", "Host prod-1 prod-2\n## Databases\nHost pg-1\n");
        write(ssh, "config.d/ignored.txt", "Host nope\n");
        let c = load(&cfg, ssh);
        let got: Vec<(&str, Option<&str>)> = c.hosts.iter().map(|h| (h.alias.as_str(), h.group.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("prod-1", Some("a-prod")),
                ("pg-1", Some("Databases")),
                ("stage-1", Some("b-staging")),
                ("main-box", None),
            ]
        );
        assert_eq!(c.hosts[0].aliases, ["prod-2"]);
        assert_eq!(c.files.len(), 3);
    }

    #[test]
    fn patterns_matches_and_odd_syntax() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = write(
            tmp.path(),
            "config",
            "host=web-1\n  user = deploy\nHost *.corp !bastion\n  User me\nMatch host *.lab exec \"true\"\n  User x\nHost \"spaced name\"\n",
        );
        let c = load(&cfg, tmp.path());
        assert_eq!(c.hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(), ["web-1", "spaced name"]);
        assert_eq!(c.hosts[0].options, [("user".to_string(), "deploy".to_string())]);
        assert_eq!(c.patterns[0].patterns, ["*.corp", "!bastion"]);
        assert_eq!(c.matches[0].criteria, "host *.lab exec \"true\"");
    }

    #[test]
    fn missing_config_and_broken_include() {
        let tmp = tempfile::tempdir().unwrap();
        let c = load(&tmp.path().join("config"), tmp.path());
        assert_eq!(c, SshConfig::default());

        let cfg = write(tmp.path(), "config", "Include missing.conf\nInclude config\n");
        let c = load(&cfg, tmp.path());
        // A missing file is noted (OpenSSH skips it silently); a self-include stops at the depth limit.
        assert!(c.warnings.iter().any(|w| w == "Include missing.conf: matches no file, ssh skips it"), "{:?}", c.warnings);
        assert!(c.warnings.iter().any(|w| w.contains("nested too deep")), "{:?}", c.warnings);
        let unique: std::collections::HashSet<_> = c.warnings.iter().collect();
        assert_eq!(unique.len(), c.warnings.len(), "{:?}", c.warnings);
    }

    #[test]
    fn first_block_wins_for_a_repeated_name() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = write(tmp.path(), "config", "Host a\n  User one\nHost a\n  User two\n");
        let c = load(&cfg, tmp.path());
        assert_eq!(c.hosts.len(), 1);
        assert_eq!(c.hosts[0].options[0].1, "one");
    }

    #[test]
    fn section_titles() {
        assert_eq!(section_title(" ===== Bare hosts =====").as_deref(), Some("Bare hosts"));
        assert_eq!(section_title("# Prod").as_deref(), Some("Prod"));
        assert_eq!(section_title(" --- ITA ---").as_deref(), Some("ITA"));
        assert_eq!(section_title(" root login is disabled").as_deref(), None);
        assert_eq!(section_title(" >>> generated block >>>").as_deref(), None);
        assert_eq!(section_title(" - a list item").as_deref(), None);
    }

    #[test]
    fn heading_and_host_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let text = "# ===== LXCs on proxmox =====\n#: group icon=box color=#6cc5ff collapsed\n\n#: title=\"Gitea \\\"git\\\"\" icon=git-branch icon_color=#6cc5ff tags=lab,git\n# Git over SSH\nHost gitea\n  HostName 10.0.0.33\n\n#: icon=Bad_Icon nope=1 text_color=red\nHost other\n";
        let cfg = write(tmp.path(), "config", text);
        let c = load(&cfg, tmp.path());
        let g = &c.group_meta[0];
        assert_eq!((g.name.as_str(), g.icon.as_deref(), g.color.as_deref(), g.collapsed), ("LXCs on proxmox", Some("box"), Some("#6cc5ff"), true));
        let gitea = &c.hosts[0];
        assert_eq!(gitea.meta.get("title").map(String::as_str), Some("Gitea \"git\""));
        assert_eq!(gitea.meta.get("tags").map(String::as_str), Some("lab,git"));
        assert_eq!(gitea.notes, ["Git over SSH"], "#: lines are not notes");
        assert_eq!(gitea.group.as_deref(), Some("LXCs on proxmox"));
        assert!(c.hosts[1].meta.is_empty());
        assert_eq!(c.warnings.len(), 3, "{:?}", c.warnings);
        assert!(c.warnings.iter().all(|w| w.contains("config:9")), "{:?}", c.warnings);
    }

    #[test]
    fn a_blank_line_drops_a_waiting_host_line() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = write(tmp.path(), "config", "#: icon=server\n\nHost a\n");
        assert!(load(&cfg, tmp.path()).hosts[0].meta.is_empty());
    }
}
