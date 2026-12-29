//! Shows a film: keeps its time, and has it draw.

use std::sync::{Arc, PoisonError};

use rndr_core::{Color, World};
use rndr_motion::{Scene3d, SharedScene};
use rndr_paint::{Affine, Canvas};

use crate::film::{Film, Frame, Title};
use crate::making::smooth;

/// How long a film takes to come out of the dark, and to go back.
const DARK: f32 = 1.2;
/// The size of the picture that films are drawn for.
const WIDE: f32 = 1920.0;
const HIGH: f32 = 1080.0;

/// A film on the reel.
pub struct Projector {
    title: &'static Title,
    film: Box<dyn Film>,
    scene: SharedScene,
    at: f32,
    /// Nothing of the last picture belongs in the next one.
    wound: bool,
}

impl Projector {
    /// Put on a film, which shows in `scene`.
    pub fn new(title: &'static Title, scene: SharedScene) -> Self {
        Self {
            film: (title.make)(),
            title,
            scene,
            at: 0.0,
            wound: true,
        }
    }

    /// What is on.
    pub fn title(&self) -> &'static Title {
        self.title
    }

    /// Seconds since the beginning.
    pub fn at(&self) -> f32 {
        self.at
    }

    /// Have it go on from a time. [`Self::show`] shows it.
    pub fn wind(&mut self, at: f32) {
        self.at = at.max(0.0);
        self.wound = true;
    }

    /// Wind to a time and set up the scene.
    pub fn show(&mut self, at: f32, world: &World) {
        let cut = std::mem::take(&mut self.wound) || at < self.at || at > self.at + 0.5;
        self.at = at.clamp(0.0, self.title.seconds);
        let mut scene = self.scene.lock().unwrap_or_else(PoisonError::into_inner);
        scene.camera_cut = cut;
        self.film.shoot(self.at, world, &mut scene);
    }

    /// Draw what goes over the scene on a canvas of `size`.
    pub fn draw(&self, world: &World, canvas: &mut Canvas, size: [f32; 2]) {
        let times = (size[0] / WIDE).max(size[1] / HIGH).max(1e-3);
        let half = size.map(|side| side * 0.5);
        canvas.push_transform(Affine::scale(times).then(Affine::translate(half[0], half[1])));
        let mut frame = Frame {
            world,
            canvas,
            half: half.map(|side| side / times),
        };
        self.film.draw(self.at, &mut frame);
        let left = self.title.seconds - self.at;
        let dark = 1.0 - smooth(0.0, DARK, self.at) * smooth(0.0, DARK, left);
        frame.wash(Color::BLACK.with_alpha(dark));
        canvas.pop_transform();
    }

    /// The scene, for a [`Viewport`](rndr_motion::Viewport).
    pub fn scene(&self) -> SharedScene {
        Arc::clone(&self.scene)
    }
}

/// Clear a scene for another film.
pub(crate) fn strike(scene: &SharedScene) {
    *scene.lock().unwrap_or_else(PoisonError::into_inner) = Scene3d::default();
}
