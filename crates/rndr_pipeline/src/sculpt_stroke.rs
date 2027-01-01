//! Curve-driven sculpt brushes on a [`MultiresSculpt`] stack.
//!
//! A [`MultiresStrokeSpec`] walks a polyline or Catmull-Rom spline of points
//! with per-point radius and pressure, deposits overlapping dabs, and applies
//! a sculpt brush (clay, inflate, pinch, crease, smooth, flatten). Optional
//! mirror symmetry copies each dab across a world axis. Procedural alphas and
//! grayscale PNG masks modulate the dab.

use std::f32::consts::PI;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::poly_edit::SymmetryAxis;
use crate::sdf_sculpt::{compute_smooth_vertex_normals, flatten_faces, MultiresSculpt};

/// Sculpt brush applied along a [`MultiresStrokeSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SculptBrushKind {
    /// Clay / build-up: flatten slightly toward the local plane, then add a layer.
    Clay,
    /// Inflate: push vertices along their own normals.
    Inflate,
    /// Pinch: pull vertices toward the dab center in the tangent plane.
    Pinch,
    /// Crease: pinch plus an inward normal displacement.
    Crease,
    /// Smooth: Laplacian relax toward the neighbor average.
    Smooth,
    /// Flatten: project vertices toward the dab's average plane.
    Flatten,
}

/// Interpolation used to turn stroke control points into dab centers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrokeCurveKind {
    /// Straight segments between consecutive points.
    Polyline,
    /// Centripetal-style Catmull-Rom spline through the control points.
    #[default]
    Spline,
}

/// One control point on a sculpt stroke.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokePoint {
    /// World-space brush center.
    pub position: Vec3,
    /// World-space brush radius at this point.
    pub radius: f32,
    /// Brush pressure in `0..=1` (values outside are clamped at evaluation).
    pub pressure: f32,
}

/// Alpha mask that modulates a stroke dab in normalized disk coordinates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum StrokeAlpha {
    /// Smooth quartic dome `(1 - r^2)^2`.
    #[default]
    SoftDome,
    /// Skin folds / wrinkles: signed sine ridges, optionally rotated.
    Wrinkle {
        /// Wave cycles across the brush diameter.
        frequency: f32,
        /// Ridge orientation in radians in dab UV space.
        angle_radians: f32,
    },
    /// Jagged inward crack with a hashed wander.
    Crack {
        /// Deterministic seed for the crack wander.
        seed: u32,
    },
    /// Dimpled pore / noise field.
    Pore {
        /// Pore grid frequency across the brush diameter.
        frequency: f32,
    },
    /// Raised elongated scar ridge along the stroke.
    Scar,
    /// Decoded grayscale alpha in row-major `0..=1` samples.
    Image {
        /// Image width in pixels.
        width: u32,
        /// Image height in pixels.
        height: u32,
        /// Row-major luminance samples, length `width * height`.
        samples: Vec<f32>,
    },
    /// Filesystem path to a grayscale (or luminance) PNG, loaded at evaluation.
    ImagePath {
        /// Absolute or recipe-relative PNG path.
        path: String,
    },
}

/// Declarative sculpt stroke applied to a [`crate::GeometrySource::Multires`] stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MultiresStrokeSpec {
    /// Brush type deposited along the curve.
    pub brush: SculptBrushKind,
    /// Polyline or spline interpolation of [`Self::points`].
    pub curve: StrokeCurveKind,
    /// Control points with per-point radius and pressure.
    pub points: Vec<StrokePoint>,
    /// Signed brush magnitude. Smooth/flatten treat this as a 0..1 blend weight.
    pub strength: f32,
    /// Dab spacing as a fraction of the local radius (`0.15..=1.0` typical).
    pub spacing: f32,
    /// Alpha mask multiplied into each dab.
    pub alpha: StrokeAlpha,
    /// Optional mirror plane. `None` leaves the stroke asymmetric.
    pub mirror: Option<SymmetryAxis>,
    /// Subdivision level index (`0` = base cage, clamped to the finest level).
    pub level: usize,
}

impl Default for MultiresStrokeSpec {
    fn default() -> Self {
        Self {
            brush: SculptBrushKind::Clay,
            curve: StrokeCurveKind::Spline,
            points: Vec::new(),
            strength: 0.04,
            spacing: 0.30,
            alpha: StrokeAlpha::SoftDome,
            mirror: None,
            level: 0,
        }
    }
}

/// Applies every stroke in order onto `sculpt`.
pub fn apply_strokes(
    sculpt: &mut MultiresSculpt,
    strokes: &[MultiresStrokeSpec],
) -> Result<(), String> {
    for stroke in strokes {
        apply_stroke(sculpt, stroke)?;
    }
    Ok(())
}

/// Applies one sculpt stroke, including optional mirroring.
pub fn apply_stroke(
    sculpt: &mut MultiresSculpt,
    stroke: &MultiresStrokeSpec,
) -> Result<(), String> {
    if stroke.points.is_empty() {
        return Err("sculpt stroke contains no points".to_string());
    }
    let alpha = resolve_alpha(&stroke.alpha)?;
    let dabs = resample_stroke(stroke);
    if dabs.is_empty() {
        return Err("sculpt stroke produced no dabs".to_string());
    }
    let max_level = sculpt.max_level();
    let level = stroke.level.min(max_level);
    let Some(lvl) = sculpt.level(level) else {
        return Ok(());
    };
    let mut positions = lvl.positions.clone();
    let faces = lvl.faces.clone();
    let mut total = vec![Vec3::ZERO; positions.len()];
    // Strength is authored per stroke. Scale each dab by spacing so a dense
    // resample does not stack the same displacement dozens of times.
    let dab_strength = stroke.strength * stroke.spacing.abs().clamp(0.08, 1.5);
    for dab in &dabs {
        accumulate_dab(
            &mut positions,
            &mut total,
            &faces,
            stroke.brush,
            dab_strength,
            dab,
            &alpha,
        );
        if let Some(axis) = stroke.mirror {
            if dab.center.dot(axis_unit(axis)).abs() <= 1e-5 {
                continue;
            }
            let mut mirrored = dab.clone();
            mirrored.center = mirror_point(dab.center, axis);
            mirrored.tangent = mirror_point(dab.tangent, axis);
            accumulate_dab(
                &mut positions,
                &mut total,
                &faces,
                stroke.brush,
                dab_strength,
                &mirrored,
                &alpha,
            );
        }
    }
    sculpt.apply_world_deltas(level, &total);
    Ok(())
}

/// Decodes a PNG into a [`StrokeAlpha::Image`].
pub fn load_grayscale_alpha_png(path: impl AsRef<Path>) -> Result<StrokeAlpha, String> {
    let path = path.as_ref();
    let bytes =
        fs::read(path).map_err(|e| format!("failed to read alpha '{}': {e}", path.display()))?;
    decode_grayscale_alpha_png(&bytes)
        .map_err(|e| format!("failed to decode alpha '{}': {e}", path.display()))
}

/// Decodes PNG bytes into a grayscale [`StrokeAlpha::Image`].
pub fn decode_grayscale_alpha_png(bytes: &[u8]) -> Result<StrokeAlpha, String> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG header: {e}"))?;
    let buf_len = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG alpha output buffer size overflowed".to_string())?;
    let mut buf = vec![0; buf_len];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG frame: {e}"))?;
    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 {
        return Err("PNG alpha dimensions must be non-zero".to_string());
    }
    let frame = &buf[..info.buffer_size()];
    let samples: Vec<f32> = match (info.color_type, info.bit_depth) {
        (png::ColorType::Grayscale, png::BitDepth::Eight) => {
            frame.iter().map(|&v| f32::from(v) / 255.0).collect()
        }
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => frame
            .as_chunks::<2>()
            .0
            .iter()
            .map(|px| f32::from(px[0]) / 255.0)
            .collect(),
        (png::ColorType::Rgb, png::BitDepth::Eight) => frame
            .as_chunks::<3>()
            .0
            .iter()
            .map(|px| luminance(px[0], px[1], px[2]))
            .collect(),
        (png::ColorType::Rgba, png::BitDepth::Eight) => frame
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| luminance(px[0], px[1], px[2]))
            .collect(),
        other => {
            return Err(format!(
                "unsupported PNG alpha format {other:?}; use 8-bit grayscale, RGB, or RGBA"
            ));
        }
    };
    let expected = (width as usize).saturating_mul(height as usize);
    if samples.len() != expected {
        return Err(format!(
            "PNG alpha sample count {} does not match {width}x{height}",
            samples.len()
        ));
    }
    Ok(StrokeAlpha::Image {
        width,
        height,
        samples,
    })
}

fn resolve_alpha(alpha: &StrokeAlpha) -> Result<StrokeAlpha, String> {
    match alpha {
        StrokeAlpha::ImagePath { path } => load_grayscale_alpha_png(path),
        other => Ok(other.clone()),
    }
}

#[derive(Clone, Debug)]
struct Dab {
    center: Vec3,
    tangent: Vec3,
    radius: f32,
    pressure: f32,
}

fn resample_stroke(stroke: &MultiresStrokeSpec) -> Vec<Dab> {
    let points = sanitize_points(&stroke.points);
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        let p = points[0];
        return vec![Dab {
            center: p.position,
            tangent: Vec3::Y,
            radius: p.radius,
            pressure: p.pressure,
        }];
    }

    let samples = match stroke.curve {
        StrokeCurveKind::Polyline => sample_polyline(&points, 8),
        StrokeCurveKind::Spline => sample_spline(&points, 8),
    };
    if samples.is_empty() {
        return Vec::new();
    }

    let spacing_frac = stroke.spacing.abs().clamp(0.08, 1.5);
    let mut dabs = Vec::new();
    let mut carry = 0.0;
    dabs.push(samples[0].clone());
    for window in samples.windows(2) {
        let a = &window[0];
        let b = &window[1];
        let delta = b.center - a.center;
        let dist = delta.length();
        if dist <= 1e-8 {
            continue;
        }
        let dir = delta / dist;
        let dab_extent = 0.5 * (a.radius + b.radius);
        let step = (dab_extent * spacing_frac).max(1e-4);
        let mut traveled = step - carry;
        while traveled <= dist {
            let t = (traveled / dist).clamp(0.0, 1.0);
            dabs.push(Dab {
                center: a.center.lerp(b.center, t),
                tangent: dir,
                radius: a.radius + (b.radius - a.radius) * t,
                pressure: a.pressure + (b.pressure - a.pressure) * t,
            });
            traveled += step;
        }
        carry = dist - (traveled - step);
    }
    if let Some(last) = samples.last() {
        if dabs
            .last()
            .is_none_or(|d| d.center.distance(last.center) > 1e-5)
        {
            dabs.push(last.clone());
        }
    }
    dabs
}

fn sanitize_points(points: &[StrokePoint]) -> Vec<StrokePoint> {
    points
        .iter()
        .copied()
        .filter(|p| p.position.is_finite() && p.radius.is_finite() && p.radius > 1e-6)
        .map(|p| StrokePoint {
            position: p.position,
            radius: p.radius.abs(),
            pressure: p.pressure.clamp(0.0, 1.0),
        })
        .collect()
}

fn sample_polyline(points: &[StrokePoint], subdiv: usize) -> Vec<Dab> {
    let subdiv = subdiv.max(1);
    let mut out = Vec::new();
    for (i, window) in points.windows(2).enumerate() {
        let a = window[0];
        let b = window[1];
        let tangent = (b.position - a.position).normalize_or(Vec3::Y);
        for s in 0..subdiv {
            if i > 0 && s == 0 {
                continue;
            }
            let t = s as f32 / subdiv as f32;
            out.push(Dab {
                center: a.position.lerp(b.position, t),
                tangent,
                radius: a.radius + (b.radius - a.radius) * t,
                pressure: a.pressure + (b.pressure - a.pressure) * t,
            });
        }
    }
    if let Some(last) = points.last() {
        let tangent = out.last().map(|d| d.tangent).unwrap_or(Vec3::Y);
        out.push(Dab {
            center: last.position,
            tangent,
            radius: last.radius,
            pressure: last.pressure,
        });
    }
    out
}

fn sample_spline(points: &[StrokePoint], subdiv: usize) -> Vec<Dab> {
    let subdiv = subdiv.max(1);
    let n = points.len();
    let mut out = Vec::new();
    for i in 0..n - 1 {
        let p0 = points[i.saturating_sub(1)];
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = points[(i + 2).min(n - 1)];
        for s in 0..subdiv {
            if i > 0 && s == 0 {
                continue;
            }
            let t = s as f32 / subdiv as f32;
            let center = catmull_rom(p0.position, p1.position, p2.position, p3.position, t);
            let ahead = catmull_rom(
                p0.position,
                p1.position,
                p2.position,
                p3.position,
                (t + 0.02).min(1.0),
            );
            out.push(Dab {
                center,
                tangent: (ahead - center).normalize_or(Vec3::Y),
                radius: p1.radius + (p2.radius - p1.radius) * t,
                pressure: p1.pressure + (p2.pressure - p1.pressure) * t,
            });
        }
    }
    if let Some(last) = points.last() {
        let tangent = out.last().map(|d| d.tangent).unwrap_or(Vec3::Y);
        out.push(Dab {
            center: last.position,
            tangent,
            radius: last.radius,
            pressure: last.pressure,
        });
    }
    out
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((p1 * 2.0)
        + (p2 - p0) * t
        + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
        + (-p0 + p1 * 3.0 - p2 * 3.0 + p3) * t3)
}

fn accumulate_dab(
    positions: &mut [Vec3],
    total: &mut [Vec3],
    faces: &[[u32; 3]],
    brush: SculptBrushKind,
    strength: f32,
    dab: &Dab,
    alpha: &StrokeAlpha,
) {
    let radius = dab.radius.abs();
    if radius <= 1e-6 || dab.pressure <= 1e-6 {
        return;
    }
    let flat = flatten_faces(faces);
    let normals = compute_smooth_vertex_normals(positions, &flat);
    let rings = neighbor_rings(positions.len(), faces);
    let (brush_u, brush_v, brush_n) = dab_frame(dab, positions, &normals, radius);

    let mut influenced = Vec::new();
    let mut plane_p = Vec3::ZERO;
    let mut plane_n = Vec3::ZERO;
    let mut plane_w = 0.0;
    for (i, &pos) in positions.iter().enumerate() {
        let offset = pos - dab.center;
        if offset.length() < radius {
            let w = dab_weight(brush, offset, radius, brush_u, brush_v, alpha);
            if w.abs() > 1e-8 {
                influenced.push((i, w));
                let aw = w.abs();
                plane_p += pos * aw;
                plane_n += normals[i] * aw;
                plane_w += aw;
            }
        }
    }
    if influenced.is_empty() {
        return;
    }
    if plane_w > 1e-8 {
        plane_p /= plane_w;
        plane_n = plane_n.normalize_or(brush_n);
    } else {
        plane_p = dab.center;
        plane_n = brush_n;
    }

    let mag = strength * dab.pressure;
    let cap = (strength.abs() * 2.4).max(radius * 0.55);
    for (i, weight) in influenced {
        let pos = positions[i];
        let n = normals[i];
        let w = weight;
        let mut delta = match brush {
            SculptBrushKind::Inflate => n * mag * w,
            SculptBrushKind::Clay => {
                let dist = (pos - plane_p).dot(plane_n);
                let flatten = -plane_n * dist * 0.06 * w.abs().clamp(0.0, 1.0);
                flatten + n * mag * w
            }
            SculptBrushKind::Pinch => pinch_delta(pos, dab.center, n, mag * w, radius),
            SculptBrushKind::Crease => {
                let bite = mag.abs() * w.abs();
                pinch_delta(pos, dab.center, n, bite * 0.55, radius) - n * bite * 1.25
            }
            SculptBrushKind::Smooth => {
                let blend = (mag.abs() * w.abs()).clamp(0.0, 1.0);
                let avg = neighbor_average(positions, &rings[i], pos);
                (avg - pos) * blend
            }
            SculptBrushKind::Flatten => {
                let blend = (mag.abs() * w.abs()).clamp(0.0, 1.0);
                let dist = (pos - plane_p).dot(plane_n);
                -plane_n * dist * blend
            }
        };
        let len = delta.length();
        if len > cap {
            delta *= cap / len;
        }
        positions[i] += delta;
        total[i] += delta;
    }
}

fn pinch_delta(pos: Vec3, center: Vec3, normal: Vec3, amount: f32, radius: f32) -> Vec3 {
    let to_center = center - pos;
    let tangent = to_center - normal * to_center.dot(normal);
    tangent.normalize_or_zero() * amount * radius
}

fn dab_weight(
    brush: SculptBrushKind,
    offset: Vec3,
    radius: f32,
    brush_u: Vec3,
    brush_v: Vec3,
    alpha: &StrokeAlpha,
) -> f32 {
    let inv = 1.0 / radius;
    let u = offset.dot(brush_u) * inv;
    let v = offset.dot(brush_v) * inv;
    brush_falloff(brush, u, v) * sample_alpha(alpha, u, v)
}

fn brush_falloff(brush: SculptBrushKind, u: f32, v: f32) -> f32 {
    match brush {
        SculptBrushKind::Crease | SculptBrushKind::Pinch => {
            // Tight across the stroke so the groove stays a sharp line.
            let across = u / 0.38;
            let along = v;
            let e = across * across + along * along;
            if e >= 1.0 {
                return 0.0;
            }
            (1.0 - e.sqrt()).powi(4)
        }
        SculptBrushKind::Clay => {
            let r2 = u * u + v * v;
            if r2 >= 1.0 {
                return 0.0;
            }
            let r = r2.sqrt();
            let t = (1.0 - r).clamp(0.0, 1.0);
            let rim = t * t * (3.0 - 2.0 * t);
            rim * (0.42 + 0.58 * (1.0 - r2))
        }
        _ => {
            let r2 = u * u + v * v;
            if r2 >= 1.0 {
                return 0.0;
            }
            (1.0 - r2) * (1.0 - r2)
        }
    }
}

fn sample_alpha(alpha: &StrokeAlpha, u: f32, v: f32) -> f32 {
    match alpha {
        StrokeAlpha::SoftDome | StrokeAlpha::ImagePath { .. } => 1.0,
        StrokeAlpha::Wrinkle {
            frequency,
            angle_radians,
        } => {
            let freq = frequency.abs().max(0.5);
            let (s, c) = angle_radians.sin_cos();
            let coord = u * c + v * s;
            (coord * freq * PI).sin()
        }
        StrokeAlpha::Crack { seed } => {
            let wander = hash_noise(*seed, v * 3.7) * 0.22;
            let dist = (u - wander).abs();
            let crack = (1.0 - (dist / 0.12).clamp(0.0, 1.0)).powi(2);
            let ridge = (1.0 - ((dist - 0.18) / 0.10).abs().clamp(0.0, 1.0)) * 0.25;
            -crack + ridge
        }
        StrokeAlpha::Pore { frequency } => {
            let freq = frequency.abs().max(1.0);
            let n = hash_noise_2(u * freq, v * freq);
            let pits = ((u * freq * PI).cos() * (v * freq * PI).cos()).max(0.0);
            -(pits * pits) * (0.55 + 0.45 * n)
        }
        StrokeAlpha::Scar => {
            let ridge = (1.0 - (u / 0.28).abs().clamp(0.0, 1.0)).powi(2);
            let taper = (1.0 - v.abs().clamp(0.0, 1.0)).powf(0.35);
            let nick = 0.85 + 0.15 * (v * 17.0).sin();
            ridge * taper * nick
        }
        StrokeAlpha::Image {
            width,
            height,
            samples,
        } => sample_image(*width, *height, samples, u, v),
    }
    .clamp(-1.5, 1.5)
}

fn sample_image(width: u32, height: u32, samples: &[f32], u: f32, v: f32) -> f32 {
    if width == 0 || height == 0 || samples.len() != (width as usize) * (height as usize) {
        return 1.0;
    }
    let x = ((u * 0.5 + 0.5) * (width.saturating_sub(1) as f32)).clamp(0.0, width as f32 - 1.0);
    let y = ((v * 0.5 + 0.5) * (height.saturating_sub(1) as f32)).clamp(0.0, height as f32 - 1.0);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let at = |ix: u32, iy: u32| samples[(iy as usize) * (width as usize) + ix as usize];
    let a = at(x0, y0);
    let b = at(x1, y0);
    let c = at(x0, y1);
    let d = at(x1, y1);
    let top = a + (b - a) * tx;
    let bot = c + (d - c) * tx;
    top + (bot - top) * ty
}

fn dab_frame(dab: &Dab, positions: &[Vec3], normals: &[Vec3], radius: f32) -> (Vec3, Vec3, Vec3) {
    let mut avg_n = Vec3::ZERO;
    for (i, &pos) in positions.iter().enumerate() {
        if (pos - dab.center).length_squared() < radius * radius {
            avg_n += normals[i];
        }
    }
    let n = avg_n.normalize_or(Vec3::Y);
    let mut tangent = dab.tangent - n * dab.tangent.dot(n);
    if tangent.length_squared() < 1e-10 {
        let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        tangent = helper.cross(n);
    }
    let v = tangent.normalize_or(Vec3::Z);
    let u = n.cross(v).normalize_or(Vec3::X);
    (u, v, n)
}

fn neighbor_rings(count: usize, faces: &[[u32; 3]]) -> Vec<Vec<u32>> {
    let mut rings = vec![Vec::new(); count];
    for &[a, b, c] in faces {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if (u as usize) < count && (v as usize) < count {
                push_unique(&mut rings[u as usize], v);
                push_unique(&mut rings[v as usize], u);
            }
        }
    }
    rings
}

fn neighbor_average(positions: &[Vec3], ring: &[u32], fallback: Vec3) -> Vec3 {
    if ring.is_empty() {
        return fallback;
    }
    let mut acc = Vec3::ZERO;
    let mut n = 0.0;
    for &idx in ring {
        if let Some(&p) = positions.get(idx as usize) {
            acc += p;
            n += 1.0;
        }
    }
    if n > 0.0 {
        acc / n
    } else {
        fallback
    }
}

fn push_unique(list: &mut Vec<u32>, value: u32) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn axis_unit(axis: SymmetryAxis) -> Vec3 {
    match axis {
        SymmetryAxis::X => Vec3::X,
        SymmetryAxis::Y => Vec3::Y,
        SymmetryAxis::Z => Vec3::Z,
    }
}

fn mirror_point(p: Vec3, axis: SymmetryAxis) -> Vec3 {
    match axis {
        SymmetryAxis::X => Vec3::new(-p.x, p.y, p.z),
        SymmetryAxis::Y => Vec3::new(p.x, -p.y, p.z),
        SymmetryAxis::Z => Vec3::new(p.x, p.y, -p.z),
    }
}

fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

fn hash_noise(seed: u32, x: f32) -> f32 {
    let n = hash_u32(seed ^ x.to_bits());
    (n as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn hash_noise_2(x: f32, y: f32) -> f32 {
    let n = hash_u32(x.to_bits() ^ y.to_bits().rotate_left(13));
    n as f32 / u32::MAX as f32
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdf_sculpt::ExtractedMesh;

    fn unit_box_sculpt(levels: usize) -> MultiresSculpt {
        let positions = vec![
            Vec3::new(-0.5, -0.5, -0.5),
            Vec3::new(0.5, -0.5, -0.5),
            Vec3::new(0.5, 0.5, -0.5),
            Vec3::new(-0.5, 0.5, -0.5),
            Vec3::new(-0.5, -0.5, 0.5),
            Vec3::new(0.5, -0.5, 0.5),
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(-0.5, 0.5, 0.5),
        ];
        let faces = vec![
            [0, 1, 2],
            [0, 2, 3],
            [4, 6, 5],
            [4, 7, 6],
            [0, 4, 5],
            [0, 5, 1],
            [3, 2, 6],
            [3, 6, 7],
            [0, 3, 7],
            [0, 7, 4],
            [1, 5, 6],
            [1, 6, 2],
        ];
        let mut sculpt = MultiresSculpt::from_triangles(positions, faces);
        for _ in 0..levels {
            sculpt
                .try_add_subdivision_level(crate::sculpt_surface::DEFAULT_SCULPT_VERTEX_BUDGET)
                .expect("unit-box stroke tests stay inside the vertex budget");
        }
        sculpt
    }

    fn max_disp(before: &ExtractedMesh, after: &ExtractedMesh) -> f32 {
        before
            .positions
            .iter()
            .zip(&after.positions)
            .map(|(a, b)| a.distance(*b))
            .fold(0.0, f32::max)
    }

    fn stroke_on_front(brush: SculptBrushKind, mirror: Option<SymmetryAxis>) -> MultiresStrokeSpec {
        MultiresStrokeSpec {
            brush,
            curve: StrokeCurveKind::Spline,
            points: vec![
                StrokePoint {
                    position: Vec3::new(-0.15, -0.2, 0.5),
                    radius: 0.18,
                    pressure: 1.0,
                },
                StrokePoint {
                    position: Vec3::new(0.0, 0.0, 0.5),
                    radius: 0.20,
                    pressure: 0.9,
                },
                StrokePoint {
                    position: Vec3::new(0.15, 0.2, 0.5),
                    radius: 0.16,
                    pressure: 0.8,
                },
            ],
            strength: match brush {
                SculptBrushKind::Smooth | SculptBrushKind::Flatten => 0.65,
                SculptBrushKind::Crease => 0.05,
                _ => 0.06,
            },
            spacing: 0.35,
            alpha: StrokeAlpha::SoftDome,
            mirror,
            level: 2,
        }
    }

    #[test]
    fn each_brush_displaces_the_fine_mesh() {
        for brush in [
            SculptBrushKind::Clay,
            SculptBrushKind::Inflate,
            SculptBrushKind::Pinch,
            SculptBrushKind::Crease,
            SculptBrushKind::Smooth,
            SculptBrushKind::Flatten,
        ] {
            let mut sculpt = unit_box_sculpt(2);
            if brush == SculptBrushKind::Smooth || brush == SculptBrushKind::Flatten {
                apply_stroke(
                    &mut sculpt,
                    &stroke_on_front(SculptBrushKind::Inflate, None),
                )
                .unwrap();
            }
            let before = sculpt.active_mesh(2);
            apply_stroke(&mut sculpt, &stroke_on_front(brush, None)).unwrap();
            let after = sculpt.active_mesh(2);
            let disp = max_disp(&before, &after);
            assert!(
                disp > 1e-4,
                "{brush:?} should move the surface, max_disp={disp}"
            );
        }
    }

    #[test]
    fn crease_stays_narrow_and_deep_across_the_stroke() {
        let mut sculpt = unit_box_sculpt(3);
        let rest = sculpt.active_mesh(3);
        let front_z = rest.positions.iter().map(|p| p.z).fold(0.0_f32, f32::max);
        let mut stroke = stroke_on_front(SculptBrushKind::Crease, None);
        stroke.alpha = StrokeAlpha::SoftDome;
        stroke.strength = 0.24;
        stroke.points = vec![
            StrokePoint {
                position: Vec3::new(0.0, -0.18, front_z),
                radius: 0.07,
                pressure: 1.0,
            },
            StrokePoint {
                position: Vec3::new(0.0, 0.18, front_z),
                radius: 0.07,
                pressure: 1.0,
            },
        ];
        apply_stroke(&mut sculpt, &stroke).unwrap();
        let after = sculpt.active_mesh(3);

        let mut near = 0.0_f32;
        let mut far = 0.0_f32;
        for (a, b) in rest.positions.iter().zip(&after.positions) {
            if a.z < front_z - 0.05 {
                continue;
            }
            let moved = a.distance(*b);
            let dist_to_line = a.x.abs();
            if dist_to_line < 0.05 {
                near = near.max(moved);
            } else if dist_to_line > 0.12 {
                far = far.max(moved);
            }
        }
        assert!(
            near > 0.01,
            "crease should cut a readable groove, near_move={near}"
        );
        assert!(
            far < near * 0.45,
            "crease should stay narrow: near={near} far={far}"
        );
    }

    #[test]
    fn clay_buildup_stays_smooth_on_a_dense_box() {
        let mut sculpt = unit_box_sculpt(3);
        let rest = sculpt.active_mesh(3);
        let front_z = rest.positions.iter().map(|p| p.z).fold(0.0_f32, f32::max);
        let stroke = MultiresStrokeSpec {
            brush: SculptBrushKind::Clay,
            curve: StrokeCurveKind::Spline,
            points: vec![
                StrokePoint {
                    position: Vec3::new(0.0, -0.12, front_z),
                    radius: 0.22,
                    pressure: 1.0,
                },
                StrokePoint {
                    position: Vec3::new(0.0, 0.12, front_z),
                    radius: 0.22,
                    pressure: 1.0,
                },
            ],
            strength: 0.05,
            spacing: 0.22,
            alpha: StrokeAlpha::SoftDome,
            mirror: None,
            level: 3,
        };
        apply_stroke(&mut sculpt, &stroke).unwrap();
        let after = sculpt.active_mesh(3);
        let mut max_move = 0.0_f32;
        let mut max_jump = 0.0_f32;
        for (a, b) in rest.positions.iter().zip(&after.positions) {
            max_move = max_move.max(a.distance(*b));
        }
        for face in rest.indices.as_chunks::<3>().0 {
            for edge in [(face[0], face[1]), (face[1], face[2]), (face[2], face[0])] {
                let da = rest.positions[edge.0 as usize].distance(after.positions[edge.0 as usize]);
                let db = rest.positions[edge.1 as usize].distance(after.positions[edge.1 as usize]);
                max_jump = max_jump.max((da - db).abs());
            }
        }
        assert!(
            max_move > 0.01 && max_move < 0.35,
            "clay should raise a bounded mass, max_move={max_move}"
        );
        assert!(
            max_jump < max_move,
            "clay should not tear neighboring vertices apart, max_jump={max_jump} max_move={max_move}"
        );
    }

    fn moved_count(
        before: &ExtractedMesh,
        after: &ExtractedMesh,
        pred: impl Fn(Vec3) -> bool,
    ) -> usize {
        before
            .positions
            .iter()
            .zip(&after.positions)
            .filter(|(a, b)| pred(**a) && a.distance(**b) > 1e-4)
            .count()
    }

    #[test]
    fn mirror_x_copies_an_asymmetric_stroke() {
        let mut stroke = stroke_on_front(SculptBrushKind::Inflate, None);
        for p in &mut stroke.points {
            p.position.x += 0.28;
        }

        let rest = unit_box_sculpt(2).active_mesh(2);

        let mut asymmetric = unit_box_sculpt(2);
        apply_stroke(&mut asymmetric, &stroke).unwrap();
        let mesh = asymmetric.active_mesh(2);
        let left_moved = moved_count(&rest, &mesh, |p| p.x < -0.12);
        let right_moved = moved_count(&rest, &mesh, |p| p.x > 0.12);
        assert!(
            right_moved > 0 && left_moved == 0,
            "unmirrored +X stroke should stay on the right: left_moved={left_moved} right_moved={right_moved}"
        );

        stroke.mirror = Some(SymmetryAxis::X);
        let mut mirrored = unit_box_sculpt(2);
        apply_stroke(&mut mirrored, &stroke).unwrap();
        let mesh = mirrored.active_mesh(2);
        let left_moved = moved_count(&rest, &mesh, |p| p.x < -0.12);
        let right_moved = moved_count(&rest, &mesh, |p| p.x > 0.12);
        assert!(
            left_moved > 0 && right_moved > 0,
            "mirrored stroke should move both sides: left_moved={left_moved} right_moved={right_moved}"
        );
    }

    #[test]
    fn procedural_alphas_are_finite_inside_the_disk() {
        let alphas = [
            StrokeAlpha::SoftDome,
            StrokeAlpha::Wrinkle {
                frequency: 5.0,
                angle_radians: 0.4,
            },
            StrokeAlpha::Crack { seed: 7 },
            StrokeAlpha::Pore { frequency: 6.0 },
            StrokeAlpha::Scar,
        ];
        for alpha in &alphas {
            let w = sample_alpha(alpha, 0.1, -0.2);
            assert!(w.is_finite(), "{alpha:?} produced {w}");
        }
        assert_eq!(
            dab_weight(
                SculptBrushKind::Inflate,
                Vec3::new(2.0, 0.0, 0.0),
                1.0,
                Vec3::X,
                Vec3::Y,
                &StrokeAlpha::SoftDome
            ),
            0.0
        );
    }

    #[test]
    fn grayscale_png_alpha_loads_and_modulates_a_stroke() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 4, 4);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[0, 0, 0, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0])
                .unwrap();
        }
        let alpha = decode_grayscale_alpha_png(&png_bytes).unwrap();
        match &alpha {
            StrokeAlpha::Image {
                width,
                height,
                samples,
            } => {
                assert_eq!((*width, *height), (4, 4));
                assert!(samples[5] > 0.9);
                assert!(samples[0] < 0.1);
            }
            other => panic!("expected image alpha, got {other:?}"),
        }

        let mut sculpt = unit_box_sculpt(2);
        let before = sculpt.active_mesh(2);
        let mut stroke = stroke_on_front(SculptBrushKind::Inflate, None);
        stroke.alpha = alpha;
        apply_stroke(&mut sculpt, &stroke).unwrap();
        let after = sculpt.active_mesh(2);
        assert!(max_disp(&before, &after) > 1e-4);
    }

    #[test]
    fn polyline_and_spline_both_resample() {
        let mut stroke = stroke_on_front(SculptBrushKind::Inflate, None);
        stroke.curve = StrokeCurveKind::Polyline;
        assert!(resample_stroke(&stroke).len() >= 3);
        stroke.curve = StrokeCurveKind::Spline;
        assert!(resample_stroke(&stroke).len() >= 3);
    }
}
