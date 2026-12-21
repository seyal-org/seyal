//! Shared chrome icon sizes (`docs/design/design-system.md` §3, §4).
//! Hit targets stay on the existing control sizes; these tokens only shrink the drawn glyphs.

/// Line icons and menu glyphs, scaled about their centre.
pub(crate) const LINE_SCALE: f32 = 0.9;

/// Nested pane rows, title-bar capsules, and activity tiles.
pub(crate) const TILE_COMPACT: f32 = 16.0;
/// Sidebar tab rows, pane headers, one-line menus, and hover cards.
pub(crate) const TILE_ROW: f32 = 18.0;
/// Two-line menu rows and quit tiles.
pub(crate) const TILE_TWO_LINE: f32 = 20.0;
/// Inbox, toast, and empty-state tiles.
pub(crate) const TILE_PROMINENT: f32 = 26.0;
/// Rail tiles.
pub(crate) const TILE_RAIL: f32 = 28.0;
/// Dialog tiles.
pub(crate) const TILE_DIALOG: f32 = 32.0;
/// File tiles stay at the previous size.
pub(crate) const TILE_FILE: f32 = 16.0;
/// Settings navigator icons.
pub(crate) const SETTINGS_NAV: f32 = 18.0;

/// Sidebar tab tile inset from the row's leading edge.
pub(crate) const SIDEBAR_TILE_INSET: f32 = 10.0;
/// Nested pane tile inset.
pub(crate) const NESTED_TILE_INSET: f32 = 8.0;
/// Gap between a tile or orb and the label beside it.
pub(crate) const TILE_LABEL_GAP: f32 = 10.0;

/// Title-bar workspace orb: matches the sidebar row tile. A filled sphere reads heavier
/// than a tile of the same size, so it uses the row tile rather than the old 22 pt identity size.
pub(crate) const ORB: f32 = TILE_ROW;
/// Colour-menu orb draw size.
pub(crate) const ORB_SWATCH: f32 = TILE_ROW;
/// Colour-menu orb hit target, unchanged.
pub(crate) const ORB_SWATCH_HIT: f32 = 22.0;
/// Workspace button hit height, unchanged.
pub(crate) const WORKSPACE_BUTTON_HEIGHT: f32 = 40.0;

/// Jump-field search glyph.
pub(crate) const SEARCH_GLYPH: f32 = 13.0;
