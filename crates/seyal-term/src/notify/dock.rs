//! The number on the Dock icon: what needs you, counted by the same function as the bell
//! (`App::attention_count`). Nothing is shown for zero. The window process owns the icon, so the
//! number is there while the window runs and goes with it.

use std::cell::RefCell;

thread_local! {
    /// The label last given to the Dock, so an unchanged count costs nothing.
    static SHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The label for `count`: nothing for zero, the number otherwise (99+ past two digits).
pub(crate) fn label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".into()),
    }
}

/// Shows `count` on the Dock icon.
pub(crate) fn show(count: usize) {
    let label = label(count);
    let changed = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        (*shown != label).then(|| *shown = label.clone()).is_some()
    });
    if changed {
        apply(label.as_deref());
    }
}

/// The label now on the icon, for tests.
#[cfg(test)]
pub(crate) fn shown() -> Option<String> {
    SHOWN.with(|shown| shown.borrow().clone())
}

/// Puts the label on the icon. Tests never touch the real Dock.
#[cfg(all(target_os = "macos", not(test)))]
fn apply(label: Option<&str>) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let text = label.map(NSString::from_str);
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(text.as_deref());
}

#[cfg(any(not(target_os = "macos"), test))]
fn apply(_label: Option<&str>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_the_count_and_nothing_for_zero() {
        assert_eq!(label(0), None);
        assert_eq!(label(3).as_deref(), Some("3"));
        assert_eq!(label(250).as_deref(), Some("99+"));
    }
}
