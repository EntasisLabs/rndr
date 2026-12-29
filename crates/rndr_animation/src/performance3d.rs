//! 3D facial morph / viseme mapping, hierarchical gaze tracking, and 2D cutscene
//! cue bridging into 3D performance rigs (`scene3d` feature).
//!
//! This module extends `rndr_animation`'s single authored [`crate::Cutscene`]
//! timeline into 3D character performance without creating a duplicate timeline:
//!
//! - [`VisemeMorphMap`] maps [`crate::lipsync::Viseme`], blink closures, and
//!   [`ExpressionPreset`] blends onto `rndr_character`, ARKit, VRM, or automatic
//!   multi-standard 3D morph targets with co-articulation smoothing and
//!   normalized name resolution into [`rndr_motion::Skin::morphs`].
//! - [`GazeSolver`] drives hierarchical `LeftEye` / `RightEye` / `Head` / `Spine2`
//!   rotations with fast eye saccades, damped head and spine follow-through,
//!   anatomical clamps, saccade-triggered blinks, and deterministic micro-saccades
//!   that respect `reduced_motion`.
//! - [`CutsceneBridge3d`] evaluates bound 3D actors directly from an existing
//!   [`crate::Cutscene`]'s [`crate::SubtitleTrack`] and [`crate::EventTrack`]
//!   (via [`PerformanceDirective`] cues) so 2D subtitles/overlays and 3D character
//!   acting stay deterministically locked in sync, including across arbitrary
//!   backward/forward timeline scrubs.

use std::collections::{BTreeMap, HashMap};

use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::Scene3d;
use serde::{Deserialize, Serialize};

use crate::cue::{EventCue, SubtitleCue};
use crate::director::Cutscene;
use crate::lipsync::{BlinkTrack, EyeState, LipSyncTrack, Viseme};
use crate::math::{clamp01, hash_signed};
use crate::timing::Cadence;

/// Sub-micro-frame boundary snap tolerance matching [`crate::director`] and [`crate::scene3d`].
const FRAME_FLOOR_EPS: f64 = 1.0e-6;

/// Half the nominal human interpupillary distance in meters for subtle near-target eye vergence.
const HALF_IPD_METERS: f32 = 0.032;

/// Duration in timeline frames of a natural blink triggered by a large gaze saccade.
const SACCADE_BLINK_FRAMES: f64 = 4.0;

/// Deterministic hash seeds for micro-saccade eye darts.
const MICRO_SACCADE_SEED_YAW: u64 = 0x4741_5A45_5941_5701;
const MICRO_SACCADE_SEED_PITCH: u64 = 0x4741_5A45_5049_5402;

/// Naming standard for 3D facial morph targets / blendshapes.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum MorphStandard {
    /// Built-in [`rndr_character`] morph target names (`"Mouth open"`, `"Pucker"`,
    /// `"Smile"`, `"Grit teeth"`, `"Blink"`, `"Brows up"`, `"Brows down"`, etc.).
    RndrCharacter,
    /// Apple ARKit 52 blendshape naming (`"jawOpen"`, `"mouthFunnel"`,
    /// `"mouthPucker"`, `"mouthSmileLeft"`, `"eyeBlinkLeft"`, etc.).
    ArKit,
    /// VRM / VRoid expression naming (`"aa"`, `"ih"`, `"ou"`, `"ee"`, `"oh"`,
    /// `"blinkLeft"`, `"blinkRight"`, `"happy"`, `"angry"`, `"surprised"`, `"sad"`).
    Vrm,
    /// Combined multi-standard mapping covering [`Self::RndrCharacter`],
    /// [`Self::ArKit`], and [`Self::Vrm`] simultaneously.
    #[default]
    Auto,
}

/// High-level expressive facial mood preset layered over 3D lip-sync and blinks.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum ExpressionPreset {
    /// Relaxed neutral face.
    #[default]
    Neutral,
    /// Warm smile with soft lifted brows / cheek raise.
    Happy,
    /// Resolute, focused brow furrow and slight squint.
    Determined,
    /// Wide eyes, raised brows, and parted mouth.
    Surprised,
    /// Fierce lowered brows, squint, sneer, and clenched teeth.
    Angry,
    /// Worried inner-brow raise and subtle downward mouth corners.
    Concerned,
    /// Confident asymmetric smirk.
    Smirk,
}

impl ExpressionPreset {
    /// All seven expression presets in canonical order.
    pub const ALL: [Self; 7] = [
        Self::Neutral,
        Self::Happy,
        Self::Determined,
        Self::Surprised,
        Self::Angry,
        Self::Concerned,
        Self::Smirk,
    ];

    /// Canonical lowercase name used when serializing [`PerformanceDirective::SetExpression`] cues.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Happy => "happy",
            Self::Determined => "determined",
            Self::Surprised => "surprised",
            Self::Angry => "angry",
            Self::Concerned => "concerned",
            Self::Smirk => "smirk",
        }
    }

    /// Parse an [`ExpressionPreset`] from an ASCII case-insensitive name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "neutral" | "none" | "default" => Some(Self::Neutral),
            "happy" | "joy" | "smile" | "glad" => Some(Self::Happy),
            "determined" | "focused" | "fierce" | "serious" => Some(Self::Determined),
            "surprised" | "shock" | "shocked" => Some(Self::Surprised),
            "angry" | "mad" | "furious" => Some(Self::Angry),
            "concerned" | "worried" | "sad" => Some(Self::Concerned),
            "smirk" | "confident" | "sly" => Some(Self::Smirk),
            _ => None,
        }
    }
}

/// Configurable mapping from [`Viseme`]s, eyelid blinks, and [`ExpressionPreset`]s
/// onto named 3D morph targets with blend weights.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisemeMorphMap {
    /// Target morph naming convention used when constructing this map.
    pub standard: MorphStandard,
    /// Ordered per-viseme lists of `(morph_name, weight)` entries covering all 8 [`Viseme`] variants.
    pub visemes: Vec<(Viseme, Vec<(String, f32)>)>,
    /// Morph targets driven by left eyelid blink closure (`0.0..=1.0`).
    pub blink_left: Vec<(String, f32)>,
    /// Morph targets driven by right eyelid blink closure (`0.0..=1.0`).
    pub blink_right: Vec<(String, f32)>,
    /// Per-[`ExpressionPreset`] weighted morph target blends.
    pub expressions: BTreeMap<ExpressionPreset, Vec<(String, f32)>>,
}

impl Default for VisemeMorphMap {
    fn default() -> Self {
        Self::auto()
    }
}

impl VisemeMorphMap {
    /// Construct a [`VisemeMorphMap`] preset for the requested [`MorphStandard`].
    pub fn for_standard(standard: MorphStandard) -> Self {
        match standard {
            MorphStandard::RndrCharacter => Self::rndr_character(),
            MorphStandard::ArKit => Self::arkit(),
            MorphStandard::Vrm => Self::vrm(),
            MorphStandard::Auto => Self::auto(),
        }
    }

    /// Preset targeting [`rndr_character`] procedural human morph names
    /// (`"Mouth open"`, `"Pucker"`, `"Smile"`, `"Frown"`, `"Grit teeth"`, `"Sneer"`,
    /// `"Blink"`, `"Blink left"`, `"Blink right"`, `"Squint"`, `"Eyes wide"`,
    /// `"Brows up"`, `"Brows down"`, `"Worried"`).
    pub fn rndr_character() -> Self {
        let visemes = vec![
            (Viseme::Closed, vec![]),
            (
                Viseme::SmallI,
                weights(&[("Mouth open", 0.22), ("Smile", 0.45)]),
            ),
            (
                Viseme::MediumE,
                weights(&[("Mouth open", 0.48), ("Smile", 0.22)]),
            ),
            (Viseme::WideA, weights(&[("Mouth open", 0.95)])),
            (
                Viseme::RoundO,
                weights(&[("Mouth open", 0.65), ("Pucker", 0.55)]),
            ),
            (
                Viseme::TightU,
                weights(&[("Mouth open", 0.20), ("Pucker", 0.88)]),
            ),
            (
                Viseme::FricativeFv,
                weights(&[("Mouth open", 0.14), ("Grit teeth", 0.32), ("Frown", 0.18)]),
            ),
            (
                Viseme::Gritted,
                weights(&[("Grit teeth", 0.90), ("Mouth open", 0.18), ("Sneer", 0.20)]),
            ),
        ];

        let mut expressions = BTreeMap::new();
        expressions.insert(ExpressionPreset::Neutral, vec![]);
        expressions.insert(
            ExpressionPreset::Happy,
            weights(&[("Smile", 0.85), ("Brows up", 0.25)]),
        );
        expressions.insert(
            ExpressionPreset::Determined,
            weights(&[("Brows down", 0.72), ("Squint", 0.38)]),
        );
        expressions.insert(
            ExpressionPreset::Surprised,
            weights(&[
                ("Eyes wide", 0.88),
                ("Brows up", 0.90),
                ("Mouth open", 0.32),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Angry,
            weights(&[
                ("Brows down", 0.95),
                ("Squint", 0.55),
                ("Grit teeth", 0.45),
                ("Sneer", 0.45),
                ("Frown", 0.35),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Concerned,
            weights(&[("Worried", 0.88), ("Frown", 0.45)]),
        );
        expressions.insert(
            ExpressionPreset::Smirk,
            weights(&[("Smile", 0.55), ("Squint", 0.22), ("Sneer", 0.25)]),
        );

        Self {
            standard: MorphStandard::RndrCharacter,
            visemes,
            blink_left: weights(&[("Blink left", 1.0), ("Blink", 1.0)]),
            blink_right: weights(&[("Blink right", 1.0), ("Blink", 1.0)]),
            expressions,
        }
    }

    /// Preset targeting Apple ARKit 52 blendshape naming (`"jawOpen"`, `"mouthFunnel"`,
    /// `"mouthPucker"`, `"mouthSmileLeft"`, `"mouthSmileRight"`, `"mouthClose"`,
    /// `"mouthLowerDownLeft"`, `"mouthLowerDownRight"`, `"eyeBlinkLeft"`,
    /// `"eyeBlinkRight"`, `"browInnerUp"`, `"browDownLeft"`, `"browDownRight"`, etc.).
    pub fn arkit() -> Self {
        let visemes = vec![
            (Viseme::Closed, weights(&[("mouthClose", 0.35)])),
            (
                Viseme::SmallI,
                weights(&[
                    ("jawOpen", 0.18),
                    ("mouthSmileLeft", 0.55),
                    ("mouthSmileRight", 0.55),
                    ("mouthStretchLeft", 0.35),
                    ("mouthStretchRight", 0.35),
                ]),
            ),
            (
                Viseme::MediumE,
                weights(&[
                    ("jawOpen", 0.42),
                    ("mouthSmileLeft", 0.25),
                    ("mouthSmileRight", 0.25),
                    ("mouthLowerDownLeft", 0.30),
                    ("mouthLowerDownRight", 0.30),
                ]),
            ),
            (
                Viseme::WideA,
                weights(&[
                    ("jawOpen", 0.90),
                    ("mouthLowerDownLeft", 0.55),
                    ("mouthLowerDownRight", 0.55),
                    ("mouthUpperUpLeft", 0.25),
                    ("mouthUpperUpRight", 0.25),
                ]),
            ),
            (
                Viseme::RoundO,
                weights(&[
                    ("jawOpen", 0.58),
                    ("mouthFunnel", 0.82),
                    ("mouthPucker", 0.30),
                ]),
            ),
            (
                Viseme::TightU,
                weights(&[
                    ("jawOpen", 0.16),
                    ("mouthPucker", 0.90),
                    ("mouthFunnel", 0.35),
                ]),
            ),
            (
                Viseme::FricativeFv,
                weights(&[
                    ("jawOpen", 0.12),
                    ("mouthRollLower", 0.68),
                    ("mouthUpperUpLeft", 0.30),
                    ("mouthUpperUpRight", 0.30),
                ]),
            ),
            (
                Viseme::Gritted,
                weights(&[
                    ("jawOpen", 0.18),
                    ("mouthStretchLeft", 0.72),
                    ("mouthStretchRight", 0.72),
                    ("mouthUpperUpLeft", 0.50),
                    ("mouthUpperUpRight", 0.50),
                    ("mouthLowerDownLeft", 0.50),
                    ("mouthLowerDownRight", 0.50),
                ]),
            ),
        ];

        let mut expressions = BTreeMap::new();
        expressions.insert(ExpressionPreset::Neutral, vec![]);
        expressions.insert(
            ExpressionPreset::Happy,
            weights(&[
                ("mouthSmileLeft", 0.82),
                ("mouthSmileRight", 0.82),
                ("cheekSquintLeft", 0.45),
                ("cheekSquintRight", 0.45),
                ("browOuterUpLeft", 0.20),
                ("browOuterUpRight", 0.20),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Determined,
            weights(&[
                ("browDownLeft", 0.70),
                ("browDownRight", 0.70),
                ("eyeSquintLeft", 0.40),
                ("eyeSquintRight", 0.40),
                ("mouthPressLeft", 0.35),
                ("mouthPressRight", 0.35),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Surprised,
            weights(&[
                ("eyeWideLeft", 0.85),
                ("eyeWideRight", 0.85),
                ("browInnerUp", 0.85),
                ("browOuterUpLeft", 0.75),
                ("browOuterUpRight", 0.75),
                ("jawOpen", 0.30),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Angry,
            weights(&[
                ("browDownLeft", 0.95),
                ("browDownRight", 0.95),
                ("eyeSquintLeft", 0.55),
                ("eyeSquintRight", 0.55),
                ("noseSneerLeft", 0.55),
                ("noseSneerRight", 0.55),
                ("mouthFrownLeft", 0.50),
                ("mouthFrownRight", 0.50),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Concerned,
            weights(&[
                ("browInnerUp", 0.85),
                ("browDownLeft", 0.25),
                ("browDownRight", 0.25),
                ("mouthFrownLeft", 0.55),
                ("mouthFrownRight", 0.55),
            ]),
        );
        expressions.insert(
            ExpressionPreset::Smirk,
            weights(&[
                ("mouthSmileRight", 0.78),
                ("mouthSmileLeft", 0.18),
                ("browOuterUpRight", 0.35),
                ("browDownLeft", 0.22),
                ("eyeSquintRight", 0.25),
            ]),
        );

        Self {
            standard: MorphStandard::ArKit,
            visemes,
            blink_left: weights(&[("eyeBlinkLeft", 1.0)]),
            blink_right: weights(&[("eyeBlinkRight", 1.0)]),
            expressions,
        }
    }

    /// Preset targeting VRM expression blendshapes (`"aa"`, `"ih"`, `"ou"`, `"ee"`,
    /// `"oh"`, `"blinkLeft"`, `"blinkRight"`, `"happy"`, `"angry"`, `"surprised"`, `"sad"`).
    pub fn vrm() -> Self {
        let visemes = vec![
            (Viseme::Closed, vec![]),
            (Viseme::SmallI, weights(&[("ih", 0.85)])),
            (Viseme::MediumE, weights(&[("ee", 0.85)])),
            (Viseme::WideA, weights(&[("aa", 0.95)])),
            (Viseme::RoundO, weights(&[("oh", 0.90)])),
            (Viseme::TightU, weights(&[("ou", 0.90)])),
            (Viseme::FricativeFv, weights(&[("ih", 0.35), ("ou", 0.25)])),
            (Viseme::Gritted, weights(&[("ee", 0.55), ("ih", 0.45)])),
        ];

        let mut expressions = BTreeMap::new();
        expressions.insert(ExpressionPreset::Neutral, vec![]);
        expressions.insert(ExpressionPreset::Happy, weights(&[("happy", 0.90)]));
        expressions.insert(ExpressionPreset::Determined, weights(&[("angry", 0.42)]));
        expressions.insert(ExpressionPreset::Surprised, weights(&[("surprised", 0.90)]));
        expressions.insert(ExpressionPreset::Angry, weights(&[("angry", 0.95)]));
        expressions.insert(ExpressionPreset::Concerned, weights(&[("sad", 0.82)]));
        expressions.insert(
            ExpressionPreset::Smirk,
            weights(&[("happy", 0.45), ("relaxed", 0.35)]),
        );

        Self {
            standard: MorphStandard::Vrm,
            visemes,
            blink_left: weights(&[("blinkLeft", 1.0), ("blink", 1.0)]),
            blink_right: weights(&[("blinkRight", 1.0), ("blink", 1.0)]),
            expressions,
        }
    }

    /// Unified preset merging [`Self::rndr_character`], [`Self::arkit`], and
    /// [`Self::vrm`] so any glTF, VRM, ARKit, or `rndr_character` mesh responds automatically.
    pub fn auto() -> Self {
        let presets = [Self::rndr_character(), Self::arkit(), Self::vrm()];

        let mut visemes = Vec::with_capacity(Viseme::ALL.len());
        for viseme in Viseme::ALL {
            let mut merged = Vec::new();
            for preset in &presets {
                merge_target_weights(&mut merged, preset.targets_for_viseme(viseme));
            }
            visemes.push((viseme, merged));
        }

        let mut blink_left = Vec::new();
        let mut blink_right = Vec::new();
        for preset in &presets {
            merge_target_weights(&mut blink_left, &preset.blink_left);
            merge_target_weights(&mut blink_right, &preset.blink_right);
        }

        let mut expressions = BTreeMap::new();
        for expr in ExpressionPreset::ALL {
            let mut merged = Vec::new();
            for preset in &presets {
                merge_target_weights(&mut merged, preset.targets_for_expression(expr));
            }
            expressions.insert(expr, merged);
        }

        Self {
            standard: MorphStandard::Auto,
            visemes,
            blink_left,
            blink_right,
            expressions,
        }
    }

    /// Look up the authored morph targets for a single [`Viseme`].
    pub fn targets_for_viseme(&self, viseme: Viseme) -> &[(String, f32)] {
        self.visemes
            .iter()
            .find(|(v, _)| *v == viseme)
            .map_or(&[], |(_, entries)| entries.as_slice())
    }

    /// Replace or insert the morph target list for `viseme`.
    pub fn set_viseme(&mut self, viseme: Viseme, targets: Vec<(String, f32)>) {
        if let Some((_, existing)) = self.visemes.iter_mut().find(|(v, _)| *v == viseme) {
            *existing = targets;
        } else {
            self.visemes.push((viseme, targets));
        }
    }

    /// Look up the authored morph targets for a single [`ExpressionPreset`].
    pub fn targets_for_expression(&self, expression: ExpressionPreset) -> &[(String, f32)] {
        self.expressions.get(&expression).map_or(&[], Vec::as_slice)
    }

    /// Replace or insert the morph target list for `expression`.
    pub fn set_expression(&mut self, expression: ExpressionPreset, targets: Vec<(String, f32)>) {
        self.expressions.insert(expression, targets);
    }

    /// Evaluate combined named morph target weights for the current frame.
    ///
    /// - `viseme` and optional `prev_viseme` are blended linearly by
    ///   `coarticulation` (`0.0` = 100% current `viseme`, `1.0` = 100% `prev_viseme`).
    /// - `blink_closure` drives [`Self::blink_left`] and [`Self::blink_right`],
    ///   merging shared bilateral blink targets via `max` so bilateral morphs never double.
    /// - `expression` is layered at `expression_strength`.
    /// - Every output weight is finite and clamped to `0.0..=1.0`.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_weights(
        &self,
        viseme: Viseme,
        prev_viseme: Option<Viseme>,
        coarticulation: f32,
        blink_closure: f32,
        expression: ExpressionPreset,
        expression_strength: f32,
    ) -> BTreeMap<String, f32> {
        let mut weights_out: BTreeMap<String, f32> = BTreeMap::new();

        let blend = match prev_viseme {
            Some(prev) if prev != viseme => clamp01(coarticulation),
            _ => 0.0,
        };
        let curr_scale = 1.0 - blend;

        if curr_scale > 0.0 {
            for (name, w) in self.targets_for_viseme(viseme) {
                let contrib = clamp01(*w) * curr_scale;
                if contrib > 0.0 {
                    add_clamped_weight(&mut weights_out, name, contrib);
                }
            }
        }
        if blend > 0.0 {
            if let Some(prev) = prev_viseme {
                for (name, w) in self.targets_for_viseme(prev) {
                    let contrib = clamp01(*w) * blend;
                    if contrib > 0.0 {
                        add_clamped_weight(&mut weights_out, name, contrib);
                    }
                }
            }
        }

        let blink = clamp01(blink_closure);
        if blink > 0.0 {
            let mut blink_weights: BTreeMap<String, f32> = BTreeMap::new();
            for (name, w) in self.blink_left.iter().chain(self.blink_right.iter()) {
                let contrib = clamp01(*w) * blink;
                if contrib > 0.0 {
                    blink_weights
                        .entry(name.clone())
                        .and_modify(|v| *v = v.max(contrib))
                        .or_insert(contrib);
                }
            }
            for (name, contrib) in blink_weights {
                weights_out
                    .entry(name)
                    .and_modify(|v| *v = v.max(contrib).clamp(0.0, 1.0))
                    .or_insert(contrib.clamp(0.0, 1.0));
            }
        }

        let expr_scale = clamp01(expression_strength);
        if expr_scale > 0.0 {
            for (name, w) in self.targets_for_expression(expression) {
                let contrib = clamp01(*w) * expr_scale;
                if contrib > 0.0 {
                    add_clamped_weight(&mut weights_out, name, contrib);
                }
            }
        }

        weights_out
    }

    /// Resolve named morph weights into a model's dense morph slice (such as
    /// [`rndr_motion::Skin::morphs`]) using case- and separator-insensitive
    /// normalized name matching with standard cross-format alias fallback.
    ///
    /// Clears `out` to `0.0` before writing so stale weights from previous frames
    /// never linger.
    pub fn resolve_to_morph_slice(
        &self,
        named_weights: &BTreeMap<String, f32>,
        model_morph_names: &[&str],
        out: &mut [f32],
    ) {
        resolve_named_weights_into_slice(named_weights, model_morph_names, out);
    }
}

fn weights(pairs: &[(&str, f32)]) -> Vec<(String, f32)> {
    pairs
        .iter()
        .map(|&(name, w)| (name.to_owned(), clamp01(w)))
        .collect()
}

fn merge_target_weights(dst: &mut Vec<(String, f32)>, src: &[(String, f32)]) {
    for (name, w) in src {
        if let Some((_, existing)) = dst.iter_mut().find(|(n, _)| n == name) {
            *existing = existing.max(clamp01(*w));
        } else {
            dst.push((name.clone(), clamp01(*w)));
        }
    }
}

fn add_clamped_weight(map: &mut BTreeMap<String, f32>, name: &str, contrib: f32) {
    if let Some(existing) = map.get_mut(name) {
        *existing = (*existing + contrib).clamp(0.0, 1.0);
    } else {
        map.insert(name.to_owned(), contrib.clamp(0.0, 1.0));
    }
}

/// Normalize a morph target name by lowercasing ASCII letters and dropping
/// non-alphanumeric separators (`' '`, `'_'`, `'-'`, `'.'`).
fn normalize_morph_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Map common cross-standard morph aliases (VRM 0.x, VRChat, ReadyPlayerMe,
/// shortened L/R suffixes) onto canonical normalized keys.
fn canonical_morph_alias(normalized: &str) -> Option<&'static str> {
    match normalized {
        "vrcvaa" | "visemeaa" | "a" | "vowela" => Some("aa"),
        "vrcvih" | "visemei" | "i" => Some("ih"),
        "vrcvou" | "visemeu" | "u" => Some("ou"),
        "vrcve" | "visemee" | "e" => Some("ee"),
        "vrcvoh" | "visemeo" | "o" => Some("oh"),
        "joy" | "fun" => Some("happy"),
        "sorrow" => Some("sad"),
        "blinkl" | "eyeblinkl" => Some("blinkleft"),
        "blinkr" | "eyeblinkr" => Some("blinkright"),
        "eyeblinkboth" | "eyesclosed" => Some("blink"),
        _ => None,
    }
}

fn resolve_named_weights_into_slice(
    named_weights: &BTreeMap<String, f32>,
    model_morph_names: &[&str],
    out: &mut [f32],
) {
    out.fill(0.0);
    if named_weights.is_empty() || model_morph_names.is_empty() || out.is_empty() {
        return;
    }

    let mut normalized_map: HashMap<String, f32> = HashMap::with_capacity(named_weights.len() * 2);
    for (name, &w) in named_weights {
        let clamped = clamp01(w);
        if clamped <= 0.0 {
            continue;
        }
        let norm = normalize_morph_name(name);
        if norm.is_empty() {
            continue;
        }
        normalized_map
            .entry(norm.clone())
            .and_modify(|v| *v = v.max(clamped))
            .or_insert(clamped);
        if let Some(alias) = canonical_morph_alias(&norm) {
            normalized_map
                .entry(alias.to_owned())
                .and_modify(|v| *v = v.max(clamped))
                .or_insert(clamped);
        }
    }

    let count = model_morph_names.len().min(out.len());
    for (slot, &morph_name) in out.iter_mut().zip(model_morph_names.iter()).take(count) {
        let norm = normalize_morph_name(morph_name);
        if let Some(&w) = normalized_map.get(&norm) {
            *slot = w;
        } else if let Some(alias) = canonical_morph_alias(&norm) {
            if let Some(&w) = normalized_map.get(alias) {
                *slot = w;
            }
        }
    }
}

/// Destination tracked by a 3D character's hierarchical [`GazeSolver`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum GazeTarget {
    /// No active gaze target; eyes, head, and spine relax smoothly toward neutral forward.
    #[default]
    None,
    /// Look at an explicit world-space 3D position `[x, y, z]`.
    WorldPoint([f32; 3]),
    /// Maintain eye contact with the active 3D camera eye position.
    Camera,
    /// Look toward a world-axis offset `[x, y, z]` relative to the actor's head pivot.
    RelativeOffset([f32; 3]),
}

/// Anatomical limits, share weights, damping speeds, and saccade behavior for [`GazeSolver`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GazeConfig {
    /// Maximum horizontal eye rotation in radians (default `0.48`, ~27.5 deg).
    pub max_eye_yaw_rad: f32,
    /// Maximum vertical eye rotation in radians (default `0.35`, ~20.1 deg).
    pub max_eye_pitch_rad: f32,
    /// Maximum horizontal head rotation in radians (default `1.05`, ~60.2 deg).
    pub max_head_yaw_rad: f32,
    /// Maximum vertical head rotation in radians (default `0.58`, ~33.2 deg).
    pub max_head_pitch_rad: f32,
    /// Maximum horizontal upper-spine rotation in radians (default `0.38`, ~21.8 deg).
    pub max_spine_yaw_rad: f32,
    /// Fraction of residual gaze angle pursued by the eyes (default `1.0`).
    pub eye_weight: f32,
    /// Fraction of gaze angle pursued by the head (default `0.62`).
    pub head_weight: f32,
    /// Fraction of horizontal gaze angle pursued by the upper spine (default `0.24`).
    pub spine_weight: f32,
    /// Exponential damping rate for fast eye saccades in `1/s` (default `22.0`).
    pub eye_speed: f32,
    /// Exponential damping rate for head follow-through in `1/s` (default `7.0`).
    pub head_speed: f32,
    /// Exponential damping rate for gradual upper-spine turn in `1/s` (default `4.0`).
    pub spine_speed: f32,
    /// Angular target shift in radians that triggers a natural saccade blink (default `0.55`).
    pub saccade_blink_threshold_rad: f32,
    /// Subtle deterministic micro-saccade amplitude in radians (default `0.015`; zeroed under `reduced_motion`).
    pub micro_saccade_amplitude: f32,
}

impl Default for GazeConfig {
    fn default() -> Self {
        Self {
            max_eye_yaw_rad: 0.48,
            max_eye_pitch_rad: 0.35,
            max_head_yaw_rad: 1.05,
            max_head_pitch_rad: 0.58,
            max_spine_yaw_rad: 0.38,
            eye_weight: 1.0,
            head_weight: 0.62,
            spine_weight: 0.24,
            eye_speed: 22.0,
            head_speed: 7.0,
            spine_speed: 4.0,
            saccade_blink_threshold_rad: 0.55,
            micro_saccade_amplitude: 0.015,
        }
    }
}

/// Solved hierarchical gaze rotations for `LeftEye`, `RightEye`, `Head`, and `Spine2`.
///
/// Angles follow right-handed Y-up `+Z`-forward convention:
/// - Positive `yaw` rotates `+Z` toward `+X` (actor's left).
/// - Positive `pitch` tilts gaze upward toward `+Y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GazePose {
    /// Local horizontal eye rotation in radians (relative to head).
    pub eye_yaw: f32,
    /// Local vertical eye rotation in radians (relative to head).
    pub eye_pitch: f32,
    /// Local horizontal head rotation in radians (relative to upper spine).
    pub head_yaw: f32,
    /// Local vertical head rotation in radians.
    pub head_pitch: f32,
    /// Local horizontal upper-spine rotation in radians.
    pub spine_yaw: f32,
    /// Local rotation quaternion for the `LeftEye` bone.
    pub left_eye_rot: Quat,
    /// Local rotation quaternion for the `RightEye` bone.
    pub right_eye_rot: Quat,
    /// Local rotation quaternion for the `Head` bone.
    pub head_rot: Quat,
    /// Local rotation quaternion for the `Spine2` bone.
    pub spine_rot: Quat,
    /// `true` when a sharp gaze shift exceeded [`GazeConfig::saccade_blink_threshold_rad`].
    pub triggered_blink: bool,
}

impl Default for GazePose {
    fn default() -> Self {
        Self {
            eye_yaw: 0.0,
            eye_pitch: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            spine_yaw: 0.0,
            left_eye_rot: Quat::IDENTITY,
            right_eye_rot: Quat::IDENTITY,
            head_rot: Quat::IDENTITY,
            spine_rot: Quat::IDENTITY,
            triggered_blink: false,
        }
    }
}

/// Hierarchical 3D gaze solver driving `LeftEye`, `RightEye`, `Head`, and `Spine2`.
///
/// Eyes snap quickly onto a new target while the head and upper spine follow
/// through smoothly within anatomical clamps, producing natural vestibulo-ocular
/// counter-rotation and saccade-triggered blinks.
#[derive(Clone, Debug)]
pub struct GazeSolver {
    config: GazeConfig,
    eye_yaw: f32,
    eye_pitch: f32,
    head_yaw: f32,
    head_pitch: f32,
    spine_yaw: f32,
    prev_target_angles: Option<(f32, f32)>,
}

impl Default for GazeSolver {
    fn default() -> Self {
        Self::new(GazeConfig::default())
    }
}

impl GazeSolver {
    /// Construct a new [`GazeSolver`] initialized to neutral forward gaze.
    pub fn new(config: GazeConfig) -> Self {
        Self {
            config,
            eye_yaw: 0.0,
            eye_pitch: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            spine_yaw: 0.0,
            prev_target_angles: None,
        }
    }

    /// Borrow the active [`GazeConfig`].
    #[inline]
    pub const fn config(&self) -> &GazeConfig {
        &self.config
    }

    /// Mutably borrow the active [`GazeConfig`].
    #[inline]
    pub fn config_mut(&mut self) -> &mut GazeConfig {
        &mut self.config
    }

    /// Reset internal eye, head, spine, and saccade-detection state to neutral forward.
    pub fn reset(&mut self) {
        self.eye_yaw = 0.0;
        self.eye_pitch = 0.0;
        self.head_yaw = 0.0;
        self.head_pitch = 0.0;
        self.spine_yaw = 0.0;
        self.prev_target_angles = None;
    }

    /// Advance the stateful hierarchical gaze solver by `dt` seconds.
    ///
    /// Eyes snap rapidly (`eye_speed`) toward the residual target angle while
    /// head (`head_speed`) and upper spine (`spine_speed`) damp gradually.
    /// Sharp angular gaze shifts exceeding [`GazeConfig::saccade_blink_threshold_rad`]
    /// set [`GazePose::triggered_blink`] to `true`.
    #[allow(clippy::too_many_arguments)]
    pub fn solve_step(
        &mut self,
        actor_head_world: Vec3,
        actor_forward: Vec3,
        target: GazeTarget,
        camera_eye: Vec3,
        dt: f32,
        time_secs: f32,
        reduced_motion: bool,
    ) -> GazePose {
        let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let (total_yaw, total_pitch, distance) =
            target_angles(actor_head_world, actor_forward, target, camera_eye);

        let triggered_blink = match self.prev_target_angles {
            Some((prev_yaw, prev_pitch)) => {
                let jump = (total_yaw - prev_yaw).hypot(total_pitch - prev_pitch);
                let threshold = sanitize_non_neg(self.config.saccade_blink_threshold_rad);
                threshold > 0.0 && jump >= threshold
            }
            None => false,
        };
        self.prev_target_angles = Some((total_yaw, total_pitch));

        let (desired_spine_yaw, desired_head_yaw, desired_head_pitch) =
            steady_body_angles(total_yaw, total_pitch, &self.config);

        self.spine_yaw = damp_angle(
            self.spine_yaw,
            desired_spine_yaw,
            self.config.spine_speed,
            safe_dt,
        )
        .clamp(
            -sanitize_non_neg(self.config.max_spine_yaw_rad),
            sanitize_non_neg(self.config.max_spine_yaw_rad),
        );

        self.head_yaw = damp_angle(
            self.head_yaw,
            desired_head_yaw,
            self.config.head_speed,
            safe_dt,
        )
        .clamp(
            -sanitize_non_neg(self.config.max_head_yaw_rad),
            sanitize_non_neg(self.config.max_head_yaw_rad),
        );

        self.head_pitch = damp_angle(
            self.head_pitch,
            desired_head_pitch,
            self.config.head_speed,
            safe_dt,
        )
        .clamp(
            -sanitize_non_neg(self.config.max_head_pitch_rad),
            sanitize_non_neg(self.config.max_head_pitch_rad),
        );

        let max_eye_yaw = sanitize_non_neg(self.config.max_eye_yaw_rad);
        let max_eye_pitch = sanitize_non_neg(self.config.max_eye_pitch_rad);
        let eye_w = clamp01(self.config.eye_weight);

        let desired_eye_yaw =
            ((total_yaw - self.spine_yaw - self.head_yaw) * eye_w).clamp(-max_eye_yaw, max_eye_yaw);
        let desired_eye_pitch =
            ((total_pitch - self.head_pitch) * eye_w).clamp(-max_eye_pitch, max_eye_pitch);

        self.eye_yaw = damp_angle(
            self.eye_yaw,
            desired_eye_yaw,
            self.config.eye_speed,
            safe_dt,
        )
        .clamp(-max_eye_yaw, max_eye_yaw);

        self.eye_pitch = damp_angle(
            self.eye_pitch,
            desired_eye_pitch,
            self.config.eye_speed,
            safe_dt,
        )
        .clamp(-max_eye_pitch, max_eye_pitch);

        let (micro_yaw, micro_pitch) = if reduced_motion || matches!(target, GazeTarget::None) {
            (0.0, 0.0)
        } else {
            micro_saccade(time_secs, self.config.micro_saccade_amplitude)
        };

        let final_eye_yaw = (self.eye_yaw + micro_yaw).clamp(-max_eye_yaw, max_eye_yaw);
        let final_eye_pitch = (self.eye_pitch + micro_pitch).clamp(-max_eye_pitch, max_eye_pitch);

        build_gaze_pose(
            final_eye_yaw,
            final_eye_pitch,
            self.head_yaw,
            self.head_pitch,
            self.spine_yaw,
            distance,
            max_eye_yaw,
            triggered_blink,
        )
    }

    /// Stateless deterministic gaze solve at `frame_secs` for timeline scrubbing and seeking.
    ///
    /// Computes the settled hierarchical distribution across spine, head, and eyes
    /// with deterministic micro-saccades (zeroed when `reduced_motion` is `true`).
    #[allow(clippy::too_many_arguments)]
    pub fn solve_at_frame(
        actor_head_world: Vec3,
        actor_forward: Vec3,
        target: GazeTarget,
        camera_eye: Vec3,
        frame_secs: f32,
        reduced_motion: bool,
        config: &GazeConfig,
    ) -> GazePose {
        let (total_yaw, total_pitch, distance) =
            target_angles(actor_head_world, actor_forward, target, camera_eye);
        let (spine_yaw, head_yaw, head_pitch) = steady_body_angles(total_yaw, total_pitch, config);

        let max_eye_yaw = sanitize_non_neg(config.max_eye_yaw_rad);
        let max_eye_pitch = sanitize_non_neg(config.max_eye_pitch_rad);
        let eye_w = clamp01(config.eye_weight);

        let base_eye_yaw =
            ((total_yaw - spine_yaw - head_yaw) * eye_w).clamp(-max_eye_yaw, max_eye_yaw);
        let base_eye_pitch =
            ((total_pitch - head_pitch) * eye_w).clamp(-max_eye_pitch, max_eye_pitch);

        let (micro_yaw, micro_pitch) = if reduced_motion || matches!(target, GazeTarget::None) {
            (0.0, 0.0)
        } else {
            micro_saccade(frame_secs, config.micro_saccade_amplitude)
        };

        let eye_yaw = (base_eye_yaw + micro_yaw).clamp(-max_eye_yaw, max_eye_yaw);
        let eye_pitch = (base_eye_pitch + micro_pitch).clamp(-max_eye_pitch, max_eye_pitch);

        build_gaze_pose(
            eye_yaw,
            eye_pitch,
            head_yaw,
            head_pitch,
            spine_yaw,
            distance,
            max_eye_yaw,
            false,
        )
    }
}

#[inline]
fn sanitize_non_neg(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

#[inline]
fn damp_angle(current: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let safe_speed = sanitize_non_neg(speed);
    if dt <= 0.0 || safe_speed <= 0.0 {
        return current;
    }
    let alpha = 1.0 - (-safe_speed * dt).exp();
    current + (target - current) * alpha
}

fn target_angles(
    actor_head_world: Vec3,
    actor_forward: Vec3,
    target: GazeTarget,
    camera_eye: Vec3,
) -> (f32, f32, Option<f32>) {
    let head = if actor_head_world.is_finite() {
        actor_head_world
    } else {
        Vec3::ZERO
    };
    let delta = match target {
        GazeTarget::None => return (0.0, 0.0, None),
        GazeTarget::WorldPoint(pt) => {
            let p = Vec3::from_array(pt);
            if !p.is_finite() {
                return (0.0, 0.0, None);
            }
            p - head
        }
        GazeTarget::Camera => {
            if !camera_eye.is_finite() {
                return (0.0, 0.0, None);
            }
            camera_eye - head
        }
        GazeTarget::RelativeOffset(off) => {
            let v = Vec3::from_array(off);
            if !v.is_finite() {
                return (0.0, 0.0, None);
            }
            v
        }
    };

    let dist = delta.length();
    if !dist.is_finite() || dist < 1.0e-5 {
        return (0.0, 0.0, None);
    }

    let fwd_raw = if actor_forward.is_finite() {
        Vec3::new(actor_forward.x, 0.0, actor_forward.z)
    } else {
        Vec3::Z
    };
    let fwd = if fwd_raw.length_squared() > 1.0e-6 {
        fwd_raw.normalize()
    } else {
        Vec3::Z
    };
    let left = Vec3::Y.cross(fwd).normalize_or_zero();

    let local_x = delta.dot(left);
    let local_y = delta.y;
    let local_z = delta.dot(fwd);
    let horiz = local_x.hypot(local_z);

    let yaw = local_x.atan2(local_z);
    let pitch = local_y.atan2(horiz);
    (yaw, pitch, Some(dist))
}

fn steady_body_angles(total_yaw: f32, total_pitch: f32, config: &GazeConfig) -> (f32, f32, f32) {
    let max_spine_yaw = sanitize_non_neg(config.max_spine_yaw_rad);
    let max_head_yaw = sanitize_non_neg(config.max_head_yaw_rad);
    let max_head_pitch = sanitize_non_neg(config.max_head_pitch_rad);

    let spine_w = clamp01(config.spine_weight);
    let head_w = clamp01(config.head_weight);

    let spine_yaw = (total_yaw * spine_w).clamp(-max_spine_yaw, max_spine_yaw);
    let head_yaw = ((total_yaw - spine_yaw) * head_w).clamp(-max_head_yaw, max_head_yaw);
    let head_pitch = (total_pitch * head_w).clamp(-max_head_pitch, max_head_pitch);

    (spine_yaw, head_yaw, head_pitch)
}

fn micro_saccade(time_secs: f32, amplitude: f32) -> (f32, f32) {
    let amp = sanitize_non_neg(amplitude);
    if amp <= 0.0 || !time_secs.is_finite() {
        return (0.0, 0.0);
    }
    let t = time_secs.max(0.0);
    // Subtle quick dart + fixation cadence (~2.4 Hz) that feels alive without jittering.
    const STEP_SECS: f32 = 0.42;
    let slot = (t / STEP_SECS).floor() as u64;
    let frac = ((t / STEP_SECS) - slot as f32).clamp(0.0, 1.0);
    // Fast saccade ramp during first 15% of the slot, then steady fixation.
    let blend = smoothstep((frac / 0.15).clamp(0.0, 1.0));

    let prev_slot = slot.saturating_sub(1);
    let yaw_prev = hash_signed(MICRO_SACCADE_SEED_YAW, prev_slot);
    let yaw_curr = hash_signed(MICRO_SACCADE_SEED_YAW, slot);
    let pitch_prev = hash_signed(MICRO_SACCADE_SEED_PITCH, prev_slot) * 0.65;
    let pitch_curr = hash_signed(MICRO_SACCADE_SEED_PITCH, slot) * 0.65;

    let yaw = (yaw_prev + (yaw_curr - yaw_prev) * blend) * amp;
    let pitch = (pitch_prev + (pitch_curr - pitch_prev) * blend) * amp;
    (yaw, pitch)
}

#[allow(clippy::too_many_arguments)]
fn build_gaze_pose(
    eye_yaw: f32,
    eye_pitch: f32,
    head_yaw: f32,
    head_pitch: f32,
    spine_yaw: f32,
    distance: Option<f32>,
    max_eye_yaw: f32,
    triggered_blink: bool,
) -> GazePose {
    // Subtle physiological eye vergence for nearby targets (left eye sits at +X, turns slightly -yaw).
    let vergence = match distance {
        Some(d) if d.is_finite() && d > 0.08 => (HALF_IPD_METERS / d).atan().min(0.12),
        _ => 0.0,
    };
    let left_yaw = (eye_yaw - vergence).clamp(-max_eye_yaw, max_eye_yaw);
    let right_yaw = (eye_yaw + vergence).clamp(-max_eye_yaw, max_eye_yaw);

    // In right-handed Y-up +Z-forward coordinates, Quat::from_rotation_x(-pitch) tilts +Z toward +Y.
    let left_eye_rot = Quat::from_rotation_y(left_yaw) * Quat::from_rotation_x(-eye_pitch);
    let right_eye_rot = Quat::from_rotation_y(right_yaw) * Quat::from_rotation_x(-eye_pitch);
    let head_rot = Quat::from_rotation_y(head_yaw) * Quat::from_rotation_x(-head_pitch);
    let spine_rot = Quat::from_rotation_y(spine_yaw);

    GazePose {
        eye_yaw,
        eye_pitch,
        head_yaw,
        head_pitch,
        spine_yaw,
        left_eye_rot,
        right_eye_rot,
        head_rot,
        spine_rot,
        triggered_blink,
    }
}

/// Declarative 3D character performance directive encoded on [`Cutscene::events`].
///
/// Authored with [`event_gaze`], [`event_expression`], [`event_gesture`], or
/// [`event_hand_ik`] (or plain human-readable [`EventCue`] strings) and parsed
/// deterministically via [`parse_performance_event`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PerformanceDirective {
    /// Redirect an actor's 3D gaze solver to a new [`GazeTarget`].
    SetGaze {
        /// Bound actor name (matched ASCII case-insensitively).
        actor: String,
        /// Destination gaze target.
        target: GazeTarget,
    },
    /// Switch an actor's facial [`ExpressionPreset`] with blend `strength` in `0.0..=1.0`.
    SetExpression {
        /// Bound actor name (matched ASCII case-insensitively).
        actor: String,
        /// Target facial expression preset.
        preset: ExpressionPreset,
        /// Expression blend intensity in `0.0..=1.0`.
        strength: f32,
    },
    /// Trigger a timed layered 3D gesture overlay over a skeletal region.
    TriggerGesture {
        /// Bound actor name (matched ASCII case-insensitively).
        actor: String,
        /// Animation clip name to overlay.
        clip: String,
        /// Skeletal region mask name (e.g. `"upper_body"`, `"right_arm"`).
        region: String,
        /// Peak blend weight in `0.0..=1.0`.
        weight: f32,
        /// Active duration of the gesture in timeline frames.
        duration_frames: u32,
    },
    /// Enable or clear a world-space IK constraint on an actor's left or right hand.
    SetHandIk {
        /// Bound actor name (matched ASCII case-insensitively).
        actor: String,
        /// `true` for the right hand, `false` for the left hand.
        right_hand: bool,
        /// World-space `[x, y, z]` target position, or `None` to release the hand IK constraint.
        target: Option<[f32; 3]>,
        /// IK blend weight in `0.0..=1.0`.
        weight: f32,
    },
}

/// Event cue name for [`PerformanceDirective::SetGaze`].
pub const EVENT_PERF_GAZE: &str = "perf:gaze";
/// Event cue name for [`PerformanceDirective::SetExpression`].
pub const EVENT_PERF_EXPRESSION: &str = "perf:expression";
/// Event cue name for [`PerformanceDirective::TriggerGesture`].
pub const EVENT_PERF_GESTURE: &str = "perf:gesture";
/// Event cue name for [`PerformanceDirective::SetHandIk`].
pub const EVENT_PERF_HAND_IK: &str = "perf:hand_ik";

/// Construct a standard [`EventCue`] scheduling [`PerformanceDirective::SetGaze`] at `frame`.
pub fn event_gaze(frame: u64, actor: impl AsRef<str>, target: GazeTarget) -> EventCue {
    let target_str = match target {
        GazeTarget::None => "none".to_owned(),
        GazeTarget::Camera => "camera".to_owned(),
        GazeTarget::WorldPoint([x, y, z]) => format!("world({x}, {y}, {z})"),
        GazeTarget::RelativeOffset([x, y, z]) => format!("offset({x}, {y}, {z})"),
    };
    EventCue::new(EVENT_PERF_GAZE, frame)
        .with_payload(format!("{} -> {target_str}", actor.as_ref().trim()))
}

/// Construct a standard [`EventCue`] scheduling [`PerformanceDirective::SetExpression`] at `frame`.
pub fn event_expression(
    frame: u64,
    actor: impl AsRef<str>,
    preset: ExpressionPreset,
    strength: f32,
) -> EventCue {
    let clamped = clamp01(strength);
    EventCue::new(EVENT_PERF_EXPRESSION, frame).with_payload(format!(
        "{} -> {} @ {clamped}",
        actor.as_ref().trim(),
        preset.as_str()
    ))
}

/// Construct a standard [`EventCue`] scheduling [`PerformanceDirective::TriggerGesture`] at `frame`.
pub fn event_gesture(
    frame: u64,
    actor: impl AsRef<str>,
    clip: impl AsRef<str>,
    region: impl AsRef<str>,
    weight: f32,
    duration_frames: u32,
) -> EventCue {
    let clamped = clamp01(weight);
    EventCue::new(EVENT_PERF_GESTURE, frame).with_payload(format!(
        "{} -> {} | {} | {clamped} | {duration_frames}",
        actor.as_ref().trim(),
        clip.as_ref().trim(),
        region.as_ref().trim(),
    ))
}

/// Construct a standard [`EventCue`] scheduling [`PerformanceDirective::SetHandIk`] at `frame`.
pub fn event_hand_ik(
    frame: u64,
    actor: impl AsRef<str>,
    right_hand: bool,
    target: Option<[f32; 3]>,
    weight: f32,
) -> EventCue {
    let side = if right_hand { "right" } else { "left" };
    let clamped = clamp01(weight);
    let payload = match target {
        Some([x, y, z]) => format!(
            "{} -> {side} | ({x}, {y}, {z}) | {clamped}",
            actor.as_ref().trim()
        ),
        None => format!("{} -> {side} | none | 0", actor.as_ref().trim()),
    };
    EventCue::new(EVENT_PERF_HAND_IK, frame).with_payload(payload)
}

/// Deterministically parse a [`PerformanceDirective`] from a standard [`EventCue`].
///
/// Returns `None` for unrelated application events or malformed payloads.
pub fn parse_performance_event(cue: &EventCue) -> Option<PerformanceDirective> {
    let payload = cue.payload.as_deref()?.trim();
    if payload.is_empty() {
        return None;
    }
    let name = cue.name.trim().to_ascii_lowercase();
    match name.as_str() {
        "perf:gaze" => parse_gaze_payload(payload),
        "perf:expression" | "perf:expr" => parse_expression_payload(payload),
        "perf:gesture" => parse_gesture_payload(payload),
        "perf:hand_ik" | "perf:handik" => parse_hand_ik_payload(payload),
        _ => None,
    }
}

fn split_actor_rhs(payload: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = payload
        .split_once("->")
        .or_else(|| payload.split_once('|'))
        .or_else(|| payload.split_once(':'))?;
    let actor = lhs.trim();
    let body = rhs.trim();
    if actor.is_empty() || body.is_empty() {
        return None;
    }
    Some((actor, body))
}

fn parse_vec3_components(raw: &str) -> Option<[f32; 3]> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['(', '['])
        .trim_end_matches([')', ']']);
    let mut parts = trimmed.split(',').map(str::trim);
    let x: f32 = parts.next()?.parse().ok()?;
    let y: f32 = parts.next()?.parse().ok()?;
    let z: f32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    Some([x, y, z])
}

fn parse_gaze_payload(payload: &str) -> Option<PerformanceDirective> {
    let (actor, rhs) = split_actor_rhs(payload)?;
    let lower = rhs.to_ascii_lowercase();
    let target = if matches!(lower.as_str(), "none" | "clear" | "neutral" | "off") {
        GazeTarget::None
    } else if matches!(lower.as_str(), "camera" | "cam") {
        GazeTarget::Camera
    } else if let Some(inner) = strip_func_prefix(rhs, &["world", "point"]) {
        GazeTarget::WorldPoint(parse_vec3_components(inner)?)
    } else if let Some(inner) = strip_func_prefix(rhs, &["offset", "relative", "rel"]) {
        GazeTarget::RelativeOffset(parse_vec3_components(inner)?)
    } else {
        GazeTarget::WorldPoint(parse_vec3_components(rhs)?)
    };

    Some(PerformanceDirective::SetGaze {
        actor: actor.to_owned(),
        target,
    })
}

fn strip_func_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    for prefix in prefixes {
        if lower.starts_with(prefix) {
            let rest = text[prefix.len()..].trim();
            if rest.starts_with('(') || rest.starts_with('[') || rest.starts_with(':') {
                return Some(rest.trim_start_matches(':').trim());
            }
        }
    }
    None
}

fn parse_expression_payload(payload: &str) -> Option<PerformanceDirective> {
    let (actor, rhs) = split_actor_rhs(payload)?;
    let (preset_str, strength) = if let Some((p, s)) = rhs.split_once('@') {
        let parsed: f32 = s.trim().parse().ok()?;
        (p.trim(), clamp01(parsed))
    } else if let Some((p, s)) = rhs.split_once(['|', ',']) {
        let parsed: f32 = s.trim().parse().ok()?;
        (p.trim(), clamp01(parsed))
    } else {
        (rhs, 1.0)
    };
    let preset = ExpressionPreset::from_name(preset_str)?;
    Some(PerformanceDirective::SetExpression {
        actor: actor.to_owned(),
        preset,
        strength,
    })
}

fn parse_gesture_payload(payload: &str) -> Option<PerformanceDirective> {
    let (actor, rhs) = split_actor_rhs(payload)?;
    let parts: Vec<&str> = rhs.split('|').map(str::trim).collect();
    let clip = (*parts.first()?).trim();
    if clip.is_empty() {
        return None;
    }
    let region = parts
        .get(1)
        .copied()
        .filter(|s| !s.is_empty())
        .unwrap_or("upper_body");
    let weight = match parts.get(2).copied().filter(|s| !s.is_empty()) {
        Some(w) => clamp01(w.parse::<f32>().ok()?),
        None => 1.0,
    };
    let duration_frames = match parts.get(3).copied().filter(|s| !s.is_empty()) {
        Some(d) => d.parse::<u32>().ok()?,
        None => 24,
    };
    Some(PerformanceDirective::TriggerGesture {
        actor: actor.to_owned(),
        clip: clip.to_owned(),
        region: region.to_owned(),
        weight,
        duration_frames,
    })
}

fn parse_hand_ik_payload(payload: &str) -> Option<PerformanceDirective> {
    let (actor, rhs) = split_actor_rhs(payload)?;
    let parts: Vec<&str> = rhs.split('|').map(str::trim).collect();
    let side = parts.first()?.to_ascii_lowercase();
    let right_hand = match side.as_str() {
        "right" | "r" | "right_hand" | "righthand" => true,
        "left" | "l" | "left_hand" | "lefthand" => false,
        _ => return None,
    };
    let target_raw = parts.get(1).copied().unwrap_or("none");
    let target_lower = target_raw.to_ascii_lowercase();
    let target = if matches!(target_lower.as_str(), "none" | "clear" | "off") {
        None
    } else {
        Some(parse_vec3_components(target_raw)?)
    };
    let weight = match parts.get(2).copied().filter(|s| !s.is_empty()) {
        Some(w) => clamp01(w.parse::<f32>().ok()?),
        None => {
            if target.is_some() {
                1.0
            } else {
                0.0
            }
        }
    };
    Some(PerformanceDirective::SetHandIk {
        actor: actor.to_owned(),
        right_hand,
        target,
        weight,
    })
}

/// Per-actor binding connecting a [`Cutscene`]'s subtitles and event cues to a
/// 3D character's morph targets, blink scheduler, and gaze solver.
#[derive(Clone, Debug)]
pub struct ActorPerformanceBinding {
    /// Actor name matched ASCII case-insensitively against [`SubtitleCue::speaker`],
    /// [`crate::Character3dActor::name`], and [`PerformanceDirective`] actor fields.
    pub actor_name: String,
    /// Mapping from visemes, blinks, and expressions to 3D morph target weights.
    pub morph_map: VisemeMorphMap,
    /// Deterministic natural blink schedule and explicit eye overrides.
    pub blink_track: BlinkTrack,
    /// Hierarchical eye/head/spine gaze tracking parameters.
    pub gaze_config: GazeConfig,
    /// Default facial expression active before any [`PerformanceDirective::SetExpression`] cue.
    pub default_expression: ExpressionPreset,
    /// Default gaze target active before any [`PerformanceDirective::SetGaze`] cue.
    pub default_gaze: GazeTarget,
    /// Approximate world-space head pivot `[x, y, z]` used when solving gaze direction.
    pub head_world_pos: [f32; 3],
    /// World-space forward direction `[x, y, z]` of the actor's torso (defaults to `[0.0, 0.0, 1.0]`).
    pub forward_dir: [f32; 3],
    /// Optional explicit [`LipSyncTrack`] override. When `None`, synchronized lip-sync
    /// tracks are synthesized directly from matching [`SubtitleCue`]s in [`Cutscene::subtitles`].
    pub lip_sync_override: Option<LipSyncTrack>,
    /// Cel-hold cadence used when synthesizing lip-sync from subtitles (defaults to [`Cadence::OnTwos`]).
    pub lip_sync_cadence: Cadence,
    /// Peak co-articulation carryover weight (`0.0..=1.0`, default `0.35`) smoothing viseme transitions.
    pub coarticulation: f32,
}

impl ActorPerformanceBinding {
    /// Construct a binding for `actor_name` using [`VisemeMorphMap::auto`],
    /// default [`BlinkTrack`], default [`GazeConfig`], neutral expression,
    /// neutral forward gaze, head height `1.55m`, and `+Z` forward.
    pub fn new(actor_name: impl Into<String>) -> Self {
        Self {
            actor_name: actor_name.into(),
            morph_map: VisemeMorphMap::auto(),
            blink_track: BlinkTrack::default(),
            gaze_config: GazeConfig::default(),
            default_expression: ExpressionPreset::Neutral,
            default_gaze: GazeTarget::None,
            head_world_pos: [0.0, 1.55, 0.0],
            forward_dir: [0.0, 0.0, 1.0],
            lip_sync_override: None,
            lip_sync_cadence: Cadence::OnTwos,
            coarticulation: 0.35,
        }
    }

    /// Override [`Self::morph_map`].
    pub fn with_morph_map(mut self, morph_map: VisemeMorphMap) -> Self {
        self.morph_map = morph_map;
        self
    }

    /// Override [`Self::blink_track`].
    pub fn with_blink_track(mut self, blink_track: BlinkTrack) -> Self {
        self.blink_track = blink_track;
        self
    }

    /// Override [`Self::gaze_config`].
    #[inline]
    pub const fn with_gaze_config(mut self, gaze_config: GazeConfig) -> Self {
        self.gaze_config = gaze_config;
        self
    }

    /// Set [`Self::default_expression`].
    #[inline]
    pub const fn with_default_expression(mut self, expression: ExpressionPreset) -> Self {
        self.default_expression = expression;
        self
    }

    /// Set [`Self::default_gaze`].
    #[inline]
    pub const fn with_default_gaze(mut self, gaze: GazeTarget) -> Self {
        self.default_gaze = gaze;
        self
    }

    /// Set [`Self::head_world_pos`].
    #[inline]
    pub const fn with_head_world_pos(mut self, head_world_pos: [f32; 3]) -> Self {
        self.head_world_pos = head_world_pos;
        self
    }

    /// Set [`Self::forward_dir`].
    #[inline]
    pub const fn with_forward_dir(mut self, forward_dir: [f32; 3]) -> Self {
        self.forward_dir = forward_dir;
        self
    }

    /// Supply an explicit [`LipSyncTrack`] overriding automatic subtitle lip-sync synthesis.
    pub fn with_lip_sync(mut self, track: LipSyncTrack) -> Self {
        self.lip_sync_override = Some(track);
        self
    }

    /// Override [`Self::lip_sync_cadence`] for subtitle-synthesized lip-sync.
    #[inline]
    pub const fn with_lip_sync_cadence(mut self, cadence: Cadence) -> Self {
        self.lip_sync_cadence = cadence;
        self
    }

    /// Set [`Self::coarticulation`] blend strength (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_coarticulation(mut self, coarticulation: f32) -> Self {
        self.coarticulation = clamp01(coarticulation);
        self
    }
}

/// Active layered 3D gesture overlay sampled at a specific cutscene frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveGesture3d {
    /// Gesture animation clip identifier.
    pub clip: String,
    /// Skeletal region mask name (e.g. `"upper_body"`, `"right_arm"`).
    pub region: String,
    /// Smooth ease-in/out modulated blend weight at this frame (`0.0..=1.0`).
    pub weight: f32,
    /// Frames elapsed since the gesture began (`0.0..duration_frames as f64`).
    pub elapsed_frames: f64,
    /// Authored gesture duration in timeline frames.
    pub duration_frames: u32,
}

/// Complete deterministic 3D performance state evaluated for one actor at one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorPerformanceSample {
    /// Bound actor name.
    pub actor_name: String,
    /// Active anime mouth viseme.
    pub active_viseme: Viseme,
    /// Effective eyelid blink closure (`0.0` = open, `1.0` = closed), merging
    /// [`BlinkTrack`] and gaze-saccade blinks.
    pub blink_closure: f32,
    /// Active facial [`ExpressionPreset`].
    pub expression: ExpressionPreset,
    /// Evaluated 3D morph target weights keyed by morph name, clamped to `0.0..=1.0`.
    pub morph_weights: BTreeMap<String, f32>,
    /// Solved hierarchical 3D gaze pose (`LeftEye`, `RightEye`, `Head`, `Spine2`).
    pub gaze: GazePose,
    /// Currently active layered 3D gestures with ease-in/out modulated weights.
    pub active_gestures: Vec<ActiveGesture3d>,
    /// Optional active left-hand world-space IK constraint `([x, y, z], weight)`.
    pub left_hand_ik: Option<([f32; 3], f32)>,
    /// Optional active right-hand world-space IK constraint `([x, y, z], weight)`.
    pub right_hand_ik: Option<([f32; 3], f32)>,
    /// Active dialogue line spoken by this actor at this frame, if any.
    pub speaking_line: Option<String>,
}

/// Zero-second-timeline bridge evaluating 3D facial morphs, blinks, gaze poses,
/// layered gestures, and hand IK directly from an existing [`Cutscene`].
#[derive(Clone, Debug, Default)]
pub struct CutsceneBridge3d {
    /// Actor performance bindings evaluated in order on every [`Self::evaluate`] call.
    pub bindings: Vec<ActorPerformanceBinding>,
}

impl CutsceneBridge3d {
    /// Construct a bridge from `bindings`.
    pub fn new(bindings: Vec<ActorPerformanceBinding>) -> Self {
        Self { bindings }
    }

    /// Construct a bridge attached to an existing [`Cutscene`] and `bindings`
    /// without duplicating any cutscene timeline tracks.
    pub fn from_cutscene(_cutscene: &Cutscene, bindings: Vec<ActorPerformanceBinding>) -> Self {
        Self { bindings }
    }

    /// Append an [`ActorPerformanceBinding`] to this bridge.
    pub fn push_binding(&mut self, binding: ActorPerformanceBinding) -> &mut Self {
        self.bindings.push(binding);
        self
    }

    /// Borrow all bound actor configurations.
    #[inline]
    pub fn bindings(&self) -> &[ActorPerformanceBinding] {
        &self.bindings
    }

    /// Deterministically evaluate every bound actor at `global_frame`.
    ///
    /// Safe for arbitrary forward/backward scrubbing and seeking:
    /// 1. Matches active [`SubtitleCue`]s by `speaker` (ASCII case-insensitive) and
    ///    samples either [`ActorPerformanceBinding::lip_sync_override`] or a
    ///    synthesized [`LipSyncTrack::from_subtitle`] with co-articulation smoothing.
    /// 2. Replays [`Cutscene::events`] [`PerformanceDirective`]s chronologically up
    ///    to `global_frame` for expression, gaze target, active eased gesture
    ///    overlays, and left/right hand IK targets.
    /// 3. Solves hierarchical 3D [`GazePose`] with analytic saccade follow-through
    ///    and merges gaze-saccade blinks into [`BlinkTrack`] closure.
    pub fn evaluate(
        &self,
        cutscene: &Cutscene,
        global_frame: f64,
        camera_eye: Vec3,
        reduced_motion: bool,
    ) -> Vec<ActorPerformanceSample> {
        let safe_frame = if global_frame.is_finite() && global_frame >= 0.0 {
            global_frame
        } else {
            0.0
        };
        let frame_u64 = (safe_frame + FRAME_FLOOR_EPS).floor() as u64;
        let fps = cutscene.frame_rate.fps().max(1.0);
        let time_secs = (safe_frame / fps) as f32;

        // Collect and stably sort performance directives chronologically once per frame.
        let mut directives: Vec<(u64, PerformanceDirective)> = cutscene
            .events
            .cues()
            .iter()
            .filter(|cue| cue.trigger_frame <= frame_u64)
            .filter_map(|cue| Some((cue.trigger_frame, parse_performance_event(cue)?)))
            .collect();
        directives.sort_by_key(|(trigger, _)| *trigger);

        let mut samples = Vec::with_capacity(self.bindings.len());

        for binding in &self.bindings {
            let active_cue = find_active_subtitle_for_actor(
                cutscene.subtitles.cues(),
                &binding.actor_name,
                frame_u64,
            );
            let speaking_line = active_cue.map(|cue| cue.text.clone());

            let (active_viseme, prev_viseme, coart_blend) = if let Some(ref track) =
                binding.lip_sync_override
            {
                sample_viseme_with_coarticulation(
                    track,
                    safe_frame,
                    frame_u64,
                    binding.coarticulation,
                )
            } else if let Some(cue) = active_cue {
                let synthesized =
                    LipSyncTrack::from_subtitle(cue, cutscene.frame_rate, binding.lip_sync_cadence);
                sample_viseme_with_coarticulation(
                    &synthesized,
                    safe_frame,
                    frame_u64,
                    binding.coarticulation,
                )
            } else {
                (Viseme::Closed, None, 0.0)
            };

            let mut expression = binding.default_expression;
            let mut expression_strength = 1.0_f32;
            let mut gaze_target = binding.default_gaze;
            let mut prev_gaze_target: Option<GazeTarget> = None;
            let mut gaze_change_frame: Option<u64> = None;
            let mut active_gestures: Vec<ActiveGesture3d> = Vec::new();
            let mut left_hand_ik: Option<([f32; 3], f32)> = None;
            let mut right_hand_ik: Option<([f32; 3], f32)> = None;

            for (trigger_frame, directive) in &directives {
                if !directive_matches_actor(directive, &binding.actor_name) {
                    continue;
                }
                match directive {
                    PerformanceDirective::SetGaze { target, .. } => {
                        if *target != gaze_target {
                            prev_gaze_target = Some(gaze_target);
                            gaze_target = *target;
                            gaze_change_frame = Some(*trigger_frame);
                        }
                    }
                    PerformanceDirective::SetExpression {
                        preset, strength, ..
                    } => {
                        expression = *preset;
                        expression_strength = clamp01(*strength);
                    }
                    PerformanceDirective::TriggerGesture {
                        clip,
                        region,
                        weight,
                        duration_frames,
                        ..
                    } => {
                        if *duration_frames > 0 {
                            let elapsed = safe_frame - *trigger_frame as f64;
                            if elapsed >= 0.0 && elapsed < f64::from(*duration_frames) {
                                let env = gesture_envelope(elapsed, *duration_frames);
                                active_gestures.push(ActiveGesture3d {
                                    clip: clip.clone(),
                                    region: region.clone(),
                                    weight: clamp01(*weight) * env,
                                    elapsed_frames: elapsed,
                                    duration_frames: *duration_frames,
                                });
                            }
                        }
                    }
                    PerformanceDirective::SetHandIk {
                        right_hand,
                        target,
                        weight,
                        ..
                    } => {
                        let entry = target.map(|pos| (pos, clamp01(*weight)));
                        if *right_hand {
                            right_hand_ik = entry;
                        } else {
                            left_hand_ik = entry;
                        }
                    }
                }
            }

            let head_pos = Vec3::from_array(binding.head_world_pos);
            let forward = Vec3::from_array(binding.forward_dir);

            let (gaze, saccade_blink_closure) = solve_scrub_gaze(
                head_pos,
                forward,
                gaze_target,
                prev_gaze_target,
                gaze_change_frame,
                safe_frame,
                fps,
                time_secs,
                camera_eye,
                reduced_motion,
                &binding.gaze_config,
            );

            let track_blink_closure =
                eye_state_to_blink_closure(binding.blink_track.sample_eyes(frame_u64));
            let blink_closure = track_blink_closure
                .max(saccade_blink_closure)
                .clamp(0.0, 1.0);

            let morph_weights = binding.morph_map.evaluate_weights(
                active_viseme,
                prev_viseme,
                coart_blend,
                blink_closure,
                expression,
                expression_strength,
            );

            samples.push(ActorPerformanceSample {
                actor_name: binding.actor_name.clone(),
                active_viseme,
                blink_closure,
                expression,
                morph_weights,
                gaze,
                active_gestures,
                left_hand_ik,
                right_hand_ik,
                speaking_line,
            });
        }

        samples
    }

    /// Write evaluated [`ActorPerformanceSample::morph_weights`] directly into
    /// matching [`Scene3d::skins`] morph weight slices.
    ///
    /// Matches `skin_actor_names[i]` against [`ActorPerformanceSample::actor_name`]
    /// ASCII case-insensitively and resolves each skin's `model_morph_names[i]`
    /// with normalized case-/separator-insensitive alias matching.
    pub fn apply_morphs_to_scene(
        samples: &[ActorPerformanceSample],
        scene: &mut Scene3d,
        skin_actor_names: &[&str],
        model_morph_names: &[Vec<String>],
    ) {
        let skin_count = scene
            .skins
            .len()
            .min(skin_actor_names.len())
            .min(model_morph_names.len());

        for idx in 0..skin_count {
            let actor_name = skin_actor_names[idx];
            let Some(sample) = samples
                .iter()
                .find(|s| s.actor_name.eq_ignore_ascii_case(actor_name))
            else {
                continue;
            };
            let morph_names: Vec<&str> =
                model_morph_names[idx].iter().map(String::as_str).collect();
            let skin = &mut scene.skins[idx];
            if skin.morphs.len() != morph_names.len() {
                skin.morphs.resize(morph_names.len(), 0.0);
            }
            resolve_named_weights_into_slice(&sample.morph_weights, &morph_names, &mut skin.morphs);
        }
    }
}

fn find_active_subtitle_for_actor<'a>(
    cues: &'a [SubtitleCue],
    actor_name: &str,
    frame: u64,
) -> Option<&'a SubtitleCue> {
    cues.iter()
        .filter(|cue| {
            cue.is_active(frame)
                && cue
                    .speaker
                    .as_deref()
                    .is_some_and(|speaker| speaker.trim().eq_ignore_ascii_case(actor_name.trim()))
        })
        .max_by_key(|cue| cue.start_frame)
}

fn sample_viseme_with_coarticulation(
    track: &LipSyncTrack,
    global_frame: f64,
    frame_u64: u64,
    max_coarticulation: f32,
) -> (Viseme, Option<Viseme>, f32) {
    let active = track.sample(frame_u64);
    let coart_cap = clamp01(max_coarticulation);
    if coart_cap <= 0.0 || track.keys.is_empty() {
        return (active, None, 0.0);
    }

    let step = track.cadence.step_size().max(1);
    let quantized = if frame_u64 >= track.keys[0].frame {
        let first = track.keys[0].frame;
        first.saturating_add(track.cadence.quantize(frame_u64 - first))
    } else {
        return (active, None, 0.0);
    };

    let idx = track.keys.partition_point(|k| k.frame <= quantized);
    if idx == 0 {
        return (active, None, 0.0);
    }
    let curr_key = track.keys[idx - 1];
    let prev_viseme = if idx >= 2 {
        track.keys[idx - 2].viseme
    } else {
        Viseme::Closed
    };
    if prev_viseme == active {
        return (active, None, 0.0);
    }

    let elapsed = (global_frame - curr_key.frame as f64).max(0.0);
    let window = step as f64;
    if elapsed < window {
        let frac = (1.0 - (elapsed / window) as f32).clamp(0.0, 1.0);
        (active, Some(prev_viseme), coart_cap * frac)
    } else {
        (active, None, 0.0)
    }
}

fn directive_matches_actor(directive: &PerformanceDirective, actor_name: &str) -> bool {
    let target_actor = match directive {
        PerformanceDirective::SetGaze { actor, .. }
        | PerformanceDirective::SetExpression { actor, .. }
        | PerformanceDirective::TriggerGesture { actor, .. }
        | PerformanceDirective::SetHandIk { actor, .. } => actor.as_str(),
    };
    target_actor.eq_ignore_ascii_case(actor_name) || target_actor == "*"
}

#[inline]
fn smoothstep(t: f32) -> f32 {
    let u = clamp01(t);
    u * u * (3.0 - 2.0 * u)
}

fn gesture_envelope(elapsed_frames: f64, duration_frames: u32) -> f32 {
    if duration_frames <= 1 {
        return 1.0;
    }
    let dur = f64::from(duration_frames);
    let fade_in = (dur * 0.2).clamp(1.0, 6.0).min(dur * 0.5);
    let fade_out = (dur * 0.25).clamp(1.0, 8.0).min(dur * 0.5);

    if elapsed_frames < fade_in {
        smoothstep((elapsed_frames / fade_in) as f32)
    } else if elapsed_frames > dur - fade_out {
        smoothstep(((dur - elapsed_frames) / fade_out) as f32)
    } else {
        1.0
    }
}

#[inline]
fn eye_state_to_blink_closure(state: EyeState) -> f32 {
    match state {
        EyeState::Closed => 1.0,
        EyeState::HalfBlink => 0.5,
        EyeState::Open | EyeState::WideShock | EyeState::HappyArc | EyeState::Glare => 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn solve_scrub_gaze(
    head_pos: Vec3,
    forward: Vec3,
    target: GazeTarget,
    prev_target: Option<GazeTarget>,
    change_frame: Option<u64>,
    global_frame: f64,
    fps: f64,
    time_secs: f32,
    camera_eye: Vec3,
    reduced_motion: bool,
    config: &GazeConfig,
) -> (GazePose, f32) {
    let Some(prev) = prev_target else {
        return (
            GazeSolver::solve_at_frame(
                head_pos,
                forward,
                target,
                camera_eye,
                time_secs,
                reduced_motion,
                config,
            ),
            0.0,
        );
    };
    let Some(t_change) = change_frame else {
        return (
            GazeSolver::solve_at_frame(
                head_pos,
                forward,
                target,
                camera_eye,
                time_secs,
                reduced_motion,
                config,
            ),
            0.0,
        );
    };

    let elapsed_frames = (global_frame - t_change as f64).max(0.0);
    let dt = (elapsed_frames / fps) as f32;

    let (prev_yaw, prev_pitch, _) = target_angles(head_pos, forward, prev, camera_eye);
    let (curr_yaw, curr_pitch, curr_dist) = target_angles(head_pos, forward, target, camera_eye);

    let (prev_spine_yaw, prev_head_yaw, prev_head_pitch) =
        steady_body_angles(prev_yaw, prev_pitch, config);
    let (des_spine_yaw, des_head_yaw, des_head_pitch) =
        steady_body_angles(curr_yaw, curr_pitch, config);

    let max_spine_yaw = sanitize_non_neg(config.max_spine_yaw_rad);
    let max_head_yaw = sanitize_non_neg(config.max_head_yaw_rad);
    let max_head_pitch = sanitize_non_neg(config.max_head_pitch_rad);
    let max_eye_yaw = sanitize_non_neg(config.max_eye_yaw_rad);
    let max_eye_pitch = sanitize_non_neg(config.max_eye_pitch_rad);
    let eye_w = clamp01(config.eye_weight);

    let spine_yaw = damp_angle(prev_spine_yaw, des_spine_yaw, config.spine_speed, dt)
        .clamp(-max_spine_yaw, max_spine_yaw);
    let head_yaw = damp_angle(prev_head_yaw, des_head_yaw, config.head_speed, dt)
        .clamp(-max_head_yaw, max_head_yaw);
    let head_pitch = damp_angle(prev_head_pitch, des_head_pitch, config.head_speed, dt)
        .clamp(-max_head_pitch, max_head_pitch);

    let prev_eye_yaw =
        ((prev_yaw - prev_spine_yaw - prev_head_yaw) * eye_w).clamp(-max_eye_yaw, max_eye_yaw);
    let prev_eye_pitch =
        ((prev_pitch - prev_head_pitch) * eye_w).clamp(-max_eye_pitch, max_eye_pitch);

    let des_eye_yaw = ((curr_yaw - spine_yaw - head_yaw) * eye_w).clamp(-max_eye_yaw, max_eye_yaw);
    let des_eye_pitch = ((curr_pitch - head_pitch) * eye_w).clamp(-max_eye_pitch, max_eye_pitch);

    let base_eye_yaw = damp_angle(prev_eye_yaw, des_eye_yaw, config.eye_speed, dt)
        .clamp(-max_eye_yaw, max_eye_yaw);
    let base_eye_pitch = damp_angle(prev_eye_pitch, des_eye_pitch, config.eye_speed, dt)
        .clamp(-max_eye_pitch, max_eye_pitch);

    let (micro_yaw, micro_pitch) = if reduced_motion || matches!(target, GazeTarget::None) {
        (0.0, 0.0)
    } else {
        micro_saccade(time_secs, config.micro_saccade_amplitude)
    };
    let eye_yaw = (base_eye_yaw + micro_yaw).clamp(-max_eye_yaw, max_eye_yaw);
    let eye_pitch = (base_eye_pitch + micro_pitch).clamp(-max_eye_pitch, max_eye_pitch);

    let jump = (curr_yaw - prev_yaw).hypot(curr_pitch - prev_pitch);
    let threshold = sanitize_non_neg(config.saccade_blink_threshold_rad);
    let is_saccade_blink =
        threshold > 0.0 && jump >= threshold && elapsed_frames < SACCADE_BLINK_FRAMES;
    let saccade_closure = if is_saccade_blink {
        if elapsed_frames < 1.0 || elapsed_frames >= SACCADE_BLINK_FRAMES - 1.0 {
            0.5
        } else {
            1.0
        }
    } else {
        0.0
    };

    let pose = build_gaze_pose(
        eye_yaw,
        eye_pitch,
        head_yaw,
        head_pitch,
        spine_yaw,
        curr_dist,
        max_eye_yaw,
        is_saccade_blink,
    );
    (pose, saccade_closure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::SubtitleCue;
    use crate::director::Shot;
    use crate::timing::FrameRate;
    use rndr_character::Person;
    use rndr_motion::{Model, OrbitCamera, Project};
    use std::sync::Arc;

    #[test]
    fn morph_map_presets_cover_all_visemes_and_expressions() {
        for standard in [
            MorphStandard::RndrCharacter,
            MorphStandard::ArKit,
            MorphStandard::Vrm,
            MorphStandard::Auto,
        ] {
            let map = VisemeMorphMap::for_standard(standard);
            assert_eq!(map.standard, standard);
            assert_eq!(map.visemes.len(), Viseme::ALL.len());
            for viseme in Viseme::ALL {
                assert!(
                    map.visemes.iter().any(|(v, _)| *v == viseme),
                    "{standard:?} missing viseme {viseme:?}"
                );
                let weights =
                    map.evaluate_weights(viseme, None, 0.0, 0.0, ExpressionPreset::Neutral, 0.0);
                for &w in weights.values() {
                    assert!((0.0..=1.0).contains(&w), "weight out of range: {w}");
                }
            }
            for expr in ExpressionPreset::ALL {
                assert!(
                    map.expressions.contains_key(&expr),
                    "{standard:?} missing expression {expr:?}"
                );
            }
            assert!(!map.blink_left.is_empty());
            assert!(!map.blink_right.is_empty());
        }
    }

    #[test]
    fn viseme_coarticulation_and_clamping() {
        let map = VisemeMorphMap::arkit();
        let pure_a = map.evaluate_weights(
            Viseme::WideA,
            Some(Viseme::TightU),
            0.0,
            0.0,
            ExpressionPreset::Neutral,
            0.0,
        );
        let half = map.evaluate_weights(
            Viseme::WideA,
            Some(Viseme::TightU),
            0.5,
            0.0,
            ExpressionPreset::Neutral,
            0.0,
        );
        let pure_u = map.evaluate_weights(
            Viseme::WideA,
            Some(Viseme::TightU),
            1.0,
            0.0,
            ExpressionPreset::Neutral,
            0.0,
        );

        let jaw_a = pure_a["jawOpen"];
        let jaw_half = half["jawOpen"];
        let jaw_u = pure_u["jawOpen"];
        assert!((jaw_half - 0.5 * (jaw_a + jaw_u)).abs() < 1e-5);
        assert!(half["mouthPucker"] > 0.0 && half["mouthPucker"] < pure_u["mouthPucker"]);

        // Excessive inputs still clamp strictly to [0.0, 1.0].
        let saturated = map.evaluate_weights(
            Viseme::WideA,
            Some(Viseme::Gritted),
            f32::NAN,
            3.5,
            ExpressionPreset::Surprised,
            4.0,
        );
        assert_eq!(saturated["eyeBlinkLeft"], 1.0);
        assert_eq!(saturated["eyeBlinkRight"], 1.0);
        for &w in saturated.values() {
            assert!(w.is_finite() && (0.0..=1.0).contains(&w));
        }
    }

    #[test]
    fn bilateral_blink_does_not_double() {
        let map = VisemeMorphMap::rndr_character();
        let w = map.evaluate_weights(
            Viseme::Closed,
            None,
            0.0,
            0.4,
            ExpressionPreset::Neutral,
            0.0,
        );
        assert!((w["Blink"] - 0.4).abs() < 1e-6);
        assert!((w["Blink left"] - 0.4).abs() < 1e-6);
        assert!((w["Blink right"] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn resolve_to_morph_slice_normalizes_and_clears_stale_values() {
        let map = VisemeMorphMap::auto();
        let named =
            map.evaluate_weights(Viseme::WideA, None, 0.0, 0.75, ExpressionPreset::Happy, 1.0);
        let model_names = [
            "mouth_open",
            "JAW-OPEN",
            "vrc.v_aa",
            "blink_left",
            "unused_morph",
        ];
        let mut out = [0.99; 5];
        map.resolve_to_morph_slice(&named, &model_names, &mut out);

        assert!(out[0] > 0.9, "mouth_open should match 'Mouth open'");
        assert!(out[1] > 0.85, "JAW-OPEN should match 'jawOpen'");
        assert!(out[2] > 0.9, "vrc.v_aa should alias to VRM 'aa'");
        assert!(
            (out[3] - 0.75).abs() < 1e-5,
            "blink_left should match blink"
        );
        assert_eq!(out[4], 0.0, "unused morph must be cleared to 0.0");
    }

    #[test]
    fn gaze_solver_aligns_hierarchically_with_target_direction() {
        let config = GazeConfig::default();
        let head = Vec3::new(0.0, 1.6, 0.0);
        let forward = Vec3::Z;
        let target_pt = Vec3::new(1.5, 2.2, 4.0);
        let pose = GazeSolver::solve_at_frame(
            head,
            forward,
            GazeTarget::WorldPoint(target_pt.to_array()),
            Vec3::new(0.0, 1.6, 5.0),
            0.0,
            true,
            &config,
        );

        let expected_dir = (target_pt - head).normalize();
        // Midpoint gaze direction (using eye_yaw without vergence) must align with expected_dir.
        let mid_eye_rot =
            Quat::from_rotation_y(pose.eye_yaw) * Quat::from_rotation_x(-pose.eye_pitch);
        let actual_dir = (pose.spine_rot * pose.head_rot * mid_eye_rot) * Vec3::Z;
        assert!(
            actual_dir.dot(expected_dir) > 0.999,
            "expected {expected_dir:?}, got {actual_dir:?}"
        );
        assert!(pose.spine_yaw > 0.0);
        assert!(pose.head_yaw > 0.0);
        assert!(pose.head_pitch > 0.0);
    }

    #[test]
    fn gaze_solver_respects_anatomical_clamps_and_saccade_dynamics() {
        let config = GazeConfig::default();
        let mut solver = GazeSolver::new(config);
        let head = Vec3::new(0.0, 1.6, 0.0);
        let forward = Vec3::Z;
        let cam = Vec3::new(0.0, 1.6, 3.0);

        // First settle looking straight ahead at camera.
        for i in 0..30 {
            solver.solve_step(
                head,
                forward,
                GazeTarget::Camera,
                cam,
                1.0 / 24.0,
                i as f32 / 24.0,
                true,
            );
        }

        // Now snap target sharply to the left (+X) by ~90 deg -> should trigger a saccade blink
        // and eyes must lead head, which must lead spine.
        let step1 = solver.solve_step(
            head,
            forward,
            GazeTarget::WorldPoint([5.0, 1.6, 0.0]),
            cam,
            1.0 / 24.0,
            2.0,
            true,
        );
        assert!(
            step1.triggered_blink,
            "sharp ~90deg gaze jump should trigger blink"
        );
        assert!(
            step1.eye_yaw > step1.head_yaw && step1.head_yaw > step1.spine_yaw,
            "eyes should lead head and spine on initial saccade: {step1:?}"
        );

        // Extreme target behind the actor must stay within anatomical limits.
        let extreme = GazeSolver::solve_at_frame(
            head,
            forward,
            GazeTarget::WorldPoint([-2.0, 10.0, -5.0]),
            cam,
            0.0,
            true,
            &config,
        );
        assert!(extreme.eye_yaw.abs() <= config.max_eye_yaw_rad + 1e-5);
        assert!(extreme.eye_pitch.abs() <= config.max_eye_pitch_rad + 1e-5);
        assert!(extreme.head_yaw.abs() <= config.max_head_yaw_rad + 1e-5);
        assert!(extreme.head_pitch.abs() <= config.max_head_pitch_rad + 1e-5);
        assert!(extreme.spine_yaw.abs() <= config.max_spine_yaw_rad + 1e-5);
    }

    #[test]
    fn gaze_micro_saccades_respect_reduced_motion() {
        let config = GazeConfig::default();
        let head = Vec3::new(0.0, 1.6, 0.0);
        let cam = Vec3::new(0.0, 1.6, 3.0);

        let reduced_a =
            GazeSolver::solve_at_frame(head, Vec3::Z, GazeTarget::Camera, cam, 0.2, true, &config);
        let reduced_b =
            GazeSolver::solve_at_frame(head, Vec3::Z, GazeTarget::Camera, cam, 1.7, true, &config);
        assert_eq!(reduced_a.eye_yaw, 0.0);
        assert_eq!(reduced_a.eye_pitch, 0.0);
        assert_eq!(reduced_a, reduced_b);

        let live_a =
            GazeSolver::solve_at_frame(head, Vec3::Z, GazeTarget::Camera, cam, 0.2, false, &config);
        let live_b =
            GazeSolver::solve_at_frame(head, Vec3::Z, GazeTarget::Camera, cam, 1.7, false, &config);
        assert_ne!(
            live_a.eye_yaw, live_b.eye_yaw,
            "micro-saccades should animate when reduced_motion is false"
        );
        assert!(live_a.eye_yaw.abs() <= config.micro_saccade_amplitude + 1e-5);
    }

    #[test]
    fn performance_event_builders_and_parser_round_trip() {
        let cues = [
            (
                event_gaze(10, "Aoi", GazeTarget::Camera),
                PerformanceDirective::SetGaze {
                    actor: "Aoi".into(),
                    target: GazeTarget::Camera,
                },
            ),
            (
                event_gaze(12, "Aoi", GazeTarget::WorldPoint([1.5, 2.0, -3.0])),
                PerformanceDirective::SetGaze {
                    actor: "Aoi".into(),
                    target: GazeTarget::WorldPoint([1.5, 2.0, -3.0]),
                },
            ),
            (
                event_gaze(14, "Aoi", GazeTarget::RelativeOffset([0.25, 0.1, 1.0])),
                PerformanceDirective::SetGaze {
                    actor: "Aoi".into(),
                    target: GazeTarget::RelativeOffset([0.25, 0.1, 1.0]),
                },
            ),
            (
                event_gaze(16, "Aoi", GazeTarget::None),
                PerformanceDirective::SetGaze {
                    actor: "Aoi".into(),
                    target: GazeTarget::None,
                },
            ),
            (
                event_expression(20, "Aoi", ExpressionPreset::Determined, 0.85),
                PerformanceDirective::SetExpression {
                    actor: "Aoi".into(),
                    preset: ExpressionPreset::Determined,
                    strength: 0.85,
                },
            ),
            (
                event_gesture(24, "Aoi", "Wave", "right_arm", 0.9, 18),
                PerformanceDirective::TriggerGesture {
                    actor: "Aoi".into(),
                    clip: "Wave".into(),
                    region: "right_arm".into(),
                    weight: 0.9,
                    duration_frames: 18,
                },
            ),
            (
                event_hand_ik(30, "Aoi", true, Some([0.4, 1.2, 0.5]), 0.8),
                PerformanceDirective::SetHandIk {
                    actor: "Aoi".into(),
                    right_hand: true,
                    target: Some([0.4, 1.2, 0.5]),
                    weight: 0.8,
                },
            ),
            (
                event_hand_ik(40, "Aoi", false, None, 0.0),
                PerformanceDirective::SetHandIk {
                    actor: "Aoi".into(),
                    right_hand: false,
                    target: None,
                    weight: 0.0,
                },
            ),
        ];

        for (cue, expected) in cues {
            assert_eq!(parse_performance_event(&cue), Some(expected));
        }

        // Hand-authored shorthand cue and unrelated application event.
        let manual = EventCue::new("perf:gaze", 5).with_payload("Aoi -> camera");
        assert_eq!(
            parse_performance_event(&manual),
            Some(PerformanceDirective::SetGaze {
                actor: "Aoi".into(),
                target: GazeTarget::Camera,
            })
        );
        let unrelated = EventCue::new("spawn_boss", 5).with_payload("dragon");
        assert_eq!(parse_performance_event(&unrelated), None);
    }

    #[test]
    fn cutscene_bridge_evaluates_subtitles_events_and_scrubs_deterministically() {
        let cutscene = Cutscene::new("bridge_test")
            .with_frame_rate(FrameRate::FPS_24)
            .add_shot(Shot::new("act1", 96))
            .add_subtitle(SubtitleCue::new("Aha! Oh no, look out!", 10, 46).with_speaker("aoi"))
            .add_event(event_expression(8, "Aoi", ExpressionPreset::Surprised, 0.9))
            .add_event(event_gaze(
                12,
                "Aoi",
                GazeTarget::WorldPoint([4.0, 1.6, 0.0]),
            ))
            .add_event(event_gesture(15, "Aoi", "Point", "right_arm", 1.0, 20))
            .add_event(event_hand_ik(16, "Aoi", true, Some([0.35, 1.3, 0.6]), 0.75))
            .add_event(event_hand_ik(30, "Aoi", true, None, 0.0));

        let binding = ActorPerformanceBinding::new("Aoi")
            .with_morph_map(VisemeMorphMap::rndr_character())
            .with_blink_track(BlinkTrack::new(0, 1)) // disable auto blinks so saccade blink is isolated
            .with_default_gaze(GazeTarget::Camera);

        let bridge = CutsceneBridge3d::from_cutscene(&cutscene, vec![binding]);
        let cam = Vec3::new(0.0, 1.55, 4.0);

        // Frame 4: before subtitle & events.
        let s4 = &bridge.evaluate(&cutscene, 4.0, cam, true)[0];
        assert_eq!(s4.speaking_line, None);
        assert_eq!(s4.active_viseme, Viseme::Closed);
        assert_eq!(s4.expression, ExpressionPreset::Neutral);
        assert!(s4.active_gestures.is_empty());
        assert_eq!(s4.right_hand_ik, None);

        // Frame 13: subtitle active, expression switched, sharp gaze shift triggered blink!
        let s13 = &bridge.evaluate(&cutscene, 13.0, cam, true)[0];
        assert_eq!(s13.speaking_line.as_deref(), Some("Aha! Oh no, look out!"));
        assert_eq!(s13.expression, ExpressionPreset::Surprised);
        assert!(
            s13.gaze.triggered_blink,
            "sharp gaze shift should trigger saccade blink"
        );
        assert_eq!(s13.blink_closure, 1.0);
        assert!(s13.morph_weights.get("Blink").copied().unwrap_or(0.0) >= 0.99);

        // Frame 17: gesture easing in (elapsed = 2.0 of fade_in = 4.0 -> 0.5).
        let s17 = &bridge.evaluate(&cutscene, 17.0, cam, true)[0];
        assert_eq!(s17.active_gestures.len(), 1);
        assert!(
            s17.active_gestures[0].weight > 0.1 && s17.active_gestures[0].weight < 0.9,
            "expected smooth ease-in weight, got {}",
            s17.active_gestures[0].weight
        );

        // Frame 25: gesture at plateau (elapsed = 10 of 20) and right hand IK active.
        let s25 = &bridge.evaluate(&cutscene, 25.0, cam, true)[0];
        assert_eq!(s25.active_gestures.len(), 1);
        assert_eq!(s25.active_gestures[0].clip, "Point");
        assert!((s25.active_gestures[0].weight - 1.0).abs() < 1e-5);
        assert_eq!(s25.right_hand_ik, Some(([0.35, 1.3, 0.6], 0.75)));

        // Frame 40: gesture expired and right hand IK released.
        let s40 = &bridge.evaluate(&cutscene, 40.0, cam, true)[0];
        assert!(s40.active_gestures.is_empty());
        assert_eq!(s40.right_hand_ik, None);

        // Scrubbing backward to frame 13 yields bit-identical output.
        let s13_again = &bridge.evaluate(&cutscene, 13.0, cam, true)[0];
        assert_eq!(s13, s13_again);
    }

    #[test]
    fn explicit_lip_sync_override_and_neutral_gaze() {
        let mut custom = LipSyncTrack::new().with_cadence(Cadence::OnOnes);
        custom.push(0, Viseme::RoundO);
        custom.push(6, Viseme::TightU);
        custom.push(12, Viseme::Closed);

        let cutscene = Cutscene::new("override_test").add_shot(Shot::new("s1", 24));
        let binding = ActorPerformanceBinding::new("Ren")
            .with_morph_map(VisemeMorphMap::vrm())
            .with_lip_sync(custom)
            .with_default_gaze(GazeTarget::None);

        let bridge = CutsceneBridge3d::new(vec![binding]);
        let s2 = &bridge.evaluate(&cutscene, 2.0, Vec3::new(0.0, 1.6, 3.0), false)[0];
        assert_eq!(s2.active_viseme, Viseme::RoundO);
        assert!(s2.morph_weights.get("oh").copied().unwrap_or(0.0) > 0.8);
        assert_eq!(s2.gaze.left_eye_rot, Quat::IDENTITY);
        assert_eq!(s2.gaze.right_eye_rot, Quat::IDENTITY);
        assert_eq!(s2.gaze.head_rot, Quat::IDENTITY);
        assert_eq!(s2.gaze.spine_rot, Quat::IDENTITY);

        let s8 = &bridge.evaluate(&cutscene, 8.0, Vec3::new(0.0, 1.6, 3.0), false)[0];
        assert_eq!(s8.active_viseme, Viseme::TightU);
        assert!(s8.morph_weights.get("ou").copied().unwrap_or(0.0) > 0.8);
    }

    #[test]
    fn apply_morphs_to_real_rndr_character_scene() {
        let glb = Person::default().to_glb().expect("build procedural person");
        let model = Arc::new(Model::read(glb).expect("parse procedural person model"));
        let mut project = Project::default();
        let root_id = project
            .add_model(model, "Aoi", Vec3::ZERO)
            .expect("add person to project");

        let morph_names: Vec<String> = project
            .document()
            .morphs(root_id)
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(
            !morph_names.is_empty(),
            "procedural Person must expose facial morphs"
        );

        let mut scene = project.document().scene(0.0, OrbitCamera::default());
        assert_eq!(scene.skins.len(), 1);

        let cutscene = Cutscene::new("morph_apply")
            .add_shot(Shot::new("talk", 48))
            .add_subtitle(SubtitleCue::new("Aaaaah!", 0, 24).with_speaker("Aoi"))
            .add_event(event_expression(0, "Aoi", ExpressionPreset::Happy, 1.0));

        let binding = ActorPerformanceBinding::new("Aoi")
            .with_morph_map(VisemeMorphMap::auto())
            .with_blink_track(BlinkTrack::new(0, 7).with_eye_override(0, 10, EyeState::Closed));

        let bridge = CutsceneBridge3d::from_cutscene(&cutscene, vec![binding]);
        let samples = bridge.evaluate(&cutscene, 2.0, Vec3::new(0.0, 1.6, 3.0), true);
        CutsceneBridge3d::apply_morphs_to_scene(
            &samples,
            &mut scene,
            &["Aoi"],
            std::slice::from_ref(&morph_names),
        );

        let find_weight = |target: &str| -> f32 {
            let idx = morph_names
                .iter()
                .position(|n| n == target)
                .unwrap_or_else(|| {
                    panic!("expected rndr_character morph '{target}' in {morph_names:?}")
                });
            scene.skins[0].morphs[idx]
        };

        assert!(
            find_weight("Mouth open") > 0.85,
            "WideA should drive 'Mouth open'"
        );
        assert!(
            find_weight("Smile") > 0.75,
            "Happy expression should drive 'Smile'"
        );
        assert!(
            (find_weight("Blink") - 1.0).abs() < 1e-5,
            "EyeState::Closed should drive 'Blink'"
        );
    }

    #[test]
    fn serde_round_trip_performance3d_types() {
        let map = VisemeMorphMap::auto();
        let json = serde_json::to_string(&map).expect("serialize VisemeMorphMap");
        let parsed: VisemeMorphMap =
            serde_json::from_str(&json).expect("deserialize VisemeMorphMap");
        assert_eq!(map, parsed);

        let cfg = GazeConfig::default();
        let cfg_json = serde_json::to_string(&cfg).expect("serialize GazeConfig");
        let cfg_parsed: GazeConfig =
            serde_json::from_str(&cfg_json).expect("deserialize GazeConfig");
        assert_eq!(cfg, cfg_parsed);

        let dir = PerformanceDirective::SetHandIk {
            actor: "Aoi".into(),
            right_hand: true,
            target: Some([0.1, 1.2, 0.3]),
            weight: 0.9,
        };
        let dir_json = serde_json::to_string(&dir).expect("serialize PerformanceDirective");
        let dir_parsed: PerformanceDirective =
            serde_json::from_str(&dir_json).expect("deserialize PerformanceDirective");
        assert_eq!(dir, dir_parsed);
    }
}
