//! Writing `~/.ssh/config` from the window (D6, DESIGN §5): only when `[app]
//! ssh_config_writes` is on. A plan is made and its diff shown; the user confirms; then it is
//! written and checked with `ssh -G` on the host (see `skein::sshconfig::write`).
//!
//! With the store (SKEIN-40) a plan carries what the store does around the write ([`After`]):
//! a host's owner changes before the write and is put back if it fails, so the sync that the
//! write sets off finds the store as the file will be.

use crate::hosts::Hosts;
use serde::Serialize;
use skein::settings;
use skein::sshconfig::write::{self, NewHost, Plan};
use skein::store::{Connection, LinkState, Owner, SshFields};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

#[derive(Default)]
pub struct Plans {
    next: AtomicU64,
    map: Mutex<HashMap<u64, (Plan, After)>>,
}

/// What the store does around a confirmed write.
#[derive(Clone, Debug)]
enum After {
    Nothing,
    /// A new host: its folder (the sync adds it as a written host).
    Added { folder: Option<String> },
    /// A written host's fields edited from Skein: the store takes them first.
    Fields { id: String, old: Box<SshFields>, new: Box<SshFields> },
    /// A host changes owner (Also Write to ~/.ssh/config, Restore, Keep in Skein Only).
    Owner { from: Box<Connection>, to: Owner },
    /// A written host removed with its block.
    Delete { id: String },
}

#[derive(Serialize)]
pub struct PlanView {
    id: u64,
    diff: String,
    files: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteStatus {
    enabled: bool,
    skein_file: String,
    backups: String,
}

fn enabled(hosts: &Hosts) -> Result<(), String> {
    if hosts.settings()?.app.ssh_config_writes {
        Ok(())
    } else {
        Err("writing ~/.ssh/config is off (Settings › Connections)".into())
    }
}

fn keep(plans: &Plans, plan: Plan, after: After) -> PlanView {
    let id = plans.next.fetch_add(1, Ordering::Relaxed);
    let view = PlanView { id, diff: write::diff(&plan), files: plan.changes.iter().map(|c| c.path.display().to_string()).collect() };
    plans.map.lock().unwrap().insert(id, (plan, after));
    view
}

/// A store host's block as a new host of `config.d/skein.conf`.
fn new_host(c: &Connection) -> Result<NewHost, String> {
    skein::connect::check_fields(&c.ssh)?;
    let f = c.ssh.normalized();
    Ok(NewHost {
        alias: c.name.clone(),
        host_name: f.host_name.unwrap_or_default(),
        user: f.user,
        port: f.port,
        identity_file: f.identity_file,
        proxy_jump: f.proxy_jump,
    })
}

fn conn(hosts: &Hosts, id: &str) -> Result<Connection, String> {
    hosts.read_store(|s| s.get(id)).ok_or_else(|| "that host is gone".to_string())
}

#[tauri::command]
pub fn ssh_write_status(hosts: State<'_, Hosts>) -> Result<WriteStatus, String> {
    let (dir, _) = hosts.paths().ok_or("no home folder")?;
    Ok(WriteStatus {
        enabled: hosts.settings()?.app.ssh_config_writes,
        skein_file: dir.join(write::SKEIN_FILE).display().to_string(),
        backups: dir.join(".skein-backups").display().to_string(),
    })
}

#[tauri::command]
pub fn ssh_write_enable(hosts: State<'_, Hosts>, app: AppHandle, on: bool) -> Result<(), String> {
    let path = hosts.settings_path.as_ref().ok_or("no config folder")?;
    settings::set_app_flag(path, "ssh_config_writes", on)?;
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

/// The plan for a new host: its diff, to confirm. `folder`: where it is listed (the store's).
#[tauri::command]
pub fn ssh_plan_add(hosts: State<'_, Hosts>, plans: State<'_, Plans>, host: NewHost, folder: Option<String>) -> Result<PlanView, String> {
    enabled(&hosts)?;
    let (dir, config) = hosts.paths().ok_or("no home folder")?;
    if hosts.connection(&host.alias).is_some() {
        return Err(format!("{} is already a host in Skein", host.alias));
    }
    let existing = hosts.all_names();
    let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    Ok(keep(&plans, write::plan_add(&dir, &config, &host, &existing)?, After::Added { folder }))
}

/// A host Skein keeps (Skein-only, or gone from the config) written into
/// `config.d/skein.conf`: Also Write to ~/.ssh/config, Restore.
#[tauri::command]
pub fn ssh_plan_write(hosts: State<'_, Hosts>, plans: State<'_, Plans>, id: String) -> Result<PlanView, String> {
    enabled(&hosts)?;
    let (dir, config) = hosts.paths().ok_or("no home folder")?;
    let c = conn(&hosts, &id)?;
    if c.owner != Owner::Skein && c.state != LinkState::Missing {
        return Err(format!("{} is in the ssh config already", c.name));
    }
    let existing = hosts.all_names();
    Ok(keep(&plans, write::plan_add(&dir, &config, &new_host(&c)?, &existing)?, After::Owner { from: Box::new(c), to: Owner::Written }))
}

/// A written host's block put back as Skein has it (an edit outside Skein undone): Skein's
/// fields set, the other lines kept.
#[tauri::command]
pub fn ssh_plan_put_back(hosts: State<'_, Hosts>, plans: State<'_, Plans>, id: String) -> Result<PlanView, String> {
    enabled(&hosts)?;
    let (dir, _) = hosts.paths().ok_or("no home folder")?;
    let c = conn(&hosts, &id)?;
    let entry = hosts.entry(&c.name).ok_or_else(|| format!("{} is not in the ssh config", c.name))?;
    let f = c.ssh.normalized();
    let edits = vec![
        ("HostName".to_string(), f.host_name),
        ("User".to_string(), f.user),
        ("Port".to_string(), f.port.map(|p| p.to_string())),
        ("IdentityFile".to_string(), f.identity_file),
        ("ProxyJump".to_string(), f.proxy_jump),
    ];
    Ok(keep(&plans, write::plan_edit(&dir, &entry, &edits)?, After::Nothing))
}

/// A written host's block removed from `config.d/skein.conf`: the host kept in Skein only
/// (`delete` false) or removed with it.
#[tauri::command]
pub fn ssh_plan_remove(hosts: State<'_, Hosts>, plans: State<'_, Plans>, id: String, delete: bool) -> Result<PlanView, String> {
    enabled(&hosts)?;
    let (dir, _) = hosts.paths().ok_or("no home folder")?;
    let c = conn(&hosts, &id)?;
    let entry = hosts.entry(&c.name).ok_or_else(|| format!("{} is not in the ssh config", c.name))?;
    let plan = write::plan_remove(&dir, &entry)?;
    let after = if delete { After::Delete { id } } else { After::Owner { from: Box::new(c), to: Owner::Skein } };
    Ok(keep(&plans, plan, after))
}

/// The plan for changing a host's options (`null` removes one).
#[tauri::command]
pub fn ssh_plan_edit(
    hosts: State<'_, Hosts>,
    plans: State<'_, Plans>,
    alias: String,
    edits: Vec<(String, Option<String>)>,
) -> Result<PlanView, String> {
    enabled(&hosts)?;
    let (dir, _) = hosts.paths().ok_or("no home folder")?;
    let entry = hosts.entry(&alias).ok_or_else(|| format!("{alias} is not in the ssh config"))?;
    let plan = write::plan_edit(&dir, &entry, &edits)?;
    // A written host: Skein's fields are what it writes (the sync would call the new block an
    // edit outside Skein otherwise).
    let after = match hosts.connection(&alias).filter(|c| c.owner == Owner::Written) {
        Some(c) => {
            let mut options = SshFields::from_options(&entry.options).options();
            for (k, v) in &edits {
                options.retain(|(o, _)| !o.eq_ignore_ascii_case(k));
                if let Some(v) = v {
                    options.push((k.clone(), v.clone()));
                }
            }
            After::Fields { id: c.id.clone(), old: Box::new(c.ssh.clone()), new: Box::new(SshFields::from_options(&options)) }
        }
        None => After::Nothing,
    };
    Ok(keep(&plans, plan, after))
}

/// Writes a confirmed plan and checks it with `ssh -G`; on failure nothing is changed.
#[tauri::command]
pub async fn ssh_apply(hosts: State<'_, Hosts>, plans: State<'_, Plans>, app: AppHandle, id: u64) -> Result<(), String> {
    enabled(&hosts)?;
    let (dir, _) = hosts.paths().ok_or("no home folder")?;
    let (plan, after) = plans.map.lock().unwrap().remove(&id).ok_or("that change was already written or dropped: make it again")?;
    // Before: the store as the file will be.
    match &after {
        After::Fields { id, new, .. } => hosts.with_store(|s| s.set_ssh(id, new))?,
        After::Owner { from, to: Owner::Written } => hosts.with_store(|s| s.set_link(&from.id, Owner::Written, from.state, from.file.as_deref(), from.line))?,
        After::Owner { from, to } => hosts.with_store(|s| s.set_link(&from.id, *to, LinkState::InStep, None, None))?,
        _ => {}
    }
    let now = write::utc_stamp();
    let alias = plan.alias.clone();
    let written = tauri::async_runtime::spawn_blocking(move || {
        write::apply(&dir, &plan, &now, |alias| skein::sshconfig::effective::resolve(alias).map(|_| ()))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    if let Err(e) = written {
        // Nothing was written: the store as it was.
        let _ = match &after {
            After::Fields { id, old, .. } => hosts.with_store(|s| s.set_ssh(id, old)),
            After::Owner { from, .. } => hosts.with_store(|s| s.set_link(&from.id, from.owner, from.state, from.file.as_deref(), from.line)),
            _ => Ok(()),
        };
        return Err(e);
    }
    // After: the config read again now (not only when the watcher fires), then the rest.
    hosts.reload();
    match after {
        After::Added { folder: Some(f) } => {
            if let Some(c) = hosts.connection(&alias) {
                hosts.with_store(|s| s.set_folder(&c.id, Some(&f)))?;
            }
        }
        After::Delete { id } => hosts.with_store(|s| s.delete(&id))?,
        _ => {}
    }
    crate::hosts::refresh_routes(&app);
    let _ = app.emit("hosts-changed", ());
    Ok(())
}

/// A plan the user did not confirm.
#[tauri::command]
pub fn ssh_plan_drop(plans: State<'_, Plans>, id: u64) {
    plans.map.lock().unwrap().remove(&id);
}
