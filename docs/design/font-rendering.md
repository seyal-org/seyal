# Font rendering quality

## Original rendering observation
A native reference render showed sharper stroke edges. Seyal’s text appeared softer and approximately 1–2% taller per line.

Both rendered with JetBrainsMono Nerd Font 16 and the same Ghostty-format config.

## Identified Rendering Factors

### 1. Cell Metrics Rounding
**Current**: `line = ascent + descent + leading; cell_height = (line * line_height).round()`  
**Typical native approach**: Likely rounds ascent/descent/leading individually first, then sums  
**Impact**: Can add 2-4% extra height if intermediate values round up  
**Status**: Previous commit (adbb9b6) addressed this; verify if still issues remain

**Testing methodology**:
- Render font scene at scale 2 (docs/screens/font/scene.json)
- Measure actual cell height in pixels from before/after crops
- Compare to expected height: (font_size_pt × DPI / 72) × line_height_multiplier
- If Seyal is 2-3% taller, investigate cell metric rounding

### 2. Glyph Placement Precision
**Current**: Font glyphs use `x as f32 * cell_width + shaped.x + bearing`  
**Issue**: Fractional sub-pixel offsets cause slight misalignment  
**Impact**: Can appear softer when individual glyphs are misaligned by 0.1-0.5 pixels

**Testing methodology**:
- Render same character multiple times and crop individual glyphs
- Measure if glyphs are consistently aligned to pixel grid
- Compare pixel-level sharpness: sharp edges vs soft anti-aliased edges
- Check if rounding glyph positions improves sharpness

### 3. Hinting/Rasterization
**Current**: Hinting is enabled by default (unless DISABLE_HINTING flag is set)  
**Options**: Hinting can range from off (CFF outlines) to full (TrueType)  
**Impact**: Hinting affects stroke weight and sharpness, especially at smaller sizes  

**Testing methodology**:
- Disable hinting and re-render (modify atlas.rs line 74-77)
- Compare sharpness in before/after crops
- Check if hinting is causing the "softer" appearance
- Native renderers may use lighter hinting or no hinting

### 4. Rasterization Format
**Current**: `Format::Alpha` (8-bit grayscale coverage)  
**Alternatives**: Format::Subpixel (3-channel for RGB subpixel rendering)  
**Impact**: Subpixel rendering can appear sharper on LCD displays  

**Testing methodology**:
- Try Format::Subpixel if available in swash
- Compare against Alpha format before/after crops
- Note: Subpixel requires knowing exact monitor orientation

### 5. Text Gamma and Blending
**Current**: sRGB→linear conversion in shader (instances.rs line 120-133)  
**Typical native approach**: May use text gamma correction for weight matching  
**Impact**: Dark-on-light text can appear thin, light-on-dark can appear thick without gamma

**Testing methodology**:
- Render light text on dark vs dark text on light backgrounds
- Compare stroke weight between the reference render and Seyal
- If asymmetrical, adjust gamma curve in shader fragment program

### 6. HiDPI Scale Handling
**Current**: Font rasterized at `size = font_size_pt × scale`  
**Check**: Is this physical size (pt × DPI / 72) or logical?  
**Impact**: Incorrect scaling can make fonts appear larger/smaller

**Testing methodology**:
- Render at scale 1, 2, 3 and compare physical pixel counts
- Verify: glyph bitmap width at scale 2 ≈ 2× scale 1 width
- Check that the reference render uses the same scaling approach

### 7. Font-Thicken (macOS)
**Native terminals**: May apply subtle weight boost on macOS for readability  
**Impact**: Text appears slightly bolder  

**Testing methodology**:
- Check Ghostty config for font-thicken setting
- Apply similar weight boost via shader or font metrics adjustment
- Test with and without to find optimal weight

## Testing Procedure

### Setup

Render a baseline from the worktree.

```bash
cd <repository>/worktrees/fix4

HOME=/tmp/h1 SEYAL_STATE_DIR=/tmp/s1 SEYAL_SOCKET=/tmp/sock1 \
  ./target/release/seyal-term --snapshot /tmp/baseline.png \
  --size 1100x420 --scale 2 --script docs/screens/font/scene.json
```

Modify one factor, then rebuild and render `/tmp/after.png`. Crop and compare the same glyphs and text regions.

### Measurements
For each factor tested:
1. Render baseline (current code)
2. Modify one factor (e.g., disable hinting)
3. Rebuild and render comparison
4. Crop same text region from both PNGs
5. Document visible changes (sharpness, weight, height)
6. Measure pixel dimensions if possible

### Success Criteria
- Text sharpness is comparable to the reference render (crisp edges, not blurry)
- Cell height matches expected value (no extra leading)
- Text weight is comparable to the reference render (not too light or too heavy)
- No visible distortion or misalignment

## Implementation Priority

1. **High**: Cell metrics rounding (likely cause of height difference)
2. **High**: Glyph placement precision (likely cause of blur)
3. **Medium**: Hinting settings (affects sharpness)
4. **Medium**: Text gamma blending (affects weight)
5. **Low**: Rasterization format (depends on hardware)
6. **Low**: Font-thicken (cosmetic, platform-specific)

## Notes

- Each change should be tested incrementally
- Before/after crops should be saved to docs/design/ for reference
- Changes may accumulate: fixing height might make blur more visible
- Final verification: render all three scales (1, 2, 3) and compare with reference

## Result: text weight and shade fills (issue #131)

![Reference terminal (top), before (middle), after (bottom), 2x, same font and colours](font-weight-131.png)

Method: the same script printed in a reference terminal window and in the snapshot harness
(`seyal-term --snapshot --scale 2`, Apple M5 Pro, Metal) with the same installed font file,
size, colours and display scale. Ink = per-pixel share of the foreground-to-background red
channel over the same 17 cells; "solid" = at least 90% ink, "partial" = 10% to 90%.

| 2x, "the minimum width" | ink | solid | partial |
|---|---|---|---|
| dark on light: reference | 1913 | 1299 | 1280 |
| dark on light: before | 1973 | 1005 | 1830 |
| dark on light: after | 1950 | 1338 | 1264 |
| light on dark: reference | 2310 | 1699 | 1276 |
| light on dark: before | 1938 | 1022 | 1680 |
| light on dark: after | 2273 | 1577 | 1135 |

Decisions:
- Total weight was already close; the difference was edge softness. Smootherstep on coverage
  restores solid stem cores. One variable at a time: hinting off made it worse (923 solid), so
  hinting stays on. A steeper plain S-curve overshoots weight; smoothstep alone left stems
  softer than the reference.
- Dark foregrounds get a small linear-light lift (0.4 * c * (1 - c)); light foregrounds are
  left alone, because the reference renders light-on-dark text heavier than dark-on-light.
- Drawings the renderer makes itself (box drawing and powerline when the font lacks them, and
  every block element) skip the sharpening and use a perceptual mix, so a 25% shade reads as
  25% on either background. When the font supplies box drawing or powerline glyphs themselves,
  those are normal font glyphs and get the sharpening.
- All of U+2580..259F is always drawn by the renderer, never taken from the font: a font's
  antialiased `█` leaves seams between cells at 1x, and mixing a procedural `█` with the
  font's half blocks would mismatch heights when `line_height` is not 1.0. This also corrects
  U+258F, which used to draw a left half instead of a left eighth.
- Limits: the lift picks its polarity from the foreground luminance alone, so dark coloured
  text on a dark background (pure ANSI blue or red) gets a small lift meant for dark-on-light
  text (at most about +0.1 coverage). At 1x the sharpening was checked only against the previous
  renderer, not the reference (its window renders at this display's 2x): dark-on-light ink
  473 -> 450 with solid pixels 27 -> 112, light-on-dark ink 453 -> 603. The third row of the
  image is not like-for-like: the reference recolours the green text on its own, so only the
  bold segment is quantified. Bold is about 15% heavier than the reference in both the old and
  new renderings (face selection, not coverage); not changed here.
- Light-on-dark text at 1x is about a third heavier than before; the reference itself renders
  light-on-dark about 20% heavier than dark-on-light at 2x, so this was kept.
- `tests/text_weight.rs` pins flat shade and block fills at 1x and solid stem cores and
  light/dark weight balance at 2x on a real adapter (skipped without one).

## Interface text coverage

Interface text (menus, labels, tabs) uses the same perceptual coverage mapping as terminal
text: one WGSL function, `text_coverage` in `gpu/shader.rs`, is prepended to both the cell and
the interface shaders so they cannot drift. Before this, interface glyphs used raw coverage
blended in linear light, which washed out dark-on-light edges. Measured on the dropdown's
"New Workspace" at 2x: solid share of edge pixels 0.29 -> 0.55 (approved mockup 0.49, a
platform text renderer 0.53), stem profile 177,28,49,153 -> 152,28,28,105. `tests/ui_text_weight.rs`
pins the share on a real adapter (skipped without one).
