//! Skein's own connection store (DESIGN D10, docs/connections/PLAN.md): `skein.db` beside
//! `hosts.toml`, the source of truth for the host list. The ssh config is a source it follows
//! ([`sync`]) and a target it writes under D6 (`sshconfig::write`).
//!
//! - **One owner per host** ([`Owner`]): the ssh config (its block owns the ssh fields, cached
//!   here), Skein written (Skein owns it and writes its block into `config.d/skein.conf`), or
//!   Skein only (kept here, written nowhere; run with its fields as `-o` options, see
//!   [`crate::connect`]).
//! - SQLite in WAL mode (rusqlite, bundled); migrations by `PRAGMA user_version`.
//! - **History** holds which host was opened and when, never output or keystrokes (D7).
//! - **Backups**: a copy each day the store changes, the last [`KEEP_BACKUPS`] kept.
//! - **Export / Import**: every connection as one TOML file; Import merges by id.
//!
//! P1-P2 keep a folder as a name (the config's groups, or one typed for a Skein host); per-host
//! settings, pins and tunnels stay in hosts.toml and tunnels.toml, keyed by name (decision 4).

pub mod folders;
pub mod sync;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The store's file, beside `hosts.toml`.
pub const FILE: &str = "skein.db";
/// Daily copies kept in `backups/`.
pub const KEEP_BACKUPS: usize = 7;
const SCHEMA: i64 = 1;

/// Who owns a host's ssh fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Owner {
    /// A block of the user's ssh config: Skein follows it.
    Config,
    /// Skein's, written into `config.d/skein.conf`.
    Written,
    /// Skein's, written nowhere.
    Skein,
}

impl Owner {
    pub fn as_str(self) -> &'static str {
        match self {
            Owner::Config => "config",
            Owner::Written => "written",
            Owner::Skein => "skein",
        }
    }
    fn parse(s: &str) -> Owner {
        match s {
            "written" => Owner::Written,
            "skein" => Owner::Skein,
            _ => Owner::Config,
        }
    }
}

/// Whether the store and the ssh config agree on a host (PLAN.md, the sync table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    InStep,
    /// Its block is gone from the config: kept, dimmed, until the user chooses.
    Missing,
    /// Its block in `config.d/skein.conf` is not what Skein wrote.
    Edited,
    /// A config block took the name of this Skein-only host.
    Clash,
}

impl LinkState {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkState::InStep => "in_step",
            LinkState::Missing => "missing",
            LinkState::Edited => "edited",
            LinkState::Clash => "clash",
        }
    }
    fn parse(s: &str) -> LinkState {
        match s {
            "missing" => LinkState::Missing,
            "edited" => LinkState::Edited,
            "clash" => LinkState::Clash,
            _ => LinkState::InStep,
        }
    }
}

/// The ssh fields Skein knows of a host: the block's (a cache, for a config host) or Skein's
/// own. Everything else comes from `ssh -G` (D4).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
}

impl SshFields {
    /// From a block's options as written (the first line of each keyword, as OpenSSH reads it).
    pub fn from_options(options: &[(String, String)]) -> Self {
        let get = |key: &str| options.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
        SshFields {
            host_name: get("hostname"),
            user: get("user"),
            // Port 22 is no port line's worth: Skein writes none for it.
            port: get("port").and_then(|p| p.parse().ok()).filter(|p| *p != 22),
            identity_file: get("identityfile"),
            proxy_jump: get("proxyjump"),
        }
    }

    /// As `(keyword, value)` lines, in the order Skein writes them; empty fields left out.
    pub fn options(&self) -> Vec<(String, String)> {
        let mut o = Vec::new();
        if let Some(v) = &self.host_name {
            o.push(("HostName".into(), v.clone()));
        }
        if let Some(v) = &self.user {
            o.push(("User".into(), v.clone()));
        }
        if let Some(p) = self.port.filter(|p| *p != 22) {
            o.push(("Port".into(), p.to_string()));
        }
        if let Some(v) = &self.identity_file {
            o.push(("IdentityFile".into(), v.clone()));
        }
        if let Some(v) = &self.proxy_jump {
            o.push(("ProxyJump".into(), v.clone()));
        }
        o
    }

    /// Empty strings become none, ports 22 none, values trimmed: two forms of one host compare
    /// equal.
    pub fn normalized(&self) -> Self {
        let t = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        SshFields {
            host_name: t(&self.host_name),
            user: t(&self.user),
            port: self.port.filter(|p| *p != 22 && *p != 0),
            identity_file: t(&self.identity_file),
            proxy_jump: t(&self.proxy_jump),
        }
    }
}

/// One connection with its ssh link.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    /// The name it is listed and connected by (the config's alias for a config host).
    pub name: String,
    /// `ssh` (P1-P2); local, command and mosh come with P3.
    pub kind: String,
    pub folder: Option<String>,
    pub title: Option<String>,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub text_color: Option<String>,
    pub notes: Option<String>,
    /// How it opens: `terminal`, or `files` (file hosts, SKEIN-41).
    pub open_as: String,
    /// The kind's own fields as stored (JSON); for ssh, [`Connection::ssh`] reads them.
    pub params: serde_json::Value,
    pub ssh: SshFields,
    /// For ssh, from its link; every other kind is Skein's only.
    pub owner: Owner,
    pub state: LinkState,
    /// The block's file and line, for a config or written host whose block was seen.
    pub file: Option<String>,
    pub line: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    /// When its block was last seen in the config.
    pub seen_at: Option<String>,
}

/// What a new connection is made of.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewConnection {
    pub name: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub ssh: SshFields,
    /// `ssh` when none (SKEIN-46: `mosh`, `local`, `command`).
    #[serde(default)]
    pub kind: Option<String>,
    /// A kind's own fields (a local shell's, a command's); ssh and mosh use `ssh`.
    #[serde(default)]
    pub params: Option<serde_json::Value>,
}

/// A recent connection, for Quick connect (SKEIN-40).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    /// What was opened: a host's name or a typed `user@host:port`.
    pub target: String,
    pub opened_at: String,
    pub times: i64,
}

/// For Settings › Connections.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreInfo {
    pub path: String,
    pub bytes: u64,
    pub connections: i64,
    pub skein_only: i64,
    pub backups_dir: String,
    pub backups: Vec<String>,
}

pub struct Store {
    db: rusqlite::Connection,
    path: Option<PathBuf>,
}

fn err(e: impl std::fmt::Display) -> String {
    format!("skein.db: {e}")
}

/// Now, as stored: `2026-12-15T19:46:03Z`.
pub fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Today on this computer, for the daily backup's name: `2026-12-15`.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// A new id: 26 characters of Crockford base32, the time first (a ULID's layout), so ids sort by
/// creation.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let ms = chrono::Utc::now().timestamp_millis().max(0) as u128;
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    let r1 = h.finish();
    h.write_u64(r1);
    let r2 = h.finish();
    let random = ((r1 as u128) << 16) ^ (r2 as u128 & 0xffff);
    let mut n: u128 = ((ms & 0xffff_ffff_ffff) << 80) | (random & ((1u128 << 80) - 1));
    let mut out = [0u8; 26];
    for c in out.iter_mut().rev() {
        *c = ALPHABET[(n & 31) as usize];
        n >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("ascii")
}

/// A name Skein keeps: one word, as an ssh alias (`sshconfig::write::check_alias`).
pub fn check_name(name: &str) -> Result<(), String> {
    crate::sshconfig::write::check_alias(name)
}

const COLUMNS: &str = "c.id, c.name, c.kind, c.folder, c.title, c.icon, c.icon_color, c.text_color, c.notes, c.params, \
     l.owner, l.state, l.file, l.line, c.created_at, c.updated_at, l.seen_at, c.open_as";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Connection> {
    let params: String = r.get(9)?;
    let kind: String = r.get(2)?;
    let raw: serde_json::Value = serde_json::from_str(&params).unwrap_or(serde_json::Value::Null);
    Ok(Connection {
        id: r.get(0)?,
        name: r.get(1)?,
        // ssh and mosh reach a host by the same fields.
        ssh: if kind == "ssh" || kind == "mosh" { serde_json::from_value(raw.clone()).unwrap_or_default() } else { SshFields::default() },
        kind,
        folder: r.get(3)?,
        title: r.get(4)?,
        icon: r.get(5)?,
        icon_color: r.get(6)?,
        text_color: r.get(7)?,
        notes: r.get(8)?,
        open_as: r.get(17)?,
        params: raw,
        // No link: a kind that is not ssh, always Skein's.
        owner: r.get::<_, Option<String>>(10)?.map_or(Owner::Skein, |o| Owner::parse(&o)),
        state: LinkState::parse(&r.get::<_, Option<String>>(11)?.unwrap_or_default()),
        file: r.get(12)?,
        line: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        seen_at: r.get(16)?,
    })
}

impl Store {
    /// Opens (or creates) the store at `path`. The second value says whether it was created
    /// now: the first start (PLAN.md), when the caller backs up hosts.toml and tunnels.toml.
    pub fn open(path: &Path) -> Result<(Store, bool), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
        let created = !path.exists();
        let db = rusqlite::Connection::open(path).map_err(err)?;
        #[cfg(unix)]
        if created {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let store = Store { db, path: Some(path.to_path_buf()) };
        store.db.busy_timeout(std::time::Duration::from_secs(5)).map_err(err)?;
        let _: String = store.db.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0)).map_err(err)?;
        store.migrate()?;
        Ok((store, created))
    }

    /// A store in memory (tests).
    pub fn memory() -> Store {
        let store = Store { db: rusqlite::Connection::open_in_memory().expect("sqlite in memory"), path: None };
        store.migrate().expect("schema");
        store
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn migrate(&self) -> Result<(), String> {
        self.db.execute_batch("PRAGMA foreign_keys = ON").map_err(err)?;
        let version: i64 = self.db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
        if version > SCHEMA {
            return Err(format!("skein.db is from a newer Skein (schema {version}, this one knows {SCHEMA})"));
        }
        if version < 1 {
            self.db
                .execute_batch(
                    "BEGIN;
                     CREATE TABLE connection (
                       id TEXT PRIMARY KEY,
                       name TEXT NOT NULL UNIQUE,
                       kind TEXT NOT NULL DEFAULT 'ssh',
                       folder TEXT,
                       position INTEGER NOT NULL DEFAULT 0,
                       title TEXT, icon TEXT, icon_color TEXT, text_color TEXT, tags TEXT, notes TEXT,
                       open_as TEXT NOT NULL DEFAULT 'terminal',
                       params TEXT NOT NULL DEFAULT '{}',
                       created_at TEXT NOT NULL,
                       updated_at TEXT NOT NULL
                     );
                     CREATE TABLE ssh_link (
                       connection_id TEXT PRIMARY KEY REFERENCES connection(id) ON DELETE CASCADE,
                       owner TEXT NOT NULL,
                       file TEXT,
                       line INTEGER,
                       state TEXT NOT NULL DEFAULT 'in_step',
                       seen_at TEXT
                     );
                     CREATE TABLE history (
                       id INTEGER PRIMARY KEY,
                       connection_id TEXT REFERENCES connection(id) ON DELETE SET NULL,
                       target TEXT NOT NULL,
                       opened_at TEXT NOT NULL,
                       closed_at TEXT,
                       exit INTEGER
                     );
                     CREATE INDEX history_opened ON history(opened_at);
                     -- Secrets by their keychain name only (D8): a file host's password
                     -- (role 'password', SKEIN-41), and what else a kind needs.
                     CREATE TABLE credential (
                       connection_id TEXT NOT NULL REFERENCES connection(id) ON DELETE CASCADE,
                       role TEXT NOT NULL,
                       keychain_name TEXT NOT NULL,
                       PRIMARY KEY (connection_id, role)
                     );
                     PRAGMA user_version = 1;
                     COMMIT;",
                )
                .map_err(err)?;
        }
        self.folder_tables()?;
        self.clear_file_folder()
    }

    /// Up to 0.4.10 a host in `config.d/skein.conf` was filed under "skein", the file's name
    /// (SKEIN-60): cleared once, so a folder given that name later stays. Noted in a table of its
    /// own, not in the schema's version, so an older Skein still opens the store.
    fn clear_file_folder(&self) -> Result<(), String> {
        const FIX: &str = "skein-file-folder";
        let tx = self.db.unchecked_transaction().map_err(err)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS applied_fix (name TEXT PRIMARY KEY)").map_err(err)?;
        if tx.execute("INSERT OR IGNORE INTO applied_fix (name) VALUES (?1)", [FIX]).map_err(err)? == 1 {
            tx.execute(
                "UPDATE connection SET folder = NULL WHERE folder = 'skein' AND kind = 'ssh'
                 AND id IN (SELECT connection_id FROM ssh_link WHERE owner IN ('written', 'skein'))",
                [],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    /// Every connection, in the order they were added.
    pub fn list(&self) -> Result<Vec<Connection>, String> {
        let sql = format!("SELECT {COLUMNS} FROM connection c LEFT JOIN ssh_link l ON l.connection_id = c.id ORDER BY c.position, c.created_at, c.id");
        let mut st = self.db.prepare(&sql).map_err(err)?;
        let rows = st.query_map([], row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    pub fn get(&self, id: &str) -> Result<Option<Connection>, String> {
        let sql = format!("SELECT {COLUMNS} FROM connection c LEFT JOIN ssh_link l ON l.connection_id = c.id WHERE c.id = ?1");
        self.db.query_row(&sql, [id], row).optional().map_err(err)
    }

    pub fn by_name(&self, name: &str) -> Result<Option<Connection>, String> {
        let sql = format!("SELECT {COLUMNS} FROM connection c LEFT JOIN ssh_link l ON l.connection_id = c.id WHERE c.name = ?1");
        self.db.query_row(&sql, [name], row).optional().map_err(err)
    }

    /// Adds an ssh connection with its owner; the name must be free.
    pub fn insert(&self, new: &NewConnection, owner: Owner, state: LinkState, file: Option<&str>, line: Option<i64>) -> Result<Connection, String> {
        check_name(&new.name)?;
        if self.by_name(&new.name)?.is_some() {
            return Err(format!("{} is already a host in Skein", new.name));
        }
        let id = new_id();
        let now = now();
        let params = serde_json::to_string(&new.ssh.normalized()).map_err(err)?;
        let seen = (owner != Owner::Skein && file.is_some()).then(|| now.clone());
        let tx = self.db.unchecked_transaction().map_err(err)?;
        tx.execute(
            "INSERT INTO connection (id, name, kind, folder, title, icon, notes, params, created_at, updated_at)
             VALUES (?1, ?2, 'ssh', ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![id, new.name, new.folder, new.title, new.icon, new.notes, params, now],
        )
        .map_err(err)?;
        tx.execute(
            "INSERT INTO ssh_link (connection_id, owner, file, line, state, seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, owner.as_str(), file, line, state.as_str(), seen],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        self.get(&id)?.ok_or_else(|| err("the new connection is not there"))
    }

    /// Adds a connection of a kind that is not ssh (SKEIN-46): Skein's only, no ssh link. Its
    /// fields are checked by the caller (`crate::connect::check_params`).
    pub fn insert_kind(&self, new: &NewConnection, kind: &str, params: &serde_json::Value) -> Result<Connection, String> {
        check_name(&new.name)?;
        if kind == "ssh" {
            return Err("an ssh host is added with its owner".into());
        }
        if self.by_name(&new.name)?.is_some() {
            return Err(format!("{} is already a host in Skein", new.name));
        }
        let id = new_id();
        let now = now();
        let text = serde_json::to_string(params).map_err(err)?;
        self.db
            .execute(
                "INSERT INTO connection (id, name, kind, folder, title, icon, notes, params, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![id, new.name, kind, new.folder, new.title, new.icon, new.notes, text, now],
            )
            .map_err(err)?;
        self.get(&id)?.ok_or_else(|| err("the new connection is not there"))
    }

    /// A connection's credential for `role` (SKEIN-41: `password`, the keychain name of a file
    /// host's password; `cert_pin`, a trusted FTPS certificate's SHA-256, not a secret).
    pub fn credential(&self, id: &str, role: &str) -> Result<Option<String>, String> {
        self.db
            .query_row("SELECT keychain_name FROM credential WHERE connection_id = ?1 AND role = ?2", params![id, role], |r| r.get(0))
            .optional()
            .map_err(err)
    }

    /// Sets (or, with None, removes) a connection's credential for `role`.
    pub fn set_credential(&self, id: &str, role: &str, value: Option<&str>) -> Result<(), String> {
        match value {
            Some(v) => self.db.execute(
                "INSERT INTO credential (connection_id, role, keychain_name) VALUES (?1, ?2, ?3)
                 ON CONFLICT (connection_id, role) DO UPDATE SET keychain_name = excluded.keychain_name",
                params![id, role, v],
            ),
            None => self.db.execute("DELETE FROM credential WHERE connection_id = ?1 AND role = ?2", params![id, role]),
        }
        .map_err(err)?;
        Ok(())
    }

    /// Sets a connection's own fields as stored (a kind that is not ssh).
    pub fn set_params(&self, id: &str, params: &serde_json::Value) -> Result<(), String> {
        let text = serde_json::to_string(params).map_err(err)?;
        self.db.execute("UPDATE connection SET params = ?2, updated_at = ?3 WHERE id = ?1", params![id, text, now()]).map_err(err)?;
        Ok(())
    }

    /// Sets a connection's ssh fields.
    pub fn set_ssh(&self, id: &str, ssh: &SshFields) -> Result<(), String> {
        let params = serde_json::to_string(&ssh.normalized()).map_err(err)?;
        self.db.execute("UPDATE connection SET params = ?2, updated_at = ?3 WHERE id = ?1", params![id, params, now()]).map_err(err)?;
        Ok(())
    }

    /// Sets the fields shown in the list (folder, title, icon, notes).
    pub fn set_look(&self, id: &str, folder: Option<&str>, title: Option<&str>, icon: Option<&str>, notes: Option<&str>) -> Result<(), String> {
        let t = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        self.db
            .execute(
                "UPDATE connection SET folder = ?2, title = ?3, icon = ?4, notes = ?5, updated_at = ?6 WHERE id = ?1",
                params![id, t(folder), t(title), t(icon), t(notes), now()],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn set_folder(&self, id: &str, folder: Option<&str>) -> Result<(), String> {
        self.db.execute("UPDATE connection SET folder = ?2, updated_at = ?3 WHERE id = ?1", params![id, folder, now()]).map_err(err)?;
        Ok(())
    }

    /// Sets the owner and state; `file` and `line` with them (none for a Skein-only host).
    pub fn set_link(&self, id: &str, owner: Owner, state: LinkState, file: Option<&str>, line: Option<i64>) -> Result<(), String> {
        if owner != Owner::Config {
            self.settle_folder(id)?;
        }
        self.db
            .execute(
                "UPDATE ssh_link SET owner = ?2, state = ?3, file = ?4, line = ?5 WHERE connection_id = ?1",
                params![id, owner.as_str(), state.as_str(), file, line],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn set_state(&self, id: &str, state: LinkState) -> Result<(), String> {
        self.db.execute("UPDATE ssh_link SET state = ?2 WHERE connection_id = ?1", params![id, state.as_str()]).map_err(err)?;
        Ok(())
    }

    /// The block was seen now, at `file:line`.
    fn seen(&self, id: &str, file: &str, line: i64, at: &str) -> Result<(), String> {
        self.db.execute("UPDATE ssh_link SET file = ?2, line = ?3, seen_at = ?4 WHERE connection_id = ?1", params![id, file, line, at]).map_err(err)?;
        Ok(())
    }

    /// Renames a connection; the new name must be free.
    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        check_name(name)?;
        if self.by_name(name)?.is_some_and(|c| c.id != id) {
            return Err(format!("{name} is already a host in Skein"));
        }
        self.db.execute("UPDATE connection SET name = ?2, updated_at = ?3 WHERE id = ?1", params![id, name, now()]).map_err(err)?;
        Ok(())
    }

    /// Removes a connection; its history stays, without it.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.db.execute("DELETE FROM connection WHERE id = ?1", [id]).map_err(err)?;
        Ok(())
    }

    /// `missing` and `found` are one host renamed in the config: `missing` takes `found`'s name,
    /// block and owner, keeps its own id, folder, look and history, and `found` goes. Returns the
    /// old and new names (hosts.toml and tunnels.toml follow them).
    pub fn merge_rename(&self, missing: &str, found: &str) -> Result<(String, String), String> {
        let m = self.get(missing)?.ok_or("that host is gone")?;
        let f = self.get(found)?.ok_or("that host is gone")?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        tx.execute("UPDATE history SET connection_id = ?1 WHERE connection_id = ?2", params![m.id, f.id]).map_err(err)?;
        tx.execute("DELETE FROM connection WHERE id = ?1", [&f.id]).map_err(err)?;
        let params = serde_json::to_string(&f.ssh).map_err(err)?;
        tx.execute("UPDATE connection SET name = ?2, params = ?3, updated_at = ?4 WHERE id = ?1", params![m.id, f.name, params, now()]).map_err(err)?;
        tx.execute(
            "UPDATE ssh_link SET owner = ?2, state = 'in_step', file = ?3, line = ?4, seen_at = ?5 WHERE connection_id = ?1",
            params![m.id, f.owner.as_str(), f.file, f.line, f.seen_at],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok((m.name, f.name))
    }

    // ----- History (D7: what was opened and when, nothing else) -----

    /// A session was opened; returns the row to close.
    pub fn record_open(&self, target: &str, connection: Option<&str>) -> Result<i64, String> {
        self.db
            .execute("INSERT INTO history (connection_id, target, opened_at) VALUES (?1, ?2, ?3)", params![connection, target, now()])
            .map_err(err)?;
        // Keep the table small: the last 2000 opens.
        let _ = self.db.execute("DELETE FROM history WHERE id <= (SELECT max(id) - 2000 FROM history)", []);
        Ok(self.db.last_insert_rowid())
    }

    pub fn record_close(&self, row: i64, exit: Option<i64>) -> Result<(), String> {
        self.db.execute("UPDATE history SET closed_at = ?2, exit = ?3 WHERE id = ?1", params![row, now(), exit]).map_err(err)?;
        Ok(())
    }

    /// The last targets opened, newest first, each once.
    pub fn recents(&self, limit: usize) -> Result<Vec<Recent>, String> {
        let mut st = self
            .db
            .prepare("SELECT target, max(opened_at) AS last, count(*) FROM history GROUP BY target ORDER BY last DESC, max(id) DESC LIMIT ?1")
            .map_err(err)?;
        let rows = st.query_map([limit as i64], |r| Ok(Recent { target: r.get(0)?, opened_at: r.get(1)?, times: r.get(2)? })).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// When each connection was last opened, by id.
    pub fn last_opened(&self) -> Result<std::collections::HashMap<String, String>, String> {
        let mut st = self.db.prepare("SELECT connection_id, max(opened_at) FROM history WHERE connection_id IS NOT NULL GROUP BY connection_id").map_err(err)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    }

    // ----- Backups -----

    /// Today's copy in `dir` (`skein-2026-12-15.db`) unless there is one; the last
    /// [`KEEP_BACKUPS`] are kept. Returns the copy made, if any.
    pub fn backup_daily(&self, dir: &Path, today: &str) -> Result<Option<PathBuf>, String> {
        let file = dir.join(format!("skein-{today}.db"));
        if file.exists() {
            return Ok(None);
        }
        self.backup_to(&file)?;
        prune_backups(dir, KEEP_BACKUPS);
        Ok(Some(file))
    }

    /// A copy of the store at `file`, through SQLite's backup API (safe while it is in use).
    pub fn backup_to(&self, file: &Path) -> Result<(), String> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let tmp = file.with_extension("db.tmp");
        let _ = std::fs::remove_file(&tmp);
        self.db.backup(rusqlite::MAIN_DB, &tmp, None::<fn(rusqlite::backup::Progress)>).map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, file).map_err(err)
    }

    pub fn info(&self, backups_dir: &Path) -> Result<StoreInfo, String> {
        let count = |sql: &str| -> Result<i64, String> { self.db.query_row(sql, [], |r| r.get(0)).map_err(err) };
        let path = self.path.clone().unwrap_or_default();
        let bytes = ["", "-wal"].iter().filter_map(|s| std::fs::metadata(format!("{}{s}", path.display())).ok()).map(|m| m.len()).sum();
        Ok(StoreInfo {
            path: path.display().to_string(),
            bytes,
            connections: count("SELECT count(*) FROM connection")?,
            skein_only: count("SELECT count(*) FROM ssh_link WHERE owner = 'skein'")?,
            backups_dir: backups_dir.display().to_string(),
            backups: list_backups(backups_dir).iter().rev().filter_map(|p| p.file_name()?.to_str().map(str::to_string)).collect(),
        })
    }

    // ----- Export / Import -----

    /// Every connection as TOML (names of secrets only, no history).
    pub fn export_toml(&self) -> Result<String, String> {
        let list = self.list()?;
        let folders = self.folders()?;
        // Each host's folder as the list shows it (a config host's last heading is in `folder`).
        let connection = list.iter().map(|c| Exported { folder: folders.of(c, c.folder.as_deref()), ..Exported::from(c) }).collect();
        let file = ExportFile { version: 1, folders: folders.all(std::iter::empty()), connection };
        let body = toml::to_string_pretty(&file).map_err(err)?;
        Ok(format!(
            "# Skein's connections, exported {}. Import… in Settings › Connections merges them by id.\n# A config host's ssh fields are a copy: its block in ~/.ssh/config is what counts.\n\n{body}",
            now()
        ))
    }

    /// Merges an export: a known id is updated (its name too, when free), a new one added. A new
    /// one whose name is taken is left out and said.
    pub fn import_toml(&self, text: &str) -> Result<ImportReport, String> {
        let file: ExportFile = toml::from_str(text).map_err(|e| format!("not a Skein export: {e}"))?;
        if file.version != 1 {
            return Err(format!("export version {} is not known to this Skein", file.version));
        }
        let mut report = ImportReport::default();
        for f in &file.folders {
            match folders::clean(Some(f)) {
                Ok(Some(f)) => self.add_folder(&f)?,
                Ok(None) => {}
                Err(e) => report.skipped.push(e),
            }
        }
        for c in file.connection {
            if !crate::connect::KINDS.contains(&c.kind.as_str()) {
                report.skipped.push(format!("{}: kind {} is not known to this Skein", c.name, c.kind));
                continue;
            }
            if let Err(e) = check_name(&c.name) {
                report.skipped.push(e);
                continue;
            }
            match self.get(&c.id)? {
                Some(old) => {
                    if old.name != c.name {
                        if let Err(e) = self.rename(&old.id, &c.name) {
                            report.skipped.push(format!("{}: kept as {} ({e})", c.name, old.name));
                        }
                    }
                    self.set_look(&old.id, c.folder.as_deref(), c.title.as_deref(), c.icon.as_deref(), c.notes.as_deref())?;
                    // A config host's fields follow its block; only Skein's own are taken.
                    if old.kind != c.kind {
                        report.skipped.push(format!("{}: a {} here, a {} in the file: its fields kept", c.name, old.kind, c.kind));
                    } else if crate::connect::own_params(&c.kind) {
                        self.set_params(&old.id, &c.params)?;
                    } else if old.owner != Owner::Config {
                        self.set_ssh(&old.id, &c.ssh)?;
                    }
                    report.updated += 1;
                }
                None if self.by_name(&c.name)?.is_some() => {
                    report.skipped.push(format!("{}: a different host here has that name", c.name));
                }
                None if c.kind != "ssh" => {
                    let new = NewConnection { name: c.name.clone(), folder: c.folder.clone(), title: c.title.clone(), icon: c.icon.clone(), notes: c.notes.clone(), ..Default::default() };
                    let params = if crate::connect::own_params(&c.kind) { c.params.clone() } else { serde_json::to_value(c.ssh.normalized()).map_err(err)? };
                    let made = self.insert_kind(&new, &c.kind, &params)?;
                    // The id from the file, so a second import updates it.
                    self.db.execute("UPDATE connection SET id = ?2 WHERE id = ?1", params![made.id, c.id]).map_err(err)?;
                    report.added += 1;
                }
                None => {
                    let now = now();
                    let params = serde_json::to_string(&c.ssh.normalized()).map_err(err)?;
                    let tx = self.db.unchecked_transaction().map_err(err)?;
                    tx.execute(
                        "INSERT INTO connection (id, name, kind, folder, title, icon, icon_color, text_color, notes, params, created_at, updated_at)
                         VALUES (?1, ?2, 'ssh', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                        params![c.id, c.name, c.folder, c.title, c.icon, c.icon_color, c.text_color, c.notes, params, now],
                    )
                    .map_err(err)?;
                    // Another machine's config host is a Skein host here until a block of that
                    // name shows up (the sync then asks to link them).
                    let owner = if c.owner == Owner::Config { Owner::Skein } else { c.owner };
                    let state = if owner == Owner::Written { LinkState::Missing } else { LinkState::InStep };
                    tx.execute(
                        "INSERT INTO ssh_link (connection_id, owner, state) VALUES (?1, ?2, ?3)",
                        params![c.id, owner.as_str(), state.as_str()],
                    )
                    .map_err(err)?;
                    tx.commit().map_err(err)?;
                    report.added += 1;
                }
            }
        }
        Ok(report)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: usize,
    pub updated: usize,
    pub skipped: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ExportFile {
    version: u32,
    /// The folders made in Skein, empty ones too (SKEIN-62).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders: Vec<String>,
    #[serde(default)]
    connection: Vec<Exported>,
}

#[derive(Serialize, Deserialize)]
struct Exported {
    id: String,
    name: String,
    #[serde(default = "ssh_kind")]
    kind: String,
    owner: Owner,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    #[serde(default)]
    ssh: SshFields,
    /// A local shell's or a command's fields (SKEIN-46).
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    params: serde_json::Value,
}

fn ssh_kind() -> String {
    "ssh".into()
}

impl From<&Connection> for Exported {
    fn from(c: &Connection) -> Self {
        Exported {
            id: c.id.clone(),
            name: c.name.clone(),
            kind: c.kind.clone(),
            owner: c.owner,
            folder: c.folder.clone(),
            title: c.title.clone(),
            icon: c.icon.clone(),
            icon_color: c.icon_color.clone(),
            text_color: c.text_color.clone(),
            notes: c.notes.clone(),
            ssh: c.ssh.clone(),
            params: if crate::connect::own_params(&c.kind) { c.params.clone() } else { serde_json::Value::Null },
        }
    }
}

/// The daily copies in `dir`, oldest first.
fn list_backups(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("skein-") && n.ends_with(".db")))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn prune_backups(dir: &Path, keep: usize) {
    let files = list_backups(dir);
    if files.len() > keep {
        for f in &files[..files.len() - keep] {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// The first start (PLAN.md): a copy of hosts.toml and tunnels.toml before the store exists, in
/// `backups/` beside them (`hosts.toml.before-store`). Nothing is changed in them.
pub fn first_start_backup(settings_dir: &Path) -> Vec<PathBuf> {
    let dir = settings_dir.join("backups");
    let mut made = Vec::new();
    for name in ["hosts.toml", "tunnels.toml"] {
        let from = settings_dir.join(name);
        if from.is_file() {
            let to = dir.join(format!("{name}.before-store"));
            if std::fs::create_dir_all(&dir).is_ok() && !to.exists() && std::fs::copy(&from, &to).is_ok() {
                made.push(to);
            }
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(name: &str, host: &str) -> NewConnection {
        NewConnection { name: name.into(), ssh: SshFields { host_name: Some(host.into()), ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn credentials_are_set_replaced_removed_and_go_with_their_connection() {
        let s = Store::memory();
        let c = s.insert_kind(&NewConnection { name: "nas-ftp".into(), ..Default::default() }, "ftp", &serde_json::json!({})).unwrap();
        assert_eq!(s.credential(&c.id, "password").unwrap(), None);
        s.set_credential(&c.id, "password", Some("ftp-nas-ftp")).unwrap();
        s.set_credential(&c.id, "cert_pin", Some("ab:cd")).unwrap();
        s.set_credential(&c.id, "cert_pin", Some("ef:01")).unwrap();
        assert_eq!(s.credential(&c.id, "password").unwrap().as_deref(), Some("ftp-nas-ftp"));
        assert_eq!(s.credential(&c.id, "cert_pin").unwrap().as_deref(), Some("ef:01"));
        s.set_credential(&c.id, "cert_pin", None).unwrap();
        assert_eq!(s.credential(&c.id, "cert_pin").unwrap(), None);
        s.delete(&c.id).unwrap();
        assert_eq!(s.credential(&c.id, "password").unwrap(), None, "deleted with its connection");
    }

    #[test]
    fn ids_are_26_characters_and_differ() {
        let a = new_id();
        let b = new_id();
        assert_eq!(a.len(), 26);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn a_connection_is_added_found_renamed_and_removed() {
        let s = Store::memory();
        let c = s.insert(&new("nas", "10.0.0.5"), Owner::Skein, LinkState::InStep, None, None).unwrap();
        assert_eq!(s.by_name("nas").unwrap().unwrap().id, c.id);
        assert_eq!(c.ssh.host_name.as_deref(), Some("10.0.0.5"));
        assert_eq!(c.owner, Owner::Skein);
        assert!(s.insert(&new("nas", "x"), Owner::Skein, LinkState::InStep, None, None).is_err(), "names are unique");
        assert!(s.insert(&new("bad name", "x"), Owner::Skein, LinkState::InStep, None, None).is_err());
        s.rename(&c.id, "nas-1").unwrap();
        assert!(s.by_name("nas").unwrap().is_none());
        s.delete(&c.id).unwrap();
        assert!(s.list().unwrap().is_empty());
    }

    #[test]
    fn fields_from_a_block_skip_port_22_and_keep_the_first_line() {
        let o = |k: &str, v: &str| (k.to_string(), v.to_string());
        let f = SshFields::from_options(&[o("HostName", "a"), o("hostname", "b"), o("Port", "22"), o("User", "me"), o("ProxyJump", "bastion")]);
        assert_eq!(f.host_name.as_deref(), Some("a"));
        assert_eq!(f.port, None);
        assert_eq!(f.user.as_deref(), Some("me"));
        assert_eq!(f.options().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["HostName", "User", "ProxyJump"]);
    }

    #[test]
    fn the_folder_named_after_skeins_file_is_cleared_once() {
        let s = Store::memory();
        let add = |name: &str, owner, folder: &str| {
            let c = s.insert(&new(name, "x"), owner, LinkState::InStep, None, None).unwrap();
            s.set_folder(&c.id, Some(folder)).unwrap();
        };
        add("synced", Owner::Written, "skein");
        add("kept", Owner::Skein, "skein");
        add("filed", Owner::Written, "Lab");
        add("theirs", Owner::Config, "skein");
        let folder = |name: &str| s.by_name(name).unwrap().unwrap().folder;
        // As a store from 0.4.10: the fix not noted yet.
        s.db.execute_batch("DROP TABLE applied_fix").unwrap();
        s.migrate().unwrap();
        assert_eq!((folder("synced"), folder("kept")), (None, None));
        assert_eq!((folder("filed").as_deref(), folder("theirs").as_deref()), (Some("Lab"), Some("skein")));
        // A folder the user names so afterwards stays.
        s.set_folder(&s.by_name("synced").unwrap().unwrap().id, Some("skein")).unwrap();
        s.migrate().unwrap();
        assert_eq!(folder("synced").as_deref(), Some("skein"));
    }

    #[test]
    fn history_gives_recents_newest_first_each_once() {
        let s = Store::memory();
        let c = s.insert(&new("web-1", "w"), Owner::Skein, LinkState::InStep, None, None).unwrap();
        let r = s.record_open("web-1", Some(&c.id)).unwrap();
        s.record_close(r, Some(0)).unwrap();
        s.record_open("me@box:2222", None).unwrap();
        s.record_open("web-1", Some(&c.id)).unwrap();
        let rec = s.recents(10).unwrap();
        assert_eq!(rec.iter().map(|r| r.target.as_str()).collect::<Vec<_>>(), ["web-1", "me@box:2222"]);
        assert_eq!(rec[0].times, 2);
        assert!(s.last_opened().unwrap().contains_key(&c.id));
        // Removing the host keeps its history, without it.
        s.delete(&c.id).unwrap();
        assert_eq!(s.recents(10).unwrap().len(), 2);
    }

    #[test]
    fn a_rename_keeps_the_old_hosts_id_and_history_with_the_new_name() {
        let s = Store::memory();
        let old = s.insert(&new("db", "10.0.0.9"), Owner::Config, LinkState::Missing, None, None).unwrap();
        s.set_folder(&old.id, Some("Prod")).unwrap();
        s.record_open("db", Some(&old.id)).unwrap();
        let found = s.insert(&new("db-1", "10.0.0.9"), Owner::Config, LinkState::InStep, Some("/c"), Some(4)).unwrap();
        s.record_open("db-1", Some(&found.id)).unwrap();
        assert_eq!(s.merge_rename(&old.id, &found.id).unwrap(), ("db".to_string(), "db-1".to_string()));
        let list = s.list().unwrap();
        assert_eq!(list.len(), 1);
        let c = &list[0];
        assert_eq!((c.id.as_str(), c.name.as_str(), c.folder.as_deref()), (old.id.as_str(), "db-1", Some("Prod")));
        assert_eq!((c.state, c.file.as_deref(), c.line), (LinkState::InStep, Some("/c"), Some(4)));
        assert_eq!(s.last_opened().unwrap().len(), 1);
    }

    #[test]
    fn export_then_import_merges_by_id() {
        let a = Store::memory();
        let c = a.insert(&new("nas", "10.0.0.5"), Owner::Skein, LinkState::InStep, None, None).unwrap();
        a.set_look(&c.id, Some("Home"), Some("The NAS"), Some("hard-drive"), None).unwrap();
        a.insert(&new("gitea", "10.0.0.6"), Owner::Config, LinkState::InStep, Some("/c"), Some(1)).unwrap();
        let text = a.export_toml().unwrap();
        assert!(text.contains("name = \"nas\""), "{text}");

        let b = Store::memory();
        b.insert(&new("gitea", "elsewhere"), Owner::Config, LinkState::InStep, None, None).unwrap();
        let r = b.import_toml(&text).unwrap();
        assert_eq!((r.added, r.updated), (1, 0));
        assert_eq!(r.skipped.len(), 1, "gitea here is another host: {:?}", r.skipped);
        let nas = b.by_name("nas").unwrap().unwrap();
        assert_eq!((nas.id.as_str(), nas.folder.as_deref(), nas.owner), (c.id.as_str(), Some("Home"), Owner::Skein));

        // Again: the same ids are updated, nothing added.
        let r = b.import_toml(&text).unwrap();
        assert_eq!((r.added, r.updated), (0, 1));
        assert!(b.import_toml("version = 9").is_err());
    }

    #[test]
    fn every_kind_exports_and_imports_with_its_fields() {
        let a = Store::memory();
        let n = |name: &str| NewConnection { name: name.into(), folder: Some("Here".into()), ..Default::default() };
        let w = a.insert_kind(&n("work"), "local", &serde_json::json!({ "shell": "/bin/zsh", "env": { "AWS_PROFILE": "work" } })).unwrap();
        a.insert_kind(&n("pod"), "command", &serde_json::json!({ "program": "kubectl", "args": ["exec", "-it", "web-0", "--", "bash"] })).unwrap();
        a.insert_kind(&n("phone"), "mosh", &serde_json::json!({ "hostName": "10.0.0.7" })).unwrap();
        assert_eq!(a.by_name("phone").unwrap().unwrap().ssh.host_name.as_deref(), Some("10.0.0.7"), "mosh reads the ssh fields");
        // A file host keeps its own fields, as a local shell does (SKEIN-41).
        a.insert_kind(&n("nas"), "ftp", &serde_json::json!({ "host": "nas.local", "port": 21, "user": "backup", "tls": "explicit", "passive": true })).unwrap();
        assert!(a.insert_kind(&n("x"), "ssh", &serde_json::json!({})).is_err());
        let text = a.export_toml().unwrap();
        let b = Store::memory();
        let r = b.import_toml(&text).unwrap();
        assert_eq!((r.added, r.updated, r.skipped.len()), (4, 0, 0), "{:?}", r.skipped);
        let w2 = b.by_name("work").unwrap().unwrap();
        assert_eq!((w2.id.as_str(), w2.kind.as_str(), w2.owner), (w.id.as_str(), "local", Owner::Skein));
        assert_eq!(w2.params["env"]["AWS_PROFILE"], "work");
        assert_eq!(b.by_name("pod").unwrap().unwrap().params["args"][4], "bash");
        assert_eq!(b.by_name("phone").unwrap().unwrap().ssh.host_name.as_deref(), Some("10.0.0.7"));
        let nas = b.by_name("nas").unwrap().unwrap();
        assert_eq!((nas.kind.as_str(), &nas.params["host"], &nas.params["user"]), ("ftp", &serde_json::json!("nas.local"), &serde_json::json!("backup")));
        // Again: updated by id.
        let r = b.import_toml(&text).unwrap();
        assert_eq!((r.added, r.updated), (0, 4));
    }

    #[test]
    fn a_daily_backup_is_made_once_a_day_and_seven_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let (s, created) = Store::open(&tmp.path().join(FILE)).unwrap();
        assert!(created);
        s.insert(&new("nas", "n"), Owner::Skein, LinkState::InStep, None, None).unwrap();
        let dir = tmp.path().join("backups");
        for d in 1..=9 {
            assert!(s.backup_daily(&dir, &format!("2026-12-{d:02}")).unwrap().is_some());
        }
        assert!(s.backup_daily(&dir, "2026-12-09").unwrap().is_none(), "one a day");
        let kept = list_backups(&dir);
        assert_eq!(kept.len(), KEEP_BACKUPS);
        assert!(kept[0].ends_with("skein-2026-12-03.db"));
        // A copy opens as a store with the host in it.
        let (copy, created) = Store::open(&kept[6]).unwrap();
        assert!(!created);
        assert!(copy.by_name("nas").unwrap().is_some());
        drop(s);
        let (again, created) = Store::open(&tmp.path().join(FILE)).unwrap();
        assert!(!created);
        assert_eq!(again.list().unwrap().len(), 1);
        let info = again.info(&dir).unwrap();
        assert_eq!((info.connections, info.skein_only, info.backups.len()), (1, 1, KEEP_BACKUPS));
    }

    #[test]
    fn the_first_start_copies_hosts_and_tunnels_once() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("hosts.toml"), "[app]\npinned = [\"a\"]\n").unwrap();
        let made = first_start_backup(tmp.path());
        assert_eq!(made.len(), 1);
        assert!(made[0].ends_with("backups/hosts.toml.before-store"));
        std::fs::write(tmp.path().join("hosts.toml"), "changed").unwrap();
        assert!(first_start_backup(tmp.path()).is_empty(), "the first copy is kept");
        assert_eq!(std::fs::read_to_string(&made[0]).unwrap(), "[app]\npinned = [\"a\"]\n");
    }
}
