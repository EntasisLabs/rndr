//! Fixed-step two-hero observation snapshots for multiplayer simulation consumers.

use super::*;

/// One completed 120 Hz solve, before presentation interpolation.
#[derive(Clone, Copy, Debug)]
pub struct PairSolve {
    /// Solve number from monitor activation.
    pub step: u64,
    /// Stable hero order.
    pub ids: [ObjectId; 2],
    /// Resolved feet.
    pub feet: [Vec3; 2],
    /// World body directions.
    pub forward: [Vec3; 2],
    /// Solver contact flags.
    pub grounded: [bool; 2],
    /// Body boxes free of solid overlap.
    pub clear: [bool; 2],
    /// Padded torso segment box clear of solids.
    pub lane: bool,
}

#[derive(Default, Clone, Debug)]
pub(super) struct Monitor {
    pub enabled: bool,
    pub linked: bool,
    pub completed: u64,
    pub batch: Vec<PairSolve>,
}

impl Play {
    /// UI input producer: called before `step_all`, including broken polls.
    pub fn observe_keyboard_pair(&mut self, linked: bool) {
        self.monitor.enabled = true;
        self.monitor.linked = linked;
    }

    /// Both keyboard maps active for this poll.
    pub fn keyboard_pair(&self) -> bool {
        self.monitor.linked
    }

    /// Number of fixed solves since activation.
    pub fn completed_steps(&self) -> u64 {
        self.monitor.completed
    }

    /// Ordered current-poll observations. Reject gaps in step numbers.
    pub fn pair_solves(&self) -> &[PairSolve] {
        &self.monitor.batch
    }

    pub(super) fn completed_pair(&mut self) {
        if !self.monitor.enabled {
            return;
        }
        self.monitor.completed += 1;
        if let Some(solve) = self.measure_pair() {
            self.monitor.batch.push(solve);
        }
    }

    fn measure_pair(&self) -> Option<PairSolve> {
        if self.heroes.len() != 2
            || self.enemies.feet().next().is_some()
            || self.limp(0)
            || self.limp(1)
        {
            return None;
        }
        let ids: [_; 2] = self.heroes().try_into().ok()?;
        let feet = [self.feet_of(ids[0])?, self.feet_of(ids[1])?];
        let forward = [self.front_of(ids[0])?, self.front_of(ids[1])?];
        if feet.iter().chain(&forward).any(|p| !p.is_finite()) {
            return None;
        }
        let grounded = [0, 1].map(|i| self.heroes[i].ground.is_some());
        let mut clear = [true; 2];
        let mut lane = true;
        // Conservative world-aligned enclosure of the complete padded strike
        // segment (torso band). Reject corners rather than ray-sampling gaps.
        let low = feet[0].min(feet[1]) + Vec3::new(-0.4, 0.45, -0.4);
        let high = feet[0].max(feet[1]) + Vec3::new(0.4, 1.65, 0.4);
        let (mut solids, others) = self.shapes();
        for i in 0..2 {
            self.fence(i, &mut solids, &others);
        }
        if let Some(b) = &self.bodies {
            solids.extend_from_slice(b.solids());
        }
        for s in solids {
            if ids.contains(&s.id) {
                continue;
            }
            let extent = s.reach();
            if !extent.is_finite() || !s.at.is_finite() {
                return None;
            }
            let min = s.at - extent;
            let max = s.at + extent;
            let overlaps = |a: Vec3, b: Vec3| a.cmple(max).all() && b.cmpge(min).all();
            lane &= !overlaps(low, high);
            for i in 0..2 {
                let h = &self.heroes[i];
                let r = Vec3::new(h.wide, 0.0, h.wide);
                clear[i] &= !overlaps(
                    feet[i] - r + Vec3::Y * 0.001,
                    feet[i] + r + Vec3::Y * h.tall,
                );
            }
        }
        Some(PairSolve {
            step: self.monitor.completed,
            ids,
            feet,
            forward,
            grounded,
            clear,
            lane,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;
    use rndr_core::Color;

    fn make_cube(name: &str, pos: Vec3, size: Vec3, role: Role) -> Object {
        let mut obj = Object::cube(name, Color::WHITE).at(pos);
        obj.scale = Track::new(size);
        obj.role = role;
        obj
    }

    fn two_hero_doc(with_pillar: bool, with_enemy: bool) -> (Document, ObjectId, ObjectId) {
        let mut project = Project::default();
        project
            .add(make_cube(
                "Floor",
                Vec3::new(0.0, -0.5, 0.0),
                Vec3::new(20.0, 1.0, 20.0),
                Role::default(),
            ))
            .unwrap();

        let p1 = project
            .add(make_cube(
                "P1",
                Vec3::new(-1.5, 0.5, 0.0),
                Vec3::new(0.6, 1.0, 0.6),
                Role::Hero,
            ))
            .unwrap();
        let p2 = project
            .add(make_cube(
                "P2",
                Vec3::new(1.5, 0.5, 0.0),
                Vec3::new(0.6, 1.0, 0.6),
                Role::Hero,
            ))
            .unwrap();

        if with_pillar {
            project
                .add(make_cube(
                    "Pillar",
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::new(0.5, 2.0, 0.5),
                    Role::default(),
                ))
                .unwrap();
        }
        if with_enemy {
            project
                .add(make_cube(
                    "Enemy",
                    Vec3::new(0.0, 0.5, 4.0),
                    Vec3::new(0.6, 1.0, 0.6),
                    Role::Enemy,
                ))
                .unwrap();
        }

        (project.document().clone(), p1, p2)
    }

    #[test]
    fn pair_solve_tracks_steps_lane_gaps_and_batch_clearing() {
        let (doc, p1, p2) = two_hero_doc(true, false);
        let mut play = Play::new(&doc, Some(p1), 0.0).unwrap();
        assert_eq!(play.heroes(), vec![p1, p2]);
        assert_eq!(play.completed_steps(), 0);
        assert!(play.pair_solves().is_empty());

        // Enable monitor while disconnected: solver still advances and measures.
        play.observe_keyboard_pair(false);
        assert!(!play.keyboard_pair());

        // Sub-step smaller than 1/120s yields 0 observations.
        play.step_all(Duration::from_millis(2), &[]);
        assert_eq!(play.completed_steps(), 0);
        assert!(play.pair_solves().is_empty());

        // 25ms produces multiple 120Hz solves in one poll; pillar blocks torso lane.
        play.step_all(Duration::from_millis(25), &[]);
        let first_count = play.completed_steps();
        assert!(first_count >= 2);
        assert_eq!(play.pair_solves().len() as u64, first_count);
        for (idx, solve) in play.pair_solves().iter().enumerate() {
            assert_eq!(solve.step, idx as u64 + 1);
            assert_eq!(solve.ids, [p1, p2]);
            assert!(!solve.lane, "central pillar must block torso lane");
            assert!(solve.clear.iter().all(|&c| c));
        }

        // Collapse hero 0 -> snapshot unavailable, counter still increments leaving an explicit gap.
        play.collapse();
        play.step_all(Duration::from_millis(25), &[]);
        let during_limp = play.completed_steps();
        assert!(during_limp > first_count);
        assert!(
            play.pair_solves().is_empty(),
            "batch must clear each poll and omit limp snapshots without renumbering"
        );

        // Recover hero 0 -> next observation starts at during_limp + 1, keeping the gap visible.
        play.recover();
        play.step_all(Duration::from_millis(25), &[]);
        let resumed = play.pair_solves();
        assert!(!resumed.is_empty());
        assert_eq!(resumed[0].step, during_limp + 1);
    }

    #[test]
    fn pair_solve_omits_snapshots_when_enemy_is_present() {
        let (doc, p1, p2) = two_hero_doc(false, true);
        let mut play = Play::new(&doc, Some(p1), 0.0).unwrap();
        assert_eq!(play.heroes(), vec![p1, p2]);
        play.observe_keyboard_pair(true);
        assert!(play.keyboard_pair());
        play.step_all(Duration::from_millis(25), &[]);
        assert!(
            play.completed_steps() >= 2,
            "completed_steps must still increment when enemy suppresses snapshots"
        );
        assert!(play.pair_solves().is_empty());
    }
}
