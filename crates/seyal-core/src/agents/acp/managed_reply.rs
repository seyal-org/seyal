use std::collections::HashSet;

const REPLY_LIMIT: usize = 64 * 1024;

pub(super) fn append_reply_chunk(
    reply: &mut String,
    current: &mut Option<String>,
    seen: &mut HashSet<String>,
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
        reply.clear();
    }
    for ch in text.chars() {
        if reply.len().saturating_add(ch.len_utf8()) > REPLY_LIMIT {
            break;
        }
        reply.push(ch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_message_replaces_reply_and_reused_id_is_rejected() {
        let (mut reply, mut current, mut seen) = (String::new(), None, HashSet::new());
        append_reply_chunk(&mut reply, &mut current, &mut seen, Some("m1"), "progress").unwrap();
        append_reply_chunk(&mut reply, &mut current, &mut seen, Some("m1"), " only").unwrap();
        assert_eq!(reply, "progress only");
        append_reply_chunk(&mut reply, &mut current, &mut seen, Some("m2"), "final").unwrap();
        assert_eq!(reply, "final");
        assert!(
            append_reply_chunk(&mut reply, &mut current, &mut seen, Some("m1"), "stale").is_err()
        );
        assert_eq!(reply, "final");
    }

    #[test]
    fn omitted_message_id_is_tolerated() {
        let (mut reply, mut current, mut seen) = (String::new(), None, HashSet::new());
        append_reply_chunk(&mut reply, &mut current, &mut seen, None, "first").unwrap();
        append_reply_chunk(&mut reply, &mut current, &mut seen, None, " second").unwrap();
        assert_eq!(reply, "first second");
    }
}
