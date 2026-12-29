use super::*;

#[test]
fn the_end_of_a_long_command_is_visible_with_the_caret() {
    let command = format!(r#"["/bin/sh","{}","final 界"]"#, "a".repeat(2100));
    let (start, caret) = text_for_shaping(&command, Some(0));
    assert!(start.starts_with(r#"["/bin/sh""#));
    assert_eq!(start.chars().count(), 2048);
    assert_eq!(caret, Some(0));

    let (end, caret) = text_for_shaping(&command, Some(command.len()));
    assert!(end.ends_with(r#""final 界"]"#));
    assert!(end.chars().count() <= 2048);
    assert_eq!(caret, Some(end.len()));
}

#[cfg(test)]
mod advance_bound {
    use super::*;
    use crate::app::approval::ADVANCE_EM;
    use cosmic_text::FontSystem;

    /// The constant bound the approval layout starts from holds for the face the UI really uses
    /// (resolved as `system_ui_family` does). If a machine has a wider face the app measures it
    /// at start-up and widens the advance, so this is the check on the margin of the constant,
    /// not the only guard.
    #[test]
    fn no_printable_ascii_glyph_is_wider_than_the_layout_bound() {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let Some(family) = system_ui_family(&db) else {
            crate::test_support::skipped("no UI font face found on this machine");
            return;
        };
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
        let (em, c, size, semibold) = widest_ascii_em(&mut fonts, Some(&family));
        eprintln!("{family}: widest printable ASCII glyph {c:?} = {em:.3} em at {size} px");
        assert!(
            em <= ADVANCE_EM,
            "{family}: {c:?} is {em:.3} em (size {size}, semibold {semibold}), over the {ADVANCE_EM} em the approval layout assumes"
        );
    }
}

#[cfg(test)]
mod shape_cache {
    use super::*;
    use cosmic_text::FontSystem;

    fn fonts() -> Option<FontSystem> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if system_ui_family(&db).is_none() {
            crate::test_support::skipped("no UI font face found on this machine");
            return None;
        }
        Some(FontSystem::new_with_locale_and_db("en-US".to_owned(), db))
    }

    fn key(text: &str, size: f32, width: f32, semibold: bool, middle: bool) -> ShapeKey {
        ShapeKey {
            text: text.to_owned(),
            size_bits: size.to_bits(),
            width_bits: width.to_bits(),
            weight: if semibold {
                Weight::SEMIBOLD.0
            } else {
                Weight::NORMAL.0
            },
            optical_size: 0,
            mono: false,
            process_mark: false,
            ellipsize_middle: middle,
            ellipsize_start: false,
        }
    }

    fn shape(fonts: &mut FontSystem, k: &ShapeKey) -> ShapedText {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight(k.weight));
        let size = f32::from_bits(k.size_bits);
        let width = f32::from_bits(k.width_bits);
        ShapedText {
            buffer: shape_line(fonts, &attrs, size, width, k, false),
            natural: None,
        }
    }

    fn glyphs(shaped: &ShapedText) -> Vec<(usize, u32, u32)> {
        shaped
            .buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|g| (g.start, g.x.to_bits(), g.w.to_bits()))
            .collect()
    }

    #[test]
    fn glyph_start_is_a_byte_offset() {
        let line = "aé漢b";
        assert_eq!(char_at_byte(line, 0), 'a');
        assert_eq!(char_at_byte(line, 1), 'é');
        assert_eq!(char_at_byte(line, 3), '漢');
        assert_eq!(char_at_byte(line, 6), 'b');
        // Inside a char, past the end, or empty: no char.
        assert_eq!(char_at_byte(line, 2), '\0');
        assert_eq!(char_at_byte(line, 7), '\0');
        assert_eq!(char_at_byte("", 0), '\0');
    }

    #[test]
    fn glyph_chars_match_their_cluster_for_non_ascii_text() {
        let Some(mut fonts) = fonts() else { return };
        let k = key("héllo wörld ✓", 14.0, 1000.0, false, false);
        let shaped = shape(&mut fonts, &k);
        for run in shaped.buffer.layout_runs() {
            for glyph in run.glyphs {
                let ch = char_at_byte(&k.text, glyph.start);
                assert_ne!(ch, '\0', "glyph at byte {}", glyph.start);
                assert_eq!(Some(ch), k.text[glyph.start..glyph.end].chars().next());
            }
        }
    }

    #[test]
    fn a_hit_returns_the_same_shaping_as_a_miss() {
        let Some(mut fonts) = fonts() else { return };
        let mut cache = ShapeCache::default();
        let k = key("Workspace · naïve", 13.0, 90.0, true, false);
        let miss = glyphs(cache.entry(k.clone(), || shape(&mut fonts, &k)));
        let hit = glyphs(cache.entry(k.clone(), || panic!("must not reshape on a hit")));
        assert_eq!(miss, hit);
        assert_eq!(miss, glyphs(&shape(&mut fonts, &k)));
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn keys_do_not_collide() {
        let Some(mut fonts) = fonts() else { return };
        let text = "a fairly long workspace title that needs eliding";
        let base = key(text, 13.0, 80.0, false, false);
        let variants = [
            key(text, 13.0, 120.0, false, false),
            key(text, 13.0, 80.0, false, true),
            key(text, 14.0, 80.0, false, false),
            key(text, 13.0, 80.0, true, false),
            key("another title", 13.0, 80.0, false, false),
        ];
        let mut cache = ShapeCache::default();
        let base_glyphs = glyphs(cache.entry(base.clone(), || shape(&mut fonts, &base)));
        for variant in &variants {
            let fresh = glyphs(&shape(&mut fonts, variant));
            let cached = glyphs(cache.entry(variant.clone(), || shape(&mut fonts, variant)));
            assert_eq!(cached, fresh);
            assert_ne!(cached, base_glyphs, "variant collided with the base key");
        }
        assert_eq!(cache.entries.len(), variants.len() + 1);
    }

    #[test]
    fn the_cache_stays_bounded() {
        let Some(mut fonts) = fonts() else { return };
        let mut cache = ShapeCache::default();
        for i in 0..(ShapeCache::CAPACITY * 2 + 3) {
            let k = key(&format!("row {i}"), 12.0, 200.0, false, false);
            cache.entry(k.clone(), || shape(&mut fonts, &k));
            assert!(cache.entries.len() <= ShapeCache::CAPACITY);
        }
    }
}

#[cfg(test)]
mod srgb_alpha_tests {
    use super::*;

    fn encode(c: f32) -> f32 {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }

    /// The Rust twin of the shader's `srgb_alpha` (all values are linear luminance).
    fn srgb_alpha(src: f32, alpha: f32, back: f32) -> f32 {
        let gap = src - back;
        if alpha >= 0.999 || alpha <= 0.0 || gap.abs() < 0.002 {
            return alpha;
        }
        let want = srgb_to_linear_f(encode(back) + alpha * (encode(src) - encode(back)));
        ((want - back) / gap).clamp(0.0, 1.0)
    }

    fn srgb_to_linear_f(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    /// The channel value a linear-light blend with `alpha` of `src` over `back` encodes to.
    fn linear_blend_byte(src: u8, alpha: f32, back: u8) -> f32 {
        let (s, b) = (srgb_to_linear(src), srgb_to_linear(back));
        encode(b + alpha * (s - b)) * 255.0
    }

    #[test]
    fn a_white_wash_over_a_dark_popover_lands_where_an_srgb_blend_does() {
        // The mockup composites white at 7% over (38, 39, 44) in sRGB: 38 + 0.07 * 217 = 53.
        let back = srgb_to_linear(38);
        let alpha = srgb_alpha(1.0, 0.07, back);
        assert!(
            alpha < 0.07 / 2.0,
            "the linear alpha must be much lower: {alpha}"
        );
        let got = linear_blend_byte(255, alpha, 38);
        assert!((got - 53.2).abs() < 1.0, "{got}");
    }

    #[test]
    fn a_black_wash_over_a_light_surface_darkens_like_an_srgb_blend() {
        let back = srgb_to_linear(241);
        let alpha = srgb_alpha(0.0, 0.055, back);
        let want = 241.0 * (1.0 - 0.055);
        let got = linear_blend_byte(0, alpha, 241);
        assert!(alpha > 0.055, "{alpha}");
        assert!((got - want).abs() < 1.0, "{got} vs {want}");
    }

    #[test]
    fn opaque_clear_and_same_luminance_fills_are_left_alone() {
        assert_eq!(srgb_alpha(1.0, 1.0, 0.02), 1.0);
        assert_eq!(srgb_alpha(1.0, 0.0, 0.02), 0.0);
        assert_eq!(srgb_alpha(0.5, 0.3, 0.5), 0.3);
    }

    #[test]
    fn the_shader_carries_the_same_correction() {
        assert!(SHADER.contains("fn srgb_alpha("));
        assert!(SHADER.contains("srgb_alpha(fill.rgb, fill.a, back)"));
    }
}

#[cfg(test)]
mod caret_hint_tests {
    use super::*;

    #[test]
    fn the_caret_leads_an_empty_fields_hint() {
        let mut scene = UiScene::default();
        let text = UiText {
            rect: [10.0, 4.0, 200.0, 30.0],
            color: [255; 4],
            size: 13.0,
            caret: true,
            ..UiText::default()
        };
        scene.caret_and_hint(text, "A name", [90, 90, 90, 255]);
        let texts = scene.texts();
        assert_eq!(texts.len(), 2);
        let (caret, hint) = (texts[0], texts[1]);
        assert!(caret.caret && caret.text.is_empty());
        assert_eq!(
            caret.rect[0], 10.0,
            "the caret is at the start of the field"
        );
        assert!(!hint.caret && hint.text == "A name");
        assert_eq!(hint.color, [90, 90, 90, 255]);
        assert!(hint.rect[0] >= caret.rect[0] + CARET_ADVANCE);
        assert_eq!(hint.rect[0] + hint.rect[2], caret.rect[0] + caret.rect[2]);
    }

    #[test]
    fn an_unfocused_field_shows_the_hint_without_a_caret() {
        let mut scene = UiScene::default();
        let text = UiText {
            rect: [0.0, 0.0, 100.0, 20.0],
            color: [255; 4],
            size: 13.0,
            ..UiText::default()
        };
        scene.caret_and_hint(text, "hint", [1, 2, 3, 255]);
        let texts = scene.texts();
        assert_eq!(texts.len(), 1);
        assert!(!texts[0].caret);
    }
}
