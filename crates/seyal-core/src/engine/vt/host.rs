//! What the engine may ask of Seyal while it reads output, and what of its answers reaches the
//! PTY. An answer is typed into the program's input, so only answers Seyal stands behind go on.

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use libghostty_vt::{
    Terminal,
    effect::{
        ClipboardLocation, ClipboardWrite, ConformanceLevel, DeviceAttributeFeature,
        DeviceAttributes, DeviceType, OnBell, OnClipboardWrite, OnDeviceAttributes, OnPtyWrite,
        OnSize, OnXtversion, PrimaryDeviceAttributes, Replied, SecondaryDeviceAttributes,
        TertiaryDeviceAttributes,
    },
    report::SizeReportSize,
};

use crate::engine::api::{MAX_CLIPBOARD_BYTES, MAX_CLIPBOARD_QUEUE};

/// What `CSI > q` answers: Seyal's own name, never another product's.
const XTVERSION: &str = concat!("seyal ", env!("CARGO_PKG_VERSION"));

/// Shared with the `VtEngine` that owns the terminal. The engine calls these while it is being
/// fed, on the same thread; a panic must not unwind into its C frames.
pub(super) struct Host {
    pub(super) replies: Rc<RefCell<Vec<u8>>>,
    pub(super) bell: Rc<Cell<bool>>,
    pub(super) clipboard: Rc<RefCell<Vec<String>>>,
    pub(super) size: Rc<Cell<Option<SizeReportSize>>>,
}

/// What of one engine answer is typed into the PTY.
///
/// - An OSC answer is only a colour (OSC 4, 5, 10 to 19 and 21). The window title
///   (`ESC ] l <title> ESC \`, CSI 21 t) is text a program chose, and could hold a command line;
///   the others (clipboard, notifications, drag and drop, program status) belong to features that
///   are off.
/// - A DCS answer is only Seyal's version (`ESC P > |`) or the unit id (`ESC P ! |`). The others
///   the engine knows (settings, terminal capabilities, screen and memory checksums) would
///   describe the engine's own terminal entry or the screen, and Seyal does not offer them.
/// - Visibility (`CSI ? 999`) is not tracked, so there is no answer.
/// - Modes that need something Seyal does not do are answered as unknown rather than supported.
fn allowed(reply: &[u8]) -> &[u8] {
    match reply {
        [0x1b, b']', rest @ ..] if !is_colour(rest) => b"",
        [0x1b, b'P', b'>' | b'!', b'|', ..] => reply,
        [0x1b, b'P', ..] => b"",
        _ if reply.starts_with(b"\x1b[?999;") => b"",
        _ if reply.starts_with(b"\x1b[?2033;") => b"\x1b[?2033;0$y",
        _ if reply.starts_with(b"\x1b[?5522;") => b"\x1b[?5522;0$y",
        _ if reply.starts_with(b"\x1b[?9001;") => b"\x1b[?9001;0$y",
        _ => reply,
    }
}

/// Whether the OSC with this body is one that reports colours.
fn is_colour(body: &[u8]) -> bool {
    let number = body.split(|&b| b == b';').next().unwrap_or_default();
    matches!(number, b"4" | b"5" | b"21" | [b'1', b'0'..=b'9'])
}

impl OnPtyWrite for Host {
    fn on_pty_write<'t>(&mut self, _: &'t Terminal<'_>, data: &'t [u8]) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.replies.borrow_mut().extend_from_slice(allowed(data));
        }));
    }
}

impl OnXtversion for Host {
    fn on_xtversion<'t>(&mut self, _: &'t Terminal<'_>) -> Option<&'t [u8]> {
        Some(XTVERSION.as_bytes())
    }
}

impl OnBell for Host {
    fn on_bell(&mut self, _: &Terminal<'_>) {
        self.bell.set(true);
    }
}

impl OnClipboardWrite for Host {
    fn on_clipboard_write<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        write: ClipboardWrite<'t>,
    ) -> Replied {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if write.location() != ClipboardLocation::Standard {
                return;
            }
            for c in write.contents() {
                let mut queue = self.clipboard.borrow_mut();
                if c.mime == b"text/plain"
                    && !c.data.is_empty()
                    && c.data.len() <= MAX_CLIPBOARD_BYTES
                    && queue.len() < MAX_CLIPBOARD_QUEUE
                    && let Ok(text) = std::str::from_utf8(c.data)
                {
                    queue.push(text.to_owned());
                }
            }
        }));
        write.reply(Ok(())).finish()
    }
}

impl OnDeviceAttributes for Host {
    // Full-screen programs such as vim wait for this reply at start-up.
    fn on_device_attributes(&mut self, _: &Terminal<'_>) -> Option<DeviceAttributes> {
        Some(DeviceAttributes {
            primary: PrimaryDeviceAttributes::new(
                ConformanceLevel::VT220,
                &[DeviceAttributeFeature::ANSI_COLOR],
            ),
            secondary: SecondaryDeviceAttributes {
                device_type: DeviceType::VT220,
                firmware_version: 1,
                rom_cartridge: 0,
            },
            tertiary: TertiaryDeviceAttributes { unit_id: 0 },
        })
    }
}

impl OnSize for Host {
    fn on_size(&mut self, _: &Terminal<'_>) -> Option<SizeReportSize> {
        self.size.get()
    }
}
