// GPU baking passes for Image-Based Lighting (IBL):
// 1. Static 2D GGX split-sum BRDF integration LUT (`brdf_lut_fs`)
// 2. Cosine-weighted diffuse irradiance cubemap (`irradiance_fs`)
// 3. GGX importance-sampled prefiltered specular cubemap (`prefilter_fs`)
//
// All passes render via a fullscreen triangle so this works across Vulkan,
// Metal, DX12, WebGPU, and WebGL2 without compute shaders.

const PI: f32 = 3.14159265359;
const BRDF_SAMPLES: u32 = 128u;

// Procedural sky & light parameters matching `Sky` + `Light` in Rust.
struct SkyParams {
    // rgb: linear sky zenith colour, w: 1.0 when a `Sky` is active, 0.0 for studio fallback.
    top: vec4<f32>,
    // rgb: linear horizon colour, w: sky gradient exponent (`soon`).
    horizon: vec4<f32>,
    // rgb: linear ground albedo, w: 1.0 when ground exists (non-Space), 0.0 in Space.
    ground: vec4<f32>,
    // xyz: unit vector toward the light/sun, w: sun halo strength.
    light_dir: vec4<f32>,
    // rgb: linear normalized sun colour * intensity ramp, w: cos(sun angular radius).
    sun: vec4<f32>,
    // rgb: linear light colour * intensity, w: sun disc brightness.
    light_radiance: vec4<f32>,
    // x: light ambient, y: stars/space strength, z/w: reserved.
    extra: vec4<f32>,
}

struct PassParams {
    // Cubemap face index 0..5 (+X, -X, +Y, -Y, +Z, -Z).
    face: u32,
    // Target roughness in [0, 1] for specular prefiltering.
    roughness: f32,
    // Sample count for specular prefiltering.
    sample_count: u32,
    _pad: u32,
}

@group(0) @binding(0) var<uniform> sky: SkyParams;
@group(1) @binding(0) var<uniform> pass_info: PassParams;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn all_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

// Van der Corput radical inverse in base 2 (pure u32 bitwise ops for WebGL2 portability).
fn radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = (bits_in << 16u) | (bits_in >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(n), radical_inverse_vdc(i));
}

// Orthonormal tangent-space basis around unit normal `n`.
fn tangent_basis(n: vec3<f32>) -> mat3x3<f32> {
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.999);
    let tangent = normalize(cross(up, n));
    let bitangent = cross(n, tangent);
    return mat3x3<f32>(tangent, bitangent, n);
}

// GGX microfacet half-vector importance sampling in world space.
fn importance_sample_ggx(xi: vec2<f32>, basis: mat3x3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let a2 = a * a;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = sqrt((1.0 - xi.y) / max(1.0 + (a2 - 1.0) * xi.y, 1e-6));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    let h = vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);
    return normalize(basis * h);
}

// Maps cubemap face index (0..5) and top-left UV in [0, 1]^2 to a unit world direction
// matching WebGPU/Vulkan/DX12/Metal cubemap sampling orientation.
fn cube_dir(face: u32, uv: vec2<f32>) -> vec3<f32> {
    let u = uv.x * 2.0 - 1.0;
    let v = uv.y * 2.0 - 1.0;
    switch face {
        case 0u: { return normalize(vec3<f32>( 1.0, -v, -u)); } // +X
        case 1u: { return normalize(vec3<f32>(-1.0, -v,  u)); } // -X
        case 2u: { return normalize(vec3<f32>(   u,  1.0,  v)); } // +Y
        case 3u: { return normalize(vec3<f32>(   u, -1.0, -v)); } // -Y
        case 4u: { return normalize(vec3<f32>(   u, -v,  1.0)); } // +Z
        default: { return normalize(vec3<f32>(  -u, -v, -1.0)); } // -Z
    }
}

// Evaluates procedural sky radiance along unit direction `dir`.
// Matches `sky.wgsl`'s horizon/top gradient, sun halo/disc, and ground bounce,
// or provides a clean neutral studio hemisphere when `sky` is `None`.
fn sample_sky_radiance(dir: vec3<f32>, filter_roughness: f32, include_sun_disc: bool) -> vec3<f32> {
    // Neutral studio fallback when no Sky is configured.
    if (sky.top.w < 0.5) {
        let horizon = vec3<f32>(0.54, 0.55, 0.58);
        let zenith = vec3<f32>(0.88, 0.90, 0.94);
        let floor_col = vec3<f32>(0.18, 0.18, 0.19);

        let upper = mix(horizon, zenith, pow(max(dir.y, 0.0), 0.7));
        let lower_t = smoothstep(0.0, -0.35, dir.y);
        var color = mix(upper, floor_col, lower_t);

        // Soft studio overhead key softbox aligned with the scene light.
        let key_dot = max(dot(dir, sky.light_dir.xyz), 0.0);
        let key_exp = mix(24.0, 4.0, filter_roughness);
        let key_glow = pow(key_dot, key_exp) * 0.75 + pow(key_dot, 4.0) * 0.18;
        color += sky.light_radiance.rgb * key_glow;

        // Subtle cool opposite fill light for pleasing studio reflections.
        let fill_dir = normalize(vec3<f32>(-sky.light_dir.x, 0.35, -sky.light_dir.z));
        let fill_dot = max(dot(dir, fill_dir), 0.0);
        color += vec3<f32>(0.08, 0.10, 0.14) * pow(fill_dot, 3.0);
        return color;
    }

    let space = sky.ground.w < 0.5;
    let up = select(max(dir.y, 0.0), abs(dir.y), space);
    let high = 1.0 - pow(max(1.0 - up, 0.0), sky.horizon.w);
    let sun_dot = dot(dir, sky.light_dir.xyz);
    let sun_pos = max(sun_dot, 0.0);
    let low = pow(max(1.0 - up, 0.0), 6.0);
    let halo = pow(sun_pos, 5.0) * 0.22 * (0.35 + 0.65 * low) + pow(sun_pos, 60.0) * 0.3;
    var color = mix(sky.horizon.rgb, sky.top.rgb, high) + sky.sun.rgb * halo * sky.light_dir.w;

    if (space) {
        // Subtle galactic band matching sky.wgsl's space backdrop without high-frequency aliasing.
        let band = exp(-pow(dot(dir, normalize(vec3<f32>(0.48, 0.64, -0.6))) * 3.2, 2.0));
        color += vec3<f32>(0.05, 0.03, 0.10) * band;
    }

    let above = select(smoothstep(-0.002, 0.006, dir.y), 1.0, space);
    if (include_sun_disc && above > 0.0 && sky.light_radiance.w > 0.0) {
        // Analytically widen the sun disc with roughness while conserving energy to avoid
        // Monte Carlo fireflies in rough specular mip levels.
        let base_rad = acos(clamp(sky.sun.w, -1.0, 1.0));
        let blur_rad = filter_roughness * 0.22;
        let eff_rad = sqrt(base_rad * base_rad + blur_rad * blur_rad);
        let eff_cos = cos(min(eff_rad, 1.5));
        let energy_scale = (base_rad * base_rad) / max(eff_rad * eff_rad, 1e-6);
        let disc = smoothstep(eff_cos, mix(eff_cos, 1.0, 0.25), sun_dot);
        color += sky.sun.rgb * disc * sky.light_radiance.w * energy_scale * above;
    }

    if (!space) {
        // Physically grounded bounce below the horizon, blending into horizon haze.
        let sky_hemi = mix(sky.horizon.rgb, sky.top.rgb, 0.45);
        let sun_hit = sky.light_radiance.rgb * max(sky.light_dir.y, 0.0);
        let ground_radiance = sky.ground.rgb * (sky_hemi * 0.45 + sun_hit * 0.35);
        let ground_blend = smoothstep(0.02, -0.14, dir.y);
        color = mix(color, ground_radiance, ground_blend);
    }

    return color;
}

// Pass 1: Static 2D GGX split-sum BRDF integration LUT.
// UV.x = NdotV in [0, 1], UV.y = perceptual roughness in [0, 1].
// Stores (scale, bias) in .rg using height-correlated Smith-GGX visibility.
@fragment
fn brdf_lut_fs(in: VsOut) -> @location(0) vec4<f32> {
    let n_dot_v = max(in.uv.x, 1e-4);
    let roughness = max(in.uv.y, 1e-4);
    let a = roughness * roughness;
    let a2 = a * a;

    let v = vec3<f32>(sqrt(max(1.0 - n_dot_v * n_dot_v, 0.0)), 0.0, n_dot_v);
    let basis = mat3x3<f32>(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
    );

    var scale = 0.0;
    var bias = 0.0;

    for (var i = 0u; i < BRDF_SAMPLES; i++) {
        let xi = hammersley(i, BRDF_SAMPLES);
        let h = importance_sample_ggx(xi, basis, roughness);
        let l = normalize(2.0 * dot(v, h) * h - v);

        let n_dot_l = max(l.z, 0.0);
        let n_dot_h = max(h.z, 0.0);
        let v_dot_h = max(dot(v, h), 0.0);

        if (n_dot_l > 0.0 && n_dot_h > 1e-6) {
            let ggx_v = n_dot_l * sqrt(a2 + (1.0 - a2) * n_dot_v * n_dot_v);
            let ggx_l = n_dot_v * sqrt(a2 + (1.0 - a2) * n_dot_l * n_dot_l);
            let denom = (ggx_v + ggx_l) * n_dot_h;
            if (denom > 1e-8) {
                let g_vis = (2.0 * n_dot_l * v_dot_h) / denom;
                let fc = pow(max(1.0 - v_dot_h, 0.0), 5.0);
                scale += (1.0 - fc) * g_vis;
                bias += fc * g_vis;
            }
        }
    }

    let inv_n = 1.0 / f32(BRDF_SAMPLES);
    return vec4<f32>(scale * inv_n, bias * inv_n, 0.0, 1.0);
}

// Pass 2: Diffuse irradiance cubemap (cosine-weighted hemisphere convolution).
@fragment
fn irradiance_fs(in: VsOut) -> @location(0) vec4<f32> {
    let n = cube_dir(pass_info.face, in.uv);
    let basis = tangent_basis(n);

    var acc = vec3<f32>(0.0);
    var total_weight = 0.0;

    let phi_steps = 24u;
    let theta_steps = 12u;
    let d_phi = (2.0 * PI) / f32(phi_steps);
    let d_theta = (0.5 * PI) / f32(theta_steps);

    for (var p = 0u; p < phi_steps; p++) {
        let phi = (f32(p) + 0.5) * d_phi;
        let cos_phi = cos(phi);
        let sin_phi = sin(phi);
        for (var t = 0u; t < theta_steps; t++) {
            let theta = (f32(t) + 0.5) * d_theta;
            let sin_theta = sin(theta);
            let cos_theta = cos(theta);
            let local_dir = vec3<f32>(
                sin_theta * cos_phi,
                sin_theta * sin_phi,
                cos_theta,
            );
            let world_dir = basis * local_dir;
            let weight = cos_theta * sin_theta;
            // Exclude hard sun disc (direct sun is evaluated analytically in surface shading).
            acc += sample_sky_radiance(world_dir, 1.0, false) * weight;
            total_weight += weight;
        }
    }

    let irradiance = acc / max(total_weight, 1e-4);
    return vec4<f32>(irradiance, 1.0);
}

// Pass 3: Prefiltered GGX specular cubemap per (face, mip).
@fragment
fn prefilter_fs(in: VsOut) -> @location(0) vec4<f32> {
    let n = cube_dir(pass_info.face, in.uv);
    let roughness = pass_info.roughness;

    // Mip 0: exact crisp mirror reflection.
    if (roughness <= 0.001) {
        return vec4<f32>(sample_sky_radiance(n, 0.0, true), 1.0);
    }

    let basis = tangent_basis(n);
    let v = n;
    let count = max(pass_info.sample_count, 1u);

    var acc = vec3<f32>(0.0);
    var total_weight = 0.0;
    for (var i = 0u; i < count; i++) {
        let xi = hammersley(i, count);
        let h = importance_sample_ggx(xi, basis, roughness);
        let l = normalize(2.0 * dot(v, h) * h - v);
        let n_dot_l = max(dot(n, l), 0.0);
        if (n_dot_l > 0.0) {
            acc += sample_sky_radiance(l, roughness, true) * n_dot_l;
            total_weight += n_dot_l;
        }
    }

    let color = acc / max(total_weight, 1e-4);
    return vec4<f32>(color, 1.0);
}
