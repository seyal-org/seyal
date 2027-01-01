use super::*;

impl Close {
    pub(in crate::runtime::edit_history) fn opened_layout(rt: &Runtime, tab: &str) -> Option<Self> {
        // Undo uses the usual protected close and keeps its standard reopen record for redo.
        let target = CloseTarget::before(rt, "tab.close", &json!({"tab":tab}))?;
        Some(Self {
            expected: target.state(rt),
            target,
            reopen: None,
        })
    }
}
