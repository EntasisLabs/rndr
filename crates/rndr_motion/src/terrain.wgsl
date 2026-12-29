// Procedural/sculpted heightfield terrain and wind-animated instanced foliage.
// Concatenated after `csm.wgsl`, `tonemap.wgsl`, `viewport.wgsl`, and `sky.wgsl`.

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
    // Subtle multi-scale surface breakup so splatted terrain feels natural up close.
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
    );
}

@fragment
fn terrain_gbuf_fs(in: TerrainGbufOut) -> GbufTarget {
    let n = normalize(in.normal);
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, clamp(in.roughness, 0.04, 1.0)),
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
