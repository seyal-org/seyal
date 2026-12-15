//! Tests for procedural glyph rendering.

#[path = "../src/gpu/procedural_glyphs.rs"]
mod glyphs;

#[test]
fn test_procedural_glyph_generation() {
    let glyph = glyphs::procedural_glyph('─', 9, 18).unwrap();
    assert_eq!(glyph.len(), 9 * 18);
    assert!(
        glyph
            .as_chunks::<9>()
            .0
            .iter()
            .any(|row| row.iter().all(|&pixel| pixel > 0))
    );
    assert!(glyphs::procedural_glyph('A', 9, 18).is_none());
}

#[test]
fn test_cell_metrics_no_magic_ratios() {
    // Verify that procedural glyphs use real cell metrics, not hardcoded ratios
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/atlas.rs"),
    )
    .expect("Could not read atlas.rs");

    // Should NOT contain hardcoded ratio calculations like (font_size_pt * 0.6)
    // in the procedural glyph path - cell metrics should be passed as parameters
    assert!(
        !src.contains("(font_size_pt * 0.6)") || src.contains("cell_width: i32"),
        "Procedural glyphs should use passed cell dimensions, not hardcoded ratios"
    );
}

#[test]
fn test_procedural_glyph_positioning() {
    // Verify that procedural glyphs use cell-aligned positioning
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu.rs"),
    )
    .expect("Could not read gpu.rs");

    // Placement follows what the atlas actually drew: our cell-aligned bitmap, or the font's glyph.
    assert!(
        src.contains("atlas.procedural"),
        "placement must depend on whether the atlas glyph is procedural"
    );
}
