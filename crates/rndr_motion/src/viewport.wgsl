// Main 3D PBR + IBL + 4-Cascade CSM + GTAO + ViewMode viewport shader.
// Concatenated after `csm.wgsl` and `tonemap.wgsl`, and before `sky.wgsl`.

struct Frame {
    view_projection: mat4x4<f32>,
    // Negative row 2 of the camera view matrix: dot(view_z_row, vec4(world, 1.0)) is positive view depth.
    view_z_row: vec4<f32>,
    // xyz camera position. w: 1 when the floor has lines.
    eye: vec4<f32>,
    // xyz toward the light, w ambient.
    light: vec4<f32>,
    // rgb linear, premultiplied by intensity. w: 1 when canvas texels are
    // sRGB-encoded and the sampler did not decode them.
    light_color: vec4<f32>,
    // 4-cascade stabilized directional shadow data (84 floats).
    csm: CsmData,
    // xy viewport pixel dimensions, z ao_strength, w view_mode (0..7).
    render_cfg: vec4<f32>,
    // Half of what is seen one unit ahead, to the right and up, and the way ahead.
    // w: how bright the sun's disc is, how much light is around it, and how fast
    // things fade into the air.
    right: vec4<f32>,
    up: vec4<f32>,
    ahead: vec4<f32>,
    // Colours of the sky. w: stars, and clouds.
    top: vec4<f32>,
    horizon: vec4<f32>,
    // w: 1 when it goes on to the horizon, and 0 out in space.
    ground: vec4<f32>,
    // w: the cosine of how far the sun's edge is from its middle.
    sun: vec4<f32>,
    // The ambient light from above and from below. w: 1 when there is a sky,
    // and how soon its colour changes above the horizon.
    sky_light: vec4<f32>,
    ground_light: vec4<f32>,
    // Exponential height fog parameters for clear surfaces & sparks:
    // x = density (<= 0 disables), y = height_falloff, z = base_height, w = max fog distance.
    height_fog_cfg: vec4<f32>,
    // rgb = linear fog colour, w = forward sun in-scattering strength.
    height_fog_color: vec4<f32>,
    // rgb = linear sun radiance, w = Henyey-Greenstein anisotropy g.
    height_fog_sun: vec4<f32>,
    // x = opt-in PCSS contact-hardening soft penumbra scale (0.0 keeps Fold 5x5 PCF),
    // y = opt-in screen-space contact shadow strength (0.0 disables), zw = reserved.
    quality_cfg: vec4<f32>,
}

// Group 0 for shaded rendering: Frame + 4-cascade shadow array + Sky IBL + GTAO.
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var ibl_irradiance: texture_cube<f32>;
@group(0) @binding(4) var ibl_prefiltered: texture_cube<f32>;
@group(0) @binding(5) var ibl_brdf_lut: texture_2d<f32>;
@group(0) @binding(6) var ibl_sampler: sampler;
@group(0) @binding(7) var ibl_lut_sampler: sampler;
@group(0) @binding(8) var gtao_map: texture_2d<f32>;
@group(0) @binding(9) var gtao_sampler: sampler;

// Group 0 for depth-only and 1x G-buffer prepass (CSM cascades, GTAO, SSR, Fog).
struct PassView {
    view_projection: mat4x4<f32>,
    eye: vec4<f32>,
}
@group(0) @binding(0) var<uniform> pass_view: PassView;

// Group 1 for face canvases and 3D PBR painted textures on shapes and made forms.
@group(1) @binding(0) var canvas: texture_2d<f32>;
@group(1) @binding(1) var canvas_sampler: sampler;
@group(1) @binding(2) var paint_mr: texture_2d<f32>;
@group(1) @binding(3) var paint_normal: texture_2d<f32>;

const VIEW_LIT: u32 = 0u;
const VIEW_UNLIT: u32 = 1u;
const VIEW_CLAY: u32 = 2u;
const VIEW_NORMALS: u32 = 3u;
const VIEW_MATERIAL: u32 = 4u;
const VIEW_AO: u32 = 5u;
const VIEW_CASCADES: u32 = 6u;
const VIEW_WIREFRAME: u32 = 7u;

const IBL_MAX_LOD: f32 = 4.0;
const GLOW: f32 = 3.2;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

// Positive camera view-space depth for a world-space point.
fn view_depth_of(world: vec3<f32>) -> f32 {
    return dot(frame.view_z_row, vec4<f32>(world, 1.0));
}

// Screen-space GTAO (.x) and contact shadow sun visibility (.y) in [0, 1].
fn sample_gtao_contact(clip_xy: vec2<f32>) -> vec2<f32> {
    let uv = clamp(clip_xy / max(frame.render_cfg.xy, vec2<f32>(1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    return textureSampleLevel(gtao_map, gtao_sampler, uv, 0.0).rg;
}

// Screen-space GTAO lookup in [0, 1].
fn sample_gtao(clip_xy: vec2<f32>) -> f32 {
    return sample_gtao_contact(clip_xy).x;
}

// Trowbridge-Reitz GGX normal distribution function.
fn d_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-6);
}

// Height-correlated Smith-GGX geometry function (Schlick-GGX direct lighting).
fn g_smith(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    let gv = n_dot_v / (n_dot_v * (1.0 - k) + k);
    let gl = n_dot_l / (n_dot_l * (1.0 - k) + k);
    return gv * gl;
}

// Schlick Fresnel approximation.
fn f_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * f;
}

// Roughness-aware Schlick Fresnel for IBL ambient reflection.
fn f_schlick_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let f = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0) * f;
}

// Screen-space anti-aliased wireframe factor from triangle barycentric coordinates
// and their top-level screen-space derivatives (`fwidth(bary)`).
fn wireframe_edge(bary: vec3<f32>, bary_fw: vec3<f32>) -> f32 {
    if (bary.x + bary.y + bary.z < 0.5) {
        return 0.0;
    }
    let a3 = smoothstep(vec3<f32>(0.0), max(bary_fw * 1.35, vec3<f32>(1e-5)), bary);
    return 1.0 - min(a3.x, min(a3.y, a3.z));
}

struct PbrSurface {
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    clearcoat: f32,
    ao: f32,
    emissive: vec3<f32>,
    opacity: f32,
    shine: f32,
    unlit: bool,
    // What light does in it, one of the STUFF numbers.
    stuff: u32,
    // The way strands of hair go, from the root to the tip.
    strand: vec3<f32>,
    // The way it faces without small bumps, for shadows.
    even: vec3<f32>,
}

// What light does in a material. `Stuff` in model/pbr.rs has the same numbers.
const STUFF_PLAIN = 0u;
const STUFF_SKIN = 1u;
const STUFF_HAIR = 2u;
const STUFF_EYE = 3u;
const STUFF_CLOTH = 4u;

// How much of the sun each colour gets from skin that faces it by `n_dot_l`. Light goes in and
// comes out a bit further, red the furthest, so edges of shadows are red.
fn skin_diffuse(n_dot_l: f32, reaches: f32, open: f32) -> vec3<f32> {
    let around = vec3<f32>(0.30, 0.12, 0.07);
    let lit = max(vec3<f32>(n_dot_l) + around, vec3<f32>(0.0)) / (vec3<f32>(1.0) + around);
    let shaded = pow(vec3<f32>(reaches), vec3<f32>(0.55, 0.95, 1.15));
    // The map has the side that faces away in its own shadow, where a bit still gets to.
    let edge = exp(-n_dot_l * n_dot_l * 14.0) * open;
    return lit * max(shaded, vec3<f32>(0.24, 0.05, 0.025) * edge);
}

// How much of the sun gets to skin. Light spreads in it, so edges of shadows are wider there
// than on anything else, and its own flat triangles don't shade it.
fn sunlight_in_skin(l: vec3<f32>, world: vec3<f32>, n: vec3<f32>, dip: f32, v_depth: f32) -> f32 {
    let a = normalize(cross(n, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
    let b = cross(n, a);
    // To be lit it has to face the sun, but how much is up to the light in it.
    let facing = normalize(n + l * max(0.12 - dot(n, l), 0.0));
    let lifted = world + n * 0.0020;
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let side = vec2<f32>(f32(i % 2), f32(i / 2)) * 2.0 - 1.0;
        let at = lifted + (a * side.x + b * side.y) * 0.0032;
        sum += sunlight_csm(shadow_map, shadow_sampler, frame.csm, l, at, facing, dip, v_depth);
    }
    return sum * 0.25;
}

fn bell(wide: f32, x: f32) -> f32 {
    return exp(-0.5 * x * x / (wide * wide)) / (2.50662827 * wide);
}

fn hair_fresnel(cos_theta: f32) -> f32 {
    return 0.0465 + 0.9535 * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

// Light from `l` that strands of `color` send to `v`: what they mirror, what comes through them,
// and what is mirrored inside. After "Physically Based Hair Shading in Unreal" by Brian Karis.
fn hair_light(
    color: vec3<f32>,
    roughness: f32,
    strand: vec3<f32>,
    n: vec3<f32>,
    l: vec3<f32>,
    v: vec3<f32>,
    reaches: f32,
) -> vec3<f32> {
    let v_dot_l = dot(v, l);
    let sin_l = clamp(dot(strand, l), -1.0, 1.0);
    let sin_v = clamp(dot(strand, v), -1.0, 1.0);
    let cos_d = cos(0.5 * abs(asin(sin_v) - asin(sin_l)));
    let across_l = l - sin_l * strand;
    let across_v = v - sin_v * strand;
    let cos_phi = dot(across_l, across_v)
        / sqrt(dot(across_l, across_l) * dot(across_v, across_v) + 1e-4);
    let half_phi = sqrt(clamp(0.5 + 0.5 * cos_phi, 0.0, 1.0));
    let a = max(roughness * roughness, 0.03);
    let both = sin_l + sin_v;

    // Mirrored by the outside, which has the colour of the light.
    let tilt = -0.07;
    let shift = 2.0 * tilt
        * (cos(tilt) * half_phi * sqrt(max(1.0 - sin_v * sin_v, 0.0)) + sin(tilt) * sin_v);
    let mirror = bell(a * 1.41421356 * max(half_phi, 0.2), both - shift) * 0.25 * half_phi
        * hair_fresnel(sqrt(clamp(0.5 + 0.5 * v_dot_l, 0.0, 1.0)));

    // Through it, when the light is behind.
    let bend = 1.0 / (1.19 / cos_d + 0.36 * cos_d);
    let off = half_phi * (1.0 + bend * (0.6 - 0.8 * cos_phi));
    let f_through = 1.0 - hair_fresnel(cos_d * sqrt(max(1.0 - off * off, 0.0)));
    let tint_through = pow(color, vec3<f32>(0.5 * sqrt(max(1.0 - off * off * bend * bend, 0.0)) / cos_d));
    let through = bell(a * 0.5 + 0.05, both - 0.035) * exp(-3.65 * cos_phi - 3.98)
        * f_through * f_through * tint_through;

    // Mirrored by the inside, which has the colour of the hair.
    let f_inside = hair_fresnel(cos_d * 0.5);
    let inside = bell(a * 2.0, both - 0.14) * exp(17.0 * cos_phi - 16.78)
        * (1.0 - f_inside) * (1.0 - f_inside) * f_inside * pow(color, vec3<f32>(0.8 / cos_d));

    // What goes from one strand to the next.
    let luma = max(dot(color, vec3<f32>(0.3, 0.59, 0.11)), 1e-3);
    let faces = normalize(mix(n, normalize(across_v + vec3<f32>(1e-4)), 0.25));
    let wrapped = clamp((dot(faces, l) + 0.55) / 1.55, 0.0, 1.0);
    let deep = pow(color / luma, vec3<f32>(1.0 - reaches));
    let between = mix(color, sqrt(color), 0.25) * deep * wrapped * 0.62;

    return ((vec3<f32>(mirror) + inside) * PI + through * PI + between) * max(reaches, 0.0);
}

// Small bumps of something at `at`, as how far the way it faces goes to the sides.
fn bumps(at: vec2<f32>) -> vec2<f32> {
    let cell = floor(at);
    let f = fract(at);
    let s = f * f * (3.0 - 2.0 * f);
    let a = grain2(cell);
    let b = grain2(cell + vec2<f32>(1.0, 0.0));
    let c = grain2(cell + vec2<f32>(0.0, 1.0));
    let d = grain2(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y) * 2.0 - 1.0;
}

fn grain2(cell: vec2<f32>) -> vec2<f32> {
    var p = fract(vec3<f32>(cell.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.xx + p.yz) * p.zy);
}

// What is too small for a picture: pores of skin, and threads of cloth. It is left out where a
// pixel is too large to show it.
fn fine_normal(stuff: u32, uv: vec2<f32>, n: vec3<f32>, t: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let pixel = max(length(dpdx(uv)), length(dpdy(uv)));
    if (stuff == STUFF_SKIN) {
        let shows = 1.0 - smoothstep(0.35, 1.3, pixel * 1500.0);
        let by = bumps(uv * 1500.0) * 0.55 + bumps(uv * 700.0 + 7.0) * 0.45;
        return normalize(n + (t * by.x + b * by.y) * 0.11 * shows);
    }
    if (stuff == STUFF_CLOTH) {
        let shows = 1.0 - smoothstep(0.12, 0.45, pixel * 1400.0);
        let turned = vec2<f32>(uv.x + uv.y, uv.x - uv.y) * 1400.0;
        let thread = vec2<f32>(sin(turned.x * PI), sin(turned.y * PI));
        let by = (thread * 0.7 + bumps(uv * 420.0) * 0.5);
        return normalize(n + (t * by.x + b * by.y) * 0.16 * shows);
    }
    return n;
}

// Optional glTF 2.0 PBR extensions (KHR_materials_clearcoat roughness,
// KHR_materials_anisotropy, KHR_materials_sheen, extras.rndr_subsurface).
struct PbrExt {
    clearcoat_roughness: f32,
    has_clearcoat_ext: bool,
    anisotropy_strength: f32,
    anisotropy_rotation: f32,
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
    sheen_color: vec3<f32>,
    sheen_roughness: f32,
    subsurface_color: vec3<f32>,
    subsurface_strength: f32,
    subsurface_extent: f32,
    skip_lightmap: bool,
}

fn default_pbr_ext() -> PbrExt {
    return PbrExt(
        0.08,
        false,
        0.0,
        0.0,
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
        vec3<f32>(0.0),
        0.0,
        vec3<f32>(0.0),
        0.0,
        0.0,
        false,
    );
}

// Burley / glTF KHR_materials_anisotropy GGX normal distribution function.
fn d_ggx_aniso(n_dot_h: f32, t_dot_h: f32, b_dot_h: f32, at: f32, ab: f32) -> f32 {
    let a2 = at * ab;
    let f = vec3<f32>(ab * t_dot_h, at * b_dot_h, a2 * n_dot_h);
    let w2 = a2 / max(dot(f, f), 1e-6);
    return a2 * w2 * w2 / PI;
}

// Height-correlated Smith-GGX visibility term for anisotropic microfacets.
fn v_smith_ggx_aniso(
    n_dot_v: f32,
    n_dot_l: f32,
    t_dot_v: f32,
    b_dot_v: f32,
    t_dot_l: f32,
    b_dot_l: f32,
    at: f32,
    ab: f32,
) -> f32 {
    let lambda_v = n_dot_l * length(vec3<f32>(at * t_dot_v, ab * b_dot_v, n_dot_v));
    let lambda_l = n_dot_v * length(vec3<f32>(at * t_dot_l, ab * b_dot_l, n_dot_l));
    return 0.5 / max(lambda_v + lambda_l, 1e-5);
}

// Estevez & Kulla (2017) Charlie inverted-Gaussian NDF for cloth / velvet sheen.
fn d_charlie(n_dot_h: f32, sheen_roughness: f32) -> f32 {
    let r = clamp(sheen_roughness, 0.05, 1.0);
    let inv_r = 1.0 / (r * r);
    let cos2h = n_dot_h * n_dot_h;
    let sin2h = max(1.0 - cos2h, 0.0078125);
    return (2.0 + inv_r) * pow(sin2h, inv_r * 0.5) / (2.0 * PI);
}

// Neubelt & Pettineo (2013) smooth visibility term for Charlie cloth sheen.
fn v_neubelt(n_dot_v: f32, n_dot_l: f32) -> f32 {
    return 1.0 / max(4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v), 1e-4);
}

// Full Cook-Torrance GGX PBR + Sky IBL + 4-Cascade CSM + GTAO + ViewMode shading.
fn shade_pbr(
    mat: PbrSurface,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    clip_xy: vec2<f32>,
    bary: vec3<f32>,
    bary_fw: vec3<f32>,
) -> vec4<f32> {
    return shade_pbr_ext(mat, default_pbr_ext(), world, n, dip, clip_xy, bary, bary_fw);
}

// Extended PBR shading supporting KHR_materials_clearcoat roughness,
// KHR_materials_anisotropy, KHR_materials_sheen (Charlie), dual-lobe subsurface
// scattering, local SH/reflection probes, and opt-in PCSS soft penumbra shadows.
// When `ext` is default, `local_probes` is empty, and `frame.quality_cfg.x <= 0.001`,
// every default RNDR Fold branch executes bit-identical math.
fn shade_pbr_ext(
    mat: PbrSurface,
    ext: PbrExt,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    clip_xy: vec2<f32>,
    bary: vec3<f32>,
    bary_fw: vec3<f32>,
) -> vec4<f32> {
    let mode = u32(frame.render_cfg.w + 0.5);
    let v_depth = view_depth_of(world);
    let ao_contact = select(vec2<f32>(1.0), sample_gtao_contact(clip_xy), mat.opacity >= 0.995);
    let ss_ao = ao_contact.x;
    let contact_vis = ao_contact.y;
    var lm = SceneLightmapOut(vec3<f32>(0.0), 1.0, 0.0);
    if (!ext.skip_lightmap) {
        lm = eval_scene_lightmap(world, n, gtao_sampler);
    }
    let total_ao = mat.ao * ss_ao * lm.ao;

    if (mode == VIEW_UNLIT || mat.unlit) {
        let out_rgb = (mat.albedo + mat.emissive) * mat.opacity;
        return vec4<f32>(fogged(out_rgb, world, mat.opacity), mat.opacity);
    }
    if (mode == VIEW_NORMALS) {
        let rgb = (n * 0.5 + 0.5) * mat.opacity;
        return vec4<f32>(rgb, mat.opacity);
    }
    if (mode == VIEW_MATERIAL) {
        let rgb = vec3<f32>(total_ao, mat.roughness, mat.metallic) * mat.opacity;
        return vec4<f32>(rgb, mat.opacity);
    }
    if (mode == VIEW_AO) {
        let rgb = vec3<f32>(total_ao) * mat.opacity;
        return vec4<f32>(rgb, mat.opacity);
    }

    let l = frame.light.xyz;
    let v = normalize(frame.eye.xyz - world);
    let n_dot_v = max(dot(n, v), 1e-4);
    let n_dot_l = max(dot(n, l), 0.0);
    let h = normalize(l + v);
    let n_dot_h = max(dot(n, h), 0.0);
    let h_dot_v = max(dot(h, v), 0.0);

    var reaches: f32;
    if (mat.stuff == STUFF_SKIN) {
        reaches = sunlight_in_skin(l, world, mat.even, dip, v_depth);
    } else {
        reaches = sunlight_csm_quality(
            shadow_map,
            shadow_sampler,
            frame.csm,
            l,
            world,
            mat.even,
            dip,
            v_depth,
            frame.quality_cfg.x,
            clip_xy,
        );
    }
    if (frame.quality_cfg.y > 0.001) {
        reaches *= mix(1.0, contact_vis, frame.quality_cfg.y);
    }
    if (mat.stuff == STUFF_EYE) {
        // Lids are thin and bright, and an eye without a spark looks dead.
        reaches = mix(reaches, 1.0, 0.45);
    }

    if (mode == VIEW_CLAY) {
        let clay = vec3<f32>(0.68, 0.66, 0.63);
        let key_lit = n_dot_l * reaches;
        let rim = pow(1.0 - n_dot_v, 3.0) * 0.14;
        let hemi = mix(0.28, 0.55, 0.5 + 0.5 * n.y) * total_ao;
        let spec = pow(n_dot_h, 36.0) * 0.14 * reaches * step(0.0, n_dot_l);
        var c = clay * (hemi + key_lit * 0.85) + vec3<f32>(spec + rim * total_ao);
        return vec4<f32>(c * mat.opacity, mat.opacity);
    }

    let roughness = clamp(mat.roughness, 0.04, 1.0);
    let metallic = clamp(mat.metallic, 0.0, 1.0);
    let f0 = mix(vec3<f32>(0.04), mat.albedo, metallic);

    // Direct Cook-Torrance GGX lighting from directional sun (isotropic by default,
    // Burley/glTF anisotropic GGX when KHR_materials_anisotropy is active).
    let direct = frame.light_color.rgb * reaches;
    let lit_fade = select(step(0.0, dot(n, l)), smoothstep(0.0, 0.18, dot(n, l)), dip > 0.0);
    let f_term = f_schlick(h_dot_v, f0);
    var spec_brdf: vec3<f32>;
    var aniso_t = ext.tangent;
    var aniso_b = ext.bitangent;
    let has_aniso = ext.anisotropy_strength > 0.001;
    if (has_aniso) {
        let cs = cos(ext.anisotropy_rotation);
        let sn = sin(ext.anisotropy_rotation);
        let t_raw = ext.tangent * cs + ext.bitangent * sn;
        let t_proj = t_raw - n * dot(t_raw, n);
        aniso_t = select(ext.tangent, normalize(t_proj), dot(t_proj, t_proj) > 1e-6);
        aniso_b = normalize(cross(n, aniso_t));
        let alpha = roughness * roughness;
        let k_aniso = clamp(ext.anisotropy_strength, 0.0, 0.99);
        let at = max(mix(alpha, 1.0, k_aniso * k_aniso), 0.002);
        let ab = max(alpha * (1.0 - 0.85 * k_aniso), 0.002);
        let d_a = d_ggx_aniso(n_dot_h, dot(aniso_t, h), dot(aniso_b, h), at, ab);
        let v_a = v_smith_ggx_aniso(
            n_dot_v,
            n_dot_l,
            dot(aniso_t, v),
            dot(aniso_b, v),
            dot(aniso_t, l),
            dot(aniso_b, l),
            at,
            ab,
        );
        spec_brdf = d_a * v_a * f_term;
    } else {
        let d_term = d_ggx(n_dot_h, roughness);
        let g_term = g_smith(n_dot_v, n_dot_l, roughness);
        spec_brdf = (d_term * g_term * f_term) / max(4.0 * n_dot_v * n_dot_l, 1e-4);
    }
    // Specular energy scaled gently for matte defaults while full-strength on shiny/metallic surfaces.
    let spec_weight = clamp(max(metallic, max(mat.shine, 1.0 - roughness)), 0.0, 1.0);
    let k_d = (vec3<f32>(1.0) - f_term * spec_weight) * (1.0 - metallic);

    // Diffuse: 1.0-intensity directional light lights a white facing diffuse surface to ~1.0.
    var direct_diffuse = k_d * mat.albedo * n_dot_l * direct;
    var direct_specular = spec_brdf * n_dot_l * direct * lit_fade * mix(0.35, 1.0, spec_weight);
    if (mat.stuff == STUFF_SKIN || mat.stuff == STUFF_EYE) {
        let faces = select(dot(n, l), dot(mat.even, l), mat.stuff == STUFF_EYE);
        direct_diffuse = mat.albedo * skin_diffuse(faces, reaches, total_ao) * frame.light_color.rgb;
        // Oil on top of skin that is rough.
        let oil = d_ggx(n_dot_h, clamp(roughness * 0.62, 0.05, 1.0)) * g_smith(n_dot_v, n_dot_l, roughness);
        direct_specular = direct_specular * 0.8
            + vec3<f32>(0.25 * oil * f_term.x / max(4.0 * n_dot_v * n_dot_l, 1e-4) * n_dot_l * lit_fade) * direct;
    } else if (mat.stuff == STUFF_HAIR) {
        direct_diffuse = hair_light(mat.albedo, roughness, mat.strand, n, l, v, reaches) * frame.light_color.rgb;
        direct_specular = vec3<f32>(0.0);
    } else if (mat.stuff == STUFF_CLOTH) {
        // Fibres that stand out catch light at the edges.
        let fuzz = pow(1.0 - n_dot_v, 3.0) * (0.35 + 0.65 * clamp((dot(n, l) + 0.4) / 1.4, 0.0, 1.0));
        direct_diffuse += (mat.albedo * 0.5 + 0.03) * fuzz * 0.5 * direct;
        direct_specular *= 0.4;
    }

    if (mat.stuff == STUFF_EYE) {
        // The sun as large as a window is, in the wet front of the eye.
        let mirrors = dot(reflect(-v, n), l);
        direct_specular += frame.light_color.rgb * smoothstep(0.935, 0.965, mirrors) * reaches * 0.9;
    }

    // Opt-in Dual-Lobe Subsurface Scattering (`extras.rndr_subsurface`):
    // Lobe 1 wraps diffuse energy around the shadow terminator; Lobe 2 adds view-dependent
    // back-lit transmission for ears, horns, wing membranes, and organic flesh.
    if (ext.subsurface_strength > 0.001) {
        let sss_str = clamp(ext.subsurface_strength, 0.0, 1.0) * (1.0 - metallic);
        let extent_boost = clamp(0.45 + ext.subsurface_extent * 6.0, 0.45, 1.35);
        let wrap = 0.45 * extent_boost;
        let ndl_raw = dot(n, l);
        let wrap_lit = clamp((ndl_raw + wrap) / ((1.0 + wrap) * (1.0 + wrap)), 0.0, 1.0);
        let wrap_shadow = mix(0.28, 1.0, reaches);
        let terminator_band = exp(-ndl_raw * ndl_raw * 6.0);
        let back_dir = normalize(l + n * 0.45);
        let back_scatter = pow(clamp(dot(v, -back_dir), 0.0, 1.0), 3.0) * extent_boost;
        let sss_tint = max(ext.subsurface_color, vec3<f32>(0.0));
        let sss_lobe = (mat.albedo * wrap_lit * wrap_shadow * (0.45 + 0.55 * terminator_band)
            + sss_tint * back_scatter * (0.35 + 0.65 * reaches)) * sss_tint * sss_str;
        direct_diffuse += sss_lobe * frame.light_color.rgb * total_ao;
    }

    // Opt-in Charlie Cloth Sheen (`KHR_materials_sheen`): grazing micro-fiber velvet lobe.
    let sheen_peak = max(ext.sheen_color.r, max(ext.sheen_color.g, ext.sheen_color.b));
    if (sheen_peak > 0.001) {
        let sheen_rough = clamp(ext.sheen_roughness, 0.05, 1.0);
        let d_sh = d_charlie(n_dot_h, sheen_rough);
        let v_sh = v_neubelt(n_dot_v, n_dot_l);
        let sheen_brdf = ext.sheen_color * (d_sh * v_sh);
        let sheen_scale = 1.0 - sheen_peak * 0.35 * pow(1.0 - n_dot_v, 2.0);
        direct_diffuse *= sheen_scale;
        direct_specular = direct_specular * sheen_scale + sheen_brdf * n_dot_l * direct * lit_fade;
    }

    // Optional clearcoat second specular lobe (car paint, lacquered plastic/ceramic).
    let cc_rough = clamp(ext.clearcoat_roughness, 0.04, 1.0);
    if (mat.clearcoat > 0.001) {
        let cc_d = d_ggx(n_dot_h, cc_rough);
        let cc_g = g_smith(n_dot_v, n_dot_l, cc_rough);
        let cc_f = f_schlick(h_dot_v, vec3<f32>(0.04)).x;
        let cc_spec = (cc_d * cc_g * cc_f) / max(4.0 * n_dot_v * n_dot_l, 1e-4);
        if (ext.has_clearcoat_ext) {
            let cc_atten = 1.0 - clamp(mat.clearcoat, 0.0, 1.0) * cc_f;
            direct_diffuse *= cc_atten;
            direct_specular *= cc_atten;
        }
        direct_specular += vec3<f32>(cc_spec * n_dot_l * lit_fade * mat.clearcoat) * direct;
    }

    // Ambient + GPU-baked Sky Image-Based Lighting (split-sum GGX + multi-scattering + diffuse irradiance).
    let has_sky = frame.sky_light.w > 0.5;
    let hemi_ambient = frame.light.w * mix(frame.ground_light.rgb, frame.sky_light.rgb, 0.5 + 0.5 * n.y);
    let irrad_raw = textureSampleLevel(ibl_irradiance, ibl_sampler, n, 0.0).rgb;
    let irrad_luma = dot(irrad_raw, vec3<f32>(0.2126, 0.7152, 0.0722));
    let irrad_balanced = mix(vec3<f32>(irrad_luma), irrad_raw, 0.25);
    let diffuse_env = select(
        hemi_ambient,
        mix(hemi_ambient, irrad_balanced * max(frame.light.w * 1.15, 0.2), 0.25),
        has_sky,
    );

    let f_ibl = f_schlick_roughness(n_dot_v, f0, roughness);
    let k_d_ibl = (vec3<f32>(1.0) - f_ibl * spec_weight) * (1.0 - metallic);
    var ambient_diffuse = k_d_ibl * mat.albedo * diffuse_env * total_ao;
    if (sheen_peak > 0.001) {
        let sheen_rim = pow(1.0 - n_dot_v, 3.0) * (1.0 - 0.5 * clamp(ext.sheen_roughness, 0.05, 1.0));
        ambient_diffuse += ext.sheen_color * diffuse_env * sheen_rim * 0.65 * total_ao;
    }

    // Specular IBL reflection from prefiltered cubemap + BRDF LUT with Fdez-Aguera multi-scattering.
    var ambient_specular = vec3<f32>(0.0);
    let env_spec_active = metallic > 0.01 || mat.shine > 0.01 || mat.clearcoat > 0.01 || has_aniso || (has_sky && roughness < 0.72);
    let base_refl = reflect(-v, n);
    if (env_spec_active) {
        var refl = base_refl;
        if (has_aniso) {
            let grain_tan = cross(aniso_b, v);
            let bent_norm = normalize(mix(n, normalize(cross(grain_tan, aniso_b)), clamp(ext.anisotropy_strength, 0.0, 0.9) * 0.65));
            refl = reflect(-v, bent_norm);
        }
        var prefiltered = textureSampleLevel(ibl_prefiltered, ibl_sampler, refl, roughness * IBL_MAX_LOD).rgb;
        if (!has_sky) {
            // In sky-less studio mode, keep lower-hemisphere rough reflections even with studio ambient.
            prefiltered = mix(prefiltered, max(prefiltered, vec3<f32>(0.55)), roughness * 0.65);
        }
        let brdf = textureSampleLevel(ibl_brdf_lut, ibl_lut_sampler, vec2<f32>(n_dot_v, roughness), 0.0).rg;
        let fss_ess = f0 * brdf.x + brdf.y;
        let ems = max(1.0 - (brdf.x + brdf.y), 0.0);
        let f_avg = f0 + (vec3<f32>(1.0) - f0) / 21.0;
        let fms_ems = ems * fss_ess * f_avg / max(vec3<f32>(1.0) - f_avg * ems, vec3<f32>(1e-4));
        var spec_ao = clamp(pow(n_dot_v + total_ao, exp2(-16.0 * roughness - 1.0)) - 1.0 + total_ao, 0.0, 1.0);
        if (mat.stuff == STUFF_EYE) {
            spec_ao = max(spec_ao, 0.7);
        }
        let studio_scale = frame.light.w * mix(1.0, 1.85, metallic);
        let env_scale = select(studio_scale, 1.0, has_sky);
        let ibl_strength = select(
            max(metallic, max(mat.shine, select(0.0, 0.35, has_aniso))),
            mix(0.45, 1.0, max(metallic, max(mat.shine, 1.0 - roughness))),
            has_sky,
        );
        ambient_specular = prefiltered * (fss_ess + fms_ems) * env_scale * spec_ao * ibl_strength;
        if (mat.stuff == STUFF_HAIR) {
            // Strands mirror a ring of what is around, and most of that is hidden by others.
            ambient_specular *= (vec3<f32>(0.25) + mat.albedo * 0.5) * total_ao;
        } else if (mat.stuff == STUFF_CLOTH) {
            ambient_specular *= 0.35;
        }

        if (mat.clearcoat > 0.001) {
            let cc_pref = textureSampleLevel(ibl_prefiltered, ibl_sampler, base_refl, cc_rough * IBL_MAX_LOD).rgb;
            let cc_brdf = textureSampleLevel(ibl_brdf_lut, ibl_lut_sampler, vec2<f32>(n_dot_v, cc_rough), 0.0).rg;
            ambient_specular += cc_pref * (0.04 * cc_brdf.x + cc_brdf.y) * mat.clearcoat * max(env_scale, 0.25) * spec_ao;
        }
    }

    // Opt-in baked static scene lightmap indirect bounce irradiance (fast-path skipped when disabled or on dynamic skins).
    if (lm.weight > 0.001) {
        ambient_diffuse += k_d_ibl * mat.albedo * lm.irradiance;
    }

    // Opt-in local L1 Spherical Harmonics irradiance & parallax specular reflection probes.
    // Fast-path returns `(0, 0, 0)` immediately when `scene.probes` is empty.
    let probe = eval_local_probes(world, n, base_refl, roughness, total_ao);
    if (probe.weight > 0.001) {
        ambient_diffuse += k_d_ibl * mat.albedo * probe.diffuse * total_ao;
        ambient_specular += probe.specular * (f0 * 0.65 + vec3<f32>(0.04)) * mix(1.0, 0.25, roughness);
    }

    let local_lit = eval_local_lights(
        world,
        n,
        v,
        mat.albedo,
        metallic,
        roughness,
        mat.clearcoat,
        mat.even,
        dip,
        // As above for the sun.
        select(0.0, 0.45, mat.stuff == STUFF_EYE),
    );

    var color = ambient_diffuse + direct_diffuse + local_lit.diffuse + mat.emissive;
    let total_spec = direct_specular + ambient_specular + local_lit.specular;
    color = color * mat.opacity + total_spec * smoothstep(0.0, 0.3, mat.opacity);

    if (mode == VIEW_CASCADES) {
        let tint = cascade_debug_tint(frame.csm, v_depth);
        color = mix(color, tint * max(dot(color, vec3<f32>(0.3, 0.59, 0.11)), 0.35) * mat.opacity, 0.55);
    } else if (mode == VIEW_WIREFRAME) {
        let edge = wireframe_edge(bary, bary_fw);
        color = mix(color, vec3<f32>(0.12, 0.85, 1.0) * mat.opacity, edge * 0.85);
    }

    var out_rgb = fogged(color, world, mat.opacity);
    if (mat.opacity < 0.999 && frame.height_fog_cfg.x > 1e-6) {
        let hf = eval_clear_height_fog(world);
        out_rgb = out_rgb * hf.a + hf.rgb * mat.opacity;
    }
    return vec4<f32>(out_rgb, mat.opacity);
}

// Analytical exponential height fog for transparent geometry and sparks drawn after the
// opaque SSR + Fog composite pass. Matches `fog.wgsl::eval_height_fog`.
fn eval_clear_height_fog(world: vec3<f32>) -> vec4<f32> {
    let density = frame.height_fog_cfg.x;
    if (density <= 1e-6) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let falloff = max(frame.height_fog_cfg.y, 0.0);
    let base_height = frame.height_fog_cfg.z;
    let max_dist = frame.height_fog_cfg.w;
    let to_world = world - frame.eye.xyz;
    let raw_dist = length(to_world);
    let ray_dir = to_world / max(raw_dist, 1e-5);
    let dist = min(raw_dist, max_dist);

    let b0 = falloff * (frame.eye.y - base_height);
    let a = falloff * ray_dir.y;
    let x = a * dist;
    var tau = 0.0;
    if (abs(x) < 1e-3) {
        let peak = exp(clamp(-b0, -60.0, 20.0));
        tau = max(density * peak * dist * (1.0 - 0.5 * x + (x * x) / 6.0), 0.0);
    } else {
        let b1 = b0 + x;
        let max_exp = clamp(max(-b0, -b1), -60.0, 20.0);
        tau = max(density * exp(max_exp) * (1.0 - exp(-abs(x))) / abs(a), 0.0);
    }
    let transmittance = clamp(exp(-tau), 0.0, 1.0);
    let fog_amount = 1.0 - transmittance;
    var inscatter = max(frame.height_fog_color.rgb, vec3<f32>(0.0)) * fog_amount;
    let inscattering = max(frame.height_fog_color.w, 0.0);
    let sun_dir = frame.light.xyz;
    if (inscattering > 0.0 && dot(sun_dir, sun_dir) > 0.25) {
        let gc = clamp(frame.height_fog_sun.w, -0.99, 0.99);
        let ct = clamp(dot(ray_dir, sun_dir), -1.0, 1.0);
        let g2 = gc * gc;
        let denom = max(1.0 + g2 - 2.0 * gc * ct, 1e-4);
        let phase = (1.0 - g2) / (4.0 * PI * denom * sqrt(denom));
        inscatter += max(frame.height_fog_sun.rgb, vec3<f32>(0.0)) * (inscattering * phase * fog_amount);
    }
    return vec4<f32>(max(inscatter, vec3<f32>(0.0)), transmittance);
}

// Backwards-compatible helper used by `ground_fs` in `sky.wgsl`.
fn surface(
    albedo: vec3<f32>,
    world: vec3<f32>,
    n: vec3<f32>,
    dip: f32,
    clip_xy: vec2<f32>,
    look: vec3<f32>,
    pbr: vec3<f32>,
    bary: vec3<f32>,
    bary_fw: vec3<f32>,
) -> vec4<f32> {
    let v = normalize(frame.eye.xyz - world);
    // Glow weaker toward silhouette edges so glowing spheres keep volume.
    let emissive = albedo * look.y * GLOW * (0.3 + 0.7 * max(dot(n, v), 0.0));
    let mat = PbrSurface(
        albedo,
        pbr.x,
        pbr.y,
        pbr.z,
        1.0,
        emissive,
        look.x,
        look.z,
        false,
        STUFF_PLAIN,
        vec3<f32>(0.0, 1.0, 0.0),
        n,
    );
    return shade_pbr(mat, world, n, dip, clip_xy, bary, bary_fw);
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
    // x: opacity, y: glow, z: shine, w: unused.
    @location(6) look: vec4<f32>,
    // x: metallic, y: roughness, z: clearcoat, w: unused.
    @location(10) pbr: vec4<f32>,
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
    @location(5) bary: vec3<f32>,
    @location(6) @interpolate(flat) look: vec3<f32>,
    @location(7) @interpolate(flat) pbr: vec3<f32>,
}

// Parts of shapes. `Part` in viewport.rs has the same numbers.
const SHEET = 1u;
const TOP = 2u;
const BOTTOM = 3u;
const SIDE = 4u;
const BALL = 5u;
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

fn bary_of(i: u32) -> vec3<f32> {
    var b = array<vec3<f32>, 3>(
        vec3(1.0, 0.0, 0.0),
        vec3(0.0, 1.0, 0.0),
        vec3(0.0, 0.0, 1.0),
    );
    return b[i % 3u];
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
    let middle = (f32(square % AROUND) + 0.5) / f32(AROUND);
    return Spot(n * 0.5, n, vec2(select(u, middle, row == 0u || row == DOWN), v));
}

fn around(step: u32) -> vec2<f32> {
    let angle = f32(step % AROUND) / f32(AROUND) * 2.0 * PI - PI;
    return vec2(sin(angle), cos(angle));
}

@vertex
fn face_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> FaceOut {
    let part = u32(in.normal.w);
    let spot = spot(part, i);
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(spot.at, 1.0);
    let size = vec3(length(in.m0.xyz), length(in.m1.xyz), length(in.m2.xyz));
    let n = spot.normal / (size * size);
    let bent = in.m0.xyz * n.x + in.m1.xyz * n.y + in.m2.xyz * n.z;
    var kind = select(0.0, -1.0, part == SHEET);
    if (part >= SIDE) {
        kind = max(size.x, max(size.y, size.z)) * 0.0004;
    }
    let color = vec4(in.color.rgb, kind);
    return FaceOut(
        frame.view_projection * world,
        world.xyz,
        spot.uv,
        in.normal.xyz,
        color,
        bent,
        bary_of(i),
        in.look.xyz,
        in.pbr.xyz,
    );
}

fn on_map(i: u32, in: FaceIn) -> vec4<f32> {
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(spot(u32(in.normal.w), i).at, 1.0);
    return pass_view.view_projection * world;
}

@vertex
fn shadow_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> @builtin(position) vec4<f32> {
    return on_map(i, in);
}

// A corner of a shape that someone made, in its own space.
struct MadeIn {
    @location(7) at: vec3<f32>,
    @location(8) normal: vec3<f32>,
    // xy on the canvas. z: 1 when it is part of a bend.
    @location(9) uv: vec3<f32>,
}

@vertex
fn made_vs(@builtin(vertex_index) i: u32, corner: MadeIn, in: FaceIn) -> FaceOut {
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(corner.at, 1.0);
    let size = vec3(length(in.m0.xyz), length(in.m1.xyz), length(in.m2.xyz));
    let n = corner.normal / (size * size);
    let bent = normalize(in.m0.xyz * n.x + in.m1.xyz * n.y + in.m2.xyz * n.z);
    let color = vec4(in.color.rgb, corner.uv.z * max(size.x, max(size.y, size.z)) * 0.001);
    return FaceOut(
        frame.view_projection * world,
        world.xyz,
        corner.uv.xy,
        bent,
        color,
        bent,
        bary_of(i),
        in.look.xyz,
        in.pbr.xyz,
    );
}

fn made_on_map(corner: MadeIn, in: FaceIn) -> vec4<f32> {
    return pass_view.view_projection * (mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(corner.at, 1.0));
}

@vertex
fn made_shadow_vs(corner: MadeIn, in: FaceIn) -> @builtin(position) vec4<f32> {
    return made_on_map(corner, in);
}

struct ThinOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) solid: f32,
}

@vertex
fn thin_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> ThinOut {
    return ThinOut(on_map(i, in), in.look.x);
}

@vertex
fn made_thin_vs(corner: MadeIn, in: FaceIn) -> ThinOut {
    return ThinOut(made_on_map(corner, in), in.look.x);
}

// Dithered shadow opacity for see-through surfaces.
@fragment
fn thin_fs(in: ThinOut) {
    let at = vec2<u32>(in.clip.xy) % 4u;
    let mixed = at.x ^ at.y;
    let order = ((mixed & 1u) << 3u) | ((at.y & 1u) << 2u) | (mixed & 2u) | ((at.y & 2u) >> 1u);
    if (in.solid <= (f32(order) + 0.5) / 16.0) {
        discard;
    }
}

// Perturbs `n` by a tangent-space normal `tn` using screen-space derivatives computed
// in uniform control flow. Solves `dp = du * T + dv * B` directly via Cramer's rule so
// `T` always points along `+u` and `B` always points along `+v` regardless of WGSL `dpdy`
// screen-Y orientation or UV handedness.
fn apply_paint_normal(
    n: vec3<f32>,
    tn: vec3<f32>,
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
) -> vec3<f32> {
    if (abs(tn.x) <= 0.006 && abs(tn.y) <= 0.006) {
        return n;
    }
    let det_uv = duv1.x * duv2.y - duv1.y * duv2.x;
    if (abs(det_uv) <= 1e-12) {
        return n;
    }
    let inv_det = 1.0 / det_uv;
    let t_raw = (dp1 * duv2.y - dp2 * duv1.y) * inv_det;
    let b_raw = (dp2 * duv1.x - dp1 * duv2.x) * inv_det;
    let t_proj = t_raw - n * dot(t_raw, n);
    let b_proj = b_raw - n * dot(b_raw, n);
    let t_len = length(t_proj);
    let b_len = length(b_proj);
    if (t_len <= 1e-5 || b_len <= 1e-5) {
        return n;
    }
    let t_dir = t_proj / t_len;
    let b_dir = b_proj / b_len;
    return normalize(t_dir * tn.x + b_dir * tn.y + n * max(tn.z, 0.05));
}

fn face_normal(in: FaceOut, v: vec3<f32>) -> vec3<f32> {
    let round = in.color.w > 0.0;
    var n = in.normal;
    if (round) {
        n = normalize(in.bent);
    } else if (in.color.w < 0.0 && dot(n, v) < 0.0) {
        n = -n;
    }
    return n;
}

// No canvas, paint maps or back-face discard on opaque bare primitives.
// Keep the same material, lighting, wireframe, fog and post-processing.
@fragment
fn bare_face_fs(in: FaceOut) -> @location(0) vec4<f32> {
    let n = face_normal(in, normalize(frame.eye.xyz - in.world));
    return surface(in.color.rgb, in.world, n, max(in.color.w, 0.0),
        in.clip.xy, in.look, in.pbr, in.bary, fwidth(in.bary));
}

@fragment
fn face_fs(in: FaceOut) -> @location(0) vec4<f32> {
    let bary_fw = fwidth(in.bary);
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    var texel = textureSample(canvas, canvas_sampler, in.uv);
    if (frame.light_color.w > 0.5) {
        texel = vec4(to_linear(texel.rgb), texel.a);
    }
    let albedo = texel.rgb + in.color.rgb * (1.0 - texel.a);
    let mr_sample = textureSample(paint_mr, canvas_sampler, in.uv);
    let tn_sample = textureSample(paint_normal, canvas_sampler, in.uv);
    let v = normalize(frame.eye.xyz - in.world);
    var n = face_normal(in, v);
    if (in.look.x < 1.0 && in.color.w >= 0.0 && dot(n, v) < 0.0) {
        discard;
    }
    var pbr = in.pbr;
    if (mr_sample.r > 0.5) {
        pbr.x = mr_sample.b;
        pbr.y = clamp(mr_sample.g, 0.04, 1.0);
        let tn = tn_sample.xyz * 2.0 - 1.0;
        n = apply_paint_normal(n, tn, dp1, dp2, duv1, duv2);
    }
    return surface(albedo, in.world, n, max(in.color.w, 0.0), in.clip.xy, in.look, pbr, in.bary, bary_fw);
}

// 1x G-buffer prepass for screen-space reflections (SSR):
// location(0) = world normal * 0.5 + 0.5, roughness
// location(1) = linear F0.rgb, metallic
struct GbufTarget {
    @location(0) normal_roughness: vec4<f32>,
    @location(1) material_f0: vec4<f32>,
}

struct GbufFaceOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) normal: vec3<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) bent: vec3<f32>,
    @location(5) @interpolate(flat) pbr: vec3<f32>,
}

@vertex
fn gbuf_face_vs(@builtin(vertex_index) i: u32, in: FaceIn) -> GbufFaceOut {
    let part = u32(in.normal.w);
    let sp = spot(part, i);
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(sp.at, 1.0);
    let size = vec3(length(in.m0.xyz), length(in.m1.xyz), length(in.m2.xyz));
    let n_local = sp.normal / (size * size);
    let bent = in.m0.xyz * n_local.x + in.m1.xyz * n_local.y + in.m2.xyz * n_local.z;
    var kind = select(0.0, -1.0, part == SHEET);
    if (part >= SIDE) {
        kind = 1.0;
    }
    return GbufFaceOut(
        pass_view.view_projection * world,
        world.xyz,
        sp.uv,
        in.normal.xyz,
        vec4(in.color.rgb, kind),
        bent,
        in.pbr.xyz,
    );
}

@vertex
fn gbuf_made_vs(corner: MadeIn, in: FaceIn) -> GbufFaceOut {
    let world = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3) * vec4(corner.at, 1.0);
    let size = vec3(length(in.m0.xyz), length(in.m1.xyz), length(in.m2.xyz));
    let n_local = corner.normal / (size * size);
    let bent = normalize(in.m0.xyz * n_local.x + in.m1.xyz * n_local.y + in.m2.xyz * n_local.z);
    return GbufFaceOut(
        pass_view.view_projection * world,
        world.xyz,
        corner.uv.xy,
        bent,
        vec4(in.color.rgb, 1.0),
        bent,
        in.pbr.xyz,
    );
}

@fragment
fn gbuf_face_fs(in: GbufFaceOut) -> GbufTarget {
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    var texel = textureSample(canvas, canvas_sampler, in.uv);
    if (pass_view.eye.w > 0.5) {
        texel = vec4(to_linear(texel.rgb), texel.a);
    }
    let albedo = texel.rgb + in.color.rgb * (1.0 - texel.a);
    let mr_sample = textureSample(paint_mr, canvas_sampler, in.uv);
    let tn_sample = textureSample(paint_normal, canvas_sampler, in.uv);
    let v = normalize(pass_view.eye.xyz - in.world);
    var n = in.normal;
    if (in.color.w > 0.0) {
        n = normalize(in.bent);
    } else if (in.color.w < 0.0 && dot(n, v) < 0.0) {
        n = -n;
    } else {
        n = normalize(n);
    }
    var metallic = clamp(in.pbr.x, 0.0, 1.0);
    var roughness = clamp(in.pbr.y, 0.04, 1.0);
    if (mr_sample.r > 0.5) {
        metallic = clamp(mr_sample.b, 0.0, 1.0);
        roughness = clamp(mr_sample.g, 0.04, 1.0);
        let tn = tn_sample.xyz * 2.0 - 1.0;
        n = apply_paint_normal(n, tn, dp1, dp2, duv1, duv2);
    }
    let f0 = clamp(mix(vec3<f32>(0.04), albedo, metallic), vec3<f32>(0.0), vec3<f32>(1.0));
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, roughness),
        vec4<f32>(f0, metallic),
    );
}

struct GbufGroundOut {
    @builtin(position) clip: vec4<f32>,
}

@vertex
fn gbuf_ground_vs(@builtin(vertex_index) i: u32) -> GbufGroundOut {
    let at = (corner(i) - 0.5) * 240.0 + pass_view.eye.xz;
    return GbufGroundOut(pass_view.view_projection * vec4(at.x, 0.0, at.y, 1.0));
}

@fragment
fn gbuf_ground_fs(in: GbufGroundOut) -> GbufTarget {
    return GbufTarget(
        vec4<f32>(0.5, 1.0, 0.5, 0.88),
        vec4<f32>(0.04, 0.04, 0.04, 0.0),
    );
}

// Skinned PBR models (glTF / FBX).
@group(1) @binding(0) var<storage, read> pose: array<mat4x4<f32>>;

struct SkinMaterial {
    base_color: vec4<f32>,
    // xyz linear emissive factor, w: 1 if KHR_materials_unlit.
    emissive_unlit: vec4<f32>,
    // x: metallic, y: roughness, z: normal_scale, w: occlusion_strength.
    pbr: vec4<f32>,
    // x: alpha cutoff (< -0.5 means alphaMode BLEND), y: two_sided, z: dip, w: has_normal_map.
    flags: vec4<f32>,
    // Per-map UV transform for [base, mr, normal, ao, emissive]:
    // uv_a[k] = (offset.x, offset.y, scale.x, scale.y)
    // uv_b[k] = (cos(-rotation), sin(-rotation), tex_coord, has_map)
    uv_a: array<vec4<f32>, 5>,
    uv_b: array<vec4<f32>, 5>,
    // x: what light does in it (STUFF), y: subsurface scatter extent,
    // z: parallax scale, w: 1 if a baked height map is bound.
    stuff: vec4<f32>,
    // x: clearcoat_factor, y: clearcoat_roughness, z: anisotropy_strength, w: anisotropy_rotation.
    ext_clearcoat_aniso: vec4<f32>,
    // rgb: linear sheen_color, w: sheen_roughness.
    ext_sheen: vec4<f32>,
    // rgb: linear subsurface_color, w: subsurface_strength.
    ext_subsurface: vec4<f32>,
}

@group(2) @binding(0) var skin_base_tex: texture_2d<f32>;
@group(2) @binding(1) var skin_mr_tex: texture_2d<f32>;
@group(2) @binding(2) var skin_normal_tex: texture_2d<f32>;
@group(2) @binding(3) var skin_ao_tex: texture_2d<f32>;
@group(2) @binding(4) var skin_emissive_tex: texture_2d<f32>;
@group(2) @binding(5) var skin_sampler: sampler;
@group(2) @binding(6) var<uniform> skin_mat: SkinMaterial;
@group(2) @binding(7) var skin_height_tex: texture_2d<f32>;

// The presence flag is uniform for the entire draw. Missing base, MR,
// occlusion and emissive maps are white. Unmapped normals are ignored.
fn skin_sample(tex: texture_2d<f32>, uv: vec2<f32>, slot: u32) -> vec4<f32> {
    if (skin_mat.uv_b[slot].w < 0.5) {
        return vec4<f32>(1.0);
    }
    return textureSample(tex, skin_sampler, uv);
}

fn skin_parallax_uv(uv: vec2<f32>, view_ts: vec3<f32>) -> vec2<f32> {
    if (skin_mat.stuff.w < 0.5 || skin_mat.stuff.z <= 0.0) {
        return uv;
    }
    let height = textureSample(skin_height_tex, skin_sampler, uv).r;
    let offset = (height - 0.5) * skin_mat.stuff.z * view_ts.xy / max(view_ts.z, 0.35);
    return uv - offset;
}

fn map_skin_uv(uv0: vec2<f32>, uv1: vec2<f32>, idx: u32) -> vec2<f32> {
    let a = skin_mat.uv_a[idx];
    let b = skin_mat.uv_b[idx];
    let raw = select(uv0, uv1, b.z > 0.5);
    let scaled = raw * a.zw;
    let turned = vec2<f32>(b.x * scaled.x - b.y * scaled.y, b.y * scaled.x + b.x * scaled.y);
    return turned + a.xy;
}

struct SkinIn {
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tint: vec4<f32>,
    @location(4) binds: vec4<u32>,
    @location(5) shares: vec4<f32>,
    @location(6) tangent: vec4<f32>,
    @location(9) uv1: vec2<f32>,
    // Whole-character Look override: x opacity, y glow, z shine, w metallic.
    @location(7) whole: vec4<f32>,
    // x roughness_override (<0 means use glTF roughness), y clearcoat, zw unused.
    @location(8) whole_pbr: vec4<f32>,
}

struct SkinOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) @interpolate(flat) whole: vec4<f32>,
    @location(6) @interpolate(flat) whole_pbr: vec2<f32>,
    @location(7) uv1: vec2<f32>,
    @location(8) bary: vec3<f32>,
}

fn blend(binds: vec4<u32>, shares: vec4<f32>) -> mat4x4<f32> {
    return pose[binds.x] * shares.x + pose[binds.y] * shares.y
        + pose[binds.z] * shares.z + pose[binds.w] * shares.w;
}

@vertex
fn skin_vs(@builtin(vertex_index) i: u32, in: SkinIn) -> SkinOut {
    let m = blend(in.binds, in.shares);
    let world = m * vec4(in.at, 1.0);
    let n_raw = cross(m[1].xyz, m[2].xyz) * in.normal.x
        + cross(m[2].xyz, m[0].xyz) * in.normal.y
        + cross(m[0].xyz, m[1].xyz) * in.normal.z;
    let longest = max(max(abs(n_raw.x), abs(n_raw.y)), max(abs(n_raw.z), 1e-30));
    let n = normalize(n_raw / longest);
    let t_world = (m * vec4(in.tangent.xyz, 0.0)).xyz;
    let t_ortho = t_world - n * dot(t_world, n);
    let t_len = length(t_ortho);
    let t_unit = select(vec3<f32>(1.0, 0.0, 0.0), t_ortho / max(t_len, 1e-6), t_len > 1e-5);
    return SkinOut(
        frame.view_projection * world,
        world.xyz,
        n,
        vec4<f32>(t_unit, in.tangent.w),
        in.uv,
        in.tint,
        in.whole,
        in.whole_pbr.xy,
        in.uv1,
        bary_of(i),
    );
}

fn skin_on_map(in: SkinIn) -> vec4<f32> {
    return pass_view.view_projection * (blend(in.binds, in.shares) * vec4(in.at, 1.0));
}

@vertex
fn skin_shadow_vs(in: SkinIn) -> @builtin(position) vec4<f32> {
    return skin_on_map(in);
}

@vertex
fn skin_thin_vs(in: SkinIn) -> ThinOut {
    return ThinOut(skin_on_map(in), in.whole.x);
}

struct SkinCutoutOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) color: vec4<f32>,
}

@vertex
fn skin_cutout_depth_vs(in: SkinIn) -> SkinCutoutOut {
    return SkinCutoutOut(skin_on_map(in), in.uv, in.uv1, in.tint);
}

@fragment
fn skin_cutout_depth_fs(in: SkinCutoutOut) {
    let base_uv = map_skin_uv(in.uv, in.uv1, 0u);
    let texel = skin_sample(skin_base_tex, base_uv, 0u) * skin_mat.base_color * in.color;
    if (texel.a < skin_mat.flags.x) {
        discard;
    }
}

struct SkinGbufOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) tangent: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) @interpolate(flat) whole: vec4<f32>,
    @location(6) @interpolate(flat) whole_pbr: vec2<f32>,
}

@vertex
fn skin_gbuf_vs(in: SkinIn) -> SkinGbufOut {
    let m = blend(in.binds, in.shares);
    let world = m * vec4(in.at, 1.0);
    let n_raw = cross(m[1].xyz, m[2].xyz) * in.normal.x
        + cross(m[2].xyz, m[0].xyz) * in.normal.y
        + cross(m[0].xyz, m[1].xyz) * in.normal.z;
    let longest = max(max(abs(n_raw.x), abs(n_raw.y)), max(abs(n_raw.z), 1e-30));
    let n = normalize(n_raw / longest);
    let t_world = (m * vec4(in.tangent.xyz, 0.0)).xyz;
    let t_ortho = t_world - n * dot(t_world, n);
    let t_len = length(t_ortho);
    let t_unit = select(vec3<f32>(1.0, 0.0, 0.0), t_ortho / max(t_len, 1e-6), t_len > 1e-5);
    return SkinGbufOut(
        pass_view.view_projection * world,
        n,
        vec4<f32>(t_unit, in.tangent.w),
        in.uv,
        in.uv1,
        in.tint,
        in.whole,
        in.whole_pbr.xy,
    );
}

@fragment
fn skin_gbuf_fs(in: SkinGbufOut, @builtin(front_facing) front: bool) -> GbufTarget {
    let base_uv = map_skin_uv(in.uv, in.uv1, 0u);
    let mr_uv = map_skin_uv(in.uv, in.uv1, 1u);
    let normal_uv = map_skin_uv(in.uv, in.uv1, 2u);
    let base_sample = skin_sample(skin_base_tex, base_uv, 0u);
    let mr_sample = skin_sample(skin_mr_tex, mr_uv, 1u);
    let normal_sample = skin_sample(skin_normal_tex, normal_uv, 2u);
    let texel = base_sample * skin_mat.base_color * in.color;
    let is_blend = skin_mat.flags.x < -0.5;
    if (!is_blend && texel.a < skin_mat.flags.x) {
        discard;
    }
    var n = normalize(in.normal);
    let t = normalize(in.tangent.xyz - n * dot(in.tangent.xyz, n));
    let b = cross(n, t) * in.tangent.w;
    if (skin_mat.flags.w > 0.5) {
        let map_n = normal_sample.xyz * 2.0 - 1.0;
        let scaled = vec3<f32>(map_n.xy * skin_mat.pbr.z, map_n.z);
        n = normalize(t * scaled.x + b * scaled.y + n * scaled.z);
    }
    if (skin_mat.flags.y > 0.5 && !front) {
        n = -n;
    }
    let metallic = clamp(max(skin_mat.pbr.x * mr_sample.b, in.whole.w), 0.0, 1.0);
    let base_rough = clamp(skin_mat.pbr.y * mr_sample.g, 0.04, 1.0);
    let roughness = select(base_rough, clamp(in.whole_pbr.x, 0.04, 1.0), in.whole_pbr.x >= 0.0);
    let f0 = clamp(mix(vec3<f32>(0.04), texel.rgb, metallic), vec3<f32>(0.0), vec3<f32>(1.0));
    return GbufTarget(
        vec4<f32>(n * 0.5 + 0.5, roughness),
        vec4<f32>(f0, metallic),
    );
}

// Where an iris is on the picture of an eye, and how far it is behind what is clear.
const IRIS: f32 = 0.235;
const IRIS_DEEP: f32 = 0.055;

struct SkinShade {
    color: vec4<f32>,
    // How much of a pixel it covers, from its picture.
    covers: f32,
}

fn shade_skin(in: SkinOut, front: bool) -> SkinShade {
    let bary_fw = fwidth(in.bary);
    let stuff = u32(skin_mat.stuff.x + 0.5);
    var n = normalize(in.normal);
    let t = normalize(in.tangent.xyz - n * dot(in.tangent.xyz, n));
    let b = cross(n, t) * in.tangent.w;
    let v = normalize(frame.eye.xyz - in.world);

    let view_ts = vec3<f32>(dot(v, t), dot(v, b), max(dot(v, n), 0.0));
    let parallax_uv = skin_parallax_uv(in.uv, view_ts);
    var base_uv = map_skin_uv(parallax_uv, in.uv1, 0u);
    if (stuff == STUFF_EYE) {
        // The iris is behind the front of the eye, so it shifts when it is seen from the side.
        let off = in.uv - vec2<f32>(0.5);
        let inside = 1.0 - smoothstep(IRIS * 0.7, IRIS, length(off));
        let side = vec2<f32>(dot(v, t), -dot(v, b)) / max(dot(v, n), 0.35);
        base_uv -= side * IRIS_DEEP * inside;
    }
    let mr_uv = map_skin_uv(parallax_uv, in.uv1, 1u);
    let normal_uv = map_skin_uv(parallax_uv, in.uv1, 2u);
    let ao_uv = map_skin_uv(parallax_uv, in.uv1, 3u);
    let emissive_uv = map_skin_uv(parallax_uv, in.uv1, 4u);

    let base_sample = skin_sample(skin_base_tex, base_uv, 0u);
    let mr_sample = skin_sample(skin_mr_tex, mr_uv, 1u);
    let normal_sample = skin_sample(skin_normal_tex, normal_uv, 2u);
    let ao_sample = skin_sample(skin_ao_tex, ao_uv, 3u).r;
    let emissive_sample = skin_sample(skin_emissive_tex, emissive_uv, 4u).rgb;

    let texel = base_sample * skin_mat.base_color * in.color;
    let is_blend = skin_mat.flags.x < -0.5;

    var even = n;
    if (skin_mat.flags.w > 0.5) {
        let map_n = normal_sample.xyz * 2.0 - 1.0;
        let scaled = vec3<f32>(map_n.xy * skin_mat.pbr.z, map_n.z);
        n = normalize(t * scaled.x + b * scaled.y + n * scaled.z);
    }
    n = fine_normal(stuff, in.uv, n, t, b);
    // Cards of hair face the way the hair does, from both sides.
    if (skin_mat.flags.y > 0.5 && !front && stuff != STUFF_HAIR) {
        n = -n;
        even = -even;
    }

    if (stuff == STUFF_EYE) {
        // In front of the iris it stands out, and that is what mirrors the light.
        let off = in.uv - vec2<f32>(0.5);
        let inside = 1.0 - smoothstep(IRIS * 0.8, IRIS * 1.25, length(off));
        n = normalize(n + (t * off.x - b * off.y) * 1.3 * inside);
    }

    let metallic = clamp(max(skin_mat.pbr.x * mr_sample.b, in.whole.w), 0.0, 1.0);
    let base_rough = clamp(skin_mat.pbr.y * mr_sample.g, 0.04, 1.0);
    let roughness = select(base_rough, clamp(in.whole_pbr.x, 0.04, 1.0), in.whole_pbr.x >= 0.0);
    let mat_ao = mix(1.0, ao_sample, skin_mat.pbr.w);

    let glow_emit = texel.rgb * in.whole.y * GLOW * (0.3 + 0.7 * max(dot(n, v), 0.0));
    let emissive = skin_mat.emissive_unlit.xyz * emissive_sample + glow_emit;
    let opacity = clamp(in.whole.x * select(1.0, texel.a, is_blend), 0.0, 1.0);

    let has_cc_ext = skin_mat.ext_clearcoat_aniso.x > 0.001;
    let cc_factor = max(
        max(in.whole_pbr.y, skin_mat.ext_clearcoat_aniso.x),
        select(0.0, 1.0, stuff == STUFF_EYE),
    );
    let cc_rough = select(0.08, clamp(skin_mat.ext_clearcoat_aniso.y, 0.04, 1.0), has_cc_ext);
    let mat = PbrSurface(
        texel.rgb,
        metallic,
        roughness,
        cc_factor,
        mat_ao,
        emissive,
        opacity,
        in.whole.z,
        skin_mat.emissive_unlit.w > 0.5,
        stuff,
        -b,
        even,
    );
    let ext = PbrExt(
        cc_rough,
        has_cc_ext,
        skin_mat.ext_clearcoat_aniso.z,
        skin_mat.ext_clearcoat_aniso.w,
        t,
        b,
        skin_mat.ext_sheen.rgb,
        skin_mat.ext_sheen.w,
        skin_mat.ext_subsurface.rgb,
        skin_mat.ext_subsurface.w,
        skin_mat.stuff.y,
        true,
    );
    let color = shade_pbr_ext(mat, ext, in.world, n, skin_mat.flags.z, in.clip.xy, in.bary, bary_fw);
    return SkinShade(color, texel.a);
}

@fragment
fn skin_fs(in: SkinOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let shade = shade_skin(in, front);
    if (skin_mat.flags.x >= -0.5 && shade.covers < skin_mat.flags.x) {
        discard;
    }
    return shade.color;
}

struct StrandTarget {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

// Hair is thinner than a pixel, so it takes as many of its samples as it covers. Cards at other
// depths take others, or they would all have the same holes.
@fragment
fn strand_fs(in: SkinOut, @builtin(front_facing) front: bool) -> StrandTarget {
    let shade = shade_skin(in, front);
    let count = u32(clamp(shade.covers, 0.0, 1.0) * 4.0 + 0.5);
    if (count == 0u) {
        discard;
    }
    let first = u32(floor(in.uv.x * 16.0) + floor(in.clip.x) + floor(in.clip.y) * 2.0) % 4u;
    let bits = ((1u << count) - 1u) << first;
    return StrandTarget(shade.color, (bits | (bits >> 4u)) & 15u);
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

// Depth prepass for the infinite ground plane so GTAO sees ground contact creases.
@vertex
fn ground_depth_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let at = (corner(i) - 0.5) * 240.0 + pass_view.eye.xz;
    return pass_view.view_projection * vec4(at.x, 0.0, at.y, 1.0);
}

fn lines(at: vec2<f32>, spacing: f32) -> f32 {
    let p = at / spacing;
    let width = fwidth(p);
    let edge = abs(fract(p - 0.5) - 0.5) / max(width, vec2(1e-6));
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
    if (frame.eye.y <= 0.0) {
        return vec4(hue * line, line);
    }
    let world = vec3(in.at.x, 0.0, in.at.y);
    let up = max(frame.light.y, 0.0) * dot(frame.light_color.rgb, vec3(0.2126, 0.7152, 0.0722));
    let share = up / max(up + frame.light.w, 1e-4);
    let v_depth = view_depth_of(world);
    let lit = sunlight_csm_quality(
        shadow_map,
        shadow_sampler,
        frame.csm,
        frame.light.xyz,
        world,
        vec3(0.0, 1.0, 0.0),
        0.0,
        v_depth,
        frame.quality_cfg.x,
        in.clip.xy,
    );
    let dark = share * (1.0 - lit);
    let floor_ink = min(line + 0.045 * near * share, 1.0);
    let kept = floor_ink * (1.0 - dark);
    return vec4(hue * kept, kept + 0.85 * dark * (1.0 - kept));
}

// Depth-only pass for visible floor grid coverage, run after SSR/fog and before PostFX
// so DoF keeps focused grid lines crisp instead of blurring them as far-plane sky.
@fragment
fn grid_depth_fs(in: GridOut) {
    let ink = max(lines(in.at, 0.5) * 0.10, lines(in.at, 2.5) * 0.28);
    let away = length(in.at - frame.eye.xz);
    let near = 1.0 - smoothstep(6.0, 26.0, away);
    let line = ink * near * frame.eye.w;
    var alpha = line;
    if (frame.eye.y > 0.0) {
        let up = max(frame.light.y, 0.0) * dot(frame.light_color.rgb, vec3(0.2126, 0.7152, 0.0722));
        let share = up / max(up + frame.light.w, 1e-4);
        alpha = max(alpha, 0.045 * near * share);
    }
    if (alpha <= 0.002) {
        discard;
    }
}

struct Placed {
    // Slot rect in target pixels.
    rect: vec4<f32>,
    // xy target size, z: 1 to encode sRGB in the shader.
    // w: 1 when HDR/bloom is active, 2 when sky or filmic tonemap is active.
    size: vec4<f32>,
    // x: exposure EV, y: view_mode, z: tonemap_mode (0 PreserveSdr, 1 AgxFilmic, 2 AcesFilmic), w: unused.
    post: vec4<f32>,
}
@group(0) @binding(0) var<uniform> placed: Placed;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;
@group(0) @binding(3) var spilled: texture_2d<f32>;
@group(0) @binding(4) var ssr_tex: texture_2d<f32>;
@group(0) @binding(5) var fog_tex: texture_2d<f32>;
@group(0) @binding(6) var vol_tex: texture_2d<f32>;
struct PlaceOut { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex
fn composite_hdr_vs(@builtin(vertex_index) i: u32) -> PlaceOut {
    let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return PlaceOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
}

// HDR composite of opaque scene + SSR + volumetric height fog + volumetric clouds/mist,
// run BEFORE transparent surfaces, sparks, and bloom so fogged glowing objects do not
// bleed bloom through fog and clear surfaces/sparks are not overwritten by background fog.
@fragment
fn composite_hdr_fs(in: PlaceOut) -> @location(0) vec4<f32> {
    let raw = textureSample(picture, picture_sampler, in.uv);
    let ssr = textureSample(ssr_tex, picture_sampler, in.uv);
    let fog = textureSample(fog_tex, picture_sampler, in.uv);
    let vol = textureSample(vol_tex, picture_sampler, in.uv);
    let reflected = mix(raw.rgb, ssr.rgb, clamp(ssr.a, 0.0, 1.0));
    let fog_alpha = clamp(max(raw.a, 1.0 - fog.a), 0.0, 1.0);
    // `fog.rgb` and `vol.rgb` are premultiplied by `(1.0 - transmittance)`.
    let after_fog = reflected * fog.a + fog.rgb;
    let after_vol = after_fog * vol.a + vol.rgb;
    let out_alpha = clamp(max(fog_alpha, 1.0 - vol.a), 0.0, 1.0);
    return vec4<f32>(after_vol, out_alpha);
}

@vertex
fn place_vs(@builtin(vertex_index) i: u32) -> PlaceOut {
    let uv = corner(i);
    let ndc = (placed.rect.xy + uv * placed.rect.zw) / placed.size.xy * 2.0 - 1.0;
    return PlaceOut(vec4(ndc.x, -ndc.y, 0.0, 1.0), uv);
}

@fragment
fn place_fs(in: PlaceOut) -> @location(0) vec4<f32> {
    let raw = textureSample(picture, picture_sampler, in.uv);
    let mode = u32(placed.post.y + 0.5);
    // Inspection debug modes bypass bloom & tonemapping for exact diagnostic readback.
    if (mode != VIEW_LIT && mode != VIEW_WIREFRAME && mode != VIEW_CASCADES) {
        let c = clamp(raw, vec4(0.0), vec4(1.0));
        if (placed.size.z > 0.5) {
            return vec4(to_srgb(c.rgb), c.a);
        }
        return c;
    }
    if (placed.size.w > 0.5 || abs(placed.post.x) > 1e-4) {
        return finished(raw, in);
    }
    let c = clamp(raw, vec4(0.0), vec4(1.0));
    if (placed.size.z > 0.5) {
        return vec4(to_srgb(c.rgb), c.a);
    }
    return c;
}

// Final composite: additive Karis bloom + photographic exposure + filmic tone mapping + IGN dither.
fn finished(raw: vec4<f32>, in: PlaceOut) -> vec4<f32> {
    let d = vec2(0.5) / vec2<f32>(textureDimensions(spilled));
    let spill = (textureSampleLevel(spilled, picture_sampler, in.uv + vec2(-d.x, -d.y), 0.0).rgb
        + textureSampleLevel(spilled, picture_sampler, in.uv + vec2(d.x, -d.y), 0.0).rgb
        + textureSampleLevel(spilled, picture_sampler, in.uv + vec2(-d.x, d.y), 0.0).rgb
        + textureSampleLevel(spilled, picture_sampler, in.uv + d, 0.0).rgb) * 0.25;
    let sum = apply_exposure(max(raw.rgb, vec3(0.0)) + spill, placed.post.x);
    var color: vec3<f32>;
    if (placed.size.w > 1.5) {
        let tonemap_mode = placed.post.z;
        if (tonemap_mode < 0.5) {
            color = agx_tonemap_preserve_sdr(sum);
        } else if (tonemap_mode < 1.5) {
            color = agx_tonemap(sum);
        } else {
            color = aces_filmic_tonemap(sum);
        }
    } else {
        // Without a sky, keep SDR colours up to 1.0 untouched so white canvases stay 255.
        let most = max(sum.r, max(sum.g, sum.b));
        let fits = min(most, 1.0);
        let base = sum * (fits / max(most, 1e-4));
        color = mix(base, vec3<f32>(fits), 1.0 - exp(-max(most - 1.0, 0.0) * 0.3));
    }
    let alpha = clamp(max(raw.a, max(spill.r, max(spill.g, spill.b))), 0.0, 1.0);
    let clamped = min(color, vec3(1.0));
    if (placed.size.w <= 1.5) {
        return vec4(select(clamped, to_srgb(clamped), placed.size.z > 0.5), alpha);
    }
    let grain = ign_dither(in.clip.xy);
    let srgb_base = to_srgb(clamped);
    let dither_scale = select(alpha, 0.0, all(srgb_base >= vec3<f32>(0.998)));
    let shown = clamp(srgb_base + grain / 255.0 * dither_scale, vec3(0.0), vec3(1.0));
    return vec4(select(to_linear(shown), shown, placed.size.z > 0.5), alpha);
}
