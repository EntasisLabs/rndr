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
@group(0) @binding(5) var velocity_tex: texture_2d<f32>;
@group(0) @binding(6) var prev_depth_tex: texture_depth_2d;

// Maximum finite linear HDR radiance safely representable in Rgba16Float (max f16 is 65504).
const TAA_MAX_HDR: f32 = 65000.0;
// Velocity clear sentinel written to uncovered velocity pixels (sky, clear geometry, floor grid).
const NO_VELOCITY_SENTINEL: f32 = 10.0;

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

// Converts NDC depth in [0, 1] to positive linear view-space depth using the projection's
// inverse bottom row (independent of camera rotation/translation).
fn linearize_depth(depth: f32) -> f32 {
    let m23 = taa.inv_view_proj[2].w;
    if (abs(m23) <= 1e-6) {
        return depth;
    }
    let w = m23 * depth + taa.inv_view_proj[3].w;
    return 1.0 / max(abs(w), 1e-6);
}

fn project_prev(uv: vec2<f32>, depth: f32) -> vec4<f32> {
    let world_pos = reconstruct_world_pos(uv, depth);
    return taa.prev_view_proj * vec4<f32>(world_pos, 1.0);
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

    // Closest-depth 3x3 velocity dilation (Karis 2014): pick the nearest depth sample
    // so moving silhouettes carry foreground motion vectors onto anti-aliased edge pixels.
    let raw_depth = clamp(textureLoad(depth_tex, cpx, 0), 0.0, 1.0);
    var min_depth = raw_depth;
    var best_px = cpx;
    for (var dy: i32 = -1; dy <= 1; dy += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let tap_px = clamp(cpx + vec2<i32>(dx, dy), vec2<i32>(0), max_px);
            let tap_d = clamp(textureLoad(depth_tex, tap_px, 0), 0.0, 1.0);
            if (tap_d < min_depth) {
                min_depth = tap_d;
                best_px = tap_px;
            }
        }
    }

    let cam_prev_clip = project_prev(in.uv, raw_depth);
    let best_uv = (vec2<f32>(best_px) + vec2<f32>(0.5)) / size;
    let cam_min_prev_clip = project_prev(best_uv, min_depth);

    let raw_vel = textureLoad(velocity_tex, best_px, 0).xy;
    let has_vel = abs(raw_vel.x) < NO_VELOCITY_SENTINEL && abs(raw_vel.y) < NO_VELOCITY_SENTINEL;

    var prev_uv: vec2<f32>;
    var vel: vec2<f32>;
    if (min_depth >= 0.9999 || !has_vel) {
        if (cam_prev_clip.w <= 1e-4) {
            return vec4<f32>(current_rgb, current_alpha);
        }
        let prev_ndc = cam_prev_clip.xyz / cam_prev_clip.w;
        prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
        vel = in.uv - prev_uv;
    } else {
        vel = raw_vel;
        prev_uv = in.uv - vel;
    }

    let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;
    if (!in_bounds) {
        return vec4<f32>(current_rgb, current_alpha);
    }

    // Depth-based disocclusion rejection: reject stale history immediately when a closer
    // foreground surface vacated this pixel (or its 1px MSAA fringe) since the last frame.
    let prev_px = clamp(vec2<i32>(prev_uv * size), vec2<i32>(0), max_px);
    let prev_depth = clamp(textureLoad(prev_depth_tex, prev_px, 0), 0.0, 1.0);
    var prev_min_depth = prev_depth;
    for (var dy: i32 = -1; dy <= 1; dy += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let tap_px = clamp(prev_px + vec2<i32>(dx, dy), vec2<i32>(0), max_px);
            let tap_d = clamp(textureLoad(prev_depth_tex, tap_px, 0), 0.0, 1.0);
            prev_min_depth = min(prev_min_depth, tap_d);
        }
    }

    let expected_prev_z = select(
        raw_depth,
        clamp(cam_prev_clip.z / cam_prev_clip.w, 0.0, 1.0),
        cam_prev_clip.w > 1e-4,
    );
    let expected_prev_min_z = select(
        min_depth,
        clamp(cam_min_prev_clip.z / cam_min_prev_clip.w, 0.0, 1.0),
        cam_min_prev_clip.w > 1e-4,
    );

    let expected_prev_lin = linearize_depth(expected_prev_z);
    let prev_lin = linearize_depth(prev_depth);
    let expected_prev_min_lin = linearize_depth(expected_prev_min_z);
    let prev_min_lin = linearize_depth(prev_min_depth);

    let vel_px = length(vel * size);
    let center_disoccluded = prev_lin < expected_prev_lin * 0.88;
    let fringe_disoccluded = prev_min_lin < expected_prev_min_lin * 0.85;
    let moving_bg_mismatch = vel_px > 0.25 && expected_prev_lin < prev_lin * 0.82;
    if (center_disoccluded || fringe_disoccluded || moving_bg_mismatch) {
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
    let motion_t = clamp(vel_px * 0.25, 0.0, 1.0);
    let effective_gamma = mix(gamma, min(gamma, 0.75), motion_t);
    let effective_blend = mix(blend_factor, max(blend_factor, 0.35), clamp(vel_px / 16.0, 0.0, 1.0));

    let mean = m1 * (1.0 / 9.0);
    let variance = max(m2 * (1.0 / 9.0) - mean * mean, vec3<f32>(0.0));
    let stddev = sqrt(variance);
    let aabb_min = mean - effective_gamma * stddev;
    let aabb_max = mean + effective_gamma * stddev;

    // Sample reprojected history, clamp in YCoCg space to reject ghosting, and blend.
    let history_raw = textureSampleLevel(history_tex, linear_sampler, prev_uv, 0.0);
    let history_ycocg = rgb_to_ycocg(sanitize_hdr(history_raw.rgb));
    let history_clamped_ycocg = clamp(history_ycocg, aabb_min, aabb_max);
    let history_clamped_rgb = sanitize_hdr(ycocg_to_rgb(history_clamped_ycocg));
    let history_clamped_alpha = clamp(sanitize_alpha(history_raw.a), alpha_min, alpha_max);

    let resolved_rgb = sanitize_hdr(mix(history_clamped_rgb, current_rgb, effective_blend));
    let resolved_alpha = sanitize_alpha(mix(history_clamped_alpha, current_alpha, effective_blend));
    return vec4<f32>(resolved_rgb, resolved_alpha);
}
