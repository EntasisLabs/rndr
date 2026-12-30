//! Multi-light PBR packing (point, spot, and rectangular area lights).
//!
//! Packs up to [`MAX_LOCAL_LIGHTS`] scene lights into a compact uniform buffer
//! matching `LightsUniform` in `lights.wgsl`.

use std::f32::consts::PI;

use glam::Vec3;

use crate::scene::{LocalLight, LocalLightKind};
use crate::viewport::linear;

/// Maximum number of local lights packed into a single `LightsUniform` UBO.
pub(crate) const MAX_LOCAL_LIGHTS: usize = 32;

/// Number of `f32` values per packed `LocalLightGpu` (5 × `vec4<f32>` = 80 bytes):
/// - `0..4`:   `pos_range` (`[x, y, z, range]`)
/// - `4..8`:   `color_intensity` (`[lin_r * intensity, lin_g * intensity, lin_b * intensity, kind_code]`)
/// - `8..12`:  `dir_inner` (Spot: `[dir.x, dir.y, dir.z, cos(inner)]`; Area: `[right.x, right.y, right.z, half_width]`)
/// - `12..16`: `extra_outer` (Spot: `[0, 0, 0, cos(outer)]`; Area: `[up.x, up.y, up.z, half_height]`)
/// - `16..20`: `area_normal` (Area: `[normal.x, normal.y, normal.z, 0.0]`; else `[0; 4]`)
pub(crate) const LOCAL_LIGHT_FLOATS: usize = 20;

/// Total `f32` count of `LightsUniform`: 4-float header (`[count, 0, 0, 0]`) +
/// [`MAX_LOCAL_LIGHTS`] × [`LOCAL_LIGHT_FLOATS`] = 644 floats (2576 bytes, 16-byte aligned).
pub(crate) const LIGHTS_UNIFORM_FLOATS: usize = 4 + MAX_LOCAL_LIGHTS * LOCAL_LIGHT_FLOATS;

const KIND_POINT: f32 = 0.0;
const KIND_SPOT: f32 = 1.0;
const KIND_AREA: f32 = 2.0;

/// A light that is drawn.
pub(crate) struct PackedLight {
    /// Where it is in [`Scene3d::lights`](crate::Scene3d::lights).
    pub original_index: usize,
    /// Brighter and nearer ones matter more.
    pub importance: f32,
    /// `LocalLightGpu` in `lights.wgsl`.
    pub data: [f32; LOCAL_LIGHT_FLOATS],
}

/// Epic / UE4 smooth windowed inverse-square distance attenuation.
///
/// Matches `ll_distance_attenuation` in `lights.wgsl`: returns `1.0` at `dist == 0`,
/// decreases monotonically with `dist`, and equals exact `0.0` for `dist >= range`
/// or non-finite / non-positive `range`.
#[cfg(test)]
pub(crate) fn smooth_distance_attenuation(dist: f32, range: f32) -> f32 {
    if !dist.is_finite() || !range.is_finite() || range <= 0.0 {
        return 0.0;
    }
    let d = dist.max(0.0);
    if d >= range {
        return 0.0;
    }
    let ratio = d / range;
    let ratio2 = ratio * ratio;
    let ratio4 = ratio2 * ratio2;
    let window = (1.0 - ratio4).clamp(0.0, 1.0);
    (window * window) / (d * d + 1.0)
}

/// Spotlight smooth angular cone attenuation: `smoothstep(cos_outer, cos_inner, cos_theta)^2`.
///
/// Matches `ll_spot_attenuation` in `lights.wgsl`: returns `1.0` inside the inner cone
/// (`cos_theta >= cos_inner`), `0.0` outside the outer cone (`cos_theta <= cos_outer`),
/// and a smooth squared Hermite transition between them.
#[cfg(test)]
pub(crate) fn spot_cone_attenuation(cos_theta: f32, cos_inner: f32, cos_outer: f32) -> f32 {
    if !cos_theta.is_finite() || !cos_inner.is_finite() || !cos_outer.is_finite() {
        return 0.0;
    }
    let span = cos_inner - cos_outer;
    if span <= 1e-5 {
        return if cos_theta >= cos_outer { 1.0 } else { 0.0 };
    }
    let t = ((cos_theta - cos_outer) / span).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    smooth * smooth
}

/// Converts and validates a single [`LocalLight`] into its 20-float GPU payload.
/// Returns `None` for zero-intensity, zero-range, non-finite, or degenerate lights.
fn pack_single_light(
    original_index: usize,
    light: &LocalLight,
    focus: Vec3,
) -> Option<PackedLight> {
    if !light.position.is_finite()
        || !light.intensity.is_finite()
        || light.intensity <= 0.0
        || !light.range.is_finite()
        || light.range <= 0.0
        || !light.color.r.is_finite()
        || !light.color.g.is_finite()
        || !light.color.b.is_finite()
    {
        return None;
    }

    let lin = linear(light.color);
    let rgb = [
        lin.x.max(0.0) * light.intensity,
        lin.y.max(0.0) * light.intensity,
        lin.z.max(0.0) * light.intensity,
    ];
    let pos_range = [
        light.position.x,
        light.position.y,
        light.position.z,
        light.range,
    ];

    let (kind_code, dir_inner, extra_outer, area_normal) = match light.kind {
        LocalLightKind::Point => (KIND_POINT, [0.0; 4], [0.0; 4], [0.0; 4]),
        LocalLightKind::Spot {
            direction,
            inner_cone,
            outer_cone,
        } => {
            if !direction.is_finite() || !inner_cone.is_finite() || !outer_cone.is_finite() {
                return None;
            }
            let dir = direction.try_normalize().unwrap_or(Vec3::NEG_Y);
            let inner = inner_cone.clamp(0.0, PI);
            let outer = outer_cone.clamp(inner, PI);
            (
                KIND_SPOT,
                [dir.x, dir.y, dir.z, inner.cos()],
                [0.0, 0.0, 0.0, outer.cos()],
                [0.0; 4],
            )
        }
        LocalLightKind::Area {
            right,
            up,
            width,
            height,
        } => {
            if !right.is_finite()
                || !up.is_finite()
                || !width.is_finite()
                || !height.is_finite()
                || width <= 0.0
                || height <= 0.0
            {
                return None;
            }
            // Safely orthonormalize `(right, up)` and recover a valid right-handed normal
            // even if inputs are unnormalized, zero, or collinear.
            let r_unit = right.try_normalize().unwrap_or(Vec3::X);
            let u_ortho = up - r_unit * up.dot(r_unit);
            let u_unit = u_ortho
                .try_normalize()
                .unwrap_or_else(|| r_unit.any_orthonormal_vector());
            let normal = r_unit.cross(u_unit).normalize_or_zero();
            (
                KIND_AREA,
                [r_unit.x, r_unit.y, r_unit.z, width * 0.5],
                [u_unit.x, u_unit.y, u_unit.z, height * 0.5],
                [normal.x, normal.y, normal.z, 0.0],
            )
        }
    };

    let mut data = [0.0_f32; LOCAL_LIGHT_FLOATS];
    data[0..4].copy_from_slice(&pos_range);
    data[4..8].copy_from_slice(&[rgb[0], rgb[1], rgb[2], kind_code]);
    data[8..12].copy_from_slice(&dir_inner);
    data[12..16].copy_from_slice(&extra_outer);
    data[16..20].copy_from_slice(&area_normal);

    let dist_sq = light.position.distance_squared(focus);
    let importance = light.intensity / (dist_sq + 1.0);
    Some(PackedLight {
        original_index,
        importance,
        data,
    })
}

/// Chooses and converts the scene [`LocalLight`]s that are drawn.
///
/// - Converts authored sRGB [`Color`](rndr_core::Color) to linear RGB matching `viewport.rs`.
/// - Filters out lights with zero/negative intensity, zero/negative range, or non-finite parameters.
/// - When more than [`MAX_LOCAL_LIGHTS`] valid lights exist, prioritizes deterministically by
///   `intensity / (distance_squared(position, focus) + 1.0)` (breaking ties by original index).
pub(crate) fn choose_lights(lights: &[LocalLight], focus: Vec3) -> Vec<PackedLight> {
    let safe_focus = if focus.is_finite() { focus } else { Vec3::ZERO };
    let mut valid: Vec<PackedLight> = lights
        .iter()
        .enumerate()
        .filter_map(|(idx, light)| pack_single_light(idx, light, safe_focus))
        .collect();

    if valid.len() > MAX_LOCAL_LIGHTS {
        valid.sort_by(|a, b| {
            b.importance
                .total_cmp(&a.importance)
                .then_with(|| a.original_index.cmp(&b.original_index))
        });
        valid.truncate(MAX_LOCAL_LIGHTS);
    }
    valid
}

/// Packs chosen lights into a flat `f32` buffer matching `LightsUniform` in `lights.wgsl`.
/// Always returns exactly [`LIGHTS_UNIFORM_FLOATS`] floats (644 floats = 2576 bytes).
pub(crate) fn pack_lights(valid: &[PackedLight]) -> Vec<f32> {
    let mut out = vec![0.0_f32; LIGHTS_UNIFORM_FLOATS];
    out[0] = valid.len() as f32;
    for (slot, packed) in valid.iter().enumerate() {
        let base = 4 + slot * LOCAL_LIGHT_FLOATS;
        out[base..base + LOCAL_LIGHT_FLOATS].copy_from_slice(&packed.data);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::Color;

    fn pack_lights(lights: &[LocalLight], focus: Vec3) -> Vec<f32> {
        super::pack_lights(&choose_lights(lights, focus))
    }

    #[test]
    fn pack_lights_empty_and_uniform_size() {
        assert_eq!(MAX_LOCAL_LIGHTS, 32);
        assert_eq!(LOCAL_LIGHT_FLOATS, 20);
        assert_eq!(LIGHTS_UNIFORM_FLOATS, 644);

        let buf = pack_lights(&[], Vec3::ZERO);
        assert_eq!(buf.len(), LIGHTS_UNIFORM_FLOATS);
        assert_eq!(buf[0], 0.0);
        assert!(buf.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn pack_lights_filters_invalid_and_packs_all_kinds() {
        let srgb_mid = Color::rgb(0.5, 0.25, 1.0);
        let expected_lin = linear(srgb_mid);

        let lights = vec![
            // Valid point light.
            LocalLight::point(Vec3::new(1.0, 2.0, 3.0), srgb_mid, 4.0, 12.0),
            // Invalid: zero intensity.
            LocalLight::point(Vec3::ZERO, Color::WHITE, 0.0, 10.0),
            // Invalid: negative range.
            LocalLight::point(Vec3::ZERO, Color::WHITE, 5.0, -1.0),
            // Invalid: NaN position.
            LocalLight::point(Vec3::new(f32::NAN, 0.0, 0.0), Color::WHITE, 5.0, 10.0),
            // Invalid: NaN intensity.
            LocalLight::point(Vec3::ZERO, Color::WHITE, f32::NAN, 10.0),
            // Valid spot light with outer < inner (must clamp outer >= inner) & unnormalized dir.
            LocalLight {
                position: Vec3::new(0.0, 5.0, 0.0),
                color: Color::WHITE,
                intensity: 3.0,
                range: 15.0,
                shadows: true,
                kind: LocalLightKind::Spot {
                    direction: Vec3::new(0.0, -3.0, 0.0),
                    inner_cone: 0.6,
                    outer_cone: 0.2,
                },
            },
            // Invalid: degenerate zero-width area light.
            LocalLight::area(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                0.0,
                2.0,
                Color::WHITE,
                2.0,
                10.0,
            ),
            // Valid area light with collinear axes (must orthonormalize cleanly without NaN).
            LocalLight {
                position: Vec3::new(-2.0, 3.0, 1.0),
                color: Color::WHITE,
                intensity: 2.0,
                range: 8.0,
                shadows: true,
                kind: LocalLightKind::Area {
                    right: Vec3::new(2.0, 0.0, 0.0),
                    up: Vec3::new(5.0, 0.0, 0.0),
                    width: 4.0,
                    height: 2.0,
                },
            },
        ];

        let buf = pack_lights(&lights, Vec3::ZERO);
        assert_eq!(buf.len(), LIGHTS_UNIFORM_FLOATS);
        assert_eq!(buf[0], 3.0);

        // Slot 0: Point light.
        let p = &buf[4..24];
        assert_eq!(&p[0..4], &[1.0, 2.0, 3.0, 12.0]);
        assert!((p[4] - expected_lin.x * 4.0).abs() < 1e-5);
        assert!((p[5] - expected_lin.y * 4.0).abs() < 1e-5);
        assert!((p[6] - expected_lin.z * 4.0).abs() < 1e-5);
        assert_eq!(p[7], KIND_POINT);

        // Slot 1: Spot light (direction normalized, outer clamped >= inner).
        let s = &buf[24..44];
        assert_eq!(s[7], KIND_SPOT);
        assert!((Vec3::from_slice(&s[8..11]) - Vec3::NEG_Y).length() < 1e-5);
        assert!((s[11] - 0.6_f32.cos()).abs() < 1e-5);
        assert!((s[15] - 0.6_f32.cos()).abs() < 1e-5);

        // Slot 2: Area light with previously collinear axes -> orthonormal basis!
        let a = &buf[44..64];
        assert_eq!(a[7], KIND_AREA);
        let r = Vec3::from_slice(&a[8..11]);
        let u = Vec3::from_slice(&a[12..15]);
        let n = Vec3::from_slice(&a[16..19]);
        assert!((r.length() - 1.0).abs() < 1e-5);
        assert!((u.length() - 1.0).abs() < 1e-5);
        assert!((n.length() - 1.0).abs() < 1e-5);
        assert!(r.dot(u).abs() < 1e-5);
        assert!((r.cross(u) - n).length() < 1e-5);
        assert_eq!(a[11], 2.0); // half_width
        assert_eq!(a[15], 1.0); // half_height
    }

    #[test]
    fn pack_lights_prioritizes_top_32_by_importance_relative_to_focus() {
        let focus = Vec3::new(10.0, 0.0, 0.0);
        let mut lights = Vec::new();
        // 40 far, dim lights around origin.
        for i in 0..40 {
            lights.push(LocalLight::point(
                Vec3::new(-(i as f32) - 5.0, 0.0, 0.0),
                Color::WHITE,
                1.0,
                50.0,
            ));
        }
        // Two high-importance lights near focus, placed at the end of the slice.
        let near_bright =
            LocalLight::point(focus + Vec3::new(0.5, 0.0, 0.0), Color::WHITE, 20.0, 25.0);
        let near_medium =
            LocalLight::point(focus + Vec3::new(2.0, 0.0, 0.0), Color::WHITE, 10.0, 25.0);
        lights.push(near_medium);
        lights.push(near_bright);

        let buf = pack_lights(&lights, focus);
        assert_eq!(buf.len(), LIGHTS_UNIFORM_FLOATS);
        assert_eq!(buf[0], MAX_LOCAL_LIGHTS as f32);

        // Slot 0 must be `near_bright` (importance = 20 / 1.25 = 16.0).
        let slot0_pos = Vec3::from_slice(&buf[4..7]);
        assert!((slot0_pos - near_bright.position).length() < 1e-5);
        // Slot 1 must be `near_medium` (importance = 10 / 5.0 = 2.0).
        let slot1_pos = Vec3::from_slice(&buf[24..27]);
        assert!((slot1_pos - near_medium.position).length() < 1e-5);

        // Remaining 30 slots must be strictly non-increasing in importance.
        let mut prev_imp = f32::INFINITY;
        for slot in 0..MAX_LOCAL_LIGHTS {
            let base = 4 + slot * LOCAL_LIGHT_FLOATS;
            let pos = Vec3::from_slice(&buf[base..base + 3]);
            // Color is white -> linear intensity is stored directly in red channel.
            let intensity = buf[base + 4];
            let imp = intensity / (pos.distance_squared(focus) + 1.0);
            assert!(
                imp <= prev_imp + 1e-6,
                "slot {slot} importance {imp} exceeded previous {prev_imp}"
            );
            prev_imp = imp;
        }
    }

    #[test]
    fn epic_distance_attenuation_is_monotonic_and_exact_zero_at_range() {
        let range = 10.0;
        let at_zero = smooth_distance_attenuation(0.0, range);
        assert!((at_zero - 1.0).abs() < 1e-6);

        let mut prev = at_zero;
        for step in 1..100 {
            let d = (step as f32) * (range / 100.0);
            let a = smooth_distance_attenuation(d, range);
            assert!(
                a > 0.0 && a < prev,
                "expected strict decrease at d={d}: {a} vs {prev}"
            );
            prev = a;
        }

        assert_eq!(smooth_distance_attenuation(range, range), 0.0);
        assert_eq!(smooth_distance_attenuation(range + 0.001, range), 0.0);
        assert_eq!(smooth_distance_attenuation(1000.0, range), 0.0);
        assert_eq!(smooth_distance_attenuation(1.0, 0.0), 0.0);
        assert_eq!(smooth_distance_attenuation(1.0, -5.0), 0.0);
        assert_eq!(smooth_distance_attenuation(f32::NAN, range), 0.0);
    }

    #[test]
    fn spot_cone_attenuation_matches_inner_transition_and_outer_bounds() {
        let inner = 0.3_f32.cos();
        let outer = 0.8_f32.cos();

        // Inside inner cone -> exact 1.0.
        assert_eq!(spot_cone_attenuation(1.0, inner, outer), 1.0);
        assert_eq!(spot_cone_attenuation(inner, inner, outer), 1.0);

        // Outside outer cone -> exact 0.0.
        assert_eq!(spot_cone_attenuation(outer, inner, outer), 0.0);
        assert_eq!(spot_cone_attenuation(0.0, inner, outer), 0.0);
        assert_eq!(spot_cone_attenuation(-1.0, inner, outer), 0.0);

        // Strictly monotonic transition between outer and inner cones.
        let mut prev = 0.0;
        for step in 1..20 {
            let frac = step as f32 / 20.0;
            let cos_theta = outer + (inner - outer) * frac;
            let atten = spot_cone_attenuation(cos_theta, inner, outer);
            assert!(
                atten > prev && atten < 1.0,
                "expected strict increase at frac={frac}: {atten} vs {prev}"
            );
            prev = atten;
        }

        // Sharp cone (inner == outer) behaves cleanly without NaN.
        assert_eq!(spot_cone_attenuation(inner + 0.01, inner, inner), 1.0);
        assert_eq!(spot_cone_attenuation(inner - 0.01, inner, inner), 0.0);
        assert_eq!(spot_cone_attenuation(f32::NAN, inner, outer), 0.0);
    }

    #[test]
    fn lights_wgsl_parses_and_validates_standalone_and_combined() {
        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{wgpu, EffectContext, Exporter, GpuEffect, GpuEffects};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        struct CheckShader(Arc<AtomicBool>);
        impl GpuEffect for CheckShader {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                // 1. Validate standalone `lights.wgsl` calling `eval_local_lights`.
                let standalone = concat!(
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    r#"
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

@vertex
fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i), 0.0, 0.0, 1.0);
}

@fragment
fn test_fs() -> @location(0) vec4<f32> {
    let lit = eval_local_lights(
        vec3<f32>(0.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 0.6, 0.8),
        vec3<f32>(0.8, 0.7, 0.6),
        0.2,
        0.35,
        0.5,
        vec3<f32>(0.0, 1.0, 0.0),
        0.0,
        0.0,
    );
    return vec4<f32>(lit.diffuse + lit.specular, 1.0);
}
"#
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("lights-standalone-check"),
                        source: wgpu::ShaderSource::Wgsl(standalone.into()),
                    });

                // 2. Validate concatenation with `csm.wgsl` + `tonemap.wgsl` + `viewport.wgsl` + `sky.wgsl`
                //    for zero identifier collisions and clean Naga/wgpu validation.
                let combined = concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("lights-combined-check"),
                        source: wgpu::ShaderSource::Wgsl(combined.into()),
                    });
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let _gpu_guard = crate::test_gpu_lock();
        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckShader(Arc::clone(&validated)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, 8, 8, 1.0)
            .expect("headless export should succeed");
        assert!(validated.load(Ordering::SeqCst));
    }
}
