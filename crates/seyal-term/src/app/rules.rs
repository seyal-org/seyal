//! Rules every surface of the window keeps about keys and launches. One statement of each, here.
//!
//! - **A repeat of a held key** never starts, saves, removes, opens or confirms anything. It may
//!   move, scroll and edit text: [`repeats`], and [`repeats_in_text`] where an editor has them.
//! - **A key acts only on what the person has had time to see.** A card, row or button that
//!   appeared or changed by itself waits [`SETTLED`]: [`Moved`] for a lit row or button of a
//!   surface that is up, [`Drawn`] with [`seen_long_enough`] for a surface that appeared.
//! - **One press, one request.** What launches something is asked once until it is answered:
//!   [`Once`].

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::text_edit::{EditCommand, Platform, edit_command};

/// How long what appeared by itself is shown, with nothing typed, before a key acts on it.
pub(crate) const SETTLED: Duration = Duration::from_millis(500);

/// Whether a held key may go on being given to a surface of the window: it moves, scrolls or
/// edits text. Return, Space (it presses the focused button) and the command chords may not.
pub(crate) fn repeats(key: &Key, modifiers: ModifiersState) -> bool {
    match key {
        Key::Named(NamedKey::Enter | NamedKey::Space) => false,
        Key::Character(c) => {
            c.as_str() != " " && !(modifiers.super_key() || modifiers.control_key())
        }
        _ => true,
    }
}

/// [`repeats`] where a text editor has the keys: it also takes Space, Return where it breaks a
/// line, and undo and redo. A held chord never sends, copies, cuts or pastes.
pub(crate) fn repeats_in_text(
    key: &Key,
    modifiers: ModifiersState,
    multiline: bool,
    platform: Platform,
) -> bool {
    use EditCommand as C;
    if let Some(command) = edit_command(key, modifiers, multiline, platform) {
        return matches!(
            command,
            C::Move(_) | C::Extend(_) | C::Delete(_) | C::Undo | C::Redo
        );
    }
    let chord = modifiers.super_key() || modifiers.control_key();
    match key {
        Key::Named(NamedKey::Enter) => multiline && !chord && !modifiers.alt_key(),
        Key::Named(NamedKey::Space) => !chord,
        // AltGr arrives as Control with Alt on some systems and types a character.
        Key::Character(_) => !chord || (modifiers.control_key() && modifiers.alt_key()),
        _ => repeats(key, modifiers),
    }
}

/// Whether what has been on screen since `shown` has been there for [`SETTLED`], with nothing
/// typed for as long. Never before a frame has shown it.
pub(crate) fn seen_long_enough(
    shown: Option<Instant>,
    typed: Option<Instant>,
    now: Instant,
) -> bool {
    let past = |at: Instant| now.saturating_duration_since(at) >= SETTLED;
    shown.is_some_and(past) && typed.is_none_or(past)
}

/// Whether what a key would act on changed by itself a moment ago.
#[derive(Default)]
pub(crate) struct Moved(Cell<Option<Instant>>);

impl Moved {
    /// Something other than the person's key or press changed what is lit from `before`. A
    /// thing that appears where nothing was is not a change: a key held for it waits for it.
    pub(crate) fn by_itself<T: PartialEq>(&self, before: Option<T>, after: Option<T>) {
        if before.is_some() && before != after {
            self.0.set(Some(Instant::now()));
        }
    }

    /// The person moved, typed or pressed: what is lit now is theirs.
    pub(crate) fn by_person(&self) {
        self.0.set(None);
    }

    /// A key of a surface with a list or buttons. False: it would press something that only
    /// just changed by itself, and goes nowhere. A key that moves or types makes what is lit
    /// the person's own.
    pub(crate) fn key(&self, key: &Key, modifiers: ModifiersState) -> bool {
        let chord = modifiers.super_key() || modifiers.control_key();
        match key {
            Key::Named(NamedKey::Enter) => self.settled(),
            Key::Character(_) if chord => self.settled(),
            Key::Character(_)
            | Key::Named(
                NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::Tab
                | NamedKey::Backspace
                | NamedKey::Delete
                | NamedKey::Space,
            ) => {
                self.by_person();
                true
            }
            _ => true,
        }
    }

    pub(crate) fn settled(&self) -> bool {
        self.0.get().is_none_or(|at| at.elapsed() >= SETTLED)
    }

    /// As if the change were [`SETTLED`] ago.
    #[cfg(test)]
    pub(crate) fn age(&self) {
        let past = self.0.get().and_then(|at| at.checked_sub(SETTLED));
        self.0.set(past);
    }
}

/// The lit row of a list that reads it from what is live (Sessions, the inbox): what it was
/// when the person last acted, or when a frame last looked.
#[derive(Default)]
pub(crate) struct Watched {
    last: Option<String>,
    pub(crate) moved: Moved,
}

impl Watched {
    /// What is lit now, with nothing done by the person since the last look.
    pub(crate) fn look(&mut self, now: Option<String>) {
        self.moved.by_itself(self.last.as_ref(), now.as_ref());
        self.last = now;
    }

    /// What is lit now is where the person's key or pointer put it.
    pub(crate) fn mine(&mut self, now: Option<String>) {
        self.last = now;
        self.moved.by_person();
    }
}

/// When each thing now drawn was first drawn.
pub(crate) struct Drawn<K>(RefCell<Vec<(K, Instant)>>);

impl<K> Default for Drawn<K> {
    fn default() -> Self {
        Self(RefCell::new(Vec::new()))
    }
}

/// The most things remembered as drawn: the oldest is forgotten.
const DRAWN: usize = 64;

impl<K: Eq + Hash> Drawn<K> {
    /// A frame shows `what`.
    pub(crate) fn show(&self, what: K) {
        let mut all = self.0.borrow_mut();
        if all.iter().any(|(k, _)| *k == what) {
            return;
        }
        if all.len() >= DRAWN {
            all.remove(0);
        }
        all.push((what, Instant::now()));
    }

    pub(crate) fn since(&self, what: &K) -> Option<Instant> {
        let all = self.0.borrow();
        all.iter().find(|(k, _)| k == what).map(|(_, at)| *at)
    }

    /// As if everything drawn had been on screen for [`SETTLED`] already.
    #[cfg(test)]
    pub(crate) fn age(&self) {
        for (_, at) in self.0.borrow_mut().iter_mut() {
            *at = at.checked_sub(SETTLED).unwrap_or(*at);
        }
    }
}

/// The launches not answered yet, one per action and target, each with its own number.
#[derive(Default)]
pub(crate) struct Once {
    out: HashMap<String, u64>,
    begun: u64,
}

/// The keys of what goes with a launch that name it: what it asks, and which time.
const ONCE: &str = "once";
const TIME: &str = "once_time";

impl Once {
    /// What to send along as `asked` (its own fields kept), or `None`: this is asked already.
    pub(crate) fn begin(&mut self, action: &str, target: &str, asked: Value) -> Option<Value> {
        let key = format!("{action} {target}");
        if self.out.contains_key(&key) {
            return None;
        }
        self.begun += 1;
        self.out.insert(key.clone(), self.begun);
        let mut asked = if asked.is_object() { asked } else { json!({}) };
        asked[ONCE] = json!(key);
        asked[TIME] = json!(self.begun);
        Some(asked)
    }

    /// A reply arrived with `asked`: its own launch may be asked again. A reply to a launch that
    /// was given up releases nothing begun since. Only a test's hand-made reply names no time.
    pub(crate) fn end(&mut self, asked: &Value) {
        let Some(key) = asked[ONCE].as_str() else {
            return;
        };
        let time = asked[TIME].as_u64();
        let own = time.is_some() && self.out.get(key).copied() == time;
        if own || cfg!(test) && time.is_none() {
            self.out.remove(key);
        }
    }

    /// The launch of `action` on `target` was given up: it may be asked again.
    pub(crate) fn give_up(&mut self, action: &str, target: &str) {
        self.out.remove(&format!("{action} {target}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_key_moves_and_edits_and_never_presses() {
        let none = ModifiersState::empty();
        for key in [NamedKey::Enter, NamedKey::Space] {
            assert!(!repeats(&Key::Named(key), none), "{key:?}");
        }
        assert!(!repeats(&Key::Character(" ".into()), none));
        for chord in [ModifiersState::SUPER, ModifiersState::CONTROL] {
            assert!(!repeats(&Key::Character("t".into()), chord));
        }
        assert!(repeats(&Key::Character("t".into()), none));
        for key in [
            NamedKey::ArrowDown,
            NamedKey::ArrowUp,
            NamedKey::PageDown,
            NamedKey::Tab,
            NamedKey::Backspace,
            NamedKey::Delete,
        ] {
            assert!(repeats(&Key::Named(key), none), "{key:?}");
        }
    }

    #[test]
    fn a_launch_is_asked_once_until_it_is_answered() {
        let mut once = Once::default();
        let asked = once.begin("forward.open", "r1", json!({"n": 1})).unwrap();
        assert_eq!(asked["n"], 1);
        assert_eq!(once.begin("forward.open", "r1", Value::Null), None);
        assert!(once.begin("forward.close", "r1", Value::Null).is_some());
        once.end(&asked);
        assert!(once.begin("forward.open", "r1", Value::Null).is_some());
    }

    #[test]
    fn a_late_or_repeated_reply_releases_only_its_own_launch() {
        let mut once = Once::default();
        let first = once.begin("host.connect", "h1", Value::Null).unwrap();
        once.give_up("host.connect", "h1");
        let second = once.begin("host.connect", "h1", Value::Null).unwrap();
        // The cancelled one's answer comes late, and again.
        for _ in 0..2 {
            once.end(&first);
            assert_eq!(once.begin("host.connect", "h1", Value::Null), None);
        }
        once.end(&second);
        let third = once.begin("host.connect", "h1", Value::Null).unwrap();
        // Out of order: the second's answer again, after the third began.
        once.end(&second);
        once.end(&first);
        assert_eq!(once.begin("host.connect", "h1", Value::Null), None);
        once.end(&third);
        assert!(once.begin("host.connect", "h1", Value::Null).is_some());
    }

    #[test]
    fn what_changed_by_itself_waits() {
        let moved = Moved::default();
        moved.by_itself(None, Some(1));
        assert!(moved.settled(), "appearing where nothing was is no change");
        moved.by_itself(Some(1), Some(1));
        assert!(moved.settled());
        moved.by_itself(Some(1), Some(2));
        assert!(!moved.settled());
        moved.by_person();
        assert!(moved.settled());
        let now = Instant::now();
        let old = now.checked_sub(SETTLED);
        assert!(!seen_long_enough(None, None, now), "never drawn");
        assert!(seen_long_enough(old, None, now));
        assert!(!seen_long_enough(old, Some(now), now), "typing");
    }
}
