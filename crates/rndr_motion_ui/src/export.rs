//! Writes the animation as a video, on its own thread.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rndr_core::{set_parent, Color, EffectSlot, Layout, Size, Wake};
use rndr_motion::{Document, Floor, OrbitCamera, SharedScene, Viewport};
use rndr_render::sequence::{
    CaptureApp, FfmpegPipe, FrameSequence, FrameSink, PngSequence, SequenceError,
};
use rndr_render::{Exporter, GpuEffects, RgbaImage};

const EFFECT: u64 = 1;

/// What to film.
pub struct Shot {
    pub document: Document,
    /// Where it is filmed from when the document has no camera.
    pub view: OrbitCamera,
    /// Behind everything.
    pub background: Color,
}

/// Where a finished export went.
#[derive(Debug, PartialEq)]
pub enum Exported {
    Video(PathBuf),
    /// One picture for each frame, because there is no ffmpeg.
    Pictures(PathBuf),
}

/// An export under way. Dropping it cancels it.
pub struct Export {
    shared: Arc<Shared>,
    frames: u32,
    thread: Option<JoinHandle<Result<Exported, String>>>,
}

#[derive(Default)]
struct Shared {
    done: AtomicU32,
    cancelled: AtomicBool,
    finished: AtomicBool,
}

impl Export {
    /// Film `shot` into `folder`, naming it after `name`. Files already there
    /// are left alone. `wake` is called as each frame is done, and at the end.
    pub fn start(shot: Shot, folder: PathBuf, name: String, wake: Arc<dyn Wake>) -> Self {
        let shared = Arc::new(Shared::default());
        let frames = shot.document.last_frame() + 1;
        let watch = Watch {
            shared: Arc::clone(&shared),
            wake: Arc::clone(&wake),
        };
        let thread = std::thread::spawn(move || {
            // Wakes even if filming panics, or nobody would notice the end.
            let _last = Finish {
                shared: Arc::clone(&watch.shared),
                wake,
            };
            film(shot, &folder, &name, watch)
        });
        Self {
            shared,
            frames,
            thread: Some(thread),
        }
    }

    pub fn percent(&self) -> u32 {
        self.shared.done.load(Ordering::Relaxed) * 100 / self.frames
    }

    /// Ask it to stop. It ends soon after, and removes what it wrote.
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    /// How it went. Waits for the end.
    pub fn join(mut self) -> Result<Exported, String> {
        let thread = self.thread.take().expect("only join and drop take it");
        thread
            .join()
            .unwrap_or_else(|_| Err("the renderer stopped unexpectedly".into()))
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Says it is over before the last wake. The thread itself ends a little after,
/// when nothing would wake the window to notice.
struct Finish {
    shared: Arc<Shared>,
    wake: Arc<dyn Wake>,
}

impl Drop for Finish {
    fn drop(&mut self) {
        self.shared.finished.store(true, Ordering::Release);
        self.wake.wake();
    }
}

/// Counts frames, and stops between two when asked to.
struct Watch {
    shared: Arc<Shared>,
    wake: Arc<dyn Wake>,
}

struct Watched<'a, S> {
    sink: &'a mut S,
    watch: &'a Watch,
}

impl<S: FrameSink> FrameSink for Watched<'_, S> {
    fn write_frame(
        &mut self,
        index: u64,
        time: Duration,
        image: &RgbaImage,
    ) -> Result<(), SequenceError> {
        if self.watch.shared.cancelled.load(Ordering::Relaxed) {
            return Err(SequenceError::Closed);
        }
        self.sink.write_frame(index, time, image)?;
        self.watch.shared.done.fetch_add(1, Ordering::Relaxed);
        self.watch.wake.wake();
        Ok(())
    }

    fn finish(&mut self) -> Result<(), SequenceError> {
        self.sink.finish()
    }
}

fn film(shot: Shot, folder: &Path, name: &str, watch: Watch) -> Result<Exported, String> {
    let [width, height] = shot.document.size();
    let fps = f64::from(shot.document.fps());
    // Nothing half written ever has the final name.
    let partial = folder.join(format!(".{name}.{}.exporting.mp4", std::process::id()));
    match FfmpegPipe::new(&partial, width, height, fps) {
        Ok(mut pipe) => {
            let filmed = roll(&shot, &mut pipe, &watch).map_err(|error| match error {
                // The pipe broke because ffmpeg quit, and ffmpeg knows why.
                SequenceError::Io(_) => pipe.finish().err().unwrap_or(error),
                other => other,
            });
            drop(pipe);
            let kept = filmed
                .map_err(|e| e.to_string())
                .and_then(|()| keep(&partial, folder, name));
            if kept.is_err() {
                // Best effort. The error that matters is the first one.
                let _ = fs::remove_file(&partial);
            }
            kept.map(Exported::Video)
        }
        Err(SequenceError::FfmpegMissing) => {
            let pictures = numbered(folder, &format!("{name}-frames"), "", |path| {
                fs::create_dir(path)
            })?;
            let filmed = PngSequence::new(&pictures, "frame-{index:05}.png")
                .and_then(|mut sink| roll(&shot, &mut sink, &watch));
            if let Err(error) = filmed {
                // This made the folder, so everything in it is its own.
                let _ = fs::remove_dir_all(&pictures);
                return Err(error.to_string());
            }
            Ok(Exported::Pictures(pictures))
        }
        Err(error) => Err(error.to_string()),
    }
}

fn roll(shot: &Shot, sink: &mut impl FrameSink, watch: &Watch) -> Result<(), SequenceError> {
    let [width, height] = shot.document.size();
    let scene = SharedScene::default();
    let mut capture = CaptureApp::new(width, height, 1.0)?;
    let world = capture.app.world_mut();
    let mut effects = GpuEffects::new();
    effects.insert(EFFECT, Viewport::new(Arc::clone(&scene)));
    world.insert_resource(effects);
    let fill = Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };
    // The scene is clear where nothing is, and an effect hides its own
    // entity's colour, so the background is a parent.
    let backdrop = world.spawn((fill, shot.background));
    let view = world.spawn((fill, EffectSlot::new(EFFECT)));
    set_parent(world, view, backdrop);
    let mut exporter = Exporter::new().map_err(SequenceError::Export)?;
    let frames = u64::from(shot.document.last_frame()) + 1;
    let mut sink = Watched { sink, watch };
    FrameSequence::new(f64::from(shot.document.fps()), width, height, 1.0)?
        .with_max_substep(Duration::ZERO)
        .render(
            &mut capture,
            &mut exporter,
            frames,
            &mut sink,
            |frame, _, _| {
                let frame = frame as f32;
                let camera = shot.document.camera().map_or(shot.view, |c| c.at(frame));
                let mut now = shot.document.scene(frame, camera);
                now.floor = Floor::Plain;
                *scene.lock().unwrap_or_else(|e| e.into_inner()) = now;
            },
        )
}

/// Give a finished video its name.
fn keep(partial: &Path, folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = numbered(folder, name, ".mp4", |path| {
        // Claims the name, so the rename can't replace anyone else's file.
        OpenOptions::new().write(true).create_new(true).open(path)
    })?;
    fs::rename(partial, &path).map_err(|error| {
        let _ = fs::remove_file(&path);
        error.to_string()
    })?;
    Ok(path)
}

/// The first of `name`, `name-2`, `name-3`… that `claim` can make.
pub fn numbered<T>(
    folder: &Path,
    name: &str,
    ending: &str,
    claim: impl Fn(&Path) -> std::io::Result<T>,
) -> Result<PathBuf, String> {
    for number in 1_u32.. {
        let path = match number {
            1 => folder.join(format!("{name}{ending}")),
            n => folder.join(format!("{name}-{n}{ending}")),
        };
        match claim(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    unreachable!("the numbers don't run out")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::NopWake;
    use rndr_motion::glam::Vec3;
    use rndr_motion::{Edit, Object, Project, Property};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("rndr-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<_> = entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A white cube that jumps from left to right half way.
    fn shot() -> Shot {
        let mut project = Project::default();
        project.edit(Edit::SetSize([160, 90])).unwrap();
        let id = project.add(Object::cube("Cube", Color::WHITE)).unwrap();
        for (frame, x) in [(0, -2.0), (120, 2.0)] {
            let property = Property::Position;
            project.edit(Edit::AddKey(id, property, frame)).unwrap();
            let value = Vec3::new(x, 0.5, 0.0);
            let set = Edit::Set {
                id,
                property,
                frame,
                value,
            };
            project.edit(set).unwrap();
        }
        Shot {
            document: project.document().clone(),
            view: OrbitCamera {
                target: Vec3::Y * 0.5,
                yaw: 0.0,
                pitch: 0.2,
                distance: 6.0,
                ..OrbitCamera::default()
            },
            background: Color::rgb(0.0, 0.0, 1.0),
        }
    }

    fn watch() -> Watch {
        Watch {
            shared: Arc::default(),
            wake: Arc::new(NopWake),
        }
    }

    /// Whether the export was finished at the latest wake.
    #[derive(Default)]
    struct Last(std::sync::Mutex<Option<Arc<Shared>>>, AtomicBool);

    impl Wake for Last {
        fn wake(&self) {
            if let Some(shared) = &*self.0.lock().unwrap() {
                let finished = shared.finished.load(Ordering::Acquire);
                self.1.store(finished, Ordering::Release);
            }
        }
    }

    #[test]
    fn the_last_wake_finds_it_finished() {
        let folder = Folder::new("wake");
        let last = Arc::new(Last::default());
        let wake = Arc::clone(&last) as Arc<dyn Wake>;
        let export = Export::start(shot(), folder.0.clone(), "clip".into(), wake);
        *last.0.lock().unwrap() = Some(Arc::clone(&export.shared));
        export.join().unwrap();
        assert!(last.1.load(Ordering::Acquire));
    }

    /// Keeps what it is given.
    #[derive(Default)]
    struct Reel(Vec<RgbaImage>);

    impl FrameSink for Reel {
        fn write_frame(
            &mut self,
            _: u64,
            _: Duration,
            image: &RgbaImage,
        ) -> Result<(), SequenceError> {
            self.0.push(image.clone());
            Ok(())
        }
    }

    #[test]
    fn every_frame_is_filmed_with_the_scene_as_it_is_then() {
        let mut reel = Reel::default();
        roll(&shot(), &mut reel, &watch()).unwrap();
        assert_eq!(reel.0.len(), 121);
        let bright = |image: &RgbaImage, x: usize| image.rgba[(45 * 160 + x) * 4] > 60;
        let (first, last) = (&reel.0[0], &reel.0[120]);
        assert!(bright(first, 40) && !bright(first, 120));
        assert!(!bright(last, 40) && bright(last, 120));
        assert!(first.rgba.chunks(4).all(|p| p[3] == 255), "no holes");
        assert_eq!(first.rgba[..4], [0, 0, 255, 255], "the background shows");
    }

    #[test]
    fn the_documents_camera_films_when_there_is_one() {
        let mut shot = shot();
        let mut project = Project::new(shot.document);
        project.edit(Edit::SetLastFrame(1)).unwrap();
        // It starts where the view is, then looks away from the cube.
        for (frame, target) in [(0, shot.view.target), (1, Vec3::Z * 100.0)] {
            let position = shot.view.eye();
            let place = Edit::PlaceCamera {
                frame,
                position,
                target,
            };
            project.edit(place).unwrap();
            project.edit(Edit::AddCameraKeys(frame)).unwrap();
        }
        let film = |shot: &Shot| {
            let mut reel = Reel::default();
            roll(shot, &mut reel, &watch()).unwrap();
            reel.0
        };
        let cube = |image: &RgbaImage| image.rgba.chunks(4).any(|p| p[0] > 60);
        shot.document = project.document().clone();
        let filmed = film(&shot);
        assert!(cube(&filmed[0]) && !cube(&filmed[1]));
        // Where the editor looks from makes no difference.
        shot.view.orbit(2.0, 0.5);
        assert_eq!(film(&shot)[0].rgba, filmed[0].rgba);
        project.edit(Edit::RemoveCamera).unwrap();
        shot.document = project.document().clone();
        let viewed = film(&shot);
        assert!(cube(&viewed[1]) && viewed[0].rgba != filmed[0].rgba);
    }

    #[test]
    fn a_cancelled_export_leaves_nothing_behind() {
        let folder = Folder::new("cancel");
        let shot = shot();
        let export = Export::start(shot, folder.0.clone(), "clip".into(), Arc::new(NopWake));
        while export.percent() == 0 && !export.is_finished() {
            std::thread::sleep(Duration::from_millis(2));
        }
        drop(export);
        assert!(folder.names().is_empty(), "{:?}", folder.names());
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = Folder::new("names");
        fs::write(folder.0.join("clip.mp4"), "mine").unwrap();
        for _ in 0..2 {
            fs::write(folder.0.join("partial"), "video").unwrap();
            keep(&folder.0.join("partial"), &folder.0, "clip").unwrap();
        }
        assert_eq!(folder.names(), ["clip-2.mp4", "clip-3.mp4", "clip.mp4"]);
        let mine = fs::read_to_string(folder.0.join("clip.mp4")).unwrap();
        assert_eq!(mine, "mine");
    }
}
