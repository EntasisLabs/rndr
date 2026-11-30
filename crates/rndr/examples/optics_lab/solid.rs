//! Example-local convex solid geometry. World units are logical bench points.
use super::math::{End, V};
use std::ops::{Add, Mul, Sub};
const EPS: f64 = 1e-8;
#[derive(Clone, Copy, Debug, PartialEq)]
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
        Self(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
}
impl Mul<f64> for P {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self(self.0 * b, self.1 * b, self.2 * b)
    }
}
impl P {
    pub fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn cross(self, b: Self) -> Self {
        Self(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    pub fn unit(self) -> Option<Self> {
        let l = self.dot(self).sqrt();
        (l.is_finite() && l > EPS).then(|| self * (1.0 / l))
    }
    pub fn project(self) -> V {
        V(
            70.0 + 0.88 * self.0 - 0.45 * self.2,
            100.0 + 0.86 * self.1 - 0.13 * self.0 - 0.36 * self.2,
        )
    }
}
pub const D: P = P(1.0, 0.0, 0.0);
pub fn source(y: f64, z: f64) -> P {
    P(110.0, 280.0 + y, z)
}
pub fn screen_corners() -> [P; 4] {
    [
        P(900.0, 210.0, -170.0),
        P(900.0, 700.0, -170.0),
        P(900.0, 700.0, 170.0),
        P(900.0, 210.0, 170.0),
    ]
}
pub fn receiver(p: P, d: P) -> Option<P> {
    if d.0 <= EPS {
        return None;
    }
    let t = (900.0 - p.0) / d.0;
    let q = p + d * t;
    (t > EPS && (210.0..=700.0).contains(&q.1) && q.2.abs() <= 170.0).then_some(q)
}
#[derive(Clone, Debug)]
pub struct Face {
    pub points: Vec<P>,
    pub normal: P,
}
#[derive(Clone, Debug)]
pub struct Solid {
    pub faces: Vec<Face>,
}
impl Solid {
    pub fn new(yaw: f64, pitch: f64, slab: bool) -> Self {
        let base = super::math::shape(slab, 0.0);
        let transform = |p: V, z: f64| {
            let x = p.0 - 420.0;
            let y = p.1 - 280.0;
            let (s, c) = yaw.sin_cos();
            let (x, y) = (c * x - s * y, s * x + c * y);
            let (s, c) = pitch.sin_cos();
            P(420.0 + c * x + s * z, 280.0 + y, -s * x + c * z)
        };
        let a: Vec<_> = base.iter().map(|p| transform(*p, -70.0)).collect();
        let b: Vec<_> = base.iter().map(|p| transform(*p, 70.0)).collect();
        let mut polys = Vec::new();
        for i in 0..base.len() {
            let j = (i + 1) % base.len();
            polys.push(vec![a[i], a[j], b[j], b[i]]);
        }
        polys.push(a);
        polys.push(b);
        let center = P(420.0, 280.0, 0.0);
        Self {
            faces: polys
                .into_iter()
                .map(|mut points| {
                    let mut normal = (points[1] - points[0])
                        .cross(points[2] - points[0])
                        .unit()
                        .unwrap();
                    if normal.dot(points[0] - center) < 0.0 {
                        normal = normal * -1.0;
                        points.reverse();
                    }
                    Face { points, normal }
                })
                .collect(),
        }
    }
    /// Convex half-space clipping. Stable face-index tie break at shared edges.
    /// Parallel coplanar rays do not cross that face. Origins on a boundary are
    /// not nudged: strictly positive distance and skip prevent self-intersection.
    pub fn hit(&self, o: P, d: P, skip: Option<usize>) -> Option<Hit> {
        let d = d.unit()?;
        let mut best = f64::INFINITY;
        let mut result = None;
        for (i, f) in self.faces.iter().enumerate() {
            if skip == Some(i) {
                continue;
            }
            let den = d.dot(f.normal);
            if den.abs() < EPS {
                continue;
            }
            let t = (f.points[0] - o).dot(f.normal) / den;
            if t <= EPS || t >= best - EPS {
                continue;
            }
            let p = o + d * t;
            if self
                .faces
                .iter()
                .all(|g| (p - g.points[0]).dot(g.normal) <= EPS)
            {
                best = t;
                result = Some(Hit {
                    point: p,
                    normal: f.normal,
                    face: i,
                });
            }
        }
        result
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub point: P,
    pub normal: P,
    pub face: usize,
}
/// Unit vector Snell + exact unpolarized Fresnel power. Normal opposes ray.
/// None is invalid input; Some((None,0)) is TIR (strictly negative radicand).
pub fn interface(d: P, n: P, n1: f64, n2: f64) -> Option<(Option<P>, f64)> {
    let (d, n) = (d.unit()?, n.unit()?);
    if !n1.is_finite() || !n2.is_finite() || n1 <= 0.0 || n2 <= 0.0 || d.dot(n) > EPS {
        return None;
    }
    if n1 == n2 {
        return Some((Some(d), 1.0));
    }
    let ci = (-d.dot(n)).clamp(0.0, 1.0);
    let eta = n1 / n2;
    let k = 1.0 - eta * eta * (1.0 - ci * ci);
    if k < 0.0 {
        return Some((None, 0.0));
    }
    let ct = k.sqrt();
    let t = (d * eta + n * (eta * ci - ct)).unit()?;
    let rs = (n1 * ci - n2 * ct) / (n1 * ci + n2 * ct);
    let rp = (n2 * ci - n1 * ct) / (n2 * ci + n1 * ct);
    Some((Some(t), 1.0 - (rs * rs + rp * rp) * 0.5))
}
#[derive(Debug)]
pub struct Trace {
    pub entry: Option<Hit>,
    pub exit: Option<Hit>,
    pub screen: Option<P>,
    pub end: End,
    pub power: [f64; 3],
}
impl Trace {
    pub fn signature(&self) -> (Option<usize>, Option<usize>, End, bool) {
        (
            self.entry.map(|h| h.face),
            self.exit.map(|h| h.face),
            self.end,
            self.screen.is_some(),
        )
    }
}
pub fn trace(s: &Solid, o: P, d: P, n: f64) -> Trace {
    let mut t = Trace {
        entry: None,
        exit: None,
        screen: None,
        end: End::Invalid,
        power: [1.0, 0.0, 0.0],
    };
    let Some(d) = d.unit() else {
        return t;
    };
    if !n.is_finite() || n <= 0.0 {
        return t;
    }
    let Some(a) = s.hit(o, d, None) else {
        t.end = End::Miss;
        t.screen = receiver(o, d);
        t.power = [1.0; 3];
        return t;
    };
    t.entry = Some(a);
    let Some((Some(inside), p)) = interface(d, a.normal, 1.0, n) else {
        return t;
    };
    t.power[1] = p;
    let Some(b) = s.hit(a.point, inside, Some(a.face)) else {
        return t;
    };
    t.exit = Some(b);
    let Some((out, p2)) = interface(inside, b.normal * -1.0, n, 1.0) else {
        return t;
    };
    if let Some(out) = out {
        t.end = End::Transmitted;
        t.screen = receiver(b.point, out);
        t.power[2] = p * p2;
    } else {
        t.end = End::TotalInternalReflection;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normals_finite_faces_and_depth() {
        let s = Solid::new(0.0, 0.0, false);
        assert_eq!(s.faces.len(), 5);
        for f in &s.faces {
            assert!((f.normal.dot(f.normal) - 1.0).abs() < 1e-12);
            for p in &f.points {
                assert!((*p - f.points[0]).dot(f.normal).abs() < 1e-10);
            }
            assert!((f.points[0] - P(420.0, 280.0, 0.0)).dot(f.normal) > 0.0);
        }
        let side = s.hit(source(0.0, 0.0), D, None).unwrap();
        assert!(side.face < 3);
        assert!(
            s.hit(source(0.0, 71.0), D, None).is_none(),
            "infinite extrusion would falsely hit"
        );
        let cap = s
            .hit(P(420.0, 280.0, 200.0), P(0.0, 0.0, -1.0), None)
            .unwrap();
        assert_eq!(cap.face, 4);
        assert!((cap.point.2 - 70.0).abs() < 1e-10);
        assert!(s.hit(source(0.0, 0.0), P(0.0, 0.0, 0.0), None).is_none());
        assert!(s.hit(P(f64::NAN, 0.0, 0.0), D, None).is_none());
        // Shared edge hits have a deterministic tie, no NaN or imaginary face.
        let edge = s.hit(P(0.0, 280.0, 70.0), D, None).unwrap();
        assert_eq!(edge.face, side.face);
    }
    #[test]
    fn finite_caps_change_transport_not_just_projection() {
        let s = Solid::new(-0.7, -0.9, false);
        let finite = trace(&s, source(0.0, 0.0), D, 1.64);
        assert_eq!(finite.entry.unwrap().face, 4);
        assert_eq!(finite.exit.unwrap().face, 3);
        assert_eq!(finite.end, End::Transmitted);
        let mut infinite = s.clone();
        infinite.faces.truncate(3);
        let unbounded = trace(&infinite, source(0.0, 0.0), D, 1.64);
        assert!(unbounded.entry.is_some_and(|h| h.face < 3));
        assert_ne!(finite.screen, unbounded.screen);
        println!(
            "finite cap transport screen={:?}; infinite-depth counterpart={:?} {:?}",
            finite.screen, unbounded.screen, unbounded.end
        );
        let missed = trace(&Solid::new(0.0, 0.0, false), source(0.0, 71.0), D, 1.64);
        assert_eq!(missed.end, End::Miss);
        assert_eq!(missed.screen, Some(P(900.0, 280.0, 71.0)));
    }
    #[test]
    fn snell_fresnel_critical_and_invalid() {
        let n = P(-1.0, 0.0, 0.0);
        for angle in [0.0_f64, 0.2, 0.7, 1.2] {
            let d = P(angle.cos(), angle.sin(), 0.0);
            let (t, p) = interface(d, n, 1.0, 1.6).unwrap();
            let t = t.unwrap();
            assert!((t.1 - angle.sin() / 1.6).abs() < 1e-12);
            assert!((t.dot(t) - 1.0).abs() < 1e-12);
            assert!((0.0..=1.0).contains(&p));
            let (back, _) = interface(t * -1.0, n * -1.0, 1.6, 1.0).unwrap();
            assert!((back.unwrap() + d).dot(back.unwrap() + d) < 1e-20);
        }
        // Coordinate-free Snell tangential momentum, with all XYZ components.
        let normal = P(-0.8, 0.36, 0.48).unit().unwrap();
        let tangent = normal.cross(P(0.2, 0.7, -0.4)).unit().unwrap();
        let incident = normal * -0.7_f64.cos() + tangent * 0.7_f64.sin();
        let (out, _) = interface(incident, normal, 1.0, 1.6).unwrap();
        let out = out.unwrap();
        let residual = incident.cross(normal) - out.cross(normal) * 1.6;
        assert!(residual.dot(residual) < 1e-24);
        assert!((out.dot(out) - 1.0).abs() < 1e-12);
        assert!((interface(D, n, 1.0, 1.5).unwrap().1 - 0.96).abs() < 1e-12);
        let critical = (1.0_f64 / 1.6).asin();
        for (offset, tir) in [(-1e-7, false), (1e-7, true)] {
            let a = critical + offset;
            let (t, _) = interface(P(a.cos(), a.sin(), 0.0), n, 1.6, 1.0).unwrap();
            assert_eq!(t.is_none(), tir);
        }
        assert!(interface(D, n, f64::NAN, 1.0).is_none());
        assert!(interface(D, n * -1.0, 1.0, 1.5).is_none());
    }
    #[test]
    fn receiver_two_axes_order_overlap_and_planar_reference() {
        for pitch in [0.0, 15_f64.to_radians()] {
            let s = Solid::new(0.0, pitch, false);
            let matched = trace(&s, source(0.0, 0.0), D, 1.0);
            let q = matched.screen.unwrap() - P(900.0, 280.0, 0.0);
            assert!(q.dot(q) < 1e-20);
            assert_eq!(matched.power, [1.0; 3]);
            let mut previous = f64::INFINITY;
            for nm in (420..=680).step_by(2) {
                let n = super::super::math::ior(nm as f64, true, false);
                let t = trace(&s, source(0.0, 0.0), D, n);
                let p = t
                    .screen
                    .unwrap_or_else(|| panic!("pitch={pitch} nm={nm} trace={t:?}"));
                assert!(p.1 < previous);
                previous = p.1;
                assert!((0.0..=t.power[1]).contains(&t.power[2]));
                if pitch == 0.0 {
                    let old = super::super::math::trace(
                        V(110.0, 280.0),
                        V(1.0, 0.0),
                        &super::super::math::shape(false, 0.0),
                        n,
                    );
                    let e = old.exit.unwrap().point;
                    let d = old.outgoing.unwrap();
                    let y = e.1 + (900.0 - e.0) * d.1 / d.0;
                    assert!((p.1 - y).abs() < 1e-9);
                    assert!(p.2.abs() < 1e-10);
                }
                if [420, 550, 680].contains(&nm) {
                    println!(
                        "pitch={:.1} nm={nm} u={:.6} v={:.6} faces={:?}->{:?}",
                        pitch.to_degrees(),
                        p.1 - 280.0,
                        p.2,
                        t.entry.map(|h| h.face),
                        t.exit.map(|h| h.face)
                    );
                }
            }
            let a = trace(
                &s,
                source(0.0, 0.0),
                D,
                super::super::math::ior(420.0, false, false),
            )
            .screen
            .unwrap();
            let b = trace(
                &s,
                source(0.0, 0.0),
                D,
                super::super::math::ior(680.0, false, false),
            )
            .screen
            .unwrap();
            assert_eq!(a, b);
            assert!(a.1 > 400.0);
        }
        let a = trace(&Solid::new(0.0, 0.0, false), source(0.0, 0.0), D, 1.62)
            .screen
            .unwrap();
        let b = trace(
            &Solid::new(0.0, 15_f64.to_radians(), false),
            source(0.0, 0.0),
            D,
            1.62,
        )
        .screen
        .unwrap();
        assert!(
            (a.1 - b.1).abs() > 5.0 && (a.2 - b.2).abs() > 10.0,
            "real screen-local movement on both axes"
        );
    }
    #[test]
    fn rotation_sweep_includes_caps_misses_tir() {
        let (mut cap, mut miss, mut tir) = (false, false, false);
        for y in -7..=7 {
            for p in -9..=9 {
                for z in [0.0, 65.0, 80.0] {
                    let s = Solid::new(y as f64 / 10.0, p as f64 / 10.0, false);
                    let t = trace(&s, source(0.0, z), D, 1.64);
                    if !cap
                        && (t.entry.is_some_and(|h| h.face >= 3)
                            || t.exit.is_some_and(|h| h.face >= 3))
                    {
                        println!("finite cap fixture yaw={} pitch={} source_z={z} entry={:?} exit={:?} end={:?}",y as f64/10.0,p as f64/10.0,t.entry,t.exit,t.end);
                    }
                    cap |=
                        t.entry.is_some_and(|h| h.face >= 3) || t.exit.is_some_and(|h| h.face >= 3);
                    miss |= t.end == End::Miss;
                    tir |= t.end == End::TotalInternalReflection;
                    if t.end == End::TotalInternalReflection {
                        assert!(t.screen.is_none());
                        assert_eq!(t.power[2], 0.0);
                    }
                    for h in [t.entry, t.exit].into_iter().flatten() {
                        assert!(h.point.dot(h.point).is_finite());
                    }
                }
            }
        }
        assert!(cap && miss && tir, "cap={cap} miss={miss} tir={tir}");
    }
}
