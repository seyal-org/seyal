//! Follows terminal screens held by a service (`screen.sync`) for a client that renders them.
//!
//! One thread keeps a long poll open for the wanted sessions and applies each frame to a mirror;
//! readers take the latest `Arc<Screen>` without blocking the poll. A lost connection is retried
//! from the held generations, so a restarted service costs one full frame per session.

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde_json::{Value, json};
use seyal_protocol::{
    screen::{Image, Screen},
    screen_sync::{ApplyError, Mirror, VERSION, fetch_image},
};

use crate::{Client, ClientError, lru::SizedLru};

type Result<T, E = ClientError> = std::result::Result<T, E>;

/// Where an image's pixels stand for a reader.
pub enum ImageFetch {
    Ready(Arc<Image>),
    /// Being fetched; the follower's `wake` runs when it lands.
    Pending,
    /// Refused or unreachable; not asked for again until the placement changes.
    Failed,
}

/// What a client keeps of image pixels fetched from a service (RGBA bytes).
pub const IMAGE_CACHE_BYTES: usize = 128 << 20;

type ImageKey = (String, u32);

/// Fetched images by (session, id), and the fetches under way.
struct Images {
    cache: SizedLru<ImageKey, Arc<Image>>,
    inflight: HashSet<ImageKey>,
    /// Fetches that failed, by the generation asked for.
    failed: HashSet<(ImageKey, u64)>,
    fetcher: Option<mpsc::Sender<(ImageKey, u64)>>,
}

type Connect = Box<dyn Fn() -> Result<Client, ClientError> + Send + Sync>;

/// Lock order: `wanted`, then `epoch`, `mirrors`, `images` or `added`. A reply is applied while
/// `wanted` is held, so nothing lands for a session that `follow` has just dropped.
struct Shared {
    mirrors: Mutex<HashMap<String, Mirror>>,
    epoch: Mutex<Option<u64>>,
    wanted: Mutex<Vec<String>>,
    images: Mutex<Images>,
    /// Sessions just added that wait for their first fetch (never more than are wanted).
    added: Mutex<Vec<String>>,
    arrived: Condvar,
    changed: Condvar,
    stop: AtomicBool,
    connected: AtomicBool,
    restarts: AtomicU64,
    wake: Box<dyn Fn() + Send + Sync>,
    connect: Connect,
}

pub struct ScreenFollower {
    shared: Arc<Shared>,
}

/// What a reader gets: the screen, its generation, and whether the program has exited.
pub struct Held {
    pub screen: Arc<Screen>,
    pub generation: u64,
    pub exited: bool,
}

impl ScreenFollower {
    pub fn start(
        connect: impl Fn() -> Result<Client, ClientError> + Send + Sync + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> ScreenFollower {
        let shared = Arc::new(Shared {
            mirrors: Mutex::default(),
            epoch: Mutex::new(None),
            wanted: Mutex::default(),
            added: Mutex::default(),
            arrived: Condvar::new(),
            images: Mutex::new(Images {
                cache: SizedLru::new(IMAGE_CACHE_BYTES),
                inflight: HashSet::new(),
                failed: HashSet::new(),
                fetcher: None,
            }),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            restarts: AtomicU64::new(0),
            wake: Box::new(wake),
            connect: Box::new(connect),
        });
        let worker = Arc::clone(&shared);
        // Without the worker the follower never connects; it reports no frames, like an
        // unreachable daemon, instead of taking the client down.
        if let Err(e) = std::thread::Builder::new()
            .name("screen-follow".into())
            .spawn(move || run(&worker))
        {
            eprintln!("seyal: cannot start the screen follower: {e}");
        }
        // Without this one a new session only waits for the poll in flight.
        let worker = Arc::clone(&shared);
        if let Err(e) = std::thread::Builder::new()
            .name("screen-prefetch".into())
            .spawn(move || prefetch(&worker))
        {
            eprintln!("seyal: cannot start the screen prefetch: {e}");
        }
        ScreenFollower { shared }
    }

    /// The sessions to keep current; others are forgotten. Sessions new to the set are fetched
    /// at once, so a new pane does not wait for the poll in flight. Never touches the network:
    /// this runs on the window thread.
    pub fn follow(&self, sessions: Vec<String>) {
        let mut wanted = self.shared.wanted.locked();
        if *wanted == sessions {
            return;
        }
        {
            let mut added = self.shared.added.locked();
            added.retain(|s| sessions.contains(s));
            for session in &sessions {
                if !wanted.contains(session) && !added.contains(session) {
                    added.push(session.clone());
                }
            }
        }
        self.shared
            .mirrors
            .locked()
            .retain(|id, _| sessions.contains(id));
        self.shared
            .images
            .locked()
            .cache
            .retain(|(s, _)| sessions.contains(s));
        *wanted = sessions;
        self.shared.changed.notify_all();
        self.shared.arrived.notify_all();
    }

    pub fn held(&self, session: &str) -> Option<Held> {
        let m = self.shared.mirrors.locked();
        m.get(session).map(|m| Held {
            screen: Arc::clone(&m.screen),
            generation: m.generation,
            exited: m.exited,
        })
    }

    /// The pixels of image `id` of `session` at `generation` or newer, if fetched. A miss starts
    /// one fetch in the background (`wake` runs when it lands) and answers None for now.
    pub fn image(&self, session: &str, id: u32, generation: u64) -> ImageFetch {
        let key = (session.to_owned(), id);
        let mut images = self.shared.images.locked();
        if let Some(image) = images.cache.get(&key)
            && image.generation >= generation
        {
            return ImageFetch::Ready(Arc::clone(image));
        }
        if images.failed.contains(&(key.clone(), generation)) {
            return ImageFetch::Failed;
        }
        if !images.inflight.insert(key.clone()) {
            return ImageFetch::Pending;
        }
        if images.fetcher.is_none() {
            let (tx, rx) = mpsc::channel();
            let worker = Arc::clone(&self.shared);
            let spawned = std::thread::Builder::new()
                .name("image-fetch".into())
                .spawn(move || fetch_images(&worker, &rx));
            if spawned.is_err() {
                images.inflight.remove(&key);
                return ImageFetch::Failed;
            }
            images.fetcher = Some(tx);
        }
        if images
            .fetcher
            .as_ref()
            .is_some_and(|f| f.send((key.clone(), generation)).is_err())
        {
            images.fetcher = None;
            images.inflight.remove(&key);
            return ImageFetch::Failed;
        }
        ImageFetch::Pending
    }

    /// Whether `session` is in the followed set (its first frame may still be on its way).
    pub fn follows(&self, session: &str) -> bool {
        self.shared.wanted.locked().iter().any(|s| s == session)
    }

    pub fn generation(&self, session: &str) -> Option<u64> {
        self.shared
            .mirrors
            .locked()
            .get(session)
            .map(|m| m.generation)
    }

    /// How many service runs this follower has seen; a change means every terminal it showed
    /// may be a different (restored) one.
    pub fn restarts(&self) -> u64 {
        self.shared.restarts.load(Ordering::Relaxed)
    }

    pub fn connected(&self) -> bool {
        self.shared.connected.load(Ordering::Relaxed)
    }
}

impl Drop for ScreenFollower {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changed.notify_all();
        self.shared.arrived.notify_all();
    }
}

fn run(shared: &Shared) {
    let mut client: Option<Client> = None;
    let mut backoff = Duration::from_millis(100);
    // Sessions the last poll reported as not there.
    let mut gone: Vec<String> = Vec::new();
    while !shared.stop.load(Ordering::Relaxed) {
        let wanted = {
            let mut w = shared.wanted.locked();
            while w.is_empty() && !shared.stop.load(Ordering::Relaxed) {
                w = shared
                    .changed
                    .wait_timeout(w, Duration::from_secs(1))
                    .unwrap_or_else(crate::sync::recover)
                    .0;
            }
            w.clone()
        };
        if wanted.is_empty() {
            continue;
        }
        if client.is_none() {
            client = (shared.connect)().ok();
        }
        let Some(c) = client.as_mut() else {
            set_connected(shared, false);
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(2));
            continue;
        };
        // A session that is not there answers at once. It sits out one poll, so the service can
        // hold that one open for the others and their output is never delayed.
        let asked: Vec<String> = wanted
            .iter()
            .filter(|s| !gone.contains(s))
            .cloned()
            .collect();
        if asked.is_empty() {
            gone.clear();
            pause(shared, &wanted, Duration::from_millis(100));
            continue;
        }
        match poll(shared, c, &asked, POLL_WAIT_MS) {
            Ok(polled) => {
                set_connected(shared, true);
                backoff = Duration::from_millis(100);
                gone = polled.gone;
                match polled.idle {
                    // A refusal (for example a restricted connection): do not spin on it.
                    Some(Idle::Refused) => pause(shared, &wanted, Duration::from_millis(500)),
                    // Nothing to show and the wait was not served: a service that is stopping.
                    Some(Idle::Early) => pause(shared, &wanted, Duration::from_millis(100)),
                    None => {}
                }
            }
            Err(_) => {
                client = None;
                set_connected(shared, false);
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(2));
            }
        }
    }
}

/// Waits up to `limit`, ending at once when the followed set is no longer `seen`.
fn pause(shared: &Shared, seen: &[String], limit: Duration) {
    let _wanted = shared
        .changed
        .wait_timeout_while(shared.wanted.locked(), limit, |w| {
            *w == seen && !shared.stop.load(Ordering::Relaxed)
        });
}

/// Fetches the first frame of sessions just added, one request for all that are waiting, on a
/// connection of its own. A failure is left to the main poll.
fn prefetch(shared: &Shared) {
    let mut client: Option<Client> = None;
    while !shared.stop.load(Ordering::Relaxed) {
        let sessions = {
            let mut added = shared.added.locked();
            while added.is_empty() && !shared.stop.load(Ordering::Relaxed) {
                added = shared
                    .arrived
                    .wait_timeout(added, Duration::from_secs(1))
                    .unwrap_or_else(crate::sync::recover)
                    .0;
            }
            std::mem::take(&mut *added)
        };
        if sessions.is_empty() {
            continue;
        }
        // A kept connection may have died while idle: one more try on a fresh one.
        for _ in 0..2 {
            let reused = client.is_some();
            if client.is_none() {
                client = (shared.connect)().ok();
            }
            let Some(c) = client.as_mut() else { break };
            if poll(shared, c, &sessions, 0).is_ok() {
                break;
            }
            client = None;
            if !reused {
                break;
            }
        }
    }
}

/// Fetches the images asked for, one at a time, on a connection of its own; ends with the
/// follower.
fn fetch_images(shared: &Shared, wanted: &mpsc::Receiver<(ImageKey, u64)>) {
    let mut client: Option<Client> = None;
    loop {
        let (key, generation) = match wanted.recv_timeout(Duration::from_secs(1)) {
            Ok(w) => w,
            Err(mpsc::RecvTimeoutError::Timeout) if !shared.stop.load(Ordering::Relaxed) => {
                continue;
            }
            Err(_) => break,
        };
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if !shared.wanted.locked().contains(&key.0) {
            shared.images.locked().inflight.remove(&key);
            continue;
        }
        if client.is_none() {
            client = (shared.connect)().ok();
        }
        // Chunked: no frame passes the screen budget however large the image is.
        let mut link_failed = false;
        let image = client.as_mut().and_then(|c| {
            fetch_image(
                &mut |p| match c.call_checked("screen.image", p) {
                    Ok(Ok(v)) => Ok(v),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => {
                        link_failed = true;
                        Err(e.to_string())
                    }
                },
                &key.0,
                key.1,
            )
            .ok()
        });
        if link_failed || client.is_none() {
            client = None;
        }
        // Held until the answer is stored or dropped, as for screen frames.
        let wanted = shared.wanted.locked();
        let mut images = shared.images.locked();
        images.inflight.remove(&key);
        if !wanted.contains(&key.0) {
            continue;
        }
        match image {
            Some(image) => {
                let cost = image.rgba.len();
                images.cache.insert(key, Arc::new(image), cost);
                drop(images);
                drop(wanted);
                (shared.wake)();
            }
            None => {
                // Not asked for again until the placement changes (a new generation).
                if images.failed.len() >= 256 {
                    images.failed.clear();
                }
                images.failed.insert((key, generation));
            }
        }
    }
    shared.images.locked().fetcher = None;
}

fn set_connected(shared: &Shared, up: bool) {
    if shared.connected.swap(up, Ordering::Relaxed) != up {
        (shared.wake)();
    }
}

/// The first valid epoch establishes the baseline. Only a different observed epoch is a restart.
fn observe_epoch(previous: &mut Option<u64>, next: u64) -> bool {
    previous.replace(next).is_some_and(|old| old != next)
}

const POLL_WAIT_MS: u64 = 1000;

/// Why a poll that brought nothing should not be repeated at once.
enum Idle {
    Refused,
    Early,
}

#[derive(Default)]
struct Polled {
    gone: Vec<String>,
    idle: Option<Idle>,
}

/// One `screen.sync` call for `sessions`; applies what comes back. Err: the connection failed.
fn poll(shared: &Shared, client: &mut Client, sessions: &[String], wait_ms: u64) -> Result<Polled> {
    let epoch = *shared.epoch.locked();
    let held: HashMap<&str, u64> = {
        let m = shared.mirrors.locked();
        sessions
            .iter()
            .map(|s| (s.as_str(), m.get(s).map_or(0, |m| m.generation)))
            .collect()
    };
    let asked: Vec<Value> = sessions
        .iter()
        .map(|s| json!({"session": s, "generation": held[s.as_str()]}))
        .collect();
    let started = std::time::Instant::now();
    let answer = client.call_checked(
        "screen.sync",
        json!({"version": VERSION, "epoch": epoch, "sessions": asked, "wait_ms": wait_ms}),
    )?;
    let Ok(answer) = answer else {
        return Ok(Polled {
            idle: Some(Idle::Refused),
            ..Polled::default()
        });
    };
    let applied = apply(shared, epoch, &held, &answer);
    if applied.changed {
        (shared.wake)();
    }
    let quiet = answer["frames"].as_array().is_none_or(Vec::is_empty) && applied.gone.is_empty();
    Ok(Polled {
        idle: (quiet && !applied.changed && started.elapsed() < Duration::from_millis(wait_ms / 2))
            .then_some(Idle::Early),
        gone: applied.gone,
    })
}

#[derive(Default)]
struct Applied {
    changed: bool,
    gone: Vec<String>,
}

/// Applies a reply to a request that was sent knowing `sent_epoch` and holding `held`. The other
/// poller may have moved on while it was out, and `follow` may have dropped sessions.
fn apply(
    shared: &Shared,
    sent_epoch: Option<u64>,
    held: &HashMap<&str, u64>,
    answer: &Value,
) -> Applied {
    let mut applied = Applied::default();
    let wanted = shared.wanted.locked();
    let mut epoch = shared.epoch.locked();
    let mut mirrors = shared.mirrors.locked();
    let ours = |id: &str| held.contains_key(id) && wanted.iter().any(|s| s == id);
    if let Some(next) = answer["epoch"].as_u64()
        && *epoch != Some(next)
    {
        // Another run than the one known. If the known one changed while this request was out,
        // the reply may be from an earlier run: the next poll asks again.
        if *epoch != sent_epoch {
            return applied;
        }
        // A different service run: every held generation is meaningless.
        mirrors.clear();
        if observe_epoch(&mut epoch, next) {
            shared.restarts.fetch_add(1, Ordering::Relaxed);
            applied.changed = true;
        }
    }
    for frame in answer["frames"].as_array().into_iter().flatten() {
        let Some(id) = frame["session"].as_str().filter(|id| ours(id)) else {
            continue;
        };
        let Some(mirror) = mirrors.get_mut(id) else {
            let mut fresh = Mirror::default();
            if fresh.apply(frame).is_ok() {
                mirrors.insert(id.to_owned(), fresh);
                applied.changed = true;
            }
            continue;
        };
        // A slower reply must not take back a newer screen the other poller applied.
        if held.get(id) != Some(&mirror.generation)
            && frame["generation"]
                .as_u64()
                .is_some_and(|g| g < mirror.generation)
        {
            continue;
        }
        match mirror.apply(frame) {
            Ok(()) => applied.changed = true,
            Err(ApplyError::Stale) => {}
            Err(ApplyError::Malformed(_)) => *mirror = Mirror::default(),
        }
    }
    for id in answer["gone"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| ours(id))
    {
        applied.changed |= mirrors.remove(id).is_some();
        applied.gone.push(id.to_owned());
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::{Frame, Response, read_frame, screen_sync::Meta, write_frame};
    use std::{os::unix::net::UnixListener, path::PathBuf, time::Instant};

    #[test]
    fn only_a_change_after_first_contact_counts_as_a_restart() {
        let mut epoch = None;
        assert!(!observe_epoch(&mut epoch, 123));
        assert_eq!(epoch, Some(123));
        assert!(!observe_epoch(&mut epoch, 123));
        assert!(observe_epoch(&mut epoch, 456));
        assert!(!observe_epoch(&mut epoch, 456));
    }

    /// A scripted service answering each request with `handler(params)`.
    fn service(handler: impl Fn(&Value) -> Value + Send + Sync + 'static) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sf-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = dir.join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let (Ok(mut conn), handler) = (conn, handler.clone()) else {
                    continue;
                };
                std::thread::spawn(move || {
                    while let Ok(Some(Frame::Request(q))) = read_frame(&mut conn) {
                        let reply = Response::success(q.id, handler(&q.params));
                        if write_frame(&mut conn, &reply).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        path
    }

    fn full_frame(session: &str) -> Value {
        json!({"session": session, "generation": 3, "base": 0, "cols": 0, "nrows": 0,
            "rows": [], "data": "", "meta": serde_json::to_value(Meta::of(&Screen::default())).unwrap()})
    }

    fn asks_for(params: &Value, session: &str) -> bool {
        params["sessions"]
            .as_array()
            .is_some_and(|l| l.iter().any(|s| s["session"] == session))
    }

    fn wait_for(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !what() {
            assert!(Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[derive(Default)]
    struct Gate(Mutex<bool>, Condvar);

    impl Gate {
        fn open(&self) {
            *self.0.locked() = true;
            self.1.notify_all();
        }
        fn pass(&self) {
            let _open = self
                .1
                .wait_timeout_while(self.0.locked(), Duration::from_secs(10), |o| !*o);
        }
    }

    #[test]
    fn rapid_changes_neither_block_nor_pile_up_connections() {
        let release = Arc::new(Gate::default());
        let inside = Arc::new(AtomicU64::new(0));
        let follower = {
            let (release, inside) = (release.clone(), inside.clone());
            ScreenFollower::start(
                move || {
                    inside.fetch_add(1, Ordering::SeqCst);
                    release.pass();
                    Err(ClientError::Link("down".into()))
                },
                || {},
            )
        };
        let started = Instant::now();
        for i in 0..40 {
            follower.follow(vec![format!("s{i}")]);
        }
        assert!(started.elapsed() < Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(300));
        let connecting = inside.load(Ordering::SeqCst);
        release.open();
        assert!(connecting <= 2, "{connecting} connects at once");
    }

    #[test]
    fn a_late_reply_does_not_bring_back_a_session_no_longer_followed() {
        let release = Arc::new(Gate::default());
        let asked = Arc::new(AtomicU64::new(0));
        let path = {
            let (release, asked) = (release.clone(), asked.clone());
            service(move |p| {
                if asks_for(p, "a") {
                    asked.fetch_add(1, Ordering::SeqCst);
                    release.pass();
                    return json!({"epoch": 1, "frames": [full_frame("a")], "gone": []});
                }
                std::thread::sleep(Duration::from_millis(50));
                json!({"epoch": 1, "frames": [full_frame("b")], "gone": []})
            })
        };
        let follower = ScreenFollower::start(move || Client::connect(&path), || {});
        follower.follow(vec!["a".into()]);
        wait_for(|| asked.load(Ordering::SeqCst) >= 1);
        follower.follow(vec!["b".into()]);
        release.open();
        wait_for(|| follower.held("b").is_some());
        std::thread::sleep(Duration::from_millis(300));
        assert!(follower.held("a").is_none());
    }

    #[test]
    fn a_reply_from_an_earlier_service_run_arriving_late_is_ignored() {
        let release = Arc::new(Gate::default());
        let asked = Arc::new(AtomicU64::new(0));
        let answered = Arc::new(AtomicU64::new(0));
        let path = {
            let (release, asked, answered) = (release.clone(), asked.clone(), answered.clone());
            service(move |_| match asked.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    release.pass();
                    answered.fetch_add(1, Ordering::SeqCst);
                    json!({"epoch": 1, "frames": [], "gone": []})
                }
                _ => {
                    std::thread::sleep(Duration::from_millis(50));
                    json!({"epoch": 2, "frames": [full_frame("a")], "gone": []})
                }
            })
        };
        let follower = ScreenFollower::start(move || Client::connect(&path), || {});
        follower.follow(vec!["a".into()]);
        wait_for(|| follower.held("a").is_some());
        release.open();
        wait_for(|| answered.load(Ordering::SeqCst) == 1);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(follower.restarts(), 0);
    }

    #[test]
    fn a_missing_session_neither_spins_nor_holds_back_the_others() {
        let polls = Arc::new(AtomicU64::new(0));
        let path = {
            let polls = polls.clone();
            service(move |p| {
                polls.fetch_add(1, Ordering::SeqCst);
                let gone: Vec<&str> = asks_for(p, "lost").then_some("lost").into_iter().collect();
                if gone.is_empty() {
                    std::thread::sleep(Duration::from_millis(
                        u64::from(p["wait_ms"].as_u64() != Some(0)) * 400,
                    ));
                }
                json!({"epoch": 1, "frames": [], "gone": gone})
            })
        };
        let follower = ScreenFollower::start(move || Client::connect(&path), || {});
        follower.follow(vec!["a".into(), "lost".into()]);
        std::thread::sleep(Duration::from_millis(1200));
        let count = polls.load(Ordering::SeqCst);
        assert!((3..=12).contains(&count), "{count} polls");
    }
}
