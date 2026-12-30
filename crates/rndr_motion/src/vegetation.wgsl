// Multi-species instanced biome vegetation with procedural alpha-cutout foliage cards,
// dappled leaf-shaped shadows, shared wind displacement, and backlit leaf transmission.
// Concatenated after `csm.wgsl`, `tonemap.wgsl`, `lights.wgsl`, `lamps.wgsl`, `probes.wgsl`,
// `viewport.wgsl`, `sky.wgsl`, and `terrain.wgsl`.

const VEG_PI: f32 = 3.14159265;

struct VegParams {
    // xy: normalized horizontal wind direction, z: wind strength, w: wind time in seconds
    wind_dir_strength_time: vec4<f32>,
    // x: wind gust frequency, y: backlit transmission strength, zw: reserved
    gust_trans_pad: vec4<f32>,
}

// Group 1 binding 7 avoids collisions with foliage (@binding(0)), face canvases (@binding(0..=3)),
// and terrain material stack (@binding(1..=6)).
@group(1) @binding(7) var<uniform> veg_params: VegParams;

struct VegVertexIn {
    @location(0) local_pos: vec3<f32>,
    @location(1) local_norm: vec3<f32>,
    @location(2) vert_color: vec3<f32>,
    // x: wind_weight, y: transmission, z: canopy_ao
    @location(3) vert_meta: vec3<f32>,
    // xyz: world base position, w: uniform instance scale
    @location(4) inst_pos_scale: vec4<f32>,
    // xyz: terrain surface normal, w: yaw angle in radians
    @location(5) inst_norm_yaw: vec4<f32>,
    // rgb: linear colour tint, a: per-instance transmission multiplier
    @location(6) inst_color_trans: vec4<f32>,
    // x: wind_phase, y: wind_flex, z: species_id, w: reserved
    @location(7) inst_phase_flex: vec4<f32>,
    // Card-local UV in [0, 1]^2 for alpha-cutout & procedural surface detail
    @location(8) uv: vec2<f32>,
    // 0: opaque wood/bark, 1: grass tuft, 2: leaf sprig, 3: fern frond, 4: wildflower, 5: dead leaf/moss
    @location(9) card_kind: f32,
}

struct VegWorldSample {
    world: vec3<f32>,
    normal: vec3<f32>,
}

struct VegOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) vert_color: vec3<f32>,
    @location(3) vert_meta: vec3<f32>,
    @location(4) inst_color_trans: vec4<f32>,
    @location(5) uv: vec2<f32>,
    @location(6) card_kind: f32,
}

struct VegShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) card_kind: f32,
}

struct VegGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) trans: f32,
    @location(2) uv: vec2<f32>,
    @location(3) card_kind: f32,
}

fn veg_upright_blend(species_id: u32) -> f32 {
    switch (species_id) {
        // Tree: grows strongly upright even on hilly slopes.
        case 4u: { return 0.88; }
        // Shrub: mostly upright with gentle slope follow.
        case 3u: { return 0.72; }
        // DeadLeaves and MossPatch: conform tightly to terrain normal.
        case 5u, 6u: { return 0.08; }
        // GrassClump, Wildflower, Fern: moderate upright bias.
        default: { return 0.55; }
    }
}

// Distance and normalized parameter `t` along segment `a -> b`.
fn veg_sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return vec2<f32>(length(pa - ba * h), h);
}

// Signed distance (x) and vein/margin accent (y) for a single serrated/lobed botanical leaf.
fn veg_sd_leaf(
    p: vec2<f32>,
    origin: vec2<f32>,
    angle: f32,
    leaf_len: f32,
    half_width: f32,
    serration: f32,
) -> vec2<f32> {
    let ca = cos(angle);
    let sa = sin(angle);
    let rel = p - origin;
    let along = rel.x * ca + rel.y * sa;
    let across = -rel.x * sa + rel.y * ca;
    let u = clamp(along / max(leaf_len, 1e-4), 0.0, 1.0);

    // Fuller lower-middle oval profile tapering gracefully to a pointed tip.
    let arch = pow(max(sin(u * VEG_PI), 0.0), 0.78) * (1.06 - 0.22 * u);
    let teeth = 1.0 + serration * sin(u * 21.0) * sin(u * VEG_PI);
    let hw = max(half_width * arch * teeth, 0.002);

    let dx_end = max(-along, along - leaf_len);
    let dy_side = abs(across) - hw;
    let outside = length(vec2<f32>(max(dx_end, 0.0), max(dy_side, 0.0)));
    let inside = min(max(dx_end, dy_side), 0.0);
    let sdf = outside + inside;

    // Midrib vein + angled lateral veins + sunlit tip emphasis.
    let across_n = abs(across) / hw;
    let midrib = 1.0 - smoothstep(0.0, 0.20, across_n);
    let lat_vein = 0.5 + 0.5 * sin(u * 24.0 - across_n * 7.5);
    let vein_accent = clamp(0.38 + 0.34 * u + 0.16 * midrib + 0.12 * lat_vein * (1.0 - 0.4 * across_n), 0.22, 1.0);
    return vec2<f32>(sdf, vein_accent);
}

// Evaluates procedural foliage alpha mask (x) and secondary accent / petal mask (y)
// for a foliage card at `uv` in `[0, 1]^2`. Shared identically across shaded, shadow,
// and G-buffer passes so leaf silhouettes, dappled shadows, and GTAO match pixel-for-pixel.
fn eval_veg_card_alpha(uv: vec2<f32>, card_kind: f32) -> vec2<f32> {
    let kind = u32(card_kind + 0.5);
    if (kind == 0u) {
        return vec2<f32>(1.0, 0.0);
    }

    // Card 1: Dense 7-blade arched tapering meadow grass tuft with crisp gaps between blades.
    if (kind == 1u) {
        var base_x = array<f32, 7>(0.15, 0.26, 0.38, 0.50, 0.62, 0.74, 0.85);
        var blade_h = array<f32, 7>(0.66, 0.85, 0.75, 0.96, 0.82, 0.89, 0.63);
        var blade_bend = array<f32, 7>(-0.14, -0.09, -0.035, 0.025, 0.065, 0.11, 0.145);
        var blade_w = array<f32, 7>(0.034, 0.040, 0.036, 0.043, 0.037, 0.040, 0.033);

        var best_sdf = 10.0;
        var best_accent = 0.0;
        for (var i = 0u; i < 7u; i = i + 1u) {
            let h = blade_h[i];
            let t = clamp(uv.y / h, 0.0, 1.0);
            let fi = f32(i);
            let sway = blade_bend[i] * t * t + 0.014 * sin(t * 4.4 + fi * 1.65) * t;
            let cx = base_x[i] + sway;
            let hw = blade_w[i] * pow(max(1.0 - t, 0.0), 0.80);

            let dy_out = max(-uv.y, uv.y - h);
            let dx_out = abs(uv.x - cx) - hw;
            let sdf = length(vec2<f32>(max(dx_out, 0.0), max(dy_out, 0.0)))
                + min(max(dx_out, dy_out), 0.0);

            if (sdf < best_sdf) {
                best_sdf = sdf;
                let spine = 1.0 - clamp(abs(uv.x - cx) / max(hw, 0.004), 0.0, 1.0);
                best_accent = clamp(t * 0.68 + spine * 0.28 + (fi - 3.0) * 0.02, 0.0, 1.0);
            }
        }
        let edge_fade = smoothstep(0.0, 0.03, uv.x)
            * smoothstep(1.0, 0.97, uv.x)
            * smoothstep(1.0, 0.96, uv.y);
        let alpha = smoothstep(0.014, -0.014, best_sdf) * edge_fade;
        return vec2<f32>(alpha, best_accent);
    }

    // Card 2: Branching leafy sprig (central twig + 4 twiglets + 13 finer serrated oak leaves
    // with daylight gaps so trees & shrubs cast crisp dappled leaf-shaped shadows).
    if (kind == 2u) {
        // Curved central woody twig + 4 delicate side twiglets.
        let stem_p = vec2<f32>(0.50 + 0.022 * sin(uv.y * 5.8), uv.y);
        let stem_t = clamp((uv.y - 0.04) / 0.80, 0.0, 1.0);
        let stem_r = mix(0.015, 0.005, stem_t);
        let stem_y_out = max(0.04 - uv.y, uv.y - 0.84);
        var twig_sdf = length(vec2<f32>(max(abs(uv.x - stem_p.x) - stem_r, 0.0), max(stem_y_out, 0.0)))
            + min(max(abs(uv.x - stem_p.x) - stem_r, stem_y_out), 0.0);

        let tw1 = veg_sd_segment(uv, vec2<f32>(0.50, 0.22), vec2<f32>(0.30, 0.34));
        let tw2 = veg_sd_segment(uv, vec2<f32>(0.51, 0.34), vec2<f32>(0.72, 0.45));
        let tw3 = veg_sd_segment(uv, vec2<f32>(0.49, 0.50), vec2<f32>(0.29, 0.62));
        let tw4 = veg_sd_segment(uv, vec2<f32>(0.51, 0.62), vec2<f32>(0.70, 0.72));
        twig_sdf = min(twig_sdf, tw1.x - mix(0.010, 0.005, tw1.y));
        twig_sdf = min(twig_sdf, tw2.x - mix(0.010, 0.005, tw2.y));
        twig_sdf = min(twig_sdf, tw3.x - mix(0.009, 0.004, tw3.y));
        twig_sdf = min(twig_sdf, tw4.x - mix(0.009, 0.004, tw4.y));

        // 13 finer serrated oak/woodland leaves arranged organically with crisp daylight gaps.
        var lx = array<f32, 13>(
            0.46, 0.54, 0.33, 0.68, 0.45, 0.56, 0.31, 0.67, 0.46, 0.55, 0.42, 0.58, 0.50,
        );
        var ly = array<f32, 13>(
            0.16, 0.20, 0.32, 0.36, 0.38, 0.44, 0.54, 0.57, 0.60, 0.66, 0.74, 0.74, 0.76,
        );
        var la = array<f32, 13>(
            2.76, 0.38, 2.52, 0.56, 2.22, 0.90, 2.48, 0.66, 2.10, 1.02, 2.02, 1.12, 1.57,
        );
        var ll = array<f32, 13>(
            0.24, 0.23, 0.24, 0.24, 0.22, 0.23, 0.23, 0.22, 0.22, 0.22, 0.20, 0.19, 0.21,
        );
        var lw = array<f32, 13>(
            0.074, 0.072, 0.076, 0.075, 0.072, 0.074, 0.074, 0.070, 0.072, 0.070, 0.066, 0.064, 0.072,
        );
        var lt = array<f32, 13>(
            0.84, 0.92, 0.96, 1.02, 0.80, 0.94, 1.04, 0.98, 0.90, 1.06, 1.02, 1.08, 1.12,
        );

        var best_leaf = 10.0;
        var best_accent = 0.5;
        for (var i = 0u; i < 13u; i = i + 1u) {
            let res = veg_sd_leaf(uv, vec2<f32>(lx[i], ly[i]), la[i], ll[i], lw[i], 0.17);
            if (res.x < best_leaf) {
                best_leaf = res.x;
                best_accent = clamp(res.y * lt[i], 0.22, 1.0);
            }
        }

        let is_twig = twig_sdf < best_leaf && twig_sdf < 0.007;
        let combined = min(best_leaf, twig_sdf);
        let border = smoothstep(0.01, 0.05, uv.x)
            * smoothstep(0.99, 0.95, uv.x)
            * smoothstep(0.01, 0.05, uv.y)
            * smoothstep(0.99, 0.95, uv.y);
        let alpha = smoothstep(0.012, -0.012, combined) * border;
        let accent = select(best_accent, 0.05, is_twig);
        return vec2<f32>(alpha, accent);
    }

    // Card 3: Arching pinnate woodland fern frond (central rachis + 8 pairs of serrated pinnae).
    if (kind == 3u) {
        let rachis_x = 0.50 + 0.016 * sin(uv.y * 4.2);
        let rachis_r = mix(0.020, 0.005, clamp(uv.y, 0.0, 1.0));
        let rachis_y_out = max(-uv.y, uv.y - 0.96);
        let rachis_sdf = length(vec2<f32>(max(abs(uv.x - rachis_x) - rachis_r, 0.0), max(rachis_y_out, 0.0)))
            + min(max(abs(uv.x - rachis_x) - rachis_r, rachis_y_out), 0.0);

        var best_pinna = 10.0;
        var best_accent = 0.45;
        for (var i = 0u; i < 8u; i = i + 1u) {
            let fi = f32(i);
            let frac = fi / 7.0;
            let py = 0.12 + frac * 0.74;
            let px = 0.50 + 0.016 * sin(py * 4.2);
            // Widest near lower-middle fronds, tapering smoothly to a crisp tip.
            let env = sin((0.14 + frac * 0.80) * VEG_PI);
            let plen = 0.10 + 0.34 * pow(max(env, 0.0), 0.85);
            let pw = 0.026 + 0.024 * env;
            let sweep = 0.30 + 0.24 * frac;

            let right_l = veg_sd_leaf(uv, vec2<f32>(px, py), sweep, plen, pw, 0.18);
            if (right_l.x < best_pinna) {
                best_pinna = right_l.x;
                best_accent = clamp(0.30 + 0.70 * right_l.y, 0.24, 1.0);
            }
            let left_l = veg_sd_leaf(uv, vec2<f32>(px, py), VEG_PI - sweep, plen, pw, 0.18);
            if (left_l.x < best_pinna) {
                best_pinna = left_l.x;
                best_accent = clamp(0.30 + 0.70 * left_l.y, 0.24, 1.0);
            }
        }
        // Terminal pointed tip leaflet.
        let tip_l = veg_sd_leaf(uv, vec2<f32>(0.50, 0.84), VEG_PI * 0.5, 0.13, 0.040, 0.12);
        if (tip_l.x < best_pinna) {
            best_pinna = tip_l.x;
            best_accent = clamp(0.45 + 0.55 * tip_l.y, 0.24, 1.0);
        }

        let is_rachis = rachis_sdf < best_pinna && rachis_sdf < 0.008;
        let combined = min(best_pinna, rachis_sdf);
        let border = smoothstep(0.01, 0.04, uv.x)
            * smoothstep(0.99, 0.96, uv.x)
            * smoothstep(0.99, 0.95, uv.y);
        let alpha = smoothstep(0.012, -0.012, combined) * border;
        let accent = select(best_accent, 0.08, is_rachis);
        return vec2<f32>(alpha, accent);
    }

    // Card 4: Delicate wildflower stems (bottom 65%) + radial 5-petal blossom cluster (top 35%).
    // `accent` outputs `petal_mask`: 0.0 = green stem/leaf, 0.52 = golden stamen center, 0.80..1.0 = petals.
    if (kind == 4u) {
        // Three slender green stems + two narrow basal lance leaves.
        let s_main_x = 0.49 + 0.025 * sin(uv.y * 4.5);
        let s_main_y_out = max(-uv.y, uv.y - 0.76);
        let s_main_r = mix(0.018, 0.011, clamp(uv.y / 0.76, 0.0, 1.0));
        var stem_sdf = length(vec2<f32>(max(abs(uv.x - s_main_x) - s_main_r, 0.0), max(s_main_y_out, 0.0)))
            + min(max(abs(uv.x - s_main_x) - s_main_r, s_main_y_out), 0.0);

        let s_left = veg_sd_segment(uv, vec2<f32>(0.48, 0.16), vec2<f32>(0.25, 0.62));
        let s_right = veg_sd_segment(uv, vec2<f32>(0.51, 0.20), vec2<f32>(0.76, 0.59));
        let s_bud = veg_sd_segment(uv, vec2<f32>(0.49, 0.44), vec2<f32>(0.37, 0.85));
        stem_sdf = min(stem_sdf, s_left.x - mix(0.014, 0.009, s_left.y));
        stem_sdf = min(stem_sdf, s_right.x - mix(0.014, 0.009, s_right.y));
        stem_sdf = min(stem_sdf, s_bud.x - mix(0.011, 0.008, s_bud.y));

        // Two slender basal meadow leaves near ground.
        let bl1 = veg_sd_leaf(uv, vec2<f32>(0.47, 0.08), 2.38, 0.25, 0.042, 0.0);
        let bl2 = veg_sd_leaf(uv, vec2<f32>(0.52, 0.10), 0.74, 0.24, 0.040, 0.0);
        stem_sdf = min(stem_sdf, min(bl1.x, bl2.x));

        // Four crisp radial 5-petal blossom heads on the upper 35%.
        var fx = array<f32, 4>(0.52, 0.25, 0.76, 0.37);
        var fy = array<f32, 4>(0.78, 0.63, 0.60, 0.86);
        var fr = array<f32, 4>(0.165, 0.132, 0.128, 0.095);
        var fp = array<f32, 4>(0.25, 1.10, 2.05, 0.75);

        var best_flower = 10.0;
        var petal_mask = 0.0;
        for (var i = 0u; i < 4u; i = i + 1u) {
            let rel = uv - vec2<f32>(fx[i], fy[i]);
            let r = length(rel);
            let ang = atan2(rel.y, rel.x);
            let lobe = pow(abs(cos(ang * 2.5 + fp[i])), 0.72);
            let pr = fr[i] * (0.34 + 0.66 * lobe);
            let d_fl = r - pr;
            if (d_fl < best_flower) {
                best_flower = d_fl;
                let rn = clamp(r / max(fr[i], 1e-4), 0.0, 1.0);
                // Center disk (0.52) vs vivid outer petals (0.80..1.0).
                petal_mask = select(0.80 + 0.20 * rn, 0.52, rn < 0.27);
            }
        }

        let on_flower = best_flower <= stem_sdf + 0.008;
        let combined = min(best_flower, stem_sdf);
        let border = smoothstep(0.01, 0.04, uv.x)
            * smoothstep(0.99, 0.96, uv.x)
            * smoothstep(0.99, 0.95, uv.y);
        let alpha = smoothstep(0.012, -0.012, combined) * border;
        let accent = select(0.0, petal_mask, on_flower);
        return vec2<f32>(alpha, accent);
    }

    // Card 5: Organic jagged oak/autumn fallen leaf & irregular moss micro-tuft silhouette.
    let petiole = veg_sd_segment(uv, vec2<f32>(0.50, 0.05), vec2<f32>(0.50, 0.22));
    let petiole_sdf = petiole.x - mix(0.014, 0.010, petiole.y);

    let t = clamp((uv.y - 0.16) / 0.78, 0.0, 1.0);
    let cu = 0.50 + 0.024 * sin(t * 5.2);
    let env = pow(max(sin(t * VEG_PI), 0.0), 0.68) * (0.80 + 0.28 * sin(t * VEG_PI * 0.85));
    let lobes = 0.24 * sin(t * 17.5 + 0.65) + 0.09 * cos(t * 31.0 - 1.1);
    let hw = max(0.35 * env * (0.82 + lobes), 0.004);
    let dy_out = max(0.16 - uv.y, uv.y - 0.94);
    let dx_out = abs(uv.x - cu) - hw;
    let blade_sdf = length(vec2<f32>(max(dx_out, 0.0), max(dy_out, 0.0)))
        + min(max(dx_out, dy_out), 0.0);

    let combined = min(blade_sdf, petiole_sdf);
    let border = smoothstep(0.01, 0.05, uv.x)
        * smoothstep(0.99, 0.95, uv.x)
        * smoothstep(0.01, 0.05, uv.y)
        * smoothstep(0.99, 0.95, uv.y);
    let alpha = smoothstep(0.015, -0.015, combined) * border;

    let across_n = clamp(abs(uv.x - cu) / hw, 0.0, 1.0);
    let midrib = 1.0 - smoothstep(0.0, 0.16, across_n);
    let veins = 0.5 + 0.5 * sin(t * 22.0 - across_n * 8.5);
    let accent = clamp(0.35 + 0.28 * midrib + 0.22 * veins + 0.15 * (1.0 - across_n), 0.0, 1.0);
    return vec2<f32>(alpha, accent);
}

// Shared world-space placement and dual-frequency wind displacement used identically by the
// shaded, CSM shadow, and 1x G-buffer passes so canopies and their shadows sway in exact lockstep.
fn veg_world_pos(in: VegVertexIn) -> VegWorldSample {
    let terrain_n = normalize(in.inst_norm_yaw.xyz);
    let species_id = u32(in.inst_phase_flex.z + 0.5);
    let upright = veg_upright_blend(species_id);
    let up_axis = normalize(mix(terrain_n, vec3<f32>(0.0, 1.0, 0.0), upright));
    let ref_axis = select(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
        abs(up_axis.x) > 0.9,
    );
    let base_right = normalize(cross(ref_axis, up_axis));
    let base_fwd = cross(up_axis, base_right);

    let yaw = in.inst_norm_yaw.w;
    let cy = cos(yaw);
    let sy = sin(yaw);
    let right = base_right * cy + base_fwd * sy;
    let fwd = -base_right * sy + base_fwd * cy;

    let scale = max(in.inst_pos_scale.w, 0.01);
    let local_scaled = in.local_pos * scale;
    let rotated_pos = right * local_scaled.x + up_axis * local_scaled.y + fwd * local_scaled.z;
    let rotated_norm = normalize(
        right * in.local_norm.x + up_axis * in.local_norm.y + fwd * in.local_norm.z,
    );

    let base_world = in.inst_pos_scale.xyz;
    let wind_dir = veg_params.wind_dir_strength_time.xy;
    let wind_str = max(veg_params.wind_dir_strength_time.z, 0.0);
    let wind_time = veg_params.wind_dir_strength_time.w;
    let gust_freq = max(veg_params.gust_trans_pad.x, 0.05);

    let wind_w = clamp(in.vert_meta.x, 0.0, 1.0);
    let phase = in.inst_phase_flex.x;
    let flex = max(in.inst_phase_flex.y, 0.0);

    // Spatial travelling gust wave + secondary cross-breeze + high-frequency leaf tip flutter.
    let travel = dot(base_world.xz, wind_dir) * 0.22 - wind_time * (1.8 * gust_freq + 0.65);
    let cross_coord = dot(base_world.xz, vec2<f32>(-wind_dir.y, wind_dir.x)) * 0.29;
    let gust = 0.55 + 0.45 * sin(travel * 0.68 + phase * 0.37);
    let primary_sway = sin(travel + phase) * wind_str * gust;
    let cross_sway = cos(travel * 1.33 + cross_coord + phase * 1.71) * wind_str * 0.30;
    let flutter = sin(
        wind_time * 5.4 + phase * 2.13 + in.local_pos.x * 6.5 + in.local_pos.z * 6.5,
    ) * wind_str * 0.14 * wind_w;

    let bend_amp = wind_w * wind_w * flex * scale;
    let sway_total = primary_sway + flutter;
    let horiz = vec2<f32>(
        wind_dir.x * sway_total - wind_dir.y * cross_sway,
        wind_dir.y * sway_total + wind_dir.x * cross_sway,
    ) * bend_amp;
    let droop = -0.14 * length(horiz);
    let world = base_world + rotated_pos + vec3<f32>(horiz.x, droop, horiz.y);

    // Gently tilt surface normal with horizontal bend for natural sunlit shimmer across gusts.
    let norm_bend = vec3<f32>(horiz.x, 0.0, horiz.y) * (0.35 / max(scale, 0.25));
    let normal = normalize(rotated_norm + norm_bend);
    return VegWorldSample(world, normal);
}

@vertex
fn vegetation_vs(in: VegVertexIn) -> VegOut {
    let s = veg_world_pos(in);
    return VegOut(
        frame.view_projection * vec4<f32>(s.world, 1.0),
        s.world,
        s.normal,
        in.vert_color,
        in.vert_meta,
        in.inst_color_trans,
        in.uv,
        in.card_kind,
    );
}

@fragment
fn vegetation_fs(in: VegOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    let kind = u32(in.card_kind + 0.5);
    var accent = 0.0;
    if (in.card_kind > 0.5) {
        let mask = eval_veg_card_alpha(in.uv, in.card_kind);
        if (mask.x < 0.45) {
            discard;
        }
        accent = mask.y;
    }

    var n = normalize(in.normal);
    if (!front_facing && kind == 0u) {
        n = -n;
    }

    let inst_luma = dot(in.inst_color_trans.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let wood_tint = vec3<f32>(clamp(0.84 + inst_luma * 0.40, 0.75, 1.15));

    var albedo = max(in.vert_color * in.inst_color_trans.rgb, vec3<f32>(0.0));
    var trans = clamp(in.vert_meta.y * in.inst_color_trans.a, 0.0, 1.0);
    var ao = clamp(in.vert_meta.z, 0.25, 1.0);
    var roughness = mix(0.84, 0.52, trans);
    var is_petal = false;

    if (kind == 0u || in.vert_meta.y <= 0.01) {
        // Procedural fissured bark ridges & knot grain on trunks and limbs.
        let ridge = sin(in.uv.x * 36.0 + sin(in.uv.y * 11.0) * 1.35);
        let fine = sin(in.uv.x * 84.0 - in.uv.y * 18.0) * 0.5 + 0.5;
        let bark_mod = clamp(0.90 + 0.14 * ridge + 0.08 * (fine - 0.5), 0.72, 1.18);
        albedo = max(in.vert_color * wood_tint * bark_mod, vec3<f32>(0.0));
        roughness = clamp(0.88 - 0.06 * ridge, 0.78, 0.95);
        trans = 0.0;
    } else if (kind == 1u) {
        // Multi-blade grass tuft: darker mossy base, bright waxy spine & golden-green tips.
        let blade_mod = mix(0.84, 1.16, accent);
        let tip_warmth = mix(vec3<f32>(0.94, 0.98, 0.92), vec3<f32>(1.10, 1.06, 0.84), accent);
        albedo = max(albedo * blade_mod * tip_warmth, vec3<f32>(0.0));
        roughness = mix(0.62, 0.44, accent);
        trans = trans * mix(0.55, 1.08, accent);
    } else if (kind == 2u) {
        // Leafy sprig card: central woody twig vs veined serrated leaves.
        if (accent < 0.12) {
            albedo = vec3<f32>(0.13, 0.078, 0.044) * wood_tint;
            roughness = 0.86;
            trans = 0.0;
            ao = ao * 0.78;
        } else {
            let leaf_t = clamp((accent - 0.22) / 0.78, 0.0, 1.0);
            let vein_mod = mix(0.80, 1.18, leaf_t);
            let margin_warm = mix(vec3<f32>(0.92, 0.98, 0.95), vec3<f32>(1.08, 1.06, 0.88), leaf_t);
            albedo = max(albedo * vein_mod * margin_warm, vec3<f32>(0.0));
            roughness = mix(0.62, 0.46, leaf_t);
            trans = trans * mix(0.70, 1.10, leaf_t);
        }
    } else if (kind == 3u) {
        // Pinnate fern frond: deeper forest rachis stem vs crisp veined pinnae leaflets.
        if (accent < 0.18) {
            albedo = max(albedo * vec3<f32>(0.68, 0.76, 0.62), vec3<f32>(0.0));
            roughness = 0.72;
            trans = trans * 0.28;
        } else {
            let pinna_t = clamp((accent - 0.24) / 0.76, 0.0, 1.0);
            albedo = max(albedo * mix(0.84, 1.16, pinna_t), vec3<f32>(0.0));
            roughness = mix(0.58, 0.44, pinna_t);
            trans = trans * mix(0.78, 1.12, pinna_t);
        }
    } else if (kind == 4u) {
        // Wildflower card: lush green stems (accent < 0.25), golden stamen disk (0.25..0.72),
        // and rich biome-tinted blossom petals (>= 0.72).
        if (accent < 0.25) {
            let stem_grad = 0.72 + 0.48 * clamp(in.uv.y, 0.0, 1.0);
            albedo = vec3<f32>(0.068, 0.205, 0.048) * stem_grad * clamp(0.85 + inst_luma * 0.22, 0.80, 1.08);
            roughness = 0.66;
            trans = trans * 0.22;
        } else if (accent < 0.72) {
            // Warm golden pollen disk at blossom centre.
            albedo = mix(vec3<f32>(0.84, 0.56, 0.09), in.inst_color_trans.rgb, 0.18) * in.vert_color;
            roughness = 0.64;
            trans = trans * 0.45;
            is_petal = true;
        } else {
            let p_t = clamp((accent - 0.80) / 0.20, 0.0, 1.0);
            albedo = max(in.inst_color_trans.rgb * in.vert_color * mix(0.92, 1.16, p_t), vec3<f32>(0.0));
            roughness = mix(0.58, 0.48, p_t);
            trans = trans * 0.92;
            is_petal = true;
        }
    } else {
        // Card 5: Jagged fallen autumn leaf / organic moss micro-tuft with crisp vein modulation.
        let detail_mod = mix(0.82, 1.16, accent);
        albedo = max(albedo * detail_mod, vec3<f32>(0.0));
        roughness = mix(0.86, 0.72, accent);
    }

    let mat = PbrSurface(
        albedo,
        0.0,
        roughness,
        0.0,
        ao,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    var out = shade_pbr(mat, in.world, n, 0.0, in.clip.xy, vec3<f32>(0.0), vec3<f32>(0.0));

    let mode = u32(frame.render_cfg.w + 0.5);
    let trans_strength = max(veg_params.gust_trans_pad.y, 0.0);
    if (mode == VIEW_LIT && trans > 0.01 && trans_strength > 0.001) {
        let l = frame.light.xyz;
        let v = normalize(frame.eye.xyz - in.world);
        let v_depth = view_depth_of(in.world);
        let sun_face_n = select(-n, n, dot(n, l) >= 0.0);
        let sun_vis = sunlight_csm_quality(
            shadow_map,
            shadow_sampler,
            frame.csm,
            l,
            in.world,
            sun_face_n,
            0.0,
            v_depth,
            frame.quality_cfg.x,
            in.clip.xy,
        );
        // Backlit forward-scattering lobe + gentle wrap transmission through thin sunlit leaves.
        let back_dir = normalize(l + n * 0.35);
        let back_lobe = pow(clamp(dot(v, -back_dir), 0.0, 1.0), 3.0);
        let wrap_lobe = clamp(0.35 - 0.35 * dot(n, l), 0.0, 1.0) * 0.28;
        let leaf_tint = select(
            albedo * vec3<f32>(1.20, 1.32, 0.48) + vec3<f32>(0.025, 0.036, 0.004),
            albedo * vec3<f32>(1.22, 1.18, 1.14) + vec3<f32>(0.020, 0.018, 0.016),
            is_petal,
        );
        let trans_radiance = leaf_tint
            * frame.light_color.rgb
            * (back_lobe * 0.90 + wrap_lobe)
            * trans
            * trans_strength
            * sun_vis
            * ao;
        out = vec4<f32>(out.rgb + fogged(trans_radiance, in.world, 0.0), out.a);
    }

    return out;
}

@vertex
fn vegetation_shadow_vs(in: VegVertexIn) -> VegShadowOut {
    let s = veg_world_pos(in);
    return VegShadowOut(
        pass_view.view_projection * vec4<f32>(s.world, 1.0),
        in.uv,
        in.card_kind,
    );
}

@fragment
fn vegetation_shadow_fs(in: VegShadowOut) {
    if (in.card_kind > 0.5) {
        let mask = eval_veg_card_alpha(in.uv, in.card_kind);
        if (mask.x < 0.45) {
            discard;
        }
    }
}

@vertex
fn vegetation_gbuf_vs(in: VegVertexIn) -> VegGbufOut {
    let s = veg_world_pos(in);
    let trans = clamp(in.vert_meta.y * in.inst_color_trans.a, 0.0, 1.0);
    return VegGbufOut(
        pass_view.view_projection * vec4<f32>(s.world, 1.0),
        s.normal,
        trans,
        in.uv,
        in.card_kind,
    );
}

@fragment
fn vegetation_gbuf_fs(
    in: VegGbufOut,
    @builtin(front_facing) front_facing: bool,
) -> GbufTarget {
    if (in.card_kind > 0.5) {
        let mask = eval_veg_card_alpha(in.uv, in.card_kind);
        if (mask.x < 0.45) {
            discard;
        }
    }
    var n = normalize(in.normal);
    if (!front_facing && in.card_kind <= 0.5) {
        n = -n;
    }
    let roughness = mix(0.84, 0.52, clamp(in.trans, 0.0, 1.0));
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, roughness),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}
