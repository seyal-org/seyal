/// The fewest cells a dragged width is saved as: the narrowest full sidebar, rounded up.
pub(super) const SIDEBAR_MIN_CELLS: f32 = 34.0;
pub(super) const SIDEBAR_MAX_CELLS: f32 = 80.0;
/// The width a double click on the edge returns to (about 256 pt).
pub(super) const SIDEBAR_DEFAULT_CELLS: f32 = 41.0;
pub(super) const SIDEBAR_RESIZE_TARGET: f32 = 4.0;

pub(super) fn sidebar_width(cells: f32) -> f32 {
    (cells * super::SIDEBAR_CELL_WIDTH).round()
}
