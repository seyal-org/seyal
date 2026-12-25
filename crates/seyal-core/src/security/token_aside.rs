//! Saving the token table, and the fail-closed fallback for a save that could not narrow access
//! (F11).

use super::token::Tokens;

impl Tokens {
    /// Stops the table from being written, for `reason` (a state-directory handoff). Every write
    /// runs under the table's own lock, which the caller holds here, so none is in progress and
    /// none starts after. A table already frozen keeps its own reason.
    pub(crate) fn freeze(&mut self, reason: &str) {
        self.store.frozen.get_or_insert_with(|| reason.into());
    }

    /// Lifts [`Tokens::freeze`] if that is still the reason, and writes what memory holds: a
    /// credential retired or a use recorded meanwhile was not written.
    pub(crate) fn thaw(&mut self, reason: &str) {
        if self.store.frozen.as_deref() != Some(reason) {
            return;
        }
        self.store.frozen = None;
        // What was dropped is written below, so a later drop is news again.
        self.store.change_dropped = false;
        self.store.drop_reported = false;
        self.save_current();
    }

    /// Refuses a requested change once the file belongs to a successor. Asked under the same lock
    /// as the change and its write, so a handoff cannot land between them.
    pub(crate) fn refuse_if_handed_off(&self) -> Result<(), crate::proto::ErrorBody> {
        crate::runtime::refuse_if_handed_off(&self.store.frozen)
    }

    /// Writes the table unless the store is frozen. A failed or refused write is recorded in
    /// `store` and returned; the table in memory is unchanged by it.
    pub(super) fn commit(&mut self) -> Result<(), (String, String)> {
        self.write_current().map_err(|(e, _)| e)
    }

    /// [`Tokens::commit`], also saying whether a failed write had already replaced the file
    /// (the directory sync after the rename failed: the file holds this table, not confirmed
    /// durable).
    pub(super) fn write_current(&mut self) -> Result<(), ((String, String), bool)> {
        let Some(f) = &self.file else { return Ok(()) };
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return Err((
                (
                    "store_frozen".into(),
                    "the token store is frozen (rolled back, or from a newer build) and cannot be saved until restart".into(),
                ),
                false,
            ));
        }
        let v = serde_json::to_value(super::token::StoredTokens {
            next: self.next,
            items: self.items.clone(),
        })
        .map_err(|e| (("internal".to_string(), e.to_string()), false))?;
        let r = self.write_table(f, &v);
        self.store.note_write(&r);
        r.map_err(|e| {
            let landed = crate::private::written_not_durable(&e);
            let disk = if landed {
                "the new table reached the file but is not confirmed durable"
            } else {
                "nothing was changed on disk"
            };
            (
                (
                    "persist_failed".into(),
                    format!(
                        "the token store could not be saved ({:?}); {disk}",
                        e.kind()
                    ),
                ),
                landed,
            )
        })
    }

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
