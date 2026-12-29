// Multi-light PBR evaluation (point, spot, and rectangular area lights).
//
// Designed to be concatenated into `viewport.wgsl` with `lamps.wgsl`, which says what
// each light can't reach. No other dependencies, and zero identifier collisions across
// all viewport shader modules.
//
// `LightsUniform` layout (644 f32s = 2576 bytes, 16-byte aligned):
// - floats   0..4   (bytes    0..16): `header: vec4<f32>` (`x = count`, `yzw = 0`)
// - floats   4..644 (bytes   16..2576): `items: array<LocalLightGpu, 32>` (20 f32s = 80 bytes each)

const LIGHTS_PI: f32 = 3.14159265;
const LL_MAX_LIGHTS: u32 = 32u;

struct LocalLightOut {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
}

struct LocalLightGpu {
    // xyz: world position, w: maximum attenuation range.
    pos_range: vec4<f32>,
    // rgb: linear color * intensity, w: kind code (0.0 = Point, 1.0 = Spot, 2.0 = Area).
    color_intensity: vec4<f32>,
    // Spot: xyz unit direction, w cos(inner_cone).
    // Area: xyz unit right axis, w half_width.
    dir_inner: vec4<f32>,
    // Spot: xyz unused, w cos(outer_cone).
    // Area: xyz unit up axis, w half_height.
    extra_outer: vec4<f32>,
    // Area: xyz unit normal = normalize(cross(right, up)), w unused.
    area_normal: vec4<f32>,
}

struct LightsUniform {
    // x: active light count in [0, 32], yzw: reserved.
    header: vec4<f32>,
    items: array<LocalLightGpu, 32>,
}

@group(0) @binding(10) var<uniform> local_lights: LightsUniform;

// Trowbridge-Reitz GGX normal distribution function (local-light self-contained copy).
fn ll_d_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(LIGHTS_PI * denom * denom, 1e-6);
}

// Schlick-GGX direct-lighting geometry function (local-light self-contained copy).
fn ll_g_smith(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    let gv = n_dot_v / (n_dot_v * (1.0 - k) + k);
    let gl = n_dot_l / (n_dot_l * (1.0 - k) + k);
    return gv * gl;
}

// Schlick Fresnel approximation (local-light self-contained copy).
fn ll_f_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * f;
}

// Epic / UE4 smooth windowed inverse-square distance attenuation.
// Strictly monotonic in `dist`, equals `1.0` at `dist = 0`, and reaches `0.0` smoothly at `dist >= range`.
fn ll_distance_attenuation(dist: f32, range: f32) -> f32 {
    if (range <= 0.0 || dist >= range) {
        return 0.0;
    }
    let d = max(dist, 0.0);
    let ratio = d / range;
    let ratio2 = ratio * ratio;
    let ratio4 = ratio2 * ratio2;
    let window = clamp(1.0 - ratio4, 0.0, 1.0);
    return (window * window) / (d * d + 1.0);
}

// Smooth spotlight angular attenuation: `smoothstep(cos_outer, cos_inner, cos_theta)^2`,
// evaluated manually so degenerate `cos_inner == cos_outer` never triggers WGSL smoothstep UB.
fn ll_spot_attenuation(cos_theta: f32, cos_inner: f32, cos_outer: f32) -> f32 {
    let span = cos_inner - cos_outer;
    if (span <= 1e-5) {
        return select(0.0, 1.0, cos_theta >= cos_outer);
    }
    let t = clamp((cos_theta - cos_outer) / span, 0.0, 1.0);
    let s = t * t * (3.0 - 2.0 * t);
    return s * s;
}

// Cook-Torrance GGX diffuse + specular + optional clearcoat lobe for punctual (point/spot) lights.
fn ll_eval_punctual(
    radiance: vec3<f32>,
    l: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    n_dot_v: f32,
    albedo: vec3<f32>,
    f0: vec3<f32>,
    metallic: f32,
    roughness: f32,
    clearcoat: f32,
) -> LocalLightOut {
    let n_dot_l = max(dot(n, l), 0.0);
    if (n_dot_l <= 0.0) {
        return LocalLightOut(vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let hv = l + v;
    let hv_len = length(hv);
    let h = select(n, hv / max(hv_len, 1e-5), hv_len > 1e-5);
    let n_dot_h = max(dot(n, h), 0.0);
    let h_dot_v = max(dot(h, v), 0.0);

    let d_term = ll_d_ggx(n_dot_h, roughness);
    let g_term = ll_g_smith(n_dot_v, n_dot_l, roughness);
    let f_term = ll_f_schlick(h_dot_v, f0);
    let spec = (d_term * g_term * f_term) / max(4.0 * n_dot_v * n_dot_l, 1e-4);
    let k_d = (vec3<f32>(1.0) - f_term) * (1.0 - metallic);
    let diff = k_d * albedo / LIGHTS_PI;

    let irr = n_dot_l * radiance;
    var diff_out = diff * irr;
    var spec_out = spec * irr;
    if (clearcoat > 0.001) {
        let cc_rough = 0.08;
        let cc_d = ll_d_ggx(n_dot_h, cc_rough);
        let cc_g = ll_g_smith(n_dot_v, n_dot_l, cc_rough);
        let cc_f = ll_f_schlick(h_dot_v, vec3<f32>(0.04)).x;
        let cc_spec = (cc_d * cc_g * cc_f) / max(4.0 * n_dot_v * n_dot_l, 1e-4);
        let cc_atten = 1.0 - clearcoat * cc_f;
        diff_out = diff_out * cc_atten;
        spec_out = spec_out * cc_atten + vec3<f32>(cc_spec * clearcoat) * irr;
    }
    return LocalLightOut(diff_out, spec_out);
}

// Karis / UE4 Most Representative Point (MRP) rectangular area light evaluation
// with roughness-energy normalization `(a / a_prime)^2` and facing-hemisphere emission.
fn ll_eval_area(
    light: LocalLightGpu,
    world: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    n_dot_v: f32,
    albedo: vec3<f32>,
    f0: vec3<f32>,
    metallic: f32,
    roughness: f32,
    clearcoat: f32,
) -> LocalLightOut {
    let center = light.pos_range.xyz;
    let range = light.pos_range.w;
    let light_color = light.color_intensity.rgb;
    let right = light.dir_inner.xyz;
    let half_w = light.dir_inner.w;
    let up = light.extra_outer.xyz;
    let half_h = light.extra_outer.w;
    let area_n = light.area_normal.xyz;

    // Only illuminate points on the emitter's facing hemisphere.
    let to_world = world - center;
    if (dot(to_world, area_n) <= 0.0) {
        return LocalLightOut(vec3<f32>(0.0), vec3<f32>(0.0));
    }

    // Closest point on the rectangle for diffuse direction, distance falloff, and MRP fallback.
    let proj_r = clamp(dot(to_world, right), -half_w, half_w);
    let proj_u = clamp(dot(to_world, up), -half_h, half_h);
    let closest_pt = center + right * proj_r + up * proj_u;
    let to_closest = closest_pt - world;
    let closest_dist = length(to_closest);
    let dist_atten = ll_distance_attenuation(closest_dist, range);
    if (dist_atten <= 0.0) {
        return LocalLightOut(vec3<f32>(0.0), vec3<f32>(0.0));
    }

    let l_diff = select(-area_n, to_closest / max(closest_dist, 1e-5), closest_dist > 1e-5);
    let emitter_facing_diff = max(dot(area_n, -l_diff), 0.0);
    let n_dot_l_diff = max(dot(n, l_diff), 0.0);

    var diff_out = vec3<f32>(0.0);
    if (n_dot_l_diff > 0.0 && emitter_facing_diff > 0.0) {
        let hv_d = l_diff + v;
        let hv_d_len = length(hv_d);
        let h_diff = select(n, hv_d / max(hv_d_len, 1e-5), hv_d_len > 1e-5);
        let f_diff = ll_f_schlick(max(dot(h_diff, v), 0.0), f0);
        let k_d = (vec3<f32>(1.0) - f_diff) * (1.0 - metallic);
        diff_out = (k_d * albedo / LIGHTS_PI) * n_dot_l_diff * emitter_facing_diff;
    }

    // Project reflection ray onto the rect plane and clamp to [-half_w, half_w] x [-half_h, half_h].
    let refl = reflect(-v, n);
    let r_dot_an = dot(refl, area_n);
    var rep_pt = closest_pt;
    if (r_dot_an < -1e-4) {
        let t = clamp(dot(center - world, area_n) / r_dot_an, 0.0, range * 10.0);
        let hit_rel = (world + refl * t) - center;
        let rep_r = clamp(dot(hit_rel, right), -half_w, half_w);
        let rep_u = clamp(dot(hit_rel, up), -half_h, half_h);
        rep_pt = center + right * rep_r + up * rep_u;
    }

    let to_spec = rep_pt - world;
    let spec_dist = max(length(to_spec), 1e-4);
    let l_spec = to_spec / spec_dist;
    let n_dot_l_spec = max(dot(n, l_spec), 0.0);
    let emitter_facing_spec = max(dot(area_n, -l_spec), 0.0);

    var spec_out = vec3<f32>(0.0);
    var cc_out = vec3<f32>(0.0);
    var cc_atten = 1.0;
    if (n_dot_l_spec > 0.0 && emitter_facing_spec > 0.0) {
        let hv_s = l_spec + v;
        let hv_s_len = length(hv_s);
        let h_spec = select(n, hv_s / max(hv_s_len, 1e-5), hv_s_len > 1e-5);
        let n_dot_h = max(dot(n, h_spec), 0.0);
        let h_dot_v = max(dot(h_spec, v), 0.0);

        let area_extent = max(half_w, half_h);
        let a = roughness * roughness;
        let a_prime = clamp(a + area_extent / (2.0 * spec_dist), 0.0, 1.0);
        let norm_ratio = a / max(a_prime, 1e-4);
        let spec_energy = norm_ratio * norm_ratio;

        let d_term = ll_d_ggx(n_dot_h, roughness) * spec_energy;
        let g_term = ll_g_smith(n_dot_v, n_dot_l_spec, roughness);
        let f_term = ll_f_schlick(h_dot_v, f0);
        let spec_brdf = (d_term * g_term * f_term) / max(4.0 * n_dot_v * n_dot_l_spec, 1e-4);
        spec_out = spec_brdf * n_dot_l_spec * emitter_facing_spec;

        if (clearcoat > 0.001) {
            let cc_rough = 0.08;
            let cc_a = cc_rough * cc_rough;
            let cc_a_prime = clamp(cc_a + area_extent / (2.0 * spec_dist), 0.0, 1.0);
            let cc_ratio = cc_a / max(cc_a_prime, 1e-4);
            let cc_d = ll_d_ggx(n_dot_h, cc_rough) * cc_ratio * cc_ratio;
            let cc_g = ll_g_smith(n_dot_v, n_dot_l_spec, cc_rough);
            let cc_f = ll_f_schlick(h_dot_v, vec3<f32>(0.04)).x;
            let cc_spec = (cc_d * cc_g * cc_f) / max(4.0 * n_dot_v * n_dot_l_spec, 1e-4);
            cc_atten = 1.0 - clearcoat * cc_f;
            cc_out = vec3<f32>(cc_spec * n_dot_l_spec * emitter_facing_spec * clearcoat);
        }
    }

    let base_rad = light_color * dist_atten;
    return LocalLightOut(diff_out * cc_atten * base_rad, (spec_out * cc_atten + cc_out) * base_rad);
}

fn ll_brightest(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

// Evaluates all active local lights (point, spot, rectangular area) at `world`.
// `even` and `dip` are for their shadows, see `lamp_reaches`. `spill` is the part of the
// light that gets there in any case.
fn eval_local_lights(
    world: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    clearcoat: f32,
    even: vec3<f32>,
    dip: f32,
    spill: f32,
) -> LocalLightOut {
    let count = min(u32(max(local_lights.header.x, 0.0) + 0.5), LL_MAX_LIGHTS);
    if (count == 0u) {
        return LocalLightOut(vec3<f32>(0.0), vec3<f32>(0.0));
    }

    let rough = clamp(roughness, 0.04, 1.0);
    let metal = clamp(metallic, 0.0, 1.0);
    let cc = clamp(clearcoat, 0.0, 1.0);
    let f0 = mix(vec3<f32>(0.04), albedo, metal);
    let n_dot_v = max(dot(n, v), 1e-4);

    var diff_sum = vec3<f32>(0.0);
    var spec_sum = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        // Index the bound uniform directly. A private copy of all 32 lights
        // per fragment is expensive even when only a few contribute.
        let light = local_lights.items[i];
        let kind = light.color_intensity.w;
        if (kind > 1.5) {
            let area = ll_eval_area(light, world, n, v, n_dot_v, albedo, f0, metal, rough, cc);
            if (max(ll_brightest(area.diffuse), ll_brightest(area.specular)) <= 0.0) {
                continue;
            }
            let reaches = mix(lamp_reaches(i, light, world, even, dip), 1.0, spill);
            diff_sum += area.diffuse * reaches;
            spec_sum += area.specular * reaches;
            continue;
        }

        let to_light = light.pos_range.xyz - world;
        let dist = length(to_light);
        var atten = ll_distance_attenuation(dist, light.pos_range.w);
        if (atten <= 0.0) {
            continue;
        }

        let l_dir = select(n, to_light / max(dist, 1e-5), dist > 1e-5);
        if (kind > 0.5) {
            let cos_theta = dot(-l_dir, light.dir_inner.xyz);
            atten *= ll_spot_attenuation(cos_theta, light.dir_inner.w, light.extra_outer.w);
            if (atten <= 0.0) {
                continue;
            }
        }

        atten *= mix(lamp_reaches(i, light, world, even, dip), 1.0, spill);
        if (atten <= 0.0) {
            continue;
        }

        let radiance = light.color_intensity.rgb * atten;
        let lit = ll_eval_punctual(radiance, l_dir, n, v, n_dot_v, albedo, f0, metal, rough, cc);
        diff_sum += lit.diffuse;
        spec_sum += lit.specular;
    }
    return LocalLightOut(diff_sum, spec_sum);
}
