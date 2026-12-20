//! Optical sizes of the interface face.
//!
//! The platform interface face is a variable font with an optical-size (`opsz`) axis: its small
//! cut is looser and more open, its large cut tighter, and the axis default is the large cut. The
//! text stack loads a face at its weight only, so left alone small interface text would be drawn
//! (and spaced) in the large cut. Here each whole optical size of the family is registered once as
//! a hidden copy of the face whose axis is fixed (`FontSystem::set_face_variations`, see
//! `third_party/cosmic-text/SEYAL-PATCH.md`); shaping, rasterising and the glyph atlas (keyed by
//! face) then all see the same size.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::FontSystem;

const OPSZ: [u8; 4] = *b"opsz";

/// The hidden copies of one interface family, by optical size.
#[derive(Default)]
pub(super) struct OpticalSizes {
    family: String,
    /// The `opsz` range of the family; `Some(None)` once known to have no such axis.
    range: Option<Option<(f32, f32)>>,
    by_size: HashMap<u32, Arc<str>>,
}

impl OpticalSizes {
    pub(super) fn new(family: &str) -> Self {
        Self {
            family: family.to_owned(),
            range: None,
            by_size: HashMap::new(),
        }
    }

    /// The family to draw `point_size` (logical points) with, and its optical size: the family
    /// itself (size 0) when it has no optical-size axis.
    pub(super) fn resolve(
        &mut self,
        fonts: &mut FontSystem,
        point_size: f32,
    ) -> (Option<Arc<str>>, u32) {
        let Some((min, max)) = *self
            .range
            .get_or_insert_with(|| opsz_range(fonts, &self.family))
        else {
            return (None, 0);
        };
        #[allow(clippy::manual_clamp)] // clamp panics on a font whose axis range is min > max
        let opsz = if point_size.is_finite() {
            // A font's axis range is untrusted data: never clamp with min > max (that panics).
            point_size.min(max).max(min).round()
        } else {
            min
        } as u32;
        if let Some(name) = self.by_size.get(&opsz) {
            return (Some(Arc::clone(name)), opsz);
        }
        let name: Arc<str> = register(fonts, &self.family, opsz).into();
        self.by_size.insert(opsz, Arc::clone(&name));
        (Some(name), opsz)
    }
}

fn is_family(face: &fontdb::FaceInfo, family: &str) -> bool {
    face.families
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case(family))
}

fn face_opsz(fonts: &FontSystem, id: fontdb::ID) -> Option<(f32, f32)> {
    fonts
        .db()
        .with_face_data(id, |data, index| {
            let font = swash::FontRef::from_index(data, index as usize)?;
            let axis = font
                .variations()
                .find_by_tag(swash::Tag::from_be_bytes(OPSZ))?;
            Some((axis.min_value(), axis.max_value()))
        })
        .flatten()
}

fn opsz_range(fonts: &FontSystem, family: &str) -> Option<(f32, f32)> {
    fonts
        .db()
        .faces()
        .filter(|face| is_family(face, family))
        .find_map(|face| face_opsz(fonts, face.id))
}

/// The name of the hidden copy of `family` at optical size `opsz`, made if missing.
fn register(fonts: &mut FontSystem, family: &str, opsz: u32) -> String {
    let name = format!(".seyal-ui {family} opsz {opsz}");
    // Copies already in the database (a font system built from another one's database inherits
    // them, but not the axis values kept per font system) only need their axis set again.
    let existing: Vec<fontdb::ID> = fonts
        .db()
        .faces()
        .filter(|face| face.families.iter().any(|(n, _)| *n == name))
        .map(|face| face.id)
        .collect();
    if !existing.is_empty() {
        for id in existing {
            if fonts.face_variations(id).is_empty() {
                fonts.set_face_variations(id, &[(OPSZ, opsz as f32)]);
            }
        }
        return name;
    }
    let sources: Vec<fontdb::FaceInfo> = fonts
        .db()
        .faces()
        .filter(|face| is_family(face, family) && face_opsz(fonts, face.id).is_some())
        .cloned()
        .collect();
    for mut face in sources {
        face.families = vec![(name.clone(), fontdb::Language::English_UnitedStates)];
        let id = fonts.db_mut().push_face_info(face);
        fonts.set_face_variations(id, &[(OPSZ, opsz as f32)]);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_fonts() -> FontSystem {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        FontSystem::new_with_locale_and_db("en-US".to_owned(), db)
    }

    /// Advances differ by optical size and a copy is shaped and drawn with the size it names
    /// (macOS only: needs the variable system face).
    #[test]
    fn optical_size_changes_the_shaped_advance() {
        let mut fonts = system_fonts();
        let Some(family) = super::super::ui_gpu::ui_family(fonts.db(), "System Font") else {
            return;
        };
        let mut sizes = OpticalSizes::new(&family);
        let (small, small_opsz) = sizes.resolve(&mut fonts, 13.0);
        let (large, large_opsz) = sizes.resolve(&mut fonts, 28.0);
        let (Some(small), Some(large)) = (small, large) else {
            return; // a family without an optical-size axis
        };
        assert_eq!(small_opsz, 17, "small sizes use the axis minimum");
        assert_eq!(large_opsz, 28);
        let width = |fonts: &mut FontSystem, name: &str| {
            use cosmic_text::{Attrs, Buffer, Family, Metrics, Shaping};
            let mut buffer = Buffer::new(fonts, Metrics::new(100.0, 120.0));
            buffer.set_text(
                "Agents & processes",
                &Attrs::new().family(Family::Name(name)),
                Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(fonts, false);
            buffer.layout_runs().map(|run| run.line_w).sum::<f32>()
        };
        let (a, b) = (width(&mut fonts, &small), width(&mut fonts, &large));
        assert!(
            a > b + 1.0,
            "the text cut ({a}) is wider than the display cut ({b})"
        );
        // Registering again reuses the copies.
        let before = fonts.db().len();
        OpticalSizes::new(&family).resolve(&mut fonts, 13.0);
        assert_eq!(fonts.db().len(), before);
    }

    #[test]
    fn a_family_without_the_axis_is_used_as_is() {
        let mut fonts = system_fonts();
        let mut sizes = OpticalSizes::new("No Such Family");
        assert_eq!(sizes.resolve(&mut fonts, 13.0), (None, 0));
    }

    /// A font system built from another's database inherits the hidden copies but not their axis
    /// values (kept per font system): resolving again must set them, or text is shaped in the
    /// axis default (a different cut, about 8% narrower) and widths disagree with the drawn text.
    #[test]
    fn a_font_system_built_from_a_used_database_shapes_the_same() {
        let mut fonts = system_fonts();
        let Some(family) = super::super::ui_gpu::ui_family(fonts.db(), "System Font") else {
            return;
        };
        let mut first = OpticalSizes::new(&family);
        let (Some(name), _) = first.resolve(&mut fonts, 13.0) else {
            return;
        };
        let mut copy = FontSystem::new_with_locale_and_db("en-US".to_owned(), fonts.db().clone());
        let mut second = OpticalSizes::new(&family);
        let (Some(again), _) = second.resolve(&mut copy, 13.0) else {
            panic!("no copy");
        };
        assert_eq!(name, again);
        let ids: Vec<_> = copy
            .db()
            .faces()
            .filter(|f| f.families.iter().any(|(n, _)| **n == *again))
            .map(|f| f.id)
            .collect();
        assert!(!ids.is_empty());
        assert!(ids.iter().all(|id| !copy.face_variations(*id).is_empty()));
    }
}
