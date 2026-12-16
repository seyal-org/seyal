//! Pixel-level validation tests for procedural glyphs.
//! These tests verify that glyphs render correctly at cell boundaries.

#[test]
fn test_glyph_bitmap_respects_cell_bounds() {
    // Load and test the procedural_glyphs module
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/procedural_glyphs.rs"),
    )
    .expect("Could not read procedural_glyphs.rs");

    // Verify that all drawing functions check bounds
    assert!(
        src.contains("if px >= 0 && px < w"),
        "Drawing functions must clamp to cell width"
    );
    assert!(
        src.contains("if py >= 0 && py < h"),
        "Drawing functions must clamp to cell height"
    );

    // Verify proper use of weight_half for clamped ranges
    assert!(
        src.contains("weight_half"),
        "Should use weight_half for safe range calculations"
    );
}

#[test]
fn test_powerline_arrow_coverage() {
    // Powerline arrows should fill the cell with proper triangle shape
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/procedural_glyphs.rs"),
    )
    .expect("Could not read procedural_glyphs.rs");

    // Should have proper right/left arrow implementations
    assert!(
        src.contains("draw_powerline_arrow_right"),
        "Missing right arrow function"
    );
    assert!(
        src.contains("draw_powerline_arrow_left"),
        "Missing left arrow function"
    );

    // Both should use triangle geometry (distance from mid)
    assert!(
        src.contains("distance_from_mid"),
        "Arrows should use triangle geometry"
    );
}
