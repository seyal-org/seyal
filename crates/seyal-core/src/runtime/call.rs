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
    fn remote_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        #[derive(Deserialize)]
        struct Rm {
            host: String,
            host_id: Option<String>,
            host_connection: Option<String>,
            pane: Option<String>,
            command: Option<String>,
            path: Option<String>,
            text: Option<String>,
            timeout_ms: Option<u64>,
            cols: Option<u16>,
            rows: Option<u16>,
        }
        let raw = p.clone();
        let a: Rm = params(p)?;
        let t = crate::pool::wait(a.timeout_ms, 30_000);
        let need = |v: &Option<String>, n: &str| {
            v.clone()
                .ok_or_else(|| err("invalid_params", format!("missing {n}")))
        };
        let fail = |e: String| err("remote_failed", e);
        match method {
            "remote.exec" => {
                let command = need(&a.command, "command")?;
                self.check_remote_host(&a.host)?;
                // Once per idempotency key (like host.exec): a link that drops or times out leaves
                // the outcome uncertain and the command is not repeated.
                let digest =
                    crate::remote::op_digest(&format!("remote.exec\0{}", a.host), &command);
                let (o, key) = self.run_keyed(&a.host, &raw, digest, || {
                    crate::remote::settle_ssh(crate::remote::exec(&a.host, &command, t))
                })?;
                Ok(
                    json!({"status": o.status, "stdout": String::from_utf8_lossy(&o.stdout), "stderr": o.stderr, "operation_key": key}),
                )
            }
            "remote.read_file" => {
                let b =
                    crate::remote::read_file(&a.host, &need(&a.path, "path")?, t).map_err(fail)?;
                if b.len() > crate::remote::READ_FILE_REPLY_MAX {
                    return Err(err(
                        "too_large",
                        "the file is over 1 MiB; read part of it with remote.exec (head, tail, dd)",
                    ));
                }
                Ok(
                    json!({"text": String::from_utf8(b).map_err(|_| err("remote_failed", "file is not valid utf-8"))?}),
                )
            }
            "remote.write_file" => {
                let path = need(&a.path, "path")?;
                let text = need(&a.text, "text")?;
                self.check_remote_host(&a.host)?;
                let digest = crate::remote::op_digest(
                    &format!("remote.write_file\0{}\0{}", a.host, path),
                    &crate::work::sha256_hex(text.as_bytes()),
                );
                self.run_keyed(&a.host, &raw, digest, || {
                    let o = crate::remote::settle_ssh(crate::remote::write_file_run(
                        &a.host,
                        &path,
                        text.as_bytes(),
                        t,
                    ))?;
                    if o.status == Some(0) {
                        return Ok(());
                    }
                    // The remote shell answered and the chain stopped: the target was not replaced.
                    Err(crate::remote::KeyedErr::Forget(fail(
                        if o.stderr.is_empty() {
                            "write failed".into()
                        } else {
                            o.stderr
                        },
                    )))
                })?;
                Ok(Value::Null)
            }
            "remote.session" | "remote.open_session" => {
                let _opening = self.rx.begin_ssh_operation()?;
                if a.host_connection.is_some() && a.host_id.is_none() {
                    return Err(err("invalid_params", "host_connection requires host_id"));
                }
                if let Some(pane) = &a.pane {
                    // Check attach authority before starting SSH. A target-restricted caller
                    // cannot already have the new session in its allowed targets.
                    self.gate(
                        &crate::access::current(),
                        "pane.attach",
                        &json!({"pane": pane}),
                    )?;
                    if self.model.locked().tab_of_pane(pane).is_err() {
                        return Err(err("not_found", "pane not found"));
                    }
                }
                let (argv, profile) = match a.host_id.as_deref() {
                    Some(id) => {
                        let profile = self.host(id)?;
                        if a.host_connection
                            .as_ref()
                            .is_some_and(|key| key != &profile.connection_key())
                        {
                            return Err(err(
                                "conflict",
                                "the saved host settings changed; reopen Connections and try again",
                            ));
                        }
                        if crate::remote::ssh::destination(&profile) != a.host {
                            return Err(err(
                                "invalid_params",
                                "host is not the destination of that saved host",
                            ));
                        }
                        self.guard_blocked(&profile, false)?;
                        let ctl = self.rx.ctl_path(&profile).map_err(fail)?;
                        (
                            crate::remote::ssh::session_argv(&profile, ctl.as_deref()),
                            Some(profile),
                        )
                    }
                    None => {
                        let argv = if method == "remote.open_session" {
                            crate::remote::pane_session_argv(&a.host)?
                        } else {
                            crate::remote::session_argv(&a.host).map_err(fail)?
                        };
                        (argv, None)
                    }
                };
                let mut meta = super::state::SessMeta {
                    host: Some(a.host),
                    remote_grant_owned: Self::grant_token().is_some(),
                    ..Default::default()
                };
                if let Some(profile) = profile {
                    meta.host_connection = Some(profile.connection_key());
                    meta.host_port = profile.port;
                    meta.host_proxy_jump = profile.proxy_jump;
                    meta.host_id = Some(profile.id);
                }
                let session = self.new_remote_session(&argv, a.cols, a.rows, meta)?;
                let Some(pane) = a.pane else {
                    return Ok(json!({"session": session}));
                };
                // The layout gate already serializes this action with pane.attach and pane.close.
                // Reuse the attach handler after the authority check above without taking it twice.
                match self.layout_call(
                    "pane.attach",
                    json!({"session": session, "pane": pane, "dir": "right"}),
                ) {
                    Ok(mut attached) => {
                        attached["session"] = json!(session);
                        Ok(attached)
                    }
                    Err(error) => {
                        self.st.meta.locked().remove(&session);
                        self.end_session(&session);
                        Err(error)
                    }
                }
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// The one execution boundary. Every request, from a connection, an embedded adapter, a
    /// worker, a schedule or a composed call, is authorized here against the caller it runs as (the
    /// embedding application when none) before parameters are read or anything runs, and so is every
    /// nested `call`: a step that needs more than its caller holds must say so with
    /// `access::as_embedding` (reviewed) or call the internal function directly.
    pub fn call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        // Counted in until it returns; refused once shutdown has begun (`lifecycle.rs`). A call
        // made from inside admitted work of this runtime rides on that work's admission.
        let admission = if super::lifecycle::inside(&self.life) {
            None
        } else {
            Some(self.life.admit()?)
        };
        let _scope = admission.as_ref().map(|a| a.enter());
        let caller = crate::access::current();
        // The embedding application may reach an action no registry lists (it fails below as
        // unknown, or is a dormant plugin action's own refusal); nobody else may.
        if caller.trust != crate::access::Trust::Embedded || self.action_scope(method).is_some() {
            self.gate(&caller, method, &p)?;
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
        self.call_admitted(method, p).map_err(|mut e| {
            e.message = self.redact_text(&e.message);
            e
        })
    }

    fn call_admitted(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        crate::schema::validate_call(method, &p).map_err(|m| err("invalid_params", m))?;
        let ssh_action = is_ssh_action(method);
        let _ssh_invocation = ssh_action
            .then(|| crate::remote::ssh::invocation(ssh_probe_required(method, &p)))
            .transpose()?;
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
                self.model
                    .locked()
                    .rename_session(&a.session, &a.name)
                    .map_err(|e| match e {
                        LayoutError::NotFound(m) => err("not_found", m),
                        LayoutError::Invalid(m) => err("invalid_params", m),
                    })?;
                self.save_layout();
                self.emit(
                    "session.renamed",
                    json!({"session":a.session,"name":a.name}),
                );
                Ok(Value::Null)
            }
            "session.close" => {
                let a: Id = params(p)?;
                self.get(&a.session)?;
                self.end_session_checked(&a.session)?;
                self.undo_closed
                    .locked()
                    .retain(|c| c.pane.session != a.session);
                self.save_layout();
                Ok(Value::Null)
            }
            "session.send_text" => {
                let a: Text = params(p)?;
                self.get(&a.session)?.write_raw(a.text.into_bytes());
                Ok(Value::Null)
            }
            "session.type_text" => {
                let a: Text = params(p)?;
                self.get(&a.session)?.type_text(a.text);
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
                Ok(Value::Null)
            }
            "session.paste" => {
                let a: Text = params(p)?;
                self.get(&a.session)?.paste(a.text);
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
                Ok(Value::Null)
            }
            "session.send_key" => {
                let a: KeyArgs = params(p)?;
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
                self.get(&a.session)?.key(KeyPress {
                    key,
                    mods: Mods {
                        shift: a.shift,
                        ctrl: a.ctrl,
                        alt: a.alt,
                        logo: a.logo,
                    },
                    text,
                });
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
                let session = self.get(&a.session)?;
                let cell = ((1..=1024).contains(&a.cell_w) && (1..=1024).contains(&a.cell_h))
                    .then_some((a.cell_w, a.cell_h));
                session
                    .resize_with_cell_size(a.cols, a.rows, cell)
                    .map_err(|e| err("resize_failed", e.to_string()))?;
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
                let ev = self.events_after(a.after.unwrap_or(0), timeout);
                let caller = crate::access::current();
                let visible = ev
                    .into_iter()
                    .filter(|event| crate::events::poll::visible_to(&caller, &event.data))
                    .collect();
                Ok(json!(crate::events::poll::bound_batch(
                    visible,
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
            "pane.new" => self.pane_new(p),
            "pane.report" => self.pane_report(p),
            m if layout_call::handles(m) => self.layout_call(m, p),
            m if m.starts_with("worktree.")
                || m.starts_with("changes.")
                || m.starts_with("checkpoint.") =>
            {
                crate::vcs_api::call(self, m, p)
            }
            m if crate::layout_api::handles(m) => self.layout_ext_call(m, p),
            m if crate::activity::handles(m) => self.activity_call(m, p),
            m if crate::timeline::handles(m) => self.timeline_call(m, p),
            m if crate::panel_api::handles(m) => self.panel_call(m, p),
            m if crate::termnav::handles(m) => self.termnav_call(m, p),
            m if crate::browser::handles(m) => self.browser_call(m, p),
            m if crate::keyactions::handles(m) => self.key_call(m, p),
            m if crate::running::handles(m) => self.running_call(m, p),
            m if crate::screen_sync::handles(m) => self.screen_call(m, p),
            m if crate::bulk::handles(m) => self.bulk_call(p),
            m if m.starts_with("request.") || m == "attention.list" => self.request_call(m, p),
            m if crate::approvals::handles(m) => self.approval_call(m, p),
            m if crate::remote::hosts::handles(m) => self.remote_ext_call(m, p),
            m if crate::runtime::scripting::handles(m) => self.script_call(m, p),
            m if crate::runtime::families::handles(m) => self.more_call(m, p),
            m if m.starts_with("remote.") => self.remote_call(m, p),
            m if m.starts_with("plugin.") => self.plugin_call(m, p),
            m if m.starts_with("settings.") || m == "font.resolve" => self.settings_call(m, p),
            m if crate::work_api::handles(m) => self.work_call(m, p),
            m if m.starts_with("job.") => self.job_call(m, p),
            m if crate::agents::handles(m) => self.ext_call(m, p),
            m if m.starts_with("agent.") => self.agent_call(m, p),
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

fn is_ssh_action(method: &str) -> bool {
    matches!(
        method,
        "host.connect"
            | "host.exec"
            | "host.api"
            | "host.ports"
            | "host.copy_to"
            | "host.copy_from"
            | "forward.open"
            | "forward.close"
            | "forward.socket"
            | "remote.exec"
            | "remote.read_file"
            | "remote.write_file"
            | "remote.session"
            | "remote.open_session"
    )
}

fn ssh_probe_required(method: &str, params: &Value) -> bool {
    is_ssh_action(method)
        && !matches!(
            method,
            "forward.open" | "forward.close" | "forward.socket" | "host.check"
        )
        && !(method == "host.api" && params.get("forward_id").and_then(Value::as_str).is_some())
}

/// Calls an action on behalf of the ambient caller, limited to scopes read, input and task.
/// The call runs only if the *caller's* scopes and targets allow it (the intersection with that
/// ceiling), so a composed call can never reach more than its entry point could.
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
    rt.call(action, params)
}

#[cfg(test)]
mod ssh_probe_policy_tests {
    use super::*;

    #[test]
    fn mux_cleanup_and_existing_socket_api_do_not_probe_wrappers() {
        for method in ["forward.open", "forward.close", "forward.socket"] {
            assert!(!ssh_probe_required(method, &json!({"host_id":"p1"})));
        }
        assert!(!ssh_probe_required("host.api", &json!({"forward_id":"f1"})));
        assert!(ssh_probe_required("host.exec", &json!({"host_id":"p1"})));
        assert!(ssh_probe_required(
            "remote.open_session",
            &json!({"host":"host"})
        ));
    }
}
