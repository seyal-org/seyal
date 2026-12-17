//! macOS: frees Cmd+Q from the app menu so the window sees it as a key press and can ask what to
//! do with running work (`quit_flow.rs`). The menu item itself stays, so the menu bar still reads
//! "Quit Seyal"; choosing it, or Dock > Quit, still ends this window's process directly, which
//! leaves the service and its shells running.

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
