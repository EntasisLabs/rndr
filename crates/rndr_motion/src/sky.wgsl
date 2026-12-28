// The sky, what far things fade to, and particles. Goes on after viewport.wgsl.

// A number from 0 to 1 for each whole place, the same on every machine.
fn chance(at: vec3<i32>) -> f32 {
    var h = (bitcast<u32>(at.x) * 1597334673u) ^ (bitcast<u32>(at.y) * 3812015801u) ^ (bitcast<u32>(at.z) * 2798796415u);
    h = (h ^ (h >> 15u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}

fn noise(at: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(at));
    let part = fract(at);
    let s = part * part * (3.0 - 2.0 * part);
    let low = mix(chance(vec3(cell, 0)), chance(vec3(cell + vec2(1, 0), 0)), s.x);
    let high = mix(chance(vec3(cell + vec2(0, 1), 0)), chance(vec3(cell + vec2(1, 1), 0)), s.x);
    return mix(low, high, s.y);
}

// Noise with ever finer noise on it, from 0 to 1.
fn billows(at: vec2<f32>) -> f32 {
    let turn = mat2x2<f32>(1.6, 1.2, -1.2, 1.6);
    let b = turn * at + 7.3;
    let c = turn * b + 3.1;
    return noise(at) * 0.52 + noise(b) * 0.27 + noise(c) * 0.14 + noise(turn * c) * 0.07;
}

// The sky without anything in it but the light around the sun.
fn air(toward: vec3<f32>) -> vec3<f32> {
    // Out in space there is no up. Elsewhere all below the horizon is haze.
    let up = select(max(toward.y, 0.0), abs(toward.y), frame.ground.w < 0.5);
    let high = 1.0 - pow(1.0 - up, frame.ground_light.w);
    let sun = max(dot(toward, frame.light.xyz), 0.0);
    let low = pow(1.0 - up, 6.0);
    let halo = pow(sun, 5.0) * 0.22 * (0.35 + 0.65 * low) + pow(sun, 60.0) * 0.3;
    return mix(frame.horizon.rgb, frame.top.rgb, high) + frame.sun.rgb * halo * frame.up.w;
}

// How much of something this far away still shows.
fn clearness(far: f32) -> f32 {
    let thick = far * frame.ahead.w;
    return exp(-thick * thick);
}

// What is this far away, with the air before it. `faint` is how much of it
// there is, for something premultiplied.
fn fogged(color: vec3<f32>, world: vec3<f32>, faint: f32) -> vec3<f32> {
    if (frame.ahead.w <= 0.0) {
        return color;
    }
    let way = world - frame.eye.xyz;
    let far = length(way);
    let clear = clearness(far);
    return mix(air(way / max(far, 1e-4)) * faint, color, clear);
}

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) way: vec3<f32>,
}

@vertex
fn sky_vs(@builtin(vertex_index) i: u32) -> SkyOut {
    // One triangle over everything, as far away as it gets.
    let at = vec2(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    let way = frame.ahead.xyz + frame.right.xyz * at.x + frame.up.xyz * at.y;
    return SkyOut(vec4(at, 1.0, 1.0), way);
}

@fragment
fn sky_fs(in: SkyOut) -> @location(0) vec4<f32> {
    let mode = u32(frame.render_cfg.w + 0.5);
    if (mode == VIEW_NORMALS || mode == VIEW_MATERIAL || mode == VIEW_AO) {
        return vec4(vec3(0.08, 0.09, 0.11), 1.0);
    }
    let way = normalize(in.way);
    var color = air(way);
    let space = frame.ground.w < 0.5;
    let above = select(smoothstep(-0.002, 0.006, way.y), 1.0, space);
    if (above <= 0.0) {
        return vec4(color, 1.0);
    }
    let sun = dot(way, frame.light.xyz);
    if (frame.top.w > 0.0) {
        color += stars(way) * frame.top.w * select(smoothstep(0.0, 0.16, way.y), 1.0, space);
    }
    if (space) {
        // A faint cloud of stars across it.
        let band = exp(-pow(dot(way, vec3(0.48, 0.64, -0.6)) * 3.2, 2.0));
        let dust = billows(way.xy * 2.6 + way.z * 1.7) * billows(way.zy * 4.1 + 9.0 + way.x);
        color += (vec3(0.16, 0.07, 0.30) * dust + vec3(0.02, 0.07, 0.16) * dust * dust * 4.0) * band * 1.6;
    }
    let disc = smoothstep(frame.sun.w, mix(frame.sun.w, 1.0, 0.25), sun);
    color += frame.sun.rgb * disc * frame.right.w * above;
    if (frame.horizon.w > 0.0 && way.y > 0.0) {
        let at = way.xz / (way.y + 0.16) * 1.3;
        let thick = billows(at);
        let cover = smoothstep(0.46, 0.78, thick) * smoothstep(0.01, 0.12, way.y) * frame.horizon.w;
        // Thin where the sun is behind them, and darker where they are thick.
        let lit = mix(frame.horizon.rgb, frame.sun.rgb, 0.45 + 0.35 * pow(max(sun, 0.0), 8.0));
        let cloud = lit * (1.12 - 0.35 * smoothstep(0.6, 0.95, thick));
        color = mix(color, cloud, cover);
    }
    return vec4(color, 1.0);
}

fn stars(way: vec3<f32>) -> vec3<f32> {
    let at = way * 85.0;
    let cell = vec3<i32>(floor(at));
    let which = chance(cell);
    if (which < 0.9) {
        return vec3(0.0);
    }
    let bright = chance(cell + 1000);
    let warm = chance(cell + 2000);
    let middle = vec3<f32>(cell) + 0.25 + 0.5 * vec3(chance(cell + 3000), chance(cell + 4000), chance(cell + 5000));
    let near = max(1.0 - length(at - middle) * mix(6.5, 3.4, pow(bright, 6.0)), 0.0);
    let color = mix(vec3(0.7, 0.82, 1.0), vec3(1.0, 0.86, 0.68), warm);
    return color * near * near * (0.35 + 2.6 * pow(bright, 5.0));
}

// The ground that goes on to the horizon, under a sky.
@fragment
fn ground_fs(in: GridOut) -> @location(0) vec4<f32> {
    let ink = max(lines(in.at, 0.5) * 0.10, lines(in.at, 2.5) * 0.28);
    let world = vec3(in.at.x, 0.0, in.at.y);
    let away = length(in.at - frame.eye.xz);
    let patches = noise(in.at * 0.35) * 0.6 + noise(in.at * 1.9 + 5.0) * 0.4;
    let calm = 1.0 - smoothstep(10.0, 60.0, away);
    var albedo = frame.ground.rgb * (1.0 + (patches - 0.5) * 0.16 * calm);
    let line = ink * (1.0 - smoothstep(6.0, 26.0, away)) * frame.eye.w;
    albedo = mix(albedo, vec3(0.85, 0.9, 1.0), line * 0.55);
    let color = surface(
        albedo,
        world,
        vec3(0.0, 1.0, 0.0),
        0.0,
        in.clip.xy,
        vec3(1.0, 0.0, 0.0),
        vec3(0.0, 0.88, 0.0),
        vec3(0.0),
        vec3(0.0),
    ).rgb;
    let mode = u32(frame.render_cfg.w + 0.5);
    if (mode == VIEW_NORMALS || mode == VIEW_MATERIAL || mode == VIEW_AO) {
        return vec4(color, 1.0);
    }
    let way = normalize(world - frame.eye.xyz);
    // Where it stops, only haze is left of it.
    return vec4(mix(color, air(way), smoothstep(45.0, 116.0, away)), 1.0);
}

struct SparkIn {
    // w: half its size.
    @location(0) at: vec4<f32>,
    @location(1) color: vec4<f32>,
    // x: how much brighter than its colour, and 0 when it is lit like a thing.
    // y: its shape, as `Speck` in scene.rs. z: its turn.
    @location(2) look: vec4<f32>,
}
struct SparkOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) shape: f32,
}
const STAR = 1.0;
const FLAKE = 2.0;

@vertex
fn spark_vs(@builtin(vertex_index) i: u32, in: SparkIn) -> SparkOut {
    let at = corner(i) * 2.0 - 1.0;
    let turn = vec2(cos(in.look.z), sin(in.look.z));
    var across = vec2(at.x * turn.x - at.y * turn.y, at.x * turn.y + at.y * turn.x);
    var light = frame.sky_light.rgb * frame.light.w + frame.light_color.rgb * 0.6;
    if (in.look.y == FLAKE) {
        // It tumbles, so it is seen from the side now and then.
        let tumble = cos(in.look.z * 2.3);
        let flat = at * vec2(1.0, 0.62 * max(abs(tumble), 0.08));
        across = vec2(flat.x * turn.x - flat.y * turn.y, flat.x * turn.y + flat.y * turn.x);
        light *= 0.75 + 0.35 * abs(tumble);
    }
    let right = normalize(frame.right.xyz);
    let up = normalize(frame.up.xyz);
    let world = in.at.xyz + (right * across.x + up * across.y) * in.at.w;
    // One right before the camera would cover everything.
    let near = smoothstep(1.0, 5.0, length(in.at.xyz - frame.eye.xyz) / max(in.at.w, 1e-4));
    let glows = in.look.x > 0.0;
    let ink = in.color.a * near;
    var color = in.color.rgb * select(light, vec3(in.look.x), glows) * ink;
    if (frame.ahead.w > 0.0) {
        let clear = clearness(length(world - frame.eye.xyz));
        // Light only gets weaker. Dust turns into haze.
        color = select(fogged(color, world, ink), color * clear, glows);
    }
    if (frame.height_fog_cfg.x > 1e-6) {
        let hf = eval_clear_height_fog(world);
        color = select(color * hf.a + hf.rgb * ink, color * hf.a, glows);
    }
    return SparkOut(frame.view_projection * vec4(world, 1.0), at, vec4(color, select(ink, 0.0, glows)), in.look.y);
}

@fragment
fn spark_fs(in: SparkOut) -> @location(0) vec4<f32> {
    if (in.shape == FLAKE) {
        return in.color;
    }
    let out = dot(in.at, in.at);
    var ink = max(1.0 - out, 0.0);
    ink = ink * ink;
    if (in.shape == STAR) {
        let arms = max(1.0 - sqrt(abs(in.at.x)) - sqrt(abs(in.at.y)), 0.0);
        ink = min(arms * 2.2 + ink * ink * ink * 0.35, 1.0);
    }
    return in.color * ink;
}

// Depth-only pass for visible particle sparks, run after SSR/fog and before PostFX
// so DoF keeps particles at the focus plane sharp instead of smearing them as sky.
@fragment
fn spark_depth_fs(in: SparkOut) {
    if (in.shape != FLAKE) {
        let out = dot(in.at, in.at);
        var ink = max(1.0 - out, 0.0);
        ink = ink * ink;
        if (in.shape == STAR) {
            let arms = max(1.0 - sqrt(abs(in.at.x)) - sqrt(abs(in.at.y)), 0.0);
            ink = min(arms * 2.2 + ink * ink * ink * 0.35, 1.0);
        }
        if (ink <= 0.02) {
            discard;
        }
    }
    if (max(max(in.color.r, in.color.g), max(in.color.b, in.color.a)) <= 0.005) {
        discard;
    }
}
