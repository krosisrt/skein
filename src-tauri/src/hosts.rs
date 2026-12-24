//! The host list from `~/.ssh/config`, `ssh -G` for one host, and skein's per-host settings
//! (DESIGN §4, §6). The config is re-read when any of its files changes; the window gets a
//! `hosts-changed` event and asks again.

use serde::Serialize;
use skein::macros::{self, Alias, Macro, Macros, Store};
use skein::rules::{self, Rule, Rules};
use skein::settings::{self, Resolved, Settings};
use skein::sshconfig::{self, effective, watch::ConfigWatch, write as config_write, HostEntry, MatchBlock, PatternBlock, SshConfig};
use skein::store::folders::Folders;
use skein::store::sync::{self as store_sync, ReviewItem};
use skein::store::{self, Connection, LinkState, Owner, Store as ConnStore};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct Hosts {
    paths: Option<(PathBuf, PathBuf)>,
    config: Mutex<SshConfig>,
    pub settings_path: Option<PathBuf>,
    /// `highlight.toml` (DESIGN §7), next to `hosts.toml`.
    rules_path: Option<PathBuf>,
    /// `macros/` and `aliases.toml` (§9, SKEIN-13), next to `hosts.toml`.
    pub macro_store: Option<Store>,
    /// What the last split of an old `macros.toml` did, or why it was not done (Settings ›
    /// Macros shows it).
    pub split_note: Mutex<Option<String>>,
    _watch: Mutex<Option<ConfigWatch>>,
    /// The way to each host that goes through a jump host or a proxy command (SKEIN-26), from
    /// `ssh -G` in the background, kept until the config changes; `routes_gen` drops a stale run.
    routes: Mutex<HashMap<String, effective::Chain>>,
    routes_gen: AtomicU64,
    /// Skein's connection store (DESIGN D10, SKEIN-40), the source of truth for the host list;
    /// none when it could not be opened (the list then comes from the config alone, as 0.4.x).
    store: Option<Mutex<ConnStore>>,
    /// Why there is no store, shown under the list.
    store_error: Option<String>,
}

/// `<config dir>/skein/skein.db`, made the first time with hosts.toml and tunnels.toml copied
/// aside first (docs/connections/PLAN.md, "First start").
fn open_store(settings_path: Option<&std::path::Path>) -> (Option<Mutex<ConnStore>>, Option<String>) {
    let Some(dir) = settings_path.and_then(|p| p.parent()) else { return (None, Some("no config folder for skein.db".into())) };
    let path = dir.join(store::FILE);
    if !path.exists() {
        for f in store::first_start_backup(dir) {
            eprintln!("skein: first start of the connection store: copied {}", f.display());
        }
    }
    match ConnStore::open(&path) {
        Ok((s, _)) => (Some(Mutex::new(s)), None),
        Err(e) => {
            eprintln!("skein: {e}");
            (None, Some(e))
        }
    }
}

impl Default for Hosts {
    fn default() -> Self {
        Self::new()
    }
}

impl Hosts {
    pub fn new() -> Self {
        let paths = sshconfig::default_paths();
        let config = paths.as_ref().map(|(dir, cfg)| sshconfig::load(cfg, dir)).unwrap_or_default();
        let settings_path = settings::default_path();
        let (store, store_error) = open_store(settings_path.as_deref());
        let hosts = Self {
            paths,
            config: Mutex::new(config),
            settings_path,
            rules_path: rules::default_path(),
            macro_store: macros::default_dir().map(Store::new),
            split_note: Mutex::new(None),
            _watch: Mutex::new(None),
            routes: Mutex::default(),
            routes_gen: AtomicU64::new(0),
            store,
            store_error,
        };
        hosts.sync_store();
        hosts
    }

    /// The config into the store (`skein::store::sync`), then today's backup of the store.
    pub fn sync_store(&self) {
        let (Some(store), Some((dir, _))) = (&self.store, &self.paths) else { return };
        let config = self.config.lock().unwrap().clone();
        let store = store.lock().unwrap();
        if let Err(e) = store_sync::sync(&store, &config, &dir.join(config_write::SKEIN_FILE)) {
            eprintln!("skein: the sync with the ssh config: {e}");
        }
        self.backup_today(&store);
    }

    fn backup_today(&self, store: &ConnStore) {
        if let Some(dir) = self.backups_dir() {
            if let Err(e) = store.backup_daily(&dir, &store::today()) {
                eprintln!("skein: the daily copy of skein.db: {e}");
            }
        }
    }

    /// `<config dir>/skein/backups/`.
    pub fn backups_dir(&self) -> Option<PathBuf> {
        self.settings_path.as_ref().and_then(|p| p.parent()).map(|d| d.join("backups"))
    }

    /// Runs `f` on the store, then makes today's backup if `f` changed something (Ok).
    pub fn with_store<T>(&self, f: impl FnOnce(&ConnStore) -> Result<T, String>) -> Result<T, String> {
        let store = self.store.as_ref().ok_or_else(|| self.store_error.clone().unwrap_or_else(|| "no connection store".into()))?;
        let store = store.lock().unwrap();
        let out = f(&store)?;
        self.backup_today(&store);
        Ok(out)
    }

    /// Reads the store (no backup).
    pub fn read_store<T: Default>(&self, f: impl FnOnce(&ConnStore) -> Result<T, String>) -> T {
        match &self.store {
            Some(s) => f(&s.lock().unwrap()).unwrap_or_else(|e| {
                eprintln!("skein: {e}");
                T::default()
            }),
            None => T::default(),
        }
    }

    /// The store's host of that name.
    pub fn connection(&self, name: &str) -> Option<Connection> {
        self.read_store(|s| s.by_name(name))
    }

    /// The `-o` options a host runs with when Skein runs it itself (`skein::connect`): none for a
    /// host of the config. `target` may be `user@name:port`.
    pub fn run_options(&self, target: &str) -> Vec<(String, String)> {
        let Ok(t) = skein::pty::Target::parse(target) else { return Vec::new() };
        self.read_store(|s| {
            Ok(match s.by_name(&t.host)? {
                Some(c) => skein::connect::ssh_options(&c, &|n| s.by_name(n).ok().flatten()),
                None => Vec::new(),
            })
        })
    }

    /// What runs for a connection that is not plain ssh (SKEIN-46): a local shell profile, a
    /// command, or mosh; with the connection.
    pub fn spec_for(&self, name: &str) -> Result<(skein::pty::Spec, Connection), String> {
        let store = self.store.as_ref().ok_or("no connection store")?.lock().unwrap();
        let c = store.by_name(name)?.ok_or_else(|| format!("{name} is not a host in Skein any more"))?;
        let spec = skein::connect::spec(&c, &|n| store.by_name(n).ok().flatten())?;
        Ok((spec, c))
    }

    /// A session to `target` opened (history, D7: what and when only); the row to close.
    pub fn record_open(&self, target: &str) -> Option<i64> {
        let host = skein::pty::Target::parse(target).ok()?.host;
        let store = self.store.as_ref()?.lock().unwrap();
        let id = store.by_name(&host).ok().flatten().map(|c| c.id);
        store.record_open(target, id.as_deref()).map_err(|e| eprintln!("skein: {e}")).ok()
    }

    pub fn record_close(&self, row: i64) {
        if let Some(s) = &self.store {
            let _ = s.lock().unwrap().record_close(row, None);
        }
    }

    /// The config as last read.
    pub fn config(&self) -> SshConfig {
        self.config.lock().unwrap().clone()
    }

    /// The old single `macros.toml`, when there is one, becomes one file per macro (SKEIN-13):
    /// at start and whenever the config files change. `macros/` is made here, so it is watched.
    pub fn split_macros(&self) {
        let Some(store) = &self.macro_store else { return };
        let _ = std::fs::create_dir_all(store.macros_dir());
        match store.split_legacy() {
            Ok(None) => {}
            Ok(Some(note)) => *self.split_note.lock().unwrap() = Some(note),
            Err(e) => {
                eprintln!("skein: {e}");
                *self.split_note.lock().unwrap() = Some(e);
            }
        }
    }

    /// Reads the config again and syncs the store with it.
    pub fn reload(&self) {
        if let Some((dir, cfg)) = &self.paths {
            *self.config.lock().unwrap() = sshconfig::load(cfg, dir);
        }
        self.sync_store();
        self.split_macros();
    }

    pub fn settings(&self) -> Result<Settings, String> {
        match &self.settings_path {
            Some(p) => Settings::load(p),
            None => Ok(Settings::default()),
        }
    }

    pub fn rules(&self) -> Rules {
        self.rules_path.as_deref().map(rules::load).unwrap_or_else(|| Rules { sets: rules::builtin(), warnings: Vec::new() })
    }

    pub fn macros(&self) -> Macros {
        self.macro_store.as_ref().map(Store::load).unwrap_or_default()
    }

    /// The `tags=` of the host's `#:` line in the config (DESIGN §4a).
    pub fn config_tags(&self, alias: &str) -> Vec<String> {
        self.entry(alias).and_then(|e| e.meta.get("tags").cloned()).map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default()
    }

    /// Every setting for a host, with its config group and `#:` tags taken into account.
    pub fn resolve(&self, settings: &Settings, alias: &str) -> Vec<Resolved> {
        settings.resolve_with(alias, self.config_group(alias).as_deref(), &self.config_tags(alias))
    }

    /// The groups a host is in: its ssh config group and skein's groups that match it.
    pub fn groups_of(&self, settings: &Settings, alias: &str) -> Vec<String> {
        let config_group = self.config_group(alias);
        let mut groups: Vec<String> =
            settings.groups_for_with(alias, config_group.as_deref(), &self.config_tags(alias)).into_iter().map(str::to_string).collect();
        if let Some(g) = config_group {
            if !groups.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                groups.push(g);
            }
        }
        groups
    }

    /// `~/.ssh` and `~/.ssh/config`.
    pub fn paths(&self) -> Option<(PathBuf, PathBuf)> {
        self.paths.clone()
    }

    /// Every name the config defines (aliases included).
    pub fn all_names(&self) -> Vec<String> {
        self.config.lock().unwrap().hosts.iter().flat_map(|h| std::iter::once(h.alias.clone()).chain(h.aliases.iter().cloned())).collect()
    }

    /// The config's block for a host, as last read.
    pub fn entry(&self, alias: &str) -> Option<HostEntry> {
        self.config.lock().unwrap().hosts.iter().find(|h| h.alias == alias).cloned()
    }

    /// The folder the host is listed in, which is its group for the settings: its heading in the
    /// ssh config, unless it was moved in Skein (SKEIN-62); its own for a host of Skein's.
    pub fn config_group(&self, alias: &str) -> Option<String> {
        let in_config = self.config.lock().unwrap().hosts.iter().find(|h| h.alias == alias || h.aliases.iter().any(|a| a == alias)).map(|h| h.group.clone());
        match self.connection(alias) {
            Some(c) => {
                let heading = in_config.unwrap_or_else(|| c.folder.clone());
                self.read_store(|s| s.folders()).of(&c, heading.as_deref())
            }
            None => in_config.flatten(),
        }
    }

    /// The heading of the host's block in the ssh config, if it has one.
    pub fn heading(&self, alias: &str) -> Option<String> {
        self.entry(alias).and_then(|h| h.group)
    }

    /// Every heading with hosts under it, in the config's order (a name may come twice).
    pub fn headings(&self) -> Vec<String> {
        self.config.lock().unwrap().hosts.iter().filter_map(|h| h.group.clone()).collect()
    }
}

/// Starts watching the config files; on a change, re-reads them, re-arms the watch (the set of
/// files may have changed) and tells the window.
pub fn start_watching(app: &AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let arm = {
        let app = app.clone();
        move |tx: std::sync::mpsc::Sender<()>| {
            let state = app.state::<Hosts>();
            let Some((dir, _)) = &state.paths else { return };
            let mut files = state.config.lock().unwrap().files.clone();
            // skein's own files: hand edits count as much as the ssh config's. The old
            // macros.toml too, so one written by hand is split at once.
            files.extend([&state.settings_path, &state.rules_path].into_iter().flatten().cloned());
            // tunnels.toml (SKEIN-23): a hand edit shows in the Tunnels panel.
            if let Some(d) = state.settings_path.as_ref().and_then(|p| p.parent()) {
                files.push(d.join("tunnels.toml"));
            }
            let mut dirs = vec![dir.clone()];
            if let Some(store) = &state.macro_store {
                files.extend([store.aliases_path(), store.legacy_path()]);
                dirs.push(store.macros_dir());
            }
            let confd = dir.join("config.d");
            if confd.is_dir() {
                dirs.push(confd);
            }
            match sshconfig::watch::watch(&files, &dirs, move || {
                let _ = tx.send(());
            }) {
                Ok(w) => *state._watch.lock().unwrap() = Some(w),
                Err(e) => eprintln!("skein: cannot watch the ssh config: {e}"),
            }
        }
    };
    arm(tx.clone());
    let app = app.clone();
    std::thread::Builder::new()
        .name("ssh-config-watch".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {} // coalesce
                let state = app.state::<Hosts>();
                state.reload();
                arm(tx.clone());
                refresh_routes(&app);
                crate::appearance::apply_material_everywhere(&app);
                let _ = app.emit("hosts-changed", ());
            }
        })
        .expect("could not start the ssh config watcher");
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    #[serde(flatten)]
    entry: HostEntry,
    /// From the block as written (display only; `ssh -G` has the real values).
    host_name: Option<String>,
    user: Option<String>,
    port: Option<String>,
    proxy_jump: Option<String>,
    /// From skein's settings.
    tab_color: Option<String>,
    icon: Option<String>,
    icon_color: Option<String>,
    text_color: Option<String>,
    /// The name shown (the config's `#: title=`), if not the alias.
    title: Option<String>,
    /// The store's (DESIGN D10, SKEIN-40): its id, owner and whether it agrees with the config.
    /// None when there is no store.
    id: Option<String>,
    owner: Option<Owner>,
    state: Option<LinkState>,
    /// When it was last opened.
    /// A config host listed somewhere else than its heading says: moved in Skein (SKEIN-62).
    moved: bool,
    last_opened: Option<String>,
    /// `ssh`, or `mosh`, `local`, `command` (SKEIN-46).
    kind: String,
    /// A local shell's or a command's own fields (null for ssh and mosh: `options` has those).
    params: serde_json::Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostList {
    hosts: Vec<HostView>,
    patterns: Vec<PatternBlock>,
    matches: Vec<MatchBlock>,
    files: Vec<PathBuf>,
    warnings: Vec<String>,
    /// The headings' `#: group` lines (DESIGN §4a).
    group_meta: Vec<settings::FolderLook>,
    /// Every folder, in the list's order: the config's headings, then those made in Skein; empty
    /// ones too (SKEIN-62).
    folders: Vec<String>,
    /// The Pinned section's aliases, in order (theme-kit TK11).
    pinned: Vec<String>,
    /// What the sync asks the user (the review sheet, SKEIN-40).
    review: Vec<ReviewItem>,
    /// The store could not be opened: the list is the config's alone.
    store_error: Option<String>,
}

/// A host of the store with no block in the config (Skein's own, or gone from the file) as the
/// list shows it.
fn entry_of(c: &Connection) -> HostEntry {
    let mut meta = std::collections::BTreeMap::new();
    if let Some(t) = &c.title {
        meta.insert("title".to_string(), t.clone());
    }
    HostEntry {
        alias: c.name.clone(),
        aliases: Vec::new(),
        file: c.file.as_deref().map(PathBuf::from).unwrap_or_default(),
        line: c.line.unwrap_or(0).max(0) as usize,
        group: c.folder.clone(),
        notes: c.notes.as_deref().map(|n| n.lines().map(str::to_string).collect()).unwrap_or_default(),
        options: c.ssh.options(),
        meta,
    }
}

impl Hosts {
    /// `skein list`'s hosts (SKEIN-2): alias, group and the name shown, in config order, then
    /// Skein's own; api 1 adds `id` and `kind` (SKEIN-40), the other fields unchanged (Kairo).
    pub fn control_hosts(&self) -> Vec<serde_json::Value> {
        let config = self.config();
        let (conns, folders) = self.read_store(|s| Ok((s.list()?, s.folders()?)));
        let mut out: Vec<serde_json::Value> = config
            .hosts
            .iter()
            .map(|h| {
                let label = h.meta.get("title").cloned().unwrap_or_else(|| h.alias.clone());
                let c = conns.iter().find(|c| c.name == h.alias);
                let id = c.map(|c| c.id.clone());
                // The folder the sidebar shows.
                let group = c.map_or_else(|| h.group.clone(), |c| folders.of(c, h.group.as_deref()));
                serde_json::json!({ "alias": h.alias, "group": group, "label": label, "id": id, "kind": "ssh" })
            })
            .collect();
        for c in conns.iter().filter(|c| !config.hosts.iter().any(|h| h.alias == c.name)) {
            let label = c.title.clone().unwrap_or_else(|| c.name.clone());
            out.push(serde_json::json!({ "alias": c.name, "group": folders.of(c, c.folder.as_deref()), "label": label, "id": c.id, "kind": c.kind }));
        }
        out
    }

    /// Whether `alias` is a host: of the ssh config (its alias or one of the block's names) or of
    /// the store.
    pub fn has_alias(&self, alias: &str) -> bool {
        self.config.lock().unwrap().hosts.iter().any(|h| h.alias == alias || h.aliases.iter().any(|a| a == alias)) || self.connection(alias).is_some()
    }
}

#[tauri::command]
pub fn hosts_list(state: State<'_, Hosts>) -> HostList {
    let config = state.config();
    let (settings, mut warnings) = match state.settings() {
        Ok(s) => {
            let w = s.warnings.clone();
            (s, w)
        }
        Err(e) => (Settings::default(), vec![format!("settings: {e}")]),
    };
    warnings.extend(config.warnings.iter().cloned());
    warnings.extend(state.rules().warnings.into_iter().map(|w| format!("highlight.toml: {w}")));
    // Each names its file (macros/x.toml, aliases.toml).
    warnings.extend(state.macros().warnings);
    type FromStore = (Vec<Connection>, Vec<ReviewItem>, HashMap<String, String>, Folders);
    let (conns, review, last, folders): FromStore =
        state.read_store(|s| Ok((s.list()?, store_sync::review(s, &config)?, s.last_opened()?, s.folders()?)));
    let opt = |h: &HostEntry, key: &str| h.options.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone());
    let view = |mut h: HostEntry, c: Option<&Connection>| {
        // The folder it is listed in, which its group settings follow (SKEIN-62).
        let heading = h.group.clone();
        if let Some(c) = c {
            h.group = folders.of(c, heading.as_deref());
        }
        let tags: Vec<String> = h.meta.get("tags").map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default();
        let resolved = settings.resolve_with(&h.alias, h.group.as_deref(), &tags);
        let text = |key: &str| resolved.iter().find(|r| r.key == key).and_then(|r| r.value.as_str().map(str::to_string));
        HostView {
            tab_color: text("tab_color"),
            // hosts.toml wins; then the store's own (a Skein host), then the config's `#:` line,
            // the shared default (DESIGN §4a).
            icon: text("icon").or_else(|| c.and_then(|c| c.icon.clone())).or_else(|| h.meta.get("icon").cloned()),
            icon_color: text("icon_color").or_else(|| c.and_then(|c| c.icon_color.clone())).or_else(|| h.meta.get("icon_color").cloned()),
            text_color: text("text_color").or_else(|| c.and_then(|c| c.text_color.clone())).or_else(|| h.meta.get("text_color").cloned()),
            title: h.meta.get("title").cloned().or_else(|| c.and_then(|c| c.title.clone())),
            host_name: opt(&h, "hostname"),
            user: opt(&h, "user"),
            port: opt(&h, "port"),
            proxy_jump: opt(&h, "proxyjump"),
            id: c.map(|c| c.id.clone()),
            owner: c.map(|c| c.owner),
            moved: c.is_some_and(|c| c.owner == Owner::Config) && h.group != heading,
            state: c.map(|c| c.state),
            last_opened: c.and_then(|c| last.get(&c.id).cloned()),
            kind: c.map_or_else(|| "ssh".to_string(), |c| c.kind.clone()),
            params: c.filter(|c| skein::connect::own_params(&c.kind)).map(|c| c.params.clone()).unwrap_or_default(),
            entry: h,
        }
    };
    let mut hosts: Vec<HostView> = config
        .hosts
        .iter()
        .map(|h| {
            let c = conns.iter().find(|c| c.name == h.alias);
            match c {
                // A block with a Skein-only host's name (a clash): Skein's host is listed, the
                // review sheet shows the block.
                Some(c) if c.owner == Owner::Skein => view(entry_of(c), Some(c)),
                _ => view(h.clone(), c),
            }
        })
        .collect();
    // Skein's own hosts and the ones gone from the config, after the config's, each in its folder.
    for c in conns.iter().filter(|c| !config.hosts.iter().any(|h| h.alias == c.name)) {
        hosts.push(view(entry_of(c), Some(c)));
    }
    let pinned = settings.app.pinned.clone();
    let list = folders.all(config.hosts.iter().filter_map(|h| h.group.as_deref()));
    // A renamed heading keeps its icon and colour; hosts.toml's come first (Folder Settings).
    let headings = config
        .group_meta
        .into_iter()
        .filter_map(|g| folders.of_heading(Some(&g.name)).map(|name| skein::sshconfig::GroupMeta { name, ..g }))
        .collect();
    let group_meta = settings.folder_looks(headings);
    HostList {
        hosts,
        patterns: config.patterns,
        matches: config.matches,
        files: config.files,
        warnings,
        group_meta,
        folders: list,
        pinned,
        review,
        store_error: state.store_error.clone(),
    }
}

/// The host list's Pinned section, in order (theme-kit TK11, owner 2026-12-13); every window
/// reloads its list on `hosts-changed`.
#[tauri::command]
pub fn pinned_set(state: State<'_, Hosts>, app: AppHandle, aliases: Vec<String>) -> Result<(), String> {
    let path = state.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_pinned(path, &aliases)?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveView {
    options: Vec<(String, String)>,
    route: Vec<String>,
    proxy_command: bool,
    user_host: Option<String>,
}

/// `ssh -G` for a host (off the main thread: it can run `Match exec` commands); a host Skein runs
/// itself with its options (SKEIN-40).
#[tauri::command]
pub async fn host_effective(state: State<'_, Hosts>, target: String) -> Result<EffectiveView, String> {
    let options = state.run_options(&target);
    tauri::async_runtime::spawn_blocking(move || effective::resolve_with(&target, &options))
        .await
        .map_err(|e| e.to_string())?
        .map(|e| {
            // The whole way, the first jump host's own followed (SKEIN-26).
            let chain = effective::chain_from(&e, &effective::resolve);
            EffectiveView { route: chain.labels(), proxy_command: chain.proxy_command, user_host: e.user_host(), options: e.options }
        })
}

/// A `Match exec` runs its command for every host `ssh -G` resolves: with one in the config, the
/// host list's routes are not worked out in the background (docs/next/jump-chains.md, choice 1).
fn runs_commands(matches: &[MatchBlock]) -> bool {
    matches.iter().any(|m| m.criteria.split_whitespace().any(|w| w.eq_ignore_ascii_case("exec")))
}

/// Works out every host's route in the background (`ssh -G`, nested), then tells the windows
/// (`host-routes`). At start and after each config change.
pub fn refresh_routes(app: &AppHandle) {
    let state = app.state::<Hosts>();
    let gen = state.routes_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let (mut aliases, commands) = {
        let c = state.config.lock().unwrap();
        (c.hosts.iter().map(|h| h.alias.clone()).collect::<Vec<_>>(), runs_commands(&c.matches))
    };
    // Skein's own hosts too (SKEIN-40), with their options.
    let own: Vec<String> = state.read_store(|s| {
        Ok(s.list()?.into_iter().filter(|c| skein::connect::runs_with_options(c) && !skein::connect::own_params(&c.kind)).map(|c| c.name).collect())
    });
    aliases.retain(|a| !own.contains(a));
    aliases.extend(own);
    if commands {
        state.routes.lock().unwrap().clear();
        let _ = app.emit("host-routes", ());
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new().name("host-routes".into()).spawn(move || {
        let state = app.state::<Hosts>();
        let mut found = HashMap::new();
        for a in aliases {
            if state.routes_gen.load(Ordering::SeqCst) != gen {
                return; // a newer config is being read
            }
            if let Ok(c) = effective::chain_with(&a, &state.run_options(&a)) {
                if !c.hops.is_empty() || c.proxy_command {
                    found.insert(a, c);
                }
            }
        }
        if state.routes_gen.load(Ordering::SeqCst) == gen {
            *state.routes.lock().unwrap() = found;
            let _ = app.emit("host-routes", ());
        }
    });
}

/// The routes worked out so far, by alias (hosts that go direct are left out).
#[tauri::command]
pub fn host_routes(state: State<'_, Hosts>) -> HashMap<String, effective::Chain> {
    state.routes.lock().unwrap().clone()
}

#[tauri::command]
pub fn host_settings(state: State<'_, Hosts>, alias: String) -> Result<Vec<Resolved>, String> {
    Ok(state.resolve(&state.settings()?, &alias))
}

/// Sets one setting for one host (`value: null` resets it to what the groups and defaults say).
#[tauri::command]
pub fn host_setting_set(
    state: State<'_, Hosts>,
    app: AppHandle,
    alias: String,
    key: String,
    value: Option<serde_json::Value>,
) -> Result<(), String> {
    let path = state.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_host_value(path, &alias, &key, value.as_ref())?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

/// Sets one setting for a group (`[group.name]`; `value: null` removes it): Folder Settings,
/// and the group's tint and warning in Host settings.
#[tauri::command]
pub fn group_setting_set(
    state: State<'_, Hosts>,
    app: AppHandle,
    group: String,
    key: String,
    value: Option<serde_json::Value>,
) -> Result<(), String> {
    let path = state.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_group_value(path, &group, &key, value.as_ref())?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

/// Every highlight rule set: the built-in ones and the user's (DESIGN §7).
#[tauri::command]
pub fn rules_list(state: State<'_, Hosts>) -> Rules {
    state.rules()
}

/// Writes one set into `highlight.toml`; `rules: null` removes the user's set (a changed
/// built-in set goes back to skein's).
#[tauri::command]
pub fn rules_save(state: State<'_, Hosts>, app: AppHandle, name: String, rules: Option<Vec<Rule>>) -> Result<(), String> {
    let path = state.rules_path.as_ref().ok_or("no config folder")?;
    rules::save_set(path, &name, rules.as_deref())?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

#[derive(Serialize)]
pub struct HostMacros {
    macros: Vec<Macro>,
    aliases: Vec<Alias>,
}

/// The macros and aliases that apply to a host (DESIGN §9); "local" for local shells.
#[tauri::command]
pub fn host_macros(state: State<'_, Hosts>, alias: String) -> Result<HostMacros, String> {
    let settings = state.settings()?;
    let groups = state.groups_of(&settings, &alias);
    let groups: Vec<&str> = groups.iter().map(String::as_str).collect();
    let named: Vec<String> = state
        .resolve(&settings, &alias)
        .into_iter()
        .find(|r| r.key == "macros")
        .and_then(|r| serde_json::from_value(r.value).ok())
        .unwrap_or_default();
    let all = state.macros();
    Ok(HostMacros {
        macros: all.macros_for(&alias, &groups, &named).into_iter().cloned().collect(),
        aliases: all.aliases_for(&alias, &groups).into_iter().cloned().collect(),
    })
}
