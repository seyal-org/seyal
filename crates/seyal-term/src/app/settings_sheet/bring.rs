//! "Bring your keys" (I10): choose a file of keys, see what each key did and what it does in Seyal,
//! then use exactly that. Everything is decided by Core's `keys.import` (reading, the plan, the
//! digest the plan is applied by) and `edit.undo`; this file is the screen. It is a popup of the
//! Settings sheet, so the pointer, the keyboard and the accessibility tree share the sheet's hits.

use serde_json::{Value, json};

use super::draw::{HitKind, Out, mix};
use super::measure::{tw, wrap};
use super::rows::{draw_toggle, pretty_chord};
use super::{App, Popup, SettingsSheet, Target};
use crate::app::appearance::Status;
use crate::app::gpu::UiRect;
use winit::keyboard::{Key as WinitKey, NamedKey};

/// A control of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum BringTarget {
    /// A file offered because it exists.
    Candidate(usize),
    /// "Choose Another File…".
    Another,
    /// An entry of the folder list (where the system has no file chooser).
    Entry(usize),
    Cancel,
    Apply,
    /// "Change…" of the prefix key.
    Prefix,
    /// The switch for panes on a server.
    Server,
    /// Take a key that is in use, by its line in the file.
    Take(String),
    Undo,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Choose,
    /// The folder list, where the system has no file chooser.
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        allow(dead_code, reason = "the system chooser is used here")
    )]
    Browse,
    Plan,
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Bring {
    phase: Phase,
    candidates: Vec<String>,
    highlight: usize,
    browse: Option<(String, Vec<(String, bool)>)>,
    path: String,
    plan: Value,
    take: Vec<String>,
    /// The prefix the person typed instead of the file's, in Core's form (`ctrl+a`).
    prefix: Option<String>,
    recording: bool,
    server: bool,
    server_now: bool,
    /// The first row shown.
    first: usize,
    note: Option<String>,
    /// The edit history's revision right after the keys were written, so Undo undoes only them.
    revision: Option<u64>,
    result: Option<Value>,
    undone: bool,
}

/// What a row of the list says, read from a row of the plan.
struct RowView {
    id: String,
    caps: Vec<String>,
    file: String,
    does: String,
    status: RowStatus,
    why: String,
    taken: bool,
    spoken: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowStatus {
    Works,
    InUse,
    Left,
}

impl Bring {
    fn new(candidates: Vec<String>) -> Self {
        Self {
            phase: Phase::Choose,
            candidates,
            highlight: 0,
            browse: None,
            path: String::new(),
            plan: Value::Null,
            take: Vec::new(),
            prefix: None,
            recording: false,
            server: false,
            server_now: false,
            first: 0,
            note: None,
            revision: None,
            result: None,
            undone: false,
        }
    }

    fn counts(&self) -> (u64, u64, u64, u64) {
        let c = &self.plan["counts"];
        let n = |k: &str| c[k].as_u64().unwrap_or(0);
        (n("keys"), n("works"), n("in_use"), n("left_out"))
    }

    /// The prefix the keys will sit under.
    fn prefix_chord(&self) -> String {
        self.prefix
            .clone()
            .or_else(|| self.plan["prefix"]["result"][0].as_str().map(str::to_owned))
            .unwrap_or_else(|| "ctrl+b".into())
    }

    fn prefix_from_file(&self) -> bool {
        self.plan["prefix"]["from_file"]
            .as_array()
            .is_some_and(|f| !f.is_empty())
    }

    /// How many keys "Use" writes, as Core counted them for this plan.
    fn to_use(&self) -> usize {
        self.plan["counts"]["to_use"].as_u64().unwrap_or(0) as usize
    }

    fn rows(&self) -> Vec<RowView> {
        let prefix = self.prefix_chord();
        let mut rows = Vec::new();
        for k in self.plan["keys"].as_array().into_iter().flatten() {
            let chord = k["chord"].as_str().unwrap_or("");
            let spelled = k["file_key"].as_str().unwrap_or("");
            let key_part = match chord.split_once(' ') {
                Some((_, rest)) => rest,
                None if k["table"] == "prefix" => spelled,
                None => chord,
            };
            let key_part = if key_part.is_empty() {
                spelled
            } else {
                key_part
            };
            // A lone character is shown as typed (`c` is not `C`); a chord with a modifier is
            // shown with its symbols.
            let shown = |part: &str| {
                if part.contains('+') && part.chars().count() > 1 {
                    pretty_chord(part)
                } else {
                    part.to_owned()
                }
            };
            let caps = if k["table"] == "prefix" {
                vec![pretty_chord(&prefix), shown(key_part)]
            } else {
                vec![pretty_chord(if chord.is_empty() { spelled } else { chord })]
            };
            let status = match k["status"].as_str() {
                Some("works") => RowStatus::Works,
                Some("in_use") => RowStatus::InUse,
                _ => RowStatus::Left,
            };
            let why = k["reason"].as_str().unwrap_or("").to_owned();
            let does = match status {
                RowStatus::Left => "Nothing".to_owned(),
                _ => k["does"].as_str().unwrap_or("").to_owned(),
            };
            let file = k["did"].as_str().unwrap_or("").to_owned();
            let taken = k["taken"] == true;
            let id = k["id"].as_str().unwrap_or("").to_owned();
            let state = match status {
                RowStatus::Works => "Works".to_owned(),
                RowStatus::InUse if taken => format!("In use. {why}. You chose to take it"),
                RowStatus::InUse => format!("In use. {why}. Not taken"),
                RowStatus::Left => format!("Left out. {why}"),
            };
            rows.push(RowView {
                id,
                spoken: format!("{}. {file}. In Seyal: {does}. {state}", caps.join(" ")),
                caps,
                file,
                does,
                status,
                why,
                taken,
            });
        }
        for l in self.plan["left_out"].as_array().into_iter().flatten() {
            let line = l["line"].as_u64().unwrap_or(0);
            let text = l["text"].as_str().unwrap_or("");
            let why = l["reason"].as_str().unwrap_or("").to_owned();
            let file = if line > 0 {
                format!("Line {line}: {text}")
            } else {
                text.to_owned()
            };
            rows.push(RowView {
                id: String::new(),
                spoken: format!("{file}. Left out. {why}"),
                caps: Vec::new(),
                file,
                does: "Nothing".into(),
                status: RowStatus::Left,
                why,
                taken: false,
            });
        }
        rows
    }
}

/// `~` for the home folder, so a path reads as people write it.
fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&format!("{home}/")) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The sentence over the list.
fn summary(b: &Bring) -> String {
    let (keys, works, in_use, left) = b.counts();
    let file = tilde(&b.path);
    if keys == 0 {
        let lines = b.plan["left_out"].as_array().map_or(0, Vec::len);
        if lines == 0 && b.plan["prefix"]["changes"] == true {
            return format!("{file} has no keys of its own. It sets the prefix key.");
        }
        return if lines == 0 {
            format!("{file} is empty, so there is nothing to bring.")
        } else {
            format!(
                "No keys were found in {file}. {} left out, each with its reason.",
                plural(lines as u64, "line was", "lines were")
            )
        };
    }
    let mut parts = vec![format!("{works} work")];
    if in_use > 0 {
        parts.push(format!(
            "{in_use} {} in use",
            if in_use == 1 { "is" } else { "are" }
        ));
    }
    if left > 0 {
        parts.push(format!(
            "{left} {} left out",
            if left == 1 { "is" } else { "are" }
        ));
    }
    format!(
        "Found {} in {file}. {}.",
        plural(keys, "key", "keys"),
        parts.join(", ")
    )
}

impl App {
    /// Opens the screen: the tmux files that exist are offered; nothing is read yet.
    pub(super) fn bring_open(&mut self) {
        let candidates: Vec<String> = self
            .rt
            .call("keys.import", json!({}))
            .ok()
            .and_then(|v| {
                v["candidates"].as_array().map(|all| {
                    all.iter()
                        .filter_map(|c| c["path"].as_str().map(str::to_owned))
                        .collect()
                })
            })
            .unwrap_or_default();
        let first = if candidates.is_empty() {
            BringTarget::Another
        } else {
            BringTarget::Candidate(0)
        };
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.popup = Some(Popup::Bring(Box::new(Bring::new(candidates))));
            sheet.focus = Target::Bring(first);
        }
    }

    fn bring_mut(&mut self) -> Option<&mut Bring> {
        match self.settings_sheet.as_mut()?.popup.as_mut()? {
            Popup::Bring(b) => Some(b),
            _ => None,
        }
    }

    fn bring_focus(&mut self, target: BringTarget) {
        if let Some(sheet) = self.settings_sheet.as_mut() {
            sheet.focus = Target::Bring(target);
        }
    }

    /// Reads `path` through Core and shows the plan. Nothing changes. With `keep`, the choices made
    /// on the screen (keys taken, prefix, the server switch) are sent too, so the digest covers
    /// exactly what is shown.
    fn bring_read(&mut self, path: &str, keep: bool) {
        self.bring_plan(path, keep, true);
    }

    fn bring_replan(&mut self) {
        if let Some(path) = self.bring_mut().map(|b| b.path.clone()) {
            self.bring_plan(&path, true, false);
        }
    }

    fn bring_plan(&mut self, path: &str, keep: bool, refocus: bool) {
        let server_now =
            self.call("settings.get", json!({"key": "keys.prefix_on_server"}))["value"] == true;
        let mut params = json!({"path": path});
        if keep && let Some(b) = self.bring_mut() {
            params["take"] = json!(b.take);
            if let Some(p) = &b.prefix {
                params["prefix"] = json!(p);
            }
            if b.server != server_now {
                params["prefix_on_server"] = json!(b.server);
            }
        }
        let reply = self.rt.call("keys.import", params);
        let Some(b) = self.bring_mut() else { return };
        match reply {
            Ok(plan) => {
                b.take = plan["choices"]["take"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(str::to_owned))
                    .collect();
                b.phase = Phase::Plan;
                b.note = None;
                b.path = path.to_owned();
                b.plan = plan;
                b.server_now = server_now;
                if !keep {
                    b.first = 0;
                    b.server = server_now;
                    b.prefix = None;
                    b.take.clear();
                }
                b.browse = None;
                let works = b.plan["counts"]["applies"] == true;
                if refocus {
                    self.bring_focus(if works {
                        BringTarget::Apply
                    } else {
                        BringTarget::Cancel
                    });
                }
            }
            Err(e) if keep && b.prefix.is_some() && e.code == "invalid_params" => {
                let refused = b.prefix.take().unwrap_or_default();
                let words = format!(
                    "{} cannot be the prefix ({}). The earlier prefix is kept.",
                    pretty_chord(&refused),
                    e.message
                );
                self.bring_plan(path, true, false);
                if let Some(b) = self.bring_mut() {
                    b.note = Some(words);
                }
            }
            Err(e) => {
                b.note = Some(format!("Could not read {}: {}", tilde(path), e.message));
            }
        }
    }

    /// The bindings of the window after Core changed them.
    fn bring_refresh_keys(&mut self) {
        if let Some(bindings) = self.read_bindings() {
            self.key_bindings = bindings;
            self.user_bindings = self.key_bindings.clone();
            self.warm_param_cache();
        }
        self.settings_page_data();
    }

    fn bring_apply(&mut self) {
        let Some(b) = self.bring_mut() else { return };
        // The same choices the plan was made with, so its digest still fits.
        let mut params = json!({
            "path": b.path,
            "plan": b.plan["plan"],
            "take": b.take,
        });
        if let Some(p) = &b.prefix {
            params["prefix"] = json!(p);
        }
        if b.server != b.server_now {
            params["prefix_on_server"] = json!(b.server);
        }
        let path = b.path.clone();
        match self.rt.call("keys.import", params) {
            Ok(reply) => {
                if let Some(b) = self.bring_mut() {
                    b.phase = Phase::Done;
                    b.result = Some(reply);
                    b.note = None;
                    b.first = 0;
                }
                let revision = self.edit_revision();
                if let Some(b) = self.bring_mut() {
                    b.revision = revision;
                }
                self.bring_refresh_keys();
                self.bring_focus(BringTarget::Undo);
            }
            Err(e) if e.code == "changed" => {
                self.bring_read(&path, true);
                if let Some(b) = self.bring_mut() {
                    b.note = Some(
                        "The file or your keys changed while you looked. This is the new plan; nothing has been changed yet."
                            .into(),
                    );
                }
            }
            Err(e) => {
                if let Some(b) = self.bring_mut() {
                    b.note = Some(format!("Could not use these keys: {}", e.message));
                }
            }
        }
    }

    fn bring_undo(&mut self) {
        // Only the change made here: if anything else was changed since, Undo would undo that.
        let expected = self.bring_mut().and_then(|b| b.revision);
        let params = match expected {
            Some(r) => json!({"expected_revision": r}),
            None => json!({}),
        };
        let result = self.rt.call("edit.undo", params);
        self.bring_refresh_keys();
        if let Some(b) = self.bring_mut() {
            match result {
                Ok(_) => {
                    b.undone = true;
                    b.note = Some("Your keys are back as they were.".into());
                }
                Err(e) if e.code == "conflict" => {
                    b.note = Some(
                        "Something else was changed after these keys, so Undo here would undo that instead. Use Undo in the Edit menu to go back step by step."
                            .into(),
                    );
                }
                Err(e) => b.note = Some(format!("Could not undo: {}", e.message)),
            }
        }
        self.bring_focus(BringTarget::Done);
    }

    /// "Choose Another File…": the system's chooser on a Mac, otherwise a list of the folder.
    fn bring_another(&mut self) {
        #[cfg(all(target_os = "macos", not(test)))]
        {
            let home = std::env::var("HOME").unwrap_or_default();
            // The home folder, with the hidden files shown: the usual file is a dotfile.
            if let Some(path) = crate::app::folder_picker::choose_file_in(Some(&home), true) {
                self.bring_read(&path, false);
            }
        }
        #[cfg(any(not(target_os = "macos"), test))]
        {
            let dir = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("/"));
            self.bring_browse(&dir);
        }
    }

    #[cfg(any(not(target_os = "macos"), test))]
    fn bring_browse(&mut self, dir: &std::path::Path) {
        let Some(Popup::Files { dir, entries, .. }) = Some(super::file_popup("", dir)) else {
            return;
        };
        if let Some(b) = self.bring_mut() {
            b.phase = Phase::Browse;
            b.browse = Some((dir, entries));
            b.highlight = 0;
            b.first = 0;
        }
        self.bring_focus(BringTarget::Entry(0));
    }

    pub(super) fn bring_activate(&mut self, target: BringTarget) {
        match target {
            BringTarget::Candidate(i) => {
                let path = self.bring_mut().and_then(|b| b.candidates.get(i).cloned());
                if let Some(path) = path {
                    self.bring_read(&path, false);
                }
            }
            BringTarget::Another => self.bring_another(),
            BringTarget::Entry(i) => self.bring_entry(i),
            BringTarget::Cancel | BringTarget::Done => {
                if let Some(sheet) = self.settings_sheet.as_mut() {
                    sheet.popup = None;
                    sheet.focus = Target::Config(super::model::ConfigAction::BringKeys);
                }
            }
            BringTarget::Apply => self.bring_apply(),
            BringTarget::Undo => self.bring_undo(),
            BringTarget::Prefix => {
                if let Some(b) = self.bring_mut() {
                    b.recording = !b.recording;
                    b.note = b
                        .recording
                        .then(|| "Press the key you want as the prefix.".to_owned());
                }
            }
            BringTarget::Server => {
                if let Some(b) = self.bring_mut() {
                    b.server = !b.server;
                }
                self.bring_replan();
            }
            BringTarget::Take(id) => {
                if let Some(b) = self.bring_mut() {
                    match b.take.iter().position(|l| *l == id) {
                        Some(at) => {
                            b.take.remove(at);
                        }
                        None => b.take.push(id),
                    }
                }
                self.bring_replan();
            }
        }
    }

    fn bring_entry(&mut self, i: usize) {
        let Some((dir, entries)) = self.bring_mut().and_then(|b| b.browse.clone()) else {
            return;
        };
        let Some((name, is_dir)) = entries.get(i).cloned() else {
            return;
        };
        let target = if name == ".." {
            std::path::Path::new(&dir)
                .parent()
                .map_or_else(|| std::path::PathBuf::from(&dir), |p| p.to_path_buf())
        } else {
            std::path::Path::new(&dir).join(&name)
        };
        if is_dir {
            #[cfg(any(not(target_os = "macos"), test))]
            self.bring_browse(&target);
        } else {
            self.bring_read(&target.display().to_string(), false);
        }
    }

    /// Keys the screen takes before the sheet does. True when it used the key.
    pub(super) fn bring_key(&mut self, key: &WinitKey) -> bool {
        let mods = self.modifiers;
        let Some(b) = self.bring_mut() else {
            return false;
        };
        let mut replan = false;
        if b.recording {
            if matches!(key, WinitKey::Named(NamedKey::Escape)) {
                b.recording = false;
                b.note = None;
                return true;
            }
            if let Some(chord) = crate::app::keyboard::key_chord(key, mods) {
                let has = ["ctrl+", "alt+", "cmd+"].iter().any(|m| chord.contains(m));
                if has {
                    b.prefix = Some(chord);
                    b.recording = false;
                    b.note = None;
                    replan = true;
                } else {
                    b.note = Some("A prefix key needs ⌃, ⌥ or ⌘ with it.".into());
                }
            }
            if replan {
                self.bring_replan();
            }
            return true;
        }
        let down = match key {
            WinitKey::Named(NamedKey::ArrowDown) => 1,
            WinitKey::Named(NamedKey::ArrowUp) => -1,
            WinitKey::Named(NamedKey::PageDown) => 5,
            WinitKey::Named(NamedKey::PageUp) => -5,
            _ => return false,
        };
        match b.phase {
            Phase::Choose | Phase::Browse => {
                let n = if b.phase == Phase::Choose {
                    b.candidates.len()
                } else {
                    b.browse.as_ref().map_or(0, |(_, e)| e.len())
                };
                if n == 0 {
                    return true;
                }
                b.highlight =
                    (b.highlight as i64 + i64::from(down)).clamp(0, n as i64 - 1) as usize;
                let at = b.highlight;
                let target = if b.phase == Phase::Choose {
                    BringTarget::Candidate(at)
                } else {
                    BringTarget::Entry(at)
                };
                self.bring_focus(target);
            }
            Phase::Plan | Phase::Done => self.bring_scroll(i64::from(down)),
        }
        true
    }

    fn bring_scroll(&mut self, by: i64) {
        if let Some(b) = self.bring_mut() {
            let n = b.rows().len() as i64;
            b.first = (b.first as i64 + by).clamp(0, (n - 1).max(0)) as usize;
        }
    }

    /// The wheel over the list.
    pub(super) fn bring_wheel(&mut self, dy: f32) -> bool {
        if self.bring_mut().is_none() {
            return false;
        }
        let steps = (dy / 30.0).round() as i64;
        let steps = if steps == 0 {
            dy.signum() as i64
        } else {
            steps
        };
        self.bring_scroll(steps);
        self.force_dirty = true;
        self.sync();
        true
    }
}

const CARD_MAX_W: f32 = 900.0;
const CARD_MAX_H: f32 = 680.0;

fn cap(out: &mut Out, x: f32, y: f32, h: f32, label: &str, size: f32) -> f32 {
    let c = out.c;
    let w = (tw(label, size) + 14.0).max(h);
    out.shape(
        [x, y, w, h],
        mix(c.surface, c.text, 0.1),
        mix(c.surface, c.text, 0.16),
        6.0,
        0.0,
    );
    out.text_aligned([x, y, w, h], label, c.text, size, false, 1);
    w + 6.0
}

/// Draws the screen over the whole window. `size` is the window in points.
pub(super) fn draw(out: &mut Out, sheet: &SettingsSheet, b: &Bring, size: [f32; 2]) {
    let c = out.c;
    let k = (c.metrics.text_size / 12.0).clamp(1.0, 1.4);
    out.shape(
        [0.0, 0.0, size[0], size[1]],
        if c.dark {
            [7, 10, 16, 150]
        } else {
            [20, 30, 48, 90]
        },
        [0; 4],
        0.0,
        0.0,
    );
    let w = (size[0] - 32.0).clamp(300.0, CARD_MAX_W);
    let h = (size[1] - 32.0).clamp(300.0, CARD_MAX_H);
    let card = [(size[0] - w) * 0.5, (size[1] - h) * 0.5, w, h];
    out.shape(card, c.surface, mix(c.surface, c.text, 0.12), 14.0, 40.0);
    let pad = 24.0;
    let inner = w - 2.0 * pad;
    let x = card[0] + pad;
    let mut y = card[1] + 20.0;
    let title_size = 20.0 * k.min(1.2);
    out.text(
        [x, y, inner - 190.0, title_size + 8.0],
        "Bring your keys",
        c.text,
        title_size,
        true,
    );
    out.notes.push("Bring your keys".to_owned());
    let sub = match b.phase {
        Phase::Choose => {
            "Choose a file of keys to read. Nothing is read until you choose.".to_owned()
        }
        Phase::Browse => "Choose a file. Folders open, files are read.".to_owned(),
        Phase::Plan => summary(b),
        Phase::Done => "Done.".to_owned(),
    };
    let sub_size = 13.0 * k;
    let sub_lines = wrap(&sub, sub_size, inner - 190.0, 2);
    for (i, line) in sub_lines.iter().enumerate() {
        out.text(
            [
                x,
                y + title_size + 10.0 + i as f32 * (sub_size + 5.0),
                inner - 190.0,
                sub_size + 4.0,
            ],
            line,
            c.muted,
            sub_size,
            false,
        );
    }
    out.notes.push(sub.clone());
    if matches!(b.phase, Phase::Plan | Phase::Choose | Phase::Browse) {
        let label = "Choose Another File…";
        let r = [x + inner - 176.0, y, 176.0, 34.0];
        out.button(r, label, Target::Bring(BringTarget::Another), false, true);
    }
    y += title_size + 14.0 + sub_lines.len() as f32 * (sub_size + 5.0) + 10.0;
    if let Some(note) = &b.note {
        let lines = wrap(note, 12.5 * k, inner, 2);
        for (i, line) in lines.iter().enumerate() {
            out.text(
                [x, y + i as f32 * (12.5 * k + 5.0), inner, 12.5 * k + 4.0],
                line,
                c.accent,
                12.5 * k,
                false,
            );
        }
        out.notes.push(note.clone());
        y += lines.len() as f32 * (12.5 * k + 5.0) + 6.0;
    }
    let bottom = card[1] + card[3];
    match b.phase {
        Phase::Choose => draw_choose(out, b, [x, y, inner, bottom - y - 72.0], k),
        Phase::Browse => draw_browse(out, b, [x, y, inner, bottom - y - 72.0], k),
        Phase::Plan | Phase::Done => draw_plan(out, sheet, b, [x, y, inner, bottom - y - 8.0], k),
    }
    if matches!(b.phase, Phase::Choose | Phase::Browse) {
        let by = bottom - 20.0 - 34.0;
        out.button(
            [x + inner - 110.0, by, 110.0, 34.0],
            "Cancel",
            Target::Bring(BringTarget::Cancel),
            false,
            true,
        );
    }
}

fn draw_choose(out: &mut Out, b: &Bring, area: UiRect, k: f32) {
    let c = out.c;
    if b.candidates.is_empty() {
        let text = "No tmux file was found in your home folder. Choose a file to read.";
        for (i, line) in wrap(text, 13.0 * k, area[2], 3).iter().enumerate() {
            out.text(
                [
                    area[0],
                    area[1] + i as f32 * (13.0 * k + 6.0),
                    area[2],
                    13.0 * k + 4.0,
                ],
                line,
                c.text,
                13.0 * k,
                false,
            );
        }
        out.notes.push(text.to_owned());
        return;
    }
    let row_h = 44.0 * k;
    for (i, path) in b.candidates.iter().enumerate() {
        let r = [area[0], area[1] + i as f32 * (row_h + 6.0), area[2], row_h];
        if r[1] + r[3] > area[1] + area[3] {
            break;
        }
        let on = b.highlight == i;
        out.shape(
            r,
            if on {
                mix(c.surface, c.accent, 0.12)
            } else {
                mix(c.surface, c.text, 0.05)
            },
            mix(c.surface, c.text, 0.1),
            9.0,
            0.0,
        );
        out.text(
            [r[0] + 14.0, r[1], r[2] - 28.0, r[3]],
            &tilde(path),
            c.text,
            13.5 * k,
            true,
        );
        out.hit(
            r,
            Target::Bring(BringTarget::Candidate(i)),
            &format!("Read {}", tilde(path)),
            HitKind::Button,
            "",
            None,
            true,
        );
    }
}

fn draw_browse(out: &mut Out, b: &Bring, area: UiRect, k: f32) {
    let c = out.c;
    let Some((dir, entries)) = &b.browse else {
        return;
    };
    out.text(
        [area[0], area[1], area[2], 18.0],
        &tilde(dir),
        c.muted,
        12.0 * k,
        false,
    );
    let row_h = 28.0 * k;
    let top = area[1] + 24.0;
    let shown = (((area[1] + area[3] - top) / row_h).floor() as usize).max(1);
    let first = b.highlight.saturating_sub(shown - 1);
    for (n, (name, is_dir)) in entries.iter().enumerate().skip(first).take(shown) {
        let r = [area[0], top + (n - first) as f32 * row_h, area[2], row_h];
        let on = n == b.highlight;
        if on {
            out.shape(r, mix(c.surface, c.accent, 0.14), [0; 4], 7.0, 0.0);
        }
        let label = if *is_dir {
            format!("{name}/")
        } else {
            name.clone()
        };
        out.text(
            [r[0] + 10.0, r[1], r[2] - 20.0, r[3]],
            &label,
            c.text,
            13.0 * k,
            on,
        );
        out.hit(
            r,
            Target::Bring(BringTarget::Entry(n)),
            &label,
            HitKind::Option,
            "",
            Some(on),
            true,
        );
    }
}

fn status_label(out: &mut Out, status: RowStatus) -> [u8; 4] {
    let c = out.c;
    match status {
        RowStatus::Works => c.status_ink(Status::Succeeded),
        RowStatus::InUse => c.status_ink(Status::AwaitingInput),
        RowStatus::Left => c.muted,
    }
}

fn draw_plan(out: &mut Out, sheet: &SettingsSheet, b: &Bring, area: UiRect, k: f32) {
    let c = out.c;
    let [x, top, w, _] = area;
    let bottom = area[1] + area[3];
    let done = b.phase == Phase::Done;
    // The bar at the bottom: a sentence on the left, the buttons on the right.
    let bar_h = 56.0;
    let bar_y = bottom - bar_h;
    out.shape(
        [x, bar_y, w, 1.0],
        mix(c.surface, c.text, 0.1),
        [0; 4],
        0.0,
        0.0,
    );
    let (_, _, in_use, left) = b.counts();
    let (foot, foot_w) = if done {
        (String::new(), 0.0)
    } else {
        (
            "The ⌘ keys stay as they are. You can undo this.".to_owned(),
            w - 2.0 * 124.0 - 150.0,
        )
    };
    if !done {
        let lines = wrap(&foot, 12.5 * k, foot_w.max(120.0), 2);
        for (i, line) in lines.iter().enumerate() {
            out.text(
                [
                    x,
                    bar_y + 10.0 + i as f32 * (12.5 * k + 4.0),
                    foot_w.max(120.0),
                    12.5 * k + 3.0,
                ],
                line,
                c.muted,
                12.5 * k,
                false,
            );
        }
        out.notes.push(foot);
        out.button(
            [x + w - 124.0 - 8.0 - 150.0, bar_y + 12.0, 124.0, 34.0],
            "Cancel",
            Target::Bring(BringTarget::Cancel),
            false,
            true,
        );
        let n = b.to_use();
        let applies = b.plan["counts"]["applies"] == true;
        let label = if n == 0 && applies {
            "Use the Setting".to_owned()
        } else if n == 0 {
            "Nothing to Use".to_owned()
        } else {
            format!("Use {n} {}", if n == 1 { "Key" } else { "Keys" })
        };
        let r = [x + w - 150.0, bar_y + 12.0, 150.0, 34.0];
        if n == 0 && !applies {
            out.disabled_button(r, &label, Target::Bring(BringTarget::Apply));
        } else {
            out.button(r, &label, Target::Bring(BringTarget::Apply), true, true);
        }
    }
    if done {
        draw_done(out, b, [x, top, w, bar_y - top], k);
        let r = [x + w - 110.0, bar_y + 12.0, 110.0, 34.0];
        out.button(r, "Done", Target::Bring(BringTarget::Done), true, true);
        if !b.undone {
            out.button(
                [r[0] - 8.0 - 110.0, r[1], 110.0, 34.0],
                "Undo",
                Target::Bring(BringTarget::Undo),
                false,
                true,
            );
        }
        return;
    }
    // The switch for panes on a server.
    let why = "Seyal cannot see what runs on a server. On this Mac it sees tmux and steps aside by itself.";
    let why_lines = wrap(why, 12.0 * k, w - 80.0, 3);
    let sw_h = 12.0 + 16.0 * k + why_lines.len() as f32 * (12.0 * k + 4.0) + 4.0;
    let sw_y = bar_y - sw_h - 6.0;
    out.text(
        [x, sw_y + 4.0, w - 70.0, 16.0 * k],
        "In panes on a server, send the prefix to the server",
        c.text,
        13.0 * k,
        true,
    );
    for (i, line) in why_lines.iter().enumerate() {
        out.text(
            [
                x,
                sw_y + 6.0 + 16.0 * k + i as f32 * (12.0 * k + 4.0),
                w - 80.0,
                12.0 * k + 3.0,
            ],
            line,
            c.muted,
            12.0 * k,
            false,
        );
    }
    out.notes.push(format!(
        "In panes on a server, send the prefix to the server. {why}"
    ));
    draw_toggle(
        out,
        [x + w - 46.0, sw_y + 8.0, 46.0, 26.0],
        b.server,
        "bring.server",
        Target::Bring(BringTarget::Server),
        "In panes on a server, send the prefix to the server",
        true,
    );
    // The prefix.
    let origin = if b.prefix.is_some() {
        "You chose it."
    } else if b.prefix_from_file() {
        "From your file."
    } else {
        "Your current prefix."
    };
    let how = format!(
        "{origin} Press it, let go, then press the next key. Twice sends it to the program."
    );
    let how_lines = wrap(&how, 12.0 * k, w - 260.0, 3);
    let pre_h = (18.0 + 16.0 * k + how_lines.len() as f32 * (12.0 * k + 3.0) + 10.0).max(58.0);
    let pre = [x, top, w, pre_h];
    out.shape(
        pre,
        mix(c.surface, c.text, 0.05),
        mix(c.surface, c.text, 0.08),
        10.0,
        0.0,
    );
    out.text(
        [pre[0] + 16.0, pre[1] + 8.0, w - 260.0, 16.0 * k],
        "Prefix key",
        c.text,
        13.5 * k,
        true,
    );
    for (i, line) in how_lines.iter().enumerate() {
        out.text(
            [
                pre[0] + 16.0,
                pre[1] + 10.0 + 16.0 * k + i as f32 * (12.0 * k + 3.0),
                w - 260.0,
                12.0 * k + 3.0,
            ],
            line,
            c.muted,
            12.0 * k,
            false,
        );
    }
    let chip = if b.recording {
        "Press a key…".to_owned()
    } else {
        pretty_chord(&b.prefix_chord())
    };
    let change = [
        pre[0] + pre[2] - 16.0 - 104.0,
        pre[1] + (pre_h - 34.0) * 0.5,
        104.0,
        34.0,
    ];
    let cw = tw(&chip, 12.5 * k) + 16.0;
    cap(
        out,
        change[0] - 12.0 - cw,
        pre[1] + (pre_h - 24.0) * 0.5,
        24.0,
        &chip,
        12.5 * k,
    );
    out.button(
        change,
        "Change…",
        Target::Bring(BringTarget::Prefix),
        false,
        true,
    );
    out.notes.push(format!(
        "Prefix key {}. {how}",
        pretty_chord(&b.prefix_chord())
    ));
    // The list.
    let head_y = pre[1] + pre_h + 12.0;
    let narrow = w < 640.0;
    let cols = if narrow {
        [0.0, 0.0, 0.0]
    } else {
        [0.0, w * 0.22, w * 0.46]
    };
    let head = if narrow {
        "Your key, what it did, and what it does in Seyal"
    } else {
        ""
    };
    if narrow {
        out.text([x + 4.0, head_y, w, 16.0], head, c.muted, 12.0 * k, false);
    } else {
        for (col, label) in cols.iter().zip(["Your key", "In your file", "In Seyal"]) {
            out.text(
                [x + 4.0 + col, head_y, w * 0.24, 16.0],
                label,
                c.muted,
                12.0 * k,
                false,
            );
        }
    }
    let list_top = head_y + 22.0;
    let list_bottom = sw_y - 6.0;
    out.shape(
        [x, list_top - 2.0, w, 1.0],
        mix(c.surface, c.text, 0.1),
        [0; 4],
        0.0,
        0.0,
    );
    let row_h = if narrow { 52.0 * k } else { 38.0 * k };
    let rows = b.rows();
    let fit = (((list_bottom - list_top) / row_h).floor() as usize).max(1);
    let first = b.first.min(rows.len().saturating_sub(1));
    for r in &rows {
        out.notes.push(r.spoken.clone());
    }
    for (n, r) in rows.iter().enumerate().skip(first).take(fit) {
        let ry = list_top + (n - first) as f32 * row_h;
        draw_row(out, sheet, b, r, [x, ry, w - 10.0, row_h], narrow, cols, k);
    }
    if rows.len() > fit {
        let track = [
            x + w - 5.0,
            list_top,
            4.0,
            (list_bottom - list_top).max(10.0),
        ];
        out.shape(track, mix(c.surface, c.text, 0.06), [0; 4], 2.0, 0.0);
        let th = (track[3] * fit as f32 / rows.len() as f32).max(24.0);
        let ty = track[1] + (track[3] - th) * first as f32 / (rows.len() - fit).max(1) as f32;
        out.shape(
            [track[0], ty, 4.0, th],
            mix(c.surface, c.text, 0.35),
            [0; 4],
            2.0,
            0.0,
        );
    }
    let _ = (in_use, left);
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    out: &mut Out,
    _sheet: &SettingsSheet,
    _b: &Bring,
    r: &RowView,
    rect: UiRect,
    narrow: bool,
    cols: [f32; 3],
    k: f32,
) {
    let c = out.c;
    let [x, y, w, h] = rect;
    out.shape(
        [x, y + h - 1.0, w, 1.0],
        mix(c.surface, c.text, 0.07),
        [0; 4],
        0.0,
        0.0,
    );
    let line_h = if narrow { h * 0.5 } else { h };
    let ink = status_label(out, r.status);
    let caps_y = y + (line_h - 24.0) * 0.5;
    let mut cx = x + 4.0;
    for label in &r.caps {
        cx += cap(out, cx, caps_y, 24.0, label, 12.5 * k);
    }
    let text_size = 13.0 * k;
    let mark = match r.status {
        RowStatus::Works => "✓ Works",
        RowStatus::InUse => "In use",
        RowStatus::Left => "Left out",
    };
    if narrow {
        let rest = (w - (cx - x) - 4.0).max(60.0);
        let line = format!("{} → {}", r.file, r.does);
        let shown = wrap(&line, text_size, rest, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text(
            [cx + 6.0, y, rest, line_h],
            &shown,
            c.text,
            text_size,
            false,
        );
        let why = if r.why.is_empty() {
            mark.to_owned()
        } else {
            format!("{mark}. {}", r.why)
        };
        let take_w = if r.status == RowStatus::InUse {
            96.0
        } else {
            0.0
        };
        let shown = wrap(&why, 12.0 * k, w - take_w - 8.0, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text(
            [x + 4.0, y + line_h, w - take_w - 8.0, line_h],
            &shown,
            ink,
            12.0 * k,
            false,
        );
    } else {
        let file_w = cols[2] - cols[1] - 10.0;
        let file = wrap(&r.file, text_size, file_w, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text(
            [x + 4.0 + cols[1], y, file_w, line_h],
            &file,
            c.text,
            text_size,
            false,
        );
        let does_w = w * 0.26 - 10.0;
        let does = wrap(&r.does, text_size, does_w, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        out.text(
            [x + 4.0 + cols[2], y, does_w, line_h],
            &does,
            if r.status == RowStatus::Left {
                c.muted
            } else {
                c.text
            },
            text_size,
            false,
        );
        let sx = x + 4.0 + w * 0.72;
        let take_w = if r.status == RowStatus::InUse {
            84.0
        } else {
            0.0
        };
        let sw = (x + w - sx - take_w - 4.0).max(60.0);
        let say = if r.why.is_empty() {
            mark.to_owned()
        } else {
            format!("{mark}. {}", r.why)
        };
        let mut lines = wrap(&say, 12.0 * k, sw, 2);
        if lines.len() == 1 {
            lines = vec![say];
        }
        for (i, line) in lines.iter().take(2).enumerate() {
            let ly = y
                + (line_h - lines.len().min(2) as f32 * (12.0 * k + 3.0)) * 0.5
                + i as f32 * (12.0 * k + 3.0);
            out.text([sx, ly, sw, 12.0 * k + 3.0], line, ink, 12.0 * k, i == 0);
        }
    }
    if r.status == RowStatus::InUse {
        let label = if r.taken { "Taking it" } else { "Take it" };
        let bw = 78.0;
        let by = if narrow {
            y + line_h + (line_h - 26.0) * 0.5
        } else {
            y + (h - 26.0) * 0.5
        };
        let br = [x + w - bw - 2.0, by, bw, 26.0];
        out.shape(
            br,
            if r.taken {
                mix(c.surface, c.accent, 0.2)
            } else {
                mix(c.surface, c.text, 0.06)
            },
            if r.taken {
                c.accent
            } else {
                mix(c.surface, c.text, 0.14)
            },
            13.0,
            0.0,
        );
        out.text_aligned(br, label, c.text, 12.0 * k, r.taken, 1);
        out.hit(
            br,
            Target::Bring(BringTarget::Take(r.id.clone())),
            &format!("Take it: {}", r.caps.join(" ")),
            HitKind::Switch,
            "",
            Some(r.taken),
            true,
        );
    }
}

fn draw_done(out: &mut Out, b: &Bring, area: UiRect, k: f32) {
    let c = out.c;
    let written = b
        .result
        .as_ref()
        .map_or(0, |r| r["written"].as_array().map_or(0, Vec::len));
    let (_, _, in_use, left) = b.counts();
    let mut lines = vec![if b.undone {
        "Your keys are back as they were.".to_owned()
    } else {
        format!(
            "Now using {} from {}.",
            plural(written as u64, "key", "keys"),
            tilde(&b.path)
        )
    }];
    if !b.undone {
        let untaken = in_use.saturating_sub(b.result.as_ref().map_or(0, |_| b.take.len() as u64));
        if untaken > 0 {
            lines.push(format!(
                "{} left as {}, because the key is in use.",
                plural(untaken, "key was", "keys were"),
                if untaken == 1 { "it was" } else { "they were" }
            ));
        }
        if left > 0 {
            lines.push(format!(
                "{} left out.",
                plural(left, "key was", "keys were")
            ));
        }
        if b.result
            .as_ref()
            .is_some_and(|r| r["prefix"]["changes"] == true)
        {
            lines.push(format!(
                "The prefix is now {}.",
                pretty_chord(&b.prefix_chord())
            ));
        }
        lines.push("Undo brings your keys back as they were before.".to_owned());
    }
    for (i, line) in lines.iter().enumerate() {
        out.text(
            [
                area[0],
                area[1] + 8.0 + i as f32 * (13.0 * k + 8.0),
                area[2],
                13.0 * k + 4.0,
            ],
            line,
            if i == 0 { c.text } else { c.muted },
            13.0 * k,
            i == 0,
        );
        out.notes.push(line.clone());
    }
}

#[cfg(test)]
#[path = "tests/bring_tests.rs"]
mod bring_tests;
