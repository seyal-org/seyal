//! What the approval popover shows (issue #55, SEC-F19-04). A person must see the whole of what
//! they approve: every line of a request's detail (a plugin lists each hook, action and
//! migration, one per line), none cut by an ellipsis. The detail is laid out here as plain rows;
//! when the rows do not fit the window the GUI refuses to approve and the request is answered
//! where it can be read in full (`seyal-term --ctl request.list`, `request.answer`; the same as `seyalctl` in a build that ships it).

/// Height of one detail row in logical pixels.
pub(super) const ROW_H: f32 = 20.0;
/// Text size of detail rows.
pub(super) const SIZE: f32 = 13.0;
/// Rows never shown beyond this, however tall the window.
const MAX_ROWS: usize = 28;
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

/// Margin over the measured glyph for kerning and contextual shaping.
const MEASURE_MARGIN: f32 = 1.02;

fn advance_for(measured_em: f32) -> f32 {
    SIZE * ADVANCE_EM.max(measured_em * MEASURE_MARGIN)
}
/// Height around the detail rows: heading, title, buttons, footer and padding.
pub(super) const CHROME_H: f32 = 55.0 + 8.0 + 30.0 + 5.0 + 26.0 + 3.0 + 28.0 + 16.0;

/// The title and detail as rows of text, and whether all of it is shown.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Review {
    pub title: String,
    pub rows: Vec<String>,
    pub reviewable: bool,
}

/// Printable ASCII passes; everything else (control, zero-width, bidirectional, combining, wide
/// scripts, emoji: anything whose width or order a renderer could surprise us with) is shown as
/// its code point `<U+XXXX>`, which is ASCII too and so has a bounded width.
pub(super) fn escape(c: char) -> Option<String> {
    (!(' '..='~').contains(&c)).then(|| format!("<U+{:04X}>", c as u32))
}

/// Rows that fit a window of `window_h` logical pixels.
pub(super) fn capacity(window_h: f32) -> usize {
    let room = window_h - 2.0 * 16.0 - CHROME_H;
    if room < ROW_H {
        0
    } else {
        ((room / ROW_H) as usize).min(MAX_ROWS)
    }
}

/// Lays `detail` out in rows `text_w` pixels wide for a window `window_h` tall. Each source line
/// is a row (or several when wrapped), blank lines are kept, nothing is dropped. The title must
/// fit one row too; anything that does not fit, or any doubt, makes it not reviewable.
pub(super) fn review(title: &str, detail: &str, text_w: f32, window_h: f32) -> Review {
    review_with(advance(), title, detail, text_w, window_h)
}

fn review_with(advance: f32, title: &str, detail: &str, text_w: f32, window_h: f32) -> Review {
    let piece = |c: char| escape(c).unwrap_or_else(|| c.to_string());
    let width = |p: &str| p.chars().count() as f32 * advance;
    let title: String = title.chars().map(piece).collect();
    // The title is drawn at 15 px (semibold) in a band as wide as the rows plus their gutters.
    let title_fits = width(&title) * (15.0 / SIZE) <= text_w + 24.0;
    let mut rows = Vec::new();
    for line in detail.split('\n') {
        let mut row = String::new();
        let mut used = 0.0;
        for c in line.chars() {
            let p = piece(c);
            let w = width(&p);
            if used + w > text_w && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
                used = 0.0;
            }
            row.push_str(&p);
            used += w;
        }
        rows.push(row);
    }
    let reviewable = text_w >= advance * 12.0 && title_fits && rows.len() <= capacity(window_h);
    Review {
        title,
        rows,
        reviewable,
    }
}

/// The message shown instead of the detail when it cannot be reviewed in this window.
pub(super) const REFUSAL: [&str; 2] = [
    "This request is too long to review in this window.",
    "Read it with `seyal-term --ctl request.list` and answer it there.",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn r(detail: &str, w: f32, h: f32) -> Review {
        review("Install", detail, w, h)
    }

    #[test]
    fn every_line_of_a_plugin_detail_is_a_row_in_order() {
        let detail =
            "Install plugin x\nhook: pre-commit /bin/a\naction: build --flag\nmigration: 1->2";
        let v = r(detail, 480.0, 900.0);
        assert!(v.reviewable);
        assert_eq!(v.rows.len(), 4);
        assert_eq!(v.rows[2], "action: build --flag");
    }

    /// The widest a row may be drawn is its character count times the advance bound.
    fn drawn_width(row: &str) -> f32 {
        // 1.2 em at 13 px, written out so this does not move with the constant under test.
        row.chars().count() as f32 * 15.6
    }

    /// A face wider than the constant bound (measured at start-up) makes rows narrower, never
    /// wider than the panel: the guarantee follows the face.
    #[test]
    fn a_wider_measured_face_wraps_rows_earlier_and_never_overflows() {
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
        let wide = advance_for(1.5);
        assert_eq!(wide, SIZE * 1.5 * MEASURE_MARGIN);
        let line = "W".repeat(400);
        let rows = |adv| review_with(adv, "Install", &line, 480.0, 900.0).rows;
        let (narrow, wider) = (rows(advance_for(0.0)), rows(wide));
        assert!(wider.len() > narrow.len());
        for row in &wider {
            assert!(row.chars().count() as f32 * wide <= 480.0);
        }
        assert_eq!(wider.concat(), line);
    }

    #[test]
    fn wide_and_narrow_ascii_never_overflow_a_row_at_the_worst_case_advance() {
        for ch in ["W", "%", "M", "@", "i", "m", "."] {
            let line = ch.repeat(400);
            let v = r(&line, 480.0, 900.0);
            assert!(v.rows.len() > 1);
            assert_eq!(v.rows.concat(), line, "nothing is lost");
            for row in &v.rows {
                assert!(drawn_width(row) <= 480.0, "{ch}: {} wide", drawn_width(row));
            }
        }
        let mixed = "aW%i@M ".repeat(80);
        for row in &r(&mixed, 480.0, 900.0).rows {
            assert!(drawn_width(row) <= 480.0);
        }
    }

    #[test]
    fn characters_with_unbounded_or_surprising_width_are_shown_as_code_points() {
        // The reviewer's measured offenders: 28 px, 52 px and 84 px wide at 13 px.
        let v = r(
            "a\u{A9C5}b\u{12219}c\u{FDFD}d \u{4E2D} \u{1F600} e\u{301}",
            480.0,
            900.0,
        );
        let row = &v.rows.concat();
        for cp in [
            "<U+A9C5>",
            "<U+12219>",
            "<U+FDFD>",
            "<U+4E2D>",
            "<U+1F600>",
            "<U+0301>",
        ] {
            assert!(row.contains(cp), "{cp} in {row}");
        }
        assert!(row.is_ascii());
        // Wrapping never splits a code point escape.
        let long = "\u{FDFD}".repeat(100);
        for row in &r(&long, 480.0, 900.0).rows {
            assert!(row.is_ascii() && drawn_width(row) <= 480.0);
            assert!(row.matches("<U+FDFD>").count() * 8 == row.len());
        }
    }

    #[test]
    fn what_does_not_fit_is_refused_not_cut() {
        let many = (0..60)
            .map(|i| format!("hook {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let v = r(&many, 480.0, 900.0);
        assert_eq!(v.rows.len(), 60, "nothing is dropped");
        assert!(!v.reviewable);
        assert!(!r("one line", 480.0, 150.0).reviewable);
        assert_eq!(capacity(150.0), 0);
        assert!(r("a\nb\nc", 480.0, 400.0).reviewable);
        assert!(capacity(10_000.0) <= MAX_ROWS);
        // A row area too narrow to be sure of anything is not reviewable.
        assert!(!r("x", 100.0, 900.0).reviewable);
    }

    #[test]
    fn a_title_that_does_not_fit_makes_the_request_not_approvable_here() {
        let long = "T".repeat(200);
        assert!(!review(&long, "d", 480.0, 900.0).reviewable);
        assert!(review("Install plugin", "d", 480.0, 900.0).reviewable);
        let v = review("evil\u{202E}title", "d", 480.0, 900.0);
        assert!(v.title.contains("<U+202E>") && v.title.is_ascii());
    }

    #[test]
    fn control_characters_and_tabs_are_visible_and_blank_lines_stay() {
        let v = r("ok \u{202E}evil\u{200B}\u{0007}\ttab", 800.0, 900.0);
        let row = &v.rows[0];
        assert!(row.contains("<U+202E>") && row.contains("<U+200B>") && row.contains("<U+0007>"));
        assert!(row.is_ascii() && !row.contains('\t'));
        assert_eq!(r("", 400.0, 900.0).rows, [""]);
        assert_eq!(r("a\n\nb", 400.0, 900.0).rows, ["a", "", "b"]);
    }
}
