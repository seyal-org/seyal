//! The sidebar's pinned Agents section: every tracked agent with its state, tab and folder.
//! It sits under the tab list with a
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
/// The most a list of many leads and questions makes the section grow to keep them in view; a
/// longer one shows those that need the person first and scrolls.
const AGENTS_PINNED_MAX: f32 = 420.0;
/// The least the open section keeps: an agent row and padding.
const MIN_BODY: f32 = AGENT_ROW + PAD + 4.0;
/// Two lines, with the full location available from the row card.
const AGENT_ROW: f32 = 44.0;
/// An agent working away from its home folder takes one more line.
const AGENT_AWAY_ROW: f32 = 60.0;
const PAD: f32 = 8.0;
pub(super) const ROW_INSET: f32 = 8.0;
/// A rail item: a 28 pt tile with room around it.
const RAIL_ROW: f32 = 44.0;
/// The most the rail's section keeps while the tab list is long (agents and "+N").
const RAIL_MIN_ROWS: usize = 4;
/// The most rows the rail's section grows to for its leads and questions.
const RAIL_PINNED_ROWS: usize = 9;
/// The least the tab list keeps, whatever the section wants: a heading and two rows.
const TABS_KEEP: f32 = 130.0;
/// The least the tab list keeps when the section needs the room for its leads and questions: a
/// heading and one row.
const TABS_KEEP_LEAST: f32 = 88.0;
/// The rail's least: three items, the "+N" tile and the "+", so its agents (two
/// items and their own "+N" tile) share a short window with the tabs instead of taking it.
const RAIL_TABS_KEEP: f32 = 306.0;
/// The line under an overflowing list that says how many rows are out of view.
const MORE_CUE: f32 = 20.0;
/// The row of a request's finished agents.
const FOLD_ROW: f32 = 32.0;
/// A lead with tasks has a line under its two for the bar of its tasks.
const TASK_BAR_LINE: f32 = 14.0;
/// How far the divider's grab area reaches above and below the section's top edge.
const GRAB: f32 = 5.0;

#[path = "agents/parts.rs"]
mod parts;
#[path = "agents/window.rs"]
mod window;
#[cfg(test)]
pub(in crate::app) use parts::heading_counts;

/// A row of the list: an agent (its index in `activity.agents`), or the fold of a request's
/// finished agents (see [`Item::fold`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Item(pub usize);

const FOLD_BIT: usize = 1 << (usize::BITS - 1);
const CLOSE_BIT: usize = 1 << (usize::BITS - 2);

impl Item {
    /// The row that holds the finished agents of the request led by agent `lead`.
    pub(in crate::app) fn fold(lead: usize) -> Self {
        Self(lead | FOLD_BIT)
    }

    /// The row that folds the opened request of `lead` again.
    pub(in crate::app) fn close(lead: usize) -> Self {
        Self(lead | CLOSE_BIT)
    }

    /// The lead whose request this row folds, when it is a fold row.
    pub(in crate::app) fn folded_lead(self) -> Option<usize> {
        (self.0 & FOLD_BIT != 0).then_some(self.0 & !FOLD_BIT)
    }

    /// The lead whose opened request this row folds again, when it is a closing row.
    pub(in crate::app) fn closing_lead(self) -> Option<usize> {
        (self.0 & CLOSE_BIT != 0).then_some(self.0 & !CLOSE_BIT)
    }

    /// The lead of either kind of fold row.
    pub(in crate::app) fn fold_lead(self) -> Option<usize> {
        self.folded_lead().or(self.closing_lead())
    }

    /// The agent this row is, when it is an agent row.
    pub(in crate::app) fn agent(self) -> Option<usize> {
        (self.0 & (FOLD_BIT | CLOSE_BIT) == 0).then_some(self.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct AgentsLayout {
    pub section: Rect,
    /// The strip that resizes the section; empty when it cannot be dragged.
    pub divider: Rect,
    /// The header; a click on it folds or opens the section (empty on the rail).
    pub header: Rect,
    pub rows: Vec<(Rect, Item)>,
    /// Where the "nothing running" text (or the rail's empty tile) goes.
    pub empty: Option<Rect>,
    /// The "N more" cue under a list that overflows (the rail's "+N" tile): where, and how many
    /// rows are out of view.
    pub more: Option<(Rect, usize)>,
    /// How many of the rows out of view need the person.
    pub more_asking: usize,
    /// How many rows there are, and how many are shown.
    pub entries: usize,
    /// The first row of the scrolling part of the list.
    pub first: usize,
    pub visible: usize,
    pub rail: bool,
}

/// How far a lineage child is indented under its parent, per level.
const INDENT: f32 = 14.0;

impl PanelsState {
    /// What an agent row is called before telling same-named rows apart: the agent's own name,
    /// else the title somebody or something set on the pane it runs in, else the name derived
    /// from its kind. A pane with no title (Core's `title_source` is `none`) names nothing.
    fn agent_base_label(&self, agent: &AgentNode) -> String {
        let works_on = |row: &PaneRow| row.agent_title_task;
        if agent.named
            && !agent
                .place
                .as_ref()
                .and_then(|place| self.pane_metadata(&place.pane))
                .is_some_and(works_on)
        {
            return agent.title.clone();
        }
        agent
            .place
            .as_ref()
            .and_then(|place| self.pane_metadata(&place.pane))
            .and_then(|row| {
                row.agent_title
                    .as_deref()
                    .or_else(|| row.titled.then_some(row.title.as_str()))
            })
            .map(str::trim)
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

    /// Every agent row with a key that stays the same while it lives (for a screen reader).
    pub(in crate::app) fn activity_items(&self) -> Vec<(String, Item)> {
        self.agent_rows()
            .into_iter()
            .filter_map(|item| match (item.folded_lead(), item.closing_lead()) {
                (Some(lead), _) => Some((
                    format!("agent-done:{}", self.activity.agents.get(lead)?.name),
                    item,
                )),
                (_, Some(lead)) => Some((
                    format!("agent-open:{}", self.activity.agents.get(lead)?.name),
                    item,
                )),
                _ => Some((
                    format!("agent:{}", self.activity.agents.get(item.0)?.name),
                    item,
                )),
            })
            .collect()
    }

    fn agents_content_height(&self) -> f32 {
        let count = self.agents_count();
        if self.rail_shown() {
            return count.max(1) as f32 * RAIL_ROW + 14.0;
        }
        AGENTS_HEADER
            + self
                .agent_rows()
                .into_iter()
                .map(|item| self.item_height(item))
                .sum::<f32>()
            + PAD
    }

    /// How many rows the list has (a fold counts as one).
    pub(in crate::app) fn agents_count(&self) -> usize {
        self.agent_rows().len()
    }

    /// How many agents there are, folded ones too: the number in the heading.
    pub(in crate::app) fn agent_total(&self) -> usize {
        self.activity.agents.len()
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
        } else if self.agents_count() == 0 && !rail {
            AGENTS_HEADER.min(h)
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
            // A long list gives its leads and questions the room before the tabs keep theirs.
            let pinned = if rail {
                0.0
            } else {
                self.agents_pinned_height().min(AGENTS_PINNED_MAX)
            };
            let keep = needed.min(if rail {
                RAIL_TABS_KEEP
            } else if pinned > h - TABS_KEEP {
                TABS_KEEP_LEAST
            } else {
                TABS_KEEP
            });
            let ceiling = (h - keep).max(0.0);
            let least = if rail {
                (RAIL_ROW + 14.0).min(h)
            } else {
                (AGENTS_HEADER + MIN_BODY).min(h)
            };
            let content = self.agents_content_height();
            let floor = if rail {
                // Its leads and questions, a row and the "+N" tile, when they fit.
                let pinned = self
                    .agent_rows()
                    .into_iter()
                    .filter(|&item| self.row_info(item).pinned)
                    .count();
                ((RAIL_MIN_ROWS.max(pinned + 2)).min(RAIL_PINNED_ROWS)) as f32 * RAIL_ROW + 14.0
            } else {
                AGENTS_DEFAULT.max(self.agents_pinned_height().min(AGENTS_PINNED_MAX))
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
        let agents = &self.activity.tree;
        let mut layout = AgentsLayout {
            section,
            entries: agents.len(),
            rail: self.rail_shown(),
            ..Default::default()
        };
        if self.rail_shown() {
            if agents.is_empty() {
                layout.empty = Some([
                    x + (w - crate::app::icon_metrics::TILE_RAIL) * 0.5,
                    y + 10.0,
                    crate::app::icon_metrics::TILE_RAIL,
                    crate::app::icon_metrics::TILE_RAIL,
                ]);
                return layout;
            }
            let slots = (((h - 10.0) / RAIL_ROW).floor() as usize).max(1);
            let items: Vec<Item> = self.agent_rows();
            let infos: Vec<window::RowInfo> = items
                .iter()
                .map(|&item| {
                    let mut info = self.row_info(item);
                    info.height = RAIL_ROW;
                    info
                })
                .collect();
            // A list that does not fit gives its last slot to a "+N" tile.
            let overflow = items.len() > slots && slots > 1;
            let keyed = self
                .agent_keyboard
                .as_ref()
                .and_then(|selected| items.iter().position(|&item| self.selects(selected, item)));
            let view = window::view(
                &infos,
                self.agents_first,
                slots as f32 * RAIL_ROW,
                if overflow { RAIL_ROW } else { 0.0 },
                keyed,
            );
            let slot_rect = |slot: usize| {
                [
                    x + 9.0,
                    y + 8.0 + slot as f32 * RAIL_ROW,
                    w - 18.0,
                    RAIL_ROW,
                ]
            };
            for (slot, &at) in view.shown.iter().enumerate() {
                layout.rows.push((slot_rect(slot), items[at]));
            }
            layout.visible = view.window;
            layout.first = view.first;
            let total = items.len();
            if overflow && view.hidden > 0 {
                layout.more = Some((slot_rect(view.shown.len()), view.hidden));
                layout.more_asking = self.hidden_detail(&items, &view.shown);
            }
            layout.entries = view.entries.max(total.min(view.entries));
            return layout;
        }
        layout.header = [x, y, w, AGENTS_HEADER];
        if agents.is_empty() {
            return layout;
        }
        if !self.tabs_titlebar && !self.agents_collapsed {
            layout.divider = [x, y - GRAB, w, GRAB * 2.0];
        }
        if self.agents_collapsed && !self.tabs_titlebar {
            return layout;
        }
        let body_top = y + AGENTS_HEADER;
        let body_bottom = (y + h - PAD).max(body_top);
        let row_rect = |top, height| [x + ROW_INSET, top, (w - 2.0 * ROW_INSET).max(0.0), height];
        let room = body_bottom - body_top;
        let items = self.agent_rows();
        let infos: Vec<window::RowInfo> = items.iter().map(|&item| self.row_info(item)).collect();
        layout.entries = items.len();
        let overflow = infos.iter().map(|r| r.height).sum::<f32>() > room;
        let cue = if overflow && room >= AGENT_ROW + MORE_CUE {
            MORE_CUE
        } else {
            0.0
        };
        let keyed = self.agent_keyboard.as_ref().and_then(|selected| {
            items.iter().position(|item| {
                item.agent()
                    .and_then(|i| self.activity.agents.get(i))
                    .is_some_and(|agent| selected.matches(agent))
            })
        });
        let view = window::view(&infos, self.agents_first, room, cue, keyed);
        let mut cursor = body_top;
        for &at in &view.shown {
            let height = infos[at].height;
            layout.rows.push((row_rect(cursor, height), items[at]));
            cursor += height;
        }
        layout.visible = view.window;
        layout.first = view.first;
        layout.entries = view.entries;
        if cue > 0.0 && view.hidden > 0 {
            layout.more = Some((row_rect(cursor, cue), view.hidden));
            layout.more_asking = self.hidden_detail(&items, &view.shown);
        }
        layout
    }

    /// What the section needs so that its leads and the agents that need the person, one more
    /// row and the "N more" line all fit: a long list keeps them in view without being dragged.
    fn agents_pinned_height(&self) -> f32 {
        let rows = self.agent_rows();
        let pinned: f32 = rows
            .iter()
            .map(|&item| self.row_info(item))
            .filter(|info| info.pinned)
            .map(|info| info.height)
            .sum();
        AGENTS_HEADER + pinned + AGENT_ROW + MORE_CUE + PAD
    }

    /// How many of the rows not in `shown` need the person.
    fn hidden_detail(&self, items: &[Item], shown: &[usize]) -> usize {
        let mut asking = 0;
        for (at, &item) in items.iter().enumerate() {
            if shown.contains(&at) {
                continue;
            }
            if let Some(agent) = item.agent().and_then(|i| self.activity.agents.get(i)) {
                asking += usize::from(self.pinned_for_you(agent));
            }
        }
        asking
    }

    fn row_info(&self, item: Item) -> window::RowInfo {
        let height = self.item_height(item);
        let Some(agent) = item.agent().and_then(|i| self.activity.agents.get(i)) else {
            return window::RowInfo {
                height,
                pinned: false,
                urgent: false,
            };
        };
        let urgent = self.pinned_for_you(agent);
        window::RowInfo {
            height,
            // The lead, one that needs the person, and the one whose pane the person is in.
            pinned: self.is_lead(agent) || urgent || self.agent_is_in_focused_pane(agent),
            urgent,
        }
    }

    fn item_height(&self, item: Item) -> f32 {
        match item.agent() {
            Some(index) => self.agent_row_height(index),
            None => FOLD_ROW,
        }
    }

    /// The row's height: the agent's own two lines, plus one while it works away.
    fn agent_row_height(&self, index: usize) -> f32 {
        let Some(agent) = self.activity.agents.get(index) else {
            return AGENT_ROW;
        };
        let base = if self.agent_away(agent).is_some() {
            AGENT_AWAY_ROW
        } else {
            AGENT_ROW
        };
        if agent.owned_tasks.is_some() {
            base + TASK_BAR_LINE
        } else {
            base
        }
    }

    /// A verified process location while away; afterwards only the repositories Core saw.
    fn agent_away(&self, agent: &AgentNode) -> Option<String> {
        let home = agent.home.as_deref()?;
        if !agent.exited {
            return agent
                .current_dir
                .as_deref()
                .filter(|dir| *dir != home)
                .map(|dir| format!("Working in {}", tabstrip::tilde_path(dir)));
        }
        agent
            .repos
            .iter()
            .rev()
            .find(|repo| Some(repo.as_str()) != agent.home_repo.as_deref())
            .map(|repo| format!("also worked in {}", tabstrip::tilde_path(repo)))
    }

    /// The extra line of an away row. The home folder and branch are in the hover card and
    /// the spoken row, so the line never repeats them.
    fn agent_away_line(&self, agent: &AgentNode) -> Option<String> {
        let away = self.agent_away(agent)?;
        Some(away[..1].to_uppercase() + &away[1..])
    }

    /// The second line of a row: the agent's role (else its own name when the title is another),
    /// then what its kind calls itself. A kind that only says it is custom or generic gives way
    /// to the agent's own name.
    pub(in crate::app) fn agent_second_line(&self, agent: &AgentNode, base_title: &str) -> String {
        let role = self.activity.roles.get(&agent.name).map(String::as_str);
        let own = (!base_title.eq_ignore_ascii_case(&agent.name)).then_some(agent.name.as_str());
        let kind = self
            .activity
            .kind_labels
            .get(&agent.name)
            .cloned()
            .or_else(|| agent_kind(agent))
            .filter(|kind| !matches!(kind.to_lowercase().as_str(), "custom" | "generic"))
            .filter(|kind| !base_title.eq_ignore_ascii_case(kind));
        let who = role.or(own);
        match (who, kind) {
            (Some(who), Some(kind)) if !who.eq_ignore_ascii_case(&kind) => format!("{who}, {kind}"),
            (_, Some(kind)) => kind,
            (Some(who), None) => who.to_owned(),
            (None, None) => String::new(),
        }
    }

    /// The agent kind and its workspace, then its branch and claimed subagent count.
    fn agent_detail(&self, agent: &AgentNode) -> String {
        let place = agent.place.as_ref();
        let row = place.and_then(|place| self.pane_metadata(&place.pane));
        let workspace = place.and_then(|place| self.workspace_name(&place.workspace));
        let kind = agent_kind(agent);
        let identity = match (kind, workspace) {
            (Some(kind), Some(workspace)) => Some(format!("{kind} in {workspace}")),
            (None, Some(workspace)) => Some(format!("In {workspace}")),
            (kind, None) => kind,
        };
        let mut parts: Vec<String> = [
            identity,
            agent.home_branch.clone().or_else(|| {
                row.filter(|pane| {
                    agent
                        .home
                        .as_deref()
                        .is_none_or(|home| !agent.exited && pane.cwd.as_deref() == Some(home))
                })
                .and_then(|pane| pane.branch.clone())
            }),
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

    /// The location announced when the agent row is read: its fixed home, not the pane's
    /// changing directory.
    fn agent_path(&self, agent: &AgentNode) -> String {
        agent
            .home
            .as_deref()
            .or_else(|| {
                agent
                    .place
                    .as_ref()
                    .and_then(|place| self.pane_metadata(&place.pane))
                    .and_then(|row| row.cwd.as_deref())
            })
            .map(tabstrip::tilde_path)
            .unwrap_or_default()
    }

    /// The same status the row exposes to assistive technology, with background counts when known.
    pub(in crate::app) fn agent_state_words(&self, agent: &AgentNode) -> (String, Status) {
        if let Some(mark) = &agent.projection {
            let word = agent
                .place
                .as_ref()
                .and_then(|place| self.pane_metadata(&place.pane))
                .filter(|pane| pane.agent_mark() == Some(mark))
                .map_or_else(
                    || mark.word.clone(),
                    |pane| pane.agent_status_detail(mark.status),
                );
            return (word, mark.status);
        }
        if agent.has_projection {
            return (String::new(), Status::Idle);
        }
        match agent.dot {
            Dot::Unknown => (String::new(), Status::Idle),
            Dot::Background => {
                let count = agent
                    .place
                    .as_ref()
                    .and_then(|place| self.pane_metadata(&place.pane))
                    .and_then(|pane| pane.wait.as_ref())
                    .filter(|wait| wait.kind == WaitKind::Background)
                    .and_then(|wait| wait.background);
                let status = Status::Background(count);
                (status.label(), status)
            }
            dot => {
                let status = Self::dot_status(dot).unwrap_or(Status::Idle);
                (status.label(), status)
            }
        }
    }

    /// The card distinguishes an absent report from a reported Idle state.
    pub(in crate::app) fn agent_card_state(&self, agent: &AgentNode) -> (String, Status) {
        let (word, status) = self.agent_state_words(agent);
        if word.is_empty() {
            ("Status unreported".into(), Status::Idle)
        } else {
            (word, status)
        }
    }

    fn run_for_agent(&self, agent: &AgentNode) -> Option<&RunEvidence> {
        let place = agent.place.as_ref()?;
        let chip = self.pane_metadata(&place.pane)?.agent.as_ref()?;
        let run = self.run_evidence.as_ref()?;
        (chip.name == agent.name
            && chip.run_id.as_deref() == Some(run.run_id.as_str())
            && !run.details_loading
            && !run.stale)
            .then_some(run)
    }

    fn task_progress(&self, agent: &AgentNode) -> Option<String> {
        if let Some(tasks) = &agent.owned_tasks {
            return Some(format!("{} of {} done", tasks.done, tasks.count));
        }
        let run = self.run_for_agent(agent)?;
        if run.tasks_truncated || run.task_count != Some(run.tasks.len()) {
            return None;
        }
        let mut tasks = run
            .tasks
            .iter()
            .filter(|task| task.run_id.as_ref().is_some_and(|id| id != &run.run_id))
            .peekable();
        tasks.peek()?;
        let mut count = 0;
        let mut done = 0;
        for task in tasks {
            count += 1;
            done += usize::from(task.status == "done");
        }
        Some(format!("{done} of {count} done"))
    }

    pub(in crate::app) fn agent_hover_details(
        &self,
        agent: &AgentNode,
        tab: Option<&str>,
        pane_number: Option<usize>,
        title: &str,
    ) -> Vec<String> {
        let mut details = vec![match agent_kind(agent) {
            Some(kind) if !kind.eq_ignore_ascii_case(&agent.name) => {
                format!("Agent · {kind} ({})", agent.name)
            }
            Some(kind) => format!("Agent · {kind}"),
            None => format!("Agent · {}", agent.name),
        }];
        if !self.agent_state_words(agent).0.is_empty()
            && let Some(seconds) = agent.state_secs
        {
            let (amount, unit) = match seconds {
                0..=59 => (seconds, "sec"),
                60..=3599 => (seconds / 60, "min"),
                _ => (seconds / 3600, "hr"),
            };
            details.push(format!("In this state for {amount} {unit}"));
        }
        if let Some(run) = self.run_for_agent(agent) {
            if let Some((_, asked)) = run.submission_generation.and_then(|generation| {
                run.prompt_excerpts
                    .iter()
                    .find(|(current, _)| *current == generation)
            }) {
                details.push(format!("Asked · {asked}"));
            }
            if let Some(now) = run.reported_activity.as_ref().or(agent.message.as_ref()) {
                details.push(format!("Now · {now}"));
            }
            if let Some(plan) = &run.reported_plan {
                details.push(format!("Then · {plan}"));
            }
        } else {
            if let Some(task) = self.asked_of(agent) {
                details.push(format!("Asked · {task}"));
            }
            if let Some(message) = &agent.message {
                details.push(format!("Now · {message}"));
            }
        }
        let pane = agent
            .place
            .as_ref()
            .and_then(|place| self.pane_metadata(&place.pane));
        let workspace = agent
            .place
            .as_ref()
            .and_then(|place| self.workspace_name(&place.workspace));
        let ordinal = pane_number.map(|number| format!("Pane {number}"));
        let pane_title = pane
            .filter(|pane| pane.titled)
            .map(|pane| pane.title.as_str())
            .filter(|name| Some(*name) != tab && *name != title)
            .or(ordinal.as_deref());
        let trail = [workspace, tab, pane_title]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" › ");
        if !trail.is_empty() {
            details.push(format!("Workspace · {trail}"));
        }
        if let Some(pane) = pane {
            append_agent_location(&mut details, pane, agent.kind.as_deref());
        }
        if let Some(home) = agent.home.as_deref() {
            details.push(match agent.home_branch.as_deref() {
                Some(branch) => format!("Home · {}, branch {branch}", tabstrip::tilde_path(home)),
                None => format!("Home · {}", tabstrip::tilde_path(home)),
            });
        }
        if let Some(away) = self.agent_away(agent) {
            details.push(away[..1].to_uppercase() + &away[1..]);
        }
        if !agent.subagents.is_empty() {
            details.push(format!("Subagents · {}", agent.subagents.len()));
        }
        if let Some(question) = pane
            .and_then(|pane| pane.wait.as_ref())
            .filter(|wait| wait.kind == WaitKind::Input)
            .and_then(|wait| wait.detail.as_deref())
            .or_else(|| self.activity.questions.get(&agent.name).map(String::as_str))
        {
            details.push(format!("Question · {question}"));
        }
        if let Some(tasks) = &agent.owned_tasks {
            tasks.append_details(&mut details);
        }
        details
    }

    /// What the agent was asked, as its lead's task list says: the task the lead gave it.
    fn asked_of(&self, agent: &AgentNode) -> Option<&str> {
        let lead = self
            .activity
            .agents
            .iter()
            .find(|other| Some(&other.name) == agent.parent.as_ref())?;
        lead.owned_tasks.as_ref()?.asked_of(&agent.name)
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

    fn tab_agent(&self, tab: &super::navigator::TabRow) -> Option<&AgentNode> {
        self.activity
            .agents
            .iter()
            .filter(|agent| {
                agent
                    .place
                    .as_ref()
                    .is_some_and(|place| place.tab == tab.id)
            })
            .min_by_key(|agent| urgency(agent))
    }

    /// The most urgent reported state in a tab, if there is one.
    pub(in crate::app) fn tab_word(
        &self,
        tab: &super::navigator::TabRow,
    ) -> Option<(Status, String)> {
        if let Some(status @ (Status::Exited | Status::Succeeded)) = tab.status {
            return Some((status, status.tag()));
        }
        if tab.has_projection {
            let status = tab.status?;
            let word = tab
                .state_mark
                .as_ref()
                .map_or_else(|| status.tag(), |mark| mark.word.clone());
            return Some((status, word));
        }
        if let Some(agent) = self.tab_agent(tab).filter(|agent| agent.has_projection) {
            let mark = agent.projection.as_ref()?;
            return Some((mark.status, mark.word.clone()));
        }
        let (word, status) = self
            .tab_agent(tab)
            .filter(|agent| agent.dot != Dot::Unknown)
            .map(|agent| dot_word(agent.dot))
            // A capped activity list is not evidence of a reported state; the pane may have one.
            .or_else(|| tab.status.map(|status| (status.tag(), status)))?;
        Some((status, word))
    }

    /// The word a screen reader gets for a tab: its row's word, but in the full wording the short
    /// tag drops: an approval or question names the kind of attention and a background wait keeps
    /// its count ("Waiting on background (3)").
    pub(in crate::app) fn tab_spoken_word(&self, tab: &super::navigator::TabRow) -> Option<String> {
        let (status, word) = self.tab_word(tab)?;
        if status == Status::Waiting
            && tab.has_projection
            && let Some(row) = self
                .rows
                .iter()
                .find(|row| row.tab == tab.id && row.agent_mark() == tab.state_mark.as_ref())
        {
            return Some(row.agent_status_detail(status));
        }
        Some(match (status, tab.status) {
            (Status::Background(_), Some(reported @ Status::Background(_))) => reported.label(),
            (Status::Background(_) | Status::Approval | Status::AwaitingInput, _) => status.label(),
            _ => word,
        })
    }

    /// The state of the agent in `pane`, as shown in the sidebar; none for a pane with no agent or
    /// an agent whose state is not known.
    pub(in crate::app) fn pane_agent_status(&self, pane: &str) -> Option<Status> {
        self.activity
            .agents
            .iter()
            .find(|agent| agent.place.as_ref().is_some_and(|place| place.pane == pane))
            .and_then(Self::agent_status)
    }

    /// Whether `agent` is the one in the pane that has focus. When the focused pane names its
    /// agent and that agent is listed there, only it counts; otherwise the pane decides.
    pub(in crate::app) fn agent_is_in_focused_pane(&self, agent: &AgentNode) -> bool {
        let Some(place) = agent.place.as_ref() else {
            return false;
        };
        let Some(row) = self.focused_row().filter(|row| row.pane == place.pane) else {
            return false;
        };
        let named = row.agent.as_ref().map(|chip| chip.name.as_str());
        match named {
            Some(name)
                if self.activity.agents.iter().any(|a| {
                    a.name == name && a.place.as_ref().is_some_and(|p| p.pane == row.pane)
                }) =>
            {
                agent.name == name
            }
            _ => true,
        }
    }

    /// What the agent says its state is: the chip's word and status.
    fn show_typing_outline(&self, agent: &AgentNode) -> bool {
        self.focus != Some(PanelFocus::Sidebar)
            && self.agent_is_in_focused_pane(agent)
            && self
                .activity
                .agents
                .iter()
                .filter(|candidate| {
                    candidate.place == agent.place && self.agent_is_in_focused_pane(candidate)
                })
                .take(2)
                .count()
                == 1
    }

    pub(in crate::app) fn agent_status(agent: &AgentNode) -> Option<Status> {
        if agent.has_projection {
            agent.projection.as_ref().map(|mark| mark.status)
        } else {
            Self::dot_status(agent.dot)
        }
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
        if let Some(lead) = item.closing_lead() {
            let done = self.folded_agents(lead).len();
            return Some(format!(
                "Fold the {done} finished agents of the request of {} again, activate to fold them",
                label_of(&self.activity.agents.get(lead)?.name).unwrap_or_default()
            ));
        }
        if let Some(lead) = item.folded_lead() {
            let done = self.folded_agents(lead).len();
            return Some(format!(
                "{done} agents done in the request of {}, folded, activate to show them",
                label_of(&self.activity.agents.get(lead)?.name).unwrap_or_default()
            ));
        }
        let index = item.0;
        let agent = self.activity.agents.get(index)?;
        let (state, _) = self.agent_state_words(agent);
        let detail = self.agent_detail(agent);
        let path = self.agent_path(agent);
        let away = self.agent_away(agent).unwrap_or_default();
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
                away.as_str(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        )
    }

    /// Whether the keyboard selection is the row `item`.
    pub(in crate::app) fn selects(&self, selected: &AgentSelection, item: Item) -> bool {
        match item.fold_lead() {
            Some(lead) => self
                .activity
                .agents
                .get(lead)
                .is_some_and(|agent| selected.is_fold_of(agent)),
            None => self
                .activity
                .agents
                .get(item.0)
                .is_some_and(|agent| selected.matches(agent)),
        }
    }

    /// The keyboard selection that stands for the row `item`.
    pub(in crate::app) fn selection_of(&self, item: Item) -> AgentSelection {
        match item.fold_lead() {
            Some(lead) => AgentSelection::folded(&self.activity.agents[lead]),
            None => AgentSelection::new(&self.activity.agents[item.0]),
        }
    }

    /// The heading of the section in words: the agents, how many need the person, how many failed.
    pub(in crate::app) fn agent_heading_words(&self) -> Option<String> {
        (self.agent_total() > 0).then(|| parts::heading_words(self))
    }

    pub(in crate::app) fn item_place(&self, item: Item) -> Option<&Place> {
        self.activity.agents.get(item.0)?.place.as_ref()
    }
}

fn agent_kind(agent: &AgentNode) -> Option<String> {
    let mut chars = agent.kind.as_deref()?.chars();
    Some(chars.next()?.to_uppercase().chain(chars).collect())
}

fn append_agent_location(details: &mut Vec<String>, pane: &PaneRow, kind: Option<&str>) {
    if pane.identity.likely_remote() {
        // A local ssh process can tell us its destination, but its cwd, branch and process
        // are transport-side observations.
        if let Some(destination) = &pane.identity.typed {
            details.push(format!("SSH destination · {destination}"));
        }
    } else {
        let last_known = pane.identity.stale || pane.exited;
        let host = if pane.endpoint_unknown {
            Some("Unknown host")
        } else {
            pane.host.as_deref().or_else(|| {
                (pane.identity.connection == Connection::Local)
                    .then_some(crate::app::chrome::LOCAL_HOST)
            })
        };
        let path = pane.cwd.as_deref().map(tabstrip::tilde_path);
        if host.is_some() || path.is_some() {
            let location = [host, path.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(super::SEPARATOR);
            let label = if last_known {
                "Last known location"
            } else {
                "Location"
            };
            details.push(format!("{label} · {location}"));
        }
        if let Some(process) = pane
            .process
            .as_deref()
            .filter(|_| !last_known && !pane.endpoint_unknown)
        {
            let program = crate::app::process_tile::program_name(process);
            if !program.is_empty() && !kind.is_some_and(|kind| kind.eq_ignore_ascii_case(&program))
            {
                details.push(format!("Program · {program}"));
            }
        }
        if let Some(branch) = &pane.branch {
            let label = if last_known {
                "Last known branch"
            } else {
                "Branch"
            };
            details.push(format!("{label} · {branch}"));
        }
    }
    if let Some(note) = pane.inference_note() {
        details.push(note);
    }
}

/// The width a state tag needs: it is reserved before anything else on its line.
pub(in crate::app) fn tag_width(word: &str) -> f32 {
    crate::app::chrome::status_pill_width_for(word)
}

/// The word of an agent whose state is not known.
pub(in crate::app) const UNKNOWN_WORD: &str = "Unknown";

/// The word and status a dot is drawn with: the one source for agent rows and tabs.
pub(in crate::app) fn dot_word(dot: Dot) -> (String, Status) {
    match PanelsState::dot_status(dot) {
        Some(status) => (status.tag(), status),
        None => (UNKNOWN_WORD.to_owned(), Status::Idle),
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
    if !state.tabs_titlebar || layout.entries == 0 {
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
            // says so on hover ("No agents to show") and to a screen reader.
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
    let title = "Agents";
    let title_w = crate::app::kit::text_width_w(title, 12.0, crate::app::kit::Weight::Semibold);
    label(
        scene,
        [hx + 14.0, hy + 8.0, title_w + 4.0, 18.0],
        title,
        12.0,
        t2,
        true,
    );
    let count = state.agent_total();
    if count > 0 {
        let number = count.to_string();
        let number_w =
            crate::app::kit::text_width_w(&number, 12.0, crate::app::kit::Weight::Regular);
        let at = hx + 14.0 + title_w + 10.0;
        label(
            scene,
            [at, hy + 8.0, number_w + 4.0, 18.0],
            &number,
            12.0,
            t2,
            false,
        );
        parts::draw_heading_counts(
            scene,
            [at + number_w + 12.0, hy, hx + hw - 28.0, hh],
            state,
            colors,
        );
    }
    icon(
        scene,
        [hx + hw - 20.0, hy + hh * 0.5],
        if count == 0 || (state.agents_collapsed && !state.tabs_titlebar) {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        t3,
    );
    let labels = state.agent_labels();
    for &(rect, item) in &layout.rows {
        if let Some(lead) = item.fold_lead() {
            parts::draw_fold_row(
                scene,
                rect,
                lead,
                item.closing_lead().is_some(),
                state,
                pointer,
                colors,
            );
        } else {
            draw_row(
                scene, rect, item, state, &labels, pointer, colors, appearance,
            );
        }
    }
    if let Some((rect, hidden)) = layout.more
        && hidden > 0
    {
        label(
            scene,
            [rect[0] + 6.0, rect[1] + 2.0, rect[2] - 12.0, rect[3] - 2.0],
            &more_words(hidden, layout.more_asking),
            12.0,
            t2,
            false,
        );
    }
}

/// "9 more", and of those how many need the person when any do.
fn more_words(hidden: usize, asking: usize) -> String {
    if asking == 0 {
        format!("{hidden} more")
    } else {
        format!("{hidden} more ({asking} need you)")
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
        size: 12.0,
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
    if item.fold_lead().is_some() {
        // The finished agents of a request: a tile with the mark of a finished agent.
        if contains(rect, pointer) {
            shape(scene, rect, 12.0, tokens::row_hover(colors.dark), NONE);
        }
        let size = crate::app::icon_metrics::TILE_RAIL;
        let tile = [
            rect[0] + (rect[2] - size) * 0.5,
            rect[1] + (rect[3] - size) * 0.5,
            size,
            size,
        ];
        shape(scene, tile, 9.0, tokens::tray(colors.dark), NONE);
        crate::app::kit::state_mark(
            scene,
            [tile[0] + size * 0.5, tile[1] + size * 0.5],
            Status::Completed,
            crate::app::kit::MarkSize::Rail,
            colors,
        );
        return;
    }
    let Some(agent) = state.activity.agents.get(item.0) else {
        return;
    };
    if state.show_typing_outline(agent) {
        crate::app::kit::row_focus_ring(scene, rect, colors);
    } else if contains(rect, pointer) {
        shape(scene, rect, 12.0, tokens::row_hover(colors.dark), NONE);
    }
    let process = agent_tile(state, agent);
    let status = PanelsState::agent_status(agent)
        .map(|status| crate::app::kit::lifecycle_mark(status).unwrap_or(status));
    let size = crate::app::icon_metrics::TILE_RAIL;
    let at = [
        rect[0] + (rect[2] - size) * 0.5,
        rect[1] + (rect[3] - size) * 0.5,
    ];
    // The rail carries the shared state silhouette.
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
    let [x, y, w, _] = rect;
    let hovered = contains(rect, pointer);
    let Some(agent) = state.activity.agents.get(item.0) else {
        return;
    };
    let focused = state.show_typing_outline(agent);
    if focused {
        shape(
            scene,
            rect,
            tokens::RADIUS_LENS,
            tokens::line_select(colors.accent, colors.dark),
            NONE,
        );
        crate::app::kit::row_focus_ring(scene, rect, colors);
    } else if hovered
        || (state.focus == Some(PanelFocus::Sidebar)
            && state.keyboard_focus
            && state
                .agent_keyboard
                .as_ref()
                .is_some_and(|selected| selected.matches(agent)))
    {
        shape(
            scene,
            rect,
            colors.metrics.radius,
            tokens::row_hover(colors.dark),
            NONE,
        );
    }
    let t2 = tokens::text_secondary(colors.dark);
    let title = labels.get(item.0).map_or("", String::as_str);
    let base_title = title.split(super::SEPARATOR).next().unwrap_or(title);
    let mut detail = state.agent_second_line(agent, base_title);
    if let Some(progress) = state.task_progress(agent).filter(|_| {
        agent
            .owned_tasks
            .as_ref()
            .is_none_or(|t| t.count <= super::owned_tasks::BAR_OVER)
    }) {
        detail = if detail.is_empty() {
            progress
        } else {
            format!("{progress} · {detail}")
        };
    }
    let process = agent_tile(state, agent);
    let tile_size = crate::app::icon_metrics::TILE_ROW;
    let indent = (agent.depth as f32 * INDENT).min((w - 114.0).max(0.0));
    let tile_x = x + 8.0 + indent;
    super::draw::tile(
        scene,
        [tile_x, y + (AGENT_ROW - tile_size) * 0.5],
        tile_size,
        Some(&process),
        None,
        colors.sidebar,
        colors,
        appearance,
    );
    let text_x = tile_x + tile_size + 10.0;
    let right = x + w - 8.0;
    let full_w = (right - text_x).max(0.0);
    let muted = if hovered { t2 } else { colors.sidebar_muted };
    use crate::app::kit::{self, Weight};

    let status = PanelsState::agent_status(agent).filter(|_| appearance.show_status);
    let title_size = colors.metrics.name_size().min(17.0);
    let subtitle_size = colors.metrics.info_size().min(16.0);
    let full_w = kit::trailing_tab_mark(scene, [text_x, y, full_w, AGENT_ROW], status, colors);
    kit::state_row(
        scene,
        [text_x, y + 4.0, full_w, 19.0],
        title,
        None,
        title_size,
        false,
        colors,
    );
    scene.text(UiText {
        rect: [text_x, y + 23.0, full_w, 17.0],
        text: kit::fit_end(&detail, subtitle_size, Weight::Regular, full_w),
        color: muted,
        size: subtitle_size,
        ..UiText::default()
    });
    if let Some(away) = state.agent_away_line(agent) {
        scene.text(UiText {
            rect: [text_x, y + 41.0, full_w, 15.0],
            text: away,
            color: muted,
            size: subtitle_size,
            ellipsize_middle: true,
            ..UiText::default()
        });
    }
    super::owned_tasks::draw_bar(
        scene,
        agent,
        [text_x, y + rect[3] - 11.0, full_w, 3.0],
        colors,
    );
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
