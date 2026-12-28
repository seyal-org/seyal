use std::collections::HashSet;

use crate::{runtime::Runtime, sync::LockExt};

impl Runtime {
    /// Full reply text is volatile and belongs only to the exact currently settled adapter turn.
    pub(crate) fn exact_acp_reply(
        &self,
        run_id: &str,
        generation: Option<u64>,
    ) -> Option<(String, u64, bool)> {
        let (reply, generation, truncated) = {
            let agents = self.agents.locked();
            let agent = agents.values().find(|agent| agent.run.id == run_id)?;
            let session = agent.session.as_str();
            let agent_generation = agent.submission_generation;
            let registry = self.acp.lock().unwrap_or_else(|poison| poison.into_inner());
            let managed = registry.by_run.get(run_id).filter(|managed| {
                managed.session == session
                    && managed.generation == agent_generation
                    && generation.is_none_or(|wanted| managed.generation == wanted)
                    && managed.status == super::Status::Settled
                    && managed.stop_reason.as_deref() == Some("end_turn")
                    && !managed.reply.is_empty()
            })?;
            (
                managed.reply.clone(),
                managed.generation,
                managed.reply_truncated,
            )
        };
        let (reply, truncated) = scrub_reply(self, &reply, truncated);
        Some((reply, generation, truncated))
    }
}

fn scrub_reply(rt: &Runtime, reply: &str, source_truncated: bool) -> (String, bool) {
    let scrubbed = rt.scrub_text(reply);
    let truncated = source_truncated || scrubbed.len() > REPLY_LIMIT;
    (crate::platform::clip(&scrubbed, REPLY_LIMIT), truncated)
}

const REPLY_LIMIT: usize = 64 * 1024;

pub(super) fn safe_chunk(text: &str) -> (String, bool) {
    let (redacted, _) = crate::agents::manifest::redact(text);
    let overflow = redacted.len() > REPLY_LIMIT;
    (
        crate::agents::sanitize(&redacted, REPLY_LIMIT, true),
        overflow,
    )
}

pub(super) fn append_reply_chunk(
    reply: &mut String,
    current: &mut Option<String>,
    seen: &mut HashSet<String>,
    truncated: &mut bool,
    message_id: Option<&str>,
    text: &str,
) -> Result<(), ()> {
    if let Some(message_id) = message_id
        && current.as_deref() != Some(message_id)
    {
        if seen.contains(message_id) {
            return Err(());
        }
        if let Some(previous) = current.replace(message_id.into()) {
            seen.insert(previous);
        }
        *truncated = false;
        reply.clear();
    }
    if *truncated {
        return Ok(());
    }
    for ch in text.chars() {
        if reply.len().saturating_add(ch.len_utf8()) > REPLY_LIMIT {
            *truncated = true;
            break;
        }
        reply.push(ch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scrub_reply_catches_joined_chunk_literals_and_byte_clamps_unicode() {
        let rt = Runtime::new();
        rt.call("privacy.config", json!({"redact":["split-secret"]}))
            .unwrap();
        let joined = "before split-".to_owned() + "secret after";
        let (clean, truncated) = scrub_reply(&rt, &joined, false);
        assert_eq!(clean, "before *** after");
        assert!(!truncated);

        let (clean, truncated) = scrub_reply(&rt, &"x".repeat(25 * 1024), false);
        assert_eq!(clean.len(), 25 * 1024);
        assert!(!truncated);

        let (clean, truncated) = scrub_reply(&rt, &"x".repeat(REPLY_LIMIT), false);
        assert_eq!(clean.len(), REPLY_LIMIT);
        assert!(!truncated);

        let (clean, truncated) = scrub_reply(&rt, &"é".repeat(REPLY_LIMIT / 2 + 1), false);
        assert!(clean.len() <= REPLY_LIMIT);
        assert!(clean.is_char_boundary(clean.len()));
        assert!(truncated);
    }

    #[test]
    fn new_message_replaces_reply_and_reused_id_is_rejected() {
        let (mut reply, mut current, mut seen, mut truncated) =
            (String::new(), None, HashSet::new(), false);
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m1"),
            "progress",
        )
        .unwrap();
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m1"),
            " only",
        )
        .unwrap();
        assert_eq!(reply, "progress only");
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m2"),
            "final",
        )
        .unwrap();
        assert_eq!(reply, "final");
        assert!(
            append_reply_chunk(
                &mut reply,
                &mut current,
                &mut seen,
                &mut truncated,
                Some("m1"),
                "stale"
            )
            .is_err()
        );
        assert_eq!(reply, "final");
    }

    #[test]
    fn omitted_message_id_is_tolerated() {
        let (mut reply, mut current, mut seen, mut truncated) =
            (String::new(), None, HashSet::new(), false);
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            None,
            "first",
        )
        .unwrap();
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            None,
            " second",
        )
        .unwrap();
        assert_eq!(reply, "first second");
    }

    #[test]
    fn overflow_latches_until_the_next_message() {
        let (mut reply, mut current, mut seen, mut truncated) =
            (String::new(), None, HashSet::new(), false);
        let prefix = "a".repeat(REPLY_LIMIT - 3);
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m1"),
            &format!("{prefix}🦊"),
        )
        .unwrap();
        assert!(truncated);
        assert_eq!(reply.len(), REPLY_LIMIT - 3);
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m1"),
            "later",
        )
        .unwrap();
        assert_eq!(reply.len(), REPLY_LIMIT - 3);
        append_reply_chunk(
            &mut reply,
            &mut current,
            &mut seen,
            &mut truncated,
            Some("m2"),
            "new",
        )
        .unwrap();
        assert!(!truncated);
        assert_eq!(reply, "new");
    }

    #[test]
    fn one_oversized_chunk_remains_marked_truncated_after_bounding() {
        let (text, overflow) = safe_chunk(&"x".repeat(REPLY_LIMIT + 1));
        assert!(overflow);
        assert!(text.len() <= REPLY_LIMIT);
    }
}
