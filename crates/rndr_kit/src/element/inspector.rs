//! `Inspector`: an object's properties in groups, each edited as a draft
//! the user commits or cancels.

use std::rc::Rc;

use rndr_ui::data::PropertyValue;

use super::{Element, IntoText, Send};
use crate::tree::{Content, IntoKey, IntoView, Key, Rows, Slot, View};

/// An object's properties, in groups, for the user to change one at a time.
/// Each property is edited as a draft: Enter or its Commit button sends the
/// new value to its `on_commit`, and Escape, its Cancel button or leaving
/// it puts back the value the view gave. Nothing changes until the view
/// gives the new value back.
///
/// It holds `Group`s of properties, and properties outside any group, which
/// go in one named after the inspector. Changing `object` says the
/// properties are another object's: drafts left on the old one are dropped.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Title(String), Width(f64), Visible(bool), Align(u8) }
///
/// struct Shape { id: u32, title: String, width: f64, visible: bool, align: u8 }
///
/// #[view]
/// fn inspect(shape: &Shape) -> View<Act> {
///     Inspector {
///         label: "Shape",
///         object: shape.id,
///         general: Group {
///             label: "General",
///             title: TextProperty("Title", value = &shape.title, max = 48, on_commit = Title),
///             visible: BoolProperty("Visible", checked = shape.visible, on_commit = Visible),
///         },
///         layout: Group {
///             label: "Layout",
///             width: NumberProperty("Width", value = shape.width, min = 0, max = 2000, on_commit = Width),
///             align: ChoiceProperty(
///                 "Align",
///                 options = [(0, "Start"), (1, "Center"), (2, "End")],
///                 selected = shape.align,
///                 on_commit = Align,
///             ),
///         },
///     }
/// }
/// # let _ = inspect(&Shape { id: 1, title: "Box".into(), width: 40.0, visible: true, align: 0 });
/// ```
#[derive(Clone)]
pub struct Inspector<Action> {
    pub(crate) label: String,
    pub(crate) object: Option<Key>,
    pub(crate) empty: String,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Inspector<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Inspector<Action> {
    /// No properties, named "Properties".
    pub fn new() -> Self {
        Self {
            label: "Properties".into(),
            object: None,
            empty: "Nothing selected".into(),
            slots: Vec::new(),
        }
    }
    /// Its accessible name.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// Which object the properties are of.
    pub fn object(mut self, key: impl IntoKey) -> Self {
        self.object = Some(key.into_key());
        self
    }
    /// What it says with no properties.
    pub fn empty(mut self, text: impl IntoText) -> Self {
        self.empty = text.into_text();
        self
    }
    /// Add a group, or a property, under `name`.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Add one when it is `Some`.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Add keyed groups or properties, one per row.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Inspector<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Inspector(self))
    }
}

/// Properties under a heading, in an `Inspector`.
#[derive(Clone)]
pub struct Group<Action> {
    pub(crate) label: String,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Group<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Group<Action> {
    /// No properties yet. Give it a label.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            slots: Vec::new(),
        }
    }
    /// Its heading.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// Add a property under `name`.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Add one when it is `Some`.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Add keyed properties, one per row.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Group<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Group(self))
    }
}

/// How a property is edited.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PropKind {
    Text { max: usize },
    Number { min: f64, max: f64 },
    Bool,
    Choice(Vec<String>),
}

/// One property of any kind, as the inspector mounts it.
#[derive(Clone)]
pub(crate) struct Prop<Action> {
    pub(crate) label: String,
    pub(crate) description: String,
    pub(crate) error: Option<String>,
    pub(crate) readonly: bool,
    pub(crate) enabled: bool,
    pub(crate) kind: PropKind,
    pub(crate) value: PropertyValue,
    pub(crate) on_commit: Option<Send<PropertyValue, Option<Action>>>,
}
impl<Action> Prop<Action> {
    fn new(label: impl IntoText, kind: PropKind, value: PropertyValue) -> Self {
        Self {
            label: label.into_text(),
            description: String::new(),
            error: None,
            readonly: false,
            enabled: true,
            kind,
            value,
            on_commit: None,
        }
    }
}

/// What every property has.
macro_rules! prop_builders {
    () => {
        /// Said under it, quietly.
        pub fn description(mut self, text: impl IntoText) -> Self {
            self.prop.description = text.into_text();
            self
        }
        /// What is wrong with the value the view gave, shown under it; it
        /// can't be committed until this is `None` again.
        pub fn error<E: IntoText>(mut self, error: Option<E>) -> Self {
            self.prop.error = error.map(IntoText::into_text).filter(|e| !e.is_empty());
            self
        }
        /// It can be read and copied but not changed.
        pub fn readonly(mut self, readonly: bool) -> Self {
            self.prop.readonly = readonly;
            self
        }
        /// A disabled property can't be focused or changed.
        pub fn enabled(mut self, enabled: bool) -> Self {
            self.prop.enabled = enabled;
            self
        }
    };
}

/// Text, up to `max` characters (1024 unless set).
#[derive(Clone)]
pub struct TextProperty<Action> {
    prop: Prop<Action>,
}
impl<Action: 'static> TextProperty<Action> {
    /// Empty. The label names it.
    pub fn new(label: impl IntoText) -> Self {
        let kind = PropKind::Text { max: 1024 };
        let prop = Prop::new(label, kind, PropertyValue::Text(String::new()));
        Self { prop }
    }
    prop_builders!();
    /// The committed text.
    pub fn value(mut self, text: impl IntoText) -> Self {
        self.prop.value = PropertyValue::Text(text.into_text());
        self
    }
    /// The most characters it takes.
    pub fn max(mut self, chars: f32) -> Self {
        self.prop.kind = PropKind::Text {
            max: chars.max(1.0) as usize,
        };
        self
    }
    /// Sent with the text the user commits.
    pub fn on_commit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.prop.on_commit = Some(Rc::new(move |value| match value {
            PropertyValue::Text(text) => Some(send(text)),
            _ => None,
        }));
        self
    }
}

/// A number between `min` and `max`, typed in.
#[derive(Clone)]
pub struct NumberProperty<Action> {
    prop: Prop<Action>,
}
impl<Action: 'static> NumberProperty<Action> {
    /// Zero, from -1,000,000 to 1,000,000. The label names it.
    pub fn new(label: impl IntoText) -> Self {
        let kind = PropKind::Number {
            min: -1_000_000.0,
            max: 1_000_000.0,
        };
        let prop = Prop::new(label, kind, PropertyValue::Number(0.0));
        Self { prop }
    }
    prop_builders!();
    /// The committed number.
    pub fn value(mut self, number: f64) -> Self {
        self.prop.value = PropertyValue::Number(number);
        self
    }
    /// The least it can be.
    pub fn min(mut self, min: impl Into<f64>) -> Self {
        if let PropKind::Number { min: at, .. } = &mut self.prop.kind {
            *at = min.into();
        }
        self
    }
    /// The most it can be.
    pub fn max(mut self, max: impl Into<f64>) -> Self {
        if let PropKind::Number { max: at, .. } = &mut self.prop.kind {
            *at = max.into();
        }
        self
    }
    /// Sent with the number the user commits.
    pub fn on_commit(mut self, send: impl Fn(f64) -> Action + 'static) -> Self {
        self.prop.on_commit = Some(Rc::new(move |value| match value {
            PropertyValue::Number(n) => Some(send(n)),
            _ => None,
        }));
        self
    }
}

/// On or off, as a checkbox.
#[derive(Clone)]
pub struct BoolProperty<Action> {
    prop: Prop<Action>,
}
impl<Action: 'static> BoolProperty<Action> {
    /// Off. The label names it.
    pub fn new(label: impl IntoText) -> Self {
        let prop = Prop::new(label, PropKind::Bool, PropertyValue::Boolean(false));
        Self { prop }
    }
    prop_builders!();
    /// Whether it is on.
    pub fn checked(mut self, on: bool) -> Self {
        self.prop.value = PropertyValue::Boolean(on);
        self
    }
    /// Sent with the state the user commits.
    pub fn on_commit(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.prop.on_commit = Some(Rc::new(move |value| match value {
            PropertyValue::Boolean(on) => Some(send(on)),
            _ => None,
        }));
        self
    }
}

/// One of `options`, from a pop-up list. The app gets back its own value.
#[derive(Clone)]
pub struct ChoiceProperty<Action, T> {
    prop: Prop<Action>,
    options: Vec<(T, String)>,
    selected: Option<T>,
    on_commit: Option<Send<T, Action>>,
}
impl<Action: 'static, T> ChoiceProperty<Action, T> {
    /// Nothing to pick yet. The label names it.
    pub fn new(label: impl IntoText) -> Self {
        let prop = Prop::new(
            label,
            PropKind::Choice(Vec::new()),
            PropertyValue::Choice(0),
        );
        Self {
            prop,
            options: Vec::new(),
            selected: None,
            on_commit: None,
        }
    }
    prop_builders!();
    /// What can be picked: each value with its label, in order.
    pub fn options<L: IntoText>(mut self, options: impl IntoIterator<Item = (T, L)>) -> Self {
        let options = options.into_iter();
        self.options = options.map(|(v, label)| (v, label.into_text())).collect();
        self
    }
    /// The committed value.
    pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
        self.selected = value.into();
        self
    }
    /// Sent with the value the user commits.
    pub fn on_commit(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_commit = Some(Rc::new(send));
        self
    }
}

impl<Action> IntoView<Action> for TextProperty<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Property(self.prop))
    }
}
impl<Action> IntoView<Action> for NumberProperty<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Property(self.prop))
    }
}
impl<Action> IntoView<Action> for BoolProperty<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Property(self.prop))
    }
}
impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action>
    for ChoiceProperty<Action, T>
{
    fn into_view(self) -> View<Action> {
        let mut prop = self.prop;
        // Choices are told apart by place, from 1.
        let at = self
            .selected
            .and_then(|now| self.options.iter().position(|(v, _)| *v == now));
        let (values, labels): (Vec<T>, Vec<String>) = self.options.into_iter().unzip();
        prop.kind = PropKind::Choice(labels);
        prop.value = PropertyValue::Choice(at.map_or(0, |i| i as u64 + 1));
        prop.on_commit = self
            .on_commit
            .map(|send| -> Send<PropertyValue, Option<Action>> {
                Rc::new(move |value| match value {
                    PropertyValue::Choice(id) => values
                        .get((id as usize).wrapping_sub(1))
                        .cloned()
                        .map(&*send),
                    _ => None,
                })
            });
        View::new(Element::Property(prop))
    }
}
