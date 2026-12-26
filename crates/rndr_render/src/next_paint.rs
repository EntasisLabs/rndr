//! One look at the next painted frame, before Render systems run.

use std::sync::Mutex;

use rndr_core::World;
use rndr_paint::Frame;

type Callback = Box<dyn FnOnce(&World, &Frame) + Send>;

/// Hands the next fully updated frame to a callback, once.
///
/// Insert it as a resource and the runner calls it on the event-loop thread
/// after that frame's update, layout and paint, and before its Render systems,
/// while everything the frame refers to is still in the world. That is where to
/// draw a frame again at another size, as a screenshot does with
/// [`render_frame_rgba`](crate::render_frame_rgba).
///
/// A frame that only moved [`rndr_core::Live`] values doesn't count, and
/// inserting this doesn't ask for a frame. The resource stays in the world
/// afterwards and does nothing. Inserting another replaces a callback that
/// hasn't run.
///
/// ```
/// use std::sync::mpsc;
///
/// let mut app = rndr_core::App::new();
/// let (send, quads) = mpsc::channel();
/// app.world_mut()
///     .insert_resource(rndr_render::NextPaint::new(move |_world, frame| {
///         let _ = send.send(frame.quads.len());
///     }));
/// // The runner does this. A headless host calls `consume` itself.
/// rndr_paint::frame_with_snapshot_frame(&mut app, rndr_render::NextPaint::consume);
/// assert!(quads.try_recv().is_ok());
/// ```
pub struct NextPaint(Mutex<Option<Callback>>);

impl NextPaint {
    /// Calls `callback` with the next frame.
    pub fn new(callback: impl FnOnce(&World, &Frame) + Send + 'static) -> Self {
        Self(Mutex::new(Some(Box::new(callback))))
    }

    /// Runs the world's waiting callback, if there is one, with `frame`.
    ///
    /// The runner does this. A host that paints its own frames can pass it to
    /// [`rndr_paint::frame_with_snapshot_frame`].
    pub fn consume(world: &World, frame: &Frame) {
        let callback = world
            .resource::<Self>()
            .and_then(|next| next.0.lock().unwrap().take());
        if let Some(callback) = callback {
            callback(world, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::{App, Color, Layout, Schedule, Size};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Rendered(usize);

    fn paint(app: &mut App) {
        rndr_paint::frame_with_snapshot_frame(app, NextPaint::consume);
    }

    #[test]
    fn a_callback_sees_one_painted_frame_before_render_systems() {
        let mut app = App::new();
        app.world_mut().insert_resource(Rendered::default());
        app.add_system(Schedule::Render, |world: &mut World| {
            world.resource_mut::<Rendered>().unwrap().0 += 1;
        });
        app.world_mut().spawn((
            Layout {
                width: Size::Px(20.),
                height: Size::Px(20.),
                ..Layout::column()
            },
            Color::rgb(1., 0., 0.),
        ));
        paint(&mut app);

        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        app.world_mut()
            .insert_resource(NextPaint::new(move |world, frame| {
                let rendered = world.resource::<Rendered>().unwrap().0;
                log.lock().unwrap().push((frame.quads.len(), rendered));
            }));
        paint(&mut app);
        paint(&mut app);

        // Painted, and only the frame before it had been rendered.
        assert_eq!(*seen.lock().unwrap(), [(1, 1)]);
        assert_eq!(app.world().resource::<Rendered>().unwrap().0, 3);
    }

    #[test]
    fn a_later_callback_replaces_one_that_has_not_run() {
        let mut app = App::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for name in ["first", "second"] {
            let log = seen.clone();
            app.world_mut()
                .insert_resource(NextPaint::new(move |_, _| log.lock().unwrap().push(name)));
        }
        paint(&mut app);
        assert_eq!(*seen.lock().unwrap(), ["second"]);
    }
}
