//! `Range`: a slider with two handles, for a low and a high value.

use std::rc::Rc;

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// A labelled span of numbers between two handles. Each handle is its own
/// slider for the keyboard and assistive tech: with focus, the arrow keys
/// move it a step, Page Up and Page Down ten steps, Home and End to the
/// far ends it can reach. The handles can meet but not pass.
///
/// `low` and `high` are what the app has accepted; they show clamped to
/// the range, snapped to the step and in order. `on_change` hears both
/// ends whenever the user moves either. Without it the range is disabled.
///
/// The handles' paths are `low` and `high` under the range's, so a test or
/// script can `set price/low 20`.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Price((f64, f64)) }
///
/// #[view]
/// fn price(low: f64, high: f64) -> View<Act> {
///     Range("Price", low = low, high = high, max = 500, step = 10, on_change = Price)
/// }
/// # let _ = price(20.0, 200.0);
/// ```
#[derive(Clone)]
pub struct Range<Action> {
    pub(crate) label: String,
    pub(crate) low: f64,
    pub(crate) high: f64,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) step: f64,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<(f64, f64), Action>>,
}
impl<Action> Range<Action> {
    /// The whole of 0 to 100, in steps of 1.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            low: 0.0,
            high: 100.0,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            enabled: true,
            on_change: None,
        }
    }
    /// Where the lower handle is.
    pub fn low(mut self, low: impl Into<f64>) -> Self {
        self.low = low.into();
        self
    }
    /// Where the upper handle is.
    pub fn high(mut self, high: impl Into<f64>) -> Self {
        self.high = high.into();
        self
    }
    /// The lowest value. It must be below `max`.
    pub fn min(mut self, min: impl Into<f64>) -> Self {
        self.min = min.into();
        self
    }
    /// The highest value. It must be above `min`.
    pub fn max(mut self, max: impl Into<f64>) -> Self {
        self.max = max.into();
        self
    }
    /// How far an arrow key moves a handle. It must be above zero.
    pub fn step(mut self, step: impl Into<f64>) -> Self {
        self.step = step.into();
        self
    }
    /// A disabled range can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with `(low, high)` when the user moves a handle, clamped,
    /// snapped and in order.
    pub fn on_change(mut self, send: impl Fn((f64, f64)) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for Range<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Range(self))
    }
}
