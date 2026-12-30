// Procedural/sculpted heightfield terrain, production PBR terrain material blending,
// and wind-animated instanced foliage.
// Concatenated after `csm.wgsl`, `tonemap.wgsl`, `viewport.wgsl`, and `sky.wgsl`.

struct TerrainMaterialUniform {
    // x: enabled (0.0 legacy / 1.0 PBR), y: terrain_size, z: blend_sharpness, w: triplanar_sharpness
    params0: vec4<f32>,
    // x: cliff_slope_start, y: cliff_slope_end, z: reserved, w: reserved
    params1: vec4<f32>,
    tile_scales: vec4<f32>,
    normal_strengths: vec4<f32>,
    roughness_scales: vec4<f32>,
    height_biases: vec4<f32>,
    tints: array<vec4<f32>, 4>,
}

// Group 1 bindings 1..=6 belong to terrain pipelines (`foliage_params` stays at @binding(0)).
@group(1) @binding(1) var<uniform> terrain_mat: TerrainMaterialUniform;
@group(1) @binding(2) var terrain_albedo_rough: texture_2d_array<f32>;
@group(1) @binding(3) var terrain_normal_height: texture_2d_array<f32>;
@group(1) @binding(4) var terrain_splat_tex: texture_2d<f32>;
@group(1) @binding(5) var terrain_mat_sampler: sampler;
@group(1) @binding(6) var terrain_splat_sampler: sampler;

struct TerrainVertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) roughness: f32,
}

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) roughness: f32,
}

struct TerrainGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) roughness: f32,
    @location(2) world: vec3<f32>,
}

struct TerrainLayerSample {
    albedo: vec3<f32>,
    roughness: f32,
    normal_ts: vec3<f32>,
    ao: f32,
    height: f32,
}

struct TerrainTriplanarSample {
    albedo: vec3<f32>,
    roughness: f32,
    world_normal: vec3<f32>,
    ao: f32,
}

struct TerrainPbrResult {
    albedo: vec3<f32>,
    roughness: f32,
    world_normal: vec3<f32>,
    ao: f32,
}

fn terrain_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

fn terrain_height_blend(splat: vec4<f32>, heights: vec4<f32>, sharpness: f32) -> vec4<f32> {
    let w_raw = max(splat, vec4<f32>(0.0));
    let w_sum = w_raw.x + w_raw.y + w_raw.z + w_raw.w;
    if w_sum <= 1e-6 {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    let w = w_raw / w_sum;
    let s = clamp(sharpness, 0.01, 1.0);
    let gate = clamp(w * 6.0, vec4<f32>(0.0), vec4<f32>(1.0));
    let h = clamp(heights, vec4<f32>(0.0), vec4<f32>(1.0));
    let score = w + h * gate;
    let max_score = max(max(score.x, score.y), max(score.z, score.w));
    let floor_v = max_score - s;
    let present = clamp(w * 100.0, vec4<f32>(0.0), vec4<f32>(1.0));
    let b = max(score - vec4<f32>(floor_v), vec4<f32>(0.0)) * present;
    let b_sum = b.x + b.y + b.z + b.w;
    if b_sum <= 1e-6 {
        return w;
    }
    return b / b_sum;
}

fn decode_terrain_normal_ts(nh_rg: vec2<f32>, strength: f32) -> vec3<f32> {
    let nxy = (nh_rg * 2.0 - vec2<f32>(1.0)) * clamp(strength, 0.0, 2.0);
    let nz = sqrt(max(1.0 - dot(nxy, nxy), 0.04));
    return normalize(vec3<f32>(nxy, nz));
}

fn sample_layer_planar(layer: i32, uv: vec2<f32>) -> TerrainLayerSample {
    let idx = clamp(layer, 0, 3);
    let ar = textureSample(terrain_albedo_rough, terrain_mat_sampler, uv, idx);
    let nh = textureSample(terrain_normal_height, terrain_mat_sampler, uv, idx);
    let albedo = terrain_srgb_to_linear(ar.rgb) * terrain_mat.tints[idx].rgb;
    let roughness = clamp(ar.a * terrain_mat.roughness_scales[idx], 0.04, 1.0);
    let normal_ts = decode_terrain_normal_ts(nh.rg, terrain_mat.normal_strengths[idx]);
    let ao = clamp(nh.b, 0.25, 1.0);
    let height = clamp(nh.a + terrain_mat.height_biases[idx], 0.0, 1.0);
    return TerrainLayerSample(albedo, roughness, normal_ts, ao, height);
}

fn sample_cliff_triplanar(
    world_pos: vec3<f32>,
    world_n: vec3<f32>,
    scale: f32,
    sharpness: f32,
) -> TerrainTriplanarSample {
    let p = clamp(sharpness, 1.0, 12.0);
    let w_pow = pow(abs(world_n), vec3<f32>(p));
    let w_sum = max(w_pow.x + w_pow.y + w_pow.z, 1e-5);
    let w = w_pow / w_sum;

    // Horizontal strata run along V -> world Y on both X- and Z-facing cliff walls.
    let uv_x = vec2<f32>(world_pos.z, world_pos.y) * scale;
    let uv_y = vec2<f32>(world_pos.x, -world_pos.z) * scale;
    let uv_z = vec2<f32>(world_pos.x, world_pos.y) * scale;

    let ar_x = textureSample(terrain_albedo_rough, terrain_mat_sampler, uv_x, 3);
    let ar_y = textureSample(terrain_albedo_rough, terrain_mat_sampler, uv_y, 3);
    let ar_z = textureSample(terrain_albedo_rough, terrain_mat_sampler, uv_z, 3);

    let nh_x = textureSample(terrain_normal_height, terrain_mat_sampler, uv_x, 3);
    let nh_y = textureSample(terrain_normal_height, terrain_mat_sampler, uv_y, 3);
    let nh_z = textureSample(terrain_normal_height, terrain_mat_sampler, uv_z, 3);

    let tint = terrain_mat.tints[3].rgb;
    let albedo = (terrain_srgb_to_linear(ar_x.rgb) * w.x
        + terrain_srgb_to_linear(ar_y.rgb) * w.y
        + terrain_srgb_to_linear(ar_z.rgb) * w.z)
        * tint;
    let rough_raw = ar_x.a * w.x + ar_y.a * w.y + ar_z.a * w.z;
    let roughness = clamp(rough_raw * terrain_mat.roughness_scales.w, 0.04, 1.0);
    let ao = clamp(nh_x.b * w.x + nh_y.b * w.y + nh_z.b * w.z, 0.25, 1.0);

    // UDN triplanar world-space normal perturbation preserving horizontal ledge lighting.
    let n_str = terrain_mat.normal_strengths.w;
    let tn_x = decode_terrain_normal_ts(nh_x.rg, n_str);
    let tn_y = decode_terrain_normal_ts(nh_y.rg, n_str);
    let tn_z = decode_terrain_normal_ts(nh_z.rg, n_str);

    let n_x = vec3<f32>(world_n.x, tn_x.y + world_n.y, tn_x.x + world_n.z);
    let n_y = vec3<f32>(tn_y.x + world_n.x, world_n.y, -tn_y.y + world_n.z);
    let n_z = vec3<f32>(tn_z.x + world_n.x, tn_z.y + world_n.y, world_n.z);
    let world_normal = normalize(n_x * w.x + n_y * w.y + n_z * w.z);

    return TerrainTriplanarSample(albedo, roughness, world_normal, ao);
}

fn evaluate_terrain_pbr(world_pos: vec3<f32>, geom_n: vec3<f32>) -> TerrainPbrResult {
    let inv_size = 1.0 / max(terrain_mat.params0.y, 1e-3);
    let splat_uv = clamp(
        world_pos.xz * inv_size + vec2<f32>(0.5),
        vec2<f32>(0.0),
        vec2<f32>(1.0),
    );
    let splat = textureSample(terrain_splat_tex, terrain_splat_sampler, splat_uv);

    // Right-handed terrain TBN: +U aligns with +X tangent, +V aligns with -Z bitangent = cross(n, t).
    let base_uv = vec2<f32>(world_pos.x, -world_pos.z);
    let s0 = sample_layer_planar(0, base_uv * terrain_mat.tile_scales.x);
    let s1 = sample_layer_planar(1, base_uv * terrain_mat.tile_scales.y);
    let s2 = sample_layer_planar(2, base_uv * terrain_mat.tile_scales.z);
    let s3 = sample_layer_planar(3, base_uv * terrain_mat.tile_scales.w);

    // Always sample triplanar cliff in uniform control flow to satisfy WGSL derivative rules.
    let cliff = sample_cliff_triplanar(
        world_pos,
        geom_n,
        terrain_mat.tile_scales.w,
        terrain_mat.params0.w,
    );

    let heights = vec4<f32>(s0.height, s1.height, s2.height, s3.height);
    let bw = terrain_height_blend(splat, heights, terrain_mat.params0.z);

    let planar_albedo = s0.albedo * bw.x + s1.albedo * bw.y + s2.albedo * bw.z + s3.albedo * bw.w;
    let planar_rough =
        s0.roughness * bw.x + s1.roughness * bw.y + s2.roughness * bw.z + s3.roughness * bw.w;
    let planar_ao = s0.ao * bw.x + s1.ao * bw.y + s2.ao * bw.z + s3.ao * bw.w;

    let ref_t = select(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
        abs(geom_n.x) > 0.98,
    );
    let t = normalize(ref_t - geom_n * dot(geom_n, ref_t));
    let b = cross(geom_n, t);
    let blended_ts = normalize(
        s0.normal_ts * bw.x
            + s1.normal_ts * bw.y
            + s2.normal_ts * bw.z
            + s3.normal_ts * bw.w,
    );
    let planar_n = normalize(t * blended_ts.x + b * blended_ts.y + geom_n * blended_ts.z);

    // Automatic steep-slope triplanar cliff override (plus painted cliff rock on moderate slopes).
    let slope = clamp(1.0 - geom_n.y, 0.0, 1.0);
    let cliff_start = terrain_mat.params1.x;
    let cliff_end = max(terrain_mat.params1.y, cliff_start + 1e-4);
    let slope_cliff = smoothstep(cliff_start, cliff_end, slope);
    let cliff_blend = clamp(max(slope_cliff, bw.w * smoothstep(0.10, 0.30, slope)), 0.0, 1.0);

    let blended_albedo = mix(planar_albedo, cliff.albedo, cliff_blend);
    let blended_rough = clamp(mix(planar_rough, cliff.roughness, cliff_blend), 0.04, 1.0);
    let blended_ao = clamp(mix(planar_ao, cliff.ao, cliff_blend), 0.25, 1.0);
    let world_normal = normalize(mix(planar_n, cliff.world_normal, cliff_blend));

    // Multi-scale world-space macro breakup eliminates visible tile repetition across vistas.
    let macro_var = (noise(world_pos.xz * 0.08 + vec2<f32>(3.1, 7.4)) - 0.5) * 0.14
        + (noise(world_pos.xz * 0.27 + vec2<f32>(19.3, -8.2)) - 0.5) * 0.08;
    let final_albedo = max(blended_albedo * (1.0 + macro_var), vec3<f32>(0.0));

    return TerrainPbrResult(final_albedo, blended_rough, world_normal, blended_ao);
}

@vertex
fn terrain_vs(in: TerrainVertexIn) -> TerrainOut {
    let world = vec4<f32>(in.position, 1.0);
    return TerrainOut(
        frame.view_projection * world,
        in.position,
        in.normal,
        in.color,
        in.roughness,
    );
}

@fragment
fn terrain_fs(in: TerrainOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    if terrain_mat.params0.x < 0.5 {
        // Legacy vertex-color path (100% preserved when `Terrain::materials` is `None`).
        let detail = (noise(in.world.xz * 0.45) - 0.5) * 0.10
            + (noise(in.world.xz * 2.3 + vec2<f32>(11.7, 5.3)) - 0.5) * 0.06;
        let albedo = max(in.color * (1.0 + detail), vec3<f32>(0.0));
        let mat = PbrSurface(
            albedo,
            0.0,
            clamp(in.roughness, 0.04, 1.0),
            0.0,
            1.0,
            vec3<f32>(0.0),
            1.0,
            0.0,
            false,
            STUFF_PLAIN,
            vec3<f32>(0.0, 1.0, 0.0),
            n,
        );
        return shade_pbr(mat, in.world, n, 0.0, in.clip.xy, vec3<f32>(0.0), vec3<f32>(0.0));
    }

    let pbr = evaluate_terrain_pbr(in.world, n);
    let mat = PbrSurface(
        pbr.albedo,
        0.0,
        pbr.roughness,
        0.0,
        pbr.ao,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(
        mat,
        in.world,
        pbr.world_normal,
        0.0,
        in.clip.xy,
        vec3<f32>(0.0),
        vec3<f32>(0.0),
    );
}

@vertex
fn terrain_depth_vs(in: TerrainVertexIn) -> @builtin(position) vec4<f32> {
    return pass_view.view_projection * vec4<f32>(in.position, 1.0);
}

@vertex
fn terrain_gbuf_vs(in: TerrainVertexIn) -> TerrainGbufOut {
    return TerrainGbufOut(
        pass_view.view_projection * vec4<f32>(in.position, 1.0),
        in.normal,
        in.roughness,
        in.position,
    );
}

@fragment
fn terrain_gbuf_fs(in: TerrainGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    if terrain_mat.params0.x < 0.5 {
        return GbufTarget(
            vec4<f32>(n * 0.5 + 0.5, clamp(in.roughness, 0.04, 1.0)),
            vec4<f32>(0.04, 0.04, 0.04, 0.0),
        );
    }

    let pbr = evaluate_terrain_pbr(in.world, n);
    return GbufTarget(
        vec4<f32>(pbr.world_normal * 0.5 + 0.5, clamp(pbr.roughness, 0.04, 1.0)),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}

// Group 1 uniform for wind-animated instanced foliage (Group 0 stays identical to viewport.wgsl).
struct FoliageUniform {
    // x: wind_time, y: wind_strength, z: wind_dir.x, w: wind_dir.z
    wind: vec4<f32>,
}

@group(1) @binding(0) var<uniform> foliage_params: FoliageUniform;

struct FoliageInstanceIn {
    @location(0) position_scale: vec4<f32>,
    @location(1) normal_yaw: vec4<f32>,
    @location(2) color_base: vec4<f32>,
    @location(3) color_tip: vec4<f32>,
}

struct FoliageOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color_base: vec3<f32>,
    @location(3) color_tip: vec3<f32>,
    @location(4) tip_t: f32,
}

struct FoliageSample {
    world: vec3<f32>,
    normal: vec3<f32>,
    tip_t: f32,
}

// Returns `(across_offset, height_t)` for a 3-segment tapered grass blade (15 vertices per blade).
fn foliage_blade_shape(local_vertex: u32) -> vec2<f32> {
    var pts = array<vec2<f32>, 15>(
        // Segment 0: base quad (t = 0.0 -> 0.36)
        vec2<f32>(-0.14, 0.00),
        vec2<f32>( 0.14, 0.00),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>(-0.14, 0.00),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>(-0.105, 0.36),
        // Segment 1: middle quad (t = 0.36 -> 0.72)
        vec2<f32>(-0.105, 0.36),
        vec2<f32>( 0.105, 0.36),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>(-0.105, 0.36),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>(-0.055, 0.72),
        // Segment 2: tapered tip triangle (t = 0.72 -> 1.00)
        vec2<f32>(-0.055, 0.72),
        vec2<f32>( 0.055, 0.72),
        vec2<f32>( 0.00, 1.00),
    );
    return pts[min(local_vertex, 14u)];
}

// Computes world position, upward-blended normal, and height fraction for a 2-blade crossed tuft (30 vertices).
fn foliage_sample_vertex(vertex_index: u32, in: FoliageInstanceIn) -> FoliageSample {
    let blade_idx = vertex_index / 15u;
    let local_idx = vertex_index % 15u;
    let shape = foliage_blade_shape(local_idx);

    let terrain_n = normalize(in.normal_yaw.xyz);
    // Grass grows mostly upright while subtly following local slope.
    let up = normalize(mix(terrain_n, vec3<f32>(0.0, 1.0, 0.0), 0.65));
    let ref_axis = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(up.x) > 0.9);
    let base_t = normalize(cross(up, ref_axis));
    let base_b = cross(up, base_t);

    let angle = in.normal_yaw.w + f32(blade_idx) * 1.5707963;
    let ca = cos(angle);
    let sa = sin(angle);
    let across_dir = base_t * ca + base_b * sa;
    let bend_dir = -base_t * sa + base_b * ca;

    let base_world = in.position_scale.xyz;
    let scale = max(in.position_scale.w, 0.01);
    let tip_t = shape.y;
    let bend = 0.26 * tip_t * tip_t * scale;

    let wind_time = foliage_params.wind.x;
    let wind_strength = foliage_params.wind.y;
    let wind_dir = foliage_params.wind.zw;
    let wind_wave = sin(wind_time * 2.2 + base_world.x * 0.7 + base_world.z * 0.5)
        * wind_strength
        * tip_t
        * tip_t;
    let wind_cross = cos(wind_time * 1.7 + base_world.x * 0.4 - base_world.z * 0.6)
        * wind_strength
        * 0.30
        * tip_t
        * tip_t;
    let wind_offset = vec3<f32>(
        wind_dir.x * wind_wave - wind_dir.y * wind_cross,
        -0.12 * abs(wind_wave) * scale,
        wind_dir.y * wind_wave + wind_dir.x * wind_cross,
    );

    let world = base_world
        + across_dir * (shape.x * scale)
        + up * (tip_t * scale)
        + bend_dir * bend
        + wind_offset;
    let normal = normalize(mix(terrain_n, normalize(up + bend_dir * 0.35), tip_t));
    return FoliageSample(world, normal, tip_t);
}

@vertex
fn foliage_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> FoliageOut {
    let s = foliage_sample_vertex(v_idx, in);
    return FoliageOut(
        frame.view_projection * vec4<f32>(s.world, 1.0),
        s.world,
        s.normal,
        in.color_base.rgb,
        in.color_tip.rgb,
        s.tip_t,
    );
}

@fragment
fn foliage_fs(in: FoliageOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let albedo = mix(in.color_base, in.color_tip, clamp(in.tip_t, 0.0, 1.0));
    let blade_ao = mix(0.65, 1.0, clamp(in.tip_t, 0.0, 1.0));
    let mat = PbrSurface(
        albedo,
        0.0,
        0.72,
        0.0,
        blade_ao,
        vec3<f32>(0.0),
        1.0,
        0.0,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(mat, in.world, n, 0.0, in.clip.xy, vec3<f32>(0.0), vec3<f32>(0.0));
}

@vertex
fn foliage_depth_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> @builtin(position) vec4<f32> {
    let s = foliage_sample_vertex(v_idx, in);
    return pass_view.view_projection * vec4<f32>(s.world, 1.0);
}

struct FoliageGbufOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
}

@vertex
fn foliage_gbuf_vs(@builtin(vertex_index) v_idx: u32, in: FoliageInstanceIn) -> FoliageGbufOut {
    let s = foliage_sample_vertex(v_idx, in);
    return FoliageGbufOut(
        pass_view.view_projection * vec4<f32>(s.world, 1.0),
        s.normal,
    );
}

@fragment
fn foliage_gbuf_fs(in: FoliageGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, 0.72),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}
