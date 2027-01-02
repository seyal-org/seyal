//! What the window does around a key sequence's prefix (I10.5, I10.6, I10.8): how long it waits,
//! when it shows the keys that can follow, what happens to a key nothing is bound to, and when
//! the prefix belongs to the program in the pane. Pure decisions, so they are tested without a
//! window; `app/prefix_gate.rs` applies them.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The keys that can follow the prefix are shown after this long.
pub(crate) const HINT_AFTER: Duration = Duration::from_millis(500);
/// Start of the text of the list of keys that can follow; the window clears its line by it.
pub(crate) const HINT_MARK: &str = "Next: ";

// The window lives on one thread, and so does what it remembers here.
thread_local! {
    static TIMEOUT_MS: Cell<u64> = const { Cell::new(0) };
    static PREFIXES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The pane and tab the prefix was pressed in: the wait ends when either changes.
    static STARTED_IN: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// The key that was swallowed after the prefix, so its auto-repeats are swallowed too.
    static SWALLOWED: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn started_in(pane: &str, tab: &str) {
    STARTED_IN.with(|h| *h.borrow_mut() = Some((pane.to_owned(), tab.to_owned())));
}

/// Whether the prefix was pressed somewhere other than `pane` and `tab`.
pub(crate) fn moved_from(pane: &str, tab: &str) -> bool {
    STARTED_IN.with(|h| {
        h.borrow()
            .as_ref()
            .is_some_and(|(p, t)| p != pane || t != tab)
    })
}

pub(crate) fn swallowed(key: Option<String>) {
    SWALLOWED.with(|h| *h.borrow_mut() = key);
}

pub(crate) fn is_swallowed(key: &str) -> bool {
    SWALLOWED.with(|h| h.borrow().as_deref() == Some(key))
}

/// Takes the sequence timeout and the prefix keys from a `keys.list` answer. 0 (the default)
/// waits until the next key or Escape.
pub(crate) fn remember(list: &Value) {
    TIMEOUT_MS.with(|t| t.set(list["sequence_timeout_ms"].as_u64().unwrap_or(0)));
    let prefixes = list["prefixes"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    PREFIXES.with(|h| *h.borrow_mut() = prefixes);
}

fn timeout() -> Option<Duration> {
    match TIMEOUT_MS.with(Cell::get) {
        0 => None,
        ms => Some(Duration::from_millis(ms)),
    }
}

/// Whether a sequence started at `started` has run out of time.
pub(crate) fn expired(started: Instant, now: Instant) -> bool {
    expired_after(started, now, timeout())
}

pub(crate) fn expired_after(started: Instant, now: Instant, limit: Option<Duration>) -> bool {
    limit.is_some_and(|limit| now.saturating_duration_since(started) >= limit)
}

/// When the window next has something to do for a sequence started at `started`: show the keys
/// that can follow, or give up.
pub(crate) fn next_wake(started: Instant, now: Instant) -> Option<Instant> {
    [Some(started + HINT_AFTER), timeout().map(|t| started + t)]
        .into_iter()
        .flatten()
        .filter(|at| *at > now)
        .min()
}

/// Whether `chord` is one of the prefix keys.
pub(crate) fn is_prefix(chord: &str) -> bool {
    PREFIXES.with(|h| h.borrow().iter().any(|p| p == chord))
}

/// The keys that can follow `prefix` in the bindings, with a short name for what each does.
pub(crate) fn followers(bindings: &[Value], prefix: &str) -> Vec<(String, String)> {
    let lead = format!("{prefix} ");
    let mut out: Vec<(String, String)> = bindings
        .iter()
        .filter(|b| b["default"] == false)
        .filter_map(|b| {
            let chord = b["chord"].as_str()?.strip_prefix(&lead)?;
            (!chord.contains(' ')).then(|| (chord.to_owned(), action_name(b)))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// "tab.create" is "tab create"; a direction or dir in the params is added ("pane split right").
fn action_name(binding: &Value) -> String {
    let mut name = binding["action"]
        .as_str()
        .unwrap_or("")
        .replace(['.', '_'], " ");
    for key in ["dir", "direction"] {
        if let Some(v) = binding["params"][key].as_str() {
            name = format!("{name} {v}");
        }
    }
    name
}

/// The line shown while the window waits.
pub(crate) fn waiting_text() -> String {
    "Waiting for the next key · Esc cancels".into()
}

/// The line that lists the keys that can follow.
pub(crate) fn hint_text(bindings: &[Value], prefix: &str) -> String {
    let keys: Vec<String> = followers(bindings, prefix)
        .into_iter()
        .map(|(key, what)| format!("{key} {what}"))
        .collect();
    format!("{HINT_MARK}{} · Esc cancels", keys.join(" · "))
}

pub(crate) fn unbound_text(chord: &str) -> String {
    format!("{chord} is not bound after the prefix")
}

/// What the key after the prefix does when no binding takes it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unbound {
    /// The prefix pressed twice: the program gets it.
    ToProgram,
    /// Any other key: it is not typed into the shell.
    Swallow,
}

/// `waiting` is the prefix that was pressed and `chord` the key that came next.
pub(crate) fn unbound(waiting: &str, chord: &str) -> Unbound {
    if chord == waiting {
        Unbound::ToProgram
    } else {
        Unbound::Swallow
    }
}

/// Whether the prefix belongs to the program in the pane: one the person listed in
/// `keys.prefix_programs` (tmux by default), or a connection when `on_server` is set, because
/// Seyal cannot see what runs there.
pub(crate) fn program_wants_prefix(front: Option<&str>, programs: &str, on_server: bool) -> bool {
    let Some(front) = front else { return false };
    let name = front.rsplit('/').next().unwrap_or(front).trim();
    programs
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| p == name)
        || (on_server && name == "ssh")
}

/// The chord of a typed key that a layout spells with Shift (`%`, `"`, `?`, and the digits on a
/// layout whose digit row needs Shift): Shift is part of the character, so a binding written
/// `ctrl+b %` or `ctrl+b 1` matches it. Letters keep Shift (`shift+c`).
pub(crate) fn without_shift_for_symbol(chord: &str) -> Option<String> {
    let (mods, key) = chord.rsplit_once('+').map_or(("", chord), |(m, k)| (m, k));
    let mut parts: Vec<&str> = mods.split('+').filter(|m| !m.is_empty()).collect();
    let symbol = key.chars().count() == 1 && key.chars().all(|c| !c.is_alphabetic());
    let at = parts.iter().position(|m| *m == "shift")?;
    if !symbol {
        return None;
    }
    parts.remove(at);
    parts.push(key);
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_waits_until_the_next_key_unless_a_time_is_set() {
        let t = Instant::now();
        let later = t + Duration::from_secs(3600);
        assert!(!expired_after(t, later, None));
        assert!(!expired_after(
            t,
            t + Duration::from_millis(1499),
            Some(Duration::from_millis(1500))
        ));
        assert!(expired_after(
            t,
            t + Duration::from_millis(1500),
            Some(Duration::from_millis(1500))
        ));
    }

    #[test]
    fn the_prefix_pressed_twice_goes_to_the_program_and_another_key_is_not_typed() {
        assert_eq!(unbound("ctrl+a", "ctrl+a"), Unbound::ToProgram);
        assert_eq!(unbound("ctrl+a", "x"), Unbound::Swallow);
    }

    #[test]
    fn a_pane_with_tmux_or_a_server_keeps_the_prefix() {
        assert!(program_wants_prefix(Some("tmux"), "tmux", false));
        assert!(program_wants_prefix(Some("/usr/bin/tmux"), "tmux", false));
        assert!(!program_wants_prefix(Some("vim"), "tmux", false));
        assert!(!program_wants_prefix(None, "tmux", true));
        assert!(!program_wants_prefix(Some("ssh"), "tmux", false));
        assert!(program_wants_prefix(Some("ssh"), "tmux", true));
        assert!(program_wants_prefix(
            Some("screenlike"),
            "tmux, screenlike",
            false
        ));
    }

    #[test]
    fn the_hint_lists_what_can_follow() {
        let bindings = vec![
            json!({"default": false, "chord": "ctrl+a c", "action": "tab.create", "params": {}}),
            json!({"default": false, "chord": "ctrl+a %", "action": "pane.split", "params": {"dir": "right"}}),
            json!({"default": false, "chord": "ctrl+b c", "action": "tab.create", "params": {}}),
        ];
        assert_eq!(
            hint_text(&bindings, "ctrl+a"),
            "Next: % pane split right · c tab create · Esc cancels"
        );
    }

    #[test]
    fn a_symbol_typed_with_shift_matches_its_binding_and_a_letter_keeps_shift() {
        assert_eq!(without_shift_for_symbol("shift+%").as_deref(), Some("%"));
        assert_eq!(
            without_shift_for_symbol("ctrl+shift+?").as_deref(),
            Some("ctrl+?")
        );
        assert_eq!(without_shift_for_symbol("shift+1").as_deref(), Some("1"));
        assert_eq!(without_shift_for_symbol("shift+c"), None);
        assert_eq!(without_shift_for_symbol("%"), None);
        assert_eq!(without_shift_for_symbol("shift+left"), None);
    }
}
