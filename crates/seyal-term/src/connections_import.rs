//! "Save hosts from your SSH config", a page of the Connections view (#447): Core's
//! `host.import_ssh_config` dry run lists the config's hosts with their status, the person ticks
//! the new ones, and the confirmed import answers with a summary. Nothing is saved before Save is
//! pressed, and the window never reads the ssh config itself: every fact here comes from that one
//! Core action.

use serde_json::{Value, json};

use super::super::cx::cards::{Ctl, IMPORT_ROW, Pen};
use super::super::gpu::UiRect;
use super::super::kit::{self, ButtonKind, Weight};
use super::App;

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) enum Phase {
    /// The dry run is running (`ssh -G` for each alias).
    #[default]
    Reading,
    /// The confirmed import is running.
    Importing,
    Failed(String),
    /// The confirmed import was refused: the file was read.
    NotSaved(String),
    Choose,
    Done {
        imported: usize,
        not_imported: Vec<String>,
    },
}

/// One alias of the config as the dry run reported it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Row {
    pub alias: String,
    /// `user@host[:port]` and the jump host.
    pub place: String,
    /// Core's status word for the alias.
    pub status: String,
    pub reason: String,
    /// Only a `new` alias can be imported.
    pub can: bool,
    pub picked: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct ImportView {
    pub phase: Phase,
    /// The config file, once Core has named it.
    pub path: String,
    pub rows: Vec<Row>,
    /// `Host` patterns that name no single host (wildcards, negations).
    pub patterns: usize,
    /// The one alias the page was opened to save: it alone starts ticked.
    pub only: Option<String>,
}

impl ImportView {
    fn picked(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.can && r.picked)
            .map(|r| r.alias.clone())
            .collect()
    }

    /// Reads a dry run's reply into rows; every `new` alias starts ticked.
    fn read_candidates(&mut self, v: &Value) {
        self.path = v["path"].as_str().unwrap_or("").to_owned();
        let skipped = v["skipped"].as_array().map(Vec::len);
        let counted = v["skipped_patterns"].as_u64();
        self.patterns = skipped.or(counted.map(|n| n as usize)).unwrap_or(0);
        self.rows = v["candidates"]
            .as_array()
            .map(|cs| cs.iter().map(row_of).collect())
            .unwrap_or_default();
        if let Some(only) = &self.only {
            for row in &mut self.rows {
                row.picked = row.can && row.alias == *only;
            }
        }
        self.phase = Phase::Choose;
    }
}

fn row_of(c: &Value) -> Row {
    let e = &c["effective"];
    let mut place = String::new();
    if let Some(host) = e["hostname"].as_str() {
        if let Some(user) = e["user"].as_str().filter(|u| !u.is_empty()) {
            place = format!("{user}@");
        }
        place.push_str(host);
        if let Some(port) = e["port"].as_u64().filter(|p| *p != 22) {
            place.push_str(&format!(":{port}"));
        }
        if e["proxy_jump"].is_string() {
            place.push_str(" \u{b7} via jump host");
        }
    }
    let reason = c["reason"].as_str().unwrap_or("");
    let status = c["status"].as_str().unwrap_or("");
    let mut at = place
        .strip_suffix(" \u{b7} via jump host")
        .unwrap_or(&place)
        .to_owned();
    if let Some(jump) = e["proxy_jump"].as_str() {
        at.push_str(&format!(" \u{b7} through {jump}"));
    }
    Row {
        alias: c["alias"].as_str().unwrap_or("").to_owned(),
        place: super::super::panels::plain(&at, 300),
        status: status.to_owned(),
        reason: super::super::panels::plain(reason, 300),
        can: status == "new",
        picked: status == "new",
    }
}

impl App {
    /// Core answered the dry run or the import. An answer for a view that was closed is dropped.
    pub(in crate::app) fn ssh_import_answered(&mut self, value: &Value) {
        let Some(view) = self.conn.import.as_mut() else {
            return;
        };
        // A reply must be the one this phase waits for: a late import answer from a view that was
        // closed and opened again must not turn a fresh reading into a summary, nor the reverse.
        let confirmed = value["dry_run"] == json!(false);
        let wanted = match view.phase {
            Phase::Reading => value.get("error").is_some() || !confirmed,
            Phase::Importing => value.get("error").is_some() || confirmed,
            _ => false,
        };
        if !wanted {
            return;
        }
        if let Some(error) = value.get("error") {
            let why = error["message"]
                .as_str()
                .unwrap_or("Core did not answer")
                .to_owned();
            view.phase = if view.phase == Phase::Importing {
                Phase::NotSaved(why)
            } else {
                Phase::Failed(why)
            };
        } else if confirmed {
            let not_imported = value["not_imported"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|x| x["alias"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            view.phase = Phase::Done {
                imported: value["imported"].as_array().map_or(0, Vec::len),
                not_imported,
            };
            self.refresh_hosts();
        } else {
            view.read_candidates(value);
        }
        self.force_dirty = true;
    }
}

// ---------------------------------------------------------------- the page

pub(in crate::app) const PAGE_TITLE: &str = "Save hosts from your SSH config";
const PAGE_GROUP: &str = "Put them in group";
const UNREADABLE: &str = "ssh could not read this entry";

/// `They keep following ~/.ssh/config, …` with the file Core read.
fn shown_path(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home).filter(|_| !home.is_empty()) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ if path.is_empty() => "~/.ssh/config".to_owned(),
        _ => super::super::panels::plain(path, 300),
    }
}

fn follows(path: &str) -> String {
    format!(
        "They keep following {}, which Seyal never writes to. Listing their settings runs \
         your ssh, and any Match exec line in the file.",
        shown_path(path),
    )
}

fn wildcards(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 wildcard entry (Host *) is not a machine, so it is left out.".to_owned()),
        n => Some(format!(
            "{n} wildcard entries (Host *) are not machines, so they are left out."
        )),
    }
}

/// The second line of a row, and the word at its right.
fn page_row(row: &Row) -> (String, Option<&'static str>) {
    match row.status.as_str() {
        "new" => (row.place.clone(), None),
        "already_saved" => (row.place.clone(), Some("Saved")),
        "conflict" => (row.place.clone(), Some("Name in use")),
        _ if row.reason.starts_with("cannot be saved") => (row.reason.clone(), Some("Skipped")),
        // A short row of a large read gives no such reason: it is read, or says why.
        _ if row.reason.ends_with("is too long") => (row.reason.clone(), Some("Skipped")),
        _ if !row.place.is_empty() => (
            format!("Cannot be saved as it is \u{b7} {}", row.place),
            Some("Skipped"),
        ),
        _ => (UNREADABLE.to_owned(), Some("Skipped")),
    }
}

fn save_label(count: usize) -> String {
    match count {
        1 => "Save 1 Host".to_owned(),
        n => format!("Save {n} Hosts"),
    }
}

const PAGE_HEAD: f32 = 96.0;
const COMPACT_HEAD: f32 = 74.0;
/// The wildcard explanation, group label and button row below a full list.
const PAGE_FOOT: f32 = 118.0;

fn compact_page(height: f32) -> bool {
    height < PAGE_HEAD + IMPORT_ROW + PAGE_FOOT
}

fn page_list(area: UiRect) -> UiRect {
    let [x, y, w, h] = area;
    let inner = (w - 48.0).clamp(0.0, 520.0);
    let (head, foot) = if compact_page(h) {
        (COMPACT_HEAD, 69.0)
    } else {
        (PAGE_HEAD, PAGE_FOOT)
    };
    [x + 24.0, y + head, inner, (h - head - foot).max(IMPORT_ROW)]
}

const BACK_TO_LIST: &str = "Back to the List";

/// What the page says in place of a list: a title and what goes under it.
fn message(view: &ImportView) -> Option<(String, String)> {
    let plain = |why: &str| super::super::panels::plain(why, 300);
    let said = |title: &str, detail: String| Some((title.to_owned(), detail));
    match &view.phase {
        Phase::Reading => said("Reading your SSH config\u{2026}", String::new()),
        Phase::Importing => said(
            "Saving\u{2026}",
            "Closing this page does not stop the save.".to_owned(),
        ),
        Phase::NotSaved(why) => said("Could not save the hosts", plain(why)),
        Phase::Failed(why) => said("Could not read the SSH config", plain(why)),
        Phase::Done {
            imported,
            not_imported,
        } => said(
            &format!("Saved {imported} of {}", imported + not_imported.len()),
            format!("Not saved: {}", plain(&not_imported.join(", "))),
        ),
        Phase::Choose if view.rows.is_empty() => said(
            "No hosts to save",
            "The file names no single host.".to_owned(),
        ),
        Phase::Choose => None,
    }
}

/// The page in `area`: the hosts with a tick on the new ones, the group and the buttons.
fn draw_in(
    view: &ImportView,
    pen: &mut Pen<'_>,
    area: UiRect,
    (group, naming, scroll): (&str, bool, f32),
) {
    let [_, y, _, h] = area;
    let colors = pen.colors;
    let second = pen.second();
    let [left, top, inner, room] = page_list(area);
    let compact = compact_page(h);
    let message = message(view);
    let mut title_width = inner;
    if compact && message.is_none() && view.patterns > 0 {
        let entries = if view.patterns == 1 {
            "entry"
        } else {
            "entries"
        };
        let said = format!("{} wildcard {entries} left out", view.patterns);
        let width = (kit::text_width(&said, 12.0) + 2.0).min(inner * 0.4);
        title_width -= width + 10.0;
        pen.cut(
            [left + inner - width, y + 19.0, width, 18.0],
            &said,
            12.0,
            second,
            Weight::Regular,
        );
    }
    pen.cut(
        [left, y + 18.0, title_width, 20.0],
        PAGE_TITLE,
        16.0,
        colors.text,
        Weight::Semibold,
    );
    if compact {
        let source = format!(
            "Follows {}. Seyal leaves this file unchanged.",
            shown_path(&view.path)
        );
        pen.cut(
            [left, y + 41.0, inner, 16.0],
            &source,
            12.0,
            second,
            Weight::Regular,
        );
        pen.cut(
            [left, y + 56.0, inner, 16.0],
            "Listing settings runs your ssh and any Match exec lines in the file.",
            12.0,
            second,
            Weight::Regular,
        );
    } else {
        pen.para([left, y + 46.0, inner], &follows(&view.path), 12.5, second);
    }
    let lowest = y + h - 46.0;
    if let Some((title, detail)) = message {
        pen.cut(
            [left, top, inner, 18.0],
            &title,
            13.0,
            colors.text,
            Weight::Medium,
        );
        pen.para([left, top + 20.0, inner], &detail, 12.0, second);
        let (ctl, label) = match view.phase {
            Phase::Done { .. } => (Ctl::Done, "Done"),
            // Nothing is left to cancel.
            Phase::Importing | Phase::NotSaved(_) => (Ctl::Cancel, "Close"),
            _ => (Ctl::Cancel, "Cancel"),
        };
        let wide = kit::button_width(label, None, false);
        pen.button(
            ctl,
            [left + inner - wide, lowest, wide, 32.0],
            label,
            ButtonKind::Secondary,
            false,
        );
        if matches!(view.phase, Phase::NotSaved(_)) {
            let back = kit::button_width(BACK_TO_LIST, None, false);
            let at = left + inner - wide - 8.0 - back;
            pen.button(
                Ctl::SaveHosts,
                [at, lowest, back, 32.0],
                BACK_TO_LIST,
                ButtonKind::Primary,
                false,
            );
        }
        return;
    }
    let capacity = ((room / IMPORT_ROW).floor() as usize).max(1);
    let first = ((scroll / IMPORT_ROW) as usize).min(view.rows.len().saturating_sub(capacity));
    let mut at = top;
    for (i, row) in view.rows.iter().enumerate().skip(first).take(capacity) {
        let (detail, chip) = page_row(row);
        let rect = [left - 10.0, at, inner + 20.0, IMPORT_ROW];
        if row.can {
            pen.hits.push((rect, Ctl::Row(i)));
            if super::super::scene::contains(rect, pen.pointer) {
                pen.fill(rect, 10.0, super::super::tokens::row_hover(colors.dark));
            }
            let tick = [left, at + 15.0, 16.0, 16.0];
            if row.picked {
                pen.fill(tick, 5.0, colors.accent);
                pen.check([left + 8.0, at + 23.0], super::super::tokens::ON_LENS);
            } else {
                pen.outline(tick, 5.0, second, 1.5);
            }
            if pen.ring == Some(Ctl::Row(i))
                && let Some(scene) = pen.scene.as_deref_mut()
            {
                kit::row_focus_ring(scene, rect, colors);
            }
        }
        let width = chip.map_or(0.0, |c| kit::text_width(c, 12.0) + 8.0);
        let text = inner - 28.0 - width;
        pen.cut(
            [left + 28.0, at + 6.0, text, 18.0],
            &row.alias,
            13.0,
            colors.text,
            Weight::Medium,
        );
        pen.cut(
            [left + 28.0, at + 24.0, text, 17.0],
            &detail,
            12.0,
            second,
            Weight::Regular,
        );
        if let Some(chip) = chip {
            pen.text(
                [left + inner - width + 8.0, at + 15.0, width, 17.0],
                chip,
                12.0,
                second,
                Weight::Regular,
            );
        }
        at += IMPORT_ROW;
    }
    at += 6.0;
    if !compact && let Some(sentence) = wildcards(view.patterns) {
        at += pen.para([left, at, inner], &sentence, 12.0, second);
    }
    // The group and the buttons follow the list, and stay in the page when it is long.
    let buttons = (at + 36.0).min(lowest);
    pen.text(
        [left, buttons - 23.0, 190.0, 17.0],
        PAGE_GROUP,
        12.0,
        second,
        Weight::Semibold,
    );
    let pick = [left, buttons - 1.0, 190.0_f32.min(inner * 0.4), 34.0];
    let chosen = if naming {
        "New group\u{2026}"
    } else if group.is_empty() {
        "None"
    } else {
        group
    };
    pen.ground(Ctl::Group, pick, pen.ring == Some(Ctl::Group), false);
    pen.cut(
        [pick[0] + 11.0, pick[1] + 8.0, pick[2] - 34.0, 18.0],
        chosen,
        13.0,
        colors.text,
        Weight::Regular,
    );
    pen.icon(
        [pick[0] + pick[2] - 16.0, pick[1] + 17.0],
        super::super::chrome::Icon::ChevronDown,
        second,
    );
    if naming {
        let field = [
            left + pick[2] + 8.0,
            pick[1],
            (inner * 0.3).min(160.0),
            34.0,
        ];
        let here = pen.ring == Some(Ctl::Name);
        pen.ground(Ctl::Name, field, here, false);
        pen.cut(
            [field[0] + 11.0, field[1] + 8.0, field[2] - 16.0, 18.0],
            if group.is_empty() {
                "Group name"
            } else {
                group
            },
            13.0,
            if group.is_empty() {
                second
            } else {
                colors.text
            },
            Weight::Regular,
        );
    }
    let count = view.picked().len();
    let label = save_label(count);
    let wide = kit::button_width(&label, None, false);
    let save = [left + inner - wide, buttons, wide, 32.0];
    pen.button(
        Ctl::SaveHosts,
        save,
        &label,
        ButtonKind::Primary,
        count == 0,
    );
    let cancel = kit::button_width("Cancel", None, false);
    let at = if naming && save[0] - cancel - 8.0 < left + pick[2] + 176.0 {
        // No room beside the name: above the buttons.
        [left + inner - cancel, buttons - 40.0, cancel, 32.0]
    } else {
        [save[0] - 8.0 - cancel, buttons, cancel, 32.0]
    };
    pen.button(Ctl::Cancel, at, "Cancel", ButtonKind::Secondary, false);
}

impl App {
    /// The page starts its dry run; the caller asks Core.
    pub(in crate::app) fn ssh_import_page_begin(&mut self) {
        self.conn.import = Some(ImportView::default());
    }

    /// The page just opened is for saving `alias`.
    pub(in crate::app) fn ssh_import_only(&mut self, alias: &str) {
        if let Some(view) = &mut self.conn.import {
            view.only = Some(alias.to_owned());
        }
    }

    /// What the button that leaves the page says: while or after saving, nothing is cancelled.
    pub(in crate::app) fn ssh_import_close_label(&self) -> &'static str {
        match self.conn.import.as_ref().map(|v| &v.phase) {
            Some(Phase::Importing | Phase::NotSaved(_)) => "Close",
            _ => "Cancel",
        }
    }

    pub(in crate::app) fn ssh_import_page_end(&mut self) {
        self.conn.import = None;
    }

    pub(in crate::app) fn ssh_import_draw_in(
        &self,
        pen: &mut Pen<'_>,
        area: UiRect,
        group: &str,
        naming: bool,
        scroll: f32,
    ) {
        if let Some(view) = &self.conn.import {
            draw_in(view, pen, area, (group, naming, scroll));
        }
    }

    pub(in crate::app) fn ssh_import_page_capacity(&self, area: UiRect) -> usize {
        ((page_list(area)[3] / IMPORT_ROW).floor() as usize).max(1)
    }

    pub(in crate::app) fn ssh_import_page_choosing(&self) -> bool {
        self.conn
            .import
            .as_ref()
            .is_some_and(|v| v.phase == Phase::Choose && !v.rows.is_empty())
    }

    /// Each alias: its name and whether it can be saved.
    pub(in crate::app) fn ssh_import_page_rows(&self) -> Vec<(String, bool)> {
        self.conn
            .import
            .as_ref()
            .filter(|v| v.phase == Phase::Choose)
            .map(|v| v.rows.iter().map(|r| (r.alias.clone(), r.can)).collect())
            .unwrap_or_default()
    }

    pub(in crate::app) fn ssh_import_page_picked(&self) -> usize {
        self.conn
            .import
            .as_ref()
            .filter(|v| v.phase == Phase::Choose)
            .map_or(0, |v| v.picked().len())
    }

    /// Core refused the save: the list can be gone back to.
    pub(in crate::app) fn ssh_import_page_refused(&self) -> bool {
        let phase = self.conn.import.as_ref().map(|v| &v.phase);
        matches!(phase, Some(Phase::NotSaved(_)))
    }

    pub(in crate::app) fn ssh_import_page_save_label(&self) -> String {
        if self.ssh_import_page_refused() {
            return BACK_TO_LIST.to_owned();
        }
        save_label(self.ssh_import_page_picked())
    }

    pub(in crate::app) fn ssh_import_page_toggle(&mut self, at: usize) {
        let row = self
            .conn
            .import
            .as_mut()
            .and_then(|v| v.rows.get_mut(at))
            .filter(|r| r.can);
        if let Some(row) = row {
            row.picked = !row.picked;
        }
    }

    /// The confirmed import of the ticked aliases; the page shows it is running.
    pub(in crate::app) fn ssh_import_page_request(&mut self, group: &str) -> Option<Value> {
        let view = self.conn.import.as_mut()?;
        // After a refused save the button goes back to the list, ticks as they were.
        if matches!(view.phase, Phase::NotSaved(_)) {
            view.phase = Phase::Choose;
            return None;
        }
        let select = view.picked();
        if select.is_empty() || view.phase != Phase::Choose {
            return None;
        }
        let mut params = json!({"path": view.path, "confirm": true, "select": select});
        if !group.is_empty() {
            params["group"] = json!(group);
        }
        view.phase = Phase::Importing;
        Some(params)
    }

    /// Once saved: how many, and how many were left out.
    pub(in crate::app) fn ssh_import_saved(&self) -> Option<(usize, usize)> {
        match &self.conn.import.as_ref()?.phase {
            Phase::Done {
                imported,
                not_imported,
            } => Some((*imported, not_imported.len())),
            _ => None,
        }
    }

    /// The page as a screen reader hears it.
    pub(in crate::app) fn ssh_import_page_lines(&self) -> Vec<(Option<Ctl>, String)> {
        let Some(view) = &self.conn.import else {
            return Vec::new();
        };
        let mut out = vec![
            (None, format!("{PAGE_TITLE}, heading")),
            (None, follows(&view.path)),
        ];
        if let Some((title, detail)) = message(view) {
            out.push((None, title));
            out.extend(Some(detail).filter(|d| !d.is_empty()).map(|d| (None, d)));
        }
        if view.phase == Phase::Choose {
            for (i, row) in view.rows.iter().enumerate() {
                let (detail, chip) = page_row(row);
                let mut said = format!("{}, {detail}", row.alias);
                if let Some(chip) = chip {
                    said = format!("{said}, {chip}");
                }
                if row.can {
                    let ticked = if row.picked { "checked" } else { "unchecked" };
                    said = format!("{said}, checkbox, {ticked}");
                }
                out.push((row.can.then_some(Ctl::Row(i)), said));
            }
            out.extend(wildcards(view.patterns).map(|s| (None, s)));
        }
        out
    }
}

#[cfg(test)]
#[path = "connections_import_tests.rs"]
mod tests;
