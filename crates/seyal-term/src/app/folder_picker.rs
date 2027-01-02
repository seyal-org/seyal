//! The platform's folder chooser, for the "Choose…" button of a folder field. Only macOS has one
//! here (through the Rust AppKit bindings); elsewhere the field stays a text box and `choose`
//! answers `None`. The chooser is application-modal and runs on the main thread, as AppKit
//! requires; it returns when the person picks a folder or cancels.

/// Asks for a folder, starting at `start` when that names a folder. `None` when cancelled or
/// when the platform has no chooser.
#[cfg(target_os = "macos")]
pub(super) fn choose(start: &str) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setCanCreateDirectories(true);
    panel.setAllowsMultipleSelection(false);
    panel.setPrompt(Some(&NSString::from_str("Choose")));
    if std::path::Path::new(start).is_dir() {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(start), true);
        panel.setDirectoryURL(Some(&url));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel.URL()?.path().map(|p| p.to_string())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn choose(_start: &str) -> Option<String> {
    None
}

/// Asks for a file, starting in the folder of `start` when that names a file or folder. `None`
/// when cancelled or when the platform has no chooser.
#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn choose_file(start: &str) -> Option<String> {
    let dir = std::path::Path::new(start)
        .parent()
        .filter(|p| p.is_dir())
        .and_then(|d| d.to_str());
    choose_file_in(dir, false)
}

/// Asks for a file, starting in `dir` (a folder), with hidden files shown when `hidden` is set.
#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn choose_file_in(dir: Option<&str>, hidden: bool) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(false);
    panel.setCanChooseFiles(true);
    panel.setAllowsMultipleSelection(false);
    panel.setShowsHiddenFiles(hidden);
    panel.setPrompt(Some(&NSString::from_str("Choose")));
    if let Some(dir) = dir {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(dir), true);
        panel.setDirectoryURL(Some(&url));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel.URL()?.path().map(|p| p.to_string())
}
