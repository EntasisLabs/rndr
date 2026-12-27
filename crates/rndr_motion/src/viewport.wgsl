struct Frame {
    view_projection: mat4x4<f32>,
    // w: 1 when the floor has lines.
    eye: vec4<f32>,
    // xyz toward the light, w ambient.
    light: vec4<f32>,
    // rgb linear, premultiplied by intensity. w: 1 when canvas texels are
    // sRGB-encoded and the sampler did not decode them.
    light_color: vec4<f32>,
    // World to the shadow map.
    shadow_projection: mat4x4<f32>,
    // x: 1 when there are shadows. y: between samples, in map uv.
    // z: a texel's size in the world. w: turns tilt into slope across the map.
    shadow: vec4<f32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(0) var canvas: texture_2d<f32>;
@group(1) @binding(1) var canvas_sampler: sampler;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

// The share of the light that reaches a point on a surface facing `n`. `dip` is
// how far a round surface's triangles sink below it, and 0 for a flat one.
// `near` is the least depth in the map its shape can have.
fn sunlight(world: vec3<f32>, n: vec3<f32>, dip: f32, near: f32) -> f32 {
    if (frame.shadow.x < 0.5) {
        return 1.0;
    }
    let facing = dot(n, frame.light.xyz);
    // A round surface darkens little by little, so any cut would show.
    if (facing < select(0.01, 1e-4, dip > 0.0)) {
        // Light doesn't reach this side at all, or as good as.
        return 0.0;
    }
    // Lift the point off the texel it is in, which may hold its own surface.
    let lifted = world + n * (frame.shadow.z * 1.5 * sqrt(max(1.0 - facing * facing, 0.0)) + 0.0005 + dip);
    let at = frame.shadow_projection * vec4(lifted, 1.0);
    if (max(abs(at.x), abs(at.y)) >= 1.0) {
        return 1.0;
    }
    let uv = vec2(at.x, -at.y) * 0.5 + 0.5;
    // A tilted surface gets nearer the light from sample to sample. Follow it,
    // or it would shade itself.
    let tilt = (frame.shadow_projection * vec4(n, 0.0)).xyz;
    let slope = vec2(-tilt.x, tilt.y) * (2.0 * frame.shadow.w / min(tilt.z, -1e-6));
    var lit = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let weight = f32((3 - abs(x)) * (3 - abs(y)));
            let offset = vec2(f32(x), f32(y)) * frame.shadow.y;
            var depth = at.z + dot(slope, offset);
            if (dip > 0.0) {
                // It bends away from its tilt. Going all the way along that
                // would run into what is behind, or pass over what shades it.
                depth = max(min(depth, at.z), min(near, at.z));
            }
            // Past the last caster, everything is as far as the map goes.
            lit += weight * textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset, saturate(depth));
        }
    }
    return lit / 81.0;
}

struct FaceIn {
    // To the world, from face space (x right, y up, z out) for a square and
    // from the shape's own for the rest.
    @location(0) m0: vec4<f32>,
    @location(1) m1: vec4<f32>,
    @location(2) m2: vec4<f32>,
    @location(3) m3: vec4<f32>,
    // w: which part it is.
    @location(4) normal: vec4<f32>,
    @location(5) color: vec4<f32>,
}
struct FaceOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) normal: vec3<f32>,
    // w: 0 when flat, -1 when flat and seen from both sides. When round, how
    // far its triangles sink below the real surface, in the world.
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) bent: vec3<f32>,
    // Least depth in the shadow map, when round.
    @location(5) @interpolate(flat) near: f32,
}

// Parts of shapes. `Part` in viewport.rs has the same numbers.
const SHEET = 1u;
const TOP = 2u;
const BOTTOM = 3u;
const SIDE = 4u;
const BALL = 5u;
// Steps around a round part, and from pole to pole.
const AROUND = 128u;
const DOWN = 64u;
const PI = 3.14159265;

fn corner(i: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 1.0), vec2(1.0, 1.0), vec2(1.0, 0.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(0.0, 0.0),
    );
    return corners[i];
}

struct Spot { at: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> }

// A vertex of a part. `Shape::uv` in scene.rs has to agree on `uv`.
fn spot(part: u32, i: u32) -> Spot {
    if (part <= SHEET) {
        let uv = corner(i);
        return Spot(vec3(uv.x - 0.5, 0.5 - uv.y, select(0.5, 0.0, part == SHEET)), vec3(0.0), uv);
    }
    if (part == TOP || part == BOTTOM) {
        let side = select(-1.0, 1.0, part == TOP);
        let rim = around(i / 3u + i % 3u) * select(0.5, 0.0, i % 3u == 0u);
        return Spot(vec3(rim.x, 0.5 * side, rim.y), vec3(0.0, side, 0.0), vec2(0.5 + rim.x, 0.5 + rim.y * side));
    }
    let square = i / 6u;
    let c = vec2<u32>(corner(i % 6u));
    let column = square % AROUND + c.x;
    let out = around(column);
    let u = f32(column) / f32(AROUND);
    if (part == SIDE) {
        return Spot(vec3(out.x * 0.5, 0.5 - f32(c.y), out.y * 0.5), vec3(out.x, 0.0, out.y), vec2(u, f32(c.y)));
    }
    let row = square / AROUND + c.y;
    let v = f32(row) / f32(DOWN);
    let n = vec3(out.x * sin(v * PI), cos(v * PI), out.y * sin(v * PI));
    // A pole is one point, midway for each triangle that meets there.
    let middle = (f32(square % AROUND) + 0.5) / f32(AROUND);
    return Spot(n * 0.5, n, vec2(select(u, middle, row == 0u || row == DOWN), v));
}

// x and z on the unit circle, from -Z by way of -X. The last is the first.
fn around(step: u32) -> vec2<f32> {
    let angle = f32(step % AROUND) / f32(AROUND) * 2.0 * PI - PI;
    return vec2(sin(angle), cos(angle));
}

@vertex
fn face_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> FaceOut {
    let part = u32(in.normal.w);
    let spot = spot(part, i);
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(spot.at, 1.0);
    // Squashing a shape turns its normals the other way.
    let size = vec3(length(in.m0.xyz), length(in.m1.xyz), length(in.m2.xyz));
    let n = spot.normal / (size * size);
    let bent = in.m0.xyz * n.x + in.m1.xyz * n.y + in.m2.xyz * n.z;
    var kind = select(0.0, -1.0, part == SHEET);
    if (part >= SIDE) {
        kind = max(size.x, max(size.y, size.z)) * 0.0004;
    }
    let color = vec4(in.color.rgb, kind);
    let deep = transpose(frame.shadow_projection)[2];
    let reach = vec3(dot(deep, in.m0), dot(deep, in.m1), dot(deep, in.m2));
    let half = 0.5 * select(length(reach.xz) + abs(reach.y), length(reach), part == BALL);
    return FaceOut(frame.view_projection * world, world.xyz, spot.uv, in.normal.xyz, color, bent, dot(deep, in.m3) - half);
}

@vertex
fn shadow_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> @builtin(position) vec4<f32> {
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(spot(u32(in.normal.w), i).at, 1.0);
    return frame.shadow_projection * world;
}

@fragment
fn face_fs(in: FaceOut) -> @location(0) vec4<f32> {
    var texel = textureSample(canvas, canvas_sampler, in.uv);
    if (frame.light_color.w > 0.5) {
        texel = vec4(to_linear(texel.rgb), texel.a);
    }
    let albedo = texel.rgb + in.color.rgb * (1.0 - texel.a);
    let v = normalize(frame.eye.xyz - in.world);
    let round = in.color.w > 0.0;
    var n = in.normal;
    if (round) {
        n = normalize(in.bent);
    } else if (in.color.w < 0.0 && dot(n, v) < 0.0) {
        n = -n;
    }
    return vec4(shade(albedo, in.world, n, max(in.color.w, 0.0), in.near), 1.0);
}

// What light makes of a surface. See `sunlight` for `dip` and `near`.
fn shade(albedo: vec3<f32>, world: vec3<f32>, n: vec3<f32>, dip: f32, near: f32) -> vec3<f32> {
    let l = frame.light.xyz;
    let v = normalize(frame.eye.xyz - world);
    let diffuse = max(dot(n, l), 0.0);
    // On a round surface the shine fades out where the light ends.
    let lit = select(step(0.0, dot(n, l)), smoothstep(0.0, 0.2, dot(n, l)), dip > 0.0);
    let shine = pow(max(dot(n, normalize(l + v)), 0.0), 60.0) * 0.12 * lit;
    // The sky is a little brighter than the floor.
    let direct = frame.light_color.rgb * sunlight(world, n, dip, near);
    let ambient = frame.light.w * (0.8 + 0.2 * n.y);
    return albedo * (ambient + diffuse * direct) + shine * direct;
}

// From each mesh to the world, for every bone that moves it.
@group(1) @binding(0) var<storage, read> pose: array<mat4x4<f32>>;
@group(2) @binding(0) var picture_map: texture_2d<f32>;
@group(2) @binding(1) var picture_map_sampler: sampler;

// `Vertex` in model.rs, and then the look of the piece.
struct SkinIn {
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tint: vec4<f32>,
    @location(4) binds: vec4<u32>,
    @location(5) shares: vec4<f32>,
    @location(6) color: vec4<f32>,
    // x: less of the picture than this is a hole. y: 1 when seen from behind.
    // z: how far the triangles sink below the real surface, in the world.
    @location(7) look: vec4<f32>,
}
struct SkinOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) @interpolate(flat) look: vec4<f32>,
}

fn blend(binds: vec4<u32>, shares: vec4<f32>) -> mat4x4<f32> {
    return pose[binds.x] * shares.x + pose[binds.y] * shares.y
        + pose[binds.z] * shares.z + pose[binds.w] * shares.w;
}

@vertex
fn skin_vs(in: SkinIn) -> SkinOut {
    let m = blend(in.binds, in.shares);
    let world = m * vec4(in.at, 1.0);
    // Stays square to the surface when a bone is stretched.
    let n = cross(m[1].xyz, m[2].xyz) * in.normal.x
        + cross(m[2].xyz, m[0].xyz) * in.normal.y
        + cross(m[0].xyz, m[1].xyz) * in.normal.z;
    let longest = max(max(abs(n.x), abs(n.y)), max(abs(n.z), 1e-30));
    return SkinOut(frame.view_projection * world, world.xyz, normalize(n / longest), in.uv, in.color * in.tint, in.look);
}

@vertex
fn skin_shadow_vs(in: SkinIn) -> @builtin(position) vec4<f32> {
    return frame.shadow_projection * (blend(in.binds, in.shares) * vec4(in.at, 1.0));
}

@fragment
fn skin_fs(in: SkinOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let texel = textureSample(picture_map, picture_map_sampler, in.uv) * in.color;
    if (texel.a < in.look.x) {
        discard;
    }
    var n = normalize(in.normal);
    if (in.look.y > 0.5 && !front) {
        n = -n;
    }
    return vec4(shade(texel.rgb, in.world, n, in.look.z, 0.0), 1.0);
}

struct GridOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@vertex
fn grid_vs(@builtin(vertex_index) i: u32) -> GridOut {
    let at = (corner(i) - 0.5) * 240.0 + frame.eye.xz;
    return GridOut(frame.view_projection * vec4(at.x, 0.0, at.y, 1.0), at);
}

fn lines(at: vec2<f32>, spacing: f32) -> f32 {
    let p = at / spacing;
    let width = fwidth(p);
    let edge = abs(fract(p - 0.5) - 0.5) / max(width, vec2(1e-6));
    // Fade a direction out before its lines crowd into a moire.
    let ink = (1.0 - min(edge, vec2(1.0))) * (1.0 - smoothstep(vec2(0.15), vec2(0.5), width));
    return max(ink.x, ink.y);
}

@fragment
fn grid_fs(in: GridOut) -> @location(0) vec4<f32> {
    let ink = max(lines(in.at, 0.5) * 0.10, lines(in.at, 2.5) * 0.28);
    let away = length(in.at - frame.eye.xz);
    let near = 1.0 - smoothstep(6.0, 26.0, away);
    let line = ink * near * frame.eye.w;
    let hue = vec3(0.55, 0.6, 0.75);
    // From below, the floor would only veil what stands on it.
    if (frame.eye.y <= 0.0) {
        return vec4(hue * line, line);
    }
    // The floor is mostly clear, so that it sits on any background. What the
    // light can't reach is darker by the share of brightness it would add.
    let up = max(frame.light.y, 0.0) * dot(frame.light_color.rgb, vec3(0.2126, 0.7152, 0.0722));
    let share = up / max(up + frame.light.w, 1e-4);
    let dark = share * (1.0 - sunlight(vec3(in.at.x, 0.0, in.at.y), vec3(0.0, 1.0, 0.0), 0.0, 0.0));
    let floor_ink = min(line + 0.045 * near * share, 1.0);
    let kept = floor_ink * (1.0 - dark);
    return vec4(hue * kept, kept + 0.85 * dark * (1.0 - kept));
}

struct Placed {
    // Slot rect in target pixels.
    rect: vec4<f32>,
    // xy target size, z: 1 to encode sRGB in the shader.
    size: vec4<f32>,
}
@group(0) @binding(0) var<uniform> placed: Placed;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;
struct PlaceOut { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex
fn place_vs(@builtin(vertex_index) i: u32) -> PlaceOut {
    let uv = corner(i);
    let ndc = (placed.rect.xy + uv * placed.rect.zw) / placed.size.xy * 2.0 - 1.0;
    return PlaceOut(vec4(ndc.x, -ndc.y, 0.0, 1.0), uv);
}

@fragment
fn place_fs(in: PlaceOut) -> @location(0) vec4<f32> {
    let c = clamp(textureSample(picture, picture_sampler, in.uv), vec4(0.0), vec4(1.0));
    if (placed.size.z > 0.5) {
        return vec4(to_srgb(c.rgb), c.a);
    }
    return c;
}
