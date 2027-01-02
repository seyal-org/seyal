//! The macOS half of system notifications: a short-lived run of the helper app (`--notify`, or
//! started bare by macOS when a notice is clicked). It is the only process that talks to
//! UserNotifications, because the click callback is queued on the main dispatch queue and the
//! service's main thread serves shells. The service hands it jobs through `handoff`.
//!
//! An accessory `NSApplication` runs on the main thread (no Dock entry, no window) with the
//! delegate set before it starts. A worker thread takes jobs, posts, recounts or withdraws, and
//! after a few idle seconds the process exits. A click hands the payload's ids to the service of
//! the payload's session (`agent.focus`, which refuses a reused agent name) and opens the app.
//! An Objective-C exception here ends this helper only, never the service.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, define_class,
    rc::Retained,
    runtime::{Bool, ProtocolObject},
};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationInterruptionLevel, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{
    click,
    handoff::{Dirs, HELPER_ARGS, HELPER_ENV, Launch},
};

const QUESTION_CATEGORY: &str = "seyal.question";
const REVIEW_ID: &str = "seyal.review";
const DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
/// How long the helper waits for the person's answer to the permission prompt.
const ASK_WAIT: Duration = Duration::from_secs(6);
/// How long it waits for the system to take a notification.
const ADD_WAIT: Duration = Duration::from_secs(5);
/// How long an idle helper stays, so notices in a row share one run.
const IDLE: Duration = Duration::from_secs(6);
/// How long a helper that macOS started for a click waits for the response before it gives up.
const CLICK_WAIT: Duration = Duration::from_secs(6);
/// How long a click waits for a window that is being opened, before it asks again.
const WINDOW_WAIT: Duration = Duration::from_secs(4);

/// The app bundle of the service helper: `X.app/Contents/Helpers/Y.app/Contents/MacOS/z`.
pub(super) fn helper_app(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app" && exe.ancestors().nth(4)?.ends_with("Helpers"))
        .then(|| app.to_path_buf())
}

/// The app that holds the helper.
pub(super) fn outer_app(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(6)?;
    helper_app(exe).and_then(|_| (app.extension()? == "app").then(|| app.to_path_buf()))
}

/// Starts the helper through Launch Services, so macOS knows it as an app (a plain spawn would
/// not register it, and a click could not find it). The command line says `--notify` only.
pub(super) struct Launcher {
    pub helper: PathBuf,
}

impl Launcher {
    /// The whole `open` command line. The service's own state folder, socket and home go along
    /// with `--env`, so a service started with custom ones is the one the helper talks to.
    fn command_line(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut args: Vec<String> = ["-g", "-j"].map(str::to_owned).to_vec();
        for name in HELPER_ENV {
            if let Some(value) = env(name) {
                args.extend(["--env".to_owned(), format!("{name}={value}")]);
            }
        }
        args.push(self.helper.display().to_string());
        args.push("--args".to_owned());
        args.extend(HELPER_ARGS.map(str::to_owned));
        args
    }
}

impl Launch for Launcher {
    fn start(&self) {
        let _ = Command::new("open")
            .args(self.command_line(|name| std::env::var(name).ok()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Brings Seyal forward, opening it when it is not running.
pub(super) fn open_app() {
    let Some(app) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| outer_app(&exe))
    else {
        return;
    };
    let _ = Command::new("open")
        .arg(app)
        .stdin(std::process::Stdio::null())
        .status();
}

/// What a click does in this process.
type OnClick = Arc<dyn Fn(click::Target) + Send + Sync>;

struct Ivars {
    on_click: OnClick,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class has no Drop and its ivar is a
    // thread-safe closure.
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "SeyalNotificationDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signatures match the protocol's.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let action = response.actionIdentifier().to_string();
            // The body (default action) and Review do the same; a dismissal does nothing.
            if action == DEFAULT_ACTION || action == REVIEW_ID {
                let content = response.notification().request().content();
                let target = content
                    .targetContentIdentifier()
                    .map_or_else(click::Target::default, |id| click::decode(&id.to_string()));
                let on_click = self.ivars().on_click.clone();
                // Not on the main queue: following a click waits for a window.
                std::thread::spawn(move || on_click(target));
            }
            done.call(());
        }
    }
);

/// Whether this process is an app bundle, the one thing UserNotifications refuses to run
/// without (it raises an exception otherwise).
fn in_bundle() -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
}

/// Runs the helper until it is done, then exits the process. `jobs` is the hand-over folder for
/// a `--notify` run; None for a bare start by macOS (a click: listen, then give up).
pub(super) fn run_helper(jobs: Option<Dirs>) -> ! {
    let Some(mtm) = MainThreadMarker::new() else {
        std::process::exit(0);
    };
    if !in_bundle() {
        std::process::exit(0);
    }
    // One helper at a time: the lock is held for the whole run.
    let lock = jobs.as_ref().map(|dirs| {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dirs.lock());
        file.ok().filter(|f| f.try_lock().is_ok())
    });
    if matches!(lock, Some(None)) {
        std::process::exit(0); // another helper runs, or the lock is unusable
    }
    let busy = Arc::new(AtomicUsize::new(0));
    let listening = jobs.is_none();
    let on_click: OnClick = {
        let busy = busy.clone();
        Arc::new(move |target| {
            busy.fetch_add(1, Ordering::SeqCst);
            follow_click(&target);
            busy.fetch_sub(1, Ordering::SeqCst);
            if listening {
                std::process::exit(0);
            }
        })
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = {
        let this = Delegate::alloc().set_ivars(Ivars { on_click });
        // SAFETY: `init` on an NSObject subclass allocated and initialised above.
        unsafe { objc2::msg_send![super(this), init] }
    };
    // Before the application finishes launching: a click that started this helper is delivered
    // as soon as the delegate exists.
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    set_categories(&center);
    // UN objects are used from a worker thread; the centre is thread-safe and this thread only
    // runs the application loop that drains the main queue.
    std::thread::spawn(move || {
        match jobs {
            Some(dirs) => work(&center_handle(), &dirs, &busy),
            None => {
                std::thread::sleep(CLICK_WAIT);
                // macOS started us and no click arrived: do what a bare helper always did.
                if busy.load(Ordering::SeqCst) == 0 {
                    open_app();
                    std::process::exit(0);
                }
            }
        }
        std::process::exit(0);
    });
    app.run();
    drop(delegate);
    std::process::exit(0)
}

fn center_handle() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

fn set_categories(center: &UNUserNotificationCenter) {
    let review = UNNotificationAction::actionWithIdentifier_title_options(
        &NSString::from_str(REVIEW_ID),
        &NSString::from_str(click::buttons(true)[0]),
        UNNotificationActionOptions::Foreground,
    );
    let category = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &NSString::from_str(QUESTION_CATEGORY),
        &NSArray::from_retained_slice(&[review]),
        &NSArray::new(),
        UNNotificationCategoryOptions::empty(),
    );
    center.setNotificationCategories(&NSSet::from_retained_slice(&[category]));
}

/// Asks for permission once per run, at the first notice. True when allowed.
fn allowed(center: &UNUserNotificationCenter, cache: &mut Option<bool>) -> Option<bool> {
    if let Some(known) = *cache {
        return Some(known);
    }
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        let _ = tx.send(granted.as_bool());
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
    let answer = rx.recv_timeout(ASK_WAIT).ok();
    *cache = answer;
    answer
}

/// Takes jobs until nothing has come for `IDLE`.
fn work(center: &UNUserNotificationCenter, dirs: &Dirs, busy: &AtomicUsize) {
    let mut permission = None;
    let mut last = Instant::now();
    loop {
        let waiting = dirs.waiting();
        for id in &waiting {
            let Some(job) = dirs.claim(id) else {
                continue;
            };
            last = Instant::now();
            match job["op"].as_str() {
                Some("post") => {
                    let said = if dirs.cancelled(id) {
                        dirs.tidy(id);
                        continue;
                    } else {
                        match allowed(center, &mut permission) {
                            Some(true) if !dirs.cancelled(id) => {
                                if post(center, &job) {
                                    "ok"
                                } else {
                                    "error"
                                }
                            }
                            Some(false) => "denied",
                            _ => "error",
                        }
                    };
                    dirs.answer(id, said);
                }
                Some("withdraw") => {
                    if let Some(notice) = job["notice"].as_str() {
                        let ids = NSArray::from_retained_slice(&[NSString::from_str(notice)]);
                        center.removeDeliveredNotificationsWithIdentifiers(&ids);
                        center.removePendingNotificationRequestsWithIdentifiers(&ids);
                    }
                }
                Some("clear") => {
                    if let Some(prefix) = job["prefix"].as_str() {
                        clear(center, prefix);
                    }
                }
                _ => {}
            }
        }
        if waiting.is_empty() {
            if last.elapsed() > IDLE
                && busy.load(Ordering::SeqCst) == 0
                && dirs.waiting().is_empty()
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Removes every delivered notice whose id starts with `prefix` (what an earlier service left).
fn clear(center: &UNUserNotificationCenter, prefix: &str) {
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |list: std::ptr::NonNull<NSArray<UNNotification>>| {
        // SAFETY: the system passes a valid array for the duration of the callback.
        let list = unsafe { list.as_ref() };
        let ids: Vec<String> = list
            .iter()
            .map(|n| n.request().identifier().to_string())
            .collect();
        let _ = tx.send(ids);
    });
    center.getDeliveredNotificationsWithCompletionHandler(&done);
    let Ok(ids) = rx.recv_timeout(ADD_WAIT) else {
        return;
    };
    let mine: Vec<Retained<NSString>> = ids
        .iter()
        .filter(|id| id.starts_with(prefix))
        .map(|id| NSString::from_str(id))
        .collect();
    if !mine.is_empty() {
        center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&mine));
    }
}

/// Adds the notification and waits for the system to take it.
fn post(center: &UNUserNotificationCenter, job: &serde_json::Value) -> bool {
    let (Some(notice), Some(title), Some(body)) = (
        job["notice"].as_str(),
        job["title"].as_str(),
        job["body"].as_str(),
    ) else {
        return false;
    };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    if job["question"] == true {
        content.setCategoryIdentifier(&NSString::from_str(QUESTION_CATEGORY));
    }
    let sound = job["sound"].as_str().unwrap_or("");
    if job["quiet"] == true {
        content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
    } else if sound.is_empty() {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    } else {
        content.setSound(Some(&UNNotificationSound::soundNamed(&NSString::from_str(
            sound,
        ))));
    }
    // Ids only. They come from the service's own file and are checked again on the way back.
    if let Some(ids) = job["ids"].as_str() {
        let checked = click::encode(&click::decode(ids));
        if let Some(ids) = checked {
            content.setTargetContentIdentifier(Some(&NSString::from_str(&ids)));
        }
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(notice),
        &content,
        None,
    );
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |error: *mut NSError| {
        let _ = tx.send(error.is_null());
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    rx.recv_timeout(ADD_WAIT).unwrap_or(false)
}

/// Follows a click: shows the agent in the service of the payload's session and brings Seyal
/// forward (starting it when no window exists).
fn follow_click(target: &click::Target) {
    use super::super::service;
    let socket = service::socket_for(target.svc.as_deref(), service::SERVICE_PROTOCOL);
    let connect = || seyal_client::Client::connect_local(&socket).ok();
    let focus = |t: &click::Target| {
        let Some(agent) = t.agent.as_deref() else {
            return click::Focus::Gone;
        };
        let mut params = serde_json::json!({"agent": agent});
        // Core refuses a session that is not the one the notice was made for.
        if let (Some(sid), Some(pane)) = (&t.sid, &t.pane) {
            params["session"] = serde_json::json!(sid);
            params["pane"] = serde_json::json!(pane);
        }
        match connect() {
            None => click::Focus::Unreachable,
            Some(mut client) => match client.call("agent.focus", params) {
                Ok(_) => click::Focus::Shown,
                Err(_) => click::Focus::Gone,
            },
        }
    };
    // A window already attached means the person is looking at Seyal: do not pull them back.
    let attached = || {
        connect()
            .and_then(|mut c| c.call("window.list", serde_json::json!({})).ok())
            .and_then(|v| v.as_array().map(|a| !a.is_empty()))
            .unwrap_or(false)
    };
    let wait = || {
        std::thread::sleep(WINDOW_WAIT);
        true
    };
    let say = |title: &str, body: &str| {
        // The helper has the centre; a plain notice with no payload.
        let note = UNMutableNotificationContent::new();
        note.setTitle(&NSString::from_str(title));
        note.setBody(&NSString::from_str(body));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str("seyal.ended"),
            &note,
            None,
        );
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, None);
        std::thread::sleep(Duration::from_millis(500));
    };
    click::follow(
        target,
        &click::Effects {
            focus: &focus,
            open_app: &open_app,
            attached: &attached,
            wait_for_window: &wait,
            say: &say,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELPER: &str = "/Applications/Seyal.app/Contents/Helpers/SeyalService.app/Contents/MacOS/seyal-term-service";

    #[test]
    fn the_apps_are_found_from_the_helper_executable() {
        let exe = Path::new(HELPER);
        assert_eq!(
            helper_app(exe),
            Some(PathBuf::from(
                "/Applications/Seyal.app/Contents/Helpers/SeyalService.app"
            ))
        );
        assert_eq!(
            outer_app(exe),
            Some(PathBuf::from("/Applications/Seyal.app"))
        );
        // Not the helper: nothing to open.
        let window = Path::new("/Applications/Seyal.app/Contents/MacOS/seyal-term");
        assert_eq!((helper_app(window), outer_app(window)), (None, None));
        assert_eq!(outer_app(Path::new("/x/target/debug/seyal-term")), None);
    }

    #[test]
    fn the_helper_is_started_with_the_services_own_folders_and_nothing_else() {
        let launcher = Launcher {
            helper: PathBuf::from("/A/Seyal.app/Contents/Helpers/SeyalService.app"),
        };
        let none = launcher.command_line(|_| None);
        assert_eq!(
            none,
            [
                "-g",
                "-j",
                "/A/Seyal.app/Contents/Helpers/SeyalService.app",
                "--args",
                "--notify"
            ]
        );
        let set = launcher.command_line(|n| (n == "SEYAL_STATE_DIR").then(|| "/tmp/x".to_owned()));
        assert_eq!(&set[2..4], ["--env", "SEYAL_STATE_DIR=/tmp/x"]);
        assert_eq!(set.last().unwrap(), "--notify");
    }

    #[test]
    fn a_test_binary_is_not_in_a_bundle() {
        assert!(!in_bundle());
    }
}
