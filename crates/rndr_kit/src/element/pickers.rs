//! `DatePicker`, `ColorPicker` and `ColorWell`: a day from a month, and a
//! colour from a square, a hue strip, a hex code or swatches.

use std::rc::Rc;

use rndr_core::{Color, Size};
use rndr_ui::CalendarDate;

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// A month to choose a day from, under its name and buttons to the months
/// either side. Arrows move by day and week, Home and End to the ends of
/// the week, and Page Up and Page Down by month; the month shown follows
/// the day chosen.
///
/// It is controlled: `on_select` hears the day picked, and the view shows
/// it chosen by giving it back as `selected`. Days in `marked` carry a dot.
/// Without a selected day it opens on `today`, or on the month the clock
/// says, and the buttons move between months without choosing anything.
///
/// ```
/// # use rndr_kit::{view, View, CalendarDate};
/// #[derive(Clone)]
/// enum Act { Due(CalendarDate) }
///
/// #[view]
/// fn due(day: Option<CalendarDate>) -> View<Act> {
///     DatePicker("Due", selected = day, on_select = Due)
/// }
/// # let _ = due(CalendarDate::new(2026, 12, 25));
/// ```
#[derive(Clone)]
pub struct DatePicker<Action> {
    pub(crate) label: String,
    pub(crate) selected: Option<CalendarDate>,
    pub(crate) today: Option<CalendarDate>,
    pub(crate) marked: Vec<CalendarDate>,
    pub(crate) enabled: bool,
    pub(crate) width: Size,
    pub(crate) on_select: Option<Send<CalendarDate, Action>>,
}
impl<Action> DatePicker<Action> {
    /// No day chosen. The label is its accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            selected: None,
            today: None,
            marked: Vec::new(),
            enabled: true,
            width: Size::Px(280.0),
            on_select: None,
        }
    }
    /// The chosen day, if any. A new one brings its month into view.
    pub fn selected(mut self, day: Option<CalendarDate>) -> Self {
        self.selected = day;
        self
    }
    /// Today, ringed in the accent colour, and the month shown when no day
    /// is chosen.
    pub fn today(mut self, day: Option<CalendarDate>) -> Self {
        self.today = day;
        self
    }
    /// Days that carry a dot.
    pub fn marked(mut self, days: impl IntoIterator<Item = CalendarDate>) -> Self {
        self.marked = days.into_iter().collect();
        self
    }
    /// Whether days can be picked. Months can still be looked through.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Its width, which the days share: 280 points unless set.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// Sent with the day picked, by pointer or keyboard.
    pub fn on_select(mut self, send: impl Fn(CalendarDate) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for DatePicker<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::DatePicker(self))
    }
}

/// What a colour picker or well offers, and what hears it.
#[derive(Clone)]
pub(crate) struct Colors<Action> {
    pub(crate) label: String,
    pub(crate) value: Color,
    pub(crate) swatches: Vec<Color>,
    pub(crate) on_change: Option<Send<Color, Action>>,
    pub(crate) on_commit: Option<Send<Color, Action>>,
}
impl<Action> Colors<Action> {
    fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: Color::rgb(1.0, 1.0, 1.0), // design-lint: White until the app gives a colour.
            swatches: Vec::new(),
            on_change: None,
            on_commit: None,
        }
    }
}

macro_rules! colour_builders {
    ($name:ident) => {
        impl<Action> $name<Action> {
            /// White, with no swatches. The label is its accessible name.
            pub fn new(label: impl IntoText) -> Self {
                Self(Colors::new(label))
            }
            /// The colour, opaque sRGB.
            pub fn value(mut self, color: Color) -> Self {
                self.0.value = color;
                self
            }
            /// Preset colours, in a row of buttons.
            pub fn swatches(mut self, colors: impl IntoIterator<Item = Color>) -> Self {
                self.0.swatches = colors.into_iter().collect();
                self
            }
            /// Sent with each change as it happens, during a drag too.
            pub fn on_change(mut self, send: impl Fn(Color) -> Action + 'static) -> Self {
                self.0.on_change = Some(Rc::new(send));
                self
            }
            /// Sent when a change is finished: a drag let go, Enter in the
            /// hex code, a swatch or a key.
            pub fn on_commit(mut self, send: impl Fn(Color) -> Action + 'static) -> Self {
                self.0.on_commit = Some(Rc::new(send));
                self
            }
        }
    };
}

/// A colour to choose, from a saturation and brightness square, a hue
/// strip, a hex code and any swatches, laid out in place. It is
/// controlled: the view gives back what `on_change` or `on_commit` heard.
///
/// ```
/// # use rndr_kit::{view, View, Color};
/// #[derive(Clone)]
/// enum Act { Tint(Color) }
///
/// #[view]
/// fn tint(color: Color) -> View<Act> {
///     ColorPicker("Tint", value = color, on_change = Tint)
/// }
/// # let _ = tint(Color::rgb(0.2, 0.4, 0.8));
/// ```
#[derive(Clone)]
pub struct ColorPicker<Action>(pub(crate) Colors<Action>);
colour_builders!(ColorPicker);

/// A colour shown as a dot and its hex code, which opens a `ColorPicker`
/// in a popover when pressed. Escape or a press outside closes it.
///
/// ```
/// # use rndr_kit::{view, View, Color};
/// #[derive(Clone)]
/// enum Act { Accent(Color) }
///
/// #[view]
/// fn accent(color: Color) -> View<Act> {
///     ColorWell("Accent", value = color, on_commit = Accent)
/// }
/// # let _ = accent(Color::rgb(0.2, 0.4, 0.8));
/// ```
#[derive(Clone)]
pub struct ColorWell<Action>(pub(crate) Colors<Action>);
colour_builders!(ColorWell);

impl<Action> IntoView<Action> for ColorPicker<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::ColorPicker(self))
    }
}
impl<Action> IntoView<Action> for ColorWell<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::ColorWell(self))
    }
}
