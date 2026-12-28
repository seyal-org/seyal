//! Remembers where a person's own `ssh` went (`connections.remember_typed`): one that has stayed
//! in front of a local pane for 30 seconds, typed at the pane's shell or opened with
//! `remote.open_typed`. Read from the command line with the reader `typed_ssh` uses, and only the
//! fields of `remote::typed_hosts` are kept.

use crate::activity::Row;
use crate::remote::ssh_text::{self, keyword, login, scan, split_target};
use crate::remote::typed_hosts::{Route, valid_path};
use crate::session::Session;
use crate::sync::LockExt;

/// How long an `ssh` must stay in front before it is remembered: typos end sooner.
const MIN_SECS: u64 = 30;

/// The program in front of one pane, as `panel.state` found it.
pub(super) struct Front {
    pub session: String,
    pub row: Row,
    /// The session's own child: the pane's shell, or its program.
    pub child: Option<u32>,
    pub group: i32,
    pub argv: Vec<String>,
}

/// Options that change neither where ssh connects nor as whom. They are not kept.
const HARMLESS: &str = "vqtTCaxAXYNfgnLRD";

/// What a command line says about its route.
struct Fields {
    route: Route,
    /// Something on the line is not kept.
    other: bool,
    /// The kept fields are all that decide where it went and as whom.
    replay: bool,
}

/// The fields of an argument list (program first). `None` for a call that opens no session, and
/// when the user, host, port or jump host does not check out. `home` expands `~/` in `-i`, which
/// ssh does itself when no shell did. Like ssh, the first value given for a field is kept
/// (`-F` excepted).
fn fields(argv: &[String], home: Option<&std::path::Path>) -> Option<Fields> {
    let read = scan(argv.iter().skip(1).map(String::as_str)).ok()?;
    let target = split_target(read.target?)?;
    let (user, port) = login(&read, &target);
    let mut route = Route::default();
    let (mut other, mut replay) = (read.command, true);
    let mut identity: Option<&str> = None;
    for option in &read.options {
        let mut value = option.value.unwrap_or_default();
        // The keywords that are kept are read as the letters that say the same (`I` and `H`
        // stand for the two that have none); every other keyword is `?`.
        let letter = match option.letter {
            'o' => {
                let (key, v) = keyword(value).unwrap_or(("", value));
                value = v;
                match key.to_ascii_lowercase().as_str() {
                    "user" => 'l',
                    "port" => 'p',
                    "proxyjump" => 'J',
                    "identityfile" => 'I',
                    "hostname" => 'H',
                    _ => '?',
                }
            }
            'I' | 'H' => '?',
            letter => letter,
        };
        match letter {
            // Read by `login`.
            'l' | 'p' => {}
            'J' => {
                route
                    .jump
                    .get_or_insert_with(|| ssh_text::plain_jump(value));
            }
            'H' => {
                if route.hostname.is_none() {
                    route.hostname = Some(ssh_text::written_name(value)?);
                }
            }
            'i' | 'I' => match identity {
                // ssh tries every identity it is given: a second one cannot be kept.
                Some(first) if first != value => (other, replay) = (true, false),
                _ => {
                    identity = Some(value);
                    // ssh itself expands `~/` in the option form, where no shell does.
                    let home = match letter {
                        'I' => crate::remote::ssh_config::home(),
                        _ => home.map(std::path::Path::to_path_buf),
                    };
                    route.identity_file = kept_path(value, home.as_deref());
                    if route.identity_file.is_none() {
                        (other, replay) = (true, false);
                    }
                }
            },
            'F' => {
                route.config_file = kept_path(value, None);
                if route.config_file.is_none() {
                    (other, replay) = (true, false);
                }
            }
            letter => {
                other = true;
                replay &= HARMLESS.contains(letter);
            }
        }
    }
    // A `:` in the user would be a password: the user rule refuses it.
    route.user = user.map(str::to_owned);
    route.port = match port {
        Some(p) => Some(p.parse().ok()?),
        None => None,
    };
    route.host = ssh_text::written_name(target.host)?;
    route.valid().then_some(Fields {
        route,
        other,
        replay,
    })
}

/// The path as kept: absolute after `~/` is joined to `home`.
fn kept_path(value: &str, home: Option<&std::path::Path>) -> Option<String> {
    let path = match home {
        Some(home) => ssh_text::identity_path(value, Some(home)),
        None => Some(value.to_owned()),
    };
    path.filter(|p| valid_path(p) && !crate::redact::carries_password(p))
}

impl crate::runtime::Runtime {
    /// The front of `session` when it may be an `ssh` worth remembering: cheap checks first, so
    /// a poll reads a command line only for one that already stayed.
    pub(super) fn typed_front(
        &self,
        id: &str,
        session: &Session,
        table: Option<&[Row]>,
    ) -> Option<Front> {
        let (child, group) = session.pids();
        let group = group?;
        let row = table?.iter().find(|r| r.pid == group)?;
        if row.secs < MIN_SECS || !self.remembers_typed() {
            return None;
        }
        let pid = u32::try_from(group).ok()?;
        // A pane opened on a typed address runs the configured ssh program, whatever its name.
        let asked = self.st.meta.locked().get(id).is_some_and(|m| m.typed_open);
        if !asked {
            let program = crate::platform::process::foreground_executable(pid, pid)?;
            if program.rsplit('/').next() != Some("ssh") {
                return None;
            }
        }
        Some(Front {
            session: id.to_owned(),
            row: row.clone(),
            child,
            group,
            argv: crate::platform::process::argv(pid)?,
        })
    }

    /// The panes whose `ssh`, still running, was given exactly what `words` (the program
    /// left out) say: the same user, host, port, `HostName`, jump, key and config file, and no
    /// option or command beyond those on either side.
    pub(crate) fn panes_running(&self, words: &[String]) -> Vec<String> {
        let home = crate::remote::ssh_config::home();
        let route = |words: &[String]| {
            let argv: Vec<String> = std::iter::once("ssh".to_owned())
                .chain(words.iter().cloned())
                .collect();
            let read = fields(&argv, home.as_deref())?;
            (!read.other).then_some(read.route)
        };
        let Some(asked) = route(words) else {
            return Vec::new();
        };
        let panes: Vec<(String, String)> = {
            let model = self.model.locked();
            let panes = model.panes.iter();
            panes.map(|p| (p.id.clone(), p.session.clone())).collect()
        };
        let runs = |id: &str| {
            let session = self.sessions.locked().get(id).cloned()?;
            if session.exit_recorded() {
                return None;
            }
            // A pane Seyal opened on these words runs them, whatever the program is called.
            if let Some(words) = self
                .st
                .meta
                .locked()
                .get(id)
                .and_then(|m| m.ssh_words.clone())
            {
                return route(&words);
            }
            let pid = u32::try_from(session.pids().1?).ok()?;
            let program = crate::platform::process::foreground_executable(pid, pid)?;
            if program.rsplit('/').next() != Some("ssh") {
                return None;
            }
            route(crate::platform::process::argv(pid)?.get(1..)?)
        };
        panes
            .into_iter()
            .filter(|(_, session)| runs(session).is_some_and(|there| there.same(&asked)))
            .map(|(pane, _)| pane)
            .collect()
    }

    /// Writes what `panel.state` found, after its rows are built.
    pub(super) fn remember_typed_ssh(&self, fronts: &[Front]) {
        for front in fronts {
            self.remember_typed(front);
        }
    }

    /// Records one front, only when every condition holds. The Remote pack's state is loaded
    /// only after those that need no state.
    fn remember_typed(&self, front: &Front) {
        let Front {
            session,
            row,
            child,
            group,
            argv,
        } = front;
        if !self.remembers_typed()
            || self.pack_state("remote") != crate::packs::PackState::On
            || !crate::access::acts_for_person(&crate::access::current())
            || row.secs < MIN_SECS
            || row.pid != *group
        {
            return;
        }
        let (asked, elsewhere) = self
            .st
            .meta
            .locked()
            .get(session)
            .map_or((false, false), |m| {
                let elsewhere = m.off_this_machine() || m.pane_origin.is_some();
                (
                    m.typed_open,
                    m.endpoint_unknown || !m.typed_open && elsewhere,
                )
            });
        let is = |pid: i32| child.is_some_and(|c| i64::from(c) == i64::from(pid));
        // Typed at the pane's own shell, or the pane's own program that a person asked for: not
        // one a script, another program or an agent started.
        if elsewhere
            || !(is(row.ppid) || asked && is(row.pid))
            || self.agent_of_session(session).is_some()
        {
            return;
        }
        let home = asked.then(crate::remote::ssh_config::home).flatten();
        let Some(Fields {
            route,
            other,
            replay,
        }) = fields(argv, home.as_deref())
        else {
            return;
        };
        let now = crate::platform::now_ms();
        {
            let mut typed = self.rx().typed.locked();
            if typed.already_noted(row.pid, (now / 1000).saturating_sub(row.secs)) {
                return;
            }
        }
        // A saved host is never listed twice.
        if self.saved_goes_the_same_way(&route, other, replay) {
            return;
        }
        self.rx().typed.locked().note(route, other, replay, now);
    }

    /// Whether opening a saved host goes exactly the way this command went, so that listing the
    /// command too would add nothing: the same host, user, port, jump host and key as written
    /// (no config file or `HostName`), or the plain alias of a host imported from the config
    /// ssh reads by itself, with nothing else said.
    fn saved_goes_the_same_way(&self, route: &Route, other: bool, replay: bool) -> bool {
        let hosts = self.rx().hosts.locked();
        let said_more = route.user.is_some()
            || route.port.is_some()
            || route.jump.is_some()
            || route.identity_file.is_some()
            || route.config_file.is_some()
            || route.hostname.is_some();
        hosts.profiles.iter().any(|p| match &p.ssh_alias {
            Some(alias) => {
                let by_itself = p
                    .source
                    .as_deref()
                    .is_none_or(crate::remote::ssh_config::is_default_config);
                // A user, port, jump host or key of its own takes it somewhere the bare
                // alias does not go.
                let adds = p.user.is_some()
                    || p.port.is_some()
                    || p.proxy_jump.is_some()
                    || p.identity_file.is_some();
                *alias == route.host && by_itself && !adds && !said_more && !other
            }
            None => {
                replay
                    && route.config_file.is_none()
                    && route.hostname.is_none()
                    && (&route.host, &route.user, route.port) == (&p.host, &p.user, p.port)
                    && (&route.jump, &route.identity_file) == (&p.proxy_jump, &p.identity_file)
            }
        })
    }

    /// For a typed `ssh` in a pane: the remembered entry that opens exactly its route, whether
    /// the command can be opened again from kept fields at all, and whether it is `plain`: it
    /// said nothing but user, host and port.
    pub(super) fn typed_route_fields(&self, argv: &[String]) -> (Option<String>, bool, bool) {
        match fields(argv, None) {
            Some(f) if f.replay => {
                let r = &f.route;
                let beyond = [&r.jump, &r.identity_file, &r.config_file, &r.hostname];
                let plain = !f.other && beyond.iter().all(|field| field.is_none());
                (self.typed_id_of(r), true, plain)
            }
            _ => (None, false, false),
        }
    }

    /// Writes onto `identity.typed` the rest of the route the reader keeps, so that a client
    /// can save this very route: the jump host, key file, config file and host name, and whether
    /// the line held options or a remote command that are not kept.
    pub(super) fn typed_route_kept(&self, argv: &[String], to: &mut serde_json::Value) {
        let Some(found) = fields(argv, None) else {
            return;
        };
        if found.other {
            to["other_options"] = serde_json::json!(true);
        }
        let r = found.route;
        for (key, value) in [
            ("jump", r.jump),
            ("identity_file", r.identity_file),
            ("config_file", r.config_file),
            ("hostname", r.hostname),
        ] {
            if let Some(value) = value {
                to[key] = serde_json::json!(value);
            }
        }
    }
}

#[cfg(test)]
mod tests;
