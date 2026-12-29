// Procedural sakuga anime GPU VFX overlay shader.
//
// Composites 4 layered procedural effects in premultiplied alpha directly over
// the cutscene stage without requiring a backdrop copy:
//   1. Radial speedlines with authentic 12fps (on-2s) stepped flicker
//   2. Rising turbulent ki / spirit energy aura with cel contour bands
//   3. Anamorphic energy beam / slash flare with longitudinal plasma streaks
//   4. Expanding plasma shockwave ring with radial spark spikes

struct VfxUniforms {
    // [rect_x, rect_y, rect_w, rect_h] in target pixels.
    rect: vec4<f32>,
    // [target_w, target_h, center_u, center_v].
    viewport: vec4<f32>,
    // [speedlines_intensity, speedlines_density, speedlines_inner_radius, phase].
    speed: vec4<f32>,
    // Radial speedlines RGBA.
    speed_rgba: vec4<f32>,
    // [aura_intensity, aura_radius, ring_intensity, ring_radius].
    aura: vec4<f32>,
    // Hot inner core RGBA (shared by aura core and shockwave inner lip).
    aura_primary: vec4<f32>,
    // Electric outer plasma RGBA (shared by aura outer flame and shockwave corona).
    aura_secondary: vec4<f32>,
    // [beam_intensity, beam_angle_rad, beam_width, ring_width].
    beam: vec4<f32>,
    // Anamorphic energy beam RGBA.
    beam_rgba: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: VfxUniforms;

const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(idx & 1u), f32((idx >> 1u) & 1u));
    let target_size = max(u.viewport.xy, vec2<f32>(1.0, 1.0));
    let ndc = (u.rect.xy + corner * u.rect.zw) / target_size * 2.0 - vec2<f32>(1.0, 1.0);
    return vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
}

// Precision-stable hash avoiding sin() platform divergence across GPU drivers.
fn hash21(p_in: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p_in.x, p_in.y, p_in.x) * 0.1031);
    p3 = p3 + vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33, 33.33, 33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

// Smooth 2D value noise with cubic Hermite interpolation.
fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (vec2<f32>(3.0, 3.0) - 2.0 * f);

    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));

    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// 4-octave domain-rotated fbm for turbulent plasma and ki flames.
fn fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var value = 0.0;
    var amp = 0.5;
    let rot = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
    for (var i: i32 = 0; i < 4; i = i + 1) {
        value = value + amp * vnoise(p);
        p = rot * p * 2.03 + vec2<f32>(17.1, 31.7);
        amp = amp * 0.5;
    }
    return value;
}

// One seamless 360-degree angular octave of tapered anime speedline needles.
fn speedline_octave(
    angle_01: f32,
    r: f32,
    inner_r: f32,
    density: f32,
    seed: f32,
) -> f32 {
    let n = max(floor(density + 0.5), 8.0);
    let u_ang = angle_01 * n;
    let cell = floor(u_ang);
    let f = fract(u_ang);
    let cell_w = cell - floor(cell / n) * n;

    let rnd_presence = hash21(vec2<f32>(cell_w, seed));
    let rnd_start = hash21(vec2<f32>(cell_w + 37.0, seed + 11.3));
    let rnd_width = hash21(vec2<f32>(cell_w + 91.0, seed + 23.7));

    let active_w = smoothstep(0.32, 0.62, rnd_presence);
    let start_r = inner_r * (0.82 + 0.55 * rnd_start);
    let span = max(0.88 - start_r, 0.14);
    let r_prog = clamp((r - start_r) / span, 0.0, 1.0);

    // Tapered anime needle: razor-thin near inner_r, widening dynamically toward edges.
    let half_w = mix(0.015, 0.36 * (0.45 + 0.55 * rnd_width), pow(max(r_prog, 1.0e-5), 1.25));
    let d_ray = abs(f - 0.5) * 2.0;
    let needle = 1.0 - smoothstep(half_w * 0.48, half_w + 0.02, d_ray);

    let tip_fade = smoothstep(0.0, 0.16, r_prog);
    let outer_boost = 0.55 + 0.45 * r_prog;
    return needle * active_w * tip_fade * outer_boost;
}

// Layer 1: Procedural GPU radial speedlines with 12fps/on-2s stepped flicker.
fn eval_speedlines(angle_01: f32, r: f32, phase: f32) -> vec4<f32> {
    let intensity = u.speed.x;
    if (intensity <= 1.0e-4) {
        return vec4<f32>(0.0);
    }

    let density = max(u.speed.y, 8.0);
    let inner_r = u.speed.z;
    let step_t = floor(phase * 12.0);

    let primary = speedline_octave(angle_01, r, inner_r, density, step_t * 3.17 + 1.0);
    let fine = speedline_octave(
        angle_01,
        r,
        inner_r * 1.08,
        density * 1.85,
        step_t * 7.43 + 19.3,
    );

    let combined = clamp(primary * 0.92 + fine * 0.58, 0.0, 1.0);
    let streak = smoothstep(0.10, 0.68, combined);
    let hot = smoothstep(0.68, 0.95, combined);

    let rgb = mix(u.speed_rgba.rgb, vec3<f32>(1.0), hot * 0.42);
    let strength = streak * intensity * u.speed_rgba.a;
    return vec4<f32>(rgb * strength, strength * 0.85);
}

// Layer 2: Rising turbulent anime ki / spirit energy aura with cel contour bands.
fn eval_aura(delta: vec2<f32>, phase: f32) -> vec4<f32> {
    let intensity = u.aura.x;
    if (intensity <= 1.0e-4) {
        return vec4<f32>(0.0);
    }

    let radius = max(u.aura.y, 0.04);

    // Teardrop / rising flame-pillar silhouette: taller above center (y < 0 in y-down space).
    let up_bias = select(1.22, 0.64, delta.y < 0.0);
    let rise = clamp(-delta.y / (radius * 1.55), 0.0, 1.25);
    let pinch = mix(0.92, 1.62, rise * rise);
    let shaped = vec2<f32>(delta.x * pinch, delta.y * up_bias) / radius;
    let env_r = length(shaped);

    // Domain-warped upward-scrolling fbm (y + phase * 3.5 rises upward in y-down space).
    let flow = vec2<f32>(delta.x / radius * 2.5, delta.y / radius * 1.65 + phase * 3.5);
    let warp = fbm(flow * 1.3 + vec2<f32>(4.2, phase * 1.6));
    let flame_n = fbm(flow + vec2<f32>((warp - 0.5) * 1.3, phase * 1.1));

    // Jagged licking vertical energy tongues.
    let tongue_uv = vec2<f32>(
        delta.x / radius * 6.2 + (warp - 0.5) * 1.6,
        delta.y / radius * 1.35 + phase * 4.8,
    );
    let tongue_n = vnoise(tongue_uv);
    let lick_weight = smoothstep(0.0, 0.85, rise + 0.22);

    let turb = (flame_n - 0.40) * 0.88 + (tongue_n - 0.45) * 0.46 * lick_weight;
    let field = 1.0 - env_r + turb;

    // Stepped anime cel energy contour bands — blazing flame shroud around the silhouette
    // with a translucent interior window so the character inside stays crisp and readable.
    let outer_glow = smoothstep(-0.32, 0.14, field) * 0.42;
    let band_outer = smoothstep(0.03, 0.10, field);
    let band_mid = smoothstep(0.28, 0.35, field);
    let rim_line = smoothstep(0.01, 0.08, field) * (1.0 - smoothstep(0.14, 0.28, field));
    let inner_rim = smoothstep(0.24, 0.36, field) * (1.0 - smoothstep(0.42, 0.62, field));
    let shroud_mask = mix(0.24, 1.0, smoothstep(0.22, 0.76, env_r));

    let primary_rgb = u.aura_primary.rgb;
    let secondary_rgb = u.aura_secondary.rgb;
    let hot_rim_rgb = mix(primary_rgb, vec3<f32>(1.0), 0.78);
    let mid_rgb = mix(secondary_rgb, primary_rgb, 0.55);

    var rgb = secondary_rgb * (outer_glow * 0.85 + band_outer * 0.62 * shroud_mask);
    rgb = rgb + mid_rgb * (band_mid * 0.42 * shroud_mask);
    rgb = rgb + hot_rim_rgb * (rim_line * 0.95 + inner_rim * 0.55);

    let aura_alpha = max(u.aura_primary.a, u.aura_secondary.a);
    let scale = intensity * aura_alpha;
    let cov = (outer_glow * 0.28 + band_outer * 0.34 * shroud_mask + rim_line * 0.45 + inner_rim * 0.22) * scale;
    return vec4<f32>(rgb * scale, clamp(cov, 0.0, 0.88));
}

// Layer 3: Anamorphic energy beam / slash flare with perpendicular center lens glint.
fn eval_beam(delta: vec2<f32>, phase: f32) -> vec4<f32> {
    let intensity = u.beam.x;
    if (intensity <= 1.0e-4) {
        return vec4<f32>(0.0);
    }

    let angle = u.beam.y;
    let width = max(u.beam.z, 0.004);

    // Rotate offset by -beam_angle_rad into beam-aligned (along, perp) coordinates.
    let ca = cos(-angle);
    let sa = sin(-angle);
    let along = delta.x * ca - delta.y * sa;
    let perp = delta.x * sa + delta.y * ca;
    let ap = abs(perp);

    // Longitudinal energy pulse streaks racing along the beam.
    let pulse_uv = vec2<f32>(along * 5.0 - phase * 18.0, perp / width * 1.35);
    let pulse_n = fbm(pulse_uv);
    let streak_n = vnoise(vec2<f32>(along * 2.8 - phase * 26.0, perp / width * 4.2));

    // Blazing white-hot inner core along abs(perp) < beam_width * 0.28.
    let core_w = width * (0.28 + 0.06 * (pulse_n - 0.5));
    let core = 1.0 - smoothstep(core_w * 0.42, max(core_w, 0.0015), ap);

    // Turbulent plasma edge sheath + atmospheric bloom halo.
    let sheath_w = width * (0.95 + 0.48 * (pulse_n - 0.35));
    let sheath_d = max(ap / max(sheath_w * 0.72, 0.002), 1.0e-5);
    let sheath = exp(-pow(sheath_d, 1.65));
    let filaments = sheath * (0.72 + 0.55 * smoothstep(0.32, 0.82, streak_n));
    let wide_halo = exp(-ap / max(width * 2.8, 0.012)) * 0.34;

    // Subtle perpendicular anamorphic lens flare glint at the focal origin.
    let perp_spike = exp(-abs(along) / max(width * 0.65, 0.006))
        * exp(-ap / max(width * 5.2, 0.09));
    let center_glint = exp(-(along * along + perp * perp) / max(width * width * 3.6, 0.0005));
    let flare = perp_spike * 0.65 + center_glint * 0.85;

    let beam_rgb = u.beam_rgba.rgb;
    let rgb_sheath = beam_rgb * (filaments * 0.95 + wide_halo + perp_spike * 0.55);
    let rgb_core = mix(beam_rgb, vec3<f32>(1.0), 0.82)
        * (core * 1.15 + center_glint * 0.85 + perp_spike * 0.35);

    let scale = intensity * u.beam_rgba.a;
    let cov = (core * 0.85 + sheath * 0.50 + wide_halo * 0.32 + flare * 0.38) * scale;
    return vec4<f32>((rgb_sheath + rgb_core) * scale, clamp(cov, 0.0, 1.0));
}

// Layer 4: Expanding plasma shockwave ring with hot inner lip, corona, and spark spikes.
fn eval_ring(r: f32, theta: f32, angle_01: f32, phase: f32) -> vec4<f32> {
    let intensity = u.aura.z;
    if (intensity <= 1.0e-4) {
        return vec4<f32>(0.0);
    }

    let ring_r = u.aura.w;
    let ring_w = max(u.beam.w, 0.01);
    let dr = r - ring_r;

    // Unit-circle sampling guarantees 100% seamless 360-degree ring turbulence.
    let dir = vec2<f32>(cos(theta), sin(theta));
    let ring_turb = fbm(dir * 4.5 + vec2<f32>(r * 5.5 - phase * 4.5, phase * 2.1));

    // Sharp hot inner lip (aura_primary).
    let lip_offset = dr + (ring_turb - 0.5) * ring_w * 0.24;
    let lip_t = lip_offset / max(ring_w * 0.20, 0.003);
    let hot_lip = exp(-lip_t * lip_t);

    // Turbulent outer trailing corona (aura_secondary).
    let band = dr / ring_w;
    let corona_w = 0.62 + 0.42 * ring_turb;
    let corona_t = (band + 0.14) / corona_w;
    let corona_env = exp(-corona_t * corona_t);
    let corona = corona_env * (0.62 + 0.68 * ring_turb);

    // Radial spark spikes bursting outward along the shockwave rim.
    let spark_n = 48.0;
    let su = angle_01 * spark_n;
    let scell = floor(su);
    let sf = fract(su);
    let scell_w = scell - floor(scell / spark_n) * spark_n;
    let step_s = floor(phase * 12.0);
    let s_rand = hash21(vec2<f32>(scell_w, step_s * 5.13 + 3.7));
    let s_len = ring_w * (0.75 + 1.55 * s_rand);
    let s_radial = smoothstep(-ring_w * 0.25, ring_w * 0.10, dr)
        * (1.0 - smoothstep(0.0, max(s_len, 0.01), max(dr, 0.0)));
    let s_taper = clamp(1.0 - max(dr, 0.0) / max(s_len, 0.01), 0.0, 1.0);
    let s_half_w = mix(0.02, 0.26, s_taper);
    let s_ang = 1.0 - smoothstep(s_half_w * 0.45, s_half_w + 0.03, abs(sf - 0.5) * 2.0);
    let sparks = s_ang * s_radial * smoothstep(0.38, 0.85, s_rand);

    let lip_rgb = mix(u.aura_primary.rgb, vec3<f32>(1.0), 0.58);
    let spark_rgb = mix(u.aura_secondary.rgb, u.aura_primary.rgb, 0.62);

    let ring_alpha = max(u.aura_primary.a, u.aura_secondary.a);
    let scale = intensity * ring_alpha;
    let rgb = (u.aura_secondary.rgb * corona * 0.85
        + lip_rgb * hot_lip * 1.15
        + spark_rgb * sparks * 0.95)
        * scale;
    let cov = (hot_lip * 0.82 + corona * 0.48 + sparks * 0.55) * scale;
    return vec4<f32>(rgb, clamp(cov, 0.0, 1.0));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let rect_size = max(u.rect.zw, vec2<f32>(1.0, 1.0));
    let uv = (pos.xy - u.rect.xy) / rect_size;
    let aspect = rect_size.x / rect_size.y;
    let center = u.viewport.zw;

    // Aspect-corrected polar coordinates normalized to stage height.
    let delta = vec2<f32>((uv.x - center.x) * aspect, uv.y - center.y);
    let r = length(delta);
    let safe_delta = select(delta, vec2<f32>(1.0e-5, 0.0), r < 1.0e-5);
    let theta = atan2(safe_delta.y, safe_delta.x);
    let angle_01 = clamp((theta + PI) / TAU, 0.0, 0.999999);
    let phase = u.speed.w;

    var rgb_acc = vec3<f32>(0.0);
    var alpha_acc = 0.0;

    // Layer 1: Radial speedlines.
    let l_speed = eval_speedlines(angle_01, r, phase);
    rgb_acc = rgb_acc + l_speed.rgb;
    alpha_acc = alpha_acc + l_speed.a * (1.0 - alpha_acc);

    // Layer 2: Rising ki / spirit aura.
    let l_aura = eval_aura(delta, phase);
    rgb_acc = rgb_acc + l_aura.rgb;
    alpha_acc = alpha_acc + l_aura.a * (1.0 - alpha_acc);

    // Layer 3: Anamorphic energy beam / slash flare.
    let l_beam = eval_beam(delta, phase);
    rgb_acc = rgb_acc + l_beam.rgb;
    alpha_acc = alpha_acc + l_beam.a * (1.0 - alpha_acc);

    // Layer 4: Expanding shockwave ring.
    let l_ring = eval_ring(r, theta, angle_01, phase);
    rgb_acc = rgb_acc + l_ring.rgb;
    alpha_acc = alpha_acc + l_ring.a * (1.0 - alpha_acc);

    // Hot-core white halation bleed when overlapping energy layers exceed 1.0.
    let peak = max(rgb_acc.r, max(rgb_acc.g, rgb_acc.b));
    let white_bleed = max(peak - 1.0, 0.0) * 0.45;
    let out_rgb = clamp(rgb_acc + vec3<f32>(white_bleed), vec3<f32>(0.0), vec3<f32>(1.0));
    let out_a = clamp(alpha_acc, 0.0, 1.0);

    return vec4<f32>(out_rgb, out_a);
}
