// Horizon-Based Ground-Truth Ambient Occlusion (GTAO) and separable depth-aware
// bilateral blur using fullscreen-triangle render passes (WebGPU/Vulkan/Metal/DX12).

struct GtaoParams {
    proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    // xy = depth texture dimensions, zw = ao texture dimensions.
    sizes: vec4<f32>,
    // x = world-space radius, y = falloff start fraction,
    // z = blur direction x (1 or 0), w = blur direction y (0 or 1).
    config: vec4<f32>,
    // x = final AO strength exponent (1.0 on horizontal pass, strength on vertical pass),
    // y = bilateral relative depth threshold, z = normal bias scale, w = unused.
    tuning: vec4<f32>,
    // xyz = normalized directional sun vector in right-handed camera view space,
    // w = opt-in screen-space contact shadow strength in [0, 1] (<= 0.001 disables).
    light_view: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: GtaoParams;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var ao_tex: texture_2d<f32>;

const GTAO_PI: f32 = 3.14159265359;
const GTAO_HALF_PI: f32 = 1.57079632679;
const GTAO_SLICES: u32 = 4u;
const GTAO_STEPS: u32 = 4u;
const CONTACT_STEPS: u32 = 12u;
const GTAO_SKY_DEPTH: f32 = 0.9999;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn all_vs(@builtin(vertex_index) i: u32) -> Out {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return Out(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn load_depth(coord: vec2<i32>, max_coord: vec2<i32>) -> f32 {
    let c = clamp(coord, vec2<i32>(0), max_coord);
    return textureLoad(depth_tex, c, 0);
}

// Reconstruct right-handed view-space position (camera looking down -Z) from UV and depth in [0, 1].
fn reconstruct_view_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let view = params.inv_proj * ndc;
    return view.xyz / view.w;
}

// Positive linear distance from the camera plane in view space.
fn linear_view_depth(depth: f32) -> f32 {
    let view = params.inv_proj * vec4<f32>(0.0, 0.0, depth, 1.0);
    return max(-view.z / view.w, 1e-4);
}

fn gtao_ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

fn depth_coord_for_ao(ao_px: vec2<i32>, depth_max: vec2<i32>) -> vec2<i32> {
    let uv = (vec2<f32>(ao_px) + 0.5) / params.sizes.zw;
    return clamp(vec2<i32>(floor(uv * params.sizes.xy)), vec2<i32>(0), depth_max);
}

// Screen-space contact shadow visibility in [0, 1] along view-space directional sun.
// Returns 1.0 (unoccluded) when disabled (`params.light_view.w <= 0.001`).
fn eval_contact_shadow(
    center_pos: vec3<f32>,
    normal: vec3<f32>,
    view_z: f32,
    depth_px: vec2<i32>,
    depth_size: vec2<f32>,
    depth_max: vec2<i32>,
    ao_px: vec2<i32>,
) -> f32 {
    if (params.light_view.w <= 0.001) {
        return 1.0;
    }
    let light_dir = params.light_view.xyz;
    if (dot(light_dir, light_dir) < 0.25) {
        return 1.0;
    }

    // Gently scale short contact-shadow march range and thickness band with view distance
    // so boots, grass tufts, crates, boulders, and stone steps ground crisply up close
    // and at CRPG tactical distances without silhouette haloing.
    let depth_scale = clamp(0.65 + view_z * 0.045, 0.7, 2.8);
    let ray_len = 0.35 * depth_scale;
    let min_bias = 0.012 * depth_scale;
    let max_thick = 0.18 * depth_scale;

    let origin = center_pos + normal * (params.tuning.z * view_z * 2.0 + 0.004 * depth_scale);
    let jitter = gtao_ign(vec2<f32>(ao_px) + vec2<f32>(37.0, 17.0));

    var occ: f32 = 0.0;
    for (var i: u32 = 0u; i < CONTACT_STEPS; i += 1u) {
        let t = (f32(i) + 0.25 + 0.7 * jitter) / f32(CONTACT_STEPS);
        let step_pos = origin + light_dir * (t * ray_len);
        if (step_pos.z >= -1e-3) {
            break;
        }
        let clip = params.proj * vec4<f32>(step_pos, 1.0);
        if (clip.w <= 1e-5) {
            break;
        }
        let ndc = clip.xyz / clip.w;
        let step_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (step_uv.x <= 0.0 || step_uv.x >= 1.0 || step_uv.y <= 0.0 || step_uv.y >= 1.0) {
            break;
        }

        let px = clamp(vec2<i32>(floor(step_uv * depth_size)), vec2<i32>(0), depth_max);
        if (px.x == depth_px.x && px.y == depth_px.y) {
            continue;
        }
        let sampled_depth = load_depth(px, depth_max);
        if (sampled_depth >= GTAO_SKY_DEPTH) {
            continue;
        }

        let step_view_z = -step_pos.z;
        let sampled_view_z = linear_view_depth(sampled_depth);
        let delta = step_view_z - sampled_view_z;
        if (delta > min_bias && delta < max_thick) {
            let edge = min(min(step_uv.x, 1.0 - step_uv.x), min(step_uv.y, 1.0 - step_uv.y));
            let border_fade = smoothstep(0.0, 0.05, edge);
            let dist_fade = 1.0 - smoothstep(0.75, 1.0, t);
            let thick_fade = 1.0 - smoothstep(max_thick * 0.7, max_thick, delta);
            occ = max(occ, border_fade * dist_fade * thick_fade);
            if (occ > 0.98) {
                break;
            }
        }
    }
    return clamp(1.0 - occ, 0.0, 1.0);
}

// Pass 1: Evaluate horizon-based GTAO (.r) and optional screen-space contact shadow (.g).
@fragment
fn eval_fs(in: Out) -> @location(0) vec4<f32> {
    let depth_size = params.sizes.xy;
    let depth_max = vec2<i32>(depth_size) - vec2<i32>(1);
    let ao_px = vec2<i32>(in.clip.xy);
    let depth_px = depth_coord_for_ao(ao_px, depth_max);

    let center_depth = load_depth(depth_px, depth_max);
    if (center_depth >= GTAO_SKY_DEPTH) {
        return vec4<f32>(1.0);
    }

    let inv_depth_size = 1.0 / depth_size;
    let center_uv = (vec2<f32>(depth_px) + 0.5) * inv_depth_size;
    let center_pos = reconstruct_view_pos(center_uv, center_depth);
    let view_z = max(-center_pos.z, 1e-3);
    let view_dir = normalize(-center_pos);

    // Reconstruct view-space normal via minimum-depth-difference cross product to avoid
    // dark halos across object silhouettes and depth discontinuities.
    let l_px = vec2<i32>(max(depth_px.x - 1, 0), depth_px.y);
    let r_px = vec2<i32>(min(depth_px.x + 1, depth_max.x), depth_px.y);
    let u_px = vec2<i32>(depth_px.x, max(depth_px.y - 1, 0));
    let d_px = vec2<i32>(depth_px.x, min(depth_px.y + 1, depth_max.y));

    let d_l = load_depth(l_px, depth_max);
    let d_r = load_depth(r_px, depth_max);
    let d_u = load_depth(u_px, depth_max);
    let d_d = load_depth(d_px, depth_max);

    let p_l = reconstruct_view_pos((vec2<f32>(l_px) + 0.5) * inv_depth_size, d_l);
    let p_r = reconstruct_view_pos((vec2<f32>(r_px) + 0.5) * inv_depth_size, d_r);
    let p_u = reconstruct_view_pos((vec2<f32>(u_px) + 0.5) * inv_depth_size, d_u);
    let p_d = reconstruct_view_pos((vec2<f32>(d_px) + 0.5) * inv_depth_size, d_d);

    let has_l = depth_px.x > 0 && d_l < GTAO_SKY_DEPTH;
    let has_r = depth_px.x < depth_max.x && d_r < GTAO_SKY_DEPTH;
    let dz_l = select(1e20, abs(p_l.z - center_pos.z), has_l);
    let dz_r = select(1e20, abs(p_r.z - center_pos.z), has_r);
    let dpdx = select(p_r - center_pos, center_pos - p_l, dz_l < dz_r);

    let has_u = depth_px.y > 0 && d_u < GTAO_SKY_DEPTH;
    let has_d = depth_px.y < depth_max.y && d_d < GTAO_SKY_DEPTH;
    let dz_u = select(1e20, abs(p_u.z - center_pos.z), has_u);
    let dz_d = select(1e20, abs(p_d.z - center_pos.z), has_d);
    let dpdy = select(center_pos - p_d, p_u - center_pos, dz_u < dz_d);

    let raw_n = cross(dpdx, dpdy);
    let n_len_sq = dot(raw_n, raw_n);
    var normal = select(view_dir, raw_n * inverseSqrt(n_len_sq), n_len_sq > 1e-12);
    if (dot(normal, view_dir) < 0.0) {
        normal = -normal;
    }

    let contact_vis = eval_contact_shadow(
        center_pos,
        normal,
        view_z,
        depth_px,
        depth_size,
        depth_max,
        ao_px,
    );

    // Project world-space radius into depth-texel space and clamp for stability/cache locality.
    let radius = params.config.x;
    let falloff_start = radius * params.config.y;
    let inv_falloff_range = 1.0 / max(radius - falloff_start, 1e-4);

    var rad_px_x = 0.5 * radius * abs(params.proj[0].x) / view_z * depth_size.x;
    var rad_px_y = 0.5 * radius * abs(params.proj[1].y) / view_z * depth_size.y;
    let rad_px = max(rad_px_x, rad_px_y);
    if (rad_px < 1.0) {
        return vec4<f32>(1.0, contact_vis, 1.0, 1.0);
    }
    let max_px = min(max(depth_size.x, depth_size.y) * 0.25, 128.0);
    if (rad_px > max_px) {
        let scale = max_px / rad_px;
        rad_px_x *= scale;
        rad_px_y *= scale;
    }

    // Slight view-scaled normal bias eliminates depth-quantization self-occlusion on flat planes.
    let biased_pos = center_pos + normal * (params.tuning.z * view_z);

    let noise_angle = gtao_ign(vec2<f32>(ao_px));
    let noise_step = gtao_ign(vec2<f32>(ao_px) + vec2<f32>(13.0, 29.0));

    var sum_vis: f32 = 0.0;
    var sum_max: f32 = 0.0;

    for (var s: u32 = 0u; s < GTAO_SLICES; s += 1u) {
        let phi = (f32(s) + noise_angle) * (GTAO_PI / f32(GTAO_SLICES));
        let omega_view = vec2<f32>(cos(phi), sin(phi));
        // UV space has +V pointing down while view space has +Y pointing up.
        let omega_uv = vec2<f32>(omega_view.x, -omega_view.y);

        // Orthonormal basis (view_dir, axis_t) for this slice plane.
        let slice_dir = vec3<f32>(omega_view.x, omega_view.y, 0.0);
        let ortho_dir = slice_dir - view_dir * dot(slice_dir, view_dir);
        let ortho_len_sq = dot(ortho_dir, ortho_dir);
        if (ortho_len_sq < 1e-8) {
            continue;
        }
        let axis_t = ortho_dir * inverseSqrt(ortho_len_sq);
        let slice_n = normalize(cross(view_dir, axis_t));

        // Project surface normal into the slice plane and compute its signed angle gamma.
        let proj_n = normal - slice_n * dot(normal, slice_n);
        let proj_n_len = length(proj_n);
        if (proj_n_len < 1e-5) {
            continue;
        }
        let proj_n_hat = proj_n / proj_n_len;
        let cos_gamma = clamp(dot(proj_n_hat, view_dir), -1.0, 1.0);
        let sin_gamma = clamp(dot(proj_n_hat, axis_t), -1.0, 1.0);
        let gamma = atan2(sin_gamma, cos_gamma);

        // Unoccluded horizon cosines at the surface tangent (gamma +/- pi/2).
        let tan_cos_pos = -sin_gamma;
        let tan_cos_neg = sin_gamma;
        var max_cos_pos = tan_cos_pos;
        var max_cos_neg = tan_cos_neg;

        for (var step_idx: u32 = 0u; step_idx < GTAO_STEPS; step_idx += 1u) {
            let t = (f32(step_idx) + 0.1 + 0.85 * noise_step) / f32(GTAO_STEPS);
            let r = mix(t, t * t, 0.6);
            let min_px = 1.0 + f32(step_idx) * 0.5;
            let step_uv = omega_uv * vec2<f32>(
                max(r * rad_px_x, min_px) * inv_depth_size.x,
                max(r * rad_px_y, min_px) * inv_depth_size.y,
            );

            // Positive slice direction (+omega_uv)
            let uv_pos = center_uv + step_uv;
            if (uv_pos.x >= 0.0 && uv_pos.x < 1.0 && uv_pos.y >= 0.0 && uv_pos.y < 1.0) {
                let px_pos = clamp(vec2<i32>(floor(uv_pos * depth_size)), vec2<i32>(0), depth_max);
                let sd_pos = load_depth(px_pos, depth_max);
                if (sd_pos < GTAO_SKY_DEPTH) {
                    let s_pos = reconstruct_view_pos((vec2<f32>(px_pos) + 0.5) * inv_depth_size, sd_pos);
                    let diff = s_pos - biased_pos;
                    let dist = length(diff);
                    if (dist > 1e-4 && dist < radius) {
                        let f = clamp((dist - falloff_start) * inv_falloff_range, 0.0, 1.0);
                        let sample_cos = dot(diff, view_dir) / dist;
                        let weighted = mix(sample_cos, tan_cos_pos, f * f);
                        max_cos_pos = max(max_cos_pos, weighted);
                    }
                }
            }

            // Negative slice direction (-omega_uv)
            let uv_neg = center_uv - step_uv;
            if (uv_neg.x >= 0.0 && uv_neg.x < 1.0 && uv_neg.y >= 0.0 && uv_neg.y < 1.0) {
                let px_neg = clamp(vec2<i32>(floor(uv_neg * depth_size)), vec2<i32>(0), depth_max);
                let sd_neg = load_depth(px_neg, depth_max);
                if (sd_neg < GTAO_SKY_DEPTH) {
                    let s_neg = reconstruct_view_pos((vec2<f32>(px_neg) + 0.5) * inv_depth_size, sd_neg);
                    let diff = s_neg - biased_pos;
                    let dist = length(diff);
                    if (dist > 1e-4 && dist < radius) {
                        let f = clamp((dist - falloff_start) * inv_falloff_range, 0.0, 1.0);
                        let sample_cos = dot(diff, view_dir) / dist;
                        let weighted = mix(sample_cos, tan_cos_neg, f * f);
                        max_cos_neg = max(max_cos_neg, weighted);
                    }
                }
            }
        }

        // Clamp horizons to the surface hemisphere [gamma - pi/2, gamma + pi/2] and integrate.
        let h_pos = min(acos(clamp(max_cos_pos, -1.0, 1.0)), gamma + GTAO_HALF_PI);
        let h_neg = max(-acos(clamp(max_cos_neg, -1.0, 1.0)), gamma - GTAO_HALF_PI);

        let arc_pos = 0.25 * (cos_gamma - cos(2.0 * h_pos - gamma) + 2.0 * h_pos * sin_gamma);
        let arc_neg = 0.25 * (cos_gamma - cos(2.0 * h_neg - gamma) + 2.0 * h_neg * sin_gamma);

        sum_vis += proj_n_len * (arc_pos + arc_neg);
        sum_max += proj_n_len * (cos_gamma + gamma * sin_gamma);
    }

    let ao = clamp(sum_vis / max(sum_max, 1e-4), 0.0, 1.0);
    return vec4<f32>(ao, contact_vis, ao, 1.0);
}

// Pass 2 & 3: Separable depth-aware bilateral blur (horizontal then vertical).
@fragment
fn blur_fs(in: Out) -> @location(0) vec4<f32> {
    let depth_max = vec2<i32>(params.sizes.xy) - vec2<i32>(1);
    let ao_max = vec2<i32>(params.sizes.zw) - vec2<i32>(1);
    let ao_px = vec2<i32>(in.clip.xy);
    let center_depth_px = depth_coord_for_ao(ao_px, depth_max);

    let center_depth = load_depth(center_depth_px, depth_max);
    if (center_depth >= GTAO_SKY_DEPTH) {
        return vec4<f32>(1.0);
    }

    let center_z = linear_view_depth(center_depth);
    let depth_scale = 1.0 / max(center_z * params.tuning.y, 0.02);
    let dir = vec2<i32>(i32(round(params.config.z)), i32(round(params.config.w)));
    let use_cs = params.light_view.w > 0.001;

    var ao_sum: f32 = 0.0;
    var w_sum: f32 = 0.0;
    var cs_sum: f32 = 0.0;
    var cs_w_sum: f32 = 0.0;

    for (var offset: i32 = -3; offset <= 3; offset += 1) {
        let nbr_ao_px = ao_px + dir * offset;
        if (nbr_ao_px.x < 0 || nbr_ao_px.x > ao_max.x || nbr_ao_px.y < 0 || nbr_ao_px.y > ao_max.y) {
            continue;
        }
        let nbr_depth_px = depth_coord_for_ao(nbr_ao_px, depth_max);
        let nbr_depth = load_depth(nbr_depth_px, depth_max);
        if (nbr_depth >= GTAO_SKY_DEPTH) {
            continue;
        }
        let nbr_z = linear_view_depth(nbr_depth);
        let dz = abs(nbr_z - center_z) * depth_scale;
        let spatial_w = exp(-f32(offset * offset) * 0.125);
        let depth_w = exp(-dz * dz * 2.0);
        let w = spatial_w * depth_w;

        let sample_tex = textureLoad(ao_tex, nbr_ao_px, 0);
        ao_sum += sample_tex.r * w;
        w_sum += w;
        if (use_cs && abs(offset) <= 1) {
            let cs_spatial_w = select(0.45, 1.0, offset == 0);
            let cs_depth_w = exp(-dz * dz * 6.0);
            let cs_w = cs_spatial_w * cs_depth_w;
            cs_sum += sample_tex.g * cs_w;
            cs_w_sum += cs_w;
        }
    }

    var ao = clamp(ao_sum / max(w_sum, 1e-4), 0.0, 1.0);
    let power = params.tuning.x;
    if (power <= 0.001) {
        ao = 1.0;
    } else if (power != 1.0) {
        ao = select(pow(max(ao, 1e-4), power), 0.0, ao <= 0.0);
    }
    let contact_vis = select(1.0, clamp(cs_sum / max(cs_w_sum, 1e-4), 0.0, 1.0), use_cs);
    return vec4<f32>(ao, contact_vis, ao, 1.0);
}
