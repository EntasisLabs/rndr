//! Placing labels beside what they name, clear of each other and of
//! everything else drawn: for a painter that names the dots of a graph, a
//! map or a chart and wants no name over another.
//!
//! Everything is in view points, where the label's text is measured. Each
//! [`Want`] says how large its label is, what it names (a centre and a
//! radius) and which way to try first. [`place`] puts each on the first of
//! the eight compass sides, nearest that way first, where it stays inside
//! the frame, off the [`Clear::boxes`], off every other label already
//! placed and off every dot but its own, and crosses no [`Clear::lines`].
//! Where every side crosses a line, it settles for one that only does that.
//! Labels that must show are placed first and step a little further out
//! when crowded; any other is left out where there's no room.
//!
//! ```
//! use rndr_paint::labels::{place, Clear, Want};
//!
//! let wants = [
//!     Want::new([60.0, 18.0], [300.0, 300.0], 10.0, [1.0, 0.0]).must(),
//!     Want::new([60.0, 18.0], [420.0, 300.0], 10.0, [-1.0, 0.0]),
//! ];
//! let clear = Clear {
//!     frame: [800.0, 600.0],
//!     dots: vec![([300.0, 300.0], 10.0), ([420.0, 300.0], 10.0)],
//!     ..Clear::default()
//! };
//! let spots = place(&wants, &clear);
//! // The first sits to its right; there's no room left for the second to
//! // face it, so it takes another side.
//! assert_eq!(spots[0].unwrap().x, 316.0);
//! assert!(spots[1].unwrap().y != 291.0);
//! ```

use rndr_core::Rect;

/// The gap between what a label names and the label, in view points.
pub const GAP: f32 = 6.0;

/// How much further out a label that must show tries when crowded.
const REACHES: [f32; 4] = [0.0, 14.0, 28.0, 48.0];

/// A label to place, in view points.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// The label's width and height, backing included.
    pub size: [f32; 2],
    /// The centre of what it names.
    pub at: [f32; 2],
    /// How far what it names reaches from `at`.
    pub radius: f32,
    /// The direction to try first, such as away from what it hangs off.
    /// Zero tries below first.
    pub toward: [f32; 2],
    /// Shown even where nothing is free, as long as it stays in the frame
    /// and off the boxes.
    pub must: bool,
}

impl Want {
    /// A label of `size` for what sits at `at` with `radius`, tried toward
    /// `toward` first. It's left out where there's no room.
    pub fn new(size: [f32; 2], at: [f32; 2], radius: f32, toward: [f32; 2]) -> Self {
        Self {
            size,
            at,
            radius,
            toward,
            must: false,
        }
    }

    /// Shown even where it has to cover something.
    pub fn must(mut self) -> Self {
        self.must = true;
        self
    }
}

/// What labels keep clear of, besides each other, in view points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clear {
    /// Labels stay inside `0..frame[0]` by `0..frame[1]`.
    pub frame: [f32; 2],
    /// Never covered: glass over the view, a card, a toolbar.
    pub boxes: Vec<Rect>,
    /// Never covered, except by the label naming it: a centre and a radius.
    pub dots: Vec<([f32; 2], f32)>,
    /// Not crossed while there's a side that crosses none: from, to.
    pub lines: Vec<([f32; 2], [f32; 2])>,
}

/// The eight compass sides, the nearest to `toward` first.
pub fn sides(toward: [f32; 2]) -> [[f32; 2]; 8] {
    let toward = if toward[0].hypot(toward[1]) > 1.0e-6 {
        toward
    } else {
        [0.0, 1.0]
    };
    let a0 = toward[1].atan2(toward[0]);
    let off = |a: f32| {
        (a - a0 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
    };
    let mut angles: [f32; 8] = std::array::from_fn(|k| k as f32 * std::f32::consts::FRAC_PI_4);
    angles.sort_by(|a, b| off(*a).abs().total_cmp(&off(*b).abs()));
    angles.map(|a| {
        // Exact on the axes, so a label straight beside or above its dot
        // sits centred on it.
        let round = |v: f32| if v.abs() < 1.0e-6 { 0.0 } else { v };
        [round(a.cos()), round(a.sin())]
    })
}

/// Where a label of `size` sits on side `d` of what's at `at` with
/// `radius`: its near edge or corner faces it, [`GAP`] off its edge.
fn spot(at: [f32; 2], radius: f32, size: [f32; 2], d: [f32; 2]) -> Rect {
    let g = radius + GAP;
    let along = |c: f32, d: f32, len: f32| {
        if d > 0.3 {
            c + d * g
        } else if d < -0.3 {
            c + d * g - len
        } else {
            c - len / 2.0
        }
    };
    Rect {
        x: along(at[0], d[0], size[0]),
        y: along(at[1], d[1], size[1]),
        w: size[0],
        h: size[1],
    }
}

fn hits(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn covers(a: &Rect, (c, r): &([f32; 2], f32)) -> bool {
    let x = c[0].clamp(a.x, a.x + a.w);
    let y = c[1].clamp(a.y, a.y + a.h);
    (x - c[0]).hypot(y - c[1]) < *r
}

/// Whether the segment from `p` to `q` passes through `a`.
fn crosses(a: &Rect, (p, q): &([f32; 2], [f32; 2])) -> bool {
    // Clip the segment's parameter range to the box, slab by slab.
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (start, delta, lo, hi) in [
        (p[0], q[0] - p[0], a.x, a.x + a.w),
        (p[1], q[1] - p[1], a.y, a.y + a.h),
    ] {
        if delta.abs() < 1.0e-9 {
            if start <= lo || start >= hi {
                return false;
            }
            continue;
        }
        let (mut u0, mut u1) = ((lo - start) / delta, (hi - start) / delta);
        if u0 > u1 {
            std::mem::swap(&mut u0, &mut u1);
        }
        t0 = t0.max(u0);
        t1 = t1.min(u1);
        if t0 >= t1 {
            return false;
        }
    }
    true
}

/// Place `wants`, returning each label's box in the same order, or `None`
/// for one left out. See the [module docs](self).
pub fn place(wants: &[Want], clear: &Clear) -> Vec<Option<Rect>> {
    let inside = |b: &Rect| {
        b.x >= 0.0 && b.y >= 0.0 && b.x + b.w <= clear.frame[0] && b.y + b.h <= clear.frame[1]
    };
    let mut placed: Vec<Rect> = Vec::new();
    let mut spots = vec![None; wants.len()];
    let mut order: Vec<usize> = (0..wants.len()).collect();
    order.sort_by_key(|&k| !wants[k].must);
    for k in order {
        let want = &wants[k];
        let sides = sides(want.toward);
        let reaches: &[f32] = if want.must { &REACHES } else { &REACHES[..1] };
        let candidates = |reaches: &[f32]| -> Vec<Rect> {
            reaches
                .iter()
                .flat_map(|out| {
                    sides
                        .iter()
                        .map(|d| spot(want.at, want.radius + out, want.size, *d))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let free = |b: &Rect| {
            inside(b)
                && !clear.boxes.iter().any(|g| hits(b, g))
                && !placed.iter().any(|p| hits(b, p))
                && !clear.dots.iter().any(|dot| {
                    (dot.0[0] - want.at[0]).hypot(dot.0[1] - want.at[1]) > 0.5 && covers(b, dot)
                })
        };
        // Clear of every line, stepping out a little at most; then crossing
        // one where it must; then, for one that must show, its first side.
        let chosen = candidates(&reaches[..reaches.len().min(2)])
            .into_iter()
            .find(|b| free(b) && !clear.lines.iter().any(|l| crosses(b, l)))
            .or_else(|| candidates(reaches).into_iter().find(|b| free(b)))
            .or_else(|| {
                want.must
                    .then(|| spot(want.at, want.radius, want.size, sides[0]))
                    .filter(|b| inside(b) && !clear.boxes.iter().any(|g| hits(b, g)))
            });
        if let Some(b) = chosen {
            placed.push(b);
        }
        spots[k] = chosen;
    }
    spots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(at: [f32; 2], toward: [f32; 2], must: bool) -> Want {
        Want {
            size: [60.0, 18.0],
            at,
            radius: 10.0,
            toward,
            must,
        }
    }

    fn clear(dots: Vec<([f32; 2], f32)>) -> Clear {
        Clear {
            frame: [800.0, 600.0],
            dots,
            ..Clear::default()
        }
    }

    #[test]
    fn the_side_nearest_the_way_asked_comes_first() {
        let order = sides([0.1, -1.0]);
        assert_eq!(order[0], [0.0, -1.0]);
        assert_eq!(
            sides([0.0, 0.0])[0],
            [0.0, 1.0],
            "below, when asked nothing"
        );
    }

    #[test]
    fn labels_take_the_first_clear_side_and_never_overlap() {
        // Facing each other across a gap too small for both: the second
        // finds another side.
        let dots = vec![([300.0, 300.0], 10.0), ([420.0, 300.0], 10.0)];
        let got = place(
            &[
                want([300.0, 300.0], [1.0, 0.0], true),
                want([420.0, 300.0], [-1.0, 0.0], true),
            ],
            &clear(dots.clone()),
        );
        let (a, b) = (got[0].unwrap(), got[1].unwrap());
        assert!(!hits(&a, &b), "{a:?} {b:?}");
        assert!(!covers(&a, &dots[1]) && !covers(&b, &dots[0]));
        assert_eq!(a.x, 316.0, "the first takes its right, a gap off its edge");
    }

    #[test]
    fn what_must_show_goes_first_and_steps_out_and_the_rest_give_way() {
        // Listed second, the one that must show still keeps its side.
        let dots = vec![([300.0, 300.0], 10.0), ([420.0, 300.0], 10.0)];
        let got = place(
            &[
                want([300.0, 300.0], [1.0, 0.0], false),
                want([420.0, 300.0], [-1.0, 0.0], true),
            ],
            &clear(dots),
        );
        assert_eq!(got[1].unwrap().x, 420.0 - 16.0 - 60.0);
        assert!(!hits(&got[0].unwrap(), &got[1].unwrap()));

        // Ringed by dots: one that needn't show is left out, one that must
        // steps further out.
        let ring: Vec<([f32; 2], f32)> = (0..12)
            .map(|k| {
                let t = k as f32 * std::f32::consts::TAU / 12.0;
                ([400.0 + t.cos() * 30.0, 300.0 + t.sin() * 30.0], 12.0)
            })
            .chain([([400.0, 300.0], 6.0)])
            .collect();
        let got = place(
            &[
                want([400.0, 300.0], [0.0, 1.0], false),
                want([400.0, 300.0], [0.0, 1.0], true),
            ],
            &clear(ring.clone()),
        );
        assert_eq!(got[0], None);
        let must = got[1].unwrap();
        assert!(!ring[..12].iter().any(|n| covers(&must, n)), "{must:?}");
    }

    #[test]
    fn labels_stay_in_the_frame_and_off_the_boxes() {
        let top = Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 70.0,
        };
        let mut c = clear(vec![]);
        c.boxes.push(top);
        let got = place(&[want([400.0, 80.0], [0.0, -1.0], true)], &c);
        assert!(!hits(&got[0].unwrap(), &top));
        let got = place(&[want([795.0, 300.0], [1.0, 0.0], true)], &clear(vec![]));
        let b = got[0].unwrap();
        assert!(b.x + b.w <= 800.0);
        // With no room in the frame, not even one that must show.
        let got = place(&[want([400.0, 900.0], [0.0, 1.0], true)], &clear(vec![]));
        assert_eq!(got[0], None);
    }

    #[test]
    fn a_label_turns_off_a_line_when_another_side_is_clear() {
        // A line runs out to the right, where the label would go first.
        let mut c = clear(vec![([300.0, 300.0], 10.0)]);
        c.lines.push(([300.0, 300.0], [600.0, 300.0]));
        let got = place(&[want([300.0, 300.0], [1.0, 0.0], true)], &c);
        let b = got[0].unwrap();
        assert!(!crosses(&b, &c.lines[0]), "{b:?}");
        // The next side round, not across the dot.
        assert!(b.x >= 300.0, "{b:?}");

        // Lines on every side: it crosses one rather than go missing.
        for k in 0..16 {
            let t = k as f32 * std::f32::consts::TAU / 16.0;
            c.lines.push((
                [300.0, 300.0],
                [300.0 + t.cos() * 200.0, 300.0 + t.sin() * 200.0],
            ));
        }
        let got = place(&[want([300.0, 300.0], [1.0, 0.0], false)], &c);
        assert_eq!(got[0].unwrap().x, 316.0, "its first side after all");
    }

    #[test]
    fn a_line_crosses_a_box_only_through_it() {
        let b = Rect {
            x: 10.0,
            y: 10.0,
            w: 20.0,
            h: 10.0,
        };
        assert!(crosses(&b, &([0.0, 15.0], [40.0, 15.0])));
        assert!(crosses(&b, &([20.0, 0.0], [20.0, 40.0])));
        assert!(crosses(&b, &([15.0, 12.0], [16.0, 13.0])), "wholly inside");
        assert!(!crosses(&b, &([0.0, 0.0], [40.0, 5.0])));
        assert!(!crosses(&b, &([0.0, 25.0], [9.0, 40.0])));
        assert!(!crosses(&b, &([0.0, 0.0], [9.0, 30.0])), "beside it");
    }
}
