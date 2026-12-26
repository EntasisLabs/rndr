//! `ComboBox`: a field to type in that filters a list of choices.

use std::rc::Rc;

use super::{Element, IntoText, Note, Send};
use crate::tree::{IntoView, View};

/// A field that filters `options` as the user types, with the matches in a
/// list under it: arrows move through them, and Enter or a click picks one.
/// The app gets back its own value, as from a [`Select`](super::Select).
///
/// What is typed is a draft: it only becomes a choice when one is picked,
/// and Escape puts back the picked one's label. Where the app takes text
/// that is not among the options, `on_text` hears each edit and
/// `on_submit` hears Enter while no match is offered. In a
/// [`Form`](super::Form), Enter there sends the form's `on_submit` instead
/// unless the box has its own.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Pick(u32) }
///
/// #[view]
/// fn city(now: Option<u32>) -> View<Act> {
///     ComboBox(
///         "City",
///         options = [(1, "Lisbon"), (2, "Oslo"), (3, "Kyoto")],
///         selected = now,
///         placeholder = "Type a city",
///         on_change = Pick,
///     )
/// }
/// assert!(matches!(city(None).choose("", "Oslo"), Some(Act::Pick(2))));
/// ```
#[derive(Clone)]
pub struct ComboBox<Action, T> {
    label: String,
    options: Vec<(T, String)>,
    selected: Option<T>,
    placeholder: String,
    enabled: bool,
    width: f32,
    on_change: Option<Send<T, Action>>,
    on_text: Option<Send<String, Action>>,
    on_submit: Option<Send<String, Action>>,
    note: Note,
}
impl<Action, T> ComboBox<Action, T> {
    /// What is wrong with the value, shown under it in the danger colour,
    /// read with it by assistive tech and marking it invalid. `None`, or
    /// empty text, when nothing is.
    pub fn error<E: IntoText>(mut self, error: Option<E>) -> Self {
        self.note.error = error.map(IntoText::into_text).filter(|e| !e.is_empty());
        self
    }
    /// A hint under it, shown and read while there is no error.
    pub fn help(mut self, text: impl IntoText) -> Self {
        self.note.help = text.into_text();
        self
    }
    /// A `ComboBox` with nothing to pick yet, 280 points wide.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            options: Vec::new(),
            selected: None,
            placeholder: String::new(),
            enabled: true,
            width: 280.0,
            on_change: None,
            on_text: None,
            on_submit: None,
            note: Note::default(),
        }
    }
    /// What can be picked: each value with its label, in order. Options are
    /// told apart by place, so one that moves is a new option.
    pub fn options<L: IntoText>(mut self, options: impl IntoIterator<Item = (T, L)>) -> Self {
        self.options = options
            .into_iter()
            .map(|(value, label)| (value, label.into_text()))
            .collect();
        self
    }
    /// The value the app has accepted, shown in the field. A value that is
    /// not among the options shows as nothing picked. While it is what the
    /// user last picked, the field is left alone, typing included.
    pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
        self.selected = value.into();
        self
    }
    /// Shown while the field is empty; "Type to filter" without one.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// A disabled box can't be focused, typed in or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// How wide the field and its list are, in points.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    /// Sent with the value the user picked.
    pub fn on_change(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent with the text after each edit, matching an option or not.
    pub fn on_text(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_text = Some(Rc::new(send));
        self
    }
    /// Sent with the text on Enter while no match is offered to pick: free
    /// text the app may take.
    pub fn on_submit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_submit = Some(Rc::new(send));
        self
    }
}
impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action> for ComboBox<Action, T> {
    fn into_view(self) -> View<Action> {
        let selected = self
            .selected
            .and_then(|now| self.options.iter().position(|(value, _)| *value == now));
        let (values, labels): (Vec<T>, Vec<String>) = self.options.into_iter().unzip();
        let on_change = self.on_change.map(|send| -> Send<usize, Option<Action>> {
            Rc::new(move |index| values.get(index).cloned().map(&*send))
        });
        View::new(Element::ComboBox(Combo {
            label: self.label,
            labels,
            selected,
            placeholder: self.placeholder,
            enabled: self.enabled,
            width: self.width,
            on_change,
            on_text: self.on_text,
            on_submit: self.on_submit,
            note: self.note,
        }))
    }
}

/// A [`ComboBox`] once its values are put away: options by place.
#[derive(Clone)]
pub(crate) struct Combo<Action> {
    pub label: String,
    pub labels: Vec<String>,
    pub selected: Option<usize>,
    pub placeholder: String,
    pub enabled: bool,
    pub width: f32,
    pub on_change: Option<Send<usize, Option<Action>>>,
    pub on_text: Option<Send<String, Action>>,
    pub on_submit: Option<Send<String, Action>>,
    pub note: Note,
}
impl<Action> Combo<Action> {
    /// Whether the user can change anything in it.
    pub fn live(&self) -> bool {
        self.enabled
            && (self.on_change.is_some() || self.on_text.is_some() || self.on_submit.is_some())
    }
}
