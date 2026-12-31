//! The Changes view as one thing at a time: the changed files grouped under their folders, or
//! one file's diff. Pure: what the list holds, where things sit and what a point means. Drawn in
//! `right/changes_draw.rs`, acted on in `panel_ctl/changes_split.rs`.

use super::accessible::status_word;
use super::right::{LIST_ROW, RightLayout};
use super::strip::Strip;
use super::*;
use crate::app::kit;
use std::collections::{HashMap, HashSet};

/// The lines of the diff that concern `file`, each classified. Text is made printable and
/// bounded, so a hostile file cannot reach the screen as anything but text.
pub(in crate::app) fn diff_lines(diff: &str, file: &str) -> Vec<(DiffKind, String)> {
    let mut out = Vec::new();
    let mut keep = false;
    let mut in_hunk = false;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            keep = header_name(rest) == Some(file);
            in_hunk = false;
        }
        if !keep {
            continue;
        }
        if out.len() >= MAX_DIFF_LINES {
            break;
        }
        let kind = if line.starts_with("@@") {
            in_hunk = true;
            DiffKind::Hunk
        } else if !in_hunk {
            // The `diff --git`, `index`, `---` and `+++` lines say nothing the header does not.
            continue;
        } else if line.starts_with('+') {
            DiffKind::Add
        } else if line.starts_with('-') {
            DiffKind::Del
        } else {
            DiffKind::Context
        };
        out.push((kind, plain(line, MAX_LINE_CHARS)));
    }
    out
}

/// The file a `diff --git` header names, from what follows those words. The two names are the
/// same but for a rename, which is what tells a ` b/` inside one from the one between them.
pub(super) fn header_name(rest: &str) -> Option<&str> {
    let n = rest.len().checked_sub(5)? / 2;
    let same = (rest.len() - 5).is_multiple_of(2)
        && rest.starts_with("a/")
        && rest.get(2 + n..5 + n) == Some(" b/")
        && rest.get(2..2 + n) == rest.get(5 + n..);
    if same {
        rest.get(5 + n..)
    } else {
        rest.rsplit_once(" b/").map(|(_, path)| path)
    }
}

/// A folder heading's height.
pub(in crate::app) const GROUP_ROW: f32 = 24.0;
/// The head of an open file: back and steps, name, folder.
pub(in crate::app) const FILE_HEAD: f32 = 68.0;
/// The head of the only changed file: no row for Back and the steps.
pub(in crate::app) const ONE_HEAD: f32 = 50.0;
/// The same for a file in no folder.
const BARE_HEAD: f32 = 34.0;
/// The row of All changes / New since I sent.
pub(in crate::app) const SINCE_ROW: f32 = 30.0;
const STEP: f32 = 22.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Item {
    /// A folder.
    Folder(String),
    /// A file (its index in the changes) and what it is called under its folder.
    File { index: usize, name: String },
}

fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The files under folder headings, in the order the folders first appear. A file in a folder
/// below one that has files of its own joins it, under its path from there.
pub(in crate::app) fn items(files: &[ChangedFile]) -> Vec<Item> {
    let folders: HashSet<&str> = files.iter().map(|f| folder_of(&f.path)).collect();
    let mut order: Vec<&str> = Vec::new();
    let mut groups: HashMap<&str, Vec<Item>> = HashMap::new();
    for (index, file) in files.iter().enumerate() {
        let own = folder_of(&file.path);
        let group = parents(&file.path)
            .find(|dir| folders.contains(dir))
            .unwrap_or(own);
        let name = file.path[group.len()..].trim_start_matches('/').to_owned();
        groups
            .entry(group)
            .or_insert_with(|| {
                order.push(group);
                Vec::new()
            })
            .push(Item::File { index, name });
    }
    // Files in no folder lead, so none looks like part of the folder above it.
    order.sort_by_key(|group| !group.is_empty());
    let mut out = Vec::new();
    for group in order {
        if !group.is_empty() {
            out.push(Item::Folder(group.to_owned()));
        }
        out.extend(groups.remove(group).unwrap_or_default());
    }
    out
}

pub(in crate::app) fn strip(items: &[Item]) -> Strip {
    Strip::new(items.iter().map(|item| match item {
        Item::Folder(_) => GROUP_ROW,
        Item::File { .. } => LIST_ROW,
    }))
}

/// The files in the order they show.
pub(in crate::app) fn order(items: &[Item]) -> Vec<usize> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::File { index, .. } => Some(*index),
            Item::Folder(_) => None,
        })
        .collect()
}

pub(in crate::app) fn item_of(items: &[Item], file: usize) -> Option<usize> {
    items
        .iter()
        .position(|item| matches!(item, Item::File { index, .. } if *index == file))
}

/// Scroll that shows the row of `file`, its folder heading with it where that fits.
pub(in crate::app) fn keep_file(items: &[Item], first: usize, file: usize, view: f32) -> usize {
    let strip = strip(items);
    let Some(at) = item_of(items, file) else {
        return strip.first(first, view);
    };
    let headed = at > 0 && matches!(items[at - 1], Item::Folder(_)) && first >= at;
    let first = if headed { at - 1 } else { first };
    strip.show(first, at, view)
}

/// Lines added and removed, per file; nothing for a binary file, or at all when the diff was
/// cut short.
pub(in crate::app) fn counts(diff: &str, truncated: bool) -> HashMap<&str, (u32, u32)> {
    let mut out = HashMap::new();
    if truncated {
        return out;
    }
    let (mut file, mut in_hunk) = (None, false);
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            file = header_name(rest);
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
            if let Some(file) = file {
                out.entry(file).or_insert((0, 0));
            }
        } else if in_hunk && let Some(count) = file.and_then(|f| out.get_mut(f)) {
            if line.starts_with('+') {
                count.0 += 1;
            } else if line.starts_with('-') {
                count.1 += 1;
            }
        }
    }
    out
}

impl PanelsState {
    /// The panel shows the list or one file. An agent's repositories and a retained run keep
    /// their own list over diff.
    pub(in crate::app) fn split_changes(&self) -> bool {
        self.agent_changes.is_none()
            && self.run_evidence.is_none()
            && self.content_mode() == RightMode::Changes
            && self.changes.error.is_none()
            && !self.changes.files.is_empty()
    }

    /// The file that fills the panel: the only one, or the one opened.
    pub(in crate::app) fn shown_file(&self) -> Option<usize> {
        let count = self.changes.files.len();
        (self.split_changes() && (count == 1 || self.file_open) && self.selected < count)
            .then_some(self.selected)
    }
}

/// The parts of an open file's head, inside the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct Head {
    pub back: Rect,
    pub of: Rect,
    pub prev: Rect,
    pub next: Rect,
    pub expand: Rect,
    pub name: Rect,
    pub open: Rect,
    pub folder: Rect,
}

pub(in crate::app) const BACK: &str = "\u{2039} All files";
pub(in crate::app) const OPEN_CAP: &str = "O open in pane";

/// `many`: there is a list to go back to and files to step through.
pub(in crate::app) fn head(body: Rect, many: bool) -> Head {
    let [x, y, w, _] = body;
    let top = y + 3.0;
    let expand = [x + w - 4.0 - STEP, top, STEP, STEP];
    let (next, prev, of, back) = if many {
        let next = [expand[0] - 6.0 - STEP, top, STEP, STEP];
        let prev = [next[0] - 4.0 - STEP, top, STEP, STEP];
        let of = [prev[0] - 66.0, top, 60.0, STEP];
        let back = [x + 4.0, top, kit::text_width(BACK, 12.0) + 14.0, STEP];
        (next, prev, of, back)
    } else {
        ([0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4])
    };
    let cap = kit::keycap_width(OPEN_CAP);
    // With nothing to step through, the name takes the top row, beside Expand.
    let (named, cap_right) = if many {
        (y + 30.0, x + w - 4.0)
    } else {
        (top + 2.0, expand[0] - 6.0)
    };
    let open = [cap_right - cap, named, cap, 18.0];
    Head {
        back,
        of,
        prev,
        next,
        expand,
        name: [x + 8.0, named, (open[0] - x - 14.0).max(0.0), 18.0],
        open,
        folder: [x + 8.0, named + 18.0, (w - 16.0).max(0.0), 16.0],
    }
}

/// The path of a file and the folder part of it, for the head.
pub(in crate::app) fn split_name(path: &str) -> (&str, &str) {
    let folder = folder_of(path);
    (path[folder.len()..].trim_start_matches('/'), folder)
}

/// Makes the list fill the panel, or the open file.
pub(in crate::app) fn arrange(layout: &mut RightLayout, state: &PanelsState) {
    layout.since = if state.since_shown() {
        super::review::since_rect(layout.title)
    } else {
        [0.0; 4]
    };
    if !state.split_changes() {
        return;
    }
    let bottom = layout.list_bottom;
    let top = layout.title[1];
    let since = if state.since_shown() { SINCE_ROW } else { 0.0 };
    let row = |at: f32| {
        let w = super::review::since_width().min(layout.title[2]);
        [layout.title[0], at + 3.0, w, 22.0]
    };
    let x = layout.title[0] - 2.0;
    let w = layout.title[2] + 4.0;
    if state.shown_file().is_some() {
        if since > 0.0 {
            layout.since = row(top);
        }
        let at = top + since;
        let files = &state.changes.files;
        layout.head = match files.as_slice() {
            [one] if folder_of(&one.path).is_empty() => BARE_HEAD,
            [_] => ONE_HEAD,
            _ => FILE_HEAD,
        };
        layout.body = [x, at, w, (bottom - at).max(0.0)];
        layout.list = [layout.list[0], bottom, layout.list[2], 0.0];
    } else {
        if since > 0.0 {
            layout.since = row(layout.title[1] + layout.title[3]);
        }
        let at = layout.title[1] + layout.title[3] + since;
        layout.list = [layout.list[0], at, layout.list[2], (bottom - at).max(0.0)];
        layout.body = [x, bottom, w, 0.0];
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ChangesHit {
    /// A file of the list (its index in the changes).
    File(usize),
    Back,
    Prev,
    Next,
    Expand,
    OpenPane,
}

/// The room a list row `width` wide has for its file's name, beside the tile, the line counts
/// and the comment count.
pub(in crate::app) fn name_room(width: f32, counts: Option<(u32, u32)>, comments: usize) -> f32 {
    let (added, removed) = counts.unwrap_or_default();
    let counted: f32 = [removed, added]
        .into_iter()
        .filter(|&n| n > 0)
        .map(|n| kit::text_width(&format!("+{n}"), 11.0) + 8.0)
        .sum();
    let mark = if comments > 0 {
        kit::text_width(&comments.to_string(), 11.0) + 20.0
    } else {
        0.0
    };
    let left = 8.0 + crate::app::icon_metrics::TILE_FILE + 9.0;
    (width - 8.0 - counted - left - mark - 4.0).max(0.0)
}

/// The whole path of a file whose name is cut off under `point`, and where its row is.
pub(in crate::app) fn cut_name(
    layout: &RightLayout,
    state: &PanelsState,
    point: Point,
) -> Option<(String, Rect)> {
    if !state.split_changes() || state.review_listing() {
        return None;
    }
    if state.shown_file().is_some() {
        let head = head(layout.body, state.changes.files.len() > 1);
        let file = state.selected_file()?;
        let (name, folder) = split_name(&file.path);
        let cut = kit::text_width(name, 13.0) > head.name[2]
            || kit::text_width(folder, 11.0) > head.folder[2];
        let rect = [head.name[0], head.name[1], head.folder[2], 34.0];
        return (cut && contains(rect, point)).then(|| (file.path.clone(), rect));
    }
    if !contains(layout.list, point) {
        return None;
    }
    let items = items(&state.changes.files);
    let strip = strip(&items);
    let first = strip.first(state.first, layout.list[3]);
    let at = strip.at(first, layout.list[3], point[1] - layout.list[1])?;
    let Item::File { index, name } = items.get(at)? else {
        return None;
    };
    let file = state.changes.files.get(*index)?;
    let counts = state.line_counts();
    let comments = state
        .review
        .comments
        .iter()
        .filter(|c| c.file == file.path)
        .count();
    let room = name_room(
        layout.list[2],
        counts.get(file.path.as_str()).copied(),
        comments,
    );
    let rect = [
        layout.list[0],
        layout.list[1] + strip.offset(first, at),
        layout.list[2],
        strip.height(at),
    ];
    (kit::text_width(name, 12.5) > room).then(|| (file.path.clone(), rect))
}

/// What `point` means in the list or the head of the open file.
pub(in crate::app) fn changes_hit(
    layout: &RightLayout,
    state: &PanelsState,
    point: Point,
) -> Option<ChangesHit> {
    if !state.split_changes() || state.review_listing() {
        return None;
    }
    if state.shown_file().is_some() {
        let many = state.changes.files.len() > 1;
        let head = head(layout.body, many);
        return [
            (head.back, ChangesHit::Back),
            (head.prev, ChangesHit::Prev),
            (head.next, ChangesHit::Next),
            (head.expand, ChangesHit::Expand),
            (head.open, ChangesHit::OpenPane),
        ]
        .into_iter()
        .find_map(|(rect, hit)| (rect[2] > 0.0 && contains(rect, point)).then_some(hit));
    }
    if !contains(layout.list, point) {
        return None;
    }
    let items = items(&state.changes.files);
    let strip = strip(&items);
    let first = strip.first(state.first, layout.list[3]);
    match items.get(strip.at(first, layout.list[3], point[1] - layout.list[1])?)? {
        Item::File { index, .. } => Some(ChangesHit::File(*index)),
        Item::Folder(_) => None,
    }
}

// ---------------------------------------------------------- accessibility

const A11Y_SPLIT: u64 = 0x7C00_0000;
const A11Y_FILE_ROWS: u64 = A11Y_SPLIT + 0x10;

pub(in crate::app) fn accessible_hit(node: u64) -> Option<ChangesHit> {
    match node.checked_sub(A11Y_SPLIT)? {
        0 => Some(ChangesHit::Back),
        1 => Some(ChangesHit::Prev),
        2 => Some(ChangesHit::Next),
        3 => Some(ChangesHit::Expand),
        4 => Some(ChangesHit::OpenPane),
        _ => usize::try_from(node.checked_sub(A11Y_FILE_ROWS)?)
            .ok()
            .filter(|&i| i < 1 << 20)
            .map(ChangesHit::File),
    }
}

/// The rows a screen reader gets: every file with its whole path, or the open file's controls.
pub(in crate::app) fn accessible_rows(state: &PanelsState) -> (String, Vec<(u64, String, bool)>) {
    let files = &state.changes.files;
    let counts = state.line_counts();
    let say = |file: &ChangedFile| {
        let mut words = format!("{} {}", status_word(file.status), file.path);
        if let Some((added, removed)) = counts.get(file.path.as_str()) {
            words.push_str(&format!(", {added} added, {removed} removed"));
        }
        let comments = state
            .review
            .comments
            .iter()
            .filter(|c| c.file == file.path)
            .count();
        if comments > 0 {
            words.push_str(&format!(", {comments} comments"));
        }
        words
    };
    if let Some(at) = state.shown_file() {
        // The file first, then what can be done with it.
        let mut rows = vec![(A11Y_FILE_ROWS + at as u64, say(&files[at]), true)];
        if files.len() > 1 {
            rows.push((A11Y_SPLIT, "Back to all files".to_owned(), false));
            rows.push((A11Y_SPLIT + 1, "Previous file".to_owned(), false));
            rows.push((A11Y_SPLIT + 2, "Next file".to_owned(), false));
        }
        rows.push((A11Y_SPLIT + 3, "Expand the review".to_owned(), false));
        rows.push((A11Y_SPLIT + 4, "Open in pane".to_owned(), false));
        return ("Changed file".into(), rows);
    }
    let rows = order(&items(files))
        .into_iter()
        .map(|i| {
            (
                A11Y_FILE_ROWS + i as u64,
                say(&files[i]),
                i == state.selected,
            )
        })
        .collect();
    ("Changed files".into(), rows)
}

#[cfg(test)]
#[path = "changes_split_tests.rs"]
mod tests;
