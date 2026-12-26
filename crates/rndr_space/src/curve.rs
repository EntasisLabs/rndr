//! Curves through knots. The renderer evaluates the same spline over the same
//! knots, so a point placed here sits on the fiber drawn there.

pub(crate) type V3 = [f32; 3];

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}

pub(crate) fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}

pub(crate) fn mix(a: f32, b: f32, u: f32) -> f32 {
    a + (b - a) * u
}

pub(crate) fn mix3(a: V3, b: V3, u: f32) -> V3 {
    std::array::from_fn(|n| mix(a[n], b[n], u))
}

pub(crate) fn finite(v: &[f32]) -> bool {
    v.iter().all(|v| v.is_finite())
}

/// Hermite ease from 0 at `a` to 1 at `b`.
pub(crate) fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let x = ((v - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Catmull–Rom through `knots`; whole `t` lands exactly on a knot. Ends
/// repeat their knot. `knots` has at least two.
pub(crate) fn spline(knots: &[V3], t: f32) -> V3 {
    let last = knots.len() - 1;
    let t = t.clamp(0.0, last as f32);
    if t == t.floor() {
        // Exactly the knot, which the sum below would round.
        return knots[t as usize];
    }
    let seg = t as usize;
    let s = t - seg as f32;
    let a = knots[seg.saturating_sub(1)];
    let b = knots[seg];
    let c = knots[seg + 1];
    let d = knots[(seg + 2).min(last)];
    std::array::from_fn(|n| {
        let (a, b, c, d) = (a[n], b[n], c[n], d[n]);
        b + 0.5
            * s
            * ((c - a) + s * ((2.0 * a - 5.0 * b + 4.0 * c - d) + s * (3.0 * (b - c) + d - a)))
    })
}

/// Whether knot `n` shapes the curve at one of the `held` parameters.
/// Holding every such knot still holds the curve itself still there.
fn holds(held: &[f32], n: usize) -> bool {
    let n = n as f32;
    held.iter().any(|&t| {
        let seg = t.floor();
        if t == seg {
            n == seg
        } else {
            (seg - 1.0..=seg + 2.0).contains(&n)
        }
    })
}

/// `knots` swaying gently at `phase` radians, still at the `held` parameters.
/// `turn` offsets one curve's sway from another's.
pub(crate) fn drift(knots: &[V3], held: &[f32], turn: f32, phase: f32, amount: f32) -> Vec<V3> {
    knots
        .iter()
        .enumerate()
        .map(|(n, &knot)| {
            if amount == 0.0 || holds(held, n) {
                return knot;
            }
            let a = n as f32;
            add(
                knot,
                [
                    amount * 0.009 * (1.65 * a + turn - phase).cos(),
                    amount * 0.013 * (1.29 * a + turn + phase).sin(),
                    amount * 0.020 * (a + turn + phase).cos(),
                ],
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOTS: [V3; 6] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.5, 0.0],
        [2.0, -0.5, 0.3],
        [3.0, 0.0, 0.1],
        [4.0, 0.7, -0.4],
        [5.0, 0.0, 0.0],
    ];

    #[test]
    fn whole_parameters_land_on_knots_and_ends_clamp() {
        for (n, knot) in KNOTS.iter().enumerate() {
            assert!(length(sub(spline(&KNOTS, n as f32), *knot)) < 1e-5, "{n}");
        }
        assert_eq!(spline(&KNOTS, -3.0), KNOTS[0]);
        assert_eq!(spline(&KNOTS, 99.0), KNOTS[5]);
        assert_eq!(spline(&KNOTS[..2], 0.5), [0.5, 0.25, 0.0]);
    }

    #[test]
    fn a_held_parameter_never_moves_even_between_knots() {
        for held in [2.0, 2.37] {
            let rest = spline(&KNOTS, held);
            let mut swayed = 0.0f32;
            for step in 0..40 {
                let phase = step as f32 * 0.16;
                let knots = drift(&KNOTS, &[held], 0.7, phase, 1.0);
                assert_eq!(spline(&knots, held), rest, "held {held} at {phase}");
                swayed = swayed.max(length(sub(spline(&knots, 5.0), KNOTS[5])));
            }
            assert!(swayed > 0.01, "the rest of the curve still sways");
        }
    }
}
