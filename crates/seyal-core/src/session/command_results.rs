//! Bounded command reads on the session observation path.

use crate::engine::vt::command_results::{Copied, Part, Query, Reply};
use crate::proto::ErrorBody;
use crate::runtime::err;
use crate::sync::LockExt;
use serde_json::{Value, json};

use super::{ENGINE_REPLY_TIMEOUT, EngineTimeout, Msg, Session};

/// A pane keeps one redacted copy so offsets always address the same bytes.
pub(super) struct Page {
    id: u64,
    part: Part,
    redactions: Vec<String>,
    revision: Option<String>,
    metadata: Value,
    text: String,
}

// Each copy page is at most 512 KiB of redacted UTF-8, cut at a character boundary.
// JSON escaping can expand a byte to six bytes, leaving room in the 4 MiB screen
// frame for the fixed-size result metadata, continuation fields and reply envelope.
const PAGE_BYTES: usize = seyal_protocol::limits::SCREEN_FRAME_BYTES / 8;

impl Page {
    fn reply(&self, offset: usize) -> Result<Value, ErrorBody> {
        if !self.text.is_char_boundary(offset) {
            return Err(err(
                "invalid_params",
                "offset must be a UTF-8 boundary in the redacted text",
            ));
        }
        let end = self
            .text
            .floor_char_boundary((offset + PAGE_BYTES).min(self.text.len()));
        let mut reply = self.metadata.clone();
        reply["text"] = json!(&self.text[offset..end]);
        reply["next_offset"] = json!((end < self.text.len()).then_some(end));
        reply["revision"] = json!(self.revision);
        Ok(reply)
    }
}

impl Session {
    pub(crate) fn command_copy_start(
        &self,
        part: Part,
        mut copy: Box<Copied>,
        redactions: Vec<String>,
    ) -> Result<Value, ErrorBody> {
        let text = crate::redact::mask_literals(
            &crate::redact::redact(&std::mem::take(&mut copy.text)),
            &redactions,
            "***",
        );
        let revision = if text.len() > PAGE_BYTES {
            Some(crate::private::random_hex(16).map_err(|e| err("io", e.to_string()))?)
        } else {
            None
        };
        let page = Page {
            id: copy.result.id,
            part,
            redactions,
            revision,
            metadata: json!(copy),
            text,
        };
        let reply = page.reply(0)?;
        if page.revision.is_some() {
            *self.command_page.locked() = Some(page);
        }
        Ok(reply)
    }

    pub(crate) fn command_copy_continue(
        &self,
        id: u64,
        part: Part,
        offset: usize,
        revision: &str,
        redactions: &[String],
    ) -> Result<Value, ErrorBody> {
        let page = self.command_page.locked();
        page.as_ref()
            .filter(|p| {
                p.id == id
                    && p.part == part
                    && p.revision.as_deref() == Some(revision)
                    && p.redactions == redactions
            })
            .ok_or_else(|| {
                err(
                    "command_changed",
                    "The command copy expired; start a new copy",
                )
            })?
            .reply(offset)
    }

    pub(crate) fn command_results(&self, query: Query) -> Result<Reply, EngineTimeout> {
        self.ask(ENGINE_REPLY_TIMEOUT, |reply| {
            Msg::CommandResults(query, reply)
        })
        .map(|reply| reply.unwrap_or(Reply::Unavailable))
    }
}
