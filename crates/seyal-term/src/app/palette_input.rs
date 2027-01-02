//! The palette as the window runs it: rows from Core's `actions.search`, keys and clicks, and the hand-off from a chosen row to its parameter form or to the
//! action itself. Drawing is `popover::palette_ui` and `popover::form_ui`.

use super::dispatch::Dispatch;
use super::form::{Choice, Control, Outcome};
use super::form_build::{self, Context};
use super::palette_rows::{self, SEARCH_LIMIT};
use super::*;
use std::sync::atomic::Ordering;

#[cfg(test)]
#[path = "palette_input/menus_tests.rs"]
mod menus_tests;

#[cfg(test)]
#[path = "palette_input/forms_audit_tests.rs"]
mod forms_audit_tests;

#[cfg(test)]
#[path = "palette_input/back_tests.rs"]
mod back_tests;

#[cfg(test)]
#[path = "palette_input/here_tests.rs"]
mod here_tests;

#[cfg(test)]
#[path = "palette_input/search_order_tests.rs"]
mod search_order_tests;

/// The most of a plain search, and of any query the command search is asked about.
pub(super) const SEARCH_QUERY_CHARS: usize = 200;
pub(super) const SEARCH_QUERY_BYTES: usize = SEARCH_QUERY_CHARS * 4;

pub(super) fn bounded_pane_query(query: &str) -> String {
    query
        .chars()
        .scan(0usize, |bytes, ch| {
            let next = *bytes + ch.len_utf8();
            (next <= 128).then(|| {
                *bytes = next;
                ch
            })
        })
        .collect()
}

/// Whether a row's parameters include a saved layout to choose.
fn names_a_layout(args: &Value) -> bool {
    args.as_array()
        .into_iter()
        .flatten()
        .any(|a| a["kind"] == "layout")
}

impl App {
    /// The thing each reference parameter means right now, for context-dependent availability.
    pub(super) fn palette_scope(&self) -> Value {
        let mut context = serde_json::Map::new();
        // A window tab in front has no pane, tab or session a command could mean.
        let page = self.window_tab_front();
        for (key, value) in [
            ("pane", self.focused.as_str()),
            ("tab", self.tab.as_str()),
            ("workspace", self.workspace.as_str()),
            ("session", self.active_session().unwrap_or("")),
        ] {
            if !value.is_empty() && !(page && key != "workspace") {
                context.insert(key.into(), json!(value));
            }
        }
        Value::Object(context)
    }

    /// Where the person is, for the rows that fit it (`palette_here`).
    fn palette_place(&self) -> palette_here::Place {
        use palette_here::Place;
        if self.cx_is_under() && self.connections_front() {
            return Place::Connections;
        }
        let Some(row) = self.panels.pane_metadata(&self.focused) else {
            return Place::Shell;
        };
        if row.agent.is_some() {
            Place::Agent
        } else if row.kube.is_some() || row.kube_tool {
            Place::Cluster(
                row.kube
                    .clone()
                    .flatten()
                    .map(|place| panels::plain(&place.context, 40)),
            )
        } else if row.host.is_some() {
            Place::Server
        } else {
            Place::Shell
        }
    }

    /// What the focused pane, or the host selected on the Connections page, gives the place's
    /// commands (`palette_here`): a saved host, a Kubernetes context.
    fn palette_target(&self) -> palette_here::Target {
        let mut target = palette_here::Target::default();
        let label_of = |id: &str| {
            self.conn
                .hosts
                .iter()
                .find(|host| host.id == id)
                .map(|host| panels::plain(&host.label, 40))
        };
        if self.cx_is_under() && self.connections_front() {
            if let Some(id) = self.cx_selected_host() {
                target.host_label = label_of(&id);
                target.host_id = Some(id);
            }
            return target;
        }
        let Some(row) = self.panels.pane_metadata(&self.focused) else {
            return target;
        };
        target.pane = Some(self.focused.clone());
        target.agent = row.agent.as_ref().map(|agent| agent.name.clone());
        if let (Some(saved), Some(_)) = (&row.saved_host, &row.host) {
            target.host_label = Some(panels::plain(&saved.label, 40));
            target.host_id = Some(saved.id.clone());
        }
        if let Some(Some(place)) = &row.kube {
            target.context = Some(place.context.clone());
            target.namespace = place.namespace.clone();
        }
        target
    }

    /// Rows only this window can run, matching `query`.
    pub(super) fn local_palette_rows(&self, query: &str) -> Vec<Value> {
        let lowered = form::fold(query);
        let mut rows: Vec<Value> = self
            .palette_extras()
            .into_iter()
            .chain(self.palette_presets.iter().cloned())
            .filter(|row| action_matches(row, &lowered))
            // Open Command Output is found by asking for output (or a log), not by browsing.
            .filter(|row| {
                row["name"] != "Open Command Output\u{2026}"
                    || lowered.contains("output")
                    || lowered.contains("log")
            })
            .collect();
        rank_actions(&mut rows, &lowered);
        rows
    }

    /// Asks Core for the rows that match what was typed. The ask runs on a worker thread and
    /// only the newest one is used: the window never waits on the service, and a slow or stuck
    /// one leaves the list as it was with a "Searching..." line. Results arrive through
    /// [`App::poll_palette`].
    pub(super) fn refilter(&mut self) {
        self.search_page(0);
    }

    /// The next page of the same search, added below what is shown (the "N more commands" row).
    pub(super) fn palette_more(&mut self) {
        let at = self.palette_raw.len();
        self.search_page(at);
    }

    fn search_page(&mut self, offset: usize) {
        if self.scopes_search() {
            return;
        }
        self.palette_seq += 1;
        let seq = self.palette_seq;
        self.palette_latest.store(seq, Ordering::Release);
        // Only commands the catalogue has an entry for are listed. With nothing typed the list
        // is the primary ones; a search also finds the rest, ranked after them.
        let visibility = if form::trim_spaces(&self.query).is_empty() {
            json!(["primary"])
        } else {
            json!(["primary", "advanced"])
        };
        let browsing = form::trim_spaces(&self.query).is_empty() && offset == 0;
        let asked: String = form::trim_spaces(&self.query)
            .chars()
            .take(SEARCH_QUERY_CHARS)
            .collect();
        let mut scope = self.palette_scope();
        // A saved host the place acts on: Core lists its host commands as available only then.
        if browsing && let Some(host) = self.palette_target().host_id {
            scope["host_id"] = json!(host);
        }
        let request = json!({"query": asked, "visibility": visibility,
            "catalogued": true, "context": scope, "limit": SEARCH_LIMIT,
            "offset": offset, "brief": true});
        if self.palette_dispatch.is_none() {
            self.palette_dispatch = Dispatch::start(self.rt.clone(), "palette-search");
        }
        // What an earlier failed ask left unknown is asked again here, off the UI thread.
        let mut unknown = self.unknown_param_methods();
        if self.params_unknown("theme.import") && !unknown.iter().any(|id| id == "theme.import") {
            unknown.push("theme.import".into());
        }
        let portable_unknown = self.portable_unknown();
        let recent = self.palette_recent.clone();
        let recording_requested = !asked.is_empty()
            && action_matches(&palette_rows::recording_toggle(), &form::fold(&asked));
        let latest = self.palette_latest.clone();
        let hook = self.palette_hook.clone();
        // The place's own commands are asked for by id: Core's first page may not hold them.
        let here_ids: Vec<&'static str> = if browsing {
            self.palette_place().commands()
        } else {
            Vec::new()
        };
        // What the place's commands still ask for is known from the parameters the window keeps.
        let here_unknown = here_ids.iter().any(|id| self.params_unknown(id));
        let tx = self.palette_tx.clone();
        let proxy = self.proxy.clone();
        self.palette_pending = self.palette_dispatch.as_ref().is_some_and(|queue| {
            queue.submit(move |worker| {
                // A newer keystroke already replaced this one: do not trouble the service.
                if latest.load(Ordering::Acquire) != seq {
                    return;
                }
                let reply = match hook {
                    Some(hook) => hook(&request),
                    None => {
                    let favorites = worker
                        .call("settings.get", json!({"key": "palette.favorites"}))
                        .unwrap_or(Value::Null);
                    let search = worker
                        .call("actions.search", request.clone())
                        .unwrap_or(Value::Null);
                    let pane_query = request["query"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .scan(0usize, |bytes, ch| {
                            let next = *bytes + ch.len_utf8();
                            (next <= 128).then(|| {
                                *bytes = next;
                                ch
                            })
                        })
                        .collect::<String>();
                    let panes = if !pane_query.is_empty() {
                        worker
                            .call(
                                "session.search",
                                json!({"query":pane_query,"limit":8,"metadata_only":true}),
                            )
                            .unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    };
                    let wanted = palette_rows::parse_favorites(
                        favorites["value"].as_str().unwrap_or(""),
                    );
                    let saved_rows = if browsing {
                        saved_rows::fetch(
                            worker,
                            &search,
                            &wanted,
                            &recent,
                            &here_ids,
                            &request["context"],
                        )
                    } else {
                        Value::Null
                    };
                    let captures = if recording_requested {
                        worker.call("capture.list", json!({})).unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    };
                    let recording_context = &request["context"];
                    let recording_action = recording_context["session"]
                        .as_str()
                        .and_then(|session| palette_rows::recording_action(session, &captures))
                        .and_then(|id| {
                            let lookup = worker.call(
                                "actions.search",
                                json!({"query":id, "context":recording_context, "brief":true}),
                            ).ok()?;
                            lookup["results"].as_array()?.iter().find(|row| row["id"] == id).cloned()
                        });
                    json!({
                        "here": saved_rows["results"].clone(),
                        "here_args": if here_unknown {
                            worker.call("actions.list", json!({})).unwrap_or(Value::Null)
                        } else {
                            Value::Null
                        },
                        "params": unknown.iter().map(|m| {
                            (m.clone(), worker
                                .call("actions.search", json!({"query": m, "limit": 30}))
                                .unwrap_or(Value::Null))
                        }).collect::<serde_json::Map<_, _>>(),
                        "portable": if portable_unknown {
                            worker.call("settings.list", json!({})).unwrap_or(Value::Null)
                        } else {
                            Value::Null
                        },
                        "search": search,
                        "panes": panes,
                        "favorites": favorites,
                        "favorite_rows": saved_rows,
                        "captures": captures,
                        "recording_context": recording_context["session"],
                        "recording_action": recording_action,
                        "favorite_key": worker
                            .call("settings.get", json!({"key": "palette.favorite_key"}))
                            .unwrap_or(Value::Null),
                        "actions_key": worker
                            .call("settings.get", json!({"key": "palette.actions_key"}))
                            .unwrap_or(Value::Null),
                        "agents": worker.call("agent.list", json!({})).unwrap_or(Value::Null),
                        "conflicts": worker.call("keys.conflicts", json!({})).unwrap_or(Value::Null),
                    })
                    }
                };
                let _ = tx.send((seq, offset, reply));
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::PaletteReady);
                }
            })
        });
        self.force_dirty = true;
    }

    /// Takes in what the worker found. Replies to a search that is no longer the newest are dropped.
    pub(super) fn poll_palette(&mut self) {
        while let Ok((seq, query, response)) = self.pane_search_rx.try_recv() {
            if seq == self.pane_search_seq
                && self.overlay == Overlay::Search
                && query == bounded_pane_query(form::trim_spaces(&self.query))
            {
                self.pane_search_pending = false;
                self.search_results = pane_search_results(response);
                self.search_results
                    .retain(|row| form::also_found(row, &query));
                self.selected = self
                    .selected
                    .min(self.search_results.len().saturating_sub(1));
                self.force_dirty = true;
            }
        }
        while let Ok((id, fetched)) = self.prep_rx.try_recv() {
            if self.form_prep.as_ref().is_some_and(|p| p.id == id)
                && let Some(pending) = self.form_prep.take()
            {
                self.finish_palette_action(pending.name, pending.row, pending.from_list, fetched);
            }
        }
        while let Ok((seq, offset, reply)) = self.palette_rx.try_recv() {
            if seq == self.palette_seq {
                self.palette_pending = false;
                self.apply_palette_reply(offset, &reply);
            }
        }
    }

    /// Waits (briefly) for the newest search. For tests and scripted captures, never the window.
    pub(super) fn settle_palette(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while (self.palette_pending || self.form_prep.is_some() || self.pane_search_pending)
            && Instant::now() < end
        {
            self.poll_palette();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// `refilter` and wait for it.
    pub(super) fn refilter_now(&mut self) {
        self.refilter();
        self.settle_palette();
    }

    fn apply_palette_reply(&mut self, offset: usize, reply: &Value) {
        // A search still in flight when a pick opened must not replace the choices.
        if self.pick.is_some() || self.scopes.pilled() || self.overlay != Overlay::Palette {
            return;
        }
        let query = form::trim_spaces(&self.query).to_owned();
        let mac = cfg!(target_os = "macos");
        if let Some(agents) = reply["agents"].as_array() {
            self.palette_agents = agents.clone();
        }
        for (method, found) in reply["params"].as_object().into_iter().flatten() {
            self.remember_params(method, found);
        }
        self.remember_portable(&reply["portable"]);
        if !reply["here_args"].is_null() {
            let listed = reply["here_args"]
                .get("actions")
                .unwrap_or(&reply["here_args"]);
            for id in self.palette_place().commands() {
                self.remember_params(id, &json!({"results": listed}));
            }
        }
        if let Some(conflicts) = reply["conflicts"]["conflicts"].as_array() {
            self.key_conflicts = conflicts.clone();
        }
        if let Some(problems) = reply["conflicts"]["problems"].as_array() {
            self.key_problems = problems.clone();
        }
        if let Some(text) = reply["favorites"]["value"].as_str() {
            self.palette_favorites = palette_rows::parse_favorites(text);
        }
        if let Some(chord) = reply["favorite_key"]["value"].as_str() {
            self.palette_favorite_key = chord.to_owned();
        }
        if let Some(chord) = reply["actions_key"]["value"].as_str() {
            self.palette_actions_key = row_actions::actions_key(chord, mac);
        }
        let claimed = |chord: &str| {
            keyboard::window_chord_disabled(&self.user_bindings, chord)
                || !matches!(
                    keyboard::key_sequence_step(&self.user_bindings, chord),
                    keyboard::KeySequenceStep::None
                )
        };
        let page = reply["search"]["results"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if offset == 0 {
            self.palette_raw.clear();
        }
        self.palette_raw.extend(page);
        self.palette_matches = reply["search"]["matches"].as_u64().unwrap_or(0) as usize;
        let saved = |key: &str| {
            self.palette_favorites
                .iter()
                .chain(&self.palette_recent)
                .any(|id| id == key)
        };
        let file_import = self.action_accepts_param("theme.import", "create_if_absent");
        let rows_of = |result| {
            palette_rows::rows_from_search_preserving(result, mac, &claimed, &saved)
                .into_iter()
                .filter(move |row| file_import || row["key"] != palette_rows::THEME_FILE_ROW)
        };
        let mut rows: Vec<Value> = self
            .palette_raw
            .iter()
            .flat_map(rows_of)
            .filter(|row| form::also_found(row, &query))
            .collect();
        for row in reply["favorite_rows"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(rows_of)
        {
            let key = palette_rows::key_of(&row);
            if saved(key) && !rows.iter().any(|row| palette_rows::key_of(row) == key) {
                rows.push(row);
            }
        }
        for row in &mut rows {
            if let Some(note) =
                palette_rows::shadow_note(&self.key_conflicts, row["name"].as_str().unwrap_or(""))
            {
                row["conflict"] = json!(note);
            }
        }
        if !query.is_empty() {
            rows.extend(self.local_palette_rows(&query));
            let mut toggle = palette_rows::recording_toggle();
            if action_matches(&toggle, &form::fold(&query)) {
                let session = self.active_session();
                let captures = &reply["captures"];
                palette_rows::recording_state(&mut toggle, session, captures);
                if toggle["available"] == true {
                    let action = &reply["recording_action"];
                    let id = session
                        .and_then(|session| palette_rows::recording_action(session, captures));
                    let current = reply["recording_context"].as_str() == session
                        && action["id"].as_str() == id;
                    let permitted = current && action["available"] == true;
                    toggle["available"] = json!(permitted);
                    if !permitted {
                        toggle["reason"] = action["unavailable_reason"]
                            .as_str()
                            .filter(|_| current)
                            .unwrap_or("couldn’t check recording permissions")
                            .into();
                        if current {
                            toggle["code"] = action["unavailable_code"].clone();
                        }
                    }
                }
                rows.push(toggle);
            }
        }
        let pane_rows: Vec<Value> = if offset == 0 {
            pane_search_results(reply["panes"].clone())
                .into_iter()
                .take(8)
                .map(|pane| {
                    let title = pane["title"].as_str().unwrap_or("Pane");
                    let objective = pane["objective_match"].as_str();
                    json!({
                        "kind":"pane", "pane":pane["pane"], "session":pane["session"],
                        "tab":pane["tab"], "workspace":pane["workspace"],
                        "key":format!("pane:{}", pane["pane"].as_str().unwrap_or("")),
                        "title":title, "name":title, "group":"Panes", "section":"Panes",
                        "description":objective.unwrap_or("Open matching pane"),
                        "objective_match":objective,
                        "objective_historical":pane["objective_historical"],
                        "available":true
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let no_command_matches = rows.is_empty();
        let unique_objective = (no_command_matches
            && pane_rows.len() == 1
            && pane_rows[0]["objective_match"].as_str().is_some())
        .then(|| palette_rows::key_of(&pane_rows[0]).to_owned());
        rows.extend(pane_rows);
        // The row named by what was typed comes first; sections follow their best row.
        rows.sort_by_key(|row| super::palette::title_rank(row, &query));
        let all_rows = query.is_empty().then(|| rows.clone());
        let (mut rows, empty_state) = palette_rows::arrange(
            rows,
            &query,
            &self.palette_recent,
            &self.palette_favorites,
            !query.is_empty(),
        );
        // Commands share one caption; Favorites, Recent and Advanced keep theirs, and a tab
        // keeps "Tabs".
        for row in &mut rows {
            let section = row["section"].as_str().unwrap_or("");
            if !matches!(
                section,
                "Favorites" | "Recent" | "Popular" | "Advanced" | "Tabs" | "Panes" | "More"
            ) {
                row["section"] = json!(palette_rows::ACTION_SECTION);
            }
        }
        if query.is_empty() {
            // With nothing typed the palette is a jump list first: every tab of every
            // workspace, then the actions.
            let mut all: Vec<Value> = tab_jump::tabs(self, true)
                .iter()
                .map(palette_rows::jump_row)
                .map(|mut row| {
                    row["section"] = json!(palette_rows::JUMP_SECTION);
                    row
                })
                .collect();
            // What fits this place leads; a command already under Favorites or Recent, or
            // listed here, is not repeated lower down.
            let taken: Vec<String> = rows
                .iter()
                .filter(|row| matches!(row["section"].as_str(), Some("Favorites" | "Recent")))
                .map(|row| palette_rows::key_of(row).to_owned())
                .collect();
            // Core's first page may not hold the place's commands: they were asked for by id.
            let mut pool = all_rows.unwrap_or_default();
            for result in reply["here"].as_array().into_iter().flatten() {
                for row in rows_of(result) {
                    if !pool
                        .iter()
                        .any(|p| palette_rows::key_of(p) == palette_rows::key_of(&row))
                    {
                        pool.push(row);
                    }
                }
            }
            let (place, target) = (self.palette_place(), self.palette_target());
            let here =
                palette_here::rows(&place, &pool, &taken, &target, &|row| self.row_asks(row));
            // A saved command of this place is filled in the same way, else it asks as before.
            for row in rows
                .iter_mut()
                .filter(|row| matches!(row["section"].as_str(), Some("Favorites" | "Recent")))
            {
                palette_here::adapt_saved(&place, row, &target);
            }
            rows.retain(|row| {
                matches!(row["section"].as_str(), Some("Favorites" | "Recent"))
                    || !here
                        .iter()
                        .any(|h| palette_rows::key_of(h) == palette_rows::key_of(row))
            });
            all.append(&mut rows);
            rows = here;
            rows.append(&mut all);
        }
        let left = self.palette_matches.saturating_sub(self.palette_raw.len());
        if left > 0 && !empty_state {
            rows.push(palette_rows::more_row(left));
        }
        self.scopes_decorate(&mut rows);
        // A later page keeps the selection where the person was; so does a favorite toggle.
        let keep = offset > 0 && self.selected < rows.len();
        // The same search listed again is not of the person's doing (their own `more` and
        // favorite keys keep the row): a row it changes under Return waits (`rules`).
        let again = offset == 0
            && self.palette_reselect.is_none()
            && self.scopes.listed.as_str() == self.query.as_str();
        fn lit(rows: &[Value], at: usize) -> Option<String> {
            rows.get(at).map(|row| palette_rows::key_of(row).to_owned())
        }
        let before = again.then(|| lit(&self.filtered, self.selected)).flatten();
        let reselect = self
            .palette_reselect
            .take()
            .and_then(|key| rows.iter().position(|r| palette_rows::key_of(r) == key));
        if let Some(at) = reselect {
            self.selected = at;
        } else if !keep {
            // With nothing typed Return by habit opens something; it never does a thing at once.
            self.selected = if query.is_empty() {
                palette_here::first_to_open(&rows, palette_rows::JUMP_SECTION).unwrap_or(rows.len())
            } else {
                palette_rows::first_selectable(&rows)
            };
        }
        // Nothing is picked for a search cut short, nor for one that cleaning would change.
        if [&self.scopes.unselected, &self.scopes.untold]
            .iter()
            .any(|query| query.as_deref() == Some(self.query.as_str()))
            || crate::app::text_safe::needs_clean(&self.query)
        {
            self.selected = rows.len();
        }
        self.cx
            .quick
            .moved
            .by_itself(before, lit(&rows, self.selected));
        self.filtered = rows;
        if let Some(key) = unique_objective
            && let Some(at) = self
                .filtered
                .iter()
                .position(|row| palette_rows::key_of(row) == key)
        {
            self.selected = at;
        }
        self.force_dirty = true;
        self.scopes_listed();
    }

    /// Adds the selected row to `palette.favorites`, or takes it out (`palette.favorite_key`).
    /// Core keeps the list, so it survives a restart and an agent can change it with
    /// `settings.set`.
    pub(super) fn toggle_palette_favorite(&mut self) {
        let Some(row) = self.filtered.get(self.selected) else {
            return;
        };
        let title = row["title"].as_str().unwrap_or("").to_owned();
        let Some(key) = palette_rows::favorite_key(row).map(str::to_owned) else {
            self.result = Some(("Only a command can be a favorite".into(), Instant::now()));
            self.force_dirty = true;
            return;
        };
        let Some(next) = palette_rows::toggle_favorite(&self.palette_favorites, &key) else {
            self.result = Some((
                format!(
                    "Favorites hold {} commands; take one out first",
                    palette_rows::FAVORITE_ROWS
                ),
                Instant::now(),
            ));
            self.force_dirty = true;
            return;
        };
        let added = next.len() > self.palette_favorites.len();
        match self.rt.call(
            "settings.set",
            json!({"key": "palette.favorites", "value": next.join(",")}),
        ) {
            Ok(_) => {
                self.palette_favorites = next;
                self.palette_reselect = Some(key);
                let message = if added {
                    format!("Added {title} to Favorites")
                } else {
                    format!("Removed {title} from Favorites")
                };
                self.result = Some((message, Instant::now()));
                self.refilter();
            }
            Err(error) => self.failed("Couldn\u{2019}t change Favorites", error.message),
        }
        self.force_dirty = true;
    }

    /// Called when the palette goes away.
    pub(super) fn palette_closed(&mut self) {
        self.form = None;
        if let Some(chosen) = self.pick.take() {
            self.revert_theme_preview(&chosen);
        }
        self.probing = false;
        self.pending_action = None;
        self.param_fields.clear();
        self.scopes.pills.0.clear();
        self.scopes.held = None;
        // Whatever a search still in flight finds is no longer wanted.
        self.palette_latest.store(u64::MAX, Ordering::Release);
        self.palette_pending = false;
        self.form_prep = None;
    }

    /// What the form needs to know about what exists now.
    pub(super) fn form_context(&self) -> Context {
        let model = &self.last_layout["model"];
        let panes_model = model["panes"].as_array().cloned().unwrap_or_default();
        let find = |id: &str| panes_model.iter().find(|p| p["id"] == id).cloned();
        let label = |pane: &Value, fallback: &str| {
            pane["title_override"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| pane["cwd"].as_str().map(tabstrip::cwd_name))
                .unwrap_or_else(|| fallback.to_owned())
        };
        let mut ctx = Context::default();
        let focused =
            (!self.focused.is_empty() && !self.window_tab_front()).then(|| self.focused.clone());
        // The folder the pane's shell is in now (as the sidebar shows it), else the layout's.
        ctx.cwd = focused.as_deref().and_then(|id| {
            self.panels
                .pane_metadata(id)
                .and_then(|m| m.cwd.clone())
                .or_else(|| find(id).and_then(|p| p["cwd"].as_str().map(str::to_owned)))
        });
        ctx.pane = focused;
        ctx.tab = (!self.tab.is_empty() && !self.window_tab_front()).then(|| self.tab.clone());
        ctx.workspace = (!self.workspace.is_empty()).then(|| self.workspace.clone());
        ctx.session = self.active_session().map(str::to_owned);
        let agents = &self.palette_agents;
        for agent in agents {
            if let Some(name) = agent["agent"].as_str() {
                ctx.agents.push(Choice::new(name, panels::plain(name, 60)));
            }
        }
        ctx.agent = self.agent_status.get(&self.focused).map(|a| a.0.clone());
        let shown: &[PaneView] = if self.window_tab_front() {
            &[]
        } else {
            &self.views
        };
        for view in shown {
            let pane = find(&view.pane).unwrap_or(Value::Null);
            ctx.panes.push(Choice::new(
                view.pane.clone(),
                panels::plain(&label(&pane, &view.pane), 60),
            ));
            ctx.sessions.push(Choice::new(
                view.session.clone(),
                panels::plain(&label(&pane, &view.session), 60),
            ));
        }
        for (i, tab) in active_workspace_tabs(&self.last_layout).iter().enumerate() {
            if let Some(id) = tab["id"].as_str() {
                ctx.tabs.push(Choice::new(
                    id,
                    panels::plain(&super::tab_jump::title_of(self, tab, i), 60),
                ));
            }
        }
        for ws in model["workspaces"].as_array().into_iter().flatten() {
            if let (Some(id), Some(name)) = (ws["id"].as_str(), ws["name"].as_str()) {
                ctx.workspaces
                    .push(Choice::new(id, panels::plain(name, 60)));
            }
        }
        ctx
    }

    /// The pane may belong to a tab other than the window's active one.
    fn pane_move_destinations(&self, pane: &str) -> Vec<Choice> {
        let source = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|ws| ws["tabs"].as_array().into_iter().flatten())
            .find(|tab| {
                let mut panes = Vec::new();
                tabstrip::collect(&tab["root"], &mut panes);
                panes.iter().any(|id| id == pane)
            })
            .and_then(|tab| tab["id"].as_str());
        let Some(source) = source else {
            return Vec::new();
        };
        super::tab_jump::tabs(self, true)
            .into_iter()
            .filter(|tab| tab.id != source)
            .map(|tab| {
                let detail = tab.located();
                let mut choice = Choice::new(tab.id, tab.title);
                choice.detail = Some(detail);
                choice
            })
            .collect()
    }

    /// The full row of `name` in a `actions.search` reply (with its parameters).
    pub(super) fn row_in_search(found: &Value, name: &str) -> Option<Value> {
        found["results"]
            .as_array()?
            .iter()
            .find(|r| r["id"] == name)
            .and_then(|r| {
                palette_rows::rows_from_search_preserving(
                    r,
                    cfg!(target_os = "macos"),
                    &|_| false,
                    &|_| true,
                )
                .into_iter()
                .next()
            })
    }

    pub(super) fn run_palette_entry(&mut self, index: usize) {
        self.scopes.held = None;
        if self.pick.is_some() {
            return self.pick_choose(index);
        }
        if self.scopes_run_row(index) {
            return;
        }
        let Some(row) = self.filtered.get(index).cloned() else {
            return;
        };
        if row["kind"] == "pane" {
            // Going to a pane shows it: a window tab in front makes way.
            self.leave_window_tab();
            if let Some(workspace) = row["workspace"].as_str() {
                let _ = self
                    .rt
                    .call("workspace.activate", json!({"workspace":workspace}));
            }
            if let Some(tab) = row["tab"].as_str() {
                let _ = self.rt.call("tab.activate", json!({"tab":tab}));
            }
            if let Some(pane) = row["pane"].as_str() {
                let _ = self.rt.call("pane.focus", json!({"pane":pane}));
                self.focused = pane.to_owned();
            }
            self.refresh_layout();
            self.set_overlay(Overlay::None);
            return;
        }
        if row["available"] == false {
            return;
        }
        if row["palette_destination"].is_string() {
            if let Some(title) = row["title"].as_str() {
                return self.open_settings(Some(title.trim_end_matches('…')));
            }
            return;
        }
        if row["more"] == true {
            return self.palette_more();
        }
        if row["name"] == palette_rows::RECORDING_TOGGLE {
            if let Some(session) = row["recording_session"].as_str() {
                self.set_overlay(Overlay::None);
                return self.launch_action("capture.stop".into(), json!({"session": session}));
            }
            return self.start_palette_action(
                "capture.start".into(),
                &json!({"name":"capture.start", "title":"capture.start"}),
                true,
            );
        }
        let name = row["name"].as_str().unwrap_or("").to_owned();
        // A jump is not a command to repeat: only commands are remembered under Recent.
        if !row["tab"].is_object() {
            palette_rows::remember(&mut self.palette_recent, palette_rows::key_of(&row));
        }
        self.start_palette_action(name, &row, true);
    }

    /// Opens the palette listing every action, or only those whose name starts with `prefix`.
    pub(super) fn open_palette_list(&mut self, prefix: &str) {
        self.query = prefix.to_owned();
        self.pending_action = None;
        self.set_overlay(Overlay::Palette);
        self.reset_palette_items();
        if !prefix.is_empty() {
            self.filtered.retain(|action| {
                action["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(prefix))
            });
        }
        self.selected = 0;
        self.force_dirty = true;
    }

    pub(super) fn open_palette_for(&mut self, name: &str) {
        let local = self
            .palette_extras()
            .into_iter()
            .chain(self.preset_rows())
            .find(|row| row["name"] == name);
        // The parameters are fetched, off the UI thread, by `start_palette_action`.
        let row = local.unwrap_or_else(|| json!({"name": name, "title": name, "params": "{}"}));
        self.set_overlay(Overlay::Palette);
        self.start_palette_action(name.to_owned(), &row, false);
    }

    /// `from_list`: Esc in the form returns to the list rather than closing the palette.
    pub(super) fn start_palette_action(&mut self, name: String, row: &Value, from_list: bool) {
        // A row bound to the pane the palette was opened for is not run on another one.
        if let Some(pane) = row["bound_pane"].as_str()
            && self.panels.pane_metadata(pane).is_none()
        {
            self.confirm("That pane is no longer open.");
            return;
        }
        // Choose Layout and Move Pane are about the panes of a tab: a window tab has none.
        if self.window_tab_front() && matches!(name.as_str(), layout_picker::ACTION | "pane.move") {
            self.set_overlay(Overlay::None);
            return self.refused_in_page();
        }
        match name.as_str() {
            pick::recently_closed::LIST => return self.request_recently_closed(from_list),
            pick::recently_closed::REOPEN_LAST => return self.reopen_last_closed(),
            "Settings…" => {
                self.set_overlay(Overlay::None);
                return self.open_settings(None);
            }
            "Open Command Output\u{2026}" => {
                self.set_overlay(Overlay::None);
                return self.open_chosen_output();
            }
            "Give to Agent\u{2026}" => {
                self.set_overlay(Overlay::None);
                return self.give_to_agent();
            }
            "Waiting Messages\u{2026}" => {
                self.set_overlay(Overlay::None);
                return self.open_waiting_list();
            }
            "Keyboard Shortcuts…" => {
                self.set_overlay(Overlay::None);
                return self.open_settings_page("shortcuts");
            }
            super::first_steps::HIDE_COMMAND => {
                self.set_overlay(Overlay::None);
                return self.hide_first_steps();
            }
            layout_picker::ACTION => return self.open_layout_picker(),
            "pane.move" => {
                return match row["preset"]["pane"].as_str() {
                    Some(pane) => self.open_move_picker(move_pick::Source::Pane(pane.to_owned())),
                    None => self.open_move_picker_for_focus(),
                };
            }
            "workspace.create" => return self.new_workspace(),
            "workspace.rename" | "tab.rename" | "pane.title" => {
                self.rename_focused(&name, &Value::Null);
                return;
            }
            "workspace.close" => {
                return self.confirm_action(
                    "workspace.close",
                    "workspace",
                    &self.workspace.clone(),
                );
            }
            // Keep the public typed action discoverable while routing its required host pick
            // through Quick Connect instead of exposing an incomplete form.
            "remote.open_session" => return self.cx_request(crate::app::cx::View::Quick),
            _ => {}
        }
        // A tab, agent or preset entry runs its own action at once.
        if row["run"].is_object() {
            let run = row["run"].clone();
            self.set_overlay(Overlay::None);
            let method = run["action"].as_str().unwrap_or("").to_owned();
            if method == move_flow::TAB_ROW_ACTION {
                if self.window_tab_front() {
                    return;
                }
                return self.open_move_picker(move_pick::Source::Tab(self.tab.clone()));
            }
            if self.review_action(&method, &run["params"]) {
            } else if self.proxy.is_some() {
                self.launch_action(method, run["params"].clone());
            } else {
                self.action(&method, run["params"].clone());
            }
            return;
        }
        self.list_before = pick::Saved {
            query: self.query.clone(),
            query_edit: self.query_edit.clone(),
            rows: self.filtered.clone(),
            selected: self.selected,
        };
        let need_presets = name == "agent.start";
        let need_args = !need_presets && row["args"].is_null();
        let need_agents = name == "agent.snooze" || self.palette_agents.is_empty();
        let need_repositories = worktree_flow::is_worktree_form(&name);
        let need_layouts = names_a_layout(&row["args"]);
        let need_choices = matches!(
            name.as_str(),
            "layout.template.save"
                | "agent.snooze"
                | "theme.apply"
                | "buffer.paste"
                | "settings.set"
        );
        if !(need_presets
            || need_args
            || need_agents
            || need_repositories
            || need_layouts
            || need_choices)
        {
            return self.finish_palette_action(name, row.clone(), from_list, Value::Null);
        }
        self.prep_seq += 1;
        let id = self.prep_seq;
        let scope = self.palette_scope();
        // A task's worktree needs a git repository: Core says whether the pane's folder is one.
        let source_folder = need_presets.then(|| self.form_context().cwd).flatten();
        let (tx, proxy) = (self.prep_tx.clone(), self.proxy.clone());
        let ask = name.clone();
        let known_layout = names_a_layout(&row["args"]);
        let job = move |worker: &mut super::dispatch::ServiceWorker| {
            let mut out = json!({});
            if need_args {
                out["search"] = worker
                    .call(
                        "actions.search",
                        json!({"query": ask, "limit": 30, "context": scope}),
                    )
                    .unwrap_or(Value::Null);
            }
            // A saved layout is chosen from the ones that exist.
            let found = need_args
                && Self::row_in_search(&out["search"], &ask)
                    .is_some_and(|r| names_a_layout(&r["args"]));
            super::palette_pick::fetch_choices(worker, &ask, known_layout || found, &mut out);
            if need_presets {
                out["presets"] = worker
                    .call("agent.presets", json!({}))
                    .unwrap_or(Value::Null);
                if let Some(folder) = &source_folder
                    && worker
                        .call("worktree.list", json!({"repo": folder}))
                        .is_ok()
                {
                    out["repo"] = json!(folder);
                }
            }
            if need_agents {
                out["agents"] = worker.call("agent.list", json!({})).unwrap_or(Value::Null);
            }
            // Read on the worker, never on the event thread: a missing folder or a slow disk
            // only delays this form. Remove also needs each repository's worktrees.
            if need_repositories {
                out["repositories"] = worker
                    .call(
                        "worktree.repositories",
                        json!({"worktrees": ask == "worktree.remove"}),
                    )
                    .unwrap_or(Value::Null);
            }
            let _ = tx.send((id, out));
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(UserEvent::PaletteReady);
            }
        };
        if self.palette_dispatch.is_none() {
            self.palette_dispatch = Dispatch::start(self.rt.clone(), "palette-search");
        }
        let queued = self
            .palette_dispatch
            .as_ref()
            .is_some_and(|queue| queue.submit(job));
        if queued {
            // The list gives way to "Loading..."; Esc still closes while it waits.
            self.form_prep = Some(PendingForm {
                id,
                name,
                row: row.clone(),
                from_list,
            });
            self.filtered.clear();
            self.force_dirty = true;
        } else {
            // No worker could be had: the form opens without the extras rather than not at all.
            self.finish_palette_action(name, row.clone(), from_list, Value::Null);
        }
    }

    /// Turns the handoff form into a review card; no target-folder write occurs in this client.
    pub(super) fn review_handover(&mut self, form: &form::Form) {
        let values = form.values();
        let kind = values
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let cwd = values
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let task = values.get("task").and_then(Value::as_str).unwrap_or("");
        let notes = values.get("notes").and_then(Value::as_str).unwrap_or("");
        if task.len() > 4096 || notes.len() > 4096 {
            self.failed(
                "Couldn’t review hand-off",
                "The brief and selected content must each be at most 4096 UTF-8 bytes.",
            );
            return;
        }
        let task = form::clean_multiline(task);
        let notes = form::clean_multiline(notes);
        if kind.is_empty() || cwd.is_empty() || task.trim().is_empty() {
            return;
        }
        let from = form
            .preset
            .get("from")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut params =
            json!({"from":from,"new":{"kind":kind,"placement":"tab","cwd":cwd},"task":task});
        if !notes.trim().is_empty() {
            params["context"] = json!({"notes":notes});
        }
        let Some(preview_id) = form.preset.get("preview_id").and_then(Value::as_str) else {
            self.failed(
                "Couldn’t review hand-off",
                "The reply preview expired. Open the form again.",
            );
            return;
        };
        let mut preview_params = params.clone();
        preview_params["preview_id"] = json!(preview_id);
        let preview = self.call("agent.handover.preview", preview_params);
        if preview["bound"] != true {
            self.failed(
                "Couldn’t review hand-off",
                "The source or destination changed. Open the form again.",
            );
            return;
        }
        let canonical_cwd = preview["cwd"].as_str().unwrap_or(&cwd).to_owned();
        params["new"]["cwd"] = json!(canonical_cwd);
        params["preview_id"] = json!(preview_id);
        let clean_task = task.clone();
        let clean_notes = notes.clone();
        let mut rows = vec![
            ("Folder".into(), canonical_cwd.clone()),
            ("Agent kind".into(), kind.clone()),
            ("Task brief".into(), clean_task),
        ];
        let reply_source = form
            .preset
            .get("reply_source")
            .and_then(Value::as_str)
            .unwrap_or("unavailable");
        let generation = form
            .preset
            .get("submission_generation")
            .and_then(Value::as_u64);
        let reply_task = form
            .preset
            .get("reply_task")
            .and_then(Value::as_str)
            .unwrap_or("");
        rows.push((
            "Reply source".into(),
            match generation {
                Some(g) if reply_source != "unavailable" => {
                    format!(
                        "{} · generation {g} · {reply_task}",
                        handoff_source_label(reply_source)
                    )
                }
                _ => "Unavailable; brief entered by you".into(),
            },
        ));
        rows.push((
            "Selected content".into(),
            if clean_notes.is_empty() {
                "None".into()
            } else {
                clean_notes
            },
        ));
        rows.push((
            "Scope".into(),
            "Only the reviewed brief and notes are sent.".into(),
        ));
        self.form = None;
        self.confirm = Some(super::confirm::Confirm {
            title: "Pass this task to another folder?".into(),
            subject: canonical_cwd,
            detail:
                "Review the destination, kind, brief and selected content before creating the task."
                    .into(),
            agents: None,
            action: "agent.handover".into(),
            params,
            label: "Hand Off".into(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: Some(super::confirm::Rich {
                lead: "Start a new agent in this folder.".into(),
                rows: Vec::new(),
                note: None,
                typed: None,
                review: Some(super::confirm::ReviewBody {
                    sections: rows,
                    scroll: 0,
                }),
            }),
        });
        self.set_overlay(Overlay::Confirm);
    }

    /// Opens a bounded, person-editable brief from an exact qualified settled reply.
    pub(super) fn open_cross_folder_handoff(&mut self, from: &str, pane: &str) {
        let answer = self.call("agent.get", json!({"agent":from}));
        let session = answer["session"].as_str().unwrap_or("");
        let run_id = answer["run_id"].as_str().unwrap_or("");
        if answer["agent"] != from
            || answer["pane"] != pane
            || session.is_empty()
            || run_id.is_empty()
        {
            self.failed(
                "Couldn’t pass the task on",
                "The source pane changed. Open the form again.",
            );
            return;
        }
        let preview = self.call(
            "agent.handover.preview",
            json!({"agent":from,"pane":pane,"session":session,"run_id":run_id}),
        );
        if preview["preview_id"].as_str().is_none() {
            self.failed(
                "Couldn’t pass the task on",
                "A person with full local access must open this hand-off preview.",
            );
            return;
        }
        let reply = preview["reply"].as_str().unwrap_or("");
        let presets = self.call("agent.presets", json!({}));
        let choices = presets
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|preset| {
                let kind = preset["kind"].as_str()?;
                let mut choice = form::Choice::new(kind, kind);
                choice.disabled = preset["installed"] != true;
                Some(choice)
            })
            .collect::<Vec<_>>();
        if choices.is_empty() {
            self.failed("Couldn’t pass the task on", "No agent kinds are available.");
            return;
        }
        let mut agent = form::Field::new("kind", "Agent kind", form::Control::Pick(choices));
        agent.help = Some("Uses the enabled agent profile for this kind.".into());
        let mut folder = form::Field::new("cwd", "Destination folder", form::Control::Folder);
        folder.optional = false;
        folder.placeholder = Some("Choose the other folder".into());
        folder.help = Some(
            "The receiving agent runs in this folder; nothing is written here by the form.".into(),
        );
        let mut task = form::Field::new(
            "task",
            "Brief",
            form::Control::Multiline {
                max_bytes: 4096,
                rows: 3,
            },
        );
        let qualified = preview["availability"] == "qualified";
        task.text = if qualified {
            form::clean_multiline(reply)
        } else {
            String::new()
        };
        task.help = Some(if qualified {
            format!(
                "Prefilled from the qualified settled {} reply, limited to 4096 UTF-8 bytes. Edit before sending.",
                handoff_source_label(preview["reply_source"].as_str().unwrap_or("agent"))
            )
        } else {
            "No qualified settled reply is available. Enter a brief to continue.".into()
        });
        let mut notes = form::Field::new(
            "notes",
            "Selected content",
            form::Control::Multiline {
                max_bytes: 4096,
                rows: 3,
            },
        );
        notes.optional = true;
        notes.help = Some(
            "Optional. Only content entered here is attached, bounded to 4096 UTF-8 bytes.".into(),
        );
        let mut form = form::Form::new(
            "agent.handover",
            "Pass This Task to Another Agent…",
            "Review Handoff",
            vec![agent, folder, task, notes],
        );
        form.kind = form::Kind::Handover;
        form.preset.insert("from".into(), json!(from));
        form.preset
            .insert("preview_id".into(), preview["preview_id"].clone());
        form.preset
            .insert("reply_source".into(), preview["reply_source"].clone());
        form.preset
            .insert("reply_task".into(), preview["reply_task"].clone());
        form.preset.insert(
            "submission_generation".into(),
            preview["submission_generation"].clone(),
        );
        self.form = Some(form);
        self.set_overlay(Overlay::Palette);
    }

    fn submit_form(&mut self) {
        if let Some(form) = self.form.clone().filter(|f| !f.busy) {
            self.run_form(form);
        }
    }

    /// Core answered a started task. On failure the form comes back as it was, with the reason
    /// on the field it concerns, so nothing typed is lost and Start Task can be pressed again.
    /// Returns whether it showed the failure.
    pub(super) fn task_answered(&mut self, name: &str, reply: &Value) -> bool {
        if !matches!(name, "agent.start" | "agent.start_preset") {
            return false;
        }
        let Some(mut form) = self.agent_task_started.pop_front() else {
            return false;
        };
        let Some(message) = reply["error"]["message"].as_str() else {
            return false;
        };
        // Something else is open now (starting can take seconds): it stays, the failure is a
        // notice, and the task text waits for the next New Agent Task.
        if self.overlay != Overlay::None {
            if let Some(task) = form.fields.iter().find(|f| f.key == "prompt") {
                self.agent_task_draft = task.text.clone();
            }
            return false;
        }
        let about_worktree = ["worktree", "branch", "git"]
            .iter()
            .any(|w| message.to_lowercase().contains(w));
        let key = if about_worktree && form.fields.iter().any(|f| f.key == "branch") {
            "branch"
        } else {
            "kind"
        };
        if let Some(at) = form.fields.iter().position(|f| f.key == key) {
            form.fields[at].error = Some(format!(
                "Couldn't start: {}",
                form::clean_line(message, 200)
            ));
            form.focus = at;
        }
        form.can_back = false;
        self.form = Some(form);
        self.set_overlay(Overlay::Palette);
        self.force_dirty = true;
        true
    }

    /// Keeps the text of a task that was not started, so reopening New Agent Task restores it.
    fn keep_task_draft(&mut self) {
        if let Some(form) = &self.form
            && matches!(form.kind, form::Kind::StartAgent { .. })
            && let Some(task) = form.fields.iter().find(|f| f.key == "prompt")
        {
            self.agent_task_draft = task.text.clone();
        }
    }

    /// Closes the form and returns to the list as it was (the rows are still there).
    fn form_back(&mut self) {
        self.keep_task_draft();
        self.form = None;
        self.force_dirty = true;
    }

    pub(super) fn form_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Changed => {}
            Outcome::Cancel | Outcome::Back if self.leave_pods_form() => {}
            Outcome::Cancel => {
                self.keep_task_draft();
                self.form = None;
                self.set_overlay(Overlay::None);
            }
            Outcome::Back => self.form_back(),
            Outcome::Submit => self.submit_form(),
            Outcome::ChooseFolder(at) => self.choose_folder(at),
        }
        self.force_dirty = true;
    }

    /// Asks for the folder chooser. It is modal and belongs to the platform, so it is never
    /// opened from inside a key or click handler: the request goes round the event loop and runs
    /// there, once at a time. Without an event loop (tests, scripted captures) there is none.
    fn choose_folder(&mut self, at: usize) {
        if self.chooser_open {
            return;
        }
        if let Some(proxy) = &self.proxy {
            self.chooser_open = proxy.send_event(UserEvent::ChooseFolder(at)).is_ok();
        }
    }

    /// Runs the chooser for field `at` (from the event loop) and puts the answer in the field.
    pub(super) fn run_folder_chooser(&mut self, at: usize) {
        let chosen = self
            .form
            .as_ref()
            .and_then(|f| f.fields.get(at))
            .and_then(|field| {
                if field.kind.as_deref() == Some("file") {
                    #[cfg(all(target_os = "macos", not(test)))]
                    return super::folder_picker::choose_file(&field.text);
                    #[cfg(any(not(target_os = "macos"), test))]
                    return None;
                } else {
                    super::folder_picker::choose(&field.text)
                }
            });
        self.chooser_open = false;
        if let Some(path) = chosen
            && let Some(field) = self.form.as_mut().and_then(|f| f.fields.get_mut(at))
        {
            field.text = path;
            field.error = None;
            if let Some(form) = self.form.as_mut() {
                form.field_changed(at);
            }
        }
        self.force_dirty = true;
    }
}

#[path = "palette_input/form_keys.rs"]
mod form_keys;

fn handoff_source_label(source: &str) -> &'static str {
    match source {
        "result" => "agent-reported result",
        "acp" => "settled ACP reply",
        "hook" => "joined hook reply",
        "transcript" => "bound transcript reply",
        "screen" => "qualified screen reply",
        _ => "qualified reply",
    }
}

#[path = "palette_input/action_form.rs"]
mod action_form;

#[path = "palette_input/saved_rows.rs"]
mod saved_rows;
