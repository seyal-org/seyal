//! The width of UI text, shaped in the face it is drawn in.
//!
//! Layout needs a string's width before the renderer draws it. Summing per-glyph advances from one
//! table cannot be right for several weights, optical sizes and kerning, so a layout width and a
//! drawn width disagreed (a short name cut to `Wor...ace` in ample room, a different gap after
//! each palette title). Here a string is shaped exactly as `ui_gpu::Raster::text` shapes it: the
//! same family (the hidden optical-size copy of a variable face for that point size), weight, no
//! wrapping, no hinting, so the width is the drawn width. Advances are linear in size
//! (no hinting), so a width at logical size `s` times the window scale is the width drawn.
//!
//! The measurer owns its own font system built from the renderer's font database and is
//! installed by the renderer when it picks the UI family (`install`). Measurements are cached per
//! (size, weight, text) in a bounded map, so a frame's layout is a hash lookup per string and the
//! result does not depend on what was measured or drawn before. Before a face is installed (no
//! GPU, as in headless unit tests) [`width`] returns `None` and callers use [`estimate`].

use std::collections::HashMap;
use std::sync::Mutex;

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, Wrap, fontdb};

use super::ui_optical::OpticalSizes;

/// The weights UI text is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::app) enum W {
    Regular,
    Medium,
    Semibold,
}

impl W {
    fn weight(self) -> Weight {
        match self {
            Self::Regular => Weight::NORMAL,
            Self::Medium => Weight::MEDIUM,
            Self::Semibold => Weight::SEMIBOLD,
        }
    }
}

/// Cached measurements kept; the map is cleared when full.
const CAPACITY: usize = 4096;
/// Strings longer than this are measured but not cached (untrusted text must not hold memory).
const MAX_CACHED: usize = 256;
/// The renderer draws at most this many characters of a string (`ui_gpu`).
pub(in crate::app) const MAX_CHARS: usize = 2048;

struct Measurer {
    fonts: FontSystem,
    family: Option<String>,
    mono_family: Option<String>,
    editor_line: Option<(String, f32, bool, Buffer)>,
    optical: OpticalSizes,
    /// `(size bits, weight)` to text to width; looked up by `&str`, so no allocation on a hit.
    cache: HashMap<(u32, W), HashMap<String, f32>>,
    /// Device pixels per point. Shaped advances are not linear in size (the renderer shapes at
    /// `size * scale` device pixels and a 13 pt name came out 8% wider at scale 2 than at 1), so
    /// text is measured at the size it is drawn at, then divided by the scale.
    scale: f32,
    entries: usize,
}

/// The scale (bits of an `f32`) the next installed, or current, measurer uses.
static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000); // 1.0

/// Sets the device pixels per point text is measured at (the window's scale factor). Measurements
/// taken at another scale are dropped.
pub(in crate::app) fn set_scale(scale: f32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if let Some(m) = MEASURER.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        && m.scale != scale
    {
        m.scale = scale;
        m.cache.clear();
        m.editor_line = None;
        m.entries = 0;
    }
}

static MEASURER: Mutex<Option<Measurer>> = Mutex::new(None);

/// Installs the face UI text is measured in: `family` out of `db` (as the renderer resolved it;
/// `None` is the platform sans-serif). Replaces any earlier face and drops its measurements.
pub(in crate::app) fn install(db: &fontdb::Database, family: Option<&str>) {
    let fonts = FontSystem::new_with_locale_and_db("en-US".to_owned(), db.clone());
    let measurer = Measurer {
        fonts,
        family: family.map(str::to_owned),
        mono_family: None,
        editor_line: None,
        optical: OpticalSizes::new(family.unwrap_or_default()),
        cache: HashMap::new(),
        scale: f32::from_bits(SCALE.load(std::sync::atomic::Ordering::Relaxed)),
        entries: 0,
    };
    let mut guard = MEASURER.lock().unwrap_or_else(|e| e.into_inner());
    let mono_family = guard.as_mut().and_then(|m| m.mono_family.take());
    *guard = Some(Measurer {
        mono_family,
        ..measurer
    });
}

/// Installs the system's UI face once for the whole test process (every test then measures in the
/// same face, whatever order they run in). False when the machine has no usable font.
#[cfg(test)]
pub(in crate::app) fn install_system_ui_for_tests() -> bool {
    static ONCE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ONCE.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let family = super::ui_gpu::system_ui_family(&db);
        if family.is_none() {
            return false;
        }
        install(&db, family.as_deref());
        true
    })
}

/// True once a face is installed.
#[cfg(test)]
pub(in crate::app) fn installed() -> bool {
    MEASURER.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// The width in points of `text` drawn at `size` points in `weight`; `None` before a face is
/// installed.
pub(in crate::app) fn width(text: &str, size: f32, weight: W) -> Option<f32> {
    if text.is_empty() {
        return Some(0.0);
    }
    if !size.is_finite() || size <= 0.0 {
        return Some(0.0);
    }
    let mut guard = MEASURER.lock().unwrap_or_else(|e| e.into_inner());
    let m = guard.as_mut()?;
    let key = (size.to_bits(), weight);
    if let Some(w) = m.cache.get(&key).and_then(|texts| texts.get(text)) {
        return Some(*w);
    }
    let w = m.shape(text, size, weight);
    if text.len() <= MAX_CACHED {
        if m.entries >= CAPACITY {
            m.cache.clear();
            m.entries = 0;
        }
        m.cache.entry(key).or_default().insert(text.to_owned(), w);
        m.entries += 1;
    }
    Some(w)
}

/// What the first frame measures: each weight at the small UI size. Shaping a face for the first
/// time costs several milliseconds, so it is done once here, on a spare thread, while the window
/// waits for its layout. A width does not depend on what was measured before.
const WARM: [(f32, W); 3] = [(12.0, W::Regular), (12.0, W::Medium), (12.0, W::Semibold)];
const WARM_TEXT: &str = "Tabs 0";

/// Shapes one string in each weight, so the first frame finds the faces loaded.
fn warm() {
    for (size, weight) in WARM {
        let _ = width(WARM_TEXT, size, weight);
    }
}

/// Starts [`warm`] on a spare thread (once a face is installed). Without a thread to spare the first
/// frame measures as it needs to.
pub(in crate::app) fn prewarm() {
    let _ = std::thread::Builder::new()
        .name("text-warm".into())
        .spawn(warm);
}

/// Keep the editor geometry in the same face as the glyphs.
pub(in crate::app) fn set_mono_family(family: Option<String>) {
    if let Some(m) = MEASURER.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        && m.mono_family != family
    {
        m.mono_family = family;
        m.editor_line = None;
    }
}

/// Measure or hit-test the editor's shaped line, reusing it as the caret moves.
pub(in crate::app) fn editor_line<R>(
    text: &str,
    size: f32,
    mono: bool,
    read: impl FnOnce(&Buffer, f32) -> R,
) -> Option<R> {
    if super::super::text_safe::needs_clean(text) {
        return None;
    }
    let mut guard = MEASURER.lock().unwrap_or_else(|e| e.into_inner());
    let m = guard.as_mut()?;
    if !m
        .editor_line
        .as_ref()
        .is_some_and(|(last, pt, fixed, _)| last == text && *pt == size && *fixed == mono)
    {
        let buffer = m.buffer(text, size, W::Regular, mono);
        m.editor_line = Some((text.to_owned(), size, mono, buffer));
    }
    let (_, _, _, buffer) = m.editor_line.as_ref()?;
    Some(read(buffer, m.scale))
}

/// A proportional guess for when no face is installed (headless tests, no fonts found).
pub(in crate::app) fn estimate(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| match c {
            '\u{00B7}' | '\u{2026}' | '\u{2022}' => size * 0.5,
            _ if c.is_ascii() => size * 0.6,
            _ => size,
        })
        .sum()
}

impl Measurer {
    fn shape(&mut self, text: &str, size: f32, weight: W) -> f32 {
        // What the renderer shapes: cleaned, and cut at its character limit.
        let cleaned;
        let text = if super::super::text_safe::needs_clean(text) {
            cleaned = super::super::text_safe::clean(text);
            cleaned.as_str()
        } else {
            text
        };
        let end = text
            .char_indices()
            .nth(MAX_CHARS)
            .map_or(text.len(), |(i, _)| i);
        self.buffer(&text[..end], size, weight, false)
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0_f32, f32::max)
            / self.scale
    }

    fn buffer(&mut self, text: &str, size: f32, weight: W, mono: bool) -> Buffer {
        let optical = if self.family.is_some() && !mono {
            self.optical.resolve(&mut self.fonts, size).0
        } else {
            None
        };
        let attrs = Attrs::new()
            .family(match (&optical, &self.family) {
                _ if mono => self
                    .mono_family
                    .as_deref()
                    .map_or(Family::Monospace, Family::Name),
                (Some(name), _) => Family::Name(name),
                (None, Some(name)) => Family::Name(name),
                (None, None) => Family::SansSerif,
            })
            .cache_key_flags(cosmic_text::CacheKeyFlags::DISABLE_HINTING)
            .weight(weight.weight());
        let physical = size * self.scale;
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(physical, physical * 1.2));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(Some(1.0e6), None);
        buffer.set_text(
            text,
            &attrs,
            Shaping::Advanced,
            Some(cosmic_text::Align::Left),
        );
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The measurer is a process-wide face; tests that read it run on the one system face.
    fn face() -> bool {
        install_system_ui_for_tests()
    }

    /// Measuring first, after other strings and sizes, or again later gives the same width: the
    /// result depends on the text, size and weight only, never on what was measured before.
    #[test]
    fn a_width_does_not_depend_on_what_was_measured_before() {
        if !face() {
            return;
        }
        let first = width("Workspace", 13.0, W::Semibold).unwrap();
        for text in ["Home", "Split Pane", "Find in Terminal"] {
            for size in [10.5, 11.5, 12.0, 13.0, 15.0, 28.0] {
                for weight in [W::Regular, W::Medium, W::Semibold] {
                    width(text, size, weight).unwrap();
                }
            }
        }
        assert_eq!(width("Workspace", 13.0, W::Semibold), Some(first));
        // Dropping the cache (a reinstall of the same face) measures the same again.
        assert!(super::installed());
        let again = {
            let mut guard = MEASURER.lock().unwrap();
            guard.as_mut().unwrap().cache.clear();
            guard.as_mut().unwrap().entries = 0;
            drop(guard);
            width("Workspace", 13.0, W::Semibold).unwrap()
        };
        assert_eq!(first, again);
    }

    /// Weight and size are part of the measurement: a heavier weight is never narrower, a bigger
    /// size is wider.
    #[test]
    fn width_follows_weight_and_size() {
        if !face() {
            return;
        }
        let regular = width("Agents & processes", 13.0, W::Regular).unwrap();
        let semibold = width("Agents & processes", 13.0, W::Semibold).unwrap();
        assert!(semibold >= regular, "{semibold} < {regular}");
        let big = width("Agents & processes", 26.0, W::Regular).unwrap();
        // A larger optical size is tighter, so a little under double.
        assert!(
            big > regular * 1.6 && big < regular * 2.1,
            "{big} vs {regular}"
        );
    }

    /// The first frame's faces are shaped ahead of it, and no width changes because of that.
    #[test]
    fn warming_shapes_the_first_frames_weights_and_changes_no_width() {
        if !face() {
            return;
        }
        let cached = || {
            let guard = MEASURER.lock().unwrap();
            let m = guard.as_ref().unwrap();
            WARM.iter().all(|&(size, weight)| {
                m.cache
                    .get(&(size.to_bits(), weight))
                    .is_some_and(|texts| texts.contains_key(WARM_TEXT))
            })
        };
        let before: Vec<f32> = WARM
            .iter()
            .map(|&(size, weight)| width(WARM_TEXT, size, weight).unwrap())
            .collect();
        // Another test may empty the shared cache between the two steps: try again, a few times.
        let warmed = (0..5).any(|_| {
            {
                let mut guard = MEASURER.lock().unwrap();
                let m = guard.as_mut().unwrap();
                m.cache.clear();
                m.entries = 0;
            }
            warm();
            cached()
        });
        assert!(warmed, "warm() left the first frame's weights unmeasured");
        let after: Vec<f32> = WARM
            .iter()
            .map(|&(size, weight)| width(WARM_TEXT, size, weight).unwrap())
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn the_cache_stays_bounded() {
        if !face() {
            return;
        }
        for i in 0..CAPACITY + 50 {
            width(&format!("row {i}"), 13.0, W::Regular).unwrap();
        }
        let guard = MEASURER.lock().unwrap();
        assert!(guard.as_ref().unwrap().entries <= CAPACITY);
    }
}
