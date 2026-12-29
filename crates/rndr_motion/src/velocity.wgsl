// Per-object and per-bone screen-space motion vector pass for Halton TAA.
//
// Writes screen-space UV displacement (`curr_uv - prev_uv`) into an `Rg16Float`
// velocity buffer aligned 1:1 with the jittered 1x depth prepass.

struct VelocityFrame {
    curr_jittered_vp: mat4x4<f32>,
    curr_unjittered_vp: mat4x4<f32>,
    prev_unjittered_vp: mat4x4<f32>,
    eye: vec4<f32>,
}

@group(0) @binding(0) var<uniform> vel_frame: VelocityFrame;

// Skinned model bone matrices: current frame (@group(1)) and previous frame (@group(2)).
@group(1) @binding(0) var<storage, read> curr_pose: array<mat4x4<f32>>;
@group(2) @binding(0) var<storage, read> prev_pose: array<mat4x4<f32>>;

// Optional PBR material bind group (@group(3)) for alpha-tested (`alphaMode: MASK`) skin pieces.
struct VelSkinMaterial {
    base_color: vec4<f32>,
    emissive_unlit: vec4<f32>,
    pbr: vec4<f32>,
    flags: vec4<f32>,
    uv_a: array<vec4<f32>, 5>,
    uv_b: array<vec4<f32>, 5>,
    stuff: vec4<f32>,
    ext_clearcoat_aniso: vec4<f32>,
    ext_sheen: vec4<f32>,
    ext_subsurface: vec4<f32>,
}

@group(3) @binding(0) var vel_skin_base_tex: texture_2d<f32>;
@group(3) @binding(5) var vel_skin_sampler: sampler;
@group(3) @binding(6) var<uniform> vel_skin_mat: VelSkinMaterial;

const SHEET: u32 = 1u;
const TOP: u32 = 2u;
const BOTTOM: u32 = 3u;
const SIDE: u32 = 4u;
const AROUND: u32 = 128u;
const DOWN: u32 = 64u;
const PI: f32 = 3.14159265;

fn corner(i: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );
    return corners[i];
}

fn around(step: u32) -> vec2<f32> {
    let angle = f32(step % AROUND) / f32(AROUND) * 2.0 * PI - PI;
    return vec2<f32>(sin(angle), cos(angle));
}

fn spot_at(part: u32, i: u32) -> vec3<f32> {
    if (part <= SHEET) {
        let uv = corner(i);
        return vec3<f32>(uv.x - 0.5, 0.5 - uv.y, select(0.5, 0.0, part == SHEET));
    }
    if (part == TOP || part == BOTTOM) {
        let side = select(-1.0, 1.0, part == TOP);
        let rim = around(i / 3u + i % 3u) * select(0.5, 0.0, i % 3u == 0u);
        return vec3<f32>(rim.x, 0.5 * side, rim.y);
    }
    let square = i / 6u;
    let c = vec2<u32>(corner(i % 6u));
    let column = square % AROUND + c.x;
    let out = around(column);
    if (part == SIDE) {
        return vec3<f32>(out.x * 0.5, 0.5 - f32(c.y), out.y * 0.5);
    }
    let row = square / AROUND + c.y;
    let v = f32(row) / f32(DOWN);
    let n = vec3<f32>(out.x * sin(v * PI), cos(v * PI), out.y * sin(v * PI));
    return n * 0.5;
}

struct VelocityOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) curr_clip: vec4<f32>,
    @location(1) prev_clip: vec4<f32>,
}

fn clip_to_uv(clip: vec4<f32>) -> vec2<f32> {
    let inv_w = 1.0 / select(clip.w, 1e-6, abs(clip.w) < 1e-6);
    let ndc = clip.xy * inv_w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

@fragment
fn velocity_fs(in: VelocityOut) -> @location(0) vec2<f32> {
    if (in.curr_clip.w <= 1e-4 || in.prev_clip.w <= 1e-4) {
        // Out-of-bounds velocity forces TAA history rejection without colliding with the sentinel.
        return vec2<f32>(2.0, 2.0);
    }
    return clip_to_uv(in.curr_clip) - clip_to_uv(in.prev_clip);
}

struct VelFaceIn {
    @location(0) curr_m0: vec4<f32>,
    @location(1) curr_m1: vec4<f32>,
    @location(2) curr_m2: vec4<f32>,
    @location(3) curr_m3: vec4<f32>,
    @location(4) prev_m0: vec4<f32>,
    @location(5) prev_m1: vec4<f32>,
    @location(6) prev_m2: vec4<f32>,
    @location(7) prev_m3: vec4<f32>,
    @location(8) part_info: vec4<f32>,
}

@vertex
fn face_velocity_vs(@builtin(vertex_index) i: u32, in: VelFaceIn) -> VelocityOut {
    let local = spot_at(u32(in.part_info.x), i);
    let curr_world = mat4x4<f32>(in.curr_m0, in.curr_m1, in.curr_m2, in.curr_m3) * vec4<f32>(local, 1.0);
    let prev_world = mat4x4<f32>(in.prev_m0, in.prev_m1, in.prev_m2, in.prev_m3) * vec4<f32>(local, 1.0);
    return VelocityOut(
        vel_frame.curr_jittered_vp * curr_world,
        vel_frame.curr_unjittered_vp * curr_world,
        vel_frame.prev_unjittered_vp * prev_world,
    );
}

struct VelMadeIn {
    @location(9) at: vec3<f32>,
}

@vertex
fn made_velocity_vs(corner_in: VelMadeIn, in: VelFaceIn) -> VelocityOut {
    let curr_world = mat4x4<f32>(in.curr_m0, in.curr_m1, in.curr_m2, in.curr_m3) * vec4<f32>(corner_in.at, 1.0);
    let prev_world = mat4x4<f32>(in.prev_m0, in.prev_m1, in.prev_m2, in.prev_m3) * vec4<f32>(corner_in.at, 1.0);
    return VelocityOut(
        vel_frame.curr_jittered_vp * curr_world,
        vel_frame.curr_unjittered_vp * curr_world,
        vel_frame.prev_unjittered_vp * prev_world,
    );
}

struct VelSkinIn {
    @location(0) at: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tint: vec4<f32>,
    @location(4) binds: vec4<u32>,
    @location(5) shares: vec4<f32>,
    @location(9) uv1: vec2<f32>,
}

fn blend_curr(binds: vec4<u32>, shares: vec4<f32>) -> mat4x4<f32> {
    return curr_pose[binds.x] * shares.x
        + curr_pose[binds.y] * shares.y
        + curr_pose[binds.z] * shares.z
        + curr_pose[binds.w] * shares.w;
}

fn blend_prev(binds: vec4<u32>, shares: vec4<f32>) -> mat4x4<f32> {
    return prev_pose[binds.x] * shares.x
        + prev_pose[binds.y] * shares.y
        + prev_pose[binds.z] * shares.z
        + prev_pose[binds.w] * shares.w;
}

@vertex
fn skin_velocity_vs(in: VelSkinIn) -> VelocityOut {
    let curr_world = blend_curr(in.binds, in.shares) * vec4<f32>(in.at, 1.0);
    let prev_world = blend_prev(in.binds, in.shares) * vec4<f32>(in.at, 1.0);
    return VelocityOut(
        vel_frame.curr_jittered_vp * curr_world,
        vel_frame.curr_unjittered_vp * curr_world,
        vel_frame.prev_unjittered_vp * prev_world,
    );
}

struct SkinCutoutVelOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) curr_clip: vec4<f32>,
    @location(1) prev_clip: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) color: vec4<f32>,
}

@vertex
fn skin_cutout_velocity_vs(in: VelSkinIn) -> SkinCutoutVelOut {
    let curr_world = blend_curr(in.binds, in.shares) * vec4<f32>(in.at, 1.0);
    let prev_world = blend_prev(in.binds, in.shares) * vec4<f32>(in.at, 1.0);
    return SkinCutoutVelOut(
        vel_frame.curr_jittered_vp * curr_world,
        vel_frame.curr_unjittered_vp * curr_world,
        vel_frame.prev_unjittered_vp * prev_world,
        in.uv,
        in.uv1,
        in.tint,
    );
}

fn vel_map_skin_uv(uv0: vec2<f32>, uv1: vec2<f32>) -> vec2<f32> {
    let a = vel_skin_mat.uv_a[0];
    let b = vel_skin_mat.uv_b[0];
    let raw = select(uv0, uv1, b.z > 0.5);
    let scaled = raw * a.zw;
    let turned = vec2<f32>(b.x * scaled.x - b.y * scaled.y, b.y * scaled.x + b.x * scaled.y);
    return turned + a.xy;
}

@fragment
fn skin_cutout_velocity_fs(in: SkinCutoutVelOut) -> @location(0) vec2<f32> {
    let base_uv = vel_map_skin_uv(in.uv, in.uv1);
    var base = vec4<f32>(1.0);
    if (vel_skin_mat.uv_b[0].w >= 0.5) {
        base = textureSample(vel_skin_base_tex, vel_skin_sampler, base_uv);
    }
    let texel = base * vel_skin_mat.base_color * in.color;
    if (texel.a < vel_skin_mat.flags.x) {
        discard;
    }
    if (in.curr_clip.w <= 1e-4 || in.prev_clip.w <= 1e-4) {
        return vec2<f32>(2.0, 2.0);
    }
    return clip_to_uv(in.curr_clip) - clip_to_uv(in.prev_clip);
}

struct VelTerrainIn {
    @location(0) position: vec3<f32>,
}

@vertex
fn terrain_velocity_vs(in: VelTerrainIn) -> VelocityOut {
    let world = vec4<f32>(in.position, 1.0);
    return VelocityOut(
        vel_frame.curr_jittered_vp * world,
        vel_frame.curr_unjittered_vp * world,
        vel_frame.prev_unjittered_vp * world,
    );
}

@vertex
fn ground_velocity_vs(@builtin(vertex_index) i: u32) -> VelocityOut {
    let at = (corner(i) - 0.5) * 240.0 + vel_frame.eye.xz;
    let world = vec4<f32>(at.x, 0.0, at.y, 1.0);
    return VelocityOut(
        vel_frame.curr_jittered_vp * world,
        vel_frame.curr_unjittered_vp * world,
        vel_frame.prev_unjittered_vp * world,
    );
}
