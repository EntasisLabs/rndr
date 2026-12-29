// Cinematic post-processing shader:
//   Step A — 16 to 72-tap Golden-Angle Vogel disk Bokeh Depth of Field
//   Step B — 8-tap camera-velocity directional Motion Blur
//   Step C — Radial RGB Chromatic Aberration
//   Step D — Linear HDR Filmic Color Grading (temp/tint, lift/gamma/gain, contrast, saturation)
//   Step E — Smooth aspect-aware Vignette & animated IGN Film Grain
//
// Uses a single fullscreen-triangle fragment pass (no compute shaders or storage textures)
// for WebGPU, Vulkan, Metal, and DX12 compatibility.

struct PostFxUniform {
    // Inverse of current camera (projection * view): clip NDC -> world space.
    inv_view_proj: mat4x4<f32>,
    // Previous frame's world-to-clip matrix for camera motion velocity.
    prev_view_proj: mat4x4<f32>,
    // Negative row 2 of current camera view matrix: dot(view_z_row, vec4(world, 1.0)) = positive view depth.
    view_z_row: vec4<f32>,
    // x = dof_focus_distance, y = dof_aperture, z = dof_max_blur, w = motion_blur.
    dof_motion: vec4<f32>,
    // x = vignette, y = chromatic_aberration, z = film_grain, w = grain_time.
    lens_grain: vec4<f32>,
    // x = contrast, y = saturation, z = temperature, w = tint.
    grade_basic: vec4<f32>,
    // rgb = shadow lift, w = viewport width in pixels.
    lift_w: vec4<f32>,
    // rgb = midtone gamma, w = viewport height in pixels.
    gamma_h: vec4<f32>,
    // rgb = highlight gain, w = camera far plane distance.
    gain_far: vec4<f32>,
}

@group(0) @binding(0) var<uniform> fx: PostFxUniform;
@group(0) @binding(1) var color_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var color_sampler: sampler;

const POSTFX_SKY_DEPTH: f32 = 0.9999;
const GOLDEN_ANGLE: f32 = 2.39996323;
const TAU: f32 = 6.28318530;
const DOF_TAPS: u32 = 16u;
const DOF_MOST_TAPS: u32 = 72u;
const MOTION_TAPS: u32 = 8u;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn postfx_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn postfx_ign(pixel: vec2<f32>, time_seed: f32) -> f32 {
    let shift = vec2<f32>(
        fract(time_seed * 1.713) * 53.0,
        fract(time_seed * 2.317) * 71.0,
    );
    return fract(52.9829189 * fract(dot(floor(pixel) + shift, vec2<f32>(0.06711056, 0.00583715))));
}

fn reconstruct_world_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = fx.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

fn linearize_depth(uv: vec2<f32>, raw_depth: f32) -> f32 {
    let far_dist = fx.gain_far.w;
    if (raw_depth >= POSTFX_SKY_DEPTH) {
        return far_dist;
    }
    let world = reconstruct_world_pos(uv, raw_depth);
    let linear_z = dot(fx.view_z_row, vec4<f32>(world, 1.0));
    return clamp(linear_z, 0.01, far_dist);
}

fn compute_coc(linear_depth: f32) -> f32 {
    let focus_dist = fx.dof_motion.x;
    let aperture = fx.dof_motion.y;
    let max_blur = fx.dof_motion.z;
    let wide = clamp(
        abs(linear_depth - focus_dist) / max(linear_depth, 0.2) * aperture * max_blur,
        0.0,
        max_blur,
    );
    // Nobody sees a blur of a dot or two in a picture, so all of a face is sharp and not only
    // its eyes.
    return wide * smoothstep(0.0, 4.0, wide);
}

@fragment
fn postfx_fs(in: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<f32>(fx.lift_w.w, fx.gamma_h.w);
    let inv_size = vec2<f32>(1.0) / max(size, vec2<f32>(1.0));
    let max_px = vec2<i32>(size) - vec2<i32>(1);
    let cpx = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);

    let base_color = textureSampleLevel(color_tex, color_sampler, in.uv, 0.0);
    var rgb = base_color.rgb;
    var alpha = base_color.a;

    let dof_aperture = fx.dof_motion.y;
    let motion_blur = fx.dof_motion.w;
    let needs_depth = dof_aperture > 0.001 || motion_blur > 0.001;

    var center_raw_depth: f32 = 1.0;
    if (needs_depth) {
        center_raw_depth = textureLoad(depth_tex, cpx, 0);
    }

    // -----------------------------------------------------------------------
    // Step A — Bokeh Depth of Field (16 to 72-tap Golden-Angle Vogel disk gather)
    // -----------------------------------------------------------------------
    var dof_applied = false;
    if (dof_aperture > 0.001) {
        let center_depth = linearize_depth(in.uv, center_raw_depth);
        let center_coc = compute_coc(center_depth);
        if (center_coc > 0.05) {
            // A wide blur needs more of them, or small lights fall apart into dots.
            let taps = clamp(u32(center_coc * center_coc * 0.14), DOF_TAPS, DOF_MOST_TAPS);
            let spin = postfx_ign(in.clip.xy, 0.0) * TAU;
            var accum = vec4<f32>(rgb, alpha);
            var weight_sum: f32 = 1.0;

            for (var i: u32 = 0u; i < taps; i += 1u) {
                let angle = f32(i) * GOLDEN_ANGLE + spin;
                let norm_r = sqrt((f32(i) + 0.5) / f32(taps));
                let offset_px = vec2<f32>(cos(angle), sin(angle)) * (norm_r * center_coc);
                let tap_uv = clamp(in.uv + offset_px * inv_size, vec2<f32>(0.0), vec2<f32>(1.0));
                let tap_px = clamp(vec2<i32>(floor(tap_uv * size)), vec2<i32>(0), max_px);
                let tap_raw_depth = textureLoad(depth_tex, tap_px, 0);
                let tap_depth = linearize_depth(tap_uv, tap_raw_depth);
                let tap_coc = compute_coc(tap_depth);

                let tap_weight = select(
                    smoothstep(0.0, 1.0, tap_coc / max(center_coc, 0.5)),
                    1.0,
                    tap_depth >= center_depth - 0.15,
                );
                let tap_rgba = textureSampleLevel(color_tex, color_sampler, tap_uv, 0.0);
                accum += tap_rgba * tap_weight;
                weight_sum += tap_weight;
            }

            let resolved = accum / max(weight_sum, 1e-4);
            rgb = resolved.rgb;
            alpha = resolved.a;
            dof_applied = true;
        }
    }

    // -----------------------------------------------------------------------
    // Step B — Camera Motion Blur (8-tap centered directional velocity blur)
    // -----------------------------------------------------------------------
    if (motion_blur > 0.001) {
        let world_pos = reconstruct_world_pos(in.uv, min(center_raw_depth, 1.0));
        let prev_clip = fx.prev_view_proj * vec4<f32>(world_pos, 1.0);
        if (prev_clip.w > 1e-4) {
            let prev_ndc = prev_clip.xyz / prev_clip.w;
            let prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
            let vel = clamp((in.uv - prev_uv) * motion_blur, vec2<f32>(-0.06), vec2<f32>(0.06));
            let min_vel = 0.5 / max(size.x, size.y);
            if (length(vel) > min_vel) {
                var mb_sum = vec4<f32>(0.0);
                for (var i: u32 = 0u; i < MOTION_TAPS; i += 1u) {
                    let t = (f32(i) + 0.5) / f32(MOTION_TAPS) - 0.5;
                    let sample_uv = clamp(in.uv + vel * t, vec2<f32>(0.0), vec2<f32>(1.0));
                    mb_sum += textureSampleLevel(color_tex, color_sampler, sample_uv, 0.0);
                }
                let mb_avg = mb_sum / f32(MOTION_TAPS);
                if (dof_applied) {
                    rgb = mix(rgb, mb_avg.rgb, 0.5);
                    alpha = mix(alpha, mb_avg.a, 0.5);
                } else {
                    rgb = mb_avg.rgb;
                    alpha = mb_avg.a;
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Step C — Radial Chromatic Aberration
    // -----------------------------------------------------------------------
    let ca = fx.lens_grain.y;
    if (ca > 0.001) {
        let from_center = in.uv - vec2<f32>(0.5);
        let dist = length(from_center);
        let ca_offset = from_center * (ca * 0.008 * dist);
        let r_uv = clamp(in.uv + ca_offset, vec2<f32>(0.0), vec2<f32>(1.0));
        let b_uv = clamp(in.uv - ca_offset, vec2<f32>(0.0), vec2<f32>(1.0));
        let r_sample = textureSampleLevel(color_tex, color_sampler, r_uv, 0.0);
        let b_sample = textureSampleLevel(color_tex, color_sampler, b_uv, 0.0);
        let r_delta = r_sample.r - base_color.r;
        let b_delta = b_sample.b - base_color.b;
        let a_delta = ((r_sample.a - base_color.a) + (b_sample.a - base_color.a)) / 3.0;
        rgb.r = max(rgb.r + r_delta, 0.0);
        rgb.b = max(rgb.b + b_delta, 0.0);
        alpha = clamp(alpha + a_delta, 0.0, 1.0);
    }

    alpha = clamp(alpha, 0.0, 1.0);

    // -----------------------------------------------------------------------
    // Step D — Filmic Color Grading (linear HDR, premultiplied-alpha safe)
    // -----------------------------------------------------------------------
    let contrast = fx.grade_basic.x;
    let saturation = fx.grade_basic.y;
    let temperature = fx.grade_basic.z;
    let tint = fx.grade_basic.w;
    let lift = fx.lift_w.rgb;
    let gamma = fx.gamma_h.rgb;
    let gain = fx.gain_far.rgb;

    // 1. White-balance temperature & tint multipliers.
    if (abs(temperature) > 1e-4 || abs(tint) > 1e-4) {
        let wb = vec3<f32>(
            exp2(temperature * 0.35 + tint * 0.12),
            exp2(-tint * 0.24),
            exp2(-temperature * 0.35 + tint * 0.12),
        );
        rgb = rgb * wb;
    }

    // 2. Lift / Gamma / Gain (lift scaled by alpha so transparent pixels stay (0,0,0,0)).
    rgb = max(rgb + lift * alpha, vec3<f32>(0.0));
    if (
        abs(gamma.r - 1.0) > 1e-4
            || abs(gamma.g - 1.0) > 1e-4
            || abs(gamma.b - 1.0) > 1e-4
    ) {
        let inv_gamma = vec3<f32>(1.0) / max(gamma, vec3<f32>(0.05));
        let raised = pow(max(rgb, vec3<f32>(1e-7)), inv_gamma);
        rgb = select(vec3<f32>(0.0), raised, rgb > vec3<f32>(0.0));
    }
    rgb = max(rgb * gain, vec3<f32>(0.0));

    // 3. Filmic contrast pivoted around 18% mid-gray.
    if (abs(contrast - 1.0) > 1e-4) {
        let ratio = max(rgb, vec3<f32>(0.0)) / 0.18;
        let contrasted = vec3<f32>(0.18) * pow(max(ratio, vec3<f32>(1e-7)), vec3<f32>(contrast));
        rgb = select(vec3<f32>(0.0), contrasted, rgb > vec3<f32>(0.0));
    }

    // 4. Saturation.
    if (abs(saturation - 1.0) > 1e-4) {
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = max(mix(vec3<f32>(luma), rgb, saturation), vec3<f32>(0.0));
    }

    // -----------------------------------------------------------------------
    // Step E — Smooth Vignette & Animated IGN Film Grain
    // -----------------------------------------------------------------------
    let vignette = fx.lens_grain.x;
    if (vignette > 0.001) {
        let aspect_norm = sqrt(clamp(size.x / max(size.y, 1.0), 0.5, 2.0));
        let v_dist = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(aspect_norm, 1.0)) * 1.414;
        let vig = clamp(1.0 - vignette * smoothstep(0.35, 1.15, v_dist), 0.0, 1.0);
        rgb = rgb * vig;
    }

    let film_grain = fx.lens_grain.z;
    if (film_grain > 0.001) {
        let grain_time = fx.lens_grain.w;
        let noise = postfx_ign(in.clip.xy, grain_time) * 2.0 - 1.0;
        rgb = max(rgb + vec3<f32>(noise * film_grain * 0.06 * alpha), vec3<f32>(0.0));
    }

    return vec4<f32>(max(rgb, vec3<f32>(0.0)), alpha);
}
