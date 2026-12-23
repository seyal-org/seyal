//! Store: the content-addressed attachment store.

use super::*;

impl Store {
    pub(super) fn blob_path(&self, hash: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("blobs").join(hash))
    }

    pub fn attachment_put(
        &mut self,
        name: &str,
        media_type: &str,
        data: &[u8],
        now: u64,
    ) -> R<(Attachment, bool)> {
        text("name", name, 256)?;
        text("media_type", media_type, 128)?;
        if data.len() > MAX_ATTACHMENT_BYTES {
            return fail(
                "quota",
                format!("attachment exceeds {MAX_ATTACHMENT_BYTES} bytes"),
            );
        }
        let h = sha256_hex(data);
        if let Some(a) = self.attachments.iter().find(|a| a.sha256 == h).cloned() {
            // A blob that is torn or missing on disk is rewritten from these bytes, so a known
            // hash never keeps a bad file (REL-04).
            if let Some(p) = self.blob_path(&h)
                && !std::fs::read(&p).is_ok_and(|b| sha256_hex(&b) == h)
            {
                crate::private::write_durable(&p, data).map_err(|e| WorkErr {
                    code: "io_failed",
                    msg: e.to_string(),
                })?;
            }
            return Ok((a, false));
        }
        if self.attachments.len() >= MAX_ATTACHMENTS {
            return fail("quota", "attachment count quota reached; run attachment.gc");
        }
        let total: u64 = self.attachments.iter().map(|a| a.size).sum();
        if total + data.len() as u64 > MAX_ATTACHMENT_TOTAL {
            return fail("quota", "attachment byte quota reached; run attachment.gc");
        }
        match self.blob_path(&h) {
            Some(p) => {
                let io = |e: std::io::Error| WorkErr {
                    code: "io_failed",
                    msg: e.to_string(),
                };
                crate::private::write_durable(&p, data).map_err(io)?;
                // The same content is live again: a pending removal must not delete it.
                self.doomed.retain(|(_, d)| d != &h);
            }
            None => {
                self.mem_blobs.insert(h.clone(), data.to_vec());
            }
        }
        let a = Attachment {
            sha256: h,
            name: name.into(),
            media_type: media_type.into(),
            size: data.len() as u64,
            created_ms: now,
        };
        self.attachments.push(a.clone());
        Ok((a, true))
    }

    pub fn attachment_meta(&self, hash: &str) -> R<&Attachment> {
        self.attachments
            .iter()
            .find(|a| a.sha256 == hash)
            .ok_or(WorkErr {
                code: "not_found",
                msg: "no such attachment".into(),
            })
    }

    pub fn attachment_bytes(&self, hash: &str) -> R<Vec<u8>> {
        self.attachment_meta(hash)?;
        if !valid_hash(hash) {
            return fail("invalid_params", "bad hash");
        }
        match self.blob_path(hash) {
            Some(p) => {
                let b = std::fs::read(p).map_err(|e| WorkErr {
                    code: "io_failed",
                    msg: e.to_string(),
                })?;
                if sha256_hex(&b) != hash {
                    return fail(
                        "io_failed",
                        "attachment blob does not match its hash; put the content again to repair it",
                    );
                }
                Ok(b)
            }
            None => self.mem_blobs.get(hash).cloned().ok_or(WorkErr {
                code: "not_found",
                msg: "blob missing".into(),
            }),
        }
    }

    pub(crate) fn remove_blob(&mut self, hash: &str) {
        // The file goes only after the record's removal is on disk (`Runtime::flush_work`),
        // which is the change number the save after this mutation will return.
        if self.dir.is_some() {
            let seq = self.dirty.load(std::sync::atomic::Ordering::SeqCst) + 1;
            self.doomed.push((seq, hash.to_string()));
        }
        self.mem_blobs.remove(hash);
    }

    /// Delete attachments no task references. Returns (count, bytes) freed.
    pub fn attachment_gc(&mut self) -> (usize, u64) {
        // A draft's attachments are in use too: the card made from it still needs them (HNB-09).
        let used: std::collections::HashSet<&str> = self
            .tasks
            .iter()
            .flat_map(|t| t.attachments.iter().map(String::as_str))
            .chain(
                self.drafts
                    .values()
                    .flat_map(|d| d.attachments.iter().map(String::as_str)),
            )
            .collect();
        let dead: Vec<Attachment> = self
            .attachments
            .iter()
            .filter(|a| !used.contains(a.sha256.as_str()))
            .cloned()
            .collect();
        for a in &dead {
            self.remove_blob(&a.sha256);
        }
        self.attachments
            .retain(|a| !dead.iter().any(|d| d.sha256 == a.sha256));
        (dead.len(), dead.iter().map(|a| a.size).sum())
    }

    // ---- tasks
}
