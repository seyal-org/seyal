//! Remembers where a person's own `ssh` went (`connections.remember_typed`): one that has stayed
//! in front of a local pane for 30 seconds, typed at the pane's shell or opened with
//! `remote.open_typed`. Read from the command line with the reader `typed_ssh` uses, and only the
//! fields of `remote::typed_hosts` are kept.

use crate::activity::Row;
use crate::remote::ssh_text::{self, scan, split_target};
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

/// The fields of an argument list (program first) and whether anything else was on it. `None`
/// for a call that opens no session, and when the user, host, port or jump host does not check
/// out. `home` expands `~/` in `-i`, which ssh does itself when no shell did.
fn fields(argv: &[String], home: Option<&std::path::Path>) -> Option<(Route, bool)> {
    let read = scan(argv.iter().skip(1).map(String::as_str)).ok()?;
    let target = split_target(read.target?)?;
    let (mut user, mut port, mut route) = (None, None, Route::default());
    let mut other = read.command;
    for at in 0..=read.options.len() {
        // ssh keeps the first user and port it is given, in the order they stand.
        if at == read.before_target {
            user = user.or(target.user);
            port = port.or(target.port);
        }
        let Some(option) = read.options.get(at) else {
            break;
        };
        let value = option.value.unwrap_or_default();
        match option.letter {
            'l' => user = user.or(Some(value)),
            'p' => port = port.or(Some(value)),
            'J' if route.jump.is_none() => route.jump = Some(value.to_owned()),
            'i' | 'F' => {
                let path = match (option.letter, home) {
                    ('i', Some(home)) => ssh_text::identity_path(value, Some(home)),
                    _ => Some(value.to_owned()),
                };
                let path = path.filter(|p| valid_path(p));
                other |= path.is_none();
                match option.letter {
                    'i' if route.identity_file.is_none() => route.identity_file = path,
                    'F' => route.config_file = path,
                    _ => other = true,
                }
            }
            // Any `-o`, `HostName` too: opening the entry again reaches the name without it.
            _ => other = true,
        }
    }
    // A `:` in the user would be a password: the user rule refuses it.
    route.user = user.map(str::to_owned);
    route.port = match port {
        Some(p) => Some(p.parse().ok()?),
        None => None,
    };
    route.host = ssh_text::plain_name(target.host)?;
    route.valid().then_some((route, other))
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
        let Some((route, other)) = fields(argv, home.as_deref()) else {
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
        if !self.saved_matches(&route.destination()).is_empty() {
            return;
        }
        self.rx().typed.locked().note(route, other, now);
    }
}

#[cfg(test)]
mod tests;
