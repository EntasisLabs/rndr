//! Cel layers, vector ink & shadow painting, and sakuga FX (speedlines, slash
//! ribbons, smears, afterimages, and impact frames).
//!
//! Every primitive in this module projects deterministically onto
//! [`rndr_paint::Canvas`] without requiring a window or GPU.

use std::f32::consts::TAU;

use rndr_core::{Color, GradientStop, Rect};
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, PathGradient, SceneLayer, Stroke};

use crate::math::{
    clamp01, hash_signed, hash_unit, lerp, lerp_color, scale_alpha, Transform2d, Vec2,
};

/// Flat or gradient cel fill style in shape-local space.
#[derive(Clone, Debug, PartialEq)]
pub enum CelPaint {
    /// Uniform flat anime cel fill color.
    Solid(Color),
    /// Linear gradient from `start` (stop 0.0) to `end` (stop 1.0) in local units.
    LinearGradient {
        /// Starting point of the gradient axis in local units.
        start: Vec2,
        /// Ending point of the gradient axis in local units.
        end: Vec2,
        /// Color stops ordered along `0.0..=1.0`.
        stops: Vec<GradientStop>,
    },
    /// Radial gradient expanding outward from `center` to `radius` in local units.
    RadialGradient {
        /// Center point of the radial gradient in local units.
        center: Vec2,
        /// Radius at stop `1.0` in local units.
        radius: f32,
        /// Color stops ordered along `0.0..=1.0`.
        stops: Vec<GradientStop>,
    },
}

impl CelPaint {
    /// Construct a flat solid cel fill.
    #[inline]
    pub const fn solid(color: Color) -> Self {
        Self::Solid(color)
    }

    /// Construct a linear gradient cel fill.
    #[inline]
    pub fn linear(start: Vec2, end: Vec2, stops: Vec<GradientStop>) -> Self {
        Self::LinearGradient { start, end, stops }
    }

    /// Construct a radial gradient cel fill.
    #[inline]
    pub fn radial(center: Vec2, radius: f32, stops: Vec<GradientStop>) -> Self {
        Self::RadialGradient {
            center,
            radius,
            stops,
        }
    }

    fn paint_path(&self, canvas: &mut Canvas, path: Path, tint: Option<Color>) {
        match self {
            Self::Solid(color) => {
                canvas.fill(path, apply_tint(*color, tint), FillRule::NonZero);
            }
            Self::LinearGradient { start, end, stops } => {
                if stops.is_empty() {
                    return;
                }
                let stops = tint_stops(stops, tint);
                let gradient = PathGradient::linear(start.to_array(), end.to_array(), stops);
                canvas.fill_gradient(path, gradient, FillRule::NonZero);
            }
            Self::RadialGradient {
                center,
                radius,
                stops,
            } => {
                if stops.is_empty() || !radius.is_finite() || *radius <= 0.0 {
                    return;
                }
                let stops = tint_stops(stops, tint);
                let gradient = PathGradient::radial(center.to_array(), *radius, stops);
                canvas.fill_gradient(path, gradient, FillRule::NonZero);
            }
        }
    }
}

impl From<Color> for CelPaint {
    #[inline]
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

/// Crisp anime ink line style for cel contours and sakuga accent edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InkOutline {
    /// Ink stroke color.
    pub color: Color,
    /// Stroke thickness in local units.
    pub width: f32,
    /// End-cap style for open ink strokes.
    pub cap: Cap,
    /// Corner-join style where contour segments meet.
    pub join: Join,
}

impl InkOutline {
    /// Construct an ink outline with [`Cap::Round`] and [`Join::Round`] for an
    /// organic hand-inked feel.
    #[inline]
    pub const fn new(color: Color, width: f32) -> Self {
        Self {
            color,
            width,
            cap: Cap::Round,
            join: Join::Round,
        }
    }

    /// Override the stroke end-cap style.
    #[inline]
    pub const fn with_cap(mut self, cap: Cap) -> Self {
        self.cap = cap;
        self
    }

    /// Override the stroke corner-join style.
    #[inline]
    pub const fn with_join(mut self, join: Join) -> Self {
        self.join = join;
        self
    }

    /// Convert into a [`rndr_paint::Stroke`].
    #[inline]
    pub fn to_stroke(self) -> Stroke {
        let width = if self.width.is_finite() {
            self.width.max(0.0)
        } else {
            0.0
        };
        Stroke::solid(width).with_cap(self.cap).with_join(self.join)
    }
}

/// One vector anime cel element with optional base fill, silhouette-clipped cel
/// shadow, silhouette-clipped backlight rim highlight, and top-layered ink outline.
#[derive(Clone, Debug)]
pub struct CelShape {
    /// Silhouette contour in local units.
    pub path: Path,
    /// Optional base fill (flat color or gradient).
    pub fill: Option<CelPaint>,
    /// Optional cel-shading shadow `(shadow_path, color)` clipped strictly inside [`Self::path`].
    pub shadow: Option<(Path, Color)>,
    /// Optional backlight rim highlight `(rim_path, color)` clipped strictly inside [`Self::path`].
    pub rim: Option<(Path, Color)>,
    /// Optional crisp ink outline drawn on top of fill, shadow, and rim.
    pub outline: Option<InkOutline>,
    /// Local 2D transform applied to this shape.
    pub transform: Transform2d,
    /// Shape opacity in `0.0..=1.0`.
    pub opacity: f32,
}

impl CelShape {
    /// Create a bare cel shape from its silhouette `path` with identity transform
    /// and full opacity.
    pub fn new(path: Path) -> Self {
        Self {
            path,
            fill: None,
            shadow: None,
            rim: None,
            outline: None,
            transform: Transform2d::IDENTITY,
            opacity: 1.0,
        }
    }

    /// Set the base fill from a [`Color`] or [`CelPaint`].
    pub fn with_fill(mut self, fill: impl Into<CelPaint>) -> Self {
        self.fill = Some(fill.into());
        self
    }

    /// Set a gradient (or general [`CelPaint`]) base fill.
    pub fn with_gradient(mut self, gradient: CelPaint) -> Self {
        self.fill = Some(gradient);
        self
    }

    /// Attach a razor-sharp cel shadow clipped inside [`Self::path`].
    pub fn with_cel_shadow(mut self, shadow_path: Path, color: Color) -> Self {
        self.shadow = Some((shadow_path, color));
        self
    }

    /// Attach a backlight rim highlight clipped inside [`Self::path`].
    pub fn with_rim_highlight(mut self, rim_path: Path, color: Color) -> Self {
        self.rim = Some((rim_path, color));
        self
    }

    /// Attach an [`InkOutline`] stroked above the base fill, shadow, and rim.
    pub fn with_outline(mut self, outline: InkOutline) -> Self {
        self.outline = Some(outline);
        self
    }

    /// Set the shape-local [`Transform2d`].
    pub const fn with_transform(mut self, transform: Transform2d) -> Self {
        self.transform = transform;
        self
    }

    /// Set shape opacity (clamped to `0.0..=1.0`).
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = clamp01(opacity);
        self
    }

    /// Paint this cel shape onto `canvas` with balanced transforms and layers.
    ///
    /// When `tint` is `Some(c)`, every painted RGB color blends toward `c` by
    /// `c.a` while preserving its original alpha (useful for hit flashes,
    /// atmospheric lighting, and afterimage ghosts).
    pub fn paint(&self, canvas: &mut Canvas, tint: Option<Color>) {
        let opacity = clamp01(self.opacity);
        if opacity <= 0.0 || self.path.is_empty() {
            return;
        }

        let has_shadow = self.shadow.as_ref().is_some_and(|(p, _)| !p.is_empty());
        let has_rim = self.rim.as_ref().is_some_and(|(p, _)| !p.is_empty());
        let has_outline = self
            .outline
            .is_some_and(|o| o.width.is_finite() && o.width > 0.0);

        if self.fill.is_none() && !has_shadow && !has_rim && !has_outline {
            return;
        }

        let affine = self.transform.to_affine();
        let pushed_transform = affine != Affine::IDENTITY;
        if pushed_transform {
            canvas.push_transform(affine);
        }

        let pushed_opacity = opacity < 1.0;
        if pushed_opacity {
            canvas.push_layer(SceneLayer::opacity(opacity));
        }

        if let Some(fill) = &self.fill {
            fill.paint_path(canvas, self.path.clone(), tint);
        }

        if has_shadow || has_rim {
            canvas.push_layer(SceneLayer::clip_path(self.path.clone()));
            if let Some((shadow_path, shadow_color)) = &self.shadow {
                if !shadow_path.is_empty() {
                    canvas.fill(
                        shadow_path.clone(),
                        apply_tint(*shadow_color, tint),
                        FillRule::NonZero,
                    );
                }
            }
            if let Some((rim_path, rim_color)) = &self.rim {
                if !rim_path.is_empty() {
                    canvas.fill(
                        rim_path.clone(),
                        apply_tint(*rim_color, tint),
                        FillRule::NonZero,
                    );
                }
            }
            canvas.pop_layer();
        }

        if let Some(outline) = self.outline {
            if outline.width.is_finite() && outline.width > 0.0 {
                canvas.stroke(
                    self.path.clone(),
                    apply_tint(outline.color, tint),
                    outline.to_stroke(),
                );
            }
        }

        if pushed_opacity {
            canvas.pop_layer();
        }
        if pushed_transform {
            canvas.pop_transform();
        }
    }
}

/// One drawn animation cel composed of ordered [`CelShape`] elements, with
/// optional per-cel transform, directional motion smear, and Gaussian blur.
#[derive(Clone, Debug, Default)]
pub struct CelFrame {
    /// Shapes in painter order (back to front).
    pub shapes: Vec<CelShape>,
    /// Cel-local 2D transform applied before painting [`Self::shapes`].
    pub transform: Transform2d,
    /// Optional directional motion smear vector in local units (via [`SceneLayer::smear`]).
    pub smear: Vec2,
    /// Optional Gaussian blur sigma in local units (via [`SceneLayer::blur`]).
    pub blur: f32,
}

impl CelFrame {
    /// Construct an empty cel frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder helper appending one [`CelShape`] and returning `self`.
    pub fn with_shape(mut self, shape: CelShape) -> Self {
        self.shapes.push(shape);
        self
    }

    /// Append one [`CelShape`] to [`Self::shapes`].
    pub fn push_shape(&mut self, shape: CelShape) {
        self.shapes.push(shape);
    }

    /// Builder helper setting [`Self::transform`].
    pub const fn with_transform(mut self, transform: Transform2d) -> Self {
        self.transform = transform;
        self
    }

    /// Builder helper setting directional motion [`Self::smear`] in local units.
    pub const fn with_smear(mut self, smear: Vec2) -> Self {
        self.smear = smear;
        self
    }

    /// Builder helper setting Gaussian [`Self::blur`] sigma in local units.
    pub fn with_blur(mut self, blur: f32) -> Self {
        self.blur = if blur.is_finite() { blur.max(0.0) } else { 0.0 };
        self
    }

    /// Paint this cel frame onto `canvas` with `opacity` in `0.0..=1.0` and
    /// optional `tint`.
    pub fn paint(&self, canvas: &mut Canvas, opacity: f32, tint: Option<Color>) {
        let opacity = clamp01(opacity);
        if opacity <= 0.0 || self.shapes.is_empty() {
            return;
        }

        let affine = self.transform.to_affine();
        let pushed_transform = affine != Affine::IDENTITY;
        if pushed_transform {
            canvas.push_transform(affine);
        }

        let blur = if self.blur.is_finite() && self.blur > 0.0 {
            self.blur
        } else {
            0.0
        };
        let smear = if self.smear.x.is_finite() && self.smear.y.is_finite() {
            self.smear
        } else {
            Vec2::ZERO
        };
        let has_smear = smear.length_squared() > 1.0e-6;
        let need_layer = opacity < 1.0 || blur > 0.0 || has_smear;

        if need_layer {
            canvas.push_layer(SceneLayer {
                opacity,
                blur,
                smear: smear.to_array(),
                ..SceneLayer::default()
            });
        }

        for shape in &self.shapes {
            shape.paint(canvas, tint);
        }

        if need_layer {
            canvas.pop_layer();
        }
        if pushed_transform {
            canvas.pop_transform();
        }
    }
}

/// Geometry mode for manga/anime [`SpeedLines`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpeedLineStyle {
    /// Concentration lines (*shūchūsen*) radiating inward toward `center`.
    Radial {
        /// Focal point the tapered tips aim toward.
        center: Vec2,
        /// Inner clear-zone radius around `center`.
        inner_radius: f32,
        /// Outer base radius of the wedges.
        outer_radius: f32,
    },
    /// Parallel directional action streaks sweeping across `span_rect`.
    Directional {
        /// Direction angle in radians (`0` = `+x`, `pi/2` = `+y` in y-down space).
        angle_rad: f32,
        /// Local bounding rectangle spanned and clipped by the streaks.
        span_rect: Rect,
    },
}

/// Iconic manga/anime focus and action speedlines rendered as deterministic,
/// sharp tapered vector wedges onto [`Canvas`].
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedLines {
    /// Radial concentration or directional streak layout.
    pub style: SpeedLineStyle,
    /// Number of speedline wedges to emit.
    pub count: u32,
    /// Primary speedline ink/energy color.
    pub color: Color,
    /// Optional secondary accent color mixed deterministically into ~28% of lines.
    pub accent_color: Option<Color>,
    /// Minimum wedge thickness in local units.
    pub min_thickness: f32,
    /// Maximum wedge thickness in local units.
    pub max_thickness: f32,
    /// Base opacity multiplier in `0.0..=1.0`.
    pub opacity: f32,
    /// Deterministic PRNG seed.
    pub seed: u64,
}

impl SpeedLines {
    /// Construct radial focus speedlines around `center` with sensible anime defaults.
    pub fn radial(center: Vec2, inner_radius: f32, outer_radius: f32) -> Self {
        Self {
            style: SpeedLineStyle::Radial {
                center,
                inner_radius,
                outer_radius,
            },
            count: 48,
            color: Color::WHITE,
            accent_color: None,
            min_thickness: 1.5,
            max_thickness: 6.0,
            opacity: 0.9,
            seed: 0x5EED_110E,
        }
    }

    /// Construct directional motion speedlines across `span_rect`.
    pub fn directional(angle_rad: f32, span_rect: Rect) -> Self {
        Self {
            style: SpeedLineStyle::Directional {
                angle_rad,
                span_rect,
            },
            count: 36,
            color: Color::WHITE,
            accent_color: None,
            min_thickness: 1.5,
            max_thickness: 5.5,
            opacity: 0.85,
            seed: 0xD1EC_710A,
        }
    }

    /// Paint tapered speedline wedges onto `canvas`.
    ///
    /// Stepping `phase_step` (for example on 2s at 12fps) deterministically
    /// refreshes line angles, lengths, and widths for authentic anime flicker.
    pub fn paint(&self, canvas: &mut Canvas, phase_step: u64, intensity: f32) {
        let alpha = clamp01(self.opacity) * clamp01(intensity);
        if alpha <= 0.0 || self.count == 0 {
            return;
        }

        let min_t = if self.min_thickness.is_finite() {
            self.min_thickness.max(0.25)
        } else {
            1.0
        };
        let max_t = if self.max_thickness.is_finite() {
            self.max_thickness.max(min_t)
        } else {
            min_t
        };
        let step_seed = self.seed ^ phase_step.wrapping_mul(0x9E37_79B9);

        match self.style {
            SpeedLineStyle::Radial {
                center,
                inner_radius,
                outer_radius,
            } => {
                if !center.x.is_finite()
                    || !center.y.is_finite()
                    || !inner_radius.is_finite()
                    || !outer_radius.is_finite()
                {
                    return;
                }
                let inner = inner_radius.max(0.0);
                let outer = outer_radius.max(inner);
                if outer <= inner + 1.0e-3 {
                    return;
                }

                let angular_step = TAU / self.count as f32;
                for i in 0..self.count {
                    let k = u64::from(i) * 4;
                    let base_angle = i as f32 * angular_step;
                    let jitter = hash_signed(step_seed, k) * angular_step * 0.42;
                    let angle = base_angle + jitter;

                    let inner_scale = lerp(0.82, 1.18, hash_unit(step_seed, k + 1));
                    let outer_scale = lerp(0.95, 1.12, hash_unit(step_seed, k + 2));
                    let r_tip = (inner * inner_scale).clamp(0.0, outer * 0.92);
                    let r_base = outer * outer_scale;
                    let thickness = lerp(min_t, max_t, hash_unit(step_seed, k + 3));

                    let line_color = pick_speedline_color(
                        self.color,
                        self.accent_color,
                        step_seed,
                        u64::from(i),
                        alpha,
                    );

                    let dir = Vec2::from_angle(angle);
                    let perp = dir.perp();
                    let tip = center + dir * r_tip;
                    let outer_mid = center + dir * r_base;
                    let half_w = thickness * 0.5;
                    let base_l = outer_mid - perp * half_w;
                    let base_r = outer_mid + perp * half_w;

                    let wedge =
                        Path::polygon(&[tip.to_array(), base_l.to_array(), base_r.to_array()]);
                    canvas.fill(wedge, line_color, FillRule::NonZero);
                }
            }
            SpeedLineStyle::Directional {
                angle_rad,
                span_rect,
            } => {
                if !angle_rad.is_finite()
                    || !span_rect.x.is_finite()
                    || !span_rect.y.is_finite()
                    || !span_rect.w.is_finite()
                    || !span_rect.h.is_finite()
                    || span_rect.w <= 0.0
                    || span_rect.h <= 0.0
                {
                    return;
                }

                let dir = Vec2::from_angle(angle_rad);
                let perp = dir.perp();
                let rect_center = Vec2::new(
                    span_rect.x + span_rect.w * 0.5,
                    span_rect.y + span_rect.h * 0.5,
                );
                let half_along = 0.5 * (span_rect.w * dir.x.abs() + span_rect.h * dir.y.abs());
                let half_across = 0.5 * (span_rect.w * perp.x.abs() + span_rect.h * perp.y.abs());
                if half_along <= 1.0e-3 || half_across <= 1.0e-3 {
                    return;
                }

                canvas.push_layer(SceneLayer::clip_round_rect(span_rect, 0.0));
                let lane_width = (half_across * 2.0) / self.count as f32;
                for i in 0..self.count {
                    let k = u64::from(i) * 4;
                    let frac = (i as f32 + 0.5) / self.count as f32;
                    let across = lerp(-half_across, half_across, frac)
                        + hash_signed(step_seed, k) * lane_width * 0.45;
                    let length = half_along * lerp(0.55, 1.45, hash_unit(step_seed, k + 1));
                    let along_center = hash_signed(step_seed, k + 2) * half_along * 0.65;
                    let thickness = lerp(min_t, max_t, hash_unit(step_seed, k + 3));

                    let line_color = pick_speedline_color(
                        self.color,
                        self.accent_color,
                        step_seed,
                        u64::from(i),
                        alpha,
                    );

                    let lane_origin = rect_center + perp * across;
                    let tail = lane_origin + dir * (along_center - length * 0.5);
                    let crest = lane_origin + dir * (along_center + length * 0.15);
                    let head = lane_origin + dir * (along_center + length * 0.5);
                    let half_w = thickness * 0.5;

                    let streak = Path::polygon(&[
                        tail.to_array(),
                        (crest - perp * half_w).to_array(),
                        head.to_array(),
                        (crest + perp * half_w).to_array(),
                    ]);
                    canvas.fill(streak, line_color, FillRule::NonZero);
                }
                canvas.pop_layer();
            }
        }
    }
}

/// Curved anime sword or energy slash rendered as a smooth per-vertex colored
/// triangle ribbon via [`Canvas::triangles`], pairing an outer soft glow mesh
/// with a luminous inner core mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct SlashRibbon {
    /// Center of the elliptical slash arc in local units.
    pub center: Vec2,
    /// Horizontal semi-axis of the slash ellipse before [`Self::rotation`].
    pub radius_x: f32,
    /// Vertical semi-axis of the slash ellipse before [`Self::rotation`].
    pub radius_y: f32,
    /// Clockwise rotation of the ellipse axes in radians (y-down space).
    pub rotation: f32,
    /// Starting angle of the slash sweep in radians.
    pub start_angle: f32,
    /// Ending angle of the slash sweep in radians.
    pub end_angle: f32,
    /// Peak cross-sectional width of the outer glow ribbon in local units.
    pub max_width: f32,
    /// Intense inner core color (typically white or bright plasma tint).
    pub core_color: Color,
    /// Outer glow / trailing aura color.
    pub edge_color: Color,
    /// Number of subdivisions along the active arc (clamped to at least 2).
    pub segments: u32,
}

impl SlashRibbon {
    /// Paint the animated slash ribbon at normalized `progress` (`0.0..=1.0`)
    /// and visibility `fade` (`0.0..=1.0`).
    ///
    /// As `progress` advances, the leading tip whips forward along
    /// `[start_angle, end_angle]` while the tapered tail chases behind.
    pub fn paint(&self, canvas: &mut Canvas, progress: f32, fade: f32) {
        let fade = clamp01(fade);
        let progress = clamp01(progress);
        if fade <= 0.0 || progress <= 0.0 || self.segments == 0 {
            return;
        }
        if !self.center.x.is_finite()
            || !self.center.y.is_finite()
            || !self.radius_x.is_finite()
            || !self.radius_y.is_finite()
            || !self.rotation.is_finite()
            || !self.start_angle.is_finite()
            || !self.end_angle.is_finite()
            || !self.max_width.is_finite()
            || self.max_width <= 0.0
        {
            return;
        }
        if self.radius_x.abs() + self.radius_y.abs() <= 1.0e-4 {
            return;
        }
        if (self.end_angle - self.start_angle).abs() <= 1.0e-5 {
            return;
        }

        // Head whips out rapidly (ease-out quadratic) while tail chases behind (ease-in).
        let head_t = 1.0 - (1.0 - progress) * (1.0 - progress);
        let tail_t = progress * progress * 0.92;
        if head_t <= tail_t + 1.0e-5 {
            return;
        }

        let arc_start = lerp(self.start_angle, self.end_angle, tail_t);
        let arc_end = lerp(self.start_angle, self.end_angle, head_t);
        let steps = self.segments.max(2) as usize;
        let vertex_count = (steps + 1) * 3;
        let index_count = steps * 12;

        let mut glow_points = Vec::with_capacity(vertex_count);
        let mut glow_colors = Vec::with_capacity(vertex_count);
        let mut core_points = Vec::with_capacity(vertex_count);
        let mut core_colors = Vec::with_capacity(vertex_count);
        let mut indices = Vec::with_capacity(index_count);

        let glow_mid_base = lerp_color(self.edge_color, self.core_color, 0.35);
        let glow_edge_transparent = self.edge_color.with_alpha(0.0);

        for k in 0..=steps {
            let u = k as f32 / steps as f32;
            let theta = lerp(arc_start, arc_end, u);
            let (s, c) = theta.sin_cos();

            let local_pos = Vec2::new(self.radius_x * c, self.radius_y * s);
            let local_tan = Vec2::new(-self.radius_x * s, self.radius_y * c);
            let pos = self.center + local_pos.rotate(self.rotation);
            let normal = local_tan.rotate(self.rotation).normalize_or_zero().perp();

            // Crescent taper: razor tips at u=0 and u=1, widest slightly forward of center.
            let taper = if u <= 0.0 || u >= 1.0 {
                0.0
            } else {
                (u.powf(0.65) * (1.0 - u).powf(0.45) * 2.15).clamp(0.0, 1.0)
            };

            let glow_half_w = self.max_width * 0.5 * taper;
            let glow_center_alpha = fade * (0.25 + 0.75 * u.sqrt());
            glow_points.push((pos - normal * glow_half_w).to_array());
            glow_points.push(pos.to_array());
            glow_points.push((pos + normal * glow_half_w).to_array());
            glow_colors.push(glow_edge_transparent);
            glow_colors.push(scale_alpha(glow_mid_base, glow_center_alpha));
            glow_colors.push(glow_edge_transparent);

            let core_half_w = self.max_width * 0.22 * taper;
            let core_alpha = fade * (0.15 + 0.85 * u);
            let core_edge_color = scale_alpha(self.edge_color, core_alpha * 0.35);
            core_points.push((pos - normal * core_half_w).to_array());
            core_points.push(pos.to_array());
            core_points.push((pos + normal * core_half_w).to_array());
            core_colors.push(core_edge_color);
            core_colors.push(scale_alpha(self.core_color, core_alpha));
            core_colors.push(core_edge_color);
        }

        for k in 0..steps {
            let b0 = (k * 3) as u32;
            let b1 = b0 + 1;
            let b2 = b0 + 2;
            let n0 = ((k + 1) * 3) as u32;
            let n1 = n0 + 1;
            let n2 = n0 + 2;

            // Inner ribbon half.
            indices.extend_from_slice(&[b0, b1, n1, b0, n1, n0]);
            // Outer ribbon half.
            indices.extend_from_slice(&[b1, b2, n2, b1, n2, n1]);
        }

        canvas.triangles(&glow_points, &glow_colors, &indices);
        canvas.triangles(&core_points, &core_colors, &indices);
    }
}

/// Multi-band curved sakuga smear sweeping across an arc for fast punches,
/// weapon swings, and whip-pan limbs.
#[derive(Clone, Debug, PartialEq)]
pub struct SmearArc {
    /// Center of the smear arc in local units.
    pub center: Vec2,
    /// Inner radius of the smear arc in local units.
    pub inner_radius: f32,
    /// Outer radius of the smear arc in local units.
    pub outer_radius: f32,
    /// Starting angle of the smear sweep in radians.
    pub start_angle: f32,
    /// Ending angle of the smear sweep in radians.
    pub end_angle: f32,
    /// Concentric band colors ordered from [`Self::inner_radius`] to [`Self::outer_radius`].
    pub bands: Vec<Color>,
    /// Optional crisp anime ink outline drawn around the full smear silhouette.
    pub ink_edges: Option<InkOutline>,
    /// Angular subdivisions along the arc (clamped to at least 4).
    pub segments: u32,
}

impl SmearArc {
    /// Paint the layered sakuga smear bands and optional ink contour onto `canvas`.
    pub fn paint(&self, canvas: &mut Canvas, opacity: f32) {
        let opacity = clamp01(opacity);
        if opacity <= 0.0 || self.bands.is_empty() {
            return;
        }
        if !self.center.x.is_finite()
            || !self.center.y.is_finite()
            || !self.inner_radius.is_finite()
            || !self.outer_radius.is_finite()
            || !self.start_angle.is_finite()
            || !self.end_angle.is_finite()
        {
            return;
        }

        let r_in = self.inner_radius.max(0.0);
        let r_out = self.outer_radius.max(r_in);
        if r_out <= r_in + 1.0e-3 || (self.end_angle - self.start_angle).abs() <= 1.0e-5 {
            return;
        }

        let steps = self.segments.max(4) as usize;
        let band_count = self.bands.len();
        for (idx, &band_color) in self.bands.iter().enumerate() {
            let t0 = idx as f32 / band_count as f32;
            let t1 = (idx + 1) as f32 / band_count as f32;
            let br0 = lerp(r_in, r_out, t0);
            let br1 = lerp(r_in, r_out, t1);
            let band_path = build_arc_strip(
                self.center,
                br0,
                br1,
                self.start_angle,
                self.end_angle,
                steps,
            );
            canvas.fill(
                band_path,
                scale_alpha(band_color, opacity),
                FillRule::NonZero,
            );
        }

        if let Some(outline) = self.ink_edges {
            if outline.width.is_finite() && outline.width > 0.0 {
                let silhouette = build_arc_strip(
                    self.center,
                    r_in,
                    r_out,
                    self.start_angle,
                    self.end_angle,
                    steps,
                );
                canvas.stroke(
                    silhouette,
                    scale_alpha(outline.color, opacity),
                    outline.to_stroke(),
                );
            }
        }
    }
}

/// Configuration for spectral anime afterimage ghost trails rendered via
/// [`paint_afterimages`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfterimageConfig {
    /// Maximum number of ghost echoes to render.
    pub echo_count: u8,
    /// Opacity of the nearest (most recent) echo in `0.0..=1.0`.
    pub initial_alpha: f32,
    /// Color tint applied to every echo (`tint.a` sets blend strength).
    pub tint: Color,
    /// Per-echo positional offset step applied in parent space.
    pub offset_step: Vec2,
}

impl Default for AfterimageConfig {
    fn default() -> Self {
        Self {
            echo_count: 3,
            initial_alpha: 0.45,
            tint: crate::style::AFTERIMAGE_TINT,
            offset_step: Vec2::ZERO,
        }
    }
}

/// Paint trailing afterimage echoes back-to-front with decaying alpha and tint.
///
/// `frames` is ordered newest-first (`frames[0]` is the echo closest to the live
/// character, and later entries are older poses). When `frames` contains fewer
/// entries than `config.echo_count`, the oldest available entry is reused while
/// still advancing [`AfterimageConfig::offset_step`], allowing single-pose
/// offset trails as well as full pose-history trails.
pub fn paint_afterimages(
    canvas: &mut Canvas,
    frames: &[(&CelFrame, Transform2d)],
    config: AfterimageConfig,
) {
    let initial_alpha = clamp01(config.initial_alpha);
    let count = usize::from(config.echo_count);
    if frames.is_empty() || count == 0 || initial_alpha <= 0.0 {
        return;
    }

    let step_offset = if config.offset_step.x.is_finite() && config.offset_step.y.is_finite() {
        config.offset_step
    } else {
        Vec2::ZERO
    };

    // Paint oldest echo first (back-to-front) so newer echoes sit cleanly on top.
    for i in (0..count).rev() {
        let (frame, base_transform) = frames[i.min(frames.len() - 1)];
        let weight = (count - i) as f32 / count as f32;
        let echo_alpha = initial_alpha * weight;
        if echo_alpha <= 0.0 {
            continue;
        }

        let mut xform = base_transform;
        xform.position += step_offset * (i as f32 + 1.0);
        let affine = xform.to_affine();
        let pushed_transform = affine != Affine::IDENTITY;
        if pushed_transform {
            canvas.push_transform(affine);
        }

        frame.paint(canvas, echo_alpha, Some(config.tint));

        if pushed_transform {
            canvas.pop_transform();
        }
    }
}

/// High-contrast polarity scheme for a 1–2 frame anime [`ImpactFrame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImpactPolarity {
    /// Crisp black starburst and flash ring over stark white flash backdrop.
    BlackOnWhite,
    /// Stark white starburst and flash ring over pitch-black inversion backdrop.
    WhiteOnBlack,
    /// Custom stylized duo-tone impact palette (for example crimson on black).
    Accent {
        /// Full-viewport flash backdrop color.
        background: Color,
        /// Starburst spikes and shockwave ring color.
        foreground: Color,
    },
}

/// Classic 1–2 frame anime impact flash combining a high-contrast backdrop
/// inversion, jagged radial starburst spikes, and shockwave flash rings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactFrame {
    /// Contrast polarity or custom duo-tone palette.
    pub polarity: ImpactPolarity,
    /// Epicenter of the impact burst in local units.
    pub center: Vec2,
    /// Number of dramatic radial starburst spikes.
    pub spike_count: u32,
    /// Inner focal radius where spike tips converge.
    pub inner_radius: f32,
    /// Outer extent radius of the starburst spikes.
    pub outer_radius: f32,
    /// Radius of the shockwave flash ring (`<= 0.0` disables the ring).
    pub ring_radius: f32,
    /// Deterministic seed controlling spike angle and thickness jitter.
    pub seed: u64,
}

impl ImpactFrame {
    /// Construct an impact frame centered at `center` with classic sakuga proportions.
    pub const fn new(polarity: ImpactPolarity, center: Vec2) -> Self {
        Self {
            polarity,
            center,
            spike_count: 28,
            inner_radius: 42.0, // design-lint: Sakuga starburst geometry radius in stage px.
            outer_radius: 420.0, // design-lint: Sakuga starburst geometry radius in stage px.
            ring_radius: 96.0,  // design-lint: Sakuga shockwave ring geometry radius in stage px.
            seed: 0x1A9A_C701,
        }
    }

    /// Paint the impact frame across `viewport` at `intensity` (`0.0..=1.0`).
    ///
    /// When `reduced_motion` is `true`, the full-screen strobe inversion and
    /// jagged spikes are replaced by a gentle, non-flashing radial accent halo
    /// and subtle ring to respect motion-sensitivity preferences.
    pub fn paint(&self, canvas: &mut Canvas, viewport: Rect, intensity: f32, reduced_motion: bool) {
        let intensity = clamp01(intensity);
        if intensity <= 0.0
            || !viewport.x.is_finite()
            || !viewport.y.is_finite()
            || !viewport.w.is_finite()
            || !viewport.h.is_finite()
            || viewport.w <= 0.0
            || viewport.h <= 0.0
            || !self.center.x.is_finite()
            || !self.center.y.is_finite()
        {
            return;
        }

        let (bg, fg) = match self.polarity {
            ImpactPolarity::BlackOnWhite => (Color::WHITE, Color::BLACK),
            ImpactPolarity::WhiteOnBlack => (Color::BLACK, Color::WHITE),
            ImpactPolarity::Accent {
                background,
                foreground,
            } => (background, foreground),
        };

        let inner = if self.inner_radius.is_finite() {
            self.inner_radius.max(0.0)
        } else {
            0.0
        };
        let outer = if self.outer_radius.is_finite() {
            self.outer_radius.max(inner)
        } else {
            inner
        };
        let ring_r = if self.ring_radius.is_finite() {
            self.ring_radius.max(0.0)
        } else {
            0.0
        };

        if reduced_motion {
            // Calm, non-flashing radial accent halo + gentle ring instead of full strobe.
            let halo_radius = outer.max(ring_r).max(24.0);
            let halo_path = Path::ellipse(self.center.to_array(), [halo_radius, halo_radius]);
            let halo_gradient = PathGradient::radial(
                self.center.to_array(),
                halo_radius,
                vec![
                    GradientStop::new(0.0, scale_alpha(fg, intensity * 0.22)),
                    GradientStop::new(0.55, scale_alpha(fg, intensity * 0.09)),
                    GradientStop::new(1.0, fg.with_alpha(0.0)),
                ],
            );
            canvas.fill_gradient(halo_path, halo_gradient, FillRule::NonZero);

            if ring_r > 0.0 {
                let ring_path = Path::ellipse(self.center.to_array(), [ring_r, ring_r]);
                canvas.stroke(
                    ring_path,
                    scale_alpha(fg, intensity * 0.35),
                    Stroke::solid(2.5)
                        .with_cap(Cap::Round)
                        .with_join(Join::Round),
                );
            }
            return;
        }

        // Full high-contrast anime impact frame.
        canvas.fill(
            Path::round_rect(viewport, 0.0),
            scale_alpha(bg, intensity),
            FillRule::NonZero,
        );

        let fg_color = scale_alpha(fg, intensity);
        if self.spike_count > 0 && outer > inner + 1.0e-3 {
            let angular_step = TAU / self.spike_count as f32;
            for i in 0..self.spike_count {
                let k = u64::from(i) * 4;
                let base_angle = i as f32 * angular_step;
                let jitter = hash_signed(self.seed, k) * angular_step * 0.35;
                let angle = base_angle + jitter;

                let tip_r = inner * lerp(0.75, 1.25, hash_unit(self.seed, k + 1));
                let far_r = outer * lerp(0.85, 1.35, hash_unit(self.seed, k + 2));
                let half_angle = angular_step * lerp(0.10, 0.28, hash_unit(self.seed, k + 3));

                let tip = self.center + Vec2::from_angle(angle) * tip_r.min(far_r * 0.85);
                let left = self.center + Vec2::from_angle(angle - half_angle) * far_r;
                let right = self.center + Vec2::from_angle(angle + half_angle) * far_r;

                let spike = Path::polygon(&[tip.to_array(), left.to_array(), right.to_array()]);
                canvas.fill(spike, fg_color, FillRule::NonZero);
            }
        }

        if ring_r > 0.0 {
            let main_width = (ring_r * 0.08).clamp(2.0, 14.0);
            let main_ring = Path::ellipse(self.center.to_array(), [ring_r, ring_r]);
            canvas.stroke(
                main_ring,
                fg_color,
                Stroke::solid(main_width)
                    .with_cap(Cap::Round)
                    .with_join(Join::Round),
            );

            let inner_ring_r = ring_r * 0.72;
            if inner_ring_r > 1.0 {
                let inner_ring =
                    Path::ellipse(self.center.to_array(), [inner_ring_r, inner_ring_r]);
                canvas.stroke(
                    inner_ring,
                    scale_alpha(fg, intensity * 0.75),
                    Stroke::solid((main_width * 0.45).max(1.0))
                        .with_cap(Cap::Round)
                        .with_join(Join::Round),
                );
            }
        }
    }
}

/// Blend `base`'s RGB toward `tint`'s RGB by `tint.a`, preserving `base.a`.
#[inline]
fn apply_tint(base: Color, tint: Option<Color>) -> Color {
    let Some(t) = tint else {
        return base;
    };
    let k = clamp01(t.a);
    if k <= 0.0 {
        return base;
    }
    Color::rgba(
        // design-lint: Component-wise cel tint blend math.
        lerp(base.r, t.r, k),
        lerp(base.g, t.g, k),
        lerp(base.b, t.b, k),
        base.a,
    )
}

fn tint_stops(stops: &[GradientStop], tint: Option<Color>) -> Vec<GradientStop> {
    stops
        .iter()
        .map(|s| GradientStop::new(s.offset, apply_tint(s.color, tint)))
        .collect()
}

fn pick_speedline_color(
    primary: Color,
    accent: Option<Color>,
    step_seed: u64,
    index: u64,
    alpha: f32,
) -> Color {
    let base = match accent {
        Some(acc) if hash_unit(step_seed ^ 0xA5A5_5A5A, index) < 0.28 => acc,
        _ => primary,
    };
    let shimmer = lerp(0.65, 1.0, hash_unit(step_seed ^ 0x5A5A_A5A5, index));
    scale_alpha(base, alpha * shimmer)
}

fn build_arc_strip(
    center: Vec2,
    inner_radius: f32,
    outer_radius: f32,
    start_angle: f32,
    end_angle: f32,
    steps: usize,
) -> Path {
    let mut builder = Path::builder();
    for k in 0..=steps {
        let u = k as f32 / steps as f32;
        let theta = lerp(start_angle, end_angle, u);
        let p = (center + Vec2::from_angle(theta) * outer_radius).to_array();
        if k == 0 {
            builder.move_to(p);
        } else {
            builder.line_to(p);
        }
    }
    for k in (0..=steps).rev() {
        let u = k as f32 / steps as f32;
        let theta = lerp(start_angle, end_angle, u);
        // Taper the inner edge up to the outer arc at both tips for a sharp sakuga crescent.
        let envelope = (std::f32::consts::PI * u).sin().clamp(0.0, 1.0).powf(0.65);
        let r = lerp(outer_radius, inner_radius, envelope);
        let p = (center + Vec2::from_angle(theta) * r).to_array();
        builder.line_to(p);
    }
    builder.close();
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_paint::{ClipShape, Op};

    fn assert_balanced_stacks(ops: &[Op]) -> (usize, usize) {
        let mut transform_depth = 0i32;
        let mut layer_depth = 0i32;
        let mut transform_pushes = 0usize;
        let mut layer_pushes = 0usize;

        for op in ops {
            match op {
                Op::PushTransform(_) => {
                    transform_depth += 1;
                    transform_pushes += 1;
                }
                Op::PopTransform => {
                    transform_depth -= 1;
                    assert!(transform_depth >= 0, "unmatched PopTransform");
                }
                Op::PushLayer(_) => {
                    layer_depth += 1;
                    layer_pushes += 1;
                }
                Op::PopLayer => {
                    layer_depth -= 1;
                    assert!(layer_depth >= 0, "unmatched PopLayer");
                }
                _ => {}
            }
        }
        assert_eq!(transform_depth, 0, "unbalanced PushTransform/PopTransform");
        assert_eq!(layer_depth, 0, "unbalanced PushLayer/PopLayer");
        (transform_pushes, layer_pushes)
    }

    #[test]
    fn cel_shape_shadow_rim_outline_emit_balanced_ops_and_order() {
        let silhouette = Path::ellipse([0.0, 0.0], [40.0, 50.0]);
        let shadow_path = Path::ellipse([14.0, 12.0], [36.0, 44.0]);
        let rim_path = Path::ellipse([-26.0, -16.0], [18.0, 32.0]);

        let shape = CelShape::new(silhouette)
            .with_fill(Color::rgb(0.95, 0.82, 0.72))
            .with_cel_shadow(shadow_path, Color::rgba(0.45, 0.30, 0.42, 0.7))
            .with_rim_highlight(rim_path, Color::rgba(1.0, 0.96, 0.85, 0.9))
            .with_outline(InkOutline::new(Color::rgb(0.1, 0.08, 0.14), 2.5))
            .with_transform(Transform2d::from_position(Vec2::new(100.0, 80.0)))
            .with_opacity(0.85);

        let mut canvas = Canvas::new();
        shape.paint(&mut canvas, None);

        let ops = &canvas.scene().commands;
        let (xform_pushes, layer_pushes) = assert_balanced_stacks(ops);
        assert_eq!(xform_pushes, 1);
        assert_eq!(layer_pushes, 2); // opacity layer + silhouette clip layer

        // Verify draw order: base fill -> clip(shadow, rim) -> pop clip -> ink outline.
        let mut saw_base_fill = false;
        let mut inside_path_clip = false;
        let mut clipped_fills = 0usize;
        let mut saw_outline_after_clip = false;

        for op in ops {
            match op {
                Op::PushLayer(layer) if matches!(layer.clip, Some(ClipShape::Path(_))) => {
                    assert!(saw_base_fill, "base fill must precede shadow/rim clip");
                    inside_path_clip = true;
                }
                Op::PopLayer if inside_path_clip => {
                    inside_path_clip = false;
                }
                Op::Path(path_op) if path_op.fill.is_some() && path_op.stroke.is_none() => {
                    if inside_path_clip {
                        clipped_fills += 1;
                    } else {
                        saw_base_fill = true;
                    }
                }
                Op::Path(path_op) if path_op.stroke.is_some() => {
                    assert!(
                        !inside_path_clip,
                        "ink outline must be drawn outside silhouette clip"
                    );
                    assert_eq!(clipped_fills, 2, "shadow and rim must precede outline");
                    saw_outline_after_clip = true;
                }
                _ => {}
            }
        }

        assert!(saw_base_fill);
        assert_eq!(clipped_fills, 2);
        assert!(saw_outline_after_clip);
    }

    #[test]
    fn cel_shape_gradients_and_frame_layers_paint_cleanly() {
        let linear = CelPaint::linear(
            Vec2::new(0.0, -30.0),
            Vec2::new(0.0, 30.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.2, 0.4, 0.9)),
                GradientStop::new(1.0, Color::rgb(0.05, 0.1, 0.3)),
            ],
        );
        let shape = CelShape::new(Path::ellipse([0.0, 0.0], [30.0, 30.0])).with_gradient(linear);
        let frame = CelFrame::new()
            .with_shape(shape)
            .with_transform(Transform2d::from_position(Vec2::new(20.0, 10.0)))
            .with_smear(Vec2::new(12.0, -4.0))
            .with_blur(2.0);

        let mut canvas = Canvas::new();
        frame.paint(&mut canvas, 0.9, Some(Color::rgba(1.0, 1.0, 1.0, 0.5)));
        let ops = &canvas.scene().commands;
        assert_balanced_stacks(ops);

        let has_smear_layer = ops.iter().any(|op| {
            matches!(
                op,
                Op::PushLayer(layer)
                    if (layer.opacity - 0.9).abs() < 1.0e-5
                        && (layer.blur - 2.0).abs() < 1.0e-5
                        && (layer.smear[0] - 12.0).abs() < 1.0e-5
                        && (layer.smear[1] + 4.0).abs() < 1.0e-5
            )
        });
        assert!(has_smear_layer);

        let has_gradient_fill = ops.iter().any(|op| {
            matches!(
                op,
                Op::Path(path_op)
                    if path_op
                        .fill
                        .as_ref()
                        .and_then(|f| f.gradient.as_ref())
                        .is_some()
            )
        });
        assert!(has_gradient_fill);

        // Zero opacity emits nothing.
        let mut empty_canvas = Canvas::new();
        frame.paint(&mut empty_canvas, 0.0, None);
        assert!(empty_canvas.scene().commands.is_empty());
    }

    #[test]
    fn speed_lines_radial_and_directional_are_deterministic() {
        let radial = SpeedLines {
            style: SpeedLineStyle::Radial {
                center: Vec2::new(320.0, 180.0),
                inner_radius: 90.0,
                outer_radius: 360.0,
            },
            count: 24,
            color: Color::WHITE,
            accent_color: Some(Color::rgb(0.4, 0.85, 1.0)),
            min_thickness: 2.0,
            max_thickness: 7.0,
            opacity: 0.9,
            seed: 42,
        };

        let mut c1 = Canvas::new();
        let mut c2 = Canvas::new();
        let mut c3 = Canvas::new();
        radial.paint(&mut c1, 7, 1.0);
        radial.paint(&mut c2, 7, 1.0);
        radial.paint(&mut c3, 8, 1.0);

        assert_balanced_stacks(&c1.scene().commands);
        assert_eq!(c1.scene().commands.len(), 24);
        assert_eq!(c2.scene().commands.len(), 24);

        let bounds_of = |canvas: &Canvas| -> Vec<Option<Rect>> {
            canvas
                .scene()
                .commands
                .iter()
                .filter_map(|op| match op {
                    Op::Path(p) => Some(p.path.bounds()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(bounds_of(&c1), bounds_of(&c2));
        assert_ne!(bounds_of(&c1), bounds_of(&c3));

        let directional = SpeedLines {
            style: SpeedLineStyle::Directional {
                angle_rad: 0.25,
                span_rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 640.0,
                    h: 360.0,
                },
            },
            count: 18,
            color: Color::WHITE,
            accent_color: Some(Color::rgb(1.0, 0.35, 0.5)),
            min_thickness: 1.5,
            max_thickness: 5.0,
            opacity: 0.85,
            seed: 99,
        };

        let mut d1 = Canvas::new();
        let mut d2 = Canvas::new();
        directional.paint(&mut d1, 3, 0.8);
        directional.paint(&mut d2, 3, 0.8);

        let (_, layer_pushes) = assert_balanced_stacks(&d1.scene().commands);
        assert_eq!(layer_pushes, 1);
        let d_paths = bounds_of(&d1);
        assert_eq!(d_paths.len(), 18);
        assert_eq!(d_paths, bounds_of(&d2));

        let mut zero_canvas = Canvas::new();
        directional.paint(&mut zero_canvas, 3, 0.0);
        assert!(zero_canvas.scene().commands.is_empty());
    }

    #[test]
    fn slash_ribbon_emits_valid_triangles_across_progress_and_skips_zero_fade() {
        let ribbon = SlashRibbon {
            center: Vec2::new(200.0, 150.0),
            radius_x: 160.0,
            radius_y: 95.0,
            rotation: -0.35,
            start_angle: -1.8,
            end_angle: 1.1,
            max_width: 36.0,
            core_color: Color::WHITE,
            edge_color: Color::rgb(0.25, 0.78, 1.0),
            segments: 16,
        };

        for progress in [0.1_f32, 0.25, 0.5, 0.75, 0.9] {
            let mut canvas = Canvas::new();
            ribbon.paint(&mut canvas, progress, 1.0);

            let ops = &canvas.scene().commands;
            assert_balanced_stacks(ops);

            let tri_ops: Vec<_> = ops
                .iter()
                .filter_map(|op| match op {
                    Op::Triangles(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(
                tri_ops.len(),
                2,
                "expected outer glow + inner core meshes at progress={progress}"
            );

            for tri in tri_ops {
                assert!(!tri.points.is_empty());
                assert_eq!(tri.points.len(), tri.colors.len());
                assert!(!tri.indices.is_empty());
                assert_eq!(tri.indices.len() % 3, 0);
                for pt in tri.points.iter() {
                    assert!(pt[0].is_finite() && pt[1].is_finite());
                }
                for &idx in tri.indices.iter() {
                    assert!(
                        (idx as usize) < tri.points.len(),
                        "index {idx} out of bounds for {} vertices",
                        tri.points.len()
                    );
                }
            }
        }

        let mut faded = Canvas::new();
        ribbon.paint(&mut faded, 0.5, 0.0);
        assert!(faded.scene().commands.is_empty());

        let mut unstarted = Canvas::new();
        ribbon.paint(&mut unstarted, 0.0, 1.0);
        assert!(unstarted.scene().commands.is_empty());
    }

    #[test]
    fn smear_arc_emits_bands_and_ink_outline() {
        let smear = SmearArc {
            center: Vec2::new(100.0, 100.0),
            inner_radius: 40.0,
            outer_radius: 120.0,
            start_angle: -0.9,
            end_angle: 0.7,
            bands: vec![
                Color::rgba(0.2, 0.5, 1.0, 0.5),
                Color::rgba(0.6, 0.85, 1.0, 0.75),
                Color::rgba(1.0, 1.0, 1.0, 0.9),
            ],
            ink_edges: Some(InkOutline::new(Color::BLACK, 2.0)),
            segments: 12,
        };

        let mut canvas = Canvas::new();
        smear.paint(&mut canvas, 0.9);
        let ops = &canvas.scene().commands;
        assert_balanced_stacks(ops);

        let fills = ops
            .iter()
            .filter(|op| matches!(op, Op::Path(p) if p.fill.is_some()))
            .count();
        let strokes = ops
            .iter()
            .filter(|op| matches!(op, Op::Path(p) if p.stroke.is_some()))
            .count();
        assert_eq!(fills, 3);
        assert_eq!(strokes, 1);

        let mut invisible = Canvas::new();
        smear.paint(&mut invisible, 0.0);
        assert!(invisible.scene().commands.is_empty());
    }

    #[test]
    fn afterimages_paint_back_to_front_with_decaying_alpha() {
        let frame = CelFrame::new().with_shape(
            CelShape::new(Path::ellipse([0.0, 0.0], [16.0, 24.0])).with_fill(Color::WHITE),
        );
        let config = AfterimageConfig {
            echo_count: 3,
            initial_alpha: 0.6,
            tint: Color::rgba(0.2, 0.8, 1.0, 0.75),
            offset_step: Vec2::new(-14.0, 0.0),
        };

        let mut canvas = Canvas::new();
        paint_afterimages(&mut canvas, &[(&frame, Transform2d::IDENTITY)], config);
        let ops = &canvas.scene().commands;
        let (xforms, layers) = assert_balanced_stacks(ops);
        assert_eq!(xforms, 3);
        assert_eq!(layers, 3);

        let opacities: Vec<f32> = ops
            .iter()
            .filter_map(|op| match op {
                Op::PushLayer(layer) => Some(layer.opacity),
                _ => None,
            })
            .collect();
        assert_eq!(opacities.len(), 3);
        assert!(opacities[0] < opacities[1] && opacities[1] < opacities[2]);
        assert!((opacities[2] - 0.6).abs() < 1.0e-5);

        let mut empty = Canvas::new();
        paint_afterimages(&mut empty, &[], config);
        assert!(empty.scene().commands.is_empty());
    }

    #[test]
    fn impact_frame_emits_full_burst_and_respects_reduced_motion() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 640.0,
            h: 360.0,
        };
        let impact = ImpactFrame {
            polarity: ImpactPolarity::WhiteOnBlack,
            center: Vec2::new(320.0, 180.0),
            spike_count: 20,
            inner_radius: 36.0,
            outer_radius: 320.0,
            ring_radius: 80.0,
            seed: 777,
        };

        let mut full = Canvas::new();
        impact.paint(&mut full, viewport, 1.0, false);
        assert_balanced_stacks(&full.scene().commands);
        // 1 backdrop fill + 20 spike fills + 2 concentric flash rings = 23 PathOps.
        assert_eq!(full.scene().commands.len(), 23);

        let mut reduced = Canvas::new();
        impact.paint(&mut reduced, viewport, 1.0, true);
        assert_balanced_stacks(&reduced.scene().commands);
        // Gentle radial gradient halo + subtle ring only (no full-screen strobe inversion).
        assert_eq!(reduced.scene().commands.len(), 2);
        for op in &reduced.scene().commands {
            if let Op::Path(p) = op {
                if let Some(fill) = &p.fill {
                    let grad = fill
                        .gradient
                        .as_ref()
                        .expect("reduced motion halo uses soft radial gradient");
                    for stop in grad.stops() {
                        assert!(stop.color.a <= 0.25);
                    }
                }
                if let Some(stroke) = &p.stroke {
                    assert!(stroke.color.a <= 0.4);
                }
            }
        }

        let mut off = Canvas::new();
        impact.paint(&mut off, viewport, 0.0, false);
        assert!(off.scene().commands.is_empty());
    }
}
