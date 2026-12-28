//! `Canvas`: a box the app paints itself, which can report the pointer.

use std::rc::Rc;

use rndr_core::{PointerButton, Size, World};

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// Paints a [`Canvas`] element. It gets the canvas's own coordinates, from its
/// top left, and its width and height.
pub(crate) type Draw = Rc<dyn Fn(&World, &mut rndr_paint::Canvas, [f32; 2])>;

/// A box the app paints, which can report the pointer.
///
/// This is for what no widget covers: a timeline, a graph, a 3D viewport. The
/// app draws it with [`rndr_paint::Canvas`] on every frame, over an optional
/// GPU effect.
#[derive(Clone)]
pub struct Canvas<Action> {
    pub(crate) label: String,
    pub(crate) draw: Option<Draw>,
    pub(crate) effect: Option<u64>,
    pub(crate) animated: bool,
    pub(crate) width: Size,
    pub(crate) height: Size,
    pub(crate) on_pointer: Option<Send<PointerEvent, Action>>,
}
impl<Action> Canvas<Action> {
    /// An empty box that fills its container. The label is its accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            draw: None,
            effect: None,
            animated: false,
            width: Size::Fill,
            height: Size::Fill,
            on_pointer: None,
        }
    }
    /// Paints the box from its top left, given its width and height.
    pub fn draw(
        mut self,
        draw: impl Fn(&World, &mut rndr_paint::Canvas, [f32; 2]) + 'static,
    ) -> Self {
        self.draw = Some(Rc::new(draw));
        self
    }
    /// The [`EffectSlot`](rndr_core::EffectSlot) id of a GPU effect to show
    /// under the drawing. Register it with the renderer.
    pub fn effect(mut self, id: u64) -> Self {
        self.effect = Some(id);
        self
    }
    /// Keep drawing frames while this is on screen, with an [`effect`](Self::effect).
    pub fn animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }
    /// `Fill`, `Hug` or points.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// `Fill`, `Hug` or points.
    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }
    /// Sent as the pointer moves over, drags or scrolls here. A drag that
    /// starts here keeps reporting outside, until the button is released.
    /// Scrolling here no longer scrolls what the canvas is in.
    pub fn on_pointer(mut self, send: impl Fn(PointerEvent) -> Action + 'static) -> Self {
        self.on_pointer = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for Canvas<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Canvas(self))
    }
}

/// What the pointer did on a [`Canvas`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    /// What happened.
    pub kind: PointerKind,
    /// Where, from the canvas's top left.
    pub at: [f32; 2],
    /// The canvas's width and height.
    pub size: [f32; 2],
    /// The button held or released. Left while hovering or scrolling.
    pub button: PointerButton,
}

/// The kinds of [`PointerEvent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerKind {
    /// Moved with no button held.
    Hover,
    /// A button went down.
    Press,
    /// Moved with the button held.
    Drag,
    /// The button came up. Every press is followed by one release.
    Release,
    /// The wheel or trackpad moved the content by this much.
    Scroll([f32; 2]),
}
