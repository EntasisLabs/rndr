//! Pictures from files, for faces in a HUD.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use rndr_core::World;
use rndr_paint::{ImageOp, Path, SceneLayer};

use super::pen::Pen;

/// Ids of these, kept away from those of an application.
const PICTURES: u64 = 0x5049_0000_0000_0000;

/// A picture from a PNG, JPEG or WebP file, such as a face for a
/// [`HeroCard`](super::HeroCard).
///
/// Make it once, before the game starts: `Picture::new(include_bytes!("teo.png"))`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    id: u64,
    bytes: Arc<[u8]>,
}

impl Picture {
    /// The picture in a file with these `bytes`. One that can't be read shows nothing.
    pub fn new(bytes: impl AsRef<[u8]>) -> Self {
        let bytes: Arc<[u8]> = bytes.as_ref().into();
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        Self {
            id: PICTURES | hash.finish() >> 16,
            bytes,
        }
    }

    /// What is in its file.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How wide and high it is in its file, or `None` when it can't be read.
    #[cfg(feature = "editor")]
    pub(crate) fn size(&self) -> Option<[u32; 2]> {
        let raster = rndr_render::decode(&self.bytes).ok()?;
        Some([raster.width, raster.height])
    }

    /// Paint it over `place`, inside of the outline `of`.
    pub(super) fn paint(&self, pen: &mut Pen, of: &Path, place: [f32; 4], opacity: f32) {
        let [x, y, w, h] = place;
        let side = w.max(h);
        let square = [x + (w - side) / 2.0, y + (h - side) / 2.0, side, side];
        self.stretch(pen, of, square, opacity);
    }

    /// The same, as wide and high as `place` is.
    pub(super) fn stretch(&self, pen: &mut Pen, of: &Path, place: [f32; 4], opacity: f32) {
        let [x, y, w, h] = place;
        let dest = pen.rect(x, y, w, h);
        pen.canvas.push_layer(SceneLayer::clip_path(of.clone()));
        pen.canvas.image_opacity(ImageOp {
            id: self.id,
            dest,
            uv: [0.0, 0.0, 1.0, 1.0],
            radius: 0.0, // design-lint: What it is in has the edges.
            opacity,
            clip: None,
        });
        pen.canvas.pop_layer();
    }
}

/// Which pictures the renderer has.
#[derive(Default)]
struct Loaded(HashSet<u64>);

/// Read those pictures that weren't yet.
pub(super) fn load(world: &mut World, pictures: &[Picture]) {
    for picture in pictures {
        if world.local::<Loaded>().is_none() {
            world.insert_local(Loaded::default());
        }
        let loaded = world.local_mut::<Loaded>();
        if !loaded.is_some_and(|loaded| loaded.0.insert(picture.id)) {
            continue;
        }
        if let Ok(raster) = rndr_render::decode(&picture.bytes) {
            // One without any size has nothing to show.
            let _ =
                rndr_render::load_rgba(world, picture.id, raster.width, raster.height, raster.rgba);
        }
    }
}
