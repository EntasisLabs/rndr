// 3D-to-anime cel/toon shading and Sobel ink-outline shader for `rndr_animation`.
//
// Samples the rendered 3D viewport backdrop and stylizes it into hand-painted
// anime imagery (Guilty Gear / Demon Slayer / Spider-Verse look) in 7 passes:
//   1. Slot-clamped UV coordinate mapping (inset by half texel to prevent bleed)
//   2. Smoothly step-quantized Rec.709 cel luminance banding with hue preservation
//   3. Anime color-keyed shadows (cool indigo/violet) and warm sunlit highlights
//   4. Chroma saturation punch around quantized cel luminance
//   5. 3x3 Sobel luminance + max-RGB edge-detected anime ink outlines
//   6. Backlit silhouette rim-highlight boost along bright high-gradient edges
//   7. Strength blend against raw 3D backdrop with opaque alpha output

struct Cel3dUniforms {
    // Target-pixel slot rect: (rect_x, rect_y, rect_w, rect_h)
    rect: vec4<f32>,
    // Target dimensions, DPI scale & overall blend: (target_w, target_h, scale, strength)
    viewport: vec4<f32>,
    // Toon shading controls: (toon_bands, band_softness, rim_boost, saturation_boost)
    toon: vec4<f32>,
    // Sobel ink outline controls: (ink_strength, ink_threshold, ink_thickness, unused)
    ink: vec4<f32>,
    // Anime ink line color (RGBA)
    ink_rgba: vec4<f32>,
    // Cool/colored shadow tint for lower cel bands (a = tint strength)
    shadow_tint_rgba: vec4<f32>,
    // Warm/bright highlight tint for upper cel bands (a = tint strength)
    highlight_tint_rgba: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Cel3dUniforms;
@group(0) @binding(1) var back_tex: texture_2d<f32>;
@group(0) @binding(2) var back_samp: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let target_size = max(u.viewport.xy, vec2<f32>(1.0));
    let ndc = (u.rect.xy + corner * u.rect.zw) / target_size * 2.0 - 1.0;
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}

fn luma_709(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn sample_back(uv: vec2<f32>, uv_lo: vec2<f32>, uv_hi: vec2<f32>) -> vec3<f32> {
    let clamped = clamp(uv, uv_lo, uv_hi);
    return textureSampleLevel(back_tex, back_samp, clamped, 0.0).rgb;
}

// Hue-and-luminance-preserving gamut roll-in when cel luminance lift pushes a channel above 1.0.
fn preserve_hue_gamut(c: vec3<f32>, luma_ref: f32) -> vec3<f32> {
    let max_c = max(c.r, max(c.g, c.b));
    if (max_c > 1.0) {
        let denom = max(max_c - luma_ref, 1.0e-4);
        let t = clamp((max_c - 1.0) / denom, 0.0, 1.0);
        return mix(c, vec3<f32>(luma_ref), t);
    }
    return c;
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    // 1. Slot-clamped UV mapping (inset by half texel so Sobel taps never bleed outside rect).
    let target_size = max(u.viewport.xy, vec2<f32>(1.0));
    let scale = max(u.viewport.z, 0.5);
    let strength = clamp(u.viewport.w, 0.0, 1.0);

    let half_texel = vec2<f32>(0.5) / target_size;
    let raw_min = u.rect.xy / target_size;
    let raw_max = (u.rect.xy + u.rect.zw) / target_size;
    let uv_lo = min(raw_min + half_texel, raw_max);
    let uv_hi = max(raw_max - half_texel, uv_lo);

    let base_uv = clamp(p.xy / target_size, uv_lo, uv_hi);
    let raw_rgb = sample_back(base_uv, uv_lo, uv_hi);

    // 2. Quantized cel luminance banding with smooth anti-aliased step transitions.
    let luma = clamp(luma_709(raw_rgb), 0.0, 1.0);
    let bands = clamp(u.toon.x, 2.0, 8.0);
    let softness = clamp(u.toon.y, 0.01, 0.45);
    let max_step = max(bands - 1.0, 1.0);

    // Shift by -0.5 so transitions sit cleanly on equal-width band boundaries 1/N, 2/N, ..., (N-1)/N.
    let shifted = luma * bands - 0.5;
    var stepped: f32 = 0.0;
    if (shifted <= 0.0) {
        stepped = 0.0;
    } else if (shifted >= max_step) {
        stepped = max_step;
    } else {
        let band_idx = floor(shifted);
        let band_frac = fract(shifted);
        let edge_step = smoothstep(0.5 - softness, 0.5 + softness, band_frac);
        stepped = band_idx + edge_step;
    }

    let band_t = clamp(stepped / max_step, 0.0, 1.0);
    // Keep deep shadows rich without lifting near-black backgrounds, and let top bands stay luminous.
    let quantized_luma = mix(0.10, 0.98, band_t);
    let dark_guard = smoothstep(0.0, 0.10, luma);
    let cel_luma = mix(luma, quantized_luma, dark_guard);

    let luma_scale = clamp(cel_luma / max(luma, 1.0e-4), 0.0, 2.5);
    var cel_rgb = preserve_hue_gamut(raw_rgb * luma_scale, cel_luma);

    // 3. Anime color-keyed shadows (cool indigo/violet) & sunlit warm highlights.
    let shadow_weight = (1.0 - smoothstep(0.05, 0.55, band_t))
        * smoothstep(0.005, 0.05, luma)
        * u.shadow_tint_rgba.a;
    cel_rgb = mix(cel_rgb, u.shadow_tint_rgba.rgb, clamp(shadow_weight, 0.0, 1.0));

    let highlight_weight = smoothstep(0.55, 0.98, band_t) * u.highlight_tint_rgba.a;
    cel_rgb = mix(cel_rgb, u.highlight_tint_rgba.rgb, clamp(highlight_weight, 0.0, 1.0));

    // 4. Anime chroma saturation punch around quantized luminance.
    let sat_boost = clamp(u.toon.w, 0.0, 2.0);
    let tinted_luma = luma_709(cel_rgb);
    cel_rgb = clamp(
        mix(vec3<f32>(tinted_luma), cel_rgb, sat_boost),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );

    // 5 & 6. 3x3 Sobel luminance + max-RGB ink outlines & backlit silhouette rim highlight.
    let ink_strength = clamp(u.ink.x, 0.0, 1.0);
    let rim_boost = clamp(u.toon.z, 0.0, 1.5);
    if (ink_strength > 0.0001 || rim_boost > 0.0001) {
        let thickness = clamp(u.ink.z, 0.5, 4.0);
        let step_uv = vec2<f32>(thickness * scale) / target_size;

        let c_tl = sample_back(base_uv + vec2<f32>(-step_uv.x, -step_uv.y), uv_lo, uv_hi);
        let c_tc = sample_back(base_uv + vec2<f32>(0.0, -step_uv.y), uv_lo, uv_hi);
        let c_tr = sample_back(base_uv + vec2<f32>(step_uv.x, -step_uv.y), uv_lo, uv_hi);
        let c_ml = sample_back(base_uv + vec2<f32>(-step_uv.x, 0.0), uv_lo, uv_hi);
        let c_mr = sample_back(base_uv + vec2<f32>(step_uv.x, 0.0), uv_lo, uv_hi);
        let c_bl = sample_back(base_uv + vec2<f32>(-step_uv.x, step_uv.y), uv_lo, uv_hi);
        let c_bc = sample_back(base_uv + vec2<f32>(0.0, step_uv.y), uv_lo, uv_hi);
        let c_br = sample_back(base_uv + vec2<f32>(step_uv.x, step_uv.y), uv_lo, uv_hi);

        // Normalized 3x3 Sobel gradients (* 0.25 so a 0->1 step yields gradient magnitude ~1.0).
        let gx_rgb = ((c_tr + 2.0 * c_mr + c_br) - (c_tl + 2.0 * c_ml + c_bl)) * 0.25;
        let gy_rgb = ((c_bl + 2.0 * c_bc + c_br) - (c_tl + 2.0 * c_tc + c_tr)) * 0.25;
        let grad_rgb = sqrt(gx_rgb * gx_rgb + gy_rgb * gy_rgb);
        let max_rgb_edge = max(grad_rgb.r, max(grad_rgb.g, grad_rgb.b));

        // Linear Rec.709 luminance Sobel gradient combined with max RGB-channel gradient.
        let gx_luma = luma_709(gx_rgb);
        let gy_luma = luma_709(gy_rgb);
        let luma_edge = sqrt(gx_luma * gx_luma + gy_luma * gy_luma);
        let edge = max(luma_edge, max_rgb_edge);

        let ink_thresh = max(u.ink.y, 0.02);
        var ink_blend: f32 = 0.0;
        if (ink_strength > 0.0001) {
            let ink_mask = smoothstep(ink_thresh, ink_thresh * 2.1, edge);
            ink_blend = clamp(ink_mask * ink_strength * u.ink_rgba.a, 0.0, 1.0);
            cel_rgb = mix(cel_rgb, u.ink_rgba.rgb, ink_blend);
        }

        // 6. Backlit rim highlight boost along bright high-gradient silhouette edges.
        if (rim_boost > 0.0001) {
            let avg_neighbor_rgb = (c_tl + c_tc + c_tr + c_ml + c_mr + c_bl + c_bc + c_br) * 0.125;
            let avg_luma = luma_709(avg_neighbor_rgb);
            let bright_side = smoothstep(0.02, 0.16, luma - avg_luma);
            let bright_gate = smoothstep(0.20, 0.72, luma);
            let rim_edge = smoothstep(ink_thresh * 0.45, ink_thresh * 1.65, edge);
            let rim_mask = rim_edge * bright_side * bright_gate * (1.0 - ink_blend * 0.55);
            let rim_color = mix(vec3<f32>(1.0), u.highlight_tint_rgba.rgb, 0.55);
            cel_rgb = cel_rgb + rim_color * (rim_mask * rim_boost * 0.85);
        }
    }

    // 7. Blend stylized cel result against raw 3D backdrop and emit opaque color.
    let final_rgb = mix(raw_rgb, cel_rgb, strength);
    return vec4<f32>(clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
