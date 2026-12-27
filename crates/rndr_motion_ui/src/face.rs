//! The shapes of a character's face in the inspector.

use rndr_kit::{view, View};
use rndr_motion::glam::Vec3;
use rndr_motion::TrackEdit;

use crate::editor::{Act, Channel, Drag, Editor, Field};
use crate::style;

/// With more shapes than this there is a field to find one.
const FEW: usize = 8;

/// The face of the character that is selected.
#[derive(Default)]
pub(crate) struct Face {
    /// The shape whose keys are in the timeline, in place of where the character is.
    pub(crate) shape: Option<usize>,
    /// Only shapes with this in their names show.
    find: String,
}

impl Editor {
    /// Which shapes the inspector shows, with their names.
    fn found(&self) -> Vec<(usize, &str)> {
        let shapes = self.morphs();
        let find = self.face.find.trim().to_lowercase();
        let all = shapes.len() <= FEW || find.is_empty();
        let shapes = shapes.into_iter().enumerate();
        shapes
            .filter(|(_, name)| all || name.to_lowercase().contains(&find))
            .collect()
    }

    /// Show the keys of a shape, or those that were there before.
    pub(crate) fn pick_morph(&mut self, shape: usize) {
        self.key = None;
        self.face.shape = (self.face.shape != Some(shape)).then_some(shape);
    }

    pub(crate) fn find_morph(&mut self, find: String) {
        self.face.find = find;
    }

    /// The slider of a shape was dragged to `weight`.
    pub(crate) fn slide_morph(&mut self, shape: usize, weight: f32) {
        match self.drag {
            // Until the button is let go.
            Some(Drag::GivenUp) => return,
            Some(Drag::Morph(last)) if last == shape => {}
            _ => {
                self.finish_drag();
                self.pause();
                self.project.begin();
                self.drag = Some(Drag::Morph(shape));
                if self.face.shape != Some(shape) {
                    self.pick_morph(shape);
                }
            }
        }
        let (frame, value) = (self.on_frame(), Vec3::X * weight);
        let edit = TrackEdit::Set { frame, value };
        if let Some(edit) = self.track_edit(Channel::Morph(shape), edit) {
            self.preview(edit);
        }
    }

    #[view]
    pub(crate) fn face(&self) -> View<Act> {
        Column {
            gap: style::SMALL,
            title: Text("Face", role = Label),
            find: if self.morphs().len() > FEW {
                TextField(
                    "Find a shape",
                    value = &self.face.find,
                    placeholder = "Find a shape",
                    on_change = FindMorph,
                )
            },
            none: if self.found().is_empty() {
                Text("No shape has that in its name.", role = Caption)
            },
            shape: for (shape, name) in self.found() {
                Column {
                    key: shape,
                    head: Row {
                        align: Center,
                        justify: SpaceBetween,
                        name: Button(
                            name,
                            variant = if self.face.shape == Some(shape) {
                                Secondary
                            } else {
                                Quiet
                            },
                            on_press = PickMorph(shape),
                        ),
                        value: TextField(
                            "{name} amount",
                            value = self.text(Field::Morph(shape)),
                            width = 64,
                            on_change = Type(Field::Morph(shape)),
                            on_submit = Submit(Field::Morph(shape)),
                        ),
                    },
                    set: Row {
                        gap: style::SMALL,
                        align: Center,
                        slider: Slider(
                            name,
                            value = self.weight(shape),
                            on_change = SlideMorph(shape),
                            on_release = LetGo,
                        ),
                        keyed: if self.face.shape == Some(shape) {
                            Button(
                                if self.has_key(Channel::Morph(shape)) {
                                    "Remove key"
                                } else {
                                    "Add key"
                                },
                                variant = Quiet,
                                on_press = ToggleKey(Channel::Morph(shape)),
                            )
                        },
                    },
                }
            },
            note: Text(
                "The timeline has the keys of the shape that is picked by its name.",
                role = Caption,
            ),
        }
    }

    fn weight(&self, shape: usize) -> f32 {
        let track = self.track(Channel::Morph(shape));
        track.map_or(0.0, |track| track.at(self.frame).x)
    }
}
