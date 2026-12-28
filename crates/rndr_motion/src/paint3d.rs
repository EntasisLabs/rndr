//! 3D multi-channel PBR surface painting engine (albedo, metallic, roughness, height/normal).

use std::collections::{HashMap, VecDeque};

use rndr_core::Color;

/// Maximum number of stroke snapshots retained in the undo stack.
const MAX_UNDO_HISTORY: usize = 32;

/// Tile edge length in pixels for sparse undo/redo stroke diffs.
const UNDO_TILE_SIZE: u32 = 32;

/// Minimum physically plausible roughness (matches glTF / PBR viewport convention).
const MIN_ROUGHNESS: f32 = 0.04;

/// Maximum interpolated dabs permitted in a single stroke segment.
const MAX_STROKE_STEPS: usize = 65_536;

/// Which PBR channels a [`PaintBrush`] modifies during a stroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaintChannel {
    /// Paint into the base albedo colour map.
    pub albedo: bool,
    /// Paint into the metallic map.
    pub metallic: bool,
    /// Paint into the roughness map.
    pub roughness: bool,
    /// Paint into the scalar height/bump map (baked into tangent-space normals).
    pub height: bool,
}

impl PaintChannel {
    /// Returns `true` if at least one PBR channel is enabled.
    pub const fn any(&self) -> bool {
        self.albedo || self.metallic || self.roughness || self.height
    }
}

impl Default for PaintChannel {
    fn default() -> Self {
        Self {
            albedo: true,
            metallic: true,
            roughness: true,
            height: false,
        }
    }
}

/// Brush settings for painting directly onto a [`PaintCanvas3d`] in UV space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintBrush {
    /// Brush footprint half-width in normalized UV units (`0..1`).
    pub size: f32,
    /// Edge falloff sharpness from `0.0` (soft Gaussian-like) to `1.0` (hard disc).
    pub hardness: f32,
    /// Stroke opacity from `0.0` to `1.0`.
    pub opacity: f32,
    /// Target albedo colour.
    pub color: Color,
    /// Target metallic value (`0..1`).
    pub metallic: f32,
    /// Target roughness value (`0.04..1`).
    pub roughness: f32,
    /// Height delta or target elevation (`-1..1` relative delta when painting bump).
    pub height: f32,
    /// Enabled PBR channels for this brush.
    pub channels: PaintChannel,
}

impl Default for PaintBrush {
    fn default() -> Self {
        Self {
            size: 0.06,
            hardness: 0.45,
            opacity: 0.85,
            color: Color::WHITE,
            metallic: 0.0,
            roughness: 0.5,
            height: 0.0,
            channels: PaintChannel::default(),
        }
    }
}

/// Saved pixels for a single `UNDO_TILE_SIZE × UNDO_TILE_SIZE` tile modified by a stroke.
#[derive(Debug)]
struct TileBackup {
    width: u32,
    height: u32,
    albedo: Vec<u8>,
    metallic_roughness: Vec<u8>,
    bump: Vec<f32>,
}

/// Sparse tile diff for one undo/redo stroke step.
#[derive(Debug)]
struct StrokeRecord {
    tiles: HashMap<(u32, u32), TileBackup>,
    normal_strength: f32,
}

/// Multi-channel PBR paintable texture set for a 3D surface face.
///
/// Cloning a canvas copies the pixel buffers without duplicating undo/redo history,
/// keeping snapshots shared with the renderer lightweight.
#[derive(Debug)]
pub struct PaintCanvas3d {
    width: u32,
    height: u32,
    albedo: Vec<u8>,
    metallic_roughness: Vec<u8>,
    bump: Vec<f32>,
    normal_strength: f32,
    normal_cache: Vec<u8>,
    normal_dirty: bool,
    revision: u64,
    undo_stack: VecDeque<StrokeRecord>,
    redo_stack: Vec<StrokeRecord>,
    recording_stroke: bool,
}

impl Clone for PaintCanvas3d {
    fn clone(&self) -> Self {
        Self {
            width: self.width,
            height: self.height,
            albedo: self.albedo.clone(),
            metallic_roughness: self.metallic_roughness.clone(),
            bump: self.bump.clone(),
            normal_strength: self.normal_strength,
            normal_cache: self.normal_cache.clone(),
            normal_dirty: self.normal_dirty,
            revision: self.revision,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            recording_stroke: false,
        }
    }
}

impl PaintCanvas3d {
    /// Creates a new PBR paint canvas initialized with uniform base values.
    pub fn new(width: u32, height: u32, base_color: Color, metallic: f32, roughness: f32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let n = (w as usize) * (h as usize);
        let r = encode_u8(clamp_finite(base_color.r, 0.0, 1.0, 0.0));
        let g = encode_u8(clamp_finite(base_color.g, 0.0, 1.0, 0.0));
        let b = encode_u8(clamp_finite(base_color.b, 0.0, 1.0, 0.0));
        let a = encode_u8(clamp_finite(base_color.a, 0.0, 1.0, 1.0));
        let m = encode_u8(clamp_finite(metallic, 0.0, 1.0, 0.0));
        let ro = encode_u8(clamp_finite(roughness, MIN_ROUGHNESS, 1.0, 0.5));
        let mut albedo = Vec::with_capacity(n * 4);
        let mut metallic_roughness = Vec::with_capacity(n * 4);
        for _ in 0..n {
            albedo.extend_from_slice(&[r, g, b, a]);
            // glTF convention: G = roughness, B = metallic.
            metallic_roughness.extend_from_slice(&[255, ro, m, 255]);
        }
        Self {
            width: w,
            height: h,
            albedo,
            metallic_roughness,
            bump: vec![0.0; n],
            normal_strength: 2.0,
            normal_cache: Vec::new(),
            normal_dirty: true,
            revision: 1,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            recording_stroke: false,
        }
    }

    /// Creates a [`PaintCanvas3d`] directly from procedural [`BakedPbrMaps`](crate::BakedPbrMaps).
    pub fn from_baked(baked: &crate::BakedPbrMaps) -> Self {
        let w = baked.width.max(1);
        let h = baked.height.max(1);
        let n = (w as usize) * (h as usize);
        let mut albedo = baked.albedo_rgba8.clone();
        albedo.resize(n * 4, 255);
        let mut metallic_roughness = baked.metallic_roughness_rgba8.clone();
        metallic_roughness.resize(n * 4, 255);
        let mut bump = baked.height_field.clone();
        bump.resize(n, 0.0);
        Self {
            width: w,
            height: h,
            albedo,
            metallic_roughness,
            bump,
            normal_strength: clamp_finite(baked.normal_strength, 0.0, 32.0, 2.0),
            normal_cache: Vec::new(),
            normal_dirty: true,
            revision: 1,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Texture width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Texture height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Monotonically increasing revision counter bumped on every edit.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// RGBA8 albedo pixel buffer.
    pub fn albedo_rgba8(&self) -> &[u8] {
        &self.albedo
    }

    /// RGBA8 metallic-roughness buffer (glTF convention: G = roughness, B = metallic).
    pub fn metallic_roughness_rgba8(&self) -> &[u8] {
        &self.metallic_roughness
    }

    /// Current normal-map baking strength.
    pub fn normal_strength(&self) -> f32 {
        self.normal_strength
    }

    /// Scalar height/bump buffer in row-major order.
    pub fn height_field(&self) -> &[f32] {
        &self.bump
    }

    /// Returns `true` if the height field or normal strength changed since the
    /// last cached normal map bake via [`Self::normal_map_rgba8`].
    pub fn is_normal_dirty(&self) -> bool {
        self.normal_dirty
    }

    /// Updates the tangent-space normal baking strength, marking the cached
    /// normal map dirty and incrementing [`Self::revision`].
    pub fn set_normal_strength(&mut self, strength: f32) {
        self.normal_strength = if strength.is_finite() {
            strength.max(0.0)
        } else {
            0.0
        };
        self.normal_dirty = true;
        self.revision += 1;
    }

    /// Fills the entire canvas with uniform PBR channel values and increments
    /// [`Self::revision`].
    pub fn fill(&mut self, color: Color, metallic: f32, roughness: f32, height: f32) {
        self.backup_tile_rect(0, 0, self.width - 1, self.height - 1);
        let r = encode_u8(clamp_finite(color.r, 0.0, 1.0, 0.0));
        let g = encode_u8(clamp_finite(color.g, 0.0, 1.0, 0.0));
        let b = encode_u8(clamp_finite(color.b, 0.0, 1.0, 0.0));
        let a = encode_u8(clamp_finite(color.a, 0.0, 1.0, 1.0));
        let m = encode_u8(clamp_finite(metallic, 0.0, 1.0, 0.0));
        let ro = encode_u8(clamp_finite(roughness, MIN_ROUGHNESS, 1.0, 0.5));
        let h = clamp_finite(height, -1.0, 1.0, 0.0);

        for px in self.albedo.as_chunks_mut::<4>().0 {
            *px = [r, g, b, a];
        }
        for px in self.metallic_roughness.as_chunks_mut::<4>().0 {
            *px = [255, ro, m, 255];
        }
        self.bump.fill(h);
        self.normal_dirty = true;
        self.revision += 1;
    }

    /// Stamps a single radial brush dab centered at `uv` in `[0, 1]^2`.
    ///
    /// Returns the inclusive dirty pixel bounding box `[min_x, min_y, max_x, max_y]`
    /// and bumps [`Self::revision`] if any pixel was modified.
    pub fn dab(&mut self, uv: [f32; 2], brush: &PaintBrush) -> Option<[u32; 4]> {
        self.dab_wrapped(uv, brush, false)
    }

    /// Stamps a single radial brush dab centered at `uv`, optionally wrapping
    /// horizontally across the `u = 0.0 / 1.0` seam for cylindrical and
    /// spherical surfaces.
    ///
    /// Returns the inclusive dirty pixel bounding box `[min_x, min_y, max_x, max_y]`
    /// and bumps [`Self::revision`] if any pixel was modified.
    pub fn dab_wrapped(
        &mut self,
        uv: [f32; 2],
        brush: &PaintBrush,
        wrap_u: bool,
    ) -> Option<[u32; 4]> {
        let dirty = self.stamp_dab(uv, brush, wrap_u);
        if dirty.is_some() {
            self.revision += 1;
        }
        dirty
    }

    /// Paints a continuous, gap-free brush stroke from `from_uv` to `to_uv`.
    ///
    /// Returns the union inclusive dirty pixel bounding box `[min_x, min_y, max_x, max_y]`
    /// and bumps [`Self::revision`] if any pixel was modified.
    pub fn stroke(
        &mut self,
        from_uv: [f32; 2],
        to_uv: [f32; 2],
        brush: &PaintBrush,
    ) -> Option<[u32; 4]> {
        self.stroke_wrapped(from_uv, to_uv, brush, false)
    }

    /// Paints a continuous brush stroke from `from_uv` to `to_uv`, optionally
    /// wrapping horizontal `u` coordinates across the `0.0 / 1.0` seam via the
    /// shortest path.
    ///
    /// Returns the union inclusive dirty pixel bounding box `[min_x, min_y, max_x, max_y]`
    /// and bumps [`Self::revision`] if any pixel was modified.
    pub fn stroke_wrapped(
        &mut self,
        from_uv: [f32; 2],
        to_uv: [f32; 2],
        brush: &PaintBrush,
        wrap_u: bool,
    ) -> Option<[u32; 4]> {
        let dirty = self.stamp_segment(from_uv, to_uv, brush, wrap_u, true);
        if dirty.is_some() {
            self.revision += 1;
        }
        dirty
    }

    /// Paints a continuous multi-segment polyline through `uvs` without
    /// double-stamping shared vertices.
    ///
    /// Returns the union inclusive dirty pixel bounding box `[min_x, min_y, max_x, max_y]`
    /// and bumps [`Self::revision`] if any pixel was modified.
    pub fn stroke_polyline(&mut self, uvs: &[[f32; 2]], brush: &PaintBrush) -> Option<[u32; 4]> {
        if uvs.is_empty() {
            return None;
        }
        if uvs.len() == 1 {
            return self.dab(uvs[0], brush);
        }

        let mut union: Option<[u32; 4]> = self.stamp_dab(uvs[0], brush, false);
        for pair in uvs.windows(2) {
            if let Some(rect) = self.stamp_segment(pair[0], pair[1], brush, false, false) {
                union = Some(match union {
                    Some(acc) => union_rect(acc, rect),
                    None => rect,
                });
            }
        }
        if union.is_some() {
            self.revision += 1;
        }
        union
    }

    /// Bakes the scalar height/bump field into an RGBA8 tangent-space normal
    /// map of length `width * height * 4` using a 3x3 Sobel kernel.
    ///
    /// A flat surface encodes to `[128, 128, 255, 255]`.
    pub fn bake_normal_map(&self) -> Vec<u8> {
        if !self.normal_dirty && self.normal_cache.len() == self.bump.len() * 4 {
            return self.normal_cache.clone();
        }
        self.compute_normal_map()
    }

    /// Returns a cached RGBA8 tangent-space normal map, rebaking via
    /// [`Self::bake_normal_map`] only when the height field or normal strength
    /// has changed.
    pub fn normal_map_rgba8(&mut self) -> &[u8] {
        if self.normal_dirty || self.normal_cache.len() != self.bump.len() * 4 {
            self.normal_cache = self.compute_normal_map();
            self.normal_dirty = false;
        }
        &self.normal_cache
    }

    /// Samples the albedo map at normalized `uv` coordinates using bilinear
    /// interpolation (clamped to `[0, 1]`).
    pub fn sample_albedo(&self, uv: [f32; 2]) -> Color {
        let (x0, y0, x1, y1, fx, fy) = self.bilinear_coords(uv);
        let w = self.width as usize;
        let i00 = (y0 * w + x0) * 4;
        let i10 = (y0 * w + x1) * 4;
        let i01 = (y1 * w + x0) * 4;
        let i11 = (y1 * w + x1) * 4;

        let sample_ch = |offset: usize| -> f32 {
            let c00 = self.albedo[i00 + offset] as f32 / 255.0;
            let c10 = self.albedo[i10 + offset] as f32 / 255.0;
            let c01 = self.albedo[i01 + offset] as f32 / 255.0;
            let c11 = self.albedo[i11 + offset] as f32 / 255.0;
            bilerp(c00, c10, c01, c11, fx, fy)
        };

        Color {
            r: sample_ch(0),
            g: sample_ch(1),
            b: sample_ch(2),
            a: sample_ch(3),
        }
    }

    /// Samples `(metallic, roughness)` at normalized `uv` coordinates using
    /// bilinear interpolation (clamped to `[0, 1]`).
    pub fn sample_metallic_roughness(&self, uv: [f32; 2]) -> (f32, f32) {
        let (x0, y0, x1, y1, fx, fy) = self.bilinear_coords(uv);
        let w = self.width as usize;
        let i00 = (y0 * w + x0) * 4;
        let i10 = (y0 * w + x1) * 4;
        let i01 = (y1 * w + x0) * 4;
        let i11 = (y1 * w + x1) * 4;

        // glTF convention: G (offset 1) = roughness, B (offset 2) = metallic.
        let roughness = bilerp(
            self.metallic_roughness[i00 + 1] as f32 / 255.0,
            self.metallic_roughness[i10 + 1] as f32 / 255.0,
            self.metallic_roughness[i01 + 1] as f32 / 255.0,
            self.metallic_roughness[i11 + 1] as f32 / 255.0,
            fx,
            fy,
        );
        let metallic = bilerp(
            self.metallic_roughness[i00 + 2] as f32 / 255.0,
            self.metallic_roughness[i10 + 2] as f32 / 255.0,
            self.metallic_roughness[i01 + 2] as f32 / 255.0,
            self.metallic_roughness[i11 + 2] as f32 / 255.0,
            fx,
            fy,
        );
        (metallic, roughness)
    }

    /// Samples the scalar height/bump field at normalized `uv` coordinates
    /// using bilinear interpolation (clamped to `[0, 1]`).
    pub fn sample_height(&self, uv: [f32; 2]) -> f32 {
        let (x0, y0, x1, y1, fx, fy) = self.bilinear_coords(uv);
        let w = self.width as usize;
        let h00 = self.bump[y0 * w + x0];
        let h10 = self.bump[y0 * w + x1];
        let h01 = self.bump[y1 * w + x0];
        let h11 = self.bump[y1 * w + x1];
        bilerp(h00, h10, h01, h11, fx, fy)
    }

    /// Starts recording a bounded sparse-tile undo step and clears the redo stack.
    /// Call before beginning an interactive drag stroke.
    pub fn begin_stroke(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(StrokeRecord {
            tiles: HashMap::new(),
            normal_strength: self.normal_strength,
        });
        self.redo_stack.clear();
        self.recording_stroke = true;
    }

    /// Restores the most recent undo stroke diff, pushing the current tile states onto
    /// the redo stack and bumping [`Self::revision`].
    ///
    /// Returns `false` if the undo stack is empty.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        self.recording_stroke = false;
        let current = self.capture_matching_record(&prev);
        self.redo_stack.push(current);
        self.apply_record(&prev);
        self.revision += 1;
        true
    }

    /// Reapplies the most recently undone stroke diff, pushing the current tile states
    /// back onto the undo stack and bumping [`Self::revision`].
    ///
    /// Returns `false` if the redo stack is empty.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.recording_stroke = false;
        let current = self.capture_matching_record(&next);
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(current);
        self.apply_record(&next);
        self.revision += 1;
        true
    }

    /// Returns `true` if [`Self::undo`] has at least one snapshot available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns `true` if [`Self::redo`] has at least one snapshot available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn undo_memory_bytes(&self) -> usize {
        let record_bytes = |rec: &StrokeRecord| -> usize {
            rec.tiles
                .values()
                .map(|t| {
                    t.albedo.len()
                        + t.metallic_roughness.len()
                        + t.bump.len() * std::mem::size_of::<f32>()
                })
                .sum()
        };
        self.undo_stack.iter().map(record_bytes).sum::<usize>()
            + self.redo_stack.iter().map(record_bytes).sum::<usize>()
    }

    fn capture_tile(&self, tx: u32, ty: u32) -> TileBackup {
        let x0 = tx * UNDO_TILE_SIZE;
        let y0 = ty * UNDO_TILE_SIZE;
        let tw = (self.width - x0).min(UNDO_TILE_SIZE);
        let th = (self.height - y0).min(UNDO_TILE_SIZE);
        let n = (tw as usize) * (th as usize);
        let mut albedo = Vec::with_capacity(n * 4);
        let mut metallic_roughness = Vec::with_capacity(n * 4);
        let mut bump = Vec::with_capacity(n);
        let stride = self.width as usize;
        for row in 0..th as usize {
            let start = (y0 as usize + row) * stride + x0 as usize;
            let end = start + tw as usize;
            albedo.extend_from_slice(&self.albedo[start * 4..end * 4]);
            metallic_roughness.extend_from_slice(&self.metallic_roughness[start * 4..end * 4]);
            bump.extend_from_slice(&self.bump[start..end]);
        }
        TileBackup {
            width: tw,
            height: th,
            albedo,
            metallic_roughness,
            bump,
        }
    }

    fn backup_tile_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        if !self.recording_stroke || self.undo_stack.is_empty() {
            return;
        }
        let tx0 = x0 / UNDO_TILE_SIZE;
        let tx1 = x1.min(self.width - 1) / UNDO_TILE_SIZE;
        let ty0 = y0 / UNDO_TILE_SIZE;
        let ty1 = y1.min(self.height - 1) / UNDO_TILE_SIZE;
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let already = self
                    .undo_stack
                    .back()
                    .is_some_and(|rec| rec.tiles.contains_key(&(tx, ty)));
                if !already {
                    let tile = self.capture_tile(tx, ty);
                    if let Some(rec) = self.undo_stack.back_mut() {
                        rec.tiles.insert((tx, ty), tile);
                    }
                }
            }
        }
    }

    fn capture_matching_record(&self, target: &StrokeRecord) -> StrokeRecord {
        let tiles = target
            .tiles
            .keys()
            .map(|&(tx, ty)| ((tx, ty), self.capture_tile(tx, ty)))
            .collect();
        StrokeRecord {
            tiles,
            normal_strength: self.normal_strength,
        }
    }

    fn apply_record(&mut self, rec: &StrokeRecord) {
        let stride = self.width as usize;
        for (&(tx, ty), tile) in &rec.tiles {
            let x0 = (tx * UNDO_TILE_SIZE) as usize;
            let y0 = (ty * UNDO_TILE_SIZE) as usize;
            let tw = tile.width as usize;
            let th = tile.height as usize;
            for row in 0..th {
                let dst_start = (y0 + row) * stride + x0;
                let dst_end = dst_start + tw;
                let src_start = row * tw;
                let src_end = src_start + tw;
                self.albedo[dst_start * 4..dst_end * 4]
                    .copy_from_slice(&tile.albedo[src_start * 4..src_end * 4]);
                self.metallic_roughness[dst_start * 4..dst_end * 4]
                    .copy_from_slice(&tile.metallic_roughness[src_start * 4..src_end * 4]);
                self.bump[dst_start..dst_end].copy_from_slice(&tile.bump[src_start..src_end]);
            }
        }
        self.normal_strength = rec.normal_strength;
        self.normal_dirty = true;
    }

    fn stamp_segment(
        &mut self,
        from_uv: [f32; 2],
        to_uv: [f32; 2],
        brush: &PaintBrush,
        wrap_u: bool,
        include_start: bool,
    ) -> Option<[u32; 4]> {
        if !brush_is_active(brush)
            || !from_uv[0].is_finite()
            || !from_uv[1].is_finite()
            || !to_uv[0].is_finite()
            || !to_uv[1].is_finite()
        {
            return None;
        }

        let u0 = if wrap_u {
            from_uv[0].rem_euclid(1.0)
        } else {
            from_uv[0]
        };
        let u1 = if wrap_u {
            to_uv[0].rem_euclid(1.0)
        } else {
            to_uv[0]
        };
        let mut du = u1 - u0;
        if wrap_u {
            if du > 0.5 {
                du -= 1.0;
            } else if du < -0.5 {
                du += 1.0;
            }
        }
        let dv = to_uv[1] - from_uv[1];
        let dist = (du * du + dv * dv).sqrt();

        if dist <= f32::EPSILON {
            return if include_start {
                self.stamp_dab([u0, from_uv[1]], brush, wrap_u)
            } else {
                None
            };
        }

        let max_dim = self.width.max(self.height) as f32;
        let step_uv = (brush.size * 0.22).max(1.0 / max_dim);
        let steps = ((dist / step_uv).ceil() as usize).clamp(1, MAX_STROKE_STEPS);
        let start_idx = usize::from(!include_start);

        let mut union: Option<[u32; 4]> = None;
        for i in start_idx..=steps {
            let t = i as f32 / steps as f32;
            let raw_u = u0 + du * t;
            let u = if wrap_u { raw_u.rem_euclid(1.0) } else { raw_u };
            let v = from_uv[1] + dv * t;
            if let Some(rect) = self.stamp_dab([u, v], brush, wrap_u) {
                union = Some(match union {
                    Some(acc) => union_rect(acc, rect),
                    None => rect,
                });
            }
        }
        union
    }

    fn stamp_dab(&mut self, uv: [f32; 2], brush: &PaintBrush, wrap_u: bool) -> Option<[u32; 4]> {
        if !brush_is_active(brush) || !uv[0].is_finite() || !uv[1].is_finite() {
            return None;
        }

        let w = self.width as i32;
        let h = self.height as i32;
        let w_f = self.width as f32;
        let h_f = self.height as f32;

        let cx = if wrap_u { uv[0].rem_euclid(1.0) } else { uv[0] };
        let cy = uv[1];

        let half_extent = brush.size;
        let opacity = brush.opacity.clamp(0.0, 1.0);
        let hardness = clamp_finite(brush.hardness, 0.0, 1.0, 0.5);
        let px_uv = 1.0 / self.width.max(self.height) as f32;
        let max_inner = (half_extent - px_uv).max(0.0);
        let inner = hardness * max_inner;
        let falloff_span = (half_extent - inner).max(f32::EPSILON);

        let extent_y_px = (half_extent * h_f).ceil() as i32 + 1;
        let cy_px = cy * h_f;
        let y_min = ((cy_px.floor() as i32) - extent_y_px).max(0);
        let y_max = ((cy_px.ceil() as i32) + extent_y_px).min(h - 1);
        if y_min > y_max {
            return None;
        }

        let extent_x_px = (half_extent * w_f).ceil() as i32 + 1;
        let cx_px = cx * w_f;
        let (ix_min, ix_max) = if wrap_u {
            let span_min = (cx_px.floor() as i32) - extent_x_px;
            let span_max = (cx_px.ceil() as i32) + extent_x_px;
            if span_max - span_min + 1 >= w {
                (0, w - 1)
            } else {
                (span_min, span_max)
            }
        } else {
            let x_min = ((cx_px.floor() as i32) - extent_x_px).max(0);
            let x_max = ((cx_px.ceil() as i32) + extent_x_px).min(w - 1);
            if x_min > x_max {
                return None;
            }
            (x_min, x_max)
        };

        if self.recording_stroke {
            let y0 = y_min as u32;
            let y1 = y_max as u32;
            if ix_min < 0 {
                self.backup_tile_rect((ix_min + w) as u32, y0, (w - 1) as u32, y1);
                if ix_max >= 0 {
                    self.backup_tile_rect(0, y0, ix_max.min(w - 1) as u32, y1);
                }
            } else if ix_max >= w {
                self.backup_tile_rect(ix_min as u32, y0, (w - 1) as u32, y1);
                self.backup_tile_rect(0, y0, (ix_max - w).min(w - 1) as u32, y1);
            } else {
                self.backup_tile_rect(ix_min as u32, y0, ix_max as u32, y1);
            }
        }

        let ch = brush.channels;
        let src_r_lin = srgb_to_linear(clamp_finite(brush.color.r, 0.0, 1.0, 0.0));
        let src_g_lin = srgb_to_linear(clamp_finite(brush.color.g, 0.0, 1.0, 0.0));
        let src_b_lin = srgb_to_linear(clamp_finite(brush.color.b, 0.0, 1.0, 0.0));
        let src_a = clamp_finite(brush.color.a, 0.0, 1.0, 1.0);
        let target_m = clamp_finite(brush.metallic, 0.0, 1.0, 0.0);
        let target_r = clamp_finite(brush.roughness, MIN_ROUGHNESS, 1.0, 0.5);
        let height_delta = clamp_finite(brush.height, -1.0, 1.0, 0.0);

        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut touched = false;
        let mut height_modified = false;

        for iy in y_min..=y_max {
            let py_v = (iy as f32 + 0.5) / h_f;
            let dy = py_v - cy;
            if dy.abs() >= half_extent {
                continue;
            }
            let y_u32 = iy as u32;
            let row_offset = (y_u32 as usize) * (self.width as usize);

            for ix in ix_min..=ix_max {
                let x_u32 = if wrap_u {
                    ix.rem_euclid(w) as u32
                } else {
                    ix as u32
                };
                let px_u = (x_u32 as f32 + 0.5) / w_f;
                let mut dx = px_u - cx;
                if wrap_u {
                    if dx > 0.5 {
                        dx -= 1.0;
                    } else if dx < -0.5 {
                        dx += 1.0;
                    }
                }

                let dist = (dx * dx + dy * dy).sqrt();
                if dist >= half_extent {
                    continue;
                }

                let falloff = if dist <= inner {
                    1.0
                } else {
                    let t = ((dist - inner) / falloff_span).clamp(0.0, 1.0);
                    1.0 - t * t * (3.0 - 2.0 * t)
                };
                let weight = (falloff * opacity).clamp(0.0, 1.0);
                if weight <= 0.0 {
                    continue;
                }

                let idx = row_offset + (x_u32 as usize);
                let idx4 = idx * 4;

                if ch.albedo {
                    let alpha = (weight * src_a).clamp(0.0, 1.0);
                    if alpha > 0.0 {
                        let dst_a = self.albedo[idx4 + 3] as f32 / 255.0;
                        let out_a = alpha + dst_a * (1.0 - alpha);
                        if out_a > 0.0 {
                            let dst_r_lin = srgb_to_linear(self.albedo[idx4] as f32 / 255.0);
                            let dst_g_lin = srgb_to_linear(self.albedo[idx4 + 1] as f32 / 255.0);
                            let dst_b_lin = srgb_to_linear(self.albedo[idx4 + 2] as f32 / 255.0);
                            let inv = dst_a * (1.0 - alpha);
                            let out_r_lin = (src_r_lin * alpha + dst_r_lin * inv) / out_a;
                            let out_g_lin = (src_g_lin * alpha + dst_g_lin * inv) / out_a;
                            let out_b_lin = (src_b_lin * alpha + dst_b_lin * inv) / out_a;
                            self.albedo[idx4] = encode_u8(linear_to_srgb(out_r_lin));
                            self.albedo[idx4 + 1] = encode_u8(linear_to_srgb(out_g_lin));
                            self.albedo[idx4 + 2] = encode_u8(linear_to_srgb(out_b_lin));
                            self.albedo[idx4 + 3] = encode_u8(out_a);
                        }
                    }
                }

                if ch.roughness {
                    // glTF convention: G = roughness.
                    let dst_r = self.metallic_roughness[idx4 + 1] as f32 / 255.0;
                    let out_r = (dst_r + (target_r - dst_r) * weight).clamp(MIN_ROUGHNESS, 1.0);
                    self.metallic_roughness[idx4 + 1] = encode_u8(out_r);
                }

                if ch.metallic {
                    // glTF convention: B = metallic.
                    let dst_m = self.metallic_roughness[idx4 + 2] as f32 / 255.0;
                    let out_m = (dst_m + (target_m - dst_m) * weight).clamp(0.0, 1.0);
                    self.metallic_roughness[idx4 + 2] = encode_u8(out_m);
                }

                if ch.height {
                    self.bump[idx] = (self.bump[idx] + height_delta * weight).clamp(-1.0, 1.0);
                    height_modified = true;
                }

                touched = true;
                min_x = min_x.min(x_u32);
                min_y = min_y.min(y_u32);
                max_x = max_x.max(x_u32);
                max_y = max_y.max(y_u32);
            }
        }

        if height_modified {
            self.normal_dirty = true;
        }

        if touched {
            Some([min_x, min_y, max_x, max_y])
        } else {
            None
        }
    }

    fn compute_normal_map(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = vec![0u8; w * h * 4];
        let scale = self.normal_strength * 0.25;

        for y in 0..h {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let row_m = ym * w;
            let row_c = y * w;
            let row_p = yp * w;

            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);

                let tl = self.bump[row_m + xm];
                let tc = self.bump[row_m + x];
                let tr = self.bump[row_m + xp];
                let ml = self.bump[row_c + xm];
                let mr = self.bump[row_c + xp];
                let bl = self.bump[row_p + xm];
                let bc = self.bump[row_p + x];
                let br = self.bump[row_p + xp];

                let dx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
                let dy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);

                let nx = -dx * scale;
                let ny = -dy * scale;
                let nz = 1.0f32;
                let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();

                let idx4 = (row_c + x) * 4;
                out[idx4] = encode_normal_component(nx * inv_len);
                out[idx4 + 1] = encode_normal_component(ny * inv_len);
                out[idx4 + 2] = encode_normal_component(nz * inv_len);
                out[idx4 + 3] = 255;
            }
        }
        out
    }

    fn bilinear_coords(&self, uv: [f32; 2]) -> (usize, usize, usize, usize, f32, f32) {
        let u = clamp_finite(uv[0], 0.0, 1.0, 0.0);
        let v = clamp_finite(uv[1], 0.0, 1.0, 0.0);
        let w = self.width as usize;
        let h = self.height as usize;

        let gx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let gy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);

        let x0 = gx.floor() as usize;
        let y0 = gy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let fx = gx - x0 as f32;
        let fy = gy - y0 as f32;
        (x0, y0, x1, y1, fx, fy)
    }
}

/// Bridges a [`crate::Scene3d::pick`] UV hit directly into continuous 3D surface
/// painting on `canvas`.
///
/// When `last_uv` is `Some(prev)`, interpolates a continuous stroke from `prev`
/// to `hit_uv` (wrapping horizontally across `u = 0.0 / 1.0` when `wrap_u` is
/// `true`). When `last_uv` is `None`, stamps a single dab at `hit_uv`.
#[allow(dead_code)] // Re-exported by crate root during integration.
pub fn paint_pick_hit(
    hit_uv: [f32; 2],
    last_uv: Option<[f32; 2]>,
    canvas: &mut PaintCanvas3d,
    brush: &PaintBrush,
    wrap_u: bool,
) -> Option<[u32; 4]> {
    match last_uv {
        Some(prev) => {
            let dirty = canvas.stamp_segment(prev, hit_uv, brush, wrap_u, false);
            if dirty.is_some() {
                canvas.revision += 1;
            }
            dirty
        }
        None => canvas.dab_wrapped(hit_uv, brush, wrap_u),
    }
}

fn brush_is_active(brush: &PaintBrush) -> bool {
    brush.channels.any()
        && brush.size.is_finite()
        && brush.size > 0.0
        && brush.opacity.is_finite()
        && brush.opacity > 0.0
}

fn union_rect(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn clamp_finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn encode_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn encode_normal_component(v: f32) -> u8 {
    ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8
}

fn bilerp(c00: f32, c10: f32, c01: f32, c11: f32, fx: f32, fy: f32) -> f32 {
    let top = c00 + (c10 - c00) * fx;
    let bot = c01 + (c11 - c01) * fx;
    top + (bot - top) * fy
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialization_buffers_and_revision_increment_on_edits() {
        let base = Color::rgba(0.2, 0.4, 0.8, 1.0);
        let mut canvas = PaintCanvas3d::new(32, 16, base, 0.25, 0.6);

        assert_eq!(canvas.width(), 32);
        assert_eq!(canvas.height(), 16);
        assert_eq!(canvas.revision(), 1);
        assert_eq!(canvas.albedo_rgba8().len(), 32 * 16 * 4);
        assert_eq!(canvas.metallic_roughness_rgba8().len(), 32 * 16 * 4);
        assert_eq!(canvas.height_field().len(), 32 * 16);
        assert!((canvas.normal_strength() - 2.0).abs() < 1e-6);

        let sampled_c = canvas.sample_albedo([0.5, 0.5]);
        assert!((sampled_c.r - 0.2).abs() < 0.01);
        assert!((sampled_c.g - 0.4).abs() < 0.01);
        assert!((sampled_c.b - 0.8).abs() < 0.01);
        assert!((sampled_c.a - 1.0).abs() < 1e-6);

        let (m, r) = canvas.sample_metallic_roughness([0.5, 0.5]);
        assert!((m - 0.25).abs() < 0.01);
        assert!((r - 0.6).abs() < 0.01);
        assert_eq!(canvas.sample_height([0.5, 0.5]), 0.0);

        let brush = PaintBrush {
            size: 0.1,
            color: Color::rgb(1.0, 0.0, 0.0),
            ..PaintBrush::default()
        };
        let dirty = canvas.dab([0.5, 0.5], &brush);
        assert!(dirty.is_some());
        assert_eq!(canvas.revision(), 2);

        canvas.set_normal_strength(3.5);
        assert!((canvas.normal_strength() - 3.5).abs() < 1e-6);
        assert_eq!(canvas.revision(), 3);

        canvas.fill(Color::BLACK, 0.9, 0.1, 0.25);
        assert_eq!(canvas.revision(), 4);
        let (fm, fr) = canvas.sample_metallic_roughness([0.1, 0.9]);
        assert!((fm - 0.9).abs() < 0.01);
        assert!((fr - 0.1).abs() < 0.01);
        assert!((canvas.sample_height([0.1, 0.9]) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn single_dab_radial_falloff_stronger_at_center_and_untouched_outside() {
        let mut canvas = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.9);
        let brush = PaintBrush {
            size: 0.15,
            hardness: 0.0,
            opacity: 1.0,
            color: Color::WHITE,
            metallic: 1.0,
            roughness: 0.1,
            height: 0.5,
            channels: PaintChannel {
                albedo: true,
                metallic: true,
                roughness: true,
                height: true,
            },
        };

        let dirty = canvas
            .dab([0.5, 0.5], &brush)
            .expect("dab should modify pixels");
        assert!(dirty[0] < dirty[2] && dirty[1] < dirty[3]);

        let center_c = canvas.sample_albedo([0.5, 0.5]);
        let mid_c = canvas.sample_albedo([0.58, 0.5]);
        let outside_c = canvas.sample_albedo([0.85, 0.5]);

        assert!(
            center_c.r > mid_c.r,
            "center {} > mid {}",
            center_c.r,
            mid_c.r
        );
        assert!(
            mid_c.r > outside_c.r,
            "mid {} > outside {}",
            mid_c.r,
            outside_c.r
        );
        assert_eq!(outside_c.r, 0.0);

        let (center_m, center_r) = canvas.sample_metallic_roughness([0.5, 0.5]);
        let (mid_m, mid_r) = canvas.sample_metallic_roughness([0.58, 0.5]);
        let (out_m, out_r) = canvas.sample_metallic_roughness([0.85, 0.5]);

        assert!(center_m > mid_m && mid_m > out_m);
        assert_eq!(out_m, 0.0);
        assert!(center_r < mid_r && mid_r < out_r);
        assert!((out_r - 0.9).abs() < 0.01);

        let center_h = canvas.sample_height([0.5, 0.5]);
        let mid_h = canvas.sample_height([0.58, 0.5]);
        let out_h = canvas.sample_height([0.85, 0.5]);
        assert!(center_h > mid_h && mid_h > 0.0);
        assert_eq!(out_h, 0.0);
    }

    #[test]
    fn channel_isolation_metallic_only_preserves_albedo_and_roughness_bit_exact() {
        let mut canvas = PaintCanvas3d::new(32, 32, Color::rgb(0.3, 0.6, 0.9), 0.1, 0.75);
        let orig_albedo = canvas.albedo_rgba8().to_vec();
        let orig_mr = canvas.metallic_roughness_rgba8().to_vec();
        let orig_bump = canvas.height_field().to_vec();

        let brush = PaintBrush {
            size: 0.2,
            hardness: 0.8,
            opacity: 1.0,
            color: Color::rgb(1.0, 0.0, 0.0),
            metallic: 0.95,
            roughness: 0.05,
            height: 0.8,
            channels: PaintChannel {
                albedo: false,
                metallic: true,
                roughness: false,
                height: false,
            },
        };

        assert!(canvas.dab([0.5, 0.5], &brush).is_some());

        // Albedo and height must be bit-exact untouched.
        assert_eq!(canvas.albedo_rgba8(), orig_albedo.as_slice());
        assert_eq!(canvas.height_field(), orig_bump.as_slice());

        // Metallic-roughness R (0), G (roughness = 1), A (3) must be bit-exact untouched,
        // while B (metallic = 2) must change inside the brush footprint.
        let mut metallic_changed = 0usize;
        for (after, before) in canvas
            .metallic_roughness_rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(orig_mr.as_chunks::<4>().0.iter())
        {
            assert_eq!(after[0], before[0]);
            assert_eq!(after[1], before[1], "roughness byte must remain bit-exact");
            assert_eq!(after[3], before[3]);
            if after[2] != before[2] {
                metallic_changed += 1;
            }
        }
        assert!(
            metallic_changed > 0,
            "metallic channel should have been painted"
        );
    }

    #[test]
    fn interpolated_stroke_has_zero_gaps_across_midpoint() {
        let mut canvas = PaintCanvas3d::new(128, 64, Color::BLACK, 0.0, 0.5);
        let brush = PaintBrush {
            size: 0.04,
            hardness: 0.7,
            opacity: 1.0,
            color: Color::WHITE,
            channels: PaintChannel {
                albedo: true,
                metallic: false,
                roughness: false,
                height: false,
            },
            ..PaintBrush::default()
        };

        let dirty = canvas
            .stroke([0.1, 0.5], [0.9, 0.5], &brush)
            .expect("stroke should paint");
        assert!(dirty[2] > dirty[0] + 80);

        // Every sample along the horizontal segment from 0.1 to 0.9 at v=0.5 must be bright (no gaps).
        let midpoint = canvas.sample_albedo([0.5, 0.5]);
        assert!(
            midpoint.r > 0.9,
            "midpoint should be solidly painted, got {}",
            midpoint.r
        );

        for step in 0..=80 {
            let u = 0.1 + 0.8 * (step as f32 / 80.0);
            let c = canvas.sample_albedo([u, 0.5]);
            assert!(
                c.r > 0.8,
                "gap detected along stroke at u={u:.3}: r={}",
                c.r
            );
        }
    }

    #[test]
    fn stroke_wrapped_crosses_u_seam_smoothly_onto_both_edges() {
        let mut canvas = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);
        let brush = PaintBrush {
            size: 0.06,
            hardness: 0.6,
            opacity: 1.0,
            color: Color::rgb(0.0, 1.0, 0.0),
            channels: PaintChannel {
                albedo: true,
                metallic: false,
                roughness: false,
                height: false,
            },
            ..PaintBrush::default()
        };

        let dirty = canvas.stroke_wrapped([0.96, 0.5], [0.04, 0.5], &brush, true);
        assert!(dirty.is_some());

        // Both edges near u=0 and u=1 must be painted.
        let left_edge = canvas.sample_albedo([0.01, 0.5]);
        let right_edge = canvas.sample_albedo([0.99, 0.5]);
        assert!(
            left_edge.g > 0.8,
            "left edge should be painted: {}",
            left_edge.g
        );
        assert!(
            right_edge.g > 0.8,
            "right edge should be painted: {}",
            right_edge.g
        );

        // The opposite side (u = 0.5) must NOT be touched because wrapping took the shortest path!
        let center = canvas.sample_albedo([0.5, 0.5]);
        assert_eq!(
            center.g, 0.0,
            "shortest wrapped path should not cross u=0.5"
        );
    }

    #[test]
    fn bake_normal_map_flat_and_raised_bump_orientations() {
        let mut canvas = PaintCanvas3d::new(64, 64, Color::WHITE, 0.0, 0.5);

        // Flat heightfield must produce [128, 128, 255, 255] everywhere.
        let flat = canvas.bake_normal_map();
        assert_eq!(flat.len(), 64 * 64 * 4);
        for px in flat.as_chunks::<4>().0 {
            assert_eq!(px, &[128, 128, 255, 255]);
        }

        // Paint a raised bump at the center.
        let bump_brush = PaintBrush {
            size: 0.16,
            hardness: 0.0,
            opacity: 1.0,
            height: 0.8,
            channels: PaintChannel {
                albedo: false,
                metallic: false,
                roughness: false,
                height: true,
            },
            ..PaintBrush::default()
        };
        assert!(canvas.dab([0.5, 0.5], &bump_brush).is_some());
        assert!(canvas.is_normal_dirty());

        let normals = canvas.bake_normal_map();
        assert_eq!(normals.len(), 64 * 64 * 4);

        // Every pixel must have nz > 128 and alpha == 255.
        for px in normals.as_chunks::<4>().0 {
            assert!(
                px[2] > 128,
                "nz byte must be > 128 everywhere, got {}",
                px[2]
            );
            assert_eq!(px[3], 255);
        }

        let pixel = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 64 + x) * 4;
            [normals[i], normals[i + 1], normals[i + 2], normals[i + 3]]
        };

        // Center of 64x64 is around (32, 32). Sample flanks of the bump:
        let left = pixel(27, 32);
        let right = pixel(37, 32);
        let top = pixel(32, 27);
        let bottom = pixel(32, 37);

        // Left side tilts toward -X (< 128), right side tilts toward +X (> 128).
        assert!(
            left[0] < 128 && right[0] > 128,
            "opposing X tilts expected: left={} right={}",
            left[0],
            right[0]
        );
        // Top side tilts toward -Y (< 128), bottom side tilts toward +Y (> 128).
        assert!(
            top[1] < 128 && bottom[1] > 128,
            "opposing Y tilts expected: top={} bottom={}",
            top[1],
            bottom[1]
        );

        // Cached accessor should match bake_normal_map and clear dirty flag.
        let cached = canvas.normal_map_rgba8().to_vec();
        assert!(!canvas.is_normal_dirty());
        assert_eq!(cached, normals);
    }

    #[test]
    fn undo_redo_restores_exact_buffers_and_clears_redo_on_new_stroke() {
        let mut canvas = PaintCanvas3d::new(32, 32, Color::rgb(0.1, 0.2, 0.3), 0.2, 0.8);
        assert!(!canvas.can_undo());
        assert!(!canvas.can_redo());
        assert!(!canvas.undo());
        assert!(!canvas.redo());

        let initial_albedo = canvas.albedo_rgba8().to_vec();
        let initial_mr = canvas.metallic_roughness_rgba8().to_vec();
        let initial_bump = canvas.height_field().to_vec();

        let brush1 = PaintBrush {
            size: 0.2,
            opacity: 1.0,
            color: Color::rgb(1.0, 0.0, 0.0),
            metallic: 0.9,
            roughness: 0.2,
            height: 0.5,
            channels: PaintChannel {
                albedo: true,
                metallic: true,
                roughness: true,
                height: true,
            },
            ..PaintBrush::default()
        };

        canvas.begin_stroke();
        assert!(canvas.can_undo());
        assert!(canvas.dab([0.4, 0.5], &brush1).is_some());

        let after_stroke1_albedo = canvas.albedo_rgba8().to_vec();
        let after_stroke1_mr = canvas.metallic_roughness_rgba8().to_vec();
        let after_stroke1_bump = canvas.height_field().to_vec();
        assert_ne!(after_stroke1_albedo, initial_albedo);

        let rev_before_undo = canvas.revision();
        assert!(canvas.undo());
        assert!(canvas.revision() > rev_before_undo);
        assert!(!canvas.can_undo());
        assert!(canvas.can_redo());
        assert_eq!(canvas.albedo_rgba8(), initial_albedo.as_slice());
        assert_eq!(canvas.metallic_roughness_rgba8(), initial_mr.as_slice());
        assert_eq!(canvas.height_field(), initial_bump.as_slice());

        let rev_before_redo = canvas.revision();
        assert!(canvas.redo());
        assert!(canvas.revision() > rev_before_redo);
        assert!(canvas.can_undo());
        assert!(!canvas.can_redo());
        assert_eq!(canvas.albedo_rgba8(), after_stroke1_albedo.as_slice());
        assert_eq!(
            canvas.metallic_roughness_rgba8(),
            after_stroke1_mr.as_slice()
        );
        assert_eq!(canvas.height_field(), after_stroke1_bump.as_slice());

        // Undo again, then begin a new stroke -> redo stack must clear!
        assert!(canvas.undo());
        assert!(canvas.can_redo());
        canvas.begin_stroke();
        assert!(!canvas.can_redo());
        assert!(!canvas.redo());
    }

    #[test]
    fn polyline_and_paint_pick_hit_bridge_continuous_painting() {
        let mut canvas = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);
        let brush = PaintBrush {
            size: 0.05,
            hardness: 0.8,
            opacity: 1.0,
            color: Color::rgb(0.0, 0.5, 1.0),
            channels: PaintChannel {
                albedo: true,
                metallic: false,
                roughness: false,
                height: false,
            },
            ..PaintBrush::default()
        };

        // First pick hit (no last_uv) stamps a dab; second connects continuously.
        let r1 = paint_pick_hit([0.2, 0.2], None, &mut canvas, &brush, false);
        assert!(r1.is_some());
        let r2 = paint_pick_hit([0.8, 0.2], Some([0.2, 0.2]), &mut canvas, &brush, false);
        assert!(r2.is_some());
        assert!(canvas.sample_albedo([0.5, 0.2]).b > 0.9);

        // Polyline draws an L-shape without gaps.
        let poly_dirty = canvas.stroke_polyline(&[[0.2, 0.5], [0.8, 0.5], [0.8, 0.85]], &brush);
        assert!(poly_dirty.is_some());
        assert!(canvas.sample_albedo([0.5, 0.5]).b > 0.9);
        assert!(canvas.sample_albedo([0.8, 0.7]).b > 0.9);
    }

    #[test]
    fn undo_history_bounded_and_noop_dabs_do_not_bump_revision() {
        let mut canvas = PaintCanvas3d::new(16, 16, Color::BLACK, 0.0, 0.5);
        let rev0 = canvas.revision();

        // Disabled channels or zero opacity must be clean no-ops.
        let empty_channels = PaintBrush {
            channels: PaintChannel {
                albedo: false,
                metallic: false,
                roughness: false,
                height: false,
            },
            ..PaintBrush::default()
        };
        assert_eq!(canvas.dab([0.5, 0.5], &empty_channels), None);
        assert_eq!(canvas.revision(), rev0);

        let zero_opacity = PaintBrush {
            opacity: 0.0,
            ..PaintBrush::default()
        };
        assert_eq!(canvas.dab([0.5, 0.5], &zero_opacity), None);
        assert_eq!(canvas.revision(), rev0);

        // Undo stack is bounded to MAX_UNDO_HISTORY entries.
        for _ in 0..(MAX_UNDO_HISTORY + 10) {
            canvas.begin_stroke();
        }
        let mut undone = 0;
        while canvas.undo() {
            undone += 1;
        }
        assert_eq!(undone, MAX_UNDO_HISTORY);
    }

    #[test]
    fn hard_brush_keeps_crisp_interior_and_height_clamps_to_unit_range() {
        let mut soft = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);
        let mut hard = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);

        let soft_brush = PaintBrush {
            size: 0.16,
            hardness: 0.0,
            opacity: 1.0,
            color: Color::WHITE,
            height: 0.7,
            channels: PaintChannel {
                albedo: true,
                metallic: false,
                roughness: false,
                height: true,
            },
            ..PaintBrush::default()
        };
        let hard_brush = PaintBrush {
            hardness: 1.0,
            ..soft_brush
        };

        soft.dab([0.5, 0.5], &soft_brush);
        hard.dab([0.5, 0.5], &hard_brush);

        // At ~65% of footprint distance from center, hard disc stays near 1.0 while soft has fallen off.
        let hard_edge = hard.sample_albedo([0.60, 0.5]).r;
        let soft_edge = soft.sample_albedo([0.60, 0.5]).r;
        assert!(
            hard_edge > 0.99,
            "hard disc interior should be solid: {hard_edge}"
        );
        assert!(soft_edge < 0.75, "soft brush should fall off: {soft_edge}");

        // Repeated height dabs clamp cleanly at +1.0.
        hard.dab([0.5, 0.5], &hard_brush);
        hard.dab([0.5, 0.5], &hard_brush);
        assert!((hard.sample_height([0.5, 0.5]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn paint_pick_hit_does_not_double_stamp_and_skips_stationary_events() {
        let brush = PaintBrush {
            size: 0.08,
            hardness: 1.0,
            opacity: 1.0,
            height: 0.1,
            channels: PaintChannel {
                albedo: false,
                metallic: false,
                roughness: false,
                height: true,
            },
            ..PaintBrush::default()
        };

        let mut picked = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);
        let pts = [[0.25, 0.5], [0.5, 0.5], [0.75, 0.5]];
        paint_pick_hit(pts[0], None, &mut picked, &brush, false);
        let rev_after_start = picked.revision();
        // Stationary event at the same UV must be a no-op (no height climb, no revision bump).
        assert_eq!(
            paint_pick_hit(pts[0], Some(pts[0]), &mut picked, &brush, false),
            None
        );
        assert_eq!(picked.revision(), rev_after_start);
        assert!((picked.sample_height(pts[0]) - 0.1).abs() < 1e-5);

        paint_pick_hit(pts[1], Some(pts[0]), &mut picked, &brush, false);
        paint_pick_hit(pts[2], Some(pts[1]), &mut picked, &brush, false);

        // Compare against stroke_polyline which explicitly skips shared vertices.
        let mut poly = PaintCanvas3d::new(64, 64, Color::BLACK, 0.0, 0.5);
        poly.stroke_polyline(&pts, &brush);
        assert_eq!(
            picked.height_field(),
            poly.height_field(),
            "paint_pick_hit drag must match stroke_polyline without double-stamping shared points"
        );
    }

    #[test]
    fn sparse_tile_undo_uses_small_memory_and_is_not_cloned_with_canvas() {
        let mut canvas = PaintCanvas3d::new(1024, 1024, Color::BLACK, 0.0, 0.5);
        let brush = PaintBrush {
            size: 0.01,
            hardness: 1.0,
            opacity: 1.0,
            color: Color::WHITE,
            ..PaintBrush::default()
        };
        for i in 0..MAX_UNDO_HISTORY {
            canvas.begin_stroke();
            let u = 0.05 + (i as f32) * 0.025;
            canvas.dab([u, 0.5], &brush);
        }
        // Full-buffer snapshots would cost 32 * 1024 * 1024 * 12 ≈ 402 MB.
        // Sparse 32x32 tile diffs for small dabs stay well under 4 MB.
        let bytes = canvas.undo_memory_bytes();
        assert!(
            bytes > 0 && bytes < 4 * 1024 * 1024,
            "32 small strokes on 1024x1024 should use sparse tiles (< 4 MB), got {bytes} bytes"
        );
        // Cloning the canvas for renderer sharing drops undo history (0 bytes copied).
        let cloned = canvas.clone();
        assert_eq!(cloned.undo_memory_bytes(), 0);
        assert!(!cloned.can_undo());

        // Undoing all 32 strokes restores the original black canvas exactly.
        for _ in 0..MAX_UNDO_HISTORY {
            assert!(canvas.undo());
        }
        assert!(canvas
            .albedo_rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| *px == [0, 0, 0, 255]));
        // Redo restores the painted pixel.
        assert!(canvas.redo());
        assert!(canvas.sample_albedo([0.05, 0.5]).r > 0.9);
    }
}
