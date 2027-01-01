//! A shortcut move checks both sides under the registry lock before editing either one.

use super::*;

/// The source and the binding the client read. With no top-level action or command, older
/// services reject a move as missing an action before writing anything.
#[derive(Deserialize)]
pub(super) struct MoveBinding {
    from_chord: String,
    #[serde(default)]
    window_default: bool,
    /// An explicit binding at the source also covers a window default.
    #[serde(default)]
    disable_source_default: bool,
    #[serde(flatten)]
    pub(super) binding: Binding,
}

impl Registry {
    pub(super) fn move_binding(
        &mut self,
        context: &str,
        to: &str,
        request: MoveBinding,
        prefixes: &[String],
    ) -> Result<bool, seyal_protocol::error::ErrorBody> {
        let MoveBinding {
            from_chord,
            window_default,
            disable_source_default,
            binding,
        } = request;
        let from = normalize_in(context, &from_chord).map_err(|e| err("invalid_params", e))?;
        let source = (context.to_owned(), from.clone());
        let active = self.effective(prefixes);
        let old = active.get(&source);
        let source_matches = if window_default {
            context == "global"
                && !self.user.contains_key(&source)
                && !self.config.contains_key(&source)
                && old.is_none_or(|(_, source)| *source == Source::Default)
        } else {
            old.is_some_and(|(old, _)| *old == binding)
        };
        let destination = (context.to_owned(), to.to_owned());
        let disable_window_default = window_default || disable_source_default;
        let removed_from_source = old.is_none()
            && (!disable_window_default || self.user.get(&source).is_some_and(Option::is_none));
        if !source_matches
            && removed_from_source
            && self.user.get(&destination).and_then(Option::as_ref) == Some(&binding)
        {
            // An identical retry after the service saved the move already reached its goal.
            return Ok(false);
        }
        if !source_matches {
            return Err(err("conflict", format!("The binding for {from} changed")));
        }
        if from == to {
            return Ok(false);
        }
        if let Some((_, (owner, _))) = active.iter().find(|(key, _)| {
            let (ctx, chord) = key;
            *key != &source
                && (ctx == context || context == "global" || ctx == "global")
                && (chord == to
                    || sequence_starts_with(chord, to)
                    || sequence_starts_with(to, chord))
        }) {
            return Err(err(
                "conflict",
                format!("{to} is already used by {}", owner.action),
            ));
        }
        let keep_removal = disable_window_default || self.has_lower_binding(&source, prefixes);
        let added = usize::from(!self.user.contains_key(&destination));
        let removed = usize::from(!keep_removal && self.user.contains_key(&source));
        let tombstone = usize::from(keep_removal && !self.user.contains_key(&source));
        if self.user.len() + added + tombstone - removed > MAX_USER {
            return Err(err("busy", "too many custom bindings"));
        }
        self.presets.remove(&source);
        self.presets.remove(&destination);
        if keep_removal {
            self.user.insert(source, None);
        } else {
            self.user.remove(&source);
        }
        self.user.insert(destination, Some(binding));
        Ok(true)
    }
}

fn sequence_starts_with(sequence: &str, step: &str) -> bool {
    sequence
        .strip_prefix(step)
        .is_some_and(|rest| rest.starts_with(' '))
}

#[cfg(all(test, feature = "runtime"))]
mod tests {
    use super::*;

    #[test]
    fn p08c_shortcut_move_rejects_collisions_and_persists_both_sides() {
        let dir = crate::test_support::unique_dir("move-key");
        let file = dir.join("layout.json");
        let rt = Runtime::with_state(Some(file.clone()));
        let binding = json!({
            "from_chord":"cmd+z", "action":"edit.undo", "window_default":true
        });
        let move_to = |chord| json!({"chord":chord,"move":binding});
        rt.call(
            "keys.bind",
            json!({"chord":"cmd+u","action":"pane.balance"}),
        )
        .unwrap();
        let before = rt.call("keys.list", json!({})).unwrap();
        let collision = rt.call("keys.bind", move_to("cmd+u")).unwrap_err();
        assert!(collision.message.contains("pane.balance"));
        assert_eq!(rt.call("keys.list", json!({})).unwrap(), before);

        rt.call("keys.bind", move_to("cmd+e")).unwrap();
        rt.call("keys.bind", move_to("cmd+e")).unwrap();
        drop(rt);

        let rt = Runtime::with_state(Some(file));
        let listed = rt
            .call("keys.list", json!({"include_disabled":true}))
            .unwrap();
        let rows = listed["bindings"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|b| b["chord"] == "cmd+z" && b["disabled"] == true)
        );
        assert!(
            rows.iter()
                .any(|b| b["chord"] == "cmd+e" && b["action"] == "edit.undo")
        );
    }

    #[test]
    fn p08c_failed_shortcut_save_keeps_the_original_map() {
        let dir = crate::test_support::unique_dir("move-key-save-failure");
        let rt = Runtime::with_state(Some(dir.join("layout.json")));
        rt.call(
            "keys.bind",
            json!({"chord":"cmd+u","action":"pane.balance"}),
        )
        .unwrap();
        let keys = dir.join("keybindings.json");
        std::fs::rename(&keys, dir.join("original-keys.json")).unwrap();
        std::fs::create_dir(&keys).unwrap();
        let before = rt
            .call("keys.list", json!({"include_disabled":true}))
            .unwrap();
        let result = rt.call(
            "keys.bind",
            json!({
                "chord":"cmd+e","move":{"from_chord":"cmd+u","action":"pane.balance"}
            }),
        );
        assert_eq!(result.unwrap_err().code, "write_failed");
        assert_eq!(
            rt.call("keys.list", json!({"include_disabled":true}))
                .unwrap(),
            before
        );
    }
}
