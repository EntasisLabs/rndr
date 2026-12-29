// Volumetric raymarched cumulus clouds and animated 3D valley ground mist.
//
// Standalone fullscreen-triangle fragment pass (no compute shaders or storage
// textures) compatible with Vulkan, Metal, DX12, and WebGPU.
// Outputs an `Rgba16Float` texture storing premultiplied linear `(inscatter.rgb, transmittance)`
// so downstream HDR compositing is `hdr.rgb * vol.a + vol.rgb`.

const VOL_PI: f32 = 3.14159265359;
const VOL_SKY_DEPTH: f32 = 0.999999;
const VOL_CLOUD_STEPS: u32 = 16u;
const VOL_SUN_STEPS: u32 = 3u;
const VOL_MIST_STEPS: u32 = 12u;
const VOL_CLOUD_EXTINCTION: f32 = 0.18;
const VOL_MIST_NOISE_SCALE: f32 = 0.085;

struct VolumetricUniforms {
    // Inverse of camera (projection * view): clip NDC -> world space.
    inv_view_proj: mat4x4<f32>,
    // xyz = camera world eye position, w = unused.
    eye: vec4<f32>,
    // xyz = unit direction toward directional sun light, w = sun valid flag (1.0 or 0.0).
    light_dir: vec4<f32>,
    // rgb = linear HDR sun radiance (premultiplied by intensity), w = unused.
    light_color: vec4<f32>,
    // x = cloud enabled (1.0/0.0), y = coverage [0,1], z = density >= 0, w = detail_scale > 0.
    cloud_cfg_a: vec4<f32>,
    // x = base_altitude, y = top_altitude, z = wind_offset.x, w = wind_offset.y.
    cloud_cfg_b: vec4<f32>,
    // rgb = linear ambient cloud base tint, w = silver_lining forward rim intensity.
    cloud_ambient: vec4<f32>,
    // rgb = linear sunlit cloud peak tint, w = max cloud raymarch distance for sky rays.
    cloud_sun: vec4<f32>,
    // x = mist enabled (1.0/0.0), y = density >= 0, z = base_height, w = ceiling_height.
    mist_cfg_a: vec4<f32>,
    // x = turbulence [0,1], y = sun_scatter >= 0, z = scroll_offset.x, w = scroll_offset.y.
    mist_cfg_b: vec4<f32>,
    // rgb = linear mist base tint, w = max_distance >= 0.
    mist_color: vec4<f32>,
    // xy = target/depth dimensions in pixels, zw = reciprocal dimensions.
    sizes: vec4<f32>,
}

@group(0) @binding(0) var<uniform> vol: VolumetricUniforms;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var depth_sampler: sampler;

struct VolOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vol_vs(@builtin(vertex_index) i: u32) -> VolOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VolOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

// Deterministic Interleaved Gradient Noise in [0, 1) to break raymarch banding.
fn vol_ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

// Deterministic sin-free 3D lattice hash returning a value in [0, 1).
fn vol_hash3(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += vec3<f32>(dot(q, q.yxz + vec3<f32>(33.33)));
    return fract((q.x + q.y) * q.z);
}

// Trilinear smoothstep 3D value noise in [0, 1].
fn vol_value_noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);

    let n000 = vol_hash3(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = vol_hash3(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = vol_hash3(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = vol_hash3(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = vol_hash3(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = vol_hash3(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = vol_hash3(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = vol_hash3(i + vec3<f32>(1.0, 1.0, 1.0));

    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);

    let nxy0 = mix(nx00, nx10, u.y);
    let nxy1 = mix(nx01, nx11, u.y);

    return mix(nxy0, nxy1, u.z);
}

// 4-octave 3D value-noise FBM normalized to [0, 1].
fn vol_fbm3(p: vec3<f32>) -> f32 {
    var sum: f32 = 0.0;
    var amp: f32 = 0.5;
    var pos = p;
    for (var o: u32 = 0u; o < 4u; o += 1u) {
        sum += amp * vol_value_noise3(pos);
        pos = pos * 2.03 + vec3<f32>(17.1, 31.7, 13.3);
        amp *= 0.5;
    }
    return clamp(sum / 0.9375, 0.0, 1.0);
}

// Normalized Henyey-Greenstein phase function P_HG(cos_theta, g).
fn vol_hg(cos_theta: f32, g: f32) -> f32 {
    let gc = clamp(g, -0.99, 0.99);
    let ct = clamp(cos_theta, -1.0, 1.0);
    let g2 = gc * gc;
    let denom = max(1.0 + g2 - 2.0 * gc * ct, 1e-4);
    return (1.0 - g2) / (4.0 * VOL_PI * denom * sqrt(denom));
}

// Exact positive ray intersection interval [t_enter, t_exit] against horizontal slab
// [base_y, top_y], clamped to [0, max_dist]. Returns vec2(1.0, 0.0) on miss.
fn vol_ray_slab_interval(
    eye_y: f32,
    ray_y: f32,
    base_y: f32,
    top_y: f32,
    max_dist: f32,
) -> vec2<f32> {
    if (top_y <= base_y || max_dist <= 0.0) {
        return vec2<f32>(1.0, 0.0);
    }
    if (abs(ray_y) < 1e-6) {
        if (eye_y >= base_y && eye_y <= top_y) {
            return vec2<f32>(0.0, max_dist);
        }
        return vec2<f32>(1.0, 0.0);
    }
    let inv_y = 1.0 / ray_y;
    let t0 = (base_y - eye_y) * inv_y;
    let t1 = (top_y - eye_y) * inv_y;
    let t_enter = max(min(t0, t1), 0.0);
    let t_exit = min(max(t0, t1), max_dist);
    if (t_exit <= t_enter) {
        return vec2<f32>(1.0, 0.0);
    }
    return vec2<f32>(t_enter, t_exit);
}

fn vol_snap_depth_uv(uv: vec2<f32>) -> vec2<f32> {
    let dims = max(vol.sizes.xy, vec2<f32>(1.0));
    let clamped = clamp(uv, vec2<f32>(0.0), vec2<f32>(0.999999));
    return (floor(clamped * dims) + 0.5) / dims;
}

fn vol_reconstruct_world(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = vol.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

// Evaluates cumulus cloud density at world position `pos`.
fn vol_cloud_density(pos: vec3<f32>) -> f32 {
    let base_y = vol.cloud_cfg_b.x;
    let top_y = vol.cloud_cfg_b.y;
    let slab_h = max(top_y - base_y, 1e-3);
    let h = clamp((pos.y - base_y) / slab_h, 0.0, 1.0);

    // Cumulus vertical profile: soft flat base, billowy mid-section, rounded anvil top.
    let bottom_fade = smoothstep(0.0, 0.18, h);
    let top_fade = 1.0 - smoothstep(0.58, 1.0, h);
    let height_profile = bottom_fade * top_fade;
    if (height_profile <= 1e-4) {
        return 0.0;
    }

    let coverage = clamp(vol.cloud_cfg_a.y, 0.0, 1.0);
    let density_scale = max(vol.cloud_cfg_a.z, 0.0);
    let detail_scale = max(vol.cloud_cfg_a.w, 1e-5);
    let wind = vol.cloud_cfg_b.zw;

    let sample_p = vec3<f32>(pos.x + wind.x, pos.y * 1.15, pos.z + wind.y) * detail_scale;
    let fbm = vol_fbm3(sample_p);
    let shaped = fbm * height_profile;

    let threshold = mix(0.84, 0.18, coverage);
    let cov_ramp = smoothstep(0.0, 0.05, coverage);
    let eroded = clamp((shaped - threshold) / max(1.0 - threshold, 0.08), 0.0, 1.0);
    let billow = mix(eroded, eroded * eroded, 0.25);

    return max(billow * cov_ramp * density_scale, 0.0);
}

// Evaluates low-lying wispy valley mist optical density at world position `pos`.
fn vol_mist_density(pos: vec3<f32>) -> f32 {
    let base_y = vol.mist_cfg_a.z;
    let ceiling_y = vol.mist_cfg_a.w;
    let mist_h = max(ceiling_y - base_y, 1e-3);
    let h = clamp((pos.y - base_y) / mist_h, 0.0, 1.0);

    // Peak density near valley floor (`base_height`), vanishing smoothly at `ceiling_height`.
    let inv_h = 1.0 - h;
    let height_att = inv_h * inv_h;
    if (height_att <= 1e-5) {
        return 0.0;
    }

    let density_scale = max(vol.mist_cfg_a.y, 0.0);
    let turbulence = clamp(vol.mist_cfg_b.x, 0.0, 1.0);
    let scroll = vol.mist_cfg_b.zw;

    let sample_p = vec3<f32>(pos.x + scroll.x, pos.y * 1.4, pos.z + scroll.y) * VOL_MIST_NOISE_SCALE;
    let fbm = vol_fbm3(sample_p);
    let pockets = smoothstep(0.26, 0.78, fbm) * 1.45;
    let turb_mod = mix(1.0, pockets, turbulence);

    return max(density_scale * height_att * turb_mod, 0.0);
}

@fragment
fn vol_fs(in: VolOut) -> @location(0) vec4<f32> {
    let clouds_enabled = vol.cloud_cfg_a.x > 0.5;
    let mist_enabled = vol.mist_cfg_a.x > 0.5;
    if (!clouds_enabled && !mist_enabled) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let depth_uv = vol_snap_depth_uv(in.uv);
    let depth = textureSampleLevel(depth_tex, depth_sampler, depth_uv, 0);
    let is_sky = depth >= VOL_SKY_DEPTH;

    let eye = vol.eye.xyz;
    let sample_z = select(depth, 1.0, is_sky);
    let world = vol_reconstruct_world(depth_uv, sample_z);
    let to_world = world - eye;
    let raw_dist = length(to_world);
    let ray_dir = to_world / max(raw_dist, 1e-5);

    let cloud_max = max(vol.cloud_sun.w, 1.0);
    let mist_max = max(vol.mist_color.w, 0.0);
    let cloud_limit = select(min(raw_dist, cloud_max), cloud_max, is_sky);
    let mist_limit = select(min(raw_dist, mist_max), mist_max, is_sky);

    let jitter = vol_ign(in.clip.xy);
    let sun_dir = vol.light_dir.xyz;
    let sun_color = max(vol.light_color.rgb, vec3<f32>(0.0));
    let has_sun = vol.light_dir.w > 0.5
        && dot(sun_dir, sun_dir) > 0.25
        && max(sun_color.r, max(sun_color.g, sun_color.b)) > 1e-5;
    let cos_t = dot(ray_dir, sun_dir);

    // 1. Volumetric Cumulus Cloud Raymarch (16 IGN-jittered steps across cloud altitude slab).
    var cloud_inscatter = vec3<f32>(0.0);
    var cloud_t: f32 = 1.0;

    if (clouds_enabled) {
        let base_y = vol.cloud_cfg_b.x;
        let top_y = vol.cloud_cfg_b.y;
        let slab = vol_ray_slab_interval(eye.y, ray_dir.y, base_y, top_y, cloud_limit);
        if (slab.y > slab.x) {
            let inside_slab = eye.y >= base_y && eye.y <= top_y;
            let horizon_fade = select(smoothstep(0.01, 0.14, abs(ray_dir.y)), 1.0, inside_slab);
            if (horizon_fade > 1e-4) {
                let march_len = slab.y - slab.x;
                let step_len = march_len / f32(VOL_CLOUD_STEPS);
                let slab_h = max(top_y - base_y, 1e-3);
                let sun_step = max(slab_h * 0.16, 1.0);

                let dual_hg = mix(vol_hg(cos_t, 0.72), vol_hg(cos_t, -0.25), 0.25);
                let silver_lining = max(vol.cloud_ambient.w, 0.0);
                let phase = 0.40 + silver_lining * min(dual_hg, 2.5) * 2.2;

                let ambient_tint = max(vol.cloud_ambient.rgb, vec3<f32>(0.0));
                let sun_tint = max(vol.cloud_sun.rgb, vec3<f32>(0.0));

                for (var s: u32 = 0u; s < VOL_CLOUD_STEPS; s += 1u) {
                    if (cloud_t < 0.01) {
                        break;
                    }
                    let t = slab.x + (f32(s) + jitter) * step_len;
                    let pos = eye + ray_dir * t;
                    let local_d = vol_cloud_density(pos);
                    if (local_d > 1e-4) {
                        let step_tau = local_d * VOL_CLOUD_EXTINCTION * step_len;
                        let step_t = exp(-step_tau);
                        let step_scatter = 1.0 - step_t;

                        let h = clamp((pos.y - base_y) / slab_h, 0.0, 1.0);
                        var sample_lit = ambient_tint * mix(0.55, 1.15, h);

                        if (has_sun) {
                            var sun_tau: f32 = 0.0;
                            for (var l: u32 = 0u; l < VOL_SUN_STEPS; l += 1u) {
                                let sun_pos = pos + sun_dir * ((f32(l) + 0.5) * sun_step);
                                if (sun_pos.y > top_y || sun_pos.y < base_y) {
                                    break;
                                }
                                sun_tau += vol_cloud_density(sun_pos) * VOL_CLOUD_EXTINCTION * sun_step;
                            }
                            let beer_powder = (1.0 - exp(-2.0 * local_d)) * exp(-sun_tau);
                            let multi_scatter = exp(-sun_tau * 0.35) * 0.45;
                            let sun_energy = beer_powder * 1.65 + multi_scatter;
                            sample_lit += sun_color * sun_tint * (sun_energy * phase);
                        }

                        cloud_inscatter += cloud_t * step_scatter * sample_lit;
                        cloud_t *= step_t;
                    }
                }

                cloud_inscatter *= horizon_fade;
                cloud_t = mix(1.0, cloud_t, horizon_fade);
            }
        }
    }

    // 2. Animated 3D Valley Ground Mist Raymarch (12 IGN-jittered steps across mist layer).
    var mist_inscatter = vec3<f32>(0.0);
    var mist_t: f32 = 1.0;

    if (mist_enabled && mist_limit > 1e-3) {
        let base_y = vol.mist_cfg_a.z;
        let ceiling_y = vol.mist_cfg_a.w;
        let slab = vol_ray_slab_interval(eye.y, ray_dir.y, base_y, ceiling_y, mist_limit);
        if (slab.y > slab.x) {
            let march_len = slab.y - slab.x;
            let step_len = march_len / f32(VOL_MIST_STEPS);
            let mist_jitter = fract(jitter + 0.38196601);

            let mist_base_color = max(vol.mist_color.rgb, vec3<f32>(0.0));
            let sun_scatter = max(vol.mist_cfg_b.y, 0.0);
            let mist_phase = min(vol_hg(cos_t, 0.62), 2.5);
            let mist_sun = select(
                vec3<f32>(0.0),
                sun_color * (sun_scatter * mist_phase * 2.0),
                has_sun,
            );
            let mist_lit = mist_base_color + mist_sun;

            for (var s: u32 = 0u; s < VOL_MIST_STEPS; s += 1u) {
                if (mist_t < 0.01) {
                    break;
                }
                let t = slab.x + (f32(s) + mist_jitter) * step_len;
                let pos = eye + ray_dir * t;
                let local_d = vol_mist_density(pos);
                if (local_d > 1e-6) {
                    let step_tau = local_d * step_len;
                    let step_t = exp(-step_tau);
                    mist_inscatter += mist_t * (1.0 - step_t) * mist_lit;
                    mist_t *= step_t;
                }
            }
        }
    }

    // 3. Front-to-back atmospheric composition: ground mist in front of distant clouds.
    let total_inscatter = mist_inscatter + mist_t * cloud_inscatter;
    let total_t = clamp(mist_t * cloud_t, 0.0, 1.0);
    return vec4<f32>(max(total_inscatter, vec3<f32>(0.0)), total_t);
}
