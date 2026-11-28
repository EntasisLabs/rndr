//! Example-local lossless geometric optics. Coordinates are logical points in 3D.
use std::ops::{Add, Div, Mul, Neg, Sub};
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P(pub f64, pub f64, pub f64);
impl Add for P {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
}
impl Sub for P {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        self + -b
    }
}
impl Neg for P {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.0
    }
}
impl Mul<f64> for P {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self(self.0 * b, self.1 * b, self.2 * b)
    }
}
impl Div<f64> for P {
    type Output = Self;
    fn div(self, b: f64) -> Self {
        self * (1.0 / b)
    }
}
impl P {
    pub fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn unit(self) -> Self {
        self / self.dot(self).sqrt()
    }
    pub fn xy(self) -> [f32; 2] {
        [self.0 as f32, self.1 as f32]
    }
    fn scale(self, b: Self) -> Self {
        Self(self.0 / b.0, self.1 / b.1, self.2 / b.2)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub centers: [P; 2],
    pub radii: P,
    pub second: bool,
}
impl Default for Solid {
    fn default() -> Self {
        Self {
            centers: [P(460.0, 355.0, 0.0), P(740.0, 365.0, 0.0)],
            radii: P(118.0, 94.0, 52.0),
            second: false,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub p: P,
    pub n: P,
}
impl Solid {
    pub fn contains(&self, p: P) -> bool {
        (0..if self.second { 2 } else { 1 }).any(|i| {
            let q = (p - self.centers[i]).scale(self.radii);
            q.dot(q) < 1.0
        })
    }
    /// Merge ray/solid intervals BEFORE choosing an interface. This removes
    /// coincident internal endpoints at contact as well as overlap interfaces.
    /// CPU and WGSL share a 0.001-point self-hit/contact resolution.
    pub fn hit(&self, o: P, d: P) -> Option<Hit> {
        const EPS: f64 = 0.001;
        // (entry, exit, entry body, exit body); at most two disjoint intervals.
        let mut spans = [(f64::INFINITY, f64::INFINITY, 0, 0); 2];
        let mut count = 0;
        for i in 0..if self.second { 2 } else { 1 } {
            let q = (o - self.centers[i]).scale(self.radii);
            let v = d.scale(self.radii);
            let a = v.dot(v);
            let mid = -q.dot(v) / a;
            let closest = q + v * mid;
            let radial = 1.0 - closest.dot(closest);
            // A tangent never changes medium. Reserve a shared dimensionless
            // 1e-6 roundoff band for f32 WGSL dot/normalize arithmetic (under
            // 0.0001 point at these radii); otherwise an exact tangent becomes
            // a spurious short optical chord on the GPU.
            if radial <= 1e-6 {
                continue;
            }
            let half = (radial / a).sqrt();
            spans[count] = (mid - half, mid + half, i, i);
            count += 1;
        }
        if count == 2 {
            if spans[1].0 < spans[0].0 {
                spans.swap(0, 1);
            }
            if spans[1].0 <= spans[0].1 + EPS {
                if spans[1].1 > spans[0].1 {
                    spans[0].1 = spans[1].1;
                    spans[0].3 = spans[1].3;
                }
                count = 1;
            }
        }
        for &(lo, hi, entry, exit) in &spans[..count] {
            let (t, i) = if lo > EPS { (lo, entry) } else { (hi, exit) };
            if t > EPS {
                let p = o + d * t;
                let n = (p - self.centers[i])
                    .scale(self.radii)
                    .scale(self.radii)
                    .unit();
                return Some(Hit { p, n });
            }
        }
        None
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Split {
    pub reflected: P,
    pub transmitted: Option<P>,
    pub r: f64,
}
pub fn split(d: P, n: P, n1: f64, n2: f64) -> Split {
    let c = (-d.dot(n)).clamp(0.0, 1.0);
    let reflected = (d + n * (2.0 * c)).unit();
    if n1 == n2 {
        return Split {
            reflected,
            transmitted: Some(d),
            r: 0.0,
        };
    }
    let eta = n1 / n2;
    let k = 1.0 - eta * eta * (1.0 - c * c);
    if k < 0.0 {
        return Split {
            reflected,
            transmitted: None,
            r: 1.0,
        };
    }
    let ct = k.sqrt();
    let rs = (n1 * c - n2 * ct) / (n1 * c + n2 * ct);
    let rp = (n2 * c - n1 * ct) / (n2 * c + n1 * ct);
    Split {
        reflected,
        transmitted: Some((d * eta + n * (eta * c - ct)).unit()),
        r: ((rs * rs + rp * rp) * 0.5).clamp(0.0, 1.0),
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub o: P,
    pub d: P,
    pub energy: f64,
    pub depth: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Split,
    Tir,
    Cutoff,
    Escape,
}
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub a: P,
    pub b: P,
    pub normal: P,
    pub energy: f64,
    pub event: Event,
}
#[derive(Default, Debug)]
pub struct Trace {
    pub escaped: Vec<Ray>,
    pub segments: Vec<Segment>,
    pub cutoff: f64,
    pub tir: u32,
    pub hits: u32,
}
/// Depth bounded binary transport. No small-energy discard: escaped + cutoff = input.
/// At most 2^(budget+1)-1 visited nodes; UI bounds budget to 1..6.
pub fn trace(s: &Solid, origin: P, direction: P, index: f64, budget: u32, debug: bool) -> Trace {
    assert!((1..=6).contains(&budget));
    let mut out = Trace::default();
    // No optical boundary exists at index match, even at a one-hit budget.
    if index == 1.0 {
        let d = direction.unit();
        out.escaped.push(Ray {
            o: origin,
            d,
            energy: 1.0,
            depth: 0,
        });
        if debug {
            out.segments.push(Segment {
                a: origin,
                b: origin + d * 500.0,
                normal: P::default(),
                energy: 1.0,
                event: Event::Escape,
            });
        }
        return out;
    }
    let mut stack = vec![Ray {
        o: origin,
        d: direction.unit(),
        energy: 1.0,
        depth: 0,
    }];
    while let Some(ray) = stack.pop() {
        if let Some(h) = s.hit(ray.o, ray.d) {
            if ray.depth == budget {
                out.cutoff += ray.energy;
                if debug {
                    out.segments.push(Segment {
                        a: ray.o,
                        b: h.p,
                        normal: h.n,
                        energy: ray.energy,
                        event: Event::Cutoff,
                    });
                }
                continue;
            }
            let exiting = ray.d.dot(h.n) > 0.0;
            let (n, n1, n2) = if exiting {
                (-h.n, index, 1.0)
            } else {
                (h.n, 1.0, index)
            };
            let f = split(ray.d, n, n1, n2);
            out.hits += 1;
            if f.transmitted.is_none() {
                out.tir += 1;
            }
            if debug {
                out.segments.push(Segment {
                    a: ray.o,
                    b: h.p,
                    normal: h.n,
                    energy: ray.energy,
                    event: if f.transmitted.is_none() {
                        Event::Tir
                    } else {
                        Event::Split
                    },
                });
            }
            if f.r > 0.0 {
                stack.push(Ray {
                    o: h.p,
                    d: f.reflected,
                    energy: ray.energy * f.r,
                    depth: ray.depth + 1,
                });
            }
            if let Some(d) = f.transmitted {
                if f.r < 1.0 {
                    stack.push(Ray {
                        o: h.p,
                        d,
                        energy: ray.energy * (1.0 - f.r),
                        depth: ray.depth + 1,
                    });
                }
            }
        } else {
            if debug {
                out.segments.push(Segment {
                    a: ray.o,
                    b: ray.o + ray.d * 220.0,
                    normal: P::default(),
                    energy: ray.energy,
                    event: Event::Escape,
                });
            }
            out.escaped.push(ray);
        }
    }
    out
}
pub const NX: usize = 208;
pub const NY: usize = 104;
pub const RECEIVER: f64 = 180.0;
/// Same luminous sphere radius passed to the WGSL highlight intersection.
pub const LAMP_RADIUS: f64 = 14.0;
/// Stable sample coordinates: no frame seed, pose-dependent hash, or grid snapping.
fn radical(mut n: usize, base: usize) -> f64 {
    let mut value = 0.0;
    let mut scale = 1.0 / base as f64;
    while n > 0 {
        value += (n % base) as f64 * scale;
        n /= base;
        scale /= base as f64;
    }
    value
}
/// Uniform solid angle over the EXACT visible spherical emitter at a target.
/// Constant radiance is normalized by pi R² to retain the old far-field intensity.
/// Return a surface origin and irradiance per unit target area. No small-source
/// center weight or projected-hemisphere visibility approximation is needed.
fn sphere_sample(lamp: P, target: P, u: f64, v: f64) -> (P, f64) {
    let delta = lamp - target;
    let distance2 = delta.dot(delta);
    let axis = delta / distance2.sqrt();
    let right = P(-axis.2, 0.0, axis.0).unit();
    let up = P(
        -axis.0 * axis.1,
        axis.0 * axis.0 + axis.2 * axis.2,
        -axis.1 * axis.2,
    )
    .unit();
    let ratio = LAMP_RADIUS * LAMP_RADIUS / distance2;
    // Rationalized 1-sqrt(1-ratio) avoids cancellation for a distant source.
    let cap = ratio / (1.0 + (1.0 - ratio).sqrt());
    let cosine = 1.0 - u * cap;
    let sine = ((1.0 - cosine) * (1.0 + cosine)).sqrt();
    let angle = std::f64::consts::TAU * v;
    let direction = axis * cosine + (right * angle.cos() + up * angle.sin()) * sine;
    let along = distance2.sqrt() * cosine;
    let discriminant = (LAMP_RADIUS * LAMP_RADIUS - distance2 * sine * sine).max(0.0);
    let origin = target + direction * (along - discriminant.sqrt());
    let weight = 2.0 * cap / (LAMP_RADIUS * LAMP_RADIUS) * (-direction.2).max(0.0);
    (origin, weight)
}
#[cfg(test)]
pub fn lamp_sample(lamp: P, target: P, x: usize, y: usize) -> P {
    sphere_sample(lamp, target, radical(x + 1, 2), radical(y + 1, 3)).0
}
/// Direction-cell count and source integration count are independent of the
/// receiver grid. Samples are fixed across successive poses at each quality.
pub const DRAG_DIRECTIONS: usize = 208;
pub const DRAG_SOURCE_SAMPLES: usize = 1;
pub const SETTLED_DIRECTIONS: usize = 208;
pub const SOURCE_SAMPLES: usize = 4;
/// Unoccluded spherical lamp irradiance is analytic: projected solid angle of a
/// uniformly luminous sphere is pi R² cos(theta)/distance². Same normalization
/// as sphere_sample; used only for the matched peak diagnostic, not deposition.
pub fn matched_peak(lamp: P) -> f32 {
    let mut peak = 0.0_f64;
    for y in 0..NY {
        for x in 0..NX {
            let d = P(32.5 + x as f64 * 5.0, 132.5 + y as f64 * 5.0, RECEIVER) - lamp;
            peak = peak.max(15000.0 * d.2 / d.dot(d).powf(1.5));
        }
    }
    peak as f32
}
#[derive(Clone, Debug, Default)]
pub struct Illumination {
    pub grid: Vec<f32>,
    pub input: f64,
    pub received: f64,
    pub escaped: f64,
    pub cutoff: f64,
    pub tir: u32,
}
impl Illumination {
    pub fn peak(&self) -> f32 {
        self.grid.iter().copied().fold(0.0, f32::max)
    }
}
/// Finite-source integration with a declared, fixed receiver tent basis.
/// Per-ray power = target-cell area / source_samples * source solid angle
/// times receiver cosine / (pi R²). Escaped rays deposit this transported power;
/// no post blur, temporal history, exposure fitting, or image-space focus.
pub fn illuminate(s: &Solid, lamp: P, index: f64, budget: u32, samples: usize) -> Illumination {
    illuminate_samples(s, lamp, index, budget, samples, SOURCE_SAMPLES)
}
pub fn illuminate_samples(
    s: &Solid,
    lamp: P,
    index: f64,
    budget: u32,
    samples: usize,
    source_samples: usize,
) -> Illumination {
    assert!(samples >= 2 && source_samples.is_power_of_two());
    let strata_x = 1 << source_samples.ilog2().div_ceil(2);
    let strata_y = source_samples / strata_x;
    let mut out = Illumination {
        grid: vec![0.0; NX * NY],
        ..Default::default()
    };
    let rows = samples / 2;
    let dx = 1040.0 / samples as f64;
    let dy = 520.0 / rows as f64;
    for y in 0..rows {
        for x in 0..samples {
            // Stratify the aperture, NOT the receiver after transport. A regular
            // subcell lattice exactly integrates broad direct light without random
            // deposition grain; independent low-discrepancy source coordinates
            // integrate the emitter. No sample coordinates depend on scene pose.
            let cell = y * samples + x + 1;
            for k in 0..source_samples {
                let target = P(
                    30.0 + (x as f64 + ((k % strata_x) as f64 + 0.5) / strata_x as f64) * dx,
                    130.0 + (y as f64 + ((k / strata_x) as f64 + 0.5) / strata_y as f64) * dy,
                    RECEIVER,
                );
                let (origin, irradiance) = sphere_sample(
                    lamp,
                    target,
                    (radical(k + 1, 2) + radical(cell, 5)).fract(),
                    (radical(k + 1, 3) + radical(cell, 7)).fract(),
                );
                let energy = dx * dy / source_samples as f64 * irradiance;
                out.input += energy;
                let t = trace(s, origin, target - origin, index, budget, false);
                out.cutoff += t.cutoff * energy;
                out.tir += t.tir;
                for ray in t.escaped {
                    let distance = (RECEIVER - ray.o.2) / ray.d.2;
                    if ray.d.2 <= 1e-8 || distance < 0.0 {
                        out.escaped += ray.energy * energy;
                        continue;
                    }
                    let p = ray.o + ray.d * distance;
                    let gx = (p.0 - 30.0) / 5.0 - 0.5;
                    let gy = (p.1 - 130.0) / 5.0 - 0.5;
                    let ix = gx.floor() as isize;
                    let iy = gy.floor() as isize;
                    let fx = gx - gx.floor();
                    let fy = gy - gy.floor();
                    for (ox, wx) in [(0, 1.0 - fx), (1, fx)] {
                        for (oy, wy) in [(0, 1.0 - fy), (1, fy)] {
                            let (px, py) = (ix + ox, iy + oy);
                            let e = ray.energy * energy * wx * wy;
                            if px >= 0 && px < NX as isize && py >= 0 && py < NY as isize {
                                // Irradiance, scaled by a declared common display exposure.
                                out.grid[py as usize * NX + px as usize] +=
                                    (e * 15000.0 / 25.0) as f32;
                                out.received += e;
                            } else {
                                out.escaped += e;
                            }
                        }
                    }
                }
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dielectric_3d_matches_independent_planar_reference_and_grazing() {
        use crate::math::{interface, V};
        for index in [1.0, 1.33, 1.5, 2.0] {
            for reverse in [false, true] {
                for degrees in 0..90 {
                    let angle = (degrees as f64).to_radians();
                    let d = P(angle.sin(), 0.0, angle.cos());
                    let (a, b) = if reverse { (index, 1.0) } else { (1.0, index) };
                    let actual = split(d, P(0.0, 0.0, -1.0), a, b);
                    let expected = interface(V(d.0, d.2), V(0.0, -1.0), a, b).unwrap();
                    assert!((actual.r - expected.reflectance).abs() < 1e-12);
                    assert!((actual.reflected.dot(actual.reflected) - 1.0).abs() < 1e-12);
                    match (actual.transmitted, expected.transmitted) {
                        (Some(x), Some(y)) => {
                            assert!((x.0 - y.0).abs() + (x.2 - y.1).abs() < 1e-10)
                        }
                        (None, None) => {}
                        _ => panic!("3D/planar TIR mismatch"),
                    }
                }
            }
        }
        let reflect = |deg: f64| {
            let a = deg.to_radians();
            split(P(a.sin(), 0.0, a.cos()), P(0.0, 0.0, -1.0), 1.0, 1.5).r
        };
        assert!(
            reflect(89.0) > 0.9 && reflect(80.0) > reflect(60.0) && reflect(60.0) > reflect(0.0)
        );
    }
    #[test]
    fn energy_split_tir_and_bounce_budget() {
        let f = split(P(0.0, 0.0, 1.0), P(0.0, 0.0, -1.0), 1.0, 1.5);
        assert!((f.r - 0.04).abs() < 1e-12);
        assert_eq!(split(P(1.0, 0.0, 0.0), P(0.0, 0.0, -1.0), 1.0, 1.0).r, 0.0);
        assert!(
            split(P(0.9, 0.0, 0.435889894).unit(), P(0.0, 0.0, -1.0), 1.5, 1.0)
                .transmitted
                .is_none()
        );
        let s = Solid::default();
        for budget in 1..=6 {
            for x in (350..570).step_by(7) {
                let t = trace(
                    &s,
                    P(x as f64, 350.0, -250.0),
                    P(0.0, 0.0, 1.0),
                    1.5,
                    budget,
                    true,
                );
                assert!(
                    (t.cutoff + t.escaped.iter().map(|r| r.energy).sum::<f64>() - 1.0).abs()
                        < 1e-10
                );
                assert!(t.hits <= (1 << budget) - 1);
                assert!(t.escaped.iter().all(|r| r.depth <= budget));
            }
        }
        let t = trace(&s, P(460.0, 355.0, 40.0), P(1.0, 0.0, 0.0), 1.5, 3, true);
        assert!(t.tir > 0);
        assert!(t.cutoff > 0.0);
        assert!(t.segments.iter().any(|s| s.event == Event::Tir));
        assert!(t.segments.iter().any(|s| s.event == Event::Cutoff));
    }
    #[test]
    fn genuine_union_no_phantom_overlap_interface_and_deformation() {
        let mut s = Solid {
            second: true,
            ..Solid::default()
        };
        s.centers[1] = P(620.0, 355.0, 0.0);
        assert!(s.contains(P(540.0, 355.0, 0.0)));
        // A horizontal traversal must span BOTH lobes, crossing only exterior boundaries.
        let a = s.hit(P(200.0, 355.0, 0.0), P(1.0, 0.0, 0.0)).unwrap();
        let b = s.hit(a.p, P(1.0, 0.0, 0.0)).unwrap();
        assert!((a.p.0 - 342.0).abs() < 1e-9);
        assert!((b.p.0 - 738.0).abs() < 1e-9);
        assert!(s.hit(b.p, P(1.0, 0.0, 0.0)).is_none());
        let t = trace(&s, P(200.0, 355.0, 0.0), P(1.0, 0.0, 0.0), 1.0, 6, true);
        assert_eq!(t.hits, 0); // index-matched interfaces are optically absent
        for budget in 1..=6 {
            let matched = trace(
                &s,
                P(200.0, 355.0, 0.0),
                P(1.0, 0.0, 0.0),
                1.0,
                budget,
                true,
            );
            assert_eq!(matched.cutoff, 0.0);
            assert_eq!(matched.escaped[0].energy, 1.0);
        }
        assert_eq!(t.cutoff, 0.0);
        for i in 0..=100 {
            assert!(s.contains(P(343.0 + 394.0 * i as f64 / 100.0, 355.0, 0.0)));
        }
        s.radii = P(150.0, 74.0, 52.0);
        let a = s.hit(P(460.0, 355.0, -250.0), P(0.0, 0.0, 1.0)).unwrap();
        assert!((a.p.2 + 52.0).abs() < 1e-9);
        assert!((a.n.dot(a.n) - 1.0).abs() < 1e-12);
        s.second = false;
        let off = s.hit(P(570.0, 355.0, -250.0), P(0.0, 0.0, 1.0)).unwrap();
        assert!(off.n.0 > 0.0 && off.n.2 < 0.0);
    }
    #[test]
    fn forward_focus_match_baseline_lamp_motion_and_energy() {
        for x in 0..100 {
            let lamp = P(350.0, 260.0, -320.0);
            let target = P(450.0, 400.0, RECEIVER);
            let sample = lamp_sample(lamp, target, x, 7) - lamp;
            assert!((sample.dot(sample).sqrt() - LAMP_RADIUS).abs() < 1e-9);
            assert!(sample.dot(target - lamp) > 0.0);
        }
        let s = Solid::default();
        let lamp = P(350.0, 260.0, -320.0);
        let glass = illuminate(&s, lamp, 1.5, 6, 200);
        let matched = illuminate(&s, lamp, 1.0, 6, 200);
        let absent = illuminate(
            &Solid {
                centers: [P(-5000.0, 0.0, 0.0); 2],
                ..s
            },
            lamp,
            1.0,
            6,
            200,
        );
        for (a, b) in matched.grid.iter().zip(&absent.grid) {
            assert!((a - b).abs() < 1e-6);
        }
        eprintln!(
            "focus peak={} matched={} ratio={} input={} received={} cutoff={}",
            glass.peak(),
            matched.peak(),
            glass.peak() / matched.peak(),
            glass.input,
            glass.received,
            glass.cutoff
        );
        assert!(glass.peak() > matched.peak() * 2.0);
        for i in [&glass, &matched] {
            assert!((i.input - i.received - i.escaped - i.cutoff).abs() < 1e-9);
        }
        let moved = illuminate(&s, lamp + P(160.0, 0.0, 0.0), 1.5, 6, 200);
        assert!(
            glass
                .grid
                .iter()
                .zip(moved.grid)
                .map(|(a, b)| (a - b).abs())
                .sum::<f32>()
                > 10.0
        );
        let h = s.hit(P(450.0, 340.0, -300.0), P(0.0, 0.0, 1.0)).unwrap();
        let reflected = split(P(0.0, 0.0, 1.0), h.n, 1.0, 1.5).reflected;
        assert!(
            (reflected.dot((lamp - h.p).unit())
                - reflected.dot((lamp + P(320.0, 100.0, 0.0) - h.p).unit()))
            .abs()
                > 0.01
        );
    }
}
