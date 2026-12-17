//! Writing `~/.ssh/config` (DESIGN §5), only when the user has turned it on.
//!
//! Every change is a [`Plan`] first: the files' text before and after, shown as a diff and
//! confirmed by the user. Then [`apply`]:
//! - refuses a file changed on disk since the plan was made (reload and ask again);
//! - backs each file up into `~/.ssh/.skein-backups/` (700; files 600; the last 10 per file).
//!   Not next to the file as first designed: a backup beside `config.d/skein.conf` would be read
//!   by an `Include config.d/*`;
//! - writes a temporary file with the original's mode (600 for a new one) and renames it into
//!   place;
//! - checks the result (the app runs `ssh -G` on the host); on failure every file is put back.
//!
//! New hosts go into `config.d/skein.conf`; the first time, one line is added at the top of
//! `config`: `Include config.d/skein.conf` (an `Include` after a `Host` line would apply only to
//! that host). Editing a host changes only its block's lines. Never written: `Host *` and other
//! pattern blocks, `Match` blocks, files outside `~/.ssh`.

use super::HostEntry;
use std::path::{Path, PathBuf};

/// Where new hosts go, relative to `~/.ssh`.
pub const SKEIN_FILE: &str = "config.d/skein.conf";
pub const INCLUDE_LINE: &str = "Include config.d/skein.conf";
const BACKUP_DIR: &str = ".skein-backups";
const KEEP_BACKUPS: usize = 10;

/// One file's change. `before: None` creates the file.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FileChange {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Plan {
    /// The host the change is about: checked with `ssh -G` after writing.
    pub alias: String,
    pub changes: Vec<FileChange>,
}

/// A new host's block.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHost {
    pub alias: String,
    pub host_name: String,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub proxy_jump: Option<String>,
}

/// A host name skein may write: one word, no wildcard or negation (those are patterns).
pub fn check_alias(a: &str) -> Result<(), String> {
    if a.is_empty() || a.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '*' | '?' | '!' | '#' | '"' | '\'')) || a.starts_with('-') {
        return Err(format!("{a:?} is not a host name skein writes (one word, no * ? ! # or quotes)"));
    }
    Ok(())
}

/// An option skein may write: a plain keyword, a one-word value without `#` or quotes.
pub fn check_option(key: &str, value: &str) -> Result<(), String> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("{key:?} is not an ssh option keyword"));
    }
    if matches!(key.to_ascii_lowercase().as_str(), "host" | "match" | "include") {
        return Err(format!("{key} is not written as an option"));
    }
    if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '#' | '"' | '\'')) {
        return Err(format!("{key}: {value:?} must be one word, without # or quotes"));
    }
    Ok(())
}

/// Whether `file` is inside `ssh_dir` (after resolving links), so skein may write it.
fn inside(ssh_dir: &Path, file: &Path) -> bool {
    let dir = std::fs::canonicalize(ssh_dir).unwrap_or_else(|_| ssh_dir.to_path_buf());
    let f = match std::fs::canonicalize(file) {
        Ok(f) => f,
        // A file that does not exist yet: its folder decides.
        Err(_) => file.parent().and_then(|p| std::fs::canonicalize(p).ok()).map(|p| p.join(file.file_name().unwrap_or_default())).unwrap_or_else(|| file.to_path_buf()),
    };
    f.starts_with(&dir)
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The plan for a new host. `existing`: the names the config already has.
pub fn plan_add(ssh_dir: &Path, config: &Path, host: &NewHost, existing: &[String]) -> Result<Plan, String> {
    check_alias(&host.alias)?;
    if existing.iter().any(|e| e == &host.alias) {
        return Err(format!("{} is already in the ssh config", host.alias));
    }
    let mut options = vec![("HostName".to_string(), host.host_name.trim().to_string())];
    if let Some(u) = host.user.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        options.push(("User".into(), u.into()));
    }
    if let Some(p) = host.port.filter(|p| *p != 22) {
        options.push(("Port".into(), p.to_string()));
    }
    if let Some(i) = host.identity_file.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        options.push(("IdentityFile".into(), i.into()));
    }
    if let Some(j) = host.proxy_jump.as_deref().map(str::trim).filter(|j| !j.is_empty()) {
        options.push(("ProxyJump".into(), j.into()));
    }
    for (k, v) in &options {
        check_option(k, v)?;
    }
    let mut block = format!("Host {}\n", host.alias);
    for (k, v) in &options {
        block.push_str(&format!("  {k} {v}\n"));
    }

    let file = ssh_dir.join(SKEIN_FILE);
    let before = read(&file)?;
    let mut after = before.clone().unwrap_or_else(|| "# Hosts added by skein. Edit freely; skein keeps your lines.\n".into());
    if !after.is_empty() && !after.ends_with('\n') {
        after.push('\n');
    }
    if !after.trim().is_empty() && !after.ends_with("\n\n") {
        after.push('\n');
    }
    after.push_str(&block);
    let mut changes = vec![FileChange { path: file, before, after }];

    // The Include, at the top of the main config, the first time.
    let main_before = read(config)?;
    let has_include = main_before.as_deref().is_some_and(|t| {
        t.lines().any(|l| {
            let l = l.trim();
            l.to_ascii_lowercase().starts_with("include") && l.split_whitespace().skip(1).any(|p| p == SKEIN_FILE || p == "~/.ssh/config.d/skein.conf")
        })
    });
    if !has_include {
        let rest = main_before.clone().unwrap_or_default();
        let after = format!("# Hosts added by skein (DESIGN §5). Before any Host line, so it applies to all.\n{INCLUDE_LINE}\n\n{rest}");
        changes.push(FileChange { path: config.to_path_buf(), before: main_before, after });
    }
    for c in &changes {
        if !inside(ssh_dir, &c.path) {
            return Err(format!("{} is outside {}", c.path.display(), ssh_dir.display()));
        }
    }
    Ok(Plan { alias: host.alias.clone(), changes })
}

/// The plan for changing a host's options: `Some(value)` sets (replacing the first line with
/// that keyword in the block, or adding one), `None` removes the keyword's lines.
pub fn plan_edit(ssh_dir: &Path, entry: &HostEntry, edits: &[(String, Option<String>)]) -> Result<Plan, String> {
    if !inside(ssh_dir, &entry.file) {
        return Err(format!("{} is outside {}: skein does not write it", entry.file.display(), ssh_dir.display()));
    }
    for (k, v) in edits {
        match v {
            Some(v) => check_option(k, v)?,
            None => check_option(k, "x")?,
        }
    }
    let text = read(&entry.file)?.ok_or_else(|| format!("{} is gone", entry.file.display()))?;
    // A last line without a newline gets one, so an added option starts on its own line.
    let body = if text.ends_with('\n') || text.is_empty() { text.clone() } else { format!("{text}\n") };
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let start = entry.line.checked_sub(1).filter(|i| *i < lines.len()).ok_or("the host's line is not in the file any more")?;
    let (kw, args) = super::split_directive(lines[start].trim()).ok_or("the host's line changed")?;
    if !kw.eq_ignore_ascii_case("host") || !super::tokens(&args).iter().any(|n| n == &entry.alias) {
        return Err("the host's line changed since it was read: reload".into());
    }
    if super::tokens(&args).iter().any(|n| n.contains(['*', '?', '!'])) {
        return Err("a pattern block (Host with * ? !) is never written by skein".into());
    }
    // Inside a generated block (`# >>> name >>>` … `# <<< name <<<`): the next run of its
    // generator would undo the edit, so it goes to the generator's source instead.
    if let Some(marker) = generated_block(&lines[..start]) {
        return Err(format!("{} is in a generated block ({marker}): edit its source instead", entry.alias));
    }
    // The block: its option lines, up to the next Host or Match line. Comments and blank lines
    // at its end belong to what follows (a section heading).
    let mut end = start + 1;
    let mut last_option = start;
    while end < lines.len() {
        let t = lines[end].trim();
        if let Some((k, _)) = super::split_directive(t).filter(|_| !t.starts_with('#')) {
            if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("match") {
                break;
            }
            last_option = end;
        }
        end += 1;
    }
    let indent = lines[start + 1..=last_option.max(start)]
        .iter()
        .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
        .map(|l| l[..l.len() - l.trim_start().len()].to_string())
        .unwrap_or_else(|| "  ".into());

    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut insert_at = last_option + 1;
    for (key, value) in edits {
        let matching: Vec<usize> = (start + 1..=last_option)
            .filter(|&i| {
                let t = out[i].trim();
                !t.starts_with('#') && super::split_directive(t).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key))
            })
            .collect();
        match value {
            Some(v) => {
                let line = format!("{indent}{key} {v}\n");
                if let Some(&first) = matching.first() {
                    out[first] = line;
                } else {
                    out.insert(insert_at, line);
                    insert_at += 1;
                }
            }
            None => {
                for &i in &matching {
                    out[i] = String::new();
                }
            }
        }
    }
    let after: String = out.concat();
    Ok(Plan { alias: entry.alias.clone(), changes: vec![FileChange { path: entry.file.clone(), before: Some(text), after }] })
}

/// The plan for removing a host's block from `config.d/skein.conf` (SKEIN-40: Keep in Skein
/// Only, Remove): its `#:` line, its `Host` line and options, and one blank line after them.
/// Comments and other blocks stay. A block in any other file is never removed by Skein.
pub fn plan_remove(ssh_dir: &Path, entry: &HostEntry) -> Result<Plan, String> {
    let skein = ssh_dir.join(SKEIN_FILE);
    let same = |a: &Path, b: &Path| a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y);
    if !same(&entry.file, &skein) {
        return Err(format!("{} is in {}: Skein removes blocks only from {}", entry.alias, entry.file.display(), skein.display()));
    }
    let text = read(&entry.file)?.ok_or_else(|| format!("{} is gone", entry.file.display()))?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let start = entry.line.checked_sub(1).filter(|i| *i < lines.len()).ok_or("the host's line is not in the file any more")?;
    let (kw, args) = super::split_directive(lines[start].trim()).ok_or("the host's line changed")?;
    if !kw.eq_ignore_ascii_case("host") || !super::tokens(&args).iter().any(|n| n == &entry.alias) {
        return Err("the host's line changed since it was read: reload".into());
    }
    let mut last_option = start;
    let mut i = start + 1;
    while i < lines.len() {
        let t = lines[i].trim();
        if let Some((k, _)) = super::split_directive(t).filter(|_| !t.starts_with('#')) {
            if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("match") {
                break;
            }
            last_option = i;
        }
        i += 1;
    }
    let from = if start > 0 && lines[start - 1].trim().starts_with("#:") { start - 1 } else { start };
    let mut to = last_option + 1;
    if to < lines.len() && lines[to].trim().is_empty() {
        to += 1;
    }
    let after: String = lines[..from].concat() + &lines[to..].concat();
    Ok(Plan { alias: entry.alias.clone(), changes: vec![FileChange { path: entry.file.clone(), before: Some(text), after }] })
}

/// The opening marker of the generated block that the lines end inside, if any.
fn generated_block(before: &[&str]) -> Option<String> {
    let mut open: Option<String> = None;
    for l in before {
        let t = l.trim().trim_start_matches('#').trim();
        if t.starts_with(">>>") {
            open = Some(t.to_string());
        } else if t.starts_with("<<<") {
            open = None;
        }
    }
    open
}

/// The backup stamp for now: `20261120T120000Z`.
pub fn utc_stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

/// The plan as a diff, one per file, for the confirmation.
pub fn diff(plan: &Plan) -> String {
    let mut out = String::new();
    for c in &plan.changes {
        out.push_str(&format!("--- {}{}\n", c.path.display(), if c.before.is_none() { " (new file)" } else { "" }));
        out.push_str(&line_diff(c.before.as_deref().unwrap_or(""), &c.after));
    }
    out
}

/// A line diff with 2 lines of context: ` ` kept, `-` removed, `+` added, `…` skipped.
fn line_diff(a: &str, b: &str) -> String {
    let a: Vec<&str> = a.lines().collect();
    let b: Vec<&str> = b.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            ops.push(('+', b[j]));
            j += 1;
        } else {
            ops.push(('-', a[i]));
            i += 1;
        }
    }
    let near = |k: usize| ops[k.saturating_sub(2)..(k + 3).min(ops.len())].iter().any(|(c, _)| *c != ' ');
    let mut out = String::new();
    let mut skipped = false;
    for (k, (c, l)) in ops.iter().enumerate() {
        if *c == ' ' && !near(k) {
            if !skipped {
                out.push_str("…\n");
                skipped = true;
            }
            continue;
        }
        skipped = false;
        out.push(*c);
        out.push(' ');
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Writes the plan; `check` runs on the result (the app: `ssh -G` on the host). On a failed
/// check every file is put back as it was and the error returned.
pub fn apply(ssh_dir: &Path, plan: &Plan, now: &str, check: impl Fn(&str) -> Result<(), String>) -> Result<(), String> {
    // Nothing changed on disk since the plan was made.
    for c in &plan.changes {
        if !inside(ssh_dir, &c.path) {
            return Err(format!("{} is outside {}", c.path.display(), ssh_dir.display()));
        }
        if read(&c.path)? != c.before {
            return Err(format!("{} changed on disk since it was read: reload and try again", c.path.display()));
        }
    }
    let backups = ssh_dir.join(BACKUP_DIR);
    private_dir(&backups)?;
    let mut done: Vec<&FileChange> = Vec::new();
    let mut result = Ok(());
    for c in &plan.changes {
        if let Some(before) = &c.before {
            backup(&backups, &c.path, before, now)?;
        }
        if let Err(e) = write_like(&c.path, &c.after) {
            result = Err(e);
            break;
        }
        done.push(c);
    }
    if result.is_ok() {
        result = check(&plan.alias).map_err(|e| format!("the ssh config did not check out, so nothing was changed: {e}"));
    }
    if result.is_err() {
        for c in done {
            let _ = match &c.before {
                Some(b) => write_like(&c.path, b),
                None => std::fs::remove_file(&c.path).map_err(|e| e.to_string()),
            };
        }
    }
    result
}

fn private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().mode(0o700).recursive(true).create(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())
}

fn backup(dir: &Path, file: &Path, text: &str, now: &str) -> Result<(), String> {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("config");
    let path = dir.join(format!("{name}.{now}"));
    crate::settings::write_private(&path, text)?;
    // The last KEEP_BACKUPS of this file.
    let prefix = format!("{name}.");
    let mut olds: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix) && !n.starts_with('.')))
        .collect();
    olds.sort();
    let extra = olds.len().saturating_sub(KEEP_BACKUPS);
    for p in olds.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Writes `text` to `path` through a temporary file, keeping the file's mode (600 for a new
/// one), creating its folder (700) if needed.
fn write_like(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = path.parent().ok_or("no folder")?;
    if !dir.exists() {
        private_dir(dir)?;
    }
    let mode = std::fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
    let tmp = dir.join(format!(".{}.skein-tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("config")));
    {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn setup(config: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let ssh = tmp.path().join(".ssh");
        std::fs::create_dir(&ssh).unwrap();
        let cfg = ssh.join("config");
        std::fs::write(&cfg, config).unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).unwrap();
        (tmp, ssh, cfg)
    }

    fn host(alias: &str) -> NewHost {
        NewHost { alias: alias.into(), host_name: "10.0.0.5".into(), user: Some("ops".into()), port: Some(2222), ..NewHost::default() }
    }

    /// The check the app does with `ssh -G`, done here with skein's own parser.
    fn parses(ssh: &Path, cfg: &Path) -> impl Fn(&str) -> Result<(), String> {
        let (ssh, cfg) = (ssh.to_path_buf(), cfg.to_path_buf());
        move |alias| {
            let c = super::super::load(&cfg, &ssh);
            c.hosts.iter().any(|h| h.alias == alias).then_some(()).ok_or_else(|| format!("{alias} not found"))
        }
    }

    #[test]
    fn a_block_is_removed_from_skeins_file_only_with_its_meta_line() {
        let (_tmp, ssh, cfg) = setup("Include config.d/skein.conf\n\nHost mine\n  HostName 1.1.1.1\n");
        std::fs::create_dir_all(ssh.join("config.d")).unwrap();
        let skein = ssh.join(SKEIN_FILE);
        std::fs::write(&skein, "# Hosts added by skein.\n\nHost a\n  HostName 10.0.0.1\n\n#: icon=server\nHost b\n  HostName 10.0.0.2\n  User ops\n\nHost c\n  HostName 10.0.0.3\n").unwrap();
        let c = super::super::load(&cfg, &ssh);
        let b = c.hosts.iter().find(|h| h.alias == "b").unwrap();
        let plan = plan_remove(&ssh, b).unwrap();
        assert_eq!(plan.changes[0].after, "# Hosts added by skein.\n\nHost a\n  HostName 10.0.0.1\n\nHost c\n  HostName 10.0.0.3\n");
        // The last block, no blank line after it.
        let last = c.hosts.iter().find(|h| h.alias == "c").unwrap();
        assert!(plan_remove(&ssh, last).unwrap().changes[0].after.ends_with("User ops\n\n"));
        // A block of the user's own config: never.
        let mine = c.hosts.iter().find(|h| h.alias == "mine").unwrap();
        assert!(plan_remove(&ssh, mine).is_err());
    }

    #[test]
    fn a_new_host_goes_into_its_own_file_with_the_include_on_top() {
        let original = "# my config\nHost old\n  HostName 1.2.3.4\n";
        let (_t, ssh, cfg) = setup(original);
        let plan = plan_add(&ssh, &cfg, &host("new-box"), &["old".into()]).unwrap();
        assert_eq!(plan.changes.len(), 2);
        apply(&ssh, &plan, "20261120T120000Z", parses(&ssh, &cfg)).unwrap();

        let main = std::fs::read_to_string(&cfg).unwrap();
        assert!(main.starts_with("# Hosts added by skein"), "{main}");
        assert!(main.contains(&format!("{INCLUDE_LINE}\n\n{original}")), "the user's text follows untouched: {main}");
        let skein = std::fs::read_to_string(ssh.join(SKEIN_FILE)).unwrap();
        assert!(skein.ends_with("Host new-box\n  HostName 10.0.0.5\n  User ops\n  Port 2222\n"), "{skein}");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&cfg), 0o600);
        assert_eq!(mode(&ssh.join(SKEIN_FILE)), 0o600);
        assert_eq!(mode(&ssh.join(BACKUP_DIR)), 0o700);
        assert_eq!(std::fs::read_to_string(ssh.join(BACKUP_DIR).join("config.20261120T120000Z")).unwrap(), original);

        // The second host: no second Include, a blank line between blocks.
        let plan = plan_add(&ssh, &cfg, &host("second"), &["old".into(), "new-box".into()]).unwrap();
        assert_eq!(plan.changes.len(), 1);
        apply(&ssh, &plan, "20261120T120001Z", parses(&ssh, &cfg)).unwrap();
        let skein = std::fs::read_to_string(ssh.join(SKEIN_FILE)).unwrap();
        assert!(skein.contains("Port 2222\n\nHost second\n"), "{skein}");
        let c = super::super::load(&cfg, &ssh);
        assert!(["old", "new-box", "second"].iter().all(|a| c.hosts.iter().any(|h| h.alias == *a)));
    }

    #[test]
    fn refuses_bad_names_values_and_duplicates() {
        let (_t, ssh, cfg) = setup("");
        assert!(plan_add(&ssh, &cfg, &host("web-*"), &[]).is_err());
        assert!(plan_add(&ssh, &cfg, &host("-oProxyCommand=x"), &[]).is_err());
        assert!(plan_add(&ssh, &cfg, &host("dup"), &["dup".into()]).is_err());
        let mut h = host("ok");
        h.host_name = "a b".into();
        assert!(plan_add(&ssh, &cfg, &h, &[]).is_err());
        h.host_name = "x#y".into();
        assert!(plan_add(&ssh, &cfg, &h, &[]).is_err());
        assert!(check_option("ProxyCommand", "nc").is_ok());
        assert!(check_option("Match", "all").is_err());
    }

    #[test]
    fn editing_changes_only_the_block_lines() {
        let original = "# ===== Lab =====\nHost a\n    HostName 10.0.0.1\n    # keep me\n    User root\n\n# ===== Next =====\nHost b\n    HostName 10.0.0.2\n";
        let (_t, ssh, cfg) = setup(original);
        let c = super::super::load(&cfg, &ssh);
        let a = c.hosts.iter().find(|h| h.alias == "a").unwrap();
        let plan = plan_edit(
            &ssh,
            a,
            &[("user".into(), Some("ops".into())), ("Port".into(), Some("2200".into())), ("hostname".into(), None)],
        )
        .unwrap();
        apply(&ssh, &plan, "t1", parses(&ssh, &cfg)).unwrap();
        let after = std::fs::read_to_string(&cfg).unwrap();
        assert_eq!(after, "# ===== Lab =====\nHost a\n    # keep me\n    user ops\n    Port 2200\n\n# ===== Next =====\nHost b\n    HostName 10.0.0.2\n");
        let d = diff(&plan);
        assert!(d.contains("-     HostName 10.0.0.1") && d.contains("+     Port 2200"), "{d}");
    }

    #[test]
    fn a_failed_check_puts_everything_back() {
        let original = "Host old\n  HostName 1.2.3.4\n";
        let (_t, ssh, cfg) = setup(original);
        let plan = plan_add(&ssh, &cfg, &host("new"), &[]).unwrap();
        let err = apply(&ssh, &plan, "t", |_| Err("ssh -G said no".into())).unwrap_err();
        assert!(err.contains("ssh -G said no"), "{err}");
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), original);
        assert!(!ssh.join(SKEIN_FILE).exists());
    }

    #[test]
    fn a_file_changed_since_the_plan_is_not_overwritten() {
        let (_t, ssh, cfg) = setup("Host old\n");
        let plan = plan_add(&ssh, &cfg, &host("new"), &[]).unwrap();
        std::fs::write(&cfg, "Host old\nHost edited-meanwhile\n").unwrap();
        assert!(apply(&ssh, &plan, "t", |_| Ok(())).unwrap_err().contains("changed on disk"));
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "Host old\nHost edited-meanwhile\n");
    }

    #[test]
    fn files_outside_ssh_and_pattern_blocks_are_never_written() {
        let (t, ssh, cfg) = setup("Host a\n");
        let outside = t.path().join("elsewhere.conf");
        std::fs::write(&outside, "Host far\n  HostName x\n").unwrap();
        let entry = HostEntry { alias: "far".into(), aliases: vec![], file: outside, line: 1, group: None, notes: vec![], options: vec![], meta: Default::default() };
        assert!(plan_edit(&ssh, &entry, &[("User".into(), Some("x".into()))]).unwrap_err().contains("outside"));
        std::fs::write(&cfg, "Host a b*\n  User x\n").unwrap();
        let entry = HostEntry { alias: "a".into(), aliases: vec![], file: cfg, line: 1, group: None, notes: vec![], options: vec![], meta: Default::default() };
        assert!(plan_edit(&ssh, &entry, &[("User".into(), Some("y".into()))]).unwrap_err().contains("pattern"));
    }

    #[test]
    fn hosts_in_a_generated_block_are_not_edited() {
        let (_t, ssh, cfg) = setup("# >>> ssh-profiles (generated -- edit THAT) >>>\nHost lab\n  User root\n# <<< ssh-profiles <<<\nHost mine\n  User me\n");
        let c = super::super::load(&cfg, &ssh);
        let lab = c.hosts.iter().find(|h| h.alias == "lab").unwrap();
        let err = plan_edit(&ssh, lab, &[("User".into(), Some("x".into()))]).unwrap_err();
        assert!(err.contains("generated block") && err.contains("ssh-profiles"), "{err}");
        let mine = c.hosts.iter().find(|h| h.alias == "mine").unwrap();
        assert!(plan_edit(&ssh, mine, &[("User".into(), Some("x".into()))]).is_ok());
    }

    #[test]
    fn backups_keep_the_last_ten() {
        let (_t, ssh, cfg) = setup("Host a\n  User x\n");
        for i in 0..13 {
            let c = super::super::load(&cfg, &ssh);
            let plan = plan_edit(&ssh, &c.hosts[0], &[("User".into(), Some(format!("u{i}")))]).unwrap();
            apply(&ssh, &plan, &format!("20261120T1200{i:02}Z"), |_| Ok(())).unwrap();
        }
        let n = std::fs::read_dir(ssh.join(BACKUP_DIR)).unwrap().count();
        assert_eq!(n, KEEP_BACKUPS);
    }
}
