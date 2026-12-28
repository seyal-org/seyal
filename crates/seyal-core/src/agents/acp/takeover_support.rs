use serde_json::{Value, json};

pub(super) fn takeover_receipt(
    name: &str,
    run_id: &str,
    session: &str,
    pane: Option<&str>,
    durable: bool,
) -> Value {
    let attached = pane.is_some() && durable;
    json!({"agent":name,"run_id":run_id,"session":session,"pane":pane,
        "driver":"pty","attached":attached,"continuity_confirmed":false,
        "receipt_state":if attached { "attached" } else { "uncertain" },
        "reason":if attached { Value::Null } else { json!(if pane.is_none() { "pane_attachment_unconfirmed" } else { "attachment_persistence_unconfirmed" }) }})
}

pub(super) fn safe_provider_session(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= 1024
        && !session.starts_with('-')
        && session.trim() == session
        && !session.chars().any(char::is_control)
}

pub(super) fn validate_resolved_argv(argv: &[String]) -> Result<(), crate::proto::ErrorBody> {
    let bytes = argv.iter().map(String::len).sum::<usize>();
    if argv.is_empty()
        || argv.len() > 128
        || bytes > 16 * 1024
        || argv
            .iter()
            .any(|part| part.is_empty() || part.len() > 4096 || part.contains('\0'))
    {
        return Err(crate::runtime::err(
            "invalid_profile",
            "resolved ACP takeover command exceeds its argv limits",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{safe_provider_session, takeover_receipt};

    #[test]
    fn provider_session_is_a_single_safe_literal_operand() {
        assert!(safe_provider_session("provider-session-42"));
        assert!(!safe_provider_session(""));
        assert!(!safe_provider_session("--resume"));
        assert!(!safe_provider_session(" provider"));
        assert!(!safe_provider_session("provider\n--other"));
    }

    #[test]
    fn unconfirmed_attachment_is_not_reported_as_attached() {
        let receipt = takeover_receipt("worker", "run-id", "pty-session", Some("pane-7"), false);
        assert_eq!(receipt["attached"], false);
        assert_eq!(receipt["receipt_state"], "uncertain");
        assert_eq!(receipt["session"], "pty-session");
        assert_eq!(receipt["pane"], "pane-7");
        assert_eq!(receipt["continuity_confirmed"], false);
    }
}
