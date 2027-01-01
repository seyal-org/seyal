//! Dispatch: `Runtime::call` guards and routes an action; `call_core` is the session, input and
//! screen part of the table, handing every other namespace to its module.

use super::{hints::*, *};
use crate::sync::LockExt;

#[derive(Deserialize)]
struct Create {
    #[serde(default)]
    argv: Vec<String>,
    cols: Option<u16>,
    rows: Option<u16>,
}
#[derive(Deserialize)]
struct Id {
    session: String,
}
#[derive(Deserialize)]
struct Text {
    session: String,
    text: String,
}
#[derive(Deserialize)]
struct KeyArgs {
    session: String,
    key: String,
    #[serde(default)]
    ctrl: bool,
    #[serde(default)]
    alt: bool,
    #[serde(default)]
    shift: bool,
    /// Command on macOS.
    #[serde(default)]
    logo: bool,
    /// What the keyboard typed for this press, when it differs from the key (Option-b on a Mac
    /// composes a symbol; Shift-1 types "!"). Only used with Alt; a plain key types its own character.
    #[serde(default)]
    text: Option<String>,
    /// The macOS client supplied the key text without Option composition.
    #[serde(default)]
    option_as_alt: bool,
}
#[derive(Deserialize)]
struct Size {
    session: String,
    cols: u16,
    rows: u16,
    /// Pixels in a cell, for sizing inline images.
    #[serde(default)]
    cell_w: u32,
    #[serde(default)]
    cell_h: u32,
}
#[derive(Deserialize)]
struct Wait {
    session: String,
    contains: Option<String>,
    after: Option<u64>,
    timeout_ms: Option<u64>,
    /// Wait only for the process to exit (ignore screen changes).
    #[serde(default)]
    until_exit: bool,
}

fn parse_key(name: &str) -> Option<Key> {
    Some(match name {
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Escape" => Key::Escape,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Insert" => Key::Insert,
        "Delete" => Key::Delete,
        n => {
            let function = n
                .strip_prefix('F')
                .and_then(|f| f.parse::<u8>().ok())
                .filter(|f| (1..=12).contains(f));
            match function {
                Some(f) => Key::Function(f),
                None => {
                    let mut chars = n.chars();
                    match (chars.next(), chars.next()) {
                        (Some(c), None) => Key::Char(c),
                        _ => return None,
                    }
                }
            }
        }
    })
}

impl Runtime {
    /// A step an authorized action takes with a command a person stored: `call`, with the grant's
    /// action allowlist also admitting `method` for this call only (see
    /// [`crate::access::with_implied_step`]). Scope, targets and ownership still apply.
    pub(crate) fn call_implied(self: &Arc<Self>, method: &'static str, p: Value) -> CallResult {
        crate::access::with_implied_step(method, || self.call(method, p))
    }

    /// The one execution boundary. Every request, from a connection, an embedded adapter, a
    /// worker, a schedule or a composed call, is authorized here against the caller it runs as (the
    /// embedding application when none) before parameters are read or anything runs, and so is every
    /// nested `call`: a step that needs more than its caller holds must say so with
    /// `access::as_embedding` (reviewed) or call the internal function directly.
    pub fn call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        let _edit_call = self.edit_call_scope();
        // Counted in until it returns; refused once shutdown has begun (`lifecycle.rs`). A call
        // made from inside admitted work of this runtime rides on that work's admission.
        let admission = if super::lifecycle::inside(&self.life) {
            None
        } else {
            Some(self.life.admit()?)
        };
        let _scope = admission.as_ref().map(|a| a.enter());
        // First: a call naming a machine with a password is stored, recorded and run nowhere.
        if names_a_password(method, &p, 0) {
            return Err(err(
                "invalid_params",
                "An address cannot carry a password. ssh will ask for it in the pane.",
            ));
        }
        let caller = crate::access::current();
        // The embedding application may reach an action no registry lists (it fails below as
        // unknown, or is a dormant plugin action's own refusal); nobody else may.
        if caller.trust != crate::access::Trust::Embedded || self.action_scope(method).is_some() {
            self.gate(&caller, method, &p)?;
            self.refuse_blocked_input(&caller, method, &p)?;
            // A managed caller must not write over or submit a person's unsent draft through a
            // bulk session-input action, as `agent.keys` is already refused (#374).
            self.refuse_person_draft(method, &p)?;
        }
        // CONN-004: input to a protected pane, or a command on a protected host, needs a grant
        // that includes protected targets (people and approved calls are not grants).
        if method == "kube.namespaces" {
            // Namespace and pod listings use the same protected-context check.
            self.protected_gate(&caller, "kube.pods", &p)
                .map_err(|mut e| {
                    e.message = e.message.replacen("kube.pods:", "kube.namespaces:", 1);
                    e
                })?;
        } else {
            self.protected_gate(&caller, method, &p)?;
        }
        // Same limit as the socket boundary, after authorization and before any dispatch,
        // approval, event or mutation: input beyond one message goes through `bulk.transfer`.
        if let Some(n) = seyal_protocol::limits::input_too_large(method, &p) {
            crate::limits::global()
                .inputs_too_large
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Err(seyal_protocol::limits::input_refusal(method, n));
        }
        // An error names what was asked for; it never repeats a configured secret (F09).
        // A pane token's listing is cut to its own tree before it is paged, so a page never
        // hides rows behind others that the cut would have removed.
        let (p, page) = self.take_page_for_cut(method, p);
        self.call_admitted(method, p)
            .and_then(|v| self.scope_listing(method, v, page))
            .map_err(|mut e| {
                e.message = self.redact_text(&e.message);
                e
            })
    }

    fn call_admitted(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        let (rev0, hosts0) = (self.layout_revision(), self.hosts_saved());
        let _edit_guard = if edit_history::handles(method) {
            None
        } else {
            self.edit_guard(method)
        };
        let pending_edit = self.capture_edit(method, &p);
        let deleted_layout = (method == "layout.template.delete")
            .then(|| p["name"].as_str().map(str::to_owned))
            .flatten();
        let mut r = self.call_dispatched(method, p);
        // A layout or saved-host change the disk refused stays in memory (and is retried), and
        // is not reported as saved (FLT-01).
        if let Ok(Value::Object(o)) = &mut r {
            let layout = (self.layout_revision() != rev0)
                .then(|| self.st.persist.locked().write_error.clone())
                .flatten();
            let hosts = (self.hosts_saved() != hosts0)
                .then(|| self.rx_if_started().and_then(|s| s.unsaved()))
                .flatten();
            if let Some(why) = layout.or(hosts) {
                o.insert("persisted".into(), false.into());
                o.insert("persist_error".into(), why.into());
            }
        }
        let host_edit = matches!(method, "host.add" | "host.edit" | "host.remove");
        if let Some(revision) = self.record_edit(pending_edit, &r) {
            if let Some(name) = deleted_layout {
                r = Ok(json!({"deleted_layout": name, "undo_revision": revision}));
            } else if host_edit && let Ok(Value::Object(o)) = &mut r {
                // The revision that undoes this very save, so a client never guesses it later.
                o.insert("undo_revision".into(), revision.into());
            }
        }
        r
    }

    fn call_dispatched(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        // A pack that is off refuses before anything is read (also for an approved or scheduled
        // call, which is executed through here).
        self.pack_gate(method)?;
        crate::schema::validate_call(method, &p).map_err(|message| {
            if matches!(
                method,
                "workflow.check" | "workflow.run" | "workflow.resume"
            ) || (method == "approval.request" && p["action"] == "workflow.save")
            {
                err(
                    "invalid_params",
                    crate::workflows::actions::INVALID_PROMPT_INPUT,
                )
            } else {
                err("invalid_params", message)
            }
        })?;
        if crate::access::spawn_creates(method, &p)
            && let Some(caller) = crate::access::ambient()
            && crate::access::spawn_source(&caller).is_some()
            && crate::pane_spawn::origin().is_none()
        {
            return self.invoke_pane_spawn(&caller, method, p, false);
        }
        if let Some(r) = crate::runtime::families::intercept(self, method) {
            return r;
        }
        if let Some(action) = self.extension_action(method) {
            // The embedder's handler is outside code: no runtime lock may be held across it.
            crate::lockrank::assert_none_held("an embedder action handler");
            return (action.handler)(p);
        }
        if let Some(r) = self.state_intercept(method, &p) {
            return r;
        }
        if let Some(r) = crate::runtime::scripting::intercept(self, method, &p) {
            return r;
        }
        let r = self.call_core(method, p);
        if let Ok(v) = &r {
            self.more.note_result(method, v);
        }
        r
    }

    fn hosts_saved(&self) -> u64 {
        self.rx_if_started().map_or(0, |s| {
            s.hosts_saves.load(std::sync::atomic::Ordering::SeqCst)
        })
    }

    /// The action table proper; `call` first lets `runtime::scripting` guard or extend a few actions.
    pub(crate) fn call_core(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "actions.list" => {
                // The presentation of every row is opt-in: it is most of the reply's growth, and
                // the palette reads `actions.search`. The overrides file is read once.
                let with = p["presentation"] == true;
                let user = with.then(crate::presentation::user_overrides);
                Ok(json!(
                    self.action_specs()
                        .iter()
                        .map(|a| match &user {
                            Some(user) => crate::schema::describe_with(
                                a,
                                "core",
                                &crate::presentation::resolve(a, user)
                            ),
                            None => crate::schema::describe(a, "core"),
                        })
                        .collect::<Vec<_>>()
                ))
            }
            "actions.search" => self.actions_search(p),
            "palette.scopes" => Ok(self.palette_scopes()),
            "packs.list" => self.packs_list(),
            "policy.status" => self.policy_status(),
            "core.info" => Ok(crate::remote::version::info()),
            "session.create" => {
                let a: Create = params(p)?;
                Ok(json!({"session": self.new_session(&a.argv, a.cols, a.rows)?}))
            }
            "session.list" => {
                let m = self.sessions.locked();
                let names = self.model.locked().session_names.clone();
                let want = p["match"].as_str().map(str::to_lowercase);
                let mut v: Vec<_> = m.iter().filter(|(k, _)| want.as_ref().is_none_or(|w| k.to_lowercase() == *w || names.get(*k).is_some_and(|n| n.to_lowercase().contains(w.as_str())))).map(|(k, s)| json!({"session": k, "name":names.get(k), "generation": s.generation()})).collect();
                v.sort_by_key(|x| {
                    x["session"]
                        .as_str()
                        .map(|s| s[1..].parse::<u64>().unwrap_or(0))
                });
                Ok(json!(v))
            }
            "session.rename" => {
                #[derive(Deserialize)]
                struct Rename {
                    session: String,
                    name: String,
                }
                let a: Rename = params(p)?;
                self.get(&a.session)?;
                let changed = {
                    let mut model = self.model.locked();
                    let before = model.session_names.get(&a.session).cloned();
                    model
                        .rename_session(&a.session, &a.name)
                        .map_err(LayoutError::into_error)?;
                    model.session_names.get(&a.session) != before.as_ref()
                };
                self.save_layout();
                if changed {
                    self.emit(
                        "session.renamed",
                        json!({"session":a.session,"name":a.name}),
                    );
                }
                Ok(Value::Null)
            }
            "session.close" => {
                let a: Id = params(p)?;
                self.get(&a.session)?;
                self.end_session(&a.session);
                self.undo_closed
                    .locked()
                    .retain(|c| c.pane.session != a.session);
                self.prune_session_meta(&a.session);
                self.save_layout();
                Ok(Value::Null)
            }
            "session.send_text" => {
                let a: Text = params(p)?;
                self.guard_session_input(&a.session)?;
                self.get(&a.session)?.try_write_text(a.text, false)?;
                Ok(Value::Null)
            }
            "session.type_text" => {
                let a: Text = params(p)?;
                self.guard_session_input(&a.session)?;
                // A token or grant is automation: its text is not a person typing.
                self.get(&a.session)?
                    .try_write_text(a.text, !automated_caller())?;
                crate::persistence::restore::on_first_input(self, &a.session);
                Ok(Value::Null)
            }
            "session.insert_path" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    path: String,
                }
                let a: A = params(p)?;
                if a.path.len() > 4096 || a.path.chars().any(char::is_control) {
                    return Err(err(
                        "invalid_params",
                        "path must be at most 4096 bytes without control characters",
                    ));
                }
                self.get(&a.session)?.type_text(shell_quote_path(&a.path));
                crate::persistence::restore::on_first_input(self, &a.session);
                Ok(Value::Null)
            }
            "session.paste" => {
                let a: Text = params(p)?;
                self.guard_session_input(&a.session)?;
                let s = self.get(&a.session)?;
                if automated_caller() {
                    s.paste_automated(a.text);
                } else {
                    s.paste(a.text);
                }
                crate::persistence::restore::on_first_input(self, &a.session);
                Ok(Value::Null)
            }
            "session.paste_image" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    path: String,
                    #[allow(dead_code, reason = "accepted for wire compatibility, not read")]
                    #[serde(default)]
                    remote_host: Option<String>,
                    remote_path: Option<String>,
                }
                let a: A = params(p)?;
                // Use remote_path if provided (image was copied to remote), otherwise use local path
                let paste_path = a.remote_path.as_ref().unwrap_or(&a.path);
                self.get(&a.session)?.paste(shell_quote_path(paste_path));
                crate::persistence::restore::on_first_input(self, &a.session);
                Ok(Value::Null)
            }
            "session.send_key" => {
                let a: KeyArgs = params(p)?;
                if !(a.ctrl || a.alt || a.logo)
                    && (a.key.eq_ignore_ascii_case("enter")
                        || a.key.eq_ignore_ascii_case("return")
                        || a.key.eq_ignore_ascii_case("space")
                        || a.key.chars().count() == 1)
                {
                    self.guard_session_input(&a.session)?;
                }
                let key = parse_key(&a.key)
                    .ok_or_else(|| err("invalid_params", format!("unknown key {}", a.key)))?;
                // A plain letter or digit types its character, as a keyboard would report it.
                let text = match key {
                    crate::engine::api::Key::Char(c) if !a.ctrl && !a.alt && !a.logo => {
                        Some(if a.shift {
                            c.to_uppercase().collect()
                        } else {
                            c.to_string()
                        })
                    }
                    crate::engine::api::Key::Char(_) if a.alt => match a.text {
                        Some(t) if t.len() > 16 => {
                            return Err(err("invalid_params", "text is longer than 16 bytes"));
                        }
                        text => text,
                    },
                    _ => None,
                };
                let press = KeyPress {
                    key,
                    mods: Mods {
                        shift: a.shift,
                        ctrl: a.ctrl,
                        alt: a.alt,
                        logo: a.logo,
                    },
                    text,
                };
                let automated = automated_caller();
                let session = self.get(&a.session)?;
                session.key_from_client(press, a.option_as_alt, automated);
                crate::persistence::restore::on_first_input(self, &a.session);
                Ok(Value::Null)
            }
            "session.select" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    select: Select,
                }
                let a: A = params(p)?;
                self.get(&a.session)?.select(a.select);
                Ok(Value::Null)
            }
            "session.mouse" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    event: MouseEvent,
                }
                let a: A = params(p)?;
                self.get(&a.session)?.mouse(a.event);
                Ok(Value::Null)
            }
            "session.wheel" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    #[serde(flatten)]
                    event: crate::engine::api::WheelEvent,
                }
                let a: A = params(p)?;
                self.get(&a.session)?.wheel(a.event);
                Ok(Value::Null)
            }
            "session.select_drag" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    x: u16,
                    y: u16,
                    scroll_lines: Option<i32>,
                }
                let a: A = params(p)?;
                let s = self.get(&a.session)?;
                if let Some(n) = a.scroll_lines.filter(|n| *n != 0) {
                    s.scroll(crate::engine::api::Scroll::Lines(n.clamp(-1000, 1000)));
                }
                s.select(Select::Extend { x: a.x, y: a.y });
                Ok(Value::Null)
            }
            "session.select_end" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    copy: Option<bool>,
                }
                let a: A = params(p)?;
                let s = self.get(&a.session)?;
                let on = a.copy.unwrap_or_else(|| {
                    self.settings
                        .locked()
                        .get("term.copy_on_release")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                });
                let text = if on {
                    s.selected_text()?.filter(|t| !t.is_empty())
                } else {
                    None
                };
                match text {
                    Some(t) => {
                        let r = self.clipboard_apply(&t, false, Some(&a.session))?;
                        Ok(json!({"copied": true, "bytes": r["bytes"]}))
                    }
                    None => Ok(json!({"copied": false})),
                }
            }
            "session.selection" => {
                let a: Id = params(p)?;
                Ok(json!({"text": self.get(&a.session)?.selected_text()?}))
            }
            "session.hyperlink_at" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    x: u16,
                    y: u16,
                }
                let a: A = params(p)?;
                let url = self.get(&a.session)?.hyperlink_at(a.x, a.y);
                let url = url?;
                Ok(json!({ "url": url }))
            }
            "session.resize" => {
                let a: Size = params(p)?;
                check_grid(a.cols, a.rows)?;
                let session = self.get(&a.session)?;
                let cell = ((1..=1024).contains(&a.cell_w) && (1..=1024).contains(&a.cell_h))
                    .then_some((a.cell_w, a.cell_h));
                session
                    .resize_with_cell_size(a.cols, a.rows, cell)
                    .map_err(|e| err("resize_failed", e.to_string()))?;
                self.observe_placement_resize(&a.session, (a.cols, a.rows));
                Ok(Value::Null)
            }
            "session.read" => {
                let a: Id = params(p)?;
                let snap = self.get(&a.session)?.snapshot();
                Ok(
                    json!({"text": screen_text(&snap.screen), "generation": snap.generation, "exited": snap.exited, "exit_code": if snap.exited { self.get(&a.session)?.exit_code() } else { None }, "cols": snap.screen.cols, "rows": snap.screen.rows.len(), "title": snap.screen.title}),
                )
            }
            "session.hints" => {
                let a: Id = params(p)?;
                let snap = self.get(&a.session)?.snapshot();
                Ok(json!({"session":a.session,"items":screen_hints(&snap.screen)}))
            }
            "session.screen" => {
                let a: Id = params(p)?;
                let snap = self.get(&a.session)?.snapshot();
                Ok(
                    json!({"generation": snap.generation, "exited": snap.exited, "cols": snap.screen.cols,
                    "cursor": snap.screen.cursor.map(|c| json!({"x":c.x,"y":c.y})), "title": snap.screen.title,
                    "cursor_style": format!("{:?}", snap.screen.cursor_style).to_lowercase(), "cursor_blink": snap.screen.cursor_blink,
                    "scroll": {"history": snap.screen.scroll.history, "offset": snap.screen.scroll.offset},
                    "cwd": snap.screen.cwd, "last_exit": snap.screen.last_exit, "commands_finished": snap.screen.commands_finished,
                    "alt_screen": snap.screen.alt_screen, "mouse": snap.screen.mouse,
                    "input_start": snap.screen.input_start.map(|c| json!({"x":c.x,"y":c.y})),
                    "rows": snap.screen.rows.iter().map(|r| r.iter().map(|c| json!([c.text, c.fg.0, c.fg.1, c.fg.2, c.bg.0, c.bg.1, c.bg.2, c.flags])).collect::<Vec<_>>()).collect::<Vec<_>>()}),
                )
            }
            "events.poll" => {
                #[derive(Deserialize)]
                struct A {
                    after: Option<u64>,
                    timeout_ms: Option<u64>,
                    limit: Option<usize>,
                }
                let a: A = params(p)?;
                let timeout = Duration::from_millis(a.timeout_ms.unwrap_or(0).min(1_000));
                let caller = crate::access::current();
                let run_owner = crate::access::acts_for_person(&caller)
                    && crate::access::ambient()
                        .is_none_or(|ambient| crate::access::acts_for_person(&ambient));
                let after = a.after.unwrap_or(0);
                let epoch = run_owner.then(|| {
                    self.run_update_epoch
                        .load(std::sync::atomic::Ordering::Acquire)
                });
                if run_owner {
                    self.publish_pending_run_updates();
                }
                let ev = if let Some(epoch) = epoch {
                    self.wait_for_event_or_run_update(after, timeout, epoch);
                    self.publish_pending_run_updates();
                    self.event_window(after, Duration::ZERO).0
                } else {
                    self.event_window(after, timeout).0
                };
                let ev = ev
                    .into_iter()
                    .filter(|event| crate::events::poll::event_visible_to(&caller, event))
                    .collect();
                Ok(json!(crate::events::poll::bound_batch(
                    ev,
                    a.limit.map(|l| l as u64)
                )))
            }
            "session.wait" => {
                let a: Wait = params(p)?;
                let s = self.get(&a.session)?;
                let end = Instant::now() + crate::pool::wait(a.timeout_ms, 10_000);
                // Without `contains`, wait for any change after `after` (default: now).
                let after = a.after.unwrap_or_else(|| s.generation());
                loop {
                    let snap = s.snapshot();
                    let hit = match &a.contains {
                        _ if a.until_exit => false,
                        Some(t) => screen_text(&snap.screen).contains(t.as_str()),
                        None => snap.generation > after,
                    };
                    let left = end.saturating_duration_since(Instant::now());
                    // Shutdown ends a wait with the typed outcome instead of letting it run to its
                    // own timeout (the sessions are closed under it, so it could never match).
                    if !hit && !snap.exited && super::lifecycle::cancelled() {
                        return Err(err(
                            "shutting_down",
                            "the runtime is shutting down; the wait was ended",
                        ));
                    }
                    if hit || snap.exited || left.is_zero() {
                        return Ok(
                            json!({"matched": hit, "exited": snap.exited, "exit_code": if snap.exited { s.exit_code() } else { None }, "timed_out": !hit && !snap.exited,
                            "generation": snap.generation, "text": screen_text(&snap.screen)}),
                        );
                    }
                    s.wait_change(snap.generation, left.min(Duration::from_millis(250)));
                }
            }
            "pane.report" => self.pane_report(p),
            "closed.list" => Ok(self.closed_list()),
            "closed.reopen" => {
                let id = p["id"]
                    .as_str()
                    .and_then(|id| id.parse::<u64>().ok())
                    .ok_or_else(|| err("invalid_params", "closed.reopen needs a closed-item id"))?;
                self.closed_reopen(id, p["confirm"].as_bool().unwrap_or(false))
            }
            "closed.reopen_last" => {
                self.closed_reopen_last(p["confirm"].as_bool().unwrap_or(false))
            }
            m if edit_history::handles(m) => self.edit_call(m, p),
            layout_call::chooser::ACTION => self.layout_choose(p),
            layout_call::show_agent::ACTION => self.show_agent(p),
            layout_call::REPORT_GRID => self.report_grid(p),
            m if crate::workflows::actions::handles(m) => self.saved_workflow_call(m, p),
            m if layout_call::handles(m) => self.layout_call(m, p),
            m if crate::layout_api::handles(m) => self.layout_ext_call(m, p),
            m if crate::activity::handles(m) => self.activity_call(m, p),
            m if crate::timeline::handles(m) => self.timeline_call(m, p),
            m if crate::panel_api::handles(m) => self.panel_call(m, p),
            "session.command_results" | "session.copy_command" => {
                self.command_results_call(method, p)
            }
            m if crate::termnav::handles(m) => self.termnav_call(m, p),
            m if self.packs.handler(m).is_some() => self.packs.call(self, m, p),
            m if crate::keyactions::handles(m) => self.key_call(m, p),
            m if crate::running::handles(m) => self.running_call(m, p),
            m if crate::screen_sync::handles(m) => self.screen_call(m, p),
            m if crate::bulk::handles(m) => self.bulk_call(p),
            m if m.starts_with("request.") || m == "attention.list" => self.request_call(m, p),
            m if crate::approvals::handles(m) => self.approval_call(m, p),
            // Core actions that share the host table's file (`core.hello`, `core.auth`, `token.*`);
            // the Remote pack's own `host.*` and `forward.*` are served by the pack above.
            m if crate::remote::hosts::handles(m) => self.remote_ext_call(m, p),
            m if crate::runtime::scripting::handles(m) => self.script_call(m, p),
            m if crate::runtime::families::handles(m) => self.more_call(m, p),
            m if m.starts_with("plugin.") => self.plugin_call(m, p),
            m if m.starts_with("settings.") || m == "font.resolve" => {
                self.settings_call(m, p, None)
            }
            m if crate::work_api::handles(m) => self.work_call(m, p),
            m if crate::agents::handles(m) => self.ext_call(m, p),
            m if m.starts_with("agent.") => self.agent_call(m, p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

/// Calls an action on behalf of the ambient caller, limited to scopes read, input and task.
/// The call runs only if the *caller's* scopes and targets allow it (the intersection with that
/// ceiling), so a composed call can never reach more than its entry point could. A step that comes
/// up after the caller's grant ended (it waited its turn, or for an earlier step) does not run.
pub(crate) fn call_low(
    rt: &std::sync::Arc<crate::runtime::Runtime>,
    action: &str,
    params: Value,
) -> CallResult {
    let scope = rt
        .action_scope(action)
        .ok_or_else(|| err("unknown_method", format!("no action {action}")))?;
    if !matches!(scope.as_str(), "read" | "input" | "task") {
        return Err(err(
            "denied",
            format!(
                "{action} needs scope {scope}; composed calls are limited to read, input and task"
            ),
        ));
    }
    rt.gate(&crate::access::current(), action, &params)?;
    if Runtime::grant_token().is_some_and(|g| !rt.grant_alive(&g)) {
        return Err(err(
            "auth_failed",
            format!("{action} did not run: the grant this call was made under has ended"),
        ));
    }
    rt.call(action, params)
}

/// Whether the ambient caller is automation (a token, a grant, a pane's token or anything
/// without `approve`), whose input is not a person typing.
fn automated_caller() -> bool {
    let c = crate::access::current();
    c.is_grant() || c.restricted() || !c.has("approve")
}

/// The parameters that name a machine, at any depth (an approval or a schedule holds another
/// call's).
const MACHINE_PARAMS: &[&str] = &[
    "host",
    "host_id",
    "host_ids",
    "hosts",
    "hostname",
    "remote_host",
    "owner_host",
    "target_host",
    "destination",
    "endpoint",
];
/// The parameters that are lists of jump hosts, comma-separated.
const JUMP_PARAMS: &[&str] = &["proxy_jump", "jump"];

fn names_a_password(method: &str, p: &serde_json::Value, depth: usize) -> bool {
    use serde_json::Value;
    if depth >= 8 {
        return false;
    }
    let held = |v: &Value, jumps: bool| {
        let one = |s: &str| match jumps {
            true => s.split(',').any(crate::redact::carries_password),
            false => crate::redact::carries_password(s),
        };
        match v {
            Value::String(s) => one(s),
            Value::Array(all) => all.iter().filter_map(Value::as_str).any(one),
            _ => false,
        }
    };
    match method {
        "host.import_ssh_config" if held(&p["select"], false) || held(&p["after"], false) => {
            return true;
        }
        "clipboard.policy"
            if p["set"]["hosts"].as_object().is_some_and(|hosts| {
                hosts
                    .keys()
                    .any(|host| crate::redact::carries_password(host))
            }) =>
        {
            return true;
        }
        _ => {}
    }
    match p {
        Value::Object(all) => {
            // Approvals, schedules and forwarded calls carry the action beside its parameters.
            let nested = p["action"]
                .as_str()
                .or_else(|| p["method"].as_str())
                .unwrap_or("");
            all.iter().any(|(key, v)| {
                let jumps = JUMP_PARAMS.contains(&key.as_str());
                let method = if key == "params" { nested } else { "" };
                (jumps || MACHINE_PARAMS.contains(&key.as_str())) && held(v, jumps)
                    || names_a_password(method, v, depth + 1)
            })
        }
        Value::Array(all) => all.iter().any(|v| names_a_password("", v, depth + 1)),
        _ => false,
    }
}
