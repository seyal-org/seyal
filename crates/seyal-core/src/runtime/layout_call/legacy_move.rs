//! Capture a personal legacy move and its inverse in the model transaction.

use super::*;
use crate::runtime::edit_history::{MoveKind, Movement};

impl Runtime {
    pub(super) fn apply_legacy_move(
        &self,
        method: &str,
        params: Value,
        kind: MoveKind,
    ) -> Result<(Value, Movement), ErrorBody> {
        let inputs = self.geometry_inputs(method, &params);
        let autobalance = self.autobalance();
        let mut model = self.model.locked();
        let before = model.clone();
        let out = self.geometry_edit(&mut model, method, params, inputs)?;
        model.remember_active_tab();
        model.settle_topology(&before.shapes(), autobalance);
        Ok((out, Movement::between(kind, &before, &model)))
    }
}
