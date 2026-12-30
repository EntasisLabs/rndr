//! Films without a window: pictures and videos.

use std::cell::RefCell;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rndr_kit::{view, Cx, UiConsumer, View};
use rndr_motion::{SharedScene, Viewport};
use rndr_render::sequence::{CaptureApp, FfmpegPipe, FrameSequence, SequenceError};
use rndr_render::{encode_png, Exporter, GpuEffects};

use crate::cinema::VIEWPORT;
use crate::film::Title;
use crate::projector::Projector;
use crate::score::{wav, Score, RATE};

/// What of a film goes into a video.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    /// Pixels.
    pub size: [u32; 2],
    /// Pictures in a second.
    pub fps: u32,
    /// Seconds from the beginning.
    pub from: f32,
    /// Seconds from the beginning, or the end of the film.
    pub to: Option<f32>,
}

/// A screen with nothing but the film.
struct Picture(Rc<RefCell<Projector>>);

impl UiConsumer for Picture {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let film = Rc::clone(&self.0);
        Canvas(
            "Film",
            effect = VIEWPORT,
            draw = move |world, canvas, size| film.borrow().draw(world, canvas, size),
        )
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

struct Set {
    capture: CaptureApp,
    film: Rc<RefCell<Projector>>,
}

impl Set {
    fn new(title: &'static Title, [wide, high]: [u32; 2]) -> Result<Self, SequenceError> {
        let scene = SharedScene::default();
        let film = Rc::new(RefCell::new(Projector::new(title, scene.clone())));
        let mut capture = CaptureApp::new(wide, high, 1.0)?;
        capture.app.add_plugin(rndr_ui::UiPlugin);
        let world = capture.app.world_mut();
        rndr_ui::apply_theme_bridge(world, rndr_ui::UiTheme::default());
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT, Viewport::new(scene));
        world.insert_resource(effects);
        let root = world.spawn(rndr_core::Layout {
            width: rndr_core::Size::Fill,
            height: rndr_core::Size::Fill,
            ..rndr_core::Layout::column()
        });
        rndr_kit::mount(&mut capture.app, root, Picture(Rc::clone(&film)));
        Ok(Self { capture, film })
    }
}

/// Draw one picture of a film as a PNG.
pub fn still(title: &'static Title, at: f32, size: [u32; 2]) -> Result<Vec<u8>, Box<dyn Error>> {
    let Set { mut capture, film } = Set::new(title, size)?;
    film.borrow_mut().show(at, capture.app.world());
    capture.app.update();
    let frame = rndr_paint::frame(&mut capture.app);
    let world = capture.app.world();
    let image = Exporter::new()?.render_frame(Some(world), &frame, size[0], size[1], 1.0)?;
    Ok(encode_png(&image)?)
}

/// Write a film as a video, with its music. It needs ffmpeg.
pub fn film(title: &'static Title, cut: Cut, to: &Path) -> Result<(), Box<dyn Error>> {
    let Set { mut capture, film } = Set::new(title, cut.size)?;
    let [wide, high] = cut.size;
    let fps = f64::from(cut.fps);
    let end = cut.to.unwrap_or(title.seconds).min(title.seconds);
    let frames = ((end - cut.from) * cut.fps as f32).round().max(1.0) as u64;

    let mut score = Score::new(title.seconds);
    (title.music)(&mut score);
    let samples = score.finish();
    let part = |at: f32| ((at * RATE as f32) as usize).min(samples.len());
    let sound = Passing(to.with_extension("wav"));
    std::fs::write(&sound.0, wav(&samples[part(cut.from)..part(end)]))?;

    let mut pipe = FfmpegPipe::with_audio(to, wide, high, fps, &sound.0)?;
    let mut exporter = Exporter::new()?;
    FrameSequence::new(fps, wide, high, 1.0)?
        .with_max_substep(Duration::ZERO)
        .render(
            &mut capture,
            &mut exporter,
            frames,
            &mut pipe,
            |frame, _, app| {
                let at = cut.from + frame as f32 / cut.fps as f32;
                film.borrow_mut().show(at, app.world());
            },
        )?;
    Ok(())
}

/// Removes a file when it is done with, however that ends.
struct Passing(PathBuf);

impl Drop for Passing {
    fn drop(&mut self) {
        // Best effort.
        let _ = std::fs::remove_file(&self.0);
    }
}
