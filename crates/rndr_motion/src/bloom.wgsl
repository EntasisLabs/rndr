// Light that spills over from what is brighter than white.

struct Step {
    // Size of a texel of `source`.
    texel: vec2<f32>,
    // How bright counts, for the first step.
    least: f32,
    // How much of it to keep, for the first step and on the way back up.
    times: f32,
}
@group(0) @binding(0) var<uniform> pace: Step;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;

struct Out { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex
fn all_vs(@builtin(vertex_index) i: u32) -> Out {
    let at = vec2(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return Out(vec4(at, 0.0, 1.0), vec2(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

fn four(uv: vec2<f32>, apart: f32) -> vec3<f32> {
    let d = pace.texel * apart;
    return (textureSampleLevel(source, smooth_sampler, uv + vec2(-d.x, -d.y), 0.0).rgb
        + textureSampleLevel(source, smooth_sampler, uv + vec2(d.x, -d.y), 0.0).rgb
        + textureSampleLevel(source, smooth_sampler, uv + vec2(-d.x, d.y), 0.0).rgb
        + textureSampleLevel(source, smooth_sampler, uv + vec2(d.x, d.y), 0.0).rgb) * 0.25;
}

// Each sample is the middle of four texels, so this sees all sixteen.
@fragment
fn bright_fs(in: Out) -> @location(0) vec4<f32> {
    let color = four(in.uv, 1.0);
    let most = max(color.r, max(color.g, color.b));
    let over = max(most - pace.least, 0.0);
    return vec4(color * min(over / max(most, 1e-4), 1.0) * pace.times, 1.0);
}

@fragment
fn smaller_fs(in: Out) -> @location(0) vec4<f32> {
    let middle = textureSampleLevel(source, smooth_sampler, in.uv, 0.0).rgb;
    return vec4(middle * 0.5 + four(in.uv, 1.0) * 0.5, 1.0);
}

@fragment
fn larger_fs(in: Out) -> @location(0) vec4<f32> {
    return vec4(four(in.uv, 0.75) * pace.times, 1.0);
}
