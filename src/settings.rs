//! skein's own per-host settings (DESIGN §6), next to the ssh config and never in it:
//! `<config dir>/skein/hosts.toml`.
//!
//! Layers, later wins: skein's built-in values, `[defaults]`, then each matching `[group.*]` in
//! file order, then `[host."alias"]`. A group matches a host by name pattern (`match`), by one
//! of the host's `tags`, or by having the same name as the host's group in the ssh config (a
//! `# ===== Bare hosts =====` section → `[group."Bare hosts"]`). Every resolved value says where
//! it came from, so the settings panel can show it and offer a reset.
//!
//! Writes go through `toml_edit`, so the user's comments and layout are kept.

use crate::sshconfig::{is_hex_colour, is_icon_name, GroupMeta};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The settings one layer may set. Unknown keys are kept in `other` and reported.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    /// M2's `"dark" | "light" | "night"`, replaced by `terminal` (theme-kit TK3). Still read, as
    /// the terminal colours it gave ([`Terminal::from_theme`]), with a warning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// The terminal's colours (theme-kit, TK3): `[defaults.terminal]`, `[group.x.terminal]`,
    /// `[host."a".terminal]`, merged slot by slot ([`Terminal::merge`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<Terminal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_sets: Option<Vec<String>>,
    /// false: the highlight rules' triggers (notify, sound, macro) do nothing here; the colours
    /// stay (docs/next/triggers.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triggers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_paste: Option<bool>,
    /// "manual" or "auto".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<String>,
    /// Seconds between keep-alive messages (`ServerAliveInterval`), unless `ssh_options` or the
    /// ssh config already set it. Unset: as the ssh config says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keepalive: Option<u32>,
    /// Sent after login, as a macro (M3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup: Option<Vec<String>>,
    /// Notices (SKEIN-27, docs/next/notices.md): when a background tab's command ends, "off",
    /// "badge" (a mark on the tab) or "notify" (the mark and an OS notification).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notices: Option<String>,
    /// Only commands that ran at least this many seconds get a notice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_after_s: Option<u32>,
    /// A running command silent this many seconds gets a "quiet" notice; 0: never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_quiet_s: Option<u32>,
    /// The prompt, for shells that do not report their commands (OSC 133): a JavaScript regex.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macros: Option<Vec<String>>,
    /// Passed as `-o Key=Value` when connecting; never written to the ssh config.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_options: Option<BTreeMap<String, String>>,
    /// Tags put a host into groups of the same name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// The keychain entry that answers this host's password or key passphrase prompt
    /// (DESIGN §8); only its name is stored here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login_secret: Option<String>,
    /// Where login prompts are answered: "terminal" (as plain ssh) or "dialog" (skein's own).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompts: Option<String>,
    /// Text another app sends with `skein run` (SKEIN-2) runs on this host without the
    /// confirmation sheet ("Don't ask again"). Read only from `[host."alias"]`: a group or
    /// `[defaults]` cannot give it to every host at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_without_asking: Option<bool>,
    /// The host list's look (owner, 2026-11-20): a Lucide icon by name (`server`, `database`),
    /// its colour, and the name's colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    /// How far the terminal's background leans towards the group's colour, 0 to 0.5 (theme-kit
    /// TK5; `[group.prod] terminal_tint = 0.08`): a production session looks different at a glance.
    /// The colour is the host's `tab_color`, else its config group's `#: group color=`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_tint: Option<f64>,
    /// A host to be careful on (SKEIN-44; `[group.prod] warn = true`): while one of its sessions
    /// has the keys, the title bar takes the group's colour (as `terminal_tint`'s) and names the
    /// group the value came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn: Option<bool>,
    /// The Files panel may offer to set up a shell that reports no folder (SKEIN-37: a few lines
    /// in ~/.bashrc or ~/.zshrc, asked first). Off by default (owner, 2026-12-15): on servers where
    /// such a change is not allowed it is never offered; on per group or host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_setup: Option<bool>,
    #[serde(flatten, skip_serializing)]
    pub other: BTreeMap<String, toml::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Group {
    /// Host name patterns (`prod-*`, `*.prod.example.net`).
    #[serde(rename = "match")]
    pub patterns: Vec<String>,
    /// The folder's own look in the host list (Folder Settings): its icon and colour, over the
    /// config heading's `#: group` line. Not `icon` and `tab_color`, which its hosts take.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_color: Option<String>,
    #[serde(flatten)]
    pub layer: Layer,
}

impl Group {
    /// The keys only a group has, beside [`Layer::KEYS`].
    const KEYS: &'static [&'static str] = &["folder_icon", "folder_color"];
}

/// A folder as the host list and Folder Settings show it: hosts.toml's `[group.<name>]` over the
/// config heading's `#: group` line (DESIGN §4a, §5).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderLook {
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub collapsed: bool,
    /// What the ssh config says, which a reset goes back to.
    pub config_icon: Option<String>,
    pub config_color: Option<String>,
    /// The `[group]` table its settings are written to: the folder's name, in the file's case.
    pub group: String,
    pub tint: Option<f64>,
    pub warn: bool,
}

/// A scheme slot of the terminal colours (theme-kit `ContentColors`).
pub const SLOTS: [&str; 3] = ["light", "dark", "fixed"];

/// The 16 colour names of a scheme, as theme-kit writes them.
pub const ANSI_NAMES: [&str; 16] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "bright_black", "bright_red",
    "bright_green", "bright_yellow", "bright_blue", "bright_magenta", "bright_cyan", "bright_white",
];

/// The terminal's colours in one layer (theme-kit DESIGN §4, `ContentColors`): which scheme each
/// slot uses, whether the slot follows the interface, and changes on top of a slot's scheme.
///
/// ```toml
/// [defaults.terminal]
/// follow = "interface"          # light / dark by the interface; "fixed": always `fixed`
/// dark = "graphite-dark"
/// light = "graphite-light"
/// min_contrast = 4.5
/// dim_inactive = 0.3            # a split pane without the focus fades this far; 0: off
/// [defaults.terminal.overrides.dark]
/// background = "#000000"
/// ansi = { black = "#121212" }
/// palette = { 208 = "#ff8700" }   # colours 16-255
/// ```
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_contrast: Option<f64>,
    /// "standard" (xterm's) or "generated" from the scheme (theme-kit T8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette_256: Option<String>,
    /// The terminal's opacity, 0-100 (theme-kit T10). None: the same as the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<u8>,
    /// How far a split pane without the focus fades towards its background, 0 (off) to 0.9
    /// (theme-kit TK5; as Ghostty's `unfocused-split-opacity`, iTerm2's dimming).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dim_inactive: Option<f64>,
    /// By slot: `light`, `dark`, `fixed`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Overrides>,
    #[serde(flatten, skip_serializing)]
    pub other: BTreeMap<String, toml::Value>,
}

/// Changes on top of a slot's scheme. Picking another scheme for the slot clears them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ansi: BTreeMap<String, String>,
    /// Colours 16-255 by number.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub palette: BTreeMap<String, String>,
    #[serde(flatten, skip_serializing)]
    pub other: BTreeMap<String, toml::Value>,
}

impl Overrides {
    /// `over`'s values on top of these.
    fn merge(&mut self, over: &Overrides) {
        for (mine, theirs) in [
            (&mut self.background, &over.background),
            (&mut self.foreground, &over.foreground),
            (&mut self.cursor, &over.cursor),
            (&mut self.selection, &over.selection),
        ] {
            if theirs.is_some() {
                mine.clone_from(theirs);
            }
        }
        self.ansi.extend(over.ansi.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.palette.extend(over.palette.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
}

impl Terminal {
    /// skein's own: Graphite, following the interface (theme-kit `SKEIN_CONTENT_DEFAULTS`).
    pub fn skein_default() -> Self {
        Terminal {
            follow: Some("interface".into()),
            light: Some("graphite-light".into()),
            dark: Some("graphite-dark".into()),
            fixed: Some("graphite-dark".into()),
            // The contrast guard, on by default (owner, 2026-12-12); 1 = off.
            min_contrast: Some(4.5),
            palette_256: Some("standard".into()),
            // Inactive splits fade by 30 % (theme-kit TK5, the proposal's value).
            dim_inactive: Some(0.3),
            ..Terminal::default()
        }
    }

    /// M2's `theme = "…"` as terminal colours (theme-kit `fromSkeinTheme`): one fixed scheme;
    /// `night` is Graphite Dark on black with a darker black. Unknown names give dark, as M2 did.
    pub fn from_theme(name: &str) -> Self {
        let mut t = Terminal { follow: Some("fixed".into()), ..Terminal::default() };
        match name {
            "light" => t.fixed = Some("graphite-light".into()),
            "night" => {
                t.fixed = Some("graphite-dark".into());
                let o = Overrides {
                    background: Some("#000000".into()),
                    ansi: BTreeMap::from([("black".to_string(), "#121212".to_string())]),
                    ..Overrides::default()
                };
                t.overrides.insert("fixed".into(), o);
            }
            _ => t.fixed = Some("graphite-dark".into()),
        }
        t
    }

    fn slot(&self, name: &str) -> &Option<String> {
        match name {
            "light" => &self.light,
            "dark" => &self.dark,
            _ => &self.fixed,
        }
    }

    fn slot_mut(&mut self, name: &str) -> &mut Option<String> {
        match name {
            "light" => &mut self.light,
            "dark" => &mut self.dark,
            _ => &mut self.fixed,
        }
    }

    /// A later layer on top of this one. A slot whose scheme the later layer names starts again
    /// from that layer's overrides (another scheme, so the changes made for the old one go); a
    /// layer that only changes a slot's colours adds to what is there.
    pub fn merge(&mut self, over: &Terminal) {
        for slot in SLOTS {
            if over.slot(slot).is_some() {
                self.slot_mut(slot).clone_from(over.slot(slot));
                match over.overrides.get(slot) {
                    Some(o) => self.overrides.insert(slot.to_string(), o.clone()),
                    None => self.overrides.remove(slot),
                };
            } else if let Some(o) = over.overrides.get(slot) {
                self.overrides.entry(slot.to_string()).or_default().merge(o);
            }
        }
        if over.follow.is_some() {
            self.follow.clone_from(&over.follow);
        }
        if over.min_contrast.is_some() {
            self.min_contrast = over.min_contrast;
        }
        if over.palette_256.is_some() {
            self.palette_256.clone_from(&over.palette_256);
        }
        if over.opacity.is_some() {
            self.opacity = over.opacity;
        }
        if over.dim_inactive.is_some() {
            self.dim_inactive = over.dim_inactive;
        }
    }

    /// What is wrong in this table, for the warnings list (nothing here is fatal).
    fn check(&self, at: &str, warnings: &mut Vec<String>) {
        let mut warn = |w: String| warnings.push(format!("[{at}.terminal]: {w}"));
        for k in self.other.keys() {
            warn(format!("unknown setting {k:?}"));
        }
        if let Some(f) = &self.follow {
            if f != "interface" && f != "fixed" {
                warn(format!("follow = {f:?}: \"interface\" or \"fixed\""));
            }
        }
        if let Some(p) = &self.palette_256 {
            if p != "standard" && p != "generated" {
                warn(format!("palette_256 = {p:?}: \"standard\" or \"generated\""));
            }
        }
        if let Some(o) = self.opacity {
            if o > 100 {
                warn(format!("opacity = {o}: from 0 to 100"));
            }
        }
        if let Some(m) = self.min_contrast {
            if !(1.0..=21.0).contains(&m) {
                warn(format!("min_contrast = {m}: from 1 (off) to 21"));
            }
        }
        if let Some(d) = self.dim_inactive {
            if !(0.0..=0.9).contains(&d) {
                warn(format!("dim_inactive = {d}: from 0 (off) to 0.9"));
            }
        }
        for (slot, o) in &self.overrides {
            if !SLOTS.contains(&slot.as_str()) {
                warn(format!("overrides.{slot}: the slots are light, dark and fixed"));
            }
            for k in o.other.keys() {
                warn(format!("overrides.{slot}: unknown setting {k:?}"));
            }
            let named = [("background", &o.background), ("foreground", &o.foreground), ("cursor", &o.cursor), ("selection", &o.selection)];
            for (k, v) in named.into_iter().filter_map(|(k, v)| v.as_ref().map(|v| (k.to_string(), v))) {
                if !is_hex(v) {
                    warn(format!("overrides.{slot}.{k} = {v:?} is not a #rrggbb colour"));
                }
            }
            for (k, v) in &o.ansi {
                if !ANSI_NAMES.contains(&k.as_str()) {
                    warn(format!("overrides.{slot}.ansi: unknown colour {k:?}"));
                } else if !is_hex(v) {
                    warn(format!("overrides.{slot}.ansi.{k} = {v:?} is not a #rrggbb colour"));
                }
            }
            for (k, v) in &o.palette {
                if !k.parse::<u8>().is_ok_and(|n| n >= 16) {
                    warn(format!("overrides.{slot}.palette: {k:?} is not a colour from 16 to 255"));
                } else if !is_hex(v) {
                    warn(format!("overrides.{slot}.palette.{k} = {v:?} is not a #rrggbb colour"));
                }
            }
        }
    }
}

/// `#rgb` or `#rrggbb`.
fn is_hex(v: &str) -> bool {
    let h = v.trim().strip_prefix('#').unwrap_or("");
    (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// App-wide switches (`[app]`).
    pub app: App,
    pub defaults: Layer,
    /// In file order.
    pub groups: Vec<(String, Group)>,
    pub hosts: BTreeMap<String, Layer>,
    /// Unknown keys and other things worth showing.
    pub warnings: Vec<String>,
}

/// App-wide switches, not per host.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct App {
    /// "Let skein add and edit hosts" in `~/.ssh/config` (D6, DESIGN §5). Off by default.
    pub ssh_config_writes: bool,
    /// The interface (theme-kit TK3): "system" (default), "light" or "dark".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    /// The accent colour, `#rrggbb` (default Slate, theme-kit `DEFAULT_ACCENT.skein`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// The window opacity, 0-100 in steps of 5 (theme-kit T10; default 30). 100 is opaque: no
    /// macOS material behind the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_opacity: Option<u8>,
    /// The text strength, 1 (softest) to 5 (strongest); default 3 (theme-kit T0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_strength: Option<u8>,
    /// The host list's Pinned section (theme-kit TK11, owner 2026-12-13): host aliases, in order.
    /// Shortcuts: each host stays in its group too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<String>,
    /// What the title bar shows beside the search field (SKEIN-44, SKEIN-65): "full" (default: the
    /// host and what needs you), "session" (the host only), "window" (the window's counts only) or
    /// "name" (the session's name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_bar: Option<String>,
    /// Where Download (and a double-click in the Files panel) saves (SKEIN-43): a folder's full
    /// path; none is the system's Downloads folder. "Download To…" still asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_dir: Option<String>,
    /// What a macro's button on the macro bar shows (SKEIN-39): "icon", "both" (icon and label,
    /// the default) or "label". A macro with no icon shows its label whatever this says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macro_bar: Option<String>,
    /// Look for a new version of Skein after launch and once a day (SKEIN-57, macOS; Settings ›
    /// General › Updates). On unless this says `false`: a hosts.toml from before it checks too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_updates: Option<bool>,
}

/// What `[app] macro_bar` may say (SKEIN-39).
pub const MACRO_BARS: [&str; 3] = ["icon", "both", "label"];

/// What `[app] title_bar` may say (SKEIN-44).
pub const TITLE_BARS: [&str; 4] = ["full", "session", "window", "name"];

/// The window opacity when `[app]` has none (theme-kit `DEFAULT_OPACITY`).
pub const DEFAULT_WINDOW_OPACITY: u8 = 30;

impl App {
    /// Whether the window is opaque (no material): the stored opacity is 100 or more.
    pub fn matte(&self) -> bool {
        self.window_opacity.unwrap_or(DEFAULT_WINDOW_OPACITY) >= 100
    }

    /// Whether the background update check may run (SKEIN-57): unless turned off.
    pub fn checks_updates(&self) -> bool {
        self.check_updates != Some(false)
    }
}

/// Where a resolved value came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Origin {
    Builtin,
    Defaults,
    Group { name: String },
    Host,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Resolved {
    pub key: String,
    pub value: serde_json::Value,
    pub origin: Origin,
}

/// `<config dir>/skein/hosts.toml`: `~/Library/Application Support` on macOS, `~/.config` on Linux.
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("skein").join("hosts.toml"))
}

/// skein's own values, under everything else.
pub fn builtin() -> Layer {
    Layer {
        terminal: Some(Terminal::skein_default()),
        font: Some("JetBrains Mono".into()),
        font_size: Some(13),
        highlight_sets: Some(vec!["base".into()]),
        triggers: Some(true),
        log: Some(true),
        confirm_paste: Some(true),
        reconnect: Some("manual".into()),
        prompts: Some("terminal".into()),
        // Notices (SKEIN-27; owner 2026-12-13: the badge everywhere, notifications when asked,
        // quiet off).
        notices: Some("badge".into()),
        notice_after_s: Some(15),
        notice_quiet_s: Some(0),
        folder_setup: Some(false),
        ..Layer::default()
    }
}

impl Settings {
    /// Whether `skein run` may run text on `alias` without asking: only the host's own table
    /// counts (see [`Layer::run_without_asking`]).
    pub fn runs_without_asking(&self, alias: &str) -> bool {
        self.hosts.get(alias).and_then(|h| h.run_without_asking) == Some(true)
    }

    /// Parses `hosts.toml`. Unknown keys are kept and reported, not fatal.
    pub fn parse(text: &str) -> Result<Self, String> {
        let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut s = Settings::default();
        for (key, value) in table {
            match key.as_str() {
                "defaults" => s.defaults = layer_from(value, "defaults", &mut s.warnings)?,
                "app" => s.app = value.try_into().map_err(|e: toml::de::Error| format!("[app]: {}", e.message()))?,
                "group" => {
                    let groups = value.as_table().ok_or("[group] must be a table of groups")?.clone();
                    for (name, g) in groups {
                        let group: Group = g.try_into().map_err(|e: toml::de::Error| format!("[group.{name}]: {e}"))?;
                        warn_other(&group.layer, &format!("group.{name}"), &mut s.warnings);
                        if let Some(i) = group.folder_icon.as_ref().filter(|i| !is_icon_name(i)) {
                            s.warnings.push(format!("[group.{name}]: folder_icon = {i:?} is not an icon's name"));
                        }
                        if let Some(c) = group.folder_color.as_ref().filter(|c| !is_hex_colour(c)) {
                            s.warnings.push(format!("[group.{name}]: folder_color = {c:?} is not a colour (#rrggbb)"));
                        }
                        s.groups.push((name, group));
                    }
                }
                "host" => {
                    let hosts = value.as_table().ok_or("[host] must be a table of hosts")?.clone();
                    for (alias, h) in hosts {
                        let layer = layer_from(h, &format!("host.\"{alias}\""), &mut s.warnings)?;
                        s.hosts.insert(alias, layer);
                    }
                }
                other => s.warnings.push(format!("unknown section [{other}]")),
            }
        }
        Ok(s)
    }

    /// Reads the file; a missing one is empty settings.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Self::parse(&t).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The look of every folder that has one, or settings: `headings` (the config's, under the
    /// folders' names), then hosts.toml's other groups.
    pub fn folder_looks(&self, headings: Vec<GroupMeta>) -> Vec<FolderLook> {
        let mut out: Vec<FolderLook> = Vec::new();
        for h in headings {
            let look = FolderLook {
                group: h.name.clone(),
                icon: h.icon.clone(),
                color: h.color.clone(),
                collapsed: h.collapsed,
                config_icon: h.icon,
                config_color: h.color,
                tint: self.defaults.terminal_tint,
                warn: self.defaults.warn == Some(true),
                name: h.name,
            };
            out.push(look);
        }
        // In file order: of two tables for one folder (they differ in case), the later wins.
        for (name, g) in &self.groups {
            if !out.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
                out.push(FolderLook {
                    name: name.clone(),
                    tint: self.defaults.terminal_tint,
                    warn: self.defaults.warn == Some(true),
                    ..FolderLook::default()
                });
            }
            for l in out.iter_mut().filter(|l| l.name.eq_ignore_ascii_case(name)) {
                l.group = name.clone();
                if let Some(i) = g.folder_icon.as_ref().filter(|i| is_icon_name(i)) {
                    l.icon = Some(i.clone());
                }
                if let Some(c) = g.folder_color.as_ref().filter(|c| is_hex_colour(c)) {
                    l.color = Some(c.clone());
                }
                l.tint = g.layer.terminal_tint.or(l.tint);
                l.warn = g.layer.warn.unwrap_or(l.warn);
            }
        }
        out
    }

    /// The groups that apply to a host, in file order.
    pub fn groups_for(&self, alias: &str, config_group: Option<&str>) -> Vec<&str> {
        self.groups_for_with(alias, config_group, &[])
    }

    /// As [`Self::groups_for`], with tags from elsewhere too (the config's `#:` line, §4a).
    pub fn groups_for_with(&self, alias: &str, config_group: Option<&str>, extra_tags: &[String]) -> Vec<&str> {
        let mut tags = self.hosts.get(alias).and_then(|h| h.tags.clone()).unwrap_or_default();
        tags.extend(extra_tags.iter().cloned());
        self.groups
            .iter()
            .filter(|(name, g)| {
                config_group.is_some_and(|cg| cg.eq_ignore_ascii_case(name))
                    || tags.iter().any(|t| t.eq_ignore_ascii_case(name))
                    || g.patterns.iter().any(|p| glob::Pattern::new(p).is_ok_and(|p| p.matches(alias)))
            })
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Every setting for `alias`, with its origin. `config_group` is the host's group in the
    /// ssh config (its section or file).
    pub fn resolve(&self, alias: &str, config_group: Option<&str>) -> Vec<Resolved> {
        self.resolve_with(alias, config_group, &[])
    }

    /// As [`Self::resolve`], with tags from the config's `#:` line (DESIGN §4a).
    pub fn resolve_with(&self, alias: &str, config_group: Option<&str>, extra_tags: &[String]) -> Vec<Resolved> {
        let mut layers: Vec<(&Layer, Origin)> = vec![(&self.defaults, Origin::Defaults)];
        for name in self.groups_for_with(alias, config_group, extra_tags) {
            if let Some((_, g)) = self.groups.iter().find(|(n, _)| n == name) {
                layers.push((&g.layer, Origin::Group { name: name.to_string() }));
            }
        }
        if let Some(h) = self.hosts.get(alias) {
            layers.push((h, Origin::Host));
        }
        resolve_layers(&layers)
    }

    /// skein's values and `[defaults]` only: what the Appearance settings show and change.
    pub fn resolve_defaults(&self) -> Vec<Resolved> {
        resolve_layers(&[(&self.defaults, Origin::Defaults)])
    }
}

/// The built-in layer, then `layers` in order. Every key but `terminal` is taken whole from the
/// last layer that sets it; `terminal` is merged ([`Terminal::merge`]), its origin the last layer
/// that changed it. A layer's old `theme` counts as the `terminal` it gave, unless it has one.
fn resolve_layers(layers: &[(&Layer, Origin)]) -> Vec<Resolved> {
    let builtin = builtin();
    let mut out: BTreeMap<String, Resolved> = BTreeMap::new();
    let mut terminal = Terminal::default();
    let mut terminal_origin = Origin::Builtin;
    for (layer, origin) in std::iter::once((&builtin, Origin::Builtin)).chain(layers.iter().map(|(l, o)| (*l, o.clone()))) {
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(layer) {
            for (key, value) in map {
                if key == "theme" || key == "terminal" {
                    continue;
                }
                out.insert(key.clone(), Resolved { key, value, origin: origin.clone() });
            }
        }
        let own = layer.terminal.clone().or_else(|| layer.theme.as_deref().map(Terminal::from_theme));
        if let Some(t) = own {
            terminal.merge(&t);
            terminal_origin = origin;
        }
    }
    let value = serde_json::to_value(&terminal).unwrap_or_default();
    out.insert("terminal".into(), Resolved { key: "terminal".into(), value, origin: terminal_origin });
    out.into_values().collect()
}

fn layer_from(value: toml::Value, at: &str, warnings: &mut Vec<String>) -> Result<Layer, String> {
    let layer: Layer = value.try_into().map_err(|e: toml::de::Error| format!("[{at}]: {e}"))?;
    warn_other(&layer, at, warnings);
    Ok(layer)
}

fn warn_other(layer: &Layer, at: &str, warnings: &mut Vec<String>) {
    for k in layer.other.keys() {
        warnings.push(format!("[{at}]: unknown setting {k:?}"));
    }
    if let Some(t) = &layer.terminal {
        t.check(at, warnings);
    }
    if let Some(n) = layer.notices.as_deref().filter(|n| !matches!(*n, "off" | "badge" | "notify")) {
        warnings.push(format!("[{at}]: notices = {n:?} is not off, badge or notify (the badge is used)"));
    }
    if let Some(p) = layer.prompt.as_deref().filter(|p| p.is_empty() || p.len() > 200) {
        warnings.push(format!("[{at}]: prompt = {p:?} must be a pattern of 1 to 200 characters (the built-in one is used)"));
    }
    if let Some(theme) = &layer.theme {
        let read = if layer.terminal.is_some() { "ignored: [terminal] is set" } else { "read as the same colours" };
        warnings.push(format!(
            "[{at}]: theme = {theme:?} is replaced by [{at}.terminal] ({read}); Settings › Appearance and Host settings write the new form"
        ));
    }
}

/// Sets (or, with `None`, removes) one setting of one host in the file, keeping its comments
/// and layout. Written to a temporary file, then renamed into place; mode 600.
pub fn set_host_value(path: &Path, alias: &str, key: &str, value: Option<&serde_json::Value>) -> Result<(), String> {
    set_value(path, Some(("host", alias)), key, value)
}

/// As [`set_host_value`], for `[group.name]` (the group of a config heading, or one of
/// hosts.toml's own): what every host of the group gets unless it says otherwise.
pub fn set_group_value(path: &Path, group: &str, key: &str, value: Option<&serde_json::Value>) -> Result<(), String> {
    match (key, value.map(|v| v.as_str().unwrap_or_default())) {
        ("folder_icon", Some(v)) if !is_icon_name(v) => return Err(format!("folder_icon {v:?}: not an icon's name")),
        ("folder_color", Some(v)) if !is_hex_colour(v) => return Err(format!("folder_color {v:?}: not a colour (#rrggbb)")),
        _ => {}
    }
    set_value(path, Some(("group", group)), key, value)
}

/// As [`set_host_value`], for `[defaults]`.
pub fn set_defaults_value(path: &Path, key: &str, value: Option<&serde_json::Value>) -> Result<(), String> {
    set_value(path, None, key, value)
}

/// The order `terminal`'s keys are written in: the choice, then the tweaks, then the overrides;
/// inside a slot's overrides, the four colours, then ansi and palette.
const TERMINAL_ORDER: &[&str] = &[
    "follow", "light", "dark", "fixed", "min_contrast", "palette_256", "opacity", "dim_inactive", "overrides",
    "background", "foreground", "cursor", "selection", "ansi", "palette",
];

/// A top-level table, created if missing. `[app]` and `[defaults]` read best at the top of a
/// hand-edited file, so a new one goes before every other table (`[defaults]` after `[app]`),
/// not at the end where toml_edit would append it. toml_edit writes tables in position order.
fn top_table<'a>(doc: &'a mut toml_edit::DocumentMut, key: &str) -> Result<&'a mut toml_edit::Table, String> {
    fn tables_mut(t: &mut toml_edit::Table, f: &mut dyn FnMut(&mut toml_edit::Table)) {
        f(t);
        for (_, item) in t.iter_mut() {
            match item {
                toml_edit::Item::Table(t) => tables_mut(t, f),
                toml_edit::Item::ArrayOfTables(a) => a.iter_mut().for_each(|t| tables_mut(t, f)),
                _ => {}
            }
        }
    }
    if !doc.contains_key(key) {
        let mut table = toml_edit::Table::new();
        if key == "app" || key == "defaults" {
            // The first position among the tables that should come after this one.
            let mut first: Option<isize> = None;
            for (k, item) in doc.as_table_mut().iter_mut() {
                let after = k.get() != "app";
                if let (true, Some(t)) = (after, item.as_table_mut()) {
                    tables_mut(t, &mut |t| {
                        if let Some(p) = t.position() {
                            first = Some(first.map_or(p, |f| f.min(p)));
                        }
                    });
                }
            }
            if let Some(at) = first {
                // Becoming the first table: a comment above the old first one is the file's
                // header (with no values above the tables), so it stays at the top.
                let mut lowest = at;
                let has_values = doc.as_table().iter().any(|(_, i)| i.is_value());
                for (_, item) in doc.as_table_mut().iter_mut() {
                    if let Some(t) = item.as_table_mut() {
                        tables_mut(t, &mut |t| lowest = lowest.min(t.position().unwrap_or(at)));
                    }
                }
                let mut header = None;
                for (_, item) in doc.as_table_mut().iter_mut() {
                    if let Some(t) = item.as_table_mut() {
                        tables_mut(t, &mut |t| {
                            if let Some(p) = t.position().filter(|p| *p >= at) {
                                if p == at && at == lowest && !has_values && header.is_none() {
                                    header = t.decor().prefix().cloned();
                                    t.decor_mut().set_prefix("\n");
                                }
                                t.set_position(Some(p + 1));
                            }
                        });
                    }
                }
                table.set_position(Some(at));
                // In the document's own prefix: printed even when the new table is implicit
                // (`[defaults]` holding only `[defaults.terminal]`).
                if let Some(h) = header {
                    doc.decor_mut().set_prefix(h);
                }
            }
        }
        doc.as_table_mut().insert(key, toml_edit::Item::Table(table));
    }
    doc.as_table_mut()
        .get_mut(key)
        .and_then(|t| t.as_table_mut())
        .ok_or_else(|| format!("[{key}] is not a table"))
}

/// A setting as written: `terminal` as tables (`[….terminal]`, `[….terminal.overrides.dark]`),
/// the rest as values. An empty `terminal` (or empty overrides) is no setting.
fn to_item(key: &str, v: &serde_json::Value) -> Result<Option<toml_edit::Item>, String> {
    fn tables(v: &serde_json::Value, depth: u8) -> Result<Option<toml_edit::Item>, String> {
        match v {
            serde_json::Value::Object(map) if depth > 0 => {
                let mut t = toml_edit::Table::new();
                // No empty `[….overrides]` header above `[….overrides.dark]`.
                t.set_implicit(true);
                // Reading order (`follow` before `fixed`), not the map's alphabetical one;
                // unknown keys keep theirs, after the known ones.
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(k, _)| TERMINAL_ORDER.iter().position(|o| o == k).unwrap_or(usize::MAX));
                for (k, v) in entries {
                    if let Some(item) = tables(v, depth - 1)? {
                        t.insert(k, item);
                    }
                }
                Ok((!t.is_empty()).then_some(toml_edit::Item::Table(t)))
            }
            serde_json::Value::Object(map) if map.is_empty() => Ok(None),
            _ => Ok(Some(toml_edit::Item::Value(to_toml_edit(v)?))),
        }
    }
    if key == "terminal" {
        // terminal › overrides › slot are tables; a slot's ansi and palette stay inline.
        tables(v, 3)
    } else {
        Ok(Some(toml_edit::Item::Value(to_toml_edit(v)?)))
    }
}

/// Sets (or removes) one key of `[host."alias"]` or `[group.name]` (`at`: the table and the
/// name), or of `[defaults]` when `at` is None.
fn set_value(path: &Path, at: Option<(&str, &str)>, key: &str, value: Option<&serde_json::Value>) -> Result<(), String> {
    let of_group = matches!(at, Some(("group", _))) && Group::KEYS.contains(&key);
    if !Layer::KEYS.contains(&key) && !of_group {
        return Err(format!("unknown setting {key:?}"));
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let item = match value {
        Some(v) => to_item(key, v)?,
        None => None,
    };
    let (outer, parent) = match at {
        Some((table, name)) => (table, Some(name)),
        None => ("defaults", None),
    };
    let top = top_table(&mut doc, outer)?;
    match parent {
        Some(alias) => {
            top.set_implicit(true);
            match item {
                Some(item) => {
                    let host = top.entry(alias).or_insert(toml_edit::table());
                    let host = host.as_table_mut().ok_or("the host entry is not a table")?;
                    // A host with only `[host.x.terminal]` needs no empty `[host.x]` above it.
                    host.set_implicit(true);
                    host.insert(key, item);
                }
                None => {
                    let emptied = match top.get_mut(alias).and_then(|h| h.as_table_mut()) {
                        Some(host) => {
                            host.remove(key);
                            host.is_empty()
                        }
                        None => false,
                    };
                    if emptied {
                        top.remove(alias);
                    }
                }
            }
        }
        None => match item {
            Some(item) => {
                top.set_implicit(true);
                top.insert(key, item);
            }
            None => {
                top.remove(key);
            }
        },
    }
    if doc.get(outer).and_then(|h| h.as_table()).is_some_and(|t| t.is_empty()) {
        doc.as_table_mut().remove(outer);
    }
    let out = doc.to_string();
    // Nothing left (found on the Mac: a 0-byte file after resetting everything): no file.
    if out.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    // The result must still read back.
    Settings::parse(&out)?;
    write_private(path, &out)
}

/// Sets one `[app]` switch, keeping the rest of the file.
pub fn set_app_flag(path: &Path, key: &str, value: bool) -> Result<(), String> {
    if key != "ssh_config_writes" {
        return Err(format!("unknown app setting {key:?}"));
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let app = top_table(&mut doc, "app")?;
    if value {
        app.insert(key, toml_edit::value(true));
    } else {
        app.remove(key);
    }
    if app.is_empty() {
        doc.as_table_mut().remove("app");
    }
    let out = doc.to_string();
    if out.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    Settings::parse(&out)?;
    write_private(path, &out)
}

/// How many hosts the Pinned section keeps.
pub const MAX_PINNED: usize = 100;

/// Writes the Pinned section's aliases (`[app] pinned`, in order; none removes the key). An
/// alias is checked as a typed target is: not empty, no whitespace, no leading dash.
pub fn set_pinned(path: &Path, aliases: &[String]) -> Result<(), String> {
    if aliases.len() > MAX_PINNED {
        return Err(format!("at most {MAX_PINNED} pinned hosts"));
    }
    for a in aliases {
        if a.is_empty() || a.chars().any(char::is_whitespace) || a.starts_with('-') {
            return Err(format!("pinned host {a:?} is not an alias"));
        }
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let app = top_table(&mut doc, "app")?;
    if aliases.is_empty() {
        app.remove("pinned");
    } else {
        let mut list = toml_edit::Array::new();
        for a in aliases {
            list.push(a.as_str());
        }
        app.insert("pinned", toml_edit::value(list));
    }
    if app.is_empty() {
        doc.as_table_mut().remove("app");
    }
    let out = doc.to_string();
    if out.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    Settings::parse(&out)?;
    write_private(path, &out)
}

/// A host renamed in Skein, or a rename in the config confirmed (SKEIN-40, decision 4): its
/// `[host."old"]` table becomes `[host."new"]` (unless the new name has one already) and its
/// pin follows. Comments and order stay; a file without either is left as it is.
pub fn rename_host(path: &Path, old: &str, new: &str) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut changed = false;
    if let Some(hosts) = doc.get_mut("host").and_then(|h| h.as_table_mut()) {
        if hosts.contains_key(old) && !hosts.contains_key(new) {
            if let Some(item) = hosts.remove(old) {
                hosts.insert(new, item);
                changed = true;
            }
        }
    }
    if let Some(list) = doc.get_mut("app").and_then(|a| a.get_mut("pinned")).and_then(|p| p.as_array_mut()) {
        let at: Vec<usize> = list.iter().enumerate().filter(|(_, v)| v.as_str() == Some(old)).map(|(i, _)| i).collect();
        for i in at {
            list.replace(i, new);
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    let out = doc.to_string();
    Settings::parse(&out)?;
    write_private(path, &out)
}

/// A folder of the list renamed (SKEIN-62): its `[group.<name>]` settings go with it, unless the
/// new name has its own. When the group also takes hosts another way (its `match` patterns, a
/// host's tag: `tagged`, from the ssh config's), it stays for them and the new name gets a copy
/// without the patterns. Returns whether the old name is still in use that way.
pub fn rename_group(path: &Path, old: &str, new: &str, tagged: bool) -> Result<bool, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(tagged),
        Err(e) => return Err(e.to_string()),
    };
    let s = Settings::parse(&text)?;
    let patterns = s.groups.iter().any(|(n, g)| n.eq_ignore_ascii_case(old) && !g.patterns.is_empty());
    let tagged = tagged || s.hosts.values().any(|h| h.tags.iter().flatten().any(|t| t.eq_ignore_ascii_case(old)));
    let shared = patterns || tagged;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let Some(groups) = doc.get_mut("group").and_then(|g| g.as_table_mut()) else { return Ok(shared) };
    let key = |groups: &toml_edit::Table, name: &str| groups.iter().map(|(k, _)| k.to_string()).find(|k| k.eq_ignore_ascii_case(name));
    let Some(from) = key(groups, old) else { return Ok(shared) };
    // The new name has settings of its own, or only its case changes while the group stays: a second
    // group of that name would apply twice.
    if key(groups, new).is_some_and(|k| k != from || shared) {
        return Ok(shared);
    }
    let mut item = if shared { groups.get(&from).cloned() } else { groups.remove(&from) }.expect("found above");
    if shared {
        if let Some(t) = item.as_table_like_mut() {
            t.remove("match");
        }
        // The comment above the group stays with the group.
        if let Some(t) = item.as_table_mut() {
            t.decor_mut().set_prefix("\n");
        }
    }
    // The table keeps its position in the file: of two groups of one host, the later one wins.
    groups.insert(new, item);
    let out = doc.to_string();
    Settings::parse(&out)?;
    write_private(path, &out)?;
    Ok(shared)
}

/// Sets (or, with `None`, removes) one `[app]` setting: `appearance`, `accent`, `window_opacity`
/// (0-100 in steps of 5), `text_strength` (1-5), `title_bar` (`TITLE_BARS`), `download_dir` (an
/// absolute path) or `macro_bar` (`MACRO_BARS`). The two numbers are written as integers.
pub fn set_app_value(path: &Path, key: &str, value: Option<&str>) -> Result<(), String> {
    let mut number = None;
    // `check_updates` is on unless it says false (SKEIN-57): "false" writes it, "true" or none
    // removes it.
    let value = if key == "check_updates" {
        match value {
            Some("false") => Some("false"),
            None | Some("true") => None,
            Some(v) => return Err(format!("check_updates {v:?}: true or false")),
        }
    } else {
        value
    };
    match (key, value) {
        ("window_opacity", Some(v)) => match v.parse::<u8>() {
            Ok(n) if n <= 100 && n % 5 == 0 => number = Some(i64::from(n)),
            _ => return Err(format!("window_opacity {v:?}: 0 to 100 in steps of 5")),
        },
        ("text_strength", Some(v)) => match v.parse::<u8>() {
            Ok(n) if (1..=5).contains(&n) => number = Some(i64::from(n)),
            _ => return Err(format!("text_strength {v:?}: 1 to 5")),
        },
        ("window_opacity" | "text_strength", None) => {}
        ("appearance", Some(v)) if !["system", "light", "dark"].contains(&v) => {
            return Err(format!("appearance {v:?}: system, light or dark"))
        }
        ("accent", Some(v)) if !is_hex(v) => return Err(format!("accent {v:?} is not a #rrggbb colour")),
        ("title_bar", Some(v)) if !TITLE_BARS.contains(&v) => {
            return Err(format!("title_bar {v:?}: full, session, window or name"))
        }
        ("download_dir", Some(v)) if !Path::new(v).is_absolute() || v.chars().any(char::is_control) => {
            return Err(format!("download_dir {v:?} is not a folder's full path"))
        }
        ("macro_bar", Some(v)) if !MACRO_BARS.contains(&v) => return Err(format!("macro_bar {v:?}: icon, both or label")),
        ("appearance" | "accent" | "title_bar" | "download_dir" | "macro_bar" | "check_updates", _) => {}
        _ => return Err(format!("unknown app setting {key:?}")),
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let app = top_table(&mut doc, "app")?;
    match (value, number) {
        (Some(_), _) if key == "check_updates" => {
            app.insert(key, toml_edit::value(false));
        }
        (Some(_), Some(n)) => {
            app.insert(key, toml_edit::value(n));
        }
        (Some(v), None) => {
            app.insert(key, toml_edit::value(v));
        }
        (None, _) => {
            app.remove(key);
        }
    }
    if app.is_empty() {
        doc.as_table_mut().remove("app");
    }
    let out = doc.to_string();
    if out.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    Settings::parse(&out)?;
    write_private(path, &out)
}

impl Layer {
    /// The settings a layer may hold, as written in `hosts.toml`.
    pub const KEYS: &'static [&'static str] = &[
        "theme",
        "terminal",
        "font",
        "font_size",
        "tab_color",
        "highlight_sets",
        "triggers",
        "log",
        "confirm_paste",
        "reconnect",
        "keepalive",
        "startup",
        "notices",
        "notice_after_s",
        "notice_quiet_s",
        "prompt",
        "macros",
        "ssh_options",
        "tags",
        "login_secret",
        "prompts",
        "run_without_asking",
        "icon",
        "icon_color",
        "text_color",
        "terminal_tint",
        "warn",
        "folder_setup",
    ];
}

fn to_toml_edit(v: &serde_json::Value) -> Result<toml_edit::Value, String> {
    use serde_json::Value as J;
    Ok(match v {
        J::Bool(b) => (*b).into(),
        J::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64().ok_or("not a number")?.into(),
        },
        J::String(s) => s.as_str().into(),
        J::Array(items) => {
            let mut a = toml_edit::Array::new();
            for i in items {
                a.push(to_toml_edit(i)?);
            }
            toml_edit::Value::Array(a)
        }
        J::Object(map) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, v) in map {
                t.insert(k.as_str(), to_toml_edit(v)?);
            }
            toml_edit::Value::InlineTable(t)
        }
        J::Null => return Err("null is not a setting".into()),
    })
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("settings")));
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_resolve_by_layer_and_bad_values_are_said() {
        let text = "[defaults]\nnotices = \"notify\"\n[host.\"build\"]\nnotice_after_s = 60\nnotice_quiet_s = 120\nprompt = '❯ $'\n[host.\"odd\"]\nnotices = \"loud\"\nprompt = ''\n";
        let s = Settings::parse(text).unwrap();
        let get = |r: &[Resolved], k: &str| r.iter().find(|x| x.key == k).map(|x| x.value.clone());
        let plain = s.resolve("other", None);
        assert_eq!(get(&plain, "notices"), Some(serde_json::json!("notify")));
        assert_eq!(get(&plain, "notice_after_s"), Some(serde_json::json!(15)));
        assert_eq!(get(&plain, "notice_quiet_s"), Some(serde_json::json!(0)));
        let build = s.resolve("build", None);
        assert_eq!(get(&build, "notice_after_s"), Some(serde_json::json!(60)));
        assert_eq!(get(&build, "prompt"), Some(serde_json::json!("❯ $")));
        assert!(s.warnings.iter().any(|w| w.contains("notices = \"loud\"")), "{:?}", s.warnings);
        assert!(s.warnings.iter().any(|w| w.contains("prompt = \"\"")), "{:?}", s.warnings);
        assert!(!s.warnings.iter().any(|w| w.contains("unknown setting")), "{:?}", s.warnings);
    }

    #[test]
    fn run_without_asking_only_from_the_host_table() {
        let s = Settings::parse(
            "[defaults]\nrun_without_asking = true\n[group.lab]\nrun_without_asking = true\n[host.\"a\"]\nrun_without_asking = true\n[host.\"b\"]\nlog = false\n",
        )
        .unwrap();
        assert!(s.runs_without_asking("a"));
        assert!(!s.runs_without_asking("b"));
        assert!(!s.runs_without_asking("unknown"));
    }
    use serde_json::json;

    /// DESIGN §6's example.
    const SAMPLE: &str = r##"
# my settings
[defaults]
font = "JetBrains Mono"
font_size = 13
highlight_sets = ["base"]
log = true

[defaults.terminal]
follow = "fixed"
fixed = "graphite-dark"

[defaults.terminal.overrides.fixed]   # night: black on black
background = "#000000"
ansi = { black = "#121212" }

[group.prod]                # hosts tagged prod, or matched below
match = ["prod-*", "*.prod.example.net"]
tab_color = "#d9534f"
confirm_paste = true
highlight_sets = ["base", "prod"]

[group."Bare hosts"]
font_size = 12

[host."prod-db-1"]
startup = ["sudo -i", "cd /var/log/postgresql"]   # sent after login, as a macro
macros = ["pg-activity"]
reconnect = "auto"
ssh_options = { ServerAliveInterval = "15" }      # passed as -o, never written to ssh config

[host.gpu1]
tags = ["prod"]
font_size = 15
"##;

    fn get<'a>(r: &'a [Resolved], key: &str) -> &'a Resolved {
        r.iter().find(|x| x.key == key).unwrap()
    }

    #[test]
    fn layers_with_origins() {
        let s = Settings::parse(SAMPLE).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let r = s.resolve("prod-db-1", None);
        assert_eq!(get(&r, "terminal").value["overrides"]["fixed"]["background"], json!("#000000"));
        assert_eq!(get(&r, "terminal").origin, Origin::Defaults);
        assert!(r.iter().all(|x| x.key != "theme"));
        assert_eq!(get(&r, "tab_color").origin, Origin::Group { name: "prod".into() });
        assert_eq!(get(&r, "highlight_sets").value, json!(["base", "prod"]));
        assert_eq!(get(&r, "reconnect").value, json!("auto"));
        assert_eq!(get(&r, "reconnect").origin, Origin::Host);
        assert_eq!(get(&r, "ssh_options").value, json!({"ServerAliveInterval": "15"}));
        assert_eq!(get(&r, "confirm_paste").origin, Origin::Group { name: "prod".into() });

        // Not in any group: built-in and defaults only.
        let r = s.resolve("dev-box", None);
        assert_eq!(get(&r, "reconnect").origin, Origin::Builtin);
        assert!(r.iter().all(|x| x.key != "tab_color"));
    }

    #[test]
    fn groups_by_pattern_tag_and_ssh_config_section() {
        let s = Settings::parse(SAMPLE).unwrap();
        assert_eq!(s.groups_for("api.prod.example.net", None), ["prod"]);
        assert_eq!(s.groups_for("gpu1", Some("bare hosts")), ["prod", "Bare hosts"]);
        let r = s.resolve("gpu1", Some("Bare hosts"));
        // The host beats both groups; the later group beats the earlier.
        assert_eq!(get(&r, "font_size").value, json!(15));
        assert_eq!(get(&r, "font_size").origin, Origin::Host);
        let r = s.resolve("nas", Some("Bare hosts"));
        assert_eq!(get(&r, "font_size").origin, Origin::Group { name: "Bare hosts".into() });
    }

    #[test]
    fn unknown_keys_are_reported_not_fatal() {
        let s = Settings::parse("[defaults]\ncolour = \"red\"\n[extra]\n").unwrap();
        assert_eq!(s.warnings.len(), 2, "{:?}", s.warnings);
        assert!(Settings::parse("[defaults]\nfont_size = \"big\"\n").is_err());
    }

    #[test]
    fn set_and_remove_keep_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("skein").join("hosts.toml");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, SAMPLE).unwrap();
        set_host_value(&p, "prod-db-1", "font_size", Some(&json!(16))).unwrap();
        set_host_value(&p, "new-host", "tab_color", Some(&json!("#7fcf95"))).unwrap();
        set_host_value(&p, "gpu1", "font_size", None).unwrap();
        set_host_value(&p, "gpu1", "tags", None).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("# my settings") && text.contains("# sent after login, as a macro"), "{text}");
        let s = Settings::parse(&text).unwrap();
        assert_eq!(s.hosts["prod-db-1"].font_size, Some(16));
        assert_eq!(s.hosts["new-host"].tab_color.as_deref(), Some("#7fcf95"));
        assert!(!s.hosts.contains_key("gpu1"), "an emptied host is removed:\n{text}");
        assert!(set_host_value(&p, "x", "colour", Some(&json!("red"))).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn resetting_everything_removes_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_host_value(&p, "buildbox", "font_size", Some(&json!(16))).unwrap();
        set_host_value(&p, "buildbox", "log", Some(&json!(false))).unwrap();
        assert!(p.exists());
        set_host_value(&p, "buildbox", "font_size", None).unwrap();
        set_host_value(&p, "buildbox", "log", None).unwrap();
        assert!(!p.exists(), "{:?}", std::fs::read_to_string(&p));
    }

    #[test]
    fn missing_file_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(&tmp.path().join("none.toml")).unwrap(), Settings::default());
    }

    #[test]
    fn keys_list_every_setting() {
        let all = Layer {
            theme: Some("x".into()),
            terminal: Some(Terminal::default()),
            font: Some("x".into()),
            font_size: Some(1),
            tab_color: Some("x".into()),
            highlight_sets: Some(vec![]),
            triggers: Some(true),
            log: Some(true),
            confirm_paste: Some(true),
            reconnect: Some("x".into()),
            keepalive: Some(1),
            startup: Some(vec![]),
            notices: Some("x".into()),
            notice_after_s: Some(1),
            notice_quiet_s: Some(1),
            prompt: Some("x".into()),
            macros: Some(vec![]),
            ssh_options: Some(BTreeMap::new()),
            tags: Some(vec![]),
            login_secret: Some("x".into()),
            prompts: Some("x".into()),
            run_without_asking: Some(true),
            icon: Some("x".into()),
            icon_color: Some("x".into()),
            text_color: Some("x".into()),
            terminal_tint: Some(0.08),
            warn: Some(true),
            folder_setup: Some(true),
            other: BTreeMap::new(),
        };
        let serde_json::Value::Object(map) = serde_json::to_value(&all).unwrap() else { panic!() };
        let mut keys: Vec<_> = map.keys().cloned().collect();
        let mut want: Vec<_> = Layer::KEYS.iter().map(|k| k.to_string()).collect();
        keys.sort();
        want.sort();
        assert_eq!(keys, want);
    }

    #[test]
    fn app_switch_is_off_by_default_and_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("hosts.toml");
        assert!(!Settings::load(&path).unwrap().app.ssh_config_writes);
        std::fs::write(&path, "# mine\n[defaults]\nfont_size = 12\n").unwrap();
        set_app_flag(&path, "ssh_config_writes", true).unwrap();
        let s = Settings::load(&path).unwrap();
        assert!(s.app.ssh_config_writes);
        assert_eq!(s.defaults.font_size, Some(12));
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));
        set_app_flag(&path, "ssh_config_writes", false).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("[app]"));
        assert!(set_app_flag(&path, "other", true).is_err());
        assert!(Settings::parse("[app]\ntypo = true\n").is_err());
    }

    fn terminal(r: &[Resolved]) -> Terminal {
        serde_json::from_value(get(r, "terminal").value.clone()).unwrap()
    }

    #[test]
    fn terminal_defaults_follow_the_interface() {
        let r = Settings::default().resolve("x", None);
        assert_eq!(terminal(&r), Terminal::skein_default());
        assert_eq!(get(&r, "terminal").origin, Origin::Builtin);
    }

    #[test]
    fn terminal_merges_slot_by_slot() {
        let s = Settings::parse(
            r##"
[defaults.terminal]
dark = "nord"
min_contrast = 4.5
[defaults.terminal.overrides.dark]
background = "#101010"
[defaults.terminal.overrides.light]
foreground = "#202020"

[group.prod]
match = ["prod-*"]
[group.prod.terminal.overrides.dark]
ansi = { red = "#ff0000" }

[host."prod-a".terminal]
follow = "fixed"
fixed = "solarized-light"

[host."prod-b".terminal]
dark = "dracula"
"##,
        )
        .unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        // A group that only changes colours adds to the slot's overrides.
        let a = terminal(&s.resolve("prod-a", None));
        assert_eq!(a.follow.as_deref(), Some("fixed"));
        assert_eq!(a.fixed.as_deref(), Some("solarized-light"));
        assert_eq!(a.dark.as_deref(), Some("nord"));
        assert_eq!(a.min_contrast, Some(4.5));
        assert_eq!(a.overrides["dark"].background.as_deref(), Some("#101010"));
        assert_eq!(a.overrides["dark"].ansi["red"], "#ff0000");
        assert_eq!(a.overrides["light"].foreground.as_deref(), Some("#202020"));
        // Another scheme for a slot drops the changes made for the old one.
        let b = terminal(&s.resolve("prod-b", None));
        assert_eq!(b.dark.as_deref(), Some("dracula"));
        assert!(!b.overrides.contains_key("dark"));
        assert_eq!(b.overrides["light"].foreground.as_deref(), Some("#202020"));
        assert_eq!(get(&s.resolve("prod-b", None), "terminal").origin, Origin::Host);
        assert_eq!(get(&s.resolve("prod-c", None), "terminal").origin, Origin::Group { name: "prod".into() });
        // The Appearance settings see skein's values and [defaults] only.
        let d = terminal(&s.resolve_defaults());
        assert!(!d.overrides["dark"].ansi.contains_key("red"));
    }

    #[test]
    fn m2_theme_is_read_as_terminal_colours_with_a_warning() {
        let s = Settings::parse("[defaults]\ntheme = \"night\"\n[host.l]\ntheme = \"light\"\n").unwrap();
        assert_eq!(s.warnings.len(), 2, "{:?}", s.warnings);
        assert!(s.warnings[0].contains("replaced by [defaults.terminal]"), "{:?}", s.warnings);
        let night = terminal(&s.resolve("x", None));
        assert_eq!(night.follow.as_deref(), Some("fixed"));
        assert_eq!(night.fixed.as_deref(), Some("graphite-dark"));
        assert_eq!(night.overrides["fixed"].background.as_deref(), Some("#000000"));
        assert_eq!(night.overrides["fixed"].ansi["black"], "#121212");
        let light = terminal(&s.resolve("l", None));
        assert_eq!(light.fixed.as_deref(), Some("graphite-light"));
        assert!(!light.overrides.contains_key("fixed"), "night's black is not carried over");
        // With both, terminal wins.
        let both = Settings::parse("[defaults]\ntheme = \"light\"\n[defaults.terminal]\nfixed = \"nord\"\n").unwrap();
        assert!(both.warnings[0].contains("ignored"), "{:?}", both.warnings);
        assert_eq!(terminal(&both.resolve("x", None)).fixed.as_deref(), Some("nord"));
        assert_eq!(terminal(&both.resolve("x", None)).follow.as_deref(), Some("interface"));
    }

    #[test]
    fn terminal_problems_are_warnings() {
        let s = Settings::parse(
            r##"
[defaults.terminal]
follow = "sometimes"
palette_256 = "x"
min_contrast = 30
shade = 1
[defaults.terminal.overrides.dark]
background = "black"
ansi = { pink = "#ffc0cb", red = "nope" }
palette = { 3 = "#000000", 300 = "#000000", 208 = "#ff8700" }
[defaults.terminal.overrides.dim]
"##,
        )
        .unwrap();
        assert_eq!(s.warnings.len(), 10, "{:#?}", s.warnings);
    }

    #[test]
    fn a_group_value_is_written_to_its_table_and_reaches_its_hosts() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        std::fs::write(&p, "# mine\n[group.prod]\nmatch = [\"prod-*\"]\ntab_color = \"#c0392b\"\n").unwrap();
        set_group_value(&p, "prod", "terminal_tint", Some(&json!(0.08))).unwrap();
        // A config heading's group with no table yet gets one.
        set_group_value(&p, "Lab", "terminal_tint", Some(&json!(0.1))).unwrap();
        let s = Settings::load(&p).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let tint = |r: &[Resolved]| r.iter().find(|x| x.key == "terminal_tint").map(|x| x.value.clone());
        let prod = s.resolve_with("prod-db", None, &[]);
        assert_eq!(tint(&prod), Some(json!(0.08)));
        assert_eq!(get(&prod, "terminal_tint").origin, Origin::Group { name: "prod".into() });
        assert_eq!(tint(&s.resolve_with("gitea", Some("Lab"), &[])), Some(json!(0.1)));
        assert_eq!(tint(&s.resolve_with("other", None, &[])), None);
        // Removing the last key of a table it made removes the table; prod keeps its own.
        set_group_value(&p, "Lab", "terminal_tint", None).unwrap();
        set_group_value(&p, "prod", "terminal_tint", None).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("Lab") && !text.contains("terminal_tint"), "{text}");
        assert!(text.contains("# mine") && text.contains("match = [\"prod-*\"]"), "{text}");
        assert!(set_group_value(&p, "prod", "no_such_key", Some(&json!(1))).is_err());
    }

    #[test]
    fn dim_inactive_is_skeins_by_default_layered_and_checked() {
        assert_eq!(Terminal::skein_default().dim_inactive, Some(0.3));
        let s = Settings::parse(
            "[defaults.terminal]\ndim_inactive = 0\n[host.a.terminal]\ndim_inactive = 0.5\n[host.b.terminal]\ndim_inactive = 2\n",
        )
        .unwrap();
        assert_eq!(terminal(&s.resolve_defaults()).dim_inactive, Some(0.0));
        assert_eq!(terminal(&s.resolve_with("a", None, &[])).dim_inactive, Some(0.5));
        assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
        assert!(s.warnings[0].contains("dim_inactive = 2"), "{:?}", s.warnings);
    }

    #[test]
    fn terminal_is_written_as_tables() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        std::fs::write(&p, "# mine\n[defaults]\ntheme = \"night\"\nfont_size = 12\n").unwrap();
        let t = json!({
            "follow": "interface", "dark": "graphite-dark", "light": "graphite-light", "min_contrast": 4.5,
            "overrides": { "dark": { "background": "#000000", "ansi": { "black": "#121212" }, "palette": { "208": "#ff8700" } }, "light": {} }
        });
        set_defaults_value(&p, "terminal", Some(&t)).unwrap();
        set_defaults_value(&p, "theme", None).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("# mine") && text.contains("[defaults.terminal]"), "{text}");
        assert!(text.contains("[defaults.terminal.overrides.dark]") && !text.contains("overrides.light"), "{text}");
        assert!(text.contains("min_contrast = 4.5") && !text.contains("theme"), "{text}");
        let s = Settings::parse(&text).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let d = terminal(&s.resolve_defaults());
        assert_eq!(d.overrides["dark"].palette["208"], "#ff8700");
        assert_eq!(s.defaults.font_size, Some(12));
        // A host's own colours, then back to the defaults.
        set_host_value(&p, "db", "terminal", Some(&json!({"follow": "fixed", "fixed": "nord"}))).unwrap();
        let s = Settings::load(&p).unwrap();
        assert_eq!(terminal(&s.resolve("db", None)).fixed.as_deref(), Some("nord"));
        assert!(std::fs::read_to_string(&p).unwrap().contains("[host.db.terminal]"));
        set_host_value(&p, "db", "terminal", None).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("[host"));
        set_defaults_value(&p, "terminal", None).unwrap();
        set_defaults_value(&p, "font_size", None).unwrap();
        assert!(!p.exists(), "{:?}", std::fs::read_to_string(&p));
    }

    #[test]
    fn appearance_and_accent_in_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_app_value(&p, "appearance", Some("light")).unwrap();
        set_app_value(&p, "accent", Some("#636e72")).unwrap();
        let s = Settings::load(&p).unwrap();
        assert_eq!(s.app.appearance.as_deref(), Some("light"));
        assert_eq!(s.app.accent.as_deref(), Some("#636e72"));
        assert!(set_app_value(&p, "appearance", Some("dim")).is_err());
        assert!(set_app_value(&p, "accent", Some("slate")).is_err());
        assert!(set_app_value(&p, "font", Some("x")).is_err());
        set_app_value(&p, "appearance", None).unwrap();
        set_app_value(&p, "accent", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn title_bar_in_app_is_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_app_value(&p, "title_bar", Some("session")).unwrap();
        assert_eq!(Settings::load(&p).unwrap().app.title_bar.as_deref(), Some("session"));
        assert!(set_app_value(&p, "title_bar", Some("everything")).is_err());
        set_app_value(&p, "title_bar", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn update_checks_are_on_unless_turned_off() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        // A hosts.toml from before the setting: on.
        std::fs::write(&p, "[app]\naccent = \"#636e72\"\n").unwrap();
        assert!(Settings::load(&p).unwrap().app.checks_updates());
        assert!(App::default().checks_updates());
        set_app_value(&p, "check_updates", Some("false")).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("check_updates = false"), "{text}");
        assert!(!Settings::load(&p).unwrap().app.checks_updates());
        assert!(set_app_value(&p, "check_updates", Some("daily")).is_err());
        set_app_value(&p, "check_updates", Some("true")).unwrap();
        assert!(Settings::load(&p).unwrap().app.checks_updates());
        assert!(!std::fs::read_to_string(&p).unwrap().contains("check_updates"));
        set_app_value(&p, "check_updates", Some("false")).unwrap();
        set_app_value(&p, "check_updates", None).unwrap();
        set_app_value(&p, "accent", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn the_download_folder_in_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_app_value(&p, "download_dir", Some("/Users/me/Transfers")).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("download_dir = \"/Users/me/Transfers\""), "{text}");
        assert_eq!(Settings::load(&p).unwrap().app.download_dir.as_deref(), Some("/Users/me/Transfers"));
        assert!(set_app_value(&p, "download_dir", Some("Transfers")).is_err(), "a relative path");
        assert!(set_app_value(&p, "download_dir", Some("/tmp/a\nb")).is_err(), "a control character");
        set_app_value(&p, "download_dir", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn the_macro_bar_display_in_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_app_value(&p, "macro_bar", Some("icon")).unwrap();
        assert_eq!(Settings::load(&p).unwrap().app.macro_bar.as_deref(), Some("icon"));
        assert!(set_app_value(&p, "macro_bar", Some("big")).is_err());
        set_app_value(&p, "macro_bar", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn a_folders_look_is_hosts_tomls_over_the_headings() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        let heading = || {
            let (icon, color) = (Some("box".to_string()), Some("#3584e4".to_string()));
            vec![GroupMeta { name: "Lab".into(), icon, color, collapsed: true }]
        };
        std::fs::write(&p, "[group.lab]\nterminal_tint = 0.08\n").unwrap();
        set_group_value(&p, "lab", "folder_color", Some(&json!("#c0392b"))).unwrap();
        // A folder made in Skein has no heading: its table is enough.
        set_group_value(&p, "Mine", "folder_color", Some(&json!("#2ec27e"))).unwrap();
        set_group_value(&p, "Mine", "folder_icon", Some(&json!("cloud"))).unwrap();
        let s = Settings::load(&p).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let looks = s.folder_looks(heading());
        assert_eq!(looks.len(), 2);
        let lab = &looks[0];
        assert_eq!((lab.name.as_str(), lab.group.as_str(), lab.collapsed), ("Lab", "lab", true));
        assert_eq!((lab.icon.as_deref(), lab.color.as_deref()), (Some("box"), Some("#c0392b")));
        assert_eq!(lab.config_color.as_deref(), Some("#3584e4"));
        assert_eq!((lab.tint, lab.warn), (Some(0.08), false));
        assert_eq!((looks[1].icon.as_deref(), looks[1].color.as_deref()), (Some("cloud"), Some("#2ec27e")));
        // The folder's look is not its hosts'.
        assert!(!s.resolve_with("gitea", Some("Mine"), &[]).iter().any(|r| r.key == "icon" || r.key.starts_with("folder_i")));
        // Reset: the heading's colour again.
        set_group_value(&p, "lab", "folder_color", None).unwrap();
        assert_eq!(Settings::load(&p).unwrap().folder_looks(heading())[0].color.as_deref(), Some("#3584e4"));
        // It goes along when the folder is renamed.
        rename_group(&p, "Mine", "Ours", false).unwrap();
        let ours = Settings::load(&p).unwrap().folder_looks(vec![]).into_iter().find(|l| l.name == "Ours").unwrap();
        assert_eq!(ours.color.as_deref(), Some("#2ec27e"));
    }

    #[test]
    fn a_folders_look_is_checked_and_only_a_groups() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        assert!(set_group_value(&p, "Lab", "folder_color", Some(&json!("red"))).is_err());
        assert!(set_group_value(&p, "Lab", "folder_icon", Some(&json!("A b"))).is_err());
        assert!(set_host_value(&p, "gitea", "folder_color", Some(&json!("#c0392b"))).is_err());
        assert!(!p.exists());
        let s = Settings::parse("[group.Lab]\nfolder_color = \"red\"\n").unwrap();
        assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
        assert_eq!(s.folder_looks(vec![])[0].color, None);
    }

    #[test]
    fn warn_comes_from_its_group_with_the_groups_name() {
        let s = Settings::parse("[group.prod]\nmatch = [\"prod-*\"]\nwarn = true\n[host.prod-lab]\nwarn = false\n").unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let prod = s.resolve_with("prod-db", None, &[]);
        assert_eq!(get(&prod, "warn").value, json!(true));
        assert_eq!(get(&prod, "warn").origin, Origin::Group { name: "prod".into() });
        // A host can turn it off again; a host in no such group has none.
        assert_eq!(get(&s.resolve_with("prod-lab", None, &[]), "warn").value, json!(false));
        assert!(!s.resolve_with("gitea", None, &[]).iter().any(|r| r.key == "warn"));
    }

    #[test]
    fn terminal_opacity_is_written_and_read() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        set_defaults_value(&p, "terminal", Some(&json!({"opacity": 60}))).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("opacity = 60"), "{text}");
        let s = Settings::load(&p).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.defaults.terminal.as_ref().and_then(|t| t.opacity), Some(60));
        let s = Settings::parse("[defaults.terminal]\nopacity = 140\n").unwrap();
        assert!(s.warnings.iter().any(|w| w.contains("opacity")), "{:?}", s.warnings);
    }

    #[test]
    fn window_opacity_and_text_strength_in_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        assert!(!Settings::default().app.matte(), "the default opacity shows the material");
        set_app_value(&p, "window_opacity", Some("70")).unwrap();
        set_app_value(&p, "text_strength", Some("4")).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("window_opacity = 70"), "{text}");
        assert!(text.contains("text_strength = 4"), "{text}");
        let s = Settings::load(&p).unwrap();
        assert_eq!(s.app.window_opacity, Some(70));
        assert_eq!(s.app.text_strength, Some(4));
        assert!(!s.app.matte());
        set_app_value(&p, "window_opacity", Some("100")).unwrap();
        assert!(Settings::load(&p).unwrap().app.matte());
        for bad in ["101", "33", "-5", "half"] {
            assert!(set_app_value(&p, "window_opacity", Some(bad)).is_err(), "{bad}");
        }
        for bad in ["0", "6", "strong"] {
            assert!(set_app_value(&p, "text_strength", Some(bad)).is_err(), "{bad}");
        }
        set_app_value(&p, "window_opacity", None).unwrap();
        set_app_value(&p, "text_strength", None).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn pinned_hosts_are_kept_in_order_checked_and_removed_when_none() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hosts.toml");
        set_pinned(&p, &["prod-db".into(), "lab-03".into()]).unwrap();
        assert_eq!(Settings::load(&p).unwrap().app.pinned, vec!["prod-db".to_string(), "lab-03".to_string()]);
        assert!(set_pinned(&p, &["-oProxyCommand=x".into()]).is_err());
        assert!(set_pinned(&p, &["two words".into()]).is_err());
        set_pinned(&p, &[]).unwrap();
        assert!(!p.exists(), "an [app] left empty, and the file with it, goes");
    }

    #[test]
    fn written_in_reading_order() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        std::fs::write(&p, "# hosts\n[host.db]\nfont_size = 13\n\n[group.prod]\ntab_color = \"#ff0000\"\n").unwrap();
        set_host_value(&p, "db", "terminal", Some(&json!({"follow": "fixed", "fixed": "nord"}))).unwrap();
        set_defaults_value(&p, "font", Some(&json!("Menlo"))).unwrap();
        set_app_value(&p, "accent", Some("#007aff")).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s} missing:\n{text}"));
        // A new [app] and [defaults] go to the top, [app] first; the rest keeps its order.
        assert!(at("# hosts") < at("[app]"), "{text}");
        assert!(at("[app]") < at("[defaults]"), "{text}");
        assert!(at("[defaults]") < at("[host.db]"), "{text}");
        assert!(at("[host.db]") < at("[group.prod]"), "{text}");
        // follow before fixed.
        assert!(at("follow = \"fixed\"") < at("fixed = \"nord\""), "{text}");
        let s = Settings::parse(&text).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        assert_eq!(s.defaults.font.as_deref(), Some("Menlo"));
        assert_eq!(s.app.accent.as_deref(), Some("#007aff"));

        // Settings › Appearance's first write is only [defaults.terminal] ([defaults] implicit):
        // the header comment still stays at the top.
        std::fs::write(&p, "# hosts\n[host.db]\nfont_size = 13\n").unwrap();
        set_defaults_value(&p, "terminal", Some(&json!({"dark": "nord"}))).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("# hosts\n"), "{text}");
        assert!(text.find("[defaults.terminal]").unwrap() < text.find("[host.db]").unwrap(), "{text}");
        assert!(!text.contains("[defaults]\n"), "{text}");
    }

    #[test]
    fn a_renamed_host_takes_its_settings_and_pin_along() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hosts.toml");
        std::fs::write(&p, "# mine\n[app]\npinned = [\"db\", \"web\"]\n\n[host.db]\nfont_size = 13 # big\n").unwrap();
        rename_host(&p, "db", "db-1").unwrap();
        let s = Settings::load(&p).unwrap();
        assert_eq!(s.app.pinned, ["db-1", "web"]);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("[host.db-1]") && text.contains("# big") && !text.contains("[host.db]"), "{text}");
        // Nothing of that name: nothing written.
        rename_host(&p, "nope", "other").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
        rename_host(&dir.path().join("none.toml"), "a", "b").unwrap();
    }

    #[test]
    fn a_renamed_folder_takes_its_group_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hosts.toml");
        let read = || Settings::load(&p).unwrap();
        let names = |s: &Settings| s.groups.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert!(!rename_group(&p, "Lab", "Home", false).unwrap(), "no file: nothing to do");
        std::fs::write(&p, "# mine\n[group.Lab]\nwarn = true\n\n# live ones\n[group.prod]\nmatch = [\"prod-*\"]\nwarn = true\n").unwrap();
        assert!(!rename_group(&p, "lab", "Home", false).unwrap());
        assert_eq!(names(&read()), ["Home", "prod"]);
        assert!(std::fs::read_to_string(&p).unwrap().starts_with("# mine"));
        // A group with patterns keeps taking its hosts; the folder's new name has a copy.
        assert!(rename_group(&p, "prod", "Live", false).unwrap());
        let s = read();
        assert_eq!(names(&s), ["Home", "prod", "Live"]);
        assert_eq!(std::fs::read_to_string(&p).unwrap().matches("# live ones").count(), 1);
        assert!(s.groups.iter().find(|(n, _)| n == "Live").unwrap().1.patterns.is_empty());
        // Only the case, of a group that stays: no second one.
        assert!(rename_group(&p, "prod", "Prod", false).unwrap());
        assert_eq!(names(&read()), ["Home", "prod", "Live"]);
        // The new name's own settings are not replaced.
        rename_group(&p, "Home", "Live", false).unwrap();
        assert!(names(&read()).contains(&"Home".to_string()));
    }
}
