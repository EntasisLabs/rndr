//! Weighted 2D triangle-mesh skinning, ink-outline deformation, and squash-and-stretch lattice cages.
//!
//! This module provides anime-ready 2D linear-blend skinning ([`DeformMesh`]),
//! smooth free-form lattice deformation ([`Lattice2d`]) with sakuga squash-and-stretch,
//! shear-smear, and radial bulge presets, and a cel renderer ([`MeshCel`]) that draws
//! per-vertex colored triangle meshes topped with deformed vector ink outlines via
//! [`Canvas::triangles`] and [`Canvas::stroke`].

use rndr_core::{Color, Rect};
use rndr_paint::{Affine, Canvas, Path};
use serde::{Deserialize, Serialize};

use crate::cel::InkOutline;
use crate::math::{clamp01, lerp, lerp_color, scale_alpha, Vec2};
use crate::skeleton::{BoneId, BoneWorld, Skeleton2d};

/// Single bone influence binding a [`SkinVertex`] to a [`BoneId`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoneWeight {
    /// Bone influencing the vertex.
    pub bone: BoneId,
    /// Non-negative normalized influence weight.
    pub weight: f32,
}

impl BoneWeight {
    /// Inactive zero-weight slot.
    pub const ZERO: Self = Self {
        bone: BoneId(0),
        weight: 0.0,
    };

    /// Construct a new bone weight entry.
    #[inline]
    pub const fn new(bone: BoneId, weight: f32) -> Self {
        Self { bone, weight }
    }
}

/// One bind-pose vertex of a [`DeformMesh`] carrying up to four normalized bone influences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinVertex {
    /// Vertex position in skeleton/stage bind (rest) space.
    pub rest_pos: Vec2,
    /// Per-vertex cel shading color (sRGB with straight alpha).
    pub color: Color,
    /// Up to four bone skinning influences (normalized to sum to `1.0` when active).
    pub weights: [BoneWeight; 4],
}

impl SkinVertex {
    /// Construct a vertex rigidly bound with weight `1.0` to a single `bone`.
    #[inline]
    pub const fn rigid(rest_pos: Vec2, color: Color, bone: BoneId) -> Self {
        Self {
            rest_pos,
            color,
            weights: [
                BoneWeight::new(bone, 1.0),
                BoneWeight::ZERO,
                BoneWeight::ZERO,
                BoneWeight::ZERO,
            ],
        }
    }

    /// Construct a vertex with up to four bone influences.
    ///
    /// Duplicate bone entries are merged, non-positive or non-finite weights are
    /// discarded, the four strongest influences are kept, and their weights are
    /// normalized to sum to `1.0`.
    pub fn weighted(rest_pos: Vec2, color: Color, weights: &[BoneWeight]) -> Self {
        let mut merged: Vec<BoneWeight> = Vec::with_capacity(weights.len());
        for &bw in weights {
            if !bw.weight.is_finite() || bw.weight <= 0.0 {
                continue;
            }
            if let Some(existing) = merged.iter_mut().find(|e| e.bone == bw.bone) {
                existing.weight += bw.weight;
            } else {
                merged.push(bw);
            }
        }

        merged.sort_by(|a, b| {
            b.weight
                .total_cmp(&a.weight)
                .then_with(|| a.bone.cmp(&b.bone))
        });
        merged.truncate(4);

        let total: f32 = merged.iter().map(|bw| bw.weight).sum();
        let mut normalized = [BoneWeight::ZERO; 4];
        if total.is_finite() && total > 0.0 {
            let inv = 1.0 / total;
            for (slot, bw) in normalized.iter_mut().zip(merged.iter()) {
                *slot = BoneWeight::new(bw.bone, bw.weight * inv);
            }
        }

        Self {
            rest_pos,
            color,
            weights: normalized,
        }
    }
}

/// Ordered vertex-index chain that deforms together with a [`DeformMesh`] so
/// cel-shaded cloaks, limbs, and scarves keep crisp anime ink outlines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineLoop {
    /// Ordered vertex indices into [`DeformMesh::vertices`].
    pub indices: Vec<usize>,
    /// Whether the contour closes from its final vertex back to its first.
    pub closed: bool,
}

impl OutlineLoop {
    /// Construct a closed perimeter ink loop.
    pub fn closed(indices: Vec<usize>) -> Self {
        Self {
            indices,
            closed: true,
        }
    }

    /// Construct an open ink contour chain.
    pub fn open(indices: Vec<usize>) -> Self {
        Self {
            indices,
            closed: false,
        }
    }
}

/// Weighted 2D triangle mesh with synchronized ink outline loops.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeformMesh {
    /// Bind-pose skinned vertices.
    pub vertices: Vec<SkinVertex>,
    /// Triangle index triplets referencing [`Self::vertices`].
    pub indices: Vec<u32>,
    /// Vector ink contours anchored to [`Self::vertices`].
    pub outline_loops: Vec<OutlineLoop>,
}

impl DeformMesh {
    /// Construct an empty mesh.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a smooth bone-weighted ribbon strip along a bone `chain` (for scarves,
    /// capes, sleeves, or flowing hair), complete with automatic cross-joint skin
    /// weights and a closed perimeter [`OutlineLoop`].
    ///
    /// `half_widths` and `colors` are sampled smoothly from `0.0` (chain root) to
    /// `1.0` (chain tip). Empty slices fall back to `8.0` half-width and [`Color::WHITE`].
    pub fn ribbon_strip(
        chain: &[BoneId],
        skeleton: &Skeleton2d,
        half_widths: &[f32],
        colors: &[Color],
        subdivisions_per_bone: u32,
    ) -> Self {
        if chain.is_empty() {
            return Self::default();
        }
        let rest_world = skeleton.evaluate_rest_world();
        let valid_chain: Vec<BoneId> = chain
            .iter()
            .copied()
            .filter(|id| id.0 < rest_world.len())
            .collect();
        if valid_chain.is_empty() {
            return Self::default();
        }

        let bone_count = valid_chain.len();
        let subdivs = subdivisions_per_bone.max(1) as usize;
        let total_segments = bone_count * subdivs;
        let total_slices = total_segments + 1;

        let mut centers = Vec::with_capacity(total_slices);
        let mut slice_bones = Vec::with_capacity(total_slices);
        for s in 0..total_slices {
            let (seg, local_t) = if s == total_segments {
                (bone_count - 1, 1.0)
            } else {
                (s / subdivs, (s % subdivs) as f32 / subdivs as f32)
            };
            let bone_id = valid_chain[seg];
            let bw = rest_world[bone_id.0];
            centers.push(bw.origin.lerp(bw.tip, local_t));
            slice_bones.push(bone_id);
        }

        let mut vertices = Vec::with_capacity(total_slices * 2);
        for s in 0..total_slices {
            let u = s as f32 / total_segments as f32;
            let raw_tangent = if total_slices == 1 {
                Vec2::from_angle(rest_world[slice_bones[s].0].world_rotation)
            } else if s == 0 {
                centers[1] - centers[0]
            } else if s + 1 == total_slices {
                centers[s] - centers[s - 1]
            } else {
                centers[s + 1] - centers[s - 1]
            };

            let tangent = if raw_tangent.length_squared() > 1.0e-10 {
                raw_tangent.normalize_or_zero()
            } else {
                let fallback = Vec2::from_angle(rest_world[slice_bones[s].0].world_rotation);
                if fallback.length_squared() > 1.0e-10 {
                    fallback.normalize_or_zero()
                } else {
                    Vec2::new(1.0, 0.0)
                }
            };
            let normal = tangent.perp();

            let half_w = sample_f32_ramp(half_widths, u, 8.0);
            let color = sample_color_ramp(colors, u, Color::WHITE);
            let weights = ribbon_slice_weights(&valid_chain, s as f32 / subdivs as f32);

            let left_pos = centers[s] - normal * half_w;
            let right_pos = centers[s] + normal * half_w;
            vertices.push(SkinVertex::weighted(left_pos, color, &weights));
            vertices.push(SkinVertex::weighted(right_pos, color, &weights));
        }

        let mut indices = Vec::with_capacity(total_segments * 6);
        for s in 0..total_segments {
            let l0 = (2 * s) as u32;
            let r0 = l0 + 1;
            let l1 = (2 * (s + 1)) as u32;
            let r1 = l1 + 1;
            indices.extend_from_slice(&[l0, r0, r1, l0, r1, l1]);
        }

        let mut perimeter = Vec::with_capacity(total_slices * 2);
        for s in 0..total_slices {
            perimeter.push(2 * s);
        }
        for s in (0..total_slices).rev() {
            perimeter.push(2 * s + 1);
        }

        Self {
            vertices,
            indices,
            outline_loops: vec![OutlineLoop::closed(perimeter)],
        }
    }

    /// Build a subdivided rectangular mesh rigidly bound to `bone`, ideal for
    /// [`Lattice2d`] squash-and-stretch, cloth sway, or torso deformation.
    ///
    /// Includes a closed clockwise perimeter [`OutlineLoop`]. Returns an empty mesh
    /// if `rect` is non-finite or has non-positive width or height.
    pub fn quad_grid(rect: Rect, cols: u32, rows: u32, color: Color, bone: BoneId) -> Self {
        if !is_finite_rect(rect) || rect.w <= 0.0 || rect.h <= 0.0 {
            return Self::default();
        }
        let cols = cols.max(1) as usize;
        let rows = rows.max(1) as usize;
        let stride = cols + 1;

        let mut vertices = Vec::with_capacity(stride * (rows + 1));
        for r in 0..=rows {
            let v = r as f32 / rows as f32;
            let y = rect.y + rect.h * v;
            for c in 0..=cols {
                let u = c as f32 / cols as f32;
                let x = rect.x + rect.w * u;
                vertices.push(SkinVertex::rigid(Vec2::new(x, y), color, bone));
            }
        }

        let mut indices = Vec::with_capacity(cols * rows * 6);
        for r in 0..rows {
            for c in 0..cols {
                let i00 = (r * stride + c) as u32;
                let i10 = i00 + 1;
                let i01 = ((r + 1) * stride + c) as u32;
                let i11 = i01 + 1;
                indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
            }
        }

        let mut perimeter = Vec::with_capacity(2 * (cols + rows));
        for c in 0..=cols {
            perimeter.push(c);
        }
        for r in 1..=rows {
            perimeter.push(r * stride + cols);
        }
        for c in (0..cols).rev() {
            perimeter.push(rows * stride + c);
        }
        for r in (1..rows).rev() {
            perimeter.push(r * stride);
        }

        Self {
            vertices,
            indices,
            outline_loops: vec![OutlineLoop::closed(perimeter)],
        }
    }

    /// Evaluate 2D linear-blend skinning for every vertex in [`Self::vertices`].
    ///
    /// For each bone `b`, computes `skin_matrix[b] = rest_world[b].inverse_affine() -> pose_world[b].affine`
    /// and blends `sum_k weight_k * M_k(rest_pos)`. When `pose_world` equals `rest_world`,
    /// every vertex reproduces its exact `rest_pos`.
    pub fn skin(&self, rest_world: &[BoneWorld], pose_world: &[BoneWorld]) -> Vec<Vec2> {
        let bone_count = rest_world.len().min(pose_world.len());
        let mut skin_matrices = Vec::with_capacity(bone_count);
        for (rest, pose) in rest_world.iter().zip(pose_world.iter()) {
            let mat = if rest.affine == pose.affine {
                Affine::IDENTITY
            } else if let Some(inv_rest) = rest.inverse_affine() {
                inv_rest.then(pose.affine)
            } else {
                Affine::IDENTITY
            };
            skin_matrices.push(mat);
        }

        let mut out = Vec::with_capacity(self.vertices.len());
        for vertex in &self.vertices {
            let mut acc = Vec2::ZERO;
            let mut weight_sum = 0.0_f32;
            for bw in vertex.weights {
                if !bw.weight.is_finite() || bw.weight <= 0.0 {
                    continue;
                }
                let mat = skin_matrices
                    .get(bw.bone.0)
                    .copied()
                    .unwrap_or(Affine::IDENTITY);
                let moved = Vec2::from_array(mat.transform_point(vertex.rest_pos.to_array()));
                acc += moved * bw.weight;
                weight_sum += bw.weight;
            }
            if weight_sum.is_finite() && weight_sum > 1.0e-6 {
                out.push(acc * (1.0 / weight_sum));
            } else {
                out.push(vertex.rest_pos);
            }
        }
        out
    }
}

/// 2D Free-Form Deformation (FFD) lattice control cage over a reference rectangle.
///
/// Evaluated via tensor-product Catmull-Rom bicubic interpolation with `C1`-continuous
/// linear extrapolation outside [`Self::bounds`], ensuring exact identity on undeformed
/// grids and smooth sakuga deformation even for points extending past the cage.
#[derive(Clone, Debug, PartialEq)]
pub struct Lattice2d {
    bounds: Rect,
    cols: usize,
    rows: usize,
    points: Vec<Vec2>,
}

impl Lattice2d {
    /// Construct an identity `cols × rows` lattice grid over `bounds`.
    ///
    /// Grid dimensions are clamped to at least `2 × 2`.
    pub fn new(bounds: Rect, cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        let bounds = sanitize_rect(bounds);
        let mut points = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            let v = r as f32 / (rows - 1) as f32;
            let y = bounds.y + bounds.h * v;
            for c in 0..cols {
                let u = c as f32 / (cols - 1) as f32;
                let x = bounds.x + bounds.w * u;
                points.push(Vec2::new(x, y));
            }
        }
        Self {
            bounds,
            cols,
            rows,
            points,
        }
    }

    /// Sakuga volume/area-preserving squash-and-stretch preset anchored at `pivot_norm`.
    ///
    /// `stretch_y` scales vertical extent (clamped to `0.25..=4.0`), while horizontal
    /// scale is set to `1.0 / stretch_y` so total 2D area is preserved. For example,
    /// `pivot_norm = Vec2::new(0.5, 1.0)` anchors a character's feet during crouch or
    /// leap anticipation.
    pub fn squash_stretch(bounds: Rect, pivot_norm: Vec2, stretch_y: f32) -> Self {
        let mut lattice = Self::new(bounds, 3, 3);
        let scale_y = if stretch_y.is_finite() {
            stretch_y.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let scale_x = 1.0 / scale_y;
        let px = if pivot_norm.x.is_finite() {
            pivot_norm.x
        } else {
            0.5
        };
        let py = if pivot_norm.y.is_finite() {
            pivot_norm.y
        } else {
            0.5
        };
        let pivot = Vec2::new(
            lattice.bounds.x + lattice.bounds.w * px,
            lattice.bounds.y + lattice.bounds.h * py,
        );

        for pt in &mut lattice.points {
            let rel = *pt - pivot;
            *pt = Vec2::new(pivot.x + rel.x * scale_x, pivot.y + rel.y * scale_y);
        }
        lattice
    }

    /// Sakuga horizontal dash lean / motion smear distortion anchored along `anchor_y_norm`.
    ///
    /// Positive `shear_x` tilts points above `anchor_y_norm` toward `+X` (e.g. leaning
    /// forward during a rightward dash when `anchor_y_norm = 1.0` anchors the feet).
    pub fn shear_smear(bounds: Rect, shear_x: f32, anchor_y_norm: f32) -> Self {
        let mut lattice = Self::new(bounds, 3, 3);
        let shear = if shear_x.is_finite() { shear_x } else { 0.0 };
        let anchor_v = if anchor_y_norm.is_finite() {
            anchor_y_norm
        } else {
            1.0
        };
        let anchor_y = lattice.bounds.y + lattice.bounds.h * anchor_v;

        for pt in &mut lattice.points {
            pt.x += (anchor_y - pt.y) * shear;
        }
        lattice
    }

    /// Radial punch / impact / breathing bulge centered at `center_norm` within `radius_norm`.
    ///
    /// Positive `strength` pushes interior cage points radially outward; negative
    /// `strength` pinches inward. Control points outside `radius_norm` remain fixed.
    pub fn bulge(bounds: Rect, center_norm: Vec2, radius_norm: f32, strength: f32) -> Self {
        let mut lattice = Self::new(bounds, 5, 5);
        let cx = if center_norm.x.is_finite() {
            center_norm.x
        } else {
            0.5
        };
        let cy = if center_norm.y.is_finite() {
            center_norm.y
        } else {
            0.5
        };
        let radius = if radius_norm.is_finite() && radius_norm > 1.0e-4 {
            radius_norm
        } else {
            0.5
        };
        let strength = if strength.is_finite() {
            strength.clamp(-0.95, 4.0)
        } else {
            0.0
        };

        let cols = lattice.cols;
        let rows = lattice.rows;
        for r in 0..rows {
            let v = r as f32 / (rows - 1) as f32;
            for c in 0..cols {
                let u = c as f32 / (cols - 1) as f32;
                let delta_uv = Vec2::new(u - cx, v - cy);
                let dist = delta_uv.length();
                if dist > 1.0e-5 && dist < radius {
                    let norm_r = dist / radius;
                    let falloff = (1.0 - norm_r * norm_r) * (1.0 - norm_r * norm_r);
                    let offset =
                        Vec2::new(delta_uv.x * lattice.bounds.w, delta_uv.y * lattice.bounds.h)
                            * (strength * falloff);
                    lattice.points[r * cols + c] += offset;
                }
            }
        }
        lattice
    }

    /// Number of control-point columns in this lattice (at least `2`).
    #[inline]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Number of control-point rows in this lattice (at least `2`).
    #[inline]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Reference bounding rectangle over which normalized `(u, v)` coordinates are mapped.
    #[inline]
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Read-only view of all row-major control points (`rows * cols` entries).
    #[inline]
    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    /// Read the control point at `(col, row)`, or `None` if out of bounds.
    #[inline]
    pub fn control_point(&self, col: usize, row: usize) -> Option<Vec2> {
        if col < self.cols && row < self.rows {
            self.points.get(row * self.cols + col).copied()
        } else {
            None
        }
    }

    /// Replace the control point at `(col, row)`, returning `true` if updated.
    ///
    /// Non-finite coordinates or out-of-bounds indices are ignored and return `false`.
    #[inline]
    pub fn set_control_point(&mut self, col: usize, row: usize, pos: Vec2) -> bool {
        if col < self.cols && row < self.rows && is_finite_vec2(pos) {
            self.points[row * self.cols + col] = pos;
            true
        } else {
            false
        }
    }

    /// Offset the control point at `(col, row)` by `delta`, returning `true` if updated.
    ///
    /// Non-finite deltas or out-of-bounds indices are ignored and return `false`.
    #[inline]
    pub fn offset_control_point(&mut self, col: usize, row: usize, delta: Vec2) -> bool {
        if col < self.cols && row < self.rows && is_finite_vec2(delta) {
            self.points[row * self.cols + col] += delta;
            true
        } else {
            false
        }
    }

    /// Deform a single 2D point `p` smoothly through this lattice cage.
    ///
    /// Points outside [`Self::bounds`] extrapolate linearly along the boundary tangent
    /// rather than clamping or snapping.
    pub fn deform_point(&self, p: Vec2) -> Vec2 {
        if !is_finite_vec2(p)
            || !is_finite_rect(self.bounds)
            || self.bounds.w.abs() <= 1.0e-6
            || self.bounds.h.abs() <= 1.0e-6
        {
            return p;
        }
        let u = (p.x - self.bounds.x) / self.bounds.w;
        let v = (p.y - self.bounds.y) / self.bounds.h;
        self.eval_uv(u, v)
    }

    /// Deform a slice of points through this lattice cage.
    pub fn deform_points(&self, pts: &[Vec2]) -> Vec<Vec2> {
        pts.iter().map(|&p| self.deform_point(p)).collect()
    }

    /// Interpolate smoothly between `self` and `other` at parameter `t`.
    ///
    /// When both lattices share identical dimensions, control points and bounds blend
    /// element-wise. When dimensions differ, `other` is smoothly resampled onto `self`'s
    /// grid before blending.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let t = if t.is_finite() { t } else { 0.0 };
        let bounds = Rect {
            x: lerp(self.bounds.x, other.bounds.x, t),
            y: lerp(self.bounds.y, other.bounds.y, t),
            w: lerp(self.bounds.w, other.bounds.w, t),
            h: lerp(self.bounds.h, other.bounds.h, t),
        };

        if self.cols == other.cols && self.rows == other.rows {
            let points = self
                .points
                .iter()
                .zip(other.points.iter())
                .map(|(&a, &b)| a.lerp(b, t))
                .collect();
            Self {
                bounds,
                cols: self.cols,
                rows: self.rows,
                points,
            }
        } else {
            let mut points = Vec::with_capacity(self.cols * self.rows);
            for r in 0..self.rows {
                let v = r as f32 / (self.rows - 1) as f32;
                for c in 0..self.cols {
                    let u = c as f32 / (self.cols - 1) as f32;
                    let a = self.points[r * self.cols + c];
                    let b = other.eval_uv(u, v);
                    points.push(a.lerp(b, t));
                }
            }
            Self {
                bounds,
                cols: self.cols,
                rows: self.rows,
                points,
            }
        }
    }

    fn eval_uv(&self, u: f32, v: f32) -> Vec2 {
        let eval_row = |row: usize| -> Vec2 {
            let start = row * self.cols;
            eval_catmull_rom_slice(&self.points[start..start + self.cols], u)
        };

        let n = self.rows;
        let max_seg = (n - 1) as f32;
        let s = v * max_seg;
        if s <= 0.0 {
            let r0 = eval_row(0);
            let r1 = eval_row(1);
            return r0 + (r1 - r0) * s;
        }
        if s >= max_seg {
            let r_prev = eval_row(n - 2);
            let r_last = eval_row(n - 1);
            return r_last + (r_last - r_prev) * (s - max_seg);
        }

        let seg = (s.floor() as usize).min(n - 2);
        let t = s - seg as f32;
        let r1 = eval_row(seg);
        let r2 = eval_row(seg + 1);
        let r0 = if seg == 0 {
            r1 * 2.0 - r2
        } else {
            eval_row(seg - 1)
        };
        let r3 = if seg + 2 >= n {
            r2 * 2.0 - r1
        } else {
            eval_row(seg + 2)
        };
        catmull_rom_cubic(r0, r1, r2, r3, t)
    }
}

/// Skinned and lattice-deformable anime cel mesh renderer pairing a [`DeformMesh`]
/// with an optional crisp [`InkOutline`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCel {
    /// Skinned triangle mesh and synchronized outline loops.
    pub mesh: DeformMesh,
    /// Optional vector ink outline stroked on top of every [`OutlineLoop`].
    pub outline: Option<InkOutline>,
    /// Base cel opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Painter depth ordering hint (lower values paint behind higher values).
    pub z_order: i32,
}

impl Default for MeshCel {
    fn default() -> Self {
        Self {
            mesh: DeformMesh::default(),
            outline: None,
            opacity: 1.0,
            z_order: 0,
        }
    }
}

impl MeshCel {
    /// Construct a new [`MeshCel`] from `mesh` with full opacity, `z_order = 0`, and no outline.
    pub fn new(mesh: DeformMesh) -> Self {
        Self {
            mesh,
            ..Self::default()
        }
    }

    /// Attach an [`InkOutline`] stroked on top of every [`OutlineLoop`].
    #[inline]
    pub const fn with_outline(mut self, outline: InkOutline) -> Self {
        self.outline = Some(outline);
        self
    }

    /// Set base cel opacity (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = clamp01(opacity);
        self
    }

    /// Set painter [`Self::z_order`] sorting hint.
    #[inline]
    pub const fn with_z_order(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Paint pre-deformed vertex `points` onto `canvas` with `opacity` and optional `tint`.
    ///
    /// Emits a per-vertex colored triangle mesh via [`Canvas::triangles`] followed by
    /// deformed vector ink strokes for every [`OutlineLoop`] when [`Self::outline`] is set.
    pub fn paint_points(
        &self,
        points: &[Vec2],
        canvas: &mut Canvas,
        opacity: f32,
        tint: Option<Color>,
    ) {
        let effective_opacity = clamp01(self.opacity) * clamp01(opacity);
        if effective_opacity <= 0.0 {
            return;
        }

        let vert_count = self.mesh.vertices.len().min(points.len());
        if vert_count == 0 {
            return;
        }

        if self.mesh.indices.len() >= 3 {
            let mut valid_indices = Vec::with_capacity(self.mesh.indices.len());
            for tri in self.mesh.indices.as_chunks::<3>().0 {
                let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                if i0 < vert_count
                    && i1 < vert_count
                    && i2 < vert_count
                    && is_finite_vec2(points[i0])
                    && is_finite_vec2(points[i1])
                    && is_finite_vec2(points[i2])
                {
                    valid_indices.push(tri[0]);
                    valid_indices.push(tri[1]);
                    valid_indices.push(tri[2]);
                }
            }

            if !valid_indices.is_empty() {
                let tri_points: Vec<[f32; 2]> = points[..vert_count]
                    .iter()
                    .map(|&p| {
                        if is_finite_vec2(p) {
                            p.to_array()
                        } else {
                            [0.0, 0.0]
                        }
                    })
                    .collect();
                let tri_colors: Vec<Color> = self.mesh.vertices[..vert_count]
                    .iter()
                    .map(|v| scale_alpha(apply_tint(v.color, tint), effective_opacity))
                    .collect();
                canvas.triangles(&tri_points, &tri_colors, &valid_indices);
            }
        }

        if let Some(outline) = self.outline {
            if outline.width.is_finite() && outline.width > 0.0 {
                let stroke_color = scale_alpha(apply_tint(outline.color, tint), effective_opacity);
                let stroke = outline.to_stroke();
                for loop_chain in &self.mesh.outline_loops {
                    let mut builder = Path::builder();
                    let mut count = 0usize;
                    for &idx in &loop_chain.indices {
                        let Some(&pt) = points.get(idx) else {
                            continue;
                        };
                        if !is_finite_vec2(pt) {
                            continue;
                        }
                        if count == 0 {
                            builder.move_to(pt.to_array());
                        } else {
                            builder.line_to(pt.to_array());
                        }
                        count += 1;
                    }
                    if count >= 2 {
                        if loop_chain.closed && count >= 3 {
                            builder.close();
                        }
                        let path = builder.build();
                        if !path.is_empty() {
                            canvas.stroke(path, stroke_color, stroke.clone());
                        }
                    }
                }
            }
        }
    }

    /// Skin [`Self::mesh`] from `rest_world` to `pose_world`, optionally apply `lattice`,
    /// and paint onto `canvas`.
    pub fn paint_skinned(
        &self,
        rest_world: &[BoneWorld],
        pose_world: &[BoneWorld],
        lattice: Option<&Lattice2d>,
        canvas: &mut Canvas,
        opacity: f32,
        tint: Option<Color>,
    ) {
        let effective_opacity = clamp01(self.opacity) * clamp01(opacity);
        if effective_opacity <= 0.0 || self.mesh.vertices.is_empty() {
            return;
        }
        let mut points = self.mesh.skin(rest_world, pose_world);
        if let Some(cage) = lattice {
            points = cage.deform_points(&points);
        }
        self.paint_points(&points, canvas, opacity, tint);
    }
}

#[inline]
fn is_finite_vec2(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

#[inline]
fn is_finite_rect(r: Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()
}

#[inline]
fn sanitize_rect(r: Rect) -> Rect {
    Rect {
        x: if r.x.is_finite() { r.x } else { 0.0 },
        y: if r.y.is_finite() { r.y } else { 0.0 },
        w: if r.w.is_finite() { r.w } else { 0.0 },
        h: if r.h.is_finite() { r.h } else { 0.0 },
    }
}

#[inline]
fn sanitize_nonneg(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        fallback
    }
}

fn sample_f32_ramp(values: &[f32], u: f32, default: f32) -> f32 {
    if values.is_empty() {
        return default;
    }
    if values.len() == 1 {
        return sanitize_nonneg(values[0], default);
    }
    let scaled = clamp01(u) * (values.len() - 1) as f32;
    let i0 = (scaled.floor() as usize).min(values.len() - 1);
    let i1 = (i0 + 1).min(values.len() - 1);
    let frac = (scaled - i0 as f32).clamp(0.0, 1.0);
    let a = sanitize_nonneg(values[i0], default);
    let b = sanitize_nonneg(values[i1], default);
    lerp(a, b, frac)
}

fn sample_color_ramp(colors: &[Color], u: f32, default: Color) -> Color {
    if colors.is_empty() {
        return default;
    }
    if colors.len() == 1 {
        return colors[0];
    }
    let scaled = clamp01(u) * (colors.len() - 1) as f32;
    let i0 = (scaled.floor() as usize).min(colors.len() - 1);
    let i1 = (i0 + 1).min(colors.len() - 1);
    let frac = (scaled - i0 as f32).clamp(0.0, 1.0);
    lerp_color(colors[i0], colors[i1], frac)
}

fn ribbon_slice_weights(chain: &[BoneId], pos_in_chain: f32) -> [BoneWeight; 2] {
    let n = chain.len();
    if n == 1 {
        return [BoneWeight::new(chain[0], 1.0), BoneWeight::ZERO];
    }
    let max_idx = (n - 1) as f32;
    let c = (pos_in_chain - 0.5).clamp(0.0, max_idx);
    let b0 = (c.floor() as usize).min(n - 1);
    let b1 = (b0 + 1).min(n - 1);
    let frac = (c - b0 as f32).clamp(0.0, 1.0);
    let w1 = frac * frac * (3.0 - 2.0 * frac);
    let w0 = 1.0 - w1;
    if b0 == b1 {
        [BoneWeight::new(chain[b0], 1.0), BoneWeight::ZERO]
    } else {
        [
            BoneWeight::new(chain[b0], w0),
            BoneWeight::new(chain[b1], w1),
        ]
    }
}

#[inline]
fn catmull_rom_cubic(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((p1 * 2.0)
        + (-p0 + p2) * t
        + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
        + (-p0 + p1 * 3.0 - p2 * 3.0 + p3) * t3)
}

fn eval_catmull_rom_slice(pts: &[Vec2], t_unit: f32) -> Vec2 {
    let n = pts.len();
    let max_seg = (n - 1) as f32;
    let s = t_unit * max_seg;
    if s <= 0.0 {
        return pts[0] + (pts[1] - pts[0]) * s;
    }
    if s >= max_seg {
        return pts[n - 1] + (pts[n - 1] - pts[n - 2]) * (s - max_seg);
    }

    let seg = (s.floor() as usize).min(n - 2);
    let t = s - seg as f32;
    let p1 = pts[seg];
    let p2 = pts[seg + 1];
    let p0 = if seg == 0 {
        p1 * 2.0 - p2
    } else {
        pts[seg - 1]
    };
    let p3 = if seg + 2 >= n {
        p2 * 2.0 - p1
    } else {
        pts[seg + 2]
    };
    catmull_rom_cubic(p0, p1, p2, p3, t)
}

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
        // design-lint: Component-wise mesh cel tint blend math.
        lerp(base.r, t.r, k),
        lerp(base.g, t.g, k),
        lerp(base.b, t.b, k),
        base.a,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::{BoneDef, BoneLocal};
    use rndr_paint::Op;
    use std::f32::consts::FRAC_PI_2;

    fn make_three_bone_chain() -> (Skeleton2d, [BoneId; 3]) {
        let mut skel = Skeleton2d::new();
        let b0 = skel.add_bone(
            BoneDef::new("scarf_0", None, 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(10.0, 20.0))),
        );
        let b1 = skel.add_bone(
            BoneDef::new("scarf_1", Some(b0), 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(40.0, 0.0))),
        );
        let b2 = skel.add_bone(
            BoneDef::new("scarf_2", Some(b1), 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(40.0, 0.0))),
        );
        (skel, [b0, b1, b2])
    }

    #[test]
    fn skin_vertex_weighted_keeps_top_four_and_normalizes() {
        let v = SkinVertex::weighted(
            Vec2::new(5.0, 10.0),
            Color::WHITE,
            &[
                BoneWeight::new(BoneId(0), 0.1),
                BoneWeight::new(BoneId(1), 2.0),
                BoneWeight::new(BoneId(2), 1.0),
                BoneWeight::new(BoneId(3), 0.5),
                BoneWeight::new(BoneId(4), 0.5),
                BoneWeight::new(BoneId(5), -3.0),
                BoneWeight::new(BoneId(6), f32::NAN),
            ],
        );

        let sum: f32 = v.weights.iter().map(|w| w.weight).sum();
        assert!((sum - 1.0).abs() < 1.0e-5, "weight sum was {sum}");
        assert_eq!(v.weights[0].bone, BoneId(1));
        assert!((v.weights[0].weight - 0.5).abs() < 1.0e-5);
        assert!(v.weights.iter().all(|w| w.bone != BoneId(0)));
        assert!(v.weights.iter().all(|w| w.bone != BoneId(5)));
    }

    #[test]
    fn rest_pose_skinning_is_exact_identity() {
        let (skel, chain) = make_three_bone_chain();
        let mesh = DeformMesh::ribbon_strip(
            &chain,
            &skel,
            &[14.0, 10.0, 6.0, 2.0],
            &[Color::rgb(0.9, 0.2, 0.25), Color::rgb(0.45, 0.08, 0.15)],
            3,
        );
        let rest = skel.evaluate_rest_world();
        let skinned = mesh.skin(&rest, &rest);

        assert_eq!(skinned.len(), mesh.vertices.len());
        for (v, p) in mesh.vertices.iter().zip(skinned.iter()) {
            assert!(
                (v.rest_pos - *p).length() < 1.0e-4,
                "rest {:?} != skinned {:?}",
                v.rest_pos,
                p
            );
        }
    }

    #[test]
    fn rigid_and_blended_bone_rotation_moves_vertices_smoothly() {
        let (skel, [b0, b1, _b2]) = make_three_bone_chain();
        let rest = skel.evaluate_rest_world();

        // Joint between b0 and b1 is at (50, 20); point (70, 20) sits 20 units along b1.
        let rigid_b0 = SkinVertex::rigid(Vec2::new(30.0, 20.0), Color::WHITE, b0);
        let rigid_b1 = SkinVertex::rigid(Vec2::new(70.0, 20.0), Color::WHITE, b1);
        let blended = SkinVertex::weighted(
            Vec2::new(70.0, 20.0),
            Color::WHITE,
            &[BoneWeight::new(b0, 0.5), BoneWeight::new(b1, 0.5)],
        );
        let mesh = DeformMesh {
            vertices: vec![rigid_b0, rigid_b1, blended],
            indices: vec![0, 1, 2],
            outline_loops: Vec::new(),
        };

        let mut pose = skel.rest_pose();
        pose.set_rotation(b1, FRAC_PI_2);
        let posed = skel.evaluate_world(&pose);
        let skinned = mesh.skin(&rest, &posed);

        // Rigid b0 vertex is unaffected by child b1 rotation.
        assert!((skinned[0] - Vec2::new(30.0, 20.0)).length() < 1.0e-4);
        // Rigid b1 vertex rotates +90deg CW around joint (50, 20) -> (50, 40).
        assert!(
            (skinned[1] - Vec2::new(50.0, 40.0)).length() < 1.0e-4,
            "expected (50, 40), got {:?}",
            skinned[1]
        );
        // 50/50 blended vertex lands halfway between unrotated (70, 20) and rotated (50, 40) -> (60, 30).
        assert!(
            (skinned[2] - Vec2::new(60.0, 30.0)).length() < 1.0e-4,
            "expected (60, 30), got {:?}",
            skinned[2]
        );
    }

    #[test]
    fn ribbon_strip_builds_valid_triangles_and_closed_outline() {
        let (skel, chain) = make_three_bone_chain();
        let mesh = DeformMesh::ribbon_strip(
            &chain,
            &skel,
            &[16.0, 12.0, 6.0, 2.0],
            &[Color::rgb(0.95, 0.2, 0.3), Color::rgb(0.2, 0.1, 0.4)],
            3,
        );

        let expected_slices = 3 * 3 + 1;
        assert_eq!(mesh.vertices.len(), expected_slices * 2);
        assert_eq!(mesh.indices.len(), (expected_slices - 1) * 6);
        assert_eq!(mesh.indices.len() % 3, 0);
        for &idx in &mesh.indices {
            assert!(
                (idx as usize) < mesh.vertices.len(),
                "triangle index {idx} out of bounds"
            );
        }

        assert_eq!(mesh.outline_loops.len(), 1);
        let outline = &mesh.outline_loops[0];
        assert!(outline.closed);
        assert_eq!(outline.indices.len(), mesh.vertices.len());
        for &idx in &outline.indices {
            assert!(
                idx < mesh.vertices.len(),
                "outline index {idx} out of bounds"
            );
        }

        // Joint slice (s = 3, between b0 and b1) blends equally across b0 and b1.
        let joint_v = mesh.vertices[3 * 2];
        let w0 = joint_v
            .weights
            .iter()
            .find(|w| w.bone == chain[0])
            .map(|w| w.weight)
            .unwrap_or(0.0);
        let w1 = joint_v
            .weights
            .iter()
            .find(|w| w.bone == chain[1])
            .map(|w| w.weight)
            .unwrap_or(0.0);
        assert!((w0 - 0.5).abs() < 1.0e-4);
        assert!((w1 - 0.5).abs() < 1.0e-4);
    }

    #[test]
    fn lattice_identity_squash_shear_bulge_and_lerp() {
        let bounds = Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 200.0,
        };

        // Identity reproduces both interior and extrapolated exterior points.
        let ident = Lattice2d::new(bounds, 4, 4);
        for pt in [
            Vec2::new(10.0, 20.0),
            Vec2::new(60.0, 120.0),
            Vec2::new(87.5, 193.0),
            Vec2::new(-25.0, 260.0),
            Vec2::new(150.0, -15.0),
        ] {
            let out = ident.deform_point(pt);
            assert!(
                (out - pt).length() < 1.0e-4,
                "identity deformed {pt:?} to {out:?}"
            );
        }

        // Squash-and-stretch preserves 2D area and pins feet pivot at [0.5, 1.0].
        let squash = Lattice2d::squash_stretch(bounds, Vec2::new(0.5, 1.0), 0.5);
        let feet = Vec2::new(bounds.x + bounds.w * 0.5, bounds.y + bounds.h);
        assert!((squash.deform_point(feet) - feet).length() < 1.0e-4);
        let tl = squash.deform_point(Vec2::new(bounds.x, bounds.y));
        let tr = squash.deform_point(Vec2::new(bounds.x + bounds.w, bounds.y));
        let bl = squash.deform_point(Vec2::new(bounds.x, bounds.y + bounds.h));
        let deformed_area = (tr.x - tl.x).abs() * (bl.y - tl.y).abs();
        let original_area = bounds.w * bounds.h;
        assert!(
            (deformed_area - original_area).abs() < 1.0e-2,
            "area changed from {original_area} to {deformed_area}"
        );

        // Shear-smear tilts top forward relative to anchored bottom.
        let shear = Lattice2d::shear_smear(bounds, 0.35, 1.0);
        let top_mid = Vec2::new(bounds.x + bounds.w * 0.5, bounds.y);
        let bot_mid = Vec2::new(bounds.x + bounds.w * 0.5, bounds.y + bounds.h);
        let sheared_top = shear.deform_point(top_mid);
        let sheared_bot = shear.deform_point(bot_mid);
        assert!((sheared_bot - bot_mid).length() < 1.0e-4);
        assert!(sheared_top.x > top_mid.x + 60.0);

        // Bulge pushes interior points outward from center while keeping center fixed.
        let bulge = Lattice2d::bulge(bounds, Vec2::new(0.5, 0.5), 0.5, 0.6);
        let center = Vec2::new(bounds.x + bounds.w * 0.5, bounds.y + bounds.h * 0.5);
        assert!((bulge.deform_point(center) - center).length() < 1.0e-4);
        let probe = center + Vec2::new(20.0, 0.0);
        let bulged = bulge.deform_point(probe);
        assert!(
            (bulged - center).length() > (probe - center).length() + 1.0,
            "expected outward bulge, probe={probe:?}, bulged={bulged:?}"
        );

        // Lerp halfway between identity and squash gives intermediate stretch.
        let half = ident.lerp(&squash, 0.5);
        let top_half = half.deform_point(top_mid);
        let top_squash = squash.deform_point(top_mid);
        let expected_y = lerp(top_mid.y, top_squash.y, 0.5);
        assert!((top_half.y - expected_y).abs() < 1.0e-3);
    }

    #[test]
    fn mesh_cel_paint_skinned_emits_triangles_and_outline_strokes() {
        let (skel, chain) = make_three_bone_chain();
        let rest = skel.evaluate_rest_world();
        let mut pose = skel.rest_pose();
        pose.set_rotation(chain[1], 0.45);
        let posed = skel.evaluate_world(&pose);

        let mesh = DeformMesh::ribbon_strip(
            &chain,
            &skel,
            &[14.0, 10.0, 5.0],
            &[Color::rgb(0.95, 0.25, 0.35), Color::rgb(0.55, 0.1, 0.25)],
            2,
        );
        let cel = MeshCel::new(mesh)
            .with_outline(InkOutline::new(Color::BLACK, 2.5))
            .with_opacity(0.9)
            .with_z_order(5);

        let lattice = Lattice2d::squash_stretch(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 160.0,
                h: 80.0,
            },
            Vec2::new(0.5, 1.0),
            1.15,
        );

        let mut canvas = Canvas::new();
        cel.paint_skinned(
            &rest,
            &posed,
            Some(&lattice),
            &mut canvas,
            1.0,
            Some(Color::rgba(1.0, 0.9, 0.8, 0.2)),
        );

        let ops = &canvas.scene().commands;
        let tri_ops: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Triangles(t) => Some(t),
                _ => None,
            })
            .collect();
        let stroke_ops: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Path(p) if p.stroke.is_some() => Some(p),
                _ => None,
            })
            .collect();

        assert_eq!(tri_ops.len(), 1);
        assert_eq!(stroke_ops.len(), 1);
        assert_eq!(tri_ops[0].points.len(), tri_ops[0].colors.len());
        assert_eq!(tri_ops[0].indices.len() % 3, 0);
        for &idx in tri_ops[0].indices.iter() {
            assert!((idx as usize) < tri_ops[0].points.len());
        }

        // Zero opacity emits no draw commands.
        let mut hidden = Canvas::new();
        cel.paint_skinned(&rest, &posed, None, &mut hidden, 0.0, None);
        assert!(hidden.scene().commands.is_empty());
    }

    #[test]
    fn quad_grid_builds_subdivided_mesh_and_perimeter_outline() {
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            w: 80.0,
            h: 60.0,
        };
        let grid = DeformMesh::quad_grid(rect, 3, 2, Color::rgb(0.3, 0.6, 0.9), BoneId(0));

        assert_eq!(grid.vertices.len(), 4 * 3);
        assert_eq!(grid.indices.len(), 3 * 2 * 6);
        assert_eq!(grid.outline_loops.len(), 1);
        assert!(grid.outline_loops[0].closed);
        assert_eq!(grid.outline_loops[0].indices.len(), 2 * (3 + 2));
        for &idx in &grid.indices {
            assert!((idx as usize) < grid.vertices.len());
        }
    }

    #[test]
    fn lattice_control_point_editing_and_same_dim_lerp() {
        let bounds = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        };
        let a = Lattice2d::new(bounds, 3, 3);
        let mut b = Lattice2d::new(bounds, 3, 3);
        assert_eq!(b.cols(), 3);
        assert_eq!(b.rows(), 3);
        assert_eq!(b.bounds(), bounds);
        assert_eq!(b.control_point(1, 1), Some(Vec2::new(50.0, 50.0)));
        assert_eq!(b.control_point(3, 0), None);
        assert!(b.offset_control_point(1, 1, Vec2::new(10.0, -20.0)));
        assert_eq!(b.control_point(1, 1), Some(Vec2::new(60.0, 30.0)));
        assert!(b.set_control_point(2, 0, Vec2::new(120.0, 0.0)));
        assert!(!b.set_control_point(2, 0, Vec2::new(f32::NAN, 0.0)));

        let mid = a.lerp(&b, 0.5);
        assert_eq!(mid.control_point(1, 1), Some(Vec2::new(55.0, 40.0)));
        // Exact interpolation at control point (1, 1) -> rest (50, 50) maps to (55, 40).
        let moved = mid.deform_points(&[Vec2::new(50.0, 50.0)]);
        assert!((moved[0] - Vec2::new(55.0, 40.0)).length() < 1.0e-4);
    }
}
