// Multi-species instanced biome vegetation with shared wind displacement and backlit leaf transmission.
// Concatenated after `csm.wgsl`, `tonemap.wgsl`, `lights.wgsl`, `lamps.wgsl`, `probes.wgsl`,
// `viewport.wgsl`, `sky.wgsl`, and `terrain.wgsl`.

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
}

struct VegGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) trans: f32,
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
    );
}

@fragment
fn vegetation_fs(in: VegOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    var n = normalize(in.normal);
    if (!front_facing) {
        n = -n;
    }

    // Opaque wood/stems encode `vert_meta.y <= 0.01`, preserving authored bark/stem hue with
    // subtle per-instance brightness variation while leaves/petals take full biome colour tinting.
    let is_wood = step(in.vert_meta.y, 0.01);
    let inst_luma = dot(in.inst_color_trans.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let wood_tint = vec3<f32>(clamp(0.84 + inst_luma * 0.40, 0.75, 1.15));
    let albedo = max(in.vert_color * mix(in.inst_color_trans.rgb, wood_tint, is_wood), vec3<f32>(0.0));

    let trans = clamp(in.vert_meta.y * in.inst_color_trans.a, 0.0, 1.0);
    let ao = clamp(in.vert_meta.z, 0.25, 1.0);
    let roughness = mix(0.84, 0.52, trans);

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
        let wrap_lobe = clamp(0.35 - 0.35 * dot(n, l), 0.0, 1.0) * 0.25;
        let leaf_tint = albedo * vec3<f32>(1.18, 1.28, 0.52) + vec3<f32>(0.025, 0.035, 0.004);
        let trans_radiance = leaf_tint
            * frame.light_color.rgb
            * (back_lobe * 0.85 + wrap_lobe)
            * trans
            * trans_strength
            * sun_vis
            * ao;
        out = vec4<f32>(out.rgb + fogged(trans_radiance, in.world, 0.0), out.a);
    }

    return out;
}

@vertex
fn vegetation_shadow_vs(in: VegVertexIn) -> @builtin(position) vec4<f32> {
    let s = veg_world_pos(in);
    return pass_view.view_projection * vec4<f32>(s.world, 1.0);
}

@vertex
fn vegetation_gbuf_vs(in: VegVertexIn) -> VegGbufOut {
    let s = veg_world_pos(in);
    let trans = clamp(in.vert_meta.y * in.inst_color_trans.a, 0.0, 1.0);
    return VegGbufOut(
        pass_view.view_projection * vec4<f32>(s.world, 1.0),
        s.normal,
        trans,
    );
}

@fragment
fn vegetation_gbuf_fs(
    in: VegGbufOut,
    @builtin(front_facing) front_facing: bool,
) -> GbufTarget {
    var n = normalize(in.normal);
    if (!front_facing) {
        n = -n;
    }
    let roughness = mix(0.84, 0.52, clamp(in.trans, 0.0, 1.0));
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, roughness),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}
