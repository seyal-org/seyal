//! OpenSSH client config: list the concrete `Host` aliases of a config file (following
//! `Include`), read `ssh -G` output, and write saved hosts back as a config snippet (#447).
//!
//! This is deliberately not a resolver: the effective settings of an alias come from the user's
//! own `ssh -G`, so `Match`, `Host *` defaults and every other rule are evaluated by OpenSSH
//! itself. Nothing here starts a process or touches the network.

use std::path::{Path, PathBuf};

use crate::remote::profile::{Profile, valid_alias};

/// Largest config file read; a bigger one is reported and skipped.
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// Most files one listing reads, `Include`s counted.
pub const MAX_FILES: usize = 256;
/// Deepest `Include` nesting followed (OpenSSH's own limit).
pub const MAX_DEPTH: usize = 16;
/// The longest value a listing passes on as written.
const MAX_WRITTEN: usize = 253;
/// Most aliases one listing returns.
pub const MAX_ALIASES: usize = 1024;

/// The user's home directory, from `HOME`.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// `<home>/.ssh/config`, the file ssh reads by itself.
pub fn default_config_in(home: &Path) -> PathBuf {
    home.join(".ssh").join("config")
}

/// Whether `path` is the user's default config (ssh reads it without `-F`).
pub fn is_default_config(path: &str) -> bool {
    home().is_some_and(|h| Path::new(path) == default_config_in(&h))
}

/// A concrete alias and the file whose `Host` line names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    pub file: String,
}

/// A `Host` pattern or other entry that is not imported, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub pattern: String,
    pub file: String,
    pub reason: &'static str,
}

/// A config file that could not be read: its path and the reason.
#[derive(Debug)]
pub struct ReadError(pub String);

/// What one config file (with its includes) declares.
#[derive(Debug, Default)]
pub struct Listing {
    pub aliases: Vec<Alias>,
    pub skipped: Vec<Skipped>,
    /// Every file read, in order.
    pub files: Vec<String>,
    /// `Match` blocks seen: ssh evaluates them for each alias, they name no alias themselves.
    pub match_blocks: usize,
    /// Problems that did not stop the listing (an unreadable include, a bad line).
    pub problems: Vec<String>,
    /// What each alias's own `Host` lines say below them, for showing only.
    pub written: std::collections::HashMap<String, Written>,
    /// One number for what was read: it changes when the files do.
    pub stamp: u64,
}

impl Listing {
    fn problem(&mut self, message: String) {
        // A read failure can change the preview even when the files read are the same.
        self.stamp = stamp_bytes(
            self.stamp,
            [0xff].into_iter().chain(message.bytes()).chain([0]),
        );
        self.problems.push(message);
    }
}

/// The values written under a `Host` line that names an alias, with no wildcard on that line and
/// no token in the value. ssh may make something else of the alias; only `ssh -G` says.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Written {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
}

/// The fields a listing shows.
const HOSTNAME: u8 = 1;
const USER: u8 = 2;
const PORT: u8 = 4;
const PROXY_JUMP: u8 = 8;
const PREVIEW_FIELDS: u8 = HOSTNAME | USER | PORT | PROXY_JUMP;

/// Where the lines being read apply.
enum Scope {
    /// Before the first `Host` line: to every host.
    Global,
    /// A wildcard or `Match` block: to whatever it matches, which may be any alias.
    Broad,
    /// An exact `Host` block, with separate masks for earlier settings and its own directives.
    Named {
        aliases: Vec<String>,
        says: Written,
        taken: u8,
        specified: u8,
        /// An `Include` stands above what follows, and may have set anything.
        shut: bool,
    },
    /// A file included from a block: what it says holds only there.
    Conditional,
}

struct Walk {
    listing: Listing,
    /// Every pattern already dealt with, and of those the listed aliases.
    seen: std::collections::HashSet<String>,
    listed: std::collections::HashSet<String>,
    /// Fields an earlier exact block may already have set for each listed alias.
    named_taken: std::collections::HashMap<String, u8>,
    /// Fields set for every host, or for hosts a wildcard or `Match` picks, so far.
    taken: u8,
}

impl Walk {
    /// Gives a block's values, read once, to its aliases; the first value written wins.
    fn give(&mut self, scope: Scope) {
        let Scope::Named {
            aliases,
            says,
            taken,
            specified,
            shut,
        } = scope
        else {
            return;
        };
        if specified == 0 && !shut {
            return;
        }
        for alias in aliases {
            let prior = self.named_taken.entry(alias.clone()).or_default();
            let blocked = taken | *prior;
            // Even an undisplayable directive can win. A conditional Include may also
            // have set any field that a later block for this alias mentions.
            *prior |= if shut { PREVIEW_FIELDS } else { specified };
            let w = self.listing.written.entry(alias).or_default();
            if blocked & HOSTNAME == 0 {
                w.hostname.clone_from(&says.hostname);
            }
            if blocked & USER == 0 {
                w.user.clone_from(&says.user);
            }
            if blocked & PORT == 0 {
                w.port = says.port;
            }
            if blocked & PROXY_JUMP == 0 {
                w.proxy_jump.clone_from(&says.proxy_jump);
            }
        }
    }

    fn line(&mut self, scope: &mut Scope, key: &str, args: &[String]) {
        let field = match key {
            "hostname" => HOSTNAME,
            "user" => USER,
            "port" => PORT,
            "proxyjump" | "proxycommand" => PROXY_JUMP,
            _ => return,
        };
        let (says, specified) = match scope {
            Scope::Global | Scope::Broad => {
                self.taken |= field;
                return;
            }
            Scope::Named {
                says,
                specified,
                shut,
                ..
            } if !*shut => (says, specified),
            _ => return,
        };
        if *specified & field != 0 {
            return;
        }
        *specified |= field;
        // OpenSSH takes whichever of ProxyCommand and ProxyJump it sees first.
        if key == "proxycommand" {
            return;
        }
        let [value] = args else { return };
        if value.len() > MAX_WRITTEN
            || value.contains(['%', '$'])
            || value.chars().any(crate::remote::ssh_text::is_hidden)
        {
            return;
        }
        let kept = |ok: bool| ok.then(|| value.clone());
        match field {
            HOSTNAME => says.hostname = kept(crate::remote::typed_hosts::valid_host(value)),
            USER => says.user = kept(crate::remote::profile::valid_user(value)),
            PORT => says.port = value.parse().ok().filter(|p| *p != 0),
            _ => {
                says.proxy_jump = kept(
                    crate::remote::profile::valid_jump(value)
                        && !value.eq_ignore_ascii_case("none"),
                );
            }
        }
    }

    /// Reads one file in `scope`.
    fn file(&mut self, path: &Path, text: &str, home: &Path, depth: usize, mut scope: Scope) {
        let file = path.display().to_string();
        self.listing.stamp = stamp_bytes(
            self.listing.stamp,
            file.bytes().chain([0]).chain(text.bytes()).chain([0]),
        );
        self.listing.files.push(file.clone());
        'lines: for (n, raw) in text.lines().enumerate() {
            let Some((key, args)) = split_line(raw) else {
                self.listing.problem(format!(
                    "{file}:{}: unterminated quote, line ignored",
                    n + 1
                ));
                continue;
            };
            let key = key.to_ascii_lowercase();
            match key.as_str() {
                "host" => {
                    let conditional = matches!(scope, Scope::Conditional);
                    let broad = args
                        .iter()
                        .any(|p| p.starts_with('!') || p.contains(['*', '?']));
                    let mut aliases = Vec::new();
                    for pat in args {
                        host_pattern(pat.clone(), &file, self);
                        if self.listed.contains(&pat) && aliases.len() < MAX_ALIASES {
                            aliases.push(pat);
                        }
                    }
                    let next = match (conditional, broad) {
                        (true, _) => Scope::Conditional,
                        (false, true) => Scope::Broad,
                        (false, false) => Scope::Named {
                            aliases,
                            says: Written::default(),
                            taken: self.taken,
                            specified: 0,
                            shut: false,
                        },
                    };
                    self.give(std::mem::replace(&mut scope, next));
                }
                "match" => {
                    self.listing.match_blocks += 1;
                    let next = match scope {
                        Scope::Conditional => Scope::Conditional,
                        _ => Scope::Broad,
                    };
                    self.give(std::mem::replace(&mut scope, next));
                }
                "include" => {
                    match &mut scope {
                        Scope::Named { shut, .. } => *shut = true,
                        Scope::Broad => self.taken |= PREVIEW_FIELDS,
                        _ => {}
                    }
                    for arg in args {
                        let global = matches!(scope, Scope::Global);
                        if depth + 1 > MAX_DEPTH {
                            self.listing.problem(format!(
                                "{file}:{}: Include nested deeper than {MAX_DEPTH}, not followed",
                                n + 1
                            ));
                            if global {
                                self.taken |= PREVIEW_FIELDS;
                            }
                            continue;
                        }
                        let (paths, complete) = expand_include(&arg, home);
                        if !complete {
                            self.listing.problem(format!(
                                "{file}:{}: Include could not be fully listed",
                                n + 1
                            ));
                            if global {
                                self.taken |= PREVIEW_FIELDS;
                            }
                        }
                        for inc in paths {
                            if self.listing.files.len() >= MAX_FILES {
                                self.listing.problem(format!(
                                    "more than {MAX_FILES} files, the rest not read"
                                ));
                                if global {
                                    self.taken |= PREVIEW_FIELDS;
                                }
                                break 'lines;
                            }
                            let inner = if global {
                                Scope::Global
                            } else {
                                Scope::Conditional
                            };
                            // ssh skips an include it cannot read; so does the listing, visibly.
                            match read_capped(&inc) {
                                Ok(t) => self.file(&inc, &t, home, depth + 1, inner),
                                Err(e) => {
                                    self.listing.problem(e.0);
                                    if global {
                                        self.taken |= PREVIEW_FIELDS;
                                    }
                                }
                            }
                        }
                    }
                }
                _ => self.line(&mut scope, &key, &args),
            }
        }
        self.give(scope);
    }
}

/// Extends the change detector for a listing in a stable order.
pub(super) fn stamp_bytes(stamp: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(stamp, |stamp, byte| {
        (stamp ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

/// Lists the concrete aliases of `path`. Only a missing or unreadable top file is an error;
/// relative `Include` paths resolve under `<home>/.ssh`, as ssh does for a user config.
pub fn list_aliases(path: &Path, home: &Path) -> Result<Listing, ReadError> {
    let mut walk = Walk {
        listing: Listing {
            stamp: 0xcbf2_9ce4_8422_2325,
            ..Listing::default()
        },
        seen: Default::default(),
        listed: Default::default(),
        named_taken: Default::default(),
        taken: 0,
    };
    let text = read_capped(path)?;
    walk.file(path, &text, home, 0, Scope::Global);
    Ok(walk.listing)
}

fn read_capped(path: &Path) -> Result<String, ReadError> {
    let fail = |m: String| ReadError(format!("{}: {m}", path.display()));
    let meta = std::fs::metadata(path).map_err(|e| fail(e.to_string()))?;
    if !meta.is_file() {
        return Err(fail("not a regular file".into()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(fail("larger than 1 MiB".into()));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn host_pattern(pat: String, file: &str, walk: &mut Walk) {
    // Once per pattern, however often it is written.
    if !walk.seen.insert(pat.clone()) {
        return;
    }
    let l = &mut walk.listing;
    let private = crate::redact::carries_password(&pat);
    let reason = if private {
        Some("alias carries a password")
    } else if pat.starts_with('!') {
        Some("negated pattern")
    } else if pat.contains(['*', '?']) {
        Some("wildcard pattern: it names no single host")
    } else if !valid_alias(&pat) {
        Some("alias has characters ssh cannot take as one host name")
    } else {
        None
    };
    if let Some(reason) = reason {
        l.skipped.push(Skipped {
            pattern: if private { "***".into() } else { pat },
            file: file.into(),
            reason,
        });
    } else {
        if l.aliases.len() >= MAX_ALIASES {
            if !l.problems.iter().any(|p| p.contains("aliases, the rest")) {
                l.problem(format!(
                    "more than {MAX_ALIASES} aliases, the rest not listed"
                ));
            }
            return;
        }
        walk.listed.insert(pat.clone());
        l.aliases.push(Alias {
            name: pat,
            file: file.into(),
        });
    }
}

/// Splits one config line into its keyword and arguments: `Key value`, `Key=value`, double
/// quotes group, an unquoted `#` starts a comment, CR is ignored. `None` for an unterminated
/// quote; `Some` with an empty key for a blank or comment line.
pub fn split_line(raw: &str) -> Option<(String, Vec<String>)> {
    let line = raw.trim_end_matches('\r').trim();
    if line.is_empty() || line.starts_with('#') {
        return Some((String::new(), Vec::new()));
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let key = line[..end].to_string();
    let mut rest = line[end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    // As `ssh` splits arguments: either quote groups, and a backslash keeps a quote, another
    // backslash or (outside quotes) a blank.
    let (mut args, mut cur, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let kept = chars.next_if(|n| {
                    matches!(n, '"' | '\'' | '\\') || quote.is_none() && n.is_whitespace()
                });
                cur.push(kept.unwrap_or(c));
                any = true;
            }
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                any = true;
            }
            c if quote == Some(c) => quote = None,
            '#' if quote.is_none() && !any => break,
            c if c.is_whitespace() && quote.is_none() => {
                if any {
                    args.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if any {
        args.push(cur);
    }
    Some((key, args))
}

/// Files named by one `Include`, and whether all candidates could be checked. Relative paths are
/// under `<home>/.ssh`, and this preview reader supports `~/`, `*` and `?` without invoking SSH.
fn expand_include(arg: &str, home: &Path) -> (Vec<PathBuf>, bool) {
    if arg.contains(['$', '%', '[', ']']) || arg.starts_with('~') && !arg.starts_with("~/") {
        return (Vec::new(), false);
    }
    let full = if let Some(r) = arg.strip_prefix("~/") {
        home.join(r)
    } else if arg.starts_with('/') {
        PathBuf::from(arg)
    } else {
        home.join(".ssh").join(arg)
    };
    let missing = |e: &std::io::Error| {
        matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        )
    };
    let mut complete = true;
    let mut found = vec![PathBuf::from("/")];
    for comp in full.components().skip(1) {
        let part = comp.as_os_str().to_string_lossy();
        let mut next = Vec::new();
        for base in &found {
            if next.len() == MAX_FILES {
                complete = false;
                break;
            }
            if part.contains(['*', '?']) {
                let rd = match std::fs::read_dir(base) {
                    Ok(rd) => rd,
                    Err(e) => {
                        complete &= missing(&e);
                        continue;
                    }
                };
                let mut names = std::collections::BTreeSet::new();
                for entry in rd {
                    let Some(name) = entry.ok().and_then(|e| e.file_name().into_string().ok())
                    else {
                        complete = false;
                        continue;
                    };
                    if (part.starts_with('.') || !name.starts_with('.')) && wild(&part, &name) {
                        names.insert(name);
                        if names.len() > MAX_FILES.saturating_sub(next.len()) {
                            names.pop_last();
                            complete = false;
                        }
                    }
                }
                next.extend(names.into_iter().map(|n| base.join(n)));
            } else {
                next.push(base.join(&*part));
            }
        }
        found = next;
    }
    found.retain(|p| match std::fs::metadata(p) {
        Ok(meta) if meta.is_file() => true,
        Ok(_) => {
            complete = false;
            false
        }
        Err(e) => {
            complete &= missing(&e);
            false
        }
    });
    (found, complete)
}

/// `*` and `?` matching, iterative with one backtrack point.
fn wild(pat: &str, s: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The settings `ssh -G` reports for an alias that a saved host shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
    pub forward_agent: bool,
    pub server_alive_interval: u32,
}

/// Reads `ssh -G` output. The first value of a single-valued key wins; identity files are kept
/// in order minus `defaults` (ssh lists its default key names when the config names none).
pub fn parse_effective(out: &str, defaults: &[String]) -> Option<Effective> {
    let mut e = Effective {
        hostname: String::new(),
        user: String::new(),
        port: 22,
        identity_files: Vec::new(),
        proxy_jump: None,
        forward_agent: false,
        server_alive_interval: 0,
    };
    let (mut host_seen, mut user_seen, mut port_seen, mut fa_seen, mut sai_seen) =
        (false, false, false, false, false);
    for line in out.lines() {
        let Some((k, v)) = line.trim_end_matches('\r').split_once(' ') else {
            continue;
        };
        let v = v.trim();
        match k {
            "hostname" if !host_seen => (e.hostname, host_seen) = (v.into(), true),
            "user" if !user_seen => (e.user, user_seen) = (v.into(), true),
            "port" if !port_seen => {
                e.port = v.parse().ok()?;
                port_seen = true;
            }
            "identityfile" if !defaults.iter().any(|d| d == v) => {
                if !e.identity_files.iter().any(|x| x == v) {
                    e.identity_files.push(v.into());
                }
            }
            "proxyjump" if e.proxy_jump.is_none() && v != "none" => e.proxy_jump = Some(v.into()),
            "forwardagent" if !fa_seen => (e.forward_agent, fa_seen) = (v != "no", true),
            "serveraliveinterval" if !sai_seen => {
                e.server_alive_interval = v.parse().unwrap_or(0);
                sai_seen = true;
            }
            _ => {}
        }
    }
    host_seen.then_some(e)
}

/// Default identity file names in `ssh -G` output for a config that names none.
pub fn default_identities(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.strip_prefix("identityfile "))
        .map(|v| v.trim().to_string())
        .collect()
}

/// A config-safe `Host` name for a saved host: its alias, else its label with anything but
/// letters, digits, `.`, `_` and `-` turned into `-`.
fn host_name(p: &Profile) -> String {
    if let Some(a) = &p.ssh_alias {
        return a.clone();
    }
    let s: String = p
        .label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { p.id.clone() } else { s }
}

/// A config value: bare, or double-quoted when it has whitespace. `None` if it cannot be written
/// (a double quote cannot be escaped in ssh_config).
fn value(v: &str) -> Option<String> {
    if v.contains('"') {
        None
    } else if v.contains(char::is_whitespace) {
        Some(format!("\"{v}\""))
    } else {
        Some(v.into())
    }
}

/// A saved host ready to be written: its fields, with an imported host's filled in from `ssh -G`.
pub struct ExportHost {
    pub profile: Profile,
    /// Every identity file ssh would use (an explicit `identity_file` replaces them).
    pub identities: Vec<String>,
    /// For an imported host: why its settings could not be read (only HostName is written then).
    pub unresolved: Option<String>,
}

impl ExportHost {
    pub fn plain(profile: Profile) -> Self {
        Self {
            profile,
            identities: Vec::new(),
            unresolved: None,
        }
    }

    /// An imported host and what `ssh -G` said about its alias. Fields the person set win.
    pub fn resolved(mut profile: Profile, got: Result<Effective, String>) -> Self {
        match got {
            // A password a config put in its jump host is not written out again.
            Ok(e)
                if e.proxy_jump
                    .as_deref()
                    .is_some_and(crate::remote::ssh_text::has_password) =>
            {
                Self {
                    profile,
                    identities: Vec::new(),
                    unresolved: Some("its jump host carries a password".into()),
                }
            }
            Ok(e) => {
                profile.host = e.hostname.clone();
                profile.user = profile.user.or(Some(e.user));
                profile.port = profile.port.or(Some(e.port).filter(|p| *p != 22));
                profile.proxy_jump = profile.proxy_jump.or(e.proxy_jump);
                profile.keepalive_secs = profile
                    .keepalive_secs
                    .or(Some(e.server_alive_interval).filter(|k| *k > 0));
                Self {
                    profile,
                    identities: e.identity_files,
                    unresolved: None,
                }
            }
            Err(why) => Self {
                profile,
                identities: Vec::new(),
                unresolved: Some(why),
            },
        }
    }
}

/// Writes saved hosts as an OpenSSH config snippet. Each block says where it came from; a host
/// that cannot be written is returned with the reason instead.
pub fn render_export(hosts: &[ExportHost]) -> (String, Vec<(String, &'static str)>) {
    let mut out = String::from(
        "# OpenSSH client config exported from Seyal saved hosts.\n# Review it before you copy any of it into your own ssh config.\n",
    );
    let (mut used, mut refused) = (Vec::<String>::new(), Vec::new());
    for h in hosts {
        let p = &h.profile;
        let mut name = host_name(p);
        if used.contains(&name) {
            name = format!("{name}-{}", p.id);
        }
        let identities: Vec<String> = match &p.identity_file {
            Some(i) => vec![i.clone()],
            None => h.identities.clone(),
        };
        let mut fields = vec![
            ("User", p.user.clone()),
            ("Port", p.port.map(|x| x.to_string())),
        ];
        fields.extend(identities.into_iter().map(|i| ("IdentityFile", Some(i))));
        // A saved host that offers only its own keys (#455) is exported the same way.
        fields.push((
            "IdentitiesOnly",
            p.identities_only.then(|| "yes".to_owned()),
        ));
        fields.extend([
            ("ProxyJump", p.proxy_jump.clone()),
            (
                "ForwardAgent",
                Some(if p.forward_agent { "yes" } else { "no" }.into()),
            ),
            (
                "ServerAliveInterval",
                p.keepalive_secs.map(|x| x.to_string()),
            ),
        ]);
        let mut lines = vec![format!("    HostName {}", p.host)];
        let mut bad = false;
        for (k, v) in fields {
            if let Some(v) = v {
                match value(&v) {
                    Some(v) => lines.push(format!("    {k} {v}")),
                    None => bad = true,
                }
            }
        }
        if bad {
            refused.push((
                p.id.clone(),
                "a value has a double quote, which ssh_config cannot hold",
            ));
            continue;
        }
        used.push(name.clone());
        out.push_str(&format!("\n# Saved host {} \"{}\"\n", p.id, p.label));
        if let Some(alias) = &p.ssh_alias {
            let from = p.source.as_deref().unwrap_or("your ssh config");
            out.push_str(&match &h.unresolved {
                None => format!(
                    "# Imported from alias {alias} in {from}; these are the settings ssh -G reports for it.\n"
                ),
                Some(why) => format!(
                    "# Imported from alias {alias} in {from}; its settings could not be read ({}), so they are not repeated here.\n",
                    why.replace('\n', " ")
                ),
            });
        }
        out.push_str(&format!("Host {name}\n{}\n", lines.join("\n")));
    }
    (out, refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_that_offers_only_its_own_keys_is_exported_with_identities_only() {
        let mut p = crate::remote::profile::Profile {
            id: "h1".into(),
            label: "box".into(),
            host: "box.example".into(),
            ..Default::default()
        };
        let export = |p: &crate::remote::profile::Profile| {
            render_export(&[ExportHost {
                profile: p.clone(),
                identities: Vec::new(),
                unresolved: None,
            }])
            .0
        };
        assert!(!export(&p).contains("IdentitiesOnly"));
        p.identities_only = true;
        assert!(export(&p).contains("    IdentitiesOnly yes\n"));
    }

    #[test]
    fn lines_split_like_ssh() {
        let s = |l: &str| split_line(l).unwrap();
        assert_eq!(
            s("Host a b\r"),
            ("Host".into(), vec!["a".into(), "b".into()])
        );
        assert_eq!(
            s("  HostName=x.example"),
            ("HostName".into(), vec!["x.example".into()])
        );
        assert_eq!(s("Host = a"), ("Host".into(), vec!["a".into()]));
        assert_eq!(
            s(r#"IdentityFile "/k with space" # note"#),
            ("IdentityFile".into(), vec!["/k with space".into()])
        );
        assert_eq!(s("# c").0, "");
        assert!(split_line(r#"Host "open"#).is_none());
        assert_eq!(s("Host 'a' \"b c\"").1, ["a", "b c"]);
        assert_eq!(s(r"User o\ps").1, [r"o\ps"]);
        assert_eq!(s(r#"User \"q\""#).1, [r#""q""#]);
        assert!(split_line("Host 'open").is_none());
    }

    #[test]
    fn wildcard_matching() {
        assert!(wild("*.conf", "a.conf") && wild("a?c", "abc") && wild("*", ""));
        assert!(!wild("*.conf", "a.cfg") && !wild("a?c", "ac"));
        assert!(wild("*a*b", "xxaybzb"));
    }

    #[test]
    fn effective_values_drop_default_identities() {
        let defaults = vec!["~/.ssh/id_rsa".to_string(), "~/.ssh/id_ed25519".to_string()];
        let e = parse_effective(
            "host web\nuser deploy\nhostname web.example\nport 2200\nidentityfile ~/.ssh/id_rsa\nidentityfile /k a\nproxyjump j@x:2222\nforwardagent yes\nserveraliveinterval 30\nhostname later\n",
            &defaults,
        )
        .unwrap();
        assert_eq!(e.hostname, "web.example");
        assert_eq!(e.identity_files, vec!["/k a"]);
        assert_eq!(
            (e.port, e.forward_agent, e.server_alive_interval),
            (2200, true, 30)
        );
        assert_eq!(e.proxy_jump.as_deref(), Some("j@x:2222"));
        assert!(parse_effective("user x\n", &defaults).is_none());
        assert_eq!(
            default_identities("identityfile a\nport 22\nidentityfile b\n"),
            ["a", "b"]
        );
    }

    #[test]
    fn default_config_is_under_home() {
        assert_eq!(
            default_config_in(Path::new("/h")),
            PathBuf::from("/h/.ssh/config")
        );
    }
}
