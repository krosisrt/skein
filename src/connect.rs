//! From a connection to what runs (docs/connections/PLAN.md, "The model"). An ssh host still
//! runs as the system ssh in a PTY (D2), by its name; a host Skein runs itself (a Skein-only
//! host, or one whose block is gone and is kept until the user chooses) adds its fields as `-o`
//! options, which win over the config while `Host *`, agents and keys still apply (D4: `ssh -G`
//! with the same options says what applies).
//!
//! Limit: a Skein-run jump host cannot be looked up by ssh, so it is passed as
//! `user@address:port`; its key and other options do not follow (write it to the config for
//! that).

use crate::pty::Spec;
use crate::store::{Connection, LinkState, Owner, SshFields};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The kinds of connection built so far (docs/connections/PLAN.md, "Connection kinds"): ssh and
/// mosh reach a host; a local shell profile and a command run on this computer (SKEIN-46).
pub const KINDS: &[&str] = &["ssh", "mosh", "local", "command", "ftp"];

/// A local shell profile (SKEIN-46): a shell, its arguments, where it starts, its environment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalParams {
    /// The shell; the login shell (`$SHELL`) when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    /// Its arguments; `-l` when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Where it starts (`~` is the home folder); the home folder when none or not a folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// A command (SKEIN-46): any program in a PTY, its words passed as they are, no shell between
/// (`kubectl exec -it pod -- bash`, `docker exec -it web sh`, `aws ssm start-session`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandParams {
    pub program: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// Whether a kind keeps its own fields (`params`) rather than ssh's: a local shell, a command
/// (SKEIN-46), a file host (SKEIN-41). ssh and mosh keep ssh fields, and only they go through ssh.
pub fn own_params(kind: &str) -> bool {
    matches!(kind, "local" | "command" | "ftp")
}

/// Checks a connection's fields for its kind, as stored (`params`).
pub fn check_params(kind: &str, params: &serde_json::Value) -> Result<(), String> {
    let bad = |e: serde_json::Error| format!("the {kind} fields: {e}");
    match kind {
        "ssh" | "mosh" => check_fields(&serde_json::from_value(params.clone()).map_err(bad)?),
        "local" => {
            let p: LocalParams = serde_json::from_value(params.clone()).map_err(bad)?;
            if let Some(s) = &p.shell {
                check_word("the shell", s)?;
            }
            for a in p.args.iter().flatten() {
                check_text("an argument", a)?;
            }
            if let Some(c) = &p.cwd {
                check_text("the start folder", c)?;
            }
            check_env(&p.env)
        }
        // A file host (SKEIN-41): its fields read (and checked) as the FTP core takes them.
        "ftp" => serde_json::from_value::<crate::ftp::FtpParams>(params.clone()).map_err(bad).map(|_| ()),
        "command" => {
            let p: CommandParams = serde_json::from_value(params.clone()).map_err(bad)?;
            check_word("the program", &p.program)?;
            for a in &p.args {
                check_text("an argument", a)?;
            }
            if let Some(c) = &p.cwd {
                check_text("the start folder", c)?;
            }
            check_env(&p.env)
        }
        other => Err(format!("{other:?} is not a kind of connection Skein knows")),
    }
}

fn check_text(what: &str, v: &str) -> Result<(), String> {
    if v.chars().any(|c| c.is_control()) {
        return Err(format!("{what} must be one line"));
    }
    Ok(())
}

fn check_word(what: &str, v: &str) -> Result<(), String> {
    check_text(what, v)?;
    if v.trim().is_empty() {
        return Err(format!("{what} is needed"));
    }
    Ok(())
}

fn check_env(env: &BTreeMap<String, String>) -> Result<(), String> {
    for (k, v) in env {
        let ok = k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok {
            return Err(format!("{k:?} is not an environment variable's name"));
        }
        check_text(k, v)?;
    }
    Ok(())
}

/// `~` and `~/…` from the home folder.
fn expand(path: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    match path.trim() {
        "~" => home,
        p => match p.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(p),
        },
    }
}

fn start_folder(cwd: Option<&str>) -> Option<PathBuf> {
    cwd.map(str::trim).filter(|c| !c.is_empty()).map(expand).filter(|d| d.is_dir())
}

/// What runs for a connection that is not plain ssh (SKEIN-46): a local shell, a command, or
/// mosh. Each runs in a PTY and is logged as any session (D2, D7).
pub fn spec(c: &Connection, lookup: &dyn Fn(&str) -> Option<Connection>) -> Result<Spec, String> {
    let bad = |e: serde_json::Error| format!("{}: its fields do not read ({e})", c.name);
    match c.kind.as_str() {
        "local" => {
            let p: LocalParams = serde_json::from_value(c.params.clone()).map_err(bad)?;
            let shell = p
                .shell
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
                .unwrap_or_else(|| "/bin/sh".into());
            let args = p.args.unwrap_or_else(|| vec!["-l".into()]);
            let env: Vec<(String, String)> = p.env.into_iter().collect();
            Ok(Spec::program(&shell, &args, &env, start_folder(p.cwd.as_deref())))
        }
        "command" => {
            let p: CommandParams = serde_json::from_value(c.params.clone()).map_err(bad)?;
            check_word("the program", &p.program)?;
            let env: Vec<(String, String)> = p.env.into_iter().collect();
            Ok(Spec::program(p.program.trim(), &p.args, &env, start_folder(p.cwd.as_deref())))
        }
        "mosh" => Ok(Spec::program("mosh", &mosh_args(c, lookup), &[], None)),
        // A file host has no terminal (SKEIN-41): it opens as a Files tab.
        "ftp" => Err(format!("{} is an FTP host: it opens as files, not as a terminal", c.name)),
        other => Err(format!("{} is a {other} host: it opens as ssh", c.name)),
    }
}

/// mosh's arguments (SKEIN-46): the host's fields through `--ssh="ssh -o …"` (mosh starts its
/// server over ssh, then talks UDP to the address ssh reached), then the name.
pub fn mosh_args(c: &Connection, lookup: &dyn Fn(&str) -> Option<Connection>) -> Vec<String> {
    let mut ssh = String::from("ssh");
    for (k, v) in ssh_options(c, lookup) {
        ssh.push_str(&format!(" -o {k}={v}"));
    }
    vec![format!("--ssh={ssh}"), "--".into(), c.name.clone()]
}

/// Whether Skein passes the host's fields itself: ssh would not find them in the config.
pub fn runs_with_options(c: &Connection) -> bool {
    c.owner == Owner::Skein || c.state == LinkState::Missing
}

/// The `-o` options for a host Skein runs itself (none for a host the config has). `lookup`
/// finds another connection by name, for its jump hosts.
pub fn ssh_options(c: &Connection, lookup: &dyn Fn(&str) -> Option<Connection>) -> Vec<(String, String)> {
    if !runs_with_options(c) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (k, v) in c.ssh.normalized().options() {
        if k == "ProxyJump" {
            out.push((k, jump_hops(&v, &c.name, lookup)));
        } else {
            out.push((k, v));
        }
    }
    out
}

/// Each hop that names a Skein-run host becomes `user@address:port`.
fn jump_hops(value: &str, own: &str, lookup: &dyn Fn(&str) -> Option<Connection>) -> String {
    value
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(|hop| {
            let plain = !hop.contains(['@', ':', '/', '[']);
            match (plain && hop != own).then(|| lookup(hop)).flatten() {
                Some(j) if runs_with_options(&j) => destination(&j.name, &j.ssh),
                _ => hop.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `user@address:port` for a host's fields (the name when it has no address).
pub fn destination(name: &str, f: &SshFields) -> String {
    let f = f.normalized();
    let host = f.host_name.unwrap_or_else(|| name.to_string());
    let host = if host.contains(':') { format!("[{host}]") } else { host };
    let mut out = match f.user {
        Some(u) => format!("{u}@{host}"),
        None => host,
    };
    if let Some(p) = f.port {
        out.push_str(&format!(":{p}"));
    }
    out
}

/// Checks fields Skein will pass or write: each a value `sshconfig::write` accepts (one word,
/// no `#` or quotes); a host needs an address.
pub fn check_fields(f: &SshFields) -> Result<(), String> {
    let f = f.normalized();
    if f.host_name.is_none() {
        return Err("a host needs an address (HostName)".into());
    }
    for (k, v) in f.options() {
        crate::sshconfig::write::check_option(&k, &v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{LinkState, NewConnection, Store};

    fn fields(host: &str, user: Option<&str>, port: Option<u16>, jump: Option<&str>) -> SshFields {
        SshFields { host_name: Some(host.into()), user: user.map(Into::into), port, identity_file: None, proxy_jump: jump.map(Into::into) }
    }

    #[test]
    fn a_skein_only_host_runs_with_its_fields_and_a_config_host_without() {
        let s = Store::memory();
        let add = |name: &str, f: SshFields, owner: Owner| {
            s.insert(&NewConnection { name: name.into(), ssh: f, ..Default::default() }, owner, LinkState::InStep, None, None).unwrap()
        };
        let bastion = add("bastion-9", fields("10.9.0.1", Some("ops"), Some(2222), None), Owner::Skein);
        add("bastion-1", fields("10.1.0.1", None, None, None), Owner::Config);
        let db = add("prod-db-1", fields("10.40.2.11", Some("postgres"), None, Some("bastion-1,bastion-9")), Owner::Skein);
        let lookup = |n: &str| s.by_name(n).unwrap();
        assert_eq!(
            ssh_options(&db, &lookup),
            [
                ("HostName".to_string(), "10.40.2.11".to_string()),
                ("User".into(), "postgres".into()),
                // The config's jump host by name; Skein's own as an address.
                ("ProxyJump".into(), "bastion-1,ops@10.9.0.1:2222".into()),
            ]
        );
        assert!(ssh_options(&s.by_name("bastion-1").unwrap().unwrap(), &lookup).is_empty());
        // Gone from the config: run with what was last read, until the user chooses.
        s.set_state(&s.by_name("bastion-1").unwrap().unwrap().id, LinkState::Missing).unwrap();
        assert_eq!(ssh_options(&s.by_name("bastion-1").unwrap().unwrap(), &lookup), [("HostName".to_string(), "10.1.0.1".to_string())]);
        assert_eq!(bastion.name, "bastion-9");
    }

    #[test]
    fn a_local_shell_a_command_and_mosh_run_as_their_fields_say() {
        let s = Store::memory();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().display().to_string();
        let add = |name: &str, kind: &str, params: serde_json::Value| {
            s.insert_kind(&NewConnection { name: name.into(), ..Default::default() }, kind, &params).unwrap()
        };
        let zsh = add("work", "local", serde_json::json!({ "shell": "/bin/zsh", "args": ["-i"], "cwd": dir, "env": { "AWS_PROFILE": "work" } }));
        let zs = spec(&zsh, &|_| None).unwrap();
        assert_eq!((zs.program.as_str(), zs.args.as_slice()), ("/bin/zsh", ["-i".to_string()].as_slice()));
        assert_eq!(zs.cwd.as_deref(), Some(tmp.path()));
        assert!(zs.env.contains(&("AWS_PROFILE".into(), "work".into())) && zs.env.iter().any(|(k, _)| k == "TERM"));
        // A profile with nothing set: the login shell, -l, home.
        let plain = add("plain", "local", serde_json::json!({}));
        let p = spec(&plain, &|_| None).unwrap();
        assert_eq!(p.args, ["-l"]);
        assert_eq!(p.cwd, dirs::home_dir());

        let k = add("pod", "command", serde_json::json!({ "program": "kubectl", "args": ["exec", "-it", "web-0", "--", "bash"] }));
        let ks = spec(&k, &|_| None).unwrap();
        assert_eq!(ks.program, "kubectl");
        assert_eq!(ks.args, ["exec", "-it", "web-0", "--", "bash"], "words as they are, no shell");

        let m = add("phone", "mosh", serde_json::json!({ "hostName": "10.0.0.7", "user": "me" }));
        let ms = spec(&m, &|_| None).unwrap();
        assert_eq!(ms.program, "mosh");
        assert_eq!(ms.args, ["--ssh=ssh -o HostName=10.0.0.7 -o User=me", "--", "phone"]);
        assert!(spec(&s.insert(&new_ssh("box"), Owner::Skein, LinkState::InStep, None, None).unwrap(), &|_| None).is_err(), "ssh opens as ssh");
    }

    fn new_ssh(name: &str) -> NewConnection {
        NewConnection { name: name.into(), ssh: fields("10.0.0.1", None, None, None), ..Default::default() }
    }

    #[test]
    fn fields_are_checked_for_their_kind() {
        assert!(check_params("local", &serde_json::json!({ "shell": "/bin/bash", "env": { "A_1": "x" } })).is_ok());
        assert!(check_params("local", &serde_json::json!({ "env": { "1A": "x" } })).is_err());
        assert!(check_params("local", &serde_json::json!({ "args": ["a\nb"] })).is_err());
        assert!(check_params("command", &serde_json::json!({ "program": "  " })).is_err());
        assert!(check_params("command", &serde_json::json!({ "program": "docker", "args": ["exec", "-it", "web", "sh"] })).is_ok());
        assert!(check_params("mosh", &serde_json::json!({ "hostName": "10.0.0.7" })).is_ok());
        assert!(check_params("mosh", &serde_json::json!({})).is_err(), "an address is needed");
        assert!(check_params("serial", &serde_json::json!({})).is_err());
    }

    #[test]
    fn destinations_and_checks() {
        assert_eq!(destination("x", &fields("10.0.0.1", Some("me"), Some(2200), None)), "me@10.0.0.1:2200");
        assert_eq!(destination("x", &fields("fe80::1", None, Some(22), None)), "[fe80::1]");
        assert_eq!(destination("box", &SshFields::default()), "box");
        assert!(check_fields(&fields("10.0.0.1", Some("me"), None, None)).is_ok());
        assert!(check_fields(&SshFields::default()).is_err(), "an address is needed");
        assert!(check_fields(&fields("a b", None, None, None)).is_err());
        assert!(check_fields(&fields("a", Some("x#y"), None, None)).is_err());
    }
}
