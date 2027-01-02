//! Ordered window commands. A slow service reply never makes queue submission wait.

use super::*;
use seyal_client::Client;
use std::{
    collections::VecDeque,
    sync::{atomic::AtomicBool, mpsc},
};

const QUEUE_CAPACITY: usize = 128;
type Job = Box<dyn FnOnce(&mut ServiceWorker) + Send>;

pub(super) struct ServiceWorker {
    rt: Backend,
    conn: Option<Client>,
}

impl ServiceWorker {
    pub(super) fn call(&mut self, method: &str, params: Value) -> backend::CallResult {
        self.rt.call_background_with(&mut self.conn, method, params)
    }
}

pub(super) struct Dispatch {
    queue: Option<mpsc::SyncSender<Job>>,
    stopped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// How long dropping a dispatcher waits for a job already running to finish. A service that
/// never answers must not keep the window open, so after this the thread is left to the process.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

impl Dispatch {
    pub(super) fn start(rt: Backend, name: &str) -> Option<Self> {
        let (queue, rx) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut worker = ServiceWorker { rt, conn: None };
                for job in rx {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    job(&mut worker);
                }
            })
            .ok()?;
        Some(Self {
            queue: Some(queue),
            stopped,
            thread: Some(thread),
        })
    }

    pub(super) fn submit(&self, job: impl FnOnce(&mut ServiceWorker) + Send + 'static) -> bool {
        self.queue
            .as_ref()
            .is_some_and(|queue| queue.try_send(Box::new(job)).is_ok())
    }
}

impl Dispatch {
    /// Tells the worker to stop: queued jobs are skipped and the queue closes so the thread ends.
    fn signal_stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.queue = None;
    }

    /// Waits, until `deadline`, for the worker to end (a job in flight gets that long). A worker
    /// that has not ended by then is left to the process rather than holding the window open.
    fn finish_stop(&mut self, deadline: std::time::Instant) {
        if let Some(thread) = self.thread.take() {
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        self.signal_stop();
        self.finish_stop(std::time::Instant::now() + STOP_WAIT);
    }
}

/// Stops several workers together: every one is signalled first, then all are waited for under
/// one shared deadline, so a service that never answers costs one wait, not one per worker.
pub(super) fn stop_all<const N: usize>(workers: [&mut Option<Dispatch>; N]) {
    let mut taken: Vec<Dispatch> = workers.into_iter().filter_map(Option::take).collect();
    for worker in &mut taken {
        worker.signal_stop();
    }
    let deadline = std::time::Instant::now() + STOP_WAIT;
    for worker in &mut taken {
        worker.finish_stop(deadline);
    }
}

pub(super) enum DeferredInput {
    Key(winit::event::KeyEvent, ModifiersState),
    Text(String),
    OpenTerminal(Value, Option<Value>),
    Focus(FocusTarget),
}

pub(super) enum FocusTarget {
    Tab(String, Option<String>),
    Pane(String),
    Agent {
        agent: String,
        session: String,
        pane: String,
    },
}

#[derive(Default)]
pub(super) struct InputTransition {
    pub pending: bool,
    events: VecDeque<DeferredInput>,
    overflow: bool,
}

impl InputTransition {
    pub(super) fn holds_input(&self) -> bool {
        self.pending
    }

    pub(super) fn push(&mut self, input: DeferredInput) {
        if self.events.len() < QUEUE_CAPACITY && !self.overflow {
            self.events.push_back(input);
        } else {
            // A partially delivered command could execute on the next Enter.
            self.events.clear();
            self.overflow = true;
        }
    }

    fn discard_until_next_focus(&mut self) {
        let mut after_focus = false;
        self.events.retain(|input| {
            let focus = matches!(input, DeferredInput::Focus(_));
            after_focus |= focus;
            focus || matches!(input, DeferredInput::OpenTerminal(..)) || after_focus
        });
    }
}

impl App {
    pub(super) fn set_session_theme(&self, session: &str, theme: Option<Theme>) -> bool {
        let cursor = self.cursor_default();
        if let (Some(worker), Some(proxy)) = (&self.resize_dispatch, self.proxy.clone()) {
            let session = session.to_owned();
            worker.submit(move |worker| {
                if worker
                    .call(
                        "session.theme",
                        json!({"session":session,"theme":theme,"cursor_style":cursor.0,"cursor_blink":cursor.1}),
                    )
                    .is_err()
                {
                    let _ = proxy.send_event(UserEvent::ThemeFailed(session));
                }
            })
        } else {
            self.proxy.is_none() && self.rt.set_theme(session, theme, cursor)
        }
    }

    /// The default cursor the settings choose, as the name and blink `session.theme` takes.
    pub(super) fn cursor_default(&self) -> (&'static str, bool) {
        (
            match self.cursor_style {
                CursorStyle::Bar => "bar",
                CursorStyle::Underline => "underline",
                _ => "block",
            },
            self.cursor_blink_setting,
        )
    }

    pub(super) fn terminal_input(&self, method: &'static str, params: Value) {
        // The last net under typing: a window tab in front has no pane to type into, so the
        // calls that type, paste, drop or report the pointer go nowhere.
        if self.window_tab_front() && method != "pane.focus" {
            return;
        }
        // The first thing typed into a restored pane ends its "restored" strip for good.
        // Only typing, a key or a dropped path counts: a mouse report, wheel or focus does not.
        if matches!(
            method,
            "session.type_text" | "session.send_key" | "session.insert_path"
        ) && let Some(session) = params["session"].as_str()
        {
            self.restore_notices.clear(session);
        }
        let Some(proxy) = self.proxy.clone() else {
            let _ = self.rt.call(method, params);
            return;
        };
        let epoch = self.input_seen_epoch;
        if self.input_epoch.load(Ordering::Acquire) != epoch {
            return;
        }
        let invalidate = move |state: &std::sync::atomic::AtomicU64,
                               proxy: &EventLoopProxy<UserEvent>,
                               message| {
            if state
                .compare_exchange(
                    epoch,
                    epoch.wrapping_add(1),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                let _ = proxy.send_event(UserEvent::InputError(epoch.wrapping_add(1), message));
            }
        };
        if !self.input_dispatch.as_ref().is_some_and(|worker| {
            let proxy = proxy.clone();
            let state = self.input_epoch.clone();
            worker.submit(move |worker| {
                if state.load(Ordering::Acquire) == epoch
                    && let Err(error) = worker.call(method, params)
                {
                    invalidate(&state, &proxy, error.message);
                }
            })
        }) {
            invalidate(&self.input_epoch, &proxy, "Seyal is busy".into());
        }
    }

    pub(super) fn focus_tab(&mut self, tab: String, pane: Option<String>) {
        self.change_focus(FocusTarget::Tab(tab, pane));
    }

    pub(super) fn reveal_pane(&mut self, pane: String) {
        self.change_focus(FocusTarget::Pane(pane));
    }

    pub(super) fn change_focus(&mut self, target: FocusTarget) {
        self.release_review_keys();
        // Going to a tab, a pane or an agent leaves a window tab; it waits in the list.
        self.leave_window_tab();
        let exact_agent = matches!(&target, FocusTarget::Agent { .. });
        if self.input_transition.pending {
            self.input_transition.push(DeferredInput::Focus(target));
            return;
        }
        if self.tab_dispatch.is_none() && self.proxy.is_some() {
            self.tab_dispatch = Dispatch::start(self.rt.clone(), "terminal-tabs");
        }
        if let (Some(worker), Some(proxy)) = (&self.tab_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let result = focus(|method, params| worker.call(method, params), &target);
                let layout = worker.call("layout.get", json!({})).ok();
                let _ = proxy.send_event(UserEvent::FocusReady(target, result, layout));
            }) {
                self.input_transition.pending = true;
            } else {
                if exact_agent {
                    self.input_transition.discard_until_next_focus();
                }
                self.busy("Couldn\u{2019}t change focus", "command_queue_full");
            }
        } else if self.proxy.is_none() {
            let result = focus(|method, params| self.rt.call(method, params), &target);
            let layout = self.rt.call("layout.get", json!({})).ok();
            self.apply_focus(target, result, layout);
        } else {
            if exact_agent {
                self.input_transition.discard_until_next_focus();
            }
            self.busy("Couldn\u{2019}t change focus", "focus_worker_unavailable");
        }
    }

    pub(super) fn apply_focus(
        &mut self,
        target: FocusTarget,
        result: backend::CallResult,
        layout: Option<Value>,
    ) -> bool {
        let exact_agent = matches!(&target, FocusTarget::Agent { .. });
        if let Some(layout) = layout {
            self.apply_layout(layout);
        } else {
            self.layout_dirty = true;
            if exact_agent {
                self.input_transition.discard_until_next_focus();
            }
            return false;
        }
        if let Err(error) = result {
            self.failed("Couldn\u{2019}t change focus", error.message);
            if exact_agent {
                self.input_transition.discard_until_next_focus();
            }
            return false;
        }
        let ready = match target {
            FocusTarget::Tab(tab, pane) => {
                self.tab == tab && pane.is_none_or(|p| self.focused == p)
            }
            FocusTarget::Pane(pane) => self.focused == pane,
            FocusTarget::Agent { session, pane, .. } => {
                self.focused == pane && self.active_session() == Some(session.as_str())
            }
        };
        if !ready {
            self.internal(
                "focus_changed_unconfirmed",
                "terminal focus changed before it could be confirmed",
            );
            if exact_agent {
                self.input_transition.discard_until_next_focus();
            }
        }
        ready
    }

    pub(super) fn create_tab(&mut self, params: Value) {
        self.open_terminal(params, None);
    }

    pub(super) fn open_terminal(&mut self, tab: Value, workspace: Option<Value>) {
        // A new tab or workspace asked for here is shown: a window tab in front makes way.
        self.leave_window_tab();
        if self.input_transition.pending {
            self.input_transition
                .push(DeferredInput::OpenTerminal(tab, workspace));
            return;
        }
        if self.tab_dispatch.is_none() && self.proxy.is_some() {
            self.tab_dispatch = Dispatch::start(self.rt.clone(), "terminal-tabs");
        }
        let serial = self.layout_serial;
        if let (Some(worker), Some(proxy)) = (&self.tab_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let result =
                    spawn_tab(|method, params| worker.call(method, params), tab, workspace);
                let layout = worker.call("layout.get", json!({})).ok();
                let _ = proxy.send_event(UserEvent::TabReady(serial, result, layout));
            }) {
                self.input_transition.pending = true;
            } else {
                self.busy("Couldn\u{2019}t open a terminal", "command_queue_full");
            }
        } else if self.proxy.is_none() {
            let result = spawn_tab(
                |method, params| self.rt.call(method, params),
                tab,
                workspace,
            );
            let layout = self.rt.call("layout.get", json!({})).ok();
            self.finish_tab(serial, result, layout);
        } else {
            self.input_lost("input_worker_unavailable", "Seyal is busy");
        }
        self.set_overlay(Overlay::None);
    }

    pub(super) fn finish_tab(
        &mut self,
        serial: u64,
        result: backend::CallResult,
        layout: Option<Value>,
    ) {
        let current = self.layout_serial == serial && layout.is_some();
        if current && let Some(layout) = layout {
            self.apply_layout(layout);
        } else {
            self.layout_dirty = true;
        }
        let ready = match result {
            Ok(value)
                if current
                    && value["session"].as_str() == self.active_session()
                    && value["session"].is_string() =>
            {
                true
            }
            Ok(_) => {
                self.internal(
                    "focus_changed_while_opening",
                    "terminal focus changed while opening the tab",
                );
                false
            }
            Err(error) => {
                self.failed("Couldn\u{2019}t open a terminal", error.message);
                false
            }
        };
        self.complete_input_transition(ready);
    }

    pub(super) fn complete_input_transition(&mut self, keep_input: bool) {
        self.input_transition.pending = false;
        if std::mem::take(&mut self.input_transition.overflow) {
            self.input_lost("input_discarded", "Seyal is busy");
        }
        if !keep_input {
            // What was typed after a queued focus change is meant for the pane that change
            // reveals, which the replay below reaches; what came before it was for the tab that
            // did not become the active one, and is dropped.
            self.input_transition.discard_until_next_focus();
        }
        if self.layout_dirty {
            self.request_layout();
        }
        let modifiers = self.modifiers;
        while !self.input_transition.pending {
            match self.input_transition.events.pop_front() {
                Some(DeferredInput::Key(event, state)) => {
                    self.modifiers = state;
                    self.key_pressed(event);
                }
                Some(DeferredInput::Text(text)) => self.ime_commit(text),
                Some(DeferredInput::OpenTerminal(tab, workspace)) => {
                    self.open_terminal(tab, workspace);
                }
                Some(DeferredInput::Focus(target)) => self.change_focus(target),
                None => break,
            }
        }
        self.modifiers = modifiers;
    }
}

fn focus(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
    target: &FocusTarget,
) -> backend::CallResult {
    match target {
        FocusTarget::Tab(tab, pane) => {
            let activated = call("tab.activate", json!({"tab":tab}))?;
            if let Some(pane) = pane {
                return call("pane.focus", json!({"pane":pane}));
            }
            Ok(activated)
        }
        FocusTarget::Pane(pane) => call("pane.reveal", json!({"pane":pane})),
        FocusTarget::Agent {
            agent,
            session,
            pane,
        } => {
            // A waiting agent without a pane comes to the right pane; it never moves others.
            let shown = call("agent.show", json!({"agent":agent}));
            let pane = shown
                .ok()
                .and_then(|reply| reply["pane"].as_str().map(str::to_owned))
                .unwrap_or_else(|| pane.clone());
            call(
                "agent.focus",
                json!({"agent":agent,"session":session,"pane":pane}),
            )
        }
    }
}

fn spawn_tab(
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
    mut tab: Value,
    workspace: Option<Value>,
) -> backend::CallResult {
    if let Some(params) = workspace {
        let created = call("workspace.create", params)?;
        let workspace = created["workspace"].as_str().ok_or_else(|| {
            seyal_protocol::ErrorBody::new("invalid_response", "Workspace ID missing from reply")
        })?;
        tab["workspace"] = json!(workspace);
    }
    call("tab.create", tab)
}

#[cfg(all(test, feature = "embedded"))]
mod tests {
    use super::*;

    #[test]
    fn delayed_tab_input_reaches_only_the_confirmed_new_session() {
        let rt = Runtime::new();
        let workspace = rt.call("workspace.create", json!({"name":"Test"})).unwrap();
        let params = json!({"workspace":workspace["workspace"],"argv":["/bin/cat"]});
        let old = rt.call("tab.create", params.clone()).unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.refresh_layout();
        assert_eq!(app.active_session(), old["session"].as_str());

        app.input_transition.pending = true;
        app.input_transition
            .push(DeferredInput::Text("first ".into()));
        app.input_transition
            .push(DeferredInput::Text("second\n".into()));
        let new = rt.call("tab.create", params).unwrap();
        let layout = rt.call("layout.get", json!({})).unwrap();
        app.finish_tab(app.layout_serial, Ok(new.clone()), Some(layout));
        let reached = rt
            .call(
                "session.wait",
                json!({
                    "session":new["session"],"contains":"first second","timeout_ms":20000
                }),
            )
            .unwrap();
        assert_eq!(reached["matched"], true);
        let old_screen = rt
            .call("session.read", json!({"session":old["session"]}))
            .unwrap();
        assert!(!old_screen["text"].as_str().unwrap().contains("first"));
    }

    #[test]
    fn a_pane_click_during_creation_switches_back_to_its_tab_before_typing() {
        let rt = Runtime::new();
        let workspace = rt.call("workspace.create", json!({"name":"Test"})).unwrap();
        let params = json!({"workspace":workspace["workspace"],"argv":["/bin/cat"]});
        let old = rt.call("tab.create", params.clone()).unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.refresh_layout();
        app.input_transition.pending = true;
        app.focus_tab(
            old["tab"].as_str().unwrap().into(),
            old["pane"].as_str().map(str::to_owned),
        );
        app.input_transition
            .push(DeferredInput::Text("after click\n".into()));
        let new = rt.call("tab.create", params).unwrap();
        let layout = rt.call("layout.get", json!({})).unwrap();
        app.finish_tab(app.layout_serial, Ok(new), Some(layout));
        assert_eq!(app.tab, old["tab"].as_str().unwrap());
        let arrived = rt
            .call(
                "session.wait",
                json!({
                    "session":old["session"],"contains":"after click","timeout_ms":20000
                }),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true);
    }

    #[test]
    fn sidebar_reveal_during_workspace_creation_routes_input_to_the_clicked_pane() {
        let rt = Runtime::new();
        let workspace = rt.call("workspace.create", json!({"name":"Test"})).unwrap();
        let old = rt
            .call(
                "tab.create",
                json!({"workspace":workspace["workspace"],"argv":["/bin/cat"]}),
            )
            .unwrap();
        // A second pane, so the tab lists its panes in the sidebar.
        rt.call(
            "pane.split",
            json!({"pane":old["pane"],"dir":"right","argv":["/bin/cat"]}),
        )
        .unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.refresh_layout();
        let pane = old["pane"].as_str().unwrap().to_owned();

        app.input_transition.pending = true;
        app.activate_accessible_navigation(accessibility::NavigationTarget::Pane(pane.clone()));
        app.input_transition
            .push(DeferredInput::Text("after sidebar reveal\n".into()));
        let new = spawn_tab(
            |method, params| rt.call(method, params),
            json!({"name":"Terminal","argv":["/bin/cat"]}),
            Some(json!({"name":"Test","focus":true,"unique_name":true})),
        )
        .unwrap();
        assert_ne!(old["session"], new["session"]);
        let layout = rt.call("layout.get", json!({})).unwrap();
        app.finish_tab(app.layout_serial, Ok(new), Some(layout));

        assert_eq!(app.focused, pane);
        let arrived = rt
            .call(
                "session.wait",
                json!({
                    "session":old["session"],"contains":"after sidebar reveal","timeout_ms":20000
                }),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true);
    }

    /// An agent waiting in a pane of workspace One, while the window shows workspace Two and a
    /// new tab is being created there (input is held until it is confirmed). Returns the runtime,
    /// the app, and the waiting pane and session.
    fn waiting_elsewhere() -> (Arc<Runtime>, App, String, String, Value) {
        let rt = Runtime::new();
        let one = rt
            .call("workspace.create", json!({"name":"One","focus":true}))
            .unwrap();
        rt.call(
            "tab.create",
            json!({"workspace":one["workspace"],"argv":["/bin/cat"]}),
        )
        .unwrap();
        let agent = rt
            .call(
                "agent.start",
                json!({"name":"asks","kind":"standin","placement":"split","argv":["/bin/cat"]}),
            )
            .unwrap();
        rt.call("agent.report", json!({"agent":"asks","state":"blocked"}))
            .unwrap();
        let two = rt
            .call("workspace.create", json!({"name":"Two","focus":true}))
            .unwrap();
        rt.call(
            "tab.create",
            json!({"workspace":two["workspace"],"argv":["/bin/cat"]}),
        )
        .unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.refresh_layout();
        let pane = agent["pane"].as_str().unwrap().to_owned();
        assert_ne!(app.focused, pane);
        app.input_transition.pending = true;
        let session = agent["session"].as_str().unwrap().to_owned();
        (rt, app, pane, session, two["workspace"].clone())
    }

    /// Types while the tab is still being created, then lets the creation finish: the jump came
    /// later, so it wins, and the typed keys reach the jumped-to pane.
    fn finish_and_type(rt: &Arc<Runtime>, app: &mut App, jumped: (&str, &str), workspace: Value) {
        let (pane, session) = jumped;
        // What the event loop does with text typed while input is held (`events.rs`).
        assert!(app.input_transition.holds_input());
        app.input_transition
            .push(DeferredInput::Text("after jump\n".into()));
        let new = rt
            .call(
                "tab.create",
                json!({"workspace":workspace,"argv":["/bin/cat"]}),
            )
            .unwrap();
        let layout = rt.call("layout.get", json!({})).unwrap();
        app.finish_tab(app.layout_serial, Ok(new.clone()), Some(layout));
        assert_eq!(app.focused, pane, "the window follows the jump");
        assert_eq!(
            rt.call("panel.state", json!({"processes": false})).unwrap()["focused"]["pane"],
            pane,
            "Core's focused pane is the target"
        );
        let arrived = rt
            .call(
                "session.wait",
                json!({"session":session,"contains":"after jump","timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true, "keys reach the jumped-to pane");
        let other = rt
            .call("session.read", json!({"session":new["session"]}))
            .unwrap();
        assert!(!other["text"].as_str().unwrap().contains("after jump"));
    }

    #[test]
    fn jump_to_attention_keeps_typed_keys_on_the_pane_it_reveals() {
        // The window holds every key while a change is pending, the jump key too, so the jump
        // runs with nothing pending; it then goes through the same confirmed focus change as a
        // click, and what is typed next reaches the jumped-to pane.
        let (rt, mut app, pane, session, _) = waiting_elsewhere();
        app.input_transition.pending = false;
        app.run_command(crate::app::keys::Command::JumpToAttention);
        assert_eq!(app.focused, pane, "the window follows the jump");
        assert_eq!(
            rt.call("panel.state", json!({"processes": false})).unwrap()["focused"]["pane"],
            pane,
            "Core's focused pane is the target"
        );
        app.ime_commit("after jump\n".into());
        let arrived = rt
            .call(
                "session.wait",
                json!({"session":session,"contains":"after jump","timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true, "keys reach the jumped-to pane");
    }

    #[test]
    fn jump_to_attention_during_a_focus_change_wins_over_its_late_result() {
        // A focus change is on the worker: it already ran and read the layout, but its result
        // has not reached the window yet. A jump that runs now (from the palette or a menu,
        // which the held keys do not cover) must not be undone by that late, older result, and
        // keys typed after the jump must reach the jumped-to pane.
        let (rt, mut app, pane, session, _) = waiting_elsewhere();
        let before = app.focused.clone();
        let other = app.active_session().unwrap().to_owned();
        let target = FocusTarget::Pane(before.clone());
        let result = focus(|method, params| rt.call(method, params), &target);
        let layout = rt.call("layout.get", json!({})).ok();
        assert!(app.input_transition.holds_input());
        app.run_command(crate::app::keys::Command::JumpToAttention);
        app.input_transition
            .push(DeferredInput::Text("after jump\n".into()));
        // The worker's result arrives, as `UserEvent::FocusReady` delivers it.
        let keep = app.apply_focus(target, result, layout);
        app.complete_input_transition(keep);
        assert_eq!(app.focused, pane, "the jump came later, so it wins");
        assert_eq!(
            rt.call("panel.state", json!({"processes": false})).unwrap()["focused"]["pane"],
            pane,
            "Core's focused pane is the target"
        );
        let arrived = rt
            .call(
                "session.wait",
                json!({"session":session,"contains":"after jump","timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true, "keys reach the jumped-to pane");
        let text = rt.call("session.read", json!({"session":other})).unwrap();
        assert!(!text["text"].as_str().unwrap().contains("after jump"));
    }

    #[test]
    fn the_inbox_show_button_closes_it_and_keeps_typed_keys_on_that_pane() {
        let (rt, mut app, pane, session, workspace) = waiting_elsewhere();
        app.animations = false;
        app.open_bell();
        let entries = app.inbox_entries();
        let (index, entry) = entries
            .iter()
            .enumerate()
            .find(|(_, e)| app.panels.bell[e.source]["agent"] == "asks")
            .expect("the waiting agent is listed");
        assert_eq!(entry.primary, crate::app::panels::Act::Show);
        app.inbox_act(index, crate::app::panels::Act::Show);
        assert!(app.overlay != Overlay::Bell, "the inbox closed");
        finish_and_type(&rt, &mut app, (&pane, &session), workspace);
    }

    #[test]
    fn stale_exact_agent_focus_discards_following_text() {
        let (rt, mut app, pane, _session, _) = waiting_elsewhere();
        let active = app.active_session().unwrap().to_owned();
        let active_pane = app.focused.clone();
        app.input_transition
            .push(DeferredInput::Focus(FocusTarget::Agent {
                agent: "asks".into(),
                session: "stale-session".into(),
                pane,
            }));
        app.input_transition
            .push(DeferredInput::Text("must not fall through\n".into()));
        app.input_transition
            .push(DeferredInput::Focus(FocusTarget::Pane(active_pane)));
        app.input_transition
            .push(DeferredInput::Text("safe sentinel\n".into()));
        app.complete_input_transition(true);
        let arrived = rt
            .call(
                "session.wait",
                json!({"session":active,"contains":"safe sentinel","timeout_ms":20000}),
            )
            .unwrap();
        assert_eq!(arrived["matched"], true);
        let text = rt.call("session.read", json!({"session":active})).unwrap();
        assert!(
            !text["text"]
                .as_str()
                .unwrap()
                .contains("must not fall through")
        );
    }

    #[test]
    fn failed_or_superseded_tab_never_replays_input() {
        let rt = Runtime::new();
        let workspace = rt.call("workspace.create", json!({"name":"Test"})).unwrap();
        let tab = rt
            .call(
                "tab.create",
                json!({"workspace":workspace["workspace"],"argv":["/bin/cat"]}),
            )
            .unwrap();
        let mut app = App::with_runtime(None, rt.clone());
        app.refresh_layout();
        let session = app.active_session().unwrap().to_owned();
        app.input_transition.pending = true;
        app.input_transition
            .push(DeferredInput::Text("failed\n".into()));
        app.finish_tab(
            app.layout_serial,
            Err(seyal_protocol::ErrorBody::new("spawn_failed", "failed")),
            None,
        );

        app.input_transition.pending = true;
        app.input_transition
            .push(DeferredInput::Text("superseded\n".into()));
        let serial = app.layout_serial;
        app.layout_serial = serial.wrapping_add(1);
        let layout = rt.call("layout.get", json!({})).unwrap();
        app.finish_tab(serial, Ok(tab), Some(layout));
        app.ime_commit("sentinel\n".into());
        app.input_transition.pending = true;
        assert!(app.input_transition.holds_input());

        let reached = rt
            .call(
                "session.wait",
                json!({
                    "session":session,"contains":"sentinel","timeout_ms":20000
                }),
            )
            .unwrap();
        assert_eq!(reached["matched"], true);
        let screen = reached["text"].as_str().unwrap();
        assert!(
            !screen.contains("failed") && !screen.contains("superseded"),
            "{screen}"
        );
    }

    #[test]
    fn a_stalled_action_cannot_hold_up_ordered_terminal_work() {
        let rt = Backend::Local(Runtime::new());
        let actions = Dispatch::start(rt.clone(), "test-actions").unwrap();
        let input = Dispatch::start(rt, "test-input").unwrap();
        let (started, pending) = mpsc::channel();
        let (release, done) = mpsc::channel();
        let deadline = Duration::from_secs(10);
        assert!(actions.submit(move |_| {
            started.send(()).unwrap();
            done.recv_timeout(deadline).unwrap();
        }));
        pending.recv_timeout(deadline).unwrap();
        let (echo, received) = mpsc::channel();
        for chunk in ["one", "two", "enter"] {
            let echo = echo.clone();
            assert!(input.submit(move |_| echo.send(chunk).unwrap()));
        }
        for chunk in ["one", "two", "enter"] {
            assert_eq!(received.recv_timeout(deadline).unwrap(), chunk);
        }
        release.send(()).unwrap();
    }
}
