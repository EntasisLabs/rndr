//! Searching and finding: `SearchField`, `FindBar` and `MultiSelect`.

use std::rc::Rc;

use super::{Element, IntoText, Note, Send};
use crate::tree::{IntoKey, IntoView, Key, View};

/// A field to search with: a magnifier before the text and a button after
/// it that clears it, shown while there is something to clear.
///
/// `value` works as a [`TextField`](crate::TextField)'s does: while it
/// matches the field, typing is left alone; when it differs, the field
/// takes it. Clearing with the button sends `on_change` with empty text,
/// as deleting it all would.
///
/// Its path names the field, which takes typing; `{path}/clear` names the
/// clear button.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Query(String) }
///
/// #[view]
/// fn search(query: &str) -> View<Act> {
///     SearchField("Search people", value = query, placeholder = "Name or team", on_change = Query)
/// }
/// assert!(matches!(search("").input("", "ada"), Some(Act::Query(q)) if q == "ada"));
/// ```
#[derive(Clone)]
pub struct SearchField<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_submit: Option<Send<String, Action>>,
}
impl<Action> SearchField<Action> {
    /// An empty search field. The label is the field's accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            placeholder: String::new(),
            enabled: true,
            on_change: None,
            on_submit: None,
        }
    }
    /// The query the app has accepted. While it matches the field, the
    /// field is left alone; when it differs, the field takes it and the
    /// caret goes to the end. Without a value the app never writes it.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// Shown while the field is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// A disabled field can't be focused, typed in or cleared.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the new query after each edit, and with empty text when
    /// the clear button empties it.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent with the query on Enter.
    pub fn on_submit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_submit = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for SearchField<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::SearchField(self))
    }
}

/// A bar to find text in what the app shows: a search field, where the
/// current match is among them, and buttons to the previous and next match
/// and to close the bar.
///
/// The app finds the matches: `on_change` hears the query, and the app
/// answers with how many `matches` there are and which is `current`,
/// counted from 0. Enter in the field sends `on_next`, and Escape sends
/// `on_close`. Previous and next are disabled while nothing matches.
///
/// Its path names the field, which takes typing; `{path}/clear`,
/// `{path}/previous`, `{path}/next` and `{path}/close` name its buttons.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Find(String), Next, Previous, Close }
///
/// #[view]
/// fn find(query: &str, matches: usize, current: Option<usize>) -> View<Act> {
///     FindBar(
///         "Find in note",
///         query = query,
///         matches = matches,
///         current = current,
///         on_change = Find,
///         on_next = Next,
///         on_previous = Previous,
///         on_close = Close,
///     )
/// }
/// assert!(matches!(find("fox", 3, Some(0)).press("next"), Some(Act::Next)));
/// assert!(find("fox", 0, None).press("next").is_none());
/// ```
#[derive(Clone)]
pub struct FindBar<Action> {
    pub(crate) label: String,
    pub(crate) query: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) matches: usize,
    pub(crate) current: Option<usize>,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_next: Option<Action>,
    pub(crate) on_previous: Option<Action>,
    pub(crate) on_close: Option<Action>,
}
impl<Action> FindBar<Action> {
    /// A find bar with nothing found. The label is the field's accessible
    /// name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            query: None,
            placeholder: String::new(),
            matches: 0,
            current: None,
            on_change: None,
            on_next: None,
            on_previous: None,
            on_close: None,
        }
    }
    /// The query the app has accepted; see [`SearchField::value`].
    pub fn query(mut self, query: impl IntoText) -> Self {
        self.query = Some(query.into_text());
        self
    }
    /// Shown while the field is empty; "Find" without one.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// How many matches the query has.
    pub fn matches(mut self, matches: usize) -> Self {
        self.matches = matches;
        self
    }
    /// Which match is the current one, counted from 0, if any. One past
    /// the matches shows as none.
    pub fn current(mut self, current: impl Into<Option<usize>>) -> Self {
        self.current = current.into();
        self
    }
    /// Sent with the new query after each edit.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent by the next button and by Enter in the field.
    pub fn on_next(mut self, action: Action) -> Self {
        self.on_next = Some(action);
        self
    }
    /// Sent by the previous button.
    pub fn on_previous(mut self, action: Action) -> Self {
        self.on_previous = Some(action);
        self
    }
    /// Sent by the close button and by Escape in the field.
    pub fn on_close(mut self, action: Action) -> Self {
        self.on_close = Some(action);
        self
    }
}
impl<Action> FindBar<Action> {
    /// The current match, when it is one of them.
    pub(crate) fn at(&self) -> Option<usize> {
        self.current.filter(|&i| i < self.matches)
    }
    /// What the bar says about the matches: "2 of 5", "5 matches", "No
    /// matches", or nothing before a query.
    pub(crate) fn status(&self) -> String {
        let query = self.query.as_deref().unwrap_or_default();
        match (self.matches, self.at()) {
            (0, _) if query.is_empty() => String::new(),
            (0, _) => "No matches".into(),
            (n, Some(i)) => format!("{} of {n}", i + 1),
            (1, None) => "1 match".into(),
            (n, None) => format!("{n} matches"),
        }
    }
}
impl<Action> IntoView<Action> for FindBar<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::FindBar(self))
    }
}

/// A pop-up list to pick any number of `options`: each click checks or
/// unchecks one and the list stays open. The button shows what is picked.
/// The app gets back the whole new set, in the options' order.
///
/// Options are keyed by their value, as rows are, so one that moves or
/// is filtered out keeps its place in the set.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Tags(Vec<&'static str>) }
///
/// #[view]
/// fn tags(now: &[&'static str]) -> View<Act> {
///     MultiSelect(
///         "Tags",
///         options = [("red", "Red"), ("green", "Green"), ("blue", "Blue")],
///         selected = now.iter().copied(),
///         on_change = Tags,
///     )
/// }
/// assert!(matches!(tags(&["red"]).choose("", "Blue"), Some(Act::Tags(t)) if t == ["red", "blue"]));
/// assert!(matches!(tags(&["red"]).choose("", "Red"), Some(Act::Tags(t)) if t.is_empty()));
/// ```
#[derive(Clone)]
pub struct MultiSelect<Action, T> {
    label: String,
    options: Vec<(T, String)>,
    selected: Vec<T>,
    enabled: bool,
    on_change: Option<Send<Vec<T>, Action>>,
    note: Note,
}
impl<Action, T> MultiSelect<Action, T> {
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
    /// A `MultiSelect` with nothing to pick yet.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            options: Vec::new(),
            selected: Vec::new(),
            enabled: true,
            on_change: None,
            note: Note::default(),
        }
    }
    /// What can be picked: each value with its label, in order. A value is
    /// the option's key, so each must be different.
    pub fn options<L: IntoText>(mut self, options: impl IntoIterator<Item = (T, L)>) -> Self {
        self.options = options
            .into_iter()
            .map(|(value, label)| (value, label.into_text()))
            .collect();
        self
    }
    /// The values the app has accepted. Ones not among the options are
    /// left out.
    pub fn selected(mut self, values: impl IntoIterator<Item = T>) -> Self {
        self.selected = values.into_iter().collect();
        self
    }
    /// A disabled list can't be focused, opened or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with every value picked after the user checks or unchecks one.
    pub fn on_change(mut self, send: impl Fn(Vec<T>) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action: 'static, T: IntoKey + Clone + 'static> IntoView<Action> for MultiSelect<Action, T> {
    fn into_view(self) -> View<Action> {
        let picked: Vec<Key> = self.selected.into_iter().map(IntoKey::into_key).collect();
        let mut keys = Vec::new();
        let mut labels = Vec::new();
        let mut values = Vec::new();
        for (value, label) in self.options {
            keys.push(value.clone().into_key());
            labels.push(label);
            values.push(value);
        }
        let selected = keys.iter().map(|key| picked.contains(key)).collect();
        let order = keys.clone();
        let on_change = self
            .on_change
            .map(|send| -> Send<Vec<Key>, Option<Action>> {
                Rc::new(move |set: Vec<Key>| {
                    // Known keys only, in the options' order.
                    let chosen = order
                        .iter()
                        .zip(&values)
                        .filter(|(key, _)| set.contains(key))
                        .map(|(_, value)| value.clone())
                        .collect();
                    Some(send(chosen))
                })
            });
        View::new(Element::MultiSelect(Multi {
            label: self.label,
            keys,
            labels,
            selected,
            enabled: self.enabled,
            on_change,
            note: self.note,
        }))
    }
}

/// A [`MultiSelect`] once its values are put away: options by key.
#[derive(Clone)]
pub(crate) struct Multi<Action> {
    pub label: String,
    pub keys: Vec<Key>,
    pub labels: Vec<String>,
    /// Whether each option is picked, by place.
    pub selected: Vec<bool>,
    pub enabled: bool,
    pub on_change: Option<Send<Vec<Key>, Option<Action>>>,
    pub note: Note,
}
impl<Action> Multi<Action> {
    /// Whether the user can change it.
    pub fn live(&self) -> bool {
        self.enabled && self.on_change.is_some()
    }
    /// What toggling the option labelled `label` sends.
    pub fn toggle(&self, label: &str) -> Option<Action> {
        let at = self.labels.iter().position(|l| l == label)?;
        let set = (0..self.keys.len())
            .filter(|&i| self.selected[i] != (i == at))
            .map(|i| self.keys[i].clone())
            .collect();
        self.on_change.as_ref().filter(|_| self.enabled)?(set)
    }
}
