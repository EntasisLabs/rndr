//! Visual palette tokens for cutscene overlays, subtitle plates, and default stage tints.

use rndr_core::Color;

/// Default stage background color for a new [`crate::Shot`].
pub(crate) const STAGE_BACKDROP: Color = Color::rgb(0.05, 0.06, 0.10);

/// Default cyan-tinted echo color for [`crate::AfterimageConfig`].
pub(crate) const AFTERIMAGE_TINT: Color = Color::rgba(0.35, 0.80, 1.0, 0.70);

/// Speaker nameplate pill background in subtitle overlays.
pub(crate) const SUBTITLE_SPEAKER_BG: Color = Color::rgba(0.06, 0.08, 0.14, 0.92);

/// Drop-shadow color behind subtitle glyphs.
pub(crate) const SUBTITLE_TEXT_SHADOW: Color = Color::rgba(0.0, 0.0, 0.0, 0.85);

/// Normal subtitle palette.
pub(crate) const SUBTITLE_NORMAL_BG: Color = Color::rgba(0.04, 0.05, 0.09, 0.80);
pub(crate) const SUBTITLE_NORMAL_BORDER: Color = Color::rgba(0.86, 0.90, 0.98, 0.24);
pub(crate) const SUBTITLE_NORMAL_TEXT: Color = Color::rgba(0.97, 0.98, 1.0, 0.98);
pub(crate) const SUBTITLE_NORMAL_ACCENT: Color = Color::rgba(0.45, 0.72, 1.0, 0.92);

/// Dramatic subtitle palette.
pub(crate) const SUBTITLE_DRAMATIC_BG: Color = Color::rgba(0.09, 0.03, 0.05, 0.88);
pub(crate) const SUBTITLE_DRAMATIC_BORDER: Color = Color::rgba(0.98, 0.34, 0.28, 0.78);
pub(crate) const SUBTITLE_DRAMATIC_TEXT: Color = Color::rgba(1.0, 0.97, 0.92, 1.0);
pub(crate) const SUBTITLE_DRAMATIC_ACCENT: Color = Color::rgba(0.98, 0.30, 0.24, 0.96);

/// Whisper subtitle palette.
pub(crate) const SUBTITLE_WHISPER_BG: Color = Color::rgba(0.04, 0.05, 0.09, 0.60);
pub(crate) const SUBTITLE_WHISPER_BORDER: Color = Color::rgba(0.75, 0.82, 0.92, 0.18);
pub(crate) const SUBTITLE_WHISPER_TEXT: Color = Color::rgba(0.86, 0.90, 0.96, 0.88);
pub(crate) const SUBTITLE_WHISPER_ACCENT: Color = Color::rgba(0.68, 0.78, 0.92, 0.76);

/// Episode title-card palette.
pub(crate) const SUBTITLE_TITLE_BG: Color = Color::rgba(0.02, 0.03, 0.06, 0.76);
pub(crate) const SUBTITLE_TITLE_BORDER: Color = Color::rgba(0.94, 0.90, 0.80, 0.42);
pub(crate) const SUBTITLE_TITLE_TEXT: Color = Color::rgba(0.99, 0.97, 0.92, 1.0);
pub(crate) const SUBTITLE_TITLE_ACCENT: Color = Color::rgba(0.95, 0.82, 0.52, 0.92);
