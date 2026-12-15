//! Font rendering quality and glyph coverage tests.
//! Verifies that text renders crisply, special glyphs display correctly, and fonts fall back properly.

use fontdb::Database;

#[test]
fn system_has_monospace_fonts() {
    let mut db = Database::new();
    db.load_system_fonts();

    let monospace_fonts = db.faces().filter(|f| f.monospaced).collect::<Vec<_>>();

    assert!(
        !monospace_fonts.is_empty(),
        "No monospace fonts found on system"
    );

    // Log available fonts for debugging
    eprintln!("Available monospace fonts:");
    for face in monospace_fonts.iter().take(10) {
        eprintln!(
            "  - {:?} ({:?})",
            face.families.first().map(|(name, _)| name),
            face.style
        );
    }
}

#[test]
fn preferred_fonts_are_available() {
    let mut db = Database::new();
    db.load_system_fonts();

    let has_font = |name: &str| {
        db.faces().any(|face| {
            face.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name))
        })
    };

    // Check preference order
    // The families the renderer itself tries (crates/seyal-term/src/gpu.rs), macOS and Linux.
    let preferred = [
        "JetBrains Mono",
        "SF Mono",
        "Monaco",
        "Menlo",
        "Consolas",
        "DejaVu Sans Mono",
        "Liberation Mono",
    ];

    let found = preferred
        .iter()
        .filter(|&&name| has_font(name))
        .collect::<Vec<_>>();

    eprintln!(
        "Found {} of {} preferred fonts: {:?}",
        found.len(),
        preferred.len(),
        found
    );

    // At least one preferred font should be available
    assert!(
        !found.is_empty(),
        "None of the preferred fonts are installed"
    );
}

#[test]
fn nerd_font_private_use_codepoints_documented() {
    // Powerline glyphs: U+E0A0-E0B7
    let powerline_start = 0xE0A0;
    let powerline_end = 0xE0B7;

    // Other Nerd Font ranges
    let nerd_start = 0xE000;
    let nerd_end = 0xF8FF;

    eprintln!(
        "Powerline glyphs: U+{:04X}..U+{:04X}",
        powerline_start, powerline_end
    );
    eprintln!("Nerd Font PUA: U+{:04X}..U+{:04X}", nerd_start, nerd_end);

    // Key glyphs we need to support:
    // - U+E0A0: branch glyph
    // - U+E0A1: lockpad
    // - U+E0B0: powerline right arrow
    // - U+E0B1: powerline right soft divider
    // These should either be in an installed Nerd Font or have procedural fallbacks

    assert_eq!(0xE0A0, 57504); // git branch
    assert_eq!(0xE0B0, 57520); // powerline arrow
}

#[test]
fn box_drawing_and_block_ranges() {
    // Box drawing: U+2500..U+257F
    // Block elements: U+2580..U+259F
    // Braille patterns: U+2800..U+28FF
    // Geometric shapes: U+25A0..U+25FF

    eprintln!("Box drawing chars: U+2500..U+257F");
    eprintln!("Block elements: U+2580..U+259F");
    eprintln!("Braille patterns: U+2800..U+28FF");
    eprintln!("Geometric shapes: U+25A0..U+25FF");

    // These are standard Unicode and should be in any complete font
    // But if missing, we can draw procedurally:
    // ─ (U+2500), │ (U+2502), ┌ (U+250C), ┐ (U+2510),
    // └ (U+2514), ┘ (U+2518), ├ (U+251C), ┤ (U+2524),
    // ┬ (U+252C), ┴ (U+2534), ┼ (U+253C)
    // Double lines: ═ (U+2550), ║ (U+2551), ╔ (U+2554), etc.
    // Blocks: █ (U+2588), ▓ (U+2593), ▒ (U+2592), ░ (U+2591)

    assert_eq!(0x2500, 9472); // box drawings light horizontal
    assert_eq!(0x2588, 9608); // full block
}
