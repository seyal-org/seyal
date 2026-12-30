//! What kind of request started a task. `agent.task` is the one path that starts work on an
//! agent; `agent.handover` and `agent.delegate` build a task request and run it with their own
//! shape, which keeps their wording, limits and result handling.

/// Who asked: the shape never changes how work is delivered, only what is wrapped around it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shape {
    Task,
    Handover,
    Delegate,
}

impl Shape {
    /// The label a task row carries (`agent.handovers` lists the handover ones).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Shape::Task => "task",
            Shape::Handover => "handover",
            Shape::Delegate => "delegate",
        }
    }

    pub(crate) fn from_label(label: &str) -> &'static str {
        match label {
            "handover" => "handover",
            "delegate" => "delegate",
            _ => "task",
        }
    }

    /// First line of the prompt the receiver gets.
    pub(crate) fn header(self, id: &str, from: &str) -> String {
        match self {
            Shape::Handover => format!("Handover from {from} (task {id})."),
            _ => format!("Task {id} from {from}."),
        }
    }

    pub(crate) fn no_pack_message(self) -> &'static str {
        match self {
            Shape::Handover => {
                "this grant does not allow context.pack, so a handover cannot carry files or a recap"
            }
            _ => "this grant does not allow context.pack, so a task cannot carry files or a recap",
        }
    }
}

/// Attach a selected result without adding a trailing separator. The exact final prompt
/// is the input to both the driver and the submission digest, including on a follow-up.
pub(super) fn attach_result(prompt: &mut String, id: &str, body: &str) {
    prompt.push_str(&format!(
        "\n--- {id} ---\n{}",
        super::sanitize(body, 4096, true)
    ));
    prompt.truncate(prompt.trim_end().len());
}

#[cfg(test)]
mod tests {
    #[test]
    fn generated_context_does_not_leave_provider_trimmed_whitespace() {
        let mut text = "Task t3 from lead.".to_owned();
        super::attach_result(&mut text, "t1", "sum-24\n");
        super::attach_result(&mut text, "t2", "count-3 \n\n");
        assert_eq!(
            text,
            "Task t3 from lead.\n--- t1 ---\nsum-24\n--- t2 ---\ncount-3"
        );
        super::attach_result(&mut text, "t4", "\n\t");
        assert!(text.ends_with("--- t4 ---"));
    }
}
