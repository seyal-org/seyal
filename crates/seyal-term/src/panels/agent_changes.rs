//! Changes for one agent: its home repository first, then one section per other repository its
//! process entered. The lists come from Core (`home`, `repos` of the agent's activity item) and
//! each repository is read with `changes.get`. Opening Changes without an agent still follows
//! the focused pane (see `Changes`); this view replaces it only while an agent was asked for.

use super::*;

/// What the view says at its foot: the limit of what Seyal can see.
pub(in crate::app) const LIMIT_NOTE: &str = "Changes made by path outside these folders are not tracked. Other repositories show all their uncommitted changes, which may include work that is not this agent's.";
/// Rows of one section shown, so one huge repository cannot crowd out the rest.
const MAX_SECTION_FILES: usize = 200;
/// Repositories one agent's view lists.
const MAX_SECTIONS: usize = 16;

// What one repository's changes read as.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ChangedFile {
    pub path: String,
    pub status: char,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Changes {
    pub repo: String,
    pub files: Vec<ChangedFile>,
    pub diff: std::sync::Arc<str>,
    pub truncated: bool,
    pub error: Option<String>,
}

/// A name as git writes one it will not print as it is (non-ASCII, quotes, control bytes):
/// in quotes with C escapes. Anything else comes back unchanged.
fn unquoted(name: &str) -> std::borrow::Cow<'_, str> {
    let Some(body) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else {
        return name.into();
    };
    let mut bytes = Vec::with_capacity(body.len());
    let mut rest = body.bytes();
    while let Some(b) = rest.next() {
        if b != b'\\' {
            bytes.push(b);
            continue;
        }
        let Some(next) = rest.next() else {
            break;
        };
        bytes.push(match next {
            b'a' => 7,
            b'b' => 8,
            b't' => 9,
            b'n' => 10,
            b'v' => 11,
            b'f' => 12,
            b'r' => 13,
            b'0'..=b'7' => rest.by_ref().take(2).fold(next - b'0', |n, d| {
                n.wrapping_mul(8).wrapping_add(d.wrapping_sub(b'0'))
            }),
            other => other,
        });
    }
    String::from_utf8_lossy(&bytes).into_owned().into()
}

/// The diff with each file's header naming it as the list does.
fn unquoted_headers(diff: &str) -> String {
    let mut out = String::with_capacity(diff.len());
    for line in diff.split_inclusive('\n') {
        let new_name = line
            .strip_prefix("diff --git ")
            .and_then(|rest| rest.trim_end().rfind(" \"b/").map(|at| (rest, at)));
        match new_name {
            Some((rest, at)) => {
                let name = unquoted(rest[at + 1..].trim_end());
                out.push_str("diff --git ");
                out.push_str(&rest[..at]);
                out.push(' ');
                out.push_str(&plain(&name, 1024));
                out.push('\n');
            }
            None => out.push_str(line),
        }
    }
    out
}

pub(in crate::app) fn parse_changes(repo: &str, value: &Value) -> Changes {
    let error = value["error"]
        .as_str()
        .or_else(|| value["error"]["message"].as_str())
        .map(|m| plain(m, 160));
    Changes {
        repo: repo.to_owned(),
        files: value["files"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_FILES)
            .filter_map(|f| {
                Some(ChangedFile {
                    path: plain(&unquoted(f["path"].as_str()?), 1024),
                    status: f["status"]
                        .as_str()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('?'),
                })
            })
            .collect(),
        diff: unquoted_headers(value["diff"].as_str().unwrap_or("")).into(),
        truncated: value["truncated"] == true,
        error,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Section {
    pub repo: String,
    /// The repository Core names as the agent's home.
    pub home: bool,
    pub changes: Changes,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct AgentChanges {
    pub agent: String,
    pub title: String,
    pub sections: Vec<Section>,
    /// Repositories entered after Core's list filled.
    pub more: u64,
    /// Why the whole reading failed, if it did.
    pub error: Option<String>,
    /// A reading arrived.
    pub loaded: bool,
    /// A reading is on its way.
    pub requested: bool,
    /// The pane that had focus when the view opened; another one closes the view.
    pub opened_from: Option<String>,
}

/// One line of the sectioned list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum AgentRow<'a> {
    Header(&'a Section),
    File(&'a ChangedFile),
    /// A section with nothing to list: its state in words.
    Note(&'static str),
}

impl AgentChanges {
    pub(in crate::app) fn new(node: &AgentNode, opened_from: Option<String>) -> Self {
        Self {
            agent: node.name.clone(),
            title: node.title.clone(),
            opened_from,
            ..Self::default()
        }
    }

    /// What routes a reading of this agent's repositories back here.
    pub(in crate::app) fn key(&self) -> String {
        format!("agent:{}", self.agent)
    }

    /// How many lines the list has.
    pub(in crate::app) fn row_count(&self) -> usize {
        self.sections
            .iter()
            .map(|s| 1 + s.changes.files.len().clamp(1, MAX_SECTION_FILES))
            .sum()
    }

    pub(in crate::app) fn rows(&self) -> Vec<AgentRow<'_>> {
        let mut rows = Vec::with_capacity(self.row_count());
        for section in &self.sections {
            rows.push(AgentRow::Header(section));
            if section.changes.error.is_some() {
                rows.push(AgentRow::Note("Changes unavailable"));
            } else if section.changes.files.is_empty() {
                rows.push(AgentRow::Note("No changes"));
            } else {
                rows.extend(
                    section
                        .changes
                        .files
                        .iter()
                        .take(MAX_SECTION_FILES)
                        .map(AgentRow::File),
                );
            }
        }
        rows
    }

    /// Takes Core's answer to `changes.get {agent}`: the home repository first, then the rest.
    pub(in crate::app) fn apply(&mut self, value: &Value) {
        self.requested = false;
        self.loaded = true;
        self.error = value["error"]
            .as_str()
            .or_else(|| value["error"]["message"].as_str())
            .map(|m| plain(m, 160));
        self.more = value["repos_more"].as_u64().unwrap_or(0);
        self.sections = value["repos"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_SECTIONS)
            .filter_map(|entry| {
                let repo = plain(entry["repo"].as_str()?, 1024);
                let mut changes = parse_changes(&repo, &entry["changes"]);
                if let Some(message) = entry["error"]["message"].as_str() {
                    changes.error = Some(plain(message, 160));
                }
                // The diff is not shown here; none is kept.
                changes.diff = Default::default();
                Some(Section {
                    home: entry["home"] == true,
                    repo,
                    changes,
                })
            })
            .collect();
    }
}

/// `path` with the middle cut (`~/…/web`) until it fits `budget` wide, so the last folder, the
/// part that tells two checkouts apart, always shows.
fn cut_middle(path: &str, size: f32, budget: f32) -> String {
    let fits = |s: &str| kit::text_width_w(s, size, kit::Weight::Medium) <= budget;
    if fits(path) {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.split('/').collect();
    let head = parts.first().copied().unwrap_or_default();
    for keep in (1..parts.len()).rev() {
        let tail = parts[parts.len() - keep..].join("/");
        let text = format!("{head}/\u{2026}/{tail}");
        if fits(&text) {
            return text;
        }
    }
    format!("\u{2026}/{}", parts.last().copied().unwrap_or_default())
}

/// `text` cut into lines no wider than `width` at `size`, at spaces.
fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line)
                if kit::text_width_w(&format!("{line} {word}"), size, kit::Weight::Regular)
                    <= width =>
            {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

pub(super) fn draw_agent_changes(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    view: &AgentChanges,
    pointer: Point,
    colors: ChromeColors,
) {
    kit::section_header(
        scene,
        [
            layout.title[0] - 4.0,
            layout.title[1],
            layout.title[2] + 8.0,
            layout.title[3],
        ],
        &view.title,
        None,
        Some("Esc: focused pane"),
        kit::HeaderStyle::Group,
        colors,
    );
    if let Some(error) = &view.error {
        empty(scene, layout, "Changes unavailable", error, colors);
        return;
    }
    if !view.loaded || view.sections.is_empty() {
        let (title, detail) = if view.loaded {
            (
                "No repository yet",
                "This agent has not been in a git repository.",
            )
        } else {
            ("Reading changes", "Looking at the agent's repositories.")
        };
        empty(scene, layout, title, detail, colors);
        return;
    }
    let rows = view.rows();
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let mut ring = None;
    for (n, row) in rows
        .iter()
        .enumerate()
        .skip(state.first)
        .take(layout.list_rows())
    {
        let r = [
            layout.list[0],
            layout.list[1] + (n - state.first) as f32 * LIST_ROW,
            layout.list[2],
            LIST_ROW,
        ];
        let lit = n == state.selected || contains(r, pointer);
        match row {
            AgentRow::Header(section) => {
                let title = if section.home {
                    "Home"
                } else {
                    "Also worked in"
                };
                let count = section.changes.files.len();
                let used = kit::text_width_w(title, 11.5, kit::Weight::Semibold)
                    + kit::text_width_w(&count.to_string(), 11.5, kit::Weight::Medium)
                    + 48.0;
                let path = cut_middle(
                    &crate::app::tabstrip::tilde_path(&section.repo),
                    11.5,
                    (r[2] - used).max(0.0),
                );
                kit::section_header(
                    scene,
                    r,
                    title,
                    Some(count),
                    Some(&path),
                    kit::HeaderStyle::Group,
                    colors,
                );
            }
            AgentRow::File(file) => {
                let (dir, leaf) = split_path(&file.path);
                file_row(
                    scene,
                    r,
                    TileKind::FileStatus(file.status),
                    leaf,
                    dir,
                    n == state.selected,
                    lit,
                    colors,
                );
            }
            AgentRow::Note(note) => text(
                scene,
                [r[0] + 10.0, r[1], (r[2] - 20.0).max(0.0), r[3]],
                note,
                12.0,
                t3(colors),
                TextStyle::default(),
            ),
        }
        if keyed && n == state.selected {
            ring = Some(r);
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        state.first,
        rows.len()
            .saturating_sub(state.first)
            .min(layout.list_rows()),
        rows.len(),
        colors.surface,
        colors,
    );
    // The limit of what is seen, under the list (and how many repositories were not listed).
    let mut note = LIMIT_NOTE.to_owned();
    if view.more > 0 {
        note.push_str(&format!(" {} more repositories are not listed.", view.more));
    }
    let width = (layout.body[2] - 16.0).max(0.0);
    for (i, line) in wrap(&note, 11.0, width).iter().enumerate() {
        let y = layout.body[1] + 4.0 + i as f32 * 16.0;
        if y + 16.0 > layout.body[1] + layout.body[3] {
            break;
        }
        text(
            scene,
            [layout.body[0] + 8.0, y, width, 16.0],
            line,
            11.0,
            t3(colors),
            TextStyle::default(),
        );
    }
}
