use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct MailSummary {
    pub unread: u64,
    pub unwoken: u64,
    pub detail: String,
}

pub(in crate::app) fn mail_summary(mail: &Value) -> Option<MailSummary> {
    let unread = mail["unread_count"].as_u64()?;
    if unread == 0 {
        return None;
    }
    let unwoken = mail["unwoken_count"].as_u64().unwrap_or(0).min(unread);
    let reason = mail["last_unwoken_reason"]
        .as_str()
        .map(|reason| super::plain(reason, 48))
        .filter(|reason| !reason.is_empty());
    let mut detail = format!("Mail · {unread} unread");
    if unwoken > 0 {
        detail.push_str(&format!(" · {unwoken} not woken"));
        if let Some(reason) = reason {
            detail.push_str(&format!(" ({reason})"));
        }
    }
    Some(MailSummary {
        unread,
        unwoken,
        detail: super::plain(&detail, 140),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mail_summary_is_bounded_and_inert_for_empty_or_malformed_counts() {
        assert!(mail_summary(&json!({"unread_count":0})).is_none());
        assert!(mail_summary(&json!({"unread_count":"2"})).is_none());
        let summary = mail_summary(&json!({
            "unread_count":3,
            "unwoken_count":9,
            "last_unwoken_reason":"hook_event_only"
        }))
        .expect("unread mail has metadata");
        assert_eq!(summary.unread, 3);
        assert_eq!(summary.unwoken, 3);
        assert!(summary.detail.contains("3 unread"));
        assert!(summary.detail.contains("not woken"));
        assert!(summary.detail.contains("hook_event_only"));
        assert!(summary.detail.len() <= 140);
    }
}
