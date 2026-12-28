//! A document with undo.

use std::sync::Arc;

use crate::document::{Document, Edit, EditError, ObjectId};

const STEPS: usize = 200;

/// A [`Document`] being worked on. Every change goes through [`Self::edit`].
///
/// A drag makes many changes that should undo as one. Call [`Self::begin`],
/// then [`Self::preview`] as often as the pointer moves, then
/// [`Self::commit`] or [`Self::cancel`].
#[derive(Clone, Debug, Default)]
pub struct Project {
    document: Document,
    /// The document as it was when the drag began.
    before: Option<Document>,
    undo: Vec<Document>,
    redo: Vec<Document>,
}

impl Project {
    /// Work on `document`, with nothing to undo.
    pub fn new(document: Document) -> Self {
        Self {
            document,
            ..Self::default()
        }
    }

    /// The document now, with any drag in progress.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Make one change. A drag in progress is committed first.
    pub fn edit(&mut self, edit: Edit) -> Result<(), EditError> {
        self.commit();
        let mut next = self.document.clone();
        next.apply(edit)?;
        let before = std::mem::replace(&mut self.document, next);
        self.remember(before);
        Ok(())
    }

    /// Add `object` and return its id.
    pub fn add(&mut self, object: crate::Object) -> Result<ObjectId, EditError> {
        self.commit();
        let id = self.document.next_id();
        self.edit(Edit::Add(Box::new(object)))?;
        Ok(id)
    }

    /// Add `parts` as one step, and return the id of the first. See
    /// [`Edit::AddGroup`].
    pub fn add_group(
        &mut self,
        parts: Vec<(crate::Object, Option<usize>)>,
    ) -> Result<ObjectId, EditError> {
        self.commit();
        let id = self.document.next_id();
        self.edit(Edit::AddGroup(parts))?;
        Ok(id)
    }

    /// Add `model` standing at `at` as one step, and return the id of its first
    /// bone. See [`Edit::AddModel`].
    pub fn add_model(
        &mut self,
        model: Arc<crate::Model>,
        name: impl Into<String>,
        at: glam::Vec3,
    ) -> Result<ObjectId, EditError> {
        self.commit();
        let id = self.document.next_id();
        let name = name.into();
        self.edit(Edit::AddModel { model, name, at })?;
        Ok(id)
    }

    /// Start a drag. One already in progress is committed.
    pub fn begin(&mut self) {
        self.commit();
        self.before = Some(self.document.clone());
    }

    /// Show `edit` applied to the document as it was at [`Self::begin`], in
    /// place of the last preview. Refused edits leave the last one showing.
    pub fn preview(&mut self, edit: Edit) -> Result<(), EditError> {
        let Some(before) = &self.before else {
            return self.edit(edit);
        };
        let mut next = before.clone();
        next.apply(edit)?;
        self.document = next;
        Ok(())
    }

    /// Keep what the drag shows, as one step.
    pub fn commit(&mut self) {
        if let Some(before) = self.before.take() {
            self.remember(before);
        }
    }

    /// Put things back as they were when the drag began.
    pub fn cancel(&mut self) {
        if let Some(before) = self.before.take() {
            self.document = before;
        }
    }

    /// The document as it was when the drag began, or as it is without one.
    pub fn start(&self) -> &Document {
        self.before.as_ref().unwrap_or(&self.document)
    }

    /// Whether a drag is in progress.
    pub fn is_dragging(&self) -> bool {
        self.before.is_some()
    }

    /// Whether there is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is a step to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Go back a step. During a drag this cancels the drag.
    pub fn undo(&mut self) {
        if self.is_dragging() {
            self.cancel();
        } else if let Some(before) = self.undo.pop() {
            self.redo
                .push(std::mem::replace(&mut self.document, before));
        }
    }

    /// Go forward a step. Does nothing during a drag.
    pub fn redo(&mut self) {
        if self.is_dragging() {
            return;
        }
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.document, next));
        }
    }

    /// A step that changed nothing isn't one.
    fn remember(&mut self, before: Document) {
        if before == self.document {
            return;
        }
        self.redo.clear();
        self.undo.push(before);
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CameraPart, Ease, Face, Ink, Object, Property, TrackEdit};
    use glam::Vec3;
    use rndr_core::Color;

    fn project() -> (Project, ObjectId) {
        let mut project = Project::default();
        let id = project.add(Object::cube("Box", Color::WHITE)).unwrap();
        (project, id)
    }

    fn set(id: ObjectId, frame: u32, value: Vec3) -> Edit {
        Edit::Set {
            id,
            property: Property::Position,
            frame,
            value,
        }
    }

    #[test]
    fn a_drag_undoes_as_one_step() {
        let (mut project, id) = project();
        let start = project.document().clone();
        project.begin();
        for x in 1..10 {
            project.preview(set(id, 0, Vec3::X * x as f32)).unwrap();
        }
        project.commit();
        let end = project.document().clone();
        assert_eq!(
            project.document().object(id).unwrap().position.at(0.0),
            Vec3::X * 9.0
        );
        project.undo();
        assert_eq!(project.document(), &start);
        project.redo();
        assert_eq!(project.document(), &end);
        project.undo();
        project.undo();
        assert!(project.document().objects().is_empty());
        assert!(!project.can_undo());
    }

    #[test]
    fn a_drag_that_goes_nowhere_or_is_cancelled_is_not_a_step() {
        let (mut project, id) = project();
        let start = project.document().clone();
        project.begin();
        project.commit();
        project.begin();
        project.preview(set(id, 0, Vec3::X)).unwrap();
        project.undo();
        assert_eq!(project.document(), &start);
        project.undo();
        assert!(project.document().objects().is_empty(), "only the add");
    }

    #[test]
    fn a_refused_edit_changes_nothing_and_keeps_redo() {
        let (mut project, id) = project();
        project.edit(set(id, 0, Vec3::X)).unwrap();
        project.undo();
        let before = project.document().clone();
        let scale = |value| Edit::Set {
            id,
            property: Property::Scale,
            frame: 0,
            value,
        };
        for (edit, error) in [
            (set(id, 121, Vec3::X), EditError::Frame),
            (
                set(id, 0, Vec3::X * f32::NAN),
                EditError::Value(Property::Position),
            ),
            (scale(Vec3::ZERO), EditError::Value(Property::Scale)),
            (set(ObjectId(99), 0, Vec3::X), EditError::NoObject),
            (Edit::Rename(id, " ".into()), EditError::Name),
            (Edit::RemoveKey(id, Property::Scale, 3), EditError::NoKey),
        ] {
            assert_eq!(project.edit(edit), Err(error));
        }
        assert_eq!(project.document(), &before);
        assert!(project.can_redo());
    }

    #[test]
    fn a_document_survives_a_file() {
        let (mut project, id) = project();
        project
            .edit(Edit::AddKey(id, Property::Rotation, 0))
            .unwrap();
        project
            .edit(Edit::Set {
                id,
                property: Property::Rotation,
                frame: 60,
                value: Vec3::Y * 360.0,
            })
            .unwrap();
        project
            .edit(Edit::SetEase(id, Property::Rotation, 0, Ease::Linear))
            .unwrap();
        let ink = Ink {
            points: vec![[1.0, 2.0], [30.0, 40.0]],
            color: Color::rgb(1.0, 0.0, 0.0),
            width: 7.0,
        };
        project.edit(Edit::Draw(id, Face::Top, ink)).unwrap();
        let text = project.document().to_json();
        let read = Document::from_json(&text).unwrap();
        assert_eq!(&read, project.document());

        // Files from before shadows could be softened, or videos sized, open.
        let mut old = text.clone();
        let from = old.find("\"size\"").unwrap();
        let to = from + old[from..].find("],").unwrap() + 2;
        old.replace_range(from..to, "");
        let old: String = old.lines().filter(|l| !l.contains("softness")).collect();
        let old = old.replace(",  },", "},").replace(",    }", "}");
        assert_eq!(&Document::from_json(&old).unwrap(), project.document());

        for (from, to) in [
            ("\"version\": 1", "\"version\": 9"),
            ("\"next_id\": 2", "\"next_id\": 1"),
            ("\"frame\": 60", "\"frame\": 0"),
            ("\"frame\": 60", "\"frame\": 600000"),
            ("\"fps\": 30", "\"fps\": 0"),
            ("1920", "1921"),
        ] {
            assert!(text.contains(from), "{from}");
            assert!(
                Document::from_json(&text.replace(from, to)).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn a_new_frame_rate_keeps_the_timing() {
        let (mut project, id) = project();
        for frame in [0, 1, 45, 120] {
            let key = Edit::AddKey(id, Property::Position, frame);
            project.edit(key).unwrap();
        }
        let frames = |project: &Project| -> Vec<u32> {
            let object = project.document().object(id).unwrap();
            object.position.keys().iter().map(|k| k.frame).collect()
        };
        project.edit(Edit::SetFps(60)).unwrap();
        assert_eq!(project.document().last_frame(), 240);
        assert_eq!(frames(&project), [0, 2, 90, 240]);
        let before = project.document().clone();
        // Frames 0 and 2 of 60 would both be the first of 10.
        assert_eq!(project.edit(Edit::SetFps(10)), Err(EditError::KeysMeet));
        assert_eq!(project.edit(Edit::SetFps(0)), Err(EditError::Fps));
        assert_eq!(project.document(), &before);
        project.edit(Edit::SetFps(24)).unwrap();
        assert_eq!(frames(&project), [0, 1, 36, 96]);
    }

    /// A camera with keys on both parts at each of `frames`.
    fn filmed(frames: &[u32]) -> Project {
        let (mut project, _) = project();
        for frame in frames {
            let place = Edit::PlaceCamera {
                frame: *frame,
                position: Vec3::new(*frame as f32, 2.0, 5.0),
                target: Vec3::Y,
            };
            project.edit(place).unwrap();
            project.edit(Edit::AddCameraKeys(*frame)).unwrap();
        }
        project
    }

    fn camera_frames(project: &Project, part: CameraPart) -> Vec<u32> {
        let keys = project.document().camera().unwrap().track(part).keys();
        keys.iter().map(|k| k.frame).collect()
    }

    #[test]
    fn every_change_to_the_camera_can_be_undone() {
        let part = CameraPart::Position;
        let set = |frame, value| Edit::Camera(part, TrackEdit::Set { frame, value });
        let mut project = filmed(&[0, 60]);
        for edit in [
            set(30, Vec3::X),
            Edit::Camera(part, TrackEdit::AddKey(20)),
            Edit::Camera(part, TrackEdit::MoveKey { from: 60, to: 90 }),
            Edit::Camera(part, TrackEdit::SetEase(0, Ease::Hold)),
            Edit::Camera(part, TrackEdit::RemoveKey(0)),
            Edit::AddCameraKeys(100),
            Edit::RemoveCamera,
        ] {
            let before = project.document().clone();
            project.edit(edit).unwrap();
            let after = project.document().clone();
            assert_ne!(before, after);
            project.undo();
            assert_eq!(project.document(), &before);
            project.redo();
            assert_eq!(project.document(), &after);
        }
        assert_eq!(project.document().camera(), None);
        for edit in [Edit::RemoveCamera, set(0, Vec3::X), Edit::AddCameraKeys(0)] {
            assert_eq!(project.edit(edit), Err(EditError::NoCamera));
        }

        let mut project = filmed(&[0, 60]);
        let before = project.document().clone();
        let value = EditError::Value(Property::Position);
        let place = |frame, position| Edit::PlaceCamera {
            frame,
            position,
            target: Vec3::ZERO,
        };
        for (edit, error) in [
            (set(121, Vec3::X), EditError::Frame),
            (place(121, Vec3::X), EditError::Frame),
            (set(0, Vec3::NAN), value),
            (place(0, Vec3::X * 1e6), value),
            (
                Edit::Camera(part, TrackEdit::RemoveKey(5)),
                EditError::NoKey,
            ),
            (
                Edit::Camera(part, TrackEdit::MoveKey { from: 0, to: 121 }),
                EditError::Frame,
            ),
        ] {
            assert_eq!(project.edit(edit), Err(error));
        }
        assert_eq!(project.document(), &before);
    }

    #[test]
    fn a_camera_survives_a_file_and_older_files_have_none() {
        let mut project = filmed(&[0, 60]);
        project.edit(Edit::SetLastFrame(50)).unwrap();
        let text = project.document().to_json();
        assert_eq!(&Document::from_json(&text).unwrap(), project.document());
        for (from, to) in [("60.0", "1e9"), ("\"frame\": 60", "\"frame\": 0")] {
            assert!(text.contains(from), "{from}");
            assert!(
                Document::from_json(&text.replace(from, to)).is_err(),
                "{to}"
            );
        }
        project.edit(Edit::RemoveCamera).unwrap();
        let old = project.document().to_json();
        assert!(!old.contains("camera"));
        assert_eq!(&Document::from_json(&old).unwrap(), project.document());
    }

    #[test]
    fn a_new_frame_rate_keeps_the_cameras_timing() {
        let mut project = filmed(&[0, 1, 45, 120]);
        project.edit(Edit::SetLastFrame(60)).unwrap();
        project.edit(Edit::SetFps(60)).unwrap();
        for part in CameraPart::ALL {
            assert_eq!(camera_frames(&project, part), [0, 2, 90, 240]);
        }
        let before = project.document().clone();
        assert_eq!(project.edit(Edit::SetFps(10)), Err(EditError::KeysMeet));
        assert_eq!(project.document(), &before);
    }

    #[test]
    fn shortening_keeps_the_keys_after_the_end() {
        let (mut project, id) = project();
        project
            .edit(Edit::AddKey(id, Property::Position, 100))
            .unwrap();
        project.edit(Edit::SetLastFrame(50)).unwrap();
        let read = Document::from_json(&project.document().to_json()).unwrap();
        assert_eq!(&read, project.document());
        assert_eq!(project.edit(set(id, 51, Vec3::X)), Err(EditError::Frame));
        project.edit(Edit::SetLastFrame(120)).unwrap();
        let object = project.document().object(id).unwrap();
        assert!(object.position.key(100).is_some());
        for last in [0, 100_001] {
            let edit = Edit::SetLastFrame(last);
            assert_eq!(project.edit(edit), Err(EditError::Length));
        }
        for size in [[1921, 1080], [1920, 0], [8192, 1080]] {
            assert_eq!(project.edit(Edit::SetSize(size)), Err(EditError::Size));
        }
    }

    fn near(a: &crate::Placed, b: &crate::Placed) {
        let far = a.cube.position.distance(b.cube.position);
        let turn = a.cube.rotation.dot(b.cube.rotation).abs();
        assert!(far < 1e-4 && turn > 0.99999, "{far} {turn}");
    }

    /// An arm that is turned, with a hand at its end that is too.
    fn arm() -> (Project, [ObjectId; 2]) {
        let mut project = Project::default();
        let mut arm = Object::cube("Arm", Color::WHITE).at(Vec3::new(1.0, 2.0, 0.5));
        arm.joint = Vec3::Y * 0.5;
        arm.scale = crate::Track::new(Vec3::new(0.2, 2.0, 0.2));
        arm.rotation = crate::Track::new(Vec3::new(30.0, 40.0, -20.0));
        let mut hand = Object::cube("Hand", Color::WHITE).at(Vec3::Y * -2.0);
        hand.rotation = crate::Track::new(Vec3::new(0.0, 15.0, 70.0));
        let id = project.add_group(vec![(arm, None), (hand, Some(0))]);
        let id = id.unwrap();
        (project, [id, ObjectId(id.0 + 1)])
    }

    #[test]
    fn what_is_attached_moves_and_turns_with_it() {
        let (mut project, [arm, hand]) = arm();
        let at = |p: &Project, id| p.document().placed(id, 0.0).unwrap();
        let shoulder = Vec3::new(1.0, 2.0, 0.5);
        assert!(at(&project, arm).joint.distance(shoulder) < 1e-5);
        for turn in [Vec3::ZERO, Vec3::X * 90.0] {
            let turn = Edit::Set {
                id: arm,
                property: Property::Rotation,
                frame: 0,
                value: turn,
            };
            project.edit(turn).unwrap();
            // The hand is at the end that is away from the joint.
            let (arm, hand) = (at(&project, arm), at(&project, hand));
            let end = arm.cube.position * 2.0 - arm.joint;
            assert!(end.distance(hand.joint) < 1e-5);
            assert!(arm.joint.distance(shoulder) < 1e-5, "it turns about this");
        }
        assert!(at(&project, hand).joint.distance(shoulder - Vec3::Z * 2.0) < 1e-5);
        let parts: Vec<_> = project
            .document()
            .tree()
            .iter()
            .map(|(o, depth)| (o.id(), *depth))
            .collect();
        assert_eq!(parts, [(arm, 0), (hand, 1)]);
    }

    #[test]
    fn attaching_and_moving_a_joint_leave_things_where_they_are() {
        let (mut project, [arm, hand]) = arm();
        let ids = [arm, hand];
        let places = |p: &Project| ids.map(|id| p.document().placed(id, 0.0).unwrap());
        let before = places(&project);
        let start = project.document().clone();
        let edits = [
            Edit::SetJoint {
                id: arm,
                joint: Vec3::new(0.1, -0.5, 0.3),
                frame: 0,
            },
            Edit::SetJoint {
                id: hand,
                joint: Vec3::X * 0.5,
                frame: 0,
            },
            Edit::Attach {
                id: hand,
                to: None,
                frame: 0,
            },
            Edit::Attach {
                id: arm,
                to: Some(hand),
                frame: 0,
            },
        ];
        for edit in edits {
            project.edit(edit).unwrap();
            for (now, before) in places(&project).iter().zip(&before) {
                near(now, before);
            }
        }
        assert_eq!(project.document().object(arm).unwrap().parent(), Some(hand));
        for _ in 0..4 {
            project.undo();
        }
        assert_eq!(project.document(), &start);
    }

    #[test]
    fn attaching_keeps_full_turns_and_refuses_loops() {
        let (mut project, [arm, hand]) = arm();
        let spin = project.add(Object::cube("Fan", Color::WHITE)).unwrap();
        project
            .edit(Edit::AddKey(spin, Property::Rotation, 0))
            .unwrap();
        let round = Edit::Set {
            id: spin,
            property: Property::Rotation,
            frame: 60,
            value: Vec3::Y * 720.0,
        };
        project.edit(round).unwrap();
        let attach = |id, to| Edit::Attach { id, to, frame: 0 };
        let base = project.add(Object::cube("Stand", Color::WHITE)).unwrap();
        project.edit(attach(spin, Some(base))).unwrap();
        let turned = project.document().object(spin).unwrap().rotation.at(60.0);
        assert_eq!(turned, Vec3::Y * 720.0);

        let before = project.document().clone();
        for (id, to) in [(arm, arm), (arm, hand)] {
            assert_eq!(project.edit(attach(id, Some(to))), Err(EditError::Loop));
        }
        let gone = Some(ObjectId(99));
        assert_eq!(project.edit(attach(arm, gone)), Err(EditError::NoObject));
        let bad = vec![(Object::cube("Part", Color::WHITE), Some(0))];
        assert_eq!(project.add_group(bad), Err(EditError::NoObject));
        assert_eq!(project.document(), &before);
    }

    #[test]
    fn pulling_on_a_part_turns_the_limb_it_is_on() {
        // Two arms on a body, each of three parts that hang down.
        let part = |name: &str, at: Vec3| {
            let mut part = Object::cube(name, Color::WHITE).at(at);
            part.joint = Vec3::Y * 0.5;
            part
        };
        let mut parts = vec![(Object::cube("Body", Color::WHITE).at(Vec3::Y * 5.0), None)];
        for x in [1.0, -1.0] {
            let first = parts.len();
            parts.push((part("Upper", Vec3::X * x), Some(0)));
            parts.push((part("Lower", Vec3::Y * -1.0), Some(first)));
            let mut end = part("End", Vec3::Y * -1.0);
            if x < 0.0 {
                // Like a foot, where the other is like a hand.
                end.joint = Vec3::new(0.0, 0.4, -0.5);
            }
            parts.push((end, Some(first + 1)));
        }
        let mut project = Project::default();
        project.add_group(parts).unwrap();
        let ids = [1, 2, 3, 4, 5, 6, 7].map(ObjectId);
        let [body, upper, lower, hand, thigh, shin, foot] = ids;
        let places = |p: &Project| ids.map(|id| p.document().placed(id, 0.0).unwrap());
        let start = project.document().clone();
        let was = places(&project);
        let reach = |id, from, to| Edit::Reach {
            id,
            from,
            to,
            frame: 0,
        };

        // Not from the joint, but from somewhere on the hand.
        let pull = Vec3::new(0.7, 0.9, 0.8);
        let from = was[3].cube.position;
        project.edit(reach(hand, from, from + pull)).unwrap();
        let now = places(&project);
        assert!(now[3].cube.position.distance(from + pull) < 1e-3);
        for i in [0, 1, 4, 5, 6] {
            assert!(now[i].joint.distance(was[i].joint) < 1e-5, "{i}");
        }
        for (a, b) in [(1, 2), (2, 3)] {
            assert!((now[a].joint.distance(now[b].joint) - 1.0).abs() < 1e-4);
        }
        let turned = |project: &Project| {
            let now = project.document().objects().iter().zip(start.objects());
            let changed = now.filter(|(now, was)| now.rotation != was.rotation);
            changed.map(|(now, _)| now.id()).collect::<Vec<_>>()
        };
        assert_eq!(turned(&project), [upper, lower]);
        project.undo();
        assert_eq!(project.document(), &start);

        // The foot stays level, also when it is pulled again.
        for _ in 0..2 {
            let from = places(&project)[6].cube.position;
            let to = from + pull * 0.5;
            project.edit(reach(foot, from, to)).unwrap();
            let now = places(&project);
            assert!(now[6].cube.position.distance(to) < 1e-3);
            assert!(now[6].cube.rotation.dot(was[6].cube.rotation).abs() > 0.99999);
            assert_eq!(turned(&project), [thigh, shin, foot]);
        }
        project.undo();
        project.undo();

        // Nearer the body there is less to turn.
        let from = was[2].joint - Vec3::Y;
        project.edit(reach(lower, from, from + pull)).unwrap();
        assert_eq!(turned(&project), [upper, lower]);
        assert!(places(&project)[3].joint.distance(from + pull) < 1e-3);
        project.undo();
        project
            .edit(reach(upper, was[2].joint, was[1].joint + Vec3::Z))
            .unwrap();
        assert_eq!(turned(&project), [upper]);
        assert!(places(&project)[2].joint.distance(was[1].joint + Vec3::Z) < 1e-4);
        project.undo();
        project.edit(reach(body, Vec3::ZERO, pull)).unwrap();
        for (now, was) in places(&project).iter().zip(&was) {
            assert!(now.joint.distance(was.joint + pull) < 1e-5);
        }

        // With keys, it changes the pose on this frame.
        project.edit(Edit::AddKeys(body, 0)).unwrap();
        let far = Edit::Reach {
            id: hand,
            from: Vec3::ZERO,
            to: Vec3::Y,
            frame: 20,
        };
        project.edit(far).unwrap();
        let keys = |id| project.document().object(id).unwrap().rotation.keys().len();
        assert_eq!([body, upper, lower, hand].map(keys), [1, 2, 2, 1]);
    }

    /// A body with one leg, whose foot is planted on the floor.
    fn leg() -> (Project, [ObjectId; 4]) {
        let part = |name: &str, at: [f32; 3], x: f32| {
            let mut part = Object::cube(name, Color::WHITE).at(at.into());
            part.joint = Vec3::Y * 0.5;
            part.rotation = crate::Track::new(Vec3::X * x);
            part
        };
        let mut body = part("Body", [0.0, 2.0, 0.0], 0.0);
        body.joint = Vec3::ZERO;
        let foot = part("Foot", [0.0, -1.0, 0.0], -10.0).to_plant();
        let parts = vec![
            (body, None),
            (part("Thigh", [0.3, 0.0, 0.0], -10.0), Some(0)),
            (part("Shin", [0.0, -1.0, 0.0], 20.0), Some(1)),
            (foot, Some(2)),
        ];
        let mut project = Project::default();
        project.add_group(parts).unwrap();
        (project, [1, 2, 3, 4].map(ObjectId))
    }

    fn place(id: ObjectId, property: Property, frame: u32, value: Vec3) -> Edit {
        Edit::Set {
            id,
            property,
            frame,
            value,
        }
    }

    #[test]
    fn a_planted_foot_stays_on_every_frame() {
        let (mut project, [body, thigh, shin, foot]) = leg();
        let at = |p: &Project, id, frame| p.document().placed(id, frame).unwrap();
        let start = at(&project, foot, 0.0);
        assert!((start.joint.y - 0.03).abs() < 0.01, "{}", start.joint);
        assert!(start.cube.rotation.w.abs() > 0.99999, "level");

        // Down on frame 20, with keys on the body alone.
        project
            .edit(Edit::AddKey(body, Property::Position, 0))
            .unwrap();
        let from = Vec3::Y * 2.0;
        let crouch = Edit::Reach {
            id: body,
            from,
            to: Vec3::new(0.2, 1.1, 0.1),
            frame: 20,
        };
        project.edit(crouch).unwrap();
        for step in 0..=40 {
            let frame = step as f32 / 2.0;
            let [thigh, shin, now] = [thigh, shin, foot].map(|id| at(&project, id, frame));
            assert!(now.joint.distance(start.joint) < 1e-4, "{frame}");
            assert!((thigh.joint.distance(shin.joint) - 1.0).abs() < 1e-4);
            assert!((shin.joint.distance(now.joint) - 1.0).abs() < 1e-3);
            assert!(shin.joint.z > thigh.joint.z.max(now.joint.z), "the knee");
        }

        // Too far away, it comes along and nothing comes apart.
        let leap = Edit::Reach {
            id: body,
            from: Vec3::ZERO,
            to: Vec3::Y * 5.0,
            frame: 20,
        };
        project.edit(leap).unwrap();
        let far = at(&project, thigh, 20.0).joint - at(&project, foot, 20.0).joint;
        assert!((far.length() - 1.998).abs() < 1e-3, "{far}");

        let text = project.document().to_json();
        assert_eq!(&Document::from_json(&text).unwrap(), project.document());
        let bad = text.replace("\"parent\": 3", "\"parent\": 1");
        assert_ne!(bad, text);
        assert!(Document::from_json(&bad).unwrap_err().contains("Foot"));
    }

    #[test]
    fn moving_or_turning_a_whole_figure_takes_its_feet() {
        let (mut project, [body, .., foot]) = leg();
        // Its place on the body, which is the same if it all goes together.
        let on_body = |p: &Project, frame| {
            let [body, foot] = [body, foot].map(|id| p.document().placed(id, frame).unwrap());
            body.cube.rotation.inverse() * (foot.joint - body.joint)
        };
        let was = on_body(&project, 0.0);
        let same = |p: &Project, frame| assert!(on_body(p, frame).distance(was) < 1e-3, "{frame}");
        let there = Vec3::new(4.0, 2.0, -3.0);
        project
            .edit(place(body, Property::Position, 0, there))
            .unwrap();
        same(&project, 0.0);
        project
            .edit(place(body, Property::Rotation, 0, Vec3::Y * 90.0))
            .unwrap();
        same(&project, 0.0);
        same(&project, 77.0);
        // With keys, the other ones stay as they are.
        project
            .edit(Edit::AddKey(body, Property::Position, 0))
            .unwrap();
        let planted = |p: &Project| p.document().placed(foot, 0.0).unwrap().joint;
        let first = planted(&project);
        project
            .edit(place(body, Property::Position, 30, there * 2.0))
            .unwrap();
        same(&project, 0.0);
        same(&project, 30.0);
        assert!(planted(&project).distance(first) < 1e-5);
    }

    #[test]
    fn planting_and_letting_go_leave_things_where_they_are() {
        let (mut project, ids) = leg();
        let [body, thigh, shin, foot] = ids;
        project.edit(Edit::AddKeys(body, 0)).unwrap();
        for (frame, to) in [(10, Vec3::new(0.3, 1.2, 0.0)), (20, Vec3::Y * 1.6)] {
            let place = project.document().placed(body, frame as f32).unwrap();
            let from = place.joint;
            let id = body;
            project
                .edit(Edit::Reach {
                    id,
                    from,
                    to,
                    frame,
                })
                .unwrap();
        }
        let places = |p: &Project| {
            let at = |frame| ids.map(|id| p.document().placed(id, frame).unwrap());
            [0.0, 10.0, 20.0].map(at)
        };
        let before = places(&project);
        let same = |p: &Project| {
            let now = places(p);
            for (now, was) in now.iter().flatten().zip(before.iter().flatten()) {
                let far = now.joint.distance(was.joint);
                let turn = now.cube.rotation.dot(was.cube.rotation).abs();
                assert!(far < 2e-3 && turn > 0.9999, "{far} {turn}");
            }
        };
        let plant = |planted| Edit::Plant {
            id: foot,
            planted,
            frame: 10,
        };
        project.edit(plant(false)).unwrap();
        same(&project);
        assert!(!project.document().object(foot).unwrap().is_planted());
        project.edit(plant(true)).unwrap();
        same(&project);
        for id in [thigh, body] {
            let plant = Edit::Plant {
                id,
                planted: true,
                frame: 0,
            };
            assert_eq!(project.edit(plant), Err(EditError::Limb));
        }
        // Moving a joint, and taking the limb apart.
        let still = |p: &Project| {
            for (id, was) in ids.iter().zip(&before[1]) {
                let now = p.document().placed(*id, 10.0).unwrap();
                let far = now.cube.position.distance(was.cube.position);
                assert!(far < 2e-3, "{id:?} {far}");
            }
        };
        for id in [foot, shin, thigh] {
            let joint = Vec3::new(0.1, 0.4, 0.2);
            project
                .edit(Edit::SetJoint {
                    id,
                    joint,
                    frame: 10,
                })
                .unwrap();
            still(&project);
        }
        let apart = Edit::Attach {
            id: shin,
            to: None,
            frame: 10,
        };
        project.edit(apart).unwrap();
        still(&project);
        assert!(!project.document().object(foot).unwrap().is_planted());
    }

    #[test]
    fn a_planted_limb_can_be_pulled() {
        let (mut project, [_, thigh, shin, foot]) = leg();
        let at = |p: &Project, id| p.document().placed(id, 0.0).unwrap().joint;
        let reach = |id, from, to| Edit::Reach {
            id,
            from,
            to,
            frame: 0,
        };
        let from = at(&project, foot);
        let to = from + Vec3::new(0.2, 0.6, 0.5);
        project.edit(reach(foot, from, to)).unwrap();
        assert!(at(&project, foot).distance(to) < 1e-3);
        // Out of reach it stops, and it comes back as soon as the pointer does.
        project.edit(reach(foot, to, to - Vec3::Y * 9.0)).unwrap();
        let stopped = at(&project, foot);
        let kept = project.document().object(foot).unwrap().position.at(0.0);
        assert!(stopped.distance(kept) < 1e-3);
        project.edit(reach(foot, stopped, to)).unwrap();

        // The knee goes to the side it is pulled to.
        let knee = at(&project, shin);
        project
            .edit(reach(shin, knee, knee + Vec3::X * 6.0))
            .unwrap();
        assert!(at(&project, foot).distance(to) < 1e-3);
        let middle = (at(&project, thigh) + to) / 2.0;
        assert!((at(&project, shin) - middle).x > 0.4);
    }

    #[test]
    fn keys_and_delete_reach_what_is_attached() {
        let (mut project, [arm, hand]) = arm();
        let other = project.add(Object::cube("Other", Color::WHITE)).unwrap();
        project.edit(Edit::AddKeys(arm, 10)).unwrap();
        let keys = |id| {
            let object = project.document().object(id).unwrap();
            Property::ALL.map(|p| object.track(p).keys().len())
        };
        assert_eq!([arm, hand, other].map(keys), [[1; 3], [1; 3], [0; 3]]);
        project.edit(Edit::Remove(arm)).unwrap();
        let left: Vec<_> = project
            .document()
            .objects()
            .iter()
            .map(Object::id)
            .collect();
        assert_eq!(left, [other]);
        project.undo();
        assert_eq!(project.document().objects().len(), 3);
    }

    #[test]
    fn a_file_keeps_what_is_attached_and_is_checked_for_loops() {
        let (project, _) = arm();
        let text = project.document().to_json();
        assert_eq!(&Document::from_json(&text).unwrap(), project.document());
        assert_eq!(text.matches("\"parent\"").count(), 1);
        assert_eq!(text.matches("\"joint\"").count(), 1);
        for to in ["2", "9"] {
            let bad = text.replace("\"parent\": 1", &format!("\"parent\": {to}"));
            assert_ne!(bad, text);
            assert!(Document::from_json(&bad).unwrap_err().contains("Hand"));
        }
    }

    #[test]
    fn an_eraser_takes_whole_strokes_it_touches() {
        let mut project = Project::default();
        let ball = Object::new(crate::Shape::Sphere, "Ball", Color::WHITE);
        let id = project.add(ball).unwrap();
        // The second goes past the edge where the drawing meets itself.
        let strokes = [
            vec![[100.0, 100.0], [300.0, 100.0]],
            vec![[780.0, 200.0], [840.0, 200.0]],
            vec![[400.0, 300.0]],
        ];
        for points in strokes {
            let ink = Ink {
                points,
                color: Color::WHITE,
                width: 10.0,
            };
            project.edit(Edit::Draw(id, Face::Front, ink)).unwrap();
        }
        let before = project.document().clone();
        let rub = |x, y| crate::Rub {
            id,
            face: Face::Front,
            at: [x, y],
            reach: 8.0,
        };
        let left = |project: &Project| {
            let object = project.document().object(id).unwrap();
            object.drawings.get(&Face::Front).map(|d| d.inks().len())
        };
        project
            .edit(Edit::Rub(vec![rub(200.0, 114.0), rub(400.0, 100.0)]))
            .unwrap();
        assert_eq!(project.document(), &before, "just out of reach");
        project.edit(Edit::Rub(vec![rub(200.0, 112.0)])).unwrap();
        assert_eq!(left(&project), Some(2), "the middle of a line counts");
        project.edit(Edit::Rub(vec![rub(30.0, 200.0)])).unwrap();
        assert_eq!(left(&project), Some(1), "so does the far side");
        project.edit(Edit::Rub(vec![rub(405.0, 300.0)])).unwrap();
        assert_eq!(left(&project), None, "and a dot");
        for _ in 0..3 {
            project.undo();
        }
        assert_eq!(project.document(), &before);
    }

    #[test]
    fn an_unchanged_drawing_keeps_its_recording() {
        let (mut project, id) = project();
        let ink = Ink {
            points: vec![[1.0, 2.0]],
            color: Color::WHITE,
            width: 7.0,
        };
        project.edit(Edit::Draw(id, Face::Front, ink)).unwrap();
        let shown = |p: &Project, frame| {
            let cube = p.document().placed(id, frame).unwrap().cube;
            std::sync::Arc::as_ptr(&cube.canvases[&Face::Front].scene)
        };
        let first = shown(&project, 0.0);
        project.edit(set(id, 0, Vec3::X)).unwrap();
        assert_eq!(shown(&project, 9.0), first);
    }
}
