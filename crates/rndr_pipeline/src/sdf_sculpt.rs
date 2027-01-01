//! Sparse chunked voxel SDF remeshing, smooth organic boolean merging,
//! surface extraction, and multiresolution displacement sculpting.
//!
//! This module provides deterministic, GPU-free foundations for organic 3D
//! sculpting:
//!
//! - Analytic signed distance primitives ([`SdfPrimitive`]) and smooth boolean
//!   combinators ([`SdfBoolOp`], [`SdfField`]) for merging creature anatomy
//!   (torso, limbs, tapered claws, curved horns) with zero topology defects.
//! - Sparse `8x8x8` narrow-band voxel grids ([`SparseSdfGrid`]) that skip
//!   exterior air and deep interior volumes, supporting localized incremental
//!   CSG stamps and Laplacian clay smoothing.
//! - Watertight, outward-oriented **Surface Nets** extraction
//!   ([`extract_surface_mesh`], [`ExtractedMesh`]) with analytic or trilinear
//!   unit normals and direct conversion to [`rndr_motion::SculptVertex`] parts.
//! - Tangent-space multiresolution Loop subdivision sculpting
//!   ([`MultiresSculpt`], [`MultiresLevel`], [`MultiresAlpha`]) so coarse
//!   silhouette edits propagate cleanly under fine stamped detail.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use glam::{DVec3, Quat, Vec2, Vec3};
use rndr_motion::{SculptMesh, SculptVertex};
use serde::{Deserialize, Serialize};

/// Side length (in voxels) of a single sparse SDF chunk (`8 x 8 x 8 = 512` voxels).
pub const CHUNK_DIM: usize = 8;

/// Total voxel count inside one allocated sparse SDF chunk (`512`).
const CHUNK_VOXELS: usize = CHUNK_DIM * CHUNK_DIM * CHUNK_DIM;

/// Number of tapered segments used to evaluate a quadratic Bezier [`SdfPrimitive::CurvedHorn`].
const HORN_SEGMENTS: usize = 12;

/// Round-cone samples along each Catmull-Rom span of a [`SdfPrimitive::SplineTube`].
const SPLINE_SPAN_SEGMENTS: usize = 6;

/// Round-cone samples used to evaluate a [`SdfPrimitive::Muscle`] belly profile.
const MUSCLE_SEGMENTS: usize = 10;

/// Round-cone samples used to evaluate a [`SdfPrimitive::Rib`] arc.
const RIB_SEGMENTS: usize = 12;

/// Round-cone samples used to evaluate a [`SdfPrimitive::SpiralHorn`] helix.
const SPIRAL_SEGMENTS: usize = 40;

/// Minimum narrow-band half-width in voxels so every surface cell has all 8 corners allocated.
const MIN_NARROW_BAND_VOXELS: f32 = 2.0;

// ---------------------------------------------------------------------------
// 1. Analytic Organic SDF Primitives & Smooth CSG
// ---------------------------------------------------------------------------

/// Analytic organic signed distance primitive evaluated in world coordinates.
///
/// Negative distances lie inside the solid, zero lies on the surface, and
/// positive distances lie outside.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SdfPrimitive {
    /// Sphere centered at `center` with half-diameter `extent`.
    Sphere {
        /// World-space center of the sphere.
        center: Vec3,
        /// Distance from `center` to the spherical surface.
        extent: f32,
    },
    /// Axis-aligned ellipsoid centered at `center` with semi-axes `half_axes`.
    Ellipsoid {
        /// World-space center of the ellipsoid.
        center: Vec3,
        /// Positive semi-axis lengths along `(X, Y, Z)`.
        half_axes: Vec3,
    },
    /// Uniform-thickness capsule swept along the segment from `start` to `end`.
    Capsule {
        /// First endpoint of the capsule spine.
        start: Vec3,
        /// Second endpoint of the capsule spine.
        end: Vec3,
        /// Cross-sectional half-width around the spine segment.
        thickness: f32,
    },
    /// Axis-aligned rounded box centered at `center` with outer `half_extents`
    /// and corner `rounding`.
    RoundedBox {
        /// World-space center of the box.
        center: Vec3,
        /// Outer half-extents along `(X, Y, Z)` including corner rounding.
        half_extents: Vec3,
        /// Corner fillet distance, clamped to the smallest half-extent.
        rounding: f32,
    },
    /// Tapered round cone / limb segment for legs, tails, claws, and tentacles.
    TaperedLimb {
        /// Base endpoint of the limb segment.
        start: Vec3,
        /// Tip endpoint of the limb segment.
        end: Vec3,
        /// Half-width at `start`.
        start_thickness: f32,
        /// Half-width at `end`.
        end_thickness: f32,
    },
    /// Quadratic Bezier swept tapered horn, tusk, or curved dorsal spine.
    CurvedHorn {
        /// Base anchor point of the Bezier spine.
        base: Vec3,
        /// Midpoint control anchor defining the curvature.
        mid: Vec3,
        /// Tip anchor point of the Bezier spine.
        tip: Vec3,
        /// Half-width at `base`.
        base_thickness: f32,
        /// Half-width at `tip`.
        tip_thickness: f32,
    },
    /// Oriented torus centered at `center` revolving around `axis`.
    Torus {
        /// World-space center of the torus ring.
        center: Vec3,
        /// Symmetry axis normal to the ring plane (normalized internally).
        axis: Vec3,
        /// Distance from `center` to the centerline of the tube.
        major_extent: f32,
        /// Cross-sectional half-width of the tube.
        minor_thickness: f32,
    },
    /// Variable-radius tube swept along a Catmull-Rom spline through `points`.
    SplineTube {
        /// World-space control points (`>= 2`).
        points: Vec<Vec3>,
        /// Cross-sectional half-width at each control point. Missing entries reuse the last radius.
        radii: Vec<f32>,
    },
    /// Teardrop muscle belly spanning an origin and insertion, thicker near the origin third.
    Muscle {
        /// Origin attachment of the muscle.
        origin: Vec3,
        /// Insertion attachment of the muscle.
        insertion: Vec3,
        /// Half-width at `origin`.
        origin_radius: f32,
        /// Half-width at `insertion`.
        insertion_radius: f32,
        /// Peak half-width of the muscle belly.
        belly_radius: f32,
    },
    /// Long bone with a tapered shaft and spherical condyles at both ends.
    LongBone {
        /// Proximal joint center.
        start: Vec3,
        /// Distal joint center.
        end: Vec3,
        /// Shaft half-width.
        shaft_radius: f32,
        /// Condyle sphere radius at both joints.
        condyle_radius: f32,
    },
    /// Circular rib arc with a round cross-section.
    Rib {
        /// Center of the rib arc circle.
        center: Vec3,
        /// Plane normal of the rib arc (normalized internally).
        axis: Vec3,
        /// Distance from `center` to the rib centerline.
        radius: f32,
        /// Cross-sectional half-width of the rib.
        thickness: f32,
        /// Arc sweep in radians, clamped to `(0, TAU]`.
        arc_radians: f32,
        /// Starting angle of the arc in the plane, in radians.
        start_radians: f32,
    },
    /// Skull-like base form: cranial ellipsoid, brow ridge, and lower jaw mass.
    Skull {
        /// World-space center of the cranial mass.
        center: Vec3,
        /// Cranial semi-axes along `(X, Y, Z)`.
        half_extents: Vec3,
    },
    /// Tapered horn swept along a helix from `base` toward `tip`.
    SpiralHorn {
        /// Helix origin.
        base: Vec3,
        /// Helix end (axis direction and length).
        tip: Vec3,
        /// Radial offset of the helix from the base-tip axis.
        helix_radius: f32,
        /// Number of turns along the helix.
        turns: f32,
        /// Half-width at `base`.
        base_thickness: f32,
        /// Half-width at `tip`.
        tip_thickness: f32,
    },
    /// Thin hanging cloth panel with optional sag and a ragged hem.
    ClothPanel {
        /// World-space centre of the panel.
        center: Vec3,
        /// Half-extents of the undeformed panel.
        half_extents: Vec3,
        /// Vertical sag at the hem in world units.
        sag: f32,
        /// Hem tear amplitude in world units.
        tear: f32,
        /// Deterministic tear seed.
        seed: u32,
    },
    /// Elongated oval chain link in the plane perpendicular to `axis`.
    ChainLink {
        /// World-space centre of the link.
        center: Vec3,
        /// Axis through the hole (normalized internally).
        axis: Vec3,
        /// Long-axis radius of the oval centreline.
        major_extent: f32,
        /// Short-axis radius of the oval centreline.
        minor_extent: f32,
        /// Cross-sectional half-width of the wire.
        wire_thickness: f32,
    },
}

/// Rigid transform applied to an [`SdfNode`] sample before primitive evaluation.
///
/// Identity (the default) leaves existing assets unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SdfTransform {
    /// Pivot used for rotation and scale.
    pub pivot: Vec3,
    /// Rotation around [`Self::pivot`].
    pub rotation: Quat,
    /// Axis scale around [`Self::pivot`]. Components are clamped away from zero at evaluate time.
    pub scale: Vec3,
}

impl Default for SdfTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl SdfTransform {
    /// Identity transform: no rotation, unit scale, pivot at the origin.
    pub fn identity() -> Self {
        Self {
            pivot: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// Returns `true` when this transform leaves sample points unchanged.
    pub fn is_identity(self) -> bool {
        self.rotation == Quat::IDENTITY && self.scale == Vec3::ONE
    }

    fn sanitized_scale(self) -> Vec3 {
        Vec3::new(
            sanitize_scale_axis(self.scale.x),
            sanitize_scale_axis(self.scale.y),
            sanitize_scale_axis(self.scale.z),
        )
    }

    /// Maps a world-space sample into the primitive's untransformed frame.
    pub fn inverse_apply(self, point: Vec3) -> Vec3 {
        if self.is_identity() {
            return point;
        }
        let scale = self.sanitized_scale();
        let local = self.rotation.inverse() * (point - self.pivot);
        self.pivot + local / scale
    }

    /// Distance scale that keeps a transformed SDF conservative under non-uniform scale.
    pub fn distance_scale(self) -> f32 {
        if self.is_identity() {
            return 1.0;
        }
        let scale = self.sanitized_scale();
        scale.x.abs().min(scale.y.abs()).min(scale.z.abs())
    }

    fn transform_bounds(self, bounds: [Vec3; 2]) -> [Vec3; 2] {
        if self.is_identity() {
            return bounds;
        }
        let [min_p, max_p] = bounds;
        let corners = [
            Vec3::new(min_p.x, min_p.y, min_p.z),
            Vec3::new(min_p.x, min_p.y, max_p.z),
            Vec3::new(min_p.x, max_p.y, min_p.z),
            Vec3::new(min_p.x, max_p.y, max_p.z),
            Vec3::new(max_p.x, min_p.y, min_p.z),
            Vec3::new(max_p.x, min_p.y, max_p.z),
            Vec3::new(max_p.x, max_p.y, min_p.z),
            Vec3::new(max_p.x, max_p.y, max_p.z),
        ];
        let scale = self.sanitized_scale();
        let mut out_min = Vec3::splat(f32::INFINITY);
        let mut out_max = Vec3::splat(f32::NEG_INFINITY);
        for corner in corners {
            let world = self.pivot + self.rotation * ((corner - self.pivot) * scale);
            out_min = out_min.min(world);
            out_max = out_max.max(world);
        }
        [out_min, out_max]
    }
}

/// Optional world-plane mirror that unions a reflected copy of a node's primitive.
///
/// [`Self::None`] is the default so deliberate asymmetry stays natural.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdfMirror {
    /// Evaluate the primitive once, with no reflected copy.
    #[default]
    None,
    /// Union the primitive with its reflection across the `X = 0` plane.
    X,
    /// Union the primitive with its reflection across the `Y = 0` plane.
    Y,
    /// Union the primitive with its reflection across the `Z = 0` plane.
    Z,
}

impl SdfMirror {
    fn reflect(self, point: Vec3) -> Vec3 {
        match self {
            Self::None => point,
            Self::X => Vec3::new(-point.x, point.y, point.z),
            Self::Y => Vec3::new(point.x, -point.y, point.z),
            Self::Z => Vec3::new(point.x, point.y, -point.z),
        }
    }

    fn expand_bounds(self, bounds: [Vec3; 2]) -> [Vec3; 2] {
        if matches!(self, Self::None) {
            return bounds;
        }
        let [min_p, max_p] = bounds;
        let reflected = [self.reflect(min_p), self.reflect(max_p)];
        [
            min_p.min(reflected[0]).min(reflected[1]),
            max_p.max(reflected[0]).max(reflected[1]),
        ]
    }
}

/// Procedural noise basis used to displace an [`SdfField`] surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SdfNoiseKind {
    /// Fractal Brownian motion for lumpy flesh.
    Fbm,
    /// Ridged multifractal for bony knobs and tendons.
    Ridged,
    /// Voronoi cell noise for cracked hide.
    Voronoi,
}

/// World-space noise displacement applied after CSG evaluation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SdfDisplacement {
    /// Noise basis.
    pub kind: SdfNoiseKind,
    /// Peak signed displacement in world units. Positive values inflate the surface.
    pub amplitude: f32,
    /// Spatial frequency of the first octave.
    pub frequency: f32,
    /// Octave count (`1..=8`).
    pub octaves: u32,
    /// Deterministic noise seed.
    pub seed: u32,
    /// Optional spherical mask center. [`None`] applies the noise everywhere.
    pub mask_center: Option<Vec3>,
    /// Mask radius in world units. Ignored when [`Self::mask_center`] is [`None`].
    pub mask_radius: f32,
    /// Soft falloff width outside [`Self::mask_radius`].
    pub mask_falloff: f32,
}

impl SdfDisplacement {
    /// Signed noise sample used to displace a surface after CSG evaluation.
    pub(crate) fn sample(&self, point: Vec3) -> f32 {
        let amplitude = if self.amplitude.is_finite() {
            self.amplitude
        } else {
            0.0
        };
        if amplitude.abs() <= 1e-8 {
            return 0.0;
        }
        let mask = displacement_mask(point, self.mask_center, self.mask_radius, self.mask_falloff);
        if mask <= 0.0 {
            return 0.0;
        }
        let frequency = if self.frequency.is_finite() {
            self.frequency.abs().max(1e-4)
        } else {
            1.0
        };
        let octaves = self.octaves.clamp(1, 8);
        let n = match self.kind {
            SdfNoiseKind::Fbm => fbm_noise(point * frequency, octaves, self.seed),
            SdfNoiseKind::Ridged => ridged_noise(point * frequency, octaves, self.seed),
            SdfNoiseKind::Voronoi => voronoi_noise(point * frequency, self.seed),
        };
        amplitude * n * mask
    }
}

impl SdfPrimitive {
    /// Evaluates the signed distance from `point` to this primitive.
    pub fn evaluate(&self, point: Vec3) -> f32 {
        if let Self::SplineTube { points, radii } = self {
            return eval_spline_tube(point, points, radii);
        }
        match *self {
            Self::Sphere { center, extent } => (point - center).length() - extent.abs(),
            Self::Ellipsoid { center, half_axes } => {
                let axes = half_axes.abs().max(Vec3::splat(1e-5));
                let q = point - center;
                let k0 = (q / axes).length();
                if k0 < 1e-6 {
                    return -axes.min_element();
                }
                let k1 = (q / (axes * axes)).length();
                k0 * (k0 - 1.0) / k1.max(1e-6)
            }
            Self::Capsule {
                start,
                end,
                thickness,
            } => {
                let pa = point - start;
                let ba = end - start;
                let len_sq = ba.length_squared();
                let h = if len_sq > 1e-12 {
                    (pa.dot(ba) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (pa - ba * h).length() - thickness.abs()
            }
            Self::RoundedBox {
                center,
                half_extents,
                rounding,
            } => {
                let outer = half_extents.abs();
                let r_eff = rounding.abs().min(outer.min_element());
                let core = outer - Vec3::splat(r_eff);
                let q = (point - center).abs() - core;
                q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - r_eff
            }
            Self::TaperedLimb {
                start,
                end,
                start_thickness,
                end_thickness,
            } => eval_round_cone(
                point,
                start,
                end,
                start_thickness.abs(),
                end_thickness.abs(),
            ),
            Self::CurvedHorn {
                base,
                mid,
                tip,
                base_thickness,
                tip_thickness,
            } => {
                let r0 = base_thickness.abs();
                let r1 = tip_thickness.abs();
                let mut best = f32::INFINITY;
                let mut prev_p = base;
                let mut prev_r = r0;
                for step in 1..=HORN_SEGMENTS {
                    let t = step as f32 / HORN_SEGMENTS as f32;
                    let curr_p = quad_bezier(base, mid, tip, t);
                    let curr_r = r0 + (r1 - r0) * t;
                    let seg_d = eval_round_cone(point, prev_p, curr_p, prev_r, curr_r);
                    if seg_d < best {
                        best = seg_d;
                    }
                    prev_p = curr_p;
                    prev_r = curr_r;
                }
                best
            }
            Self::Torus {
                center,
                axis,
                major_extent,
                minor_thickness,
            } => {
                let n = axis.normalize_or(Vec3::Y);
                let q = point - center;
                let axial = q.dot(n);
                let radial = (q - n * axial).length();
                Vec2::new(radial - major_extent.abs(), axial).length() - minor_thickness.abs()
            }
            Self::SplineTube { .. } => {
                unreachable!("spline tubes are evaluated before the copy match")
            }
            Self::Muscle {
                origin,
                insertion,
                origin_radius,
                insertion_radius,
                belly_radius,
            } => eval_muscle(
                point,
                origin,
                insertion,
                origin_radius.abs(),
                insertion_radius.abs(),
                belly_radius.abs(),
            ),
            Self::LongBone {
                start,
                end,
                shaft_radius,
                condyle_radius,
            } => {
                let shaft_r = shaft_radius.abs();
                let condyle = condyle_radius.abs().max(shaft_r);
                let axis = end - start;
                let neck = axis * 0.16;
                let shaft = eval_round_cone(
                    point,
                    start + neck,
                    end - neck,
                    shaft_r * 1.08,
                    shaft_r * 0.92,
                );
                shaft
                    .min((point - start).length() - condyle)
                    .min((point - end).length() - condyle)
            }
            Self::Rib {
                center,
                axis,
                radius,
                thickness,
                arc_radians,
                start_radians,
            } => eval_rib(
                point,
                center,
                axis,
                radius.abs(),
                thickness.abs(),
                arc_radians,
                start_radians,
            ),
            Self::Skull {
                center,
                half_extents,
            } => eval_skull(point, center, half_extents),
            Self::SpiralHorn {
                base,
                tip,
                helix_radius,
                turns,
                base_thickness,
                tip_thickness,
            } => eval_spiral_horn(
                point,
                base,
                tip,
                helix_radius.abs(),
                turns,
                base_thickness.abs(),
                tip_thickness.abs(),
            ),
            Self::ClothPanel {
                center,
                half_extents,
                sag,
                tear,
                seed,
            } => eval_cloth_panel(point, center, half_extents, sag, tear, seed),
            Self::ChainLink {
                center,
                axis,
                major_extent,
                minor_extent,
                wire_thickness,
            } => eval_chain_link(
                point,
                center,
                axis,
                major_extent,
                minor_extent,
                wire_thickness,
            ),
        }
    }

    /// Returns a tight analytic world-space `[min, max]` bounding box enclosing this primitive.
    pub fn bounding_box(&self) -> [Vec3; 2] {
        if let Self::SplineTube { points, radii } = self {
            return bounds_from_points_radii(points, radii);
        }
        match *self {
            Self::Sphere { center, extent } => {
                let e = Vec3::splat(extent.abs());
                [center - e, center + e]
            }
            Self::Ellipsoid { center, half_axes } => {
                let e = half_axes.abs();
                [center - e, center + e]
            }
            Self::Capsule {
                start,
                end,
                thickness,
            } => {
                let e = Vec3::splat(thickness.abs());
                [start.min(end) - e, start.max(end) + e]
            }
            Self::RoundedBox {
                center,
                half_extents,
                ..
            } => {
                let e = half_extents.abs();
                [center - e, center + e]
            }
            Self::TaperedLimb {
                start,
                end,
                start_thickness,
                end_thickness,
            } => {
                let e0 = Vec3::splat(start_thickness.abs());
                let e1 = Vec3::splat(end_thickness.abs());
                [(start - e0).min(end - e1), (start + e0).max(end + e1)]
            }
            Self::CurvedHorn {
                base,
                mid,
                tip,
                base_thickness,
                tip_thickness,
            } => {
                let r0 = base_thickness.abs();
                let r1 = tip_thickness.abs();
                let mut min_p = (base - Vec3::splat(r0)).min(tip - Vec3::splat(r1));
                let mut max_p = (base + Vec3::splat(r0)).max(tip + Vec3::splat(r1));

                // Check interior extrema of each coordinate of the quadratic Bezier curve.
                let denom = base - 2.0 * mid + tip;
                let numer = base - mid;
                for axis_i in 0..3 {
                    let d = denom[axis_i];
                    if d.abs() > 1e-8 {
                        let t = numer[axis_i] / d;
                        if t > 0.0 && t < 1.0 {
                            let pt = quad_bezier(base, mid, tip, t);
                            let rt = Vec3::splat(r0 + (r1 - r0) * t);
                            min_p = min_p.min(pt - rt);
                            max_p = max_p.max(pt + rt);
                        }
                    }
                }
                // Also include all evaluated segment joints to match piecewise discretization.
                for step in 1..HORN_SEGMENTS {
                    let t = step as f32 / HORN_SEGMENTS as f32;
                    let pt = quad_bezier(base, mid, tip, t);
                    let rt = Vec3::splat(r0 + (r1 - r0) * t);
                    min_p = min_p.min(pt - rt);
                    max_p = max_p.max(pt + rt);
                }
                [min_p, max_p]
            }
            Self::Torus {
                center,
                axis,
                major_extent,
                minor_thickness,
            } => {
                let n = axis.normalize_or(Vec3::Y);
                let major = major_extent.abs();
                let minor = minor_thickness.abs();
                let ring_half = Vec3::new(
                    (1.0 - n.x * n.x).max(0.0).sqrt(),
                    (1.0 - n.y * n.y).max(0.0).sqrt(),
                    (1.0 - n.z * n.z).max(0.0).sqrt(),
                ) * major;
                let total_half = ring_half + Vec3::splat(minor);
                [center - total_half, center + total_half]
            }
            Self::SplineTube { .. } => {
                unreachable!("spline tube bounds are computed before the copy match")
            }
            Self::Muscle {
                origin,
                insertion,
                origin_radius,
                insertion_radius,
                belly_radius,
            } => {
                let r = origin_radius
                    .abs()
                    .max(insertion_radius.abs())
                    .max(belly_radius.abs());
                let e = Vec3::splat(r);
                [
                    (origin - e).min(insertion - e),
                    (origin + e).max(insertion + e),
                ]
            }
            Self::LongBone {
                start,
                end,
                shaft_radius,
                condyle_radius,
            } => {
                let r = shaft_radius.abs().max(condyle_radius.abs());
                let e = Vec3::splat(r);
                [(start - e).min(end - e), (start + e).max(end + e)]
            }
            Self::Rib {
                center,
                radius,
                thickness,
                ..
            } => {
                let e = Vec3::splat(radius.abs() + thickness.abs());
                [center - e, center + e]
            }
            Self::Skull {
                center,
                half_extents,
            } => {
                let e = half_extents.abs() * Vec3::new(1.15, 1.35, 1.25);
                [center - e, center + e]
            }
            Self::SpiralHorn {
                base,
                tip,
                helix_radius,
                base_thickness,
                tip_thickness,
                ..
            } => {
                let r = helix_radius.abs() + base_thickness.abs().max(tip_thickness.abs());
                let e = Vec3::splat(r);
                [(base - e).min(tip - e), (base + e).max(tip + e)]
            }
            Self::ClothPanel {
                center,
                half_extents,
                sag,
                tear,
                ..
            } => {
                let e =
                    half_extents.abs() + Vec3::new(tear.abs(), sag.abs() + tear.abs(), tear.abs());
                [center - e, center + e]
            }
            Self::ChainLink {
                center,
                major_extent,
                minor_extent,
                wire_thickness,
                ..
            } => {
                let e =
                    Vec3::splat(major_extent.abs().max(minor_extent.abs()) + wire_thickness.abs());
                [center - e, center + e]
            }
        }
    }
}

/// Boolean composition operator combining an accumulated SDF with a new primitive.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SdfBoolOp {
    /// Sharp CSG union (`min(a, b)`).
    Union,
    /// Polynomial `C1` smooth union blending seams within distance `blend`.
    SmoothUnion {
        /// World-space blend width controlling the organic fillet size.
        blend: f32,
    },
    /// Sharp CSG subtraction (`max(a, -b)`), carving `b` out of `a`.
    Subtract,
    /// Polynomial `C1` smooth subtraction carving `b` out of `a` with rounded rims.
    SmoothSubtract {
        /// World-space blend width controlling rim rounding.
        blend: f32,
    },
    /// Sharp CSG intersection (`max(a, b)`).
    Intersect,
    /// Polynomial `C1` smooth intersection beveling overlapping boundaries.
    SmoothIntersect {
        /// World-space blend width controlling edge beveling.
        blend: f32,
    },
}

impl SdfBoolOp {
    /// Combines accumulated signed distance `a` with operand signed distance `b`.
    pub fn combine(self, a: f32, b: f32) -> f32 {
        match self {
            Self::Union => a.min(b),
            Self::SmoothUnion { blend } => smooth_min(a, b, blend.abs()),
            Self::Subtract => a.max(-b),
            Self::SmoothSubtract { blend } => -smooth_min(-a, b, blend.abs()),
            Self::Intersect => a.max(b),
            Self::SmoothIntersect { blend } => -smooth_min(-a, -b, blend.abs()),
        }
    }

    /// Returns the smooth blend width for smooth variants, or `0.0` for sharp ops.
    fn blend_width(self) -> f32 {
        match self {
            Self::SmoothUnion { blend }
            | Self::SmoothSubtract { blend }
            | Self::SmoothIntersect { blend } => blend.abs(),
            Self::Union | Self::Subtract | Self::Intersect => 0.0,
        }
    }
}

/// One constructive entry inside an [`SdfField`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SdfNode {
    /// Boolean operation combining this primitive with preceding nodes.
    pub op: SdfBoolOp,
    /// Analytic primitive geometry.
    pub primitive: SdfPrimitive,
    /// Optional material identifier associated with this primitive region.
    pub material_id: u32,
    /// Rigid transform applied around [`SdfTransform::pivot`] before evaluation.
    #[serde(default)]
    pub transform: SdfTransform,
    /// Optional mirror that unions a reflected copy of this primitive.
    #[serde(default)]
    pub mirror: SdfMirror,
}

impl SdfNode {
    fn evaluate_primitive(&self, point: Vec3) -> f32 {
        let local = self.transform.inverse_apply(point);
        let mut d = self.primitive.evaluate(local) * self.transform.distance_scale();
        if !matches!(self.mirror, SdfMirror::None) {
            let mirrored = self.transform.inverse_apply(self.mirror.reflect(point));
            let mirrored_d = self.primitive.evaluate(mirrored) * self.transform.distance_scale();
            d = d.min(mirrored_d);
        }
        d
    }

    fn world_bounds(&self) -> [Vec3; 2] {
        let transformed = self
            .transform
            .transform_bounds(self.primitive.bounding_box());
        self.mirror.expand_bounds(transformed)
    }
}

/// Constructive solid geometry tree of analytic SDF primitives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SdfField {
    /// Ordered sequence of boolean primitive operations.
    pub nodes: Vec<SdfNode>,
    /// Optional noise displacements applied after CSG evaluation.
    #[serde(default)]
    pub displacements: Vec<SdfDisplacement>,
}

impl SdfField {
    /// Creates an empty [`SdfField`] with no primitives.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a primitive with default material ID `0` and returns `&mut Self` for chaining.
    pub fn push(&mut self, op: SdfBoolOp, primitive: SdfPrimitive) -> &mut Self {
        self.push_with_material(op, primitive, 0)
    }

    /// Appends a primitive with an explicit `material_id` and returns `&mut Self` for chaining.
    pub fn push_with_material(
        &mut self,
        op: SdfBoolOp,
        primitive: SdfPrimitive,
        material_id: u32,
    ) -> &mut Self {
        self.nodes.push(SdfNode {
            op,
            primitive,
            material_id,
            transform: SdfTransform::identity(),
            mirror: SdfMirror::None,
        });
        self
    }

    /// Appends a fully specified node and returns `&mut Self` for chaining.
    pub fn push_node(&mut self, node: SdfNode) -> &mut Self {
        self.nodes.push(node);
        self
    }

    /// Appends a noise displacement applied after CSG evaluation.
    pub fn push_displacement(&mut self, displacement: SdfDisplacement) -> &mut Self {
        self.displacements.push(displacement);
        self
    }

    /// Evaluates the combined signed distance at `point` (`< 0` inside, `> 0` outside).
    ///
    /// Returns [`f32::INFINITY`] if the field contains no nodes.
    pub fn evaluate(&self, point: Vec3) -> f32 {
        let Some((first, rest)) = self.nodes.split_first() else {
            return f32::INFINITY;
        };
        let mut d = first.evaluate_primitive(point);
        for node in rest {
            let next_d = node.evaluate_primitive(point);
            d = node.op.combine(d, next_d);
        }
        self.apply_displacements(point, d)
    }

    fn apply_displacements(&self, point: Vec3, mut distance: f32) -> f32 {
        for displacement in &self.displacements {
            distance -= displacement.sample(point);
        }
        distance
    }

    /// Evaluates the closest contributing additive node's `material_id` at `point`.
    pub fn evaluate_material(&self, point: Vec3) -> u32 {
        let Some((first, rest)) = self.nodes.split_first() else {
            return 0;
        };
        let mut d = first.evaluate_primitive(point);
        let mut best_mat = first.material_id;
        for node in rest {
            let next_d = node.evaluate_primitive(point);
            let combined = node.op.combine(d, next_d);
            match node.op {
                SdfBoolOp::Union | SdfBoolOp::SmoothUnion { .. } if next_d < d => {
                    best_mat = node.material_id;
                }
                SdfBoolOp::Subtract | SdfBoolOp::SmoothSubtract { .. } if -next_d > d => {
                    best_mat = node.material_id;
                }
                SdfBoolOp::Intersect | SdfBoolOp::SmoothIntersect { .. } if next_d > d => {
                    best_mat = node.material_id;
                }
                _ => {}
            }
            d = combined;
        }
        best_mat
    }

    /// Computes a unit outward surface normal at `point` using tetrahedral central differences.
    pub fn gradient_normal(&self, point: Vec3, eps: f32) -> Vec3 {
        let h = eps.abs().max(1e-5);
        let k0 = Vec3::new(1.0, -1.0, -1.0);
        let k1 = Vec3::new(-1.0, -1.0, 1.0);
        let k2 = Vec3::new(-1.0, 1.0, -1.0);
        let k3 = Vec3::new(1.0, 1.0, 1.0);
        let grad = k0 * self.evaluate(point + k0 * h)
            + k1 * self.evaluate(point + k1 * h)
            + k2 * self.evaluate(point + k2 * h)
            + k3 * self.evaluate(point + k3 * h);
        grad.normalize_or(Vec3::Y)
    }

    /// Computes a tight analytic world-space `[min, max]` bounding box across all
    /// additive primitives plus smooth-union blend margins.
    pub fn bounding_box(&self) -> Option<[Vec3; 2]> {
        let (first, rest) = self.nodes.split_first()?;
        let [mut min_p, mut max_p] = first.world_bounds();

        for node in rest {
            let [p_min, p_max] = node.world_bounds();
            match node.op {
                SdfBoolOp::Union => {
                    min_p = min_p.min(p_min);
                    max_p = max_p.max(p_max);
                }
                SdfBoolOp::SmoothUnion { blend } => {
                    // Quadratic smooth-min can bulge outward by at most `0.25 * blend`
                    // around the union surface; include a small safety margin.
                    let margin = Vec3::splat(blend.abs() * 0.3);
                    min_p = min_p.min(p_min) - margin;
                    max_p = max_p.max(p_max) + margin;
                }
                SdfBoolOp::Subtract | SdfBoolOp::SmoothSubtract { .. } => {
                    // Subtraction never expands the solid's outer bounding box.
                }
                SdfBoolOp::Intersect | SdfBoolOp::SmoothIntersect { .. } => {
                    let inter_min = min_p.max(p_min);
                    let inter_max = max_p.min(p_max);
                    if inter_min.cmple(inter_max).all() {
                        min_p = inter_min;
                        max_p = inter_max;
                    } else {
                        let mid = (inter_min + inter_max) * 0.5;
                        min_p = mid;
                        max_p = mid;
                    }
                }
            }
        }
        let mut inflate = 0.0_f32;
        for displacement in &self.displacements {
            if displacement.amplitude.is_finite() {
                inflate += displacement.amplitude.abs();
            }
        }
        if inflate > 0.0 {
            let pad = Vec3::splat(inflate);
            min_p -= pad;
            max_p += pad;
        }
        Some([min_p, max_p])
    }
}

// ---------------------------------------------------------------------------
// 2. Sparse Chunked Voxel SDF Grid (8x8x8 chunks)
// ---------------------------------------------------------------------------

/// Sparse `8x8x8`-chunked narrow-band signed distance grid.
///
/// Only chunks whose voxels intersect the narrow band around the zero isosurface
/// allocate a 2 KB (`512 x f32`) voxel payload. Exterior air chunks occupy zero
/// bytes, and deep interior chunks are tracked only by chunk coordinate so
/// interior boundaries never generate spurious inner shells.
#[derive(Clone, Debug)]
pub struct SparseSdfGrid {
    voxel_size: f32,
    narrow_band: f32,
    chunks: HashMap<[i32; 3], Box<[f32; CHUNK_VOXELS]>>,
    interior_chunks: HashSet<[i32; 3]>,
}

impl SparseSdfGrid {
    /// Samples an [`SdfField`] into a sparse narrow-band chunked voxel grid.
    ///
    /// Evaluates each candidate chunk's center distance first to skip exterior air
    /// and deep interior chunks without allocating their 512-voxel blocks.
    pub fn sample_from_field(field: &SdfField, voxel_size: f32, narrow_band_voxels: f32) -> Self {
        let v_size = if voxel_size.is_finite() && voxel_size > 1e-5 {
            voxel_size
        } else {
            1e-3
        };
        let band_voxels = if narrow_band_voxels.is_finite() {
            narrow_band_voxels.max(MIN_NARROW_BAND_VOXELS)
        } else {
            MIN_NARROW_BAND_VOXELS
        };
        let narrow_band = band_voxels * v_size;

        let mut grid = Self {
            voxel_size: v_size,
            narrow_band,
            chunks: HashMap::new(),
            interior_chunks: HashSet::new(),
        };

        let Some([min_world, max_world]) = field.bounding_box() else {
            return grid;
        };

        let pad = Vec3::splat(narrow_band + 2.0 * v_size);
        let [cmin, cmax] = world_bounds_to_chunk_range(min_world - pad, max_world + pad, v_size);

        // Conservative half-diagonal from chunk center to farthest voxel plus ellipsoid margin.
        let chunk_skip_threshold = 4.5 * 3.0_f32.sqrt() * v_size + narrow_band;

        for cz in cmin[2]..=cmax[2] {
            for cy in cmin[1]..=cmax[1] {
                for cx in cmin[0]..=cmax[0] {
                    let coord = [cx, cy, cz];
                    let center = chunk_center_world(coord, v_size);
                    let center_d = field.evaluate(center);

                    if center_d > chunk_skip_threshold {
                        // Completely outside the narrow band (exterior air).
                        continue;
                    }
                    if center_d < -chunk_skip_threshold {
                        // Completely inside deep solid interior: no 2 KB allocation needed.
                        grid.interior_chunks.insert(coord);
                        continue;
                    }

                    let mut data = Box::new([0.0_f32; CHUNK_VOXELS]);
                    let mut min_d = f32::INFINITY;
                    let mut max_d = f32::NEG_INFINITY;
                    let base_x = cx * CHUNK_DIM as i32;
                    let base_y = cy * CHUNK_DIM as i32;
                    let base_z = cz * CHUNK_DIM as i32;

                    for lz in 0..CHUNK_DIM {
                        let wz = (base_z + lz as i32) as f32 * v_size;
                        for ly in 0..CHUNK_DIM {
                            let wy = (base_y + ly as i32) as f32 * v_size;
                            for lx in 0..CHUNK_DIM {
                                let wx = (base_x + lx as i32) as f32 * v_size;
                                let d = field.evaluate(Vec3::new(wx, wy, wz));
                                data[local_voxel_index(lx, ly, lz)] = d;
                                if d < min_d {
                                    min_d = d;
                                }
                                if d > max_d {
                                    max_d = d;
                                }
                            }
                        }
                    }

                    if min_d > narrow_band {
                        continue;
                    }
                    if max_d < -narrow_band {
                        grid.interior_chunks.insert(coord);
                        continue;
                    }
                    grid.chunks.insert(coord, data);
                }
            }
        }

        grid
    }

    /// Returns the world-space edge length of one voxel.
    pub fn voxel_size(&self) -> f32 {
        self.voxel_size
    }

    /// Returns the world-space narrow-band half-width used by this grid.
    pub fn narrow_band(&self) -> f32 {
        self.narrow_band
    }

    /// Returns the number of allocated `8x8x8` narrow-band chunks.
    pub fn active_chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Returns the number of deep-interior chunks tracked without dense voxel storage.
    pub fn interior_chunk_count(&self) -> usize {
        self.interior_chunks.len()
    }

    /// Returns the approximate heap memory in bytes occupied by allocated voxel chunks.
    pub fn memory_bytes(&self) -> usize {
        self.chunks.len() * std::mem::size_of::<[f32; CHUNK_VOXELS]>()
            + self.interior_chunks.len() * std::mem::size_of::<[i32; 3]>()
    }

    /// Returns sorted coordinates of all currently allocated narrow-band chunks.
    pub fn active_chunk_coords(&self) -> Vec<[i32; 3]> {
        let mut coords: Vec<[i32; 3]> = self.chunks.keys().copied().collect();
        coords.sort_unstable();
        coords
    }

    /// Returns a copy of the 512 voxel distances in chunk `coord`, if allocated.
    pub fn chunk_snapshot(&self, coord: [i32; 3]) -> Option<[f32; CHUNK_VOXELS]> {
        self.chunks.get(&coord).map(|b| **b)
    }

    /// Reads the signed distance at integer voxel coordinates `(ix, iy, iz)`.
    ///
    /// Unallocated interior chunks return `-narrow_band`; unallocated exterior
    /// chunks return `+narrow_band`.
    pub fn get_voxel(&self, ix: i32, iy: i32, iz: i32) -> f32 {
        let (cx, lx) = split_voxel_coord(ix);
        let (cy, ly) = split_voxel_coord(iy);
        let (cz, lz) = split_voxel_coord(iz);
        let coord = [cx, cy, cz];
        if let Some(chunk) = self.chunks.get(&coord) {
            chunk[local_voxel_index(lx, ly, lz)]
        } else if self.interior_chunks.contains(&coord) {
            -self.narrow_band
        } else {
            self.narrow_band
        }
    }

    /// Evaluates the signed distance at an arbitrary world-space position via trilinear interpolation.
    pub fn sample_trilinear(&self, world_pos: Vec3) -> f32 {
        let gp = world_pos / self.voxel_size;
        let ix = gp.x.floor() as i32;
        let iy = gp.y.floor() as i32;
        let iz = gp.z.floor() as i32;
        let fx = gp.x - ix as f32;
        let fy = gp.y - iy as f32;
        let fz = gp.z - iz as f32;

        let c000 = self.get_voxel(ix, iy, iz);
        let c100 = self.get_voxel(ix + 1, iy, iz);
        let c010 = self.get_voxel(ix, iy + 1, iz);
        let c110 = self.get_voxel(ix + 1, iy + 1, iz);
        let c001 = self.get_voxel(ix, iy, iz + 1);
        let c101 = self.get_voxel(ix + 1, iy, iz + 1);
        let c011 = self.get_voxel(ix, iy + 1, iz + 1);
        let c111 = self.get_voxel(ix + 1, iy + 1, iz + 1);

        let c00 = c000 + (c100 - c000) * fx;
        let c10 = c010 + (c110 - c010) * fx;
        let c01 = c001 + (c101 - c001) * fx;
        let c11 = c011 + (c111 - c011) * fx;
        let c0 = c00 + (c10 - c00) * fy;
        let c1 = c01 + (c11 - c01) * fy;
        c0 + (c1 - c0) * fz
    }

    /// Computes a unit outward normal at `world_pos` using central differences on trilinear samples.
    pub fn gradient_normal(&self, world_pos: Vec3) -> Vec3 {
        let h = self.voxel_size * 0.5;
        let dx = self.sample_trilinear(world_pos + Vec3::X * h)
            - self.sample_trilinear(world_pos - Vec3::X * h);
        let dy = self.sample_trilinear(world_pos + Vec3::Y * h)
            - self.sample_trilinear(world_pos - Vec3::Y * h);
        let dz = self.sample_trilinear(world_pos + Vec3::Z * h)
            - self.sample_trilinear(world_pos - Vec3::Z * h);
        Vec3::new(dx, dy, dz).normalize_or(Vec3::Y)
    }

    /// Applies a localized incremental SDF boolean edit using `primitive`.
    ///
    /// For `Union`, `SmoothUnion`, `Subtract`, and `SmoothSubtract`, only chunks
    /// overlapping the primitive's expanded world AABB are visited or modified,
    /// leaving all distant chunks untouched.
    pub fn stamp_field(&mut self, op: SdfBoolOp, primitive: &SdfPrimitive) {
        let [p_min, p_max] = primitive.bounding_box();
        let margin = Vec3::splat(self.narrow_band + op.blend_width() + 2.0 * self.voxel_size);
        let [cmin, cmax] =
            world_bounds_to_chunk_range(p_min - margin, p_max + margin, self.voxel_size);

        let chunk_skip_threshold =
            4.5 * 3.0_f32.sqrt() * self.voxel_size + self.narrow_band + op.blend_width();

        let is_intersect = matches!(op, SdfBoolOp::Intersect | SdfBoolOp::SmoothIntersect { .. });
        let is_subtract = matches!(op, SdfBoolOp::Subtract | SdfBoolOp::SmoothSubtract { .. });
        let is_union = matches!(op, SdfBoolOp::Union | SdfBoolOp::SmoothUnion { .. });

        let mut candidate_coords = Vec::new();
        if is_intersect {
            // Intersect can cull any existing solid chunk outside the primitive.
            let mut set: HashSet<[i32; 3]> = self.chunks.keys().copied().collect();
            set.extend(self.interior_chunks.iter().copied());
            candidate_coords.extend(set);
            candidate_coords.sort_unstable();
        } else {
            for cz in cmin[2]..=cmax[2] {
                for cy in cmin[1]..=cmax[1] {
                    for cx in cmin[0]..=cmax[0] {
                        candidate_coords.push([cx, cy, cz]);
                    }
                }
            }
        }

        for coord in candidate_coords {
            let has_active = self.chunks.contains_key(&coord);
            let is_interior = self.interior_chunks.contains(&coord);

            // Fast culling for untouched background chunks.
            if !has_active {
                if is_subtract && !is_interior {
                    // Subtracting from exterior air stays exterior air.
                    continue;
                }
                if is_union && is_interior {
                    // Unioning into deep solid interior stays deep solid interior.
                    continue;
                }
                let center_p = chunk_center_world(coord, self.voxel_size);
                let prim_center_d = primitive.evaluate(center_p);
                if is_union && !is_interior && prim_center_d > chunk_skip_threshold {
                    continue;
                }
                if is_subtract && is_interior && prim_center_d > chunk_skip_threshold {
                    continue;
                }
            }

            let mut data = if let Some(existing) = self.chunks.remove(&coord) {
                existing
            } else if is_interior {
                Box::new([-self.narrow_band; CHUNK_VOXELS])
            } else {
                Box::new([self.narrow_band; CHUNK_VOXELS])
            };

            let base_x = coord[0] * CHUNK_DIM as i32;
            let base_y = coord[1] * CHUNK_DIM as i32;
            let base_z = coord[2] * CHUNK_DIM as i32;
            let mut min_d = f32::INFINITY;
            let mut max_d = f32::NEG_INFINITY;

            for lz in 0..CHUNK_DIM {
                let wz = (base_z + lz as i32) as f32 * self.voxel_size;
                for ly in 0..CHUNK_DIM {
                    let wy = (base_y + ly as i32) as f32 * self.voxel_size;
                    for lx in 0..CHUNK_DIM {
                        let wx = (base_x + lx as i32) as f32 * self.voxel_size;
                        let idx = local_voxel_index(lx, ly, lz);
                        let old_d = data[idx];
                        let prim_d = primitive.evaluate(Vec3::new(wx, wy, wz));
                        let updated = op.combine(old_d, prim_d);
                        data[idx] = updated;
                        if updated < min_d {
                            min_d = updated;
                        }
                        if updated > max_d {
                            max_d = updated;
                        }
                    }
                }
            }

            if min_d > self.narrow_band {
                self.interior_chunks.remove(&coord);
            } else if max_d < -self.narrow_band {
                self.interior_chunks.insert(coord);
            } else {
                self.interior_chunks.remove(&coord);
                self.chunks.insert(coord, data);
            }
        }
    }

    /// Applies 3D 6-connected Jacobi Laplacian smoothing to all active narrow-band
    /// chunks for organic clay blending.
    pub fn smooth_narrow_band(&mut self, iterations: u32, factor: f32) {
        let alpha = factor.clamp(0.0, 1.0);
        if iterations == 0 || alpha <= 0.0 || self.chunks.is_empty() {
            return;
        }

        let coords = self.active_chunk_coords();
        for _ in 0..iterations {
            let mut next_chunks: HashMap<[i32; 3], Box<[f32; CHUNK_VOXELS]>> =
                HashMap::with_capacity(self.chunks.len());

            for &coord in &coords {
                let Some(src) = self.chunks.get(&coord) else {
                    continue;
                };
                let mut dst = Box::new([0.0_f32; CHUNK_VOXELS]);
                let base_x = coord[0] * CHUNK_DIM as i32;
                let base_y = coord[1] * CHUNK_DIM as i32;
                let base_z = coord[2] * CHUNK_DIM as i32;

                for lz in 0..CHUNK_DIM {
                    let iz = base_z + lz as i32;
                    for ly in 0..CHUNK_DIM {
                        let iy = base_y + ly as i32;
                        for lx in 0..CHUNK_DIM {
                            let ix = base_x + lx as i32;
                            let idx = local_voxel_index(lx, ly, lz);
                            let center = src[idx];
                            let avg = (self.get_voxel(ix - 1, iy, iz)
                                + self.get_voxel(ix + 1, iy, iz)
                                + self.get_voxel(ix, iy - 1, iz)
                                + self.get_voxel(ix, iy + 1, iz)
                                + self.get_voxel(ix, iy, iz - 1)
                                + self.get_voxel(ix, iy, iz + 1))
                                * (1.0 / 6.0);
                            dst[idx] = center + (avg - center) * alpha;
                        }
                    }
                }
                next_chunks.insert(coord, dst);
            }
            self.chunks = next_chunks;
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Clean Manifold Surface Extraction (Surface Nets)
// ---------------------------------------------------------------------------

/// Indexed triangle mesh extracted from a [`SparseSdfGrid`] or [`MultiresSculpt`].
///
/// Triangles are stored with outward counter-clockwise winding (`indices.len()`
/// is always a multiple of 3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtractedMesh {
    /// World-space vertex positions.
    pub positions: Vec<Vec3>,
    /// Outward-facing unit vertex normals.
    pub normals: Vec<Vec3>,
    /// Flattened counter-clockwise triangle vertex indices (`3 * triangle_count`).
    pub indices: Vec<u32>,
}

impl ExtractedMesh {
    /// Returns the number of triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Returns the number of vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Returns the `[min, max]` axis-aligned bounding box of all vertex positions,
    /// or `None` if the mesh has no vertices.
    pub fn bounds(&self) -> Option<[Vec3; 2]> {
        let mut iter = self.positions.iter().copied();
        let first = iter.next()?;
        let mut min_p = first;
        let mut max_p = first;
        for p in iter {
            min_p = min_p.min(p);
            max_p = max_p.max(p);
        }
        Some([min_p, max_p])
    }

    /// Converts this triangle mesh into [`rndr_motion::SculptVertex`] records and
    /// polygon face index lists ready for `rndr_motion::SculptMesh::from_parts`.
    pub fn to_sculpt_parts(&self) -> (Vec<SculptVertex>, Vec<Vec<u32>>) {
        let center = self
            .bounds()
            .map(|[min_p, max_p]| (min_p + max_p) * 0.5)
            .unwrap_or(Vec3::ZERO);

        let vertices = self
            .positions
            .iter()
            .enumerate()
            .map(|(i, &position)| {
                let normal = self
                    .normals
                    .get(i)
                    .copied()
                    .unwrap_or(Vec3::Y)
                    .normalize_or(Vec3::Y);
                SculptVertex {
                    position,
                    normal,
                    uv: spherical_uv(position - center),
                    mask: 0.0,
                }
            })
            .collect();

        let faces = self
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[a, b, c]| vec![a, b, c])
            .collect();

        (vertices, faces)
    }

    /// Converts this triangle mesh directly into an editable [`rndr_motion::SculptMesh`].
    pub fn to_sculpt_mesh(&self) -> SculptMesh {
        let (vertices, faces) = self.to_sculpt_parts();
        SculptMesh::from_parts(vertices, faces)
    }
}

/// Extracts a clean, watertight, outward-oriented triangle mesh from `grid`
/// using dual **Surface Nets** over all sign-changing cells.
///
/// If `field_for_normals` is provided, vertex normals are evaluated analytically
/// from [`SdfField::gradient_normal`]; otherwise central finite differences on
/// [`SparseSdfGrid::sample_trilinear`] are used.
pub fn extract_surface_mesh(
    grid: &SparseSdfGrid,
    field_for_normals: Option<&SdfField>,
) -> ExtractedMesh {
    const CORNER_OFFSETS: [[i32; 3]; 8] = [
        [0, 0, 0],
        [1, 0, 0],
        [0, 1, 0],
        [1, 1, 0],
        [0, 0, 1],
        [1, 0, 1],
        [0, 1, 1],
        [1, 1, 1],
    ];
    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let v_size = grid.voxel_size();
    let chunk_coords = grid.active_chunk_coords();

    let mut cell_to_vertex: HashMap<[i32; 3], u32> = HashMap::new();
    let mut active_cells: Vec<[i32; 3]> = Vec::new();
    let mut positions: Vec<Vec3> = Vec::new();

    // Pass 1: Place one smooth dual vertex inside every sign-changing cell.
    for coord in chunk_coords {
        let base_x = coord[0] * CHUNK_DIM as i32;
        let base_y = coord[1] * CHUNK_DIM as i32;
        let base_z = coord[2] * CHUNK_DIM as i32;

        for lz in 0..CHUNK_DIM as i32 {
            let iz = base_z + lz;
            for ly in 0..CHUNK_DIM as i32 {
                let iy = base_y + ly;
                for lx in 0..CHUNK_DIM as i32 {
                    let ix = base_x + lx;
                    let mut vals = [0.0_f32; 8];
                    let mut inside_mask: u8 = 0;
                    for (ci, off) in CORNER_OFFSETS.iter().enumerate() {
                        let d = grid.get_voxel(ix + off[0], iy + off[1], iz + off[2]);
                        vals[ci] = d;
                        if d < 0.0 {
                            inside_mask |= 1 << ci;
                        }
                    }

                    if inside_mask == 0 || inside_mask == 0xFF {
                        continue;
                    }

                    let mut accum = Vec3::ZERO;
                    let mut cross_count = 0_u32;
                    for &(a, b) in &CUBE_EDGES {
                        let a_in = (inside_mask & (1 << a)) != 0;
                        let b_in = (inside_mask & (1 << b)) != 0;
                        if a_in == b_in {
                            continue;
                        }
                        let va = vals[a];
                        let vb = vals[b];
                        let denom = va - vb;
                        let t = if denom.abs() > 1e-12 {
                            (va / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        let pa = Vec3::new(
                            CORNER_OFFSETS[a][0] as f32,
                            CORNER_OFFSETS[a][1] as f32,
                            CORNER_OFFSETS[a][2] as f32,
                        );
                        let pb = Vec3::new(
                            CORNER_OFFSETS[b][0] as f32,
                            CORNER_OFFSETS[b][1] as f32,
                            CORNER_OFFSETS[b][2] as f32,
                        );
                        accum += pa + (pb - pa) * t;
                        cross_count += 1;
                    }

                    let local_pos = if cross_count > 0 {
                        accum / cross_count as f32
                    } else {
                        Vec3::splat(0.5)
                    };
                    let world_pos =
                        (Vec3::new(ix as f32, iy as f32, iz as f32) + local_pos) * v_size;
                    let v_idx = positions.len() as u32;
                    positions.push(world_pos);
                    cell_to_vertex.insert([ix, iy, iz], v_idx);
                    active_cells.push([ix, iy, iz]);
                }
            }
        }
    }

    // Pass 2: Emit consistently outward-oriented quads for each crossing X, Y, Z edge
    // originating at corner `(ix, iy, iz)`.
    let mut indices: Vec<u32> = Vec::with_capacity(active_cells.len() * 6);
    for &[ix, iy, iz] in &active_cells {
        let d0 = grid.get_voxel(ix, iy, iz);
        let in0 = d0 < 0.0;

        // Positive X-edge: (ix, iy, iz) -> (ix + 1, iy, iz)
        let in_x = grid.get_voxel(ix + 1, iy, iz) < 0.0;
        if in0 != in_x {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix, iy - 1, iz - 1]),
                cell_to_vertex.get(&[ix, iy, iz - 1]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix, iy - 1, iz]),
            ) {
                let quad = if in0 { [a, b, c, d] } else { [a, d, c, b] };
                emit_quad_triangles(&positions, quad, &mut indices);
            }
        }

        // Positive Y-edge: (ix, iy, iz) -> (ix, iy + 1, iz)
        let in_y = grid.get_voxel(ix, iy + 1, iz) < 0.0;
        if in0 != in_y {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix - 1, iy, iz - 1]),
                cell_to_vertex.get(&[ix - 1, iy, iz]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix, iy, iz - 1]),
            ) {
                let quad = if in0 { [a, b, c, d] } else { [a, d, c, b] };
                emit_quad_triangles(&positions, quad, &mut indices);
            }
        }

        // Positive Z-edge: (ix, iy, iz) -> (ix, iy, iz + 1)
        let in_z = grid.get_voxel(ix, iy, iz + 1) < 0.0;
        if in0 != in_z {
            if let (Some(&a), Some(&b), Some(&c), Some(&d)) = (
                cell_to_vertex.get(&[ix - 1, iy - 1, iz]),
                cell_to_vertex.get(&[ix, iy - 1, iz]),
                cell_to_vertex.get(&[ix, iy, iz]),
                cell_to_vertex.get(&[ix - 1, iy, iz]),
            ) {
                let quad = if in0 { [a, b, c, d] } else { [a, d, c, b] };
                emit_quad_triangles(&positions, quad, &mut indices);
            }
        }
    }

    // Pass 3: Compute crisp unit normals via analytic SDF gradient or trilinear differences,
    // falling back to area-weighted geometric normals if a gradient vanishes.
    let geo_normals = compute_smooth_vertex_normals(&positions, &indices);
    let grad_eps = v_size * 0.25;
    let normals = positions
        .iter()
        .enumerate()
        .map(|(i, &pos)| {
            let n = if let Some(field) = field_for_normals {
                field.gradient_normal(pos, grad_eps)
            } else {
                grid.gradient_normal(pos)
            };
            if n.is_finite() && n.length_squared() > 1e-6 {
                n.normalize()
            } else {
                geo_normals[i]
            }
        })
        .collect();

    ExtractedMesh {
        positions,
        normals,
        indices,
    }
}

/// Alias for [`extract_surface_mesh`] highlighting the dual Surface Nets algorithm.
pub fn extract_surface_nets(
    grid: &SparseSdfGrid,
    field_for_normals: Option<&SdfField>,
) -> ExtractedMesh {
    extract_surface_mesh(grid, field_for_normals)
}

// ---------------------------------------------------------------------------
// 4. Multiresolution Sculpt Stack (Loop Subdivision + Tangent-Space Details)
// ---------------------------------------------------------------------------

/// Procedural 2D brush alpha stamp masks evaluated in normalized disk coordinates `(u, v)`.
#[derive(Clone, Debug, PartialEq)]
pub enum MultiresAlpha {
    /// Smooth quartic dome falloff `(1 - r^2)^2`.
    SmoothDome,
    /// Tight crease / ridge peak `(1 - r)^2`.
    SharpCrease,
    /// Directional skin wrinkles or muscle striations modulated by radial falloff.
    Ridges {
        /// Number of wave cycles across the brush diameter.
        frequency: f32,
        /// Orientation angle of the ridges in radians.
        angle_radians: f32,
    },
    /// Overlapping organic reptile / dragon scale pattern modulated by radial falloff.
    Scales {
        /// Approximate scale density across the brush diameter.
        frequency: f32,
    },
    /// Dimpled skin pores / pitted rock texture modulated by radial falloff.
    Pores {
        /// Pore grid frequency across the brush diameter.
        frequency: f32,
    },
}

impl MultiresAlpha {
    /// Evaluates the brush alpha weight at local normalized coordinates `(u, v)`.
    ///
    /// Returns `0.0` outside the unit disk (`u^2 + v^2 >= 1.0`).
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        let r2 = u * u + v * v;
        if r2 >= 1.0 {
            return 0.0;
        }
        let r = r2.sqrt();
        let dome = (1.0 - r2) * (1.0 - r2);
        match *self {
            Self::SmoothDome => dome,
            Self::SharpCrease => (1.0 - r) * (1.0 - r),
            Self::Ridges {
                frequency,
                angle_radians,
            } => {
                let freq = frequency.abs().max(0.5);
                let (s, c) = angle_radians.sin_cos();
                let coord = u * c + v * s;
                let wave = 0.5 + 0.5 * (coord * freq * PI).cos();
                dome * wave
            }
            Self::Scales { frequency } => {
                let freq = frequency.abs().max(1.0);
                let su = (u * freq).sin();
                let sv = (v * freq + 0.5 * (u * freq * 0.5).cos()).sin();
                let cell = (su * sv).abs().powf(0.6);
                dome * cell
            }
            Self::Pores { frequency } => {
                let freq = frequency.abs().max(1.0);
                let p = ((u * freq * PI).cos() * (v * freq * PI).cos()).max(0.0);
                -dome * (p * p)
            }
        }
    }
}

/// Precomputed Loop-subdivision stencil for an odd (edge midpoint) vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OddStencil {
    /// First endpoint vertex index in the parent level.
    v0: u32,
    /// Second endpoint vertex index in the parent level.
    v1: u32,
    /// First opposite triangle corner in the parent level (if interior edge).
    opp0: Option<u32>,
    /// Second opposite triangle corner in the parent level (if interior edge).
    opp1: Option<u32>,
}

/// Precomputed Loop-subdivision stencil for an even (inherited parent) vertex.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EvenStencil {
    /// Parent vertex index.
    parent: u32,
    /// Boundary neighbors if this vertex lies on an open boundary edge.
    boundary_neighbors: Vec<u32>,
    /// Full 1-ring neighbors in the parent level.
    ring_neighbors: Vec<u32>,
}

/// One resolution level inside a [`MultiresSculpt`] subdivision hierarchy.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiresLevel {
    /// Triangle topology at this resolution level.
    pub faces: Vec<[u32; 3]>,
    /// Tangent-space detail displacements `[tangent_u, tangent_v, normal_disp]` per vertex.
    pub displacements: Vec<[f32; 3]>,
    /// Reconstructed world-space vertex positions at this resolution level.
    pub positions: Vec<Vec3>,
    /// Canonical outgoing neighbor index per vertex used to build a rotation-covariant tangent frame.
    ref_neighbors: Vec<u32>,
    /// Loop stencils for even vertices (empty on level 0).
    even_stencils: Vec<EvenStencil>,
    /// Loop stencils for odd edge-midpoint vertices (empty on level 0).
    odd_stencils: Vec<OddStencil>,
}

impl MultiresLevel {
    /// Returns the number of vertices at this subdivision level.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Returns the number of triangles at this subdivision level.
    pub fn triangle_count(&self) -> usize {
        self.faces.len()
    }
}

/// Multiresolution tangent-space displacement sculpting stack using 1-to-4 Loop
/// triangle subdivision.
///
/// Each subdivision level stores detail displacements `[tangent_u, tangent_v, normal_disp]`
/// in an intrinsic, edge-aligned orthonormal tangent frame computed from the
/// subdivided parent surface. Editing the coarse base cage and calling
/// [`MultiresSculpt::reconstruct_fine`] carries fine scales, creases, and
/// wrinkles smoothly over the new silhouette without flattening them.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiresSculpt {
    /// Editable coarse control cage vertex positions (level 0 base surface).
    base_positions: Vec<Vec3>,
    /// Subdivision hierarchy from level `0` (base cage) through `N` (finest).
    levels: Vec<MultiresLevel>,
}

impl MultiresSculpt {
    /// Creates a new [`MultiresSculpt`] stack starting at subdivision level `0`
    /// from base triangle positions and triangle indices.
    pub fn from_triangles(base_positions: Vec<Vec3>, faces: Vec<[u32; 3]>) -> Self {
        let count = base_positions.len();
        let ref_neighbors = compute_ref_neighbors(count, &faces);
        let level0 = MultiresLevel {
            faces,
            displacements: vec![[0.0, 0.0, 0.0]; count],
            positions: base_positions.clone(),
            ref_neighbors,
            even_stencils: Vec::new(),
            odd_stencils: Vec::new(),
        };
        Self {
            base_positions,
            levels: vec![level0],
        }
    }

    /// Creates a new [`MultiresSculpt`] stack from an [`ExtractedMesh`].
    pub fn from_extracted_mesh(mesh: &ExtractedMesh) -> Self {
        let faces = mesh.indices.as_chunks::<3>().0.to_vec();
        Self::from_triangles(mesh.positions.clone(), faces)
    }

    /// Returns the total number of subdivision levels (`1 + max_level()`).
    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Returns the highest valid subdivision level index (`0` when unsubdivided).
    pub fn max_level(&self) -> usize {
        self.levels.len().saturating_sub(1)
    }

    /// Returns a read-only view of the coarse level-0 base cage positions.
    pub fn base_positions(&self) -> &[Vec3] {
        &self.base_positions
    }

    /// Returns a read-only reference to subdivision level `level`, if it exists.
    pub fn level(&self, level: usize) -> Option<&MultiresLevel> {
        self.levels.get(level)
    }

    /// Estimated vertex count after one additional Loop subdivision of the finest level.
    pub fn next_subdivision_vertex_count(&self) -> usize {
        let parent = self
            .levels
            .last()
            .expect("MultiresSculpt always contains level 0");
        let mut edges = HashSet::new();
        for &[a, b, c] in &parent.faces {
            edges.insert(edge_key(a, b));
            edges.insert(edge_key(b, c));
            edges.insert(edge_key(c, a));
        }
        parent.positions.len() + edges.len()
    }

    /// Appends one Loop level when the result stays within `max_vertices`.
    ///
    /// Returns [`None`] without mutating the stack when the next level would
    /// exceed the budget. This is the memory guard for hero multires rebuilds.
    pub fn try_add_subdivision_level(&mut self, max_vertices: usize) -> Option<usize> {
        if self.next_subdivision_vertex_count() > max_vertices.max(1) {
            return None;
        }
        Some(self.add_subdivision_level())
    }

    /// Appends one new 1-to-4 Loop subdivision level on top of the current finest level
    /// and returns the index of the newly added level.
    ///
    /// When the next level would exceed [`crate::MAX_SCULPT_VERTEX_BUDGET`], the
    /// stack is left unchanged and the current finest level is returned.
    pub fn add_subdivision_level(&mut self) -> usize {
        if self.next_subdivision_vertex_count() > crate::sculpt_surface::MAX_SCULPT_VERTEX_BUDGET {
            return self.max_level();
        }
        let parent = self
            .levels
            .last()
            .expect("MultiresSculpt always contains level 0");
        let parent_v_count = parent.positions.len();

        // Build deterministic undirected edge map and adjacency on the parent mesh.
        let mut ring_sets: Vec<Vec<u32>> = vec![Vec::new(); parent_v_count];
        let mut edge_faces: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        let mut edge_to_odd: HashMap<(u32, u32), u32> = HashMap::new();
        let mut odd_stencils: Vec<OddStencil> = Vec::new();

        for &[a, b, c] in &parent.faces {
            let tri_edges = [(a, b, c), (b, c, a), (c, a, b)];
            for (u, v, opp) in tri_edges {
                if (u as usize) >= parent_v_count || (v as usize) >= parent_v_count {
                    continue;
                }
                push_unique(&mut ring_sets[u as usize], v);
                push_unique(&mut ring_sets[v as usize], u);
                let key = edge_key(u, v);
                edge_faces.entry(key).or_default().push(opp);
                edge_to_odd.entry(key).or_insert_with(|| {
                    let odd_idx = (parent_v_count + odd_stencils.len()) as u32;
                    odd_stencils.push(OddStencil {
                        v0: key.0,
                        v1: key.1,
                        opp0: None,
                        opp1: None,
                    });
                    odd_idx
                });
            }
        }

        // Populate opposite corners for interior odd stencils and identify boundary vertices.
        let mut boundary_neighbors: Vec<Vec<u32>> = vec![Vec::new(); parent_v_count];
        for stencil in &mut odd_stencils {
            let key = (stencil.v0, stencil.v1);
            if let Some(opps) = edge_faces.get(&key) {
                if opps.len() == 2 {
                    stencil.opp0 = Some(opps[0]);
                    stencil.opp1 = Some(opps[1]);
                } else if opps.len() == 1 {
                    push_unique(&mut boundary_neighbors[key.0 as usize], key.1);
                    push_unique(&mut boundary_neighbors[key.1 as usize], key.0);
                }
            }
        }

        let even_stencils: Vec<EvenStencil> = (0..parent_v_count)
            .map(|vi| {
                let mut ring = std::mem::take(&mut ring_sets[vi]);
                ring.sort_unstable();
                let mut bnd = std::mem::take(&mut boundary_neighbors[vi]);
                bnd.sort_unstable();
                EvenStencil {
                    parent: vi as u32,
                    boundary_neighbors: bnd,
                    ring_neighbors: ring,
                }
            })
            .collect();

        // Split every parent triangle into 4 child triangles preserving CCW winding.
        let mut child_faces = Vec::with_capacity(parent.faces.len() * 4);
        for &[a, b, c] in &parent.faces {
            if (a as usize) >= parent_v_count
                || (b as usize) >= parent_v_count
                || (c as usize) >= parent_v_count
            {
                continue;
            }
            let e_ab = edge_to_odd[&edge_key(a, b)];
            let e_bc = edge_to_odd[&edge_key(b, c)];
            let e_ca = edge_to_odd[&edge_key(c, a)];
            child_faces.push([a, e_ab, e_ca]);
            child_faces.push([b, e_bc, e_ab]);
            child_faces.push([c, e_ca, e_bc]);
            child_faces.push([e_ab, e_bc, e_ca]);
        }

        let child_v_count = parent_v_count + odd_stencils.len();
        let ref_neighbors = compute_ref_neighbors(child_v_count, &child_faces);
        let child_positions = eval_loop_positions(&parent.positions, &even_stencils, &odd_stencils);

        self.levels.push(MultiresLevel {
            faces: child_faces,
            displacements: vec![[0.0, 0.0, 0.0]; child_v_count],
            positions: child_positions,
            ref_neighbors,
            even_stencils,
            odd_stencils,
        });

        self.max_level()
    }

    /// Translates a single coarse base cage vertex `idx` by world-space `delta`.
    ///
    /// Call [`MultiresSculpt::reconstruct_fine`] afterward to propagate the coarse
    /// deformation through all finer subdivision levels.
    pub fn deform_base_vertex(&mut self, idx: usize, delta: Vec3) {
        if let Some(pos) = self.base_positions.get_mut(idx) {
            *pos += delta;
        }
    }

    /// Applies a smooth coarse grab brush to all base cage vertices within `extent`
    /// of `center`, translating them by `delta` weighted by a smooth quartic falloff.
    ///
    /// Call [`MultiresSculpt::reconstruct_fine`] afterward to propagate the coarse
    /// edit to all finer levels.
    pub fn apply_coarse_brush(&mut self, center: Vec3, extent: f32, delta: Vec3) {
        let ext = extent.abs();
        if ext <= 1e-6 {
            return;
        }
        let inv_ext = 1.0 / ext;
        for pos in &mut self.base_positions {
            let r = (*pos - center).length() * inv_ext;
            if r < 1.0 {
                let w = (1.0 - r * r) * (1.0 - r * r);
                *pos += delta * w;
            }
        }
    }

    /// Reconstructs all subdivision levels from level `0` through [`Self::max_level`],
    /// re-evaluating subdivided parent surfaces and re-applying each level's
    /// tangent-space detail displacements on top of the updated local frames.
    pub fn reconstruct_fine(&mut self) {
        if self.levels.is_empty() {
            return;
        }

        // Level 0: apply level-0 tangent-space displacements onto base_positions.
        let lvl0 = &mut self.levels[0];
        let frames0 =
            compute_tangent_frames(&self.base_positions, &lvl0.faces, &lvl0.ref_neighbors);
        for (i, out) in lvl0.positions.iter_mut().enumerate() {
            let [du, dv, dn] = lvl0.displacements[i];
            let (tu, tv, n) = frames0[i];
            *out = self.base_positions[i] + tu * du + tv * dv + n * dn;
        }

        // Levels 1..=N: Loop-subdivide parent reconstructed positions, build tangent frames,
        // and apply this level's stored tangent-space displacements.
        for lvl in 1..self.levels.len() {
            let limit = {
                let (prev_slice, curr_slice) = self.levels.split_at(lvl);
                let parent = &prev_slice[lvl - 1];
                let current = &curr_slice[0];
                eval_loop_positions(
                    &parent.positions,
                    &current.even_stencils,
                    &current.odd_stencils,
                )
            };

            let current = &mut self.levels[lvl];
            let frames = compute_tangent_frames(&limit, &current.faces, &current.ref_neighbors);
            for (i, out) in current.positions.iter_mut().enumerate() {
                let [du, dv, dn] = current.displacements[i];
                let (tu, tv, n) = frames[i];
                *out = limit[i] + tu * du + tv * dv + n * dn;
            }
        }
    }

    /// Stamps tangent-space normal detail onto `level` within `extent` of `center`,
    /// modulated by `alpha_fn(u, v)` in normalized local stamp coordinates, and
    /// reconstructs finer levels.
    pub fn apply_detail_stamp<F>(
        &mut self,
        level: usize,
        center: Vec3,
        extent: f32,
        strength: f32,
        alpha_fn: F,
    ) where
        F: Fn(f32, f32) -> f32,
    {
        let ext = extent.abs();
        if level >= self.levels.len() || ext <= 1e-6 || strength.abs() <= 1e-12 {
            return;
        }

        let (brush_u, brush_v) = {
            let lvl = &self.levels[level];
            let flat_indices = flatten_faces(&lvl.faces);
            let normals = compute_smooth_vertex_normals(&lvl.positions, &flat_indices);
            let mut avg_n = Vec3::ZERO;
            for (i, &pos) in lvl.positions.iter().enumerate() {
                if (pos - center).length_squared() < ext * ext {
                    avg_n += normals[i];
                }
            }
            let brush_n = avg_n.normalize_or(Vec3::Y);
            orthonormal_basis(brush_n)
        };

        let inv_ext = 1.0 / ext;
        {
            let lvl = &mut self.levels[level];
            for (i, &pos) in lvl.positions.iter().enumerate() {
                let offset = pos - center;
                let dist_sq = offset.length_squared();
                if dist_sq < ext * ext {
                    let u = offset.dot(brush_u) * inv_ext;
                    let v = offset.dot(brush_v) * inv_ext;
                    let weight = alpha_fn(u, v);
                    if weight.is_finite() && weight != 0.0 {
                        lvl.displacements[i][2] += strength * weight;
                    }
                }
            }
        }

        self.reconstruct_fine();
    }

    /// Stamps a built-in procedural [`MultiresAlpha`] pattern onto `level`.
    pub fn apply_alpha_stamp(
        &mut self,
        level: usize,
        center: Vec3,
        extent: f32,
        strength: f32,
        alpha: &MultiresAlpha,
    ) {
        self.apply_detail_stamp(level, center, extent, strength, |u, v| alpha.sample(u, v));
    }

    /// Bakes signed normal displacement heights at `level` relative to the smooth
    /// undisplaced Loop-subdivided base cage.
    pub fn bake_displacement_heights(&self, level: usize) -> Vec<f32> {
        let target = level.min(self.max_level());
        let mut pure_pos = self.base_positions.clone();
        for current in &self.levels[1..=target] {
            pure_pos =
                eval_loop_positions(&pure_pos, &current.even_stencils, &current.odd_stencils);
        }

        let target_lvl = &self.levels[target];
        let flat_indices = flatten_faces(&target_lvl.faces);
        let pure_normals = compute_smooth_vertex_normals(&pure_pos, &flat_indices);

        target_lvl
            .positions
            .iter()
            .enumerate()
            .map(|(i, &sculpted)| (sculpted - pure_pos[i]).dot(pure_normals[i]))
            .collect()
    }

    /// Applies world-space vertex deltas at `level` by converting them into
    /// tangent-space displacements, then reconstructs the hierarchy.
    ///
    /// `deltas` must match the vertex count at `level`. Zero or non-finite
    /// deltas are skipped. Callers use this for sculpt brushes that move
    /// vertices off the local normal (pinch, flatten, smooth).
    pub fn apply_world_deltas(&mut self, level: usize, deltas: &[Vec3]) {
        if level >= self.levels.len() {
            return;
        }
        let frames = {
            let lvl = &self.levels[level];
            if deltas.len() != lvl.positions.len() {
                return;
            }
            compute_tangent_frames(&lvl.positions, &lvl.faces, &lvl.ref_neighbors)
        };
        {
            let lvl = &mut self.levels[level];
            for (i, delta) in deltas.iter().enumerate() {
                if !delta.is_finite() || delta.length_squared() <= 1e-20 {
                    continue;
                }
                let (tu, tv, n) = frames[i];
                lvl.displacements[i][0] += delta.dot(tu);
                lvl.displacements[i][1] += delta.dot(tv);
                lvl.displacements[i][2] += delta.dot(n);
            }
        }
        self.reconstruct_fine();
    }

    /// Exports the reconstructed mesh at `level` (clamped to [`Self::max_level`])
    /// as an [`ExtractedMesh`] with smooth area-weighted unit normals.
    pub fn active_mesh(&self, level: usize) -> ExtractedMesh {
        let target = level.min(self.max_level());
        let lvl = &self.levels[target];
        let indices = flatten_faces(&lvl.faces);
        let normals = compute_smooth_vertex_normals(&lvl.positions, &indices);
        ExtractedMesh {
            positions: lvl.positions.clone(),
            normals,
            indices,
        }
    }
}

// ---------------------------------------------------------------------------
// Internal Math & Geometry Helpers
// ---------------------------------------------------------------------------

fn cloth_value_noise(point: Vec3, seed: u32) -> f32 {
    let cell = point.floor();
    let frac = point - cell;
    let fade = frac * frac * (Vec3::splat(3.0) - 2.0 * frac);
    let mut corners = [0.0_f32; 8];
    for (i, corner) in corners.iter_mut().enumerate() {
        let ox = (i & 1) as f32;
        let oy = ((i >> 1) & 1) as f32;
        let oz = ((i >> 2) & 1) as f32;
        *corner = cloth_hash_noise(cell + Vec3::new(ox, oy, oz), seed);
    }
    let x00 = corners[0] + (corners[1] - corners[0]) * fade.x;
    let x10 = corners[2] + (corners[3] - corners[2]) * fade.x;
    let x01 = corners[4] + (corners[5] - corners[4]) * fade.x;
    let x11 = corners[6] + (corners[7] - corners[6]) * fade.x;
    let y0 = x00 + (x10 - x00) * fade.y;
    let y1 = x01 + (x11 - x01) * fade.y;
    (y0 + (y1 - y0) * fade.z) * 2.0 - 1.0
}

fn cloth_hash_noise(cell: Vec3, seed: u32) -> f32 {
    let mut n = seed
        ^ (cell.x as i32 as u32).wrapping_mul(374_761_393)
        ^ (cell.y as i32 as u32).wrapping_mul(668_265_263)
        ^ (cell.z as i32 as u32).wrapping_mul(2_246_822_519);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    (n & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn orthonormal_pair(axis: Vec3) -> (Vec3, Vec3) {
    let n = axis.normalize_or(Vec3::Y);
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let tangent = n.cross(helper).normalize_or(Vec3::X);
    let bitangent = n.cross(tangent).normalize_or(Vec3::Z);
    (tangent, bitangent)
}

fn eval_cloth_panel(
    point: Vec3,
    center: Vec3,
    half_extents: Vec3,
    sag: f32,
    tear: f32,
    seed: u32,
) -> f32 {
    let half = half_extents.abs().max(Vec3::splat(1e-4));
    let local = point - center;
    let hem = ((-local.y / half.y).clamp(0.0, 1.0)).powf(1.35);
    let ragged = if tear.abs() > 1e-6 {
        tear.abs()
            * cloth_value_noise(
                Vec3::new(local.x * 7.0, local.z * 5.0, seed as f32 * 0.01),
                seed,
            )
    } else {
        0.0
    };
    let sagged = local + Vec3::Y * (sag.abs() * hem + ragged * hem);
    SdfPrimitive::RoundedBox {
        center: Vec3::ZERO,
        half_extents: half,
        rounding: half.min_element() * 0.35,
    }
    .evaluate(sagged)
}

fn eval_chain_link(
    point: Vec3,
    center: Vec3,
    axis: Vec3,
    major_extent: f32,
    minor_extent: f32,
    wire_thickness: f32,
) -> f32 {
    let (tangent, bitangent) = orthonormal_pair(axis);
    let q = point - center;
    let major = major_extent.abs().max(1e-4);
    let minor = minor_extent.abs().max(1e-4);
    let local = Vec3::new(
        q.dot(tangent) / major,
        q.dot(bitangent) / minor,
        q.dot(axis.normalize_or(Vec3::Y)),
    );
    let radial = Vec2::new(local.x, local.y).length();
    let tube = Vec2::new(radial - 1.0, local.z).length();
    tube * major.min(minor) - wire_thickness.abs()
}

/// Polynomial `C1` quadratic smooth-minimum (`smin`).
fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-6 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Evaluates a quadratic Bezier curve `B(t)` at `t in [0, 1]`.
fn quad_bezier(a: Vec3, b: Vec3, c: Vec3, t: f32) -> Vec3 {
    let inv = 1.0 - t;
    a * (inv * inv) + b * (2.0 * inv * t) + c * (t * t)
}

/// Exact signed distance to a tapered round cone between `start` (`r1`) and `end` (`r2`).
fn eval_round_cone(point: Vec3, start: Vec3, end: Vec3, r1: f32, r2: f32) -> f32 {
    let ba = end - start;
    let l2 = ba.length_squared();
    if l2 < 1e-12 {
        return (point - start).length() - r1.max(r2);
    }
    let rr = r1 - r2;
    let a2 = l2 - rr * rr;
    if a2 <= 1e-12 {
        // One endpoint sphere completely encloses the other.
        return if r1 >= r2 {
            (point - start).length() - r1
        } else {
            (point - end).length() - r2
        };
    }

    let il2 = 1.0 / l2;
    let pa = point - start;
    let y = pa.dot(ba);
    let z = y - l2;
    let x2 = (pa * l2 - ba * y).length_squared();
    let y2 = y * y * l2;
    let z2 = z * z * l2;
    let k = rr.signum() * rr * rr * x2;

    if z.signum() * a2 * z2 > k {
        (x2 + z2).sqrt() * il2 - r2
    } else if y.signum() * a2 * y2 < k {
        (x2 + y2).sqrt() * il2 - r1
    } else {
        ((x2 * a2 * il2).max(0.0).sqrt() + y * rr) * il2 - r1
    }
}

fn sanitize_scale_axis(value: f32) -> f32 {
    if value.is_finite() && value.abs() > 1e-5 {
        value
    } else {
        1e-5
    }
}

fn radius_at(radii: &[f32], index: usize, fallback: f32) -> f32 {
    radii
        .get(index)
        .copied()
        .or_else(|| radii.last().copied())
        .unwrap_or(fallback)
        .abs()
        .max(1e-5)
}

fn bounds_from_points_radii(points: &[Vec3], radii: &[f32]) -> [Vec3; 2] {
    if points.is_empty() {
        return [Vec3::ZERO, Vec3::ZERO];
    }
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for (i, point) in points.iter().copied().enumerate() {
        let r = Vec3::splat(radius_at(radii, i, 0.05));
        min_p = min_p.min(point - r);
        max_p = max_p.max(point + r);
    }
    [min_p, max_p]
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn eval_spline_tube(point: Vec3, points: &[Vec3], radii: &[f32]) -> f32 {
    match points {
        [] => f32::INFINITY,
        [only] => (point - *only).length() - radius_at(radii, 0, 0.05),
        _ => {
            let last = points.len() - 1;
            let mut best = f32::INFINITY;
            for i in 0..last {
                let p0 = points[i.saturating_sub(1)];
                let p1 = points[i];
                let p2 = points[i + 1];
                let p3 = points[(i + 2).min(last)];
                let r1 = radius_at(radii, i, 0.05);
                let r2 = radius_at(radii, i + 1, r1);
                let mut prev_p = p1;
                let mut prev_r = r1;
                for step in 1..=SPLINE_SPAN_SEGMENTS {
                    let t = step as f32 / SPLINE_SPAN_SEGMENTS as f32;
                    let curr_p = if points.len() == 2 {
                        p1.lerp(p2, t)
                    } else {
                        catmull_rom(p0, p1, p2, p3, t)
                    };
                    let curr_r = r1 + (r2 - r1) * t;
                    best = best.min(eval_round_cone(point, prev_p, curr_p, prev_r, curr_r));
                    prev_p = curr_p;
                    prev_r = curr_r;
                }
            }
            best
        }
    }
}

fn muscle_radius(t: f32, origin_radius: f32, insertion_radius: f32, belly_radius: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let shaft = origin_radius + (insertion_radius - origin_radius) * t;
    let peak = belly_radius.max(shaft);
    let belly = (PI * t).sin().max(0.0).powf(1.35);
    shaft + (peak - shaft) * belly
}

fn eval_muscle(
    point: Vec3,
    origin: Vec3,
    insertion: Vec3,
    origin_radius: f32,
    insertion_radius: f32,
    belly_radius: f32,
) -> f32 {
    let mut best = f32::INFINITY;
    let mut prev_p = origin;
    let mut prev_r = origin_radius.max(1e-5);
    for step in 1..=MUSCLE_SEGMENTS {
        let t = step as f32 / MUSCLE_SEGMENTS as f32;
        let curr_p = origin.lerp(insertion, t);
        let curr_r = muscle_radius(t, origin_radius, insertion_radius, belly_radius).max(1e-5);
        best = best.min(eval_round_cone(point, prev_p, curr_p, prev_r, curr_r));
        prev_p = curr_p;
        prev_r = curr_r;
    }
    best
}

fn orthonormal_from_axis(axis: Vec3) -> (Vec3, Vec3, Vec3) {
    let n = axis.normalize_or(Vec3::Y);
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = helper.cross(n).normalize_or(Vec3::X);
    let v = n.cross(u).normalize_or(Vec3::Z);
    (n, u, v)
}

fn eval_rib(
    point: Vec3,
    center: Vec3,
    axis: Vec3,
    radius: f32,
    thickness: f32,
    arc_radians: f32,
    start_radians: f32,
) -> f32 {
    let sweep = if arc_radians.is_finite() {
        arc_radians.abs().clamp(1e-3, TAU)
    } else {
        PI
    };
    let (_, u, v) = orthonormal_from_axis(axis);
    let mut best = f32::INFINITY;
    let mut prev = center + (u * start_radians.cos() + v * start_radians.sin()) * radius;
    for step in 1..=RIB_SEGMENTS {
        let t = step as f32 / RIB_SEGMENTS as f32;
        let angle = start_radians + sweep * t;
        let curr = center + (u * angle.cos() + v * angle.sin()) * radius;
        best = best.min(eval_round_cone(point, prev, curr, thickness, thickness));
        prev = curr;
    }
    best
}

fn eval_skull(point: Vec3, center: Vec3, half_extents: Vec3) -> f32 {
    let axes = half_extents.abs().max(Vec3::splat(1e-4));
    let cranium = SdfPrimitive::Ellipsoid {
        center: center + Vec3::new(0.0, axes.y * 0.12, -axes.z * 0.04),
        half_axes: axes,
    }
    .evaluate(point);
    let jaw = SdfPrimitive::Ellipsoid {
        center: center + Vec3::new(0.0, -axes.y * 0.62, axes.z * 0.28),
        half_axes: Vec3::new(axes.x * 0.78, axes.y * 0.38, axes.z * 0.72),
    }
    .evaluate(point);
    let brow = SdfPrimitive::Capsule {
        start: center + Vec3::new(-axes.x * 0.72, axes.y * 0.18, axes.z * 0.62),
        end: center + Vec3::new(axes.x * 0.72, axes.y * 0.18, axes.z * 0.62),
        thickness: axes.x.min(axes.y) * 0.18,
    }
    .evaluate(point);
    let cheek = |side: f32| {
        SdfPrimitive::Ellipsoid {
            center: center + Vec3::new(side * axes.x * 0.62, -axes.y * 0.08, axes.z * 0.42),
            half_axes: Vec3::new(axes.x * 0.28, axes.y * 0.22, axes.z * 0.30),
        }
        .evaluate(point)
    };
    let solid = cranium.min(jaw).min(brow).min(cheek(-1.0)).min(cheek(1.0));
    let socket = |side: f32| {
        (point - (center + Vec3::new(side * axes.x * 0.38, axes.y * 0.06, axes.z * 0.78))).length()
            - axes.x.min(axes.y) * 0.28
    };
    let nasal = (point - (center + Vec3::new(0.0, -axes.y * 0.18, axes.z * 0.86))).length()
        - axes.x.min(axes.z) * 0.16;
    solid.max(-socket(-1.0)).max(-socket(1.0)).max(-nasal)
}

fn eval_spiral_horn(
    point: Vec3,
    base: Vec3,
    tip: Vec3,
    helix_radius: f32,
    turns: f32,
    base_thickness: f32,
    tip_thickness: f32,
) -> f32 {
    let axis = tip - base;
    let length = axis.length();
    if length < 1e-6 {
        return (point - base).length() - base_thickness.max(tip_thickness);
    }
    let dir = axis / length;
    let (_, u, v) = orthonormal_from_axis(dir);
    let turns = if turns.is_finite() { turns } else { 1.0 };
    let mut best = f32::INFINITY;
    let mut prev = base;
    let mut prev_r = base_thickness.max(1e-5);
    for step in 1..=SPIRAL_SEGMENTS {
        let t = step as f32 / SPIRAL_SEGMENTS as f32;
        let angle = turns * TAU * t;
        let radial = helix_radius * (1.0 - 0.35 * t);
        let curr = base + dir * (length * t) + (u * angle.cos() + v * angle.sin()) * radial;
        let curr_r = (base_thickness + (tip_thickness - base_thickness) * t).max(1e-5);
        best = best.min(eval_round_cone(point, prev, curr, prev_r, curr_r));
        prev = curr;
        prev_r = curr_r;
    }
    best
}

fn displacement_mask(point: Vec3, center: Option<Vec3>, radius: f32, falloff: f32) -> f32 {
    let Some(center) = center else {
        return 1.0;
    };
    let radius = radius.abs();
    let falloff = falloff.abs().max(1e-5);
    let d = (point - center).length();
    if d <= radius {
        1.0
    } else if d >= radius + falloff {
        0.0
    } else {
        let t = 1.0 - (d - radius) / falloff;
        t * t * (3.0 - 2.0 * t)
    }
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn hash_lattice(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = seed ^ 0x9e37_79b9;
    h = hash_u32(h ^ (x as u32).wrapping_mul(0x85eb_ca6b));
    h = hash_u32(h ^ (y as u32).wrapping_mul(0xc2b2_ae35));
    h = hash_u32(h ^ (z as u32).wrapping_mul(0x27d4_eb2f));
    (h as f32) * (1.0 / u32::MAX as f32)
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn value_noise(point: Vec3, seed: u32) -> f32 {
    let i = point.floor();
    let f = point - i;
    let ix = i.x as i32;
    let iy = i.y as i32;
    let iz = i.z as i32;
    let ux = fade(f.x);
    let uy = fade(f.y);
    let uz = fade(f.z);
    let n = |dx, dy, dz| hash_lattice(ix + dx, iy + dy, iz + dz, seed);
    let x00 = n(0, 0, 0) + (n(1, 0, 0) - n(0, 0, 0)) * ux;
    let x10 = n(0, 1, 0) + (n(1, 1, 0) - n(0, 1, 0)) * ux;
    let x01 = n(0, 0, 1) + (n(1, 0, 1) - n(0, 0, 1)) * ux;
    let x11 = n(0, 1, 1) + (n(1, 1, 1) - n(0, 1, 1)) * ux;
    let y0 = x00 + (x10 - x00) * uy;
    let y1 = x01 + (x11 - x01) * uy;
    (y0 + (y1 - y0) * uz) * 2.0 - 1.0
}

fn fbm_noise(point: Vec3, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        sum += value_noise(point * freq, seed.wrapping_add(octave * 17)) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 {
        sum / norm
    } else {
        0.0
    }
}

fn ridged_noise(point: Vec3, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for octave in 0..octaves {
        let n = 1.0 - value_noise(point * freq, seed.wrapping_add(octave * 31)).abs();
        sum += n * n * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 {
        (sum / norm) * 2.0 - 1.0
    } else {
        0.0
    }
}

fn voronoi_noise(point: Vec3, seed: u32) -> f32 {
    let cell = point.floor();
    let mut best = f32::INFINITY;
    let ix = cell.x as i32;
    let iy = cell.y as i32;
    let iz = cell.z as i32;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let cx = ix + dx;
                let cy = iy + dy;
                let cz = iz + dz;
                let jitter = Vec3::new(
                    hash_lattice(cx, cy, cz, seed),
                    hash_lattice(cx, cy, cz, seed.wrapping_add(19)),
                    hash_lattice(cx, cy, cz, seed.wrapping_add(47)),
                );
                let feature = Vec3::new(cx as f32, cy as f32, cz as f32) + jitter;
                best = best.min((point - feature).length());
            }
        }
    }
    (best * 2.0 - 1.0).clamp(-1.0, 1.0)
}

fn split_voxel_coord(v: i32) -> (i32, usize) {
    let dim = CHUNK_DIM as i32;
    (v.div_euclid(dim), v.rem_euclid(dim) as usize)
}

fn local_voxel_index(lx: usize, ly: usize, lz: usize) -> usize {
    (lz * CHUNK_DIM + ly) * CHUNK_DIM + lx
}

fn chunk_center_world(coord: [i32; 3], voxel_size: f32) -> Vec3 {
    let half = (CHUNK_DIM as f32 - 1.0) * 0.5;
    Vec3::new(
        (coord[0] * CHUNK_DIM as i32) as f32 + half,
        (coord[1] * CHUNK_DIM as i32) as f32 + half,
        (coord[2] * CHUNK_DIM as i32) as f32 + half,
    ) * voxel_size
}

fn world_bounds_to_chunk_range(min_w: Vec3, max_w: Vec3, voxel_size: f32) -> [[i32; 3]; 2] {
    let dim = CHUNK_DIM as i32;
    let min_v = (min_w / voxel_size).floor();
    let max_v = (max_w / voxel_size).ceil();
    let cmin = [
        (min_v.x as i32).div_euclid(dim),
        (min_v.y as i32).div_euclid(dim),
        (min_v.z as i32).div_euclid(dim),
    ];
    let cmax = [
        (max_v.x as i32).div_euclid(dim),
        (max_v.y as i32).div_euclid(dim),
        (max_v.z as i32).div_euclid(dim),
    ];
    [cmin, cmax]
}

fn emit_quad_triangles(positions: &[Vec3], quad: [u32; 4], indices: &mut Vec<u32>) {
    let [v0, v1, v2, v3] = quad;
    let diag02 = (positions[v0 as usize] - positions[v2 as usize]).length_squared();
    let diag13 = (positions[v1 as usize] - positions[v3 as usize]).length_squared();
    if diag02 <= diag13 {
        indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
    } else {
        indices.extend_from_slice(&[v1, v2, v3, v1, v3, v0]);
    }
}

fn spherical_uv(offset: Vec3) -> [f32; 2] {
    let dir = offset.normalize_or(Vec3::Y);
    let u = 0.5 + dir.z.atan2(dir.x) / TAU;
    let v = 0.5 - dir.y.clamp(-1.0, 1.0).asin() / PI;
    [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)]
}

fn edge_key(a: u32, b: u32) -> (u32, u32) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn push_unique(list: &mut Vec<u32>, value: u32) {
    if !list.contains(&value) {
        list.push(value);
    }
}

pub(crate) fn flatten_faces(faces: &[[u32; 3]]) -> Vec<u32> {
    let mut out = Vec::with_capacity(faces.len() * 3);
    for &[a, b, c] in faces {
        out.push(a);
        out.push(b);
        out.push(c);
    }
    out
}

pub(crate) fn compute_smooth_vertex_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let count = positions.len();
    let mut accum = vec![DVec3::ZERO; count];

    for &[t0, t1, t2] in indices.as_chunks::<3>().0 {
        let i0 = t0 as usize;
        let i1 = t1 as usize;
        let i2 = t2 as usize;
        if i0 >= count || i1 >= count || i2 >= count {
            continue;
        }
        let p0 = positions[i0].as_dvec3();
        let p1 = positions[i1].as_dvec3();
        let p2 = positions[i2].as_dvec3();
        let area_normal = (p1 - p0).cross(p2 - p0);
        accum[i0] += area_normal;
        accum[i1] += area_normal;
        accum[i2] += area_normal;
    }

    accum
        .into_iter()
        .map(|n| {
            let len = n.length();
            if len.is_finite() && len > 0.0 {
                (n / len).as_vec3()
            } else {
                Vec3::Y
            }
        })
        .collect()
}

fn compute_ref_neighbors(vertex_count: usize, faces: &[[u32; 3]]) -> Vec<u32> {
    let mut refs = vec![u32::MAX; vertex_count];
    for &[a, b, c] in faces {
        let pairs = [(a, b), (b, c), (c, a)];
        for (u, v) in pairs {
            if (u as usize) < vertex_count
                && (v as usize) < vertex_count
                && u != v
                && refs[u as usize] == u32::MAX
            {
                refs[u as usize] = v;
            }
        }
    }
    refs
}

fn orthonormal_basis(normal: Vec3) -> (Vec3, Vec3) {
    let n = normal.normalize_or(Vec3::Y);
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = helper.cross(n).normalize_or(Vec3::X);
    let v = n.cross(u).normalize_or(Vec3::Z);
    (u, v)
}

fn compute_tangent_frames(
    positions: &[Vec3],
    faces: &[[u32; 3]],
    ref_neighbors: &[u32],
) -> Vec<(Vec3, Vec3, Vec3)> {
    let flat = flatten_faces(faces);
    let normals = compute_smooth_vertex_normals(positions, &flat);
    positions
        .iter()
        .enumerate()
        .map(|(i, &pos)| {
            let n = normals[i];
            let ref_idx = ref_neighbors.get(i).copied().unwrap_or(u32::MAX);
            if ref_idx != u32::MAX && (ref_idx as usize) < positions.len() {
                let edge = positions[ref_idx as usize] - pos;
                let proj = edge - n * edge.dot(n);
                if proj.length_squared() > 1e-12 {
                    let tu = proj.normalize();
                    let tv = n.cross(tu).normalize_or(Vec3::Z);
                    return (tu, tv, n);
                }
            }
            let (tu, tv) = orthonormal_basis(n);
            (tu, tv, n)
        })
        .collect()
}

fn eval_loop_positions(
    parent_positions: &[Vec3],
    even_stencils: &[EvenStencil],
    odd_stencils: &[OddStencil],
) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(even_stencils.len() + odd_stencils.len());

    // Even vertices (updated parent vertices).
    for stencil in even_stencils {
        let orig = parent_positions[stencil.parent as usize];
        let pos = if stencil.boundary_neighbors.len() == 2 {
            let b0 = parent_positions[stencil.boundary_neighbors[0] as usize];
            let b1 = parent_positions[stencil.boundary_neighbors[1] as usize];
            orig * 0.75 + (b0 + b1) * 0.125
        } else if !stencil.boundary_neighbors.is_empty() || stencil.ring_neighbors.is_empty() {
            orig
        } else {
            let k = stencil.ring_neighbors.len() as f32;
            let beta = if stencil.ring_neighbors.len() == 3 {
                3.0 / 16.0
            } else {
                3.0 / (8.0 * k)
            };
            let mut sum = Vec3::ZERO;
            for &ni in &stencil.ring_neighbors {
                sum += parent_positions[ni as usize];
            }
            orig * (1.0 - k * beta) + sum * beta
        };
        out.push(pos);
    }

    // Odd vertices (edge midpoints).
    for stencil in odd_stencils {
        let p0 = parent_positions[stencil.v0 as usize];
        let p1 = parent_positions[stencil.v1 as usize];
        let pos = match (stencil.opp0, stencil.opp1) {
            (Some(c), Some(d)) => {
                let pc = parent_positions[c as usize];
                let pd = parent_positions[d as usize];
                (p0 + p1) * 0.375 + (pc + pd) * 0.125
            }
            _ => (p0 + p1) * 0.5,
        };
        out.push(pos);
    }

    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn build_creature_field() -> SdfField {
        let mut field = SdfField::new();
        // Torso ellipsoid
        field
            .push_with_material(
                SdfBoolOp::Union,
                SdfPrimitive::Ellipsoid {
                    center: Vec3::new(0.0, 0.0, 0.0),
                    half_axes: Vec3::new(0.7, 0.9, 0.55),
                },
                1,
            )
            // Head smoothly blended onto upper torso
            .push_with_material(
                SdfBoolOp::SmoothUnion { blend: 0.22 },
                SdfPrimitive::Sphere {
                    center: Vec3::new(0.0, 1.05, 0.2),
                    extent: 0.45,
                },
                1,
            )
            // Left and right curved horns merged smoothly into the skull
            .push_with_material(
                SdfBoolOp::SmoothUnion { blend: 0.12 },
                SdfPrimitive::CurvedHorn {
                    base: Vec3::new(-0.28, 1.32, 0.18),
                    mid: Vec3::new(-0.78, 1.78, 0.0),
                    tip: Vec3::new(-0.92, 2.25, -0.35),
                    base_thickness: 0.14,
                    tip_thickness: 0.03,
                },
                2,
            )
            .push_with_material(
                SdfBoolOp::SmoothUnion { blend: 0.12 },
                SdfPrimitive::CurvedHorn {
                    base: Vec3::new(0.28, 1.32, 0.18),
                    mid: Vec3::new(0.78, 1.78, 0.0),
                    tip: Vec3::new(0.92, 2.25, -0.35),
                    base_thickness: 0.14,
                    tip_thickness: 0.03,
                },
                2,
            )
            // Tapered tail limb
            .push_with_material(
                SdfBoolOp::SmoothUnion { blend: 0.18 },
                SdfPrimitive::TaperedLimb {
                    start: Vec3::new(0.0, -0.65, -0.35),
                    end: Vec3::new(0.0, -0.95, -1.55),
                    start_thickness: 0.22,
                    end_thickness: 0.05,
                },
                1,
            );
        field
    }

    fn verify_closed_manifold(mesh: &ExtractedMesh) {
        assert!(mesh.vertex_count() > 0, "mesh must contain vertices");
        assert!(mesh.triangle_count() > 0, "mesh must contain triangles");
        assert!(mesh.indices.len().is_multiple_of(3));

        let mut directed_edges: HashMap<(u32, u32), u32> = HashMap::new();
        let mut degenerate_count = 0usize;

        for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
            assert!(a != b && b != c && c != a, "triangle has repeated vertices");
            let pa = mesh.positions[a as usize];
            let pb = mesh.positions[b as usize];
            let pc = mesh.positions[c as usize];
            if (pb - pa).cross(pc - pa).length_squared() < 1e-12 {
                degenerate_count += 1;
            }
            for &(u, v) in &[(a, b), (b, c), (c, a)] {
                *directed_edges.entry((u, v)).or_insert(0) += 1;
            }
        }

        assert_eq!(degenerate_count, 0, "surface mesh had degenerate triangles");
        for (&(u, v), &count) in &directed_edges {
            assert_eq!(
                count, 1,
                "directed edge ({u}, {v}) occurred {count} times (non-manifold)"
            );
            assert_eq!(
                directed_edges.get(&(v, u)).copied().unwrap_or(0),
                1,
                "boundary hole detected: edge ({u}, {v}) has no matching opposite half-edge"
            );
        }
    }

    fn make_icosahedron_mesh() -> ExtractedMesh {
        let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;
        let positions: Vec<Vec3> = [
            Vec3::new(-1.0, phi, 0.0),
            Vec3::new(1.0, phi, 0.0),
            Vec3::new(-1.0, -phi, 0.0),
            Vec3::new(1.0, -phi, 0.0),
            Vec3::new(0.0, -1.0, phi),
            Vec3::new(0.0, 1.0, phi),
            Vec3::new(0.0, -1.0, -phi),
            Vec3::new(0.0, 1.0, -phi),
            Vec3::new(phi, 0.0, -1.0),
            Vec3::new(phi, 0.0, 1.0),
            Vec3::new(-phi, 0.0, -1.0),
            Vec3::new(-phi, 0.0, 1.0),
        ]
        .into_iter()
        .map(|p| p.normalize())
        .collect();

        let tris: Vec<[u32; 3]> = vec![
            [0, 11, 5],
            [0, 5, 1],
            [0, 1, 7],
            [0, 7, 10],
            [0, 10, 11],
            [1, 5, 9],
            [5, 11, 4],
            [11, 10, 2],
            [10, 7, 6],
            [7, 1, 8],
            [3, 9, 4],
            [3, 4, 2],
            [3, 2, 6],
            [3, 6, 8],
            [3, 8, 9],
            [4, 9, 5],
            [2, 4, 11],
            [6, 2, 10],
            [8, 6, 7],
            [9, 8, 1],
        ];
        let indices = flatten_faces(&tris);
        let normals = compute_smooth_vertex_normals(&positions, &indices);
        ExtractedMesh {
            positions,
            normals,
            indices,
        }
    }

    #[test]
    fn sparse_allocation_creature_only_allocates_narrow_band_chunks() {
        let field = build_creature_field();
        let voxel_size = 0.04;
        let narrow_band_voxels = 2.0;
        let grid = SparseSdfGrid::sample_from_field(&field, voxel_size, narrow_band_voxels);

        let [min_w, max_w] = field.bounding_box().expect("creature has bounds");
        let pad = Vec3::splat(grid.narrow_band() + 2.0 * voxel_size);
        let [cmin, cmax] = world_bounds_to_chunk_range(min_w - pad, max_w + pad, voxel_size);
        let total_bbox_chunks = ((cmax[0] - cmin[0] + 1) as usize)
            * ((cmax[1] - cmin[1] + 1) as usize)
            * ((cmax[2] - cmin[2] + 1) as usize);

        assert!(grid.active_chunk_count() > 0);
        assert!(
            grid.active_chunk_count() * 2 < total_bbox_chunks,
            "expected sparse allocation << full bbox chunks: active={} vs total={}",
            grid.active_chunk_count(),
            total_bbox_chunks
        );
        assert!(
            grid.interior_chunk_count() > 0,
            "creature torso should have deep interior chunks skipped from dense allocation"
        );
        assert!(grid.memory_bytes() >= grid.active_chunk_count() * CHUNK_VOXELS * 4);

        // Creature mesh extraction should be watertight and smooth across blended horn seams.
        let mesh = extract_surface_mesh(&grid, Some(&field));
        verify_closed_manifold(&mesh);
    }

    #[test]
    fn surface_nets_watertight_outward_normals_and_distance_accuracy() {
        // Test both a sphere and a smooth capsule.
        let mut sphere_field = SdfField::new();
        sphere_field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::new(0.15, -0.1, 0.05),
                extent: 0.8,
            },
        );
        let voxel_size = 0.08;
        let sphere_grid = SparseSdfGrid::sample_from_field(&sphere_field, voxel_size, 2.5);
        let sphere_mesh = extract_surface_nets(&sphere_grid, Some(&sphere_field));
        verify_closed_manifold(&sphere_mesh);

        // Every extracted vertex lies within voxel_size of the exact zero isosurface.
        for (&pos, &norm) in sphere_mesh.positions.iter().zip(&sphere_mesh.normals) {
            assert!(pos.is_finite() && norm.is_finite());
            assert!(
                (norm.length() - 1.0).abs() < 1e-4,
                "vertex normal must be unit length"
            );
            let dist = sphere_field.evaluate(pos).abs();
            assert!(
                dist < voxel_size,
                "surface vertex distance {dist} exceeded voxel_size {voxel_size}"
            );
        }

        // Verify triangle geometric normals align outward with analytic vertex normals.
        let mut aligned = 0usize;
        let total = sphere_mesh.triangle_count();
        for &[i0, i1, i2] in sphere_mesh.indices.as_chunks::<3>().0 {
            let p0 = sphere_mesh.positions[i0 as usize];
            let p1 = sphere_mesh.positions[i1 as usize];
            let p2 = sphere_mesh.positions[i2 as usize];
            let geo_n = (p1 - p0).cross(p2 - p0).normalize();
            let avg_v_n = (sphere_mesh.normals[i0 as usize]
                + sphere_mesh.normals[i1 as usize]
                + sphere_mesh.normals[i2 as usize])
                .normalize();
            if geo_n.dot(avg_v_n) > 0.5 {
                aligned += 1;
            }
        }
        assert!(
            aligned * 100 >= total * 95,
            "expected >95% triangles aligned with outward normals, got {aligned}/{total}"
        );

        // Also test a capsule with grid-only trilinear normals (field_for_normals = None).
        let mut cap_field = SdfField::new();
        cap_field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Capsule {
                start: Vec3::new(-0.5, 0.0, 0.0),
                end: Vec3::new(0.5, 0.25, 0.0),
                thickness: 0.35,
            },
        );
        let cap_grid = SparseSdfGrid::sample_from_field(&cap_field, 0.07, 2.5);
        let cap_mesh = extract_surface_mesh(&cap_grid, None);
        verify_closed_manifold(&cap_mesh);
        for &pos in &cap_mesh.positions {
            assert!(cap_field.evaluate(pos).abs() < 0.07);
        }
    }

    #[test]
    fn incremental_smooth_subtract_carves_eye_socket_locally() {
        let mut head_field = SdfField::new();
        head_field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 1.0,
            },
        );

        let voxel_size = 0.07;
        let mut grid = SparseSdfGrid::sample_from_field(&head_field, voxel_size, 2.5);

        // Snapshot a distant back-of-head chunk (`z < 0`) before carving the front eye socket (`z > 0`).
        let distant_coord = grid
            .active_chunk_coords()
            .into_iter()
            .find(|&c| c[2] <= -2)
            .expect("head grid should have distant back-of-head chunks");
        let before_distant = grid
            .chunk_snapshot(distant_coord)
            .expect("distant chunk exists");

        // Probe point right where the eye socket will be carved (initially inside head: d < 0).
        let socket_center = Vec3::new(0.32, 0.18, 0.92);
        let probe = Vec3::new(0.32, 0.18, 0.85);
        assert!(
            grid.sample_trilinear(probe) < 0.0,
            "probe must start inside the solid head"
        );

        let eye_socket = SdfPrimitive::Sphere {
            center: socket_center,
            extent: 0.24,
        };
        grid.stamp_field(SdfBoolOp::SmoothSubtract { blend: 0.06 }, &eye_socket);

        // Distant chunk must remain bit-for-bit untouched (localized stamp).
        let after_distant = grid
            .chunk_snapshot(distant_coord)
            .expect("distant chunk still exists");
        assert_eq!(
            before_distant, after_distant,
            "distant chunk must not be modified by localized stamp_field"
        );

        // Eye socket probe is now carved out into exterior air (d > 0).
        assert!(
            grid.sample_trilinear(probe) > 0.05,
            "eye socket cavity should be carved outside (got {})",
            grid.sample_trilinear(probe)
        );

        // Smooth narrow-band clay pass keeps the carved surface watertight.
        grid.smooth_narrow_band(1, 0.25);
        let carved_mesh = extract_surface_mesh(&grid, None);
        verify_closed_manifold(&carved_mesh);
    }

    #[test]
    fn extracted_mesh_to_sculpt_parts_preserves_counts_and_valid_indices() {
        let mut field = SdfField::new();
        field
            .push(
                SdfBoolOp::Union,
                SdfPrimitive::RoundedBox {
                    center: Vec3::ZERO,
                    half_extents: Vec3::new(0.6, 0.5, 0.4),
                    rounding: 0.15,
                },
            )
            .push(
                SdfBoolOp::SmoothUnion { blend: 0.1 },
                SdfPrimitive::Torus {
                    center: Vec3::new(0.0, 0.55, 0.0),
                    axis: Vec3::Z,
                    major_extent: 0.35,
                    minor_thickness: 0.1,
                },
            );

        let grid = SparseSdfGrid::sample_from_field(&field, 0.08, 2.5);
        let mesh = extract_surface_mesh(&grid, Some(&field));
        let (verts, faces) = mesh.to_sculpt_parts();

        assert_eq!(verts.len(), mesh.vertex_count());
        assert_eq!(faces.len(), mesh.triangle_count());
        for v in &verts {
            assert!(v.position.is_finite());
            assert!((v.normal.length() - 1.0).abs() < 1e-4);
            assert!((0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1]));
            assert_eq!(v.mask, 0.0);
        }
        for face in &faces {
            assert_eq!(face.len(), 3);
            for &idx in face {
                assert!((idx as usize) < verts.len());
            }
        }

        let sculpt = mesh.to_sculpt_mesh();
        assert_eq!(sculpt.vertex_count(), mesh.vertex_count());
        assert_eq!(sculpt.face_count(), mesh.triangle_count());
    }

    #[test]
    fn multires_coarse_edit_preserves_fine_tangent_space_details() {
        let base = make_icosahedron_mesh();
        let mut sculpt = MultiresSculpt::from_extracted_mesh(&base);
        let lvl1 = sculpt.add_subdivision_level();
        let lvl2 = sculpt.add_subdivision_level();
        assert_eq!(lvl1, 1);
        assert_eq!(lvl2, 2);
        assert_eq!(sculpt.level_count(), 3);
        assert_eq!(
            sculpt.level(2).unwrap().triangle_count(),
            base.triangle_count() * 16
        );

        // Stamp a fine detail bump at level 2 near the +Y pole.
        let pole = Vec3::new(0.0, 1.0, 0.0);
        sculpt.apply_alpha_stamp(2, pole, 0.55, 0.12, &MultiresAlpha::SmoothDome);

        let heights_before = sculpt.bake_displacement_heights(2);
        let (peak_idx, &peak_height_before) = heights_before
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .expect("non-empty displacement heights");
        assert!(
            peak_height_before > 0.05,
            "fine stamp should raise normal displacement height (got {peak_height_before})"
        );
        let fine_pos_before = sculpt.level(2).unwrap().positions[peak_idx];

        // Perform a significant coarse silhouette edit on base cage vertices near +Y.
        sculpt.deform_base_vertex(0, Vec3::new(0.0, 0.12, 0.0));
        sculpt.deform_base_vertex(1, Vec3::new(0.0, 0.12, 0.0));
        sculpt.apply_coarse_brush(pole, 1.1, Vec3::new(0.25, 0.45, 0.0));
        sculpt.reconstruct_fine();

        let heights_after = sculpt.bake_displacement_heights(2);
        let peak_height_after = heights_after[peak_idx];
        let fine_pos_after = sculpt.level(2).unwrap().positions[peak_idx];

        // Fine vertex must have moved substantially along with the coarse deformation...
        assert!(
            fine_pos_after.y > fine_pos_before.y + 0.15,
            "coarse edit must propagate upward to fine level: before={} after={}",
            fine_pos_before.y,
            fine_pos_after.y
        );
        // ...while retaining its tangent-space stamped detail height without flattening!
        assert!(
            (peak_height_after - peak_height_before).abs() < 0.02,
            "fine detail height should survive coarse edit without flattening: before={peak_height_before} after={peak_height_after}"
        );

        // Exported fine mesh must remain watertight with valid unit normals.
        let fine_mesh = sculpt.active_mesh(2);
        verify_closed_manifold(&fine_mesh);
        assert!(fine_mesh.bounds().is_some());
    }

    #[test]
    fn serde_roundtrip_and_procedural_alphas_work_cleanly() {
        let field = build_creature_field();
        let json = serde_json::to_string(&field).expect("serialize SdfField");
        let restored: SdfField = serde_json::from_str(&json).expect("deserialize SdfField");
        assert_eq!(field, restored);
        assert_eq!(restored.evaluate_material(Vec3::new(0.0, 0.0, 0.0)), 1);

        let alphas = [
            MultiresAlpha::SmoothDome,
            MultiresAlpha::SharpCrease,
            MultiresAlpha::Ridges {
                frequency: 4.0,
                angle_radians: 0.5,
            },
            MultiresAlpha::Scales { frequency: 3.0 },
            MultiresAlpha::Pores { frequency: 4.0 },
        ];
        for alpha in &alphas {
            assert_eq!(alpha.sample(1.1, 0.0), 0.0, "outside unit disk must be 0");
            assert!(alpha.sample(0.15, 0.15).is_finite());
        }
    }

    #[test]
    fn anatomical_primitives_are_negative_inside_and_positive_outside() {
        let primitives = [
            SdfPrimitive::SplineTube {
                points: vec![
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(0.2, 0.4, 0.0),
                    Vec3::new(0.0, 0.8, 0.1),
                ],
                radii: vec![0.12, 0.08, 0.03],
            },
            SdfPrimitive::Muscle {
                origin: Vec3::new(0.0, 0.0, 0.0),
                insertion: Vec3::new(0.0, 0.8, 0.0),
                origin_radius: 0.06,
                insertion_radius: 0.04,
                belly_radius: 0.14,
            },
            SdfPrimitive::LongBone {
                start: Vec3::new(0.0, 0.0, 0.0),
                end: Vec3::new(0.0, 0.7, 0.0),
                shaft_radius: 0.04,
                condyle_radius: 0.08,
            },
            SdfPrimitive::Rib {
                center: Vec3::ZERO,
                axis: Vec3::Y,
                radius: 0.35,
                thickness: 0.04,
                arc_radians: PI,
                start_radians: 0.0,
            },
            SdfPrimitive::Skull {
                center: Vec3::ZERO,
                half_extents: Vec3::new(0.18, 0.22, 0.20),
            },
            SdfPrimitive::SpiralHorn {
                base: Vec3::ZERO,
                tip: Vec3::new(0.0, 0.7, 0.0),
                helix_radius: 0.08,
                turns: 1.25,
                base_thickness: 0.07,
                tip_thickness: 0.02,
            },
        ];
        for primitive in primitives {
            let inside = match &primitive {
                SdfPrimitive::Rib { radius, .. } => Vec3::new(*radius, 0.0, 0.0),
                SdfPrimitive::SplineTube { points, .. } => points[1],
                SdfPrimitive::Muscle {
                    origin, insertion, ..
                } => (*origin + *insertion) * 0.5,
                SdfPrimitive::LongBone { start, end, .. } => (*start + *end) * 0.5,
                SdfPrimitive::Skull {
                    center,
                    half_extents,
                } => *center + Vec3::new(0.0, half_extents.y * 0.12, -half_extents.z * 0.04),
                SdfPrimitive::SpiralHorn { base, .. } => *base,
                _ => Vec3::ZERO,
            };
            assert!(
                primitive.evaluate(inside) < 0.0,
                "expected interior sample for {primitive:?}, got {}",
                primitive.evaluate(inside)
            );
            assert!(
                primitive.evaluate(Vec3::new(4.0, 4.0, 4.0)) > 0.0,
                "expected exterior sample for {primitive:?}"
            );
            if let SdfPrimitive::Skull {
                center,
                half_extents,
            } = &primitive
            {
                let socket = *center
                    + Vec3::new(
                        half_extents.x * 0.38,
                        half_extents.y * 0.06,
                        half_extents.z * 0.78,
                    );
                assert!(
                    primitive.evaluate(socket) > 0.0,
                    "skull eye socket should carve a cavity"
                );
            }
            let [min_p, max_p] = primitive.bounding_box();
            assert!(min_p.cmple(max_p).all());
        }
    }

    #[test]
    fn muscle_belly_is_thicker_than_a_linear_taper() {
        let muscle = SdfPrimitive::Muscle {
            origin: Vec3::ZERO,
            insertion: Vec3::new(0.0, 1.0, 0.0),
            origin_radius: 0.05,
            insertion_radius: 0.04,
            belly_radius: 0.16,
        };
        let mid_side = Vec3::new(0.12, 0.5, 0.0);
        assert!(muscle.evaluate(mid_side) < 0.0);
        let taper = SdfPrimitive::TaperedLimb {
            start: Vec3::ZERO,
            end: Vec3::new(0.0, 1.0, 0.0),
            start_thickness: 0.05,
            end_thickness: 0.04,
        };
        assert!(taper.evaluate(mid_side) > 0.0);
    }

    #[test]
    fn identity_transform_and_no_mirror_preserve_existing_evaluation() {
        let primitive = SdfPrimitive::Sphere {
            center: Vec3::new(0.1, -0.2, 0.05),
            extent: 0.4,
        };
        let mut plain = SdfField::new();
        plain.push(SdfBoolOp::Union, primitive.clone());
        let mut explicit = SdfField::new();
        explicit.push_node(SdfNode {
            op: SdfBoolOp::Union,
            primitive,
            material_id: 0,
            transform: SdfTransform::identity(),
            mirror: SdfMirror::None,
        });
        for point in [
            Vec3::ZERO,
            Vec3::new(0.1, -0.2, 0.05),
            Vec3::new(0.6, 0.0, 0.0),
        ] {
            assert_eq!(plain.evaluate(point), explicit.evaluate(point));
        }
    }

    #[test]
    fn optional_mirror_unions_a_reflected_copy() {
        let mut field = SdfField::new();
        field.push_node(SdfNode {
            op: SdfBoolOp::Union,
            primitive: SdfPrimitive::Sphere {
                center: Vec3::new(0.4, 0.0, 0.0),
                extent: 0.15,
            },
            material_id: 0,
            transform: SdfTransform::identity(),
            mirror: SdfMirror::X,
        });
        assert!(field.evaluate(Vec3::new(0.4, 0.0, 0.0)) < 0.0);
        assert!(field.evaluate(Vec3::new(-0.4, 0.0, 0.0)) < 0.0);
        assert!(field.evaluate(Vec3::ZERO) > 0.0);
    }

    #[test]
    fn node_rotation_moves_an_axis_aligned_box() {
        let mut field = SdfField::new();
        field.push_node(SdfNode {
            op: SdfBoolOp::Union,
            primitive: SdfPrimitive::RoundedBox {
                center: Vec3::ZERO,
                half_extents: Vec3::new(0.4, 0.1, 0.1),
                rounding: 0.02,
            },
            material_id: 0,
            transform: SdfTransform {
                pivot: Vec3::ZERO,
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                scale: Vec3::ONE,
            },
            mirror: SdfMirror::None,
        });
        assert!(field.evaluate(Vec3::new(0.0, 0.3, 0.0)) < 0.0);
        assert!(field.evaluate(Vec3::new(0.3, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn displacement_and_mask_change_the_surface_locally() {
        let mut field = SdfField::new();
        field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 0.5,
            },
        );
        let before = field.evaluate(Vec3::new(0.5, 0.0, 0.0));
        field.push_displacement(SdfDisplacement {
            kind: SdfNoiseKind::Fbm,
            amplitude: 0.08,
            frequency: 3.0,
            octaves: 3,
            seed: 7,
            mask_center: Some(Vec3::new(0.5, 0.0, 0.0)),
            mask_radius: 0.2,
            mask_falloff: 0.1,
        });
        let after_masked = field.evaluate(Vec3::new(0.5, 0.0, 0.0));
        let far = Vec3::new(-0.5, 0.0, 0.0);
        let after_far = field.evaluate(far);
        assert_ne!(before, after_masked);
        assert!(
            (after_far - field.nodes[0].evaluate_primitive(far)).abs() < 1e-4,
            "mask falloff should leave the opposite pole undisplaced"
        );

        let json = serde_json::to_string(&field).expect("serialize displaced field");
        let restored: SdfField = serde_json::from_str(&json).expect("deserialize displaced field");
        assert_eq!(field, restored);
    }
}
