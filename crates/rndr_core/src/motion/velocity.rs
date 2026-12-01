//! Release velocity for a dragged point, so a gesture can hand its speed to
//! a spring or a fling ([`super::Anim::velocity`]).

use std::collections::VecDeque;
use std::time::Duration;

/// Samples kept; older ones are dropped.
const SAMPLES: usize = 20;
/// Only samples this recent, in seconds, shape the estimate.
const HORIZON: f64 = 0.100;
/// A pointer that stood still this long, in seconds, has no velocity.
const STOP_GAP: f64 = 0.040;

/// Estimates a dragged point's velocity from timed positions.
///
/// Record a position each frame while the pointer is held, then read
/// [`velocity`](Self::velocity) on release. The estimate is a least-squares
/// fit over the last 100 ms (at least two samples, since positions arrive
/// once per frame), and zero once the point has stood still for 40 ms, so a
/// drag that stops before letting go doesn't fling.
///
/// ```
/// use std::time::Duration;
/// use rndr_core::motion::VelocityTracker;
///
/// let mut tracker = VelocityTracker::new();
/// for frame in 0..6u32 {
///     let at = Duration::from_millis(16 * u64::from(frame));
///     tracker.record(at, [frame as f32 * 8.0, 0.0]);
/// }
/// let [vx, vy] = tracker.velocity();
/// assert!((vx - 500.0).abs() < 1.0 && vy == 0.0);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VelocityTracker {
    samples: VecDeque<(f64, [f32; 2])>,
    moved_at: f64,
}

impl VelocityTracker {
    /// No samples.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record `position` at time `at`, such as [`crate::Time::now`].
    pub fn record(&mut self, at: Duration, position: [f32; 2]) {
        self.record_secs(at.as_secs_f64(), position);
    }

    pub(crate) fn record_secs(&mut self, at: f64, position: [f32; 2]) {
        if self
            .samples
            .back()
            .is_none_or(|&(_, last)| last != position)
        {
            self.moved_at = at;
        }
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back((at, position));
    }

    /// Forget every sample, as when a new press starts.
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// Velocity in units per second along each axis.
    pub fn velocity(&self) -> [f32; 2] {
        let Some(&(newest, _)) = self.samples.back() else {
            return [0.0; 2];
        };
        if newest - self.moved_at > STOP_GAP {
            return [0.0; 2];
        }
        let take = self
            .samples
            .iter()
            .rev()
            .enumerate()
            .take_while(|(i, (t, _))| *i < 2 || newest - t <= HORIZON)
            .count();
        let points: Vec<_> = self
            .samples
            .iter()
            .skip(self.samples.len() - take)
            .collect();
        if points.len() < 2 {
            return [0.0; 2];
        }
        let n = points.len() as f64;
        let mean_t = points.iter().map(|(t, _)| t - newest).sum::<f64>() / n;
        let var: f64 = points
            .iter()
            .map(|(t, _)| (t - newest - mean_t).powi(2))
            .sum();
        if var <= 1.0e-12 {
            return [0.0; 2];
        }
        [0, 1].map(|a| {
            let mean_x = points.iter().map(|(_, x)| f64::from(x[a])).sum::<f64>() / n;
            let cov: f64 = points
                .iter()
                .map(|(t, x)| (t - newest - mean_t) * (f64::from(x[a]) - mean_x))
                .sum();
            (cov / var) as f32
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(m: u64) -> Duration {
        Duration::from_millis(m)
    }

    #[test]
    fn empty_and_single_samples_have_no_velocity() {
        let mut t = VelocityTracker::new();
        assert_eq!(t.velocity(), [0.0; 2]);
        t.record(ms(0), [5.0, 5.0]);
        assert_eq!(t.velocity(), [0.0; 2]);
    }

    #[test]
    fn a_pause_before_release_cancels_the_fling() {
        let mut t = VelocityTracker::new();
        for f in 0..5u64 {
            t.record(ms(f * 16), [f as f32 * 10.0, 0.0]);
        }
        assert!(t.velocity()[0] > 500.0);
        t.record(ms(64 + 50), [40.0, 0.0]);
        assert_eq!(t.velocity(), [0.0; 2], "stood still for 50 ms");
        t.reset();
        assert_eq!(t.velocity(), [0.0; 2]);
    }

    #[test]
    fn only_recent_samples_count() {
        let mut t = VelocityTracker::new();
        // Slow for a while, then fast for the last 100 ms.
        for f in 0..10u64 {
            t.record(ms(f * 16), [f as f32, 0.0]);
        }
        let base = 9.0;
        for f in 1..=6u64 {
            t.record(ms(144 + f * 16), [base + f as f32 * 16.0, 0.0]);
        }
        let v = t.velocity()[0];
        assert!((v - 1000.0).abs() < 60.0, "fast tail wins: {v}");
    }
}
