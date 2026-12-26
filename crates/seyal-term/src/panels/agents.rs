//! The sidebar's pinned "Agents & processes" section: every agent with its state, tab and folder,
//! and the background processes that run, always on screen. It sits under the tab list with a
//! draggable divider, folds to its header, and never goes away. With the tabs in the title bar
//! it is the whole sidebar; on the compact rail its agents are small status tiles.
//!
//! The section sizes to its content inside the sidebar, takes the room the tab list leaves free
//! (never less than [`AGENTS_DEFAULT`] while there is that much to show) and scrolls with an
//! "N more" cue when its content is longer. A height the person dragged it to is kept as set.
//!
//! The rows come from the same `panel.state` activity the inbox reads (`Activity`).

use super::*;
use crate::app::chrome::{Icon, icon};
use crate::app::tabstrip;

/// The header of the section (title, count, fold chevron).
pub(in crate::app) const AGENTS_HEADER: f32 = 34.0;
/// The height the section opens at when the person never dragged its divider: it is also the
/// least it keeps (for as much content) when the tab list is long. A section at this height is
/// "automatic": it follows its content. Any other saved height was dragged and is kept.
pub(in crate::app) const AGENTS_DEFAULT: f32 = 224.0;
/// The least the open section shows under its header: one two-line row.
const MIN_BODY: f32 = 56.0;
const ROW: f32 = 46.0;
/// An agent row has a third line (workspace and branch, then the folder), so it is taller.
const AGENT_ROW: f32 = 62.0;
const CAPTION: f32 = 24.0;
const PAD: f32 = 8.0;
/// A rail item: a 28 pt tile with room around it.
const RAIL_ROW: f32 = 44.0;
/// The most the rail's section keeps while the tab list is long (agents, processes, "+N").
const RAIL_MIN_ROWS: usize = 4;
/// The least the tab list keeps, whatever the section wants: a heading and two rows.
const TABS_KEEP: f32 = 130.0;
/// The rail's least: three items, the "+N" tile and the "+", so its agents and processes (two
/// items and their own "+N" tile) share a short window with the tabs instead of taking it.
const RAIL_TABS_KEEP: f32 = 306.0;
/// The line under an overflowing list that says how many rows are out of view.
const MORE_CUE: f32 = 20.0;
/// How far the divider's grab area reaches above and below the section's top edge.
const GRAB: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Item {
    Agent(usize),
    Process(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Caption(&'static str),
    Row(Item),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct AgentsLayout {
    pub section: Rect,
    /// The strip that resizes the section; empty when it cannot be dragged.
    pub divider: Rect,
    /// The header; a click on it folds or opens the section (empty on the rail).
    pub header: Rect,
    pub rows: Vec<(Rect, Item)>,
    pub captions: Vec<(Rect, &'static str)>,
    /// Where the "nothing running" text (or the rail's empty tile) goes.
    pub empty: Option<Rect>,
    /// The "N more" cue under a list that overflows (the rail's "+N" tile): where, and how many
    /// rows are out of view.
    pub more: Option<(Rect, usize)>,
    /// How many entries (rows and captions) there are, and how many are shown.
    pub entries: usize,
    pub visible: usize,
    pub rail: bool,
}

/// How far a lineage child is indented under its parent, per level.
const INDENT: f32 = 14.0;

fn entry_height(entry: &Entry) -> f32 {
    match entry {
        Entry::Caption(_) => CAPTION,
        Entry::Row(Item::Agent(_)) => AGENT_ROW,
        Entry::Row(Item::Process(_)) => ROW,
    }
}

/// Some agents prefix their terminal title with a standalone spinner frame. The sidebar
/// already shows their state in its status pill, so leave that prefix out of the row name.
fn without_title_spinner(title: &str) -> &str {
    let (prefix, rest) = title.split_once(char::is_whitespace).unwrap_or((title, ""));
    match prefix {
        "⠋" | "⠙" | "⠹" | "⠸" | "⠼" | "⠴" | "⠦" | "⠧" | "⠇" | "⠏" | "✻" | "✳" => {
            rest.trim_start()
        }
        _ => title,
    }
}

impl PanelsState {
    /// The agents that are listed: all of them, in every workspace and tab. An agent started by
    /// another (it has a `parent`) runs in a pane of its own and is as much an agent as the one
    /// that started it; only a claimed in-process subagent nests, and those are not rows.
    fn listed_agents(&self) -> Vec<usize> {
        self.activity.tree.clone()
    }

    /// What an agent row is called before telling same-named rows apart: the agent's own name,
    /// else the title somebody or something set on the pane it runs in, else the name derived
    /// from its kind. A pane with no title (Core's `title_source` is `none`) names nothing.
    fn agent_base_label(&self, agent: &AgentNode) -> String {
        if agent.named {
            return agent.title.clone();
        }
        agent
            .place
            .as_ref()
            .and_then(|place| self.pane_metadata(&place.pane))
            .filter(|row| row.titled)
            .map(|row| {
                let title = row.title.trim();
                if row.title_from_template {
                    without_title_spinner(title)
                } else {
                    title
                }
            })
            .filter(|title| !title.is_empty())
            .map_or_else(|| agent.title.clone(), str::to_owned)
    }

    /// Every agent's row label, in `activity.agents` order: the sidebar and the accessibility
    /// tree work these out once per frame and pass them on, instead of asking per row. Agents
    /// are grouped by base label, so a label that is shared is told apart inside its group.
    pub(in crate::app) fn agent_labels(&self) -> Vec<String> {
        use std::collections::HashMap;
        let agents = &self.activity.agents;
        let bases: Vec<String> = agents.iter().map(|a| self.agent_base_label(a)).collect();
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, base) in bases.iter().enumerate() {
            groups.entry(base).or_default().push(at);
        }
        // The tab titles, looked up once.
        let tabs: HashMap<&str, &str> = self
            .navigator
            .iter()
            .filter_map(|row| match row {
                NavigatorRow::Tab(tab) if !tab.title.is_empty() => {
                    Some((tab.id.as_str(), tab.title.as_str()))
                }
                _ => None,
            })
            .rev() // the first row with an id wins
            .collect();
        let mut labels = bases.clone();
        for (base, members) in groups {
            if members.len() <= 1 {
                continue;
            }
            // Two agents that would read the same (two Claude sessions whose program sets one
            // constant title) get their tab, then their folder, added so they differ.
            let with_tab: Vec<String> = members
                .iter()
                .map(|&at| {
                    let tab = agents[at]
                        .place
                        .as_ref()
                        .and_then(|place| tabs.get(place.tab.as_str()));
                    [Some(base), tab.copied()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(super::SEPARATOR)
                })
                .collect();
            let mut seen: HashMap<&str, usize> = HashMap::new();
            for label in &with_tab {
                *seen.entry(label).or_insert(0) += 1;
            }
            for (&at, label) in members.iter().zip(&with_tab) {
                let folder = agents[at]
                    .place
                    .as_ref()
                    .and_then(|place| self.pane_metadata(&place.pane))
                    .map(|row| row.folder.clone())
                    .filter(|folder| !folder.is_empty())
                    .filter(|_| seen[label.as_str()] > 1);
                labels[at] = match folder {
                    Some(folder) => format!("{label}{}{folder}", super::SEPARATOR),
                    None => label.clone(),
                };
            }
        }
        labels
    }

    /// The row's label (see `agent_labels`). For one-off use; a loop asks `agent_labels` once.
    #[cfg(test)]
    pub(in crate::app) fn agent_label(&self, agent: &AgentNode) -> String {
        let at = self
            .activity
            .agents
            .iter()
            .position(|other| std::ptr::eq(other, agent))
            .expect("an agent of this state");
        self.agent_labels().swap_remove(at)
    }

    fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        let agents = self.listed_agents();
        if !agents.is_empty() {
            out.push(Entry::Caption("Agents"));
            out.extend(agents.into_iter().map(|i| Entry::Row(Item::Agent(i))));
        }
        if !self.activity.owned.is_empty() {
            out.push(Entry::Caption("Processes"));
            out.extend((0..self.activity.owned.len()).map(|i| Entry::Row(Item::Process(i))));
        }
        out
    }

    /// Every listed item with a key that stays the same while it lives (for a screen reader).
    pub(in crate::app) fn activity_items(&self) -> Vec<(String, Item)> {
        let agents = self.listed_agents().into_iter().map(|i| {
            (
                format!("agent:{}", self.activity.agents[i].name),
                Item::Agent(i),
            )
        });
        // A process key names its owner and program and counts repeats, so it does not change
        // when a folded row's label goes from `zsh` to `2 shells`.
        let processes = self.activity.owned.iter().enumerate().map(|(i, bg)| {
            // Core's own id keeps the key through reordering. A folded row stands for several
            // shells that come and go, so it is keyed by its agent and program instead.
            let key = match (&bg.id, bg.count) {
                (Some(id), 1) => format!("process:{id}"),
                _ => format!(
                    "process:{}:{}",
                    bg.owner.as_deref().unwrap_or(""),
                    bg.program
                ),
            };
            (key, Item::Process(i))
        });
        agents.chain(processes).collect()
    }

    /// What the rail lists: the agents, then the processes, each a small tile.
    fn rail_items(&self) -> Vec<Item> {
        self.listed_agents()
            .into_iter()
            .map(Item::Agent)
            .chain((0..self.activity.owned.len()).map(Item::Process))
            .collect()
    }

    /// The height the section's content wants.
    fn agents_content_height(&self) -> f32 {
        if self.rail_shown() {
            return self.rail_items().len().max(1) as f32 * RAIL_ROW + 14.0;
        }
        let entries = self.entries();
        let body: f32 = if entries.is_empty() {
            40.0
        } else {
            entries.iter().map(entry_height).sum()
        };
        AGENTS_HEADER + body + PAD
    }

    /// How many things the section lists (the header's count).
    pub(in crate::app) fn agents_count(&self) -> usize {
        self.listed_agents().len() + self.activity.owned.len()
    }

    /// Splits the sidebar into the tab list on top and the section under it. The section is the
    /// whole sidebar with the tabs in the title bar. Otherwise it is as tall as its content, up
    /// to what the tab list leaves free (and never below [`AGENTS_DEFAULT`] while the content is
    /// that long), so an empty workspace gives it the room and a long tab list cannot squeeze it
    /// out. A dragged height replaces all of that.
    pub(in crate::app) fn agents_split(&self, rect: Rect) -> (Rect, Rect) {
        let [x, y, w, h] = rect;
        let rail = self.rail_shown();
        let section = if self.tabs_titlebar {
            h
        } else if self.agents_collapsed && !rail {
            AGENTS_HEADER + PAD
        } else {
            let metrics = SidebarMetrics {
                rail,
                ..self.sidebar_metrics
            };
            let needed = sidebar_layout::list_height(
                self.navigator_len(),
                metrics,
                &sidebar_layout::RowShape {
                    owner: &|index| self.owning_row(index),
                    group: &|index| self.is_group(index),
                },
            );
            let keep = needed.min(if rail { RAIL_TABS_KEEP } else { TABS_KEEP });
            let ceiling = (h - keep).max(0.0);
            let least = if rail {
                (RAIL_ROW + 14.0).min(h)
            } else {
                (AGENTS_HEADER + MIN_BODY).min(h)
            };
            let content = self.agents_content_height();
            let floor = if rail {
                RAIL_MIN_ROWS as f32 * RAIL_ROW + 14.0
            } else {
                AGENTS_DEFAULT
            };
            let dragged = !rail && (self.agents_height - AGENTS_DEFAULT).abs() > 0.5;
            let wanted = if dragged {
                self.agents_height.min((h * 0.7).max(least))
            } else {
                content.min((h - needed).max(floor))
            };
            wanted.min(ceiling.max(least)).max(least)
        };
        (
            [x, y, w, (h - section).max(0.0)],
            [x, y + h - section, w, section],
        )
    }

    pub(in crate::app) fn agents_layout(&self, section: Rect) -> AgentsLayout {
        let [x, y, w, h] = section;
        let entries = self.entries();
        let mut layout = AgentsLayout {
            section,
            entries: entries.len(),
            rail: self.rail_shown(),
            ..Default::default()
        };
        if self.rail_shown() {
            let items = self.rail_items();
            if items.is_empty() {
                layout.empty = Some([
                    x + (w - crate::app::icon_metrics::TILE_RAIL) * 0.5,
                    y + 10.0,
                    crate::app::icon_metrics::TILE_RAIL,
                    crate::app::icon_metrics::TILE_RAIL,
                ]);
                return layout;
            }
            let room = (((h - 10.0) / RAIL_ROW).floor() as usize).max(1);
            let total = items.len();
            // A list that does not fit gives its last slot to a "+N" tile.
            let overflow = total > room && room > 1;
            let shown = if overflow { room - 1 } else { room };
            let first = self.agents_first.min(total.saturating_sub(shown));
            let slot_rect = |slot: usize| {
                [
                    x + 9.0,
                    y + 8.0 + slot as f32 * RAIL_ROW,
                    w - 18.0,
                    RAIL_ROW,
                ]
            };
            for (slot, item) in items.into_iter().skip(first).take(shown).enumerate() {
                layout.rows.push((slot_rect(slot), item));
            }
            layout.visible = layout.rows.len();
            if overflow {
                let hidden = total - layout.visible;
                if hidden > 0 {
                    layout.more = Some((slot_rect(shown), hidden));
                }
            }
            layout.entries = total;
            return layout;
        }
        layout.header = [x, y, w, AGENTS_HEADER];
        if !self.tabs_titlebar && !self.agents_collapsed {
            layout.divider = [x, y - GRAB, w, GRAB * 2.0];
        }
        if self.agents_collapsed && !self.tabs_titlebar {
            return layout;
        }
        let body_top = y + AGENTS_HEADER;
        let body_bottom = y + h - PAD;
        if entries.is_empty() {
            layout.empty = Some([x + 14.0, body_top + 4.0, (w - 28.0).max(0.0), 36.0]);
            return layout;
        }
        // A list that fits whole starts at the top; one that does not keeps a line for its
        // "N more" cue.
        let total: f32 = entries.iter().map(entry_height).sum();
        let overflow = total > body_bottom - body_top;
        let body_bottom = if overflow {
            body_bottom - MORE_CUE
        } else {
            body_bottom
        };
        // The scroll position counts entries; keep it inside the list.
        let first = if overflow {
            self.agents_first.min(entries.len().saturating_sub(1))
        } else {
            0
        };
        let mut cursor = body_top;
        let mut shown_rows = 0;
        for (at, entry) in entries.iter().enumerate().skip(first) {
            let height = entry_height(entry);
            // A caption needs the first row of its group under it, or it hangs alone.
            let needs = match (entry, entries.get(at + 1)) {
                (Entry::Caption(_), Some(next)) => height + entry_height(next),
                _ => height,
            };
            if cursor + needs > body_bottom {
                break;
            }
            let rect = [x + PAD, cursor, (w - 2.0 * PAD).max(0.0), height];
            match entry {
                Entry::Caption(text) => layout.captions.push((rect, text)),
                Entry::Row(item) => {
                    layout.rows.push((rect, *item));
                    shown_rows += 1;
                }
            }
            layout.visible += 1;
            cursor += height;
        }
        if overflow {
            let rows = entries
                .iter()
                .filter(|entry| matches!(entry, Entry::Row(_)))
                .count();
            let hidden = rows.saturating_sub(shown_rows);
            if hidden > 0 {
                layout.more = Some((
                    [x + PAD, body_bottom, (w - 2.0 * PAD).max(0.0), MORE_CUE],
                    hidden,
                ));
            }
        }
        layout
    }

    /// The text of an agent row's second line: its workspace (the list spans them all), the
    /// agent's kind, its branch; then a subagent count if it has claimed any.
    fn agent_detail(&self, agent: &AgentNode) -> String {
        let place = agent.place.as_ref();
        let row = place.and_then(|place| self.pane_metadata(&place.pane));
        let workspace = place
            .and_then(|place| self.workspace_name(&place.workspace))
            .map(str::to_owned);
        let mut parts: Vec<String> = [
            workspace,
            agent.kind.clone().filter(|kind| !kind.is_empty()),
            row.and_then(|row| row.branch.clone()),
        ]
        .into_iter()
        .flatten()
        .collect();
        match agent.subagents.len() {
            0 => {}
            1 => parts.push("1 subagent".into()),
            n => parts.push(format!("{n} subagents")),
        }
        parts.join(super::SEPARATOR)
    }

    /// The third line of an agent row: the folder it works in, cut in the middle when long.
    fn agent_path(&self, agent: &AgentNode) -> String {
        agent
            .place
            .as_ref()
            .and_then(|place| self.pane_metadata(&place.pane))
            .and_then(|row| row.cwd.as_deref())
            .map(tabstrip::tilde_path)
            .unwrap_or_default()
    }

    /// The tab a thing runs in, then its folder.
    fn place_detail(&self, place: Option<&Place>) -> String {
        let Some(place) = place else {
            return String::new();
        };
        let tab = self
            .navigator
            .iter()
            .find_map(|row| match row {
                NavigatorRow::Tab(tab) if tab.id == place.tab => Some(tab.title.as_str()),
                _ => None,
            })
            .or_else(|| {
                self.workspace_names
                    .get(&place.workspace)
                    .map(String::as_str)
            })
            .unwrap_or_default();
        let path = self
            .pane_metadata(&place.pane)
            .and_then(|row| row.cwd.as_deref())
            .map(tabstrip::tilde_path);
        match (tab.is_empty(), path) {
            (false, Some(path)) => format!("{tab}{}{path}", super::SEPARATOR),
            (true, Some(path)) => path,
            (false, None) => tab.to_owned(),
            (true, None) => String::new(),
        }
    }

    /// Where a thing runs, as the person names it: workspace, tab and pane.
    pub(in crate::app) fn place_trail(&self, place: &Place) -> String {
        let tab = self.navigator.iter().find_map(|row| match row {
            NavigatorRow::Tab(tab) if tab.id == place.tab => Some(tab.title.clone()),
            _ => None,
        });
        let pane = self
            .pane_metadata(&place.pane)
            .map(|row| row.title.clone())
            .filter(|title| !title.is_empty() && Some(title) != tab.as_ref());
        [
            self.workspace_name(&place.workspace).map(str::to_owned),
            tab.filter(|tab| !tab.is_empty()),
            pane,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{203a} ")
    }

    #[cfg(test)]
    pub(in crate::app) fn process_detail(&self, item: &BgItem) -> String {
        self.process_detail_with(item, &self.agent_labels())
    }

    /// `process_detail` with the agents' row labels already worked out (`agent_labels`).
    fn process_detail_with(&self, item: &BgItem, labels: &[String]) -> String {
        let age = super::bell::age_text(item.secs);
        // Whose it is, as the agent's own row names it.
        let owner = item.owner.as_deref().map(|name| {
            self.activity
                .agents
                .iter()
                .position(|agent| agent.name == name)
                .and_then(|at| labels.get(at).cloned())
                .unwrap_or_else(|| name.to_owned())
        });
        [
            owner.unwrap_or_default(),
            self.place_detail(item.place.as_ref()),
            age,
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(super::SEPARATOR)
    }

    /// The word a tab row shows: its most urgent agent's own chip word, so a tab and the agent
    /// row it holds can never read differently. `None` for a tab with no agent.
    pub(in crate::app) fn tab_word(
        &self,
        tab: &super::navigator::TabRow,
    ) -> Option<(Status, String)> {
        let (word, status) = self
            .activity
            .agents
            .iter()
            .filter(|agent| {
                agent
                    .place
                    .as_ref()
                    .is_some_and(|place| place.tab == tab.id)
            })
            .min_by_key(|agent| urgency(agent))
            .map(chip_word)
            // A live agent pane Core's capped (or not yet read) activity list does not hold: its
            // reported status if the pane has one, else the row's Unknown.
            .or_else(|| tab.status.map(|status| (status.tag(), status)))
            .or_else(|| tab.has_agent.then(|| dot_word(Dot::Unknown)))?;
        Some((status, word))
    }

    /// The word a screen reader gets for a tab: its row's word, but in the full wording the short
    /// tag drops, as a workspace is spoken: an approval is "Approval" and a background wait keeps
    /// its count ("Waiting on background (3)").
    pub(in crate::app) fn tab_spoken_word(&self, tab: &super::navigator::TabRow) -> Option<String> {
        let (status, word) = self.tab_word(tab)?;
        Some(match (status, tab.status) {
            (Status::Background(_), Some(reported @ Status::Background(_))) => reported.label(),
            (Status::Background(_) | Status::Approval, _) => status.label(),
            _ => word,
        })
    }

    /// What the agent says its state is: the chip's word and status.
    pub(in crate::app) fn agent_status(agent: &AgentNode) -> Option<Status> {
        Self::dot_status(agent.dot)
    }

    /// The status a dot stands for; an unknown state has none.
    pub(in crate::app) fn dot_status(dot: Dot) -> Option<Status> {
        Some(match dot {
            Dot::Approval => Status::Approval,
            Dot::Blocked => Status::AwaitingInput,
            Dot::Working => Status::Working,
            Dot::Background => Status::Background(None),
            Dot::Failed => Status::Failed,
            Dot::Unseen => Status::Completed,
            Dot::Idle => Status::Idle,
            Dot::Unknown => return None,
        })
    }

    /// The row a screen reader or the keyboard gets for an item.
    #[cfg(test)]
    pub(in crate::app) fn item_description(&self, item: Item) -> Option<String> {
        self.item_description_with(item, &self.agent_labels())
    }

    /// `item_description` with the agents' row labels already worked out (`agent_labels`).
    pub(in crate::app) fn item_description_with(
        &self,
        item: Item,
        labels: &[String],
    ) -> Option<String> {
        let label_of = |name: &str| {
            let at = self.activity.agents.iter().position(|a| a.name == name)?;
            labels.get(at).cloned()
        };
        match item {
            Item::Agent(index) => {
                let agent = self.activity.agents.get(index)?;
                let state = chip_word(agent).0;
                let detail = self.agent_detail(agent);
                let path = self.agent_path(agent);
                let parent = agent
                    .parent
                    .as_deref()
                    .and_then(label_of)
                    .map(|label| format!("started by {label}"))
                    .unwrap_or_default();
                Some(
                    [
                        format!("Agent {}", labels.get(index).map_or("", String::as_str)).as_str(),
                        parent.as_str(),
                        state.as_str(),
                        detail.as_str(),
                        path.as_str(),
                    ]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
                )
            }
            Item::Process(index) => {
                let item = self.activity.owned.get(index)?;
                Some(format!(
                    "Process {}, {}, {}",
                    item.label,
                    Status::Running.tag(),
                    self.process_detail_with(item, labels)
                ))
            }
        }
    }

    pub(in crate::app) fn item_place(&self, item: Item) -> Option<&Place> {
        match item {
            Item::Agent(index) => self.activity.agents.get(index)?.place.as_ref(),
            Item::Process(index) => self.activity.owned.get(index)?.place.as_ref(),
        }
    }
}

/// The width a state tag needs: it is reserved before anything else on its line.
pub(in crate::app) fn tag_width(word: &str) -> f32 {
    crate::app::chrome::status_pill_width_for(word)
}

/// The state tag of an agent row: always a word, for every state. Done work reads "Done", as in
/// the inbox; an agent at rest says "Idle" and one whose state is not known says "Unknown".
pub(in crate::app) fn chip_word(agent: &AgentNode) -> (String, Status) {
    dot_word(agent.dot)
}

/// The word and status a dot is drawn with: the one source for agent rows and tabs.
pub(in crate::app) fn dot_word(dot: Dot) -> (String, Status) {
    match PanelsState::dot_status(dot) {
        Some(status) => (status.tag(), status),
        None => ("Unknown".to_owned(), Status::Idle),
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_agents(
    scene: &mut UiScene,
    layout: &AgentsLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    use crate::app::tokens;
    let [x, y, w, _] = layout.section;
    let t2 = tokens::text_secondary(colors.dark);
    let t3 = tokens::text_tertiary(colors.dark);
    // The line that sets the section off from the tabs.
    if !state.tabs_titlebar {
        shape(
            scene,
            [x + 10.0, y, (w - 20.0).max(0.0), 1.0],
            0.0,
            tokens::line(colors.dark),
            NONE,
        );
    }
    if layout.rail {
        for &(rect, item) in &layout.rows {
            draw_rail_agent(scene, rect, item, state, pointer, colors, appearance);
        }
        if let Some((rect, hidden)) = layout.more
            && hidden > 0
        {
            rail_more_tile(scene, rect, hidden, colors);
        }
        if let Some(rect) = layout.empty {
            // Nothing runs: a faint tile with a quiet glyph marks where agents will appear. It
            // says so on hover ("No agents or processes running") and to a screen reader.
            let hot = contains(rect, pointer);
            shape(
                scene,
                rect,
                9.0,
                if hot {
                    tokens::row_hover(colors.dark)
                } else {
                    tokens::tray(colors.dark)
                },
                NONE,
            );
            icon(scene, [rect[0] + 16.0, rect[1] + 16.0], Icon::Idle, t2);
        }
        return;
    }
    // Header: the title, the count and the fold chevron.
    let [hx, hy, hw, hh] = layout.header;
    if contains(layout.header, pointer) {
        shape(
            scene,
            [hx + 4.0, hy + 2.0, hw - 8.0, hh - 4.0],
            9.0,
            tokens::hover(colors.dark),
            NONE,
        );
    }
    let title = "Agents & processes";
    let title_w = crate::app::kit::text_width_w(title, 11.5, crate::app::kit::Weight::Semibold);
    label(
        scene,
        [hx + 14.0, hy + 8.0, title_w + 4.0, 18.0],
        title,
        11.5,
        t2,
        true,
    );
    let count = state.agents_count();
    if count > 0 {
        label(
            scene,
            [hx + 14.0 + title_w + 10.0, hy + 8.0, 30.0, 18.0],
            &count.to_string(),
            11.5,
            t2,
            false,
        );
    }
    icon(
        scene,
        [hx + hw - 20.0, hy + hh * 0.5],
        if state.agents_collapsed && !state.tabs_titlebar {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        t3,
    );
    for &(rect, text) in &layout.captions {
        label(
            scene,
            [rect[0] + 6.0, rect[1] + 6.0, rect[2] - 12.0, 14.0],
            text,
            11.0,
            t2,
            true,
        );
    }
    if let Some(rect) = layout.empty {
        label(
            scene,
            rect,
            "No agents or processes running",
            12.0,
            t2,
            false,
        );
    }
    let labels = state.agent_labels();
    for &(rect, item) in &layout.rows {
        draw_row(
            scene, rect, item, state, &labels, pointer, colors, appearance,
        );
    }
    if let Some((rect, hidden)) = layout.more
        && hidden > 0
    {
        label(
            scene,
            [rect[0] + 6.0, rect[1] + 2.0, rect[2] - 12.0, rect[3] - 2.0],
            &format!("{hidden} more"),
            11.0,
            t2,
            false,
        );
    }
}

/// What did not fit on the rail: a tile that counts it, centred in `rect`.
pub(in crate::app) fn rail_more_tile(
    scene: &mut UiScene,
    rect: Rect,
    hidden: usize,
    colors: ChromeColors,
) {
    use crate::app::tokens;
    let size = crate::app::icon_metrics::TILE_RAIL;
    let tile = [
        rect[0] + (rect[2] - size) * 0.5,
        rect[1] + (rect[3] - size.min(rect[3])) * 0.5,
        size,
        size.min(rect[3]),
    ];
    shape(scene, tile, 9.0, tokens::tray(colors.dark), NONE);
    scene.text(UiText {
        rect: tile,
        text: format!("+{hidden}"),
        size: 11.0,
        color: tokens::text_on_tray(colors.dark),
        weight: true,
        align_center: true,
        ..Default::default()
    });
}

fn draw_rail_agent(
    scene: &mut UiScene,
    rect: Rect,
    item: Item,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    use crate::app::tokens;
    if contains(rect, pointer) {
        shape(scene, rect, 12.0, tokens::row_hover(colors.dark), NONE);
    }
    let (process, status) = match item {
        Item::Agent(index) => {
            let Some(agent) = state.activity.agents.get(index) else {
                return;
            };
            (agent_tile(state, agent), PanelsState::agent_status(agent))
        }
        // A process is a tile with the running dot, smaller company for the agents above it.
        Item::Process(index) => {
            let Some(bg) = state.activity.owned.get(index) else {
                return;
            };
            (process_tile(state, bg), Some(Status::Running))
        }
    };
    let size = crate::app::icon_metrics::TILE_RAIL;
    let at = [
        rect[0] + (rect[2] - size) * 0.5,
        rect[1] + (rect[3] - size) * 0.5,
    ];
    // The dot is the state: the rail has no room for a chip.
    super::draw::tile(
        scene,
        at,
        size,
        Some(&process),
        status,
        colors.sidebar,
        colors,
        appearance,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    scene: &mut UiScene,
    rect: Rect,
    item: Item,
    state: &PanelsState,
    labels: &[String],
    pointer: Point,
    colors: ChromeColors,
    appearance: &super::super::appearance::Appearance,
) {
    use crate::app::tokens;
    let [x, y, w, h] = rect;
    let hovered = contains(rect, pointer);
    if hovered {
        shape(
            scene,
            rect,
            colors.metrics.radius,
            tokens::row_hover(colors.dark),
            NONE,
        );
    }
    let t2 = tokens::text_secondary(colors.dark);
    let (title, detail, path, chip_info, process) = match item {
        Item::Agent(index) => {
            let Some(agent) = state.activity.agents.get(index) else {
                return;
            };
            (
                labels.get(index).cloned().unwrap_or_default(),
                state.agent_detail(agent),
                Some(state.agent_path(agent)),
                chip_word(agent),
                Some(agent_tile(state, agent)),
            )
        }
        Item::Process(index) => {
            let Some(bg) = state.activity.owned.get(index) else {
                return;
            };
            (
                bg.label.clone(),
                state.process_detail_with(bg, labels),
                None,
                (Status::Running.tag(), Status::Running),
                Some(process_tile(state, bg)),
            )
        }
    };
    let tile_size = crate::app::icon_metrics::TILE_ROW;
    // A child agent sits one step in under the agent that started it.
    let indent = match item {
        Item::Agent(index) if !state.rail_shown() => {
            state.activity.agents.get(index).map_or(0, |a| a.depth) as f32 * INDENT
        }
        _ => 0.0,
    };
    let tile_x = x + 8.0 + indent;
    // A row's state is its chip; the tile carries no dot.
    super::draw::tile(
        scene,
        [tile_x, y + (h - tile_size) * 0.5],
        tile_size,
        process.as_deref(),
        None,
        colors.sidebar,
        colors,
        appearance,
    );
    let text_x = tile_x + tile_size + 10.0;
    let mut right = x + w - 8.0;
    // The state word is on every row, hovered or not, and takes its width first: the name and
    // the lines under it get what is left.
    let name_h = if path.is_some() { 30.0 } else { h };
    let tag_w = tag_width(&chip_info.0);
    crate::app::chrome::status_pill_words(
        scene,
        [right - tag_w, y, tag_w, name_h],
        chip_info.1,
        &chip_info.0,
        colors,
    );
    right -= tag_w + 6.0;
    let text_w = (right - text_x).max(0.0);
    // The action of the row (the whole row does the same on a click) shows on its last line.
    let full_w = (x + w - 8.0 - text_x).max(0.0);
    // A process row's chip is centred on the row, so its second line stops short of it.
    let mut last_w = if path.is_some() { full_w } else { text_w };
    if hovered {
        let show = "Show";
        let show_w = crate::app::kit::text_width(show, 11.5) + 12.0;
        let rect = [x + w - 8.0 - show_w, y + h - 24.0, show_w, 20.0];
        shape(scene, rect, 7.0, tokens::tray(colors.dark), NONE);
        label(
            scene,
            [rect[0] + 6.0, rect[1], show_w - 12.0, rect[3]],
            show,
            11.5,
            colors.sidebar_text,
            false,
        );
        last_w = (last_w - show_w - 6.0).max(0.0);
    }
    let muted = if hovered { t2 } else { colors.sidebar_muted };
    scene.text(UiText {
        rect: [text_x, y + 6.0, text_w, 18.0],
        text: title,
        color: colors.sidebar_text,
        size: 13.0,
        medium: true,
        ellipsize_middle: true,
        ..UiText::default()
    });
    // The second line ends in an ellipsis; an agent's third line (the folder) is cut in the middle.
    scene.text(UiText {
        rect: [
            text_x,
            y + 24.0,
            if path.is_some() { full_w } else { last_w },
            15.0,
        ],
        text: detail,
        color: muted,
        size: 11.0,
        ..UiText::default()
    });
    if let Some(path) = path {
        scene.text(UiText {
            rect: [text_x, y + 40.0, last_w, 15.0],
            text: path,
            color: muted,
            size: 11.0,
            ellipsize_middle: true,
            ..UiText::default()
        });
    }
}

/// The tile token of an agent kind: the kind's own name when `manifest` has an entry for it, else
/// the common agent glyph.
pub(in crate::app) fn kind_tile(
    manifest: &crate::app::process_manifest::Manifest,
    kind: &str,
) -> String {
    let kind = kind.to_lowercase();
    if manifest.lookup(&kind).is_some() {
        kind
    } else {
        format!("{}agent", crate::app::process_manifest::GLYPH_TOKEN)
    }
}

/// The tile an agent row shows: its pane's tile, as the sidebar row and inbox resolve it, else its
/// name. A program the icon list does not know is still an agent, so it gets the agent glyph, not
/// the generic run tile.
pub(super) fn agent_tile(state: &PanelsState, agent: &AgentNode) -> String {
    // The kind Core reports picks the icon from the icon manifest. A kind the manifest does not
    // name is still an agent: it gets the one common agent glyph, whatever its pane runs.
    if let Some(kind) = agent.kind.as_deref().filter(|kind| !kind.is_empty()) {
        return kind_tile(&crate::app::process_manifest::installed(), kind);
    }
    let token = agent
        .place
        .as_ref()
        .and_then(|place| state.pane_tile(&place.pane))
        .map(str::to_owned)
        .unwrap_or_else(|| agent.title.to_lowercase());
    crate::app::process_tile::agent_token(&token)
}

/// The tile a process row shows: the pane's own tile for the program in front of its shell, else
/// the program's name (the manifest decides the glyph and hue).
fn process_tile(state: &PanelsState, bg: &BgItem) -> String {
    bg.place
        .as_ref()
        .filter(|_| bg.foreground)
        .and_then(|place| state.pane_tile(&place.pane))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let program = if bg.program.is_empty() {
                bg.label.split_whitespace().next().unwrap_or_default()
            } else {
                &bg.program
            };
            program.to_lowercase()
        })
}
