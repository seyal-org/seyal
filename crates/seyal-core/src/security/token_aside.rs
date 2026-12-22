//! Fail-closed fallback for a token-table save that could not narrow access (F11).

use super::token::Tokens;

impl Tokens {
    /// Writes the table file, through the fault seam when a test set one.
    pub(super) fn write_table(
        &self,
        f: &std::path::Path,
        v: &serde_json::Value,
    ) -> std::io::Result<()> {
        let healthy = crate::private::Healthy;
        let inject = self.inject.as_deref().unwrap_or(&healthy);
        crate::store_schema::write_with(f, super::token::STORE_SCHEMA, v, inject)
    }

    /// After a narrowing change could not be saved: if the file on disk still holds a broader
    /// table (a grant that memory has revoked, used or removed), sets it aside so a restart finds
    /// no grants instead of reviving that one. Renaming needs no new data blocks, so it can work
    /// where the write failed (disk full). The in-memory table stays the truth: the retry writes
    /// it whole. If the rename fails too, the reply already says the change is not durable.
    pub(super) fn fail_closed(&mut self) {
        let Some(f) = self.file.clone() else { return };
        if self.store.frozen.is_some() || !self.disk_is_broader(&f) {
            return;
        }
        if let Ok(aside) = crate::private::set_aside(&f, "revoke-pending") {
            self.store.quarantined = Some(aside);
        }
    }

    /// True when the stored table could authenticate something memory no longer allows. A missing
    /// or unparseable file cannot (the next load starts empty or quarantines it).
    fn disk_is_broader(&self, f: &std::path::Path) -> bool {
        let bytes = match crate::private::read_bounded(f, crate::store_schema::MAX_STATE_BYTES) {
            Ok(b) => b,
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
        };
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        let data = doc.get("data").unwrap_or(&doc);
        let rows = data.get("items").unwrap_or(data);
        let Some(rows) = rows.as_array() else {
            return false;
        };
        rows.iter().any(|d| {
            let flag =
                |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()) == Some(true);
            let Some(id) = d.get("id").and_then(|x| x.as_str()) else {
                return false;
            };
            match self.items.iter().find(|m| m.id == id) {
                // Gone from memory: only a live row matters (history pruning drops old ones).
                None => {
                    !flag(d, "revoked")
                        && d.get("expires")
                            .and_then(|x| x.as_u64())
                            .is_some_and(|e| e > super::token::now())
                }
                Some(m) => (m.revoked && !flag(d, "revoked")) || (m.used && !flag(d, "used")),
            }
        })
    }
}
