//! Building a level: several things selected at once, copies, steps to snap to, and
//! where new things go.

use std::collections::HashSet;
use std::sync::Arc;

use rndr_core::{Color, Modifiers};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    Copied, Cube, Edit, Gizmo, Grab, Object, ObjectId, Placed, Role, Shape, Shift, Tool, View,
};

use crate::editor::{Drag, Editor, Mode, Pick, CLICK};
use crate::moves::parts;

/// Steps that things can move by.
pub(crate) const STEPS: [f32; 3] = [0.25, 0.5, 1.0];
/// The same for something to print: one millimetre, five and ten.
pub(crate) const PRINT_STEPS: [f32; 3] = [0.1, 0.5, 1.0];
/// And for something to model.
pub(crate) const MODEL_STEPS: [f32; 3] = [0.05, 0.1, 0.25];
/// Degrees that things turn by then.
const TURN: f32 = 15.0;
/// A view that goes further than this over the ground isn't looking at a place.
const FAR: f32 = 80.0;
/// Something flat that is this wide is to stand on, and a drag there turns the view.
const FLOOR: f32 = 4.0;

/// How far in front of a player an enemy is put. It fits on the floor there is at first.
const AHEAD: f32 = 3.0;

/// What the editor knows about building.
pub(crate) struct Level {
    /// What is selected besides the main one.
    also: Vec<ObjectId>,
    /// Keys that are down now, such as Shift.
    pub held: Modifiers,
    /// Whether things move in steps, and how large those are.
    pub snaps: bool,
    pub step: f32,
    /// Whether snapping was turned on or off by hand.
    pub chosen: bool,
    /// What was copied, here or in what was open before.
    pub copied: Option<Arc<Copied>>,
    /// The last duplicate, and the middle of what it was made of.
    last: Option<(Vec<ObjectId>, Vec3)>,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            also: Vec::new(),
            held: Modifiers::new(),
            snaps: false,
            step: STEPS[1],
            chosen: false,
            copied: None,
            last: None,
        }
    }
}

/// Several things that are being pulled by the handles between them.
pub(crate) struct Pull {
    ids: Vec<ObjectId>,
    pub grab: Grab,
    tool: Tool,
    /// The value the handles started with.
    start: Vec3,
    /// What numbers count along, and what stays where it is.
    base: Quat,
    about: Vec3,
    /// Pulling a copy off them instead.
    copied: Option<Arc<Copied>>,
    /// How many objects there were.
    count: usize,
}

impl Pull {
    fn edit(&self, editor: &Editor, at: [f32; 2], step: Option<f32>, frame: u32) -> Edit {
        let value = self.grab.drag_by(at, step);
        let by = self.base * (value - self.start);
        if let Some(copied) = &self.copied {
            let copied = Arc::clone(copied);
            return Edit::Paste { copied, by, frame };
        }
        let still = Shift::by(self.ids.clone(), Vec3::ZERO, frame);
        let about = self.about;
        editor.shifted(match self.tool {
            Tool::Move => Shift { by, ..still },
            Tool::Rotate => Shift {
                turn: value,
                about,
                ..still
            },
            Tool::Scale => {
                let axis = self.grab.axis() % Gizmo::MIDDLE;
                Shift {
                    grow: value[axis] / self.start[axis],
                    about,
                    ..still
                }
            }
        })
    }
}

impl Editor {
    /// Every object that is selected, the one that the inspector shows first.
    pub fn selection(&self) -> Vec<ObjectId> {
        let main = self.object().map(Object::id);
        let also = self.level.also.iter().copied();
        main.into_iter()
            .chain(also.filter(|_| main.is_some()))
            .collect()
    }

    pub(crate) fn is_several(&self) -> bool {
        self.object().is_some() && !self.level.also.is_empty()
    }

    /// Whether one thing with parts is selected, whose parts don't show. It grows as a
    /// whole.
    pub(crate) fn is_whole(&self) -> bool {
        let objects = self.document().objects();
        self.object().is_some_and(|object| {
            let id = object.id();
            // The parts of what is printed always show.
            !self.prints()
                && object.parent().is_none()
                && !self.is_several()
                && !self.unfolded.contains(&id)
                && objects.iter().any(|o| o.parent() == Some(id))
        })
    }

    pub(crate) fn is_selected(&self, id: ObjectId) -> bool {
        self.selected == Some(Pick::Object(id))
            || self.is_several() && self.level.also.contains(&id)
    }

    /// Only the main one stays selected.
    pub(crate) fn select_one(&mut self) {
        self.level.also.clear();
    }

    /// Forget those that are gone.
    pub(crate) fn keep_several_real(&mut self) {
        let mut also = std::mem::take(&mut self.level.also);
        also.retain(|id| self.document().object(*id).is_some());
        if matches!(self.selected, Some(Pick::Object(_))) && self.object().is_none() {
            self.selected = also.pop().map(Pick::Object);
        }
        self.level.also = also;
    }

    pub(crate) fn select_all(&mut self, ids: &[ObjectId]) {
        self.select(ids.first().copied().map(Pick::Object));
        self.level.also = ids.iter().skip(1).copied().collect();
    }

    /// Select all that isn't a part of something else.
    pub(crate) fn select_everything(&mut self) {
        let objects = self.document().objects().iter();
        let all = objects.filter(|o| o.parent().is_none()).map(Object::id);
        let all: Vec<ObjectId> = all.collect();
        self.select_all(&all);
    }

    /// Select it too, or not any more.
    pub(crate) fn toggle(&mut self, id: ObjectId) {
        let mut ids = self.selection();
        match ids.iter().position(|other| *other == id) {
            Some(at) => {
                ids.remove(at);
            }
            // The last one is the main one.
            None => ids.insert(0, id),
        }
        self.select_all(&ids);
    }

    /// What a click on `id` in the viewport is for. First it is all of what that is
    /// a part of, and then the part itself.
    pub(crate) fn clicked(&self, id: ObjectId) -> ObjectId {
        let document = self.document();
        let whole = document.whole(id);
        let inside = !self.is_several()
            && self
                .object()
                .is_some_and(|o| document.whole(o.id()) == whole);
        let is_hole = document.object(id).is_some_and(|o| o.hole);
        if is_hole || inside || self.attaching || !matches!(self.mode, Mode::Handles(_)) {
            id
        } else {
            whole
        }
    }

    /// `make` for everything that is selected, as one step.
    pub(crate) fn edit_each(&mut self, make: impl Fn(ObjectId) -> Edit) {
        let ids = self.selection();
        let one = <[ObjectId; 1]>::try_from(ids.as_slice());
        match one {
            Ok([id]) => self.edit(make(id)),
            Err(_) if ids.is_empty() => {}
            Err(_) => self.edit(Edit::All(ids.into_iter().map(make).collect())),
        }
    }

    /// The same for what isn't a part of something else that is selected.
    pub(crate) fn edit_tops(&mut self, make: impl Fn(ObjectId) -> Edit) {
        let tops = self.document().tops(&self.selection());
        if let [id] = tops[..] {
            self.edit(make(id));
        } else if !tops.is_empty() {
            self.edit(Edit::All(tops.into_iter().map(make).collect()));
        }
    }

    /// The colour of a thing. With parts that don't show, that is the one there is most
    /// of, as the shirt of a figure.
    pub(crate) fn color_of(&self, id: ObjectId) -> Option<Color> {
        let object = self.document().object(id)?;
        if object.parent().is_some() || self.unfolded.contains(&id) {
            return Some(object.color);
        }
        let mut colors: Vec<(Color, f32)> = Vec::new();
        for part in parts(self.document(), id) {
            let room = part.scale.at(self.frame).element_product().abs();
            match colors.iter_mut().find(|(color, _)| *color == part.color) {
                Some((_, all)) => *all += room,
                None => colors.push((part.color, room)),
            }
        }
        let most = colors.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        most.map(|(color, _)| color)
    }

    /// Give everything that is selected a colour, with the parts that have the same
    /// one.
    pub(crate) fn recolor(&self, color: Color) -> Edit {
        let document = self.document();
        let mut edits = Vec::new();
        for id in self.selection() {
            let Some(own) = self.color_of(id) else {
                continue;
            };
            let parts = parts(document, id).into_iter();
            let alike = parts.filter(|o| o.color == own && o.shape != Shape::Bone);
            edits.extend(alike.map(|part| Edit::Recolor(part.id(), color)));
        }
        Edit::All(edits)
    }

    /// The outlines to draw: what is selected, and the rest of what comes along. A
    /// skin has none, but for the bone that is selected.
    pub(crate) fn outlined(&self) -> Vec<(Cube, bool)> {
        let document = self.document();
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for id in self.selection() {
            for part in parts(document, id) {
                let own = self.is_selected(part.id());
                if seen.insert(part.id()) && (own || part.shape != Shape::Bone) {
                    let placed = document.placed(part.id(), self.frame);
                    all.extend(placed.map(|placed| (placed.cube, own)));
                }
            }
        }
        all
    }

    /// Where the handles are: on the selected object, or between several.
    pub(crate) fn handled(&self) -> Option<Placed> {
        if !self.is_several() {
            return self.placed();
        }
        let [low, high] = self.document().bounds(&self.selection(), self.frame)?;
        let joint = (low + high) * 0.5;
        Some(Placed {
            cube: Cube {
                position: joint,
                ..Cube::default()
            },
            joint,
            base: Quat::IDENTITY,
        })
    }

    /// The steps a drag goes in now, if it does. Ctrl or Cmd is the other way round.
    pub(crate) fn step(&self, tool: Tool) -> Option<f32> {
        let held = self.level.held;
        let snaps = self.level.snaps != (held.ctrl || held.super_key);
        snaps.then_some(match tool {
            Tool::Rotate => TURN,
            Tool::Move | Tool::Scale => self.level.step,
        })
    }

    /// Whether a press here is for everything that is selected, or for a copy.
    /// Pulling one object by a handle is simpler, and makes a key.
    pub(crate) fn press_several(&mut self, at: [f32; 2], tool: Tool, gizmo: Gizmo) -> bool {
        let Some(axis) = gizmo.at(at) else {
            return false;
        };
        let copies = self.level.held.alt && tool == Tool::Move;
        let grows = tool == Tool::Scale && (axis == Gizmo::MIDDLE || self.is_whole());
        if !(self.is_several() || copies || grows) {
            return false;
        }
        let Some(placed) = self.handled() else {
            return false;
        };
        let ids = self.selection();
        self.pause();
        let frame = self.on_frame();
        // Steps are those of the main one, and the others keep their distance.
        let own = self
            .object()
            .filter(|o| tool == Tool::Move && !o.is_planted());
        let start = match (tool, own) {
            (Tool::Move, Some(object)) => object.position.at(frame as f32),
            (Tool::Scale, _) if ids.len() == 1 => {
                let scale = self.object().map(|o| o.scale.at(frame as f32));
                scale.unwrap_or(Vec3::ONE)
            }
            (Tool::Scale, _) => Vec3::ONE,
            _ => Vec3::ZERO,
        };
        let Some(grab) = gizmo.grab(at, start) else {
            return false;
        };
        let copied = copies.then(|| self.document().copy(&ids, frame)).flatten();
        self.drag = Some(Drag::Several(Pull {
            ids,
            grab,
            tool,
            start,
            base: placed.base,
            about: placed.joint,
            copied: copied.map(Arc::new),
            count: self.document().objects().len(),
        }));
        self.project.begin();
        true
    }

    pub(crate) fn pull_several(&mut self, at: [f32; 2]) {
        let Some(Drag::Several(pull)) = &self.drag else {
            return;
        };
        let edit = pull.edit(self, at, self.step(pull.tool), self.on_frame());
        let copies = pull.copied.is_some().then_some(pull.count);
        self.preview(edit);
        if let Some(count) = copies {
            self.select_new(count);
        }
    }

    /// Back to what a copy was pulled off, when that is called off.
    pub(crate) fn give_up_copy(&mut self) {
        if let Some(Drag::Several(pull)) = &self.drag {
            if pull.copied.is_some() {
                let ids = pull.ids.clone();
                self.select_all(&ids);
            }
        }
    }

    /// Select what was added after the first `count` objects.
    pub(crate) fn select_new(&mut self, count: usize) {
        let new = self.document().objects().iter().skip(count);
        let new: Vec<ObjectId> = new.map(Object::id).collect();
        let tops = self.document().tops(&new);
        self.select_all(&tops);
    }

    /// Select all that is inside a box that was drawn, too.
    pub(crate) fn select_in(&mut self, [from, to]: [[f32; 2]; 2], view: View) {
        let scene = self.document().scene(self.frame, view.camera);
        let is_in = |cube: &Cube| {
            let model = cube.model();
            let corners = (0..8_u8).map(|corner| {
                let end = |bit: u8| f32::from((corner >> bit) & 1) - 0.5;
                model.transform_point3(Vec3::new(end(0), end(1), end(2)))
            });
            corners.map(|at| view.project(at)).all(|at| {
                at.is_some_and(|at| {
                    (0..2).all(|i| at[i] >= from[i].min(to[i]) && at[i] <= from[i].max(to[i]))
                })
            })
        };
        let document = self.document();
        let mut out = HashSet::new();
        let mut all = Vec::new();
        for (object, cube) in document.objects().iter().zip(&scene.cubes) {
            let whole = document.whole(object.id());
            if !is_in(cube) {
                out.insert(whole);
            } else if !all.contains(&whole) {
                all.push(whole);
            }
        }
        let mut ids = self.selection();
        all.retain(|id| !out.contains(id) && !ids.contains(id));
        ids.extend(all);
        self.select_all(&ids);
    }

    fn middle_of(&self, ids: &[ObjectId]) -> Option<Vec3> {
        let places = ids
            .iter()
            .map(|id| Some(self.document().placed(*id, self.frame)?.joint));
        let places: Vec<Vec3> = places.collect::<Option<_>>()?;
        let count = places.len() as f32;
        (count > 0.0).then(|| places.into_iter().sum::<Vec3>() / count)
    }

    /// The steps that new things and copies are placed in.
    pub(crate) fn grid(&self) -> f32 {
        if self.prints() {
            // Half a centimetre, as things there are placed finely.
            return self.level.step.max(STEPS[1]);
        }
        if self.models() {
            return STEPS[0];
        }
        if self.level.snaps {
            self.level.step
        } else {
            STEPS[0]
        }
    }

    /// Put a copy beside what is selected, or as far from that as the last copy was
    /// moved.
    pub(crate) fn duplicate(&mut self) {
        self.pause();
        let frame = self.on_frame();
        let ids = self.document().tops(&self.selection());
        let same = |last: &&(Vec<ObjectId>, Vec3)| {
            last.0.len() == ids.len() && ids.iter().all(|id| last.0.contains(id))
        };
        let Some(copied) = self.document().copy(&ids, frame) else {
            return;
        };
        let Some(middle) = self.middle_of(&ids) else {
            return;
        };
        let again = self.level.last.as_ref().filter(same);
        let again = again.map(|(_, from)| middle - *from);
        let by = again.filter(|by| by.length() > 1e-4).unwrap_or_else(|| {
            let [low, high] = copied.bounds();
            let steps = ((high.x - low.x) / self.grid() - 1e-3).ceil().max(1.0);
            Vec3::X * steps * self.grid()
        });
        let count = self.document().objects().len();
        let copied = Arc::new(copied);
        self.edit(Edit::Paste { copied, by, frame });
        if self.document().objects().len() > count {
            self.select_new(count);
            self.level.last = Some((self.selection(), middle));
        }
    }

    pub(crate) fn copy(&mut self) {
        let ids = self.selection();
        if let Some(copied) = self.document().copy(&ids, self.on_frame()) {
            // Somewhere else it wouldn't go with what it was on.
            self.level.copied = Some(Arc::new(copied.alone()));
            self.status = match ids.len() {
                1 => "Copied".into(),
                count => format!("Copied {count} objects"),
            };
        }
    }

    /// Put what was copied in the middle of the view.
    pub(crate) fn paste(&mut self) {
        let Some(copied) = self.level.copied.clone() else {
            self.status = "Copy something first".into();
            return;
        };
        self.pause();
        let frame = self.on_frame();
        let [low, high] = copied.bounds();
        let from = ((low + high) * 0.5).with_y(low.y);
        let near = self.middle_of_view();
        // Whole steps from where it was, so it still fits on the grid.
        let grid = self.place_step();
        let steps = ((near - from) / grid).round() * grid;
        let near = (from + steps).with_y(near.y);
        let to = self
            .document()
            .free_place(high - low, near, grid, self.frame);
        let count = self.document().objects().len();
        let by = to - from;
        self.edit(Edit::Paste { copied, by, frame });
        self.select_new(count);
        self.show_place(to);
    }

    pub(crate) fn put_down(&mut self) {
        let ids = self.selection();
        if !ids.is_empty() {
            self.pause();
            let frame = self.on_frame();
            self.edit(Edit::Drop { ids, frame });
        }
    }

    /// The place on the ground, or on something, that the view looks at.
    pub(crate) fn middle_of_view(&self) -> Vec3 {
        let camera = self.seen();
        let view = View {
            camera,
            size: [1.0, 1.0],
        };
        let middle = [0.5, 0.5];
        let hit = self.document().scene(self.frame, camera).pick(middle, 1.0);
        if let Some(hit) = hit.filter(|hit| hit.distance < FAR) {
            return view.place(middle, hit.distance);
        }
        self.on_level(view, middle, 0.0)
            .unwrap_or_else(|| camera.target.with_y(0.0))
    }

    /// Where something new `size` large goes, near the middle of the view.
    pub(crate) fn place_for(&self, size: Vec3) -> Vec3 {
        self.place_near(self.middle_of_view(), size)
    }

    /// How far apart the places are that are tried for something new.
    fn place_step(&self) -> f32 {
        // Millimetre by millimetre one wouldn't get to the end of a bed.
        let least = if self.prints() { 0.5 } else { 0.0 };
        self.grid().max(least)
    }

    fn place_near(&self, near: Vec3, size: Vec3) -> Vec3 {
        let grid = self.place_step();
        let near = (near / grid).round().with_y(0.0) * grid + Vec3::Y * near.y;
        self.document().free_place(size, near, grid, self.frame)
    }

    /// Where the view looks, unless that is right beside a player. Then it is some way in
    /// front of them, so that whoever comes there doesn't win before the game began.
    fn away_from_players(&self) -> Vec3 {
        let view = self.middle_of_view();
        let document = self.document();
        for player in document.objects().iter().filter(|o| o.role == Role::Hero) {
            let bounds = document.bounds(&[player.id()], self.frame);
            let Some([low, high]) = bounds else {
                continue;
            };
            let feet = ((low + high) * 0.5).with_y(low.y);
            if (feet - view).with_y(0.0).length() < AHEAD {
                let turn = player.rotation.at(self.frame).y.to_radians();
                return feet + Vec3::new(turn.sin(), 0.0, turn.cos()) * AHEAD;
            }
        }
        view
    }

    /// Have the view look at `at`, when that is out of sight.
    pub(crate) fn show_place(&mut self, at: Vec3) {
        if self.is_still() {
            return self.show_all_of_it();
        }
        let view = View {
            camera: self.seen(),
            size: [1.0, 1.0],
        };
        let shown = view.project(at);
        if !shown.is_some_and(|at| at.iter().all(|along| (0.05..0.95).contains(along))) {
            self.step_out();
            self.camera.target = at;
        }
    }

    /// Add `parts`, which stand where the axes meet, in a free place and as one step.
    pub(crate) fn add_parts(&mut self, parts: Vec<(Object, Option<usize>)>) {
        let [low, high] = crate::shelf::bounds(&parts).unwrap_or_default();
        let is_enemy = parts.iter().any(|(object, _)| object.role == Role::Enemy);
        let at = if is_enemy {
            self.place_near(self.away_from_players(), high - low)
        } else if self.prints() {
            // On the bed, whatever the view looks at.
            self.place_near(Vec3::ZERO, high - low)
        } else {
            self.place_for(high - low)
        };
        let parts = self.named(parts, at);
        let count = self.document().objects().len();
        let added = self.project.add_group(parts);
        self.report(added.map(|_| ()));
        if self.document().objects().len() > count {
            self.select_new(count);
            self.show_place(at);
        }
    }

    /// Start to move what is under the pointer, or turn the view when that is only
    /// something to stand on.
    pub(crate) fn take_by_hand(&mut self, at: [f32; 2], view: View) {
        if !self.moves_by_hand() {
            return;
        }
        let document = self.document();
        // As it is shown, so a hole can be reached inside of what it is in.
        let Some(hit) = self.scene().pick(view.share(at), view.aspect()) else {
            return;
        };
        let Some(id) = document.objects().get(hit.cube).map(Object::id) else {
            return;
        };
        if self.is_floor(document.whole(id)) {
            return;
        }
        self.drag = Some(Drag::Hand {
            id,
            press: Some(at),
            from: view.place(at, hit.distance),
        });
    }

    /// Whether it is something wide and flat to stand on.
    pub(crate) fn is_floor(&self, id: ObjectId) -> bool {
        let sides = self.document().bounds(&[id], self.frame);
        // What is printed is flat more often than not.
        let sides = sides.filter(|_| !self.is_still());
        sides.is_some_and(|[low, high]| {
            let size = high - low;
            let wide = size.x.min(size.z);
            wide >= FLOOR && size.y < wide * 0.2
        })
    }

    pub(crate) fn slide_by_hand(&mut self, at: [f32; 2], view: View) {
        let Some(Drag::Hand { id, press, from }) = &mut self.drag else {
            return;
        };
        let (id, from) = (*id, *from);
        if let Some(press) = press.take() {
            if (at[0] - press[0]).hypot(at[1] - press[1]) < CLICK {
                self.drag = Some(Drag::Hand {
                    id,
                    press: Some(press),
                    from,
                });
                return;
            }
            self.pause();
            // All of what it is a part of, and what else is selected with that.
            let is_hole = self.document().object(id).is_some_and(|o| o.hole);
            let whole = if is_hole {
                id
            } else {
                self.document().whole(id)
            };
            if !self.selection().contains(&whole) {
                self.select(Some(Pick::Object(whole)));
            }
            self.project.begin();
        }
        let Some(to) = self.on_level(view, at, from.y) else {
            return;
        };
        let (ids, frame) = (self.selection(), self.on_frame());
        let mut by = (to - from).with_y(0.0);
        if let Some(step) = self.step(Tool::Move) {
            let start = self.project.start();
            let main = ids.first().and_then(|id| start.placed(*id, self.frame));
            let main = main.map_or(Vec3::ZERO, |placed| placed.joint);
            by = (((main + by) / step).round() * step - main).with_y(0.0);
        }
        self.preview(self.shifted(Shift::by(ids, by, frame)));
    }

    /// The place under `at` in the view that is this high.
    pub(crate) fn on_level(&self, view: View, at: [f32; 2], high: f32) -> Option<Vec3> {
        let eye = view.camera.eye();
        let ahead = view.place(at, 1.0) - eye;
        let far = (high - eye.y) / ahead.y;
        (far > 0.0 && far < FAR).then(|| eye + ahead * far)
    }

    pub(crate) fn toggle_snap(&mut self) {
        self.level.snaps = !self.level.snaps;
        self.level.chosen = true;
    }

    /// The next size of a step, round and round.
    pub(crate) fn next_step(&mut self) {
        let steps = if self.prints() {
            PRINT_STEPS
        } else if self.models() {
            MODEL_STEPS
        } else {
            STEPS
        };
        let at = steps.iter().position(|step| *step == self.level.step);
        self.level.step = steps[at.map_or(1, |at| (at + 1) % steps.len())];
        (self.level.snaps, self.level.chosen) = (true, true);
    }

    /// What several things are called, for people.
    pub(crate) fn names(&self) -> String {
        self.names_of(&self.selection())
    }

    pub(crate) fn names_of(&self, ids: &[ObjectId]) -> String {
        const SHOWN: usize = 4;
        let name = |id: &ObjectId| Some(self.document().object(*id)?.name.clone());
        let names: Vec<String> = ids.iter().take(SHOWN).filter_map(name).collect();
        let names = names.join(", ");
        match ids.len().saturating_sub(SHOWN) {
            0 => names,
            more => format!("{names} and {more} more"),
        }
    }

    /// What all that is selected is in a game, when that is one thing.
    pub(crate) fn own_role(&self) -> Option<Role> {
        let own = self.object()?.role;
        let ids = self.selection();
        let mut roles = ids.iter().filter_map(|id| self.document().object(*id));
        roles.all(|object| object.role == own).then_some(own)
    }
}
