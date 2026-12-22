//! The connection store from the window (DESIGN D10, SKEIN-40, docs/connections/PLAN.md): a new
//! Skein-only host, its edits, the review sheet's choices that write no file, Quick connect's
//! recents, and Settings › Connections (the store, Sync Now, Export…, Import…). What writes the
//! ssh config goes through `sshwrite` (a diff to confirm first).

use crate::hosts::Hosts;
use serde::Deserialize;
use skein::store::folders;
use skein::store::{ImportReport, LinkState, NewConnection, Owner, Recent, SshFields, StoreInfo};
use tauri::{AppHandle, Emitter, State, WebviewWindow};

/// Export files are small; a larger one is not Skein's.
const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;

fn changed(app: &AppHandle) {
    crate::hosts::refresh_routes(app);
    let _ = app.emit("hosts-changed", ());
}

/// A name not taken by the config (any of a block's names) nor by the store.
fn check_free(hosts: &Hosts, name: &str, except_id: Option<&str>) -> Result<(), String> {
    skein::store::check_name(name)?;
    if hosts.all_names().iter().any(|n| n == name) {
        return Err(format!("{name} is already in the ssh config"));
    }
    if hosts.connection(name).is_some_and(|c| Some(c.id.as_str()) != except_id) {
        return Err(format!("{name} is already a host in Skein"));
    }
    Ok(())
}

/// hosts.toml and tunnels.toml follow a renamed host (decision 4).
fn rename_settings(hosts: &Hosts, old: &str, new: &str) -> Result<(), String> {
    if let Some(p) = &hosts.settings_path {
        skein::settings::rename_host(p, old, new)?;
        if let Some(dir) = p.parent() {
            skein::tunnels::rename_host(&dir.join("tunnels.toml"), old, new)?;
        }
    }
    Ok(())
}

/// A new host kept in Skein only (the New connection dialog's "Skein only"), or a connection of
/// another kind (SKEIN-46: mosh, a local shell profile, a command), always Skein's.
#[tauri::command]
pub fn conn_create(hosts: State<'_, Hosts>, app: AppHandle, host: NewConnection) -> Result<String, String> {
    let host = NewConnection { name: host.name.trim().to_string(), folder: folders::clean(host.folder.as_deref())?, ..host };
    check_free(&hosts, &host.name, None)?;
    let kind = host.kind.clone().unwrap_or_else(|| "ssh".into());
    let c = match kind.as_str() {
        "ssh" => {
            skein::connect::check_fields(&host.ssh)?;
            hosts.with_store(|s| s.insert(&host, Owner::Skein, LinkState::InStep, None, None))?
        }
        _ => {
            let params = if skein::connect::own_params(&kind) {
                host.params.clone().unwrap_or_default()
            } else {
                serde_json::to_value(host.ssh.normalized()).map_err(|e| e.to_string())?
            };
            skein::connect::check_params(&kind, &params)?;
            hosts.with_store(|s| s.insert_kind(&host, &kind, &params))?
        }
    };
    keep_folder(&hosts, host.folder.as_deref())?;
    changed(&app);
    Ok(c.id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    id: String,
    /// A Skein-only host's name and ssh fields; ignored for a host whose block owns them.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    ssh: Option<SshFields>,
    /// A local shell's or a command's fields (SKEIN-46).
    #[serde(default)]
    params: Option<serde_json::Value>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

/// Saves a host's own fields: for a Skein-only host all of them; for the others the look
/// and the folder (a config host's is remembered by Skein, its file untouched: SKEIN-62).
#[tauri::command]
pub fn conn_update(hosts: State<'_, Hosts>, app: AppHandle, edit: Edit) -> Result<(), String> {
    let c = hosts.read_store(|s| s.get(&edit.id)).ok_or("that host is gone")?;
    let skein_owned = c.owner == Owner::Skein;
    let own = skein::connect::own_params(&c.kind);
    if skein_owned {
        if let Some(ssh) = edit.ssh.as_ref().filter(|_| !own) {
            skein::connect::check_fields(ssh)?;
        }
        if let Some(p) = edit.params.as_ref().filter(|_| own) {
            skein::connect::check_params(&c.kind, p)?;
        }
        if let Some(name) = edit.name.as_deref().map(str::trim).filter(|n| *n != c.name) {
            check_free(&hosts, name, Some(&c.id))?;
        }
    }
    // A field left out stays; an empty one is cleared.
    let folder = edit.folder.as_deref().map(|f| folders::clean(Some(f))).transpose()?;
    let (title, icon, notes) = (edit.title.clone().or(c.title.clone()), edit.icon.clone().or(c.icon.clone()), edit.notes.clone().or(c.notes.clone()));
    let renamed = hosts.with_store(|s| {
        s.set_look(&c.id, c.folder.as_deref(), title.as_deref(), icon.as_deref(), notes.as_deref())?;
        if !skein_owned {
            return Ok(None);
        }
        match (&edit.ssh, &edit.params) {
            (_, Some(p)) if own => s.set_params(&c.id, p)?,
            (Some(ssh), _) if !own => s.set_ssh(&c.id, ssh)?,
            _ => {}
        }
        match edit.name.as_deref().map(str::trim).filter(|n| *n != c.name) {
            Some(name) => {
                s.rename(&c.id, name)?;
                Ok(Some(name.to_string()))
            }
            None => Ok(None),
        }
    })?;
    if let Some(folder) = folder {
        place(&hosts, &c.id, &c.name, folder.as_deref())?;
    }
    if let Some(new) = renamed {
        rename_settings(&hosts, &c.name, &new)?;
    }
    changed(&app);
    Ok(())
}

// ----- Folders (SKEIN-62, `skein::store::folders`): nothing here writes the ssh config -----

/// A folder named by the user stays when its last host leaves it. The config's own are there as
/// long as their headings are.
fn keep_folder(hosts: &Hosts, folder: Option<&str>) -> Result<(), String> {
    let Some(f) = folder else { return Ok(()) };
    let headings = hosts.headings();
    if hosts.read_store(|s| s.folders()).all(headings.iter().map(String::as_str)).iter().any(|x| x == f) {
        return Ok(());
    }
    hosts.with_store(|s| s.add_folder(f))
}

/// Lists a host in `folder`. `alias`: its name in the config, if it has a block there.
pub fn place(hosts: &Hosts, id: &str, alias: &str, folder: Option<&str>) -> Result<(), String> {
    keep_folder(hosts, folder)?;
    let heading = hosts.heading(alias);
    hosts.with_store(|s| s.place(id, folder, heading.as_deref()))
}

/// Moves a host to a folder (none, or an empty name: under "Hosts").
#[tauri::command]
pub fn conn_move(hosts: State<'_, Hosts>, app: AppHandle, id: String, folder: Option<String>) -> Result<(), String> {
    let c = hosts.read_store(|s| s.get(&id)).ok_or("that host is gone")?;
    place(&hosts, &id, &c.name, folders::clean(folder.as_deref())?.as_deref())?;
    changed(&app);
    Ok(())
}

/// Lists a config host under its heading in the ssh config again.
#[tauri::command]
pub fn conn_follow(hosts: State<'_, Hosts>, app: AppHandle, id: String) -> Result<(), String> {
    let c = hosts.read_store(|s| s.get(&id)).ok_or("that host is gone")?;
    let heading = hosts.heading(&c.name);
    hosts.with_store(|s| s.follow_heading(&id, heading.as_deref()))?;
    changed(&app);
    Ok(())
}

/// Every folder shown now: the config's, Skein's own, and the ones hosts were given before 0.4.12.
fn folders_now(hosts: &Hosts) -> Vec<String> {
    let headings = hosts.headings();
    let (folders, list) = hosts.read_store(|s| Ok((s.folders()?, s.list()?)));
    let mut all = folders.all(headings.iter().map(String::as_str));
    all.extend(list.iter().filter(|c| c.owner != Owner::Config).filter_map(|c| c.folder.clone()));
    all
}

/// A new, empty folder; its name as kept.
#[tauri::command]
pub fn folder_create(hosts: State<'_, Hosts>, app: AppHandle, name: String) -> Result<String, String> {
    let name = folders::clean(Some(&name))?.ok_or("Give the folder a name of its own.")?;
    if let Some(f) = folders_now(&hosts).iter().find(|f| f.eq_ignore_ascii_case(&name)) {
        return Err(format!("There is a folder named “{f}” already."));
    }
    hosts.with_store(|s| s.add_folder(&name))?;
    changed(&app);
    Ok(name)
}

/// Renames a folder: its hosts, its settings (`[group.<name>]`), and the macros and aliases that
/// name it. A heading of the ssh config is renamed in Skein only.
#[tauri::command]
pub fn folder_rename(hosts: State<'_, Hosts>, app: AppHandle, name: String, to: String) -> Result<String, String> {
    let to = folders::clean(Some(&to))?.ok_or("Give the folder a name of its own.")?;
    if to == name {
        return Ok(to);
    }
    if let Some(f) = folders_now(&hosts).iter().find(|f| **f != name && f.eq_ignore_ascii_case(&to)) {
        return Err(format!("There is a folder named “{f}” already."));
    }
    // A group's name is matched in any case: a change of case alone leaves the files as they are.
    if !to.eq_ignore_ascii_case(&name) {
        let tagged = hosts.config().hosts.iter().filter_map(|h| h.meta.get("tags")).any(|t| t.split(',').any(|t| t.trim().eq_ignore_ascii_case(&name)));
        let shared = match &hosts.settings_path {
            Some(p) => skein::settings::rename_group(p, &name, &to, tagged)?,
            None => tagged,
        };
        if let Some(m) = &hosts.macro_store {
            m.rename_group(&name, &to, shared)?;
        }
    }
    let headings = hosts.headings();
    hosts.with_store(|s| s.rename_folder(&name, Some(&to), headings.iter().map(String::as_str)))?;
    changed(&app);
    Ok(to)
}

/// Deletes a folder; its hosts go under "Hosts", none is deleted. Its settings stay in hosts.toml.
#[tauri::command]
pub fn folder_delete(hosts: State<'_, Hosts>, app: AppHandle, name: String) -> Result<(), String> {
    let headings = hosts.headings();
    hosts.with_store(|s| s.rename_folder(&name, None, headings.iter().map(String::as_str)))?;
    changed(&app);
    Ok(())
}

/// Removes a host Skein keeps (Skein-only, or one gone from the config); its history stays. A
/// written host is removed with its block (`ssh_plan_remove`).
#[tauri::command]
pub fn conn_delete(hosts: State<'_, Hosts>, app: AppHandle, id: String) -> Result<(), String> {
    let c = hosts.read_store(|s| s.get(&id)).ok_or("that host is gone")?;
    if c.owner != Owner::Skein && c.state != LinkState::Missing {
        return Err(format!("{} has a block in the ssh config: remove it there", c.name));
    }
    hosts.with_store(|s| s.delete(&id))?;
    changed(&app);
    Ok(())
}

/// A review sheet choice that writes no ssh config file:
/// - `keep`: a missing host stays, in Skein only;
/// - `remove`: a missing host goes;
/// - `same`: a missing host is the one now called `other` (everything carried over);
/// - `useFile`: an edited block's fields are taken;
/// - `link`: a clash's block and Skein's host are one, the config owning it;
/// - `rename`: a clash's Skein host takes `name`.
#[tauri::command]
pub fn conn_resolve(hosts: State<'_, Hosts>, app: AppHandle, id: String, action: String, other: Option<String>, name: Option<String>) -> Result<(), String> {
    let c = hosts.read_store(|s| s.get(&id)).ok_or("that host is gone")?;
    let config = hosts.config();
    let block = || config.hosts.iter().find(|h| h.alias == c.name).ok_or_else(|| format!("{} is not in the ssh config any more", c.name));
    match action.as_str() {
        "keep" => hosts.with_store(|s| s.set_link(&id, Owner::Skein, LinkState::InStep, None, None))?,
        "remove" => hosts.with_store(|s| s.delete(&id))?,
        "same" => {
            let other = other.ok_or("which host is it now?")?;
            let (old, new) = hosts.with_store(|s| s.merge_rename(&id, &other))?;
            rename_settings(&hosts, &old, &new)?;
        }
        "useFile" => {
            let h = block()?;
            hosts.with_store(|s| {
                s.set_ssh(&id, &SshFields::from_options(&h.options))?;
                s.set_state(&id, LinkState::InStep)
            })?
        }
        "link" => {
            let h = block()?;
            let file = h.file.display().to_string();
            hosts.with_store(|s| {
                s.set_ssh(&id, &SshFields::from_options(&h.options))?;
                s.set_link(&id, Owner::Config, LinkState::InStep, Some(&file), Some(h.line as i64))
            })?
        }
        "rename" => {
            let name = name.as_deref().map(str::trim).ok_or("the new name?")?;
            check_free(&hosts, name, Some(&id))?;
            hosts.with_store(|s| {
                s.rename(&id, name)?;
                s.set_state(&id, LinkState::InStep)
            })?;
            rename_settings(&hosts, &c.name, name)?;
        }
        other => return Err(format!("unknown choice {other:?}")),
    }
    // The block of a renamed clash becomes a host of its own now.
    hosts.sync_store();
    changed(&app);
    Ok(())
}

/// The last hosts and targets opened, newest first (Quick connect).
#[tauri::command]
pub fn conn_recents(hosts: State<'_, Hosts>, limit: Option<usize>) -> Vec<Recent> {
    hosts.read_store(|s| s.recents(limit.unwrap_or(8).min(50)))
}

/// Settings › Connections: the store's file, size, counts and backups.
#[tauri::command]
pub fn store_info(hosts: State<'_, Hosts>) -> Result<StoreInfo, String> {
    let dir = hosts.backups_dir().ok_or("no config folder")?;
    hosts.with_store(|s| s.info(&dir))
}

/// Reads the ssh config again and syncs the store now (the + menu, Settings › Connections).
#[tauri::command]
pub fn store_sync_now(hosts: State<'_, Hosts>, app: AppHandle) {
    hosts.reload();
    changed(&app);
}

/// Every connection to a TOML file the user picks.
#[tauri::command]
pub async fn store_export(window: WebviewWindow, hosts: State<'_, Hosts>) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let text = hosts.with_store(|s| s.export_toml())?;
    let picked = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Export the connections")
        .set_file_name("skein-connections.toml")
        .add_filter("Connections", &["toml"])
        .blocking_save_file();
    let Some(picked) = picked else { return Ok(false) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    // It names every host and address: for the user only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(true)
}

/// Merges an export the user picks (by id).
#[tauri::command]
pub async fn store_import(window: WebviewWindow, hosts: State<'_, Hosts>, app: AppHandle) -> Result<Option<ImportReport>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = window.dialog().file().set_parent(&window).set_title("Import connections").add_filter("Connections", &["toml"]).blocking_pick_file();
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_IMPORT_BYTES {
        return Err("that is not a Skein export".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| "that file is not text".to_string())?;
    let report = hosts.with_store(|s| s.import_toml(&text))?;
    hosts.sync_store();
    changed(&app);
    Ok(Some(report))
}
