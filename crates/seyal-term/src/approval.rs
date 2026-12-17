//! The text bound the request card relies on (issue #55, SEC-F19-04). A person must see the whole
//! of what they approve: every line of a request's detail, none cut by an ellipsis. Text is shown
//! as printable ASCII only (`escape`), laid out at `advance()` pixels per character, an upper
//! bound of any ASCII glyph, so a row laid out to fit is never ellipsized. The card layout is in
//! `request_layout.rs`; when it does not fit the window the card refuses Allow and the request is
//! answered where it can be read in full (`seyal-term --ctl request.list`, `request.answer`; the
//! same as `seyalctl` in a build that ships it).

/// Text size of detail rows.
pub(super) const SIZE: f32 = 13.0;
/// Pixels reserved for every character of a row. Rows only ever hold printable ASCII (see
/// [`escape`]), so a row laid out to fit is never ellipsized by the renderer as long as no ASCII
/// glyph of the face in use is wider than this many em. Measured widest glyph: macOS faces about
/// 1.0 em (`%` is 13.0 px at 13 px), DejaVu Sans Bold `W` 1.103 em. 1.2 em keeps a margin over
/// those, and the renderer measures the face it really loads at start-up ([`note_measured_em`],
/// with a 2% margin for kerning). The measurement is not the guarantee: if the renderer still has
/// to cut an approval row (a face that changes, shaping that differs from the measurement), it
/// reports the frame and the request cannot be answered from it (`UiRenderer::approval_clipped`).
pub(super) const ADVANCE_EM: f32 = 1.2;

/// The widest printable ASCII glyph, in em, measured in the loaded UI face (bits of an `f32`; 0 =
/// not measured, e.g. no face found).
static MEASURED_EM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Records the measured widest glyph of the UI face. Only a larger value than before is kept.
pub(super) fn note_measured_em(em: f32) {
    if em.is_finite() && em > 0.0 {
        MEASURED_EM.fetch_max(em.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Pixels reserved for each character: the larger of the constant bound and the measured face.
/// (Positive finite floats order like their bits, so `fetch_max` on the bits is a float max.)
pub(super) fn advance() -> f32 {
    advance_for(f32::from_bits(
        MEASURED_EM.load(std::sync::atomic::Ordering::Relaxed),
    ))
}

/// Each printable ASCII glyph's own width in em (the larger of normal and semibold), measured in
/// the loaded UI face at start-up (bits of an `f32`; 0 = not measured). With it a row is laid out
/// at the glyphs' real widths plus a margin instead of the widest glyph for every character. The
/// renderer still reports a row it had to cut, and then nothing can be allowed.
static GLYPH_EM: [std::sync::atomic::AtomicU32; 95] =
    [const { std::sync::atomic::AtomicU32::new(0) }; 95];

/// Records measured widths for `' '..='~'` in order. Only larger values than before are kept.
pub(super) fn note_glyph_ems(ems: &[f32]) {
    for (slot, em) in GLYPH_EM.iter().zip(ems) {
        if em.is_finite() && *em > 0.0 {
            slot.fetch_max(em.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Margin over a measured glyph for kerning, contextual shaping and rounding.
const GLYPH_MARGIN: f32 = 1.08;

/// Pixels reserved for `c` at text size `size`. A glyph measured in the loaded face takes its own
/// width; any other (or before measurement) takes the constant upper bound of every glyph.
pub(super) fn char_px(c: char, size: f32) -> f32 {
    let bound = advance() * size / SIZE;
    if (' '..='~').contains(&c) {
        let em = f32::from_bits(
            GLYPH_EM[(c as u32 - ' ' as u32) as usize].load(std::sync::atomic::Ordering::Relaxed),
        );
        if em > 0.0 {
            return (em * GLYPH_MARGIN * size).min(bound);
        }
    }
    bound
}

/// The measured width of `c` at `size` in the loaded UI face, with the same margin as
/// [`char_px`]; `None` before the face was measured or for a character outside printable ASCII.
pub(super) fn glyph_px(c: char, size: f32) -> Option<f32> {
    if !(' '..='~').contains(&c) {
        return None;
    }
    let em = f32::from_bits(
        GLYPH_EM[(c as u32 - ' ' as u32) as usize].load(std::sync::atomic::Ordering::Relaxed),
    );
    (em > 0.0).then_some(em * GLYPH_MARGIN * size)
}

/// Margin over the measured glyph for kerning and contextual shaping.
const MEASURE_MARGIN: f32 = 1.02;

fn advance_for(measured_em: f32) -> f32 {
    SIZE * ADVANCE_EM.max(measured_em * MEASURE_MARGIN)
}
/// Printable ASCII passes; everything else (control, zero-width, bidirectional, combining, wide
/// scripts, emoji: anything whose width or order a renderer could surprise us with) is shown as
/// its code point `<U+XXXX>`, which is ASCII too and so has a bounded width.
pub(super) fn escape(c: char) -> Option<String> {
    (!(' '..='~').contains(&c)).then(|| format!("<U+{:04X}>", c as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face wider than the constant bound (measured at start-up) makes rows narrower, never
    /// wider than the panel: the guarantee follows the face.
    #[test]
    fn a_wider_measured_face_raises_the_bound_and_never_lowers_it() {
        assert_eq!(
            advance_for(0.0),
            SIZE * ADVANCE_EM,
            "unmeasured: the constant"
        );
        assert_eq!(
            advance_for(1.0),
            SIZE * ADVANCE_EM,
            "a narrow face never lowers the bound"
        );
        assert_eq!(advance_for(1.5), SIZE * 1.5 * MEASURE_MARGIN);
    }

    #[test]
    fn characters_with_unbounded_or_surprising_width_are_escaped_to_ascii() {
        for c in [
            '\u{A9C5}',
            '\u{12219}',
            '\u{FDFD}',
            '\u{4E2D}',
            '\u{1F600}',
            '\u{301}',
            '\u{202E}',
            '\t',
        ] {
            let e = escape(c).expect("escaped");
            assert!(e.is_ascii() && e.starts_with("<U+"), "{e}");
        }
        assert_eq!(escape('a'), None);
        assert_eq!(escape('~'), None);
    }
}
