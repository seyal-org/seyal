//! Display titles for agent panes use explicit assignments and OSC metadata.

use std::{cell::Cell, path::Path, sync::Arc};

use super::{Runtime, err};
use crate::{proto::ErrorBody, runtime::CallResult, sync::LockExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const TITLE_CHARS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AgentPlacementTitle {
    Manual,
    Generated,
}

#[derive(Default)]
struct ManuallyRenamed(bool);

impl super::Per {
    pub(super) fn was_manually_renamed(&self) -> bool {
        self.slots
            .get::<ManuallyRenamed>()
            .is_some_and(|renamed| renamed.0)
    }

    pub(super) fn mark_manually_renamed(&mut self) {
        self.slots.get_mut::<ManuallyRenamed>().0 = true;
    }
}

thread_local! {
    // Keep provenance private while the normal pane.title action applies its authorization and
    // saves the text and its origin together.
    static PLACEMENT_TITLE: Cell<Option<(String, AgentPlacementTitle)>> = const { Cell::new(None) };
}

pub(crate) fn placement_title(pane: &str) -> Option<AgentPlacementTitle> {
    PLACEMENT_TITLE.with(|slot| {
        let (expected, source) = slot.take()?;
        (expected == pane).then_some(source)
    })
}

fn display_char(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn plain_title(text: &str) -> String {
    let mut cleaned = String::new();
    // The extra character tells the caller whether it needs to find a whole-word break.
    let mut remaining = TITLE_CHARS + 1;
    let mut needs_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            needs_space = !cleaned.is_empty();
        } else if display_char(c) {
            if std::mem::take(&mut needs_space) {
                cleaned.push(' ');
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
            cleaned.push(c);
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
    cleaned
}

/// A first word too long for the title cannot provide a complete label.
pub(crate) fn short_title(text: &str) -> Option<String> {
    let first_line = text.trim_start().split(['\n', '\r']).next()?;
    let cleaned = plain_title(first_line);
    let mut chars = cleaned.char_indices();
    let Some((limit, _)) = chars.nth(TITLE_CHARS) else {
        return (!cleaned.is_empty()).then_some(cleaned);
    };
    let (last, _) = cleaned[..limit].char_indices().next_back()?;
    let end = if cleaned[last..].starts_with(' ') {
        last
    } else {
        cleaned[..last].rfind(' ')?
    };
    Some(format!("{}…", &cleaned[..end]))
}

pub(crate) struct PaneAgentTitle {
    pub manual: Option<String>,
    pub assignment: Option<String>,
    pub fallback: Option<String>,
}

impl Runtime {
    /// Count Unicode characters, including spaces and punctuation, before masking.
    pub(super) fn task_title(
        &self,
        title: &Value,
        task: &str,
    ) -> Result<Option<String>, ErrorBody> {
        if title.is_null() {
            return Ok(short_title(&self.scrub_text(task)));
        }
        let invalid = || {
            err(
                "invalid_params",
                "title must be a nonblank string of at most 40 characters",
            )
        };
        let text = title.as_str().ok_or_else(invalid)?;
        if text.chars().nth(TITLE_CHARS).is_some() || plain_title(text).is_empty() {
            return Err(invalid());
        }
        let masked = plain_title(&self.scrub_text(text));
        Ok(short_title(&masked))
    }

    pub(in crate::agents) fn set_agent_placement_title(
        self: &Arc<Self>,
        pane: &str,
        name: &str,
        automatic: bool,
    ) -> CallResult {
        struct ResetPlacement;
        impl Drop for ResetPlacement {
            fn drop(&mut self) {
                PLACEMENT_TITLE.with(|slot| slot.set(None));
            }
        }
        let _reset = ResetPlacement;
        let source = if automatic {
            AgentPlacementTitle::Generated
        } else {
            AgentPlacementTitle::Manual
        };
        PLACEMENT_TITLE.with(|slot| slot.set(Some((pane.to_owned(), source))));
        self.call("pane.title", json!({"pane":pane,"title":name}))
    }

    pub(super) fn mark_agent_manually_renamed(&self, name: &str, session: &str) {
        self.x_per_of(name, session, |per| {
            per.mark_manually_renamed();
        });
    }

    pub(crate) fn pane_agent_title(
        &self,
        pane: &str,
        session: &str,
        title_override: Option<&str>,
        placement_title: Option<AgentPlacementTitle>,
        cwd: Option<&str>,
    ) -> Option<PaneAgentTitle> {
        let agents = self.agents.locked();
        let agent = agents
            .values()
            .find(|a| a.session == session && a.pane.as_deref() == Some(pane))?;
        let placement_name = match placement_title {
            Some(AgentPlacementTitle::Manual) => Some(agent.name.clone()),
            Some(AgentPlacementTitle::Generated) => None,
            None => title_override.map(str::to_owned),
        };
        let manual = placement_name.or_else(|| {
            self.x_inner(|inner| {
                let per = inner
                    .per
                    .get(&agent.name)
                    .filter(|p| p.session == session)?;
                per.was_manually_renamed().then(|| agent.name.clone())
            })
        });
        if manual.is_some() {
            return Some(PaneAgentTitle {
                manual,
                assignment: None,
                fallback: None,
            });
        }
        let assignment = if crate::access::acts_for_person(&crate::access::current())
            && self.pack_state("teamwork") == crate::packs::PackState::On
        {
            self.x_team(|team| {
                let (_, task) = team.current_assignment(&agent.name, session)?;
                let ext = task.ext.as_ref()?;
                (ext.run_id.as_deref() == Some(agent.run.id.as_str())
                    && ext
                        .submission
                        .is_none_or(|stamp| stamp == agent.submission_generation))
                .then(|| ext.title.clone())
                .flatten()
            })
        } else {
            None
        };
        // The agent's own name: unnamed agents are named after their kind and made unique, so
        // two of one kind in one folder do not read the same (D2.4).
        let kind = agent.name.clone();
        drop(agents);
        let assignment = assignment.map(|title| self.scrub_text(&title));
        let fallback = cwd
            .and_then(|cwd| Path::new(cwd).file_name().and_then(|n| n.to_str()))
            .and_then(|folder| short_title(&self.scrub_text(&format!("{kind} in {folder}"))))
            .or_else(|| short_title(&self.scrub_text(&kind)));
        Some(PaneAgentTitle {
            manual,
            assignment,
            fallback,
        })
    }
}
