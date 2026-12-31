//! The plugin installer: for an agent that loads a plugin file instead of reading hooks from its
//! settings, `[integration.plugin]` names the file and its whole text. Seyal owns that file whole.
//! It writes it where nothing is, or over text it installed itself, and deletes it only while it
//! still holds text it installed. Anything else in that place is the person's and is refused, so
//! no merge is attempted. Everything else follows the settings installer: a dry run shows the
//! change, a confirmed run holds the settings lock, writes atomically, never follows a symlink,
//! bounds the size and records ownership in the same ledger.

use std::path::Path;

use serde_json::{Value, json};

use super::{HookOwnership, MAX_FILE, OwnedGroup, commit_locked_settings, lock_settings};
use super::{open_home, read_settings_at, settings_parent, verify_settings};
use crate::{
    agents::manifest::HookPlugin,
    proto::ErrorBody,
    runtime::{CallResult, err},
};

const EVENT: &str = "plugin";

fn fingerprint(text: &str) -> String {
    crate::work::sha256_hex(text.as_bytes())
}

fn record(agent: &str, text: &str) -> OwnedGroup {
    OwnedGroup {
        event: EVENT.into(),
        command: EVENT.into(),
        fingerprint: fingerprint(text),
        created_event: false,
        created_hooks: false,
        kind: Some(agent.into()),
        notify_snapshot: None,
    }
}

impl HookOwnership {
    /// Whether this ledger says `agent` installed a plugin file holding exactly `text`.
    fn owns_plugin(&self, agent: &str, text: &str) -> bool {
        let print = fingerprint(text);
        self.groups
            .iter()
            .any(|r| r.event == EVENT && r.kind.as_deref() == Some(agent) && r.fingerprint == print)
    }

    /// Replaces the plugin records of `agent` with one for `text` (none: forgets them).
    fn set_plugin(&mut self, agent: &str, text: Option<&str>) {
        let before = self.groups.len();
        self.groups
            .retain(|r| !(r.event == EVENT && r.kind.as_deref() == Some(agent)));
        let removed = before != self.groups.len();
        if let Some(text) = text {
            self.groups.push(record(agent, text));
        }
        self.changed |= text.is_some() || removed;
    }
}

fn refuse_foreign(file: &Path, what: &str) -> ErrorBody {
    err(
        "refused",
        format!(
            "{} exists and Seyal did not install its content; it will not {what} a plugin file it does not own. Move it aside or remove it, then repeat",
            file.display()
        ),
    )
}

/// Installs (`install`) or removes the plugin file of `agent` under `home`.
pub(super) fn run(
    home: &Path,
    state: &Path,
    agent: &str,
    plugin: &HookPlugin,
    confirm: bool,
    install: bool,
) -> CallResult {
    let file = plugin
        .path
        .iter()
        .fold(home.to_path_buf(), |p, s| p.join(s));
    let (name, directories) = plugin
        .path
        .split_last()
        .ok_or_else(|| err("invalid_params", "missing plugin filename"))?;
    let home_dir = open_home(home)?;
    let directories = directories.iter().map(std::ffi::OsStr::new);
    let parent = settings_parent(&home_dir, directories.clone(), false)?;
    let _lock = if confirm {
        parent.as_ref().map(lock_settings).transpose()?
    } else {
        None
    };
    let before = match &parent {
        Some(dir) => read_settings_at(dir, Path::new(name), MAX_FILE)?,
        None => None,
    };
    let mut ownership = HookOwnership::load(state, &file, parent.as_ref())?;
    let current = before.as_ref().map(|(text, _)| text.as_str());
    let owned = current.is_some_and(|text| ownership.owns_plugin(agent, text));
    let wanted = install.then_some(plugin.text.as_str());
    let action = match (current, wanted) {
        (None, Some(_)) => Some("added"),
        (Some(have), Some(want)) if have == want => None,
        (Some(_), _) if !owned => {
            return Err(refuse_foreign(
                &file,
                if install { "overwrite" } else { "delete" },
            ));
        }
        (Some(_), Some(_)) => Some("updated"),
        (Some(_), None) => Some("removed"),
        (None, None) => None,
    };
    // The same text with no record (placed by hand, or the ledger lost): installing records it
    // as installed, since there is nothing to overwrite.
    let adopt = install && current == wanted && current.is_some() && !owned;
    let mut r = json!({"agent": agent, "file": file.display().to_string(), "would_change": action.is_some(),
        "applied": false, "changes": action.map_or(vec![], |a| vec![json!({"event": EVENT, "command": file.display().to_string(), "action": a})])});
    if !confirm || (action.is_none() && !adopt) {
        // A stale record of a file that is gone is dropped only by a confirmed run.
        let stale =
            !install && current.is_none() && ownership.groups.iter().any(|g| g.event == EVENT);
        if confirm
            && stale
            && let Some(parent) = &parent
        {
            ownership.set_plugin(agent, None);
            HookOwnership::save(ownership.prepare(state, &file, parent)?)?;
        }
        r["note"] = json!(if !confirm && (action.is_some() || adopt) {
            "dry run: nothing written; repeat with confirm:true to apply"
        } else {
            "already up to date"
        });
        return Ok(r);
    }
    let parent = match parent {
        Some(dir) => dir,
        None => settings_parent(&home_dir, directories, true)?
            .ok_or_else(|| err("io", "could not create the plugin directory"))?,
    };
    let _new_lock = if _lock.is_none() {
        Some(lock_settings(&parent)?)
    } else {
        None
    };
    if let Some(text) = wanted {
        ownership.set_plugin(agent, Some(text));
        let prepared = ownership.prepare(state, &file, &parent)?;
        if adopt {
            verify_settings(&parent, &file, current, None, MAX_FILE)?;
            HookOwnership::save(prepared)?;
        } else if commit_locked_settings(
            &parent,
            &file,
            before.as_ref(),
            text,
            MAX_FILE,
            ".before-seyal",
            prepared,
        )? {
            r["backup"] = json!(
                file.with_file_name(format!("{name}.before-seyal"))
                    .display()
                    .to_string()
            );
        }
    } else {
        verify_settings(&parent, &file, current, None, MAX_FILE)?;
        rustix::fs::unlinkat(&parent, name.as_str(), rustix::fs::AtFlags::empty())
            .map_err(|e| err("io", format!("could not remove the plugin file: {e}")))?;
        ownership.set_plugin(agent, None);
        HookOwnership::save(ownership.prepare(state, &file, &parent)?)?;
    }
    r["applied"] = Value::Bool(true);
    Ok(r)
}
