use super::*;
use crate::clipboard::Clipboard;

impl App {
    /// Puts the focused pane's selected text on the clipboard (nothing when nothing is selected).
    pub(super) fn copy_selection(&mut self, clipboard: &mut impl Clipboard) {
        if self.overlay == Overlay::ChooseLayout {
            if let Some(text) = self
                .layout_picker_editable_line()
                .and_then(|line| line.selected())
            {
                self.copy_text(clipboard, "The selection", &text);
            }
            return;
        }
        // A comment being written has the selection the person means.
        if self.composer_focused() {
            if let Some(text) = self.composer_selection() {
                self.copy_text(clipboard, "The selection", &text);
            }
            return;
        }
        if let Some(session) = self.active_session() {
            let selection = self.call("session.selection", json!({"session":session}));
            if let Some(text) = selection["text"].as_str().filter(|text| !text.is_empty()) {
                self.copy_text(clipboard, "The selection", text);
            }
        }
    }

    pub(super) fn handle_paste(&mut self) {
        self.page_input();
        if self.overlay == Overlay::ChooseLayout {
            if self.layout_picker_editable_line().is_some()
                && let Ok(text) = crate::clipboard::RealClipboard.get_text()
            {
                self.layout_picker_text(&text);
            }
            return;
        }
        if self.composer_focused() {
            return self.composer_paste();
        }
        if self.cx_open() || self.page_has_keys() {
            return self.cx_paste();
        }
        let Some(session) = self.active_session().map(str::to_owned) else {
            return;
        };
        if let (Some(worker), Some(proxy)) = (&self.input_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let (text, result) =
                    read_paste(&session, |method, params| worker.call(method, params));
                let _ = proxy.send_event(UserEvent::PasteReady(session, text, result));
            }) {
                self.input_transition.pending = true;
            } else {
                self.input_lost("input_queue_full", "Seyal is busy");
            }
        } else {
            let (text, result) =
                read_paste(&session, |method, params| self.rt.call(method, params));
            self.finish_paste(session, text, result);
            self.sync();
        }
    }

    /// A key while the paste prompt is up. Y pastes; Enter does what the focused button says (Cancel
    /// is focused first); Tab and the arrows move focus; modifier keys alone do nothing; any other
    /// key cancels, so a stray key never pastes.
    pub(super) fn paste_key(&mut self, key: &WinitKey) {
        use super::request_layout::Target;
        let finish = |app: &mut Self, accept: bool| app.paste_finish(accept);
        match key {
            WinitKey::Named(
                NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::CapsLock
                | NamedKey::Fn,
            ) => {}
            WinitKey::Named(
                NamedKey::Tab
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                self.paste_focus = if self.paste_focus == Target::Send {
                    Target::NotNow
                } else {
                    Target::Send
                };
            }
            WinitKey::Named(NamedKey::Enter) => {
                let accept = self.paste_focus == Target::Send;
                finish(self, accept);
            }
            _ if keys::window::accepts_paste(press_of(key)) => finish(self, true),
            _ => finish(self, false),
        }
    }

    /// A press while the paste prompt is up.
    pub(super) fn paste_click(&mut self) {
        use super::request_layout::{Target, hit_at};
        let Some(summary) = &self.paste_summary else {
            return;
        };
        let [_, _, w, h] = self.geometry().viewport;
        let laid = super::paste_card::lay_out(summary, self.paste_focus, (w, h));
        match hit_at(&laid, self.logical_pointer()) {
            Some(Target::Send) => self.paste_finish(true),
            Some(Target::NotNow) => self.paste_finish(false),
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Ends the paste prompt: pastes when `accept`, otherwise drops the text.
    pub(super) fn paste_finish(&mut self, accept: bool) {
        self.paste_summary = None;
        let pending = self.pending_paste.take();
        let upload = self.pending_upload.take();
        self.set_overlay(Overlay::None);
        if let Some(upload) = upload {
            if accept {
                self.start_upload(upload);
            }
            return;
        }
        if let Some((session, text)) = pending
            && accept
        {
            self.confirm_paste(session, text);
        }
    }

    /// The title a pane shows, for words about it.
    pub(super) fn pane_title(&self, id: &str) -> String {
        self.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == id)
            .and_then(|p| {
                p["title_override"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .or_else(|| p["title"].as_str().filter(|t| !t.is_empty()))
            })
            .unwrap_or("this terminal")
            .to_owned()
    }

    fn confirm_paste(&mut self, session: String, text: String) {
        if let (Some(worker), Some(proxy)) = (&self.input_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let result = seyal_client::bulk::paste(
                    &mut |method, params| worker.call(method, params),
                    &session,
                    &text,
                    true,
                );
                let _ = proxy.send_event(UserEvent::PasteReady(session, None, result));
            }) {
                self.input_transition.pending = true;
            } else {
                self.input_lost("input_queue_full", "Seyal is busy");
            }
        } else {
            let result = seyal_client::bulk::paste(
                &mut |method, params| self.rt.call(method, params),
                &session,
                &text,
                true,
            );
            self.finish_paste(session, None, result);
        }
    }

    pub(super) fn finish_paste(
        &mut self,
        session: String,
        text: Option<String>,
        result: backend::CallResult,
    ) -> bool {
        if self.active_session() != Some(session.as_str()) {
            self.input_lost(
                "focus_changed_while_pasting",
                "the focus changed while pasting",
            );
            return false;
        }
        match result {
            Ok(value) if value["needs_confirm"] == true => {
                if let Some(text) = text {
                    let reasons: Vec<String> = value["reasons"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r.as_str().map(str::to_owned))
                        .collect();
                    let pane = self.pane_title(&self.focused.clone());
                    let mut summary = super::paste_card::summarize(&text, &reasons, &pane);
                    summary.protected =
                        super::environment_tag::parse(&value["protected"]).map(|tag| tag.display);
                    self.announce(match &summary.protected {
                        Some(label) => format!(
                            "Protected target, {label}. {}",
                            super::paste_card::title(&summary)
                        ),
                        None => format!(
                            "Paste needs a check. {}",
                            super::paste_card::title(&summary)
                        ),
                    });
                    self.paste_summary = Some(summary);
                    self.paste_focus = super::request_layout::Target::NotNow;
                    self.pending_paste = Some((session, text));
                    // A persistent prompt, not a toast: it stays until answered.
                    self.set_overlay(Overlay::Paste);
                }
                // Only accept an answer typed after the confirmation is visible.
                false
            }
            Ok(_) => true,
            Err(error) => {
                self.failed("Couldn\u{2019}t paste", error.message);
                false
            }
        }
    }
}

fn read_paste(
    session: &str,
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
) -> (Option<String>, backend::CallResult) {
    let mut clipboard = crate::clipboard::RealClipboard;
    let image_paste =
        call("settings.get", json!({"key":"terminal.image_paste"})).unwrap_or_default();
    let text = clipboard.get_text().ok();
    if prefer_image(
        image_paste["value"].as_str().unwrap_or("auto"),
        text.as_deref().is_some_and(|t| !t.is_empty()),
    ) && let Ok(image) = clipboard.get_image()
        && let Ok(path) = crate::clipboard::save_image(&crate::clipboard::paste_dir(), &image)
    {
        return (
            None,
            call(
                "session.paste_image",
                json!({"session":session,"path":path}),
            ),
        );
    }
    let Some(text) = text else {
        return (None, Ok(Value::Null));
    };
    let result = seyal_client::bulk::paste(&mut call, session, &text, false);
    (Some(text), result)
}

/// Whether a paste should send the clipboard image's file path. `ctrl_v` never does (the program
/// reads the clipboard itself); `path` always does when there is an image; `auto` only when the
/// clipboard holds no text, because apps that copy cells or rich text put a picture next to it.
fn prefer_image(mode: &str, has_text: bool) -> bool {
    match mode {
        "ctrl_v" => false,
        "path" => true,
        _ => !has_text,
    }
}

#[cfg(test)]
mod prefer_image_tests {
    use super::prefer_image;

    #[test]
    fn auto_pastes_text_when_the_clipboard_has_both() {
        assert!(prefer_image("auto", false));
        assert!(!prefer_image("auto", true));
        assert!(prefer_image("path", true));
        assert!(!prefer_image("ctrl_v", false));
    }
}
