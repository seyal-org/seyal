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

struct Shared {
    mirrors: Mutex<HashMap<String, Mirror>>,
    epoch: Mutex<Option<u64>>,
    wanted: Mutex<Vec<String>>,
    images: Mutex<Images>,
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
        ScreenFollower { shared }
    }

    /// The sessions to keep current; others are forgotten. Sessions new to the set are fetched
    /// at once, so a new pane does not wait for the poll in flight.
    pub fn follow(&self, sessions: Vec<String>) {
        let added: Vec<String> = {
            let mut wanted = self.shared.wanted.locked();
            if *wanted == sessions {
                return;
            }
            let added = sessions
                .iter()
                .filter(|s| !wanted.contains(s))
                .cloned()
                .collect();
            *wanted = sessions.clone();
            added
        };
        self.shared
            .mirrors
            .locked()
            .retain(|id, _| sessions.contains(id));
        self.shared
            .images
            .locked()
            .cache
            .retain(|(s, _)| sessions.contains(s));
        self.shared.changed.notify_all();
        // A new session is fetched at once so it need not wait for the poll already in flight, but
        // on a thread of its own: connecting can block, and `follow` runs on the window thread,
        // which must never stall on the network.
        if !added.is_empty() {
            let shared = Arc::clone(&self.shared);
            let _ = std::thread::Builder::new()
                .name("screen-prefetch".into())
                .spawn(move || {
                    if let Ok(mut client) = (shared.connect)() {
                        let _ = poll(&shared, &mut client, &added, 0);
                    }
                });
        }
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
    }
}

fn run(shared: &Shared) {
    let mut client: Option<Client> = None;
    let mut backoff = Duration::from_millis(100);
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
        match poll(shared, c, &wanted, 1000) {
            Ok(pending) => {
                set_connected(shared, true);
                backoff = Duration::from_millis(100);
                // Frames over budget wait for the next call, which goes out at once.
                let _ = pending;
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
        let mut images = shared.images.locked();
        images.inflight.remove(&key);
        match image {
            Some(image) => {
                let cost = image.rgba.len();
                images.cache.insert(key, Arc::new(image), cost);
                drop(images);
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

/// One `screen.sync` call for `sessions`; applies what comes back. Err: the connection failed.
fn poll(shared: &Shared, client: &mut Client, sessions: &[String], wait_ms: u64) -> Result<bool> {
    let held: Vec<Value> = {
        let m = shared.mirrors.locked();
        sessions
            .iter()
            .map(|s| json!({"session": s, "generation": m.get(s).map_or(0, |m| m.generation)}))
            .collect()
    };
    let epoch = *shared.epoch.locked();
    let started = std::time::Instant::now();
    let answer = client.call_checked(
        "screen.sync",
        json!({"version": VERSION, "epoch": epoch, "sessions": held, "wait_ms": wait_ms}),
    )?;
    let Ok(answer) = answer else {
        // A refusal (for example a restricted connection): do not spin on it.
        std::thread::sleep(Duration::from_millis(500));
        return Ok(false);
    };
    let new_epoch = answer["epoch"].as_u64();
    let mut changed = false;
    {
        let mut e = shared.epoch.locked();
        let mut m = shared.mirrors.locked();
        if let Some(next) = new_epoch
            && *e != Some(next)
        {
            // A different service run: every held generation is meaningless.
            m.clear();
            if observe_epoch(&mut e, next) {
                shared.restarts.fetch_add(1, Ordering::Relaxed);
                changed = true;
            }
        }
        for frame in answer["frames"].as_array().into_iter().flatten() {
            let Some(id) = frame["session"].as_str() else {
                continue;
            };
            if !sessions.iter().any(|s| s == id) {
                continue;
            }
            let mirror = m.entry(id.to_owned()).or_default();
            match mirror.apply(frame) {
                Ok(()) => changed = true,
                Err(ApplyError::Stale) => {}
                Err(ApplyError::Malformed(_)) => *mirror = Mirror::default(),
            }
        }
        for id in answer["gone"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            changed |= m.remove(id).is_some();
        }
    }
    if changed {
        (shared.wake)();
    } else if answer["frames"].as_array().is_none_or(Vec::is_empty)
        && started.elapsed() < Duration::from_millis(wait_ms / 2 + 1)
    {
        // The service should hold an idle poll open for `wait_ms`. When it did, re-poll at once so
        // no latency is added to the first output after idle (that path is `elapsed >= wait_ms/2`,
        // not this branch). This branch is only the early-return case -- e.g. a `gone`-only result
        // for a session the window still wants, which the service answers immediately and would
        // otherwise spin on -- so damp it at ~10 polls/s; a gone session has no output to delay.
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(answer["pending"].as_bool().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::observe_epoch;

    #[test]
    fn only_a_change_after_first_contact_counts_as_a_restart() {
        let mut epoch = None;
        assert!(!observe_epoch(&mut epoch, 123));
        assert_eq!(epoch, Some(123));
        assert!(!observe_epoch(&mut epoch, 123));
        assert!(observe_epoch(&mut epoch, 456));
        assert!(!observe_epoch(&mut epoch, 456));
    }
}
