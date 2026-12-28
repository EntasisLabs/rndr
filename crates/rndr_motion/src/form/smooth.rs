//! Which way is out at each corner of a solid that is only known by its triangles.

use std::collections::HashMap;

use glam::DVec3;

/// Two triangles are on one flat side when their normals are this alike.
const FLAT: f64 = 1.0 - 1e-7;

/// The way out at each corner of each triangle. Where two triangles meet it bends from one
/// to the other when their normals are at least `alike`.
///
/// A flat side stays flat right up to where a bend begins: each side counts for as much
/// as it is large, however it was cut into triangles.
pub(crate) fn normals(places: &[DVec3], corners: &[[u32; 3]], alike: f64) -> Vec<[DVec3; 3]> {
    let across = |c: &[u32; 3]| {
        let [a, b, c] = c.map(|v| places[v as usize]);
        (b - a).cross(c - a)
    };
    let areas: Vec<f64> = corners.iter().map(|c| across(c).length()).collect();
    let own: Vec<DVec3> = corners
        .iter()
        .map(|c| across(c).normalize_or_zero())
        .collect();
    let mut side: Vec<u32> = (0..corners.len() as u32).collect();
    let mut open: HashMap<[u32; 2], u32> = HashMap::with_capacity(corners.len() * 2);
    for (at, c) in corners.iter().enumerate() {
        for [from, to] in [[c[0], c[1]], [c[1], c[2]], [c[2], c[0]]] {
            match open.remove(&[to, from]) {
                Some(other) if own[at].dot(own[other as usize]) > FLAT => {
                    let (a, b) = (top(&mut side, at as u32), top(&mut side, other));
                    side[a as usize] = b;
                }
                Some(_) => {}
                None => {
                    open.insert([from, to], at as u32);
                }
            }
        }
    }
    let mut large = vec![0.0; corners.len()];
    for (at, area) in areas.iter().enumerate() {
        large[top(&mut side, at as u32) as usize] += area;
    }
    let mut meet: Vec<Vec<u32>> = vec![Vec::new(); places.len()];
    for (at, c) in corners.iter().enumerate() {
        c.iter().for_each(|v| meet[*v as usize].push(at as u32));
    }
    let mut seen: Vec<u32> = Vec::new();
    let mut all = Vec::with_capacity(corners.len());
    for (at, c) in corners.iter().enumerate() {
        all.push(c.map(|v| {
            seen.clear();
            let mut sum = DVec3::ZERO;
            for other in &meet[v as usize] {
                let normal = own[*other as usize];
                let of = top(&mut side, *other);
                // A side counts once, however many of its triangles are here.
                if normal.dot(own[at]) > alike && !seen.contains(&of) {
                    seen.push(of);
                    sum += normal * large[of as usize];
                }
            }
            sum.normalize_or(own[at])
        }));
    }
    all
}

/// The number that a side goes by.
pub(super) fn top(side: &mut [u32], mut at: u32) -> u32 {
    while side[at as usize] != at {
        side[at as usize] = side[side[at as usize] as usize];
        at = side[at as usize];
    }
    at
}
