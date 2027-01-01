//! SSH keys (CONN-010, #455): which keys exist, which agent holds them and which saved hosts
//! offer them, and panes that run the user's own `ssh-keygen` and `ssh-add`.
//!
//! Seyal keeps no key store. It never opens a private key file: the passphrase check is
//! `ssh-keygen -y` with an empty passphrase, whose output is dropped. A passphrase is typed by the
//! person into the tool running in the pane: Seyal never reads, keeps or logs it. Listing runs only
//! local programs: `ssh-keygen -l`, `ssh-add -l` and `ssh -G`, which evaluates the local ssh config
//! and connects nowhere (a `Match exec` line in that config still runs, as for any ssh run). No
//! remote command, nothing in the background.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::remote::profile::Profile;
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// The most key pairs listed; the rest are counted in `omitted`.
pub const MAX_KEYS: usize = 64;
/// The most directory entries looked at in the key folder.
const MAX_DIR_ENTRIES: usize = 4096;
/// The most keys kept from one agent.
const MAX_AGENT_KEYS: usize = 64;
/// The most agents asked: the environment's and up to this many minus one named by host config.
const MAX_AGENTS: usize = 8;
/// The most identity files kept per host.
const MAX_HOST_IDENTITIES: usize = 8;
/// The most characters kept of a key comment, fingerprint or type: shown, never passed on.
const MAX_TEXT: usize = 512;
/// The longest path taken as a parameter (`identity_file`, `file`). A path is returned whole up
/// to this and left out past it, never cut.
const MAX_PATH: usize = 1024;
/// One tool run.
const RUN_TIMEOUT: Duration = Duration::from_secs(5);
/// The whole listing: no new tool run starts after this, and what was not reached is reported
/// unchecked (`incomplete: true`), so one listing ends within this plus one run.
const LIST_BUDGET: Duration = Duration::from_secs(20);

/// Key types `sshkey.generate` offers, with the default first.
const TYPES: &[&str] = &["ed25519", "ecdsa", "rsa"];

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// `~` and `~/...` against `HOME`; anything else unchanged.
pub(super) fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), home()) {
        (Some(""), Some(h)) => h,
        (Some(rest), Some(h)) if rest.starts_with('/') => h.join(&rest[1..]),
        _ => PathBuf::from(path),
    }
}

fn clip(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect()
}

/// `path` as it is, or nothing when no action would take it.
fn whole(path: &str) -> Option<String> {
    (path.len() <= MAX_PATH && !path.chars().any(char::is_control)).then(|| path.to_owned())
}

/// One `ssh-keygen -l` / `ssh-add -l` line: `<bits> <fingerprint> <comment...> (<TYPE>)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyLine {
    pub bits: u32,
    pub fingerprint: String,
    pub comment: String,
    pub kind: String,
}

impl KeyLine {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        let (bits, rest) = line.split_once(' ')?;
        let bits = bits.parse().ok()?;
        let (fingerprint, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        if !fingerprint.contains(':') {
            return None;
        }
        let rest = rest.trim();
        let (comment, kind) = match rest.rsplit_once(" (") {
            Some((c, k)) if k.ends_with(')') => (c, &k[..k.len() - 1]),
            _ if rest.starts_with('(') && rest.ends_with(')') => ("", &rest[1..rest.len() - 1]),
            _ => (rest, ""),
        };
        Some(Self {
            bits,
            fingerprint: clip(fingerprint),
            comment: clip(comment),
            kind: clip(kind),
        })
    }

    fn view(&self) -> Value {
        json!({"type": self.kind, "bits": self.bits, "fingerprint": self.fingerprint,
            "comment": self.comment})
    }
}

/// What `ssh -G` says a host will use for authentication.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HostAuth {
    pub identity_files: Vec<String>,
    pub identities_only: bool,
    /// `IdentityAgent` as ssh resolved it (`none`, `SSH_AUTH_SOCK`, `$VAR` or a socket path).
    pub identity_agent: Option<String>,
    /// Identity files not listed: past the count kept, or a path too long to pass on.
    pub identity_files_omitted: usize,
    /// ssh names an agent socket too long to pass on: no other agent stands in for it.
    pub identity_agent_omitted: bool,
}

impl HostAuth {
    pub fn parse(out: &str) -> Self {
        let mut a = Self::default();
        for line in out.lines() {
            let Some((k, v)) = line.split_once(' ') else {
                continue;
            };
            match k {
                "identityfile" => match whole(&expand(v.trim()).to_string_lossy()) {
                    Some(path) if a.identity_files.len() < MAX_HOST_IDENTITIES => {
                        a.identity_files.push(path);
                    }
                    _ => a.identity_files_omitted += 1,
                },
                "identitiesonly" => a.identities_only = v.trim() == "yes",
                "identityagent" => {
                    a.identity_agent = whole(v.trim());
                    a.identity_agent_omitted = a.identity_agent.is_none();
                }
                _ => {}
            }
        }
        a
    }

    /// The agent socket this host uses: `None` when it uses none, `Some(None)` for the
    /// environment's `SSH_AUTH_SOCK`, `Some(Some(path))` for another socket.
    fn agent_socket(&self) -> Option<Option<String>> {
        if self.identity_agent_omitted {
            return None;
        }
        match self.identity_agent.as_deref() {
            None | Some("SSH_AUTH_SOCK") => Some(None),
            Some("none") => None,
            Some(v) if v.starts_with('$') => Some(std::env::var(&v[1..]).ok()),
            Some(v) => Some(Some(v.to_string())),
        }
    }
}

/// Whether a private key has a passphrase, from `ssh-keygen -y -P ''`'s exit and message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passphrase {
    Set,
    None,
    Unknown,
}

impl Passphrase {
    pub fn from_run(status: Option<i32>, stderr: &str) -> Self {
        if status == Some(0) {
            Passphrase::None
        } else if stderr.contains("incorrect passphrase") {
            Passphrase::Set
        } else {
            Passphrase::Unknown
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Passphrase::Set => "set",
            Passphrase::None => "none",
            Passphrase::Unknown => "unknown",
        }
    }
}

/// One local tool run, bounded; never a shell.
pub(super) fn run(
    program: &str,
    args: &[&str],
    env: &[(&str, Option<&str>)],
) -> Option<crate::remote::Output> {
    let mut c = crate::childenv::command(program);
    c.args(args);
    // No prompt can appear: nothing reads a terminal, and no askpass helper is started.
    c.env_remove("SSH_ASKPASS")
        .env("SSH_ASKPASS_REQUIRE", "never");
    for (k, v) in env {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    // No Seyal socket or credential variable reaches the tool (or the config's `Match exec`).
    crate::childenv::clean(&mut c);
    crate::remote::run(c, None, RUN_TIMEOUT).ok()
}

/// One agent's answer to `ssh-add -l`.
struct Agent {
    socket: Option<String>,
    source: &'static str,
    state: &'static str,
    keys: Vec<KeyLine>,
    hosts: Vec<String>,
}

fn ask_agent(ssh_add: &str, socket: Option<String>, source: &'static str, ask: bool) -> Agent {
    let mut a = Agent {
        socket,
        source,
        state: "not_configured",
        keys: Vec::new(),
        hosts: Vec::new(),
    };
    let Some(sock) = a.socket.clone() else {
        return a;
    };
    if !ask {
        a.state = "not_checked";
        return a;
    }
    let o = run(ssh_add, &["-l"], &[("SSH_AUTH_SOCK", Some(&sock))]);
    a.state = match o {
        Some(o) if o.status == Some(0) => {
            a.keys = String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(KeyLine::parse)
                .take(MAX_AGENT_KEYS)
                .collect();
            "running"
        }
        // "The agent has no identities."
        Some(o) if o.status == Some(1) => "empty",
        _ => "unreachable",
    };
    a
}

/// What the `userknownhostsfile` line of `ssh -G` says about the first file.
#[derive(Debug, PartialEq, Eq)]
enum KnownHosts {
    Path(String),
    None,
    /// Several files or one path with spaces: ssh prints both the same way.
    Unclear,
}

/// The first configured file, never cut at a space: the whole value when it names a file, else
/// its first part when every part is an absolute path.
fn known_hosts_of(settings: &str) -> KnownHosts {
    let Some(value) = settings
        .lines()
        .find_map(|l| l.strip_prefix("userknownhostsfile "))
    else {
        return KnownHosts::None;
    };
    let value = value.trim();
    if value.is_empty() || value == "none" {
        return KnownHosts::None;
    }
    let text = |word: &str| expand(word).to_str().map(str::to_owned);
    let usable =
        |p: &String| p.starts_with('/') && p.len() <= 1024 && !p.chars().any(char::is_control);
    if let Some(whole) = text(value).filter(|p| usable(p) && Path::new(p).is_file()) {
        return KnownHosts::Path(whole);
    }
    let parts: Option<Vec<String>> = value
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(|w| text(w).filter(usable))
        .collect();
    match parts.and_then(|p| p.into_iter().next()) {
        Some(first) => KnownHosts::Path(first),
        None => KnownHosts::Unclear,
    }
}

/// A private key next to each `*.pub` in `dir`, sorted, at most `MAX_KEYS` (and how many more).
fn key_pairs(dir: &Path) -> (Vec<(PathBuf, PathBuf)>, usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let found: std::collections::BTreeSet<PathBuf> = rd
        .take(MAX_DIR_ENTRIES)
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    // A path the system refuses for its length (1023 bytes on macOS) names a key all the same.
    let too_long = |path: &Path| {
        path.metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::InvalidFilename)
    };
    let mut unreachable = 0;
    let mut pairs: Vec<(PathBuf, PathBuf)> = found
        .iter()
        .filter_map(|public| {
            let private = public.to_str()?.strip_suffix(".pub").map(PathBuf::from)?;
            if found.contains(&private) && (too_long(public) || too_long(&private)) {
                unreachable += 1;
                return None;
            }
            // The private file is only checked to exist; it is never opened by Seyal.
            (public.is_file() && private.is_file()).then(|| (private, public.clone()))
        })
        .collect();
    pairs.sort();
    let omitted = unreachable + pairs.len().saturating_sub(MAX_KEYS);
    pairs.truncate(MAX_KEYS);
    (pairs, omitted)
}

impl Runtime {
    pub(crate) fn sshkey_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "sshkey.list" => self.sshkey_list(p),
            "sshkey.generate" => self.sshkey_generate(p),
            "sshkey.add_to_agent" => self.sshkey_add_to_agent(p),
            "sshkey.public_key" => self.sshkey_public_key(p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    fn key_dir(&self) -> Result<PathBuf, crate::proto::ErrorBody> {
        let d = self.setting_str("remote.ssh_key_dir");
        let dir = expand(if d.trim().is_empty() {
            "~/.ssh"
        } else {
            d.trim()
        });
        if dir.is_absolute() {
            Ok(dir)
        } else {
            Err(err(
                "invalid_params",
                "remote.ssh_key_dir must be an absolute path or start with ~/",
            ))
        }
    }

    pub(super) fn tool(&self, key: &str, default: &str) -> String {
        let t = self.setting_str(key);
        if t.trim().is_empty() {
            default.into()
        } else {
            t.trim().into()
        }
    }

    fn sshkey_list(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct List {
            /// `false`: which saved hosts use a key is not asked, so no `ssh` is started.
            usage: Option<bool>,
        }
        let asked: List = crate::runtime::params(if p.is_null() { json!({}) } else { p })?;
        let usage = asked.usage.unwrap_or(true);
        let started = Instant::now();
        let skipped = Cell::new(false);
        let in_budget = || {
            let left = started.elapsed() < LIST_BUDGET;
            skipped.set(skipped.get() || !left);
            left
        };
        let keygen = self.tool("remote.ssh_keygen_path", "ssh-keygen");
        let ssh_add = self.tool("remote.ssh_add_path", "ssh-add");
        let dir = self.key_dir()?;
        let profiles: Vec<Profile> = if usage {
            self.rx().hosts.locked().profiles.clone()
        } else {
            Vec::new()
        };

        // Hosts: what the local ssh config makes of each profile (no connection is made).
        let mut hosts: Vec<(Profile, Option<HostAuth>)> = Vec::with_capacity(profiles.len());
        for prof in profiles {
            let auth = (in_budget() && prof.validate().is_ok())
                .then(|| {
                    let argv = crate::remote::ssh::config_argv(&prof);
                    // census: sshkey.list
                    let program = crate::remote::ssh::program();
                    let args: Vec<&str> = argv.iter().map(String::as_str).collect();
                    run(&program, &args, &[])
                })
                .flatten()
                .filter(|o| o.status == Some(0))
                .map(|o| HostAuth::parse(&String::from_utf8_lossy(&o.stdout)));
            hosts.push((prof, auth));
        }

        // Agents: the environment's, then each other socket the hosts' config names.
        let env_sock = std::env::var("SSH_AUTH_SOCK")
            .ok()
            .filter(|s| !s.is_empty());
        let mut agents = vec![ask_agent(&ssh_add, env_sock, "environment", in_budget())];
        for (prof, auth) in &hosts {
            let Some(sock) = auth.as_ref().and_then(HostAuth::agent_socket) else {
                continue;
            };
            let i = match sock {
                None => Some(0),
                Some(s) => match agents.iter().position(|a| a.socket.as_deref() == Some(&s)) {
                    Some(i) => Some(i),
                    None if agents.len() < MAX_AGENTS => {
                        agents.push(ask_agent(&ssh_add, Some(s), "ssh_config", in_budget()));
                        Some(agents.len() - 1)
                    }
                    None => None,
                },
            };
            if let Some(i) = i {
                agents[i].hosts.push(prof.id.clone());
            }
        }

        // Keys: public metadata from the .pub file; the passphrase state from ssh-keygen.
        let (pairs, mut omitted) = key_pairs(&dir);
        let mut keys = Vec::with_capacity(pairs.len());
        let mut resolved_identities = HashMap::new();
        for (private, public) in pairs {
            let ask = in_budget();
            let Some(private_s) = private.to_str().and_then(whole) else {
                omitted += 1;
                continue;
            };
            let public_s = public.to_string_lossy().to_string();
            let line = ask
                .then(|| run(&keygen, &["-l", "-f", &public_s], &[]))
                .flatten()
                .filter(|o| o.status == Some(0))
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .next()
                        .and_then(KeyLine::parse)
                });
            // The derived public key on stdout is dropped; stderr is read only for its verdict.
            let passphrase = (ask && in_budget())
                .then(|| run(&keygen, &["-y", "-P", "", "-f", &private_s], &[]))
                .flatten()
                .map_or(Passphrase::Unknown, |o| {
                    Passphrase::from_run(o.status, &o.stderr)
                });
            let held: Vec<Value> = agents
                .iter()
                .filter(|a| {
                    line.as_ref()
                        .is_some_and(|l| a.keys.iter().any(|k| k.fingerprint == l.fingerprint))
                })
                .map(|a| json!(a.socket))
                .collect();
            let mut listed_path = None;
            let mut matches_identity = |identity: &str| {
                if identity == private_s {
                    return true;
                }
                let path = Path::new(identity);
                if !path.is_absolute() || !in_budget() {
                    return false;
                }
                // Compare paths without opening key contents. Cache each SSH-side lookup
                // across the inventory and resolve the listed path only when needed.
                let resolved = resolved_identities
                    .entry(identity.to_owned())
                    .or_insert_with(|| path.canonicalize().ok());
                resolved.as_ref().is_some_and(|resolved| {
                    listed_path
                        .get_or_insert_with(|| private.canonicalize().ok())
                        .as_ref()
                        == Some(resolved)
                })
            };
            let users: Vec<Value> = hosts
                .iter()
                .filter_map(|(prof, auth)| {
                    if prof
                        .identity_file
                        .as_deref()
                        .is_some_and(&mut matches_identity)
                    {
                        Some("profile")
                    } else if auth
                        .as_ref()
                        .is_some_and(|a| a.identity_files.iter().any(|path| matches_identity(path)))
                    {
                        Some("ssh_config")
                    } else {
                        None
                    }
                    .map(|via| json!({"host_id": prof.id, "label": prof.label, "via": via}))
                })
                .collect();
            let mut v = line.as_ref().map_or_else(
                || json!({"type": null, "bits": null, "fingerprint": null, "comment": null}),
                KeyLine::view,
            );
            v["file"] = json!(private_s);
            v["public_file"] = json!(public_s);
            v["passphrase"] = json!(passphrase.label());
            v["in_agent"] = json!(!held.is_empty());
            v["agents"] = json!(held);
            v["hosts"] = json!(users);
            keys.push(v);
        }

        let hosts_v: Vec<Value> = hosts
            .iter()
            .map(|(prof, auth)| match auth {
                Some(a) => json!({"host_id": prof.id, "label": prof.label, "checked": true,
                    "identity_file": prof.identity_file,
                    "identities_only": a.identities_only, "identity_files": a.identity_files,
                    "identity_files_omitted": a.identity_files_omitted,
                    "identity_agent": a.identity_agent,
                    "identity_agent_omitted": a.identity_agent_omitted}),
                None => json!({"host_id": prof.id, "label": prof.label, "checked": false,
                    "identity_file": prof.identity_file,
                    "identities_only": prof.identities_only}),
            })
            .collect();
        let agents_v: Vec<Value> = agents
            .iter()
            .map(|a| {
                json!({"socket": a.socket, "source": a.source, "state": a.state,
                    "keys": a.keys.iter().map(KeyLine::view).collect::<Vec<_>>(),
                    "hosts": a.hosts})
            })
            .collect();
        Ok(json!({
            "dir": dir.to_string_lossy(),
            "usage": usage,
            "keys": keys,
            "omitted": omitted,
            "incomplete": skipped.get(),
            "agents": agents_v,
            "hosts": hosts_v,
        }))
    }

    fn sshkey_generate(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Generate {
            file: Option<String>,
            #[serde(rename = "type")]
            kind: Option<String>,
            bits: Option<u32>,
            comment: Option<String>,
            pane: String,
            placement: String,
            dir: Option<String>,
        }
        let a: Generate = crate::runtime::params(p)?;
        let kind = a.kind.as_deref().unwrap_or(TYPES[0]);
        if !TYPES.contains(&kind) {
            return Err(err("invalid_params", "type must be ed25519, ecdsa or rsa"));
        }
        let bits_ok = match (kind, a.bits) {
            (_, None) => true,
            ("ed25519", Some(_)) => false,
            ("ecdsa", Some(b)) => matches!(b, 256 | 384 | 521),
            (_, Some(b)) => (3072..=16384).contains(&b),
        };
        if !bits_ok {
            return Err(err(
                "invalid_params",
                "bits: none for ed25519, 256/384/521 for ecdsa, 3072..16384 for rsa",
            ));
        }
        if let Some(c) = &a.comment
            && (c.len() > 256 || c.chars().any(char::is_control))
        {
            return Err(err(
                "invalid_params",
                "comment must be at most 256 printable characters",
            ));
        }
        let file = match &a.file {
            Some(f) => {
                let path = expand(f);
                if !path.is_absolute()
                    || f.len() > 1024
                    || f.chars().any(char::is_control)
                    || f.ends_with(".pub")
                {
                    return Err(err(
                        "invalid_params",
                        "file must be an absolute path (or start with ~/) for the private key, not the .pub",
                    ));
                }
                path
            }
            None => self.free_key_file(kind)?,
        };
        let public = PathBuf::from(format!("{}.pub", file.display()));
        if file.symlink_metadata().is_ok() || public.symlink_metadata().is_ok() {
            return Err(err(
                "conflict",
                format!(
                    "{} or its .pub already exists; Seyal never overwrites a key",
                    file.display()
                ),
            ));
        }
        let file_s = file.to_string_lossy().to_string();
        let mut argv = vec![
            self.tool("remote.ssh_keygen_path", "ssh-keygen"),
            "-t".into(),
            kind.into(),
        ];
        if let Some(b) = a.bits {
            argv.extend(["-b".into(), b.to_string()]);
        }
        if let Some(c) = &a.comment {
            argv.extend(["-C".into(), c.clone()]);
        }
        argv.extend(["-f".into(), file_s.clone()]);
        let (session, attempt) =
            self.spawn_key_tool_pane(&argv, &a.pane, &a.placement, a.dir.as_deref())?;
        let (placed, check) = match attempt {
            crate::runtime::PlacementAttempt::Placed(placed, check) => (placed, check),
            crate::runtime::PlacementAttempt::Refused(result) => {
                return Ok(json!({"placement": result}));
            }
        };
        let mut out = json!({"session": session, "pane": placed.pane, "tab": placed.tab, "file": file_s,
            "public_file": public.to_string_lossy(), "type": kind});
        if let Some(check) = check {
            out["placement"] = json!(check);
        }
        self.emit("sshkey.generate_opened", out.clone());
        Ok(out)
    }

    /// The `.pub` beside a key `sshkey.list` lists. The private key is never opened.
    fn sshkey_public_key(&self, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Public {
            file: String,
        }
        let a: Public = crate::runtime::params(p)?;
        let file = expand(&a.file);
        let (_, public) = key_pairs(&self.key_dir()?)
            .0
            .into_iter()
            .find(|(private, _)| *private == file)
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "file must be a private key that sshkey.list lists",
                )
            })?;
        let public_key = super::install_key::read_public_key(&public)?;
        let public_file = public.to_string_lossy().to_string();
        let keygen = self.tool("remote.ssh_keygen_path", "ssh-keygen");
        let fingerprint = run(&keygen, &["-l", "-f", &public_file], &[])
            .filter(|o| o.status == Some(0))
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .and_then(KeyLine::parse)
            })
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "ssh-keygen could not read the file as a public key",
                )
            })?
            .fingerprint;
        Ok(json!({"public_key": public_key, "fingerprint": fingerprint,
            "public_file": public_file}))
    }

    /// Where ssh would look up a saved host's key: the first `userknownhostsfile` of `ssh -G`.
    /// The file itself is not read.
    pub(super) fn host_known_hosts_path(&self, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Known {
            host_id: String,
        }
        let a: Known = crate::runtime::params(p)?;
        let prof = self.host(&a.host_id)?;
        prof.validate().map_err(|e| err("invalid_params", e))?;
        let argv = crate::remote::ssh::config_argv(&prof);
        // census: host.known_hosts_path
        let program = crate::remote::ssh::program();
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let printed = run(&program, &args, &[])
            .filter(|o| o.status == Some(0))
            .ok_or_else(|| err("io", "ssh -G did not print the settings for this host"))?;
        match known_hosts_of(&String::from_utf8_lossy(&printed.stdout)) {
            KnownHosts::Path(path) => Ok(json!({"path": path})),
            KnownHosts::None => Err(err(
                "not_found",
                "ssh names no known_hosts file for this host",
            )),
            KnownHosts::Unclear => Err(err(
                "unavailable",
                "cannot tell the known_hosts path: ssh -G prints a path with spaces the same way as several paths",
            )),
        }
    }

    /// The first `id_<type>`, `id_<type>_2`, ... in the key folder with neither file present.
    fn free_key_file(&self, kind: &str) -> Result<PathBuf, crate::proto::ErrorBody> {
        let dir = self.key_dir()?;
        (1..=99)
            .map(|n| {
                dir.join(if n == 1 {
                    format!("id_{kind}")
                } else {
                    format!("id_{kind}_{n}")
                })
            })
            .find(|f| {
                f.symlink_metadata().is_err()
                    && Path::new(&format!("{}.pub", f.display()))
                        .symlink_metadata()
                        .is_err()
            })
            .ok_or_else(|| err("conflict", "no free key file name; give file"))
    }

    fn sshkey_add_to_agent(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Add {
            file: String,
            #[serde(default)]
            keychain: bool,
            pane: String,
            placement: String,
            dir: Option<String>,
        }
        let a: Add = crate::runtime::params(p)?;
        let file = expand(&a.file);
        if !file.is_absolute() || a.file.len() > 1024 || a.file.chars().any(char::is_control) {
            return Err(err(
                "invalid_params",
                "file must be an absolute path (or start with ~/)",
            ));
        }
        // Only checked to exist: ssh-add opens it, in the pane.
        if !file.is_file() {
            return Err(err("not_found", format!("no key file {}", file.display())));
        }
        if a.keychain && !cfg!(target_os = "macos") {
            return Err(err(
                "invalid_params",
                "keychain is only available on macOS (ssh-add --apple-use-keychain)",
            ));
        }
        let file_s = file.to_string_lossy().to_string();
        let mut argv = vec![self.tool("remote.ssh_add_path", "ssh-add")];
        if a.keychain {
            argv.push("--apple-use-keychain".into());
        }
        argv.extend(["--".into(), file_s.clone()]);
        let (session, attempt) =
            self.spawn_key_tool_pane(&argv, &a.pane, &a.placement, a.dir.as_deref())?;
        let (placed, check) = match attempt {
            crate::runtime::PlacementAttempt::Placed(placed, check) => (placed, check),
            crate::runtime::PlacementAttempt::Refused(result) => {
                return Ok(json!({"placement": result}));
            }
        };
        let mut out = json!({"session": session, "pane": placed.pane, "tab": placed.tab, "file": file_s,
            "keychain": a.keychain});
        if let Some(check) = check {
            out["placement"] = json!(check);
        }
        self.emit("sshkey.add_to_agent_opened", out.clone());
        Ok(out)
    }

    /// Opens a pane next to `anchor` running a local key tool; the person answers its prompts.
    pub(super) fn spawn_key_tool_pane(
        &self,
        argv: &[String],
        anchor: &str,
        placement: &str,
        dir: Option<&str>,
    ) -> Result<(String, crate::runtime::PlacementAttempt), crate::proto::ErrorBody> {
        if anchor.is_empty() {
            return Err(err("invalid_params", "pane is required"));
        }
        let placement = crate::runtime::PanePlacement::parse(anchor.to_string(), placement, dir)?;
        if self.model.locked().workspace_of_pane(anchor).is_none() {
            return Err(err("not_found", format!("no pane {anchor}")));
        }
        let _handoff = self.origin_handoff.try_lock().map_err(|_| {
            err(
                "busy",
                "pane startup overlaps live handoff; retry when handoff finishes",
            )
        })?;
        self.refuse_layout_if_handed_off()?;
        if self.occupied_session_count() >= crate::runtime::MAX_SESSIONS {
            return Err(err("busy", "too many sessions"));
        }
        self.grant_kind_admit("session")?;
        let session = self.reserve_session_id()?;
        let placed = self.attempt_placed_session(
            &session,
            argv,
            placement,
            crate::runtime::state::SessMeta::default(),
        )?;
        Ok((session, placed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_lines_parse_with_spaces_and_without_comment() {
        let k = KeyLine::parse("256 SHA256:abc c o mment (ED25519)").unwrap();
        assert_eq!(
            (
                k.bits,
                k.fingerprint.as_str(),
                k.comment.as_str(),
                k.kind.as_str()
            ),
            (256, "SHA256:abc", "c o mment", "ED25519")
        );
        let k = KeyLine::parse("3072 SHA256:x (RSA)").unwrap();
        assert_eq!((k.comment.as_str(), k.kind.as_str()), ("", "RSA"));
        assert!(KeyLine::parse("The agent has no identities.").is_none());
    }

    #[test]
    fn host_auth_reads_identity_lines() {
        let a = HostAuth::parse(
            "user me\nidentitiesonly yes\nidentityfile /k/a\nidentityfile /k/b\nidentityagent none\n",
        );
        assert!(a.identities_only);
        assert_eq!(a.identity_files, vec!["/k/a", "/k/b"]);
        assert_eq!(a.agent_socket(), None);
        assert_eq!(HostAuth::parse("").agent_socket(), Some(None));
        let s = HostAuth::parse("identityagent /run/x.sock\n");
        assert_eq!(s.agent_socket(), Some(Some("/run/x.sock".into())));
    }

    #[test]
    fn known_hosts_is_the_first_file_as_an_absolute_path() {
        let path = |p: &str| KnownHosts::Path(p.into());
        assert_eq!(
            known_hosts_of("user me\nuserknownhostsfile /k/a /k/b\n"),
            path("/k/a")
        );
        assert_eq!(
            known_hosts_of("userknownhostsfile none\n"),
            KnownHosts::None
        );
        assert_eq!(
            known_hosts_of("globalknownhostsfile /g\n"),
            KnownHosts::None
        );
        for unclear in ["relative", "/a dir/kh", "/a/my keys /b"] {
            let line = format!("userknownhostsfile {unclear}\n");
            assert_eq!(known_hosts_of(&line), KnownHosts::Unclear, "{unclear}");
        }
    }

    #[test]
    fn passphrase_verdicts() {
        assert_eq!(Passphrase::from_run(Some(0), ""), Passphrase::None);
        assert_eq!(
            Passphrase::from_run(
                Some(255),
                "Load key \"k\": incorrect passphrase supplied to decrypt private key"
            ),
            Passphrase::Set
        );
        assert_eq!(
            Passphrase::from_run(Some(255), "Load key \"k\": bad permissions"),
            Passphrase::Unknown
        );
    }

    #[test]
    fn a_path_from_ssh_is_whole_or_left_out() {
        let kept = format!("/{}", "k".repeat(700));
        let over = format!("/{}", "o".repeat(1100));
        let a = HostAuth::parse(&format!(
            "identityfile {kept}\nidentityfile {over}\nidentityagent {over}\n"
        ));
        assert_eq!(a.identity_files, [kept.as_str()]);
        assert_eq!(a.identity_files_omitted, 1);
        assert_eq!(a.identity_agent, None);
        assert!(a.identity_agent_omitted);
        // An agent that cannot be named is not replaced by the environment's.
        assert_eq!(a.agent_socket(), None);
        let long_agent = format!("identityagent {kept}\n");
        assert_eq!(
            HostAuth::parse(&long_agent).agent_socket(),
            Some(Some(kept))
        );
    }

    /// Writes a key pair by its bare names: its full path may be longer than the system takes.
    fn write_key_in(dir: &std::path::Path, name: &str) {
        let made = std::process::Command::new("/bin/sh")
            .args(["-c", "cd \"$1\" && : > \"$2\" && : > \"$2.pub\"", "sh"])
            .arg(dir)
            .arg(name)
            .status()
            .unwrap();
        assert!(made.success());
    }

    #[test]
    fn a_key_whose_path_the_system_refuses_is_counted() {
        let system = if cfg!(target_os = "macos") {
            1024
        } else {
            4096
        };
        let mut dir = crate::test_support::unique_dir("sshkeys-refused");
        while dir.as_os_str().len() + 150 < system - 150 {
            dir.push("d".repeat(149));
        }
        std::fs::create_dir_all(&dir).unwrap();
        let long = "i".repeat(240);
        write_key_in(&dir, &long);
        assert!(std::fs::metadata(dir.join(&long)).is_err());
        write_key_in(&dir, "ok");
        let (pairs, omitted) = key_pairs(&dir);
        let names: Vec<_> = pairs
            .iter()
            .filter_map(|(key, _)| key.file_name())
            .collect();
        assert_eq!((names, omitted), (vec!["ok".as_ref()], 1));
    }

    #[test]
    fn a_listed_key_path_is_whole_or_left_out_and_counted() {
        let d = crate::test_support::unique_dir("sshkeys-long");
        let r = crate::runtime::Runtime::with_state(Some(d.join("layout.json")));
        // Two key folders (the setting itself is at most 1024 bytes): one whose key paths pass
        // 512 bytes, one whose pass 1024.
        for (depth, name, listed) in [(3, 2, true), (4, 240, false)] {
            let name = "i".repeat(name);
            let mut dir = d.join(format!("keys{depth}"));
            for _ in 0..depth {
                dir.push("d".repeat(200));
            }
            std::fs::create_dir_all(&dir).unwrap();
            write_key_in(&dir, &name);
            r.call(
                "settings.set",
                json!({"key": "remote.ssh_key_dir", "value": dir.to_str().unwrap()}),
            )
            .unwrap();
            let list = r.call("sshkey.list", json!({})).unwrap();
            let file = dir.join(&name).to_str().unwrap().to_owned();
            assert!(file.len() > 512 && (file.len() <= 1024) == listed);
            if listed {
                assert_eq!(list["keys"][0]["file"], file.as_str());
                assert_eq!(list["omitted"], 0);
            } else {
                assert_eq!(list["keys"], json!([]));
                assert_eq!(list["omitted"], 1);
            }
        }
    }
}
