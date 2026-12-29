//! Things that people made and put away, to use as often as they like.

use super::*;

/// Something that was put away under a name. See [`Edit::Keep`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// What people call it.
    pub name: String,
    #[serde(with = "whole")]
    what: Arc<Copied>,
}

mod whole {
    use serde::{Deserializer, Serializer};

    use super::*;

    pub fn serialize<S: Serializer>(what: &Arc<Copied>, to: S) -> Result<S::Ok, S::Error> {
        what.as_ref().serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<Copied>, D::Error> {
        Copied::deserialize(from).map(Arc::new)
    }
}

impl Kept {
    /// For [`Edit::Paste`], which adds it to the scene.
    pub fn what(&self) -> &Arc<Copied> {
        &self.what
    }

    /// The form of it, when it is a single thing that has one.
    pub fn form(&self) -> Option<&Arc<Form>> {
        match self.what.document().objects() {
            [only] => only.form(),
            _ => None,
        }
    }

    /// The same under another name.
    pub fn called(&self, name: &str) -> Self {
        let mut what = Arc::clone(&self.what);
        if self.name != name {
            Arc::make_mut(&mut what).call(name);
        }
        Self {
            name: name.to_owned(),
            what,
        }
    }

    /// Whether it is the same, whatever it is called.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.what, &other.what) || self.called(&other.name).what == other.what
    }

    pub(super) fn check(mut self) -> Result<Self, String> {
        check_name(&self.name).map_err(|e| e.to_string())?;
        let what = Arc::unwrap_or_clone(self.what);
        self.what = Arc::new(what.checked()?);
        Ok(self)
    }
}

impl Object {
    /// The form of its shape, when that was made.
    pub fn form(&self) -> Option<&Arc<Form>> {
        match &self.shape {
            Shape::Made(form) => Some(form),
            _ => None,
        }
    }

    /// Whether it can move without anything else.
    fn is_free(&self, on: &HashSet<ObjectId>) -> bool {
        self.joint == Vec3::ZERO && self.parent.is_none() && !on.contains(&self.id)
    }

    /// Get the form `to`, with what stays of it where it is. When `moves`, it is the
    /// object that goes where its middle is now, and else its joint stays put.
    fn reshape(&mut self, to: &Arc<Form>, moves: bool) {
        let Some(from) = self.form().map(|form| (form.size(), form.middle())) else {
            return;
        };
        self.refit(to, from, moves, true);
    }

    /// The same for one that was as large as `from[0]` with its middle at `from[1]`.
    fn refit(&mut self, to: &Arc<Form>, from: (Vec3, Vec3), moves: bool, stands: bool) {
        let turn = quat(self.rotation.at(0.0));
        let scale = self.scale.at(0.0);
        let times = to.size() / from.0;
        let off = (to.middle() - from.1) / from.0;
        if moves {
            let by = turn * (scale * off);
            // What it stands on stays below it.
            let low = |size: Vec3| {
                let sides = [Vec3::X, Vec3::Y, Vec3::Z];
                let down = sides.map(|side| (turn * (side * size)).y.abs());
                down.iter().sum::<f32>() * 0.5
            };
            let by = if stands {
                by.with_y(low(scale * times) - low(scale))
            } else {
                by
            };
            self.position.map(|at| at + by);
        } else {
            self.joint = (self.joint - off) / times;
        }
        self.scale.map(|scale| scale * times);
        let before = std::mem::take(&mut self.drawings);
        let sizes: Vec<Paper> = before.keys().map(|face| self.paper(*face)).collect();
        self.shape = Shape::Made(Arc::clone(to));
        for ((face, drawing), was) in before.into_iter().zip(sizes) {
            if !to.faces().contains(&face) {
                continue;
            }
            let paper = self.paper(face);
            let times = [0, 1].map(|way| paper.size[way] / was.size[way]);
            let mut inks = Vec::from(drawing);
            for at in inks.iter_mut().flat_map(|ink| &mut ink.points) {
                *at = [at[0] * times[0], at[1] * times[1]];
            }
            self.drawings.insert(face, Drawing::new(inks, paper));
        }
    }
}

impl Document {
    /// What was put away, oldest first.
    pub fn kept(&self) -> &[Kept] {
        &self.kept
    }

    /// What shows over it in a game, as JSON. Whoever shows that knows what it says. Without
    /// any there is the usual.
    pub fn hud(&self) -> Option<&Arc<str>> {
        self.hud.as_ref()
    }

    /// The same without what was put away, which nobody can use in a game.
    pub fn to_play(&self) -> Self {
        Self {
            kept: Vec::new(),
            ..self.clone()
        }
    }

    /// `ids` with everything attached to them, to be put away as one thing. Those that
    /// are attached to nothing get attached to the largest, unless they have other roles
    /// in a game. `None` when there is nothing.
    pub fn as_one(&self, ids: &[ObjectId], frame: u32) -> Option<Copied> {
        let mut copied = self.copy(ids, frame)?.alone();
        copied.join();
        Some(copied)
    }

    pub(super) fn keep(&mut self, name: String, what: Arc<Copied>) -> Result<(), EditError> {
        check_name(&name)?;
        let name = if self.kept.iter().any(|kept| kept.name == name) {
            numbered(&name, |name| self.kept.iter().all(|kept| kept.name != name))
        } else {
            name
        };
        // Nothing here is what it was on, and a file with that couldn't be opened again.
        let mut what = Arc::unwrap_or_clone(what).alone();
        what.call(&name);
        let what = Arc::new(what);
        self.kept.push(Kept { name, what });
        Ok(())
    }

    pub(super) fn rename_kept(&mut self, index: usize, name: String) -> Result<(), EditError> {
        check_name(&name)?;
        let kept = self.kept.get_mut(index).ok_or(EditError::NoObject)?;
        Arc::make_mut(&mut kept.what).call(&name);
        kept.name = name;
        Ok(())
    }

    pub(super) fn forget(&mut self, index: usize) -> Result<(), EditError> {
        if index >= self.kept.len() {
            return Err(EditError::NoObject);
        }
        self.kept.remove(index);
        Ok(())
    }

    /// Change every object with the form `from`, here and in what was put away.
    pub(super) fn reshape(&mut self, from: &Arc<Form>, to: &Arc<Form>) -> Result<(), EditError> {
        let on = self.with_parts();
        for object in &mut self.objects {
            if object.form() == Some(from) {
                let is_free = object.is_free(&on);
                object.reshape(to, is_free);
                object.check()?;
            }
        }
        for kept in &mut self.kept {
            let all = kept.what.document().objects();
            if all.iter().any(|object| object.form() == Some(from)) {
                Arc::make_mut(&mut kept.what).reshape(from, to)?;
            }
        }
        Ok(())
    }

    /// The objects that something is attached to.
    fn with_parts(&self) -> HashSet<ObjectId> {
        self.objects.iter().filter_map(|o| o.parent).collect()
    }

    /// Give one object the form that a design of it came to.
    pub(super) fn remake(&mut self, id: ObjectId, to: &Arc<Form>) -> Result<(), EditError> {
        let on = self.with_parts();
        let object = self.find(id)?;
        if !matches!(
            object.shape,
            Shape::Cube | Shape::Sphere | Shape::Cylinder | Shape::Made(_)
        ) {
            return Err(EditError::NoInside);
        }
        let scale = object.scale.at(0.0);
        let from = match object.form() {
            // As `Bench::design_of` has it.
            Some(form) => match form.times(scale) {
                Some(times) => (scale, form.middle() * times),
                None => (form.size(), form.middle()),
            },
            None => (scale, Vec3::ZERO),
        };
        let is_free = object.is_free(&on);
        object.refit(to, from, is_free, false);
        object.check()
    }

    /// The same form is there once, however often it is used.
    pub(super) fn share_forms(&mut self) {
        let mut own: Vec<&mut Arc<Form>> = Vec::new();
        for kept in &mut self.kept {
            own.extend(Arc::make_mut(&mut kept.what).forms());
        }
        own.extend(self.objects.iter_mut().filter_map(made));
        crate::form::share(own.into_iter());
    }
}

pub(super) fn made(object: &mut Object) -> Option<&mut Arc<Form>> {
    match &mut object.shape {
        Shape::Made(form) => Some(form),
        _ => None,
    }
}

/// `name` with the next number that is free.
pub(super) fn numbered(name: &str, is_free: impl Fn(&str) -> bool) -> String {
    let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let kind = kind.trim_end();
    let kind = if kind.is_empty() { name } else { kind };
    let kind: String = kind.chars().take(90).collect();
    let mut names = (2..).map(|number: u32| format!("{kind} {number}"));
    names.find(|name| is_free(name)).unwrap_or(kind)
}

#[cfg(test)]
mod tests;
