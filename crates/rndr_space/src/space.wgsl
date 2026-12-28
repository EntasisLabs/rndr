// Positions, picking and labels come from the CPU's Frame. This draws the
// fibers around them: every strand and ring is a strip whose shape is worked
// out here from a few knots, added up in linear light, then blurred and
// fitted to the screen.

struct Space {
    eye: vec4f,      // position; focal length in logical points
    right: vec4f,    // axis; where the camera points on screen, x
    down: vec4f,     // axis; the same, y
    forward: vec4f,  // axis; nearest depth drawn
    view: vec4f,     // slot size in logical points; light texture in pixels
    slot: vec4f,     // the slot in the output, in pixels: x, y, w, h
    output: vec4f,   // output size in pixels; 1 when it stores linear color; mips
    moment: vec4f,   // sway phase; reveal; radius strands fade out at; unused
    shell: vec4f,    // radius; rings; brightness; steps along each ring
    cool: vec4f,
    violet: vec4f,
    warm: vec4f,
    center: vec4f,   // backdrop color; bloom
    edge: vec4f,     // backdrop color; exposure
}
struct Strand {
    color: vec4f,    // light; core brightness
    shape: vec4f,    // spread; fiber brightness; share seen from outside; turn
    fade: vec4f,     // taper at the start and end, in knots; emphasis; unused
    knots: vec4u,    // first knot; segments; first held; held count
    fibers: vec4u,   // count; random seed; steps along it; unused
}
struct Bead {
    place: vec4f,    // middle and radius in logical points; unused
    light: vec4f,
}

@group(0) @binding(0) var<uniform> u: Space;
@group(0) @binding(1) var<storage, read> strands: array<Strand>;
@group(0) @binding(2) var<storage, read> knots: array<vec4f>; // and held parameters, in x
@group(0) @binding(3) var<storage, read> beads: array<Bead>;
@group(1) @binding(0) var light: texture_2d<f32>;
@group(1) @binding(1) var bilinear: sampler;

const TAU = 6.2831853;

fn rnd(k: u32) -> f32 {
    var v = k * 747796405u + 2891336453u;
    v = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    return f32((v >> 22u) ^ v) * 2.3283064e-10;
}

fn rot(a: vec2f, t: f32) -> vec2f {
    return a * cos(t) + vec2f(-a.y, a.x) * sin(t);
}

// Logical points in the slot, and depth.
fn project(q: vec3f) -> vec3f {
    let d = q - u.eye.xyz;
    let depth = dot(d, u.forward.xyz);
    let k = u.eye.w / max(depth, u.forward.w * 0.9);
    return vec3f(
        vec2f(u.right.w, u.down.w) + vec2f(dot(d, u.right.xyz), dot(d, u.down.xyz)) * k,
        depth,
    );
}

fn ndc(at: vec2f) -> vec2f {
    return at / u.view.xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
}

struct Lit {
    q: vec3f,
    light: vec3f,
}

// A latitude ring of the sphere, folded by a flow that depends only on where
// it is, so neighboring rings bunch into currents.
fn ring(id: u32, t: f32) -> Lit {
    let seed = 17u * id;
    let phase = u.moment.x;
    let theta = (f32(id) + 0.5) / u.shell.y * TAU * 0.5;
    let a = t * TAU;
    let h = cos(theta);
    let w = sin(theta);
    let phi = rnd(seed + 1u) * TAU;
    let warp = 0.014 * sin(3.0 * a + phi) + 0.005 * sin(11.0 * a + 0.75 * phi);
    var q = vec3f(w * cos(a), h, w * sin(a));
    q = vec3f(q.x, rot(q.yz, 0.78 * sin(3.8 * q.x + 0.44 * q.y + 0.21 * sin(phase)) + 0.21 * q.z + warp));
    let xz = rot(q.xz, 0.56 * cos(4.1 * q.y - 0.6 + 0.12 * cos(phase)) - 0.5 * q.x
        + 0.016 * (rnd(seed + 2u) - 0.5));
    q = vec3f(xz.x, q.y, xz.y);
    q = vec3f(rot(q.xy, -0.58 + 0.87 * sin(3.6 * q.z - 0.25 + 0.18 * sin(phase)) + 0.22 * q.x), q.z);

    let pos = q * u.shell.x * (0.999 - 0.038 * pow(rnd(seed + 3u), 3.0));
    let facing = dot(q, normalize(u.eye.xyz - pos));
    // Out of the way by the time the camera reaches the surface.
    let near = length(u.eye.xyz) / u.shell.x;
    let clearing = 0.13 + 0.87 * smoothstep(0.82, 1.7, near);
    let strength = (0.036 + 0.86 * pow(rnd(seed + 4u), 12.0)) * (1080.0 / u.shell.y) * 1.28;
    let flow = 0.5 + 0.5 * sin(14.0 * h + 5.0 * a + phase + 1.55 * sin(6.0 * a + 5.0 * h));
    let visible = (0.105 + 0.84 * smoothstep(-0.34, 0.16, facing)) * clearing;
    let mixed = 0.5 + 0.5 * sin(3.5 * q.x - 3.8 * q.y + 4.0 * q.z + 0.2 * sin(phase));
    let edge = smoothstep(0.57, 0.97, dot(q, vec3f(-0.65, -0.67, 0.34)));
    let color = mix(mix(u.cool.rgb, u.violet.rgb, mixed), u.warm.rgb, edge);
    return Lit(pos, color * u.shell.z * strength * visible * (0.25 + 0.75 * flow * flow)
        * (0.5 + 0.5 * w));
}

// One fiber of a strand: the strand's own curve plus a wander that vanishes
// wherever the strand is held, so fibers meet exactly at its points.
fn fiber(k: u32, id: u32, along: f32) -> Lit {
    let s = strands[k];
    let segments = f32(s.knots.y);
    let t = along * segments;
    let seg = min(u32(t), s.knots.y - 1u);
    let first = s.knots.x;
    let j = first + seg;
    let a = knots[max(j, first + 1u) - 1u].xyz;
    let b = knots[j].xyz;
    let c = knots[j + 1u].xyz;
    let d = knots[min(j + 2u, first + s.knots.y)].xyz;
    let f = t - f32(seg);
    let curve = b + 0.5 * f * ((c - a) + f * ((2.0 * a - 5.0 * b + 4.0 * c - d)
        + f * (3.0 * (b - c) + d - a)));

    var loose = 1.0;
    for (var n = 0u; n < s.knots.w; n++) {
        let away = t - knots[s.knots.z + n].x;
        loose *= 1.0 - exp(-3.0 * away * away);
    }

    let p = u.moment.x;
    let turn = s.shape.w;
    let salt = s.fibers.y + id * 13u;
    let phi = rnd(salt + 1u) * TAU;
    let reach = pow(rnd(salt + 2u), 2.0);
    let r = 2.0 * rnd(salt + 3u) - 1.0;
    let nature = 2.0 * rnd(salt + 4u) - 1.0;
    let sway = t * (1.55 + 0.63 * r) + 0.43 * sin(1.5 * t + p + turn) + phi;
    let roll = t * 2.37 + 0.37 * sin(p) + 0.24 * phi;
    let dx = 0.5 * cos(sway) + 0.6 * cos(roll);
    let dy = 0.45 * sin(sway) + 0.62 * sin(roll);
    let wander = vec3f(
        0.37 * dx + 0.3 * r,
        0.84 * dy + 0.35 * nature + 0.78 * r * sin(1.62 * t + 0.7 * cos(p + turn)),
        0.88 * dx + 0.26 * r,
    );
    let swell = 0.5 + 0.78 * (0.59 + 0.41 * sin(2.65 * t + turn + 0.28 * sin(p)));

    let show = smoothstep(0.07, 0.89, u.moment.y);
    let hot = sin(1.66 * t + nature + p + turn);
    var amount = (0.009 + 0.068 * pow(rnd(salt + 5u), 6.0))
        * (0.32 + 0.6 * hot * hot + 0.28 * reach)
        * 6.0 * mix(s.shape.z, 1.0, show) * s.shape.y;
    var q = curve + s.shape.x * loose * swell * (0.31 + 0.93 * reach) * wander;
    if id == 0u && s.color.w > 0.0 {
        q = curve;
        amount = s.color.w * (0.72 + 0.28 * show);
    }
    let ends = smoothstep(0.0, max(s.fade.x, 0.001), t)
        * (1.0 - smoothstep(segments - max(s.fade.y, 0.001), segments, t));
    let inside = 1.0 - smoothstep(0.86, 1.04, length(q) / u.moment.z);
    return Lit(q, s.color.rgb * amount * ends * inside * s.fade.z);
}

struct Glow {
    @builtin(position) pos: vec4f,
    @location(0) color: vec3f,
    @location(1) across: vec2f,
}

// One side of a ribbon of constant width on screen. The real depth goes in w,
// so the GPU cuts it cleanly where it passes behind the camera.
fn ribbon(here: Lit, next: vec3f, back: bool, j: u32) -> Glow {
    let side = f32(j % 2u) * 2.0 - 1.0;
    let a = project(here.q);
    let b = project(next);
    let dir = (b.xy - a.xy) * select(1.0, -1.0, back);
    let normal = vec2f(-dir.y, dir.x) / max(length(dir), 0.00001);
    let pixel = u.view.xy / u.view.zw;
    let at = ndc(a.xy + normal * side * 1.21 * pixel);
    // Fades out before the near plane, so nothing pops as it is cut.
    let gain = smoothstep(0.07, 0.56, a.z) / 1.21;
    return Glow(vec4f(at * a.z, a.z - u.forward.w, a.z), here.light * gain, vec2f(side, 0.0));
}

@vertex fn shell_strip(@builtin(instance_index) i: u32, @builtin(vertex_index) j: u32) -> Glow {
    let t = f32(j / 2u) / u.shell.w;
    let back = t >= 1.0;
    let step = select(0.0003, -0.0003, back);
    return ribbon(ring(i, t), ring(i, t + step).q, back, j);
}

// Instances are numbered 1024 to a strand; see MAX_FIBERS.
@vertex fn strand_strip(@builtin(instance_index) i: u32, @builtin(vertex_index) j: u32) -> Glow {
    let k = i / 1024u;
    let id = i % 1024u;
    let t = f32(j / 2u) / f32(strands[k].fibers.z);
    let back = t >= 1.0;
    let step = select(0.0003, -0.0003, back);
    return ribbon(fiber(k, id, t), fiber(k, id, t + step).q, back, j);
}

@fragment fn silk(v: Glow) -> @location(0) vec4f {
    return vec4f(v.color * max(0.0, 1.0 - abs(v.across.x)), 0.0);
}

fn corner(j: u32) -> vec2f {
    return vec2f(f32(j % 2u), f32(j / 2u));
}

@vertex fn bead(@builtin(instance_index) i: u32, @builtin(vertex_index) j: u32) -> Glow {
    let b = beads[i];
    let d = (corner(j) * 2.0 - 1.0) * 4.5;
    return Glow(vec4f(ndc(b.place.xy + d * b.place.z), 0.0, 1.0), b.light.rgb, d);
}

@fragment fn pearl(v: Glow) -> @location(0) vec4f {
    let d = length(v.across);
    let a = max(fwidth(d), 0.04);
    let disc = (1.0 - smoothstep(1.0 - a, 1.0 + a, d)) * (0.92 + 0.66 * smoothstep(0.5, 1.0, d));
    // Reaches zero at the edge of its square, so no box shows.
    let halo = (0.52 * exp(-d * d * 0.48) + 0.12 * exp(-d * d * 0.17)) * (1.0 - smoothstep(3.0, 4.5, d));
    return vec4f(v.color * (disc + halo), 0.0);
}

struct Screen {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex fn whole(@builtin(vertex_index) i: u32) -> Screen {
    let uv = corner(i);
    return Screen(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

@vertex fn slot(@builtin(vertex_index) i: u32) -> Screen {
    let uv = corner(i);
    let at = (u.slot.xy + uv * u.slot.zw) / u.output.xy;
    return Screen(vec4f(at * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

@fragment fn shrink(v: Screen) -> @location(0) vec4f {
    return textureSampleLevel(light, bilinear, v.uv, 0.0);
}

// Four taps half a texel out, so a small mip stretched over the slot doesn't
// show its texels.
fn soft(uv: vec2f, level: i32) -> vec3f {
    let h = 0.5 / vec2f(textureDimensions(light, level));
    let l = f32(level);
    return 0.25 * (textureSampleLevel(light, bilinear, uv + h, l).rgb
        + textureSampleLevel(light, bilinear, uv - h, l).rgb
        + textureSampleLevel(light, bilinear, uv + vec2f(h.x, -h.y), l).rgb
        + textureSampleLevel(light, bilinear, uv + vec2f(-h.x, h.y), l).rgb);
}

@fragment fn show(v: Screen) -> @location(0) vec4f {
    var sum = textureSampleLevel(light, bilinear, v.uv, 0.0).rgb;
    let mips = i32(u.output.w);
    var glow = vec3f(0.0);
    for (var level = 1; level < mips; level++) {
        glow += soft(v.uv, level);
    }
    // The same total however many mips the size calls for.
    sum += glow * (2.13 * u.center.w / f32(max(mips - 1, 1)));
    sum *= u.edge.w;
    let tone = 1.0 - 1.0 / (1.0 + sum * (1.18 + 0.22 * sum));
    let d = (v.uv - 0.5) * vec2f(1.6, 1.35);
    let dark = mix(u.edge.rgb, u.center.rgb, max(0.0, 1.0 - dot(d, d)));
    var rgb = mix(dark, vec3f(1.0), tone);
    // Under one step of 8-bit color, so the dark falloff doesn't band.
    let at = vec2u(v.pos.xy);
    rgb += (rnd(at.x + at.y * 8192u) - 0.5) / 255.0;
    if u.output.z > 0.5 {
        rgb = select(rgb / 12.92, pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb > vec3f(0.04045));
    }
    return vec4f(rgb, 1.0);
}
