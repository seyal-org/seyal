//! Key events posted to one process with `CGEventPostToPid`. Requires the Accessibility grant;
//! the events never go to the system-wide event stream, only to the target process.

use std::io;

use objc2_core_graphics::CGEvent;

/// Posts one key down or key up to `pid`. `ch` is attached as the event's text so the typed
/// character does not depend on the keyboard layout of the session.
pub(crate) fn post_key(pid: i32, keycode: u16, ch: Option<char>, down: bool) -> io::Result<()> {
    let event = CGEvent::new_keyboard_event(None, keycode, down)
        .ok_or_else(|| io::Error::other("the system refused to create a keyboard event"))?;
    if let Some(ch) = ch {
        let mut units = [0u16; 2];
        let text = ch.encode_utf16(&mut units);
        // SAFETY: `text` points at `text.len()` initialised UTF-16 units that outlive the call;
        // CoreGraphics copies them and keeps no pointer. `event` is a live keyboard event.
        unsafe {
            CGEvent::keyboard_set_unicode_string(Some(&event), text.len() as u64, text.as_ptr())
        };
    }
    CGEvent::post_to_pid(pid, Some(&event));
    Ok(())
}

/// A full key press: down then up.
pub(crate) fn tap(pid: i32, keycode: u16, ch: Option<char>) -> io::Result<()> {
    post_key(pid, keycode, ch, true)?;
    post_key(pid, keycode, ch, false)
}
