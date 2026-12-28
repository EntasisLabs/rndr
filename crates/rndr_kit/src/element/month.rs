//! `MonthPicker`: a month and a year.

use std::rc::Rc;

use rndr_core::Size;
use rndr_ui::CalendarDate;

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// A year's twelve months, to pick one. The year's buttons go to the year
/// before or after without picking anything; a month picks that month of
/// the year shown. The arrow keys move between months.
///
/// Months are a [`CalendarDate`], the type [`DatePicker`](super::DatePicker)
/// and [`MonthView`](super::MonthView) use: `on_change` hears the first of
/// the month picked, and `value` shows whichever month holds the date it is
/// given. A new `value` shows its year; the same one again leaves the year
/// where the buttons took it.
///
/// Its months' paths are their numbers, `1` to `12`, under its own path,
/// and the year's buttons are `prev` and `next`: `press report/3`.
///
/// ```
/// # use rndr_kit::{view, View, CalendarDate};
/// #[derive(Clone)]
/// enum Act { Month(CalendarDate) }
///
/// #[view]
/// fn report(month: CalendarDate) -> View<Act> {
///     MonthPicker("Report month", value = month, on_change = Month)
/// }
/// # let _ = report(CalendarDate::new(2026, 12, 1).unwrap());
/// ```
#[derive(Clone)]
pub struct MonthPicker<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<CalendarDate>,
    pub(crate) enabled: bool,
    pub(crate) width: Size,
    pub(crate) on_change: Option<Send<CalendarDate, Action>>,
}
impl<Action> MonthPicker<Action> {
    /// This year's months, none picked.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            enabled: true,
            width: Size::Px(280.0),
            on_change: None,
        }
    }
    /// The month picked: any day in it.
    pub fn value(mut self, value: impl Into<Option<CalendarDate>>) -> Self {
        self.value = value.into();
        self
    }
    /// A disabled picker can't be focused or picked from.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// How wide it is: 280 points unless set.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// Sent with the first of the month the user picks.
    pub fn on_change(mut self, send: impl Fn(CalendarDate) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for MonthPicker<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::MonthPicker(self))
    }
}
