//! Test for font fallback settings.

#[test]
fn test_font_fallbacks_setting_exists() {
    use seyal_core::settings::DEFS;

    let fallbacks_def = DEFS.iter().find(|d| d.key == "term.font_fallbacks");
    assert!(
        fallbacks_def.is_some(),
        "term.font_fallbacks setting not found in DEFS"
    );

    let def = fallbacks_def.unwrap();
    let default_value = (def.default)();
    let default_str = default_value.as_str().expect("default should be string");

    // Should be comma-separated font family names
    assert!(
        !default_str.is_empty(),
        "font_fallbacks default should not be empty"
    );
    assert!(
        default_str.contains(","),
        "font_fallbacks should contain comma-separated list"
    );

    // Should have reasonable default fonts
    assert!(
        default_str.contains("Mono") || default_str.contains("mono"),
        "default fallbacks should mention monospace fonts"
    );
}

#[test]
fn test_font_fallback_singular_still_exists() {
    use seyal_core::settings::DEFS;

    // Keep the singular for backward compatibility
    let fallback_def = DEFS.iter().find(|d| d.key == "term.font_fallback");
    assert!(
        fallback_def.is_some(),
        "term.font_fallback (singular) should still exist for compatibility"
    );
}
