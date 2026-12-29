// Four-cascade stabilized shadow map sampling and debug visualization.
// Designed to be concatenated into `viewport.wgsl` in Phase 2.
//
// `CsmData` uniform layout (84 f32s = 336 bytes, 16-byte aligned):
// - floats  0..64 (bytes   0..256): `matrices: array<mat4x4<f32>, 4>` (world -> light clip, z in [0, 1])
// - floats 64..68 (bytes 256..272): `splits: vec4<f32>` (positive view-space far depth per cascade)
// - floats 68..84 (bytes 272..336): `params: array<vec4<f32>, 4>` ([enabled, apart_uv, texel_world, slope])

const CSM_CASCADE_COUNT: i32 = 4;
// Fraction of each cascade's depth span blended into the next cascade.
const CSM_BLEND_FRACTION: f32 = 0.1;

struct CsmData {
    matrices: array<mat4x4<f32>, 4>,
    splits: vec4<f32>,
    params: array<vec4<f32>, 4>,
}

fn csm_matrix(csm: CsmData, cascade: i32) -> mat4x4<f32> {
    switch (cascade) {
        case 0: { return csm.matrices[0]; }
        case 1: { return csm.matrices[1]; }
        case 2: { return csm.matrices[2]; }
        default: { return csm.matrices[3]; }
    }
}

fn csm_param(csm: CsmData, cascade: i32) -> vec4<f32> {
    switch (cascade) {
        case 0: { return csm.params[0]; }
        case 1: { return csm.params[1]; }
        case 2: { return csm.params[2]; }
        default: { return csm.params[3]; }
    }
}

fn csm_split(csm: CsmData, cascade: i32) -> f32 {
    switch (cascade) {
        case 0: { return csm.splits.x; }
        case 1: { return csm.splits.y; }
        case 2: { return csm.splits.z; }
        default: { return csm.splits.w; }
    }
}

fn csm_cascade_tint(cascade: i32) -> vec3<f32> {
    switch (cascade) {
        case 0: { return vec3<f32>(1.0, 0.25, 0.25); }
        case 1: { return vec3<f32>(0.25, 1.0, 0.35); }
        case 2: { return vec3<f32>(0.25, 0.55, 1.0); }
        default: { return vec3<f32>(1.0, 0.9, 0.25); }
    }
}

// Samples a single cascade using normal-offset + slope-scaled bias and a 5x5
// tent-weighted PCF kernel. Uses `textureSampleCompareLevel` so it is valid in
// non-uniform control flow and on WebGL2.
fn sample_cascade(
    shadow_map: texture_depth_2d_array,
    shadow_sampler: sampler_comparison,
    csm: CsmData,
    light_dir: vec3<f32>,
    cascade: i32,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
) -> f32 {
    let param = csm_param(csm, cascade);
    if (param.x < 0.5) {
        return 1.0;
    }
    let facing = dot(n, light_dir);
    // Round surfaces darken gradually, so avoid a hard terminator cut.
    if (facing < select(0.01, 1e-4, dip > 0.0)) {
        return 0.0;
    }

    let apart = param.y;
    let texel = param.z;
    let slope_scale = param.w;
    let matrix = csm_matrix(csm, cascade);

    // Lift off the surface along the normal proportional to cascade texel size
    // and grazing angle to prevent shadow acne without peter-panning.
    let sin_theta = sqrt(max(1.0 - facing * facing, 0.0));
    let lifted = world + n * (texel * 1.5 * sin_theta + 0.0005 + dip);
    let at = matrix * vec4<f32>(lifted, 1.0);

    // Keep the full 5x5 PCF footprint inside [0, 1] UV bounds.
    let limit = max(1.0 - apart * 4.0, 0.0);
    if (max(abs(at.x), abs(at.y)) >= limit || at.z <= 0.0) {
        return 1.0;
    }
    let uv = vec2<f32>(at.x, -at.y) * 0.5 + 0.5;

    // Follow the tilted surface plane across PCF taps to eliminate self-shadowing.
    let tilt = (matrix * vec4<f32>(n, 0.0)).xyz;
    let slope = vec2<f32>(-tilt.x, tilt.y) * (2.0 * slope_scale / min(tilt.z, -1e-6));

    var lit = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let weight = f32((3 - abs(x)) * (3 - abs(y)));
            let offset = vec2<f32>(f32(x), f32(y)) * apart;
            var depth = at.z + dot(slope, offset);
            if (dip > 0.0) {
                // Curved triangles bend away from their tangent plane; never push
                // depth past the lifted reference point.
                depth = min(depth, at.z);
            }
            lit += weight * textureSampleCompareLevel(
                shadow_map,
                shadow_sampler,
                uv + offset,
                cascade,
                saturate(depth),
            );
        }
    }
    return lit / 81.0;
}

// Selects the cascade covering positive `view_depth` and smoothly blends across
// the last 10% of each cascade into the next cascade to hide split seams.
fn sunlight_csm(
    shadow_map: texture_depth_2d_array,
    shadow_sampler: sampler_comparison,
    csm: CsmData,
    light_dir: vec3<f32>,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    view_depth: f32,
) -> f32 {
    if (csm.params[0].x < 0.5 || view_depth <= 0.0 || view_depth > csm.splits.w) {
        return 1.0;
    }

    var idx = 3;
    var prev_split = csm.splits.z;
    if (view_depth <= csm.splits.x) {
        idx = 0;
        prev_split = 0.0;
    } else if (view_depth <= csm.splits.y) {
        idx = 1;
        prev_split = csm.splits.x;
    } else if (view_depth <= csm.splits.z) {
        idx = 2;
        prev_split = csm.splits.y;
    }

    let primary = sample_cascade(
        shadow_map,
        shadow_sampler,
        csm,
        light_dir,
        idx,
        world,
        n,
        dip,
    );

    if (idx < CSM_CASCADE_COUNT - 1) {
        let next_idx = idx + 1;
        if (csm_param(csm, next_idx).x > 0.5) {
            let curr_split = csm_split(csm, idx);
            let span = max(curr_split - prev_split, 1e-4);
            let blend_start = curr_split - span * CSM_BLEND_FRACTION;
            if (view_depth > blend_start) {
                let factor = smoothstep(blend_start, curr_split, view_depth);
                let secondary = sample_cascade(
                    shadow_map,
                    shadow_sampler,
                    csm,
                    light_dir,
                    next_idx,
                    world,
                    n,
                    dip,
                );
                return mix(primary, secondary, factor);
            }
        }
    }

    return primary;
}

// Self-contained Interleaved Gradient Noise in [0, 1) for PCSS disk rotation.
fn csm_ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

// Golden-angle Vogel disk sample offset in the unit circle.
fn csm_vogel_disk(index: u32, count: u32, phi: f32) -> vec2<f32> {
    let r = sqrt((f32(index) + 0.5) / f32(count));
    let theta = f32(index) * 2.39996323 + phi;
    return vec2<f32>(cos(theta), sin(theta)) * r;
}

// Contact-hardening Percentage-Closer Soft Shadows (PCSS) for a single cascade:
//   1. 8-tap IGN-rotated blocker search using `textureLoad` (zero extra samplers)
//   2. Distance-proportional penumbra radius scaled by `penumbra_scale`
//   3. 16-tap IGN-rotated Vogel-disk PCF using `textureSampleCompareLevel`
fn sample_cascade_pcss(
    shadow_map: texture_depth_2d_array,
    shadow_sampler: sampler_comparison,
    csm: CsmData,
    light_dir: vec3<f32>,
    cascade: i32,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    penumbra_scale: f32,
    clip_xy: vec2<f32>,
) -> f32 {
    let param = csm_param(csm, cascade);
    if (param.x < 0.5) {
        return 1.0;
    }
    let facing = dot(n, light_dir);
    if (facing < select(0.01, 1e-4, dip > 0.0)) {
        return 0.0;
    }

    let apart = param.y;
    let texel = param.z;
    let slope_scale = param.w;
    let matrix = csm_matrix(csm, cascade);

    let sin_theta = sqrt(max(1.0 - facing * facing, 0.0));
    let lifted = world + n * (texel * 1.5 * sin_theta + 0.0005 + dip);
    let at = matrix * vec4<f32>(lifted, 1.0);

    let max_disk = clamp(apart * (3.0 + penumbra_scale * 4.5), apart * 2.0, apart * 10.0);
    let limit = max(1.0 - max_disk * 2.0, 0.0);
    if (max(abs(at.x), abs(at.y)) >= limit || at.z <= 0.0) {
        return 1.0;
    }
    let uv = vec2<f32>(at.x, -at.y) * 0.5 + 0.5;
    let tilt = (matrix * vec4<f32>(n, 0.0)).xyz;
    let slope = vec2<f32>(-tilt.x, tilt.y) * (2.0 * slope_scale / min(tilt.z, -1e-6));

    let map_dims = vec2<i32>(textureDimensions(shadow_map));
    let max_coord = max(map_dims - vec2<i32>(1), vec2<i32>(0));
    let phi = csm_ign(clip_xy) * 6.2831853;

    // Step 1: Blocker search via `textureLoad`.
    let search_uv = clamp(apart * (2.5 + penumbra_scale * 3.0), apart * 1.5, max_disk);
    var blocker_sum = 0.0;
    var blocker_count = 0u;
    for (var i = 0u; i < 8u; i += 1u) {
        let offset = csm_vogel_disk(i, 8u, phi) * search_uv;
        let sample_uv = clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(0.999999));
        let coord = clamp(vec2<i32>(sample_uv * vec2<f32>(map_dims)), vec2<i32>(0), max_coord);
        let occluder_z = textureLoad(shadow_map, coord, cascade, 0);
        var receiver_z = at.z + dot(slope, offset);
        if (dip > 0.0) {
            receiver_z = min(receiver_z, at.z);
        }
        if (occluder_z < receiver_z) {
            blocker_sum += occluder_z;
            blocker_count += 1u;
        }
    }
    if (blocker_count == 0u) {
        return 1.0;
    }

    // Step 2: Contact-hardening penumbra radius estimation.
    let avg_blocker = blocker_sum / f32(blocker_count);
    let dist_from_blocker = max(at.z - avg_blocker, 0.0);
    let filter_uv = clamp(
        apart * 0.85 + dist_from_blocker * penumbra_scale * 0.45,
        apart * 0.85,
        max_disk,
    );

    // Step 3: 16-tap rotated Vogel-disk PCF.
    var lit = 0.0;
    for (var i = 0u; i < 16u; i += 1u) {
        let offset = csm_vogel_disk(i, 16u, phi + 0.785398) * filter_uv;
        var depth = at.z + dot(slope, offset);
        if (dip > 0.0) {
            depth = min(depth, at.z);
        }
        lit += textureSampleCompareLevel(
            shadow_map,
            shadow_sampler,
            uv + offset,
            cascade,
            saturate(depth),
        );
    }
    return lit / 16.0;
}

// Quality-aware CSM entry point. When `penumbra_scale <= 0.001` (the RNDR Fold
// default), delegates directly to `sunlight_csm` for bit-identical results.
fn sunlight_csm_quality(
    shadow_map: texture_depth_2d_array,
    shadow_sampler: sampler_comparison,
    csm: CsmData,
    light_dir: vec3<f32>,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    view_depth: f32,
    penumbra_scale: f32,
    clip_xy: vec2<f32>,
) -> f32 {
    if (penumbra_scale <= 0.001) {
        return sunlight_csm(shadow_map, shadow_sampler, csm, light_dir, world, n, dip, view_depth);
    }
    if (csm.params[0].x < 0.5 || view_depth <= 0.0 || view_depth > csm.splits.w) {
        return 1.0;
    }

    var idx = 3;
    var prev_split = csm.splits.z;
    if (view_depth <= csm.splits.x) {
        idx = 0;
        prev_split = 0.0;
    } else if (view_depth <= csm.splits.y) {
        idx = 1;
        prev_split = csm.splits.x;
    } else if (view_depth <= csm.splits.z) {
        idx = 2;
        prev_split = csm.splits.y;
    }

    let primary = sample_cascade_pcss(
        shadow_map,
        shadow_sampler,
        csm,
        light_dir,
        idx,
        world,
        n,
        dip,
        penumbra_scale,
        clip_xy,
    );

    if (idx < CSM_CASCADE_COUNT - 1) {
        let next_idx = idx + 1;
        if (csm_param(csm, next_idx).x > 0.5) {
            let curr_split = csm_split(csm, idx);
            let span = max(curr_split - prev_split, 1e-4);
            let blend_start = curr_split - span * CSM_BLEND_FRACTION;
            if (view_depth > blend_start) {
                let factor = smoothstep(blend_start, curr_split, view_depth);
                let secondary = sample_cascade_pcss(
                    shadow_map,
                    shadow_sampler,
                    csm,
                    light_dir,
                    next_idx,
                    world,
                    n,
                    dip,
                    penumbra_scale,
                    clip_xy,
                );
                return mix(primary, secondary, factor);
            }
        }
    }

    return primary;
}

// UE5-style debug tint per cascade (Red, Green, Blue, Yellow), blended smoothly
// across the 10% transition band for `ViewMode::Cascades`.
fn cascade_debug_tint(csm: CsmData, view_depth: f32) -> vec3<f32> {
    if (csm.params[0].x < 0.5 || view_depth <= 0.0 || view_depth > csm.splits.w) {
        return vec3<f32>(0.6, 0.6, 0.6);
    }

    var idx = 3;
    var prev_split = csm.splits.z;
    if (view_depth <= csm.splits.x) {
        idx = 0;
        prev_split = 0.0;
    } else if (view_depth <= csm.splits.y) {
        idx = 1;
        prev_split = csm.splits.x;
    } else if (view_depth <= csm.splits.z) {
        idx = 2;
        prev_split = csm.splits.y;
    }

    let tint = csm_cascade_tint(idx);
    if (idx < CSM_CASCADE_COUNT - 1) {
        let next_idx = idx + 1;
        if (csm_param(csm, next_idx).x > 0.5) {
            let curr_split = csm_split(csm, idx);
            let span = max(curr_split - prev_split, 1e-4);
            let blend_start = curr_split - span * CSM_BLEND_FRACTION;
            if (view_depth > blend_start) {
                let factor = smoothstep(blend_start, curr_split, view_depth);
                return mix(tint, csm_cascade_tint(next_idx), factor);
            }
        }
    }
    return tint;
}
