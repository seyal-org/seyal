//! How the service hands a notification to the short-lived helper that talks to macOS, and how it
//! learns what happened. The service never touches UserNotifications itself: the click callback
//! needs a running main loop, and the service's main thread serves shells.
//!
//! The hand-over is a private folder (`notify/` in the state directory, mode 0700, files 0600),
//! not a socket and not a command line:
//! - `inbox/<ms>-<pid>-<n>.json`: a job, written as `.tmp` and renamed, so it is whole or absent.
//! - `result/<id>`: `ok`, `denied` or `error`, written by the helper.
//! - `cancel/<id>`: the service gave up on a job the helper had already taken.
//! - `helper.lock`: held (flock) by the one helper that is running.
//!
//! Job files carry ids and the notice text; ids are checked again when they come back.

// Only the macOS service builds a spool; the folder format is plain data and is tested everywhere.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Center, Fallback, click, plan::Note};

/// The whole command line of the helper. The window's argument check must accept exactly this.
pub(crate) const HELPER_ARGS: [&str; 1] = ["--notify"];

/// The environment that decides which state folder, socket and home a service uses. It is handed
/// to the helper with `open --env`, because Launch Services does not pass it on.
pub(crate) const HELPER_ENV: [&str; 6] = [
    "HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "SEYAL_STATE_DIR",
    "SEYAL_SOCKET",
    "SEYAL_CONFIG",
];

/// How long the service waits for the helper's answer to a post.
pub(crate) const RESULT_WAIT: Duration = Duration::from_secs(8);
/// After a "no" from macOS the helper is not started again for this long.
const DENIED_FOR: Duration = Duration::from_secs(600);
/// The helper is not started more often than this.
const KICK_EVERY: Duration = Duration::from_secs(3);
/// A job nobody took for this long is stale and dropped while the service runs.
const STALE: Duration = Duration::from_secs(60);
/// The longest pause between helper starts after starts that did not take the jobs.
const KICK_MAX: Duration = Duration::from_secs(300);
/// Answers and cancel markers older than this are swept at start; younger ones may belong to
/// another running session.
const OLD: Duration = Duration::from_secs(3600);

/// Starts the helper through Launch Services. A plain spawn would not register it as an app.
pub(crate) trait Launch: Send + Sync {
    fn start(&self);
}

/// The folder of one state directory.
#[derive(Clone)]
pub(crate) struct Dirs {
    root: PathBuf,
}

impl Dirs {
    pub(crate) fn new(root: PathBuf) -> io::Result<Self> {
        for sub in ["", "inbox", "result", "cancel"] {
            let dir = root.join(sub);
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)?;
        }
        Ok(Self { root })
    }

    pub(crate) fn inbox(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub(crate) fn lock(&self) -> PathBuf {
        self.root.join("helper.lock")
    }

    fn file(&self, kind: &str, id: &str) -> PathBuf {
        self.root.join(kind).join(id)
    }

    /// Writes `job` whole or not at all; returns its id.
    pub(crate) fn submit(&self, job: &Value, id: &str) -> io::Result<()> {
        let tmp = self.inbox().join(format!("{id}.tmp"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(job.to_string().as_bytes())?;
        drop(file);
        fs::rename(&tmp, self.inbox().join(format!("{id}.json")))
    }

    /// The jobs waiting, oldest first.
    pub(crate) fn waiting(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.inbox())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".json").map(str::to_owned))
            .collect();
        names.sort();
        names
    }

    /// Takes a job: whoever renames it owns it. None when another took it or it is not there.
    pub(crate) fn claim(&self, id: &str) -> Option<Value> {
        let from = self.inbox().join(format!("{id}.json"));
        let taken = self.inbox().join(format!("{id}.taken"));
        fs::rename(&from, &taken).ok()?;
        let job = fs::read(&taken)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let _ = fs::remove_file(&taken);
        job
    }

    /// The service takes its own job back. True when the helper had not taken it yet.
    pub(crate) fn retract(&self, id: &str) -> bool {
        fs::remove_file(self.inbox().join(format!("{id}.json"))).is_ok()
    }

    pub(crate) fn answer(&self, id: &str, text: &str) {
        let _ = fs::write(self.file("result", id), text);
    }

    pub(crate) fn answered(&self, id: &str) -> Option<String> {
        fs::read_to_string(self.file("result", id))
            .ok()
            .map(|t| t.trim().to_owned())
    }

    pub(crate) fn cancel(&self, id: &str) {
        let _ = fs::write(self.file("cancel", id), "");
    }

    pub(crate) fn cancelled(&self, id: &str) -> bool {
        self.file("cancel", id).exists()
    }

    /// Forgets the traces of a finished job.
    pub(crate) fn tidy(&self, id: &str) {
        let _ = fs::remove_file(self.file("result", id));
        let _ = fs::remove_file(self.file("cancel", id));
    }

    /// Whether a helper holds the lock right now.
    pub(crate) fn helper_running(&self) -> bool {
        let Ok(file) = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.lock())
        else {
            return false;
        };
        match file.try_lock() {
            Ok(()) => false,
            Err(fs::TryLockError::WouldBlock) => true,
            Err(_) => false,
        }
    }

    /// At start: drops what is old. Younger answers and markers may be another session's.
    fn sweep(&self) {
        for (dir, limit) in [("inbox", STALE), ("result", OLD), ("cancel", OLD)] {
            self.drop_older(dir, limit);
        }
    }

    /// Removes the files of `dir` older than `limit`.
    fn drop_older(&self, dir: &str, limit: Duration) {
        for entry in fs::read_dir(self.root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|e| e > limit);
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Drops jobs nobody took in time (an app that moved, a helper that cannot run).
    pub(crate) fn drop_stale(&self) {
        self.drop_older("inbox", STALE);
    }
}

/// The job that shows `note` under the notice `id`.
pub(crate) fn post_job(notice: &str, note: &Note, quiet: bool, boot: u64) -> Value {
    json!({
        "op": "post", "notice": notice, "title": note.title, "body": note.body,
        "sound": note.sound, "quiet": quiet, "question": note.question,
        // Ids only: the helper turns this into the payload of the click.
        "ids": click::encode(&note.target), "boot": boot,
    })
}

/// The service's side: a `Center` that hands jobs to the helper.
struct Inner {
    dirs: Dirs,
    launcher: Arc<dyn Launch>,
    /// The service session's name, "default" for the unnamed one.
    session: String,
    boot: u64,
    count: AtomicU64,
    denied_until: Mutex<Option<Instant>>,
    /// When the helper was last started, and how many starts in a row found the jobs still waiting.
    kicks: Mutex<(Option<Instant>, u32)>,
    wait: Duration,
}

impl Inner {
    fn new(
        dirs: Dirs,
        launcher: Arc<dyn Launch>,
        session: Option<&str>,
        boot: u64,
        wait: Duration,
    ) -> Arc<Self> {
        dirs.sweep();
        let spool = Arc::new(Self {
            dirs,
            launcher,
            session: session.unwrap_or("default").to_owned(),
            boot,
            count: AtomicU64::new(0),
            denied_until: Mutex::new(None),
            kicks: Mutex::new((None, 0)),
            wait,
        });
        // A service that went away left its notices on screen: clear them, when it posted any.
        let marker = spool.marker();
        if marker.exists() {
            let _ = fs::remove_file(&marker);
            let prefix = format!("{}.", spool.prefix());
            spool.send(&json!({"op": "clear", "prefix": prefix}));
        }
        spool
    }

    /// `seyal.<session>`: the start of every notice id of this service.
    fn prefix(&self) -> String {
        format!("seyal.{}", self.session)
    }

    fn marker(&self) -> PathBuf {
        self.dirs.root.join(format!("posted-{}", self.session))
    }

    /// The id of the one notice that counts the open questions.
    fn next_id(&self) -> String {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        format!(
            "{ms:013}-{}-{:06}",
            std::process::id(),
            self.count.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn send(&self, job: &Value) -> Option<String> {
        let id = self.next_id();
        self.dirs.submit(job, &id).ok()?;
        self.kick();
        Some(id)
    }

    /// Starts the helper when jobs wait and none runs. Also called by the Hub's loop, which
    /// covers a helper that was just about to exit.
    fn kick(&self) {
        self.dirs.drop_stale();
        let mut kicks = self.kicks.lock().unwrap_or_else(|e| e.into_inner());
        if self.dirs.waiting().is_empty() || self.dirs.helper_running() {
            kicks.1 = 0; // it is working, or nothing waits: the next wait starts fresh
            return;
        }
        // Each start that leaves the jobs waiting doubles the pause, up to KICK_MAX.
        let pause = (KICK_EVERY * 2u32.saturating_pow(kicks.1)).min(KICK_MAX);
        if kicks.0.is_some_and(|at| at.elapsed() < pause) {
            return;
        }
        *kicks = (Some(Instant::now()), kicks.1.saturating_add(1));
        drop(kicks);
        self.launcher.start();
    }

    fn denied(&self) -> bool {
        let mut until = self.denied_until.lock().unwrap_or_else(|e| e.into_inner());
        match *until {
            Some(at) if at > Instant::now() => true,
            Some(_) => {
                *until = None;
                false
            }
            None => false,
        }
    }

    /// Waits for the helper's answer to job `id`. Some(true): shown. Some(false): it said no.
    /// None: nothing came in time, and the job is withdrawn so it cannot be shown later.
    fn outcome(&self, id: &str) -> Option<bool> {
        let end = Instant::now() + self.wait;
        while Instant::now() < end {
            if let Some(text) = self.dirs.answered(id) {
                self.dirs.tidy(id);
                if text == "denied" {
                    *self.denied_until.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(Instant::now() + DENIED_FOR);
                }
                return Some(text == "ok");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // Not taken: take it back and nothing is ever shown. Taken: tell the helper to drop it.
        if !self.dirs.retract(id) {
            self.dirs.cancel(id);
        }
        // An answer that arrived just now wins, so a shown notice never gets a second copy. The
        // cancel marker stays for the helper to see and remove (or a later sweep).
        let late = self.dirs.answered(id);
        let _ = fs::remove_file(self.dirs.file("result", id));
        late.map(|t| t == "ok")
    }
}

/// The service's side: a `Center` that hands jobs to the helper.
pub(crate) struct Spool(Arc<Inner>);

impl Spool {
    pub(crate) fn new(
        dirs: Dirs,
        launcher: Arc<dyn Launch>,
        session: Option<&str>,
        boot: u64,
    ) -> Self {
        Self(Inner::new(dirs, launcher, session, boot, RESULT_WAIT))
    }
}

impl Center for Spool {
    fn post(&self, id: &str, note: &Note, quiet: bool, fallback: Fallback) {
        let inner = &self.0;
        if inner.denied() {
            fallback();
            return;
        }
        let job = post_job(id, note, quiet, inner.boot);
        let Some(job_id) = inner.send(&job) else {
            fallback();
            return;
        };
        let inner = inner.clone();
        std::thread::spawn(move || {
            if inner.outcome(&job_id) == Some(true) {
                let _ = fs::write(inner.marker(), "");
            } else {
                fallback();
            }
        });
    }

    fn withdraw(&self, id: &str) {
        if !self.0.denied() {
            self.0.send(&json!({"op": "withdraw", "notice": id}));
        }
    }

    fn questions_id(&self) -> String {
        format!("{}.questions", self.0.prefix())
    }

    fn news_id(&self, n: u64) -> String {
        format!("{}.news.{}.{n}", self.0.prefix(), self.0.boot)
    }

    fn tick(&self) {
        self.0.kick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, sync::atomic::AtomicBool};

    #[derive(Default)]
    struct Starts(AtomicU64);

    impl Launch for Starts {
        fn start(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn rig(tag: &str, wait_ms: u64) -> (Spool, Dirs, Arc<Starts>, Arc<Mutex<Vec<String>>>) {
        let root = crate::test_support::unique_dir(tag).join("notify");
        let dirs = Dirs::new(root).unwrap();
        let starts = Arc::new(Starts::default());
        let inner = Inner::new(
            dirs.clone(),
            starts.clone(),
            Some("work"),
            7,
            Duration::from_millis(wait_ms),
        );
        (Spool(inner), dirs, starts, Arc::default())
    }

    fn note() -> Note {
        let alert = json!({"kind": "request", "agent": "a1", "request": "r1",
            "title": "Needs your decision", "line": "x", "target": {"session": "s1", "pane": "p1"}});
        super::super::plan::news(&alert, "shop", true)
    }

    /// Posts and reports whether the fallback ran, after the wait.
    fn post(spool: &Spool, log: &Arc<Mutex<Vec<String>>>, id: &str, wait_ms: u64) -> usize {
        let l = log.clone();
        spool.post(
            id,
            &note(),
            false,
            Box::new(move || l.lock().unwrap().push("old".into())),
        );
        std::thread::sleep(Duration::from_millis(wait_ms));
        log.lock().unwrap().len()
    }

    /// A helper that takes the next job and answers it.
    fn helper_answers(dirs: &Dirs, said: &'static str) -> std::thread::JoinHandle<Option<Value>> {
        let dirs = dirs.clone();
        std::thread::spawn(move || {
            for _ in 0..100 {
                if let Some(id) = dirs.waiting().first().cloned() {
                    let job = dirs.claim(&id);
                    dirs.answer(&id, said);
                    return job;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        })
    }

    #[test]
    fn a_shown_notice_never_also_goes_the_old_way() {
        let (spool, dirs, starts, log) = rig("handoff-ok", 1500);
        let helper = helper_answers(&dirs, "ok");
        assert_eq!(post(&spool, &log, "seyal.work.questions", 300), 0);
        let job = helper.join().unwrap().unwrap();
        assert_eq!(job["notice"], "seyal.work.questions");
        assert_eq!(starts.0.load(Ordering::SeqCst), 1, "the helper was started");
        // Ids only in the payload; the words are text the helper shows.
        let ids = job["ids"].as_str().unwrap();
        assert_eq!(ids, "agent=a1;request=r1;sid=s1;pane=p1", "{ids}");
    }

    #[test]
    fn a_no_from_macos_goes_the_old_way_once_and_stops_starting_the_helper() {
        let (spool, dirs, starts, log) = rig("handoff-no", 1500);
        let helper = helper_answers(&dirs, "denied");
        assert_eq!(post(&spool, &log, "a", 400), 1, "the old path ran once");
        helper.join().unwrap();
        // Remembered: the next post is the old path at once, no job and no helper start.
        assert_eq!(post(&spool, &log, "b", 50), 2);
        assert!(dirs.waiting().is_empty());
        assert_eq!(starts.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_helper_that_never_comes_leaves_no_job_behind_and_the_old_path_runs_once() {
        let (spool, dirs, _, log) = rig("handoff-gone", 200);
        assert_eq!(post(&spool, &log, "a", 600), 1);
        assert!(dirs.waiting().is_empty(), "the job was taken back");
    }

    #[test]
    fn a_helper_that_took_the_job_and_hung_is_told_to_drop_it() {
        let (spool, dirs, _, log) = rig("handoff-hung", 200);
        let taken = Arc::new(AtomicBool::new(false));
        let (d, t) = (dirs.clone(), taken.clone());
        let helper = std::thread::spawn(move || {
            for _ in 0..100 {
                if let Some(id) = d.waiting().first().cloned() {
                    d.claim(&id);
                    t.store(true, Ordering::SeqCst);
                    return id;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            String::new()
        });
        assert_eq!(post(&spool, &log, "a", 600), 1, "old path once");
        let id = helper.join().unwrap();
        assert!(taken.load(Ordering::SeqCst));
        // The marker stays for the helper to see before it adds, so the notice is not doubled.
        assert!(!id.is_empty());
        assert!(dirs.cancelled(&id), "the cancel marker must still be there");
    }

    #[test]
    fn the_helper_is_started_only_when_none_runs_and_again_when_it_left_too_early() {
        let (spool, dirs, starts, _) = rig("handoff-kick", 100);
        spool.withdraw("n1");
        assert_eq!(starts.0.load(Ordering::SeqCst), 1);
        // A helper holds the lock: no second start, whatever is waiting.
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dirs.lock())
            .unwrap();
        lock.try_lock().unwrap();
        assert!(dirs.helper_running());
        spool.withdraw("n2");
        std::thread::sleep(Duration::from_millis(10));
        spool.tick();
        assert_eq!(starts.0.load(Ordering::SeqCst), 1);
        // It exits with a job still waiting: the next tick starts one (after the pause).
        drop(lock);
        assert!(!dirs.helper_running());
        spool.0.kicks.lock().unwrap().0 = Some(Instant::now() - Duration::from_secs(10));
        spool.tick();
        assert_eq!(starts.0.load(Ordering::SeqCst), 2);
        // Notices in a row are separate jobs, oldest first.
        assert_eq!(dirs.waiting().len(), 2);
    }

    #[test]
    fn a_new_service_clears_what_the_old_one_left_on_screen_and_ids_do_not_repeat() {
        let (spool, dirs, _, _) = rig("handoff-boot", 100);
        assert_eq!(spool.news_id(0), "seyal.work.news.7.0");
        assert_eq!(spool.questions_id(), "seyal.work.questions");
        fs::write(spool.0.marker(), "").unwrap();
        let (mut files, _) = (dirs.waiting(), ());
        files.clear();
        let again = Inner::new(
            dirs.clone(),
            Arc::new(Starts::default()),
            Some("work"),
            8,
            Duration::ZERO,
        );
        let job = dirs.claim(&dirs.waiting()[0]).unwrap();
        assert_eq!(job["op"], "clear");
        assert_eq!(job["prefix"], "seyal.work.");
        assert!(!again.marker().exists());
        assert_eq!(Spool(again).news_id(0), "seyal.work.news.8.0");
    }

    #[test]
    fn a_job_nobody_takes_is_dropped_and_the_starts_back_off() {
        let (spool, dirs, starts, _) = rig("handoff-backoff", 100);
        spool.withdraw("n1");
        assert_eq!(starts.0.load(Ordering::SeqCst), 1);
        // Each later tick is silent until the doubled pause has passed.
        let back = |secs: u64| {
            spool.0.kicks.lock().unwrap().0 = Some(Instant::now() - Duration::from_secs(secs));
            spool.tick();
            starts.0.load(Ordering::SeqCst)
        };
        assert_eq!(back(2), 1, "the pause is 6 s after one start");
        assert_eq!(back(7), 2);
        assert_eq!(back(7), 2, "12 s after two");
        assert_eq!(back(13), 3);
        assert_eq!(back(13), 3, "24 s after three");
        // An old job is dropped and with nothing waiting no helper is started.
        let old = dirs.inbox().join(format!("{}.json", dirs.waiting()[0]));
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(600);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        assert_eq!(back(1000), 3);
        assert!(dirs.waiting().is_empty());
    }

    #[test]
    fn a_sweep_leaves_the_young_files_of_another_running_session() {
        let (_, dirs, _, _) = rig("handoff-sweep", 100);
        dirs.answer("other-session-job", "ok");
        dirs.cancel("other-session-job");
        dirs.sweep();
        assert!(dirs.answered("other-session-job").is_some());
        assert!(dirs.cancelled("other-session-job"));
    }

    #[test]
    fn the_folder_and_its_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let (spool, dirs, _, _) = rig("handoff-private", 100);
        spool.withdraw("n");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dirs.inbox()), 0o700);
        let job = dirs.inbox().join(format!("{}.json", dirs.waiting()[0]));
        assert_eq!(mode(&job), 0o600);
    }
}
