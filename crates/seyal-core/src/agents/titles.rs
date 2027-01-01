//! Display titles for agent panes use explicit assignments and OSC metadata.

use std::path::Path;

use super::{Runtime, err};
use crate::{proto::ErrorBody, sync::LockExt};
use serde_json::Value;

const TITLE_CHARS: usize = 40;

#[derive(Default)]
struct AutomaticName(String);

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

#[derive(Default)]
pub(crate) struct PaneAgentTitle {
    pub generated: bool,
    pub assignment: Option<String>,
    pub fallback: Option<String>,
    pub renamed: Option<String>,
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

    pub(super) fn remember_automatic_agent_name(&self, reply: &Value) {
        if let Some((name, session)) = reply["agent"].as_str().zip(reply["session"].as_str()) {
            self.x_per_of(name, session, |per| {
                per.slots.get_mut::<AutomaticName>().0 = name.into()
            });
        }
    }

    pub(crate) fn pane_agent_title(
        &self,
        pane: &str,
        session: &str,
        manual_title: Option<&str>,
        cwd: Option<&str>,
    ) -> PaneAgentTitle {
        let agents = self.agents.locked();
        let Some(agent) = agents
            .values()
            .find(|a| a.session == session && a.pane.as_deref() == Some(pane))
        else {
            return PaneAgentTitle::default();
        };
        let original = self.x_inner(|inner| {
            let per = inner
                .per
                .get(&agent.name)
                .filter(|p| p.session == session)?;
            per.slots.get::<AutomaticName>().map(|name| name.0.clone())
        });
        let generated = original
            .as_deref()
            .is_some_and(|original| manual_title == Some(original));
        if manual_title.is_some() && !generated {
            return PaneAgentTitle::default();
        }
        let renamed = original
            .filter(|name| name != &agent.name)
            .map(|_| agent.name.clone());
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
        let kind = agent.kind.clone();
        drop(agents);
        let assignment = assignment.map(|title| self.scrub_text(&title));
        let fallback = cwd
            .and_then(|cwd| Path::new(cwd).file_name().and_then(|n| n.to_str()))
            .and_then(|folder| short_title(&self.scrub_text(&format!("{kind} in {folder}"))))
            .or_else(|| short_title(&kind));
        PaneAgentTitle {
            generated,
            assignment,
            fallback,
            renamed,
        }
    }
}
