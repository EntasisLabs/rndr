// Full-frame anime post-processing shader for `rndr_animation`.
//
// Reads the rendered cutscene stage backdrop and applies, in exact visual order:
//   1. Slot-clamped UV coordinate mapping (prevents bleeding outside the stage rect)
//   2. Expanding shockwave ring UV refraction + cyan-white rim highlight
//   3. Radial zoom blur + radial RGB chromatic aberration (boosted inside shockwave)
//   4. 12-tap dual-ring anime halation bloom with soft knee & gentle highlight shoulder
//   5. Rotated 45-degree manga screen-tone halftone dots (preserving bright highlights)
//   6. High-contrast manga ink impact invert with local luminance edge accents
//   7. Theatrical cinema vignette + deterministic integer-hashed 35mm cel grain

struct PostUniforms {
    // Target-pixel slot rect: (rect_x, rect_y, rect_w, rect_h)
    rect: vec4<f32>,
    // Target dimensions & sampling settings: (target_w, target_h, scale, radial_blur_samples)
    viewport: vec4<f32>,
    // Focal point & directional FX: (focal_u, focal_v, radial_blur_strength, chromatic_strength)
    focal_blur: vec4<f32>,
    // Shockwave ring & bloom threshold: (shockwave_radius, shockwave_width, shockwave_strength, bloom_threshold)
    shock_bloom: vec4<f32>,
    // Bloom, halftone & impact invert: (bloom_intensity, halftone_strength, halftone_scale, impact_invert)
    style: vec4<f32>,
    // Film finish: (vignette, grain, grain_phase, unused)
    film: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: PostUniforms;
@group(0) @binding(1) var back_tex: texture_2d<f32>;
@group(0) @binding(2) var back_samp: sampler;

const PI: f32 = 3.14159265359;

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

fn sample_rgb(
    uv: vec2<f32>,
    chroma_offset: vec2<f32>,
    use_chroma: bool,
    uv_lo: vec2<f32>,
    uv_hi: vec2<f32>,
) -> vec3<f32> {
    if (!use_chroma) {
        return sample_back(uv, uv_lo, uv_hi);
    }
    // Red pushed outward (sampled inward), Green centered, Blue pulled inward (sampled outward).
    let r = sample_back(uv - chroma_offset, uv_lo, uv_hi).r;
    let g = sample_back(uv, uv_lo, uv_hi).g;
    let b = sample_back(uv + chroma_offset, uv_lo, uv_hi).b;
    return vec3<f32>(r, g, b);
}

fn extract_bloom(c: vec3<f32>, threshold: f32) -> vec3<f32> {
    let lum = luma_709(c);
    let knee = 0.18;
    let soft = clamp(lum - threshold + knee, 0.0, 2.0 * knee);
    let soft_contrib = (soft * soft) / max(4.0 * knee, 1.0e-4);
    let contrib = max(lum - threshold, soft_contrib);
    let factor = contrib / max(lum, 1.0e-4);
    return c * max(factor, 0.0);
}

fn bloom_shoulder(c: vec3<f32>) -> vec3<f32> {
    // C1-smooth highlight roll-off above 0.85 so radiant slashes/eyes glow without harsh clipping.
    let knee = vec3<f32>(0.85);
    let headroom = vec3<f32>(0.15);
    let excess = max(c - knee, vec3<f32>(0.0));
    let rolled = knee + (headroom * excess) / (excess + headroom);
    return min(c, rolled);
}

fn hash_grain(px: vec2<f32>, phase: f32) -> f32 {
    let ix = u32(max(floor(px.x), 0.0));
    let iy = u32(max(floor(px.y), 0.0));
    let pf = floor(phase);
    let p_wrap = pf - 65536.0 * floor(pf / 65536.0);
    let ip = u32(clamp(p_wrap, 0.0, 65535.0));
    var h: u32 = ix * 374761393u + iy * 668265263u + ip * 2147483647u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0x00ffffffu) / 16777215.0;
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    // 1. Coordinate mapping & strict slot-rect UV bounds (never bleed outside stage rect).
    let rect_size = max(u.rect.zw, vec2<f32>(1.0));
    let target_size = max(u.viewport.xy, vec2<f32>(1.0));
    let scale = max(u.viewport.z, 0.5);

    let local_uv = (p.xy - u.rect.xy) / rect_size;
    let tex_uv = p.xy / target_size;
    let local_to_tex = rect_size / target_size;

    let half_texel = vec2<f32>(0.5) / target_size;
    let raw_min = u.rect.xy / target_size;
    let raw_max = (u.rect.xy + u.rect.zw) / target_size;
    let uv_lo = min(raw_min + half_texel, raw_max);
    let uv_hi = max(raw_max - half_texel, uv_lo);

    let focal = u.focal_blur.xy;
    let aspect = rect_size.x / rect_size.y;
    let delta_local = local_uv - focal;
    let delta_aspect = vec2<f32>(delta_local.x * aspect, delta_local.y);
    let dist_aspect = length(delta_aspect);
    let safe_dist = max(dist_aspect, 1.0e-5);
    let dir_aspect = delta_aspect / safe_dist;
    let dir_local = vec2<f32>(dir_aspect.x / max(aspect, 1.0e-4), dir_aspect.y);

    // 2. Expanding shockwave ring UV distortion + luminous cyan-white rim highlight.
    let shock_r = u.shock_bloom.x;
    let shock_w = max(u.shock_bloom.y, 0.01);
    let shock_str = u.shock_bloom.z;

    var shock_uv_offset = vec2<f32>(0.0);
    var shock_rim: f32 = 0.0;
    var shock_core: f32 = 0.0;
    var shock_ring_mask: f32 = 0.0;

    if (shock_str > 0.0001) {
        let ring_delta = dist_aspect - shock_r;
        let abs_ring = abs(ring_delta);
        if (abs_ring < shock_w) {
            let norm_x = ring_delta / shock_w;
            let band = 1.0 - smoothstep(0.0, 1.0, abs_ring / shock_w);
            let wave = 0.045 * band * band + 0.024 * sin(norm_x * PI) * band;
            shock_uv_offset = -dir_local * (shock_str * wave) * local_to_tex;
            let crest = ring_delta / max(shock_w * 0.28, 0.004);
            shock_core = exp(-(crest * crest));
            shock_rim = shock_str * (shock_core * 0.52 + band * band * 0.16);
            shock_ring_mask = band * shock_str;
        }
    }

    let base_uv = clamp(tex_uv + shock_uv_offset, uv_lo, uv_hi);

    // 3. Radial zoom blur + radial RGB chromatic aberration (boosted inside shockwave ring).
    let blur_str = u.focal_blur.z;
    let chroma_str = u.focal_blur.w;
    let use_chroma = chroma_str > 0.001;

    var chroma_offset = vec2<f32>(0.0);
    if (use_chroma) {
        let radial_falloff = smoothstep(0.05, 0.75, dist_aspect);
        let ring_boost = 1.0 + shock_ring_mask * 1.35;
        let chroma_amp = chroma_str * (0.018 * radial_falloff + 0.012 * shock_ring_mask) * ring_boost;
        chroma_offset = dir_local * chroma_amp * local_to_tex;
    }

    var color = vec3<f32>(0.0);
    if (blur_str > 0.001) {
        let tap_count = clamp(i32(round(u.viewport.w)), 4, 24);
        let denom = f32(max(tap_count - 1, 1));
        let blur_vec = delta_local * (blur_str * 0.14) * local_to_tex;
        var acc = vec3<f32>(0.0);
        var w_sum: f32 = 0.0;
        for (var i: i32 = 0; i < tap_count; i = i + 1) {
            let frac = f32(i) / denom;
            let weight = 1.0 - frac * 0.72;
            let tap_uv = base_uv - blur_vec * frac;
            acc = acc + sample_rgb(tap_uv, chroma_offset, use_chroma, uv_lo, uv_hi) * weight;
            w_sum = w_sum + weight;
        }
        color = acc / max(w_sum, 1.0e-5);
    } else {
        color = sample_rgb(base_uv, chroma_offset, use_chroma, uv_lo, uv_hi);
    }

    if (shock_rim > 0.0001) {
        let rim_color = mix(vec3<f32>(0.58, 0.92, 1.0), vec3<f32>(1.0, 1.0, 1.0), shock_core);
        color = color + rim_color * shock_rim;
    }

    // 4. Anime halation bloom: 12-tap dual-ring star/circular bright-pass kernel + shoulder roll-off.
    let bloom_thresh = u.shock_bloom.w;
    let bloom_int = u.style.x;
    if (bloom_int > 0.0001) {
        let px_to_uv = vec2<f32>(1.0) / target_size;
        let r_inner = 4.5 * scale;
        let r_outer = 11.5 * scale;

        var dirs_inner = array<vec2<f32>, 6>(
            vec2<f32>(1.0, 0.0),
            vec2<f32>(0.5, 0.8660254),
            vec2<f32>(-0.5, 0.8660254),
            vec2<f32>(-1.0, 0.0),
            vec2<f32>(-0.5, -0.8660254),
            vec2<f32>(0.5, -0.8660254),
        );
        var dirs_outer = array<vec2<f32>, 6>(
            vec2<f32>(0.8660254, 0.5),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(-0.8660254, 0.5),
            vec2<f32>(-0.8660254, -0.5),
            vec2<f32>(0.0, -1.0),
            vec2<f32>(0.8660254, -0.5),
        );

        var bloom_acc = extract_bloom(color, bloom_thresh) * 1.2;
        var bloom_w: f32 = 1.2;
        for (var k: u32 = 0u; k < 6u; k = k + 1u) {
            let s1 = sample_back(base_uv + dirs_inner[k] * r_inner * px_to_uv, uv_lo, uv_hi);
            bloom_acc = bloom_acc + extract_bloom(s1, bloom_thresh) * 1.0;
            bloom_w = bloom_w + 1.0;

            let s2 = sample_back(base_uv + dirs_outer[k] * r_outer * px_to_uv, uv_lo, uv_hi);
            bloom_acc = bloom_acc + extract_bloom(s2, bloom_thresh) * 0.65;
            bloom_w = bloom_w + 0.65;
        }
        let bloom_halo = (bloom_acc / bloom_w) * (bloom_int * 1.15);
        color = bloom_shoulder(color + bloom_halo);
    }

    // 5. Manga halftone screen-tone dots: 45-degree grid modulating shadows/midtones while keeping highlights crisp.
    let ht_str = u.style.y;
    let ht_scale = max(u.style.z, 2.0);
    if (ht_str > 0.0001) {
        let stage_px = p.xy - u.rect.xy;
        let pitch = max(ht_scale * scale, 2.0);
        let rot_px = vec2<f32>(
            (stage_px.x + stage_px.y) * 0.70710678,
            (stage_px.y - stage_px.x) * 0.70710678,
        );
        let cell = fract(rot_px / pitch) - vec2<f32>(0.5);
        let dot_dist = length(cell);

        let lum = luma_709(color);
        let shadow_mask = 1.0 - smoothstep(0.42, 0.82, lum);
        let dot_radius = clamp((1.0 - lum) * 0.44, 0.0, 0.44);
        let aa = max(1.0 / pitch, 0.04);
        let in_dot = 1.0 - smoothstep(dot_radius - aa, dot_radius + aa, dot_dist);

        let toned = mix(color * 1.04, color * 0.24, in_dot);
        color = mix(color, toned, ht_str * shadow_mask);
    }

    // 6. High-contrast manga impact invert with local edge accent.
    let impact = u.style.w;
    if (impact > 0.0001) {
        let lum_c = luma_709(color);
        let step_uv = vec2<f32>(1.5 * scale) / target_size;
        let l_r = luma_709(sample_back(base_uv + vec2<f32>(step_uv.x, 0.0), uv_lo, uv_hi));
        let l_l = luma_709(sample_back(base_uv - vec2<f32>(step_uv.x, 0.0), uv_lo, uv_hi));
        let l_d = luma_709(sample_back(base_uv + vec2<f32>(0.0, step_uv.y), uv_lo, uv_hi));
        let l_u = luma_709(sample_back(base_uv - vec2<f32>(0.0, step_uv.y), uv_lo, uv_hi));
        let edge = clamp(abs(l_r - l_l) + abs(l_d - l_u), 0.0, 1.0);
        let edge_accent = smoothstep(0.14, 0.42, edge);

        let binarized = smoothstep(0.36, 0.56, 1.0 - lum_c);
        let ink_tone = clamp(
            binarized * (1.0 - edge_accent * 0.75) + (1.0 - binarized) * edge_accent * 0.85,
            0.0,
            1.0,
        );
        color = mix(color, vec3<f32>(ink_tone), impact);
    }

    // 7. Cinema vignette & deterministic 35mm cel grain.
    let vignette = u.film.x;
    if (vignette > 0.0001) {
        let vig_d = (local_uv - vec2<f32>(0.5, 0.5)) * 2.0;
        let vig_edge = smoothstep(0.45, 1.95, dot(vig_d, vig_d));
        color = color * (1.0 - vignette * 0.72 * vig_edge);
    }

    let grain = u.film.y;
    let grain_phase = u.film.z;
    if (grain > 0.0001) {
        let g = (hash_grain(p.xy, grain_phase) - 0.5) * 2.0;
        let lum_g = luma_709(color);
        let mid_weight = 0.55 + 0.45 * (1.0 - abs(lum_g * 2.0 - 1.0));
        color = color + vec3<f32>(g * grain * 0.14 * mid_weight);
    }

    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
