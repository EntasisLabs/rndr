// Image filters (rndr_core::filter). One pass per filter over a layer or a
// backdrop copy. Input and output are premultiplied in the target's working
// space; each filter runs on unpremultiplied sRGB values, so dot sizes,
// dither levels and luminance follow perceived brightness.
struct F {
    // Destination uv -> source uv: src = map.xy + uv * map.zw.
    map: vec4<f32>,
    // Destination width, height (px), pixels per point, sRGB target flag.
    dims: vec4<f32>,
    // Node origin (px, in destination space) and node size (px).
    node: vec4<f32>,
    // Mode; see rndr_core::Filter::wire and rndr_core::filter::wipe_wire.
    mode: vec4<f32>,
    a: vec4<f32>,
    b: vec4<f32>,
}
@group(0) @binding(0) var<uniform> f: F;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct Vin { @location(0) pos: vec2<f32>, @location(1) uv: vec2<f32> }
struct Vout { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex
fn vs(in: Vin) -> Vout {
    var out: Vout;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    return out;
}

const TAU: f32 = 6.2831853;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}
fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}
// Premultiplied sample at a destination pixel position.
fn raw(px: vec2<f32>) -> vec4<f32> {
    let uv = px / max(f.dims.xy, vec2<f32>(1.0));
    return textureSampleLevel(tex, samp, f.map.xy + uv * f.map.zw, 0.0);
}
// Unpremultiplied sRGB colour and alpha at a destination pixel.
fn read(px: vec2<f32>) -> vec4<f32> {
    let c = raw(px);
    var rgb = select(vec3<f32>(0.0), c.rgb / c.a, c.a > 0.0);
    if (f.dims.w > 0.5) {
        rgb = to_srgb(rgb);
    }
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
}
// Back to premultiplied working space.
fn write(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    var c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (f.dims.w > 0.5) {
        c = to_linear(c);
    }
    return vec4<f32>(c * a, a);
}
fn bayer(p: vec2<u32>) -> f32 {
    // 8x8 ordered matrix built from bit interleaving, in (0, 1).
    let x = p.x & 7u;
    let y = p.y & 7u;
    let v = x ^ y;
    let m = ((v & 1u) << 5u) | ((x & 1u) << 4u) | ((v & 2u) << 2u) | ((x & 2u) << 1u)
        | ((v & 4u) >> 1u) | ((x & 4u) >> 2u);
    return (f32(m) + 0.5) / 64.0;
}

// Wipe (mode 9). Every edge starts and ends half its width plus half a
// device pixel beyond where it can touch the node, so amounts within half a
// pixel of either end mask nothing or everything, exactly.
//
// Coverage `d` points inside an edge `w` points wide: a box filter at the
// antialiasing width, an eased ramp for a softer edge.
fn wipe_ease(t: f32, w: f32, aa: f32) -> f32 {
    return select(t, t * t * (3.0 - 2.0 * t), w > aa * 1.01);
}
fn wipe_edge(d: f32, w: f32, aa: f32) -> f32 {
    return wipe_ease(clamp(d / w + 0.5, 0.0, 1.0), w, aa);
}
// Share of a box `w` wide at `m` that covers `-h..h`.
fn wipe_box(m: f32, h: f32, w: f32) -> f32 {
    return max(min(m + w * 0.5, h) - max(m - w * 0.5, -h), 0.0) / w;
}
// Share cut by bands `2h` wide repeating every `period`, `m` from the
// nearest band's middle. A band grows from nothing, so an edge only shows
// once there is a band, and full bands meet without a seam.
fn wipe_bands(m: f32, h: f32, period: f32, w: f32, aa: f32) -> f32 {
    let c = wipe_box(m, h, w) + wipe_box(m - period, h, w) + wipe_box(m + period, h, w);
    return wipe_ease(clamp(c, 0.0, 1.0), w, aa);
}
// Kept share at `pt`, node-local points in a node `size` points large.
fn wipe_keep(pt: vec2<f32>, size: vec2<f32>, amount: f32, w: f32, aa: f32) -> f32 {
    let pattern = u32(f.a.x + 0.5);
    let c = size * 0.5;
    let v = pt - c;
    // How far past the node an edge starts and ends.
    let ext = (w + aa) * 0.5;
    if (pattern == 0u || pattern == 1u) {
        // Linear and blinds: distance along the direction of travel.
        let angle = select(f.a.w, f.b.x, pattern == 1u);
        let u = vec2<f32>(cos(angle), sin(angle));
        let e = 0.5 * (abs(size.x * u.x) + abs(size.y * u.y));
        let along = dot(v, u);
        if (pattern == 0u) {
            return wipe_edge(along - mix(-e - ext, e + ext, amount), w, aa);
        }
        // Each slat is cut from its leading side by a band that grows from
        // nothing to the whole slat.
        let slat = 2.0 * e / max(f.a.w, 1.0);
        let cut = clamp(mix(-ext, slat + ext, amount), 0.0, slat);
        var m = along + e - cut * 0.5;
        m = m - slat * round(m / slat);
        return 1.0 - wipe_bands(m, cut * 0.5, slat, w, aa);
    }
    if (pattern == 2u) {
        // Barn doors closing from the outer edges onto the middle line.
        let vertical = f.a.w > 0.5;
        let off = abs(select(v.y, v.x, vertical));
        let half = select(c.y, c.x, vertical);
        return wipe_edge(mix(half + ext, -ext, amount) - off, w, aa);
    }
    if (pattern == 3u) {
        // Iris closing on the centre from the corners.
        return wipe_edge(mix(length(c) + ext, -ext, amount) - length(v), w, aa);
    }
    if (pattern == 4u) {
        // Clock: the wedge from 12 o'clock clockwise to the hand is cut, as a
        // band along the circle at this radius that wraps without a seam.
        let r = max(length(v), 1.0e-4);
        var theta = atan2(v.x, -v.y);
        theta = select(theta, theta + TAU, theta < 0.0);
        let lead = ext / r;
        let sweep = clamp(mix(-lead, TAU + lead, amount), 0.0, TAU);
        if (sweep <= 0.0) {
            return 1.0;
        }
        if (sweep >= TAU) {
            return 0.0;
        }
        let period = TAU * r;
        var m = (theta - sweep * 0.5) * r;
        m = m - period * round(m / period);
        return 1.0 - wipe_bands(m, sweep * r * 0.5, period, w, aa);
    }
    // Checker: a checkerboard in two phases. The squares of one colour close
    // on their centres first, then the others, each phase led gently from
    // the top left, with an eased close.
    let n = max(f.a.w, 1.0);
    let cs = size / n;
    let cell = clamp(floor(pt / cs), vec2<f32>(0.0), vec2<f32>(n - 1.0));
    let q = abs(pt - (cell + 0.5) * cs);
    let parity = (u32(cell.x) + u32(cell.y)) & 1u;
    let diag = (cell.x + cell.y) / max(2.0 * (n - 1.0), 1.0);
    // One square takes the whole wipe.
    let single = n < 1.5;
    let start = select(select(0.0, 0.4, parity == 1u) + 0.2 * diag, 0.0, single);
    let la = clamp((amount - start) / select(0.4, 1.0, single), 0.0, 1.0);
    let k = la * la * (3.0 - 2.0 * la);
    let half = mix(cs * 0.5 + vec2<f32>(ext), vec2<f32>(-ext), k);
    let d = half - q;
    return wipe_edge(min(d.x, d.y), w, aa);
}

@fragment
fn fs(in: Vout) -> @location(0) vec4<f32> {
    let p = in.uv * f.dims.xy;
    let scale = max(f.dims.z, 1.0e-3);
    // Node-local position in points: patterns are anchored to the node.
    let pt = (p - f.node.xy) / scale;
    let mode = u32(f.mode.x + 0.5);
    let here = read(p);
    if (mode == 0u) {
        // Duotone.
        let lum = dot(here.rgb, LUMA);
        return write(mix(f.a.xyz, vec3<f32>(f.a.w, f.b.x, f.b.y), lum), here.a);
    }
    if (mode == 1u) {
        // Halftone: rotate into the screen, find this cell's centre, size a
        // dot by the darkness there and colour it with the image.
        let cell = max(f.a.x, 1.0);
        let c = cos(f.a.y);
        let s = sin(f.a.y);
        let r = vec2<f32>(c * pt.x + s * pt.y, -s * pt.x + c * pt.y);
        let centre = (floor(r / cell) + 0.5) * cell;
        let back = vec2<f32>(c * centre.x - s * centre.y, s * centre.x + c * centre.y);
        let ink = read(f.node.xy + back * scale);
        let dark = 1.0 - dot(ink.rgb, LUMA);
        let radius = sqrt(dark) * cell * 0.7071;
        let d = length(r - centre);
        let aa = 0.75 / scale;
        let dot_cov = (1.0 - smoothstep(radius - aa, radius + aa, d)) * step(0.001, ink.a);
        let paper = vec3<f32>(f.a.z, f.a.w, f.b.x);
        let rgb = mix(paper, ink.rgb, dot_cov);
        let a = mix(f.b.y, 1.0, dot_cov) * here.a;
        return write(rgb, a);
    }
    if (mode == 2u) {
        // Ordered dither to `levels` per channel.
        let levels = max(f.a.x, 2.0) - 1.0;
        let texel = vec2<u32>(max(floor(pt / max(f.a.y, 0.5)), vec2<f32>(0.0)));
        let t = bayer(texel) - 0.5;
        let q = floor(here.rgb * levels + 0.5 + t) / levels;
        return write(q, here.a);
    }
    if (mode == 3u) {
        // Pixelate: the colour at each block's centre.
        let cell = max(f.a.x, 1.0);
        let centre = (floor(pt / cell) + 0.5) * cell;
        let block = read(f.node.xy + centre * scale);
        // The pixel's own coverage keeps the shape (rounded corners); a
        // block centred outside it keeps the pixel's colour.
        let rgb = select(here.rgb, block.rgb, block.a > 0.0);
        return write(rgb, here.a);
    }
    if (mode == 4u) {
        // CRT scanlines, with a slow roll and a faint flicker when animated.
        let spacing = max(f.a.x, 1.0);
        let t = f.a.w * f.a.z;
        let row = pt.y / spacing + t * 0.6;
        let band = 0.5 - 0.5 * cos(row * TAU);
        let flicker = 1.0 - f.a.z * 0.03 * (0.5 + 0.5 * sin(t * 50.0));
        let shade = (1.0 - f.a.y * (1.0 - band)) * flicker;
        return write(here.rgb * shade, here.a);
    }
    if (mode == 5u) {
        // Chromatic aberration: like a lens, red is magnified (read from
        // nearer the centre, so it spills outward) and blue shrunk.
        let half = max(f.node.zw * 0.5, vec2<f32>(1.0));
        let dir = (p - f.node.xy - half) / max(half.x, half.y);
        let off = dir * f.a.x * scale;
        let red = read(p - off);
        let blue = read(p + off);
        // Keep the shape; a sample off the node keeps this pixel's channel.
        let r = select(here.r, red.r, red.a > 0.0);
        let b = select(here.b, blue.b, blue.a > 0.0);
        return write(vec3<f32>(r, here.g, b), here.a);
    }
    if (mode == 6u) {
        // Desaturate.
        let lum = dot(here.rgb, LUMA);
        return write(mix(here.rgb, vec3<f32>(lum), f.a.x), here.a);
    }
    if (mode == 8u) {
        // Dissolve: each grain cell leaves when the amount passes its noise
        // value, with a soft lit rim on the cells about to go.
        let amount = clamp(f.a.x, 0.0, 1.0);
        let cell = floor(pt / max(f.a.y, 0.5));
        let n = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
        // Map the amount so 0 keeps everything and 1 removes everything.
        let edge = amount * 1.08 - 0.04;
        let keep = smoothstep(edge, edge + 0.04, n);
        let rim = (1.0 - smoothstep(0.0, 0.08, n - edge)) * keep * step(0.001, amount);
        let rgb = mix(here.rgb, vec3<f32>(1.0), rim * 0.6);
        return write(rgb, here.a * keep);
    }
    if (mode == 9u) {
        // Wipe: a mask on the finished group along its pattern, anchored to
        // the node in points so it stays crisp at any scale.
        let amount = clamp(f.a.y, 0.0, 1.0);
        let c = raw(p);
        if (amount <= 0.0) {
            return c;
        }
        if (amount >= 1.0) {
            return vec4<f32>(0.0);
        }
        let aa = 1.0 / scale;
        let w = max(f.a.z, aa);
        return c * clamp(wipe_keep(pt, f.node.zw / scale, amount, w, aa), 0.0, 1.0);
    }
    // Tint, keeping brightness.
    let lum = dot(here.rgb, LUMA);
    let tint = f.a.xyz;
    let toned = clamp(tint * (lum / max(dot(tint, LUMA), 0.05)), vec3<f32>(0.0), vec3<f32>(1.0));
    return write(mix(here.rgb, toned, f.a.w), here.a);
}
