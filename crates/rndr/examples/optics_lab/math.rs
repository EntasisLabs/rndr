//! CPU-only reference, y down, logical points; convex polygons have positive
//! signed area (clockwise on screen). Normals point out of the glass.
//! Cauchy n(λ) = A + B/λ², λ in micrometres, A=1.58, B=0.0120 µm².
//! Illustrative flint-like glass, not a fit/certification for a named glass.
use std::ops::{Add, Mul, Sub};
const EPS: f64 = 1e-7;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct V(pub f64, pub f64);
impl Add for V {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1)
    }
}
impl Mul<f64> for V {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self(self.0 * b, self.1 * b)
    }
}
impl V {
    pub fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1
    }
    fn cross(self, b: Self) -> f64 {
        self.0 * b.1 - self.1 * b.0
    }
    pub fn unit(self) -> Option<Self> {
        let l = self.dot(self).sqrt();
        (l.is_finite() && l > EPS).then(|| self * (1.0 / l))
    }
    pub fn rotate(self, a: f64) -> Self {
        Self(
            self.0 * a.cos() - self.1 * a.sin(),
            self.0 * a.sin() + self.1 * a.cos(),
        )
    }
    pub fn xy(self) -> [f32; 2] {
        [self.0 as f32, self.1 as f32]
    }
}
pub fn ior(nm: f64, dispersion: bool, matched: bool) -> f64 {
    if matched {
        1.0
    } else {
        let um = if dispersion { nm / 1000.0 } else { 0.55 };
        1.58 + 0.0120 / (um * um)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bend {
    Transmitted(V),
    TotalInternalReflection,
    Invalid,
}
/// Normal must oppose the incident direction. Invalid inputs never yield a ray.
pub fn refract(d: V, n: V, n1: f64, n2: f64) -> Bend {
    let (Some(d), Some(n)) = (d.unit(), n.unit()) else {
        return Bend::Invalid;
    };
    if !n1.is_finite() || !n2.is_finite() || n1 <= 0.0 || n2 <= 0.0 || d.dot(n) > EPS {
        return Bend::Invalid;
    }
    let c = (-d.dot(n)).clamp(0.0, 1.0);
    let eta = n1 / n2;
    let k = 1.0 - eta * eta * (1.0 - c * c);
    if k < -EPS {
        return Bend::TotalInternalReflection;
    }
    match (d * eta + n * (eta * c - k.max(0.0).sqrt())).unit() {
        Some(t) => Bend::Transmitted(t),
        None => Bend::Invalid,
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub point: V,
    pub normal: V,
    pub face: usize,
}
/// Nearest forward ray/segment intersection; skip last face, never shift the
/// optical intersection itself. Parallel/zero edges and zero rays are misses.
pub fn intersect(origin: V, dir: V, polygon: &[V], skip: Option<usize>) -> Option<Hit> {
    let dir = dir.unit()?;
    let mut nearest = f64::INFINITY;
    let mut hit = None;
    for i in 0..polygon.len() {
        if skip == Some(i) {
            continue;
        }
        let a = polygon[i];
        let edge = polygon[(i + 1) % polygon.len()] - a;
        let den = dir.cross(edge);
        if !den.is_finite() || den.abs() < EPS {
            continue;
        }
        let delta = a - origin;
        let t = delta.cross(edge) / den;
        let u = delta.cross(dir) / den;
        if t > EPS && t < nearest && (-EPS..=1.0 + EPS).contains(&u) {
            let normal = V(edge.1, -edge.0).unit()?;
            nearest = t;
            hit = Some(Hit {
                point: origin + dir * t,
                normal,
                face: i,
            });
        }
    }
    hit
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Miss,
    Transmitted,
    TotalInternalReflection,
    Invalid,
}
#[derive(Debug)]
pub struct Trace {
    pub entry: Option<Hit>,
    pub exit: Option<Hit>,
    pub outgoing: Option<V>,
    pub end: End,
}
pub fn trace(origin: V, dir: V, polygon: &[V], index: f64) -> Trace {
    let mut result = Trace {
        entry: None,
        exit: None,
        outgoing: None,
        end: End::Miss,
    };
    let Some(entry) = intersect(origin, dir, polygon, None) else {
        return result;
    };
    result.entry = Some(entry);
    let inside = match refract(dir, entry.normal, 1.0, index) {
        Bend::Transmitted(d) => d,
        _ => {
            result.end = End::Invalid;
            return result;
        }
    };
    let Some(exit) = intersect(entry.point, inside, polygon, Some(entry.face)) else {
        result.end = End::Invalid;
        return result;
    };
    result.exit = Some(exit);
    match refract(inside, exit.normal * -1.0, index, 1.0) {
        Bend::Transmitted(d) => {
            result.outgoing = Some(d);
            result.end = End::Transmitted
        }
        Bend::TotalInternalReflection => result.end = End::TotalInternalReflection,
        Bend::Invalid => result.end = End::Invalid,
    }
    result
}
pub fn shape(slab: bool, angle: f64) -> Vec<V> {
    let vertices = if slab {
        vec![
            V(-70.0, -160.0),
            V(70.0, -160.0),
            V(70.0, 160.0),
            V(-70.0, 160.0),
        ]
    } else {
        vec![V(0.0, -150.0), V(110.0, 110.0), V(-110.0, 110.0)]
    };
    vertices
        .into_iter()
        .map(|p| p.rotate(angle) + V(420.0, 280.0))
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn default_trace(n: f64) -> Trace {
        trace(V(60.0, 280.0), V(1.0, 0.0), &shape(false, 0.0), n)
    }
    #[test]
    fn red_blue_ordering() {
        let r = default_trace(ior(680.0, true, false));
        let b = default_trace(ior(420.0, true, false));
        assert!(b.outgoing.unwrap().1 > r.outgoing.unwrap().1);
        assert!(ior(420.0, true, false) > ior(680.0, true, false));
    }
    #[test]
    fn dispersion_off_collapses_but_bends() {
        let d = default_trace(ior(420.0, false, false)).outgoing.unwrap();
        assert!(d.1 > 0.1);
        assert_eq!(d, default_trace(ior(680.0, false, false)).outgoing.unwrap());
    }
    #[test]
    fn matched_is_straight() {
        let t = default_trace(1.0);
        assert!((t.outgoing.unwrap() - V(1.0, 0.0)).dot(t.outgoing.unwrap() - V(1.0, 0.0)) < 1e-20);
        assert!((t.exit.unwrap().point.1 - 280.0).abs() < EPS);
    }
    #[test]
    fn parallel_slab_exits_parallel_with_shift() {
        for angle in [-0.5, -0.2, 0.2, 0.5] {
            let t = trace(V(60.0, 280.0), V(1.0, 0.0), &shape(true, angle), 1.52);
            let d = t.outgoing.unwrap();
            assert!((d.0 - 1.0).abs() < EPS && d.1.abs() < EPS);
            assert!((t.exit.unwrap().point.1 - 280.0).abs() > 1.0);
        }
    }
    #[test]
    fn tir_has_no_transmission() {
        assert_eq!(
            refract(V(0.8, 0.6), V(0.0, -1.0), 1.52, 1.0),
            Bend::TotalInternalReflection
        );
        let t = default_trace(2.0);
        assert_eq!(t.end, End::TotalInternalReflection);
        assert!(t.outgoing.is_none());
    }
    #[test]
    fn normal_incidence_and_unit_normals() {
        assert_eq!(
            refract(V(1.0, 0.0), V(-1.0, 0.0), 1.0, 1.52),
            Bend::Transmitted(V(1.0, 0.0))
        );
        let t = default_trace(1.52);
        for h in [t.entry.unwrap(), t.exit.unwrap()] {
            assert!((h.normal.dot(h.normal) - 1.0).abs() < EPS);
        }
    }
    #[test]
    fn degenerate_and_miss_are_stable() {
        for p in [vec![], vec![V(0.0, 0.0)], vec![V(0.0, 0.0); 3]] {
            assert!(intersect(V(0.0, 0.0), V(1.0, 0.0), &p, None).is_none());
        }
        assert!(intersect(V(0.0, 0.0), V(0.0, 0.0), &shape(false, 0.0), None).is_none());
        assert!(intersect(V(60.0, 0.0), V(-1.0, 0.0), &shape(false, 0.0), None).is_none());
        assert_eq!(
            refract(V(f64::NAN, 0.0), V(-1.0, 0.0), 1.0, 1.5),
            Bend::Invalid
        );
    }
    #[test]
    fn oblique_snell_matches_scalar_law() {
        let theta = 30_f64.to_radians();
        let Bend::Transmitted(d) = refract(V(theta.cos(), theta.sin()), V(-1.0, 0.0), 1.0, 1.6)
        else {
            panic!("expected transmission")
        };
        assert!((d.1 - theta.sin() / 1.6).abs() < 1e-12);
        let Bend::Transmitted(back) = refract(d, V(-1.0, 0.0), 1.6, 1.0) else {
            panic!("expected transmission")
        };
        assert!((back.1 - theta.sin()).abs() < 1e-12);
    }
    #[test]
    fn rotation_sweep_is_finite_and_includes_real_tir() {
        let mut tir = 0;
        for slab in [false, true] {
            for step in -70..=70 {
                for nm in [420.0, 550.0, 680.0] {
                    let t = trace(
                        V(60.0, 280.0),
                        V(1.0, 0.0),
                        &shape(slab, step as f64 / 100.0),
                        ior(nm, true, false),
                    );
                    assert_ne!(t.end, End::Invalid);
                    for h in [t.entry, t.exit].into_iter().flatten() {
                        assert!(h.point.0.is_finite() && h.point.1.is_finite());
                        assert!((h.normal.dot(h.normal) - 1.0).abs() < EPS);
                    }
                    if t.end == End::TotalInternalReflection {
                        tir += 1;
                        assert!(t.outgoing.is_none());
                    }
                    if let Some(d) = t.outgoing {
                        assert!((d.dot(d) - 1.0).abs() < EPS);
                    }
                }
            }
        }
        assert!(tir > 0);
    }
}
