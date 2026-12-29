// What lamps, spots and glowing panels can't reach. It goes with `lights.wgsl`, and needs a
// `shadow_sampler`. `lamps.rs` has the same numbers.

struct LampView {
    // From the world to the map, with how far ahead of the lamp it is in w.
    matrix: mat4x4<f32>,
    // x: the layer of the map, or -1 when nothing is in the way there.
    map: vec4<f32>,
}

struct LampShadows {
    // For each light, x: its first view, y: how many it has, z: how strong its shadows are,
    // and w: how many samples there are to each side.
    lamps: array<vec4<f32>, 32>,
    views: array<LampView, 36>,
}

@group(0) @binding(11) var lamp_maps: texture_depth_2d_array;
@group(0) @binding(12) var<uniform> lamp_shadows: LampShadows;

// What is nearer to a lamp than this is in no map.
const LAMP_NEAR: f32 = 0.04;

// Which of the views around `light` has what is `off` from it.
fn lamp_side(light: LocalLightGpu, off: vec3<f32>) -> u32 {
    var at = off;
    if (light.color_intensity.w > 1.5) {
        let ahead = light.area_normal.xyz;
        at = vec3(dot(off, light.dir_inner.xyz), dot(off, light.extra_outer.xyz), dot(off, ahead));
    }
    let far = abs(at);
    if (far.z >= far.x && far.z >= far.y) {
        return select(5u, 0u, at.z >= 0.0);
    }
    if (far.x >= far.y) {
        return select(2u, 1u, at.x >= 0.0);
    }
    return select(4u, 3u, at.y >= 0.0);
}

// How much of the light of number `slot` gets to `world`, from 0 to 1. `n` is the way the surface
// faces without small bumps, and `dip` how far it may be sunk below where it should be.
fn lamp_reaches(
    slot: u32,
    light: LocalLightGpu,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
) -> f32 {
    let lamp = lamp_shadows.lamps[slot];
    if (lamp.z <= 0.0) {
        return 1.0;
    }
    let off = world - light.pos_range.xyz;
    let facing = dot(n, -off) / max(length(off), 1e-5);
    if (facing < select(0.01, 1e-4, dip > 0.0)) {
        return 1.0 - lamp.z;
    }
    var side = 0u;
    if (lamp.y > 1.5) {
        side = lamp_side(light, off);
        if (side >= u32(lamp.y + 0.5)) {
            return 1.0;
        }
    }
    let number = u32(lamp.x + 0.5) + side;
    let layer = i32(lamp_shadows.views[number].map.x);
    if (layer < 0) {
        return 1.0;
    }
    let matrix = lamp_shadows.views[number].matrix;

    // The width of a view one step ahead of the lamp, and what one texel covers here.
    let across = vec3(matrix[0].x, matrix[1].x, matrix[2].x);
    let upward = vec3(matrix[0].y, matrix[1].y, matrix[2].y);
    let texel = 2.0 / f32(textureDimensions(lamp_maps).x);
    let ahead = (matrix * vec4(world, 1.0)).w;
    let covers = texel * ahead / length(across);
    let tilted = sqrt(max(1.0 - facing * facing, 0.0));
    let lifted = world + n * (covers * 1.5 * tilted + 0.0005 + dip);
    let clip = matrix * vec4(lifted, 1.0);
    if (clip.w <= LAMP_NEAR) {
        return 1.0;
    }
    let at = clip.xyz / clip.w;
    let uv = vec2(at.x, -at.y) * 0.5 + 0.5;

    // On the plane of the surface, depth changes evenly across the map.
    let range = max(light.pos_range.w, LAMP_NEAR * 2.0);
    let bent = range * LAMP_NEAR / (range - LAMP_NEAR);
    let apart = min(dot(n, lifted - light.pos_range.xyz), -1e-4);
    let slope = -bent / apart * vec2(
        dot(n, across) / dot(across, across),
        -dot(n, upward) / dot(upward, upward),
    );

    let wide = i32(lamp.w + 0.5);
    let spread = texel * 0.5 * select(1.25, 2.0, wide > 1);
    var lit = 0.0;
    var all = 0.0;
    for (var y = -wide; y <= wide; y++) {
        for (var x = -wide; x <= wide; x++) {
            let weight = f32((wide + 1 - abs(x)) * (wide + 1 - abs(y)));
            let offset = vec2(f32(x), f32(y)) * spread;
            var depth = at.z + dot(slope, offset) * 2.0;
            if (dip > 0.0) {
                // What is bent is in front of its plane nowhere.
                depth = min(depth, at.z);
            }
            lit += weight * textureSampleCompareLevel(
                lamp_maps,
                shadow_sampler,
                uv + offset,
                layer,
                saturate(depth),
            );
            all += weight;
        }
    }
    return mix(1.0, lit / all, lamp.z);
}
