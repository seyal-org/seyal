pub(crate) struct ImageData {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

pub(crate) trait Clipboard {
    fn get_text(&mut self) -> Result<String, String>;
    fn get_image(&mut self) -> Result<ImageData, String>;
    fn set_text(&mut self, text: &str) -> Result<(), String>;
}

pub(crate) struct RealClipboard;

impl Clipboard for RealClipboard {
    fn get_text(&mut self) -> Result<String, String> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("Failed to access clipboard: {e}"))?;
        clipboard
            .get_text()
            .map_err(|e| format!("Failed to get text from clipboard: {e}"))
    }

    fn get_image(&mut self) -> Result<ImageData, String> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("Failed to access clipboard: {e}"))?;
        let arboard_image = clipboard
            .get_image()
            .map_err(|e| format!("Failed to get image from clipboard: {e}"))?;
        Ok(ImageData {
            width: arboard_image.width,
            height: arboard_image.height,
            bytes: arboard_image.bytes.to_vec(),
        })
    }

    fn set_text(&mut self, text: &str) -> Result<(), String> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("Failed to access clipboard: {e}"))?;
        clipboard
            .set_text(text.to_owned())
            .map_err(|e| format!("Failed to put text on the clipboard: {e}"))
    }
}

/// The private directory pasted images are saved in.
pub(crate) fn paste_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("seyal-paste")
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
    fn get_text(&mut self) -> Result<String, String> {
        self.text
            .take()
            .ok_or_else(|| "No text in clipboard".to_string())
    }

    fn get_image(&mut self) -> Result<ImageData, String> {
        self.image
            .take()
            .ok_or_else(|| "No image in clipboard".to_string())
    }

    fn set_text(&mut self, text: &str) -> Result<(), String> {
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
