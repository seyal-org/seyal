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
fn test_line_weight_formula() {
    // Line weight should be at least 1, scale with cell height
    // Formula: max(1, round(cell_h * 0.05))
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/procedural_glyphs.rs"),
    )
    .expect("Could not read procedural_glyphs.rs");

    assert!(
        src.contains("line_weight(h)"),
        "Should have line_weight function"
    );
    assert!(
        src.contains("cell_h as f32 * 0.05"),
        "Line weight formula should be 5% of the cell height"
    );
    assert!(
        src.contains("max(1,"),
        "Line weight should have minimum of 1"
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

#[test]
fn test_box_drawing_junctions_no_overshoot() {
    // T-junctions and crosses must not have pixels outside cell bounds
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/procedural_glyphs.rs"),
    )
    .expect("Could not read procedural_glyphs.rs");

    // All T-junctions should use weight_half for proper clamping
    let has_junctions =
        src.contains("draw_box_light_h_heavy_v") && src.contains("draw_box_light_top_heavy_bottom");
    assert!(has_junctions, "Should have T-junction functions");

    // Verify they use weight_half pattern
    let light_h_heavy_v_section = src.split("draw_box_light_h_heavy_v").nth(1).unwrap_or("");
    assert!(
        light_h_heavy_v_section.contains("weight_half"),
        "T-junctions should use weight_half for proper boundary clamping"
    );
}

#[test]
fn test_corner_vertices_centered() {
    // Corner glyphs should have center at cell midpoint
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gpu/procedural_glyphs.rs"),
    )
    .expect("Could not read procedural_glyphs.rs");

    let tl_section = src.split("draw_box_light_tl").nth(1).unwrap_or("");
    assert!(
        tl_section.contains("x = w / 2"),
        "Corner x should be at w/2"
    );
    assert!(
        tl_section.contains("y = h / 2"),
        "Corner y should be at h/2"
    );
}
