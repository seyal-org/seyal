//! Every way text reaches the system clipboard from the window, through the one `Clipboard`
//! handle, so a failed write is shown to the person and one test stand-in covers them all
//! (#531, #293): the Copy shortcut and menu, hint copy, copy mode, a selection copied on
//! release, and what a program asked for with OSC 52 once the policy allowed it.

use super::*;
use crate::clipboard::Clipboard;

impl App {
    /// Puts `text` on the clipboard. A failure is never dropped: the person sees what could not
    /// be copied and why, and the reason goes to diagnostics.
    pub(super) fn copy_text(
        &mut self,
        clipboard: &mut impl Clipboard,
        what: &str,
        text: &str,
    ) -> bool {
        match clipboard.set_text(text) {
            Ok(()) => true,
            Err(error) => {
                self.internal("clipboard_write_failed", &error.to_string());
                self.failed("Couldn\u{2019}t copy", format!("{what}: {error}"));
                false
            }
        }
    }

    /// Copies a hint (a path, link or other match the overlay found).
    pub(super) fn copy_hint(&mut self, text: &str) {
        if self.copy_text(&mut crate::clipboard::RealClipboard, "The match", text) {
            self.confirm("Copied");
        }
    }

    /// Hands the text Core accepted for the clipboard (a selection copied on release, a request
    /// its policy allowed, an OSC 52 write with `clipboard.remote_write` on) to the system
    /// clipboard. Core keeps the text; the event that announces it carries only a size.
    pub(super) fn deliver_core_clipboard(&mut self, clipboard: &mut impl Clipboard) {
        let latest = match self.rt.call("clipboard.latest", json!({})) {
            Ok(value) => value,
            Err(error) => {
                self.failed("Couldn\u{2019}t copy", error.message);
                return;
            }
        };
        if let Some(text) = latest["text"].as_str().filter(|text| !text.is_empty()) {
            self.copy_text(clipboard, "The copied text", text);
        }
    }

    /// What a batch of Core events means for the clipboard: deliver the newest accepted write
    /// once, and tell the person when a program's write was refused.
    pub(super) fn clipboard_events(&mut self, written: bool, refused_program: bool) {
        if written {
            self.deliver_core_clipboard(&mut crate::clipboard::RealClipboard);
        }
        if refused_program {
            self.confirm(
                "Blocked a program\u{2019}s request to set the clipboard. \
                 Settings > Privacy > Let remote programs set the clipboard allows it.",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::RealClipboard;
    use seyal_core::runtime::Runtime;

    fn app() -> App {
        RealClipboard::reset();
        App::with_runtime(None, Runtime::new())
    }

    fn toast(app: &App) -> String {
        app.notices
            .latest()
            .map(|n| n.text.clone())
            .unwrap_or_default()
    }

    #[test]
    fn a_refused_write_is_shown_with_what_it_was_for_and_leaves_the_clipboard_alone() {
        let mut app = app();
        assert!(app.copy_text(&mut RealClipboard, "The selection", "first"));
        RealClipboard::refuse_writes(true);
        assert!(!app.copy_text(&mut RealClipboard, "The selection", "second"));
        let shown = toast(&app);
        assert!(
            shown.contains("The selection") && shown.contains("not reachable"),
            "{shown}"
        );
        assert_eq!(app.notices.open_errors(), 1);
        assert_eq!(RealClipboard::peek().as_deref(), Some("first"));
    }

    #[test]
    fn a_hint_is_copied_exactly_and_says_so() {
        let mut app = app();
        let hint = "/tmp/dir with spaces/caf\u{e9}\u{65e5}\u{672c}.rs:12:3";
        app.copy_hint(hint);
        assert_eq!(RealClipboard::peek().as_deref(), Some(hint));
        assert_eq!(toast(&app), "Copied");
        RealClipboard::refuse_writes(true);
        app.copy_hint("other");
        assert_eq!(app.notices.open_errors(), 1);
        assert_eq!(RealClipboard::peek().as_deref(), Some(hint));
    }

    #[test]
    fn what_core_accepted_reaches_the_system_clipboard_whole_and_only_then() {
        let mut app = app();
        let text = "line one\n\tline two \u{1f600}\r\nend\n".repeat(1000);
        // Nothing accepted yet: nothing is placed.
        app.deliver_core_clipboard(&mut RealClipboard);
        assert_eq!(RealClipboard::peek(), None);
        app.rt
            .call("clipboard.write", json!({"text": text, "origin":"local"}))
            .unwrap();
        app.deliver_core_clipboard(&mut RealClipboard);
        assert_eq!(RealClipboard::peek().as_deref(), Some(text.as_str()));
        // A write the policy refused never replaces it.
        let refused = app.rt.call(
            "clipboard.write",
            json!({"text": "from a program", "origin":"remote"}),
        );
        assert!(refused.is_err());
        app.deliver_core_clipboard(&mut RealClipboard);
        assert_eq!(RealClipboard::peek().as_deref(), Some(text.as_str()));
    }

    #[test]
    fn core_events_deliver_the_newest_text_and_a_replayed_event_changes_nothing() {
        let mut app = app();
        app.rt
            .call("clipboard.write", json!({"text": "fresh"}))
            .unwrap();
        app.apply_events(json!([
            {"seq":1,"kind":"clipboard.written","data":{"bytes":5},"replayed":true}
        ]));
        assert_eq!(RealClipboard::peek(), None, "an old event is not acted on");
        app.apply_events(json!([
            {"seq":2,"kind":"clipboard.written","data":{"bytes":5,"origin":"local"}}
        ]));
        assert_eq!(RealClipboard::peek().as_deref(), Some("fresh"));
        // Only a program's refused request (it names a session) is announced.
        app.apply_events(json!([
            {"seq":3,"kind":"clipboard.denied","data":{"origin":"remote","bytes":3,"session":null}}
        ]));
        assert_ne!(toast(&app), "Blocked a program");
        app.apply_events(json!([
            {"seq":4,"kind":"clipboard.denied","data":{"origin":"remote","bytes":3,"session":"s1"}}
        ]));
        assert!(toast(&app).starts_with("Blocked a program"));
    }

    #[test]
    fn a_refused_program_write_is_announced_and_an_allowed_one_is_not() {
        let mut app = app();
        app.clipboard_events(false, true);
        assert!(
            toast(&app).starts_with("Blocked a program"),
            "{}",
            toast(&app)
        );
        assert_eq!(
            app.notices.open_errors(),
            0,
            "a refusal is feedback, not an error"
        );
    }
}
