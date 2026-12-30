// World-space deferred PBR decals and CRPG tactical ground indicators.
//
// Fullscreen-triangle fragment pass (no compute shaders or storage textures)
// reading the opaque HDR scene target and 1x Depth32Float buffer, reconstructing
// world position via `inv_view_proj` (supporting both perspective and orthographic
// cameras), projecting up to 64 oriented bounding box (OBB) decals, and compositing
// environmental weathering (dirt, moss, traffic wear, cracked stone, glossy puddles)
// plus crisp anti-aliased CRPG ground rings (selection rings, move markers, AoE discs).

const DECAL_PI: f32 = 3.14159265359;
const DECAL_TAU: f32 = 6.28318530718;
const DECAL_SKY_DEPTH: f32 = 0.99995;
const DECAL_MAX_HDR: f32 = 65000.0;
const MAX_WORLD_DECALS: u32 = 64u;

const KIND_DIRT: u32 = 0u;
const KIND_MOSS: u32 = 1u;
const KIND_WEAR: u32 = 2u;
const KIND_CRACKED_STONE: u32 = 3u;
const KIND_PUDDLE: u32 = 4u;
const KIND_SELECTION_RING: u32 = 5u;
const KIND_MOVE_MARKER: u32 = 6u;
const KIND_AREA_INDICATOR: u32 = 7u;

struct DecalGpu {
    // 0..16: World-to-decal-local transform mapping the OBB to [-1, 1]^3.
    inv_model: mat4x4<f32>,
    // 16..20: rgb = linear albedo/ring tint, a = opacity [0, 1].
    color_opacity: vec4<f32>,
    // 20..24: x = kind_id (0..7), y = edge_softness [0.02..1.0],
    //         z = ring_width_or_roughness, w = phase_or_seed.
    params: vec4<f32>,
}

struct DecalsUniform {
    // 0..16: Inverse of camera (projection * view): clip NDC -> world space.
    inv_view_proj: mat4x4<f32>,
    // 16..20: xyz = camera world eye position, w = animation clock in seconds.
    eye_time: vec4<f32>,
    // 20..24: xyz = unit vector toward directional sun light, w = active decal count.
    sun_dir_count: vec4<f32>,
    // 24..28: rgb = linear HDR sun radiance (color * intensity), a = ambient factor.
    sun_color_ambient: vec4<f32>,
    // 28..1564: Active decals sorted by (priority, index) ascending.
    items: array<DecalGpu, 64>,
}

@group(0) @binding(0) var<uniform> u: DecalsUniform;
@group(0) @binding(1) var source_hdr_tex: texture_2d<f32>;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var linear_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn decal_vs(@builtin(vertex_index) i: u32) -> VsOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn sanitize_hdr_scalar(v: f32) -> f32 {
    let non_neg = select(0.0, v, v >= 0.0);
    return select(DECAL_MAX_HDR, non_neg, non_neg <= DECAL_MAX_HDR);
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

// Reconstructs world-space position from screen UV and [0, 1] hardware depth.
// Works identically for both perspective and orthographic camera matrices.
fn reconstruct_world_pos(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, depth, 1.0);
    let world_h = u.inv_view_proj * ndc;
    let inv_w = 1.0 / select(world_h.w, 1e-6, abs(world_h.w) < 1e-6);
    return world_h.xyz * inv_w;
}

// Deterministic sin-free 2D hash returning a scalar in [0, 1).
fn decal_hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

// Deterministic sin-free 2D hash returning a 2D point in [0, 1)^2.
fn decal_hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.xx + p3.yz) * p3.zy);
}

// Smooth bilinear 2D value noise in [0, 1].
fn decal_value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);

    let a = decal_hash21(i + vec2<f32>(0.0, 0.0));
    let b = decal_hash21(i + vec2<f32>(1.0, 0.0));
    let c = decal_hash21(i + vec2<f32>(0.0, 1.0));
    let d = decal_hash21(i + vec2<f32>(1.0, 1.0));

    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// 4-octave 2D FBM in [0, 1] with domain rotation to avoid axial grid artifacts.
fn decal_fbm(p: vec2<f32>) -> f32 {
    var sum: f32 = 0.0;
    var amp: f32 = 0.5;
    var norm: f32 = 0.0;
    var pos = p;
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    for (var o: u32 = 0u; o < 4u; o += 1u) {
        sum += amp * decal_value_noise(pos);
        norm += amp;
        pos = rot * (pos * 2.04) + vec2<f32>(17.3, 29.1);
        amp *= 0.5;
    }
    return clamp(sum / norm, 0.0, 1.0);
}

// Voronoi cell-border distance `f2 - f1` for natural masonry cracks and fissures.
fn decal_voronoi_crack(p: vec2<f32>) -> f32 {
    let n = floor(p);
    let f = fract(p);

    var d1: f32 = 8.0;
    var d2: f32 = 8.0;

    for (var dy: i32 = -1; dy <= 1; dy += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let g = vec2<f32>(f32(dx), f32(dy));
            let jitter = 0.14 + 0.72 * decal_hash22(n + g);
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

    return max(d2 - d1, 0.0);
}

// Signed distance to an axis-aligned 2D rounded box centered at origin.
fn sd_box2(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

// Signed distance to an upward-pointing (+Y in 2D = +Z in local XZ) isosceles triangle
// with base centered at `(0, base_y)`, half-width `half_w`, and height `height`.
fn sd_chevron_tip(p: vec2<f32>, base_y: f32, half_w: f32, height: f32) -> f32 {
    let q = vec2<f32>(abs(p.x), p.y - base_y);
    let a = vec2<f32>(half_w, 0.0);
    let b = vec2<f32>(0.0, height);
    let ab = b - a;
    let t = clamp(dot(q - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    let edge_pt = a + ab * t;
    let d_side = length(q - edge_pt);
    let d_base = length(vec2<f32>(max(q.x - half_w, 0.0), q.y));
    let dist = min(d_side, d_base);
    // Inside if above base (q.y >= 0) and left of hypotenuse (cross((b-a), (q-a)) >= 0).
    let inside = q.y >= 0.0 && (ab.x * (q.y - a.y) - ab.y * (q.x - a.x)) >= 0.0;
    return select(dist, -dist, inside);
}

// Schlick Fresnel reflectance.
fn schlick_fresnel(cos_theta: f32, f0: f32) -> f32 {
    let m = clamp(1.0 - cos_theta, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (1.0 - f0) * (m2 * m2 * m);
}

// GGX normal distribution function for glossy puddle sun glints.
fn ggx_d(ndoth: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
    return a2 / max(DECAL_PI * denom * denom, 1e-6);
}

@fragment
fn decal_fs(in: VsOut) -> @location(0) vec4<f32> {
    let dims_u = textureDimensions(source_hdr_tex, 0);
    let dims = max(vec2<f32>(dims_u), vec2<f32>(1.0));
    let max_px = vec2<i32>(dims_u) - vec2<i32>(1);
    let px = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), max_px);
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) / dims;

    let src = textureLoad(source_hdr_tex, px, 0);
    let raw_depth = clamp(textureLoad(depth_tex, px, 0), 0.0, 1.0);

    // Evaluate world position and screen-space derivatives in UNIFORM control flow
    // before any sky or per-decal branch so WGSL derivative uniformity is guaranteed.
    let world = reconstruct_world_pos(uv, raw_depth);
    let dwdx = dpdx(world);
    let dwdy = dpdy(world);

    let decal_count = min(u32(max(u.sun_dir_count.w, 0.0) + 0.5), MAX_WORLD_DECALS);
    if (raw_depth >= DECAL_SKY_DEPTH || decal_count == 0u) {
        return src;
    }

    // Exact per-pixel view ray direction toward the camera for both perspective and ortho.
    let p_near = reconstruct_world_pos(uv, 0.0);
    let p_far = reconstruct_world_pos(uv, 1.0);
    let view_vec = p_near - p_far;
    let view_dir = view_vec / max(length(view_vec), 1e-5);

    // Geometric surface normal from screen-space derivatives, oriented toward camera.
    let raw_n = cross(dwdy, dwdx);
    let raw_n_len = length(raw_n);
    var n = select(vec3<f32>(0.0, 1.0, 0.0), raw_n / raw_n_len, raw_n_len > 1e-8);
    if (dot(n, view_dir) < 0.0) {
        n = -n;
    }

    let time = u.eye_time.w;
    let sun_dir = u.sun_dir_count.xyz;
    let has_sun = dot(sun_dir, sun_dir) > 0.25;
    let sun_n = select(vec3<f32>(0.0, 1.0, 0.0), normalize(sun_dir), has_sun);
    let sun_color = max(u.sun_color_ambient.rgb, vec3<f32>(0.0));
    let ambient = max(u.sun_color_ambient.a, 0.0);

    let ndotl = select(0.0, max(dot(n, sun_n), 0.0), has_sun);
    let hemi = mix(0.75, 1.15, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let lit_scale = sun_color * ndotl + vec3<f32>(ambient * hemi);

    var color = sanitize_hdr(src.rgb);
    let out_alpha = sanitize_alpha(src.a);
    var touched = false;

    for (var i: u32 = 0u; i < decal_count; i += 1u) {
        let d = u.items[i];
        let opacity = clamp(d.color_opacity.a, 0.0, 1.0);
        if (opacity <= 0.002) {
            continue;
        }

        let p = (d.inv_model * vec4<f32>(world, 1.0)).xyz;
        if (abs(p.x) > 1.0 || abs(p.y) > 1.0 || abs(p.z) > 1.0) {
            continue;
        }

        // Smooth vertical box falloff and grazing-angle rejection to prevent wall smearing.
        let y_fade = 1.0 - smoothstep(0.65, 1.0, abs(p.y));
        let up_raw = vec3<f32>(d.inv_model[0].y, d.inv_model[1].y, d.inv_model[2].y);
        let decal_up = up_raw / max(length(up_raw), 1e-5);
        let angle_fade = smoothstep(0.15, 0.45, abs(dot(n, decal_up)));
        let box_mask = y_fade * angle_fade;
        if (box_mask <= 0.001) {
            continue;
        }

        let kind = u32(max(d.params.x, 0.0) + 0.5);
        let softness = clamp(d.params.y, 0.02, 1.0);
        let width_or_rough = clamp(d.params.z, 0.02, 1.0);
        let phase = d.params.w;
        let tint = max(d.color_opacity.rgb, vec3<f32>(0.0));

        // Analytical local-space pixel footprint from uniform-flow world derivatives
        // (exact equivalent of fwidth(r) / fwidth(p.xz) safe inside non-uniform branches).
        let dpdx_l = (d.inv_model * vec4<f32>(dwdx, 0.0)).xz;
        let dpdy_l = (d.inv_model * vec4<f32>(dwdy, 0.0)).xz;
        let r = length(p.xz);
        let r_dir = select(vec2<f32>(1.0, 0.0), p.xz / r, r > 1e-4);
        let fw_r = abs(dot(r_dir, dpdx_l)) + abs(dot(r_dir, dpdy_l));
        let fw_xz = max(length(dpdx_l), length(dpdy_l));
        let aa = clamp(max(fw_r, fw_xz * 0.5), 0.0025, 0.065);

        let seed = vec2<f32>(phase * 17.31, phase * 31.17);

        // Estimate local scene shadow modulation so lit environmental decals
        // naturally darken inside shadowed regions instead of glowing.
        let scene_luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let ref_luma = max(dot(lit_scale, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.05);
        let shadow_hint = clamp(scene_luma / (ref_luma * 0.52), 0.38, 1.15);
        let env_light = max(lit_scale * shadow_hint, vec3<f32>(0.08));

        if (kind == KIND_DIRT) {
            let warp = vec2<f32>(
                decal_fbm(p.xz * 1.9 + seed + vec2<f32>(2.3, 5.1)),
                decal_fbm(p.xz * 1.9 + seed + vec2<f32>(9.7, 1.4)),
            ) - vec2<f32>(0.5);
            let blotch = decal_fbm(p.xz * 2.6 + warp * 0.85 + seed);
            let grain = decal_value_noise(p.xz * 15.0 + seed * 2.1);
            let radial = r + (blotch - 0.5) * (0.34 + softness * 0.34);
            let edge_mask = 1.0 - smoothstep(max(0.05, 1.0 - softness), 1.0, radial);
            let clump = smoothstep(0.16, 0.72, blotch + 0.32 * (1.0 - r));
            let alpha = clamp(edge_mask * clump * opacity * box_mask, 0.0, 1.0);
            if (alpha > 0.001) {
                let damp_core = mix(0.76, 1.0, smoothstep(0.0, 0.75, r));
                let soil_albedo = tint * damp_core * mix(0.78, 1.20, grain);
                let shaded = soil_albedo * env_light;
                color = mix(color, shaded, alpha);
                touched = true;
            }
        } else if (kind == KIND_MOSS) {
            let warp = vec2<f32>(
                decal_fbm(p.xz * 2.4 + seed + vec2<f32>(4.1, 8.2)),
                decal_fbm(p.xz * 2.4 + seed + vec2<f32>(11.3, 3.7)),
            ) - vec2<f32>(0.5);
            let lobes = decal_fbm(p.xz * 3.1 + warp * 0.95 + seed);
            let tufts = decal_value_noise(p.xz * 12.5 + seed * 1.7);
            let radial = r + (lobes - 0.5) * (0.42 + softness * 0.25);
            let outer = 1.0 - smoothstep(max(0.05, 1.0 - softness * 0.9), 1.0, radial);
            let colony = smoothstep(0.24, 0.68, lobes + 0.26 * (1.0 - r));
            let alpha = clamp(outer * colony * opacity * box_mask, 0.0, 1.0);
            if (alpha > 0.001) {
                // Velvety olive-emerald tops with darker mossy borders and subtle fuzz rim.
                let crest = smoothstep(0.30, 0.78, lobes * 0.7 + tufts * 0.3);
                let dark_edge = tint * vec3<f32>(0.42, 0.50, 0.36);
                let bright_top = tint * vec3<f32>(1.14, 1.24, 0.90);
                let velvet = pow(clamp(1.0 - max(dot(n, view_dir), 0.0), 0.0, 1.0), 2.5) * 0.14;
                let moss_albedo = mix(dark_edge, bright_top, crest) + tint * velvet;
                let shaded = moss_albedo * env_light;
                color = mix(color, shaded, alpha);
                touched = true;
            }
        } else if (kind == KIND_WEAR) {
            // Directional scuffed streaks along local +Z traffic axis.
            let streak_uv = vec2<f32>(p.x * 5.2, p.z * 1.45) + seed;
            let streaks = decal_fbm(streak_uv);
            let fine = decal_value_noise(vec2<f32>(p.x * 16.0, p.z * 4.5) + seed * 1.9);
            let radial = r + (streaks - 0.5) * 0.32;
            let fade = 1.0 - smoothstep(max(0.05, 1.0 - softness), 1.0, radial);
            let scuff = smoothstep(0.22, 0.80, streaks * 0.72 + fine * 0.28);
            let rim_dark = smoothstep(0.55, 0.85, radial) * fade * 0.22 * opacity * box_mask;
            let alpha = clamp(fade * scuff * opacity * box_mask, 0.0, 1.0);
            if (alpha > 0.001 || rim_dark > 0.001) {
                color = color * (1.0 - rim_dark);
                let dust_albedo = tint * mix(0.85, 1.15, fine);
                let shaded = dust_albedo * env_light;
                color = mix(color, shaded, alpha);
                touched = true;
            }
        } else if (kind == KIND_CRACKED_STONE) {
            let warp = vec2<f32>(
                decal_fbm(p.xz * 2.2 + seed + vec2<f32>(1.7, 6.3)),
                decal_fbm(p.xz * 2.2 + seed + vec2<f32>(8.1, 2.9)),
            ) - vec2<f32>(0.5);
            let uv_crack = p.xz * 3.1 + warp * 0.55 + seed;
            let primary_edge = decal_voronoi_crack(uv_crack);
            let hairline_edge = decal_voronoi_crack(uv_crack * 2.15 + vec2<f32>(5.3, 11.7));

            let crack_w = 0.045 + softness * 0.055;
            let main_crack = 1.0 - smoothstep(0.010, crack_w, primary_edge);
            let fine_crack = (1.0 - smoothstep(0.006, crack_w * 0.55, hairline_edge)) * 0.55;
            let radial_fade = 1.0 - smoothstep(max(0.05, 1.0 - softness), 1.0, r);
            let crack_mask = clamp(max(main_crack, fine_crack) * radial_fade, 0.0, 1.0);
            let bevel_rim = smoothstep(crack_w * 0.6, crack_w * 1.6, primary_edge)
                * (1.0 - smoothstep(crack_w * 1.6, crack_w * 2.8, primary_edge))
                * radial_fade;
            let alpha = clamp(crack_mask * opacity * box_mask, 0.0, 1.0);
            if (alpha > 0.001 || bevel_rim > 0.001) {
                // Subtle weathered chipped edge highlight beside dark fracture crevices.
                color += color * (bevel_rim * 0.14 * opacity * box_mask);
                let crevice = tint * max(ambient * 0.45, 0.06);
                color = mix(color, crevice, alpha);
                touched = true;
            }
        } else if (kind == KIND_PUDDLE) {
            let warp = decal_fbm(p.xz * 2.1 + seed) - 0.5;
            let contour = r + warp * 0.40;
            let damp_outer = 1.0 - smoothstep(max(0.05, 1.0 - softness * 1.15), 1.0, contour);
            let water_core = 1.0 - smoothstep(max(0.04, 0.78 - softness * 0.45), 0.90, contour);
            let damp_alpha = clamp(damp_outer * opacity * box_mask, 0.0, 1.0);
            let core_alpha = clamp(water_core * opacity * box_mask, 0.0, 1.0);
            if (damp_alpha > 0.001) {
                // Wet surface darkening (albedo darkened toward 0.55x under rainwater).
                let wet_mul = mix(1.0, 0.55, damp_alpha);
                var puddle_col = color * wet_mul;

                if (core_alpha > 0.001) {
                    // Gently flattened liquid normal with subtle time-animated micro-ripples.
                    let rip_a = decal_value_noise(p.xz * 7.5 + vec2<f32>(time * 0.45, -time * 0.32) + seed);
                    let rip_b = decal_value_noise(p.xz * 7.5 + vec2<f32>(0.18 + time * 0.45, -time * 0.32) + seed);
                    let rip_c = decal_value_noise(p.xz * 7.5 + vec2<f32>(time * 0.45, 0.18 - time * 0.32) + seed);
                    let rip_grad = vec2<f32>(rip_b - rip_a, rip_c - rip_a) * 0.22;
                    let flat_n = normalize(mix(n, decal_up, 0.85) + vec3<f32>(rip_grad.x, 0.0, rip_grad.y));

                    let ndotv = max(dot(flat_n, view_dir), 0.001);
                    let fresnel = schlick_fresnel(ndotv, 0.025);
                    let refl_dir = reflect(-view_dir, flat_n);
                    let sky_elev = clamp(refl_dir.y, 0.0, 1.0);
                    let sky_horizon = mix(vec3<f32>(0.34, 0.46, 0.58), tint, 0.45);
                    let sky_zenith = mix(vec3<f32>(0.10, 0.22, 0.42), tint * 0.65, 0.35);
                    let sky_refl = mix(sky_horizon, sky_zenith, sqrt(sky_elev)) * max(ambient * 2.2, 0.38);

                    var spec = vec3<f32>(0.0);
                    if (has_sun) {
                        let half_v = normalize(sun_n + view_dir);
                        let ndoth = max(dot(flat_n, half_v), 0.0);
                        let ndotl_p = max(dot(flat_n, sun_n), 0.0);
                        let rough = clamp(width_or_rough, 0.035, 0.35);
                        let d_ggx = ggx_d(ndoth, rough);
                        let f_sun = schlick_fresnel(max(dot(half_v, view_dir), 0.0), 0.025);
                        let g_vis = 0.25 / max(ndotv * max(ndotl_p, 0.05), 0.05);
                        spec = sun_color * (d_ggx * f_sun * g_vis * ndotl_p * 0.45);
                    }

                    let reflected = mix(puddle_col, sky_refl, clamp(fresnel * 0.85 + 0.10, 0.0, 0.92)) + spec;
                    puddle_col = mix(puddle_col, reflected, core_alpha);
                }

                color = puddle_col;
                touched = true;
            }
        } else if (kind == KIND_SELECTION_RING) {
            let rw = clamp(width_or_rough, 0.03, 0.40);
            let half_rw = rw * 0.5;
            // Reserve outer margin inside [-1, 1] for crisp dark halo & +Z facing chevron.
            let r_mid = max(0.25, 1.0 - half_rw - 0.14);
            let ring_sd = abs(r - r_mid) - half_rw;

            // Directional facing chevron notch along +Z (bounded inside [-1, 1] OBB).
            let notch_base = r_mid + half_rw - 0.005;
            let notch_half_w = clamp(rw * 0.85, 0.065, 0.14);
            let notch_height = clamp(rw * 0.95, 0.075, 0.115);
            let notch_sd = sd_chevron_tip(vec2<f32>(p.x, p.z), notch_base, notch_half_w, notch_height);
            let shape_sd = min(ring_sd, notch_sd);

            let halo_w = max(rw * 0.65, 0.035) + aa * 1.6;
            let halo_mask = 1.0 - smoothstep(0.0, halo_w, shape_sd);
            let ring_mask = 1.0 - smoothstep(-aa, aa, shape_sd);

            // Subtle inner glow fading gently inward from the ring inner edge.
            let inner_edge = max(r_mid - half_rw, 0.05);
            let inner_glow = smoothstep(inner_edge * 0.42, inner_edge, r)
                * (1.0 - smoothstep(inner_edge - aa, inner_edge + aa, r))
                * 0.18;

            let pulse = 0.96 + 0.04 * sin(time * 3.0 + phase);
            let mask_scale = opacity * box_mask;
            if (halo_mask * mask_scale > 0.001 || inner_glow * mask_scale > 0.001) {
                // High-contrast dark outline so the selection ring reads on bright sand and dark grass alike.
                let halo_alpha = clamp(halo_mask * 0.72 * mask_scale, 0.0, 0.88);
                let halo_col = vec3<f32>(0.015, 0.018, 0.025);
                color = mix(color, halo_col, halo_alpha);

                // Subtle inner rim aura.
                let glow_alpha = clamp(inner_glow * mask_scale, 0.0, 0.45);
                color = mix(color, tint * 1.05, glow_alpha);

                // Razor-sharp vivid ring + facing chevron.
                let band_alpha = clamp(ring_mask * mask_scale, 0.0, 1.0);
                let ring_col = tint * (1.18 * pulse);
                color = mix(color, ring_col, band_alpha);
                touched = true;
            }
        } else if (kind == KIND_MOVE_MARKER) {
            let rw = clamp(width_or_rough, 0.03, 0.35);
            let half_rw = rw * 0.5;
            let pulse_wave = 0.5 + 0.5 * sin(time * 4.2 + phase);
            let r_mid = clamp(0.74 + 0.04 * sin(time * 3.2 + phase), 0.30, 0.86);
            let ring_sd = abs(r - r_mid) - half_rw;

            // 4 crisp cardinal compass ticks at +X, -X, +Z, -Z crossing the ring perimeter.
            let tick_half_len = max(rw * 1.25, 0.10);
            let tick_half_thick = max(rw * 0.42, 0.024);
            let tick_x = sd_box2(vec2<f32>(abs(p.x) - r_mid, p.z), vec2<f32>(tick_half_len, tick_half_thick));
            let tick_z = sd_box2(vec2<f32>(p.x, abs(p.z) - r_mid), vec2<f32>(tick_half_thick, tick_half_len));
            let ticks_sd = min(tick_x, tick_z);

            // Softly pulsing center waypoint pip.
            let pip_r = clamp(0.11 + 0.035 * pulse_wave, 0.06, 0.22);
            let pip_sd = r - pip_r;

            let shape_sd = min(min(ring_sd, ticks_sd), pip_sd);
            let halo_w = max(rw * 0.60, 0.032) + aa * 1.5;
            let halo_mask = 1.0 - smoothstep(0.0, halo_w, shape_sd);
            let mark_mask = 1.0 - smoothstep(-aa, aa, shape_sd);

            // Secondary subtle expanding echo ripple inside the ring.
            let echo_t = fract(time * 0.85 + phase * 0.15915494);
            let echo_r = mix(pip_r * 1.1, r_mid, echo_t);
            let echo_sd = abs(r - echo_r) - half_rw * 0.45;
            let echo_mask = (1.0 - smoothstep(-aa, aa, echo_sd)) * (1.0 - echo_t) * 0.45;

            let mask_scale = opacity * box_mask;
            if ((halo_mask + echo_mask) * mask_scale > 0.001) {
                let halo_alpha = clamp(halo_mask * 0.70 * mask_scale, 0.0, 0.85);
                color = mix(color, vec3<f32>(0.015, 0.018, 0.025), halo_alpha);

                let echo_alpha = clamp(echo_mask * mask_scale, 0.0, 0.6);
                color = mix(color, tint * 1.1, echo_alpha);

                let fg_alpha = clamp(mark_mask * mask_scale, 0.0, 1.0);
                color = mix(color, tint * (1.22 + 0.12 * pulse_wave), fg_alpha);
                touched = true;
            }
        } else if (kind == KIND_AREA_INDICATOR) {
            let rw = clamp(width_or_rough, 0.025, 0.30);
            let half_rw = rw * 0.5;
            let r_outer = max(0.30, 1.0 - half_rw - 0.06);
            let ring_sd = abs(r - r_outer) - half_rw;

            // Soft translucent interior disc, gently brighter near the perimeter.
            let inside_disc = 1.0 - smoothstep(r_outer - aa, r_outer + aa, r);
            let radial_fill = mix(0.14, 0.28, smoothstep(0.25, r_outer, r));
            let fill_alpha = clamp(inside_disc * radial_fill * opacity * box_mask, 0.0, 0.55);

            // Rotating dash accents just inside the perimeter ring.
            let dash_r = max(r_outer - rw * 1.45, 0.15);
            let dash_rad_sd = abs(r - dash_r) - half_rw * 0.42;
            let angle = atan2(p.x, p.z) + time * 0.65 + phase;
            let dash_count = 12.0;
            let sector = fract(angle * (dash_count / DECAL_TAU));
            let dash_arc = abs(sector - 0.5) - 0.26;
            let fw_sector = max(aa / max(dash_r * (DECAL_TAU / dash_count), 0.02), 0.015);
            let dash_mask = (1.0 - smoothstep(-aa, aa, dash_rad_sd))
                * (1.0 - smoothstep(-fw_sector, fw_sector, dash_arc));

            let halo_w = max(rw * 0.55, 0.030) + aa * 1.5;
            let halo_mask = 1.0 - smoothstep(0.0, halo_w, ring_sd);
            let ring_mask = 1.0 - smoothstep(-aa, aa, ring_sd);
            let mask_scale = opacity * box_mask;

            if (fill_alpha > 0.001 || (halo_mask + dash_mask) * mask_scale > 0.001) {
                // Translucent spell/aura fill.
                color = mix(color, tint * 0.95, fill_alpha);

                // Dark contrast perimeter halo.
                let halo_alpha = clamp(halo_mask * 0.65 * mask_scale, 0.0, 0.85);
                color = mix(color, vec3<f32>(0.015, 0.018, 0.025), halo_alpha);

                // Rotating inner dash accents.
                let dash_alpha = clamp(dash_mask * 0.72 * mask_scale, 0.0, 0.85);
                color = mix(color, tint * 1.12, dash_alpha);

                // Crisp high-visibility perimeter boundary ring.
                let perim_alpha = clamp(ring_mask * mask_scale, 0.0, 1.0);
                color = mix(color, tint * 1.24, perim_alpha);
                touched = true;
            }
        }
    }

    if (!touched) {
        return src;
    }
    return vec4<f32>(sanitize_hdr(color), out_alpha);
}
