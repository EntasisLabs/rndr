// Production HDR water rendering pass: depth-based Beer-Lambert turquoise absorption,
// animated dual-scroll multi-directional + FBM wave normals, screen-space refraction
// with submerged depth guard, projected dual-layer Voronoi caustics, Schlick Fresnel
// sky reflection + GGX sun glitter, lacy shoreline/emergent-rock contact foam, and
// above-waterline wet sand darkening.
//
// Fullscreen-triangle fragment pass (no compute shaders or storage textures)
// portable across Vulkan, Metal, DX12, and WebGPU.

const WATER_PI: f32 = 3.14159265359;
const WATER_SKY_DEPTH: f32 = 0.99999;
const WATER_MAX_HDR: f32 = 65000.0;

struct WaterUniform {
    // 0..16: Inverse of camera (projection * view): clip NDC -> world space.
    inv_view_proj: mat4x4<f32>,
    // 16..32: Camera (projection * view): world space -> clip NDC.
    view_proj: mat4x4<f32>,
    // 32..36: xyz = camera world eye position, w = water plane Y elevation.
    eye_level: vec4<f32>,
    // 36..40: xy = bounds_min (XZ), zw = bounds_max (XZ).
    bounds: vec4<f32>,
    // 40..44: xyz = unit vector toward directional sun light, w = sun valid flag (1.0/0.0).
    sun_dir_valid: vec4<f32>,
    // 44..48: rgb = linear HDR sun radiance, w = animation clock in seconds.
    sun_color_time: vec4<f32>,
    // 48..52: rgb = linear sky zenith colour, w = water enabled flag (1.0/0.0).
    sky_zenith_enabled: vec4<f32>,
    // 52..56: rgb = linear sky horizon colour, w = Fresnel F0 at normal incidence.
    sky_horizon_f0: vec4<f32>,
    // 56..60: rgb = linear shallow scatter tint, w = micro-roughness for GGX glitter.
    shallow_rough: vec4<f32>,
    // 60..64: rgb = linear deep scatter tint, w = UV refraction strength.
    deep_refract: vec4<f32>,
    // 64..68: rgb = Beer-Lambert absorption coefficients (1/m), w = wave_amplitude.
    absorption_amp: vec4<f32>,
    // 68..72: x = wave_frequency, y = wave_speed, z = caustics_intensity, w = caustics_scale.
    wave_caustics: vec4<f32>,
    // 72..76: x = foam_width, y = foam_intensity, z = wet_band_height, w = wet_darkening.
    foam_wet: vec4<f32>,
    // 76..80: xy = target dimensions in pixels, zw = reciprocal dimensions.
    sizes: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: WaterUniform;
@group(0) @binding(1) var opaque_hdr_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var linear_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn water_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn sanitize_hdr_scalar(v: f32) -> f32 {
    let non_neg = select(0.0, v, v >= 0.0);
    return select(WATER_MAX_HDR, non_neg, non_neg <= WATER_MAX_HDR);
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

fn reconstruct_world_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = u.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

fn in_water_bounds(xz: vec2<f32>) -> bool {
    return xz.x >= u.bounds.x && xz.x <= u.bounds.z
        && xz.y >= u.bounds.y && xz.y <= u.bounds.w;
}

// Deterministic sin-free 2D hash returning a scalar in [0, 1).
fn water_hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

// Deterministic sin-free 2D hash returning a 2D point in [0, 1)^2.
fn water_hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.xx + p3.yz) * p3.zy);
}

// Smooth bilinear 2D value noise in [0, 1].
fn water_value_noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);

    let a = water_hash21(i + vec2<f32>(0.0, 0.0));
    let b = water_hash21(i + vec2<f32>(1.0, 0.0));
    let c = water_hash21(i + vec2<f32>(0.0, 1.0));
    let d = water_hash21(i + vec2<f32>(1.0, 1.0));

    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// 3-octave 2D FBM in [0, 1] with domain rotation to suppress grid alignment.
fn water_fbm2(p: vec2<f32>) -> f32 {
    var sum: f32 = 0.0;
    var amp: f32 = 0.5;
    var pos = p;
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    for (var o: u32 = 0u; o < 3u; o += 1u) {
        sum += amp * water_value_noise2(pos);
        pos = rot * (pos * 2.07) + vec2<f32>(13.7, 29.3);
        amp *= 0.5;
    }
    return clamp(sum / 0.875, 0.0, 1.0);
}

// Animated cellular Voronoi edge field in [0, 1] peaking sharply along caustic ridges.
fn voronoi_edge(p: vec2<f32>, phase_t: f32) -> f32 {
    let n = floor(p);
    let f = fract(p);

    var d1: f32 = 8.0;
    var d2: f32 = 8.0;

    for (var dy: i32 = -1; dy <= 1; dy += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let g = vec2<f32>(f32(dx), f32(dy));
            let h = water_hash22(n + g);
            let jitter = 0.5 + 0.38 * sin(phase_t + 6.2831853 * h);
            let r = g + jitter - f;
            let dist = length(r);
            if (dist < d1) {
                d2 = d1;
                d1 = dist;
            } else if (dist < d2) {
                d2 = dist;
            }
        }
    }

    let edge_dist = max(d2 - d1, 0.0);
    return exp(-6.2 * edge_dist);
}

// Dual counter-scrolling rotated Voronoi caustic web in [0, ~1.5].
fn eval_caustics(proj_xz: vec2<f32>, scale: f32, time: f32, speed: f32) -> f32 {
    let t = time * max(speed, 0.15);
    let p_a = proj_xz * scale + vec2<f32>(t * 0.24, t * 0.15);
    let rot = mat2x2<f32>(0.7986, -0.6018, 0.6018, 0.7986);
    let p_b = (rot * proj_xz) * (scale * 1.31) + vec2<f32>(-t * 0.19, t * 0.27);

    let c_a = voronoi_edge(p_a, t * 0.95);
    let c_b = voronoi_edge(p_b, -t * 0.80 + 1.7);

    let web = pow(clamp(0.5 * (c_a + c_b), 0.0, 1.0), 2.3);
    let nodes = c_a * c_b;
    return clamp(web * 0.85 + nodes * 0.95, 0.0, 1.8);
}

struct WaveSample {
    normal: vec3<f32>,
    crest: f32,
}

// Layered 4-direction trochoidal Gerstner waves + dual-scroll FBM micro-ripples.
fn eval_wave_surface(
    xz: vec2<f32>,
    time: f32,
    freq: f32,
    speed: f32,
    amplitude: f32,
    vertical_depth: f32,
    cam_dist: f32,
) -> WaveSample {
    if (amplitude <= 1e-5) {
        return WaveSample(vec3<f32>(0.0, 1.0, 0.0), 0.0);
    }

    let k_base = freq * 6.2831853;
    let t = time * speed;

    // 4 non-commensurate wave directions so ripples never form a visible grid.
    let d0 = vec2<f32>(0.860, 0.510);
    let d1 = vec2<f32>(-0.420, 0.908);
    let d2 = vec2<f32>(0.312, -0.950);
    let d3 = vec2<f32>(-0.928, -0.373);

    let ph0 = dot(xz, d0) * (k_base * 1.00) + t * 1.65;
    let ph1 = dot(xz, d1) * (k_base * 1.47) + t * 2.05;
    let ph2 = dot(xz, d2) * (k_base * 2.31) - t * 1.50;
    let ph3 = dot(xz, d3) * (k_base * 3.67) + t * 2.45;

    // Slightly sharpened wave profile h(p) = sin(p) + 0.20 * sin(2p), dh/dp = cos(p) + 0.40 * cos(2p).
    let g0 = (cos(ph0) + 0.40 * cos(2.0 * ph0)) * 0.34;
    let g1 = (cos(ph1) + 0.40 * cos(2.0 * ph1)) * 0.26;
    let g2 = (cos(ph2) + 0.40 * cos(2.0 * ph2)) * 0.20;
    let g3 = (cos(ph3) + 0.40 * cos(2.0 * ph3)) * 0.14;

    var slope = d0 * g0 + d1 * g1 + d2 * g2 + d3 * g3;
    let wave_h = (sin(ph0) * 0.38 + sin(ph1) * 0.28 + sin(ph2) * 0.20 + sin(ph3) * 0.14);

    // Dual counter-scrolling FBM micro-ripple finite-difference gradient.
    let fbm_scale = freq * 3.1;
    let eps: f32 = 0.08;
    let uv_a = xz * fbm_scale + vec2<f32>(t * 0.38, -t * 0.24);
    let uv_b = xz * (fbm_scale * 1.53) + vec2<f32>(-t * 0.29, -t * 0.41);

    let h_c = 0.55 * water_fbm2(uv_a) + 0.45 * water_fbm2(uv_b);
    let h_x = 0.55 * water_fbm2(uv_a + vec2<f32>(eps, 0.0))
        + 0.45 * water_fbm2(uv_b + vec2<f32>(eps * 1.53, 0.0));
    let h_z = 0.55 * water_fbm2(uv_a + vec2<f32>(0.0, eps))
        + 0.45 * water_fbm2(uv_b + vec2<f32>(0.0, eps * 1.53));
    let fbm_grad = vec2<f32>(h_x - h_c, h_z - h_c) / eps;

    slope += fbm_grad * 0.42;

    // Gently calm waves at ultra-shallow shoreline and attenuate far micro-shimmer.
    let depth_damp = mix(0.45, 1.0, smoothstep(0.0, 0.65, vertical_depth));
    let dist_damp = 1.0 / (1.0 + max(cam_dist, 0.0) * 0.014);
    let scaled_slope = clamp(
        slope * (amplitude * 0.95 * depth_damp * dist_damp),
        vec2<f32>(-1.1),
        vec2<f32>(1.1),
    );
    let normal = normalize(vec3<f32>(-scaled_slope.x, 1.0, -scaled_slope.y));
    return WaveSample(normal, wave_h);
}

@fragment
fn water_fs(in: VsOut) -> @location(0) vec4<f32> {
    let dims = max(u.sizes.xy, vec2<f32>(1.0));
    let max_px = vec2<i32>(dims) - vec2<i32>(1);
    let cpx = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);
    let uv = (vec2<f32>(cpx) + vec2<f32>(0.5)) / dims;

    let opaque_raw = textureLoad(opaque_hdr_tex, cpx, 0);
    let opaque_rgb = sanitize_hdr(opaque_raw.rgb);
    let opaque_alpha = sanitize_alpha(opaque_raw.a);

    // Water disabled: pass through opaque HDR target untouched.
    if (u.sky_zenith_enabled.w < 0.5) {
        return vec4<f32>(opaque_rgb, opaque_alpha);
    }

    let raw_depth = clamp(textureLoad(depth_tex, cpx, 0), 0.0, 1.0);
    let is_sky = raw_depth >= WATER_SKY_DEPTH;

    let eye = u.eye_level.xyz;
    let water_level = u.eye_level.w;
    let ray_pt = reconstruct_world_pos(uv, 0.5);
    let ray_vec = ray_pt - eye;
    let ray_dir = ray_vec / max(length(ray_vec), 1e-5);

    var opaque_world = vec3<f32>(0.0);
    var t_opaque: f32 = 1e6;
    if (!is_sky) {
        opaque_world = reconstruct_world_pos(uv, raw_depth);
        t_opaque = length(opaque_world - eye);
    }

    let sun_dir = u.sun_dir_valid.xyz;
    let has_sun = u.sun_dir_valid.w > 0.5 && dot(sun_dir, sun_dir) > 0.25;
    let sun_color = max(u.sun_color_time.rgb, vec3<f32>(0.0));
    let time = u.sun_color_time.w;
    let sky_zenith = max(u.sky_zenith_enabled.rgb, vec3<f32>(0.0));
    let sky_horizon = max(u.sky_horizon_f0.rgb, vec3<f32>(0.0));
    let wet_band_height = u.foam_wet.z;
    let wet_darkening = u.foam_wet.w;

    // Intersect camera ray with horizontal water surface y = water_level.
    var hit_water = false;
    var t_water: f32 = -1.0;
    var water_hit = vec3<f32>(0.0);
    if (abs(ray_dir.y) > 1e-5) {
        t_water = (water_level - eye.y) / ray_dir.y;
        if (t_water > 0.0 && t_water < t_opaque) {
            water_hit = eye + ray_dir * t_water;
            hit_water = in_water_bounds(water_hit.xz);
        }
    }

    // Above-waterline wet sand darkening & damp specular sheen.
    if (!hit_water) {
        if (!is_sky
            && wet_band_height > 1e-4
            && in_water_bounds(opaque_world.xz)
            && opaque_world.y >= water_level
            && opaque_world.y < water_level + wet_band_height
        ) {
            let shore_wave = (water_value_noise2(opaque_world.xz * 1.45) - 0.5)
                * 0.16 * wet_band_height;
            let h_above = max(opaque_world.y - water_level + shore_wave, 0.0);
            let wetness = 1.0 - smoothstep(0.0, wet_band_height, h_above);

            var wet_rgb = opaque_rgb * mix(1.0, wet_darkening, wetness);

            let v_dir = -ray_dir;
            let up_nv = clamp(v_dir.y, 0.0, 1.0);
            let damp_fresnel = 0.02 + 0.98 * pow(1.0 - up_nv, 5.0);
            let damp_sky = mix(sky_horizon, sky_zenith, 0.35) * (damp_fresnel * 0.22 * wetness);
            var damp_sun = vec3<f32>(0.0);
            if (has_sun && sun_dir.y > 0.0) {
                let h_vec = normalize(sun_dir + v_dir);
                let nh = max(h_vec.y, 0.0);
                damp_sun = sun_color * (pow(nh, 40.0) * 0.10 * wetness);
            }
            wet_rgb += damp_sky + damp_sun;
            return vec4<f32>(sanitize_hdr(wet_rgb), opaque_alpha);
        }
        return vec4<f32>(opaque_rgb, opaque_alpha);
    }

    // Submerged water column depth and optical path length.
    let vertical_depth = select(max(water_level - opaque_world.y, 0.0), 40.0, is_sky);
    let ray_water_dist = select(max(t_opaque - t_water, 0.0), 40.0, is_sky);

    let wave_amp = u.absorption_amp.w;
    let wave_freq = u.wave_caustics.x;
    let wave_speed = u.wave_caustics.y;
    let wave = eval_wave_surface(
        water_hit.xz,
        time,
        wave_freq,
        wave_speed,
        wave_amp,
        vertical_depth,
        t_water,
    );
    let n_w = wave.normal;

    // Screen-space refraction with submerged depth guard so above-water rocks,
    // dock pilings, and dry beaches never bleed into underwater refraction.
    let refract_strength = u.deep_refract.w;
    let refract_scale = refract_strength * clamp(vertical_depth * 0.6, 0.0, 1.0);
    let candidate_uv = clamp(uv + n_w.xz * refract_scale, vec2<f32>(0.001), vec2<f32>(0.999));
    let cand_px = clamp(vec2<i32>(candidate_uv * dims), vec2<i32>(0), max_px);
    let cand_depth = clamp(textureLoad(depth_tex, cand_px, 0), 0.0, 1.0);
    let cand_is_sky = cand_depth >= WATER_SKY_DEPTH;
    var cand_world = vec3<f32>(0.0);
    var cand_submerged = cand_is_sky;
    if (!cand_is_sky) {
        cand_world = reconstruct_world_pos(candidate_uv, cand_depth);
        cand_submerged = cand_world.y <= water_level + 0.02;
    }

    var refract_rgb = opaque_rgb;
    var refract_world = opaque_world;
    var refract_is_sky = is_sky;
    var eff_vertical_depth = vertical_depth;
    var eff_ray_dist = ray_water_dist;
    if (cand_submerged) {
        refract_rgb = sanitize_hdr(
            textureSampleLevel(opaque_hdr_tex, linear_sampler, candidate_uv, 0.0).rgb
        );
        refract_world = cand_world;
        refract_is_sky = cand_is_sky;
        if (!cand_is_sky) {
            eff_vertical_depth = max(water_level - cand_world.y, 0.0);
            eff_ray_dist = max(length(cand_world - eye) - t_water, 0.0);
        } else {
            eff_vertical_depth = 40.0;
            eff_ray_dist = 40.0;
        }
    }

    // Dual-layer Voronoi caustics projected onto submerged terrain/rocks along sun direction.
    let caustics_intensity = u.wave_caustics.z;
    let caustics_scale = u.wave_caustics.w;
    var refracted_with_caustics = refract_rgb;
    if (!refract_is_sky && caustics_intensity > 1e-4 && has_sun && sun_dir.y > 0.02) {
        let caustic_depth = max(water_level - refract_world.y, 0.0);
        let sun_y_safe = max(sun_dir.y, 0.25);
        let proj_xz = refract_world.xz
            + sun_dir.xz * (caustic_depth / sun_y_safe)
            + n_w.xz * 0.18;
        let caustic_web = eval_caustics(proj_xz, caustics_scale, time, wave_speed);
        let depth_fade = exp(-caustic_depth * 0.42) * smoothstep(0.02, 0.18, caustic_depth);
        let sun_elev = clamp(sun_dir.y * 1.35, 0.0, 1.0);
        let caustic_tint = sun_color * vec3<f32>(1.05, 1.02, 0.92);
        refracted_with_caustics += caustic_tint
            * (caustic_web * caustics_intensity * depth_fade * sun_elev * 0.55);
    }

    // Depth-based Beer-Lambert spectral absorption and shallow->deep volume scatter.
    let absorption = max(u.absorption_amp.rgb, vec3<f32>(0.0));
    let shallow_color = max(u.shallow_rough.rgb, vec3<f32>(0.0));
    let deep_color = max(u.deep_refract.rgb, vec3<f32>(0.0));
    let trans = exp(-absorption * min(eff_ray_dist, 30.0));
    let scatter_t = 1.0 - exp(-eff_vertical_depth * 0.45);
    let scatter_color = mix(shallow_color, deep_color, scatter_t);
    let sun_lit_factor = select(0.55, 0.35 + 0.65 * max(sun_dir.y, 0.1), has_sun);
    let underwater = refracted_with_caustics * trans
        + scatter_color * (vec3<f32>(1.0) - trans) * sun_lit_factor;

    // Schlick Fresnel sky reflection + GGX directional sun specular glitter.
    let v_dir = -ray_dir;
    let fresnel_f0 = clamp(u.sky_horizon_f0.w, 0.01, 0.25);
    let n_dot_v = clamp(dot(n_w, v_dir), 0.0, 1.0);
    let fresnel = clamp(
        fresnel_f0 + (1.0 - fresnel_f0) * pow(1.0 - n_dot_v, 5.0),
        0.0,
        1.0,
    );

    let r_dir = reflect(-v_dir, n_w);
    let sky_t = pow(clamp(r_dir.y, 0.0, 1.0), 0.55);
    let sky_refl = mix(sky_horizon, sky_zenith, sky_t);

    let roughness = clamp(u.shallow_rough.w, 0.02, 0.5);
    var sun_spec = vec3<f32>(0.0);
    if (has_sun && sun_dir.y > 0.0) {
        let n_dot_l = max(dot(n_w, sun_dir), 0.0);
        if (n_dot_l > 0.0) {
            let h_vec = normalize(sun_dir + v_dir);
            let n_dot_h = max(dot(n_w, h_vec), 0.0);
            let v_dot_h = max(dot(v_dir, h_vec), 0.0);
            let alpha = max(roughness * roughness, 0.0004);
            let a2 = alpha * alpha;
            let d_denom = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
            let d_ggx = a2 / (WATER_PI * d_denom * d_denom);
            let k = (roughness + 1.0) * (roughness + 1.0) * 0.125;
            let g_v = n_dot_v / (n_dot_v * (1.0 - k) + k);
            let g_l = n_dot_l / (n_dot_l * (1.0 - k) + k);
            let f_spec = fresnel_f0 + (1.0 - fresnel_f0) * pow(1.0 - v_dot_h, 5.0);
            let spec_brdf = min(
                (d_ggx * g_v * g_l * f_spec) / max(4.0 * n_dot_v * n_dot_l, 1e-4),
                16.0,
            );
            sun_spec = sun_color * (spec_brdf * n_dot_l);
        }
    }

    var water_rgb = mix(underwater, sky_refl, fresnel) + sun_spec;

    // Shoreline & emergent-rock contact foam + subtle steep wave-crest foam.
    let foam_width = u.foam_wet.x;
    let foam_intensity = u.foam_wet.y;
    if (foam_intensity > 1e-4) {
        let foam_noise = water_fbm2(
            water_hit.xz * 2.35 + vec2<f32>(time * 0.18, -time * 0.14)
        );
        var shore_foam: f32 = 0.0;
        if (foam_width > 1e-3 && vertical_depth < foam_width) {
            let contact = 1.0 - smoothstep(0.0, foam_width, vertical_depth);
            let inner_band = 1.0 - smoothstep(0.0, foam_width * 0.34, vertical_depth);
            let wash = 0.5 + 0.5 * sin(vertical_depth * 14.0 - time * 2.8 + foam_noise * 4.2);
            let lacy = smoothstep(0.28, 0.72, foam_noise + contact * 0.42);
            let raw_shore = inner_band * (0.72 + 0.28 * foam_noise) + contact * wash * lacy * 0.85;
            shore_foam = clamp(raw_shore * foam_intensity, 0.0, 1.0);
        }
        let crest_foam = smoothstep(0.68, 1.05, wave.crest)
            * smoothstep(0.25, 0.65, wave_amp)
            * smoothstep(0.42, 0.78, foam_noise)
            * (0.20 * foam_intensity);
        let foam_alpha = clamp(max(shore_foam, crest_foam), 0.0, 1.0);
        if (foam_alpha > 1e-4) {
            let sun_foam_tint = clamp(sun_color, vec3<f32>(0.25), vec3<f32>(1.6));
            let foam_color = vec3<f32>(0.95, 0.98, 1.0) * (0.45 + 0.55 * sun_foam_tint);
            water_rgb = mix(water_rgb, foam_color, foam_alpha);
        }
    }

    // Zero-seam anti-aliased feather right at the 0-depth shoreline waterline.
    let edge_fade = smoothstep(0.0, 0.04, vertical_depth);
    let wet_edge_rgb = select(opaque_rgb, opaque_rgb * wet_darkening, wet_band_height > 1e-4);
    let final_rgb = mix(wet_edge_rgb, water_rgb, edge_fade);

    return vec4<f32>(sanitize_hdr(final_rgb), opaque_alpha);
}
