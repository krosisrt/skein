//! What applies to a host, from OpenSSH itself: `ssh -G <alias>` (D4). skein never re-implements
//! OpenSSH's resolution (`Match`, `Host *`, `Include`, canonicalisation).

use crate::pty::Target;
use std::process::Command;

/// `ssh -G` output: lowercase keywords, in OpenSSH's order; a keyword may repeat
/// (`identityfile`, `localforward`).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Effective {
    pub options: Vec<(String, String)>,
}

impl Effective {
    pub fn parse(output: &str) -> Self {
        let options = output
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                if l.is_empty() {
                    return None;
                }
                Some(match l.split_once(' ') {
                    Some((k, v)) => (k.to_ascii_lowercase(), v.trim().to_string()),
                    None => (l.to_ascii_lowercase(), String::new()),
                })
            })
            .collect();
        Self { options }
    }

    /// The first value of a keyword.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.options.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// All values of a keyword.
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.options.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    /// `user@hostname` for log headers (DESIGN §10).
    pub fn user_host(&self) -> Option<String> {
        Some(format!("{}@{}", self.get("user")?, self.get("hostname")?))
    }

    /// The jump hosts on the way, from `proxyjump` ("you → bastion-1 → host"). Empty when none.
    pub fn route(&self) -> Vec<String> {
        self.hops().into_iter().map(|h| h.target).collect()
    }

    /// The host's own jump hosts (`proxyjump`), as written, one level.
    pub fn hops(&self) -> Vec<Hop> {
        match self.get("proxyjump") {
            None | Some("none") | Some("") => Vec::new(),
            Some(j) => j.split(',').map(str::trim).filter(|s| !s.is_empty()).map(Hop::new).collect(),
        }
    }

    /// A `ProxyCommand` other than none: the way in is a command, not a jump host.
    pub fn proxy_command(&self) -> bool {
        !matches!(self.get("proxycommand"), None | Some("none") | Some(""))
    }
}

/// One jump host on the way (SKEIN-26, docs/next/jump-chains.md).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Hop {
    /// The host as a person names it: no `ssh://`, no user, no port (`bastion-1`).
    pub label: String,
    /// As `ProxyJump` writes it, `ssh://` taken off (`admin@bastion-1:2222`): what `ssh -G` takes.
    pub target: String,
}

impl Hop {
    pub fn new(spec: &str) -> Self {
        let target = spec.strip_prefix("ssh://").unwrap_or(spec).trim_end_matches('/').to_string();
        let host = target.rsplit_once('@').map_or(target.as_str(), |(_, h)| h);
        let label = if let Some(rest) = host.strip_prefix('[') {
            rest.split(']').next().unwrap_or(rest).to_string()
        } else {
            match host.rsplit_once(':') {
                Some((h, p)) if !h.contains(':') && p.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
                _ => host.to_string(),
            }
        };
        Hop { label, target }
    }
}

/// The whole way to a host, from you: every jump host, and whether a proxy command is used.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chain {
    pub hops: Vec<Hop>,
    pub proxy_command: bool,
}

/// How deep a jump host's own jump hosts are followed.
pub const CHAIN_DEPTH: usize = 5;

impl Chain {
    /// The labels, you first: `["bastion-0", "bastion-1"]`.
    pub fn labels(&self) -> Vec<String> {
        self.hops.iter().map(|h| h.label.clone()).collect()
    }
}

/// The way to a host whose `ssh -G` is `e`: its jump hosts, and before them the first one's own
/// (OpenSSH reaches the later hops with `-J` from the earlier ones, which sets their way; the
/// first is reached as any host is), up to [`CHAIN_DEPTH`] deep; a loop stops it.
pub fn chain_from(e: &Effective, resolve: &dyn Fn(&str) -> Result<Effective, String>) -> Chain {
    let mut hops = e.hops();
    let proxy_command = e.proxy_command() && hops.is_empty();
    for _ in 0..CHAIN_DEPTH {
        let Some(first) = hops.first() else { break };
        let Ok(fe) = resolve(&first.target) else { break };
        let before = fe.hops();
        if before.is_empty() || before.iter().any(|b| hops.iter().any(|h| h.label == b.label)) {
            break;
        }
        hops.splice(0..0, before);
    }
    Chain { hops, proxy_command }
}

/// The way to `target`, from OpenSSH (`ssh -G` for it and for its first jump hosts).
pub fn chain(target: &str) -> Result<Chain, String> {
    chain_with(target, &[])
}

/// [`chain`] for a host Skein runs with options of its own (`crate::connect`).
pub fn chain_with(target: &str, options: &[(String, String)]) -> Result<Chain, String> {
    Ok(chain_from(&resolve_with(target, options)?, &resolve))
}

/// Runs `ssh -G` for `target` (an alias or `user@host:port`, refused if it could be an option).
/// `ssh` is looked up on PATH, as for sessions.
pub fn resolve(target: &str) -> Result<Effective, String> {
    resolve_with(target, &[])
}

/// `ssh -G` with `-o Key=Value` options first: a Skein-only host's fields (`crate::connect`), so
/// the info panel and the route say what the session will use.
pub fn resolve_with(target: &str, options: &[(String, String)]) -> Result<Effective, String> {
    Ok(Effective::parse(&raw_with(target, options)?))
}

/// `ssh -G`'s output as it is (debug mode, SKEIN-17, writes it to the debug file).
pub fn raw(target: &str) -> Result<String, String> {
    raw_with(target, &[])
}

/// [`raw`] with options, as [`resolve_with`]. Each is checked as `Spec::ssh_with` checks them.
pub fn raw_with(target: &str, options: &[(String, String)]) -> Result<String, String> {
    let t = Target::parse(target)?;
    let mut cmd = Command::new("ssh");
    cmd.arg("-G");
    for (k, v) in options {
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric()) || v.chars().any(|c| c.is_control()) {
            return Err(format!("ssh option {k:?}: not one"));
        }
        cmd.arg("-o").arg(format!("{k}={v}"));
    }
    if let Some(p) = t.port {
        cmd.arg("-p").arg(p.to_string());
    }
    cmd.arg(t.destination());
    let out = cmd.output().map_err(|e| format!("could not run ssh -G: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ssh -G {target} failed: {}", err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hop_is_named_as_a_person_names_it() {
        let l = |s: &str| Hop::new(s).label;
        assert_eq!(l("bastion-1"), "bastion-1");
        assert_eq!(l("admin@bastion-1:2222"), "bastion-1");
        assert_eq!(l("ssh://admin@bastion-1:2222"), "bastion-1");
        assert_eq!(l("[fe80::1]:22"), "fe80::1");
        assert_eq!(l("ops@10.0.0.5"), "10.0.0.5");
        assert_eq!(Hop::new("ssh://admin@bastion-1:2222").target, "admin@bastion-1:2222");
    }

    fn eff(proxyjump: Option<&str>, proxycommand: Option<&str>) -> Effective {
        let mut options = vec![("hostname".to_string(), "x".to_string())];
        if let Some(j) = proxyjump {
            options.push(("proxyjump".into(), j.into()));
        }
        if let Some(c) = proxycommand {
            options.push(("proxycommand".into(), c.into()));
        }
        Effective { options }
    }

    #[test]
    fn the_chain_follows_the_first_jump_hosts_own_jump() {
        // prod -> bastion-1 (which itself goes through bastion-0, through edge).
        let resolve = |t: &str| -> Result<Effective, String> {
            Ok(match t {
                "bastion-1" => eff(Some("bastion-0"), None),
                "bastion-0" => eff(Some("edge"), None),
                _ => eff(None, None),
            })
        };
        let c = chain_from(&eff(Some("bastion-1,admin@inner:2222"), None), &resolve);
        assert_eq!(c.labels(), ["edge", "bastion-0", "bastion-1", "inner"]);
        assert!(!c.proxy_command);
        // Direct: nothing.
        assert!(chain_from(&eff(None, None), &resolve).hops.is_empty());
    }

    #[test]
    fn a_loop_and_depth_stop_the_chain_and_a_proxy_command_is_said() {
        let looping = |t: &str| -> Result<Effective, String> { Ok(eff(Some(if t == "a" { "b" } else { "a" }), None)) };
        assert_eq!(chain_from(&eff(Some("a"), None), &looping).labels(), ["b", "a"]);
        let deep = |t: &str| -> Result<Effective, String> {
            let n: usize = t.trim_start_matches('h').parse().unwrap_or(0);
            Ok(eff(Some(&format!("h{}", n + 1)), None))
        };
        assert_eq!(chain_from(&eff(Some("h0"), None), &deep).hops.len(), 1 + super::CHAIN_DEPTH);
        let pc = chain_from(&eff(None, Some("nc -X 5 -x proxy:1080 %h %p")), &|_| Err("x".into()));
        assert!(pc.proxy_command && pc.hops.is_empty());
        assert!(!chain_from(&eff(None, Some("none")), &|_| Err("x".into())).proxy_command);
    }

    use super::*;

    const SAMPLE: &str = "host prod-db-1\nuser postgres\nhostname 10.1.2.3\nport 22\nidentityfile ~/.ssh/id_ed25519\nidentityfile ~/.ssh/id_rsa\nproxyjump bastion-1,bastion-2\nserveraliveinterval 15\n";

    #[test]
    fn parses_ssh_g_output() {
        let e = Effective::parse(SAMPLE);
        assert_eq!(e.get("hostname"), Some("10.1.2.3"));
        assert_eq!(e.all("identityfile"), ["~/.ssh/id_ed25519", "~/.ssh/id_rsa"]);
        assert_eq!(e.user_host().as_deref(), Some("postgres@10.1.2.3"));
        assert_eq!(e.route(), ["bastion-1", "bastion-2"]);
        assert!(Effective::parse("proxyjump none\n").route().is_empty());
    }

    #[test]
    fn refuses_option_like_targets() {
        assert!(resolve("-oProxyCommand=evil").is_err());
    }

    /// Against the real OpenSSH when it is installed (ssh -G reads no network). Skipped
    /// otherwise; the CI image installs openssh-client for it.
    #[test]
    fn real_ssh_g_when_available() {
        if Command::new("ssh").arg("-V").output().is_err() {
            eprintln!("ssh not installed: skipped");
            return;
        }
        let e = resolve("someone@example.invalid:2222").unwrap();
        assert_eq!(e.get("user"), Some("someone"));
        assert_eq!(e.get("hostname"), Some("example.invalid"));
        assert_eq!(e.get("port"), Some("2222"));
        // A Skein-only host's fields as options (crate::connect).
        let o = |k: &str, v: &str| (k.to_string(), v.to_string());
        let e = resolve_with("skein-only-host", &[o("HostName", "10.40.2.11"), o("User", "postgres"), o("Port", "2200")]).unwrap();
        assert_eq!((e.get("hostname"), e.get("user"), e.get("port")), (Some("10.40.2.11"), Some("postgres"), Some("2200")));
        assert!(resolve_with("x", &[o("Bad Key", "v")]).is_err());
    }
}
