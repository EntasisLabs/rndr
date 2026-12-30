// Procedural/sculpted heightfield terrain, production PBR terrain material blending,
// and wind-animated instanced foliage.
// Concatenated after `csm.wgsl`, `tonemap.wgsl`, `viewport.wgsl`, and `sky.wgsl`.

struct TerrainMaterialUniform {
    // x: enabled (0.0 legacy / 1.0 PBR), y: terrain_size, z: blend_sharpness, w: triplanar_sharpness
    params0: vec4<f32>,
    // x: cliff_slope_start, y: cliff_slope_end, z: parallax_scale, w: anti_tiling
    params1: vec4<f32>,
    tile_scales: vec4<f32>,
    normal_strengths: vec4<f32>,
    roughness_scales: vec4<f32>,
    height_biases: vec4<f32>,
    tints: array<vec4<f32>, 4>,
}

// Group 1 bindings 1..=6 belong to terrain pipelines (`foliage_params` stays at @binding(0)).
@group(1) @binding(1) var<uniform> terrain_mat: TerrainMaterialUniform;
@group(1) @binding(2) var terrain_albedo_rough: texture_2d_array<f32>;
@group(1) @binding(3) var terrain_normal_height: texture_2d_array<f32>;
@group(1) @binding(4) var terrain_splat_tex: texture_2d<f32>;
@group(1) @binding(5) var terrain_mat_sampler: sampler;
@group(1) @binding(6) var terrain_splat_sampler: sampler;

struct TerrainVertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) roughness: f32,
}

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) roughness: f32,
}

struct TerrainGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) roughness: f32,
    @location(2) world: vec3<f32>,
}

struct TerrainLayerSample {
    albedo: vec3<f32>,
    roughness: f32,
    normal_ts: vec3<f32>,
    ao: f32,
    height: f32,
}

struct TerrainTriplanarSample {
    albedo: vec3<f32>,
    roughness: f32,
    world_normal: vec3<f32>,
    ao: f32,
}

struct TerrainPbrResult {
    albedo: vec3<f32>,
    roughness: f32,
    world_normal: vec3<f32>,
    ao: f32,
}

fn terrain_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

fn terrain_hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

fn terrain_hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn terrain_rot2(v: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
}

fn terrain_height_blend(splat: vec4<f32>, heights: vec4<f32>, sharpness: f32) -> vec4<f32> {
    let w_raw = max(splat, vec4<f32>(0.0));
    let w_sum = w_raw.x + w_raw.y + w_raw.z + w_raw.w;
    if w_sum <= 1e-6 {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    let w = w_raw / w_sum;
    let s = clamp(sharpness, 0.01, 1.0);
    let gate = clamp(w * 6.0, vec4<f32>(0.0), vec4<f32>(1.0));
    let h = clamp(heights, vec4<f32>(0.0), vec4<f32>(1.0));
    let score = w + h * gate;
    let max_score = max(max(score.x, score.y), max(score.z, score.w));
    let floor_v = max_score - s;
    let present = clamp(w * 100.0, vec4<f32>(0.0), vec4<f32>(1.0));
    let b = max(score - vec4<f32>(floor_v), vec4<f32>(0.0)) * present;
    let b_sum = b.x + b.y + b.z + b.w;
    if b_sum <= 1e-6 {
        return w;
    }
    return b / b_sum;
}

fn decode_terrain_normal_ts(nh_rg: vec2<f32>, strength: f32) -> vec3<f32> {
    let nxy = (nh_rg * 2.0 - vec2<f32>(1.0)) * clamp(strength, 0.0, 2.0);
    let nz = sqrt(max(1.0 - dot(nxy, nxy), 0.04));
    return normalize(vec3<f32>(nxy, nz));
}

// 8-step Parallax Occlusion Mapping raymarch with linear intersection refinement.
// Uses explicit `textureSampleGrad` derivatives so it runs cleanly in any control flow
// with full hardware anisotropic mip filtering.
fn pom_offset_layer(
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    layer: i32,
    view_ts: vec3<f32>,
    scale: f32,
) -> vec2<f32> {
    let vz = max(view_ts.z, 0.30);
    let max_offset = -(view_ts.xy / vz) * scale;
    let steps: i32 = 8;
    let step_layer = 1.0 / f32(steps);
    let step_uv = max_offset * step_layer;

    var cur_uv = uv;
    var cur_ray_h: f32 = 1.0;
    var cur_map_h =
        textureSampleGrad(terrain_normal_height, terrain_mat_sampler, cur_uv, layer, uv_dx, uv_dy).a;
    var prev_ray_h = cur_ray_h;
    var prev_map_h = cur_map_h;

    for (var i: i32 = 0; i < steps; i += 1) {
        if cur_map_h >= cur_ray_h {
            break;
        }
        prev_ray_h = cur_ray_h;
        prev_map_h = cur_map_h;
        cur_uv += step_uv;
        cur_ray_h -= step_layer;
        cur_map_h = textureSampleGrad(
            terrain_normal_height,
            terrain_mat_sampler,
            cur_uv,
            layer,
            uv_dx,
            uv_dy,
        )
        .a;
    }

    let after_d = cur_map_h - cur_ray_h;
    let before_d = prev_ray_h - prev_map_h;
    let denom = max(after_d + before_d, 1e-4);
    let weight = clamp(after_d / denom, 0.0, 1.0);
    return (cur_uv - step_uv * weight) - uv;
}

// Stochastic triangle/hex-grid anti-tiling sampler (Heitz / Inigo Quilez) with explicit
// rotated screen-space derivatives and height-weighted blending so transitions stay razor-sharp.
fn sample_layer_planar(
    layer: i32,
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    anti_tiling: f32,
    rot_span: f32,
) -> TerrainLayerSample {
    let idx = clamp(layer, 0, 3);
    let n_str = terrain_mat.normal_strengths[idx];

    if anti_tiling <= 0.001 {
        let ar = textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv, idx, uv_dx, uv_dy);
        let nh = textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv, idx, uv_dx, uv_dy);
        let albedo = terrain_srgb_to_linear(ar.rgb) * terrain_mat.tints[idx].rgb;
        let roughness = clamp(ar.a * terrain_mat.roughness_scales[idx], 0.04, 1.0);
        let normal_ts = decode_terrain_normal_ts(nh.rg, n_str);
        let ao = clamp(nh.b, 0.25, 1.0);
        let height = clamp(nh.a + terrain_mat.height_biases[idx], 0.0, 1.0);
        return TerrainLayerSample(albedo, roughness, normal_ts, ao, height);
    }

    // Equilateral simplex lattice (dual of hex tiling) scaled to ~1.5 tiles per cell.
    let grid_uv = uv * 0.68;
    let px = grid_uv.x - grid_uv.y * 0.57735027;
    let py = grid_uv.y * 1.15470054;
    let cell = floor(vec2<f32>(px, py));
    let frac = fract(vec2<f32>(px, py));
    let upper = frac.x > frac.y;

    let v0 = cell;
    let v1 = cell + vec2<f32>(1.0, 1.0);
    let v2 = select(cell + vec2<f32>(0.0, 1.0), cell + vec2<f32>(1.0, 0.0), upper);
    let bw_raw = select(
        vec3<f32>(1.0 - frac.y, frac.x, frac.y - frac.x),
        vec3<f32>(1.0 - frac.x, frac.y, frac.x - frac.y),
        upper,
    );

    // Tap 0
    let off0 = terrain_hash22(v0) * anti_tiling;
    let ang0 = (terrain_hash21(v0 + vec2<f32>(17.3, 41.9)) - 0.5) * rot_span * anti_tiling;
    let c0 = cos(ang0);
    let s0 = sin(ang0);
    let uv0 = terrain_rot2(uv, c0, s0) + off0;
    let dx0 = terrain_rot2(uv_dx, c0, s0);
    let dy0 = terrain_rot2(uv_dy, c0, s0);
    let ar0 = textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv0, idx, dx0, dy0);
    let nh0 = textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv0, idx, dx0, dy0);
    let n0_raw = decode_terrain_normal_ts(nh0.rg, n_str);
    let n0 = vec3<f32>(terrain_rot2(n0_raw.xy, c0, -s0), n0_raw.z);

    // Tap 1
    let off1 = terrain_hash22(v1) * anti_tiling;
    let ang1 = (terrain_hash21(v1 + vec2<f32>(17.3, 41.9)) - 0.5) * rot_span * anti_tiling;
    let c1 = cos(ang1);
    let s1 = sin(ang1);
    let uv1 = terrain_rot2(uv, c1, s1) + off1;
    let dx1 = terrain_rot2(uv_dx, c1, s1);
    let dy1 = terrain_rot2(uv_dy, c1, s1);
    let ar1 = textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv1, idx, dx1, dy1);
    let nh1 = textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv1, idx, dx1, dy1);
    let n1_raw = decode_terrain_normal_ts(nh1.rg, n_str);
    let n1 = vec3<f32>(terrain_rot2(n1_raw.xy, c1, -s1), n1_raw.z);

    // Tap 2
    let off2 = terrain_hash22(v2) * anti_tiling;
    let ang2 = (terrain_hash21(v2 + vec2<f32>(17.3, 41.9)) - 0.5) * rot_span * anti_tiling;
    let c2 = cos(ang2);
    let s2 = sin(ang2);
    let uv2 = terrain_rot2(uv, c2, s2) + off2;
    let dx2 = terrain_rot2(uv_dx, c2, s2);
    let dy2 = terrain_rot2(uv_dy, c2, s2);
    let ar2 = textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv2, idx, dx2, dy2);
    let nh2 = textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv2, idx, dx2, dy2);
    let n2_raw = decode_terrain_normal_ts(nh2.rg, n_str);
    let n2 = vec3<f32>(terrain_rot2(n2_raw.xy, c2, -s2), n2_raw.z);

    // Height-aware sharpened weights eliminate double-image ghosting at hex cell transitions.
    let w0_raw = bw_raw.x * bw_raw.x * bw_raw.x * (0.25 + nh0.a);
    let w1_raw = bw_raw.y * bw_raw.y * bw_raw.y * (0.25 + nh1.a);
    let w2_raw = bw_raw.z * bw_raw.z * bw_raw.z * (0.25 + nh2.a);
    let w_inv = 1.0 / max(w0_raw + w1_raw + w2_raw, 1e-5);
    let w0 = w0_raw * w_inv;
    let w1 = w1_raw * w_inv;
    let w2 = w2_raw * w_inv;

    let albedo = (terrain_srgb_to_linear(ar0.rgb) * w0
        + terrain_srgb_to_linear(ar1.rgb) * w1
        + terrain_srgb_to_linear(ar2.rgb) * w2)
        * terrain_mat.tints[idx].rgb;
    let rough_raw = ar0.a * w0 + ar1.a * w1 + ar2.a * w2;
    let roughness = clamp(rough_raw * terrain_mat.roughness_scales[idx], 0.04, 1.0);
    let normal_ts = normalize(n0 * w0 + n1 * w1 + n2 * w2);
    let ao = clamp(nh0.b * w0 + nh1.b * w1 + nh2.b * w2, 0.25, 1.0);
    let height_raw = nh0.a * w0 + nh1.a * w1 + nh2.a * w2;
    let height = clamp(height_raw + terrain_mat.height_biases[idx], 0.0, 1.0);
    return TerrainLayerSample(albedo, roughness, normal_ts, ao, height);
}

// Dual-tap horizontal anti-tiling for cliff walls that preserves horizontal sedimentary strata.
fn sample_cliff_axis_raw(
    uv: vec2<f32>,
    uv_dx: vec2<f32>,
    uv_dy: vec2<f32>,
    anti_tiling: f32,
) -> array<vec4<f32>, 2> {
    if anti_tiling <= 0.001 {
        let ar = textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv, 3, uv_dx, uv_dy);
        let nh = textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv, 3, uv_dx, uv_dy);
        return array<vec4<f32>, 2>(ar, nh);
    }

    let cell_x = floor(uv.x * 0.55);
    let fx = fract(uv.x * 0.55);
    let blend = smoothstep(0.20, 0.80, fx);
    let off_a = terrain_hash22(vec2<f32>(cell_x, 3.7)) * vec2<f32>(1.0, 0.28) * anti_tiling;
    let off_b = terrain_hash22(vec2<f32>(cell_x + 1.0, 3.7)) * vec2<f32>(1.0, 0.28) * anti_tiling;

    let ar_a =
        textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv + off_a, 3, uv_dx, uv_dy);
    let nh_a =
        textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv + off_a, 3, uv_dx, uv_dy);
    let ar_b =
        textureSampleGrad(terrain_albedo_rough, terrain_mat_sampler, uv + off_b, 3, uv_dx, uv_dy);
    let nh_b =
        textureSampleGrad(terrain_normal_height, terrain_mat_sampler, uv + off_b, 3, uv_dx, uv_dy);

    let wa = (1.0 - blend) * (0.30 + nh_a.a);
    let wb = blend * (0.30 + nh_b.a);
    let t = wb / max(wa + wb, 1e-5);
    return array<vec4<f32>, 2>(mix(ar_a, ar_b, t), mix(nh_a, nh_b, t));
}

fn sample_cliff_triplanar(
    world_pos: vec3<f32>,
    world_n: vec3<f32>,
    view_w: vec3<f32>,
    scale: f32,
    sharpness: f32,
    eff_pom: f32,
    anti_tiling: f32,
    uv_x_dx: vec2<f32>,
    uv_x_dy: vec2<f32>,
    uv_y_dx: vec2<f32>,
    uv_y_dy: vec2<f32>,
    uv_z_dx: vec2<f32>,
    uv_z_dy: vec2<f32>,
) -> TerrainTriplanarSample {
    let p = clamp(sharpness, 1.0, 12.0);
    let w_pow = pow(abs(world_n), vec3<f32>(p));
    let w_sum = max(w_pow.x + w_pow.y + w_pow.z, 1e-5);
    let w = w_pow / w_sum;

    // Horizontal strata run along V -> world Y on both X- and Z-facing cliff walls.
    var uv_x = vec2<f32>(world_pos.z, world_pos.y) * scale;
    var uv_y = vec2<f32>(world_pos.x, -world_pos.z) * scale;
    var uv_z = vec2<f32>(world_pos.x, world_pos.y) * scale;

    // Displace dominant triplanar cliff projections with 8-step POM for deep chiseled strata.
    if eff_pom > 0.0005 {
        let cliff_pom = eff_pom * 0.85;
        if w.x > 0.08 {
            let v_ts_x = vec3<f32>(view_w.z, view_w.y, abs(view_w.x));
            uv_x += pom_offset_layer(uv_x, uv_x_dx, uv_x_dy, 3, v_ts_x, cliff_pom);
        }
        if w.y > 0.08 {
            let v_ts_y = vec3<f32>(view_w.x, -view_w.z, abs(view_w.y));
            uv_y += pom_offset_layer(uv_y, uv_y_dx, uv_y_dy, 3, v_ts_y, cliff_pom);
        }
        if w.z > 0.08 {
            let v_ts_z = vec3<f32>(view_w.x, view_w.y, abs(view_w.z));
            uv_z += pom_offset_layer(uv_z, uv_z_dx, uv_z_dy, 3, v_ts_z, cliff_pom);
        }
    }

    let tap_x = sample_cliff_axis_raw(uv_x, uv_x_dx, uv_x_dy, anti_tiling);
    let tap_y = sample_cliff_axis_raw(uv_y, uv_y_dx, uv_y_dy, anti_tiling);
    let tap_z = sample_cliff_axis_raw(uv_z, uv_z_dx, uv_z_dy, anti_tiling);

    let ar_x = tap_x[0];
    let nh_x = tap_x[1];
    let ar_y = tap_y[0];
    let nh_y = tap_y[1];
    let ar_z = tap_z[0];
    let nh_z = tap_z[1];

    let tint = terrain_mat.tints[3].rgb;
    let albedo = (terrain_srgb_to_linear(ar_x.rgb) * w.x
        + terrain_srgb_to_linear(ar_y.rgb) * w.y
        + terrain_srgb_to_linear(ar_z.rgb) * w.z)
        * tint;
    let rough_raw = ar_x.a * w.x + ar_y.a * w.y + ar_z.a * w.z;
    let roughness = clamp(rough_raw * terrain_mat.roughness_scales.w, 0.04, 1.0);
    let ao = clamp(nh_x.b * w.x + nh_y.b * w.y + nh_z.b * w.z, 0.25, 1.0);

    // UDN triplanar world-space normal perturbation preserving horizontal ledge lighting.
    let n_str = terrain_mat.normal_strengths.w;
    let tn_x = decode_terrain_normal_ts(nh_x.rg, n_str);
    let tn_y = decode_terrain_normal_ts(nh_y.rg, n_str);
    let tn_z = decode_terrain_normal_ts(nh_z.rg, n_str);

    let n_x = vec3<f32>(world_n.x, tn_x.y + world_n.y, tn_x.x + world_n.z);
    let n_y = vec3<f32>(tn_y.x + world_n.x, world_n.y, -tn_y.y + world_n.z);
    let n_z = vec3<f32>(tn_z.x + world_n.x, tn_z.y + world_n.y, world_n.z);
    let world_normal = normalize(n_x * w.x + n_y * w.y + n_z * w.z);

    return TerrainTriplanarSample(albedo, roughness, world_normal, ao);
}

fn evaluate_terrain_pbr(
    world_pos: vec3<f32>,
    geom_n: vec3<f32>,
    eye_pos: vec3<f32>,
) -> TerrainPbrResult {
    let inv_size = 1.0 / max(terrain_mat.params0.y, 1e-3);
    let splat_uv = clamp(
        world_pos.xz * inv_size + vec2<f32>(0.5),
        vec2<f32>(0.0),
        vec2<f32>(1.0),
    );
    let splat = textureSample(terrain_splat_tex, terrain_splat_sampler, splat_uv);

    // Compute all screen-space UV derivatives in uniform control flow before any branches.
    // Right-handed terrain TBN: +U aligns with +X tangent, +V aligns with -Z bitangent = cross(n, t).
    let base_uv = vec2<f32>(world_pos.x, -world_pos.z);
    let base_dx = dpdx(base_uv);
    let base_dy = dpdy(base_uv);

    let cliff_scale = terrain_mat.tile_scales.w;
    let uv_x_dx = dpdx(vec2<f32>(world_pos.z, world_pos.y) * cliff_scale);
    let uv_x_dy = dpdy(vec2<f32>(world_pos.z, world_pos.y) * cliff_scale);
    let uv_y_dx = base_dx * cliff_scale;
    let uv_y_dy = base_dy * cliff_scale;
    let uv_z_dx = dpdx(vec2<f32>(world_pos.x, world_pos.y) * cliff_scale);
    let uv_z_dy = dpdy(vec2<f32>(world_pos.x, world_pos.y) * cliff_scale);

    let ref_t = select(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
        abs(geom_n.x) > 0.98,
    );
    let t = normalize(ref_t - geom_n * dot(geom_n, ref_t));
    let b = cross(geom_n, t);

    let cam_vec = eye_pos - world_pos;
    let cam_dist = length(cam_vec);
    let view_w = cam_vec / max(cam_dist, 1e-4);
    let view_ts = vec3<f32>(dot(view_w, t), dot(view_w, b), dot(view_w, geom_n));

    let pom_scale = clamp(terrain_mat.params1.z, 0.0, 0.12);
    let pom_fade = smoothstep(38.0, 12.0, cam_dist);
    let eff_pom = pom_scale * pom_fade;
    let anti_tiling = clamp(terrain_mat.params1.w, 0.0, 1.0);

    let uv0 = base_uv * terrain_mat.tile_scales.x;
    let uv1 = base_uv * terrain_mat.tile_scales.y;
    var uv2 = base_uv * terrain_mat.tile_scales.z;
    var uv3 = base_uv * terrain_mat.tile_scales.w;

    let dx0 = base_dx * terrain_mat.tile_scales.x;
    let dy0 = base_dy * terrain_mat.tile_scales.x;
    let dx1 = base_dx * terrain_mat.tile_scales.y;
    let dy1 = base_dy * terrain_mat.tile_scales.y;
    let dx2 = base_dx * terrain_mat.tile_scales.z;
    let dy2 = base_dy * terrain_mat.tile_scales.z;
    let dx3 = base_dx * terrain_mat.tile_scales.w;
    let dy3 = base_dy * terrain_mat.tile_scales.w;

    // 8-step Parallax Occlusion Mapping for dominant cobble & planar cliff relief.
    if eff_pom > 0.0005 {
        if splat.z > 0.01 {
            uv2 += pom_offset_layer(uv2, dx2, dy2, 2, view_ts, eff_pom);
        }
        if splat.w > 0.01 {
            uv3 += pom_offset_layer(uv3, dx3, dy3, 3, view_ts, eff_pom * 0.85);
        }
    }

    // Organic layers (0: grass, 1: dirt/sand) and rock (3) get full stochastic hex-grid
    // anti-tiling; Ashlar cobblestone (2) stays course-coherent so flagstones never double-expose,
    // broken up instead by world-space per-flagstone weathering and macro tint/roughness variation.
    let s0 = sample_layer_planar(0, uv0, dx0, dy0, anti_tiling, 1.15);
    let s1 = sample_layer_planar(1, uv1, dx1, dy1, anti_tiling, 1.15);
    var s2 = sample_layer_planar(2, uv2, dx2, dy2, 0.0, 0.0);
    if anti_tiling > 0.001 {
        // World-space multi-scale stone weathering breaks up tile repetition across wide plazas.
        let stone_cell = floor(uv2 * vec2<f32>(5.0, 8.0));
        let block_var = (terrain_hash21(stone_cell) - 0.5) * 0.14 * anti_tiling;
        let patina = (noise(world_pos.xz * 0.34 + vec2<f32>(5.7, -3.2)) - 0.5) * 0.14 * anti_tiling;
        s2.albedo = max(s2.albedo * (1.0 + block_var + patina), vec3<f32>(0.0));
        s2.roughness = clamp(s2.roughness - block_var * 0.35 + patina * 0.25, 0.48, 0.96);
    }
    let s3 = sample_layer_planar(3, uv3, dx3, dy3, anti_tiling * 0.70, 0.45);

    let heights = vec4<f32>(s0.height, s1.height, s2.height, s3.height);
    let bw = terrain_height_blend(splat, heights, terrain_mat.params0.z);

    let planar_albedo = s0.albedo * bw.x + s1.albedo * bw.y + s2.albedo * bw.z + s3.albedo * bw.w;
    let planar_rough =
        s0.roughness * bw.x + s1.roughness * bw.y + s2.roughness * bw.z + s3.roughness * bw.w;
    let planar_ao = s0.ao * bw.x + s1.ao * bw.y + s2.ao * bw.z + s3.ao * bw.w;

    let blended_ts = normalize(
        s0.normal_ts * bw.x
            + s1.normal_ts * bw.y
            + s2.normal_ts * bw.z
            + s3.normal_ts * bw.w,
    );
    let planar_n = normalize(t * blended_ts.x + b * blended_ts.y + geom_n * blended_ts.z);

    // Automatic steep-slope triplanar cliff override (plus painted cliff rock on moderate slopes).
    let slope = clamp(1.0 - geom_n.y, 0.0, 1.0);
    let cliff_start = terrain_mat.params1.x;
    let cliff_end = max(terrain_mat.params1.y, cliff_start + 1e-4);
    let slope_cliff = smoothstep(cliff_start, cliff_end, slope);
    let cliff_blend = clamp(max(slope_cliff, bw.w * smoothstep(0.10, 0.30, slope)), 0.0, 1.0);

    var blended_albedo = planar_albedo;
    var blended_rough = planar_rough;
    var blended_ao = planar_ao;
    var world_normal = planar_n;
    if cliff_blend > 0.001 {
        let cliff = sample_cliff_triplanar(
            world_pos,
            geom_n,
            view_w,
            cliff_scale,
            terrain_mat.params0.w,
            eff_pom,
            anti_tiling,
            uv_x_dx,
            uv_x_dy,
            uv_y_dx,
            uv_y_dy,
            uv_z_dx,
            uv_z_dy,
        );
        blended_albedo = mix(planar_albedo, cliff.albedo, cliff_blend);
        blended_rough = clamp(mix(planar_rough, cliff.roughness, cliff_blend), 0.04, 1.0);
        blended_ao = clamp(mix(planar_ao, cliff.ao, cliff_blend), 0.25, 1.0);
        world_normal = normalize(mix(planar_n, cliff.world_normal, cliff_blend));
    }

    // Multi-scale world-space tint & roughness macro breakup eliminates wide-vista repetition
    // so sunlit plazas, meadows, and coastal slopes look naturally weathered.
    let macro_lo = noise(world_pos.xz * 0.065 + vec2<f32>(3.1, 7.4));
    let macro_mid = noise(world_pos.xz * 0.24 + vec2<f32>(19.3, -8.2));
    let macro_hi = noise(world_pos.xz * 0.62 + vec2<f32>(-11.4, 5.7));
    let macro_val = (macro_lo - 0.5) * 0.16 + (macro_mid - 0.5) * 0.09 + (macro_hi - 0.5) * 0.04;
    let warm_cool = (macro_lo - 0.5) * 0.08;
    let macro_tint = vec3<f32>(1.0 + warm_cool, 1.0 + warm_cool * 0.28, 1.0 - warm_cool * 0.85);
    let final_albedo = max(blended_albedo * (1.0 + macro_val) * macro_tint, vec3<f32>(0.0));
    let rough_macro = (macro_mid - 0.5) * 0.10 + (macro_lo - 0.5) * 0.08;
    let final_rough = clamp(blended_rough + rough_macro, 0.06, 0.98);

    return TerrainPbrResult(final_albedo, final_rough, world_normal, blended_ao);
}

@vertex
fn terrain_vs(in: TerrainVertexIn) -> TerrainOut {
    let world = vec4<f32>(in.position, 1.0);
    return TerrainOut(
        frame.view_projection * world,
        in.position,
        in.normal,
        in.color,
        in.roughness,
    );
}

@fragment
fn terrain_legacy_fs(in: TerrainOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    // Legacy vertex-color path (100% preserved when `Terrain::materials` is `None`).
    let detail = (noise(in.world.xz * 0.45) - 0.5) * 0.10
        + (noise(in.world.xz * 2.3 + vec2<f32>(11.7, 5.3)) - 0.5) * 0.06;
    let albedo = max(in.color * (1.0 + detail), vec3<f32>(0.0));
    let mat = PbrSurface(
        albedo,
        0.0,
        clamp(in.roughness, 0.04, 1.0),
        0.0,
        1.0,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(mat, in.world, n, 0.0, in.clip.xy, vec3<f32>(0.0), vec3<f32>(0.0));
}

@fragment
fn terrain_fs(in: TerrainOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let pbr = evaluate_terrain_pbr(in.world, n, frame.eye.xyz);
    let mat = PbrSurface(
        pbr.albedo,
        0.0,
        pbr.roughness,
        0.0,
        pbr.ao,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(
        mat,
        in.world,
        pbr.world_normal,
        0.0,
        in.clip.xy,
        vec3<f32>(0.0),
        vec3<f32>(0.0),
    );
}

@vertex
fn terrain_depth_vs(in: TerrainVertexIn) -> @builtin(position) vec4<f32> {
    return pass_view.view_projection * vec4<f32>(in.position, 1.0);
}

@vertex
fn terrain_gbuf_vs(in: TerrainVertexIn) -> TerrainGbufOut {
    return TerrainGbufOut(
        pass_view.view_projection * vec4<f32>(in.position, 1.0),
        in.normal,
        in.roughness,
        in.position,
    );
}

@fragment
fn terrain_legacy_gbuf_fs(in: TerrainGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, clamp(in.roughness, 0.04, 1.0)),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}

@fragment
fn terrain_gbuf_fs(in: TerrainGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    let pbr = evaluate_terrain_pbr(in.world, n, pass_view.eye.xyz);
    return GbufTarget(
        vec4<f32>(pbr.world_normal * 0.5 + 0.5, clamp(pbr.roughness, 0.04, 1.0)),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}

// Group 1 uniform for wind-animated instanced foliage (Group 0 stays identical to viewport.wgsl).
struct FoliageUniform {
    // x: wind_time, y: wind_strength, z: wind_dir.x, w: wind_dir.z
    wind: vec4<f32>,
}

@group(1) @binding(0) var<uniform> foliage_params: FoliageUniform;

struct FoliageInstanceIn {
    @location(0) position_scale: vec4<f32>,
    @location(1) normal_yaw: vec4<f32>,
    @location(2) color_base: vec4<f32>,
    @location(3) color_tip: vec4<f32>,
}

struct FoliageOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color_base: vec3<f32>,
    @location(3) color_tip: vec3<f32>,
    @location(4) tip_t: f32,
}

struct FoliageSample {
    world: vec3<f32>,
    normal: vec3<f32>,
    tip_t: f32,
}

// Returns `(across_offset, height_t)` for a 3-segment tapered grass blade (15 vertices per blade).
fn foliage_blade_shape(local_vertex: u32) -> vec2<f32> {
    var pts = array<vec2<f32>, 15>(
        // Segment 0: base quad (t = 0.0 -> 0.36)
        vec2<f32>(-0.14, 0.00),
        vec2<f32>( 0.14, 0.00),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>(-0.14, 0.00),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>(-0.105, 0.36),
        // Segment 1: middle quad (t = 0.36 -> 0.72)
        vec2<f32>(-0.105, 0.36),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>(-0.105, 0.36),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>(-0.055, 0.72),
        // Segment 2: tapered tip triangle (t = 0.72 -> 1.00)
        vec2<f32>(-0.055, 0.72),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>( 0.00, 1.00),
    );
    return pts[min(local_vertex, 14u)];
}

// Computes world position, upward-blended normal, and height fraction for a 2-blade crossed tuft (30 vertices).
fn foliage_sample_vertex(vertex_index: u32, in: FoliageInstanceIn) -> FoliageSample {
    let blade_idx = vertex_index / 15u;
    let local_idx = vertex_index % 15u;
    let shape = foliage_blade_shape(local_idx);

    let terrain_n = normalize(in.normal_yaw.xyz);
    // Grass grows mostly upright while subtly following local slope.
    let up = normalize(mix(terrain_n, vec3<f32>(0.0, 1.0, 0.0), 0.65));
    let ref_axis = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(up.x) > 0.9);
    let base_t = normalize(cross(up, ref_axis));
    let base_b = cross(up, base_t);

    let angle = in.normal_yaw.w + f32(blade_idx) * 1.5707963;
    let ca = cos(angle);
    let sa = sin(angle);
    let across_dir = base_t * ca + base_b * sa;
    let bend_dir = -base_t * sa + base_b * ca;

    let base_world = in.position_scale.xyz;
    let scale = max(in.position_scale.w, 0.01);
    let tip_t = shape.y;
    let bend = 0.26 * tip_t * tip_t * scale;

    let wind_time = foliage_params.wind.x;
    let wind_strength = foliage_params.wind.y;
    let wind_dir = foliage_params.wind.zw;
    let wind_wave = sin(wind_time * 2.2 + base_world.x * 0.7 + base_world.z * 0.5)
        * wind_strength
        * tip_t
        * tip_t;
    let wind_cross = cos(wind_time * 1.7 + base_world.x * 0.4 - base_world.z * 0.6)
        * wind_strength
        * 0.30
        * tip_t
        * tip_t;
    let wind_offset = vec3<f32>(
        wind_dir.x * wind_wave - wind_dir.y * wind_cross,
        -0.12 * abs(wind_wave) * scale,
        wind_dir.y * wind_wave + wind_dir.x * wind_cross,
    );

    let world = base_world
        + across_dir * (shape.x * scale)
        + up * (tip_t * scale)
        + bend_dir * bend
        + wind_offset;
    let normal = normalize(mix(terrain_n, normalize(up + bend_dir * 0.35), tip_t));
    return FoliageSample(world, normal, tip_t);
}

@vertex
fn foliage_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> FoliageOut {
    let s = foliage_sample_vertex(v_idx, in);
    return FoliageOut(
        frame.view_projection * vec4<f32>(s.world, 1.0),
        s.world,
        s.normal,
        in.color_base.rgb,
        in.color_tip.rgb,
        s.tip_t,
    );
}

@fragment
fn foliage_fs(in: FoliageOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let albedo = mix(in.color_base, in.color_tip, clamp(in.tip_t, 0.0, 1.0));
    let blade_ao = mix(0.65, 1.0, clamp(in.tip_t, 0.0, 1.0));
    let mat = PbrSurface(
        albedo,
        0.0,
        0.72,
        0.0,
        blade_ao,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(mat, in.world, n, 0.0, in.clip.xy, vec3<f32>(0.0), vec3<f32>(0.0));
}

@vertex
fn foliage_depth_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> @builtin(position) vec4<f32> {
    let s = foliage_sample_vertex(v_idx, in);
    return pass_view.view_projection * vec4<f32>(s.world, 1.0);
}

struct FoliageGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
}

@vertex
fn foliage_gbuf_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> FoliageGbufOut {
    let s = foliage_sample_vertex(v_idx, in);
    return FoliageGbufOut(
        pass_view.view_projection * vec4<f32>(s.world, 1.0),
        s.normal,
    );
}

@fragment
fn foliage_gbuf_fs(in: FoliageGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, 0.72),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}
