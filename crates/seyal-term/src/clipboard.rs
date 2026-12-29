pub(crate) struct ImageData {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// Why the system clipboard could not be read or written, worded for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipboardError(String);

impl ClipboardError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub(crate) trait Clipboard {
    fn get_text(&mut self) -> Result<String, ClipboardError>;
    fn get_image(&mut self) -> Result<ImageData, ClipboardError>;
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError>;
}

/// The system clipboard, through one handle for the whole process. On X11 and Wayland the
/// program that set the text keeps serving it, so a handle dropped after each write loses the
/// text as soon as the next paste asks for it; on macOS and Windows a long-lived handle costs
/// nothing. A handle that has gone stale (the display connection closed) is dropped and the
/// call is tried once more on a new one.
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct SystemClipboard;

#[cfg_attr(test, allow(dead_code))]
static SYSTEM: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);

#[cfg_attr(test, allow(dead_code))]
impl SystemClipboard {
    fn with<T>(
        what: &str,
        mut call: impl FnMut(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, ClipboardError> {
        let mut held = SYSTEM
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut last = String::new();
        for _ in 0..2 {
            if held.is_none() {
                match arboard::Clipboard::new() {
                    Ok(clipboard) => *held = Some(clipboard),
                    Err(error) => {
                        last = error.to_string();
                        continue;
                    }
                }
            }
            match held.as_mut().map(&mut call) {
                Some(Ok(value)) => return Ok(value),
                Some(Err(
                    error @ (arboard::Error::ContentNotAvailable
                    | arboard::Error::ConversionFailure),
                )) => {
                    // Nothing wrong with the handle: the clipboard holds no such content.
                    return Err(ClipboardError::new(format!("{what}: {error}")));
                }
                Some(Err(error)) => {
                    last = error.to_string();
                    *held = None;
                }
                None => {}
            }
        }
        Err(ClipboardError::new(format!("{what}: {last}")))
    }
}

impl Clipboard for SystemClipboard {
    fn get_text(&mut self) -> Result<String, ClipboardError> {
        Self::with("Failed to get text from clipboard", |c| c.get_text())
    }

    fn get_image(&mut self) -> Result<ImageData, ClipboardError> {
        Self::with("Failed to get image from clipboard", |c| c.get_image()).map(|image| ImageData {
            width: image.width,
            height: image.height,
            bytes: image.bytes.to_vec(),
        })
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        Self::with("Failed to set the clipboard", |c| {
            c.set_text(text.to_owned())
        })
    }
}

/// What the app uses. Tests get an in-memory stand-in per thread, so no test reads or replaces
/// the person's clipboard; `SystemClipboard` has its own ignored test that does.
#[cfg(not(test))]
pub(crate) struct RealClipboard;

#[cfg(not(test))]
impl Clipboard for RealClipboard {
    fn get_text(&mut self) -> Result<String, ClipboardError> {
        SystemClipboard.get_text()
    }

    fn get_image(&mut self) -> Result<ImageData, ClipboardError> {
        SystemClipboard.get_image()
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        SystemClipboard.set_text(text)
    }
}

#[cfg(test)]
thread_local! {
    static STAND_IN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static STAND_IN_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct RealClipboard;

#[cfg(test)]
impl RealClipboard {
    /// The text the app last put on the stand-in clipboard on this thread.
    pub(crate) fn peek() -> Option<String> {
        STAND_IN.with(|text| text.borrow().clone())
    }

    /// Makes the stand-in refuse writes, as a system clipboard that is not reachable does.
    pub(crate) fn refuse_writes(refuse: bool) {
        STAND_IN_FAILS.with(|fails| fails.set(refuse));
    }

    pub(crate) fn reset() {
        STAND_IN.with(|text| *text.borrow_mut() = None);
        Self::refuse_writes(false);
    }
}

#[cfg(test)]
impl Clipboard for RealClipboard {
    fn get_text(&mut self) -> Result<String, ClipboardError> {
        Self::peek().ok_or_else(|| ClipboardError::new("No text in clipboard"))
    }

    fn get_image(&mut self) -> Result<ImageData, ClipboardError> {
        Err(ClipboardError::new("No image in clipboard"))
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        if STAND_IN_FAILS.with(std::cell::Cell::get) {
            return Err(ClipboardError::new("the clipboard is not reachable"));
        }
        STAND_IN.with(|stored| *stored.borrow_mut() = Some(text.to_owned()));
        Ok(())
    }
}

/// The private directory pasted images are saved in.
pub(crate) fn paste_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("{}-paste", seyal_client::channel::DIR))
}

pub(crate) fn save_image(paste_dir: &std::path::Path, image: &ImageData) -> Result<String, String> {
    std::fs::create_dir_all(paste_dir)
        .map_err(|e| format!("Failed to create paste directory: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(paste_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Failed to set directory permissions: {e}"))?;
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("Failed to get time: {e}"))?;
    let filename = format!("paste_{}.png", now.as_nanos());
    let filepath = paste_dir.join(&filename);

    let mut encoder = png::Encoder::new(
        std::fs::File::create(&filepath).map_err(|e| format!("Failed to create file: {e}"))?,
        image.width as u32,
        image.height as u32,
    );
    // The clipboard hands over RGBA8; the encoder defaults to 8-bit grayscale, which rejects it.
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("Failed to write PNG header: {e}"))?;
    writer
        .write_image_data(&image.bytes)
        .map_err(|e| format!("Failed to write PNG data: {e}"))?;
    // Finish explicitly so a failed write of the closing chunk is an error, not a truncated file.
    writer
        .finish()
        .map_err(|e| format!("Failed to finish PNG: {e}"))?;

    filepath
        .to_str()
        .map(str::to_string)
        .ok_or_else(|| "Invalid file path".to_string())
}

#[cfg(test)]
pub struct FakeClipboard {
    pub text: Option<String>,
    pub image: Option<ImageData>,
}

#[cfg(test)]
impl Clipboard for FakeClipboard {
    fn get_text(&mut self) -> Result<String, ClipboardError> {
        self.text
            .take()
            .ok_or_else(|| ClipboardError::new("No text in clipboard"))
    }

    fn get_image(&mut self) -> Result<ImageData, ClipboardError> {
        self.image
            .take()
            .ok_or_else(|| ClipboardError::new("No image in clipboard"))
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.text = Some(text.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fake_clipboard_text() {
        let mut clipboard = FakeClipboard {
            text: Some("hello".to_string()),
            image: None,
        };
        assert_eq!(clipboard.get_text().unwrap(), "hello");
        assert!(clipboard.get_text().is_err());
        clipboard.set_text("copied").unwrap();
        assert_eq!(clipboard.get_text().unwrap(), "copied");
    }

    #[test]
    fn test_fake_clipboard_image() {
        let image_data = ImageData {
            width: 2,
            height: 2,
            bytes: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 128, 128, 128, 255,
            ],
        };
        let mut clipboard = FakeClipboard {
            text: None,
            image: Some(image_data),
        };
        let retrieved = clipboard.get_image().unwrap();
        assert_eq!(retrieved.width, 2);
        assert_eq!(retrieved.height, 2);
        assert!(clipboard.get_image().is_err());
    }
}

/// Real system clipboard round trip. It replaces what the person has copied, so it only runs when
/// asked for: `cargo test -p seyal-term -- --ignored system_clipboard` on a machine with a
/// desktop session (macOS, Windows, X11 or Wayland).
#[cfg(test)]
mod system_tests {
    use super::*;

    #[test]
    #[ignore = "replaces the system clipboard; run with --ignored on a desktop session"]
    fn system_clipboard_round_trips_multiline_unicode_text_through_one_handle() {
        let text =
            "line one\n\tTab, \u{e9}\u{65e5}\u{672c}\u{1f600}, trailing newline\n".repeat(200);
        let mut clipboard = SystemClipboard;
        clipboard
            .set_text(&text)
            .expect("the system clipboard accepts text");
        // A second, unrelated handle sees it too: the text is on the system clipboard, not
        // in this handle.
        let read = arboard::Clipboard::new()
            .and_then(|mut other| other.get_text())
            .expect("another handle reads the text");
        assert_eq!(read, text);
        assert_eq!(clipboard.get_text().unwrap(), text);
        clipboard.set_text("second").unwrap();
        assert_eq!(clipboard.get_text().unwrap(), "second");
    }
}

#[cfg(test)]
mod save_image_tests {
    use super::*;

    #[test]
    fn a_clipboard_image_is_saved_as_a_readable_png() {
        let (width, height) = (3, 2);
        let bytes: Vec<u8> = (0..width * height)
            .flat_map(|i| [i as u8 * 40, 255 - i as u8 * 40, 7, 255])
            .collect();
        let dir = crate::test_support::root().join(format!("paste-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&dir);
        let path = save_image(
            &dir,
            &ImageData {
                width,
                height,
                bytes: bytes.clone(),
            },
        )
        .expect("an RGBA clipboard image saves");
        let mut reader =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
                .read_info()
                .unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        let _ = crate::test_support::remove_own(&dir);
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(&out[..info.buffer_size()], &bytes[..]);
    }
}
