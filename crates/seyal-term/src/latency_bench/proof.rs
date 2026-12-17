//! `--save-proof`: PNG encoding of the few synthetic frames of the calibration window (a flat
//! white then black window the helper itself draws). No Seyal frame is ever encoded or saved.

use std::io;

use crate::diff::Frame;

/// Encodes a BGRA frame as an RGB PNG.
pub(crate) fn encode_png(frame: &Frame) -> io::Result<Vec<u8>> {
    if !frame.is_consistent() {
        return Err(io::Error::other("inconsistent frame"));
    }
    let mut rgb = Vec::with_capacity(frame.width * frame.height * 3);
    for y in 0..frame.height {
        let row = &frame.data[y * frame.stride..y * frame.stride + frame.width * 4];
        for px in row.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, frame.width as u32, frame.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgb))
        .map_err(io::Error::other)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synthetic_frame_round_trips_through_png() {
        // 3x2, padded rows; blue then red pixels in BGRA.
        let mut data = vec![0u8; 16 * 2];
        for (i, px) in [[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 255]]
            .iter()
            .enumerate()
        {
            data[i * 4..i * 4 + 4].copy_from_slice(px);
        }
        let frame = Frame {
            data: &data,
            width: 3,
            height: 2,
            stride: 16,
        };
        let bytes = encode_png(&frame).expect("png");
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().expect("header");
        let mut buf = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut buf).expect("decode");
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(&buf[..9], &[0, 0, 255, 255, 0, 0, 0, 255, 0]); // RGB of the three pixels
    }

    #[test]
    fn inconsistent_frames_are_refused() {
        let frame = Frame {
            data: &[0; 4],
            width: 3,
            height: 2,
            stride: 12,
        };
        assert!(encode_png(&frame).is_err());
    }
}
