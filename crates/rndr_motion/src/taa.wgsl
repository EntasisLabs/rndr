// Halton Temporal Anti-Aliasing (TAA) resolve shader.
//
// Uses a single fullscreen-triangle fragment pass (no compute shaders or storage textures)
// for Vulkan, Metal, DX12, and WebGPU compatibility.
//
// Reprojects the previous frame's unjittered history via depth-buffer world reconstruction,
// clips history against a 3x3 YCoCg variance AABB of the current frame to reject ghosting,
// and blends temporally into the ping-pong Rgba16Float history buffer.

struct TaaUniform {
    // Inverse of current unjittered (projection * view): NDC clip -> world space.
    inv_view_proj: mat4x4<f32>,
    // Previous frame's unjittered (projection * view): world space -> previous NDC clip.
    prev_view_proj: mat4x4<f32>,
    // x = width, y = height, z = blend_factor, w = variance_gamma.
    params_a: vec4<f32>,
    // x = has_history_flag (>= 0.5 when valid), y = jitter_uv.x, z = jitter_uv.y, w = reserved (0.0).
    // Note: jitter_uv carries the current frame's sub-pixel jitter in UV units [jx / w, jy / h];
    // current_tex is sampled at exact texel centers so static detail stays sharp while history
    // converges across the 16 Halton phases via unjittered reprojection.
    params_b: vec4<f32>,
}

@group(0) @binding(0) var<uniform> taa: TaaUniform;
@group(0) @binding(1) var current_tex: texture_2d<f32>;
@group(0) @binding(2) var history_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var linear_sampler: sampler;

// Maximum finite linear HDR radiance safely representable in Rgba16Float (max f16 is 65504).
const TAA_MAX_HDR: f32 = 65000.0;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn taa_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn sanitize_hdr_scalar(v: f32) -> f32 {
    let non_neg = select(0.0, v, v >= 0.0);
    return select(TAA_MAX_HDR, non_neg, non_neg <= TAA_MAX_HDR);
}

fn sanitize_hdr(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        sanitize_hdr_scalar(c.r),
        sanitize_hdr_scalar(c.g),
        sanitize_hdr_scalar(c.b),
    );
}

fn sanitize_alpha(a: f32) -> f32 {
    let non_neg = select(0.0, a, a >= 0.0);
    return select(1.0, non_neg, non_neg <= 1.0);
}

fn rgb_to_ycocg(rgb: vec3<f32>) -> vec3<f32> {
    let y = 0.25 * rgb.r + 0.5 * rgb.g + 0.25 * rgb.b;
    let co = 0.5 * rgb.r - 0.5 * rgb.b;
    let cg = -0.25 * rgb.r + 0.5 * rgb.g - 0.25 * rgb.b;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(ycocg: vec3<f32>) -> vec3<f32> {
    let tmp = ycocg.x - ycocg.z;
    let r = tmp + ycocg.y;
    let g = ycocg.x + ycocg.z;
    let b = tmp - ycocg.y;
    return vec3<f32>(r, g, b);
}

fn reconstruct_world_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = taa.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

@fragment
fn taa_fs(in: VsOut) -> @location(0) vec4<f32> {
    let size = max(taa.params_a.xy, vec2<f32>(1.0));
    let max_px = vec2<i32>(size) - vec2<i32>(1);
    let cpx = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);

    let center_raw = textureLoad(current_tex, cpx, 0);
    let current_rgb = sanitize_hdr(center_raw.rgb);
    let current_alpha = sanitize_alpha(center_raw.a);

    // First frame, resize, or camera cut: output clamped finite current frame cleanly.
    if (taa.params_b.x < 0.5) {
        return vec4<f32>(current_rgb, current_alpha);
    }

    // Reconstruct world position from the depth buffer and reproject into the previous frame.
    let raw_depth = clamp(textureLoad(depth_tex, cpx, 0), 0.0, 1.0);
    let world_pos = reconstruct_world_pos(in.uv, raw_depth);
    let prev_clip = taa.prev_view_proj * vec4<f32>(world_pos, 1.0);
    if (prev_clip.w <= 1e-4) {
        return vec4<f32>(current_rgb, current_alpha);
    }

    let prev_ndc = prev_clip.xyz / prev_clip.w;
    let prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
    let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;
    if (!in_bounds) {
        return vec4<f32>(current_rgb, current_alpha);
    }

    // Compute 3x3 neighborhood moments in YCoCg space for variance-clipping AABB.
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var alpha_min = current_alpha;
    var alpha_max = current_alpha;

    for (var dy: i32 = -1; dy <= 1; dy += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let tap_px = clamp(cpx + vec2<i32>(dx, dy), vec2<i32>(0), max_px);
            let tap_raw = textureLoad(current_tex, tap_px, 0);
            let tap_ycocg = rgb_to_ycocg(sanitize_hdr(tap_raw.rgb));
            m1 += tap_ycocg;
            m2 += tap_ycocg * tap_ycocg;
            let tap_a = sanitize_alpha(tap_raw.a);
            alpha_min = min(alpha_min, tap_a);
            alpha_max = max(alpha_max, tap_a);
        }
    }

    let gamma = clamp(taa.params_a.w, 0.5, 3.0);
    let blend_factor = clamp(taa.params_a.z, 0.02, 1.0);

    let mean = m1 * (1.0 / 9.0);
    let variance = max(m2 * (1.0 / 9.0) - mean * mean, vec3<f32>(0.0));
    let stddev = sqrt(variance);
    let aabb_min = mean - gamma * stddev;
    let aabb_max = mean + gamma * stddev;

    // Sample reprojected history, clamp in YCoCg space to reject ghosting, and blend.
    let history_raw = textureSampleLevel(history_tex, linear_sampler, prev_uv, 0.0);
    let history_ycocg = rgb_to_ycocg(sanitize_hdr(history_raw.rgb));
    let history_clamped_ycocg = clamp(history_ycocg, aabb_min, aabb_max);
    let history_clamped_rgb = sanitize_hdr(ycocg_to_rgb(history_clamped_ycocg));
    let history_clamped_alpha = clamp(sanitize_alpha(history_raw.a), alpha_min, alpha_max);

    let resolved_rgb = sanitize_hdr(mix(history_clamped_rgb, current_rgb, blend_factor));
    let resolved_alpha = sanitize_alpha(mix(history_clamped_alpha, current_alpha, blend_factor));
    return vec4<f32>(resolved_rgb, resolved_alpha);
}
