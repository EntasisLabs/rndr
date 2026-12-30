// Baked static scene lightmap evaluation (indirect diffuse irradiance, directional bounce,
// and static contact ambient occlusion).
//
// Designed to be concatenated into `viewport.wgsl` right after `probes.wgsl`.
// Zero dependencies on other shader modules and zero identifier collisions across
// `csm.wgsl`, `tonemap.wgsl`, `lights.wgsl`, `lamps.wgsl`, `probes.wgsl`,
// `viewport.wgsl`, `sky.wgsl`, and `terrain.wgsl`.
//
// `SceneLightmapUniform` layout (12 f32s = 48 bytes, 16-byte aligned):
// - floats 0..4  (bytes  0..16): `bounds_min_active`  (`xyz = bounds_min`, `w = active_flag`)
// - floats 4..8  (bytes 16..32): `inv_size_intensity` (`xyz = 1 / (bounds_max - bounds_min)`, `w = intensity`)
// - floats 8..12 (bytes 32..48): `params`             (`x = ao_strength`, `y = bounce_strength`, `z = hdr_scale`, `w = height_falloff`)

const LM_EDGE_MARGIN: f32 = 0.04;

struct SceneLightmapUniform {
    // xyz: world-space minimum corner of the baked volume; w: > 0.5 enables lookup.
    bounds_min_active: vec4<f32>,
    // xyz: reciprocal world-space extent per axis; w: overall intensity multiplier (>= 0).
    inv_size_intensity: vec4<f32>,
    // x: ao_strength [0, 1], y: bounce_strength (>= 0), z: hdr_scale (> 0), w: height_falloff (>= 0).
    params: vec4<f32>,
}

struct SceneLightmapOut {
    // Baked indirect diffuse irradiance (linear RGB, scaled by bounce_strength * intensity * edge_weight).
    irradiance: vec3<f32>,
    // Baked static contact ambient occlusion in [0, 1] (1.0 when disabled or outside bounds).
    ao: f32,
    // Smooth coverage weight in [0, 1] (0.0 when disabled or outside bounds).
    weight: f32,
}

@group(0) @binding(14) var<uniform> scene_lightmap: SceneLightmapUniform;
@group(0) @binding(15) var lightmap_irrad_ao: texture_2d<f32>;
@group(0) @binding(16) var lightmap_dir: texture_2d<f32>;

// Smooth cubic border fade in [0, 1]: exact 0.0 outside [0, 1], smoothstep across LM_EDGE_MARGIN,
// and exact 1.0 in the interior. Matches `lm_edge_fade` in `lightmap.rs`.
fn lm_edge_fade(u: f32) -> f32 {
    let d = min(u, 1.0 - u);
    if (d <= 0.0) {
        return 0.0;
    }
    let t = clamp(d / LM_EDGE_MARGIN, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Evaluates the baked scene lightmap at world position `world` for surface normal `n` using
// bilinear filtering via `lm_sampler`. Matches `SceneLightmap::sample_cpu` in `lightmap.rs`.
fn eval_scene_lightmap(world: vec3<f32>, n: vec3<f32>, lm_sampler: sampler) -> SceneLightmapOut {
    // RNDR Fold fast-path: zero texture fetches when no baked lightmap is active.
    if (scene_lightmap.bounds_min_active.w < 0.5) {
        return SceneLightmapOut(vec3<f32>(0.0), 1.0, 0.0);
    }

    let bounds_min = scene_lightmap.bounds_min_active.xyz;
    let inv_size = scene_lightmap.inv_size_intensity.xyz;
    let intensity = max(scene_lightmap.inv_size_intensity.w, 0.0);
    let ao_strength = clamp(scene_lightmap.params.x, 0.0, 1.0);
    let bounce_strength = max(scene_lightmap.params.y, 0.0);
    let hdr_scale = max(scene_lightmap.params.z, 1e-4);
    let height_falloff = max(scene_lightmap.params.w, 0.0);

    let uvw = (world - bounds_min) * inv_size;
    let xz_weight = lm_edge_fade(uvw.x) * lm_edge_fade(uvw.z);
    let y_outside = max(max(-uvw.y, uvw.y - 1.0), 0.0);
    let y_weight = select(1.0, exp(-y_outside * height_falloff), height_falloff > 0.0);
    let edge_weight = xz_weight * y_weight;
    if (edge_weight <= 1e-4) {
        return SceneLightmapOut(vec3<f32>(0.0), 1.0, 0.0);
    }

    let uv = clamp(uvw.xz, vec2<f32>(0.0), vec2<f32>(1.0));
    let irrad_ao = textureSampleLevel(lightmap_irrad_ao, lm_sampler, uv, 0.0);
    let dir_sample = textureSampleLevel(lightmap_dir, lm_sampler, uv, 0.0);

    // Sqrt-HDR irradiance decode: irrad = encoded_rgb^2 * hdr_scale.
    let irrad_raw = irrad_ao.rgb * irrad_ao.rgb * hdr_scale;
    let sampled_ao = clamp(irrad_ao.a, 0.0, 1.0);

    // Decode unit dominant bounce direction and [0, 1] directionality weight.
    let raw_dir = dir_sample.rgb * 2.0 - vec3<f32>(1.0);
    let raw_dir_len = length(raw_dir);
    let dom_dir = select(
        vec3<f32>(0.0, 1.0, 0.0),
        raw_dir / max(raw_dir_len, 1e-5),
        raw_dir_len > 1e-4,
    );
    let dir_strength = clamp(dir_sample.a, 0.0, 1.0);

    let n_len = length(n);
    let n_unit = select(vec3<f32>(0.0, 1.0, 0.0), n / max(n_len, 1e-5), n_len > 1e-5);
    let n_dot_d = max(dot(n_unit, dom_dir), 0.0);
    let dir_lobe = mix(1.0, 0.55 + 0.75 * n_dot_d, dir_strength);

    let irradiance = irrad_raw * dir_lobe * (bounce_strength * intensity * edge_weight);
    // Fade ground-level baked contact AO on elevated open rooftops facing skyward so
    // under-eave pillar shadows do not project upward onto sunlit roof slabs.
    let roof_y = smoothstep(0.35, 0.72, uvw.y);
    let roof_n = smoothstep(0.35, 0.85, n_unit.y);
    let eff_ao = mix(sampled_ao, 1.0, roof_y * roof_n);
    let ao = mix(1.0, eff_ao, ao_strength * edge_weight);
    return SceneLightmapOut(irradiance, ao, edge_weight);
}
