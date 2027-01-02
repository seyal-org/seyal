//! Open Output: the whole output of one finished command in a read-only view over the pane
//! area, with scrolling, selection, find and copy. The terminal behind it does not change and no
//! key reaches the shell while the view is up.
//!
//! The text is read once, off the window thread, by the same read Copy Output uses
//! (`command_results::read_all`), so the rules for prompts, colours and joined lines, and the
//! words about a lost beginning, are the same. It is a snapshot: a command that runs again or a
//! pane that closes leaves the view as it is. Every character is drawn as text; nothing is
//! interpreted (`output_doc`).
//!
//! The model (`output_doc`) and the drawing (`output_view_draw`) need only a rectangle; where the
//! view lives is decided by the few `Overlay::OutputView` lines in `cx/mod.rs`.

use super::command_results::{Copied, Item, Part, copied_notice, read_all, time_text};
use super::field_editor::LineKey;
use super::output_doc::{Doc, Hit, Pos, Seg};
use super::text_edit::TextEditState;
use super::*;
use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use winit::event::MouseScrollDelta;

pub(super) const A11Y_OUTPUT: u64 = 0x7805_0000;
pub(super) const A11Y_CLOSE: u64 = A11Y_OUTPUT + 1;
pub(super) const A11Y_COPY: u64 = A11Y_OUTPUT + 2;
pub(super) const A11Y_FIND: u64 = A11Y_OUTPUT + 3;
pub(super) const A11Y_HEADER: u64 = A11Y_OUTPUT + 4;
pub(super) const A11Y_LINE: u64 = A11Y_OUTPUT + 0x10;

pub(super) fn owns(id: u64) -> bool {
    (A11Y_OUTPUT..A11Y_OUTPUT + 0x1000).contains(&id)
}

/// What the view shows for the text.
pub(super) enum Body {
    Loading,
    Failed(String),
    Ready(Doc),
}

/// The answer of the reading worker.
struct Loaded {
    text: Result<Copied, String>,
    command: Option<String>,
}

pub(super) struct Find {
    pub text: String,
    pub edit: TextEditState,
    pub hits: Vec<Hit>,
    pub at: usize,
}

impl Drop for OutputView {
    /// Closing never waits for a slow read: the worker is let go on a thread of its own.
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = std::thread::Builder::new()
                .name("window-output-stop".into())
                .spawn(move || drop(worker));
        }
    }
}

impl Find {
    fn new() -> Self {
        Self {
            text: String::new(),
            edit: TextEditState::default(),
            hits: Vec::new(),
            at: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Text,
    Bar,
}

/// The rows the text is wrapped to, for one width.
#[derive(Default)]
pub(super) struct Fit {
    pub cols: usize,
    pub rows: usize,
    pub segs: Vec<Seg>,
}

pub(super) struct OutputView {
    pub command: String,
    /// "Finished in 0.9 s" or "Failed, exit 2, in 3 s".
    pub result: String,
    pub lines: usize,
    pub beginning_gone: bool,
    pub body: Body,
    pub fit: RefCell<Fit>,
    pub top: Cell<usize>,
    pub sel: Option<(Pos, Pos)>,
    drag: Option<Drag>,
    /// A part of a row the trackpad has moved and not yet made a whole row.
    wheel: Cell<f32>,
    pub find: Option<Find>,
    inbox: Arc<Mutex<Option<Loaded>>>,
    pub(super) worker: Option<dispatch::Dispatch>,
}

/// Where the parts of the view sit in a rectangle. Everything is derived from `rect`, the size of
/// a character cell and the text size, so the view does not care where it is shown.
#[derive(Clone, Copy)]
pub(super) struct Geo {
    pub rect: Rect,
    pub header: Rect,
    pub close: Rect,
    pub copy: Rect,
    pub find_button: Rect,
    pub find_bar: Option<Rect>,
    pub body: Rect,
    pub bar: Rect,
    pub cw: f32,
    pub ch: f32,
    pub size: f32,
    pub cols: usize,
    pub rows: usize,
}

const PAD: f32 = 12.0;
const BAR: f32 = 10.0;
const FIND_H: f32 = 34.0;

pub(super) fn geo(
    rect: Rect,
    cell: (f32, f32),
    size: f32,
    find: bool,
    notice: bool,
    compact: bool,
) -> Geo {
    let (cw, ch) = (cell.0.max(1.0), cell.1.max(1.0));
    let head_h = if notice { 88.0 } else { 52.0 };
    let buttons_w: f32 = if compact { 242.0 } else { 290.0 };
    let by = rect[1] + 14.0;
    let close = [rect[0] + rect[2] - PAD - 64.0, by, 64.0, 26.0];
    let copy = [close[0] - 6.0 - 128.0, by, 128.0, 26.0];
    let find_w = if compact { 26.0 } else { 64.0 };
    let find_button = [copy[0] - 6.0 - find_w, by, find_w, 26.0];
    let header = [
        rect[0] + PAD,
        rect[1],
        (rect[2] - 2.0 * PAD - buttons_w).max(0.0),
        head_h,
    ];
    let mut top = rect[1] + head_h + 6.0;
    let find_bar = find.then(|| {
        let r = [rect[0] + PAD, top, (rect[2] - 2.0 * PAD).max(0.0), FIND_H];
        top += FIND_H + 6.0;
        r
    });
    let body = [
        rect[0] + PAD,
        top,
        (rect[2] - 2.0 * PAD - BAR).max(0.0),
        (rect[1] + rect[3] - top - PAD).max(0.0),
    ];
    let bar = [body[0] + body[2] + 2.0, body[1], BAR - 2.0, body[3]];
    Geo {
        rect,
        header,
        close,
        copy,
        find_button,
        find_bar,
        body,
        bar,
        cw,
        ch,
        size,
        cols: ((body[2] / cw).floor() as usize).max(1),
        rows: ((body[3] / ch).floor() as usize).max(1),
    }
}

impl OutputView {
    pub(super) fn new(item: &Item) -> Self {
        let took = time_text(item.elapsed_ms, 0);
        let result = if item.exit == 0 {
            format!("Finished in {took}")
        } else {
            format!("Failed, exit {}, in {took}", item.exit)
        };
        Self {
            command: String::new(),
            result,
            lines: item.output_lines,
            beginning_gone: false,
            body: Body::Loading,
            fit: RefCell::default(),
            top: Cell::new(0),
            sel: None,
            drag: None,
            wheel: Cell::new(0.0),
            find: None,
            inbox: Arc::default(),
            worker: None,
        }
    }

    pub(super) fn doc(&self) -> Option<&Doc> {
        match &self.body {
            Body::Ready(doc) => Some(doc),
            _ => None,
        }
    }

    /// Wraps for `cols` (keeping the row at the top) and keeps the top row inside the text.
    pub(super) fn refit(&self, cols: usize, rows: usize) {
        let Some(doc) = self.doc() else { return };
        let mut fit = self.fit.borrow_mut();
        if fit.cols != cols || (fit.segs.is_empty() && doc.line_count() > 0) {
            let anchor = fit.segs.get(self.top.get()).map(|s| Pos {
                line: s.line,
                byte: s.from,
            });
            fit.segs = doc.layout(cols);
            fit.cols = cols;
            if let Some(anchor) = anchor {
                self.top.set(Doc::row_of(&fit.segs, anchor));
            }
        }
        fit.rows = rows;
        let most = fit.segs.len().saturating_sub(rows);
        if self.top.get() > most {
            self.top.set(most);
        }
    }

    fn most(&self) -> usize {
        let fit = self.fit.borrow();
        fit.segs.len().saturating_sub(fit.rows)
    }

    pub(super) fn scroll_to(&self, row: usize) {
        self.top.set(row.min(self.most()));
    }

    pub(super) fn scroll_by(&self, delta: isize) {
        self.scroll_to(self.top.get().saturating_add_signed(delta));
    }

    /// The position under `p`, clamped into the text.
    fn pos_at(&self, geo: &Geo, p: Point) -> Option<Pos> {
        let doc = self.doc()?;
        let fit = self.fit.borrow();
        let last = fit.segs.len().checked_sub(1)?;
        let row = ((p[1] - geo.body[1]) / geo.ch).floor();
        let row = if row < 0.0 {
            self.top.get().saturating_sub(1)
        } else {
            (self.top.get() + row as usize).min(last)
        };
        let col = ((p[0] - geo.body[0]) / geo.cw).max(0.0) as usize;
        let seg = fit.segs[row.min(last)];
        Some(doc.pos_at(seg, col + doc.lead(seg)))
    }

    fn set_top_from_bar(&self, geo: &Geo, y: f32) {
        let fit = self.fit.borrow();
        let total = fit.segs.len();
        let rows = fit.rows;
        drop(fit);
        if total <= rows || geo.bar[3] <= 0.0 {
            return;
        }
        let at = ((y - geo.bar[1]) / geo.bar[3]).clamp(0.0, 1.0);
        self.scroll_to((at * (total - rows) as f32).round() as usize);
    }

    /// Whether anything is selected, without building the text.
    pub(super) fn has_selection(&self) -> bool {
        self.sel.is_some_and(|(a, b)| a != b)
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let (a, b) = self.sel?;
        let text = self.doc()?.slice(a, b);
        (!text.is_empty()).then_some(text)
    }

    pub(super) fn select_all(&mut self) {
        if let Some(doc) = self.doc()
            && doc.line_count() > 0
        {
            self.sel = Some((Pos::default(), doc.end()));
        }
    }

    /// The query changed: find again and show the first hit at or after the top of the view.
    pub(super) fn refind(&mut self) {
        let Some(find) = &mut self.find else { return };
        let Some(Body::Ready(doc)) = Some(&self.body) else {
            return;
        };
        find.hits = doc.find(&find.text);
        find.at = 0;
        if find.hits.is_empty() {
            return;
        }
        let fit = self.fit.borrow();
        let top = fit.segs.get(self.top.get()).map_or(0, |s| s.line);
        drop(fit);
        find.at = find
            .hits
            .iter()
            .position(|h| h.line >= top)
            .unwrap_or_default();
        let hit = find.hits[find.at];
        self.show_hit(hit);
    }

    /// The next (or, with `back`, previous) hit, round the end.
    pub(super) fn step(&mut self, back: bool) {
        let Some(find) = &mut self.find else { return };
        if find.hits.is_empty() {
            return;
        }
        let n = find.hits.len();
        find.at = if back {
            (find.at + n - 1) % n
        } else {
            (find.at + 1) % n
        };
        let hit = find.hits[find.at];
        self.show_hit(hit);
    }

    fn show_hit(&self, hit: Hit) {
        let fit = self.fit.borrow();
        let row = Doc::row_of(
            &fit.segs,
            Pos {
                line: hit.line,
                byte: hit.from,
            },
        );
        let rows = fit.rows;
        drop(fit);
        // Already in view: leave the view where it is.
        let top = self.top.get();
        if row < top || row >= top + rows.max(1) {
            self.scroll_to(row.saturating_sub(rows / 2));
        }
    }

    /// "3 of 12", "No matches", "5000+ matches".
    pub(super) fn find_status(&self) -> String {
        let Some(find) = &self.find else {
            return String::new();
        };
        if find.text.is_empty() {
            return String::new();
        }
        match find.hits.len() {
            0 => "No matches".to_owned(),
            n if n >= super::output_doc::MAX_HITS => format!("{} of {n}+", find.at + 1),
            n => format!("{} of {n}", find.at + 1),
        }
    }
}

impl App {
    fn logical_cell(&self) -> (f32, f32) {
        (self.cell.0 / self.scale, self.cell.1 / self.scale)
    }

    pub(super) fn output_rect(&self) -> Rect {
        let [_, _, w, h] = self.geometry().viewport;
        super::cx::view_rect(self, w, h)
    }

    pub(super) fn output_geo(&self, view: &OutputView) -> Geo {
        let rect = self.output_rect();
        geo(
            rect,
            self.logical_cell(),
            self.font_size,
            view.find.is_some(),
            view.beginning_gone,
            rect[2] < 560.0,
        )
    }

    /// Opens the view for a command: the text is read on a worker and shows when it arrives.
    pub(super) fn open_output(&mut self, session: &str, item: &Item) {
        let mut view = OutputView::new(item);
        view.worker = dispatch::Dispatch::start(self.rt.clone(), "window-output");
        let (inbox, proxy) = (view.inbox.clone(), self.proxy.clone());
        let (session, id) = (session.to_owned(), item.id);
        let sent = view.worker.as_ref().is_some_and(|w| {
            w.submit(move |worker| {
                let mut call = |m: &str, p: Value| worker.call(m, p);
                let text =
                    read_all(&mut call, &session, Some(id), Part::Output).map_err(|e| e.message);
                let command = read_all(&mut call, &session, Some(id), Part::Command)
                    .ok()
                    .and_then(|c| {
                        c.text
                            .lines()
                            .next()
                            .map(|l| super::panels::plain(l.trim(), 200))
                    })
                    .filter(|l| !l.is_empty());
                if let Ok(mut inbox) = inbox.lock() {
                    *inbox = Some(Loaded { text, command });
                }
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::CommandsReady);
                }
            })
        });
        if !sent {
            view.body = Body::Failed("The output could not be read".to_owned());
        }
        self.commands.menu = None;
        self.commands.output = Some(view);
        self.set_overlay(Overlay::OutputView);
        self.announce("Output view open. Press Escape to close".to_owned());
        self.force_dirty = true;
    }

    /// The command a menu opened on `pane` means: the one under the pointer, else the chosen
    /// one, else the newest the window holds. Taken when the menu opens, not when it is pressed.
    pub(super) fn output_pick(&mut self, pane: &str) -> Option<(String, u64)> {
        if let Some(target) = self.command_under_pointer()
            && target.view.pane == pane
        {
            return Some((target.view.session.clone(), target.item.id));
        }
        let session = self.views.iter().find(|v| v.pane == pane)?.session.clone();
        if let Some((s, id)) = self.commands.chosen.clone()
            && s == session
        {
            return Some((s, id));
        }
        let (_, items) = self.commands.cache.get(&session)?;
        items.first().map(|i| (session.clone(), i.id))
    }

    /// Opens one command by id, or says it is no longer kept.
    pub(super) fn open_command(&mut self, session: &str, id: u64) {
        match self.command_item_of(session, id) {
            Some(item) => self.open_output(session, &item),
            None => self.confirm("That command is no longer kept, so its output cannot be opened"),
        }
    }

    /// One finished command of `session` by id, from the list Core keeps.
    pub(super) fn command_item_of(&mut self, session: &str, id: u64) -> Option<Item> {
        let (screen, _) = self.rt.screen(session)?;
        self.command_items_now(session, &screen)
            .into_iter()
            .find(|i| i.id == id)
    }

    /// Whether the focused pane has a finished command to open, from the list the window already
    /// holds (no call): what the menu bar, the right-click menu and the palette say.
    pub(super) fn output_available(&self) -> bool {
        self.active_session()
            .is_some_and(|session| self.output_in(session))
    }

    /// The same for the pane that was right-clicked.
    pub(super) fn output_available_in_pane(&self, pane: &str) -> bool {
        self.views
            .iter()
            .find(|v| v.pane == pane)
            .is_some_and(|v| self.output_in(&v.session))
    }

    fn output_in(&self, session: &str) -> bool {
        self.commands
            .cache
            .get(session)
            .is_some_and(|(_, items)| !items.is_empty())
    }

    /// The menu bar's, the right-click menu's and the palette's Open Command Output: the chosen or last finished command of the pane.
    pub(super) fn open_chosen_output(&mut self) {
        let item = self.command_for_keys().and_then(|(session, id)| {
            let item = self.command_item_of(&session, id)?;
            Some((session, item))
        });
        match item {
            Some((session, item)) => self.open_output(&session, &item),
            None => {
                self.confirm("No command here reported its result, so there is no output to open")
            }
        }
    }

    /// Takes the worker's answer into the view.
    pub(super) fn output_take_reply(&mut self) {
        let Some(view) = self.commands.output.as_mut() else {
            return;
        };
        let Some(loaded) = view.inbox.lock().ok().and_then(|mut i| i.take()) else {
            return;
        };
        view.command = loaded.command.unwrap_or_default();
        match loaded.text {
            Ok(copied) => {
                view.lines = copied.lines;
                view.beginning_gone = copied.beginning_gone;
                view.body = Body::Ready(Doc::new(&copied.text));
            }
            Err(_) => {
                view.body =
                    Body::Failed("That command\u{2019}s output is no longer kept".to_owned());
            }
        }
        if let Some(worker) = view.worker.take() {
            let _ = std::thread::Builder::new()
                .name("window-output-stop".into())
                .spawn(move || drop(worker));
        }
        self.force_dirty = true;
    }

    pub(super) fn output_close(&mut self) {
        self.commands.output = None;
        self.set_overlay(Overlay::None);
        self.force_dirty = true;
    }

    fn output_fit(&self, view: &OutputView) -> Geo {
        let geo = self.output_geo(view);
        view.refit(geo.cols, geo.rows);
        geo
    }

    /// Copies everything with `all`, else the selection (and says so when nothing is selected).
    pub(super) fn output_copy(&mut self, all: bool) {
        let Some(view) = self.commands.output.as_ref() else {
            return;
        };
        let Some(doc) = view.doc() else {
            return;
        };
        let (text, what) = match (all, view.selected_text()) {
            (false, Some(t)) => (t, "Selection"),
            (false, None) => {
                self.confirm("Nothing is selected. Copy All copies the whole output");
                return;
            }
            (true, _) => (doc.all(), "Output"),
        };
        let copied = Copied {
            lines: text.split('\n').count(),
            beginning_gone: all && view.beginning_gone,
            command: None,
            text,
        };
        let notice = copied_notice(what, &copied);
        if self.copy_text(&mut crate::clipboard::RealClipboard, what, &copied.text) {
            self.confirm(notice);
        }
    }

    /// A key while the view is up. True: it was the view's (every key is).
    pub(super) fn output_view_key(&mut self, key: &WinitKey, text: Option<&str>) -> bool {
        let Some(mut view) = self.commands.output.take() else {
            self.set_overlay(Overlay::None);
            return true;
        };
        let geo = self.output_fit(&view);
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        let shift = self.modifiers.shift_key();
        let mut close = false;
        let mut copy = None;
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                if view.find.is_some() {
                    view.find = None;
                } else {
                    close = true;
                }
            }
            WinitKey::Character(c) if primary => match c.to_lowercase().as_str() {
                "f" => {
                    if view.find.is_none() {
                        view.find = Some(Find::new());
                    }
                }
                "g" => view.step(shift),
                "a" => view.select_all(),
                "c" => copy = Some(false),
                "w" => close = true,
                _ => {}
            },
            WinitKey::Named(NamedKey::Enter) if view.find.is_some() => view.step(shift),
            WinitKey::Named(NamedKey::ArrowUp) => view.scroll_by(-1),
            WinitKey::Named(NamedKey::ArrowDown) => view.scroll_by(1),
            WinitKey::Named(NamedKey::PageUp) => view.scroll_by(-(geo.rows as isize - 1).max(1)),
            WinitKey::Named(NamedKey::PageDown) => view.scroll_by((geo.rows as isize - 1).max(1)),
            WinitKey::Named(NamedKey::Home) => view.scroll_to(0),
            WinitKey::Named(NamedKey::End) => view.scroll_to(usize::MAX),
            _ if view.find.is_some() && !primary => self.output_find_edit(&mut view, key, text),
            _ => {}
        }
        if !close {
            self.commands.output = Some(view);
        }
        if close {
            self.output_close();
        }
        if let Some(all) = copy {
            self.output_copy(all);
        }
        self.force_dirty = true;
        true
    }

    /// Editing keys of the find field, through the shared line editor.
    fn output_find_edit(&mut self, view: &mut OutputView, key: &WinitKey, typed: Option<&str>) {
        let Some(find) = view.find.as_mut() else {
            return;
        };
        let selected = super::field_editor::Line {
            text: &find.text,
            edit: &find.edit,
            preedit: Some(&self.preedit),
        }
        .selected();
        let changed = if let Some(edit) = self.line_key(key, selected) {
            match edit {
                LineKey::Paste(text) => self.output_find_insert(view, &text),
                LineKey::Edit(command) => view.find.as_mut().is_some_and(|find| {
                    find.edit
                        .with_editor(&mut find.text, false, super::cx::HOLD_MAX, |field| {
                            let before = field.text().to_owned();
                            field.apply(command);
                            field.text() != before
                        })
                }),
                LineKey::Consumed => false,
            }
        } else if !self.modifiers.control_key()
            && !self.modifiers.super_key()
            && let Some(text) = match key {
                WinitKey::Character(text) => Some(typed.unwrap_or(text.as_str())),
                WinitKey::Named(NamedKey::Space) => Some(" "),
                _ => None,
            }
        {
            self.output_find_insert(view, text)
        } else {
            false
        };
        if changed {
            view.refind();
        }
    }

    fn output_find_insert(&mut self, view: &mut OutputView, text: &str) -> bool {
        let Some(line) = self.field_text(text).filter(|l| !l.is_empty()) else {
            return false;
        };
        let Some(find) = view.find.as_mut() else {
            return false;
        };
        find.edit.insert(&mut find.text, &line, super::cx::HOLD_MAX)
    }

    /// Typed or pasted text (an input method's commit) goes to the find field, if it is open.
    pub(super) fn output_view_text(&mut self, text: &str) {
        let Some(mut view) = self.commands.output.take() else {
            return;
        };
        if view.find.is_some() && self.output_find_insert(&mut view, text) {
            view.refind();
        }
        self.commands.output = Some(view);
        self.force_dirty = true;
    }

    /// A press while the view is up. False when it is outside the view (the sidebar, the title
    /// bar), which closes it and goes on as usual.
    pub(super) fn output_view_press(&mut self) -> bool {
        let point = self.logical_pointer();
        let Some(mut view) = self.commands.output.take() else {
            return false;
        };
        let geo = self.output_fit(&view);
        if !contains(geo.rect, point) {
            self.output_close();
            return false;
        }
        let mut close = false;
        let mut copy = None;
        if contains(geo.close, point) {
            close = true;
        } else if contains(geo.copy, point) {
            copy = Some(!view.has_selection());
        } else if contains(geo.find_button, point) {
            if view.find.is_none() {
                view.find = Some(Find::new());
            } else {
                view.find = None;
            }
        } else if contains(geo.bar, point) {
            view.drag = Some(Drag::Bar);
            view.set_top_from_bar(&geo, point[1]);
        } else if contains(geo.body, point) {
            let pos = view.pos_at(&geo, point);
            view.sel = pos.map(|p| (p, p));
            view.drag = pos.map(|_| Drag::Text);
        }
        if !close {
            self.commands.output = Some(view);
        }
        if close {
            self.output_close();
        }
        if let Some(all) = copy {
            self.output_copy(all);
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// The pointer moved: a drag goes on, a cursor shows.
    pub(super) fn output_view_hover(&mut self) {
        let point = self.logical_pointer();
        let Some(mut view) = self.commands.output.take() else {
            return;
        };
        let geo = self.output_fit(&view);
        match view.drag {
            Some(Drag::Bar) => view.set_top_from_bar(&geo, point[1]),
            Some(Drag::Text) => {
                if point[1] < geo.body[1] {
                    view.scroll_by(-1);
                } else if point[1] > geo.body[1] + geo.body[3] {
                    view.scroll_by(1);
                }
                if let Some(pos) = view.pos_at(&geo, point)
                    && let Some((a, _)) = view.sel
                {
                    view.sel = Some((a, pos));
                }
            }
            None => {}
        }
        if let Some(window) = &self.window {
            window.set_cursor(if contains(geo.body, point) {
                winit::window::CursorIcon::Text
            } else {
                winit::window::CursorIcon::Default
            });
        }
        self.commands.output = Some(view);
        self.force_dirty = true;
    }

    /// The button came up: a drag ends, and a click without a drag selects nothing.
    pub(super) fn output_view_release(&mut self) {
        if let Some(view) = self.commands.output.as_mut() {
            view.drag = None;
            if view.sel.is_some_and(|(a, b)| a == b) {
                view.sel = None;
            }
        }
    }

    pub(super) fn output_view_wheel(&mut self, delta: MouseScrollDelta) {
        let ch = self.logical_cell().1.max(1.0);
        let dy = self.wheel_points(delta, ch);
        if let Some(view) = self.commands.output.as_ref() {
            let _ = self.output_fit(view);
            let moved = view.wheel.get() + dy / ch;
            let rows = moved.trunc();
            view.wheel.set(moved - rows);
            view.scroll_by(rows as isize);
        }
    }

    pub(super) fn output_view_accessible_click(&mut self, node: u64) {
        match node {
            A11Y_CLOSE => self.output_close(),
            A11Y_COPY => {
                let none = self
                    .commands
                    .output
                    .as_ref()
                    .is_some_and(|v| !v.has_selection());
                self.output_copy(none);
            }
            A11Y_FIND => {
                if let Some(view) = self.commands.output.as_mut()
                    && view.find.is_none()
                {
                    view.find = Some(Find::new());
                }
            }
            _ => {}
        }
    }
}

#[cfg(feature = "embedded")]
impl App {
    /// A scene step of a scripted capture: `{"find":"text","top":N,"select":[l,b,l,b]}` after
    /// opening the chosen or last command's output.
    pub(super) fn output_script(&mut self, step: &Value) -> Result<(), &'static str> {
        if self.commands.output.is_none()
            && let Some(text) = step["text"].as_str()
        {
            // A synthetic output for a capture: the same view, without a shell.
            let item = Item {
                id: 1,
                exit: step["exit"].as_i64().unwrap_or(0) as i32,
                elapsed_ms: step["elapsed_ms"].as_u64().unwrap_or(2300),
                first_row: None,
                command_row: None,
                last_row: 0,
                output_lines: text.lines().count(),
                command_lines: Some(1),
            };
            let mut view = OutputView::new(&item);
            view.command = step["command"].as_str().unwrap_or_default().to_owned();
            view.beginning_gone = step["beginning_gone"].as_bool().unwrap_or(false);
            view.body = Body::Ready(Doc::new(text));
            self.commands.output = Some(view);
            self.set_overlay(Overlay::OutputView);
        }
        if self.commands.output.is_none() {
            self.open_chosen_output();
            if self.commands.output.is_none() {
                return Err("no finished command was reported in the focused pane");
            }
            let end = Instant::now() + Duration::from_secs(10);
            while self
                .commands
                .output
                .as_ref()
                .is_none_or(|v| v.doc().is_none())
            {
                if Instant::now() > end {
                    return Err("the output never arrived");
                }
                self.output_take_reply();
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.commands
            .output
            .as_ref()
            .map(|v| self.output_fit(v))
            .ok_or("no output view")?;
        let Some(view) = self.commands.output.as_mut() else {
            return Ok(());
        };
        if let Some(top) = step["top"].as_u64() {
            view.scroll_to(top as usize);
        }
        if let Some(q) = step["find"].as_str() {
            let mut find = Find::new();
            find.edit.insert(&mut find.text, q, super::cx::HOLD_MAX);
            view.find = Some(find);
            view.refind();
        }
        if let Some(s) = step["select"].as_array() {
            let n = |i: usize| s.get(i).and_then(Value::as_u64).unwrap_or(0) as usize;
            view.sel = Some((
                Pos {
                    line: n(0),
                    byte: n(1),
                },
                Pos {
                    line: n(2),
                    byte: n(3),
                },
            ));
        }
        self.force_dirty = true;
        Ok(())
    }
}

#[cfg(feature = "embedded")]
impl App {
    /// A scene step of a scripted capture: the pointer on the newest command, the dropdown of
    /// its Copy Output button open.
    pub(super) fn command_menu_script(&mut self) -> Result<(), &'static str> {
        let pane = self.focused.clone();
        let view = self
            .views
            .iter()
            .find(|v| v.pane == pane)
            .cloned()
            .ok_or("no focused pane")?;
        let geo = self.geometry().view(&view);
        self.settle_commands();
        let (screen, _) = self.rt.screen(&view.session).ok_or("no screen")?;
        let item = self
            .command_items(&view.session, &screen)
            .into_iter()
            .next()
            .ok_or("no finished command was reported in the focused pane")?;
        let (_, command, _) = item.rows(command_results::viewport_top(&screen));
        let (cw, ch) = self.logical_cell();
        let scale = f64::from(self.scale);
        let at = |app: &mut App, x: f32, y: f32| {
            app.move_pointer((f64::from(x) * scale, f64::from(y) * scale));
            app.command_hover_moved();
        };
        at(
            self,
            geo.content[0] + 4.0 * cw,
            geo.content[1] + (command as f32 + 0.5) * ch,
        );
        let target = self.command_target().ok_or("no strip on the command")?;
        let laid =
            super::command_results_draw::lay_out(self, &target).ok_or("no room for the strip")?;
        at(
            self,
            laid.arrow[0] + laid.arrow[2] * 0.5,
            laid.arrow[1] + laid.arrow[3] * 0.5,
        );
        if !self.command_press() {
            return Err("the arrow did not open the dropdown");
        }
        self.force_dirty = true;
        Ok(())
    }
}
