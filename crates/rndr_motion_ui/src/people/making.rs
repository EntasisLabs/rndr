//! Makes what is shown of someone, on its own thread, so that sliders never wait for it.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use rndr_character::glam::Vec2;
use rndr_character::{BoneId, Character, Finish, Material, Person, Picture};
use rndr_core::{Color, Wake};
use rndr_motion::Model;

/// Blue where a bone does nothing, and red where it does all.
const HEAT: &[u8] = include_bytes!("heat.png");

/// Who is being made.
#[derive(Clone, Debug)]
pub enum Made {
    /// Someone who is still a list of what they are like.
    Person(Box<Person>),
    /// One that is changed by hand.
    Hand(Arc<Character>),
}

impl Made {
    pub fn model(&self) -> Result<Model, String> {
        match self {
            Self::Person(person) => person.model(),
            Self::Hand(character) => character.model(),
        }
    }

    /// The same, colored by how much `bone` moves each place.
    fn heated(&self, bone: BoneId) -> Result<Model, String> {
        let Self::Hand(character) = self else {
            return self.model();
        };
        let mut character = Character::clone(character);
        let points = character.mesh.points();
        let shares: std::collections::HashMap<_, _> = points
            .map(|(id, point)| (id, point.weights.share(bone)))
            .collect();
        let faces: Vec<_> = character.mesh.faces().map(|(id, _)| id).collect();
        for face in faces {
            character.mesh.change_face(face, |corners, material| {
                *material = 0;
                for corner in corners {
                    let share = shares.get(&corner.point).copied().unwrap_or(0.0);
                    // The edges of a picture go over into each other.
                    corner.uv = Vec2::new(0.02 + share * 0.96, 0.5);
                }
            });
        }
        let mut heat = Material::new("Weights", Color::WHITE);
        heat.roughness = Finish::cloth(1.0, 1.0, 1.0).roughness;
        heat.maps.color = Some(Picture::new(HEAT.to_vec())?);
        character.materials = vec![heat];
        character.model()
    }
}

/// One that is under way, or done.
#[derive(Default)]
pub struct Making {
    /// Which version is made now.
    version: u64,
    result: Option<Receiver<Result<Model, String>>>,
}

/// Wakes the window, however the thread ends.
struct Bell(Arc<dyn Wake>);

impl Drop for Bell {
    fn drop(&mut self) {
        self.0.wake();
    }
}

impl Making {
    pub fn is_busy(&self) -> bool {
        self.result.is_some()
    }

    /// Start on a version, when nothing else is made now.
    pub fn start(&mut self, version: u64, made: &Made, heat: Option<BoneId>, wake: Arc<dyn Wake>) {
        if self.is_busy() {
            return;
        }
        let (send, result) = channel();
        let made = made.clone();
        std::thread::spawn(move || {
            // Dropped after what sends, so that whoever wakes finds an answer.
            let _bell = Bell(wake);
            let send = send;
            let model = match heat {
                Some(bone) => made.heated(bone),
                None => made.model(),
            };
            // Nobody waits for it any more when they went back.
            let _ = send.send(model);
        });
        self.version = version;
        self.result = Some(result);
    }

    /// What was made, once, with its version.
    pub fn take(&mut self) -> Option<(u64, Result<Model, String>)> {
        let result = match self.result.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            result => result,
        };
        let result = result.unwrap_or_else(|_| Err("it can't be made".into()));
        self.result = None;
        Some((self.version, result))
    }

    /// Wait until there is something to take.
    pub fn wait(&mut self) {
        if let Some(result) = &self.result {
            let (send, again) = channel();
            // Without an answer, what waits hears that there is none.
            if let Ok(result) = result.recv() {
                let _ = send.send(result);
            }
            self.result = Some(again);
        }
    }
}
