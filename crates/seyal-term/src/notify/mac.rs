//! System notifications that can be clicked, through UserNotifications (macOS). Used only inside
//! a signed app bundle that the person allowed notifications for; in any other case `install`
//! returns nothing, or `post` says no, and the notice goes out the way it always did.
//!
//! The payload of a notification is ids only (agent, request). A click hands those ids to the
//! handler, which checks them like any other input (`click::Target`).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread, DefinedClass, define_class,
    rc::Retained,
    runtime::{Bool, ProtocolObject},
};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationInterruptionLevel, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{Center, click, plan::Note};

/// The category of a question: one button, Review.
const QUESTION_CATEGORY: &str = "seyal.question";
const REVIEW_ID: &str = "seyal.review";
const DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
/// How long to wait for the system to take a notification.
const POST_WAIT: Duration = Duration::from_secs(5);

/// What runs when a notification is clicked.
pub(super) type OnClick = Arc<dyn Fn(click::Target) + Send + Sync>;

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
            // Seyal's helper is never "in front", but say so anyway: show the banner.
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
                // Not on the system's queue: following a click waits for a window.
                std::thread::spawn(move || on_click(target));
            }
            done.call(());
        }
    }
);

/// What the worker thread is asked. Every UserNotifications object lives on that one thread, so
/// nothing here needs to be shared across threads.
enum Job {
    Post {
        id: String,
        note: Box<Note>,
        quiet: bool,
        done: mpsc::Sender<bool>,
    },
    Withdraw(String),
}

/// The clickable centre of a signed bundle: a handle to its worker thread.
pub(super) struct Mac {
    jobs: mpsc::Sender<Job>,
    /// The person allowed notifications for this app.
    allowed: Arc<AtomicBool>,
}

/// Whether this process is an app bundle, the one thing UserNotifications refuses to run
/// without (it raises an exception otherwise).
fn in_bundle() -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
}

/// Sets up the centre and asks for permission. Nothing when this is not an app bundle.
pub(super) fn install(on_click: OnClick) -> Option<Arc<dyn Center>> {
    if !in_bundle() {
        return None;
    }
    let allowed = Arc::new(AtomicBool::new(false));
    let (jobs, inbox) = mpsc::channel();
    let flag = allowed.clone();
    std::thread::Builder::new()
        .name("notification-centre".into())
        .spawn(move || worker(on_click, &flag, &inbox))
        .ok()?;
    Some(Arc::new(Mac { jobs, allowed }))
}

/// The worker: sets the centre up, then does what it is asked until the service ends.
fn worker(on_click: OnClick, allowed: &Arc<AtomicBool>, inbox: &mpsc::Receiver<Job>) {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = {
        let this = Delegate::alloc().set_ivars(Ivars { on_click });
        // SAFETY: `init` on an NSObject subclass allocated and initialised above.
        unsafe { objc2::msg_send![super(this), init] }
    };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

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

    // An unsigned or ad-hoc signed bundle, or a "no", ends in an error here: not allowed.
    let flag = allowed.clone();
    let done = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        flag.store(granted.as_bool(), Ordering::Release);
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
    while let Ok(job) = inbox.recv() {
        match job {
            Job::Post {
                id,
                note,
                quiet,
                done,
            } => {
                let _ = done.send(post(&center, &id, &note, quiet));
            }
            Job::Withdraw(id) => {
                let ids = NSArray::from_retained_slice(&[NSString::from_str(&id)]);
                center.removeDeliveredNotificationsWithIdentifiers(&ids);
                center.removePendingNotificationRequestsWithIdentifiers(&ids);
            }
        }
    }
    // Keep the delegate alive as long as the worker: the centre holds it weakly.
    drop(delegate);
}

/// Adds the notification and waits for the system to take it.
fn post(center: &UNUserNotificationCenter, id: &str, note: &Note, quiet: bool) -> bool {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&note.title));
    content.setBody(&NSString::from_str(&note.body));
    if note.question {
        content.setCategoryIdentifier(&NSString::from_str(QUESTION_CATEGORY));
    }
    if quiet {
        content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
    } else if !note.sound.is_empty() {
        content.setSound(Some(&UNNotificationSound::soundNamed(&NSString::from_str(
            &note.sound,
        ))));
    } else {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    // Ids only: never the words of the agent, a command or a token.
    if let Some(ids) = click::encode(&note.target) {
        content.setTargetContentIdentifier(Some(&NSString::from_str(&ids)));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(id),
        &content,
        None,
    );
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |error: *mut NSError| {
        let _ = tx.send(error.is_null());
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    rx.recv_timeout(POST_WAIT).unwrap_or(false)
}

impl Center for Mac {
    fn post(&self, id: &str, note: &Note, quiet: bool) -> bool {
        if !self.allowed.load(Ordering::Acquire) {
            return false;
        }
        let (done, answer) = mpsc::channel();
        let job = Job::Post {
            id: id.to_owned(),
            note: Box::new(note.clone()),
            quiet,
            done,
        };
        self.jobs.send(job).is_ok() && answer.recv_timeout(POST_WAIT * 2).unwrap_or(false)
    }

    fn withdraw(&self, id: &str) {
        let _ = self.jobs.send(Job::Withdraw(id.to_owned()));
    }
}
/// The app bundle that holds the service helper: `X.app/Contents/Helpers/Y.app/Contents/MacOS/z`.
pub(super) fn outer_app(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(6)?;
    (app.extension()? == "app" && exe.ancestors().nth(4)?.ends_with("Helpers"))
        .then(|| app.to_path_buf())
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
    let _ = std::process::Command::new("open")
        .arg(app)
        .stdin(std::process::Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_that_holds_the_helper_is_found_from_the_helper_executable() {
        let exe = Path::new(
            "/Applications/Seyal.app/Contents/Helpers/SeyalService.app/Contents/MacOS/seyal-term-service",
        );
        assert_eq!(
            outer_app(exe),
            Some(PathBuf::from("/Applications/Seyal.app"))
        );
        // Not the helper: nothing to open.
        assert_eq!(
            outer_app(Path::new(
                "/Applications/Seyal.app/Contents/MacOS/seyal-term"
            )),
            None
        );
        assert_eq!(outer_app(Path::new("/x/target/debug/seyal-term")), None);
    }

    #[test]
    fn a_test_binary_is_not_in_a_bundle_so_there_is_no_clickable_centre() {
        assert!(!in_bundle());
        assert!(install(Arc::new(|_| {})).is_none());
    }
}
