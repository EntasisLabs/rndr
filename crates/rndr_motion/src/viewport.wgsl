struct Frame {
    view_projection: mat4x4<f32>,
    eye: vec4<f32>,
    // xyz toward the light, w ambient.
    light: vec4<f32>,
    // rgb linear, premultiplied by intensity. w: 1 when canvas texels are
    // sRGB-encoded and the sampler did not decode them.
    light_color: vec4<f32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var canvas: texture_2d<f32>;
@group(1) @binding(1) var canvas_sampler: sampler;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

struct FaceIn {
    // Face space (x right, y up, z out) to the world.
    @location(0) m0: vec4<f32>,
    @location(1) m1: vec4<f32>,
    @location(2) m2: vec4<f32>,
    @location(3) m3: vec4<f32>,
    @location(4) normal: vec4<f32>,
    @location(5) color: vec4<f32>,
}
struct FaceOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) normal: vec3<f32>,
    @location(3) @interpolate(flat) color: vec3<f32>,
}

fn corner(i: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 1.0), vec2(1.0, 1.0), vec2(1.0, 0.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(0.0, 0.0),
    );
    return corners[i];
}

@vertex
fn face_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> FaceOut {
    let uv = corner(i);
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(uv.x - 0.5, 0.5 - uv.y, 0.5, 1.0);
    return FaceOut(frame.view_projection * world, world.xyz, uv, in.normal.xyz, in.color.rgb);
}

@fragment
fn face_fs(in: FaceOut) -> @location(0) vec4<f32> {
    var texel = textureSample(canvas, canvas_sampler, in.uv);
    if (frame.light_color.w > 0.5) {
        texel = vec4(to_linear(texel.rgb), texel.a);
    }
    let albedo = texel.rgb + in.color * (1.0 - texel.a);
    let n = in.normal;
    let l = frame.light.xyz;
    let v = normalize(frame.eye.xyz - in.world);
    let diffuse = max(dot(n, l), 0.0);
    let shine = pow(max(dot(n, normalize(l + v)), 0.0), 60.0) * 0.12 * step(0.0, dot(n, l));
    // The sky is a little brighter than the floor.
    let ambient = frame.light.w * (0.8 + 0.2 * n.y);
    return vec4(albedo * (ambient + diffuse * frame.light_color.rgb) + shine * frame.light_color.rgb, 1.0);
}

struct GridOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@vertex
fn grid_vs(@builtin(vertex_index) i: u32) -> GridOut {
    let at = (corner(i) - 0.5) * 80.0 + frame.eye.xz;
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
    let a = ink * (1.0 - smoothstep(6.0, 26.0, away));
    return vec4(vec3(0.55, 0.6, 0.75) * a, a);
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
