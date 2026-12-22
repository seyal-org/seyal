//! `host.import_ssh_config` and `host.export_ssh_config` (#447).
//!
//! Import lists the aliases of an OpenSSH client config and asks the user's own `ssh -G` for the
//! settings of each. `ssh -G` prints the configuration and exits: it opens no SSH connection, but
//! it evaluates the user's config, so a `Match exec` line runs its local command and
//! `CanonicalizeHostname` may look a name up in DNS. Nothing is saved without `confirm:true` and
//! an explicit selection, and a saved host is never overwritten.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::profile::{MAX_PROFILES, Profile};
use super::ssh_config::{self, Effective};
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

/// One `ssh -G` run; it reads files and prints, so this only guards against a stuck `Match exec`.
const G_TIMEOUT: Duration = Duration::from_secs(5);
/// All `ssh -G` runs of one import; aliases left when it runs out are reported, not guessed.
const G_BUDGET: Duration = Duration::from_secs(60);
const G_CAP: usize = 256 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportArgs {
    path: Option<String>,
    select: Option<Vec<String>>,
    #[serde(default)]
    confirm: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportArgs {
    host_ids: Option<Vec<String>>,
    path: Option<String>,
}

/// An alias, what ssh says about it, and what importing it would do.
struct Candidate {
    alias: String,
    file: String,
    effective: Option<Effective>,
    profile: Option<Profile>,
    status: &'static str,
    host_id: Option<String>,
    reason: Option<String>,
}

impl Candidate {
    fn view(&self) -> Value {
        let mut v = json!({"alias": self.alias, "file": self.file, "status": self.status});
        if let Some(e) = &self.effective {
            v["effective"] = json!({"hostname": e.hostname, "user": e.user, "port": e.port,
                "identity_files": e.identity_files, "proxy_jump": e.proxy_jump,
                "forward_agent": e.forward_agent, "server_alive_interval": e.server_alive_interval});
        }
        if let Some(id) = &self.host_id {
            v["host_id"] = json!(id);
        }
        if let Some(r) = &self.reason {
            v["reason"] = json!(r);
        }
        v
    }
}

fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(r) => home.join(r),
        None => PathBuf::from(path),
    }
}

/// Whether a plain (not imported) saved host already points where `e` does. A saved host with no
/// user leaves the user to ssh, so it matches any.
fn same_target(x: &Profile, e: &Effective) -> bool {
    x.host == e.hostname
        && x.port.unwrap_or(22) == e.port
        && x.user.as_deref().is_none_or(|u| u == e.user)
}

/// new, already_saved or conflict for a candidate against the saved hosts.
fn classify(c: &mut Candidate, saved: &[Profile]) {
    let (Some(p), Some(e)) = (&c.profile, &c.effective) else {
        return;
    };
    let mut set = |status, x: &Profile, reason: Option<String>| {
        c.status = status;
        c.host_id = Some(x.id.clone());
        c.reason = reason;
    };
    if let Some(x) = saved.iter().find(|x| x.ssh_alias == p.ssh_alias) {
        if x.source == p.source && x.host == e.hostname {
            set("already_saved", x, None);
        } else if x.source != p.source {
            set(
                "conflict",
                x,
                Some(format!(
                    "saved host {} uses this alias from {}",
                    x.label,
                    x.source.as_deref().unwrap_or("another file")
                )),
            );
        } else {
            set(
                "conflict",
                x,
                Some(format!(
                    "saved host {} has HostName {}; ssh config now says {}",
                    x.label, x.host, e.hostname
                )),
            );
        }
    } else if let Some(x) = saved.iter().find(|x| x.label == p.label) {
        if x.ssh_alias.is_none() && same_target(x, e) {
            set("already_saved", x, None);
        } else {
            set(
                "conflict",
                x,
                Some(format!(
                    "the name {} is used by a saved host for {}",
                    x.label, x.host
                )),
            );
        }
    } else if let Some(x) = saved
        .iter()
        .find(|x| x.ssh_alias.is_none() && same_target(x, e))
    {
        set("already_saved", x, None);
    } else {
        c.status = "new";
        c.host_id = None;
        c.reason = None;
    }
}

/// Why one `ssh -G` run gave no settings.
struct GFailed(String);

fn run_g(argv: &[&str], timeout: Duration) -> Result<String, GFailed> {
    let ran = crate::childenv::run_bounded(argv, None, timeout, G_CAP)
        .ok_or_else(|| GFailed(format!("{} could not be started", argv[0])))?;
    if ran.timed_out {
        return Err(GFailed("ssh -G timed out".into()));
    }
    if ran.code != Some(0) {
        let first = ran.out.lines().next().unwrap_or("").trim().to_string();
        return Err(GFailed(format!("ssh -G failed: {first}")));
    }
    Ok(ran.out)
}

impl Runtime {
    fn ssh_config_path(
        &self,
        given: Option<String>,
        home: &Path,
    ) -> Result<PathBuf, crate::proto::ErrorBody> {
        let set = self
            .settings
            .locked()
            .get("remote.ssh_config_path")
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.is_empty());
        let path = match given.or(set) {
            Some(p) => expand_home(&p, home),
            None => ssh_config::default_config_in(home),
        };
        if !path.is_absolute() {
            return Err(err(
                "invalid_params",
                "path must be absolute (or start with ~/)",
            ));
        }
        Ok(path)
    }

    pub(crate) fn host_import_ssh_config(self: &Arc<Self>, p: Value) -> CallResult {
        let a: ImportArgs = crate::runtime::params(p)?;
        if a.confirm && a.select.as_ref().is_none_or(|s| s.is_empty()) {
            return Err(err(
                "invalid_params",
                "confirm needs select: the aliases to import",
            ));
        }
        let home = ssh_config::home().ok_or_else(|| err("not_configured", "HOME is not set"))?;
        let path = self.ssh_config_path(a.path, &home)?;
        let listing = ssh_config::list_aliases(&path, &home).map_err(|e| err("not_found", e.0))?;
        let path_s = path.display().to_string();
        // The default config is read by ssh on its own (with the system-wide one); any other file is
        // named with -F, exactly as a launch of the imported host will name it.
        let default = path == ssh_config::default_config_in(&home);
        let prog = super::ssh::program();
        let defaults = run_g(
            &[
                &prog,
                "-G",
                "-F",
                "/dev/null",
                "--",
                "seyal-import-defaults",
            ],
            G_TIMEOUT,
        )
        .map(|o| ssh_config::default_identities(&o))
        .map_err(|e| {
            err(
                "unavailable",
                format!("the ssh program cannot report settings: {}", e.0),
            )
        })?;
        let end = Instant::now() + G_BUDGET;
        let mut cands = Vec::new();
        for al in &listing.aliases {
            let mut c = Candidate {
                alias: al.name.clone(),
                file: al.file.clone(),
                effective: None,
                profile: None,
                status: "skipped",
                host_id: None,
                reason: None,
            };
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                c.reason = Some("not checked: the import took too long".into());
                cands.push(c);
                continue;
            }
            let mut argv = vec![prog.as_str(), "-G"];
            if !default {
                argv.extend(["-F", path_s.as_str()]);
            }
            argv.extend(["--", al.name.as_str()]);
            match run_g(&argv, left.min(G_TIMEOUT))
                .map(|o| ssh_config::parse_effective(&o, &defaults))
            {
                Err(e) => c.reason = Some(e.0),
                Ok(None) => c.reason = Some("ssh -G printed no hostname".into()),
                Ok(Some(e)) => {
                    let prof = Profile {
                        id: String::new(),
                        label: al.name.clone(),
                        host: e.hostname.clone(),
                        user: None,
                        port: None,
                        identity_file: None,
                        proxy_jump: None,
                        forward_agent: e.forward_agent,
                        keepalive_secs: None,
                        managed_control: true,
                        ssh_alias: Some(al.name.clone()),
                        source: Some(path_s.clone()),
                    };
                    match prof.validate() {
                        Ok(()) => c.profile = Some(prof),
                        Err(why) => c.reason = Some(format!("cannot be saved: {why}")),
                    }
                    c.effective = Some(e);
                }
            }
            cands.push(c);
        }
        let saved = self.rx.hosts.locked().profiles.clone();
        for c in &mut cands {
            classify(c, &saved);
        }
        let mut imported = Vec::new();
        let mut not_imported = Vec::new();
        if a.confirm {
            let select = a.select.unwrap_or_default();
            let mut h = self.rx.hosts.locked();
            // Classify again under the lock: a host saved meanwhile is not duplicated.
            let current = h.profiles.clone();
            let mut take = Vec::new();
            for name in &select {
                match cands.iter_mut().find(|c| &c.alias == name) {
                    None => not_imported
                        .push(json!({"alias": name, "reason": "not an alias in this config"})),
                    Some(c) => {
                        classify(c, &current);
                        if c.status == "new" && !take.iter().any(|t: &Profile| t.label == c.alias) {
                            take.extend(c.profile.clone());
                        } else {
                            not_imported.push(json!({"alias": name, "status": c.status,
                                "reason": c.reason.clone().unwrap_or_else(|| c.status.replace('_', " "))}));
                        }
                    }
                }
            }
            if h.profiles.len() + take.len() > MAX_PROFILES {
                return Err(err(
                    "limit",
                    format!(
                        "importing {} hosts would pass the limit of {MAX_PROFILES} saved hosts ({} saved); nothing was imported",
                        take.len(),
                        h.profiles.len()
                    ),
                ));
            }
            for mut prof in take {
                h.next += 1;
                prof.id = format!("h{}", h.next);
                imported.push(json!({"alias": prof.ssh_alias, "host_id": prof.id}));
                h.profiles.push(prof);
            }
            if !imported.is_empty() {
                self.rx.save_hosts(&h);
            }
            let now = h.profiles.clone();
            drop(h);
            for c in &mut cands {
                classify(c, &now);
            }
            for i in &imported {
                self.emit("host.added", json!({"host_id": i["host_id"]}));
            }
        }
        let skipped: Vec<Value> = listing
            .skipped
            .iter()
            .map(|s| json!({"pattern": s.pattern, "file": s.file, "reason": s.reason}))
            .collect();
        Ok(json!({
            "path": path_s, "dry_run": !a.confirm, "files": listing.files,
            "match_blocks": listing.match_blocks, "problems": listing.problems,
            "candidates": cands.iter().map(Candidate::view).collect::<Vec<_>>(),
            "skipped": skipped, "imported": imported, "not_imported": not_imported,
            "limit": MAX_PROFILES,
            "note": "read with the local ssh -G: no SSH connection is made, but your config's Match exec commands and hostname canonicalization run as they would for ssh",
        }))
    }

    pub(crate) fn host_export_ssh_config(&self, p: Value) -> CallResult {
        let a: ExportArgs = crate::runtime::params(p)?;
        let all = self.rx.hosts.locked().profiles.clone();
        let chosen: Vec<Profile> = match &a.host_ids {
            None => all,
            Some(ids) => {
                let mut v = Vec::new();
                for id in ids {
                    v.push(
                        all.iter()
                            .find(|x| &x.id == id)
                            .cloned()
                            .ok_or_else(|| err("not_found", format!("no host {id}")))?,
                    );
                }
                v
            }
        };
        let (text, refused) = ssh_config::render_export(&chosen);
        let refused: Vec<Value> = refused
            .iter()
            .map(|(id, why)| json!({"host_id": id, "reason": why}))
            .collect();
        let exported = chosen.len() - refused.len();
        let Some(path) = a.path else {
            return Ok(json!({"text": text, "exported": exported, "refused": refused}));
        };
        let home = ssh_config::home().ok_or_else(|| err("not_configured", "HOME is not set"))?;
        let path = expand_home(&path, &home);
        if !path.is_absolute() {
            return Err(err(
                "invalid_params",
                "path must be absolute (or start with ~/)",
            ));
        }
        // Compare through symlinks too: `~/.ssh` may itself be a link.
        let canon_parent = |p: &Path| {
            p.parent()
                .and_then(|d| d.canonicalize().ok())
                .zip(p.file_name())
                .map(|(d, n)| d.join(n))
        };
        let real = ssh_config::default_config_in(&home);
        let protected = [Some(real.clone()), canon_parent(&real)];
        let target = [Some(path.clone()), canon_parent(&path)];
        if protected
            .iter()
            .flatten()
            .any(|x| target.iter().flatten().any(|t| t == x))
        {
            return Err(err(
                "refused",
                "Seyal never writes your ssh config; export to another file and copy what you want",
            ));
        }
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => err(
                    "conflict",
                    format!("{} exists; export never overwrites", path.display()),
                ),
                _ => err("io", format!("{}: {e}", path.display())),
            })?;
        f.write_all(text.as_bytes())
            .and_then(|()| f.sync_all())
            .map_err(|e| err("io", format!("{}: {e}", path.display())))?;
        Ok(json!({"path": path.display().to_string(), "exported": exported, "refused": refused}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eff(host: &str, user: &str, port: u16) -> Effective {
        Effective {
            hostname: host.into(),
            user: user.into(),
            port,
            identity_files: Vec::new(),
            proxy_jump: None,
            forward_agent: false,
            server_alive_interval: 0,
        }
    }

    fn prof(id: &str, label: &str, host: &str, alias: Option<&str>) -> Profile {
        Profile {
            id: id.into(),
            label: label.into(),
            host: host.into(),
            user: None,
            port: None,
            identity_file: None,
            proxy_jump: None,
            forward_agent: false,
            keepalive_secs: None,
            managed_control: true,
            ssh_alias: alias.map(Into::into),
            source: alias.map(|_| "/c".into()),
        }
    }

    fn cand(alias: &str, host: &str) -> Candidate {
        Candidate {
            alias: alias.into(),
            file: "/c".into(),
            effective: Some(eff(host, "me", 22)),
            profile: Some(prof("", alias, host, Some(alias))),
            status: "skipped",
            host_id: None,
            reason: None,
        }
    }

    #[test]
    fn statuses() {
        let saved = vec![
            prof("h1", "web", "web.example", Some("web")),
            prof("h2", "db", "db.example", None),
            prof("h3", "box", "box.example", None),
        ];
        let mut c = cand("web", "web.example");
        classify(&mut c, &saved);
        assert_eq!(
            (c.status, c.host_id.as_deref()),
            ("already_saved", Some("h1"))
        );
        let mut c = cand("web", "moved.example");
        classify(&mut c, &saved);
        assert_eq!(c.status, "conflict");
        let mut c = cand("db", "db.example");
        classify(&mut c, &saved);
        assert_eq!(c.status, "already_saved");
        let mut c = cand("box", "elsewhere.example");
        classify(&mut c, &saved);
        assert_eq!(c.status, "conflict", "a name in use is never taken over");
        let mut c = cand("other", "box.example");
        classify(&mut c, &saved);
        assert_eq!(
            (c.status, c.host_id.as_deref()),
            ("already_saved", Some("h3"))
        );
        let mut c = cand("fresh", "fresh.example");
        classify(&mut c, &saved);
        assert_eq!(c.status, "new");
    }
}
