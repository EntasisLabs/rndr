//! Spacing, in points. Everything in the editor uses one of these.

/// Between things that belong together, such as tools or list rows.
#[cfg(feature = "editor")]
pub const TIGHT: f32 = 2.0;
/// Between a label and its field.
#[cfg(feature = "editor")]
pub const SMALL: f32 = 4.0;
/// Between controls in a bar, and around them.
pub const BAR: f32 = 7.0;
/// Between groups in a panel, and around them.
pub const PANEL: f32 = 11.0;
