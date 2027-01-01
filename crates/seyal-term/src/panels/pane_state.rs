use super::{PaneRow, StateMark, Status};

impl PaneRow {
    pub(in crate::app) fn agent_status(&self) -> Option<Status> {
        let agent = self.agent.as_ref()?;
        // A process exit is a pane outcome. A successful exit does not finish its task.
        if self.attention.class == "exited" {
            return Some(Status::Exited);
        }
        if self.status_source.as_deref() == Some("session_exit") {
            return self.status;
        }
        if let Some(mark) = &agent.projection {
            return Some(mark.status);
        }
        if agent.has_projection {
            return None;
        }
        match self.status_source.as_deref() {
            Some("agent_report" | "runtime_approval") => self.status,
            _ if self.attention.class == "stale" => Some(Status::Stale),
            _ => None,
        }
    }

    pub(in crate::app) fn agent_mark(&self) -> Option<&StateMark> {
        let mark = self.agent.as_ref()?.projection.as_ref()?;
        if self.attention.class == "exited"
            || (self.status_source.as_deref() == Some("session_exit")
                && self.status != Some(mark.status))
        {
            return None;
        }
        Some(mark)
    }

    pub(in crate::app) fn agent_rank(&self, status: Status) -> (bool, u8) {
        self.agent_mark()
            .map_or((false, status.priority()), StateMark::rank)
    }

    pub(super) fn agent_label(&self, status: Status) -> String {
        self.agent_mark()
            .map_or_else(|| status.label(), |mark| mark.word.clone())
    }

    pub(super) fn agent_status_detail(&self, status: Status) -> String {
        let mut word = self.agent_label(status);
        if status == Status::Waiting
            && let Some(count) = self
                .wait
                .as_ref()
                .filter(|wait| wait.kind == super::WaitKind::Background)
                .and_then(|wait| wait.background)
                .filter(|count| *count > 0)
        {
            word.push_str(&format!(" on background ({count})"));
        }
        word
    }

    /// What is inferred or unverified about this pane, in words (identity, then attention).
    pub(in crate::app) fn inference_note(&self) -> Option<String> {
        let notes: Vec<String> = [self.identity.note(), self.attention.note()]
            .into_iter()
            .flatten()
            .collect();
        (!notes.is_empty()).then(|| notes.join(". "))
    }

    /// The status word, with when the wait began when Core said (for a spoken name).
    fn status_words(&self, status: Status) -> String {
        let text = self.agent_status_detail(status);
        if let Some(clock) = self
            .wait
            .as_ref()
            .and_then(|w| w.since_unix)
            .map(super::super::agent_ui::clock_text)
        {
            format!("{text} since {clock}")
        } else {
            text
        }
    }

    pub(in crate::app) fn process_description(
        &self,
        show_process: bool,
        show_status: bool,
    ) -> Option<String> {
        let process = self.process.as_deref().filter(|_| show_process);
        let status = self.agent_status().filter(|_| show_status).map(|status| {
            let source = match self.status_source.as_deref() {
                Some("agent_report") => "agent report",
                Some("runtime_approval") => "runtime approval request",
                Some("session_exit") => "session exit",
                _ => return self.status_words(status),
            };
            format!("{} ({source})", self.status_words(status))
        });
        // A pane with no agent: its header words, with how Core knows.
        let status = status.or_else(|| {
            let (_, words) = self.header_status().filter(|_| show_status)?;
            let source = match self.status_source.as_deref() {
                Some("shell_integration") => "shell integration",
                _ => "session exit",
            };
            Some(format!("{words} ({source})"))
        });
        let task = self.agent.as_ref().and_then(|agent| {
            agent.task_id.as_ref().map(|id| {
                let state = agent
                    .task_status
                    .as_ref()
                    .map_or_else(String::new, |status| format!(" · {status}"));
                let sender = agent
                    .task_parent
                    .as_ref()
                    .map_or_else(String::new, |parent| format!(" · from {parent}"));
                let thread = agent
                    .task_thread
                    .as_ref()
                    .map_or_else(String::new, |thread| format!(" · follows task {thread}"));
                format!("Task {id}{state}{sender}{thread}")
            })
        });
        let run = self.agent.as_ref().and_then(|agent| {
            agent.run_id.as_ref().map(|id| {
                let parent = agent
                    .parent_run_id
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · parent run {value}"));
                let root = agent
                    .root_run_id
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · root run {value}"));
                let driver = agent
                    .driver
                    .as_ref()
                    .map_or_else(String::new, |value| format!(" · driver {value}"));
                format!("Run {id}{parent}{root}{driver}")
            })
        });
        let mut details = Vec::new();
        if let Some(process) = process {
            details.push(format!("Process {process}"));
        }
        details.extend(status);
        details.extend(task);
        details.extend(run);
        (!details.is_empty()).then(|| details.join(" · "))
    }
}
