# Font Discovery — CoreText/fontconfig resolution

## Overview
Terminal font selection must match how native terminals (Ghostty, another product) resolve fonts from the user's config. Currently we use fontdb's exact/normalised family matching against system fonts. This is too simplistic: it doesn't leverage the OS cascade for missing glyphs, doesn't handle full/PostScript name aliases correctly, and doesn't respect system font substitution.

## Decision
- **macOS**: Use CoreText (CTFontDescriptor) to resolve by family/full/PostScript name, with the OS automatic cascade for glyphs we lack (via `kCTFontCascadeListAttribute`).
- **Linux**: Use fontconfig `fc-match` or fontconfig library to resolve by family name, weight, style with system fallback.
- **Fallback**: Current fontdb normalised matching for platforms without native APIs.

Font resolution returns the font file path and face index so fontdb can load exactly the chosen face.

## macOS Implementation (CoreText)
1. Query `CTFontDescriptor` with `kCTFontNameAttribute` (family), `kCTFontDisplayNameAttribute` (full), or PostScript name.
2. If not found, the descriptor remains unresolved; fall back to fontdb.
3. Use `CTFontCreateWithFontDescriptor` to get the font and extract its file path via `CTFontCopyAttribute` with `kCTFontURLAttribute`.
4. For missing glyphs, the font descriptor can reference `kCTFontCascadeListAttribute` to list fallbacks.
5. Rust binding: use `objc2` crate (already a transitive dep via other macOS APIs) or `core-text` crate if available.

## Linux Implementation (fontconfig)
1. Use `fontconfig` library directly (via `fontconfig-sys` or pure Rust bindings).
2. Call `FcNameParse` to convert family name string, then `FcFontMatch` to get the best match.
3. Extract the font file path from the matched `FcPattern`.
4. Alternative: shell out to `fc-match --format=%{file}` for a quick proof (not production).

## API
```rust
/// Resolve a font family name via OS-level lookup.
/// Returns (file_path, face_index) if found, else None.
pub fn resolve_font(family: &str, weight: FontWeight, style: FontStyle) -> Option<(PathBuf, u32)>
```

called by `choose_font_family` before the fontdb fallback chain.

## Testing
- Real installed font: request "JetBrains Mono" or "SF Mono", verify the exact file is returned.
- Fake-name fallback: request "NonExistentFont", verify None is returned and fontdb fallback kicks in.
- Full/PostScript name aliases: if installed, request "JetBrainsMonoNF-Bold" (PostScript), verify the face is found.
- Missing-glyph cascade: (documented but not tested in Rust; verified via visual inspection).

## Notes
- This is a gradual migration: initially resolve primary name via OS, keep fontdb fallback chain intact.
- No new dependencies if we use existing bindings (objc2 for macOS, fontconfig-sys for Linux).
- Pure Rust preferred; FFI acceptable if via established crate.
