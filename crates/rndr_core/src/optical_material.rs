//! GPU-free bounded analytical 2.5D material descriptions. Application code owns
//! geometry, interaction and scheduling; these values never request frames.
use crate::Rect;

/// Glass on an ordinary UI node. RNDR uses its laid-out rectangle and `Radius`,
/// samples the preceding paint, then paints the node and its children normally.
/// Unless index-matched, the glass also darkens the preceding paint around it
/// with a soft shadow, at most [`OpticalMaterial::shadow_reach`] beyond the
/// rectangle and inside any parent clip.
/// A solid `Color` on the same node covers the glass; use a transparent fill
/// or omit it. Rounded rectangles in screen space are the supported geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material(OpticalMaterial);
impl crate::Component for Material {}

impl Material {
    /// Clear dielectric with no tint or absorption. Roughness controls scatter.
    pub fn glass() -> Self {
        Self(OpticalMaterial {
            profile: Profile {
                width: 16.,
                rise: 8.,
                thickness: 8.,
            },
            elevation: 18.,
            absorption: [0.; 3],
            ..OpticalMaterial::default()
        })
    }

    /// Base thickness in logical points (0–32).
    pub fn thickness(mut self, points: f32) -> Self {
        self.0.profile.thickness = bounded(points, self.0.profile.thickness, 0., 32.);
        self
    }

    /// Bevel width in logical points (0.25–64), with a curved rise of half its width.
    pub fn bevel(mut self, points: f32) -> Self {
        self.0.profile.width = bounded(points, self.0.profile.width, 0.25, 64.);
        self.0.profile.rise = self.0.profile.width * 0.5;
        self
    }

    /// Scatter from polished (0) to diffuse (1).
    pub fn roughness(mut self, amount: f32) -> Self {
        self.0.roughness = bounded(amount, self.0.roughness, 0., 1.);
        self
    }

    /// Refractive index relative to air (1–2.5). At 1 there is no interface bend.
    pub fn refractive_index(mut self, index: f32) -> Self {
        self.0.ior = bounded(index, self.0.ior, 1., 2.5);
        self
    }

    /// Resolve against the optional world [`LightEnvironment`] resource.
    pub fn resolve(self, light: Option<&LightEnvironment>) -> OpticalMaterial {
        let mut resolved = self.0;
        if let Some(light) = light {
            resolved.light = *light;
            if !resolved.validate() {
                resolved.light = self.0.light;
            }
        }
        resolved
    }
}

fn bounded(value: f32, fallback: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
/// Bounded entrance bevel and planar base, in logical points.
pub struct Profile {
    /// Bevel support width.
    pub width: f32,
    /// Curved entrance rise above base.
    pub rise: f32,
    /// Base optical thickness.
    pub thickness: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Broad studio environment with a movable directional source.
pub struct LightEnvironment {
    /// Nonzero source vector, normalized by the renderer.
    pub direction: [f32; 3],
    /// Linear radiance multiplier.
    pub exposure: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
/// Validated dielectric material shared by analytical UI surfaces.
pub struct OpticalMaterial {
    /// Entrance geometry.
    pub profile: Profile,
    /// Refractive index relative to air.
    pub ior: f32,
    /// Exit-to-backdrop distance in logical points.
    pub elevation: f32,
    /// Linear-light absorption coefficient per logical point.
    pub absorption: [f32; 3],
    /// Bounded microstructure amount: zero polished, one diffuse.
    pub roughness: f32,
    /// Shared scene lighting.
    pub light: LightEnvironment,
}
impl Default for OpticalMaterial {
    fn default() -> Self {
        Self {
            profile: Profile {
                width: 8.,
                rise: 3.,
                thickness: 1.,
            },
            ior: 1.5,
            elevation: 12.,
            absorption: [0.008, 0.004, 0.002],
            roughness: 0.15,
            light: LightEnvironment {
                direction: [-0.4, -0.6, -1.],
                exposure: 1.,
            },
        }
    }
}
impl OpticalMaterial {
    /// Frosted, warm-absorbing acrylic through the same transport path.
    pub fn acrylic() -> Self {
        Self {
            ior: 1.49,
            absorption: [0.035, 0.012, 0.004],
            roughness: 0.85,
            profile: Profile {
                width: 14.,
                rise: 2.,
                thickness: 5.,
            },
            ..Self::default()
        }
    }
    /// Check finite bounded parameters before GPU upload.
    pub fn validate(&self) -> bool {
        let p = self.profile;
        [
            p.width,
            p.rise,
            p.thickness,
            self.ior,
            self.elevation,
            self.roughness,
            self.light.exposure,
        ]
        .iter()
        .all(|v| v.is_finite())
            && (0.25..=64.).contains(&p.width)
            && (0. ..=32.).contains(&p.rise)
            && (0. ..=32.).contains(&p.thickness)
            && (1. ..=2.5).contains(&self.ior)
            && (0. ..=64.).contains(&self.elevation)
            && (0. ..=1.).contains(&self.roughness)
            && (0. ..=8.).contains(&self.light.exposure)
            && self
                .absorption
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
            && self
                .light
                .direction
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 1e6)
            && self.light.direction.iter().map(|v| v * v).sum::<f32>() > 1e-6
    }
    /// Beer–Lambert linear-light transmittance for a bounded path length.
    pub fn transmission(&self, length: f32) -> [f32; 3] {
        self.absorption.map(|a| (-a * length.clamp(0., 128.)).exp())
    }
    /// Unit entrance normal from finite signed distance and planar SDF gradient.
    /// Invalid inputs return the finite planar normal; gradients are bounded.
    pub fn normal(&self, distance: f32, gradient: [f32; 2]) -> [f32; 3] {
        if !self.validate() || !distance.is_finite() || gradient.iter().any(|v| !v.is_finite()) {
            return [0., 0., -1.];
        }
        let gradient = gradient.map(|v| v.clamp(-1., 1.));
        let t = (-distance / self.profile.width).clamp(0., 1.);
        let s = 2. * self.profile.rise / self.profile.width * (1. - t);
        let n = [gradient[0] * s, gradient[1] * s, -1.];
        let l = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        n.map(|v| v / l)
    }
    /// Conservative bounded support: separable filter + bounded displacement + AA.
    pub fn support(&self) -> f32 {
        20. + 64. + 1.
    }
    /// How far, in logical points, glass on a UI node may darken the backdrop
    /// beyond its silhouette with its shadow. The shadow falls at most one
    /// [`Self::elevation`] away from the light, with a penumbra that grows with it.
    pub fn shadow_reach(&self) -> f32 {
        1.5 * self.elevation + 2.5
    }
}
#[derive(Clone, Copy, Debug)]
/// Rounded-rectangle signed-distance geometry.
pub struct RoundedGeometry {
    /// Participant bounds in logical points.
    pub rect: Rect,
    /// Corner radius clamped to the inscribed radius.
    pub radius: f32,
}
impl RoundedGeometry {
    /// Declare a participant; input/layout ownership remains with the application.
    pub const fn new(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Self {
        Self {
            rect: Rect { x, y, w, h },
            radius,
        }
    }

    /// Finite positive geometry suitable for analytical rendering.
    pub fn validate(&self) -> bool {
        [
            self.rect.x,
            self.rect.y,
            self.rect.w,
            self.rect.h,
            self.radius,
        ]
        .iter()
        .all(|v| v.is_finite())
            && (0. ..=32768.).contains(&self.rect.w)
            && self.rect.w > 0.
            && (0. ..=32768.).contains(&self.rect.h)
            && self.rect.h > 0.
            && self.rect.x.abs() <= 1e6
            && self.rect.y.abs() <= 1e6
            && self.radius >= 0.
            && self.radius <= self.rect.w.min(self.rect.h) * 0.5
    }
    /// Signed distance, negative inside.
    pub fn distance(&self, p: [f32; 2]) -> f32 {
        let r = self.radius.clamp(0., self.rect.w.min(self.rect.h) * 0.5);
        let q = [
            (p[0] - self.rect.x - self.rect.w * 0.5).abs() - self.rect.w * 0.5 + r,
            (p[1] - self.rect.y - self.rect.h * 0.5).abs() - self.rect.h * 0.5 + r,
        ];
        q[0].max(0.).hypot(q[1].max(0.)) + q[0].max(q[1]).min(0.) - r
    }
}
/// Polynomial smooth minimum; finite, compact support. Compose BEFORE normals.
pub fn smooth_union(a: f32, b: f32, width: f32) -> f32 {
    let k = width.clamp(0., 32.);
    if k <= 0. {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0., 1.);
    b + (a - b) * h - k * h * (1. - h)
}
/// Exact critically damped pulse, finite duration; caller owns time and redraws.
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialPulse {
    age: f32,
    amplitude: f32,
}
impl MaterialPulse {
    /// Restart a pulse unless reduced motion is requested.
    pub fn trigger(&mut self, reduced: bool) {
        self.age = 0.;
        self.amplitude = if reduced { 0. } else { 1. };
    }
    /// Advance caller-owned time, returning a bounded deformation amplitude.
    pub fn advance(&mut self, dt: f32, reduced: bool) -> f32 {
        if reduced {
            self.amplitude = 0.;
        } else if dt.is_finite() {
            self.age += dt.clamp(0., 0.05);
        }
        if self.age >= 1. || self.amplitude == 0. {
            self.amplitude = 0.;
            return 0.;
        }
        self.amplitude * (1. + 12. * self.age) * (-12. * self.age).exp()
    }
    /// Whether the caller should continue scheduling this pulse.
    pub fn active(&self) -> bool {
        self.amplitude > 0. && self.age < 1.
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_normals_absorption_bounds() {
        for m in [OpticalMaterial::default(), OpticalMaterial::acrylic()] {
            assert!(m.validate());
            for i in 0..100 {
                let n = m.normal(-(i as f32) / 10., [0.6, 0.8]);
                assert!((n.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-6);
            }
            assert!(m.transmission(10.)[0] < m.transmission(1.)[0]);
        }
        let m = OpticalMaterial {
            absorption: [0.; 3],
            ..Default::default()
        };
        assert_eq!(m.transmission(128.), [1.; 3]);
        assert_ne!(
            m.transmission(10.),
            OpticalMaterial::acrylic().transmission(10.)
        );
    }
    #[test]
    fn smooth_group_is_continuous_and_compact() {
        for i in -100..100 {
            let x = i as f32 * 0.01;
            let a = smooth_union(x, -x, 8.);
            let b = smooth_union(x + 0.001, -x - 0.001, 8.);
            assert!((a - b).abs() < 0.002);
            assert_eq!(smooth_union(-50., 50., 8.), -50.);
        }
        assert_eq!(smooth_union(0., 0., 8.), -2.);
    }
    #[test]
    fn pulse_settles_and_reduced_motion_is_quiet() {
        let mut p = MaterialPulse::default();
        p.trigger(false);
        let mut last = 2.;
        for _ in 0..100 {
            let v = p.advance(0.016, false);
            assert!(v <= last);
            last = v;
        }
        assert!(!p.active());
        p.trigger(true);
        assert_eq!(p.advance(1., true), 0.);
        assert!(!p.active());
    }
}

#[cfg(test)]
mod invalid_tests {
    use super::*;
    #[test]
    fn reject_invalid_material_geometry_and_bound_normal_math() {
        for ior in [f32::NAN, f32::INFINITY, 0., 3.] {
            let m = OpticalMaterial {
                ior,
                ..Default::default()
            };
            assert!(!m.validate());
            assert_eq!(m.normal(0., [1., 0.]), [0., 0., -1.]);
        }
        let m = OpticalMaterial::default();
        assert_eq!(m.normal(f32::NAN, [1., 0.]), [0., 0., -1.]);
        for g in [[f32::MAX, f32::MAX], [0., 0.], [1., -1.]] {
            let n = m.normal(-1., g);
            assert!((n.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-6);
        }
        assert!(!RoundedGeometry::new(f32::MAX, 0., 10., 10., 5.).validate());
        assert!(!RoundedGeometry::new(0., 0., 0., 10., 0.).validate());
        let a = RoundedGeometry::new(0., 0., 100., 60., 20.);
        assert!(a.validate());
        assert_eq!(a.distance([50., 30.]), -30.);
    }
}
