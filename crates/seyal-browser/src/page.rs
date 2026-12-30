//! One browser instance driving one page: launch, event intake, refs, and the operations an agent
//! calls. Every input operation answers with its consequence (where the page is now and what new
//! problems, dialogs or messages appeared), so the agent learns what happened in the same call.

use crate::util::LockExt;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    cdp::{Cdp, CdpError},
    feed::{Feed, clip},
    keys, launch, snapshot,
};

const CALL: Duration = Duration::from_secs(15);
/// The least a readiness probe or the closing location read is given, however little time is left.
const PROBE_FLOOR: Duration = Duration::from_millis(100);
const LOCATION_FLOOR: Duration = Duration::from_millis(500);
/// Longest `navigate`/`open` waits for the server to answer; the caller's timeout_ms is honored up
/// to here, rather than being capped at the 15 s general call timeout (BRW).
const NAV_MAX: Duration = Duration::from_secs(120);
/// How long `info` (and so `browser.list`) waits on a page for its url and title before giving up,
/// so one hung page holds a caller for seconds, not the full 15 s general call timeout (BRW).
const INFO_CALL: Duration = Duration::from_secs(2);
const PAGE_BINDING: &str = "__seyal";
const PICK_BINDING: &str = "__seyalPick";
const PICK_WORLD: &str = "seyal_pick";
/// Requests remembered for naming failures; cleared past this.
const MAX_TRACKED_REQUESTS: usize = 2000;
/// Refs given out per page. Past this, new elements get none: one already given is never taken back,
/// so it names the same element until the page navigates.
const MAX_REFS: usize = 100_000;
/// Largest `eval` result returned.
const MAX_EVAL: usize = 64 << 10;
/// Event kinds also published as Core events (the rest stay in the browser's own feed).
const PUBLISHED: &[&str] = &[
    "console_error",
    "page_error",
    "request_failed",
    "http_error",
    "dialog",
    "message",
    "pick",
    "navigated",
    "crashed",
];

const PAGE_SHIM: &str = "Object.defineProperty(window, 'seyal', {value: Object.freeze({send: (v) => \
     __seyal(JSON.stringify(v === undefined ? null : v))}), configurable: false});";

pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// State the event handler (reader thread) writes and operations read.
struct Shared {
    id: String,
    owner: Option<String>,
    feed: Feed,
    requests: Mutex<HashMap<String, String>>,
    /// Bumped on every main-frame navigation; refs from an older generation are gone.
    nav: AtomicU64,
    page_session: OnceLock<String>,
    /// The url and title last read from the page, for when it does not answer.
    place: Mutex<(String, String)>,
    cdp: OnceLock<Weak<Cdp>>,
    /// Published events leave through this queue to a thread of their own, so a page that floods
    /// them can neither slow the reader thread nor fill Core's event log (BRW-01).
    publish: std::sync::mpsc::SyncSender<(String, Value)>,
    bucket: Mutex<Bucket>,
}

/// Events queued for publication; more are dropped (they are still in the browser's own feed).
const PUBLISH_QUEUE: usize = 256;
/// A burst of published events, and how many a second are let through after it.
const BURST: f64 = 60.0;
const PER_SECOND: f64 = 30.0;

/// A token bucket for published events (BRW-01).
pub(crate) struct Bucket {
    tokens: f64,
    last: Instant,
    suppressed: u64,
}

impl Bucket {
    pub(crate) fn new(now: Instant) -> Bucket {
        Bucket {
            tokens: BURST,
            last: now,
            suppressed: 0,
        }
    }

    /// `None`: this event is held back. `Some(n)`: it goes out, after `n` held-back ones that the
    /// caller reports as one "suppressed" event (when `n` is not zero).
    pub(crate) fn take(&mut self, now: Instant) -> Option<u64> {
        let gained = now.saturating_duration_since(self.last).as_secs_f64() * PER_SECOND;
        self.tokens = (self.tokens + gained).min(BURST);
        self.last = now;
        if self.tokens < 1.0 {
            self.suppressed += 1;
            return None;
        }
        self.tokens -= 1.0;
        Some(std::mem::take(&mut self.suppressed))
    }
}

impl Shared {
    fn new(id: &str, owner: Option<String>, emit: Emit) -> std::io::Result<Shared> {
        let (publish, rx) = std::sync::mpsc::sync_channel::<(String, Value)>(PUBLISH_QUEUE);
        std::thread::Builder::new()
            .name("seyal-browser-events".into())
            .spawn(move || {
                while let Ok((kind, ev)) = rx.recv() {
                    emit(&kind, ev);
                }
            })?;
        Ok(Shared {
            id: id.into(),
            owner,
            feed: Feed::default(),
            requests: Mutex::default(),
            nav: AtomicU64::new(0),
            page_session: OnceLock::new(),
            place: Mutex::default(),
            cdp: OnceLock::new(),
            publish,
            bucket: Mutex::new(Bucket::new(Instant::now())),
        })
    }

    fn publish(&self, kind: String, mut ev: Value) {
        ev["browser"] = json!(self.id);
        if let Some(o) = &self.owner {
            ev["owner_pane"] = json!(o);
        }
        let _ = self.publish.try_send((kind, ev));
    }

    fn record(&self, kind: &str, data: Value) {
        let item = self.feed.push(kind, data);
        if PUBLISHED.contains(&kind) {
            let verdict = self.bucket.locked().take(Instant::now());
            let Some(held) = verdict else { return };
            if held > 0 {
                self.publish("browser.suppressed".into(), json!({"count": held, "reason": "too many events from the page; browser.events still has them"}));
            }
            self.publish(format!("browser.{kind}"), item);
        }
    }

    fn on_event(&self, method: &str, session: Option<&str>, p: &Value) {
        let ours = session.is_some() && session == self.page_session.get().map(String::as_str);
        match method {
            // Chromium reports a crashed renderer as `Inspector.targetCrashed` (the Inspector
            // domain, enabled on the page session at attach), not `Target.targetCrashed` — the
            // latter is not a CDP event, so listening for it never fired (BRW).
            "Inspector.targetCrashed" => {
                self.record("crashed", json!({"reason": "renderer crashed"}))
            }
            "Target.detachedFromTarget"
                if p["sessionId"].as_str() == self.page_session.get().map(String::as_str) =>
            {
                self.record("crashed", json!({"reason": "page closed"}))
            }
            _ if !ours => {}
            "Runtime.consoleAPICalled" => {
                let text = p["args"]
                    .as_array()
                    .map(|a| a.iter().map(remote_text).collect::<Vec<_>>().join(" "))
                    .unwrap_or_default();
                let level = p["type"].as_str().unwrap_or("log");
                let kind = match level {
                    "error" | "assert" => "console_error",
                    "warning" => "console_warning",
                    _ => "console",
                };
                self.record(
                    kind,
                    json!({"level": level, "text": clip(&text), "untrusted": true}),
                );
            }
            "Runtime.exceptionThrown" => {
                let d = &p["exceptionDetails"];
                let text = d["exception"]["description"]
                    .as_str()
                    .or(d["text"].as_str())
                    .unwrap_or("exception");
                self.record("page_error", json!({"text": clip(text), "url": clip(d["url"].as_str().unwrap_or("")), "line": d["lineNumber"], "untrusted": true}));
            }
            "Network.requestWillBeSent" => {
                let mut r = self.requests.locked();
                if r.len() >= MAX_TRACKED_REQUESTS {
                    r.clear();
                }
                if let (Some(id), Some(url)) =
                    (p["requestId"].as_str(), p["request"]["url"].as_str())
                {
                    r.insert(id.into(), clip(url));
                }
            }
            "Network.responseReceived" => {
                let status = p["response"]["status"].as_i64().unwrap_or(0);
                if status >= 400 {
                    self.record(
                        "http_error",
                        json!({"url": clip(p["response"]["url"].as_str().unwrap_or("")),
                        "status": status, "resource": p["type"], "untrusted": true}),
                    );
                }
            }
            "Network.loadingFinished" => {
                if let Some(id) = p["requestId"].as_str() {
                    self.requests.locked().remove(id);
                }
            }
            "Network.loadingFailed" => {
                let url = p["requestId"]
                    .as_str()
                    .and_then(|id| self.requests.locked().remove(id));
                if p["canceled"] != true {
                    self.record(
                        "request_failed",
                        json!({"url": url, "error": p["errorText"], "resource": p["type"], "untrusted": true}),
                    );
                }
            }
            "Page.javascriptDialogOpening" => {
                let kind = p["type"].as_str().unwrap_or("alert");
                // Never leave the page blocked: alerts and leave-page prompts are accepted, confirm
                // and prompt dialogs dismissed. The agent sees what was asked.
                let accept = matches!(kind, "alert" | "beforeunload");
                if let Some(cdp) = self.cdp.get().and_then(Weak::upgrade) {
                    cdp.send(
                        session,
                        "Page.handleJavaScriptDialog",
                        json!({"accept": accept}),
                    );
                }
                self.record(
                    "dialog",
                    json!({"type": kind, "message": clip(p["message"].as_str().unwrap_or("")),
                    "handled": if accept { "accepted" } else { "dismissed" }, "untrusted": true}),
                );
            }
            "Page.frameNavigated" if p["frame"].get("parentId").is_none() => {
                self.nav.fetch_add(1, Ordering::SeqCst);
                self.record(
                    "navigated",
                    json!({"url": clip(p["frame"]["url"].as_str().unwrap_or("")), "untrusted": true}),
                );
            }
            "Runtime.bindingCalled" => {
                let payload = p["payload"].as_str().unwrap_or("");
                let data =
                    serde_json::from_str::<Value>(payload).unwrap_or_else(|_| json!(clip(payload)));
                match p["name"].as_str() {
                    Some(PICK_BINDING) => {
                        // Page-controlled text and selectors, whoever clicked (BRW-03/05).
                        let mut data = match data {
                            Value::Object(_) => data,
                            other => json!({"value": other}),
                        };
                        data["untrusted"] = json!(true);
                        self.record("pick", data)
                    }
                    Some(PAGE_BINDING) if payload.len() <= super::feed::MAX_TEXT * 8 => {
                        self.record("message", json!({"data": data, "untrusted": true}))
                    }
                    Some(PAGE_BINDING) => self.record(
                        "message",
                        json!({"data": clip(payload), "untrusted": true, "clipped": true}),
                    ),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn remote_text(v: &Value) -> String {
    match &v["value"] {
        Value::String(s) => s.clone(),
        Value::Null => v["description"]
            .as_str()
            .or(v["type"].as_str())
            .unwrap_or("")
            .to_string(),
        other => other.to_string(),
    }
}

/// The elements of the current document that were named to the caller.
#[derive(Default)]
struct Refs {
    by_ref: HashMap<String, i64>,
    by_node: HashMap<i64, String>,
    next: u64,
    nav: u64,
}

impl Refs {
    /// The ref of `backend`, a new one if it has none. `None` once `cap` are given out.
    fn name(&mut self, backend: i64, cap: usize) -> Option<String> {
        if let Some(r) = self.by_node.get(&backend) {
            return Some(r.clone());
        }
        if self.by_node.len() >= cap {
            return None;
        }
        self.next += 1;
        let name = format!("e{}", self.next);
        self.by_node.insert(backend, name.clone());
        self.by_ref.insert(name.clone(), backend);
        Some(name)
    }

    /// Forgets every ref when the page has moved to document `nav`. Numbering continues, so an old
    /// ref can never name a new element.
    fn enter(&mut self, nav: u64) {
        if self.nav != nav {
            self.by_ref.clear();
            self.by_node.clear();
            self.nav = nav;
        }
    }
}

pub struct Spec<'a> {
    pub id: &'a str,
    pub owner: Option<String>,
    pub exe: &'a Path,
    pub base_dir: &'a Path,
    pub headed: bool,
    /// Pass false when running as root: the browser refuses its sandbox there.
    pub sandbox: bool,
    pub extra_args: &'a [String],
    pub schemes: Vec<String>,
    pub emit: Emit,
}

pub struct Browser {
    pub id: String,
    pub headed: bool,
    pub sandbox: bool,
    pub exe: PathBuf,
    shared: Arc<Shared>,
    cdp: Arc<Cdp>,
    session: String,
    child: Mutex<Option<Child>>,
    profile: PathBuf,
    shots: PathBuf,
    stderr: Arc<Mutex<Vec<u8>>>,
    refs: Mutex<Refs>,
    schemes: Vec<String>,
    /// One input operation at a time: interleaved clicks and keys would be meaningless.
    busy: Mutex<()>,
    /// An `events` call has already answered that the browser is gone.
    exit_reported: AtomicBool,
}

pub type Res<T> = Result<T, (&'static str, String)>;

fn proto(e: CdpError) -> (&'static str, String) {
    (e.code(), e.to_string())
}

/// How long to wait for the server during a navigation: the caller's request, bounded by NAV_MAX.
fn nav_budget(timeout: Duration) -> Duration {
    timeout.min(NAV_MAX)
}

impl Browser {
    pub fn owner(&self) -> Option<&str> {
        self.shared.owner.as_deref()
    }

    pub fn open(s: Spec) -> Res<Browser> {
        if let Some(problem) = launch::extra_args_problem(s.extra_args) {
            return Err(("denied", problem));
        }
        let profile = launch::profile_dir(&s.base_dir.join("profiles"), s.id)
            .map_err(|e| ("browser_failed", format!("profile directory: {e}")))?;
        let shots = s.base_dir.join("shots").join(s.id);
        let l = launch::launch(&launch::Options {
            exe: s.exe,
            profile: &profile,
            headed: s.headed,
            sandbox: s.sandbox,
            extra_args: s.extra_args,
            width: 1280,
            height: 800,
        })
        .map_err(|e| {
            (
                "browser_unavailable",
                format!("could not start {}: {e}", s.exe.display()),
            )
        })?;
        let shared = match Shared::new(s.id, s.owner, s.emit) {
            Ok(shared) => Arc::new(shared),
            Err(e) => {
                let mut child = l.child;
                launch::terminate(&mut child, || true);
                let _ = std::fs::remove_dir_all(&profile);
                return Err(("browser_failed", format!("event thread: {e}")));
            }
        };
        let handler = {
            let shared = shared.clone();
            Box::new(move |m: &str, sess: Option<&str>, p: &Value| shared.on_event(m, sess, p))
        };
        let mut child = l.child;
        let cdp = match Cdp::start(l.from_browser, l.to_browser, handler) {
            Ok(cdp) => cdp,
            Err(e) => {
                launch::terminate(&mut child, || true);
                let _ = std::fs::remove_dir_all(&profile);
                return Err(("browser_failed", format!("browser reader thread: {e}")));
            }
        };
        let _ = shared.cdp.set(Arc::downgrade(&cdp));
        let mut b = Browser {
            id: s.id.into(),
            headed: s.headed,
            sandbox: l.sandbox,
            exe: s.exe.into(),
            shared,
            cdp,
            session: String::new(),
            child: Mutex::new(Some(child)),
            profile,
            shots,
            stderr: l.stderr_tail,
            refs: Mutex::default(),
            schemes: s.schemes,
            busy: Mutex::default(),
            exit_reported: AtomicBool::new(false),
        };
        if let Err(e) = b.attach() {
            let tail = String::from_utf8_lossy(&b.stderr.locked())
                .trim()
                .to_string();
            let hint = if tail.is_empty() {
                String::new()
            } else {
                format!("; browser said: {}", clip(&tail))
            };
            return Err((
                "browser_unavailable",
                format!("{} did not start: {e}{hint}", b.exe.display()),
            ));
        }
        Ok(b)
    }

    fn attach(&mut self) -> Result<(), CdpError> {
        let end = Instant::now() + Duration::from_secs(20);
        let target = loop {
            let t = self.cdp.call(None, "Target.getTargets", json!({}), CALL)?;
            if let Some(id) = t["targetInfos"]
                .as_array()
                .and_then(|a| a.iter().find(|t| t["type"] == "page"))
                .and_then(|t| t["targetId"].as_str())
            {
                break id.to_string();
            }
            if Instant::now() > end {
                return Err(CdpError::Protocol("no page appeared".into()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let a = self.cdp.call(
            None,
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
            CALL,
        )?;
        self.session = a["sessionId"]
            .as_str()
            .ok_or_else(|| CdpError::Protocol("attach returned no session".into()))?
            .to_string();
        let _ = self.shared.page_session.set(self.session.clone());
        deny_downloads(&self.cdp);
        for (m, p) in [
            ("Page.enable", json!({})),
            ("Runtime.enable", json!({})),
            ("Network.enable", json!({})),
            ("DOM.enable", json!({})),
            // So `Inspector.targetCrashed` (a crashed renderer) actually reaches the handler.
            ("Inspector.enable", json!({})),
            ("Runtime.addBinding", json!({"name": PAGE_BINDING})),
            (
                "Runtime.addBinding",
                json!({"name": PICK_BINDING, "executionContextName": PICK_WORLD}),
            ),
            (
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": PAGE_SHIM}),
            ),
            ("Runtime.evaluate", json!({"expression": PAGE_SHIM})),
        ] {
            self.page(m, p)?;
        }
        Ok(())
    }

    fn page(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.cdp.call(Some(&self.session), method, params, CALL)
    }

    fn eval(&self, expr: &str) -> Result<Value, CdpError> {
        self.eval_within(expr, CALL)
    }

    fn eval_within(&self, expr: &str, timeout: Duration) -> Result<Value, CdpError> {
        self.eval_unless(expr, timeout, None)
    }

    fn eval_unless(
        &self,
        expr: &str,
        timeout: Duration,
        abort: Option<&dyn Fn() -> Option<CdpError>>,
    ) -> Result<Value, CdpError> {
        let r = self.cdp.call_unless(
            Some(&self.session),
            "Runtime.evaluate",
            json!({"expression": expr, "returnByValue": true, "awaitPromise": true}),
            timeout,
            abort,
        )?;
        if let Some(d) = r.get("exceptionDetails") {
            let msg = d["exception"]["description"]
                .as_str()
                .or(d["text"].as_str())
                .unwrap_or("exception");
            return Err(CdpError::Script(clip(msg)));
        }
        Ok(r["result"]["value"].clone())
    }

    pub fn alive(&self) -> bool {
        !self.cdp.is_closed()
    }

    pub fn info(&self) -> Value {
        // A bounded wait: one hung page must not hold `browser.list` for the full call timeout.
        let (url, title, responding) = self.read_place(INFO_CALL);
        json!({"browser": self.id, "url": url, "title": title, "headed": self.headed,
            "responding": responding,
            "sandbox": self.sandbox, "executable": self.exe, "owner_pane": self.owner(), "untrusted": true,
            "alive": self.alive(), "seq": self.shared.feed.seq()})
    }

    fn location(&self) -> (String, String) {
        self.location_within(CALL)
    }

    fn location_within(&self, timeout: Duration) -> (String, String) {
        let (url, title, _) = self.read_place(timeout);
        (url, title)
    }

    /// The url and title, and whether the page answered; if not, the ones last read.
    fn read_place(&self, timeout: Duration) -> (String, String, bool) {
        match self.eval_within("[location.href, document.title]", timeout) {
            Ok(v) => {
                // Clipped: a `data:` URL can be megabytes, and every reply carries the location.
                let place = (
                    clip(v[0].as_str().unwrap_or("")),
                    clip(v[1].as_str().unwrap_or("")),
                );
                *self.shared.place.locked() = place.clone();
                (place.0, place.1, true)
            }
            Err(_) => {
                let (url, title) = self.shared.place.locked().clone();
                (url, title, false)
            }
        }
    }

    /// Where the page is and what happened since `before` (feed seq) and `nav` (generation).
    /// Settling and waiting for the page fit within `deadline` when there is one.
    fn consequence(&self, before: u64, nav: u64, deadline: Option<Instant>) -> Value {
        let within = |limit: Duration| {
            deadline.map_or(limit, |end| {
                limit.min(end.saturating_duration_since(Instant::now()))
            })
        };
        self.shared
            .feed
            .settle(Duration::from_millis(150), within(Duration::from_secs(1)));
        let _ = self.wait_ready(Instant::now() + within(Duration::from_secs(5)), before);
        let (url, title) = self.location_within(within(CALL).max(LOCATION_FLOOR));
        json!({"url": url, "title": title, "untrusted": true,
            "navigated": self.shared.nav.load(Ordering::SeqCst) != nav,
            "new": self.shared.feed.summary(before)})
    }

    fn marks(&self) -> (u64, u64) {
        (
            self.shared.feed.seq(),
            self.shared.nav.load(Ordering::SeqCst),
        )
    }

    /// Why waiting on the page is pointless: the browser is gone, or the page crashed or closed
    /// after `before`.
    fn hopeless(&self, before: u64) -> Option<CdpError> {
        if self.cdp.is_closed() {
            return Some(CdpError::Closed("the browser exited".into()));
        }
        let (crashes, _, _) =
            self.shared
                .feed
                .since(before, Duration::ZERO, &["crashed".into()], || true);
        let reason = crashes.first()?["reason"].as_str().unwrap_or("crashed");
        Some(CdpError::Protocol(format!("the page is gone: {reason}")))
    }

    /// Waits until the document has loaded, at the latest until `end`.
    fn wait_ready(&self, end: Instant, before: u64) -> Result<(), CdpError> {
        let abort = || self.hopeless(before);
        loop {
            if let Some(why) = abort() {
                return Err(why);
            }
            let left = end.saturating_duration_since(Instant::now());
            let state = self.eval_unless(
                "document.readyState",
                left.clamp(PROBE_FLOOR, CALL),
                Some(&abort),
            );
            if state.ok().as_ref().and_then(Value::as_str) == Some("complete") {
                return Ok(());
            }
            if let Some(why) = abort() {
                return Err(why);
            }
            if Instant::now() >= end {
                return Err(CdpError::NotLoaded);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn check_scheme(&self, url: &str) -> Res<()> {
        let scheme = url
            .split_once(':')
            .map(|(s, _)| s.to_ascii_lowercase())
            .unwrap_or_default();
        if self.schemes.contains(&scheme) {
            Ok(())
        } else {
            Err((
                "denied",
                format!(
                    "scheme {scheme:?} is not allowed (setting browser.allowed_schemes: {})",
                    self.schemes.join(",")
                ),
            ))
        }
    }

    pub fn navigate(&self, url: &str, timeout: Duration) -> Res<Value> {
        self.check_scheme(url)?;
        let _busy = self.busy.locked();
        let (before, nav) = self.marks();
        // The contract (docs/design/agent-browser.md): the server's answer may take `timeout`,
        // and never less than the general call time; the load then has `timeout` from that answer.
        // Both end by the first of those two bounds.
        let budget = nav_budget(timeout);
        let started = Instant::now();
        let answer_within = budget.max(CALL);
        let r = self
            .cdp
            .call_unless(
                Some(&self.session),
                "Page.navigate",
                json!({"url": url}),
                answer_within,
                Some(&|| self.hopeless(before)),
            )
            .map_err(|e| self.give_up(e))?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(("navigation_failed", format!("{url}: {e}")));
        }
        let end = (Instant::now() + budget).min(started + answer_within);
        self.wait_ready(end, before).map_err(|e| self.give_up(e))?;
        Ok(self.consequence(before, nav, Some(end)))
    }

    /// The error of a navigation that is given up. A load reported as timed out is also stopped,
    /// so the page does not go on changing behind the answer.
    fn give_up(&self, why: CdpError) -> (&'static str, String) {
        if matches!(why, CdpError::Timeout { .. } | CdpError::NotLoaded) {
            self.cdp
                .send(Some(&self.session), "Page.stopLoading", json!({}));
        }
        proto(why)
    }

    pub fn back(&self, forward: bool) -> Res<Value> {
        let _busy = self.busy.locked();
        let (before, nav) = self.marks();
        self.eval(if forward {
            "history.forward()"
        } else {
            "history.back()"
        })
        .map_err(proto)?;
        Ok(self.consequence(before, nav, None))
    }

    fn refs(&self) -> std::sync::MutexGuard<'_, Refs> {
        let mut r = self.refs.locked();
        r.enter(self.shared.nav.load(Ordering::SeqCst));
        r
    }

    pub fn snapshot(&self, interactive_only: bool, max_lines: usize) -> Res<Value> {
        let tree = self
            .page("Accessibility.getFullAXTree", json!({}))
            .map_err(proto)?;
        let nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
        let opts = snapshot::Opts {
            interactive_only,
            max_lines,
        };
        let (rendered, out_of_refs) = {
            let mut refs = self.refs();
            let mut out_of_refs = false;
            let rendered = snapshot::render(&nodes, &opts, |backend| {
                let name = refs.name(backend, MAX_REFS);
                out_of_refs |= name.is_none();
                name
            });
            (rendered, out_of_refs)
        };
        let (url, title) = self.location();
        Ok(
            json!({"url": url, "title": title, "snapshot": rendered.text, "lines": rendered.lines,
            "refs": rendered.refs, "truncated": rendered.truncated,
            "too_deep": rendered.too_deep, "untrusted": true,
            "seq": self.shared.feed.seq(),
            "hint": if out_of_refs {
                "act with browser.click/fill {ref}; refs stay valid until the page navigates. This page has had as many refs as it gets, so newer elements have none: load it again with browser.navigate for fresh ones"
            } else {
                "act with browser.click/fill {ref}; refs stay valid until the page navigates"
            }}),
        )
    }

    fn object(&self, r: &str) -> Res<String> {
        let backend = self.refs().by_ref.get(r).copied().ok_or_else(|| {
            ("stale_ref", format!("{r} is not on the current page (it navigated, or the ref came from elsewhere): take a new browser.snapshot"))
        })?;
        let o = self
            .page("DOM.resolveNode", json!({"backendNodeId": backend}))
            .map_err(|_| {
                (
                    "stale_ref",
                    format!("{r} is no longer in the page: take a new browser.snapshot"),
                )
            })?;
        o["object"]["objectId"].as_str().map(String::from).ok_or((
            "stale_ref",
            format!("{r} could not be resolved: take a new browser.snapshot"),
        ))
    }

    fn on(&self, object: &str, function: &str, args: Value) -> Res<Value> {
        let r = self
            .page(
                "Runtime.callFunctionOn",
                json!({"objectId": object, "functionDeclaration": function,
                "arguments": args, "returnByValue": true, "awaitPromise": true}),
            )
            .map_err(proto)?;
        if let Some(d) = r.get("exceptionDetails") {
            return Err((
                "browser_failed",
                clip(
                    d["exception"]["description"]
                        .as_str()
                        .unwrap_or("exception"),
                ),
            ));
        }
        Ok(r["result"]["value"].clone())
    }

    pub fn click(&self, r: &str) -> Res<Value> {
        let _busy = self.busy.locked();
        let o = self.object(r)?;
        let at = self.on(&o, CLICK_TARGET, json!([]))?;
        if at["ok"] != true {
            return Err((
                "not_clickable",
                format!("{r}: {}", at["reason"].as_str().unwrap_or("not clickable")),
            ));
        }
        let (before, nav) = self.marks();
        let (x, y) = (
            at["x"].as_f64().unwrap_or(0.0),
            at["y"].as_f64().unwrap_or(0.0),
        );
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let mut p = json!({"type": t, "x": x, "y": y});
            if t != "mouseMoved" {
                p["button"] = json!("left");
                p["clickCount"] = json!(1);
            }
            self.page("Input.dispatchMouseEvent", p).map_err(proto)?;
        }
        Ok(self.consequence(before, nav, None))
    }

    pub fn fill(&self, r: &str, text: &str, submit: bool) -> Res<Value> {
        let _busy = self.busy.locked();
        let o = self.object(r)?;
        let ready = self.on(&o, FOCUS_FOR_FILL, json!([{"value": text}]))?;
        if ready["ok"] != true {
            return Err((
                "not_fillable",
                format!(
                    "{r}: {}",
                    ready["reason"].as_str().unwrap_or("not fillable")
                ),
            ));
        }
        let (before, nav) = self.marks();
        if ready["select"] != true {
            if text.is_empty() {
                self.key("Backspace")?;
            } else {
                self.page("Input.insertText", json!({"text": text}))
                    .map_err(proto)?;
            }
        }
        if submit {
            self.key("Enter")?;
        }
        let value = self
            .on(
                &o,
                "function(){return this.value ?? this.textContent}",
                json!([]),
            )
            .unwrap_or(Value::Null);
        let mut c = self.consequence(before, nav, None);
        c["value"] = value;
        Ok(c)
    }

    fn key(&self, spec: &str) -> Res<()> {
        let (down, up) = keys::events(spec).map_err(|e| ("invalid_params", e.to_string()))?;
        self.page("Input.dispatchKeyEvent", down).map_err(proto)?;
        self.page("Input.dispatchKeyEvent", up).map_err(proto)?;
        Ok(())
    }

    pub fn press(&self, spec: &str) -> Res<Value> {
        let _busy = self.busy.locked();
        let (before, nav) = self.marks();
        self.key(spec)?;
        Ok(self.consequence(before, nav, None))
    }

    pub fn evaluate(&self, expression: &str) -> Res<Value> {
        let _busy = self.busy.locked();
        let (before, nav) = self.marks();
        let v = self.eval(expression).map_err(proto)?;
        let text = v.to_string();
        let value = if text.len() > MAX_EVAL {
            json!(clip(&text))
        } else {
            v
        };
        let mut c = self.consequence(before, nav, None);
        c["value"] = value;
        c["untrusted"] = json!(true);
        Ok(c)
    }

    /// Waits until `text` is on the page, `r` is visible, or the url contains `url`.
    pub fn wait(
        &self,
        text: Option<&str>,
        r: Option<&str>,
        url: Option<&str>,
        gone: bool,
        timeout: Duration,
    ) -> Res<Value> {
        let end = Instant::now() + timeout;
        let check = || -> Res<bool> {
            let found = if let Some(t) = text {
                let q = serde_json::to_string(t).unwrap_or_default();
                self.eval(&format!(
                    "!!document.body && document.body.innerText.includes({q})"
                ))
                .map_err(proto)?
                    == true
            } else if let Some(r) = r {
                match self.object(r) {
                    Ok(o) => self.on(&o, "function(){const b=this.getBoundingClientRect();return this.isConnected&&b.width>0&&b.height>0}", json!([]))? == true,
                    Err(_) => false,
                }
            } else if let Some(u) = url {
                self.location().0.contains(u)
            } else {
                return Err(("invalid_params", "give text, ref or url".into()));
            };
            Ok(found != gone)
        };
        loop {
            if check()? {
                let (url, title) = self.location();
                return Ok(json!({"matched": true, "url": url, "title": title, "untrusted": true}));
            }
            if Instant::now() >= end || !self.alive() {
                return Err((
                    "timeout",
                    format!("condition not met within {} ms", timeout.as_millis()),
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn screenshot(&self, full_page: bool) -> Res<Value> {
        let r = self
            .page(
                "Page.captureScreenshot",
                json!({"format": "png", "captureBeyondViewport": full_page}),
            )
            .map_err(proto)?;
        let bytes = crate::util::b64_decode(r["data"].as_str().unwrap_or(""))
            .ok_or(("browser_failed", "screenshot was not base64".to_string()))?;
        crate::util::create_private_dir(&self.shots)
            .map_err(|e| ("browser_failed", e.to_string()))?;
        let n = self.shared.feed.seq();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = self.shots.join(format!("{stamp}-{n}.png"));
        crate::util::write_new_private(&path, &bytes)
            .map_err(|e| ("browser_failed", e.to_string()))?;
        prune(&self.shots, 50);
        Ok(json!({"path": path, "bytes": bytes.len()}))
    }

    /// Shows a picker on the page and returns the element the person clicks (as a ref).
    pub fn pick(&self, prompt: Option<&str>, timeout: Duration) -> Res<Value> {
        let out = self.pick_in_page(prompt, timeout);
        // Whatever failed, a browser that is gone is why.
        match out {
            Err((_, message)) if !self.alive() => Err(("browser_closed", message)),
            out => out,
        }
    }

    fn pick_in_page(&self, prompt: Option<&str>, timeout: Duration) -> Res<Value> {
        let tree = self.page("Page.getFrameTree", json!({})).map_err(proto)?;
        let frame = tree["frameTree"]["frame"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let world = self
            .page(
                "Page.createIsolatedWorld",
                json!({"frameId": frame, "worldName": PICK_WORLD}),
            )
            .map_err(proto)?;
        let ctx = world["executionContextId"].clone();
        let before = self.shared.feed.seq();
        let arm = format!(
            "({})({})",
            include_str!("pick.js"),
            serde_json::to_string(&prompt).unwrap_or("null".into())
        );
        let r = self
            .page(
                "Runtime.evaluate",
                json!({"expression": arm, "contextId": ctx, "returnByValue": true}),
            )
            .map_err(proto)?;
        if let Some(d) = r.get("exceptionDetails") {
            return Err((
                "browser_failed",
                clip(d["text"].as_str().unwrap_or("picker failed")),
            ));
        }
        let (items, _, _) = self
            .shared
            .feed
            .since(before, timeout, &["pick".into()], || self.alive());
        let Some(mut picked) = items.into_iter().next() else {
            let _ = self.page("Runtime.evaluate", json!({"expression": "window.__seyalPickCleanup && window.__seyalPickCleanup()", "contextId": ctx}));
            return Err((
                "timeout",
                format!("nothing was picked within {} ms", timeout.as_millis()),
            ));
        };
        if picked["cancelled"] == true {
            return Ok(json!({"cancelled": true}));
        }
        let o = self
            .page(
                "Runtime.evaluate",
                json!({"expression": "window.__seyalPicked", "contextId": ctx}),
            )
            .map_err(proto)?;
        if let Some(object) = o["result"]["objectId"].as_str() {
            let node = self
                .page("DOM.describeNode", json!({"objectId": object}))
                .map_err(proto)?;
            if let Some(backend) = node["node"]["backendNodeId"].as_i64() {
                let mut refs = self.refs();
                picked["ref"] = json!(refs.name(backend, MAX_REFS));
            }
        }
        picked["untrusted"] = json!(true);
        Ok(picked)
    }

    pub fn events(&self, after: u64, wait: Duration, kinds: &[String]) -> Value {
        // The first call after the exit answers at once; later ones take their wait, so a
        // client that paces itself on `wait` does not spin.
        if !self.alive() && self.exit_reported.load(Ordering::SeqCst) {
            std::thread::sleep(wait);
        }
        let (items, seq, missed) = self.shared.feed.since(after, wait, kinds, || self.alive());
        if !self.alive() {
            self.exit_reported.store(true, Ordering::SeqCst);
        }
        json!({"events": items, "seq": seq, "missed": missed, "alive": self.alive()})
    }

    pub fn close(&self) {
        if let Some(mut child) = self.child.locked().take() {
            self.cdp.send(None, "Browser.close", json!({}));
            launch::terminate(&mut child, || self.cdp.is_closed());
            // The reader thread sees the pipe close only after the killed processes have gone:
            // `alive()` must already say no when this returns.
            self.cdp.close("closed");
        }
        self.shared.feed.wake();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

/// A page may not write files into the person's folders (BRW-04). The browser keeps no download
/// directory of its own, so every download is refused.
fn deny_downloads(cdp: &Cdp) {
    let _ = cdp.call(
        None,
        "Browser.setDownloadBehavior",
        json!({"behavior": "deny"}),
        CALL,
    );
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.close();
    }
}

/// Keeps the newest `keep` files in `dir`.
fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    if files.len() <= keep {
        return;
    }
    files.sort();
    for f in &files[..files.len() - keep] {
        let _ = std::fs::remove_file(f);
    }
}

/// Scrolls the element into view and returns its centre, or why a real click would miss it.
const CLICK_TARGET: &str = r#"function() {
  if (!this.isConnected) return {ok: false, reason: 'no longer in the page'};
  this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
  const r = this.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return {ok: false, reason: 'not visible (no size)'};
  if (this.disabled || this.getAttribute('aria-disabled') === 'true') return {ok: false, reason: 'disabled'};
  const x = r.left + r.width / 2, y = r.top + r.height / 2;
  const hit = document.elementFromPoint(x, y);
  if (!hit) return {ok: false, reason: 'outside the viewport'};
  if (hit !== this && !this.contains(hit) && !(this.labels && [...this.labels].some(l => l.contains(hit)))) {
    const cls = typeof hit.className === 'string' && hit.className.trim() ? '.' + hit.className.trim().split(/\s+/).join('.') : '';
    return {ok: false, reason: 'covered by ' + hit.tagName.toLowerCase() + (hit.id ? '#' + hit.id : '') + cls};
  }
  return {ok: true, x, y};
}"#;

/// Focuses the element and selects its content so typing replaces it; a <select> is set directly.
const FOCUS_FOR_FILL: &str = r#"function(text) {
  if (this.disabled) return {ok: false, reason: 'disabled'};
  if (this.readOnly) return {ok: false, reason: 'read-only'};
  this.scrollIntoView({block: 'center', behavior: 'instant'});
  if (this.tagName === 'SELECT') {
    const o = [...this.options].find(o => o.value === text || o.textContent.trim() === text);
    if (!o) return {ok: false, reason: 'no option ' + JSON.stringify(text) + '; options: ' + [...this.options].map(o => o.textContent.trim()).join(', ')};
    this.value = o.value;
    this.dispatchEvent(new Event('input', {bubbles: true}));
    this.dispatchEvent(new Event('change', {bubbles: true}));
    return {ok: true, select: true};
  }
  this.focus();
  if (this.tagName === 'INPUT' || this.tagName === 'TEXTAREA') this.select();
  else if (this.isContentEditable) {
    const range = document.createRange(); range.selectNodeContents(this);
    const s = getSelection(); s.removeAllRanges(); s.addRange(range);
  } else return {ok: false, reason: 'not a text field'};
  const a = document.activeElement;
  return a === this || this.contains(a) ? {ok: true} : {ok: false, reason: 'could not focus'};
}"#;

#[cfg(test)]
mod tests;
