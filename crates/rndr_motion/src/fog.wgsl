// Exponential height fog, Henyey-Greenstein forward sun in-scattering, and
// volumetric crepuscular light shafts using fullscreen-triangle fragment passes
// (WebGL2/WebGPU/Vulkan/Metal/DX12 compatible — no compute shaders or storage textures).
//
// Concatenated after `csm.wgsl` and `tonemap.wgsl` when compiled by `FogPass`.

const FOG_PI: f32 = 3.14159265359;
const FOG_SKY_DEPTH: f32 = 0.9999;
const FOG_SHAFT_STEPS: u32 = 16u;
const FOG_EXP_MIN: f32 = -60.0;
const FOG_EXP_MAX: f32 = 20.0;

struct FogUniforms {
    // Inverse of camera (projection * view): clip NDC -> world space.
    inv_view_proj: mat4x4<f32>,
    // Negative row 2 of the camera view matrix: dot(view_z_row, vec4(world, 1.0)) = positive view depth.
    view_z_row: vec4<f32>,
    // xyz = camera world eye position, w = unused.
    eye: vec4<f32>,
    // xyz = unit direction toward directional sun light, w = Henyey-Greenstein anisotropy g.
    light_dir: vec4<f32>,
    // rgb = linear HDR sun radiance (premultiplied by intensity), w = forward in-scattering strength.
    light_color: vec4<f32>,
    // rgb = resolved linear fog colour (override or sky horizon), w = volumetric shaft strength.
    fog_color: vec4<f32>,
    // x = density, y = height_falloff, z = base_height, w = max sky fog distance.
    height_cfg: vec4<f32>,
    // xy = depth texture dimensions, zw = fog target dimensions.
    sizes: vec4<f32>,
    // xy = separable blur direction ((0,0) eval, (1,0) H, (0,1) V),
    // z = bilateral relative depth threshold, w = max shaft raymarch distance.
    pass_cfg: vec4<f32>,
    // 4-cascade stabilized directional shadow data (84 floats = 336 bytes).
    csm: CsmData,
}

@group(0) @binding(0) var<uniform> fog: FogUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var depth_sampler: sampler;
@group(0) @binding(3) var shadow_map: texture_depth_2d_array;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;
@group(0) @binding(5) var fog_src: texture_2d<f32>;

struct FogOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn all_vs(@builtin(vertex_index) i: u32) -> FogOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return FogOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

// Analytical optical depth integral of exponential height fog:
//   tau = integral_0^dist density * exp(-falloff * (eye_y + ray_y * t - base_height)) dt
// Numerically stable across horizontal rays (ray_y == 0), zero falloff, and steep upward
// or downward slopes without floating-point overflow or catastrophic cancellation.
fn height_fog_optical_depth(
    eye_y: f32,
    ray_y: f32,
    dist: f32,
    density: f32,
    falloff: f32,
    base_height: f32,
) -> f32 {
    if (density <= 0.0 || dist <= 0.0) {
        return 0.0;
    }
    let f = max(falloff, 0.0);
    let b0 = f * (eye_y - base_height);
    let a = f * ray_y;
    let x = a * dist;

    if (abs(x) < 1e-3) {
        let peak = exp(clamp(-b0, FOG_EXP_MIN, FOG_EXP_MAX));
        return max(density * peak * dist * (1.0 - 0.5 * x + (x * x) / 6.0), 0.0);
    }

    let b1 = b0 + x;
    let max_exp = clamp(max(-b0, -b1), FOG_EXP_MIN, FOG_EXP_MAX);
    return max(density * exp(max_exp) * (1.0 - exp(-abs(x))) / abs(a), 0.0);
}

// Normalized Henyey-Greenstein phase function P_HG(cos_theta, g).
// cos_theta = dot(ray_dir, light_dir) is +1 looking directly toward the sun.
fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let gc = clamp(g, -0.99, 0.99);
    let ct = clamp(cos_theta, -1.0, 1.0);
    let g2 = gc * gc;
    let denom = max(1.0 + g2 - 2.0 * gc * ct, 1e-4);
    return (1.0 - g2) / (4.0 * FOG_PI * denom * sqrt(denom));
}

// Pure analytical height fog evaluation returning (inscatter.rgb, transmittance).
fn eval_height_fog(
    eye: vec3<f32>,
    ray_dir: vec3<f32>,
    dist: f32,
    density: f32,
    falloff: f32,
    base_height: f32,
    fog_color: vec3<f32>,
    sun_dir: vec3<f32>,
    sun_color: vec3<f32>,
    inscattering: f32,
    g: f32,
) -> vec4<f32> {
    let tau = height_fog_optical_depth(eye.y, ray_dir.y, dist, density, falloff, base_height);
    let transmittance = clamp(exp(-tau), 0.0, 1.0);
    let fog_amount = 1.0 - transmittance;
    var inscatter = fog_color * fog_amount;
    if (inscattering > 0.0 && dot(sun_dir, sun_dir) > 0.25) {
        let phase = henyey_greenstein(dot(ray_dir, sun_dir), g);
        inscatter += sun_color * (inscattering * phase * fog_amount);
    }
    return vec4<f32>(max(inscatter, vec3<f32>(0.0)), transmittance);
}

fn snap_depth_uv(uv: vec2<f32>) -> vec2<f32> {
    let depth_size = max(fog.sizes.xy, vec2<f32>(1.0));
    let clamped = clamp(uv, vec2<f32>(0.0), vec2<f32>(0.999999));
    return (floor(clamped * depth_size) + 0.5) / depth_size;
}

fn sample_depth(uv: vec2<f32>) -> f32 {
    return textureSampleLevel(depth_tex, depth_sampler, uv, 0);
}

fn reconstruct_world(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = fog.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

// Pass 1: Analytical exponential height fog + 16-step IGN-jittered CSM volumetric light shafts.
@fragment
fn eval_fs(in: FogOut) -> @location(0) vec4<f32> {
    let density = fog.height_cfg.x;
    if (density <= 1e-6) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let falloff = max(fog.height_cfg.y, 0.0);
    let base_height = fog.height_cfg.z;
    let max_sky_dist = fog.height_cfg.w;

    let depth_uv = snap_depth_uv(in.uv);
    let depth = sample_depth(depth_uv);
    let is_sky = depth >= FOG_SKY_DEPTH;

    let sample_z = select(depth, 1.0, is_sky);
    let world = reconstruct_world(depth_uv, sample_z);
    let eye = fog.eye.xyz;
    let to_world = world - eye;
    let raw_dist = length(to_world);
    let ray_dir = to_world / max(raw_dist, 1e-5);
    let dist = select(raw_dist, min(raw_dist, max_sky_dist), is_sky);

    let tau = height_fog_optical_depth(eye.y, ray_dir.y, dist, density, falloff, base_height);
    let transmittance = clamp(exp(-tau), 0.0, 1.0);
    let fog_amount = 1.0 - transmittance;

    let fog_color = max(fog.fog_color.rgb, vec3<f32>(0.0));
    let sun_dir = fog.light_dir.xyz;
    let g = fog.light_dir.w;
    let sun_color = max(fog.light_color.rgb, vec3<f32>(0.0));
    let inscattering = max(fog.light_color.w, 0.0);
    let shafts = max(fog.fog_color.w, 0.0);

    var inscatter = fog_color * fog_amount;

    let has_sun = dot(sun_dir, sun_dir) > 0.25
        && max(sun_color.r, max(sun_color.g, sun_color.b)) > 1e-5;
    if (has_sun) {
        let cos_theta = dot(ray_dir, sun_dir);
        let phase = henyey_greenstein(cos_theta, g);
        let csm_enabled = fog.csm.params[0].x > 0.5;

        if (shafts > 0.001 && csm_enabled && dist > 1e-3) {
            let max_shaft_dist = fog.pass_cfg.w;
            let march_dist = min(dist, max_shaft_dist);
            let step_len = march_dist / f32(FOG_SHAFT_STEPS);
            // Interleaved gradient noise in [0, 1) from tonemap.wgsl breaks banding into high-frequency
            // dither that the separable bilateral blur resolves into smooth volumetric shafts.
            let jitter = clamp(ign_dither(in.clip.xy) + 0.5, 0.0, 0.999);

            var shaft_scatter: f32 = 0.0;
            var march_t: f32 = 1.0;

            for (var s: u32 = 0u; s < FOG_SHAFT_STEPS; s += 1u) {
                let t = (f32(s) + jitter) * step_len;
                let sample_pos = eye + ray_dir * t;
                let height_exp = clamp(-falloff * (sample_pos.y - base_height), FOG_EXP_MIN, FOG_EXP_MAX);
                let local_density = density * exp(height_exp);
                let step_tau = local_density * step_len;
                let step_t = exp(-step_tau);
                let step_scatter = 1.0 - step_t;

                let sample_view_depth = dot(fog.view_z_row, vec4<f32>(sample_pos, 1.0));
                let lit = sunlight_csm(
                    shadow_map,
                    shadow_sampler,
                    fog.csm,
                    sun_dir,
                    sample_pos,
                    sun_dir,
                    0.0,
                    sample_view_depth,
                );

                shaft_scatter += march_t * step_scatter * lit;
                march_t *= step_t;
            }

            // Combine forward sun in-scattering and crepuscular shaft gain on the shadowed march,
            // plus smooth unshadowed sun scatter for any remaining distance past `max_shaft_dist`.
            let shaft_weight = inscattering * phase + shafts * (0.12 + 1.4 * phase);
            let far_scatter = max(fog_amount - (1.0 - march_t), 0.0);
            inscatter += sun_color * (shaft_weight * shaft_scatter + inscattering * phase * far_scatter);
        } else if (inscattering > 0.0) {
            inscatter += sun_color * (inscattering * phase * fog_amount);
        }
    }

    return vec4<f32>(max(inscatter, vec3<f32>(0.0)), transmittance);
}

// Pass 2 & 3: Separable depth-aware bilateral blur (horizontal then vertical) that smooths
// IGN-jittered volumetric shafts while preserving sharp object silhouettes and exact transmittance.
@fragment
fn blur_fs(in: FogOut) -> @location(0) vec4<f32> {
    let fog_size = max(fog.sizes.zw, vec2<f32>(1.0));
    let fog_max = vec2<i32>(fog_size) - vec2<i32>(1);
    let fog_px = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), fog_max);

    let center_sample = textureLoad(fog_src, fog_px, 0);
    let center_uv = snap_depth_uv((vec2<f32>(fog_px) + 0.5) / fog_size);
    let center_depth = sample_depth(center_uv);
    let center_is_sky = center_depth >= FOG_SKY_DEPTH;

    var center_z: f32 = 1.0;
    var depth_scale: f32 = 1.0;
    if (!center_is_sky) {
        let center_world = reconstruct_world(center_uv, center_depth);
        center_z = max(dot(fog.view_z_row, vec4<f32>(center_world, 1.0)), 1e-3);
        depth_scale = 1.0 / max(center_z * fog.pass_cfg.z, 0.05);
    }

    let dir = vec2<i32>(i32(round(fog.pass_cfg.x)), i32(round(fog.pass_cfg.y)));

    var rgb_sum = vec3<f32>(0.0);
    var w_sum: f32 = 0.0;

    for (var offset: i32 = -3; offset <= 3; offset += 1) {
        let nbr_px = fog_px + dir * offset;
        if (nbr_px.x < 0 || nbr_px.x > fog_max.x || nbr_px.y < 0 || nbr_px.y > fog_max.y) {
            continue;
        }
        let nbr_uv = snap_depth_uv((vec2<f32>(nbr_px) + 0.5) / fog_size);
        let nbr_depth = sample_depth(nbr_uv);
        let nbr_is_sky = nbr_depth >= FOG_SKY_DEPTH;
        if (nbr_is_sky != center_is_sky) {
            continue;
        }

        let spatial_w = exp(-f32(offset * offset) * 0.16);
        var depth_w: f32 = 1.0;
        if (!center_is_sky) {
            let nbr_world = reconstruct_world(nbr_uv, nbr_depth);
            let nbr_z = max(dot(fog.view_z_row, vec4<f32>(nbr_world, 1.0)), 1e-3);
            let dz = abs(nbr_z - center_z) * depth_scale;
            depth_w = exp(-dz * dz * 2.0);
        }

        let w = spatial_w * depth_w;
        rgb_sum += textureLoad(fog_src, nbr_px, 0).rgb * w;
        w_sum += w;
    }

    let blurred_rgb = max(rgb_sum / max(w_sum, 1e-4), vec3<f32>(0.0));
    return vec4<f32>(blurred_rgb, clamp(center_sample.a, 0.0, 1.0));
}
