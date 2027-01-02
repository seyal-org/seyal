//! Give an agent what you see (D12): selected text, or the output of a finished command, goes to
//! an agent with a sentence. The card shows exactly what is sent; text that is cut off is not
//! sent, control and hidden characters are removed. Nothing here has its own way to send: a
//! working agent gets it through `agent.queue_reply` when it is done, a free one through
//! `agent.prompt` now, and a new agent is started by `agent.start` in its own worktree.

use super::*;
use form::{Choice, Control, Field, Form, Kind};

/// Bytes of the lines themselves. `agent.queue_reply` keeps 4096 bytes in all, so the sentence
/// and the joints between lines fit beside this.
const BUDGET: usize = 3000;
/// Bytes of the sentence.
const SENTENCE: usize = 500;
/// The most agents listed.
const MAX_AGENTS: usize = 40;
/// The most kinds offered as a new agent.
const MAX_KINDS: usize = 6;
/// A waiting message is one line: this stands where a line ended.
const BREAK: &str = " \u{23CE} ";

/// The lines that would be sent, and how many were left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lines {
    pub kept: Vec<String>,
    /// Lines (and the rest of a line cut short) that are not sent.
    pub cut: usize,
    pub total: usize,
}

impl Lines {
    pub(super) fn text(&self, one_line: bool) -> String {
        if one_line {
            self.kept
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(BREAK)
        } else {
            self.kept.join("\n")
        }
    }
}

/// Characters that are not shown or that hide what is shown: controls (but for line breaks and
/// tabs) and Core's one list of invisible characters.
fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || seyal_protocol::text::is_invisible(c)
}

/// `text` as it will be sent: no control characters, tabs as spaces, whole lines up to the budget.
pub(super) fn prepare(text: &str) -> Lines {
    // What Core's waiting-message path would strip anyway is stripped here, so the card is exact.
    let text = seyal_protocol::text::strip_url_userinfo(text);
    let clean: String = text
        .chars()
        .filter(|c| !hidden(*c) || *c == '\r')
        .collect::<String>()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    let all: Vec<&str> = clean.trim_end_matches('\n').split('\n').collect();
    let total = if clean.trim().is_empty() {
        0
    } else {
        all.len()
    };
    let mut out = Lines {
        total,
        ..Lines::default()
    };
    let mut used = 0usize;
    for (at, line) in all.iter().take(total).enumerate() {
        let line = line.trim_end();
        let need = line.len() + BREAK.len();
        if used + need > BUDGET {
            if out.kept.is_empty() {
                let room = BUDGET - BREAK.len();
                let at_boundary = line.floor_char_boundary(room);
                out.kept.push(line[..at_boundary].to_owned());
                out.cut = total - at;
            } else {
                out.cut = total - at;
            }
            break;
        }
        used += need;
        out.kept.push(line.to_owned());
    }
    out
}

/// Whether giving an unsent message erased it: its whole text went to an agent that was there.
fn whole_kept(give: &Give, timing: Timing) -> bool {
    timing != Timing::New && give.chosen.cut == 0
}

/// How an agent takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    /// Working: it is queued until the agent is done; Send Now also offered.
    Working,
    /// Waiting on a question or approval: queued only, never typed into it.
    Asking,
    /// Free, or its state cannot be told: sent now.
    Now,
    /// A new agent in its own worktree.
    New,
}

impl Timing {
    fn wire(self) -> &'static str {
        match self {
            Timing::Working => "working",
            Timing::Asking => "asking",
            Timing::Now => "now",
            Timing::New => "new",
        }
    }
    fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "working" => Timing::Working,
            "asking" => Timing::Asking,
            "now" => Timing::Now,
            "new" => Timing::New,
            _ => return None,
        })
    }
    /// The message waits as one line.
    fn waits(self) -> bool {
        matches!(self, Timing::Working | Timing::Asking)
    }
}

/// What the card keeps beside its fields.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Give {
    /// Send Now was pressed (the second button).
    pub now: bool,
    pub chosen: Lines,
    /// The whole output of the command, when the card was opened on a selection of it.
    pub whole: Option<Lines>,
    /// The agent kind a new agent starts as, and the repository it gets its own copy of.
    pub new_kinds: Vec<String>,
    pub repo: Option<String>,
    /// Where the lines come from, when the pane is marked (D12.3).
    pub origin: Option<String>,
    /// The message that was not sent that these lines are: it is removed once they were given.
    pub unsent: Option<(String, u64)>,
}

fn word(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn agent_choices(agents: &Value, give: &Give) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::new();
    for a in agents.as_array().into_iter().flatten().take(MAX_AGENTS) {
        let Some(name) = a["agent"].as_str().map(|n| panels::plain(n, 48)) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let state = a["state"].as_str().unwrap_or("unknown");
        let kind = a["kind"].as_str().map(|k| panels::plain(k, 32));
        let (timing, refused, badge, note) = if a["process"]["exited"] == true {
            (Timing::Now, Some("Exited"), None, "Exited")
        } else {
            match state {
                "failed" => (Timing::Now, Some("Failed"), None, "Failed"),
                "working" => (Timing::Working, None, Some("When it is done"), "Working"),
                "blocked" => (
                    Timing::Asking,
                    None,
                    Some("When it is done"),
                    "Waiting for you",
                ),
                _ if a["approval_pending"] == true => (
                    Timing::Asking,
                    None,
                    Some("When it is done"),
                    "Waiting for an approval",
                ),
                "idle" | "done" => (Timing::Now, None, Some("Now"), "Free"),
                _ => (Timing::Now, None, Some("Now"), "State not known"),
            }
        };
        let value = json!({"agent": a["agent"], "run_id": a["run_id"], "t": timing.wire()});
        let mut choice = Choice::new(value.to_string(), name);
        let mut detail: Vec<String> = kind.into_iter().collect();
        detail.push(note.to_owned());
        choice.detail = Some(detail.join(", "));
        choice.badge = badge.map(str::to_owned);
        choice.disabled = refused.is_some();
        out.push(choice);
    }
    // Working agents first, then those that wait on a question, then the free ones; a stable
    // sort keeps Core's order within each. Agents that cannot take it go last.
    out.sort_by_key(|c| (c.disabled, rank(c)));
    // One row for each installed kind, so the row says which agent will start.
    match (&give.repo, give.new_kinds.is_empty()) {
        (Some(_), false) => {
            for kind in give.new_kinds.iter().take(MAX_KINDS) {
                let mut fresh = Choice::new(
                    json!({"t": "new", "kind": kind}).to_string(),
                    format!("New {}", panels::plain(kind, 32)),
                );
                fresh.badge = Some("Now".into());
                fresh.detail = Some("In its own copy of the project".into());
                out.push(fresh);
            }
        }
        (repo, _) => {
            let mut fresh = Choice::new(json!({"t": "new"}).to_string(), "New agent");
            fresh.detail = Some(
                if repo.is_none() {
                    "Not in a git repository, so no copy can be made"
                } else {
                    "No agent is installed"
                }
                .into(),
            );
            fresh.disabled = true;
            out.push(fresh);
        }
    }
    out
}

/// Working agents come first in the list, then waiting ones, then the rest.
fn rank(choice: &Choice) -> u8 {
    let timing = serde_json::from_str::<Value>(&choice.value)
        .ok()
        .and_then(|v| v["t"].as_str().and_then(Timing::parse));
    match timing {
        Some(Timing::Working) => 0,
        Some(Timing::Asking) => 1,
        _ => 2,
    }
}

/// The row the card starts on: the agent the lines come from when it can take them (they are
/// its request or its words), otherwise the free one, otherwise the first that can take them.
fn first_pick(choices: &[Choice], from: Option<&str>) -> usize {
    let usable = |c: &Choice| !c.disabled;
    let named = |c: &Choice| {
        from.is_some_and(|name| {
            serde_json::from_str::<Value>(&c.value)
                .ok()
                .is_some_and(|v| v["agent"] == name)
        })
    };
    let free = |c: &Choice| {
        serde_json::from_str::<Value>(&c.value)
            .ok()
            .is_some_and(|v| v["t"] == "now" && v["agent"].is_string())
    };
    choices
        .iter()
        .position(|c| usable(c) && named(c))
        .or_else(|| choices.iter().position(|c| usable(c) && free(c)))
        .or_else(|| choices.iter().position(usable))
        .unwrap_or(0)
}

/// The picked agent's timing and name.
fn picked(form: &Form) -> Option<(Timing, Value)> {
    let value: Value = serde_json::from_str(
        &form
            .fields
            .iter()
            .find(|f| f.key == "agent")?
            .picked()?
            .value,
    )
    .ok()?;
    Some((Timing::parse(value["t"].as_str()?)?, value))
}

/// Brings the card in step with the chosen agent and the switch: the lines shown are the lines
/// sent, the buttons say when they go.
pub(super) fn changed(form: &mut Form) {
    let Kind::Give(give) = &form.kind else { return };
    let give = give.clone();
    let timing = picked(form).map_or(Timing::Now, |(t, _)| t);
    let whole = form.fields.iter().any(|f| f.key == "all" && f.on);
    let lines = match (&give.whole, whole) {
        (Some(all), true) => all,
        _ => &give.chosen,
    };
    let mut help = vec!["Only these lines are sent".to_owned()];
    if lines.cut > 0 {
        help.push(format!(
            "{} cut off and not sent",
            word(lines.cut, "line is", "lines are")
        ));
    }
    if timing.waits() {
        help.push(
            format!("A message that waits is one line: breaks show as{BREAK}").replace("  ", " "),
        );
    }
    if let Some(origin) = &give.origin {
        help.push(origin.clone());
    }
    if let Some(field) = form.fields.iter_mut().find(|f| f.key == "lines") {
        field.text = lines.text(timing.waits());
        field.help = Some(help.join(". "));
    }
    form.title = format!(
        "Give {} to an agent",
        word(
            lines
                .kept
                .len()
                .max(lines.total - lines.cut.min(lines.total)),
            "line",
            "lines"
        )
    );
    match timing {
        Timing::Working => {
            form.submit = "Send When Done".into();
            form.also = Some("Send Now".into());
        }
        Timing::Asking => {
            form.submit = "Send When Done".into();
            form.also = None;
        }
        Timing::Now => {
            form.submit = "Send Now".into();
            form.also = None;
        }
        Timing::New => {
            form.submit = "Start Agent".into();
            form.also = None;
        }
    }
    let stops = form.submit_stop();
    form.focus = form.focus.min(stops);
}

impl App {
    /// The Edit menu's Give to Agent…: the selected text, else the chosen or newest command's output.
    pub(super) fn give_to_agent(&mut self) {
        let Some(session) = self.active_session().map(str::to_owned) else {
            return self.confirm("Open a terminal first");
        };
        let selected = self.call("session.selection", json!({"session": session}))["text"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let command = self.command_for_keys();
        let whole = |app: &mut App| {
            command.as_ref().and_then(|(s, id)| {
                app.read_command(s, Some(*id), command_results::Part::Output)
                    .ok()
                    .map(|c| prepare(&c.text))
                    .filter(|l| l.total > 0)
            })
        };
        if !selected.trim().is_empty() {
            let chosen = prepare(&selected);
            let whole = whole(self);
            return self.open_give(chosen, whole);
        }
        match whole(self) {
            Some(lines) => self.open_give(lines, None),
            None => self.confirm("Select some text, or finish a command, to give to an agent"),
        }
    }

    /// A capture scene: the card on synthetic lines. `text` is the lines, `whole` a count of
    /// output lines for the "All of the output" switch, `origin` the marked pane's words.
    pub(super) fn give_scene(&mut self, v: &Value) {
        let text = v["text"].as_str().unwrap_or("");
        let whole = v["whole"].as_u64().map(|n| {
            prepare(
                &(1..=n)
                    .map(|i| format!("output line {i}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        });
        self.open_give(prepare(text), whole);
        if let Some(form) = self.form.as_mut()
            && let Kind::Give(give) = &mut form.kind
        {
            if let Some(origin) = v["origin"].as_str() {
                give.origin = Some(origin.to_owned());
            }
            changed(form);
        }
    }

    /// Send to Another Agent on a message that was not sent: the same card, on its text. The
    /// message is erased once the text was given, not before.
    pub(super) fn give_unsent(&mut self, agent: &str, id: u64, text: &str) {
        self.open_give(prepare(text), None);
        if let Some(form) = self.form.as_mut()
            && let Kind::Give(give) = &mut form.kind
        {
            give.unsent = Some((agent.to_owned(), id));
        }
    }

    /// What a workflow run's pane shows, given to an agent chosen there.
    pub(in crate::app) fn give_run_text(&mut self, text: &str) {
        let lines = prepare(text);
        if lines.total == 0 {
            return self.confirm("The run has not printed anything yet");
        }
        self.open_give(lines, None);
    }

    fn open_give(&mut self, chosen: Lines, whole: Option<Lines>) {
        if chosen.total == 0 {
            return self.confirm("There is nothing to give");
        }
        let pane = self.panels.pane_metadata(&self.focused);
        let repo = pane.and_then(|p| p.repo.clone());
        let origin = pane.and_then(|p| {
            let env = p.environment.as_ref()?;
            let server = p.host.clone().unwrap_or_else(|| p.title.clone());
            Some(format!(
                "These lines come from {} (marked {}) and go to a local agent",
                panels::plain(&server, 80),
                env.display
            ))
        });
        let presets = self.call("agent.presets", json!({}));
        let new_kinds: Vec<String> = presets
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["installed"] == true)
            .filter_map(|p| p["kind"].as_str().map(str::to_owned))
            .collect();
        let give = Give {
            now: false,
            chosen,
            whole,
            new_kinds,
            repo,
            origin,
            unsent: None,
        };
        let agents = self.call("agent.list", json!({}));
        let choices = agent_choices(&agents, &give);
        let mut lines = Field::new(
            "lines",
            "Lines",
            Control::Multiline {
                max_bytes: 2 * BUDGET,
                rows: 5,
            },
        );
        // Only read: nothing to fill in, so no "(optional)" beside it.
        lines.read_only = true;
        let mut fields = vec![lines];
        if let Some(all) = &give.whole {
            let mut toggle = Field::new(
                "all",
                &format!("All of the output, {}", word(all.total, "line", "lines")),
                Control::Toggle,
            );
            toggle.optional = true;
            fields.push(toggle);
        }
        let mut say = Field::new("say", "Say", Control::Text);
        say.optional = true;
        say.placeholder = Some("Say what to do with it".into());
        fields.push(say);
        let from = self
            .panels
            .pane_metadata(&self.focused)
            .and_then(|p| p.agent.as_ref().map(|a| a.name.clone()));
        let first = first_pick(&choices, from.as_deref());
        let mut agent = Field::new("agent", "Give it to", Control::Pick(choices));
        agent.index = first;
        fields.push(agent);
        let mut form = Form::new("agent.queue_reply", "Give to an agent", "Send Now", fields);
        form.kind = Kind::Give(Box::new(give));
        changed(&mut form);
        // The sentence is what a person types; the lines are only read.
        if let Some(at) = form.fields.iter().position(|f| f.key == "say") {
            form.focus = at;
        }
        self.form = Some(form);
        self.set_overlay(Overlay::Palette);
        self.force_dirty = true;
    }

    /// Runs the card: one of the existing actions, with the text the card shows.
    pub(in crate::app) fn give_run(&mut self, form: Form) {
        let Kind::Give(give) = &form.kind else { return };
        let Some((timing, value)) = picked(&form) else {
            return;
        };
        let say = form
            .fields
            .iter()
            .find(|f| f.key == "say")
            .map(|f| {
                f.text
                    .trim()
                    .chars()
                    .filter(|c| !hidden(*c) && *c != '\n')
                    .collect::<String>()
            })
            .unwrap_or_default();
        if say.len() > SENTENCE {
            return self.give_refused(
                format!("Keep the sentence under {SENTENCE} characters"),
                "say",
            );
        }
        let body = form
            .fields
            .iter()
            .find(|f| f.key == "lines")
            .map(|f| f.text.clone())
            .unwrap_or_default();
        let text = match (say.is_empty(), timing.waits()) {
            (true, _) => body,
            (false, true) => format!("{say}{BREAK}{body}"),
            (false, false) => format!("{say}\n\n{body}"),
        };
        if timing != Timing::New && self.give_changed(&form, &give.clone()) {
            return;
        }
        let (method, params) = match timing {
            Timing::New => {
                let kind = value["kind"]
                    .as_str()
                    .filter(|k| give.new_kinds.iter().any(|n| n == k));
                let (Some(repo), Some(kind)) = (&give.repo, kind) else {
                    return self
                        .give_refused("No copy of the project can be made here".into(), "agent");
                };
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                (
                    "agent.start",
                    json!({"kind": kind, "cwd": repo, "placement": "tab", "prompt": text,
                           "worktree": {"repo": repo, "name": format!("give-{stamp}")}}),
                )
            }
            _ if give.now || !timing.waits() => (
                "agent.prompt",
                json!({"agent": value["agent"], "text": text}),
            ),
            _ => (
                "agent.queue_reply",
                json!({"agent": value["agent"], "text": text}),
            ),
        };
        let who = value["agent"]
            .as_str()
            .map_or_else(|| "a new agent".into(), |n| panels::plain(n, 48));
        match self.rt.call(method, params) {
            Ok(_) => {
                // The message is erased only once its whole text was typed or queued for an agent
                // that was there: a cut text, or a new agent whose prompt is typed later, keeps it.
                let whole = whole_kept(give, timing);
                if let Some((agent, id)) = give.unsent.as_ref().filter(|_| whole) {
                    let _ = self
                        .rt
                        .call("agent.queue_remove", json!({"agent": agent, "id": id}));
                    self.waiting
                        .gone
                        .retain(|g| !(g.agent == *agent && g.id == *id));
                }
                self.form = None;
                self.set_overlay(Overlay::None);
                self.confirm(match method {
                    "agent.queue_reply" => format!("{who} gets it when it is done"),
                    "agent.start" => "Started a new agent in its own copy".to_owned(),
                    _ => format!("Gave it to {who}"),
                });
                if give.unsent.is_some() && !whole_kept(give, timing) {
                    self.confirm(
                        "The original stays in the notification centre until you remove it",
                    );
                }
                self.force_dirty = true;
            }
            Err(e) => self.give_refused(
                format!(
                    "Couldn\u{2019}t give it: {}",
                    panels::plain(&e.message, 160)
                ),
                "agent",
            ),
        }
    }

    /// The agent, its run or its state changed since the card was made: the list is read again,
    /// the card shows it, and nothing is sent. True when that happened.
    fn give_changed(&mut self, form: &Form, give: &Give) -> bool {
        let agents = self.call("agent.list", json!({}));
        let now = agent_choices(&agents, give);
        let Some(at) = form.fields.iter().position(|f| f.key == "agent") else {
            return false;
        };
        let Some(chosen) = form.fields[at].picked().cloned() else {
            return false;
        };
        if now.iter().any(|c| c.value == chosen.value && !c.disabled) {
            return false;
        }
        let name = |v: &str| {
            serde_json::from_str::<Value>(v)
                .ok()
                .and_then(|v| v["agent"].as_str().map(str::to_owned))
        };
        let wanted = name(&chosen.value);
        let keep = now
            .iter()
            .position(|c| wanted.is_some() && name(&c.value) == wanted && !c.disabled);
        let first = now.iter().position(|c| !c.disabled).unwrap_or(0);
        if let Some(open) = self.form.as_mut()
            && let Some(field) = open.fields.get_mut(at)
        {
            field.control = Control::Pick(now);
            field.index = keep.unwrap_or(first);
            field.error = Some(
                "That agent changed, so nothing was sent. Check the choice and send again".into(),
            );
            changed(open);
            open.focus = at;
        }
        self.force_dirty = true;
        true
    }

    fn give_refused(&mut self, message: String, key: &str) {
        if let Some(form) = self.form.as_mut()
            && let Some(at) = form.fields.iter().position(|f| f.key == key)
        {
            form.fields[at].error = Some(message);
            form.focus = at;
        }
        self.force_dirty = true;
    }
}

#[cfg(test)]
#[path = "give_agent_tests.rs"]
mod tests;
