//! A child process on a pseudo-terminal.

use std::{
    error::Error as StdError,
    ffi::OsStr,
    fmt,
    io::{Error, ErrorKind, Read, Write},
    os::fd::{AsFd, BorrowedFd, OwnedFd, RawFd},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

#[cfg(any(
    test,
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
use std::os::fd::AsRawFd;

pub use portable_pty::Child;

const CLEANUP_CAPACITY: usize = 256;
const CHILD_GRACE: Duration = Duration::from_millis(250);
const CHILD_STAGED: u8 = 0;
const CHILD_OWNED: u8 = 1;
const CHILD_CLOSING: u8 = 2;
const CHILD_DISPOSED: u8 = 3;

/// The fixed process-wide PTY cleanup capacity is full.
#[derive(Debug)]
pub struct CleanupCapacityError;

impl fmt::Display for CleanupCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PTY child cleanup capacity is full")
    }
}

impl StdError for CleanupCapacityError {}

#[derive(Debug)]
struct CleanupSupervisorUnavailable(std::io::Error);

impl fmt::Display for CleanupSupervisorUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot start PTY cleanup supervisor: {}", self.0)
    }
}

impl StdError for CleanupSupervisorUnavailable {}

type ExitHandler = Box<dyn FnOnce(portable_pty::ExitStatus) + Send + 'static>;
/// Non-blocking child checks performed after an exit event or during close escalation.
pub static REAP_CHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct ExitNotice {
    status: Option<portable_pty::ExitStatus>,
    handler: Option<ExitHandler>,
}

struct CleanupEntry {
    child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
    pid: Option<u32>,
    state: std::sync::atomic::AtomicU8,
    workers: std::sync::atomic::AtomicUsize,
    reaped: AtomicBool,
    escalated: AtomicBool,
    released: AtomicBool,
    wait_error: AtomicBool,
    wake: Arc<SupervisorWake>,
    #[cfg(target_os = "linux")]
    pidfd: OwnedFd,
    kill_at: Mutex<Option<Instant>>,
    notice: Mutex<ExitNotice>,
}

enum CleanupSlot {
    Free,
    Reserved,
    Entry(Arc<CleanupEntry>),
}

struct CleanupSupervisor {
    slots: Mutex<Vec<CleanupSlot>>,
    wake: Arc<SupervisorWake>,
    changed: Condvar,
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    kqueue: nix::sys::event::Kqueue,
}

struct SupervisorWake {
    signal: Mutex<std::os::unix::net::UnixStream>,
    wait: Mutex<std::os::unix::net::UnixStream>,
}

impl SupervisorWake {
    fn pair() -> std::io::Result<Arc<Self>> {
        let (signal, wait) = std::os::unix::net::UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        wait.set_nonblocking(true)?;
        Ok(Arc::new(Self {
            signal: Mutex::new(signal),
            wait: Mutex::new(wait),
        }))
    }

    fn notify(&self) {
        let _ = self
            .signal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(&[1]);
    }

    fn drain(&self) {
        let mut wait = self.wait.lock().unwrap_or_else(|e| e.into_inner());
        let mut bytes = [0u8; 128];
        loop {
            match wait.read(&mut bytes) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

static CLEANUP_SUPERVISOR: OnceLock<Arc<CleanupSupervisor>> = OnceLock::new();
static CLEANUP_INIT: Mutex<()> = Mutex::new(());

fn cleanup_supervisor() -> std::result::Result<Arc<CleanupSupervisor>, CleanupSupervisorUnavailable>
{
    if let Some(supervisor) = CLEANUP_SUPERVISOR.get() {
        return Ok(supervisor.clone());
    }
    let _init = CLEANUP_INIT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(supervisor) = CLEANUP_SUPERVISOR.get() {
        return Ok(supervisor.clone());
    }
    let wake = SupervisorWake::pair().map_err(CleanupSupervisorUnavailable)?;
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    let kqueue = {
        use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};
        let kqueue = Kqueue::new().map_err(|error| {
            CleanupSupervisorUnavailable(std::io::Error::other(error.to_string()))
        })?;
        let wait = wake.wait.lock().unwrap_or_else(|e| e.into_inner());
        let change = KEvent::new(
            wait.as_raw_fd() as usize,
            EventFilter::EVFILT_READ,
            EventFlag::EV_ADD | EventFlag::EV_ENABLE,
            FilterFlag::empty(),
            0,
            0,
        );
        let mut ready = [change];
        let zero = nix::libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let count = kqueue
            .kevent(&[change], &mut ready, Some(zero))
            .map_err(|error| {
                CleanupSupervisorUnavailable(std::io::Error::other(error.to_string()))
            })?;
        if count > 0 && ready[0].flags().contains(EventFlag::EV_ERROR) {
            return Err(CleanupSupervisorUnavailable(
                std::io::Error::from_raw_os_error(ready[0].data() as i32),
            ));
        }
        kqueue
    };
    let supervisor = Arc::new(CleanupSupervisor {
        slots: Mutex::new((0..CLEANUP_CAPACITY).map(|_| CleanupSlot::Free).collect()),
        wake,
        changed: Condvar::new(),
        #[cfg(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        kqueue,
    });
    let worker = supervisor.clone();
    thread::Builder::new()
        .name("seyal-pty-cleanup".into())
        .spawn(move || cleanup_loop(worker))
        .map_err(CleanupSupervisorUnavailable)?;
    let _ = CLEANUP_SUPERVISOR.set(supervisor.clone());
    Ok(supervisor)
}

#[cfg(target_os = "linux")]
fn process_event_fd(pid: u32) -> std::io::Result<OwnedFd> {
    let raw =
        i32::try_from(pid).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let pid = rustix::process::Pid::from_raw(raw)
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
        .map_err(std::io::Error::from)
}

#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn register_process_event(supervisor: &CleanupSupervisor, pid: u32) -> std::io::Result<()> {
    use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent};
    let change = KEvent::new(
        usize::try_from(pid).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?,
        EventFilter::EVFILT_PROC,
        EventFlag::EV_ADD | EventFlag::EV_ENABLE | EventFlag::EV_ONESHOT,
        FilterFlag::NOTE_EXIT,
        0,
        0,
    );
    let mut ready = [change];
    let zero = nix::libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let count = supervisor
        .kqueue
        .kevent(&[change], &mut ready, Some(zero))
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    if count > 0 && ready[0].flags().contains(EventFlag::EV_ERROR) {
        return Err(std::io::Error::from_raw_os_error(ready[0].data() as i32));
    }
    Ok(())
}

fn clean_child_after_event_registration_failure(
    child: &mut Box<dyn Child + Send + Sync>,
    pid: Option<u32>,
) {
    if let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) {
        let _ = crate::platform::sys::signal(pid, rustix::process::Signal::HUP);
        thread::sleep(CHILD_GRACE);
        let _ = crate::platform::sys::signal(pid, rustix::process::Signal::KILL);
    } else {
        let _ = child.kill();
        thread::sleep(CHILD_GRACE);
    }
    let _ = child.wait();
}

/// A pre-spawn reservation for one child and its eventual worker descriptor release.
pub struct CleanupReservation {
    supervisor: Arc<CleanupSupervisor>,
    slot: usize,
    active: bool,
}

impl CleanupReservation {
    pub fn reserve() -> anyhow::Result<Self> {
        let supervisor = cleanup_supervisor()?;
        let mut slots = supervisor.slots.lock().unwrap_or_else(|e| e.into_inner());
        let Some(slot) = slots.iter().position(|s| matches!(s, CleanupSlot::Free)) else {
            return Err(CleanupCapacityError.into());
        };
        slots[slot] = CleanupSlot::Reserved;
        drop(slots);
        Ok(Self {
            supervisor,
            slot,
            active: true,
        })
    }

    /// Waits for children already closing to be reaped and their worker descriptors released
    /// until `deadline`. Returns the number of those children still unreaped.
    pub fn drain_until(deadline: Instant) -> usize {
        let Some(supervisor) = CLEANUP_SUPERVISOR.get().cloned() else {
            return 0;
        };
        loop {
            let slots = supervisor.slots.lock().unwrap_or_else(|e| e.into_inner());
            let mut active = false;
            let mut pending = 0;
            for slot in slots.iter() {
                if let CleanupSlot::Entry(entry) = slot {
                    let state = entry.state.load(Ordering::Acquire);
                    if state == CHILD_CLOSING || state == CHILD_DISPOSED {
                        active = true;
                        if state == CHILD_CLOSING && !entry.reaped.load(Ordering::Acquire) {
                            pending += 1;
                        }
                    }
                }
            }
            if !active || Instant::now() >= deadline {
                return pending;
            }
            let _ = supervisor
                .changed
                .wait_timeout(slots, deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    fn commit(
        mut self,
        mut child: Box<dyn Child + Send + Sync>,
        staged: bool,
    ) -> anyhow::Result<ChildLease> {
        let pid = child.process_id();
        #[cfg(target_os = "linux")]
        let pidfd = match pid {
            Some(pid) => match process_event_fd(pid) {
                Ok(pidfd) => pidfd,
                Err(error) => {
                    if !staged {
                        clean_child_after_event_registration_failure(&mut child, Some(pid));
                    }
                    return Err(CleanupSupervisorUnavailable(error).into());
                }
            },
            None => {
                let error = std::io::Error::from(std::io::ErrorKind::InvalidInput);
                if !staged {
                    clean_child_after_event_registration_failure(&mut child, pid);
                }
                return Err(CleanupSupervisorUnavailable(error).into());
            }
        };
        #[cfg(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        match pid {
            Some(pid) => {
                if let Err(error) = register_process_event(&self.supervisor, pid) {
                    if !staged {
                        clean_child_after_event_registration_failure(&mut child, Some(pid));
                    }
                    return Err(CleanupSupervisorUnavailable(error).into());
                }
            }
            None => {
                if !staged {
                    clean_child_after_event_registration_failure(&mut child, None);
                }
                return Err(CleanupSupervisorUnavailable(std::io::Error::from(
                    std::io::ErrorKind::InvalidInput,
                ))
                .into());
            }
        }
        let entry = Arc::new(CleanupEntry {
            child: Mutex::new(Some(child)),
            pid,
            state: std::sync::atomic::AtomicU8::new(if staged {
                CHILD_STAGED
            } else {
                CHILD_OWNED
            }),
            // Hold the slot through setup until Session installs both I/O worker guards.
            workers: std::sync::atomic::AtomicUsize::new(1),
            reaped: AtomicBool::new(false),
            escalated: AtomicBool::new(false),
            released: AtomicBool::new(false),
            wait_error: AtomicBool::new(false),
            wake: self.supervisor.wake.clone(),
            #[cfg(target_os = "linux")]
            pidfd,
            kill_at: Mutex::new(None),
            notice: Mutex::new(ExitNotice {
                status: None,
                handler: None,
            }),
        });
        let mut slots = self
            .supervisor
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if matches!(slots.get(self.slot), Some(CleanupSlot::Reserved)) {
            slots[self.slot] = CleanupSlot::Entry(entry.clone());
        }
        self.active = false;
        drop(slots);
        self.supervisor.wake.notify();
        Ok(ChildLease {
            entry,
            setup_pin: true,
        })
    }
}

impl Drop for CleanupReservation {
    fn drop(&mut self) {
        if self.active {
            let mut slots = self
                .supervisor
                .slots
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if matches!(slots.get(self.slot), Some(CleanupSlot::Reserved)) {
                slots[self.slot] = CleanupSlot::Free;
            }
        }
    }
}

/// Handle to a child whose wait and escalation are owned by the process-wide supervisor.
pub struct ChildLease {
    entry: Arc<CleanupEntry>,
    setup_pin: bool,
}

impl ChildLease {
    pub fn process_id(&self) -> Option<u32> {
        self.entry.pid
    }

    pub fn is_reaped(&self) -> bool {
        self.entry.reaped.load(Ordering::Acquire)
    }

    pub fn cleanup_finished(&self) -> bool {
        self.entry.released.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn cleanup_probe(&self) -> ChildCleanupProbe {
        ChildCleanupProbe {
            entry: self.entry.clone(),
        }
    }

    pub fn add_worker(&self) -> ChildWorker {
        self.entry.workers.fetch_add(1, Ordering::AcqRel);
        ChildWorker {
            entry: self.entry.clone(),
            active: true,
        }
    }

    pub fn release_setup_pin(&mut self) {
        if self.setup_pin {
            self.entry.workers.fetch_sub(1, Ordering::AcqRel);
            self.setup_pin = false;
            self.entry.wake.notify();
        }
    }

    pub(crate) fn set_exit_handler(&self, handler: ExitHandler) {
        let mut notice = self.entry.notice.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(status) = notice.status.clone() {
            drop(notice);
            handler(status);
        } else {
            notice.handler = Some(handler);
        }
    }

    pub fn commit_adoption(&self) {
        if self
            .entry
            .state
            .compare_exchange(
                CHILD_STAGED,
                CHILD_OWNED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.entry.wake.notify();
        }
    }

    pub fn terminate(&self) {
        loop {
            match self.entry.state.load(Ordering::Acquire) {
                CHILD_OWNED => {
                    if self
                        .entry
                        .state
                        .compare_exchange(
                            CHILD_OWNED,
                            CHILD_CLOSING,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                    {
                        let child = self.entry.child.lock().unwrap_or_else(|e| e.into_inner());
                        if child.is_some() {
                            if let Some(pid) = self.entry.pid.and_then(|p| i32::try_from(p).ok()) {
                                let _ =
                                    crate::platform::sys::signal(pid, rustix::process::Signal::HUP);
                            }
                            *self.entry.kill_at.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(Instant::now() + CHILD_GRACE);
                        }
                        self.entry.wake.notify();
                        return;
                    }
                }
                CHILD_CLOSING | CHILD_DISPOSED => return,
                CHILD_STAGED => {
                    if self
                        .entry
                        .state
                        .compare_exchange(
                            CHILD_STAGED,
                            CHILD_DISPOSED,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                    {
                        self.entry.wake.notify();
                        return;
                    }
                }
                _ => return,
            }
        }
    }
}

#[cfg(test)]
pub(crate) struct ChildCleanupProbe {
    entry: Arc<CleanupEntry>,
}

#[cfg(test)]
impl ChildCleanupProbe {
    pub(crate) fn is_finished(&self) -> bool {
        self.entry.released.load(Ordering::Acquire)
    }
}

impl Drop for ChildLease {
    fn drop(&mut self) {
        self.terminate();
        self.release_setup_pin();
    }
}

pub struct ChildWorker {
    entry: Arc<CleanupEntry>,
    active: bool,
}

impl Drop for ChildWorker {
    fn drop(&mut self) {
        if self.active {
            self.entry.workers.fetch_sub(1, Ordering::AcqRel);
            self.active = false;
            self.entry.wake.notify();
        }
    }
}

fn publish_exit(entry: &CleanupEntry, status: portable_pty::ExitStatus) {
    let handler = {
        let mut notice = entry.notice.lock().unwrap_or_else(|e| e.into_inner());
        notice.status = Some(status.clone());
        notice.handler.take()
    };
    if let Some(handler) = handler {
        handler(status);
    }
}

fn cleanup_loop(supervisor: Arc<CleanupSupervisor>) {
    loop {
        let ready_slots = wait_for_child_events(&supervisor);
        let now = Instant::now();
        let mut slots = supervisor.slots.lock().unwrap_or_else(|e| e.into_inner());
        let mut finished = Vec::new();
        for (index, slot) in slots.iter_mut().enumerate() {
            let CleanupSlot::Entry(entry) = slot else {
                continue;
            };
            let state = entry.state.load(Ordering::Acquire);
            if state == CHILD_DISPOSED {
                if entry.workers.load(Ordering::Acquire) == 0 {
                    finished.push(index);
                }
                continue;
            }
            let due = state == CHILD_CLOSING
                && !entry.escalated.load(Ordering::Acquire)
                && entry
                    .kill_at
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some_and(|at| now >= at);
            let ready = ready_slots.contains(&index);
            let mut exit = None;
            if (ready || due) && !entry.reaped.load(Ordering::Acquire) {
                REAP_CHECKS.fetch_add(1, Ordering::Relaxed);
                let mut child = entry.child.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(process) = child.as_mut() {
                    match process.try_wait() {
                        Ok(Some(status)) => {
                            entry.reaped.store(true, Ordering::Release);
                            child.take();
                            exit = Some(status);
                        }
                        Ok(None) => {}
                        Err(_) => entry.wait_error.store(true, Ordering::Release),
                    }
                }
            }
            if let Some(status) = exit {
                publish_exit(entry, status);
            } else if due && !entry.reaped.load(Ordering::Acquire) {
                if let Some(pid) = entry.pid.and_then(|p| i32::try_from(p).ok()) {
                    let _ = crate::platform::sys::signal(pid, rustix::process::Signal::KILL);
                }
                entry.escalated.store(true, Ordering::Release);
            }
            if (entry.reaped.load(Ordering::Acquire)
                || entry.state.load(Ordering::Acquire) == CHILD_DISPOSED)
                && entry.workers.load(Ordering::Acquire) == 0
            {
                finished.push(index);
            }
        }
        for index in finished.into_iter().rev() {
            if let CleanupSlot::Entry(entry) = &slots[index] {
                entry.released.store(true, Ordering::Release);
            }
            slots[index] = CleanupSlot::Free;
        }
        supervisor.changed.notify_all();
    }
}

fn nearest_close_deadline(supervisor: &CleanupSupervisor) -> Option<Instant> {
    supervisor
        .slots
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|slot| match slot {
            CleanupSlot::Entry(entry)
                if entry.state.load(Ordering::Acquire) == CHILD_CLOSING
                    && !entry.escalated.load(Ordering::Acquire) =>
            {
                *entry.kill_at.lock().unwrap_or_else(|e| e.into_inner())
            }
            _ => None,
        })
        .min()
}

#[cfg(target_os = "linux")]
fn wait_for_child_events(supervisor: &CleanupSupervisor) -> Vec<usize> {
    use rustix::event::{PollFd, PollFlags, poll};
    loop {
        supervisor.wake.drain();
        let entries: Vec<(usize, Arc<CleanupEntry>)> = supervisor
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                CleanupSlot::Entry(entry)
                    if !entry.reaped.load(Ordering::Acquire)
                        && !entry.wait_error.load(Ordering::Acquire)
                        && entry.state.load(Ordering::Acquire) != CHILD_DISPOSED =>
                {
                    Some((index, entry.clone()))
                }
                _ => None,
            })
            .collect();
        let deadline = nearest_close_deadline(supervisor);
        let wait = supervisor
            .wake
            .wait
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut fds = Vec::with_capacity(entries.len() + 1);
        fds.push(PollFd::new(
            &*wait,
            PollFlags::IN | PollFlags::HUP | PollFlags::ERR,
        ));
        for (_, entry) in &entries {
            fds.push(PollFd::new(
                &entry.pidfd,
                PollFlags::IN | PollFlags::HUP | PollFlags::ERR,
            ));
        }
        let timeout = deadline.map(|at| {
            let remaining = at.saturating_duration_since(Instant::now());
            rustix::event::Timespec {
                tv_sec: remaining.as_secs().try_into().unwrap_or(i64::MAX),
                tv_nsec: remaining.subsec_nanos().into(),
            }
        });
        let result = loop {
            match poll(&mut fds, timeout.as_ref()) {
                Ok(_) => break Ok(()),
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => break Err(error),
            }
        };
        let wake_ready = fds[0]
            .revents()
            .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR);
        let ready: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(fd_index, (slot, _))| {
                fds[fd_index + 1]
                    .revents()
                    .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
                    .then_some(*slot)
            })
            .collect();
        drop(fds);
        drop(wait);
        if wake_ready {
            supervisor.wake.drain();
        }
        if result.is_ok() {
            return ready;
        }
    }
}

#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn wait_for_child_events(supervisor: &CleanupSupervisor) -> Vec<usize> {
    use nix::sys::event::{EventFilter, KEvent};
    loop {
        supervisor.wake.drain();
        let deadline = nearest_close_deadline(supervisor);
        let timeout = deadline.map(|at| {
            let remaining = at.saturating_duration_since(Instant::now());
            nix::libc::timespec {
                tv_sec: remaining.as_secs().try_into().unwrap_or(i64::MAX),
                tv_nsec: remaining.subsec_nanos().into(),
            }
        });
        let empty = KEvent::new(
            0,
            EventFilter::EVFILT_READ,
            nix::sys::event::EventFlag::empty(),
            nix::sys::event::FilterFlag::empty(),
            0,
            0,
        );
        let mut events = [empty; CLEANUP_CAPACITY + 1];
        let count = match supervisor.kqueue.kevent(&[], &mut events, timeout) {
            Ok(count) => count,
            Err(error) if error == nix::errno::Errno::EINTR => continue,
            Err(_) => return Vec::new(),
        };
        let mut ready = Vec::new();
        for event in &events[..count] {
            if event.filter().ok() == Some(EventFilter::EVFILT_PROC) {
                let pid = u32::try_from(event.ident()).unwrap_or_default();
                if let Some((index, _)) = supervisor
                    .slots
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .enumerate()
                    .find(|(_, slot)| {
                        matches!(slot,
                        CleanupSlot::Entry(entry) if entry.pid == Some(pid))
                    })
                {
                    ready.push(index);
                }
            }
        }
        if !ready.is_empty() || count == 0 {
            return ready;
        }
        // The only other registered event is the wake socket. Drain it before rebuilding slots.
        supervisor.wake.drain();
        return ready;
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
fn wait_for_child_events(supervisor: &CleanupSupervisor) -> Vec<usize> {
    supervisor.wake.drain();
    let mut wait = supervisor
        .wake
        .wait
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut bytes = [0u8; 1];
    let _ = wait.read(&mut bytes);
    Vec::new()
}

pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    cell_size: Option<(u32, u32)>,
}

pub struct Spawned {
    pub pty: Pty,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: ChildLease,
    pub cancel: Arc<Cancel>,
    #[cfg(test)]
    pub(crate) reader_fd: RawFd,
}

#[cfg(test)]
pub(crate) struct ReaderReadyPause {
    fd: RawFd,
    state: Mutex<(bool, bool)>,
    changed: std::sync::Condvar,
}

#[cfg(test)]
static READER_READY_PAUSE: Mutex<Option<Arc<ReaderReadyPause>>> = Mutex::new(None);

#[cfg(test)]
impl ReaderReadyPause {
    pub(crate) fn install(fd: RawFd) -> Arc<Self> {
        let pause = Arc::new(Self {
            fd,
            state: Mutex::new((false, false)),
            changed: std::sync::Condvar::new(),
        });
        *READER_READY_PAUSE.lock().unwrap_or_else(|e| e.into_inner()) = Some(pause.clone());
        pause
    }

    pub(crate) fn wait_until_ready(&self, deadline: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !state.0 && Instant::now() < deadline {
            let wait = deadline.saturating_duration_since(Instant::now());
            let (next, _) = self
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        state.0
    }

    pub(crate) fn release(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.changed.notify_all();
        let mut hook = READER_READY_PAUSE.lock().unwrap_or_else(|e| e.into_inner());
        if hook.as_ref().is_some_and(|current| current.fd == self.fd) {
            *hook = None;
        }
    }
}

#[cfg(test)]
fn pause_reader_after_ready(fd: RawFd) {
    let pause = READER_READY_PAUSE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|pause| pause.fd == fd)
        .cloned();
    if let Some(pause) = pause {
        let mut state = pause.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = true;
        pause.changed.notify_all();
        while !state.1 {
            state = pause.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// One cancellation endpoint shared by a session's PTY workers. The signal socket is shut down
/// once; both pollers watch the other endpoint and wake even when the PTY has no activity.
pub struct Cancel {
    signal: std::os::unix::net::UnixStream,
    wait: std::os::unix::net::UnixStream,
    cancelled: AtomicBool,
    input_waiters: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
}

impl Cancel {
    fn pair() -> Result<Arc<Self>> {
        let (signal, wait) = std::os::unix::net::UnixStream::pair()?;
        Ok(Arc::new(Self {
            signal,
            wait,
            cancelled: AtomicBool::new(false),
            input_waiters: Mutex::new(Vec::new()),
        }))
    }

    #[cfg(test)]
    pub(crate) fn pair_for_test() -> Arc<Self> {
        Self::pair().unwrap()
    }

    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            let _ = self.signal.shutdown(std::net::Shutdown::Both);
            for wake in self
                .input_waiters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
            {
                wake();
            }
        }
    }

    pub(crate) fn register_input_waiter<T: Send + 'static>(
        &self,
        state: &Arc<Mutex<T>>,
        waiter: &Arc<Condvar>,
    ) {
        let state = Arc::downgrade(state);
        let waiter = Arc::downgrade(waiter);
        let registered_waiter = waiter.clone();
        let wake: Box<dyn Fn() + Send + Sync> = Box::new(move || {
            if let (Some(state), Some(waiter)) = (state.upgrade(), waiter.upgrade()) {
                let _state = state.lock().unwrap_or_else(|e| e.into_inner());
                waiter.notify_all();
            }
        });
        self.input_waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(wake);
        if self.is_cancelled() {
            if let Some(waiter) = registered_waiter.upgrade() {
                waiter.notify_all();
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn poll(&self, fd: &impl AsFd, events: rustix::event::PollFlags) -> std::io::Result<bool> {
        use rustix::event::{PollFd, PollFlags, poll};
        loop {
            let mut fds = [
                PollFd::new(fd, events),
                PollFd::new(&self.wait, PollFlags::IN | PollFlags::HUP | PollFlags::ERR),
            ];
            match poll(&mut fds, None) {
                Ok(_) => return Ok(fds[1].revents().is_empty()),
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(Error::from(e)),
            }
        }
    }
}

struct PtyReader {
    fd: OwnedFd,
    cancel: Arc<Cancel>,
}
struct PtyWriter {
    fd: OwnedFd,
    cancel: Arc<Cancel>,
}

impl Read for PtyReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use rustix::io::Errno;
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.cancel.poll(&self.fd, rustix::event::PollFlags::IN)? {
                return Err(ErrorKind::Interrupted.into());
            }
            #[cfg(test)]
            pause_reader_after_ready(self.fd.as_raw_fd());
            match rustix::io::read(&self.fd, &mut *buf) {
                Ok(n) => return Ok(n),
                Err(Errno::INTR | Errno::AGAIN) => continue,
                Err(e) => return Err(Error::from(e)),
            }
        }
    }
}

impl Write for PtyWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use rustix::io::Errno;
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.cancel.poll(&self.fd, rustix::event::PollFlags::OUT)? {
                return Err(ErrorKind::Interrupted.into());
            }
            match rustix::io::write(&self.fd, buf) {
                Ok(n) => return Ok(n),
                Err(Errno::INTR | Errno::AGAIN) => continue,
                Err(e) => return Err(Error::from(e)),
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn nonblocking_cloexec(fd: impl AsFd) -> Result<OwnedFd> {
    let clone = rustix::io::fcntl_dupfd_cloexec(fd, 0)?;
    let flags = rustix::fs::fcntl_getfl(&clone)?;
    rustix::fs::fcntl_setfl(&clone, flags | rustix::fs::OFlags::NONBLOCK)?;
    Ok(clone)
}

fn nonblocking_cloexec_raw(fd: RawFd) -> Result<OwnedFd> {
    // SAFETY: callers pass a live descriptor borrowed from a MasterPty whose owner remains in
    // scope until this atomic F_DUPFD_CLOEXEC completes. The returned descriptor owns its copy.
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    nonblocking_cloexec(borrowed)
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(1),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Allocates a PTY pair. The system pool is shared by every process and can be momentarily
/// exhausted or contended on a busy machine, so a failure is retried briefly (bounded) before it
/// is reported.
fn open_pty(cols: u16, rows: u16) -> Result<portable_pty::PtyPair> {
    let mut attempt = 0u32;
    loop {
        match native_pty_system().openpty(size(cols, rows)) {
            Ok(pair) => return Ok(pair),
            Err(_) if attempt < 5 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Starts `argv`, or the user's login shell when it is empty, with `env` added.
/// `cwd` defaults to the home directory.
pub fn spawn(
    argv: &[String],
    cols: u16,
    rows: u16,
    cwd: Option<&Path>,
    env: &[(&str, &OsStr)],
) -> Result<Spawned> {
    let cleanup = CleanupReservation::reserve()?;
    let pair = open_pty(cols, rows)?;
    let cancel = Cancel::pair()?;
    // Prepare all fallible PTY descriptors before the child starts. O_NONBLOCK is shared by the
    // master file description, so the writer uses poll and preserves partial writes.
    let master_fd = pair
        .master
        .as_raw_fd()
        .ok_or_else(|| anyhow::anyhow!("PTY master has no descriptor"))?;
    let reader = nonblocking_cloexec_raw(master_fd)?;
    let writer = nonblocking_cloexec_raw(master_fd)?;
    let mut command = match argv.split_first() {
        None => CommandBuilder::new_default_prog(),
        Some((program, args)) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            command
        }
    };
    if let Some(cwd) = cwd {
        command.cwd(cwd);
    }
    if env.iter().any(|(name, _)| *name == "SEYAL_PANE_TOKEN") {
        // The runtime supplies this PTY's identity. A daemon launched inside another
        // terminal could otherwise pass down its own token or pane id.
        command.env_remove("SEYAL_TOKEN");
        command.env_remove("SEYAL_PANE");
    }
    for (name, value) in env {
        command.env(name, value);
    }
    // Remote hosts rarely have a modern terminfo, so claim xterm.
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // Apps started from the Finder have no locale, and programs then assume
    // ASCII.
    if ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .all(|v| std::env::var_os(v).is_none())
    {
        let utf8 = if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        };
        command.env("LANG", utf8);
    }
    crate::childenv::clean_pty(&mut command);
    let child = pair.slave.spawn_command(command)?;
    // The reservation is committed without allocation or another fallible setup operation.
    let child = cleanup.commit(child, false)?;
    #[cfg(test)]
    let reader_fd = reader.as_raw_fd();
    // Keeping the slave open would stop the reader ever seeing end of file.
    drop(pair.slave);
    Ok(Spawned {
        pty: Pty {
            master: pair.master,
            cell_size: None,
        },
        reader: Box::new(PtyReader {
            fd: reader,
            cancel: cancel.clone(),
        }),
        writer: Box::new(PtyWriter {
            fd: writer,
            cancel: cancel.clone(),
        }),
        child,
        cancel,
        #[cfg(test)]
        reader_fd,
    })
}

impl Pty {
    /// Duplicates the master for handoff with close-on-exec set atomically.
    pub fn duplicate_master(&self) -> Result<OwnedFd> {
        let fd = self
            .master
            .as_raw_fd()
            .ok_or_else(|| anyhow::anyhow!("PTY master has no descriptor"))?;
        nonblocking_cloexec_raw(fd)
    }

    /// The master descriptor, for handing the terminal to a successor daemon.
    pub fn raw_fd(&self) -> Option<std::os::fd::RawFd> {
        self.master.as_raw_fd()
    }

    /// The kernel's idea of the terminal size.
    pub fn size(&self) -> Option<(u16, u16)> {
        self.master.get_size().ok().map(|s| (s.cols, s.rows))
    }

    /// The terminal device name the programs in this pane have as their controlling terminal
    /// (`ttys004`, `pts/3`), without the `/dev/` prefix, when the system can say.
    pub fn tty_name(&self) -> Option<String> {
        let path = self.master.tty_name()?;
        let name = path.to_string_lossy();
        Some(name.strip_prefix("/dev/").unwrap_or(&name).to_owned())
    }

    /// The process group currently in front, if the system can say.
    pub fn foreground(&self) -> Option<i32> {
        self.master.process_group_leader()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        self.resize_with_cell_size(cols, rows, None)
    }

    pub(crate) fn resize_with_cell_size(
        &mut self,
        cols: u16,
        rows: u16,
        cell: Option<(u32, u32)>,
    ) -> Result<()> {
        let cell_size = cell.or(self.cell_size);
        let mut dimensions = size(cols, rows);
        if let Some((width, height)) = cell_size {
            let pixels =
                |count, cell: u32| u16::try_from(u32::from(count) * cell).unwrap_or(u16::MAX);
            dimensions.pixel_width = pixels(dimensions.cols, width);
            dimensions.pixel_height = pixels(dimensions.rows, height);
        }
        self.master.resize(dimensions)?;
        self.cell_size = cell_size;
        Ok(())
    }
}

/// The shell `spawn` starts when given no program: `$SHELL`, else the one in
/// the password database, else `/bin/sh`.
pub fn login_shell() -> String {
    CommandBuilder::new_default_prog().get_shell()
}

/// The login shell as a child with `env` added would pick it (`SHELL` in `env` wins).
pub fn login_shell_with(env: &[(&str, &OsStr)]) -> String {
    let mut c = CommandBuilder::new_default_prog();
    for (k, v) in env {
        c.env(k, v);
    }
    c.get_shell()
}

/// A terminal master received from a predecessor daemon (live handoff, STATE-009). The child is
/// not ours to wait on, so exit is detected by the process disappearing and its status is unknown.
mod adopted {
    use std::{
        fs::File,
        io::{Error, Result as IoResult},
        os::fd::{AsRawFd, OwnedFd, RawFd},
        sync::Arc,
        time::Duration,
    };

    use portable_pty::{ChildKiller, ExitStatus, MasterPty, PtySize};

    #[derive(Debug)]
    pub(crate) struct Master(pub Arc<OwnedFd>);

    fn io(e: Error) -> anyhow::Error {
        anyhow::anyhow!(e)
    }

    impl Master {
        fn dup(&self) -> IoResult<File> {
            Ok(File::from(self.0.try_clone()?))
        }
    }

    impl MasterPty for Master {
        fn resize(&self, size: PtySize) -> Result<(), anyhow::Error> {
            let ws = rustix::termios::Winsize {
                ws_row: size.rows,
                ws_col: size.cols,
                ws_xpixel: size.pixel_width,
                ws_ypixel: size.pixel_height,
            };
            rustix::termios::tcsetwinsize(&*self.0, ws).map_err(|e| io(Error::from(e)))
        }

        fn get_size(&self) -> Result<PtySize, anyhow::Error> {
            let ws = rustix::termios::tcgetwinsize(&*self.0).map_err(|e| io(Error::from(e)))?;
            Ok(PtySize {
                rows: ws.ws_row,
                cols: ws.ws_col,
                pixel_width: ws.ws_xpixel,
                pixel_height: ws.ws_ypixel,
            })
        }

        fn try_clone_reader(&self) -> Result<Box<dyn std::io::Read + Send>, anyhow::Error> {
            Ok(Box::new(self.dup().map_err(io)?))
        }

        fn take_writer(&self) -> Result<Box<dyn std::io::Write + Send>, anyhow::Error> {
            Ok(Box::new(self.dup().map_err(io)?))
        }

        fn process_group_leader(&self) -> Option<libc::pid_t> {
            let g = rustix::termios::tcgetpgrp(&*self.0).ok()?.as_raw_pid();
            (g > 0).then_some(g)
        }

        fn as_raw_fd(&self) -> Option<RawFd> {
            Some(self.0.as_raw_fd())
        }

        fn tty_name(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    #[derive(Debug, Clone)]
    pub(crate) struct Adopted(pub i32);

    fn exists(pid: i32) -> bool {
        crate::platform::sys::exists(pid)
    }

    impl ChildKiller for Adopted {
        fn kill(&mut self) -> IoResult<()> {
            // A pid we were handed; a stale one fails with ESRCH.
            crate::platform::sys::signal(self.0, rustix::process::Signal::HUP)
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(self.clone())
        }
    }

    impl portable_pty::Child for Adopted {
        fn try_wait(&mut self) -> IoResult<Option<ExitStatus>> {
            Ok((!exists(self.0))
                .then(|| ExitStatus::with_signal("exit status unavailable after live handoff")))
        }

        fn wait(&mut self) -> IoResult<ExitStatus> {
            loop {
                if let Some(s) = self.try_wait()? {
                    return Ok(s);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn process_id(&self) -> Option<u32> {
            u32::try_from(self.0).ok()
        }
    }
}

/// Takes over a terminal master whose child `pid` keeps running (live handoff).
pub fn adopt(fd: std::os::fd::OwnedFd, pid: i32, cols: u16, rows: u16) -> Result<Spawned> {
    let cleanup = CleanupReservation::reserve()?;
    // The received descriptor is made close-on-exec before any worker or child can start.
    let cloexec_fd = nonblocking_cloexec(fd.as_fd())?;
    // Retire the received copy immediately; only the atomically close-on-exec duplicate remains.
    drop(fd);
    let master = adopted::Master(std::sync::Arc::new(cloexec_fd));
    let cancel = Cancel::pair()?;
    let cell_size = master.get_size().ok().and_then(|size| {
        let width = size.pixel_width.checked_div(size.cols)?;
        let height = size.pixel_height.checked_div(size.rows)?;
        (width > 0 && height > 0).then_some((u32::from(width), u32::from(height)))
    });
    let mut pty = Pty {
        master: Box::new(master),
        cell_size,
    };
    let _ = pty.resize(cols, rows);
    let master_fd = pty
        .master
        .as_raw_fd()
        .ok_or_else(|| anyhow::anyhow!("PTY master has no descriptor"))?;
    let reader = nonblocking_cloexec_raw(master_fd)?;
    let writer = nonblocking_cloexec_raw(master_fd)?;
    #[cfg(test)]
    let reader_fd = reader.as_raw_fd();
    Ok(Spawned {
        pty,
        reader: Box::new(PtyReader {
            fd: reader,
            cancel: cancel.clone(),
        }),
        writer: Box::new(PtyWriter {
            fd: writer,
            cancel: cancel.clone(),
        }),
        child: cleanup.commit(Box::new(adopted::Adopted(pid)), true)?,
        cancel,
        #[cfg(test)]
        reader_fd,
    })
}

/// The text the PTY library gives for a child ended by `signal`: the library formats it with the
/// C library's `strsignal`, and building the status the same way it does gives the identical
/// wording on this system with no foreign call here.
#[cfg(unix)]
pub(crate) fn signal_text(signal: i32) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    // A wait status whose low bits are the signal number says "killed by that signal".
    let status = std::process::ExitStatus::from_raw(signal);
    portable_pty::ExitStatus::from(status)
        .signal()
        .map(str::to_owned)
}

/// Whether `description` (the text for the signal that ended a child, as the PTY library passes
/// it on) is exactly the text of SIGHUP, SIGINT or SIGTERM on this system. An exact comparison
/// with this system's own wording: a different text, another system's wording, or a signal that
/// merely looks similar never matches.
#[cfg(unix)]
pub(crate) fn is_interrupt_signal(description: &str) -> bool {
    [libc::SIGHUP, libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .any(|signal| signal_text(signal).as_deref() == Some(description))
}

#[cfg(not(unix))]
pub(crate) fn signal_text(_signal: i32) -> Option<String> {
    None
}

#[cfg(not(unix))]
pub(crate) fn is_interrupt_signal(_description: &str) -> bool {
    false
}
