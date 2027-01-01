//! A pure editor for one piece of text, used by every form field and by inline composers: caret
//! and selection by grapheme, words and lines, bounded undo, the platform keymap as data, and the
//! wrapped layout that turns a pointer position into a byte and back. Nothing here reads a window,
//! a clipboard or a clock; the caller owns those.

use std::{cell::Cell, ops::Range};

use unicode_segmentation::UnicodeSegmentation;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::gpu::{UiColor, UiRect, UiScene, UiShape, UiText, text_measure};

/// The undo steps kept, and the bytes of text they may hold together.
const UNDO_STEPS: usize = 100;
const UNDO_BYTES: usize = 512 * 1024;
/// Rows a page key moves when the caller has no layout.
const PAGE_ROWS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Motion {
    CharLeft,
    CharRight,
    WordLeft,
    WordRight,
    LineUp,
    LineDown,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

// Part of this is the API an inline composer uses; a form field needs less of it.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditCommand {
    /// Move the caret, dropping the selection (which a plain Left or Right collapses to).
    Move(Motion),
    /// Move the caret, keeping the other end of the selection.
    Extend(Motion),
    /// Delete the selection, else from the caret to where `Motion` would take it.
    Delete(Motion),
    SelectAll,
    SelectWordAt(usize),
    SelectLineAt(usize),
    SetCaret(usize),
    ExtendTo(usize),
    Undo,
    Redo,
    /// The caller puts [`TextEdit::selected_text`] on the clipboard; `apply` changes nothing.
    Copy,
    /// The caller copies first, then `apply` deletes the selection.
    Cut,
    /// The caller reads the clipboard and calls [`TextEdit::insert`]; `apply` changes nothing.
    Paste,
}

/// What a drag or a repeated click selects by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Mac,
    Linux,
}

impl Platform {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Linux
        }
    }
}

/// Whether what `modifiers` hold makes a key a shortcut through Alt, which types nothing:
/// Alt on Linux without Control. macOS Option makes characters, and so does AltGr, which Linux
/// does not report as Alt.
pub(crate) fn alt_shortcut(modifiers: ModifiersState, platform: Platform) -> bool {
    platform == Platform::Linux
        && modifiers.alt_key()
        && !(modifiers.control_key() || modifiers.super_key())
}

/// The editing command `key` with `modifiers` stands for, or `None` when the key is not one
/// (typing, Enter, Tab, Escape, and in a single-line field Up, Down and the page keys, which the
/// form around it owns).
pub(crate) fn edit_command(
    key: &WinitKey,
    modifiers: ModifiersState,
    multiline: bool,
    platform: Platform,
) -> Option<EditCommand> {
    use EditCommand as C;
    use Motion as M;
    let mac = platform == Platform::Mac;
    let shift = modifiers.shift_key();
    let ctrl = modifiers.control_key();
    let alt = modifiers.alt_key();
    let cmd = modifiers.super_key();
    let go = |m: Motion| Some(if shift { C::Extend(m) } else { C::Move(m) });
    let word = if mac { alt } else { ctrl };
    let line = mac && cmd;
    match key {
        WinitKey::Named(NamedKey::ArrowLeft) => go(if line {
            M::LineStart
        } else if word {
            M::WordLeft
        } else {
            M::CharLeft
        }),
        WinitKey::Named(NamedKey::ArrowRight) => go(if line {
            M::LineEnd
        } else if word {
            M::WordRight
        } else {
            M::CharRight
        }),
        WinitKey::Named(NamedKey::ArrowUp) if line => go(M::DocStart),
        WinitKey::Named(NamedKey::ArrowDown) if line => go(M::DocEnd),
        WinitKey::Named(NamedKey::ArrowUp) if multiline => go(M::LineUp),
        WinitKey::Named(NamedKey::ArrowDown) if multiline => go(M::LineDown),
        WinitKey::Named(NamedKey::Home) => go(if ctrl || cmd {
            M::DocStart
        } else {
            M::LineStart
        }),
        WinitKey::Named(NamedKey::End) => go(if ctrl || cmd { M::DocEnd } else { M::LineEnd }),
        WinitKey::Named(NamedKey::PageUp) if multiline => go(M::PageUp),
        WinitKey::Named(NamedKey::PageDown) if multiline => go(M::PageDown),
        // The older clipboard chords of Linux desktops.
        WinitKey::Named(NamedKey::Insert) if !mac && shift && !(ctrl || alt || cmd) => {
            Some(C::Paste)
        }
        WinitKey::Named(NamedKey::Insert) if !mac && ctrl && !(shift || alt || cmd) => {
            Some(C::Copy)
        }
        WinitKey::Named(NamedKey::Delete) if !mac && shift && !(ctrl || alt || cmd) => Some(C::Cut),
        WinitKey::Named(NamedKey::Backspace) => Some(C::Delete(if line {
            M::LineStart
        } else if word {
            M::WordLeft
        } else {
            M::CharLeft
        })),
        WinitKey::Named(NamedKey::Delete) => Some(C::Delete(if line {
            M::LineEnd
        } else if word {
            M::WordRight
        } else {
            M::CharRight
        })),
        WinitKey::Character(c) => {
            let c = c.to_ascii_lowercase();
            if mac && ctrl && !cmd {
                return match c.as_str() {
                    "a" => go(M::LineStart),
                    "e" => go(M::LineEnd),
                    "f" => go(M::CharRight),
                    "b" => go(M::CharLeft),
                    "n" if multiline => go(M::LineDown),
                    "p" if multiline => go(M::LineUp),
                    "d" => Some(C::Delete(M::CharRight)),
                    "h" => Some(C::Delete(M::CharLeft)),
                    "k" => Some(C::Delete(M::LineEnd)),
                    "v" => Some(C::Paste),
                    _ => None,
                };
            }
            // Elsewhere the Super key makes the same shortcuts of A and V as before.
            let chord = if mac { cmd } else { ctrl || cmd };
            if !chord || alt {
                return None;
            }
            use super::keys::window::{LineHistory, line_history};
            if let Some(history) = line_history(mac, super::commands::mods_of(modifiers), &c) {
                return Some(match history {
                    LineHistory::Undo => C::Undo,
                    LineHistory::Redo => C::Redo,
                });
            }
            // With Shift these letters are the window's own shortcuts (the inbox is one).
            match c.as_str() {
                "a" if !shift => Some(C::SelectAll),
                "c" if !shift => Some(C::Copy),
                "x" if !shift => Some(C::Cut),
                "v" => Some(C::Paste),
                _ => None,
            }
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

/// What a field keeps of an editor between keys, besides its text and selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Where a run of typing would continue: the caret after its last character.
    run: Option<usize>,
    /// The column or x position vertical moves keep.
    goal: Option<u32>,
    /// The caret sits at the end of a soft-wrapped line rather than the start of the next.
    upstream: bool,
}

impl History {
    /// The caret sits at the end of a soft-wrapped line.
    pub(crate) fn upstream(&self) -> bool {
        self.upstream
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextEdit {
    text: String,
    caret: usize,
    anchor: usize,
    multiline: bool,
    max_bytes: usize,
    history: History,
}

/// Caret, selection and undo state for a string owned by another model. A change made by that
/// model (for example, replacing a query on opening a picker) invalidates the old edit history.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TextEditState {
    caret: Option<usize>,
    anchor: Option<usize>,
    history: History,
    text_hash: Option<u64>,
    pub(super) scroll: Cell<f32>,
    pub(super) scroll_start: Cell<usize>,
}

impl TextEditState {
    fn hash(text: &str) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        hasher.finish()
    }

    pub(crate) fn collapse_selection(&mut self) {
        self.anchor = None;
        self.history.run = None;
    }

    pub(crate) fn caret(&self, text: &str) -> usize {
        if self.text_hash == Some(Self::hash(text)) {
            floor(text, self.caret.unwrap_or(text.len()))
        } else {
            text.len()
        }
    }

    pub(crate) fn selection(&self, text: &str) -> Option<Range<usize>> {
        (self.text_hash == Some(Self::hash(text)))
            .then_some((self.caret?, self.anchor?))
            .and_then(|(caret, anchor)| {
                (caret != anchor).then_some(caret.min(anchor)..caret.max(anchor))
            })
    }

    /// Applies one shared editor operation while leaving string ownership with the caller.
    pub(crate) fn with_editor<R>(
        &mut self,
        text: &mut String,
        multiline: bool,
        max_bytes: usize,
        edit: impl FnOnce(&mut TextEdit) -> R,
    ) -> R {
        let hash = Self::hash(text);
        let current = self.text_hash == Some(hash);
        if !current {
            self.scroll.set(0.0);
            self.scroll_start.set(0);
        }
        let caret = if current {
            self.caret.unwrap_or(text.len()).min(text.len())
        } else {
            text.len()
        };
        let anchor = self.anchor.filter(|_| current).unwrap_or(caret);
        let mut editor = TextEdit::resume(
            std::mem::take(text),
            caret,
            anchor,
            multiline,
            max_bytes,
            if current {
                std::mem::take(&mut self.history)
            } else {
                History::default()
            },
        );
        let result = edit(&mut editor);
        let (next, caret, anchor, history) = editor.into_parts();
        self.text_hash = Some(Self::hash(&next));
        self.caret = Some(caret);
        self.anchor = (caret != anchor).then_some(anchor);
        self.history = history;
        *text = next;
        result
    }

    pub(crate) fn insert(&mut self, text: &mut String, value: &str, max_bytes: usize) -> bool {
        self.with_editor(text, false, max_bytes, |editor| editor.insert(value))
    }

    pub(crate) fn insert_chars(&mut self, text: &mut String, value: &str, limit: usize) -> bool {
        let removed = self.selection(text).map_or(0, |r| text[r].chars().count());
        if text.chars().count().saturating_sub(removed) + value.chars().count() > limit {
            return false;
        }
        self.insert(text, value, limit.saturating_mul(4))
    }

    pub(crate) fn apply(
        &mut self,
        text: &mut String,
        command: EditCommand,
        max_bytes: usize,
    ) -> bool {
        self.with_editor(text, false, max_bytes, |editor| editor.apply(command))
    }
}

/// `s` as it may enter a field: line endings normalised and control and direction characters
/// dropped; `None` for a line break in a single-line field.
fn clean(s: &str, multiline: bool) -> Option<String> {
    if multiline {
        return Some(crate::app::form::clean_multiline(s));
    }
    (!s.contains(['\n', '\r'])).then(|| crate::app::form::clean_line(s, usize::MAX))
}

/// The grapheme boundary at or before `at`.
fn floor(text: &str, at: usize) -> usize {
    let at = text.floor_char_boundary(at.min(text.len()));
    if at == text.len() {
        return at;
    }
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(false) {
        cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(at)
    } else {
        at
    }
}

/// The grapheme boundary at or after `at`.
fn ceil(text: &str, at: usize) -> usize {
    let before = floor(text, at);
    if before >= at {
        before
    } else {
        following(text, before)
    }
}

fn previous(text: &str, at: usize) -> usize {
    text[..at]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(i, _)| i)
}

fn following(text: &str, at: usize) -> usize {
    at + text[at..].graphemes(true).next().map_or(0, str::len)
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(|c| c.is_alphanumeric() || c == '_')
}

fn word_left(text: &str, at: usize) -> usize {
    text[..at]
        .split_word_bound_indices()
        .rev()
        .find(|(_, s)| is_word(s))
        .map_or(0, |(i, _)| i)
}

fn word_right(text: &str, at: usize) -> usize {
    text.split_word_bound_indices()
        .find(|(i, s)| i + s.len() > at && is_word(s))
        .map_or(text.len(), |(i, s)| i + s.len())
}

/// The word, run of spaces or punctuation mark at `at`; at a line's end, the one before it.
fn word_range(text: &str, at: usize) -> Range<usize> {
    let line = line_range(text, at);
    let mut last = line.start..line.start;
    for (i, s) in text[line.clone()].split_word_bound_indices() {
        last = line.start + i..line.start + i + s.len();
        if at < last.end {
            break;
        }
    }
    last
}

/// The logical line holding `at`, without its newline.
fn line_range(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

// Part of this is the API an inline composer uses; a form field needs less of it.
#[allow(dead_code)]
impl TextEdit {
    /// An editor holding `text` as it is, the caret at its end. `max_bytes` bounds what may be
    /// typed or pasted into it.
    pub(crate) fn new(text: impl Into<String>, multiline: bool, max_bytes: usize) -> Self {
        let text = text.into();
        let caret = text.len();
        Self {
            text,
            caret,
            anchor: caret,
            multiline,
            max_bytes,
            history: History::default(),
        }
    }

    /// An editor over state a caller kept: the offsets are moved to grapheme boundaries.
    pub(crate) fn resume(
        text: String,
        caret: usize,
        anchor: usize,
        multiline: bool,
        max_bytes: usize,
        history: History,
    ) -> Self {
        let caret = floor(&text, caret);
        let anchor = floor(&text, anchor);
        Self {
            text,
            caret,
            anchor,
            multiline,
            max_bytes,
            history,
        }
    }

    /// The text, caret, anchor and history, for a caller that keeps them.
    pub(crate) fn into_parts(self) -> (String, usize, usize, History) {
        (self.text, self.caret, self.anchor, self.history)
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn caret(&self) -> usize {
        self.caret
    }

    pub(crate) fn anchor(&self) -> usize {
        self.anchor
    }

    pub(crate) fn multiline(&self) -> bool {
        self.multiline
    }

    pub(crate) fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Whether the caret is at the end of a soft-wrapped line (for [`EditLayout`]).
    pub(crate) fn upstream(&self) -> bool {
        self.history.upstream
    }

    pub(crate) fn selection(&self) -> Option<Range<usize>> {
        (self.caret != self.anchor)
            .then(|| self.caret.min(self.anchor)..self.caret.max(self.anchor))
    }

    pub(crate) fn selected_text(&self) -> Option<&str> {
        self.selection().map(|r| &self.text[r])
    }

    /// Replaces the whole text, as a new start: caret at the end, nothing to undo.
    pub(crate) fn set_text(&mut self, text: impl Into<String>) {
        *self = Self::new(text, self.multiline, self.max_bytes);
    }

    /// Whether `s` fits in place of the selection.
    pub(crate) fn fits(&self, s: &str) -> bool {
        let gone = self.selection().map_or(0, |r| r.len());
        (self.text.len() - gone).saturating_add(s.len()) <= self.max_bytes
    }

    /// Types or pastes `s` over the selection. False, with nothing changed, when it does not fit,
    /// is a line break in a single-line field, or there is nothing to do.
    pub(crate) fn insert(&mut self, s: &str) -> bool {
        let Some(s) = clean(s, self.multiline) else {
            return false;
        };
        let range = self.selection().unwrap_or(self.caret..self.caret);
        if (s.is_empty() && range.is_empty()) || !self.fits(&s) {
            return false;
        }
        // Single characters typed one after another are one undo step; a space ends the run.
        let typed =
            range.is_empty() && s.graphemes(true).count() == 1 && !s.contains(char::is_whitespace);
        if !(typed && self.history.run == Some(self.caret)) {
            self.remember();
        }
        self.history.redo.clear();
        self.text.replace_range(range.clone(), &s);
        self.place(range.start + s.len());
        self.history.run = typed.then_some(self.caret);
        true
    }

    /// Applies a command on logical lines, keeping the column over vertical moves.
    pub(crate) fn apply(&mut self, command: EditCommand) -> bool {
        self.run(command, None)
    }

    /// Applies a command with lines and vertical moves as `layout` wraps them.
    pub(crate) fn apply_in(&mut self, command: EditCommand, layout: &EditLayout) -> bool {
        self.run(command, Some(layout))
    }

    /// The caret (and anchor, unless `extend`) goes to `at`, as a click does.
    pub(crate) fn point(&mut self, at: usize, upstream: bool, extend: bool) -> bool {
        let before = (self.caret, self.anchor, self.history.upstream);
        self.caret = floor(&self.text, at);
        if !extend {
            self.anchor = self.caret;
        }
        self.history.upstream = upstream;
        self.history.goal = None;
        self.history.run = None;
        before != (self.caret, self.anchor, self.history.upstream)
    }

    /// Selects the `unit` at `at`, or everything from the unit in `first` to it (a drag after a
    /// double or triple click).
    pub(crate) fn drag(&mut self, at: usize, unit: Unit, first: Range<usize>) -> bool {
        let before = (self.caret, self.anchor);
        let here = self.unit_range(at, unit);
        let first = floor(&self.text, first.start)..floor(&self.text, first.end);
        if at < first.start {
            (self.anchor, self.caret) = (first.end, here.start);
        } else {
            (self.anchor, self.caret) = (first.start, here.end.max(first.end));
        }
        self.history.upstream = false;
        self.history.goal = None;
        self.history.run = None;
        before != (self.caret, self.anchor)
    }

    pub(crate) fn unit_range(&self, at: usize, unit: Unit) -> Range<usize> {
        let at = floor(&self.text, at);
        match unit {
            Unit::Char => at..at,
            Unit::Word => {
                let r = word_range(&self.text, at);
                floor(&self.text, r.start)..ceil(&self.text, r.end)
            }
            // The end stays before a break, also one of two characters.
            Unit::Line => {
                let r = line_range(&self.text, at);
                floor(&self.text, r.start)..floor(&self.text, r.end)
            }
        }
    }

    /// The caret goes to `at`, or past the character that a change of the text made there.
    fn place(&mut self, at: usize) {
        self.caret = ceil(&self.text, at);
        self.anchor = self.caret;
        self.history.goal = None;
        self.history.upstream = false;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn remember(&mut self) {
        let now = self.snapshot();
        let undo = &mut self.history.undo;
        undo.push(now);
        let mut bytes: usize = undo.iter().map(|s| s.text.len()).sum();
        while undo.len() > 1 && (undo.len() > UNDO_STEPS || bytes > UNDO_BYTES) {
            bytes -= undo.remove(0).text.len();
        }
    }

    fn restore(&mut self, undo: bool) -> bool {
        let from = if undo {
            &mut self.history.undo
        } else {
            &mut self.history.redo
        };
        let Some(to) = from.pop() else {
            return false;
        };
        let now = self.snapshot();
        if undo {
            self.history.redo.push(now);
        } else {
            self.history.undo.push(now);
        }
        self.text = to.text;
        self.place(to.caret);
        self.anchor = to.anchor;
        self.history.run = None;
        true
    }

    fn delete(&mut self, range: Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.remember();
        self.history.redo.clear();
        self.history.run = None;
        self.text.replace_range(range.clone(), "");
        self.place(range.start);
        true
    }

    /// Where `motion` takes the caret, between two characters, and the goal and line-end side
    /// it leaves.
    fn target(&self, motion: Motion, layout: Option<&EditLayout>) -> (usize, Option<u32>, bool) {
        use Motion as M;
        let (to, goal, upstream) = self.raw_target(motion, layout);
        let forward = matches!(motion, M::CharRight | M::WordRight | M::DocEnd);
        let snap = if forward { ceil } else { floor };
        (snap(&self.text, to), goal, upstream)
    }

    fn raw_target(
        &self,
        motion: Motion,
        layout: Option<&EditLayout>,
    ) -> (usize, Option<u32>, bool) {
        let at = self.caret;
        let text = self.text.as_str();
        let plain = |to: usize| (to, None, false);
        match motion {
            Motion::CharLeft => plain(previous(text, at)),
            Motion::CharRight => plain(following(text, at)),
            Motion::WordLeft => plain(word_left(text, at)),
            Motion::WordRight => plain(word_right(text, at)),
            Motion::DocStart => plain(0),
            Motion::DocEnd => plain(text.len()),
            Motion::LineStart | Motion::LineEnd => {
                let start = motion == Motion::LineStart;
                match layout {
                    Some(l) => {
                        let line = l.line_of(at, self.history.upstream);
                        let range = l.line_range(line);
                        let to = if start { range.start } else { range.end };
                        (to, None, !start && l.wraps(line))
                    }
                    None => {
                        let range = line_range(text, at);
                        plain(if start { range.start } else { range.end })
                    }
                }
            }
            Motion::LineUp | Motion::LineDown | Motion::PageUp | Motion::PageDown => {
                let up = matches!(motion, Motion::LineUp | Motion::PageUp);
                let page = matches!(motion, Motion::PageUp | Motion::PageDown);
                let rows = match (page, layout) {
                    (false, _) => 1,
                    (true, Some(l)) => l.page_rows,
                    (true, None) => PAGE_ROWS,
                };
                match layout {
                    Some(l) => l.vertical(at, self.history.upstream, self.history.goal, up, rows),
                    None => {
                        let mut line = line_range(text, at);
                        let goal = self.history.goal.unwrap_or_else(|| {
                            u32::try_from(text[line.start..at].graphemes(true).count())
                                .unwrap_or(u32::MAX)
                        });
                        for _ in 0..rows {
                            if up {
                                if line.start == 0 {
                                    return (0, Some(goal), false);
                                }
                                line = line_range(text, line.start - 1);
                            } else {
                                if line.end == text.len() {
                                    return (text.len(), Some(goal), false);
                                }
                                line = line_range(text, line.end + 1);
                            }
                        }
                        let to = text[line.clone()]
                            .grapheme_indices(true)
                            .nth(goal as usize)
                            .map_or(line.end, |(i, _)| line.start + i);
                        (to, Some(goal), false)
                    }
                }
            }
        }
    }

    fn run(&mut self, command: EditCommand, layout: Option<&EditLayout>) -> bool {
        use EditCommand as C;
        let before = (self.caret, self.anchor, self.history.upstream);
        match command {
            C::Move(motion) => {
                let selected = self.selection();
                match (selected, motion) {
                    (Some(r), Motion::CharLeft) => self.place(r.start),
                    (Some(r), Motion::CharRight) => self.place(r.end),
                    _ => {
                        let (to, goal, upstream) = self.target(motion, layout);
                        self.place(to);
                        self.history.goal = goal;
                        self.history.upstream = upstream;
                    }
                }
                self.history.run = None;
            }
            C::Extend(motion) => {
                let (to, goal, upstream) = self.target(motion, layout);
                self.caret = to;
                self.history.goal = goal;
                self.history.upstream = upstream;
                self.history.run = None;
            }
            C::Delete(motion) => {
                if let Some(r) = self.selection() {
                    return self.delete(r);
                }
                let (mut to, ..) = self.target(motion, layout);
                // At the end of a line, deleting to the end takes the break itself.
                if motion == Motion::LineEnd && to == self.caret {
                    to = following(&self.text, self.caret);
                }
                return self.delete(to.min(self.caret)..to.max(self.caret));
            }
            C::Cut => return self.selection().is_some_and(|r| self.delete(r)),
            C::SelectAll => {
                self.anchor = 0;
                self.caret = self.text.len();
                self.history.goal = None;
                self.history.upstream = false;
                self.history.run = None;
            }
            C::SelectWordAt(at) | C::SelectLineAt(at) => {
                let unit = if matches!(command, C::SelectWordAt(_)) {
                    Unit::Word
                } else {
                    Unit::Line
                };
                let r = self.unit_range(at, unit);
                self.place(r.start);
                self.caret = r.end;
                self.history.run = None;
            }
            C::SetCaret(at) => return self.point(at, false, false),
            C::ExtendTo(at) => return self.point(at, false, true),
            C::Undo => return self.restore(true),
            C::Redo => return self.restore(false),
            C::Copy | C::Paste => return false,
        }
        before != (self.caret, self.anchor, self.history.upstream)
    }
}

/// How the text is drawn, for measuring it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Face {
    pub size: f32,
    pub mono: bool,
}

impl Face {
    pub(crate) fn width(self, text: &str) -> f32 {
        if self.mono {
            // The terminal face: one advance per character, two cells for wide scripts and
            // emoji, none for combining marks and joiners.
            text.chars()
                .map(|c| match c {
                    '\u{300}'..='\u{36f}' | '\u{200c}'..='\u{200d}' | '\u{fe00}'..='\u{fe0f}' => {
                        0.0
                    }
                    c if c < '\u{2e80}' => self.size * 0.6,
                    _ => self.size * 1.2,
                })
                .sum()
        } else {
            text_measure::width(text, self.size, text_measure::W::Regular)
                .unwrap_or_else(|| text_measure::estimate(text, self.size))
        }
    }
}

/// Text broken into visual lines, in content coordinates: (0, 0) is the start of the first line.
#[derive(Clone, Debug)]
pub(crate) struct EditLayout {
    text: String,
    lines: Vec<Range<usize>>,
    pub(crate) line_height: f32,
    face: Face,
    exact_geometry: bool,
    offset: usize,
    /// Lines a page key moves; the caller sets the rows it shows.
    pub(crate) page_rows: usize,
}

/// Where [`EditLayout::draw`] draws.
pub(crate) struct Draw {
    /// The text area: its left edge and first row's top.
    pub rect: UiRect,
    /// Nothing is drawn outside this.
    pub clip: UiRect,
    pub first: usize,
    pub rows: usize,
    pub scroll_x: f32,
    pub selection: Option<Range<usize>>,
    /// The caret's byte and line-end side; `None` for no caret.
    pub caret: Option<(usize, bool)>,
    pub color: UiColor,
    pub wash: UiColor,
    pub compact_selection: bool,
}

// Part of this is the API an inline composer uses; a form field needs less of it.
#[allow(dead_code)]
impl EditLayout {
    /// `text` wrapped to `width` points (`None`: broken at newlines only).
    pub(crate) fn new(text: &str, width: Option<f32>, line_height: f32, face: Face) -> Self {
        let mut lines = Vec::new();
        let mut start = 0;
        for logical in text.split('\n') {
            match width {
                Some(width) => wrap(logical, start, width.max(1.0), face, &mut lines),
                None => lines.push(start..start + logical.len()),
            }
            start += logical.len() + 1;
        }
        Self {
            text: text.to_owned(),
            lines,
            line_height,
            face,
            exact_geometry: false,
            offset: 0,
            page_rows: PAGE_ROWS,
        }
    }

    pub(super) fn field_line(
        text: &str,
        caret: Option<usize>,
        line_height: f32,
        face: Face,
    ) -> Self {
        let slice = layout_slice(text, caret.unwrap_or(0));
        let offset = slice.start;
        let mut layout = Self::new(&text[slice], None, line_height, face);
        layout.exact_geometry = true;
        layout.offset = offset;
        for line in &mut layout.lines {
            line.start += offset;
            line.end += offset;
        }
        layout
    }

    pub(super) fn field_scroll(
        &self,
        scroll: &Cell<f32>,
        start: &Cell<usize>,
        caret: usize,
        width: f32,
    ) -> f32 {
        let previous = if start.get() == self.offset {
            scroll.get()
        } else {
            // Re-anchor the horizontal scroll when the slice's origin moves.
            (self.x_of(0, caret) - width * 0.8).max(0.0)
        };
        let next = self.scroll_x(previous, caret, width);
        scroll.set(next);
        start.set(self.offset);
        next
    }

    fn line_text(&self, r: Range<usize>) -> &str {
        &self.text[r.start - self.offset..r.end - self.offset]
    }

    pub(crate) fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub(crate) fn line_range(&self, line: usize) -> Range<usize> {
        self.lines[line.min(self.lines.len() - 1)].clone()
    }

    pub(crate) fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }

    /// Whether `line` continues on the next one without a newline.
    fn wraps(&self, line: usize) -> bool {
        self.lines
            .get(line + 1)
            .is_some_and(|next| next.start == self.lines[line].end)
    }

    /// The visual line the caret at `at` is on.
    pub(crate) fn line_of(&self, at: usize, upstream: bool) -> usize {
        let line = self.lines.partition_point(|l| l.start <= at).max(1) - 1;
        if upstream && line > 0 && self.lines[line].start == at && self.lines[line - 1].end == at {
            line - 1
        } else {
            line
        }
    }

    pub(crate) fn x_of(&self, line: usize, at: usize) -> f32 {
        let r = self.line_range(line);
        let at = at.clamp(r.start, r.end) - r.start;
        let text = self.line_text(r);
        if self.exact_geometry
            && let Some(x) =
                text_measure::editor_line(text, self.face.size, self.face.mono, |buffer, scale| {
                    buffer
                        .cursor_position(&cosmic_text::Cursor::new(0, at))
                        .map(|(x, _)| x / scale)
                })
                .flatten()
        {
            return x;
        }
        self.face.width(&text[..at])
    }

    pub(crate) fn line_width(&self, line: usize) -> f32 {
        let text = self.line_text(self.line_range(line));
        if self.exact_geometry
            && let Some(width) =
                text_measure::editor_line(text, self.face.size, self.face.mono, |buffer, scale| {
                    buffer
                        .layout_runs()
                        .next()
                        .map_or(0.0, |run| run.line_w / scale)
                })
        {
            return width;
        }
        self.face.width(text)
    }

    /// The byte of `line` nearest `x`, and whether it is that line's soft-wrapped end.
    fn byte_in(&self, line: usize, x: f32) -> (usize, bool) {
        let r = self.line_range(line);
        let text = self.line_text(r.clone());
        if (self.exact_geometry || !self.face.mono)
            && let Some(byte) =
                text_measure::editor_line(text, self.face.size, self.face.mono, |buffer, scale| {
                    buffer
                        .hit(x * scale, 0.0)
                        .map_or(text.len(), |cursor| cursor.index)
                })
        {
            return (r.start + byte, byte == text.len() && self.wraps(line));
        }
        let mut left = 0.0;
        for (i, g) in text.grapheme_indices(true) {
            let advance = if self.face.mono {
                self.face.width(g)
            } else {
                text_measure::estimate(g, self.face.size)
            };
            let right = left + advance;
            if x < (left + right) * 0.5 {
                return (r.start + i, false);
            }
            left = right;
        }
        (r.end, self.wraps(line))
    }

    /// The byte at a point of the content: between graphemes by their middles, the line's end past
    /// it, the start of the text above the first line and its end below the last.
    pub(crate) fn byte_at(&self, x: f32, y: f32) -> (usize, bool) {
        if y < 0.0 {
            return (self.offset, false);
        }
        let line = (y / self.line_height) as usize;
        if line >= self.lines.len() {
            return (self.offset + self.text.len(), false);
        }
        self.byte_in(line, x)
    }

    fn vertical(
        &self,
        at: usize,
        upstream: bool,
        goal: Option<u32>,
        up: bool,
        rows: usize,
    ) -> (usize, Option<u32>, bool) {
        let line = self.line_of(at, upstream);
        let goal = goal.map_or_else(|| self.x_of(line, at), f32::from_bits);
        let keep = Some(goal.to_bits());
        if up && line == 0 {
            return (self.offset, keep, false);
        }
        if !up && line + 1 == self.lines.len() {
            return (self.offset + self.text.len(), keep, false);
        }
        let to = if up {
            line.saturating_sub(rows)
        } else {
            (line + rows).min(self.lines.len() - 1)
        };
        let (byte, end) = self.byte_in(to, goal);
        (byte, keep, end)
    }

    /// The caret, one point wide.
    pub(crate) fn caret_rect(&self, at: usize, upstream: bool) -> UiRect {
        let line = self.line_of(at, upstream);
        [
            self.x_of(line, at),
            line as f32 * self.line_height,
            1.0,
            self.line_height,
        ]
    }

    /// The drawn caret and IME anchor share the trailing gap at the end of a field.
    pub(super) fn field_caret_rect(&self, at: usize) -> UiRect {
        let mut rect = self.caret_rect(at, false);
        let line = self.line_of(at, false);
        if at == self.line_range(line).end {
            rect[0] += super::tokens::field_caret_gap(rect[0], self.line_width(line));
        }
        rect
    }

    /// Rectangles for the visual spans `range` touches; a selected line break shows as a short tail.
    pub(crate) fn selection_rects(&self, range: Range<usize>) -> Vec<UiRect> {
        let mut out = Vec::new();
        if range.is_empty() {
            return out;
        }
        for (i, line) in self.lines.iter().enumerate() {
            if range.start > line.end || range.end <= line.start {
                continue;
            }
            let y = i as f32 * self.line_height;
            if self.exact_geometry
                && let Some(()) = text_measure::editor_line(
                    self.line_text(line.clone()),
                    self.face.size,
                    self.face.mono,
                    |buffer, scale| {
                        if let Some(run) = buffer.layout_runs().next() {
                            let cursor = |at: usize| {
                                cosmic_text::Cursor::new(
                                    0,
                                    at.clamp(line.start, line.end) - line.start,
                                )
                            };
                            out.extend(
                                run.highlight(cursor(range.start), cursor(range.end)).map(
                                    |(x, width)| [x / scale, y, width / scale, self.line_height],
                                ),
                            );
                        }
                    },
                )
            {
                continue;
            }
            let x = self.x_of(i, range.start);
            let breaks = !self.exact_geometry && range.end > line.end && !self.wraps(i);
            let right = self.x_of(i, range.end) + if breaks { 4.0 } else { 0.0 };
            if right > x {
                out.push([x, y, right - x, self.line_height]);
            }
        }
        out
    }

    /// The first line to show of `rows`, moved from `first` only as far as `line` needs.
    pub(crate) fn first_visible(&self, first: usize, line: usize, rows: usize) -> usize {
        let rows = rows.max(1);
        let first = first.min(line);
        let first = first.max((line + 1).saturating_sub(rows));
        first.min(self.lines.len().saturating_sub(rows))
    }

    /// The horizontal scroll of one line, moved from `scroll` only as far as the caret needs.
    pub(crate) fn scroll_x(&self, scroll: f32, at: usize, view: f32) -> f32 {
        let line = self.line_of(at, false);
        let caret = self.x_of(line, at);
        // Room for the caret drawn after the last character.
        let room = (view - 4.0).max(1.0);
        let most = (self.line_width(line) - room).max(0.0);
        scroll.min(caret).max(caret - room).clamp(0.0, most)
    }

    /// Draws the selection wash, the visible lines and the caret.
    pub(crate) fn draw(&self, scene: &mut UiScene, d: &Draw) {
        let [x, y, w, _] = d.rect;
        let end = (d.first + d.rows).min(self.lines.len());
        if let Some(range) = d.selection.clone() {
            for [sx, sy, sw, sh] in self.selection_rects(range) {
                let line = (sy / self.line_height).round() as usize;
                if line < d.first || line >= end {
                    continue;
                }
                let left = (x + sx - d.scroll_x).max(x);
                let right = (x + sx + sw - d.scroll_x).min(x + w);
                if right > left {
                    let top = y + sy - d.first as f32 * self.line_height;
                    let (inset, height, radius) = if d.compact_selection {
                        let height = (self.face.size + 4.0).min((sh - 2.0).max(0.0));
                        ((sh - height) * 0.5, height, 3.0)
                    } else {
                        (0.0, sh, 0.0)
                    };
                    scene.shape(UiShape {
                        rect: [left, top + inset, right - left, height],
                        fill: d.wash,
                        radii: [radius; 4],
                        ..Default::default()
                    });
                }
            }
        }
        let caret = d.caret.map(|(at, up)| (self.line_of(at, up), at));
        for line in d.first..end {
            let r = self.line_range(line);
            let here = caret.filter(|(l, _)| *l == line);
            let wide = (w + d.scroll_x).max(self.line_width(line) + 8.0);
            let top = y + (line - d.first) as f32 * self.line_height;
            if r.is_empty() && here.is_none() {
                continue;
            }
            scene.text(UiText {
                rect: [x - d.scroll_x, top, wide, self.line_height],
                text: self.line_text(r.clone()).to_owned(),
                color: d.color,
                size: self.face.size,
                mono: self.face.mono,
                caret: here.is_some(),
                caret_index: here.map(|(_, at)| at.clamp(r.start, r.end) - r.start),
                clip: Some(d.clip),
                ..Default::default()
            });
        }
    }
}

/// Keep nearby glyphs and their source offset, within the renderer's shaping budget. Anchoring
/// the slice to byte buckets keeps its origin stable across ordinary caret movement.
fn layout_slice(text: &str, caret: usize) -> std::ops::Range<usize> {
    use unicode_segmentation::GraphemeCursor;

    const STEP: usize = 512;
    let bucket = caret / STEP * STEP;
    let start = text.ceil_char_boundary(bucket.saturating_sub(STEP));
    let end = text.floor_char_boundary((bucket + 2 * STEP).min(text.len()));
    let mut left = GraphemeCursor::new(start, text.len(), true);
    let mut right = GraphemeCursor::new(end, text.len(), true);
    // Prefer whole graphemes at the edges. A pathological cluster spanning the caret cannot fit
    // the shaping budget, so retain its visible, UTF-8-aligned portion.
    let start = if left.is_boundary(text, 0) == Ok(false) {
        left.next_boundary(text, 0)
            .ok()
            .flatten()
            .filter(|&i| i <= caret)
            .unwrap_or(start)
    } else {
        start
    };
    let end = if right.is_boundary(text, 0) == Ok(false) {
        right
            .prev_boundary(text, 0)
            .ok()
            .flatten()
            .filter(|&i| i >= caret)
            .unwrap_or(end)
    } else {
        end
    };
    start..end
}

/// Breaks one logical line starting at byte `offset` into visual lines no wider than `width`:
/// between words, else inside a word too long for a line. Spaces stay with the word before them.
fn wrap(line: &str, offset: usize, width: f32, face: Face, out: &mut Vec<Range<usize>>) {
    let mut start = 0;
    let mut used = 0.0;
    for (at, word) in line.split_word_bound_indices() {
        let space = word.chars().all(char::is_whitespace);
        let wide = face.width(word);
        if !space && used > 0.0 && used + wide > width {
            out.push(offset + start..offset + at);
            start = at;
            used = 0.0;
        }
        if !space && used + wide > width {
            for (i, g) in word.grapheme_indices(true) {
                let gw = face.width(g);
                if used > 0.0 && used + gw > width {
                    out.push(offset + start..offset + at + i);
                    start = at + i;
                    used = 0.0;
                }
                used += gw;
            }
        } else {
            used += wide;
        }
    }
    out.push(offset + start..offset + line.len());
}

#[cfg(test)]
#[path = "text_edit/tests.rs"]
mod tests;
