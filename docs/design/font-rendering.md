# Font Rendering Parity — another product vs Seyal

## Original rendering observation
The comparison terminal showed sharper stroke edges. Seyal’s text appeared softer and approximately 1–2% taller per line.

Both rendered with JetBrainsMono Nerd Font 16, Ghostty config.

## Identified Rendering Factors

### 1. Cell Metrics Rounding
**Current**: `line = ascent + descent + leading; cell_height = (line * line_height).round()`  
**Ghostty approach**: Likely rounds ascent/descent/leading individually first, then sums  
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
- Ghostty may use lighter hinting or no hinting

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
**Ghostty approach**: May use text gamma correction for weight matching  
**Impact**: Dark-on-light text can appear thin, light-on-dark can appear thick without gamma

**Testing methodology**:
- Render light text on dark vs dark text on light backgrounds
- Compare stroke weight between another product and Seyal
- If asymmetrical, adjust gamma curve in shader fragment program

### 6. HiDPI Scale Handling
**Current**: Font rasterized at `size = font_size_pt × scale`  
**Check**: Is this physical size (pt × DPI / 72) or logical?  
**Impact**: Incorrect scaling can make fonts appear larger/smaller

**Testing methodology**:
- Render at scale 1, 2, 3 and compare physical pixel counts
- Verify: glyph bitmap width at scale 2 ≈ 2× scale 1 width
- Check if another product uses same scaling approach

### 7. Font-Thicken (macOS)
**Ghostty**: May apply subtle weight boost on macOS for readability  
**Impact**: Text appears slightly bolder  

**Testing methodology**:
- Check Ghostty config for font-thicken setting
- Apply similar weight boost via shader or font metrics adjustment
- Test with and without to find optimal weight

## Testing Procedure

### Setup
```bash
cd <repository>/worktrees/fix4

# Render baseline
HOME=/tmp/h1 SEYAL_STATE_DIR=/tmp/s1 SEYAL_SOCKET=/tmp/sock1 \
  ./target/release/seyal-term --snapshot /tmp/baseline.png \
  --size 1100x420 --scale 2 --script docs/screens/font/scene.json

# Modify one factor at a time
# Rebuild and render /tmp/after.png
# Crop and compare specific glyphs/text regions
```

### Measurements
For each factor tested:
1. Render baseline (current code)
2. Modify one factor (e.g., disable hinting)
3. Rebuild and render comparison
4. Crop same text region from both PNGs
5. Document visible changes (sharpness, weight, height)
6. Measure pixel dimensions if possible

### Success Criteria
- Text sharpness matches another product (crisp edges, not blurry)
- Cell height matches expected value (no extra leading)
- Text weight matches another product (not too light or too heavy)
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
