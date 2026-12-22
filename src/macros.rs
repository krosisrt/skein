//! Macros and aliases (D5, DESIGN §9): the model, where each applies, and their files. Running
//! a macro and expanding an alias happen in the UI, which sees the keystrokes; this module reads,
//! checks, scopes and writes them.
//!
//! One file per macro (SKEIN-13, owner 2026-12-13): `<config dir>/skein/macros/<file>.toml`,
//! its fields at the top level; the aliases together in `aliases.toml` ([`Store`]):
//!
//! ```toml
//! # macros/pg-activity.toml
//! name = "pg-activity"
//! keys = "Ctrl+Alt+P"
//! bar = true
//! hosts = ["prod-db-*"]            # optional; with `groups`, where it applies
//! steps = [
//!   { send = "sudo -u postgres psql\r" },
//!   { wait_for = 'postgres=#', timeout_s = 5 },
//!   { send = "select pid, state, query from pg_stat_activity;\r" },
//! ]
//!
//! # aliases.toml
//! [[alias]]
//! name = "ll"
//! expansion = "ls -la"
//! ```
//!
//! The single `macros.toml` of before (`[[macro]]` and `[[alias]]` tables) is split into these
//! files when it is found ([`Store::split_legacy`]) and kept as `macros.toml.bak`.
//!
//! With neither `hosts` nor `groups`, a macro or alias applies everywhere. A host's `macros`
//! setting (`hosts.toml`) adds macros by name. Where two aliases share a word, the most
//! specific wins: host, then group, then everywhere.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Step {
    /// Text to send. `\r`, `\t`, `\xHH` and `\\` are read as escapes by the runner, so a
    /// TOML literal string works too. Placeholders: `{{host}}`, `{{user}}`, `{{date}}`,
    /// `{{clipboard}}`, `{{secret:name}}`, `{{ask:Label}}`.
    Send { send: String },
    /// Waits for a regex (JavaScript syntax) in the output.
    WaitFor {
        wait_for: String,
        #[serde(default = "default_timeout")]
        timeout_s: f64,
    },
    /// Seconds.
    Sleep { sleep: f64 },
}

fn default_timeout() -> f64 {
    10.0
}

/// The alias a local shell's tab has: macros and aliases are looked up for it as for a host.
pub const LOCAL: &str = "local";

/// Where a macro runs (SKEIN-35, owner 2026-12-13): `where = "remote"`, ssh sessions only, or
/// `"local"`, local shells only. Unset: every terminal. `hosts = ["*"]` cannot say "remote"
/// alone, since `*` matches the local shell's alias too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Local,
    Remote,
}

impl Place {
    /// Whether a tab with this alias is that kind of terminal.
    pub fn fits(self, alias: &str) -> bool {
        (alias == LOCAL) == (self == Place::Local)
    }

    fn as_str(self) -> &'static str {
        match self {
            Place::Local => "local",
            Place::Remote => "remote",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Macro {
    pub name: String,
    /// One line on what it does, shown in the snippets panel and searched (SKEIN-30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A shortcut such as `Ctrl+Alt+P` or `Cmd+Shift+1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
    /// Shown on the button bar under the terminal.
    #[serde(default)]
    pub bar: bool,
    /// A Lucide icon for the bar and the list (SKEIN-39), as a host's `icon`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// `#rrggbb`: the icon's colour, and the label's when there is no icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub steps: Vec<Step>,
    /// Host name patterns (`prod-*`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// skein or ssh config groups, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// ssh sessions only, or local shells only; unset: every terminal.
    #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alias {
    /// The word typed: `ll`.
    pub name: String,
    /// What is sent instead: `ls -la`; `{{1}}`, `{{2}}` take the words after the alias.
    pub expansion: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Macros {
    pub macros: Vec<Macro>,
    pub aliases: Vec<Alias>,
    pub warnings: Vec<String>,
}

/// How closely something applies to a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Everywhere,
    Group,
    Host,
}

/// `<config dir>/skein`, the folder of hosts.toml, `macros/` and `aliases.toml`.
pub fn default_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("skein"))
}

/// The `[[macro]]` and `[[alias]]` tables of one text: the old `macros.toml`, an imported file.
pub fn parse(text: &str) -> Result<Macros, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Macros::default();
    for (key, value) in table {
        let toml::Value::Array(items) = value else {
            out.warnings.push(format!("{key}: expected [[{key}]] tables"));
            continue;
        };
        match key.as_str() {
            "macro" => {
                for (i, item) in items.into_iter().enumerate() {
                    match item.try_into::<Macro>().map_err(|e| e.message().to_string()).and_then(|m| check_macro(&m).map(|_| m)) {
                        Ok(m) if out.macros.iter().any(|o| o.name == m.name) => {
                            out.warnings.push(format!("macro {:?} is defined twice; the first is used", m.name))
                        }
                        Ok(m) => out.macros.push(m),
                        Err(e) => out.warnings.push(format!("macro {}: {e}", i + 1)),
                    }
                }
            }
            "alias" => {
                for (i, item) in items.into_iter().enumerate() {
                    match item.try_into::<Alias>().map_err(|e| e.message().to_string()).and_then(|a| check_alias(&a).map(|_| a)) {
                        Ok(a) => out.aliases.push(a),
                        Err(e) => out.warnings.push(format!("alias {}: {e}", i + 1)),
                    }
                }
            }
            other => out.warnings.push(format!("unknown section [[{other}]]")),
        }
    }
    Ok(out)
}

pub fn check_macro(m: &Macro) -> Result<(), String> {
    if m.name.trim().is_empty() {
        return Err("no name".into());
    }
    if m.steps.is_empty() {
        return Err(format!("{:?} has no steps", m.name));
    }
    for s in &m.steps {
        match s {
            Step::Send { send } => check_placeholders(send).map_err(|e| format!("{:?}: {e}", m.name))?,
            Step::WaitFor { wait_for, timeout_s } => {
                if wait_for.is_empty() {
                    return Err(format!("{:?}: wait_for is empty", m.name));
                }
                if !(*timeout_s > 0.0 && *timeout_s <= 600.0) {
                    return Err(format!("{:?}: timeout_s must be more than 0 and at most 600", m.name));
                }
            }
            Step::Sleep { sleep } => {
                if !(0.0..=60.0).contains(sleep) {
                    return Err(format!("{:?}: sleep must be 0 to 60 seconds", m.name));
                }
            }
        }
    }
    if let Some(k) = &m.keys {
        check_keys(k).map_err(|e| format!("{:?}: keys {k:?}: {e}", m.name))?;
    }
    if let Some(d) = &m.description {
        if d.chars().any(char::is_control) || d.chars().count() > 200 {
            return Err(format!("{:?}: description must be one line of at most 200 characters", m.name));
        }
    }
    if let Some(i) = &m.icon {
        if !crate::sshconfig::is_icon_name(i) {
            return Err(format!("{:?}: icon {i:?} is not an icon's name (lower-case letters, digits, -)", m.name));
        }
    }
    if let Some(c) = &m.color {
        if !crate::sshconfig::is_hex_colour(c) {
            return Err(format!("{:?}: color {c:?} is not #rrggbb", m.name));
        }
    }
    Ok(())
}

pub fn check_alias(a: &Alias) -> Result<(), String> {
    if a.name.is_empty() || a.name.chars().any(char::is_whitespace) || a.name.starts_with('\\') {
        return Err(format!("{:?}: an alias is one word, not starting with \\", a.name));
    }
    if a.expansion.trim().is_empty() {
        return Err(format!("{:?}: no expansion", a.name));
    }
    if a.expansion.chars().any(|c| c == '\r' || c == '\n') {
        return Err(format!("{:?}: the expansion must be one line", a.name));
    }
    Ok(())
}

/// `{{...}}` placeholders must be known ones.
fn check_placeholders(text: &str) -> Result<(), String> {
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { return Err("a {{ without }}".into()) };
        let inner = &after[..end];
        let ok = matches!(inner, "host" | "user" | "date" | "clipboard")
            || inner.strip_prefix("secret:").is_some_and(is_secret_name)
            || inner.strip_prefix("ask:").is_some_and(|l| !l.trim().is_empty());
        if !ok {
            return Err(format!("unknown placeholder {{{{{inner}}}}}"));
        }
        rest = &after[end + 2..];
    }
    Ok(())
}

/// A keychain entry name: letters, digits, `.`, `_`, `-`, `@`.
pub fn is_secret_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
}

/// `Mod+Mod+Key`: modifiers Ctrl, Alt (Option), Shift, Cmd (Meta, Super); a key that is one
/// character or a named key.
pub fn check_keys(k: &str) -> Result<(), String> {
    let parts: Vec<&str> = k.split('+').map(str::trim).collect();
    let (key, mods) = parts.split_last().ok_or("empty")?;
    if mods.is_empty() {
        return Err("needs a modifier (Ctrl, Alt, Shift or Cmd)".into());
    }
    for m in mods {
        if !matches!(m.to_ascii_lowercase().as_str(), "ctrl" | "control" | "alt" | "option" | "opt" | "shift" | "cmd" | "meta" | "super") {
            return Err(format!("unknown modifier {m:?}"));
        }
    }
    let named = key.len() > 1
        && (matches!(key.to_ascii_lowercase().as_str(), "enter" | "space" | "tab" | "escape" | "esc" | "backspace" | "up" | "down" | "left" | "right")
            || key.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n)));
    if key.chars().count() != 1 && !named {
        return Err(format!("unknown key {key:?}"));
    }
    Ok(())
}

impl Macros {
    fn fit(hosts: &[String], groups: &[String], alias: &str, host_groups: &[&str]) -> Option<Fit> {
        if hosts.is_empty() && groups.is_empty() {
            return Some(Fit::Everywhere);
        }
        if hosts.iter().any(|p| p == alias || glob::Pattern::new(p).is_ok_and(|p| p.matches(alias))) {
            return Some(Fit::Host);
        }
        if groups.iter().any(|g| host_groups.iter().any(|h| h.eq_ignore_ascii_case(g))) {
            return Some(Fit::Group);
        }
        None
    }

    /// The macros for a host, in file order: those whose scope fits, and those named in the
    /// host's `macros` setting; either way, only where the macro runs (`where`).
    pub fn macros_for(&self, alias: &str, host_groups: &[&str], named: &[String]) -> Vec<&Macro> {
        self.macros
            .iter()
            .filter(|m| m.place.is_none_or(|p| p.fits(alias)))
            .filter(|m| named.contains(&m.name) || Self::fit(&m.hosts, &m.groups, alias, host_groups).is_some())
            .collect()
    }

    /// The aliases for a host, one per word: the most specific scope wins, then file order.
    pub fn aliases_for(&self, alias: &str, host_groups: &[&str]) -> Vec<&Alias> {
        let mut best: Vec<(Fit, &Alias)> = Vec::new();
        for a in &self.aliases {
            let Some(fit) = Self::fit(&a.hosts, &a.groups, alias, host_groups) else { continue };
            match best.iter_mut().find(|(_, b)| b.name == a.name) {
                Some(slot) if fit > slot.0 => *slot = (fit, a),
                Some(_) => {}
                None => best.push((fit, a)),
            }
        }
        best.into_iter().map(|(_, a)| a).collect()
    }
}

// ---------- Files: one macro each, the aliases together (SKEIN-13) ----------

/// A macro file is a few hundred bytes; anything much larger is not one.
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_FILES: usize = 1000;

/// Writes and the split of `macros.toml` take this, so two never interleave.
static WRITE: Mutex<()> = Mutex::new(());

/// One file of `macros/`, for the editor: its macro, or why it was not read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroFile {
    /// The file name without `.toml`.
    pub file: String,
    #[serde(rename = "macro")]
    pub item: Option<Macro>,
    pub problem: Option<String>,
}

/// Where the macros and aliases are kept: `macros/` and `aliases.toml` in skein's config folder.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// `dir`: skein's config folder (the folder of hosts.toml).
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn macros_dir(&self) -> PathBuf {
        self.dir.join("macros")
    }

    pub fn aliases_path(&self) -> PathBuf {
        self.dir.join("aliases.toml")
    }

    /// The single file of before, split when found.
    pub fn legacy_path(&self) -> PathBuf {
        self.dir.join("macros.toml")
    }

    fn file_path(&self, file: &str) -> Result<PathBuf, String> {
        if !valid_file(file) {
            return Err(format!("{file:?} is not a macro file name"));
        }
        Ok(self.macros_dir().join(format!("{file}.toml")))
    }

    /// Every file of `macros/`, by file name: the order of the bar, the palette and the editor.
    pub fn files(&self) -> Vec<MacroFile> {
        let Ok(entries) = std::fs::read_dir(self.macros_dir()) else { return Vec::new() };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".toml")).map(str::to_string))
            .filter(|n| valid_file(n))
            .collect();
        names.sort();
        names.truncate(MAX_FILES);
        names
            .into_iter()
            .map(|file| {
                let read = self.file_path(&file).and_then(|p| read_small(&p)).and_then(|t| parse_macro(&t));
                match read {
                    Ok(m) => MacroFile { file, item: Some(m), problem: None },
                    Err(e) => MacroFile { file, item: None, problem: Some(e) },
                }
            })
            .collect()
    }

    /// The macros (one per name: the first file wins) and the aliases, with what was skipped.
    pub fn load(&self) -> Macros {
        let mut out = Macros::default();
        for f in self.files() {
            match f.item {
                Some(m) => match out.macros.iter().position(|o| o.name == m.name) {
                    Some(_) => out.warnings.push(format!("macros/{}.toml: a macro named {:?} is in another file too; the first is used", f.file, m.name)),
                    None => out.macros.push(m),
                },
                None => out.warnings.push(format!("macros/{}.toml: {}", f.file, f.problem.unwrap_or_default())),
            }
        }
        match std::fs::read_to_string(self.aliases_path()) {
            Ok(text) => match parse(&text) {
                Ok(m) => {
                    if !m.macros.is_empty() {
                        out.warnings.push("aliases.toml: [[macro]] tables go in macros/, one file each; these were skipped".into());
                    }
                    out.aliases = m.aliases;
                    out.warnings.extend(m.warnings.into_iter().map(|w| format!("aliases.toml: {w}")));
                }
                Err(e) => out.warnings.push(format!("aliases.toml: {e}")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => out.warnings.push(format!("aliases.toml: {e}")),
        }
        out
    }

    /// The file's text, as kept (Export).
    pub fn read(&self, file: &str) -> Result<String, String> {
        read_small(&self.file_path(file)?)
    }

    /// Writes a macro and returns its file. `old`: the file it was read from, kept while the
    /// name still gives it; renamed otherwise. Another file with the same name is refused.
    pub fn save(&self, old: Option<&str>, m: &Macro) -> Result<String, String> {
        check_macro(m)?;
        if let Some(o) = old {
            self.file_path(o)?;
        }
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let files = self.files();
        if files.iter().any(|f| Some(f.file.as_str()) != old && f.item.as_ref().is_some_and(|x| x.name == m.name)) {
            return Err(format!("a macro named {:?} exists already", m.name));
        }
        let base = slug(&m.name);
        let file = match old {
            Some(o) if o == base || o.strip_prefix(&base).and_then(|r| r.strip_prefix('-')).is_some_and(|n| n.parse::<u32>().is_ok()) => o.to_string(),
            _ => {
                let taken: HashSet<String> = files.iter().map(|f| f.file.clone()).filter(|f| Some(f.as_str()) != old).collect();
                unique(&base, &taken)
            }
        };
        let text = format_macro(m);
        if parse_macro(&text).as_ref() != Ok(m) {
            return Err("the macro would not read back as written".into());
        }
        crate::settings::write_private(&self.file_path(&file)?, &text)?;
        if let Some(o) = old.filter(|o| *o != file) {
            remove(&self.file_path(o)?)?;
        }
        Ok(file)
    }

    /// The starter macros already offered on this machine (SKEIN-38): `macros/.starter`, one name
    /// a line. A name in it is never added again, so a starter the user deleted stays deleted.
    pub fn starter_seen_path(&self) -> PathBuf {
        self.macros_dir().join(".starter")
    }

    /// Adds each macro of `set` (the starter macros, `starter()`) this machine has not been offered
    /// yet, unless a macro of its name is there already (the user's own, or one added by hand):
    /// one file each, never overwriting. Each is marked offered, added or not. Owner, 2026-12-15:
    /// the starter macros are there from the first run, not added by a button; a later release's
    /// new ones arrive once. Returns the names added.
    pub fn seed_starter(&self, set: &[Macro]) -> Result<Vec<String>, String> {
        let path = self.starter_seen_path();
        let mut seen: Vec<String> = match std::fs::read_to_string(&path) {
            Ok(t) => t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let fresh: Vec<&Macro> = set.iter().filter(|m| !seen.contains(&m.name)).collect();
        if fresh.is_empty() {
            return Ok(Vec::new());
        }
        std::fs::create_dir_all(self.macros_dir()).map_err(|e| e.to_string())?;
        let taken: HashSet<String> = self.files().into_iter().filter_map(|f| f.item.map(|m| m.name)).collect();
        let mut added = Vec::new();
        for m in fresh {
            if !taken.contains(&m.name) {
                self.save(None, m)?;
                added.push(m.name.clone());
            }
            seen.push(m.name.clone());
        }
        crate::settings::write_private(&path, &(seen.join("\n") + "\n"))?;
        Ok(added)
    }

    /// Removes a macro's file; one already gone is fine.
    pub fn delete(&self, file: &str) -> Result<(), String> {
        let path = self.file_path(file)?;
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        remove(&path)
    }

    /// Writes every alias to `aliases.toml` (none: the file goes).
    pub fn save_aliases(&self, aliases: &[Alias]) -> Result<(), String> {
        for (i, a) in aliases.iter().enumerate() {
            check_alias(a).map_err(|e| format!("alias {}: {e}", i + 1))?;
        }
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if aliases.is_empty() {
            return remove(&self.aliases_path());
        }
        #[derive(Serialize)]
        struct File<'a> {
            alias: &'a [Alias],
        }
        let text = toml::to_string(&File { alias: aliases }).map_err(|e| e.to_string())?;
        crate::settings::write_private(&self.aliases_path(), &text)
    }

    /// A folder of the list renamed (SKEIN-62): the macros and aliases for `old` are for `new`;
    /// for both when `keep` (the old name still takes hosts). The files stay as written but for
    /// their `groups`; one that does not read is left alone.
    pub fn rename_group(&self, old: &str, new: &str, keep: bool) -> Result<(), String> {
        fn change(groups: Option<&mut toml_edit::Item>, old: &str, new: &str, keep: bool) -> bool {
            let Some(list) = groups.and_then(|g| g.as_array_mut()) else { return false };
            let is = |v: &toml_edit::Value, name: &str| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(name));
            let Some(at) = list.iter().position(|v| is(v, old)) else { return false };
            if keep {
                if list.iter().any(|v| is(v, new)) {
                    return false;
                }
                list.push(new);
            } else {
                list.replace(at, new);
            }
            true
        }
        let files = self.files();
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        for f in files.iter().filter(|f| f.item.as_ref().is_some_and(|m| m.groups.iter().any(|g| g.eq_ignore_ascii_case(old)))) {
            let path = self.file_path(&f.file)?;
            let mut doc: toml_edit::DocumentMut = read_small(&path)?.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
            if change(doc.get_mut("groups"), old, new, keep) {
                crate::settings::write_private(&path, &doc.to_string())?;
            }
        }
        let path = self.aliases_path();
        let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
        let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else { return Ok(()) };
        let mut changed = false;
        if let Some(list) = doc.get_mut("alias").and_then(|a| a.as_array_of_tables_mut()) {
            for t in list.iter_mut() {
                changed |= change(t.get_mut("groups"), old, new, keep);
            }
        }
        if changed {
            crate::settings::write_private(&path, &doc.to_string())?;
        }
        Ok(())
    }

    /// Splits the old `macros.toml`, if there is one: each `[[macro]]` table into its own file in
    /// `macros/`, as written (one with a problem too, so nothing is lost; it is reported when
    /// read), its `[[alias]]` tables added to `aliases.toml`, and the file renamed
    /// `macros.toml.bak`. Nothing is written unless the whole file reads. Returns what was done.
    pub fn split_legacy(&self) -> Result<Option<String>, String> {
        let legacy = self.legacy_path();
        let _w = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let text = match std::fs::read_to_string(&legacy) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("macros.toml: {e}")),
        };
        let table: toml::Table = toml::from_str(&text).map_err(|e| format!("macros.toml was not split, it does not read: {e}"))?;
        let mut taken: HashSet<String> = self.files().into_iter().map(|f| f.file).collect();
        let mut writes: Vec<(PathBuf, String)> = Vec::new();
        let mut aliases: Vec<toml::Value> = Vec::new();
        let mut left: Vec<String> = Vec::new();
        for (key, value) in table {
            match (key.as_str(), value) {
                ("macro", toml::Value::Array(items)) => {
                    for item in items {
                        let toml::Value::Table(t) = item else {
                            left.push("a [[macro]] that is not a table".into());
                            continue;
                        };
                        let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("macro").to_string();
                        let file = unique(&slug(&name), &taken);
                        taken.insert(file.clone());
                        let text = match toml::Value::Table(t.clone()).try_into::<Macro>() {
                            Ok(m) => format_macro(&m),
                            Err(_) => toml::to_string(&t).map_err(|e| e.to_string())?,
                        };
                        writes.push((self.file_path(&file)?, text));
                    }
                }
                ("alias", toml::Value::Array(items)) => aliases.extend(items),
                (other, _) => left.push(format!("[{other}]")),
            }
        }
        let macros = writes.len();
        let alias_count = aliases.len();
        if !aliases.is_empty() {
            let mut t = toml::Table::new();
            t.insert("alias".into(), toml::Value::Array(aliases));
            let added = toml::to_string(&t).map_err(|e| e.to_string())?;
            let before = match std::fs::read_to_string(self.aliases_path()) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(format!("aliases.toml: {e}")),
            };
            let joined = if before.trim().is_empty() { added } else { format!("{}\n\n{added}", before.trim_end()) };
            writes.push((self.aliases_path(), joined));
        }
        let mut done: Vec<&Path> = Vec::new();
        for (path, text) in &writes {
            if let Err(e) = crate::settings::write_private(path, text) {
                // Undo the new macro files, so the next try does not make them twice.
                for p in done.into_iter().filter(|p| p.starts_with(self.macros_dir())) {
                    let _ = std::fs::remove_file(p);
                }
                return Err(format!("macros.toml was not split: {e}"));
            }
            done.push(path);
        }
        let bak = (1..)
            .map(|n| self.dir.join(if n == 1 { "macros.toml.bak".to_string() } else { format!("macros.toml.bak-{n}") }))
            .find(|p| !p.exists())
            .expect("a free name");
        std::fs::rename(&legacy, &bak).map_err(|e| format!("macros.toml: {e}"))?;
        let mut note = format!(
            "macros.toml was split: {macros} {} into macros/, {alias_count} {} into aliases.toml; the old file is {}",
            if macros == 1 { "macro" } else { "macros" },
            if alias_count == 1 { "alias" } else { "aliases" },
            bak.file_name().and_then(|n| n.to_str()).unwrap_or("macros.toml.bak"),
        );
        if !left.is_empty() {
            note.push_str(&format!(" (not moved, still there: {})", left.join(", ")));
        }
        Ok(Some(note))
    }
}

/// A macro file: the macro's fields at the top level, checked.
pub fn parse_macro(text: &str) -> Result<Macro, String> {
    let m: Macro = toml::from_str(text).map_err(|e| e.message().to_string())?;
    check_macro(&m)?;
    Ok(m)
}

/// A file to import: one macro (its fields at the top level), or `[[macro]]` tables (an old
/// `macros.toml`). Returns the macros and what was skipped.
pub fn parse_import(text: &str) -> Result<(Vec<Macro>, Vec<String>), String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.message().to_string())?;
    if table.contains_key("name") {
        return parse_macro(text).map(|m| (vec![m], Vec::new()));
    }
    let m = parse(text)?;
    let mut warnings = m.warnings;
    if !m.aliases.is_empty() {
        warnings.push(format!("{} aliases were not imported (Aliases, in the list)", m.aliases.len()));
    }
    if m.macros.is_empty() {
        return Err(warnings.first().cloned().unwrap_or_else(|| "no macro in that file".into()));
    }
    Ok((m.macros, warnings))
}

/// A macro as its file: the fields at the top level, one step per line.
pub fn format_macro(m: &Macro) -> String {
    use toml_edit::{value, Array, DocumentMut, InlineTable, Value};
    let strings = |v: &[String]| value(v.iter().map(String::as_str).collect::<Array>());
    let mut doc = DocumentMut::new();
    doc["name"] = value(m.name.as_str());
    if let Some(d) = &m.description {
        doc["description"] = value(d.as_str());
    }
    if let Some(k) = &m.keys {
        doc["keys"] = value(k.as_str());
    }
    if m.bar {
        doc["bar"] = value(true);
    }
    if let Some(i) = &m.icon {
        doc["icon"] = value(i.as_str());
    }
    if let Some(c) = &m.color {
        doc["color"] = value(c.as_str());
    }
    if !m.hosts.is_empty() {
        doc["hosts"] = strings(&m.hosts);
    }
    if !m.groups.is_empty() {
        doc["groups"] = strings(&m.groups);
    }
    if let Some(p) = m.place {
        doc["where"] = value(p.as_str());
    }
    let mut steps = Array::new();
    for s in &m.steps {
        let mut t = InlineTable::new();
        match s {
            Step::Send { send } => {
                t.insert("send", send.as_str().into());
            }
            Step::WaitFor { wait_for, timeout_s } => {
                t.insert("wait_for", wait_for.as_str().into());
                t.insert("timeout_s", Value::from(*timeout_s));
            }
            Step::Sleep { sleep } => {
                t.insert("sleep", Value::from(*sleep));
            }
        }
        let mut v = Value::InlineTable(t);
        v.decor_mut().set_prefix("\n  ");
        steps.push_formatted(v);
    }
    steps.set_trailing("\n");
    steps.set_trailing_comma(true);
    doc["steps"] = value(steps);
    doc.to_string()
}

/// A file name the store made or accepts: no folder, nothing hidden, so it can never name a path
/// outside `macros/`.
pub fn valid_file(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 128
        && !file.starts_with('.')
        && !file.chars().any(|c| matches!(c, '/' | '\\' | '\0' | ':'))
}

/// A file name from a macro's name: lower-case letters and digits, `-` for the rest.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    let out: String = out.chars().take(48).collect();
    let out = out.trim_end_matches('-');
    if out.is_empty() { "macro".to_string() } else { out.to_string() }
}

/// `base`, or `base-2`, `base-3`… when taken.
fn unique(base: &str, taken: &HashSet<String>) -> String {
    (1..)
        .map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") })
        .find(|f| !taken.contains(f))
        .expect("a free name")
}

fn read_small(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("too large to be a macro".into());
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

// ---------- Starter macros (SKEIN-35) ----------

/// Skein's starter macros, for every system: Docker, compose, disk, git, and for ssh sessions
/// systemd, the journal, ports, tmux, apt. `docs/macros/STARTER.md` has the list and why.
pub const STARTER: &str = include_str!("macros_starter.toml");
/// The ones for a Mac's own shells (brew, ports with lsof, the DNS cache): offered on macOS only.
pub const STARTER_MACOS: &str = include_str!("macros_starter_macos.toml");

/// The starter macros this system offers, in the files' order. Both files are checked by the
/// tests, so a macro that does not read never ships; one would be left out here, not shown.
pub fn starter() -> Vec<Macro> {
    let mut out = parse(STARTER).map(|m| m.macros).unwrap_or_default();
    if cfg!(target_os = "macos") {
        out.extend(parse(STARTER_MACOS).map(|m| m.macros).unwrap_or_default());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[[macro]]
name = "pg-activity"
keys = "Ctrl+Alt+P"
bar = true
hosts = ["prod-db-*"]
steps = [
  { send = "sudo -u postgres psql\r" },
  { wait_for = 'postgres=#', timeout_s = 5 },
  { send = "select pid, state, query from pg_stat_activity;\r" },
]

[[macro]]
name = "date"
steps = [{ send = "date\r" }, { sleep = 0.5 }]

[[macro]]
name = "sudo"
groups = ["prod"]
steps = [{ send = "sudo -i\r" }, { wait_for = 'password' }, { send = "{{secret:prod-sudo}}\r" }]

[[alias]]
name = "ll"
expansion = "ls -la"

[[alias]]
name = "logs"
expansion = "journalctl -fu {{1}}"

[[alias]]
name = "ll"
expansion = "ls -la --color"
groups = ["prod"]

[[alias]]
name = "ll"
expansion = "ls -l"
hosts = ["prod-db-1"]
"#;

    #[test]
    fn design_example_parses() {
        let m = parse(SAMPLE).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        assert_eq!(m.macros.len(), 3);
        let pg = &m.macros[0];
        assert_eq!(pg.steps[0], Step::Send { send: "sudo -u postgres psql\r".into() });
        assert_eq!(pg.steps[1], Step::WaitFor { wait_for: "postgres=#".into(), timeout_s: 5.0 });
        assert_eq!(m.macros[1].steps[1], Step::Sleep { sleep: 0.5 });
        assert_eq!(m.macros[2].steps[1], Step::WaitFor { wait_for: "password".into(), timeout_s: 10.0 });
        assert_eq!(m.aliases.len(), 4);
    }

    #[test]
    fn steps_serialise_for_the_ui_as_written() {
        let m = parse(SAMPLE).unwrap();
        let json = serde_json::to_value(&m.macros[0].steps).unwrap();
        assert_eq!(json[1], serde_json::json!({ "wait_for": "postgres=#", "timeout_s": 5.0 }));
    }

    #[test]
    fn scope() {
        let m = parse(SAMPLE).unwrap();
        let names = |v: Vec<&Macro>| v.into_iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(m.macros_for("prod-db-1", &["prod"], &[])), ["pg-activity", "date", "sudo"]);
        assert_eq!(names(m.macros_for("web-1", &[], &[])), ["date"]);
        assert_eq!(names(m.macros_for("web-1", &[], &["pg-activity".into()])), ["pg-activity", "date"]);
        assert_eq!(names(m.macros_for("web-1", &["PROD"], &[])), ["date", "sudo"], "groups ignore case");
    }

    #[test]
    fn where_a_macro_runs() {
        let m = parse(
            "[[macro]]\nname = \"any\"\nsteps = [{ send = \"a\" }]\n\
             [[macro]]\nname = \"ssh\"\nwhere = \"remote\"\nsteps = [{ send = \"b\" }]\n\
             [[macro]]\nname = \"here\"\nwhere = \"local\"\nsteps = [{ send = \"c\" }]\n\
             [[macro]]\nname = \"prod-ssh\"\nwhere = \"remote\"\ngroups = [\"prod\"]\nsteps = [{ send = \"d\" }]\n",
        )
        .unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let names = |v: Vec<&Macro>| v.into_iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(m.macros_for(LOCAL, &[], &[])), ["any", "here"]);
        assert_eq!(names(m.macros_for("web-1", &[], &[])), ["any", "ssh"]);
        assert_eq!(names(m.macros_for("db-1", &["prod"], &[])), ["any", "ssh", "prod-ssh"]);
        // A host's `macros` setting adds a macro, but never where it does not run.
        assert_eq!(names(m.macros_for(LOCAL, &[], &["ssh".into()])), ["any", "here"]);
        // `where` reads back as written; anything else is refused.
        let ssh = &m.macros[1];
        assert_eq!(parse_macro(&format_macro(ssh)).as_ref(), Ok(ssh));
        assert!(format_macro(ssh).contains("where = \"remote\""));
        assert!(parse("[[macro]]\nname = \"x\"\nwhere = \"mars\"\nsteps = [{ send = \"a\" }]\n").unwrap().macros.is_empty());
    }

    #[test]
    fn a_description_reads_back_and_is_one_line() {
        let text = "name = \"Tail\"\ndescription = \"Follow the app log\"\nsteps = [{ send = \"tail -f x\\r\" }]\n";
        let m = parse_macro(text).unwrap();
        assert_eq!(m.description.as_deref(), Some("Follow the app log"));
        let out = format_macro(&m);
        assert!(out.starts_with("name = \"Tail\"\ndescription = \"Follow the app log\"\n"), "{out}");
        assert_eq!(parse_macro(&out).as_ref(), Ok(&m));
        assert!(!format_macro(&Macro { description: None, ..m.clone() }).contains("description"));
        assert!(check_macro(&Macro { description: Some("two\nlines".into()), ..m.clone() }).is_err());
        assert!(check_macro(&Macro { description: Some("x".repeat(201)), ..m }).is_err());
    }

    #[test]
    fn icon_and_colour_read_back_and_are_checked() {
        let text = "name = \"Tail\"\nbar = true\nicon = \"scroll-text\"\ncolor = \"#6cc5ff\"\nsteps = [{ send = \"tail -f x\\r\" }]\n";
        let m = parse_macro(text).unwrap();
        assert_eq!(m.icon.as_deref(), Some("scroll-text"));
        assert_eq!(m.color.as_deref(), Some("#6cc5ff"));
        let out = format_macro(&m);
        assert!(out.contains("icon = \"scroll-text\"") && out.contains("color = \"#6cc5ff\""), "{out}");
        assert_eq!(parse_macro(&out).as_ref(), Ok(&m));
        // Without them, the file has neither key.
        let plain = Macro { icon: None, color: None, ..m.clone() };
        assert!(!format_macro(&plain).contains("icon") && !format_macro(&plain).contains("color"));
        // Bad values are refused, as for hosts.
        assert!(check_macro(&Macro { icon: Some("Bad Icon".into()), ..m.clone() }).is_err());
        assert!(check_macro(&Macro { color: Some("red".into()), ..m.clone() }).is_err());
    }

    #[test]
    fn starter_macros_read_and_stay_off_the_bar() {
        for (file, text, count) in [("macros_starter.toml", STARTER, 14), ("macros_starter_macos.toml", STARTER_MACOS, 3)] {
            let m = parse(text).unwrap();
            assert!(m.warnings.is_empty(), "{file}: {:?}", m.warnings);
            assert_eq!(m.macros.len(), count, "{file}");
            for x in &m.macros {
                check_macro(x).unwrap();
                assert!(!x.bar && x.keys.is_none(), "{}: no bar, no keys", x.name);
                assert!(x.hosts.is_empty() && x.groups.is_empty(), "{}", x.name);
                assert_eq!(parse_macro(&format_macro(x)).as_ref(), Ok(x), "{} reads back", x.name);
                // Nothing that removes or installs without asking first.
                let sent: String = x.steps.iter().filter_map(|s| if let Step::Send { send } = s { Some(send.as_str()) } else { None }).collect();
                assert!(!sent.contains(" -f\r") && !sent.contains(" -y") && !sent.contains("--force"), "{}", x.name);
            }
            if file.contains("macos") {
                assert!(m.macros.iter().all(|x| x.place == Some(Place::Local)), "Mac ones are for its own shells");
            }
        }
        let names: Vec<String> = starter().into_iter().map(|m| m.name).collect();
        assert_eq!(names.len(), if cfg!(target_os = "macos") { 17 } else { 14 });
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len(), "unique names");
    }

    #[test]
    fn most_specific_alias_wins() {
        let m = parse(SAMPLE).unwrap();
        let ll = |host: &str, groups: &[&str]| m.aliases_for(host, groups).iter().find(|a| a.name == "ll").unwrap().expansion.clone();
        assert_eq!(ll("web-1", &[]), "ls -la");
        assert_eq!(ll("prod-web", &["prod"]), "ls -la --color");
        assert_eq!(ll("prod-db-1", &["prod"]), "ls -l");
        assert_eq!(m.aliases_for("web-1", &[]).len(), 2);
    }

    #[test]
    fn problems_are_reported_and_skipped() {
        let text = r#"
[[macro]]
name = "no steps"
steps = []
[[macro]]
name = "bad placeholder"
steps = [{ send = "{{password}}" }]
[[macro]]
name = "bad keys"
keys = "P"
steps = [{ send = "x" }]
[[macro]]
name = "ok"
keys = "Cmd+Shift+F5"
steps = [{ send = "{{ask:Ticket}} {{host}}" }]
[[macro]]
name = "ok"
steps = [{ send = "y" }]
[[macro]]
name = "typo"
step = [{ send = "y" }]
[[alias]]
name = "two words"
expansion = "x"
[[alias]]
name = "\\x"
expansion = "x"
[[alias]]
name = "nl"
expansion = "a\nb"
"#;
        let m = parse(text).unwrap();
        assert_eq!(m.macros.len(), 1);
        assert_eq!(m.macros[0].name, "ok");
        assert!(m.aliases.is_empty());
        assert_eq!(m.warnings.len(), 8, "{:#?}", m.warnings);
        assert!(m.warnings.iter().any(|w| w.contains("defined twice")));
    }

    #[test]
    fn keys_and_secret_names() {
        assert!(check_keys("Ctrl+Alt+P").is_ok());
        assert!(check_keys("Alt+F12").is_ok());
        assert!(check_keys("Ctrl+F13").is_err());
        assert!(check_keys("Hyper+P").is_err());
        assert!(is_secret_name("prod-sudo"));
        assert!(!is_secret_name("prod sudo"));
        assert!(!is_secret_name(""));
    }

    #[test]
    fn missing_and_broken_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        assert_eq!(store.load(), Macros::default());
        std::fs::create_dir_all(store.macros_dir()).unwrap();
        std::fs::write(store.macros_dir().join("bad.toml"), "[[macro]\n").unwrap();
        std::fs::write(store.aliases_path(), "[[alias]\n").unwrap();
        let m = store.load();
        assert_eq!(m.warnings.len(), 2, "{:?}", m.warnings);
        assert!(m.warnings[0].starts_with("macros/bad.toml: "));
        assert!(m.warnings[1].starts_with("aliases.toml: "));
    }

    fn store() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        (tmp, store)
    }

    #[test]
    fn a_macro_file_reads_back_as_written() {
        for m in parse(SAMPLE).unwrap().macros {
            let text = format_macro(&m);
            assert_eq!(parse_macro(&text), Ok(m.clone()), "{text}");
        }
        let text = format_macro(&parse(SAMPLE).unwrap().macros[0]);
        assert!(text.starts_with("name = \"pg-activity\"\nkeys = \"Ctrl+Alt+P\"\nbar = true\nhosts = [\"prod-db-*\"]\nsteps = [\n  {"), "{text}");
        assert!(text.trim_end().ends_with(",\n]"), "one step per line: {text}");
    }

    #[test]
    fn file_names_come_from_the_name_and_never_name_a_path() {
        assert_eq!(slug("pg-activity"), "pg-activity");
        assert_eq!(slug("Restart  nginx (prod)!"), "restart-nginx-prod");
        assert_eq!(slug("日本"), "macro");
        assert_eq!(slug(&"a".repeat(80)).len(), 48);
        for ok in ["pg-activity", "My Macro", "a"] {
            assert!(valid_file(ok), "{ok}");
        }
        for bad in ["", "../x", "a/b", "a\\b", ".hidden", "c:x"] {
            assert!(!valid_file(bad), "{bad}");
        }
        let (_t, s) = store();
        assert!(s.delete("../hosts").is_err());
        assert!(s.read("a/b").is_err());
    }

    #[test]
    fn macros_toml_is_split_into_files_and_kept_as_bak() {
        let (_t, s) = store();
        let legacy = format!("{SAMPLE}\n[[macro]]\nname = \"pg activity\"\nstep = [{{ send = \"typo\" }}]\n");
        std::fs::write(s.legacy_path(), &legacy).unwrap();
        std::fs::write(s.aliases_path(), "[[alias]]\nname = \"k\"\nexpansion = \"kubectl\"\n").unwrap();
        let note = s.split_legacy().unwrap().unwrap();
        assert!(note.starts_with("macros.toml was split: 4 macros into macros/, 4 aliases into aliases.toml"), "{note}");
        assert!(!s.legacy_path().exists());
        assert_eq!(std::fs::read_to_string(s.dir.join("macros.toml.bak")).unwrap(), legacy);
        let files: Vec<String> = s.files().into_iter().map(|f| f.file).collect();
        assert_eq!(files, ["date", "pg-activity", "pg-activity-2", "sudo"]);
        // The broken table is moved as written and reported; the rest read as before.
        let m = s.load();
        assert_eq!(m.macros.len(), 3);
        assert_eq!(m.macros.iter().find(|x| x.name == "pg-activity"), parse(SAMPLE).unwrap().macros.first());
        assert_eq!(m.warnings.len(), 1, "{:?}", m.warnings);
        assert!(m.warnings[0].starts_with("macros/pg-activity-2.toml: "), "{:?}", m.warnings);
        assert!(std::fs::read_to_string(s.macros_dir().join("pg-activity-2.toml")).unwrap().contains("typo"));
        // The aliases already there stay first.
        assert_eq!(m.aliases.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["k", "ll", "logs", "ll", "ll"]);
        // Nothing more to do; a second old file later is split beside the first, its .bak kept apart.
        assert_eq!(s.split_legacy().unwrap(), None);
        std::fs::write(s.legacy_path(), "[[macro]]\nname = \"date\"\nsteps = [{ send = \"date -u\\r\" }]\n").unwrap();
        s.split_legacy().unwrap().unwrap();
        assert!(s.dir.join("macros.toml.bak-2").exists());
        assert!(s.load().warnings.iter().any(|w| w.contains("date-2.toml") && w.contains("another file")));
    }

    #[test]
    fn a_macros_toml_that_does_not_read_is_left_alone() {
        let (_t, s) = store();
        std::fs::write(s.legacy_path(), "[[macro]\n").unwrap();
        assert!(s.split_legacy().unwrap_err().contains("does not read"));
        assert!(s.legacy_path().exists());
        assert!(s.files().is_empty());
    }

    #[test]
    fn save_rename_and_delete() {
        let (_t, s) = store();
        let mut m = parse(SAMPLE).unwrap().macros.remove(0);
        let file = s.save(None, &m).unwrap();
        assert_eq!(file, "pg-activity");
        // Saved again under the same name: the same file.
        m.bar = false;
        assert_eq!(s.save(Some(&file), &m).unwrap(), "pg-activity");
        assert!(!s.read("pg-activity").unwrap().contains("bar"));
        // Renamed: a new file, the old one gone.
        m.name = "PG activity (prod)".into();
        let renamed = s.save(Some(&file), &m).unwrap();
        assert_eq!(renamed, "pg-activity-prod");
        assert_eq!(s.files().len(), 1);
        // Another macro may not take a name in use.
        let mut other = m.clone();
        other.steps = vec![Step::Sleep { sleep: 1.0 }];
        assert!(s.save(None, &other).unwrap_err().contains("exists already"));
        other.name = "pg activity prod".into();
        assert_eq!(s.save(None, &other).unwrap(), "pg-activity-prod-2");
        // A macro that does not check is not written.
        other.steps.clear();
        assert!(s.save(Some("pg-activity-prod-2"), &other).is_err());
        s.delete("pg-activity-prod-2").unwrap();
        s.delete("pg-activity-prod-2").unwrap();
        assert_eq!(s.load().macros, vec![m]);
    }

    #[test]
    fn aliases_are_saved_together_and_checked() {
        let (_t, s) = store();
        let aliases = parse(SAMPLE).unwrap().aliases;
        s.save_aliases(&aliases).unwrap();
        assert_eq!(s.load().aliases, aliases);
        let bad = vec![Alias { name: "two words".into(), expansion: "x".into(), hosts: vec![], groups: vec![] }];
        assert!(s.save_aliases(&bad).unwrap_err().starts_with("alias 1: "));
        s.save_aliases(&[]).unwrap();
        assert!(!s.aliases_path().exists());
    }

    #[test]
    fn import_takes_one_macro_or_an_old_file() {
        let one = format_macro(&parse(SAMPLE).unwrap().macros[1]);
        assert_eq!(parse_import(&one).unwrap().0.len(), 1);
        let (macros, warnings) = parse_import(SAMPLE).unwrap();
        assert_eq!(macros.len(), 3);
        assert_eq!(warnings, ["4 aliases were not imported (Aliases, in the list)"]);
        assert!(parse_import("x = 1").is_err());
        assert!(parse_import("name = \"no steps\"\nsteps = []").is_err());
    }

    #[test]
    fn the_starter_macros_arrive_once_and_a_deleted_one_stays_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        let set = parse(STARTER).unwrap().macros;
        assert!(set.len() >= 3);
        // The user already has a macro named as a starter: it is left as it is.
        let mut own = set[0].clone();
        own.steps = vec![Step::Send { send: "my own\r".into() }];
        store.save(None, &own).unwrap();

        let added = store.seed_starter(&set).unwrap();
        assert_eq!(added.len(), set.len() - 1, "{added:?}");
        assert!(!added.contains(&set[0].name));
        let names = |s: &Store| s.files().into_iter().filter_map(|f| f.item).collect::<Vec<_>>();
        let mine = names(&store).into_iter().find(|m| m.name == set[0].name).unwrap();
        assert_eq!(mine.steps, own.steps, "never overwritten");

        // A starter deleted does not come back on the next start.
        let gone = store.files().into_iter().find(|f| f.item.as_ref().is_some_and(|m| m.name == set[1].name)).unwrap();
        store.delete(&gone.file).unwrap();
        assert_eq!(store.seed_starter(&set).unwrap(), Vec::<String>::new());
        assert!(!names(&store).iter().any(|m| m.name == set[1].name));

        // A later release's new starter arrives once.
        let mut later = set.clone();
        let mut new = set[2].clone();
        new.name = "a-new-starter".into();
        later.push(new);
        assert_eq!(store.seed_starter(&later).unwrap(), vec!["a-new-starter".to_string()]);
        assert_eq!(store.seed_starter(&later).unwrap(), Vec::<String>::new());
        let seen = std::fs::read_to_string(store.starter_seen_path()).unwrap();
        assert!(seen.lines().any(|l| l == set[0].name) && seen.lines().any(|l| l == "a-new-starter"), "{seen}");
    }

    #[test]
    fn a_renamed_folder_keeps_its_macros_and_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        std::fs::create_dir_all(store.macros_dir()).unwrap();
        let file = store.macros_dir().join("a.toml");
        std::fs::write(&file, "# kept\nname = \"a\"\ngroups = [\"Lab\", \"x\"]\nsteps = [{ send = \"a\" }]\n").unwrap();
        std::fs::write(store.aliases_path(), "[[alias]]\nname = \"ll\"\nexpansion = \"ls -l\"\ngroups = [\"lab\"]\n").unwrap();
        store.rename_group("Lab", "Home", false).unwrap();
        let m = store.load();
        assert_eq!(m.macros[0].groups, ["Home", "x"]);
        assert_eq!(m.aliases[0].groups, ["Home"]);
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("# kept"));
        store.rename_group("Home", "Den", true).unwrap();
        assert_eq!(store.load().macros[0].groups, ["Home", "x", "Den"]);
    }
}
