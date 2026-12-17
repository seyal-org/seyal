//! macOS menu bar. `menu_model.rs` says what the menus hold; this file turns that into the real
//! menu bar with `muda` (a safe Rust menu API, so this crate adds no `unsafe`).
//!
//! A click arrives on AppKit's main thread; the handler only posts a `UserEvent` to the winit loop,
//! which runs the action on the UI thread like any other event. Items carry no key equivalent (see
//! `menu_model.rs`). Cmd+Q is freed from the Quit item so the window sees it as a key press and can
//! ask what to do with running work (`quit_flow.rs`). The Quit item itself stays, so the menu bar
//! still reads "Quit Seyal"; choosing it, or Dock > Quit, still ends this window's process
//! directly, which leaves the service and its shells running.

#[cfg(target_os = "macos")]
use super::menu_model::{Entry, MenuAction, MenuState, Role, System, action_for, id_of, model};

/// The installed menu bar. Its one owner is this thread (AppKit's main thread); AppKit holds only
/// what it was handed.
#[cfg(target_os = "macos")]
struct Installed {
    _menu: muda::Menu,
    items: std::collections::HashMap<String, muda::MenuItem>,
    /// The last state shown, so an unchanged state touches nothing.
    shown: MenuState,
}

#[cfg(target_os = "macos")]
thread_local! {
    static INSTALLED: std::cell::RefCell<Option<Installed>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_os = "macos")]
fn system_item(system: System, name: &str) -> muda::PredefinedMenuItem {
    use muda::PredefinedMenuItem as P;
    match system {
        System::About => P::about(Some(&format!("About {name}")), None),
        System::Services => P::services(None),
        System::Hide => P::hide(Some(&format!("Hide {name}"))),
        System::HideOthers => P::hide_others(None),
        System::ShowAll => P::show_all(None),
        System::Quit => P::quit(Some(&format!("Quit {name}"))),
        System::Minimize => P::minimize(None),
        System::Zoom => P::zoom(None),
        System::BringAllToFront => P::bring_all_to_front(None),
    }
}

/// Installs the menu bar once and sends each Seyal item's action to `send`. Call on the main
/// thread after the application has finished launching (the first `resumed`).
#[cfg(target_os = "macos")]
pub(crate) fn install(send: impl Fn(MenuAction) + Send + Sync + 'static) {
    use muda::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use std::collections::HashMap;
    use std::sync::Arc;

    if INSTALLED.with(|m| m.borrow().is_some()) {
        return;
    }
    let name = app_name();
    let state = MenuState::default();
    let bar = Menu::new();
    let mut items: HashMap<String, MenuItem> = HashMap::new();
    for def in model(&state) {
        let mut built: Vec<Box<dyn IsMenuItem>> = Vec::new();
        for entry in &def.entries {
            built.push(match entry {
                Entry::Separator => Box::new(PredefinedMenuItem::separator()),
                Entry::Item(item) => {
                    let id = id_of(item.action);
                    let made = MenuItem::with_id(id.clone(), &item.title, item.enabled, None);
                    items.insert(id, made.clone());
                    Box::new(made)
                }
                Entry::System(system) => Box::new(system_item(*system, &name)),
            });
        }
        let refs: Vec<&dyn IsMenuItem> = built.iter().map(|b| b.as_ref()).collect();
        let title = if def.role == Role::App {
            name.as_str()
        } else {
            def.title
        };
        let Ok(submenu) = Submenu::with_items(title, true, &refs) else {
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
    bar.init_for_nsapp();
    INSTALLED.with(|m| {
        *m.borrow_mut() = Some(Installed {
            _menu: bar,
            items,
            shown: state,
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
        if installed.shown == *state {
            return;
        }
        for menu in model(state) {
            for entry in menu.entries {
                if let Entry::Item(item) = entry
                    && let Some(handle) = installed.items.get(&id_of(item.action))
                {
                    if handle.is_enabled() != item.enabled {
                        handle.set_enabled(item.enabled);
                    }
                    if handle.text() != item.title {
                        handle.set_text(&item.title);
                    }
                }
            }
        }
        installed.shown = state.clone();
    });
}

/// The name the system menu already shows ("Quit <name>"), so the labels stay the same.
#[cfg(target_os = "macos")]
fn app_name() -> String {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;

    let quit_title = MainThreadMarker::new().and_then(|mtm| {
        let menu = NSApplication::sharedApplication(mtm).mainMenu()?;
        menu.itemArray().iter().find_map(|top| {
            top.submenu()?.itemArray().iter().find_map(|item| {
                (item.action() == Some(sel!(terminate:))).then(|| item.title().to_string())
            })
        })
    });
    quit_title
        .and_then(|t| t.strip_prefix("Quit ").map(str::to_owned))
        .unwrap_or_else(|| "Seyal".to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn release_quit_shortcut() {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::ns_string;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return;
    };
    for top in menu.itemArray() {
        let Some(submenu) = top.submenu() else {
            continue;
        };
        for item in submenu.itemArray() {
            if item.action() == Some(sel!(terminate:)) {
                item.setKeyEquivalent(ns_string!(""));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn release_quit_shortcut() {}
