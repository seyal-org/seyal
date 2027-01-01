//! macOS menu bar. `menu_model.rs` says what the menus hold; this file turns that into the real
//! menu bar with `muda` (a safe Rust menu API, so this crate adds no `unsafe`).
//!
//! A click arrives on AppKit's main thread; the handler only posts a `UserEvent` to the winit loop,
//! which runs the action on the UI thread like any other event. Items carry no key equivalent (see
//! `menu_model.rs`). Cmd+Q is freed from the Quit item so the window sees it as a key press and can
//! ask what to do with running work (`quit_flow.rs`). The Quit item itself stays, so the menu bar
//! uses the app name; choosing it, or Dock > Quit, still ends this window's process
//! directly, which leaves the service and its shells running.

#[cfg(target_os = "macos")]
use super::menu_model::{
    EditLabels, Entry, MenuAction, MenuState, Role, System, action_for, id_of, model,
};

/// The installed menu bar. Its one owner is this thread (AppKit's main thread); AppKit holds only
/// what it was handed.
#[cfg(target_os = "macos")]
struct Installed {
    _menu: muda::Menu,
    items: std::collections::HashMap<String, Handle>,
    /// The last state shown, so an unchanged state touches nothing. `None` forces the next update.
    shown: Option<MenuState>,
}

/// An item as AppKit holds it: plain, or with a checkmark.
#[cfg(target_os = "macos")]
pub(super) enum Handle {
    Plain(muda::MenuItem),
    Check(muda::CheckMenuItem),
}

#[cfg(target_os = "macos")]
thread_local! {
    static EDIT_LABELS: std::cell::RefCell<(u64, EditLabels)> = std::cell::RefCell::new((0, EditLabels::default()));
    static INSTALLED: std::cell::RefCell<Option<Installed>> = const { std::cell::RefCell::new(None) };
}

/// The system's own ready-made items. Only ones muda gives no key equivalent are used (About,
/// Services, Show All, Zoom, Bring All to Front); Hide, Hide Others, Minimize and Quit would carry
/// a shortcut, so they are Seyal items instead (`menu_model.rs`).
#[cfg(target_os = "macos")]
fn about_title() -> String {
    format!("About {}", seyal_client::channel::APP_NAME)
}

#[cfg(target_os = "macos")]
fn system_item(system: System) -> muda::PredefinedMenuItem {
    use muda::PredefinedMenuItem as P;
    match system {
        System::About => P::about(Some(&about_title()), None),
        System::Services => P::services(None),
        System::ShowAll => P::show_all(None),
        System::Zoom => P::zoom(None),
        System::BringAllToFront => P::bring_all_to_front(None),
    }
}

#[cfg(target_os = "macos")]
fn shown_title(item: &super::menu_model::Item) -> String {
    item.shortcut.as_ref().map_or_else(
        || item.title.clone(),
        |shortcut| format!("{}    {shortcut}", item.title),
    )
}

/// One Seyal item as AppKit wants it, with a handle kept to change it later.
#[cfg(target_os = "macos")]
pub(super) fn menu_item(item: &super::menu_model::Item) -> (Handle, Box<dyn muda::IsMenuItem>) {
    use muda::{CheckMenuItem, MenuItem};
    let id = id_of(&item.action);
    match item.checked {
        Some(on) => {
            let made = CheckMenuItem::with_id(id, shown_title(item), item.enabled, on, None);
            (Handle::Check(made.clone()), Box::new(made))
        }
        None => {
            let made = MenuItem::with_id(id, shown_title(item), item.enabled, None);
            (Handle::Plain(made.clone()), Box::new(made))
        }
    }
}

/// Installs the menu bar once and sends each Seyal item's action to `send`. Call on the main
/// thread after the application has finished launching (the first `resumed`).
#[cfg(target_os = "macos")]
pub(crate) fn install(send: impl Fn(MenuAction) + Send + Sync + 'static) {
    use muda::{IsMenuItem, Menu, MenuEvent, PredefinedMenuItem, Submenu};
    use std::collections::HashMap;
    use std::sync::Arc;

    if INSTALLED.with(|m| m.borrow().is_some()) {
        return;
    }
    let state = MenuState::default();
    let bar = Menu::new();
    let mut items: HashMap<String, Handle> = HashMap::new();
    for def in model(&state) {
        let mut built: Vec<Box<dyn IsMenuItem>> = Vec::new();
        for entry in &def.entries {
            built.push(match entry {
                Entry::Separator => Box::new(PredefinedMenuItem::separator()),
                Entry::Item(item) => {
                    let (handle, boxed) = menu_item(item);
                    items.insert(id_of(&item.action), handle);
                    boxed
                }
                Entry::System(system) => Box::new(system_item(*system)),
            });
        }
        let refs: Vec<&dyn IsMenuItem> = built.iter().map(|b| b.as_ref()).collect();
        let Ok(submenu) = Submenu::with_items(def.title, true, &refs) else {
            continue;
        };
        if bar.append(&submenu).is_err() {
            continue;
        }
        match def.role {
            Role::Window => submenu.set_as_windows_menu_for_nsapp(),
            Role::Help => submenu.set_as_help_menu_for_nsapp(),
            _ => {}
        }
    }
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some(action) = action_for(&event.id().0) {
            send(action);
        }
    })));
    // The icon's menu shares this handler. The icon also queues every hover and click in a global
    // channel nobody reads; a handler takes them instead of letting that queue grow.
    tray_icon::TrayIconEvent::set_event_handler(Some(|_event: tray_icon::TrayIconEvent| {}));
    bar.init_for_nsapp();
    INSTALLED.with(|m| {
        *m.borrow_mut() = Some(Installed {
            _menu: bar,
            items,
            shown: Some(state),
        });
    });
}

/// Brings the items in line with the window's state. Does nothing when the state is unchanged.
#[cfg(target_os = "macos")]
pub(crate) fn update(state: &MenuState) {
    INSTALLED.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(installed) = cell.as_mut() else {
            return;
        };
        if installed.shown.as_ref() == Some(state) {
            return;
        }
        for menu in model(state) {
            for entry in menu.entries {
                if let Entry::Item(item) = entry
                    && let Some(handle) = installed.items.get(&id_of(&item.action))
                {
                    match handle {
                        Handle::Plain(h) => {
                            h.set_enabled(item.enabled);
                            h.set_text(shown_title(&item));
                        }
                        Handle::Check(h) => {
                            h.set_enabled(item.enabled);
                            h.set_text(shown_title(&item));
                            h.set_checked(item.checked == Some(true));
                        }
                    }
                }
            }
        }
        installed.shown = Some(state.clone());
    });
}

/// The latest service labels, kept by the window thread with the rest of its native menu state.
#[cfg(target_os = "macos")]
pub(super) fn edit_labels(service: u64) -> EditLabels {
    EDIT_LABELS.with(|labels| {
        let current = labels.borrow();
        if current.0 == service {
            current.1.clone()
        } else {
            EditLabels::default()
        }
    })
}

#[cfg(target_os = "macos")]
pub(super) fn update_edit_labels(service: u64, reply: &serde_json::Value) {
    let incoming = EditLabels::from_reply(reply);
    EDIT_LABELS.with(|labels| {
        let mut current = labels.borrow_mut();
        if current.0 != service || !incoming.supported || current.1.revision <= incoming.revision {
            *current = (service, incoming);
        }
    });
}

/// Whether the menu bar is installed: the application has finished launching on this thread.
#[cfg(target_os = "macos")]
pub(crate) fn ready() -> bool {
    INSTALLED.with(|cell| cell.borrow().is_some())
}

/// Makes the next `update` redo every item. A checkmark flips when it is clicked, whatever came of
/// the click; this puts it back to what the window says.
#[cfg(target_os = "macos")]
pub(crate) fn invalidate() {
    INSTALLED.with(|cell| {
        if let Some(installed) = cell.borrow_mut().as_mut() {
            installed.shown = None;
        }
    });
}

/// Titles of the system's ready-made items the bar uses (muda's own words).
#[cfg(target_os = "macos")]
const SYSTEM_TITLES: &[&str] = &["Services", "Show All", "Zoom", "Bring All to Front"];

/// Takes the key equivalent off every item of the main menu that is Seyal's own (the items of the
/// model and the system items it chose), submenus included. Items macOS adds to a menu by itself
/// (Writing Tools, Emoji & Symbols, Enter Full Screen, tab commands...) are the system's, carry
/// the system's shortcuts and are left alone. Returns how many of Seyal's own still have one
/// afterwards, which is 0 unless AppKit refuses; the caller only reports it, never aborts.
#[cfg(target_os = "macos")]
pub(crate) fn clear_key_equivalents() -> usize {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSMenu};
    use objc2_foundation::ns_string;

    fn clear(menu: &NSMenu, ours: &std::collections::HashSet<String>) -> usize {
        let mut left = 0;
        for item in menu.itemArray() {
            let title = item.title().to_string();
            if ours.contains(title.split("    ").next().unwrap_or(&title)) {
                if item.keyEquivalent().length() > 0 {
                    item.setKeyEquivalent(ns_string!(""));
                }
                if item.keyEquivalent().length() > 0 {
                    left += 1;
                }
            }
            if let Some(submenu) = item.submenu() {
                left += clear(&submenu, ours);
            }
        }
        left
    }

    let Some(mtm) = MainThreadMarker::new() else {
        return 0;
    };
    let mut ours: std::collections::HashSet<String> =
        SYSTEM_TITLES.iter().map(|t| (*t).to_owned()).collect();
    ours.insert(about_title());
    // Matching by title is safe: macOS's own items have other titles (the model has no "Enter Full
    // Screen", "Start Dictation" or "Emoji & Symbols"), so none of them is ever touched.
    for menu in model(&MenuState::default()) {
        for entry in menu.entries {
            if let Entry::Item(item) = entry {
                ours.insert(item.title);
            }
        }
    }
    NSApplication::sharedApplication(mtm)
        .mainMenu()
        .map_or(0, |menu| clear(&menu, &ours))
}

/// Switches off the native tab commands macOS adds to View and Window: Seyal has its own tabs.
/// Call on the main thread before the window is created. (Start Dictation and Emoji & Symbols in
/// Edit, and Enter Full Screen in View, stay: switching the first two off takes the user-defaults
/// route, whose objc2 call is `unsafe`, and Seyal has a full-screen command. They carry the
/// system's own shortcuts, which Seyal neither registers nor shows.)
#[cfg(target_os = "macos")]
pub(crate) fn disable_system_additions() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSWindow;

    if let Some(mtm) = MainThreadMarker::new() {
        NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
    }
}

/// Shows a blocking alert for a window that cannot start, so a launch from Finder or the Dock
/// (whose stderr goes nowhere) still tells the person why. Only an app running from its bundle
/// shows it: a bare binary started by a script must exit, not wait for a click. Call on the main
/// thread before the event loop runs.
#[cfg(target_os = "macos")]
pub(crate) fn startup_failure_alert(title: &str, detail: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAlert, NSAlertStyle, NSApplication, NSApplicationActivationPolicy, NSRunningApplication,
    };
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if NSRunningApplication::currentApplication()
        .bundleIdentifier()
        .is_none()
    {
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    #[allow(deprecated, reason = "the replacement `activate` needs macOS 14")]
    app.activateIgnoringOtherApps(true);
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.runModal();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn startup_failure_alert(_title: &str, _detail: &str) {}

#[cfg(not(target_os = "macos"))]
pub(crate) fn disable_system_additions() {}

#[cfg(not(target_os = "macos"))]
pub(crate) fn clear_key_equivalents() -> usize {
    0
}
