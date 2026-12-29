//! What counts as ready to take text, and which evidence said so. A kind whose screen the profile
//! recognises is ready when its idle rule (or its own report) says so; an observed idle prompt
//! must also have stayed still for the settle window. A screen no rule recognises is never
//! guessed ready (a static tool display must not be typed into): the wait ends at its deadline
//! and says what was last seen.

use serde_json::Value;

use crate::runtime::Runtime;

impl Runtime {
    /// The evidence that `view` is ready for text, or `None` while it is not: `report` (the
    /// agent said so), `rule:<id>` (the profile's idle rule matched and the screen settled) or
    /// `settled` (an observed idle prompt that stayed still).
    pub(crate) fn readiness_evidence(&self, view: &Value) -> Option<String> {
        if !super::ready(view) {
            return None;
        }
        Some(
            match (
                view["lifecycle_source"].as_str(),
                view["detection"]["rule"].as_str(),
            ) {
                (Some("acp"), _) => "acp".to_string(),
                (Some("reported"), _) => "report".to_string(),
                (_, Some(rule)) => format!("rule:{rule}"),
                _ => "settled".to_string(),
            },
        )
    }
}
