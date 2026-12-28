//! What comes into a game while it is played, and who leaves it.

use super::*;

impl Play {
    /// Put another one of something from the level there, as it was at the start: an
    /// enemy, a coin, a crate, with all that is attached to it. It doesn't matter whether
    /// the first one is still there, so one that was [taken out](Self::remove) in the
    /// beginning is a mould for others. `place` is where it stands. Returns the new one,
    /// or `None` when there never was such a thing or there is no room for more.
    pub fn spawn(&mut self, like: ObjectId, place: Vec3) -> Option<ObjectId> {
        let (from, _, frame) = self.rules.start();
        let frame = frame.round() as u32;
        from.object(like)?;
        let copied = from.copy(&[like], frame)?.alone();
        let [low, high] = copied.bounds();
        let copied = Arc::new(copied);
        let middle = ((low + high) * 0.5).with_y(low.y);
        // Who has bones stands on the first of them, whatever the hands do.
        let is_bone = from.object(like).is_some_and(|o| o.shape == Shape::Bone);
        let on = from.places(frame as f32)[&like].at;
        let middle = if is_bone { on.with_y(low.y) } else { middle };
        let first = self.stage.next_id();
        let paste = Edit::Paste {
            copied,
            by: place - middle,
            frame,
        };
        self.stage.apply(paste).ok()?;
        self.take_in(first)
    }

    /// Put an object there that the level never had. The place is for its middle. Returns
    /// `None` when it can't be: a number in it makes no sense, or there is no room.
    pub fn add(&mut self, object: Object, place: Vec3) -> Option<ObjectId> {
        let first = self.stage.next_id();
        self.stage
            .apply(Edit::Add(Box::new(object.at(place))))
            .ok()?;
        self.take_in(first)
    }

    /// Have what was just put into the stage, from `first` on, be a part of the game.
    /// Which of it all the rest is attached to.
    fn take_in(&mut self, first: ObjectId) -> Option<ObjectId> {
        let new = self.stage.objects.iter().filter(|o| o.id.0 >= first.0);
        let new: Vec<(ObjectId, bool)> = new.map(|o| (o.id, o.parent.is_none())).collect();
        let (whole, _) = new.iter().find(|(_, alone)| *alone).copied()?;
        let now = self.frame;
        for (id, _) in &new {
            // It is as it was then, and what moves goes on from now.
            let is_body = rules::is_body(&self.stage, *id);
            let role = self.stage.role(*id);
            if role == Role::Enemy && is_body && rules::whole(&self.stage, *id, role) == *id {
                self.go_even();
                let Some(at) = self.enemies.take(&mut self.stage, *id, now) else {
                    continue;
                };
                self.walkers.extend(self.enemies.parts());
                let figure = self.enemies.figure(at);
                let size = [figure.tall, figure.wide];
                if let Some(bodies) = &mut self.bodies {
                    bodies.join(size);
                }
                self.rules.expect_enemy();
            }
            if !is_body || rules::whole(&self.stage, *id, role) != *id {
                continue;
            }
            match role {
                Role::Coin => self.rules.expect_coin(*id),
                Role::Door => self.rules.expect_door(*id),
                Role::Danger => self.rules.expect_danger(),
                Role::Goal => self.rules.expect_goal(),
                _ => {}
            }
        }
        if new
            .iter()
            .any(|(id, _)| self.stage.role(*id) == Role::Loose)
        {
            match &mut self.bodies {
                Some(bodies) => bodies.take(&mut self.stage, &self.walkers, now),
                None => self.bodies = Some(self.make_bodies()),
            }
        }
        self.sparks.dress_up(&self.stage, &self.walkers);
        Some(whole)
    }

    /// Take someone who walks out of the game. A last hero stays.
    pub(super) fn leave(&mut self, id: ObjectId) -> bool {
        let here = self.here();
        let hero = here.iter().find(|at| self.heroes[**at].player == id);
        if let Some(&at) = hero {
            if here.len() < 2 {
                return false;
            }
            let hero = &mut self.heroes[at];
            (hero.gone, hero.left) = (true, 0.0);
            self.dismiss(at, id);
            // They may have been the last who was up.
            let mut here = self.here().into_iter();
            if here.all(|at| self.heroes[at].health == Health::Out) {
                self.lose();
            }
            return true;
        }
        let enemy = self.enemies.which(id);
        let Some(at) = enemy.filter(|at| self.enemies.figure(*at).id == id) else {
            return false;
        };
        let counts = self.enemies.stands(at);
        self.enemies.drop(at);
        self.dismiss(self.heroes.len() + at, id);
        if counts {
            self.rules.forget_enemy();
        }
        true
    }
}
