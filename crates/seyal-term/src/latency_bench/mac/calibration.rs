//! The known-instant stimulus for the calibration run: a small borderless window of the helper
//! itself whose colour flips at a moment the helper chooses. Capturing it measures the capture
//! and refresh floor with no Seyal code in the path.

use std::{io, time::Duration};

use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEventMask,
    NSRunningApplication, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};

use super::capture::{self, WindowInfo};

const SIZE: f64 = 160.0;

pub(crate) struct Flipper {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    dark: bool,
}

impl Flipper {
    /// Opens the flip window. Must run on the main thread.
    pub(crate) fn open() -> io::Result<Flipper> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| io::Error::other("the calibration window needs the main thread"))?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        let rect = NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(SIZE, SIZE));
        // SAFETY: called on the main thread with a valid frame, a borderless style and a
        // buffered backing store; the window is owned by the returned `Flipper` and closed in
        // `close`. `setReleasedWhenClosed(false)` keeps ownership with `Retained`.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setHasShadow(false);
        window.setOpaque(true);
        window.setBackgroundColor(Some(&NSColor::whiteColor()));
        window.orderFrontRegardless();
        let mut flipper = Flipper {
            mtm,
            window,
            dark: false,
        };
        flipper.pump(Duration::from_millis(300));
        Ok(flipper)
    }

    pub(crate) fn pid(&self) -> i32 {
        std::process::id() as i32
    }

    /// The flip window as a capture target (needs Screen Recording).
    pub(crate) fn target(
        &self,
    ) -> io::Result<(WindowInfo, Retained<objc2_screen_capture_kit::SCWindow>)> {
        capture::find_window(self.pid())?
            .ok_or_else(|| io::Error::other("the calibration window is not capturable"))
    }

    /// Flips the colour and forces the window to draw it at once.
    pub(crate) fn flip(&mut self) {
        self.dark = !self.dark;
        let colour = if self.dark {
            NSColor::blackColor()
        } else {
            NSColor::whiteColor()
        };
        self.window.setBackgroundColor(Some(&colour));
        self.window.display();
    }

    /// Serves window-system events for `duration` (the only wait that keeps the window live).
    pub(crate) fn pump(&mut self, duration: Duration) {
        let app = NSApplication::sharedApplication(self.mtm);
        let until = NSDate::dateWithTimeIntervalSinceNow(duration.as_secs_f64());
        // SAFETY: the mode constant is a valid run-loop mode string and `until` a live date;
        // runs on the main thread (guaranteed by the marker).
        while let Some(event) = unsafe {
            app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                NSDefaultRunLoopMode,
                true,
            )
        } {
            app.sendEvent(&event);
        }
    }

    pub(crate) fn close(self) {
        self.window.close();
    }
}

/// Brings the process `pid` to the front so key events posted to it reach its key window.
pub(crate) fn activate(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid).is_some_and(|app| {
        #[allow(
            deprecated,
            reason = "the only activation call that also works before macOS 14"
        )]
        app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::ActivateAllWindows)
    })
}
