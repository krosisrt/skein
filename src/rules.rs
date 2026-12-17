//! Highlight rule sets (DESIGN §7): the model, skein's built-in sets and the user's
//! `<config dir>/skein/highlight.toml`. Matching runs in the UI, on the rows in view, never on
//! the byte stream; this module only reads, checks and writes the sets.
//!
//! Patterns are JavaScript regexes (the UI compiles them, and its editor shows syntax errors);
//! here a rule is checked for its shape: a name, a pattern, valid colours, a valid trigger.
//!
//! A rule may also act when it matches (triggers, `docs/next/triggers.md`): an OS notification,
//! a sound, or one of the user's macros run in that tab. The matching and the actions are the
//! UI's; here the `trigger` table is read, checked and written inline, as `style`.
//!
//! A user set with the name of a built-in one replaces it ("copy and change"); deleting the
//! user's copy brings the built-in back.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BUILTIN: &str = include_str!("rules_builtin.toml");

/// The longest pattern accepted: a guard against pasted junk, not a limit anyone should meet.
const MAX_PATTERN: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub dim: bool,
}

impl Style {
    pub fn is_plain(&self) -> bool {
        *self == Style::default()
    }
}

/// What a rule does when it matches, besides its colours (triggers, docs/next/triggers.md).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Trigger {
    /// An OS notification (not for the tab being looked at).
    #[serde(skip_serializing_if = "is_false")]
    pub notify: bool,
    /// One of [`SOUNDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    /// A macro's name, run in the tab where the line showed (a secret in it asks every time).
    #[serde(rename = "macro", skip_serializing_if = "Option::is_none")]
    pub run_macro: Option<String>,
    /// The least time between two actions of this rule in one tab, 1 to 3600 s; unset: 30.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every_s: Option<u32>,
}

/// The sounds a trigger may play: Skein's own, played by the page (ui/src/lib/sound.ts).
pub const SOUNDS: &[&str] = &["chime", "ping", "alert"];

/// What a match colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Match,
    Line,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Style::is_plain")]
    pub style: Style,
    #[serde(default, skip_serializing_if = "is_default_scope")]
    pub scope: Scope,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// false: not applied while a full-screen app (`vim`, `less`, `htop`) has the screen.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub fullscreen: bool,
    /// What it does when it matches; a trigger never acts in a full-screen app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<Trigger>,
}

/// Where a set comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// skein's own, unchanged.
    Builtin,
    /// The user's copy of a built-in set: deleting it brings the built-in back.
    Changed,
    /// The user's own set.
    User,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RuleSet {
    pub name: String,
    pub origin: Origin,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rules {
    /// Built-in sets first (in their order), then the user's new ones in file order.
    pub sets: Vec<RuleSet>,
    /// Rules skipped and why, and a file that could not be read.
    pub warnings: Vec<String>,
}

impl Rules {
    pub fn get(&self, name: &str) -> Option<&RuleSet> {
        self.sets.iter().find(|s| s.name == name)
    }
}

/// `<config dir>/skein/highlight.toml`.
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("skein").join("highlight.toml"))
}

/// The built-in sets.
pub fn builtin() -> Vec<RuleSet> {
    let mut warnings = Vec::new();
    let sets = parse_sets(BUILTIN, Origin::Builtin, &mut warnings).expect("the built-in rule sets parse");
    debug_assert!(warnings.is_empty(), "{warnings:?}");
    sets
}

/// The built-in sets with the user's file over them. A file that does not parse is reported
/// and leaves the built-in sets alone.
pub fn load(path: &Path) -> Rules {
    let mut out = Rules { sets: builtin(), warnings: Vec::new() };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.warnings.push(format!("{}: {e}", path.display()));
            return out;
        }
    };
    match parse_sets(&text, Origin::User, &mut out.warnings) {
        Ok(user) => merge(&mut out.sets, user),
        Err(e) => out.warnings.push(format!("{}: {e}", path.display())),
    }
    out
}

fn merge(sets: &mut Vec<RuleSet>, user: Vec<RuleSet>) {
    for mut u in user {
        match sets.iter_mut().find(|s| s.name == u.name) {
            Some(s) => {
                u.origin = Origin::Changed;
                *s = u;
            }
            None => sets.push(u),
        }
    }
}

/// `[[set.<name>.rule]]` tables. A rule with a problem is skipped and reported; a file that is
/// not TOML, or not shaped as sets, is an error.
fn parse_sets(text: &str, origin: Origin, warnings: &mut Vec<String>) -> Result<Vec<RuleSet>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut sets = Vec::new();
    for (key, value) in table {
        if key != "set" {
            warnings.push(format!("unknown section [{key}]"));
            continue;
        }
        let toml::Value::Table(named) = value else { return Err("[set] must hold named sets".into()) };
        for (name, set) in named {
            if let Err(e) = check_set_name(&name) {
                warnings.push(format!("[set.{name}]: {e}"));
                continue;
            }
            let rules = match set {
                toml::Value::Table(mut t) => {
                    for other in t.keys().filter(|k| *k != "rule") {
                        warnings.push(format!("[set.{name}]: unknown key {other:?}"));
                    }
                    t.remove("rule").unwrap_or(toml::Value::Array(Vec::new()))
                }
                _ => return Err(format!("[set.{name}] must be a table")),
            };
            let toml::Value::Array(items) = rules else { return Err(format!("set.{name}.rule must be [[set.{name}.rule]] tables")) };
            let mut out = Vec::new();
            for (i, item) in items.into_iter().enumerate() {
                let at = format!("set.{name}, rule {}", i + 1);
                match item.try_into::<Rule>() {
                    Ok(r) => match check_rule(&r) {
                        Ok(()) => out.push(r),
                        Err(e) => warnings.push(format!("{at} ({}): {e}", r.name)),
                    },
                    Err(e) => warnings.push(format!("{at}: {}", e.message())),
                }
            }
            sets.push(RuleSet { name, origin, rules: out });
        }
    }
    Ok(sets)
}

/// A set name: letters, digits, `-` and `_` (it is a TOML key and a setting value).
pub fn check_set_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("a set name is letters, digits, - and _".into());
    }
    Ok(())
}

/// A rule's shape. The pattern's syntax is the UI's to check (JavaScript regex).
pub fn check_rule(r: &Rule) -> Result<(), String> {
    if r.name.trim().is_empty() {
        return Err("no name".into());
    }
    if r.pattern.is_empty() {
        return Err("no pattern".into());
    }
    if r.pattern.len() > MAX_PATTERN {
        return Err(format!("the pattern is longer than {MAX_PATTERN} characters"));
    }
    for (what, c) in [("fg", &r.style.fg), ("bg", &r.style.bg)] {
        let Some(c) = c else { continue };
        if !is_colour(c) {
            return Err(format!("{what} {c:?} is not a #rgb or #rrggbb colour or a palette name (red, bright_black…)"));
        }
    }
    if let Some(t) = &r.trigger {
        check_trigger(t)?;
    }
    Ok(())
}

/// A trigger does something, with a known sound, a named macro and a sane interval.
pub fn check_trigger(t: &Trigger) -> Result<(), String> {
    if !t.notify && t.sound.is_none() && t.run_macro.is_none() {
        return Err("the trigger does nothing: notify, a sound or a macro".into());
    }
    if let Some(s) = &t.sound {
        if !SOUNDS.contains(&s.as_str()) {
            return Err(format!("sound {s:?} is not one of {}", SOUNDS.join(", ")));
        }
    }
    if t.run_macro.as_ref().is_some_and(|m| m.trim().is_empty()) {
        return Err("the trigger's macro has no name".into());
    }
    if let Some(n) = t.every_s {
        if !(1..=3600).contains(&n) {
            return Err(format!("every_s = {n}: from 1 to 3600 seconds"));
        }
    }
    Ok(())
}

/// The terminal palette's slots a colour may name instead of `#rrggbb`: it then follows the
/// host's theme (theme-kit's scheme slots, layer 3, build on this).
pub const SLOTS: &[&str] = &[
    "foreground", "background", "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    "bright_black", "bright_red", "bright_green", "bright_yellow", "bright_blue", "bright_magenta", "bright_cyan", "bright_white",
];

fn is_colour(c: &str) -> bool {
    SLOTS.contains(&c) || c.strip_prefix('#').is_some_and(|h| (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Writes one set into the user's file (or, with `None`, removes it), keeping the rest of the
/// file, its comments included. Every rule must pass [`check_rule`].
pub fn save_set(path: &Path, name: &str, rules: Option<&[Rule]>) -> Result<(), String> {
    check_set_name(name)?;
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let sets = doc.as_table_mut().entry("set").or_insert(toml_edit::table());
    let sets = sets.as_table_mut().ok_or("[set] is not a table")?;
    sets.set_implicit(true);
    match rules {
        Some(rules) => {
            for r in rules {
                check_rule(r).map_err(|e| format!("rule {:?}: {e}", r.name))?;
            }
            sets.insert(name, rules_item(rules)?);
        }
        None => {
            sets.remove(name);
        }
    }
    if doc.get("set").and_then(|s| s.as_table()).is_some_and(|t| t.is_empty()) {
        doc.as_table_mut().remove("set");
    }
    let out = doc.to_string();
    if out.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    // The result must read back without a warning about the set just written.
    let mut warnings = Vec::new();
    parse_sets(&out, Origin::User, &mut warnings)?;
    if let Some(w) = warnings.iter().find(|w| w.starts_with(&format!("set.{name},"))) {
        return Err(w.clone());
    }
    crate::settings::write_private(path, &out)
}

/// `{ rule = [ {..}, .. ] }` as a table of `[[set.x.rule]]`, each style and trigger an inline
/// table.
fn rules_item(rules: &[Rule]) -> Result<toml_edit::Item, String> {
    #[derive(Serialize)]
    struct File<'a> {
        rule: &'a [Rule],
    }
    let text = toml::to_string(&File { rule: rules }).map_err(|e| e.to_string())?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut set = toml_edit::Table::new();
    let mut array = match doc.as_table_mut().remove("rule") {
        Some(toml_edit::Item::ArrayOfTables(a)) => a,
        // No rules: `rule = []`; the set stays, empty.
        None => toml_edit::ArrayOfTables::new(),
        Some(toml_edit::Item::Value(v)) if v.as_array().is_some_and(|a| a.is_empty()) => toml_edit::ArrayOfTables::new(),
        Some(_) => return Err("rules did not serialise as tables".into()),
    };
    for t in array.iter_mut() {
        for key in ["style", "trigger"] {
            if let Some(item) = t.remove(key) {
                if let Ok(v) = item.into_value() {
                    t.insert(key, toml_edit::Item::Value(v));
                }
            }
        }
    }
    set.insert("rule", toml_edit::Item::ArrayOfTables(array));
    Ok(toml_edit::Item::Table(set))
}

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_default_scope(s: &Scope) -> bool {
    *s == Scope::Match
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, pattern: &str) -> Rule {
        Rule {
            name: name.into(),
            pattern: pattern.into(),
            style: Style { fg: Some("#ff0000".into()), ..Style::default() },
            scope: Scope::Match,
            enabled: true,
            fullscreen: true,
            trigger: None,
        }
    }

    #[test]
    fn builtin_sets_are_the_designed_ones() {
        let names: Vec<_> = builtin().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["base", "syslog", "http", "kubernetes", "postgres"]);
        for s in builtin() {
            assert!(!s.rules.is_empty(), "{}", s.name);
            for r in &s.rules {
                check_rule(r).unwrap();
            }
        }
    }

    #[test]
    fn design_example_parses() {
        // DESIGN §7's example.
        let text = r##"
[[set.base.rule]]
name = "error"
pattern = '(?i)\b(error|fatal|panic|failed)\b'
style = { fg = "#ff6b6b", bold = true }
scope = "match"
[[set.base.rule]]
name = "ipv4"
pattern = '\b(?:\d{1,3}\.){3}\d{1,3}(?:/\d{1,2})?\b'
style = { fg = "#6cc5ff", underline = true }
"##;
        let mut w = Vec::new();
        let sets = parse_sets(text, Origin::User, &mut w).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(sets[0].rules.len(), 2);
        assert!(sets[0].rules[0].style.bold);
        assert!(sets[0].rules[1].style.underline);
        assert!(sets[0].rules[1].enabled && sets[0].rules[1].fullscreen);
    }

    #[test]
    fn a_bad_rule_is_skipped_and_reported() {
        let text = r##"
[[set.mine.rule]]
name = "ok"
pattern = 'x'
[[set.mine.rule]]
name = "bad colour"
pattern = 'y'
style = { fg = "purple" }
[[set.mine.rule]]
name = "typo"
patern = 'z'
"##;
        let mut w = Vec::new();
        let sets = parse_sets(text, Origin::User, &mut w).unwrap();
        assert_eq!(sets[0].rules.len(), 1);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].contains("not a #rgb"), "{w:?}");
        let ok = Rule { style: Style { fg: Some("bright_red".into()), bg: Some("#123".into()), ..Style::default() }, ..rule("x", "x") };
        check_rule(&ok).unwrap();
    }

    #[test]
    fn user_set_replaces_builtin_and_new_ones_follow() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        std::fs::write(&path, "[[set.base.rule]]\nname = \"only\"\npattern = 'x'\n[[set.mine.rule]]\nname = \"m\"\npattern = 'm'\n").unwrap();
        let r = load(&path);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let base = r.get("base").unwrap();
        assert_eq!(base.origin, Origin::Changed);
        assert_eq!(base.rules.len(), 1);
        assert_eq!(r.sets[0].name, "base", "a changed built-in keeps its place");
        assert_eq!(r.sets.last().unwrap().name, "mine");
        assert_eq!(r.get("mine").unwrap().origin, Origin::User);
    }

    #[test]
    fn a_broken_file_leaves_the_builtins() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        std::fs::write(&path, "[[set.base.rule]\n").unwrap();
        let r = load(&path);
        assert_eq!(r.sets, builtin());
        assert_eq!(r.warnings.len(), 1);
        assert_eq!(load(&tmp.path().join("missing.toml")).sets, builtin());
    }

    #[test]
    fn save_round_trips_and_keeps_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        std::fs::write(&path, "# my rules\n[[set.keep.rule]]\nname = \"k\"\npattern = 'k' # why\n").unwrap();
        let mut rules = vec![rule("one", r"\bone\b"), rule("two", "two")];
        rules[1].scope = Scope::Line;
        rules[1].fullscreen = false;
        save_set(&path, "base", Some(&rules)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my rules") && text.contains("# why"), "{text}");
        assert!(text.contains("[[set.base.rule]]"), "{text}");
        assert!(text.contains("style = {"), "styles stay inline: {text}");
        let r = load(&path);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(r.get("base").unwrap().rules, rules);
        assert_eq!(r.get("keep").unwrap().rules.len(), 1);

        // Removing the copy brings the built-in back; removing everything removes the file.
        save_set(&path, "base", None).unwrap();
        assert_eq!(load(&path).get("base").unwrap().origin, Origin::Builtin);
        save_set(&path, "keep", None).unwrap();
        assert!(!path.exists());
    }

    /// docs/next/triggers.md's examples: a style with a trigger, and a trigger alone.
    #[test]
    fn triggers_read_check_and_round_trip() {
        let text = r##"
[[set.ops.rule]]
name = "deploy done"
pattern = 'deployment "\S+" successfully rolled out'
style = { fg = "green" }
trigger = { notify = true, sound = "chime", every_s = 30 }

[[set.ops.rule]]
name = "sudo password"
pattern = '^\[sudo\] password for \S+:\s*$'
trigger = { macro = "sudo-pass" }
"##;
        let mut w = Vec::new();
        let sets = parse_sets(text, Origin::User, &mut w).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let rules = &sets[0].rules;
        assert_eq!(
            rules[0].trigger,
            Some(Trigger { notify: true, sound: Some("chime".into()), run_macro: None, every_s: Some(30) })
        );
        assert_eq!(rules[1].trigger.as_ref().and_then(|t| t.run_macro.as_deref()), Some("sudo-pass"));
        assert!(rules[1].style.is_plain());

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        std::fs::write(&path, "# mine\n").unwrap();
        save_set(&path, "ops", Some(rules)).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("# mine"), "{saved}");
        assert!(saved.contains("trigger = { notify = true, sound = \"chime\", every_s = 30 }"), "inline: {saved}");
        assert!(saved.contains("trigger = { macro = \"sudo-pass\" }"), "{saved}");
        let r = load(&path);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(&r.get("ops").unwrap().rules, rules);
    }

    #[test]
    fn a_bad_trigger_is_refused() {
        let with = |t: Trigger| Rule { trigger: Some(t), ..rule("x", "x") };
        let bad = [
            (Trigger::default(), "does nothing"),
            (Trigger { sound: Some("klaxon".into()), ..Trigger::default() }, "not one of chime"),
            (Trigger { run_macro: Some(" ".into()), ..Trigger::default() }, "no name"),
            (Trigger { notify: true, every_s: Some(0), ..Trigger::default() }, "from 1 to 3600"),
            (Trigger { notify: true, every_s: Some(3601), ..Trigger::default() }, "from 1 to 3600"),
        ];
        for (t, why) in bad {
            let e = check_rule(&with(t.clone())).unwrap_err();
            assert!(e.contains(why), "{t:?}: {e}");
        }
        check_rule(&with(Trigger { notify: true, every_s: Some(1), ..Trigger::default() })).unwrap();
        // An unknown key in a trigger skips the rule with a warning, as in a style.
        let mut w = Vec::new();
        let sets = parse_sets("[[set.a.rule]]\nname = \"n\"\npattern = 'p'\ntrigger = { notfy = true }\n", Origin::User, &mut w).unwrap();
        assert!(sets[0].rules.is_empty());
        assert_eq!(w.len(), 1, "{w:?}");
    }

    #[test]
    fn an_empty_set_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        save_set(&path, "mine", Some(&[])).unwrap();
        let r = load(&path);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(r.get("mine").map(|s| s.rules.len()), Some(0));
    }

    #[test]
    fn save_refuses_bad_input() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        assert!(save_set(&path, "bad name", Some(&[])).is_err());
        let mut r = rule("x", "x");
        r.style.bg = Some("#12".into());
        assert!(save_set(&path, "ok", Some(&[r])).is_err());
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("highlight.toml");
        save_set(&path, "mine", Some(&[rule("a", "a")])).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
