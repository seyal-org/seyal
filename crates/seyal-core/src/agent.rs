//! Agent lifecycle: identity, state and detection.
//!
//! State has a source. `Reported` comes from the agent or its hooks (a claim); `Observed` comes
//! from what the terminal screen actually shows (a fact). Observed approval prompts override a
//! reported "working" because hooks do not cover every approval dialog. Never invent progress.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub(crate) mod composer_idle;
pub(crate) mod turn;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Blocked,
    Done,
    /// The agent's turn ended in an error, or its process exited non-zero while it was working or
    /// blocked. Terminal like `Done`: shown until the next activity.
    Failed,
    Unknown,
}

impl State {
    pub(crate) fn validate_reply(self, has_reply: bool) -> Result<(), crate::proto::ErrorBody> {
        if has_reply && !matches!(self, Self::Idle | Self::Done | Self::Failed) {
            return Err(crate::runtime::err(
                "invalid_params",
                "reply goes with idle, done or failed: it is what ended the turn",
            ));
        }
        Ok(())
    }

    pub fn to_string_lower(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Working => "working",
            State::Blocked => "blocked",
            State::Done => "done",
            State::Failed => "failed",
            State::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Reported,
    Observed,
}

/// Why an agent is waiting, or why it failed. `Approval` and `Input` go with `State::Blocked`;
/// `Background` goes with `State::Idle` (the turn is over, work it started is still running);
/// `Error` goes with `State::Failed` and its `detail` says what went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WaitKind {
    Approval,
    Input,
    Background,
    Error,
}

impl WaitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitKind::Approval => "approval",
            WaitKind::Input => "input",
            WaitKind::Background => "background",
            WaitKind::Error => "error",
        }
    }
}

/// How far a wait can be trusted: a hook event for the exact situation is `High`; a screen-text
/// guess is only ever `Low`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

/// Background work the agent said it has running: how many tasks and of what types.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Background {
    pub count: u32,
    pub types: Vec<String>,
}

/// The reason an agent waits, with where the claim came from. `detail` is already masked and
/// bounded (a tool name or a short task summary).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub kind: WaitKind,
    pub source: Source,
    pub confidence: Confidence,
    pub detail: Option<String>,
    pub background: Option<Background>,
}

impl Wait {
    /// Whether this kind can accompany `state`: background work is attached to idle, an approval
    /// or a question to blocked, an error to failed, and nothing to the other states.
    pub fn fits(kind: WaitKind, state: State) -> bool {
        matches!(
            (state, kind),
            (State::Blocked, WaitKind::Approval | WaitKind::Input)
                | (State::Idle, WaitKind::Background)
                | (State::Failed, WaitKind::Error)
        )
    }

    /// The wire form; `since_ms` is how long this kind of wait has been the case.
    pub fn to_json(&self, since_ms: u64) -> serde_json::Value {
        let mut v = serde_json::json!({"kind": self.kind, "source": self.source,
            "confidence": self.confidence, "since_ms": since_ms});
        if let Some(d) = &self.detail {
            v["detail"] = serde_json::json!(d);
        }
        if let Some(b) = &self.background {
            v["background"] = serde_json::json!(b);
        }
        v
    }
}

/// Longest `detail` kept, in bytes, and the bounds of a background summary.
pub const MAX_DETAIL: usize = 120;
const MAX_TYPES: usize = 8;
const MAX_TYPE_LEN: usize = 32;
const MAX_COUNT: u32 = 10_000;

/// A wait as a report carries it (`agent.report`, `pane.report`). Always a claim, so its source
/// is `reported`; the daemon masks and bounds the free text before keeping it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WaitIn {
    pub kind: WaitKind,
    pub confidence: Option<Confidence>,
    pub detail: Option<String>,
    pub background: Option<Background>,
}

impl WaitIn {
    pub(crate) fn validate(&self, state: State) -> Result<(), crate::proto::ErrorBody> {
        if !Wait::fits(self.kind, state) {
            return Err(crate::runtime::err(
                "invalid_params",
                format!(
                    "a {} wait does not go with state {}",
                    self.kind.as_str(),
                    state.to_string_lower()
                ),
            ));
        }
        if self.background.is_some() && self.kind != WaitKind::Background {
            return Err(crate::runtime::err(
                "invalid_params",
                "background belongs to a wait of kind background",
            ));
        }
        if self.kind == WaitKind::Background
            && self.background.as_ref().is_some_and(|b| b.count == 0)
        {
            return Err(crate::runtime::err(
                "invalid_params",
                "a background wait needs a count of at least 1",
            ));
        }
        Ok(())
    }

    /// Validates this wait against the state it is reported with. `mask` hides secrets in free
    /// text; it runs before the text is cut to its bound so a secret is never split in two.
    pub fn into_wait(
        self,
        state: State,
        mask: impl Fn(&str) -> String,
    ) -> Result<Wait, crate::proto::ErrorBody> {
        self.validate(state)?;
        let clean = |s: &str, max: usize| {
            let wide = crate::agents::sanitize(s, 1024, false);
            crate::agents::sanitize(&mask(&wide), max, false)
        };
        let background = self.background.map(|b| Background {
            count: b.count.min(MAX_COUNT),
            types: b
                .types
                .iter()
                .take(MAX_TYPES)
                .map(|t| clean(t, MAX_TYPE_LEN))
                .filter(|t| !t.is_empty())
                .collect(),
        });
        Ok(Wait {
            kind: self.kind,
            source: Source::Reported,
            confidence: self.confidence.unwrap_or(Confidence::Medium),
            detail: self
                .detail
                .map(|d| clean(&d, MAX_DETAIL))
                .filter(|d| !d.is_empty()),
            background,
        })
    }
}

/// Default for `agent.settle_ms`: how long a recognised idle prompt must stand still before
/// it reads as idle.
pub const SETTLE_DEFAULT_MS: u64 = 1500;

/// Require a recognised idle prompt to remain visible through the settle window.
pub fn settle_idle(observed: State, quiet: Option<Duration>, settle: Duration) -> State {
    match (observed, quiet) {
        (State::Idle, Some(q)) if q < settle => State::Unknown,
        _ => observed,
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub state: State,
    pub message: Option<String>,
    pub seq: u64,
    /// Assigned by Core when the report arrives (`next_report_id`), unlike `seq`, which the
    /// reporter may leave at 0: tells one report from the next, so a cleared outcome comes back
    /// when a new report states it again.
    pub id: u64,
    pub at: Instant,
    pub wait: Option<Wait>,
    /// The screen generation when the report arrived: only later screens can show what followed.
    pub screen_gen: u64,
    /// The pane showed this report no longer holds (an approval answered, the shell back at its
    /// prompt). Set once, under the agents lock, so a later screen that reads idle cannot bring
    /// it back; a newer report replaces the whole record.
    pub set_aside: bool,
    /// What the agent said ended its turn (a hook or report carried it): masked, at most 8 KiB.
    pub reply: Option<String>,
    /// Who vouched for it: `pane` (the agent's own pane token), `token` (the agent's report token
    /// or hook file), or `control` (another caller with control scope). A claim either way.
    pub via: &'static str,
}

/// Core's sticky safety fact that this occupant reported an approval. Unlike the visible
/// lifecycle report, it is cleared only by evidence that the same occupant moved past it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalGuard {
    pub report_id: u64,
    pub at: Instant,
    pub screen_gen: u64,
    pub screen: Option<u64>,
    pub generation: u64,
    pub recognized: bool,
    /// A scoped hook approval arrived after the discovered foreground changed, so its
    /// evidence cannot be attributed to either process. Keep automation blocked until teardown.
    pub ambiguous: bool,
    pub answer: Option<ApprovalAnswer>,
    pub cancel_baseline: Option<(usize, i32, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalAnswer {
    pub at: Instant,
    pub screen_generation: u64,
    pub foreground: i32,
    pub denied: bool,
}

/// A fresh report id. Starts at the wall clock in milliseconds when the daemon starts, so an id
/// stays unique across restarts (a cleared outcome is stored under it), and only grows after.
pub fn next_report_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut cur = NEXT.load(Ordering::Relaxed);
    loop {
        let start = if cur == 0 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_millis() as u64)
                .max(1)
        } else {
            cur
        };
        match NEXT.compare_exchange_weak(cur, start + 1, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return start,
            Err(seen) => cur = seen,
        }
    }
}

/// How long a hook-reported approval or question must stand before the screen may end it, and
/// before an alert is raised for it: a quick answer is over by then.
pub const WAIT_GRACE: Duration = Duration::from_secs(6);

/// How long reports last: `ttl` for any report, `wait_max` for a pending approval or question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub ttl: Duration,
    pub wait_max: Duration,
}

impl Report {
    pub(crate) fn fresh_until(&self, lim: Limits) -> Option<Instant> {
        if self.set_aside {
            return None;
        }
        let extended = self.state == State::Failed
            || (self.state == State::Blocked
                && self
                    .wait
                    .as_ref()
                    .is_some_and(|w| matches!(w.kind, WaitKind::Approval | WaitKind::Input)));
        Some(
            self.at
                + if extended {
                    lim.wait_max.max(lim.ttl)
                } else {
                    lim.ttl
                },
        )
    }

    /// Whether this report still decides the state at `now`. A report expires after `lim.ttl`
    /// so an agent that crashed cannot show "working" for ever. A pending approval or question
    /// lasts longer, up to `lim.wait_max`: the agent may take minutes to answer it, but nothing
    /// tells us when it was answered or abandoned (an interrupt, a quit and an answered dialog
    /// each leave it unchanged unless a hook reports them), so the stickiness is always bounded.
    pub fn is_fresh(&self, now: Instant, lim: Limits) -> bool {
        self.fresh_until(lim)
            .is_some_and(|deadline| now <= deadline)
    }
}

impl Report {
    /// Whether the screen shows this hook-reported approval or question was answered: after the
    /// grace, a screen newer than the report reads as working (`observe` finds work marks and no
    /// prompt text). Nothing reports an answer, so this is the only way a quick Allow ends it
    /// before the next hook. The wait then goes with the report; the state is the observed one.
    pub fn answered_on_screen(&self, observed: State, generation: u64, now: Instant) -> bool {
        // Only approvals: a question ends with its own hook, and a spinner can sit beside an open
        // dialog.
        self.state == State::Blocked
            && self
                .wait
                .as_ref()
                .is_some_and(|w| w.kind == WaitKind::Approval)
            && observed == State::Working
            && generation > self.screen_gen
            && now.saturating_duration_since(self.at) >= WAIT_GRACE
    }
}

/// Exit codes that mean the person stopped the agent, not that it failed: 128 plus SIGINT (Ctrl+C)
/// and SIGTERM. Such an exit reads as `done`, like exit 0. Any other non-zero code is a failure.
const INTERRUPT_EXITS: &[u32] = &[129, 130, 143];

/// How a signalled child is named in a failure: the number when the text carries one the way this
/// system's C library writes it (`Bus error: 10`, or exactly `Signal 10`), otherwise the text
/// itself, cut short. Never guessed from a name.
fn signal_label(desc: &str) -> String {
    let desc = desc.trim();
    let number = desc
        .rsplit_once(": ")
        .map(|(_, n)| n)
        .or_else(|| desc.strip_prefix("Signal "))
        .and_then(|n| n.parse::<u32>().ok());
    match number {
        Some(n) => format!("signal {n}"),
        None if desc.is_empty() => "signal".to_owned(),
        None => format!("signal {}", desc.chars().take(40).collect::<String>()),
    }
}

/// The failure an exited agent session shows: the process ended with a non-zero code while the
/// last state seen was working, blocked or already failed (so the answer stays the same on every
/// later look). An exit with code 0, an unknown code, an interrupt, or from idle or done is not a
/// failure.
pub fn exit_failure(code: Option<u32>, signal: Option<&str>, last: State) -> Option<Wait> {
    if !matches!(last, State::Working | State::Blocked | State::Failed) {
        return None;
    }
    let detail = match signal {
        // An interrupt is recognised only by an exact match with this system's own text; any
        // other text, however it reads, is a failure.
        Some(desc) if crate::pty::is_interrupt_signal(desc) => return None,
        Some(desc) => signal_label(desc),
        None => {
            let code = code.filter(|c| *c != 0 && !INTERRUPT_EXITS.contains(c))?;
            format!("exit {code}")
        }
    };
    Some(Wait {
        kind: WaitKind::Error,
        source: Source::Observed,
        confidence: Confidence::High,
        detail: Some(detail),
        background: None,
    })
}

/// Combines a report and an observation into the state shown to clients.
/// A report that is no longer fresh (see `Report::is_fresh`) is ignored. Returns (state, source).
pub fn resolve(
    report: Option<&Report>,
    observed: State,
    exited: bool,
    lim: Limits,
) -> (State, Source) {
    resolve_at(report, observed, exited, lim, Instant::now())
}

/// `resolve` at a given time, so tests need not sleep.
pub fn resolve_at(
    report: Option<&Report>,
    observed: State,
    exited: bool,
    lim: Limits,
    now: Instant,
) -> (State, Source) {
    if exited {
        return (State::Done, Source::Observed);
    }
    if matches!(observed, State::Blocked | State::Failed) {
        return (observed, Source::Observed);
    }
    match report {
        Some(r) if r.is_fresh(now, lim) => (r.state, Source::Reported),
        _ => (observed, Source::Observed),
    }
}

/// The lifecycle state used for automated actions. Uncorrelated terminal reports
/// can describe the agent in status views, but cannot establish readiness or end a submitted turn.
pub(crate) fn lifecycle(
    report: Option<&Report>,
    hint: Option<&Report>,
    (observed, live_view): (State, bool),
    exited: bool,
    submitted: bool,
    awaiting_evidence: bool,
    limits: Limits,
) -> (State, Source) {
    let now = Instant::now();
    let hint = hint
        .filter(|r| r.is_fresh(now, limits))
        .filter(|r| match r.state {
            State::Working | State::Blocked => true,
            State::Done => !submitted,
            State::Failed => !submitted && observed != State::Idle,
            State::Idle | State::Unknown => false,
        });
    let report = report.filter(|r| r.is_fresh(now, limits));
    let observed = if awaiting_evidence && matches!(observed, State::Idle | State::Unknown) {
        State::Working
    } else {
        observed
    };
    // A newer approval hint is a safety signal even when a correlated report says idle.
    let report = hint
        .filter(|h| h.state == State::Blocked && report.is_some_and(|r| h.at > r.at))
        .or(report)
        .or(hint);
    let (state, source) = resolve_at(report, observed, exited, limits, now);
    if !live_view && !exited && matches!(state, State::Idle | State::Done | State::Failed) {
        (State::Unknown, Source::Observed)
    } else {
        (state, source)
    }
}

/// The wait that goes with a resolved state. A fresh report's own wait (a hook said why) wins;
/// otherwise a blocked state that only the screen text showed is observed, low confidence, and of
/// the kind the matching rule declares (`screen_wait`). A rule that declares none is an
/// `approval`: text cannot tell a question from an approval, so an unclassified blocking prompt
/// gets the strict kind. Screen text never shows background work.
pub fn wait_for(
    report: Option<&Report>,
    state: State,
    source: Source,
    now: Instant,
    lim: Limits,
    screen_wait: Option<WaitKind>,
) -> Option<Wait> {
    let reported = report
        .filter(|r| r.is_fresh(now, lim) && r.state == state)
        .and_then(|r| r.wait.clone())
        .filter(|w| Wait::fits(w.kind, state));
    if reported.is_some() {
        return reported;
    }
    let kind = match (state, source, screen_wait) {
        (State::Blocked, Source::Observed, wait) => wait.unwrap_or(WaitKind::Approval),
        (State::Idle, _, Some(WaitKind::Background)) => WaitKind::Background,
        _ => return None,
    };
    Some(Wait {
        kind,
        source: Source::Observed,
        confidence: Confidence::Low,
        detail: None,
        background: None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lifetime {
    /// Closed when its work finishes.
    Ephemeral,
    /// Kept alive and reusable until closed.
    #[default]
    Persistent,
}

/// A transcript path an agent's own hook reported, with the kind whose `transcript` profile
/// reads it. Deliberately not `Serialize` or `Debug`: the path is never printed.
#[derive(Clone)]
pub struct TranscriptRef {
    pub kind: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Submission {
    pub session: String,
    pub generation: u64,
}

#[derive(Deserialize)]
pub(crate) struct ReportDetails {
    #[serde(default, deserialize_with = "deserialize_present")]
    pub(crate) submission: Option<Submission>,
    #[serde(default, deserialize_with = "deserialize_present")]
    pub(crate) wait: Option<WaitIn>,
}

/// A working report remains a readiness barrier even after its display hint expires or is replaced.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReportedWork {
    at: Instant,
    screen: Option<u64>,
    deferred: bool,
    submitted_composer_epoch: Option<u64>,
    /// The output instant of a live screen that showed recognised work or a question this
    /// barrier accepted as fresh. It stands in for the comparison with the screen the barrier
    /// started on, and for nothing else (see `awaits_after_work`).
    work_seen: Option<Instant>,
}

impl ReportedWork {
    pub(crate) fn new(at: Instant, screen: Option<u64>) -> Self {
        Self {
            at,
            screen,
            deferred: false,
            submitted_composer_epoch: None,
            work_seen: None,
        }
    }

    pub(crate) fn submitted(at: Instant, screen: Option<u64>, composer_epoch: Option<u64>) -> Self {
        Self {
            submitted_composer_epoch: composer_epoch,
            ..Self::new(at, screen)
        }
    }

    /// Animation alone does not acknowledge input submitted into an empty composer.
    pub(crate) fn awaits_idle_evidence(
        self,
        text: &str,
        snap: &crate::session::Snapshot,
        composer_epoch: Option<u64>,
    ) -> bool {
        self.awaits_live_output(text, snap)
            || (self.work_seen.is_none()
                && self
                    .submitted_composer_epoch
                    .is_some_and(|epoch| Some(epoch) == composer_epoch))
    }

    pub(crate) fn has_waited(self, duration: Duration) -> bool {
        self.at.elapsed() >= duration
    }

    pub(crate) fn after_pending_output(at: Instant) -> Self {
        Self {
            at,
            screen: None,
            deferred: true,
            submitted_composer_epoch: None,
            work_seen: None,
        }
    }

    pub(crate) fn with_work_seen(self, output_at: Instant) -> Self {
        Self {
            work_seen: Some(output_at),
            ..self
        }
    }

    /// The output instant of this sample when it shows fresh work for this barrier: recognised
    /// work or a question on the live view, after newer output, on a screen unlike the one the
    /// barrier started on. `None` once work was seen, or when the sample shows none.
    pub(crate) fn fresh_output(
        self,
        observed: State,
        text: &str,
        snap: &crate::session::Snapshot,
    ) -> Option<Instant> {
        if self.work_seen.is_some()
            || !matches!(observed, State::Working | State::Blocked)
            || snap.screen.scroll.offset != 0
            || self.awaits_live_output(text, snap)
        {
            return None;
        }
        snap.output_at
    }

    fn awaits_output(
        self,
        text: &str,
        output_at: Option<Instant>,
        viewport_baseline: Option<(Instant, u64)>,
    ) -> bool {
        let (baseline_at, baseline) = viewport_baseline
            .filter(|(at, _)| *at >= self.at)
            .map_or((self.at, self.screen), |(at, hash)| (at, Some(hash)));
        !output_at.is_some_and(|t| t > baseline_at)
            || !baseline.is_some_and(|before| before != crate::session::screen_fingerprint(text))
    }

    pub(crate) fn awaits_live_output(self, text: &str, snap: &crate::session::Snapshot) -> bool {
        if snap.screen.scroll.offset != 0 {
            return true;
        }
        if let Some(work_output) = self.work_seen {
            return awaits_after_work(work_output, text, snap.output_at, snap.viewport_baseline);
        }
        let baseline = if self.deferred {
            let Some((at, screen)) = snap.work_baseline(self.at) else {
                return true;
            };
            Self::new(at, screen)
        } else {
            self
        };
        baseline.awaits_output(text, snap.output_at, snap.viewport_baseline)
    }
}

/// Whether a barrier that saw work in output at `work_output` still waits. Seen work replaces
/// only the comparison with the screen the turn started on: the screen must come from output
/// newer than the work frame, and a viewport change since then needs newer output that changed
/// the screen, as for any barrier.
fn awaits_after_work(
    work_output: Instant,
    text: &str,
    output_at: Option<Instant>,
    viewport_baseline: Option<(Instant, u64)>,
) -> bool {
    match viewport_baseline.filter(|(at, _)| *at > work_output) {
        Some((at, before)) => {
            !output_at.is_some_and(|t| t > at) || before == crate::session::screen_fingerprint(text)
        }
        None => !output_at.is_some_and(|t| t > work_output),
    }
}

// An absent field is optional. An explicitly supplied value must have the
// expected shape, including when it is JSON null.
fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// What Core has established about the current submission, shared by every reader of the
/// agent: the completion event, the prompt waiter and worker settlement decide from this one
/// record. Replaced with each new submission or reported turn.
#[derive(Clone, Default)]
pub(crate) struct TurnRecord {
    pub(crate) submitted_by_core: bool,
    pub(crate) composer_idle: composer_idle::ComposerIdle,
    /// The screen the text was submitted into and the typed text, as the terminal echoes them.
    echo: Option<std::sync::Arc<Echo>>,
    /// Recognised work or a question was seen for this submission, by any reader, or a stamped
    /// working or blocked report was accepted for it.
    activity: bool,
    acceptance: Acceptance,
}

/// A stamped terminal report for the current submission, as the live view has borne it out.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Acceptance {
    /// No stamped end accepted for this submission.
    #[default]
    Open,
    /// Accepted; no sample has yet shown the worker without work or a question.
    Pending,
    /// A sample showed the accepted end with no work or question: the worker is settled.
    Settled,
    /// A fresh, correlated end was also the deciding live sample. Its receipt survives
    /// the report display TTL until real work, a block or another turn supersedes it.
    Confirmed,
    /// A recognized live idle prompt followed observed work. Its receipt survives later
    /// viewport-only or unknown samples until real work, a block or another turn supersedes it.
    Observed,
    /// Work or a question was recognised after the end counted (or, while it was pending, once
    /// its report was no longer fresh). Only a newer stamped end accepts the turn again.
    Revoked,
}

/// The pre-submit screen and its row boundaries, in the same form as the typed text.
struct Echo {
    before: String,
    rows: Vec<usize>,
    typed: String,
}

/// `text` without any whitespace: a soft wrap (a row break inside the typed text), a trimmed row
/// end and a wide glyph's padding at a wrap all vanish, so an echo compares equal however the
/// terminal laid it out. Bounded by the screen it is given.
fn echo_key(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

impl TurnRecord {
    /// The record of a submission typed into the live screen.
    pub(crate) fn submitted(before: &str, typed: Option<&str>) -> Self {
        Self {
            submitted_by_core: true,
            echo: typed.map(|typed| {
                let mut key = String::new();
                let mut rows = Vec::new();
                for row in before.split('\n') {
                    rows.push(key.len());
                    key.extend(row.chars().filter(|c| !c.is_whitespace()));
                }
                rows.dedup();
                rows.retain(|offset| *offset < key.len() || *offset == 0);
                std::sync::Arc::new(Echo {
                    before: key,
                    rows,
                    typed: echo_key(typed),
                })
            }),
            ..Self::default()
        }
    }

    /// A scrolling viewport can lose whole rows of the previous screen, and the PTY can echo
    /// only part of the input before a sample. Anchor against the longest visible screen suffix
    /// so that another copy of a work marker appended after the echo does not match.
    pub(crate) fn is_echo(&self, text: &str) -> bool {
        self.echo.as_ref().is_some_and(|echo| {
            let key = echo_key(text);
            if echo.before.is_empty() {
                if !key.is_empty() && echo.typed.starts_with(&key) {
                    return true;
                }
            } else if let Some(added) = echo
                .rows
                .iter()
                .find_map(|offset| key.strip_prefix(&echo.before[*offset..]))
            {
                return !added.is_empty() && echo.typed.starts_with(added);
            }
            // An echo that filled the viewport may have scrolled its anchor away.
            // A final Enter can leave the bottom row blank.
            let mut rows = text.lines();
            rows.next().is_some_and(|row| !row.trim().is_empty())
                && rows.rev().take(2).any(|row| !row.trim().is_empty())
                && echo.typed.contains(&key)
        })
    }

    /// A live settled prompt proved the submitted echo ended. Keep the turn's completion
    /// receipt, but stop treating later viewport-only copies as the old submission echo.
    pub(crate) fn retire_echo(&mut self) {
        self.echo = None;
    }

    /// A result received from the bound worker is evidence of work, never an end.
    pub(crate) fn note_result_activity(&mut self) {
        self.activity = true;
    }

    pub(crate) fn activity(&self) -> bool {
        self.activity
    }

    /// An accepted stamped report for this submission.
    fn note_stamped(&mut self, state: State) {
        match state {
            State::Idle | State::Done | State::Failed => self.acceptance = Acceptance::Pending,
            State::Working | State::Blocked => {
                self.activity = true;
                self.acceptance = Acceptance::Open;
            }
            State::Unknown => {}
        }
    }

    /// One lifecycle sample of the live worker: `busy` is a working or blocked projection,
    /// `live` an unscrolled view, `report_fresh` whether the stamped end still decides it.
    pub(crate) fn observe_acceptance(&mut self, busy: bool, live: bool, report_fresh: bool) {
        self.acceptance = match self.acceptance {
            Acceptance::Settled | Acceptance::Confirmed | Acceptance::Observed if busy => {
                Acceptance::Revoked
            }
            Acceptance::Pending if busy && !report_fresh => Acceptance::Revoked,
            Acceptance::Pending if !busy && live && report_fresh => Acceptance::Confirmed,
            Acceptance::Pending if !busy && live => Acceptance::Settled,
            other => other,
        };
    }

    pub(crate) fn confirmed_end(&self) -> bool {
        matches!(
            self.acceptance,
            Acceptance::Confirmed | Acceptance::Observed
        )
    }

    pub(crate) fn settled(&self) -> bool {
        self.acceptance == Acceptance::Settled || self.confirmed_end()
    }
}

/// What an agent record keeps of its conversation for `thread.*` and `context.*`: in memory
/// only and owned by the record, so it moves with a rename and ends with the occupant.
#[derive(Default)]
pub(crate) struct Conversation {
    pub(crate) thread: Vec<serde_json::Value>,
    pub(crate) context: Option<ContextUsage>,
}

/// The context window use an adapter last reported (`context.report`). It carries no agent name:
/// `context.get` names the record's holder at the time of the read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContextUsage {
    pub(crate) used: u64,
    pub(crate) limit: u64,
    pub(crate) at_ms: u64,
}

pub struct Agent {
    pub(crate) run: crate::agents::runs::Identity,
    pub name: String,
    pub kind: String,
    pub pane: Option<String>,
    pub session: String,
    /// Started with neither a placement nor a workspace, and no pane of the layout taken away
    /// since: as in 1.0.0 it has no pane to close, so closing it asks nothing on that account.
    pub(crate) unplaced_start: bool,
    /// Foreground group that discovery matched; explicit starts have no process-name binding.
    pub(crate) discovered_pgid: Option<i32>,
    pub parent: Option<String>,
    pub role: Option<String>,
    pub lifetime: Lifetime,
    pub report: Option<Report>,
    /// Pending approval safety survives report freshness and unrelated report replacement.
    pub(crate) approval_guard: Option<ApprovalGuard>,
    pub(crate) submission_generation: u64,
    /// The submission generation `report` was recorded in: a report of the same state in a later
    /// turn is a new outcome.
    pub(crate) report_generation: u64,
    pub(crate) submission_report: Option<Report>,
    /// Highest accepted agent.report sequence for this generation.
    pub(crate) submission_seq: u64,
    /// A turn started outside managed input after a correlated terminal report.
    pub(crate) awaiting_reported_idle: bool,
    pub(crate) reported_work: Option<ReportedWork>,
    /// Shared by the observed fallback and correlated report intake for this generation.
    pub(crate) completion_emitted: bool,
    /// What the current submission has shown: shared work evidence and the acceptance of its
    /// stamped end. Replaced with every submission or reported turn.
    pub(crate) turn_record: TurnRecord,
    /// This record's conversation for `thread.*` and `context.*`.
    pub(crate) conversation: Conversation,
    /// The provider's own conversation id, if the agent or its hook reported it.
    /// Binding selected by control, eligible for recovery and handoff.
    pub provider_session: Option<String>,
    /// Live pane observation only. Never copied to a durable run or restored.
    pub(crate) observed_provider_session: Option<String>,
    /// The transcript file this occupant's own hook named, private to Core: never serialized,
    /// logged or shown. See `agents::transcript`.
    pub transcript: Option<TranscriptRef>,
    pub created: Instant,
    pub state_since: Instant,
    /// When the state began, on the wall clock (the monotonic clock stops while the Mac sleeps).
    pub state_since_ms: u64,
    /// First recognized idle frame while the prompt settles after observed work.
    pub(crate) observed_work_ended: Option<Instant>,
    pub last_state: State,
    pub last_display_state: State,
    /// The wait kind last announced with `last_state`, and since when.
    pub last_wait: Option<WaitKind>,
    pub wait_since: Instant,
}

/// The pane id an agent's view names: the one in the layout, else the id held for an agent
/// that is not in it (`held_pane`). Read this, not `pane`, wherever the agent is the subject.
pub(crate) fn view_pane(view: &serde_json::Value) -> Option<&str> {
    view["pane"].as_str().or_else(|| view["held_pane"].as_str())
}

pub fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && n.len() <= 32
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-')
}

// Unique across agent records, including successive occupants of the same session.
static SUBMISSION_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn next_submission_generation() -> Option<u64> {
    use std::sync::atomic::Ordering::Relaxed;
    SUBMISSION_GENERATION
        .try_update(Relaxed, Relaxed, |n| n.checked_add(1))
        .ok()
        .map(|n| n + 1)
}

/// Raise this process's generation source past a live-handoff receipt. The generation on the
/// restored agent remains unchanged so its current submission identity is still exact.
pub(crate) fn observe_submission_generation(high_water: u64) -> Result<(), ()> {
    use std::sync::atomic::Ordering::Relaxed;
    if high_water == u64::MAX {
        return Err(());
    }
    SUBMISSION_GENERATION.fetch_max(high_water, Relaxed);
    Ok(())
}

#[cfg(test)]
pub(crate) fn submission_generation_high_water() -> u64 {
    use std::sync::atomic::Ordering::Relaxed;
    SUBMISSION_GENERATION.load(Relaxed)
}

impl Agent {
    pub(crate) fn transcript_session(&self) -> Option<&str> {
        self.provider_session
            .as_deref()
            .or(self.observed_provider_session.as_deref())
    }

    pub(crate) fn bind_control_session(&mut self, provider_session: String) {
        if self.transcript_session() != Some(&provider_session) {
            self.transcript = None;
            self.observed_provider_session = None;
        }
        self.provider_session = Some(provider_session);
    }

    pub(crate) fn retain_ambiguous_approval(&mut self) {
        if self.approval_guard.is_some_and(|guard| guard.ambiguous) {
            return;
        }
        self.approval_guard = Some(ApprovalGuard {
            report_id: next_report_id(),
            at: Instant::now(),
            screen_gen: 0,
            screen: None,
            generation: self.submission_generation,
            recognized: false,
            ambiguous: true,
            answer: None,
            cancel_baseline: None,
        });
    }

    /// Store an accepted report for lifecycle projection.
    pub(crate) fn record_report(
        &mut self,
        mut report: Report,
        correlated: bool,
        unstamped: bool,
        work: Option<ReportedWork>,
        approval_screen: Option<u64>,
    ) {
        self.turn_record.composer_idle = Default::default();
        // The same state again, in the same turn (a hook that fires twice, or a report re-sent to
        // stay fresh), is not a new outcome: it keeps the id, so a cleared outcome stays cleared.
        let new_turn = (unstamped && self.starts_reported_turn(report.state))
            || self.report_generation != self.submission_generation;
        let prev = [self.report.as_ref(), self.submission_report.as_ref()][usize::from(correlated)];
        if let Some(prev) = prev.filter(|p| p.state == report.state && !new_turn) {
            report.id = prev.id;
        }
        if report.state == State::Blocked
            && report
                .wait
                .as_ref()
                .is_some_and(|wait| wait.kind == WaitKind::Approval)
            && !self.approval_guard.is_some_and(|guard| guard.ambiguous)
        {
            self.approval_guard = Some(ApprovalGuard {
                report_id: report.id,
                at: report.at,
                screen_gen: report.screen_gen,
                screen: approval_screen,
                generation: self.submission_generation,
                recognized: false,
                ambiguous: false,
                answer: None,
                cancel_baseline: None,
            });
        }
        if report.state == State::Working {
            self.reported_work = work;
        } else if correlated && matches!(report.state, State::Idle | State::Done | State::Failed) {
            self.reported_work = None;
        }
        if correlated {
            self.awaiting_reported_idle &= report.state != State::Idle;
            self.submission_seq = self.submission_seq.max(report.seq);
            self.turn_record.note_stamped(report.state);
            self.submission_report = Some(report.clone());
        } else if unstamped && self.starts_reported_turn(report.state) {
            self.awaiting_reported_idle = true;
            if let Some(generation) = next_submission_generation() {
                self.submission_generation = generation;
                self.submission_seq = 0;
                self.completion_emitted = false;
            }
            self.turn_record = TurnRecord::default();
            self.submission_report = None;
        }
        self.report = Some(report);
        self.report_generation = self.submission_generation;
    }

    /// Record work a live sample showed against `work`, the barrier that sample read, with the
    /// output instant of that screen. Every reader goes through here, so the completion event
    /// and the prompt waiter see the same evidence.
    pub(crate) fn note_fresh_work(&mut self, work: ReportedWork, output_at: Instant) {
        if self.reported_work == Some(work) {
            self.reported_work = Some(work.with_work_seen(output_at));
            self.turn_record.activity = true;
        }
    }

    pub(crate) fn starts_reported_turn(&self, state: State) -> bool {
        state == State::Working
            && self.approval_guard.is_none()
            && self.submission_report.as_ref().is_some_and(|report| {
                matches!(report.state, State::Idle | State::Done | State::Failed)
            })
    }

    pub(crate) fn matches_submission(&self, submission: &Submission) -> bool {
        submission.session == self.session
            && submission.generation != 0
            && submission.generation == self.submission_generation
    }
}

#[cfg(test)]
mod tests;
