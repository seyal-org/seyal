//! Changes for one agent: its home repository first, then one section per other repository its
//! process entered. The lists come from Core (`home`, `repos` of the agent's activity item) and
//! each repository is read with `changes.get`. Opening Changes without an agent still follows
//! the focused pane (see `Changes`); this view replaces it only while an agent was asked for.

use super::*;

/// What the view says at its foot: the limit of what Seyal can see.
pub(in crate::app) const LIMIT_NOTE: &str = "Changes made by path outside these folders are not tracked. Other repositories show all their uncommitted changes, which may include work that is not this agent's.";
/// Rows of one section shown, so one huge repository cannot crowd out the rest.
const MAX_SECTION_FILES: usize = 200;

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
    pub diff: String,
    pub truncated: bool,
    pub error: Option<String>,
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
                    path: plain(f["path"].as_str()?, 1024),
                    status: f["status"]
                        .as_str()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('?'),
                })
            })
            .collect(),
        diff: value["diff"].as_str().unwrap_or("").to_owned(),
        truncated: value["truncated"] == true,
        error,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Section {
    pub repo: String,
    /// The repository the agent belongs to: its worktree or start folder is in it.
    pub home: bool,
    pub changes: Changes,
    /// A reading arrived (an error counts).
    pub loaded: bool,
    /// A reading is on its way.
    pub requested: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct AgentChanges {
    pub agent: String,
    pub title: String,
    pub sections: Vec<Section>,
    /// Repositories entered after Core's list filled.
    pub more: u64,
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
        let mut view = Self {
            agent: node.name.clone(),
            title: node.title.clone(),
            opened_from,
            ..Self::default()
        };
        view.sync(node);
        view
    }

    /// Takes the repositories the agent has entered by now, keeping what was already read.
    pub(in crate::app) fn sync(&mut self, node: &AgentNode) {
        let home = node.home.as_deref();
        let is_home = |repo: &str| {
            home.is_some_and(|h| {
                h == repo || h.strip_prefix(repo).is_some_and(|r| r.starts_with('/'))
            })
        };
        let mut sections: Vec<Section> = node
            .repos
            .iter()
            .map(|repo| {
                self.sections
                    .iter()
                    .find(|s| s.repo == *repo)
                    .cloned()
                    .map_or_else(
                        || Section {
                            repo: repo.clone(),
                            home: is_home(repo),
                            ..Section::default()
                        },
                        |s| Section {
                            home: is_home(repo),
                            ..s
                        },
                    )
            })
            .collect();
        // The home repository leads; the others keep the order they were entered in.
        sections.sort_by_key(|s| !s.home);
        self.sections = sections;
        self.more = node.repos_more;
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
            if let Some(error) = section
                .changes
                .error
                .as_ref()
                .map(|_| "Changes unavailable")
            {
                rows.push(AgentRow::Note(error));
            } else if !section.loaded {
                rows.push(AgentRow::Note("Reading changes"));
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

    /// A reading of `repo` arrived. False when this view does not list it.
    pub(in crate::app) fn apply(&mut self, repo: &str, value: &Value) -> bool {
        let Some(section) = self.sections.iter_mut().find(|s| s.repo == repo) else {
            return false;
        };
        section.changes = parse_changes(repo, value);
        section.loaded = true;
        section.requested = false;
        true
    }

    /// The repositories to read now: those never read, or all when `again`.
    pub(in crate::app) fn take_requests(&mut self, again: bool) -> Vec<String> {
        self.sections
            .iter_mut()
            .filter(|s| !s.requested && (again || !s.loaded))
            .map(|s| {
                s.requested = true;
                s.repo.clone()
            })
            .collect()
    }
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
    if view.sections.is_empty() {
        empty(
            scene,
            layout,
            "No repository yet",
            "This agent has not been in a git repository.",
            colors,
        );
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
                let shown = section.changes.files.len();
                kit::section_header(
                    scene,
                    r,
                    if section.home {
                        "Home"
                    } else {
                        "Also worked in"
                    },
                    section.loaded.then_some(shown),
                    Some(&crate::app::tabstrip::tilde_path(&section.repo)),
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
