// Screen-Space Reflections (SSR): raymarch trace pass and roughness-guided
// edge-preserving resolve pass using fullscreen triangles (WebGPU/Vulkan/Metal/DX12).

struct SsrUniform {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    // xyz = world-space camera eye, w = reflection strength in [0, 1].
    eye_strength: vec4<f32>,
    // xy = target dimensions in pixels, zw = 1.0 / target dimensions.
    size_inv: vec4<f32>,
    // x = max_roughness, y = max_distance, z = view-space thickness, w = reserved.
    config: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: SsrUniform;
@group(0) @binding(1) var hdr_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var normal_roughness_tex: texture_2d<f32>;
@group(0) @binding(4) var hdr_sampler: sampler;
@group(0) @binding(5) var trace_tex: texture_2d<f32>;
@group(0) @binding(6) var f0_tex: texture_2d<f32>;

const SSR_STEPS: u32 = 32u;
const SSR_REFINE_STEPS: u32 = 4u;
const SSR_SKY_DEPTH: f32 = 1.0;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn ssr_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn ssr_ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

fn reconstruct_world_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world = params.inv_view_proj * ndc;
    return world.xyz / world.w;
}

// Positive linear distance in front of the right-handed camera (looking down -Z).
fn view_depth_of_world(world_pos: vec3<f32>) -> f32 {
    let v = params.view * vec4<f32>(world_pos, 1.0);
    return -v.z;
}

// Pass 1: World-space raymarch with quadratic stride, IGN jitter, and binary refinement.
@fragment
fn ssr_trace_fs(in: VsOut) -> @location(0) vec4<f32> {
    let size = params.size_inv.xy;
    let inv_size = params.size_inv.zw;
    let max_px = vec2<i32>(size) - vec2<i32>(1);
    let cpx = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);

    let strength = params.eye_strength.w;
    let max_roughness = params.config.x;
    let max_distance = params.config.y;
    let thickness = params.config.z;

    let depth = textureLoad(depth_tex, cpx, 0);
    let nr = textureLoad(normal_roughness_tex, cpx, 0);
    let roughness = nr.a;

    if (depth >= SSR_SKY_DEPTH || roughness >= max_roughness || strength <= 0.001) {
        return vec4<f32>(0.0);
    }

    let raw_n = nr.rgb * 2.0 - vec3<f32>(1.0);
    let n_len_sq = dot(raw_n, raw_n);
    if (n_len_sq < 1e-6) {
        return vec4<f32>(0.0);
    }
    let n = raw_n * inverseSqrt(n_len_sq);

    let center_uv = (vec2<f32>(cpx) + 0.5) * inv_size;
    let world_pos = reconstruct_world_pos(center_uv, depth);
    let to_surf = world_pos - params.eye_strength.xyz;
    let cam_dist = length(to_surf);
    if (cam_dist < 1e-4) {
        return vec4<f32>(0.0);
    }

    let incident = to_surf / cam_dist;
    let view_dir = -incident;
    let n_dot_v = dot(n, view_dir);
    if (n_dot_v <= 0.001) {
        return vec4<f32>(0.0);
    }

    let refl_dir = normalize(reflect(incident, n));
    if (dot(refl_dir, n) <= 0.0) {
        return vec4<f32>(0.0);
    }

    // Offset ray origin along normal and reflection direction to prevent self-intersection.
    let origin_bias = clamp(cam_dist * 0.003, 0.006, 0.05);
    let ray_origin = world_pos + n * origin_bias + refl_dir * origin_bias;

    let jitter = ssr_ign(vec2<f32>(cpx));
    var prev_t: f32 = 0.0;
    var hit = false;
    var hit_uv = vec2<f32>(0.0);
    var hit_t: f32 = 0.0;

    for (var step_i: u32 = 0u; step_i < SSR_STEPS; step_i += 1u) {
        let u = (f32(step_i) + 0.2 + 0.75 * jitter) / f32(SSR_STEPS);
        let curr_t = max_distance * (0.12 * u + 0.88 * u * u);
        let step_len = max(curr_t - prev_t, 1e-3);

        let sample_world = ray_origin + refl_dir * curr_t;
        let clip = params.view_proj * vec4<f32>(sample_world, 1.0);
        if (clip.w <= 1e-4) {
            break;
        }
        let ndc = clip.xyz / clip.w;
        let sample_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (
            sample_uv.x < 0.0
                || sample_uv.x > 1.0
                || sample_uv.y < 0.0
                || sample_uv.y > 1.0
                || ndc.z < 0.0
                || ndc.z > 1.0
        ) {
            break;
        }

        let sample_px = clamp(vec2<i32>(floor(sample_uv * size)), vec2<i32>(0), max_px);
        let scene_depth = textureLoad(depth_tex, sample_px, 0);

        if (scene_depth < SSR_SKY_DEPTH) {
            let ray_view_z = view_depth_of_world(sample_world);
            let scene_uv = (vec2<f32>(sample_px) + 0.5) * inv_size;
            let scene_world = reconstruct_world_pos(scene_uv, scene_depth);
            let scene_view_z = view_depth_of_world(scene_world);
            let depth_diff = ray_view_z - scene_view_z;

            // Allow a step-scaled coarse bracket before binary refinement enforces `thickness`.
            let coarse_limit = max(thickness * 2.0, step_len * 1.5 + thickness);
            if (depth_diff > 0.0 && depth_diff < coarse_limit) {
                var lo = prev_t;
                var hi = curr_t;
                var best_uv = sample_uv;
                var best_t = curr_t;
                var best_diff = depth_diff;

                for (var ref_i: u32 = 0u; ref_i < SSR_REFINE_STEPS; ref_i += 1u) {
                    let mid_t = 0.5 * (lo + hi);
                    let mid_world = ray_origin + refl_dir * mid_t;
                    let mid_clip = params.view_proj * vec4<f32>(mid_world, 1.0);
                    if (mid_clip.w <= 1e-4) {
                        lo = mid_t;
                        continue;
                    }
                    let mid_ndc = mid_clip.xyz / mid_clip.w;
                    let mid_uv = vec2<f32>(mid_ndc.x * 0.5 + 0.5, 0.5 - mid_ndc.y * 0.5);
                    if (mid_uv.x < 0.0 || mid_uv.x > 1.0 || mid_uv.y < 0.0 || mid_uv.y > 1.0) {
                        hi = mid_t;
                        continue;
                    }
                    let mid_px = clamp(vec2<i32>(floor(mid_uv * size)), vec2<i32>(0), max_px);
                    let mid_scene_depth = textureLoad(depth_tex, mid_px, 0);
                    if (mid_scene_depth >= SSR_SKY_DEPTH) {
                        lo = mid_t;
                        continue;
                    }
                    let mid_ray_z = view_depth_of_world(mid_world);
                    let mid_scene_uv = (vec2<f32>(mid_px) + 0.5) * inv_size;
                    let mid_scene_world = reconstruct_world_pos(mid_scene_uv, mid_scene_depth);
                    let mid_scene_z = view_depth_of_world(mid_scene_world);
                    let mid_diff = mid_ray_z - mid_scene_z;

                    if (mid_diff > 0.0) {
                        hi = mid_t;
                        best_uv = mid_uv;
                        best_t = mid_t;
                        best_diff = mid_diff;
                    } else {
                        lo = mid_t;
                    }
                }

                // Reject self-occluding hits landing on the originating pixel.
                let not_self = abs(best_uv.x - center_uv.x) > inv_size.x * 0.5
                    || abs(best_uv.y - center_uv.y) > inv_size.y * 0.5;
                if (not_self && best_diff > 0.0 && best_diff <= thickness) {
                    hit = true;
                    hit_uv = best_uv;
                    hit_t = best_t;
                    break;
                }
            }
        }

        prev_t = curr_t;
    }

    if (!hit) {
        return vec4<f32>(0.0);
    }

    let edge_dist = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
    let edge_fade = smoothstep(0.0, 0.10, edge_dist);

    let rough_edge0 = min(0.05, max_roughness * 0.5);
    let rough_edge1 = max(max_roughness, rough_edge0 + 1e-4);
    let rough_fade = 1.0 - smoothstep(rough_edge0, rough_edge1, roughness);

    let dist_fade = 1.0 - smoothstep(max_distance * 0.6, max_distance, hit_t);

    let f0_sample = textureLoad(f0_tex, cpx, 0);
    let f0 = f0_sample.rgb;
    let metallic = f0_sample.a;
    let one_minus_ndotv = 1.0 - clamp(n_dot_v, 0.0, 1.0);
    let f2 = one_minus_ndotv * one_minus_ndotv;
    let fresnel_rgb = f0 + (vec3<f32>(1.0) - f0) * (f2 * f2 * one_minus_ndotv);
    let fresnel_max = max(fresnel_rgb.r, max(fresnel_rgb.g, fresnel_rgb.b));
    let replace_weight = mix(fresnel_max, 1.0, metallic);

    let hit_weight = clamp(edge_fade * rough_fade * dist_fade * strength, 0.0, 1.0);
    let confidence = clamp(hit_weight * replace_weight, 0.0, 1.0);
    let hit_hdr = max(textureSampleLevel(hdr_tex, hdr_sampler, hit_uv, 0.0).rgb, vec3<f32>(0.0));
    let tinted = hit_hdr * (fresnel_rgb / max(replace_weight, 1e-4));
    return vec4<f32>(tinted, confidence);
}

// Pass 2: 3x3 roughness-guided, depth/normal/roughness edge-preserving resolve.
// Mirror surfaces (roughness < 0.08) stay crisp; glossy surfaces soften smoothly.
@fragment
fn ssr_resolve_fs(in: VsOut) -> @location(0) vec4<f32> {
    let size = params.size_inv.xy;
    let inv_size = params.size_inv.zw;
    let max_px = vec2<i32>(size) - vec2<i32>(1);
    let cpx = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);

    let strength = params.eye_strength.w;
    let max_roughness = params.config.x;

    let center_depth = textureLoad(depth_tex, cpx, 0);
    let center_nr = textureLoad(normal_roughness_tex, cpx, 0);
    let roughness = center_nr.a;

    if (center_depth >= SSR_SKY_DEPTH || roughness >= max_roughness || strength <= 0.001) {
        return vec4<f32>(0.0);
    }

    let center_ssr = textureLoad(trace_tex, cpx, 0);
    if (roughness < 0.08) {
        return center_ssr;
    }

    let center_raw_n = center_nr.rgb * 2.0 - vec3<f32>(1.0);
    let center_n_len_sq = dot(center_raw_n, center_raw_n);
    if (center_n_len_sq < 1e-6) {
        return center_ssr;
    }
    let center_n = center_raw_n * inverseSqrt(center_n_len_sq);

    let center_uv = (vec2<f32>(cpx) + 0.5) * inv_size;
    let center_view_z = view_depth_of_world(reconstruct_world_pos(center_uv, center_depth));
    let depth_scale = 1.0 / max(center_view_z * 0.04, 0.05);

    let gloss = smoothstep(0.08, max(max_roughness, 0.10), roughness);
    let stride = 1.0 + gloss * 2.0;

    var color_sum = vec3<f32>(0.0);
    var alpha_sum: f32 = 0.0;
    var w_sum: f32 = 0.0;

    for (var oy: i32 = -1; oy <= 1; oy += 1) {
        for (var ox: i32 = -1; ox <= 1; ox += 1) {
            let delta = vec2<i32>(i32(round(f32(ox) * stride)), i32(round(f32(oy) * stride)));
            let nbr_px = clamp(cpx + delta, vec2<i32>(0), max_px);
            let nbr_depth = textureLoad(depth_tex, nbr_px, 0);
            if (nbr_depth >= SSR_SKY_DEPTH) {
                continue;
            }

            let nbr_nr = textureLoad(normal_roughness_tex, nbr_px, 0);
            let nbr_raw_n = nbr_nr.rgb * 2.0 - vec3<f32>(1.0);
            let nbr_n_len_sq = dot(nbr_raw_n, nbr_raw_n);
            if (nbr_n_len_sq < 1e-6) {
                continue;
            }
            let nbr_n = nbr_raw_n * inverseSqrt(nbr_n_len_sq);

            let nbr_uv = (vec2<f32>(nbr_px) + 0.5) * inv_size;
            let nbr_view_z = view_depth_of_world(reconstruct_world_pos(nbr_uv, nbr_depth));

            let dz = abs(nbr_view_z - center_view_z) * depth_scale;
            let depth_w = exp(-dz * dz * 2.0);

            let n_dot = max(dot(center_n, nbr_n), 0.0);
            let n2 = n_dot * n_dot;
            let normal_w = n2 * n2;

            let dr = abs(nbr_nr.a - roughness);
            let rough_w = exp(-dr * dr * 16.0);

            let spatial_w = exp(-f32(ox * ox + oy * oy) * 0.5);
            let w = spatial_w * depth_w * normal_w * rough_w;

            let nbr_ssr = textureLoad(trace_tex, nbr_px, 0);
            color_sum += nbr_ssr.rgb * (nbr_ssr.a * w);
            alpha_sum += nbr_ssr.a * w;
            w_sum += w;
        }
    }

    let avg_alpha = clamp(alpha_sum / max(w_sum, 1e-4), 0.0, 1.0);
    let avg_rgb = select(vec3<f32>(0.0), color_sum / max(alpha_sum, 1e-4), alpha_sum > 1e-5);

    let resolved_a = clamp(mix(center_ssr.a, avg_alpha, gloss), 0.0, 1.0);
    let premul_out = mix(center_ssr.rgb * center_ssr.a, avg_rgb * avg_alpha, gloss);
    let resolved_rgb = select(vec3<f32>(0.0), premul_out / max(resolved_a, 1e-4), resolved_a > 1e-4);

    return vec4<f32>(resolved_rgb, resolved_a);
}
