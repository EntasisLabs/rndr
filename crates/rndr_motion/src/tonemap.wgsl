// Filmic AgX tone mapping, photographic exposure, and interleaved gradient noise dithering.
//
// Self-contained WGSL module designed to be concatenated into `viewport.wgsl`.
// All inputs and outputs for tone mapping are linear Rec.709 / sRGB RGB.

// Row-normalized Troy Sobotka AgX inset matrix (linear sRGB -> AgX working space).
// Columns are specified in WGSL column-major order; row sums equal 1.0 so neutral
// greys remain strictly achromatic.
const AGX_INSET_MATRIX: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.84236416, 0.04232981, 0.04237768),
    vec3<f32>(0.07842290, 0.87850114, 0.07843735),
    vec3<f32>(0.07921294, 0.07916906, 0.87918497),
);

// Exact inverse of `AGX_INSET_MATRIX` (AgX working space -> display-referred sRGB).
const AGX_OUTSET_MATRIX: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>( 1.19704227, -0.05290407, -0.05297886),
    vec3<f32>(-0.09801725,  1.15186052, -0.09803982),
    vec3<f32>(-0.09902501, -0.09895645,  1.15101868),
);

const AGX_MIN_EV: f32 = -12.47393;
const AGX_MAX_EV: f32 = 4.026069;

fn agx_safe_pow(v: vec3<f32>, exponent: f32) -> vec3<f32> {
    let clamped = max(v, vec3<f32>(0.0));
    return select(
        pow(max(clamped, vec3<f32>(1e-10)), vec3<f32>(exponent)),
        vec3<f32>(0.0),
        clamped <= vec3<f32>(0.0),
    );
}

// 6th-order polynomial approximation to Troy Sobotka's AgX default contrast sigmoid.
fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

/// Apply photographic exposure compensation in stops (EV) to linear HDR light.
fn apply_exposure(color: vec3<f32>, ev: f32) -> vec3<f32> {
    return color * exp2(ev);
}

/// Troy Sobotka AgX filmic tone mapper with a balanced punchy look.
///
/// Takes linear HDR RGB and returns linear display-referred RGB in `[0, 1]`.
/// Intense saturated lights, neon, and fire smoothly desaturate toward white
/// without per-channel RGB hue skews, while `agx_tonemap(vec3(0.0)) == vec3(0.0)`
/// and luminance increases monotonically.
fn agx_tonemap(color: vec3<f32>) -> vec3<f32> {
    let positive = max(color, vec3<f32>(0.0));
    if (max(positive.r, max(positive.g, positive.b)) <= 0.0) {
        return vec3<f32>(0.0);
    }

    // 1. Rotate and inset primaries so bright saturated channels desaturate cleanly.
    var val = AGX_INSET_MATRIX * positive;

    // 2. Log2 encoding over the AgX dynamic range [2^-12.47, 2^4.03].
    val = clamp(log2(max(val, vec3<f32>(1e-10))), vec3<f32>(AGX_MIN_EV), vec3<f32>(AGX_MAX_EV));
    val = (val - vec3<f32>(AGX_MIN_EV)) / (AGX_MAX_EV - AGX_MIN_EV);

    // 3. Apply the AgX contrast sigmoid in display-encoded space.
    val = max(agx_default_contrast_approx(val), vec3<f32>(0.0));

    // 4. Balanced punchy filmic look (preserves 18% middle grey with crisp saturation).
    val = agx_safe_pow(val, 1.15);
    let luma = dot(val, vec3<f32>(0.2126, 0.7152, 0.0722));
    val = vec3<f32>(luma) + 1.25 * (val - vec3<f32>(luma));

    // 5. Outset back to display primaries and linearize (EOTF) for downstream sRGB encoding.
    val = clamp(AGX_OUTSET_MATRIX * val, vec3<f32>(0.0), vec3<f32>(1.0));
    return agx_safe_pow(val, 2.2);
}

// Row-normalized Stephen Hill fitted ACES sRGB -> AP1/RRT input matrix (WGSL column-major).
const ACES_INPUT_MATRIX: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.59719, 0.07600, 0.02840),
    vec3<f32>(0.35458, 0.90834, 0.13383),
    vec3<f32>(0.04823, 0.01566, 0.83777),
);

// Row-normalized Stephen Hill fitted ACES AP1/ODT -> linear sRGB output matrix (WGSL column-major).
const ACES_OUTPUT_MATRIX: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>( 1.60475, -0.10208, -0.00327),
    vec3<f32>(-0.53108,  1.10813, -0.07276),
    vec3<f32>(-0.07367, -0.00605,  1.07603),
);

/// Fitted Stephen Hill / ACES filmic tone mapper.
///
/// Takes linear HDR Rec.709/sRGB RGB and returns linear display-referred RGB in `[0, 1]`
/// with clean luminance monotonicity, `aces_filmic_tonemap(vec3(0.0)) == vec3(0.0)`,
/// and smooth highlight desaturation.
fn aces_filmic_tonemap(color: vec3<f32>) -> vec3<f32> {
    let positive = max(color, vec3<f32>(0.0));
    if (max(positive.r, max(positive.g, positive.b)) <= 0.0) {
        return vec3<f32>(0.0);
    }
    var v = ACES_INPUT_MATRIX * positive;
    let a = v * (v + vec3<f32>(0.0245786)) - vec3<f32>(0.000090537);
    let b = v * (0.983729 * v + vec3<f32>(0.4329510)) + vec3<f32>(0.238081);
    v = a / b;
    return clamp(ACES_OUTPUT_MATRIX * v, vec3<f32>(0.0), vec3<f32>(1.0));
}

/// Hybrid SDR-preserving AgX tone mapper.
///
/// Keeps neutral and authored SDR colors (`<= 0.8` linear) untouched and vibrant
/// (ideal for 2D UI canvases mounted on 3D surfaces), while smoothly engaging
/// C1 highlight rolloff and AgX hue-preserving path-to-white above `0.8`.
fn agx_tonemap_preserve_sdr(color: vec3<f32>) -> vec3<f32> {
    let positive = max(color, vec3<f32>(0.0));
    let peak = max(positive.r, max(positive.g, positive.b));
    let knee = 0.8;
    if (peak <= knee) {
        return positive;
    }

    let compressed_peak = 1.0 - (1.0 - knee) * exp(-(peak - knee) / (1.0 - knee));
    let sdr_matched = positive * (compressed_peak / peak);

    let agx_color = agx_tonemap(positive);
    let agx_peak = max(agx_color.r, max(agx_color.g, agx_color.b));
    let agx_matched = agx_color * (compressed_peak / max(agx_peak, 1e-4));

    let blend = 1.0 - exp(-(peak - knee) * 0.85);
    return clamp(mix(sdr_matched, agx_matched, blend), vec3<f32>(0.0), vec3<f32>(1.0));
}

/// Interleaved gradient noise dither in `[-0.5, 0.5)` for 8-bit debanding.
fn ign_dither(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
}
