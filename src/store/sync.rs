//! The ssh config into the store (docs/connections/PLAN.md, "The sync"). At start and whenever a
//! config file changes, the config as read by `sshconfig::load` is reconciled with the store. A
//! host is matched by its alias; what changed is applied, what needs the user is marked and
//! listed by [`review`] (the review sheet).
//!
//! | In the files | The store | Asks |
//! |---|---|---|
//! | a new block | a config host (a block in `config.d/skein.conf`: a written one) | no |
//! | a block's ssh fields change | a config host's cache follows | no |
//! | a written host's block is not what Skein wrote | marked `edited` | yes |
//! | a block is gone | marked `missing`, kept with everything | yes |
//! | a new block takes a Skein-only host's name | marked `clash` | yes |
//!
//! A rename is suggested for a missing host when a block that appeared after it was last seen
//! has the same HostName, User and Port.

use super::{Connection, LinkState, NewConnection, Owner, SshFields, Store};
use crate::sshconfig::{HostEntry, SshConfig};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub to_review: usize,
}

/// Whether two paths are one file (after resolving links when both exist).
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Reconciles the store with `config`; `skein_file` is `~/.ssh/config.d/skein.conf`.
pub fn sync(store: &Store, config: &SshConfig, skein_file: &Path) -> Result<SyncReport, String> {
    let now = super::now();
    let mut report = SyncReport::default();
    let existing = store.list()?;
    for h in &config.hosts {
        let fields = SshFields::from_options(&h.options).normalized();
        let file = h.file.display().to_string();
        let line = h.line as i64;
        let in_skein_file = same_file(&h.file, skein_file);
        match existing.iter().find(|c| c.name == h.alias) {
            None => {
                let new = NewConnection { name: h.alias.clone(), folder: h.group.clone(), ssh: fields, ..Default::default() };
                let owner = if in_skein_file { Owner::Written } else { Owner::Config };
                match store.insert(&new, owner, LinkState::InStep, Some(&file), Some(line)) {
                    Ok(_) => report.added += 1,
                    // A name Skein would not write (quotes, `#`): listed from the config as before.
                    Err(e) => eprintln!("skein: {} not kept in the store: {e}", h.alias),
                }
            }
            // A local shell, a command or a mosh host of that name (SKEIN-46): always Skein's,
            // nothing to follow (a new one cannot take a config host's name).
            Some(c) if c.kind != "ssh" => {}
            Some(c) => {
                if c.owner != Owner::Skein {
                    store.seen(&c.id, &file, line, &now)?;
                }
                match c.owner {
                    Owner::Config => follow(store, c, h, &fields, &mut report)?,
                    Owner::Written if !in_skein_file => {
                        // Moved out of skein.conf by hand: the config owns it now.
                        store.set_link(&c.id, Owner::Config, LinkState::InStep, Some(&file), Some(line))?;
                        follow(store, c, h, &fields, &mut report)?;
                    }
                    Owner::Written => {
                        let state = if fields == c.ssh.normalized() { LinkState::InStep } else { LinkState::Edited };
                        if state != c.state {
                            store.set_state(&c.id, state)?;
                            report.updated += 1;
                        }
                    }
                    Owner::Skein => {
                        if c.state != LinkState::Clash {
                            store.set_state(&c.id, LinkState::Clash)?;
                            report.updated += 1;
                        }
                    }
                }
            }
        }
    }
    for c in &existing {
        let present = config.hosts.iter().any(|h| h.alias == c.name);
        match c.owner {
            Owner::Config | Owner::Written if !present && c.state != LinkState::Missing => {
                store.set_state(&c.id, LinkState::Missing)?;
                report.updated += 1;
            }
            // Its block went away again: no clash any more.
            Owner::Skein if !present && c.state == LinkState::Clash => {
                store.set_state(&c.id, LinkState::InStep)?;
                report.updated += 1;
            }
            _ => {}
        }
    }
    report.to_review = store.list()?.iter().filter(|c| c.state != LinkState::InStep).count();
    Ok(report)
}

/// A config host follows its block: the ssh fields and the group.
fn follow(store: &Store, c: &Connection, h: &HostEntry, fields: &SshFields, report: &mut SyncReport) -> Result<(), String> {
    let mut changed = false;
    if *fields != c.ssh.normalized() {
        store.set_ssh(&c.id, fields)?;
        changed = true;
    }
    if c.folder != h.group {
        store.set_folder(&c.id, h.group.as_deref())?;
        changed = true;
    }
    if c.state != LinkState::InStep {
        store.set_state(&c.id, LinkState::InStep)?;
        changed = true;
    }
    if changed {
        report.updated += 1;
    }
    Ok(())
}

/// One thing the review sheet asks about.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ReviewItem {
    /// Its block is gone. `renamed_to`: a host that looks like it under a new name.
    #[serde(rename_all = "camelCase")]
    Missing { id: String, name: String, owner: Owner, last_file: Option<String>, renamed_to: Option<Renamed>, ssh: SshFields },
    /// A written host's block was changed outside Skein: the file's fields and Skein's.
    #[serde(rename_all = "camelCase")]
    Edited { id: String, name: String, file: String, line: i64, in_file: SshFields, skein: SshFields },
    /// A config block took the name of this Skein-only host.
    #[serde(rename_all = "camelCase")]
    Clash { id: String, name: String, file: String, line: i64, in_file: SshFields, skein: SshFields },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Renamed {
    pub id: String,
    pub name: String,
}

/// What waits for the user, in the store's order.
pub fn review(store: &Store, config: &SshConfig) -> Result<Vec<ReviewItem>, String> {
    let list = store.list()?;
    let entry = |name: &str| config.hosts.iter().find(|h| h.alias == name);
    let mut out = Vec::new();
    for c in &list {
        match c.state {
            LinkState::InStep => {}
            LinkState::Missing => {
                let key = |s: &SshFields| {
                    let s = s.normalized();
                    (s.host_name, s.user, s.port)
                };
                let renamed_to = c.ssh.host_name.as_ref().and_then(|_| {
                    list.iter()
                        .find(|o| {
                            o.id != c.id
                                && o.state == LinkState::InStep
                                && o.owner != Owner::Skein
                                && key(&o.ssh) == key(&c.ssh)
                                && c.seen_at.as_deref().is_none_or(|seen| o.created_at.as_str() >= seen)
                        })
                        .map(|o| Renamed { id: o.id.clone(), name: o.name.clone() })
                });
                out.push(ReviewItem::Missing {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    owner: c.owner,
                    last_file: c.file.clone(),
                    renamed_to,
                    ssh: c.ssh.clone(),
                });
            }
            LinkState::Edited | LinkState::Clash => {
                let Some(h) = entry(&c.name) else { continue };
                let (file, line, in_file, skein) = (h.file.display().to_string(), h.line as i64, SshFields::from_options(&h.options).normalized(), c.ssh.clone());
                out.push(if c.state == LinkState::Edited {
                    ReviewItem::Edited { id: c.id.clone(), name: c.name.clone(), file, line, in_file, skein }
                } else {
                    ReviewItem::Clash { id: c.id.clone(), name: c.name.clone(), file, line, in_file, skein }
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sshconfig;
    use std::path::PathBuf;

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        store: Store,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().to_path_buf();
            std::fs::create_dir_all(dir.join("config.d")).unwrap();
            Fixture { _tmp: tmp, dir, store: Store::memory() }
        }
        fn write(&self, main: &str, skein: &str) -> SshConfig {
            std::fs::write(self.dir.join("config"), format!("Include config.d/skein.conf\n\n{main}")).unwrap();
            std::fs::write(self.dir.join("config.d/skein.conf"), skein).unwrap();
            sshconfig::load(&self.dir.join("config"), &self.dir)
        }
        fn sync(&self, config: &SshConfig) -> SyncReport {
            sync(&self.store, config, &self.dir.join("config.d/skein.conf")).unwrap()
        }
        fn get(&self, name: &str) -> Connection {
            self.store.by_name(name).unwrap().unwrap_or_else(|| panic!("{name} not in the store"))
        }
    }

    #[test]
    fn new_blocks_are_added_with_their_owner_and_group() {
        let f = Fixture::new();
        let c = f.write("## Lab\nHost gitea\n  HostName 10.0.0.6\n  User git\n", "Host nas\n  HostName 10.0.0.5\n");
        let r = f.sync(&c);
        assert_eq!((r.added, r.to_review), (2, 0));
        let g = f.get("gitea");
        assert_eq!((g.owner, g.folder.as_deref(), g.ssh.user.as_deref()), (Owner::Config, Some("Lab"), Some("git")));
        assert!(g.file.as_deref().unwrap().ends_with("config"));
        assert_eq!(f.get("nas").owner, Owner::Written);
        // Nothing changed: nothing to do.
        assert_eq!(f.sync(&c), SyncReport::default());
    }

    #[test]
    fn a_changed_block_updates_a_config_host_and_keeps_skeins_own_fields() {
        let f = Fixture::new();
        f.sync(&f.write("Host gitea\n  HostName 10.0.0.6\n", ""));
        let g = f.get("gitea");
        f.store.set_look(&g.id, Some("Lab"), Some("Git"), Some("git-branch"), Some("the forge")).unwrap();
        let r = f.sync(&f.write("# a comment that moves the block\n\nHost gitea\n  HostName 10.0.0.7\n  Port 2222\n", ""));
        assert_eq!((r.added, r.updated, r.to_review), (0, 1, 0));
        let g = f.get("gitea");
        assert_eq!((g.ssh.host_name.as_deref(), g.ssh.port), (Some("10.0.0.7"), Some(2222)));
        assert_eq!((g.title.as_deref(), g.icon.as_deref()), (Some("Git"), Some("git-branch")));
        // A config host's folder follows the file: here, no heading any more.
        assert_eq!(g.folder, None);
        assert_eq!(g.line, Some(5));
    }

    #[test]
    fn a_gone_block_is_kept_missing_and_comes_back_in_step() {
        let f = Fixture::new();
        f.sync(&f.write("Host db\n  HostName 10.0.0.9\n", ""));
        let r = f.sync(&f.write("", ""));
        assert_eq!((r.updated, r.to_review), (1, 1));
        let db = f.get("db");
        assert_eq!(db.state, LinkState::Missing);
        assert_eq!(db.ssh.host_name.as_deref(), Some("10.0.0.9"), "its fields are kept");
        let items = review(&f.store, &f.write("", "")).unwrap();
        assert!(matches!(&items[..], [ReviewItem::Missing { name, renamed_to: None, .. }] if name == "db"));
        // Back in the file: in step again.
        f.sync(&f.write("Host db\n  HostName 10.0.0.9\n", ""));
        assert_eq!(f.get("db").state, LinkState::InStep);
    }

    #[test]
    fn a_rename_is_suggested_when_a_new_block_has_the_same_address_user_and_port() {
        let f = Fixture::new();
        f.sync(&f.write("Host db\n  HostName 10.0.0.9\n  User pg\n", ""));
        let c = f.write("Host db-1\n  HostName 10.0.0.9\n  User pg\n\nHost other\n  HostName 10.0.0.9\n  User root\n", "");
        f.sync(&c);
        let items = review(&f.store, &c).unwrap();
        match &items[..] {
            [ReviewItem::Missing { name, renamed_to: Some(r), .. }] => assert_eq!((name.as_str(), r.name.as_str()), ("db", "db-1")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_hand_edit_of_a_written_block_is_marked_and_skeins_own_write_is_not() {
        let f = Fixture::new();
        f.sync(&f.write("", "Host nas\n  HostName 10.0.0.5\n"));
        // Another option added by hand: Skein's fields are as written, nothing to ask.
        f.sync(&f.write("", "Host nas\n  HostName 10.0.0.5\n  ForwardAgent yes\n"));
        assert_eq!(f.get("nas").state, LinkState::InStep);
        // Its address changed by hand: asked.
        let c = f.write("", "Host nas\n  HostName 10.0.0.50\n");
        let r = f.sync(&c);
        assert_eq!(r.to_review, 1);
        let nas = f.get("nas");
        assert_eq!((nas.state, nas.ssh.host_name.as_deref()), (LinkState::Edited, Some("10.0.0.5")), "Skein's fields stay until the user chooses");
        match &review(&f.store, &c).unwrap()[..] {
            [ReviewItem::Edited { in_file, skein, .. }] => {
                assert_eq!(in_file.host_name.as_deref(), Some("10.0.0.50"));
                assert_eq!(skein.host_name.as_deref(), Some("10.0.0.5"));
            }
            other => panic!("{other:?}"),
        }
        // "Use the file's": Skein takes the fields; in step.
        f.store.set_ssh(&nas.id, &SshFields::from_options(&c.hosts[0].options)).unwrap();
        f.sync(&c);
        assert_eq!(f.get("nas").state, LinkState::InStep);
    }

    #[test]
    fn a_written_block_moved_into_the_main_config_belongs_to_the_config() {
        let f = Fixture::new();
        f.sync(&f.write("", "Host nas\n  HostName 10.0.0.5\n"));
        f.sync(&f.write("Host nas\n  HostName 10.0.0.5\n", ""));
        let nas = f.get("nas");
        assert_eq!((nas.owner, nas.state), (Owner::Config, LinkState::InStep));
    }

    #[test]
    fn a_block_with_a_skein_only_hosts_name_is_a_clash_until_it_goes() {
        let f = Fixture::new();
        let new = NewConnection { name: "lab".into(), ssh: SshFields { host_name: Some("10.1.1.1".into()), ..Default::default() }, ..Default::default() };
        f.store.insert(&new, Owner::Skein, LinkState::InStep, None, None).unwrap();
        let c = f.write("Host lab\n  HostName 10.2.2.2\n", "");
        let r = f.sync(&c);
        assert_eq!((r.added, r.to_review), (0, 1), "no second host of that name");
        assert_eq!(f.get("lab").state, LinkState::Clash);
        assert!(matches!(&review(&f.store, &c).unwrap()[..], [ReviewItem::Clash { in_file, .. }] if in_file.host_name.as_deref() == Some("10.2.2.2")));
        f.sync(&f.write("", ""));
        let lab = f.get("lab");
        assert_eq!((lab.owner, lab.state), (Owner::Skein, LinkState::InStep));
    }

    #[test]
    fn other_kinds_are_never_synced() {
        let f = Fixture::new();
        let new = NewConnection { name: "work".into(), ..Default::default() };
        f.store.insert_kind(&new, "local", &serde_json::json!({ "cwd": "~/work" })).unwrap();
        let r = f.sync(&f.write("Host work\n  HostName 10.0.0.1\n", ""));
        assert_eq!((r.added, r.updated, r.to_review), (0, 0, 0));
        let w = f.get("work");
        assert_eq!((w.kind.as_str(), w.owner, w.state), ("local", Owner::Skein, LinkState::InStep));
        assert_eq!(w.params["cwd"], "~/work");
    }

    #[test]
    fn skein_only_hosts_are_left_alone_and_patterns_are_not_hosts() {
        let f = Fixture::new();
        let new = NewConnection { name: "box".into(), ..Default::default() };
        f.store.insert(&new, Owner::Skein, LinkState::InStep, None, None).unwrap();
        let r = f.sync(&f.write("Host *\n  ServerAliveInterval 30\n\nHost web-*\n  User www\n", ""));
        assert_eq!((r.added, r.updated, r.to_review), (0, 0, 0));
        assert_eq!(f.store.list().unwrap().len(), 1);
    }
}
