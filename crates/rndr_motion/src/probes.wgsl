// Local L1 spherical-harmonic irradiance and box-projected specular reflection probes.
//
// Designed to be concatenated into `viewport.wgsl` right after `lamps.wgsl`.
// Zero dependencies on other shader modules and zero identifier collisions across
// `viewport.wgsl`, `lights.wgsl`, `lamps.wgsl`, `csm.wgsl`, `sky.wgsl`, and `tonemap.wgsl`.
//
// `ProbesUniform` layout (580 f32s = 2320 bytes, 16-byte aligned):
// - floats   0..4   (bytes    0..16):   `header: vec4<f32>` (`x = count`, `yzw = 0`)
// - floats   4..580 (bytes   16..2320): `items: array<LocalProbeGpu, 16>` (36 f32s = 144 bytes each)

const LP_MAX_PROBES: u32 = 16u;

struct LocalProbeGpu {
    // xyz: world-space probe center, w: diffuse irradiance intensity (>= 0).
    pos_intensity: vec4<f32>,
    // xyz: influence box half-extents, w: smooth interior blend distance (>= 0.01).
    extents_blend: vec4<f32>,
    // xyz: L0 SH irradiance band (c0), w: specular reflection intensity (>= 0).
    sh0_spec_intensity: vec4<f32>,
    // xyz: L1 X SH irradiance band (cx), w: parallax flag (> 0.5 enables box projection).
    sh_x_parallax: vec4<f32>,
    // xyz: L1 Y SH irradiance band (cy), w: reserved.
    sh_y: vec4<f32>,
    // xyz: L1 Z SH irradiance band (cz), w: reserved.
    sh_z: vec4<f32>,
    // rgb: linear RGB specular tint color, w: reserved.
    spec_color: vec4<f32>,
    // xyz: influence box min corner (position - half_extents), w: reserved.
    box_min: vec4<f32>,
    // xyz: influence box max corner (position + half_extents), w: reserved.
    box_max: vec4<f32>,
}

struct ProbesUniform {
    // x: active probe count in [0, 16], yzw: reserved.
    header: vec4<f32>,
    items: array<LocalProbeGpu, 16>,
}

@group(0) @binding(13) var<uniform> local_probes: ProbesUniform;

struct LocalProbeOut {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
    weight: f32,
}

// Smooth [0, 1] box influence weight: 1.0 deep inside `ext - blend`, smoothly fading to
// 0.0 at the influence box boundary via cubic smoothstep, and exact 0.0 outside.
// Matches `probe_box_weight` in `probes.rs`.
fn lp_box_weight(world: vec3<f32>, pos: vec3<f32>, ext: vec3<f32>, blend: f32) -> f32 {
    if (ext.x <= 0.0 || ext.y <= 0.0 || ext.z <= 0.0) {
        return 0.0;
    }
    let rel = abs(world - pos);
    let d_in = ext - rel;
    if (min(d_in.x, min(d_in.y, d_in.z)) <= 0.0) {
        return 0.0;
    }
    let eff_blend = max(min(ext, vec3<f32>(max(blend, 0.01))), vec3<f32>(1e-4));
    let t = clamp(d_in / eff_blend, vec3<f32>(0.0), vec3<f32>(1.0));
    let s = t * t * (vec3<f32>(3.0) - 2.0 * t);
    return s.x * s.y * s.z;
}

// Evaluates L1 spherical-harmonic irradiance `max(c0 + cx*n.x + cy*n.y + cz*n.z, 0)`.
// Matches `eval_sh_l1` in `probes.rs`.
fn lp_eval_sh(p: LocalProbeGpu, dir: vec3<f32>) -> vec3<f32> {
    let dir_len = length(dir);
    let n = select(vec3<f32>(0.0), dir / max(dir_len, 1e-6), dir_len > 1e-6);
    let irr = p.sh0_spec_intensity.xyz
        + p.sh_x_parallax.xyz * n.x
        + p.sh_y.xyz * n.y
        + p.sh_z.xyz * n.z;
    return max(irr, vec3<f32>(0.0));
}

// Box-projected parallax-corrected reflection direction (Lagarde BPCEM).
fn lp_parallax_dir(
    world: vec3<f32>,
    refl: vec3<f32>,
    probe_pos: vec3<f32>,
    box_min: vec3<f32>,
    box_max: vec3<f32>,
) -> vec3<f32> {
    let safe_dir = vec3<f32>(
        select(refl.x, select(-1e-5, 1e-5, refl.x >= 0.0), abs(refl.x) < 1e-5),
        select(refl.y, select(-1e-5, 1e-5, refl.y >= 0.0), abs(refl.y) < 1e-5),
        select(refl.z, select(-1e-5, 1e-5, refl.z >= 0.0), abs(refl.z) < 1e-5),
    );
    let inv_dir = vec3<f32>(1.0) / safe_dir;
    let first_plane = (box_max - world) * inv_dir;
    let second_plane = (box_min - world) * inv_dir;
    let furthest_plane = max(first_plane, second_plane);
    let dist = min(furthest_plane.x, min(furthest_plane.y, furthest_plane.z));
    let hit_pos = world + refl * max(dist, 0.0);
    let corrected = hit_pos - probe_pos;
    let corr_len = length(corrected);
    return select(refl, corrected / max(corr_len, 1e-5), corr_len > 1e-5);
}

// Evaluates all active local SH diffuse and specular reflection probes at `world`.
fn eval_local_probes(
    world: vec3<f32>,
    n: vec3<f32>,
    refl: vec3<f32>,
    roughness: f32,
    ao: f32,
) -> LocalProbeOut {
    // RNDR Fold fast-path: skip probe loop entirely when no probes are active.
    if (local_probes.header.x < 0.5) {
        return LocalProbeOut(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    }

    let count = min(u32(local_probes.header.x + 0.5), LP_MAX_PROBES);
    let rough = clamp(roughness, 0.0, 1.0);
    let ao_clamped = clamp(ao, 0.0, 1.0);
    let refl_len = length(refl);
    let refl_unit = select(n, refl / max(refl_len, 1e-5), refl_len > 1e-5);
    let spec_scale = mix(1.0, 0.35, rough) * ao_clamped;

    var diff_sum = vec3<f32>(0.0);
    var spec_sum = vec3<f32>(0.0);
    var weight_sum = 0.0;

    for (var i: u32 = 0u; i < count; i += 1u) {
        // Index the bound uniform directly to avoid copying the full probe array per fragment.
        let p = local_probes.items[i];
        let pos = p.pos_intensity.xyz;
        let ext = p.extents_blend.xyz;
        let blend = p.extents_blend.w;
        let w = lp_box_weight(world, pos, ext, blend);
        if (w <= 0.0) {
            continue;
        }

        let intensity = max(p.pos_intensity.w, 0.0);
        let diff = lp_eval_sh(p, n) * intensity;

        var spec = vec3<f32>(0.0);
        let spec_intensity = max(p.sh0_spec_intensity.w, 0.0);
        if (spec_intensity > 0.0) {
            var spec_dir = refl_unit;
            if (p.sh_x_parallax.w > 0.5) {
                spec_dir = lp_parallax_dir(world, refl_unit, pos, p.box_min.xyz, p.box_max.xyz);
            }
            let spec_irr = lp_eval_sh(p, spec_dir);
            spec = spec_irr * p.spec_color.rgb * (spec_intensity * spec_scale);
        }

        diff_sum += diff * w;
        spec_sum += spec * w;
        weight_sum += w;
    }

    if (weight_sum > 1.0) {
        let inv_w = 1.0 / weight_sum;
        diff_sum *= inv_w;
        spec_sum *= inv_w;
    }

    return LocalProbeOut(diff_sum, spec_sum, min(weight_sum, 1.0));
}
