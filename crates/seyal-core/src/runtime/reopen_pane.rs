//! A new program in the pane an ended one was in, under the old output and a line saying when
//! (`remote.reopen_session`). Nothing is typed into it.

use crate::pane_env::PaneRef;
use crate::persistence::restore::replay_lines;
use crate::runtime::state::SessMeta;
use crate::runtime::{Runtime, err};

impl Runtime {
    /// Starts `argv` in `pane`, whose session `old` has ended, and ends `old`. Returns the new
    /// session and how many old lines are shown again.
    pub(crate) fn reopen_in_pane(
        &self,
        pane: &str,
        old: &str,
        argv: &[String],
        meta: SessMeta,
    ) -> Result<(String, usize), crate::proto::ErrorBody> {
        let ended = self.get(old)?;
        let lines = replay_lines(self, &ended);
        let screen = ended.snapshot().screen;
        let rows = u16::try_from(screen.rows.len()).unwrap_or(0);
        let environment = meta.environment.clone();
        let saved = meta.pane_origin.as_ref().map(|o| crate::layout::SavedHost {
            id: o.id.clone(),
            label: o.label.clone(),
            endpoint: meta.host.clone().unwrap_or_default(),
        });
        let shown = shown_again(&lines, &local_time());
        let session = self.new_session_for_with_meta(
            argv,
            (screen.cols > 0).then_some(screen.cols),
            (rows > 0).then_some(rows),
            None,
            &[],
            PaneRef::Existing(pane),
            meta,
        )?;
        // Straight after the start, so it is in the terminal before the program has anything to say.
        self.get(&session)?.inject_output(shown);
        let replaced = {
            let mut model = self.model.locked();
            model
                .panes
                .iter_mut()
                .find(|p| p.id == pane && p.session == old)
                .map(|p| {
                    p.session = session.clone();
                    p.environment = environment;
                    p.saved_host = saved;
                })
        };
        if replaced.is_none() {
            self.end_session(&session);
            return Err(err("not_found", format!("no pane {pane}")));
        }
        self.end_session(old);
        self.st
            .revision
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.save_layout();
        self.emit(
            "layout.changed",
            serde_json::json!({"action": "remote.reopen_session"}),
        );
        Ok((session, lines.len()))
    }
}

/// The old output, dimmed and without its colours, and the line under it.
fn shown_again(lines: &[String], time: &str) -> Vec<u8> {
    let mut out = String::new();
    for l in lines {
        out.push_str("\x1b[2m");
        out.push_str(l);
        out.push_str("\x1b[0m\r\n");
    }
    out.push_str(&format!("\x1b[7m— reconnected {time} —\x1b[0m\r\n"));
    out.into_bytes()
}

/// This machine's clock as `HH:MM`, asked of `date` (which follows the person's time zone); UTC
/// if it cannot be asked.
pub(crate) fn local_time() -> String {
    let mut date = crate::childenv::command("date");
    date.arg("+%H:%M");
    crate::remote::run(date, None, std::time::Duration::from_secs(2))
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| t.len() == 5 && t.chars().all(|c| c.is_ascii_digit() || c == ':'))
        .unwrap_or_else(|| {
            let minutes = crate::platform::now_ms() / 60_000;
            format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
        })
}
