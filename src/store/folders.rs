//! Where each host is listed (SKEIN-62; owner, 2026-12-22: "go with A"): the sidebar's folders.
//!
//! A folder is a name. A config host's is its heading in the ssh config, until it is moved in
//! Skein; Skein remembers the move and never writes the file. Three small tables, each its own so
//! that an older Skein still opens the store (it ignores them):
//!
//! - `moved`: a host put somewhere else than its heading says (a null folder: under "Hosts");
//! - `heading_folder`: a heading renamed in Skein, or deleted (null), for every host under it now
//!   or later;
//! - `own_folder`: the folders made in Skein, which stay when they are empty.
//!
//! A host Skein keeps or writes has its folder in `connection.folder`, as before.

use super::{err, now, Connection, Owner, Store};
use rusqlite::params;
use std::collections::HashMap;

/// The list's name for the hosts in no folder: never a folder's own name.
pub const NO_FOLDER: &str = "Hosts";
const MAX_LEN: usize = 80;

/// A folder's name as typed: trimmed; none when empty or the name of the hosts in no folder.
pub fn clean(name: Option<&str>) -> Result<Option<String>, String> {
    let Some(n) = name.map(str::trim).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(NO_FOLDER)) else { return Ok(None) };
    if n.chars().any(char::is_control) {
        return Err("a folder's name is one line".into());
    }
    if n.chars().count() > MAX_LEN {
        return Err(format!("a folder's name is {MAX_LEN} characters at most"));
    }
    Ok(Some(n.to_string()))
}

/// What Skein remembers about folders, read at once.
#[derive(Clone, Debug, Default)]
pub struct Folders {
    moved: HashMap<String, Option<String>>,
    headings: HashMap<String, Option<String>>,
    /// The folders made in Skein, in the order they were made.
    own: Vec<String>,
}

impl Folders {
    /// The folder a heading of the config is shown as.
    pub fn of_heading(&self, heading: Option<&str>) -> Option<String> {
        let h = heading?;
        self.headings.get(h).cloned().unwrap_or_else(|| Some(h.to_string()))
    }

    /// The folder a host is listed in. `heading`: its block's in the config, if it has one.
    pub fn of(&self, c: &Connection, heading: Option<&str>) -> Option<String> {
        if let Some(f) = self.moved.get(&c.id) {
            return f.clone();
        }
        match c.owner {
            Owner::Config => self.of_heading(heading),
            _ => c.folder.clone().or_else(|| self.of_heading(heading)),
        }
    }

    /// Every folder there is, the config's in its order, then Skein's own; empty ones too.
    pub fn all<'a>(&self, headings: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in headings.filter_map(|h| self.of_heading(Some(h))).chain(self.own.iter().cloned()) {
            if !out.contains(&f) {
                out.push(f);
            }
        }
        out
    }
}

impl Store {
    pub(super) fn folder_tables(&self) -> Result<(), String> {
        self.db
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS moved (
                   connection_id TEXT PRIMARY KEY REFERENCES connection(id) ON DELETE CASCADE,
                   folder TEXT
                 );
                 CREATE TABLE IF NOT EXISTS heading_folder (heading TEXT PRIMARY KEY, folder TEXT);
                 CREATE TABLE IF NOT EXISTS own_folder (position INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE);",
            )
            .map_err(err)
    }

    pub fn folders(&self) -> Result<Folders, String> {
        let pairs = |sql: &str| -> Result<HashMap<String, Option<String>>, String> {
            let mut st = self.db.prepare(sql).map_err(err)?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
            rows.collect::<Result<_, _>>().map_err(err)
        };
        let mut st = self.db.prepare("SELECT name FROM own_folder ORDER BY position").map_err(err)?;
        let own = st.query_map([], |r| r.get(0)).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
        Ok(Folders {
            moved: pairs("SELECT connection_id, folder FROM moved")?,
            headings: pairs("SELECT heading, folder FROM heading_folder")?,
            own,
        })
    }

    /// Keeps a folder made in Skein, so it stays when it is empty; one already kept stays as it is.
    pub fn add_folder(&self, name: &str) -> Result<(), String> {
        self.db.execute("INSERT OR IGNORE INTO own_folder (name) VALUES (?1)", [name]).map_err(err)?;
        Ok(())
    }

    /// Lists a host in `folder` (none: under "Hosts"), where its block's `heading` says otherwise.
    pub fn place(&self, id: &str, folder: Option<&str>, heading: Option<&str>) -> Result<(), String> {
        let c = self.get(id)?.ok_or("that host is gone")?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        tx.execute("DELETE FROM moved WHERE connection_id = ?1", [id]).map_err(err)?;
        if c.owner != Owner::Config {
            tx.execute("UPDATE connection SET folder = ?2, updated_at = ?3 WHERE id = ?1", params![id, folder, now()]).map_err(err)?;
        }
        // What it is without a move; a written host in no folder falls back to its heading.
        let here = Connection { folder: folder.map(str::to_string), ..c };
        if self.folders()?.of(&here, heading).as_deref() != folder {
            tx.execute("INSERT INTO moved (connection_id, folder) VALUES (?1, ?2)", params![id, folder]).map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    /// Lists a config host under its heading again, by the heading's own name.
    pub fn follow_heading(&self, id: &str, heading: Option<&str>) -> Result<(), String> {
        self.place(id, heading, heading)
    }

    /// Renames a folder (`to` none: deletes it, its hosts going under "Hosts"). `headings`: the
    /// config's. Nothing is written to the ssh config.
    pub fn rename_folder<'a>(&self, from: &str, to: Option<&str>, headings: impl Iterator<Item = &'a str>) -> Result<(), String> {
        let folders = self.folders()?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        for h in headings.filter(|h| folders.of_heading(Some(h)).as_deref() == Some(from)) {
            if to == Some(h) {
                tx.execute("DELETE FROM heading_folder WHERE heading = ?1", [h]).map_err(err)?;
            } else {
                tx.execute("INSERT OR REPLACE INTO heading_folder (heading, folder) VALUES (?1, ?2)", params![h, to]).map_err(err)?;
            }
        }
        tx.execute("UPDATE moved SET folder = ?2 WHERE folder = ?1", params![from, to]).map_err(err)?;
        tx.execute(
            "UPDATE connection SET folder = ?2 WHERE folder = ?1
             AND id NOT IN (SELECT connection_id FROM ssh_link WHERE owner = 'config')",
            params![from, to],
        )
        .map_err(err)?;
        match to {
            Some(to) => tx.execute("UPDATE OR REPLACE own_folder SET name = ?2 WHERE name = ?1", params![from, to]),
            None => tx.execute("DELETE FROM own_folder WHERE name = ?1", [from]),
        }
        .map_err(err)?;
        tx.commit().map_err(err)
    }

    /// A config host becomes Skein's: the folder it is listed in is its own from now on.
    pub(super) fn settle_folder(&self, id: &str) -> Result<(), String> {
        let Some(c) = self.get(id)?.filter(|c| c.owner == Owner::Config) else { return Ok(()) };
        // Its last heading is what the sync copied into `folder`.
        let folder = self.folders()?.of(&c, c.folder.as_deref());
        self.db.execute("UPDATE connection SET folder = ?2 WHERE id = ?1", params![id, folder]).map_err(err)?;
        self.db.execute("DELETE FROM moved WHERE connection_id = ?1", [id]).map_err(err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LinkState, NewConnection};
    use super::*;

    fn add(s: &Store, name: &str, owner: Owner, folder: Option<&str>) -> String {
        let new = NewConnection { name: name.into(), folder: folder.map(str::to_string), ..Default::default() };
        s.insert(&new, owner, LinkState::InStep, None, None).unwrap().id
    }
    fn folder(s: &Store, id: &str, heading: Option<&str>) -> Option<String> {
        s.folders().unwrap().of(&s.get(id).unwrap().unwrap(), heading)
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean(Some("  Lab ")).unwrap().as_deref(), Some("Lab"));
        assert_eq!(clean(Some(" ")).unwrap(), None);
        assert_eq!(clean(Some("hosts")).unwrap(), None);
        assert_eq!(clean(None).unwrap(), None);
        assert!(clean(Some("a\nb")).is_err());
        assert!(clean(Some(&"x".repeat(81))).is_err());
    }

    #[test]
    fn a_config_host_follows_its_heading_until_moved_and_again_after() {
        let s = Store::memory();
        let id = add(&s, "web1", Owner::Config, Some("Bare"));
        assert_eq!(folder(&s, &id, Some("Bare")).as_deref(), Some("Bare"));
        s.place(&id, Some("Lab"), Some("Bare")).unwrap();
        // Another heading in the file later: the move stays.
        assert_eq!(folder(&s, &id, Some("Rack")).as_deref(), Some("Lab"));
        s.place(&id, None, Some("Bare")).unwrap();
        assert_eq!(folder(&s, &id, Some("Bare")), None);
        s.follow_heading(&id, Some("Bare")).unwrap();
        assert!(s.folders().unwrap().moved.is_empty(), "back where the file says: nothing to remember");
        assert_eq!(folder(&s, &id, Some("Rack")).as_deref(), Some("Rack"));
    }

    #[test]
    fn a_written_host_in_no_folder_stays_out_of_its_files_heading() {
        let s = Store::memory();
        let id = add(&s, "nas", Owner::Written, Some("Lab"));
        s.place(&id, None, Some("Rack")).unwrap();
        assert_eq!(folder(&s, &id, Some("Rack")), None);
        s.place(&id, Some("Lab"), Some("Rack")).unwrap();
        assert_eq!(folder(&s, &id, Some("Rack")).as_deref(), Some("Lab"));
        assert!(s.folders().unwrap().moved.is_empty());
    }

    #[test]
    fn a_renamed_heading_is_renamed_for_its_later_hosts_too() {
        let s = Store::memory();
        let web = add(&s, "web1", Owner::Config, Some("Bare"));
        let nas = add(&s, "nas", Owner::Skein, Some("Bare"));
        let db = add(&s, "db-1", Owner::Config, Some("Rack"));
        s.place(&db, Some("Bare"), Some("Rack")).unwrap();
        let heads = || ["Bare", "Rack"].into_iter();
        s.rename_folder("Bare", Some("Metal"), heads()).unwrap();
        for (id, h) in [(&web, Some("Bare")), (&nas, None), (&db, Some("Rack"))] {
            assert_eq!(folder(&s, id, h).as_deref(), Some("Metal"));
        }
        let later = add(&s, "web2", Owner::Config, Some("Bare"));
        assert_eq!(folder(&s, &later, Some("Bare")).as_deref(), Some("Metal"));
        assert_eq!(s.folders().unwrap().all(heads()), ["Metal", "Rack"]);
        // One host may still follow the file by itself.
        s.follow_heading(&web, Some("Bare")).unwrap();
        assert_eq!(folder(&s, &web, Some("Bare")).as_deref(), Some("Bare"));
        // Its own name back: nothing to remember.
        s.rename_folder("Metal", Some("Bare"), heads()).unwrap();
        assert!(s.folders().unwrap().headings.is_empty());
    }

    #[test]
    fn a_folder_made_in_skein_stays_when_empty_until_deleted() {
        let s = Store::memory();
        s.add_folder("Lab").unwrap();
        s.add_folder("DMZ").unwrap();
        s.add_folder("Lab").unwrap();
        assert_eq!(s.folders().unwrap().all(["Rack"].into_iter()), ["Rack", "Lab", "DMZ"]);
        let id = add(&s, "nas", Owner::Skein, Some("Lab"));
        let web = add(&s, "web1", Owner::Config, Some("Rack"));
        s.rename_folder("Lab", None, ["Rack"].into_iter()).unwrap();
        s.rename_folder("Rack", None, ["Rack"].into_iter()).unwrap();
        assert_eq!((folder(&s, &id, None), folder(&s, &web, Some("Rack"))), (None, None));
        assert_eq!(s.folders().unwrap().all(["Rack"].into_iter()), ["DMZ"]);
        assert_eq!(s.list().unwrap().len(), 2, "no host is deleted");
    }

    #[test]
    fn a_config_host_kept_in_skein_keeps_its_folder() {
        let s = Store::memory();
        let id = add(&s, "web1", Owner::Config, Some("Bare"));
        s.place(&id, Some("Lab"), Some("Bare")).unwrap();
        s.set_link(&id, Owner::Skein, LinkState::InStep, None, None).unwrap();
        assert_eq!(folder(&s, &id, None).as_deref(), Some("Lab"));
        assert!(s.folders().unwrap().moved.is_empty());
        // And a removed host leaves nothing behind.
        let gone = add(&s, "db-1", Owner::Config, None);
        s.place(&gone, Some("Lab"), None).unwrap();
        s.delete(&gone).unwrap();
        assert!(s.folders().unwrap().moved.is_empty());
    }
}
