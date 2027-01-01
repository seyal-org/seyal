//! `host.import_ssh_config` and `host.export_ssh_config` (#447).
//!
//! Import lists the aliases of an OpenSSH client config and asks the user's own `ssh -G` for the
//! settings of each. `ssh -G` prints the configuration and exits: it opens no SSH connection, but
//! it evaluates the user's config, so a `Match exec` line runs its local command and
//! `CanonicalizeHostname` may look a name up in DNS. Nothing is saved without `confirm:true` and
//! an explicit selection, and a saved host is never overwritten. A confirmed import answers with
//! its result only; a dry run with `select` lists those aliases only.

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
    /// Every imported host gets this group.
    group: Option<String>,
    /// A dry run in pages of short rows: alias, status and where it goes.
    #[serde(default)]
    compact: bool,
    /// The `next` of the page before: a number with `compact`, an alias with `names_only`.
    after: Option<Value>,
    /// With `names_only` and `after`: the `stamp` of the page before.
    stamp: Option<String>,
    /// With `compact`: the most rows in this page.
    limit: Option<usize>,
    /// The aliases and what their `Host` blocks say, from the files alone: no process is run.
    #[serde(default)]
    names_only: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportArgs {
    host_ids: Option<Vec<String>>,
    path: Option<String>,
}

/// A compact page's rows, and the time its `ssh -G` runs may take, before it ends early.
const PAGE_BYTES: usize = 40 * 1024;
const PAGE_ROWS: usize = 256;
const PAGE_TIME: Duration = Duration::from_secs(20);
/// The longest values a compact row passes on; a longer one makes the row unusable. An alias
/// is never longer than the listing allows (`valid_alias`).
const MAX_HOSTNAME: usize = 253;
const MAX_LOGIN: usize = 512;

/// A host name `ssh -G` reports, as a reply shows it.
fn shown_name(value: &str) -> String {
    crate::redact::mask_user_info(value)
}

/// A user name `ssh -G` reports: one holding a `:` carries a password.
fn shown_login(user: &str) -> &str {
    if user.contains(':') || user.to_ascii_lowercase().contains("%3a") {
        "***"
    } else {
        user
    }
}

/// A jump host as a reply shows it: not at all where it carries a password.
fn shown_jump(jump: &str) -> &str {
    if super::ssh_text::has_password(jump) {
        "***"
    } else {
        jump
    }
}

/// The most characters of why an alias was not imported.
const MAX_REASON: usize = 150;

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
    /// The short row of a compact page. A value over its limit is not passed on: the row says
    /// so and is `skipped`.
    fn compact(&self) -> Value {
        let over = self.effective.as_ref().and_then(|e| {
            [
                ("host name", e.hostname.len() > MAX_HOSTNAME),
                ("user name", e.user.len() > MAX_LOGIN),
                (
                    "jump host",
                    e.proxy_jump.as_ref().is_some_and(|j| j.len() > MAX_LOGIN),
                ),
            ]
            .into_iter()
            .find_map(|(what, long)| long.then(|| format!("its {what} is too long")))
        });
        if let Some(why) = over {
            return json!({"alias": self.alias, "status": "skipped", "reason": why});
        }
        let mut v = json!({"alias": self.alias, "status": self.status});
        match &self.effective {
            Some(e) => {
                v["effective"] = json!({"hostname": shown_name(&e.hostname), "user": shown_login(&e.user), "port": e.port,
                    "proxy_jump": e.proxy_jump.as_deref().map(shown_jump)});
            }
            None => v["reason"] = json!(self.reason),
        }
        v
    }

    fn view(&self) -> Value {
        let mut v = json!({"alias": self.alias, "file": self.file, "status": self.status});
        if let Some(e) = &self.effective {
            v["effective"] = json!({"hostname": shown_name(&e.hostname), "user": shown_login(&e.user), "port": e.port,
                "identity_files": e.identity_files,
                "proxy_jump": e.proxy_jump.as_deref().map(shown_jump),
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

/// What `ssh -G` reports for a config that sets nothing: the identity files it would try and the
/// user it would log in as.
struct Defaults {
    identities: Vec<String>,
    user: String,
}

/// Whether a plain (not imported) saved host already connects where `e` does: same host, port,
/// user (a saved host without one logs in as ssh's default user) and jump hosts.
fn same_target(x: &Profile, e: &Effective, default_user: &str) -> bool {
    x.host == e.hostname
        && x.port.unwrap_or(22) == e.port
        && x.user.as_deref().unwrap_or(default_user) == e.user
        && x.proxy_jump == e.proxy_jump
}

/// new, already_saved or conflict for a candidate against the saved hosts.
fn classify(c: &mut Candidate, saved: &[Profile], default_user: &str) {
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
        if x.ssh_alias.is_none() && same_target(x, e, default_user) {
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
        .find(|x| x.ssh_alias.is_none() && same_target(x, e, default_user))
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
        let first = crate::redact::mask_user_info(&first);
        return Err(GFailed(format!("ssh -G failed: {first}")));
    }
    Ok(ran.out)
}

/// One `ssh -G` with no config at all: the defaults that every alias's output repeats.
fn probe(prog: &str) -> Result<Defaults, GFailed> {
    let out = run_g(
        &[prog, "-G", "-F", "/dev/null", "--", "seyal-import-defaults"],
        G_TIMEOUT,
    )?;
    let user = out
        .lines()
        .find_map(|l| l.strip_prefix("user "))
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(Defaults {
        identities: ssh_config::default_identities(&out),
        user,
    })
}

/// The settings `ssh -G` reports for `alias`, read from `config` (`None`: the user's default
/// config, which ssh reads by itself).
fn effective(
    prog: &str,
    alias: &str,
    config: Option<&str>,
    defaults: &Defaults,
    timeout: Duration,
) -> Result<Effective, GFailed> {
    let mut argv = vec![prog, "-G"];
    if let Some(c) = config {
        argv.extend(["-F", c]);
    }
    argv.extend(["--", alias]);
    ssh_config::parse_effective(&run_g(&argv, timeout)?, &defaults.identities)
        .ok_or_else(|| GFailed("ssh -G printed no hostname".into()))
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
        if a.names_only && (a.confirm || a.compact || a.select.is_some() || a.group.is_some()) {
            return Err(err(
                "invalid_params",
                "names_only takes path, after, stamp and limit",
            ));
        }
        if a.compact && a.confirm
            || !(a.compact || a.names_only) && (a.after.is_some() || a.limit.is_some())
        {
            return Err(err(
                "invalid_params",
                "compact is a dry run; after and limit page a compact one",
            ));
        }
        // Each name once, in the caller's order.
        let mut seen = std::collections::HashSet::new();
        let select: Option<Vec<&str>> = a.select.as_ref().map(|all| {
            let all = all.iter().map(String::as_str);
            all.filter(|name| seen.insert(*name)).collect()
        });
        if select
            .as_ref()
            .is_some_and(|s| s.len() > ssh_config::MAX_ALIASES)
        {
            return Err(err(
                "invalid_params",
                format!("select takes at most {} aliases", ssh_config::MAX_ALIASES),
            ));
        }
        // A dry run saves nothing, so it has no use for the group.
        let group = a.group.as_deref().filter(|_| a.confirm);
        if group.is_some_and(|g| super::ssh_text::holds_hidden(g, true)) {
            return Err(err("invalid_params", super::ssh_text::HIDDEN));
        }
        let group = group.map(str::trim);
        let after_alias = a.after.as_ref().and_then(Value::as_str).map(str::to_owned);
        let after_number = a.after.as_ref().and_then(Value::as_u64);
        let wrong = if a.names_only {
            a.after.is_some() != a.stamp.is_some() || a.after.is_some() && after_alias.is_none()
        } else {
            a.stamp.is_some() || a.after.is_some() && after_number.is_none()
        };
        if wrong {
            return Err(err(
                "invalid_params",
                "after is the next of the page before: a number with compact; with names_only an alias, given with that page's stamp",
            ));
        }
        if group.is_some_and(|g| !super::profile::valid_group(g)) {
            return Err(err("invalid_params", super::profile::group_rule()));
        }
        let home = ssh_config::home().ok_or_else(|| err("not_configured", "HOME is not set"))?;
        let path = self.ssh_config_path(a.path, &home)?;
        let mut listing =
            ssh_config::list_aliases(&path, &home).map_err(|e| err("not_found", e.0))?;
        // With `select`, ssh is asked about those aliases only.
        if select.is_some() {
            listing.aliases.retain(|al| seen.contains(al.name.as_str()));
        }
        let path_s = path.display().to_string();
        // The default config is read by ssh on its own (with the system-wide one); any other file is
        // named with -F, exactly as a launch of the imported host will name it.
        let default = path == ssh_config::default_config_in(&home);
        if a.names_only {
            let after = after_alias.zip(a.stamp);
            return Ok(self.alias_names(&listing, &path_s, after, a.limit));
        }
        // census: host.import_ssh_config
        let prog = super::ssh::program();
        let defaults = probe(&prog).map_err(|e| {
            err(
                "unavailable",
                format!("the ssh program cannot report settings: {}", e.0),
            )
        })?;
        // A compact page asks ssh about its own aliases only.
        let after = usize::try_from(after_number.unwrap_or(0))
            .unwrap_or(usize::MAX)
            .min(listing.aliases.len());
        let rows = match (a.compact, a.limit) {
            (false, _) => usize::MAX,
            (true, limit) => limit.unwrap_or(100).clamp(1, PAGE_ROWS),
        };
        let started = Instant::now();
        let mut page = Vec::new();
        let mut bytes = 0;
        let end = Instant::now() + G_BUDGET;
        let mut cands = Vec::new();
        for al in listing.aliases.iter().skip(after).take(rows) {
            if a.compact && !page.is_empty() && started.elapsed() >= PAGE_TIME {
                break;
            }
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
            let config = (!default).then_some(path_s.as_str());
            match effective(&prog, &al.name, config, &defaults, left.min(G_TIMEOUT)) {
                Err(e) => c.reason = Some(e.0),
                Ok(e) => {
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
                        ..Profile::default()
                    };
                    match prof.validate() {
                        Ok(()) => c.profile = Some(prof),
                        Err(why) => c.reason = Some(format!("cannot be saved: {why}")),
                    }
                    c.effective = Some(e);
                }
            }
            if a.compact {
                let saved = self.rx().hosts.locked().profiles.clone();
                classify(&mut c, &saved, &defaults.user);
                let row = c.compact();
                bytes += row.to_string().len() + 1;
                if bytes > PAGE_BYTES && !page.is_empty() {
                    break;
                }
                page.push(row);
                continue;
            }
            cands.push(c);
        }
        if a.compact {
            let next = after + page.len();
            return Ok(json!({
                "path": path_s, "dry_run": true, "candidates": page,
                "next": (next < listing.aliases.len()).then_some(next),
                "total": listing.aliases.len(), "skipped_patterns": listing.skipped.len(),
                "match_blocks": listing.match_blocks, "problems": listing.problems.len(),
            }));
        }
        let saved = self.rx().hosts.locked().profiles.clone();
        for c in &mut cands {
            classify(c, &saved, &defaults.user);
        }
        if a.confirm {
            let mut imported = Vec::new();
            let mut not_imported = Vec::new();
            let select = select.unwrap_or_default();
            let _edit_gate = self.guard_saved_host_edit();
            let mut h = self.rx().edit_hosts()?;
            // Classify again under the lock: a host saved meanwhile is not duplicated.
            let current = h.profiles.clone();
            let mut take = Vec::new();
            for name in &select {
                match cands.iter_mut().find(|c| c.alias == *name) {
                    None => not_imported
                        .push(json!({"alias": name, "reason": "not an alias in this config"})),
                    Some(c) => {
                        classify(c, &current, &defaults.user);
                        if c.status == "new" && !take.iter().any(|t: &Profile| t.label == c.alias) {
                            take.extend(c.profile.clone());
                        } else {
                            // Bounded, so that the whole result fits one reply.
                            let why = c.reason.clone();
                            let why = why.unwrap_or_else(|| c.status.replace('_', " "));
                            not_imported.push(json!({"alias": name, "status": c.status,
                                "reason": why.chars().take(MAX_REASON).collect::<String>()}));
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
            if h.next.checked_add(take.len() as u64).is_none() {
                return Err(err("invalid_state", "no host id is left to give"));
            }
            for mut prof in take {
                h.next += 1;
                prof.id = format!("h{}", h.next);
                prof.group = group.map(str::to_owned);
                imported.push(json!({"alias": prof.ssh_alias, "host_id": prof.id}));
                h.profiles.push(prof);
            }
            if !imported.is_empty() {
                self.rx().save_hosts(&h);
            }
            drop(h);
            for i in &imported {
                self.emit("host.added", json!({"host_id": i["host_id"]}));
            }
            // The result only: the listing of a large file would not fit the reply, and a
            // change that was made must not read as an error.
            return Ok(json!({"dry_run": false, "imported": imported,
                "not_imported": not_imported, "limit": MAX_PROFILES}));
        }
        let skipped: Vec<Value> = listing
            .skipped
            .iter()
            .map(|s| json!({"pattern": s.pattern, "file": s.file, "reason": s.reason}))
            .collect();
        Ok(json!({
            "path": path_s, "dry_run": true, "files": listing.files,
            "match_blocks": listing.match_blocks, "problems": listing.problems,
            "candidates": cands.iter().map(Candidate::view).collect::<Vec<_>>(),
            "skipped": skipped, "imported": [], "not_imported": [],
            "limit": MAX_PROFILES,
            "note": "read with the local ssh -G: no SSH connection is made, but your config's Match exec commands and hostname canonicalization run as they would for ssh",
        }))
    }

    /// One page of `names_only`.
    fn alias_names(
        &self,
        listing: &ssh_config::Listing,
        path: &str,
        after: Option<(String, String)>,
        limit: Option<usize>,
    ) -> Value {
        let total = listing.aliases.len();
        let saved: std::collections::HashSet<String> = self
            .rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .filter(|x| x.source.as_deref() == Some(path))
            .filter_map(|x| x.ssh_alias.clone())
            .collect();
        // All returned row fields must come from the same listing, including saved status.
        let saved_aliases = listing
            .aliases
            .iter()
            .filter(|alias| saved.contains(&alias.name))
            .flat_map(|alias| alias.name.bytes().chain([0]));
        let stamp = ssh_config::stamp_bytes(listing.stamp, saved_aliases);
        let stamp = format!("{stamp:016x}");
        // A page goes on after an alias of the very files the last one read.
        let after = match after {
            None => Some(0),
            Some((alias, read)) => {
                let at = listing.aliases.iter().position(|a| a.name == alias);
                at.filter(|_| read == stamp).map(|at| at + 1)
            }
        };
        let Some(after) = after else {
            return json!({"path": path, "dry_run": true, "names_only": true, "changed": true,
                "stamp": stamp, "candidates": [], "next": null, "total": total});
        };
        let mut page = Vec::new();
        let mut bytes = 0;
        let rows = limit.unwrap_or(100).clamp(1, PAGE_ROWS);
        for al in listing.aliases.iter().skip(after).take(rows) {
            let status = if saved.contains(&al.name) {
                "saved"
            } else {
                "new"
            };
            let written = listing.written.get(&al.name).cloned().unwrap_or_default();
            let row = json!({"alias": al.name, "file": al.file, "status": status,
                "written": written});
            bytes += row.to_string().len() + 1;
            if bytes > PAGE_BYTES && !page.is_empty() {
                break;
            }
            page.push(row);
        }
        let next = after + page.len();
        let next = (next < total).then(|| &listing.aliases[next - 1].name);
        json!({
            "path": path, "dry_run": true, "names_only": true, "candidates": page,
            "stamp": stamp, "next": next, "total": total,
            "skipped_patterns": listing.skipped.len(), "match_blocks": listing.match_blocks,
            "problems": listing.problems.len(),
        })
    }

    pub(crate) fn host_export_ssh_config(&self, p: Value) -> CallResult {
        let a: ExportArgs = crate::runtime::params(p)?;
        let all = self.rx().hosts.locked().profiles.clone();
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
        if a.path.is_some() && !super::calls::holds_every_scope() {
            // A file in a directory the user's ssh config includes would become live config.
            return Err(err(
                "denied",
                "writing the export to a file needs a person; ask for the text instead",
            ));
        }
        // An imported host's settings live in the ssh config: ask ssh for them, as an import
        // would, so the snippet stands on its own.
        // census: host.export_ssh_config
        let prog = super::ssh::program();
        let defaults = if chosen.iter().any(|x| x.ssh_alias.is_some()) {
            probe(&prog).map_err(|e| e.0)
        } else {
            Err(String::new())
        };
        let end = Instant::now() + G_BUDGET;
        let hosts: Vec<ssh_config::ExportHost> = chosen
            .iter()
            .map(|x| {
                let Some(alias) = &x.ssh_alias else {
                    return ssh_config::ExportHost::plain(x.clone());
                };
                let config = x
                    .source
                    .as_deref()
                    .filter(|s| !ssh_config::is_default_config(s));
                let left = end.saturating_duration_since(Instant::now());
                let got = match &defaults {
                    Err(e) => Err(e.clone()),
                    Ok(_) if left.is_zero() => Err("the export took too long".into()),
                    Ok(d) => {
                        effective(&prog, alias, config, d, left.min(G_TIMEOUT)).map_err(|e| e.0)
                    }
                };
                ssh_config::ExportHost::resolved(x.clone(), got)
            })
            .collect();
        let (text, refused) = ssh_config::render_export(&hosts);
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
            ..Profile::default()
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
        classify(&mut c, &saved, "me");
        assert_eq!(
            (c.status, c.host_id.as_deref()),
            ("already_saved", Some("h1"))
        );
        let mut c = cand("web", "moved.example");
        classify(&mut c, &saved, "me");
        assert_eq!(c.status, "conflict");
        let mut c = cand("db", "db.example");
        classify(&mut c, &saved, "me");
        assert_eq!(c.status, "already_saved");
        let mut c = cand("box", "elsewhere.example");
        classify(&mut c, &saved, "me");
        assert_eq!(c.status, "conflict", "a name in use is never taken over");
        let mut c = cand("other", "box.example");
        classify(&mut c, &saved, "me");
        assert_eq!(
            (c.status, c.host_id.as_deref()),
            ("already_saved", Some("h3"))
        );
        let mut c = cand("fresh", "fresh.example");
        classify(&mut c, &saved, "me");
        assert_eq!(c.status, "new");
        // Same machine, but another user or another route is not the same target.
        let mut c = cand("other", "box.example");
        c.effective.as_mut().unwrap().user = "deploy".into();
        classify(&mut c, &saved, "me");
        assert_eq!(
            c.status, "new",
            "a saved host without user logs in as the default user"
        );
        let mut c = cand("other", "box.example");
        c.effective.as_mut().unwrap().proxy_jump = Some("jump.example".into());
        classify(&mut c, &saved, "me");
        assert_eq!(c.status, "new", "a jump host makes it another route");
    }
}
