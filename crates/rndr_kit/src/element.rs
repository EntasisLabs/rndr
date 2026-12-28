//! Built-in elements. `#[view]` writes `Name(a, b = c)` as `Name::new(a).b(c)`.
//!
//! The macro keeps a table of these props so a typo gets a direct answer.
//! `tests/view.rs` uses every one, which fails if the two drift apart.

use std::borrow::Cow;
use std::rc::Rc;

use rndr_core::{Icon, Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::Typography;

use crate::style::{IntoStyle, Style};
use crate::tree::{Content, FromKey, IntoKey, IntoView, Key, Rows, Slot, View};

mod accordion;
pub(crate) mod calendar;
mod canvas;
mod code;
mod combo;
mod composer;
mod conversation;
mod display;
mod drop_zone;
mod feedback;
mod flip;
mod inspector;
mod month;
mod pickers;
mod range;
mod search;
mod settings;
mod sidebar;
mod split;
mod surfaces;
mod tree_view;
mod workspace;
mod zoom;

pub use accordion::{Accordion, AccordionSection};
pub use calendar::{CalendarEvent, CalendarSlot, CalendarSpan, EventMove, HourGrid, MonthView};
pub(crate) use canvas::Draw;
pub use canvas::{Canvas, PointerEvent, PointerKind};
pub use code::{CodeEditor, Diff};
pub(crate) use combo::Combo;
pub use combo::ComboBox;
pub use composer::Composer;
pub use conversation::{Avatar, Avatars, Conversation, Message};
pub use display::{Badge, HoverCard, Keybind};
pub use drop_zone::DropZone;
pub use feedback::{ProgressRing, RollingNumber, Skeleton};
pub(crate) use flip::steps as flap_steps;
pub use flip::{FlipAxis, FlipCard, PageTransition, SplitFlap};
pub use inspector::{BoolProperty, ChoiceProperty, Group, Inspector, NumberProperty, TextProperty};
pub(crate) use inspector::{Prop, PropKind};
pub use month::MonthPicker;
pub(crate) use pickers::Colors;
pub use pickers::{ColorPicker, ColorWell, DatePicker};
pub use range::Range;
pub(crate) use search::Multi;
pub use search::{FindBar, MultiSelect, SearchField};
pub use settings::{IntoKeys, NavigationRow, SettingsRow, SettingsSection, ShortcutRecorder};
pub(crate) use sidebar::{for_each_item, only_items, SidebarNode};
pub use sidebar::{Sidebar, SidebarItem, SidebarSection};
pub use split::Split;
pub use surfaces::{Callout, Card, IconButton, Sheet, Toolbar};
pub(crate) use tree_view::{for_each_node, only_nodes, Node as TreeNodeRef, TreeNode};
pub use tree_view::{Tree, TreeBranch, TreeItem};
pub use workspace::{Document, Workspace};
pub(crate) use zoom::pixel_size;
pub use zoom::ImageZoom;

#[derive(Clone)]
pub(crate) enum Element<Action> {
    Column(Stack<Action>),
    Row(Stack<Action>),
    Text(Text),
    Button(Button<Action>),
    TextField(TextField<Action>),
    SearchField(SearchField<Action>),
    FindBar(FindBar<Action>),
    MultiSelect(Multi<Action>),
    Checkbox(Checkbox<Action>),
    Scroll(Stack<Action>),
    Switch(Switch<Action>),
    Slider(Slider<Action>),
    Range(Range<Action>),
    Canvas(Canvas<Action>),
    MonthPicker(MonthPicker<Action>),
    Select(Choice<Action>),
    ComboBox(Combo<Action>),
    Divider,
    Spacer(Option<f32>),
    Image(Image),
    Badge(Badge),
    Keybind(Keybind),
    HoverCard(HoverCard<Action>),
    List(List<Action>),
    Progress(Progress),
    Spinner(Spinner),
    ProgressRing(ProgressRing),
    Skeleton(Skeleton),
    RollingNumber(RollingNumber),
    FlipCard(FlipCard<Action>),
    SplitFlap(SplitFlap),
    TextArea(TextArea<Action>),
    Tabs(TabsNode<Action>),
    Tab(TabBody<Action>),
    Accordion(Accordion<Action>),
    AccordionSection(AccordionSection<Action>),
    Composer(Composer<Action>),
    Dialog(Dialog<Action>),
    Card(Card<Action>),
    Callout(Callout<Action>),
    Sheet(Sheet<Action>),
    Toolbar(Toolbar<Action>),
    IconButton(IconButton<Action>),
    Toast(Toast<Action>),
    Pages(Pages<Action>),
    Form(Form<Action>),
    Table(Table<Action>),
    TableColumn(TableColumn),
    Page(PageBody<Action>),
    Menu(Menu<Action>),
    ContextMenu(ContextMenu<Action>),
    Shortcut(Shortcut<Action>),
    SettingsSection(SettingsSection<Action>),
    SettingsRow(SettingsRow<Action>),
    NavigationRow(NavigationRow<Action>),
    ShortcutRecorder(ShortcutRecorder<Action>),
    MenuItem(MenuItem<Action>),
    Sidebar(SidebarNode<Action>),
    SidebarSection(SidebarSection<Action>),
    SidebarItem(SidebarItem),
    Tree(TreeNode<Action>),
    TreeBranch(TreeBranch<Action>),
    TreeItem(TreeItem),
    Split(Split<Action>),
    MenuBar(MenuBar<Action>),
    Palette(Palette<Action>),
    DropZone(DropZone<Action>),
    Workspace(Workspace<Action>),
    Document(Document<Action>),
    CodeEditor(CodeEditor<Action>),
    Diff(Diff),
    DatePicker(DatePicker<Action>),
    MonthView(MonthView<Action>),
    HourGrid(HourGrid<Action>),
    CalendarEvent(CalendarEvent),
    ColorPicker(ColorPicker<Action>),
    ColorWell(ColorWell<Action>),
    Inspector(Inspector<Action>),
    Group(Group<Action>),
    Property(Prop<Action>),
    Avatar(Avatar),
    Avatars(Avatars<Action>),
    Conversation(Conversation<Action>),
    Message(Message),
    ImageZoom(ImageZoom<Action>),
}

impl<Action> Element<Action> {
    pub fn slots(&self) -> Option<&[Slot<Action>]> {
        match self {
            Self::Column(s) | Self::Row(s) | Self::Scroll(s) => Some(&s.slots),
            Self::HoverCard(h) => Some(&h.slots),
            Self::List(l) => Some(&l.slots),
            Self::Tabs(t) => Some(&t.slots),
            Self::Tab(t) => Some(&t.stack.slots),
            Self::Accordion(a) => Some(&a.slots),
            Self::FlipCard(c) => Some(&c.slots),
            Self::AccordionSection(s) => Some(&s.stack.slots),
            Self::Dialog(d) => Some(&d.stack.slots),
            Self::Card(c) => Some(&c.stack.slots),
            Self::Callout(c) => Some(&c.stack.slots),
            Self::Sheet(s) => Some(&s.stack.slots),
            Self::Toolbar(t) => Some(&t.stack.slots),
            Self::Menu(m) => Some(&m.slots),
            Self::ContextMenu(m) => Some(&m.slots),
            Self::SettingsSection(s) => Some(&s.stack.slots),
            Self::SettingsRow(r) => Some(&r.stack.slots),
            Self::Pages(p) => Some(&p.slots),
            Self::Form(f) => Some(&f.stack.slots),
            Self::DropZone(z) => Some(&z.stack.slots),
            Self::Workspace(w) => Some(&w.slots),
            Self::MonthView(m) => Some(&m.dates.slots),
            Self::HourGrid(h) => Some(&h.dates.slots),
            Self::Inspector(i) => Some(&i.slots),
            Self::Group(g) => Some(&g.slots),
            Self::Avatars(a) => Some(&a.slots),
            Self::Conversation(c) => Some(&c.slots),
            Self::Document(d) => Some(&d.stack.slots),
            Self::Table(t) => Some(&t.slots),
            Self::Page(p) => Some(&p.stack.slots),
            Self::Sidebar(s) => Some(&s.slots),
            Self::SidebarSection(s) => Some(&s.slots),
            Self::Tree(t) => Some(&t.slots),
            Self::TreeBranch(b) => Some(&b.slots),
            Self::Split(s) => Some(&s.slots),
            Self::MenuBar(b) => Some(&b.slots),
            Self::Palette(p) => Some(&p.slots),
            _ => None,
        }
    }
}

/// Text for a label: `&str`, `String`, or a string with `{expressions}` in it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not text",
    label = "expected text",
    note = "put the value in a string, like `Text(\"{{self.count}}\")`"
)]
pub trait IntoText {
    /// The text.
    fn into_text(self) -> String;
}
macro_rules! text {
    ($($t:ty),*) => {$(
        impl IntoText for $t {
            fn into_text(self) -> String {
                self.into()
            }
        }
    )*};
}
text!(&str, &String, String, Cow<'_, str>);

#[derive(Clone)]
pub(crate) struct Stack<Action> {
    pub gap: f32,
    pub padding: f32,
    pub align: Items,
    pub justify: Justify,
    pub width: Size,
    pub height: Size,
    pub instant: bool,
    pub style: Style,
    pub slots: Vec<Slot<Action>>,
}

macro_rules! containers {
    ($($(#[$doc:meta])* $name:ident = $height:expr),*) => {$(
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name<Action>(Stack<Action>);

        impl<Action> Default for $name<Action> {
            fn default() -> Self {
                Self::new()
            }
        }
        impl<Action> $name<Action> {
            #[doc = concat!("Fills the width. Its height: `", stringify!($height), "`.")]
            pub fn new() -> Self {
                Self(Stack {
                    gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                    padding: 0.0, // design-lint: No spacing until the app sets a prop.
                    align: Items::default(),
                    justify: Justify::default(),
                    width: Size::Fill,
                    height: $height,
                    instant: false,
                    style: Style::new(),
                    slots: Vec::new(),
                })
            }
            /// Space between children, in points.
            pub fn gap(mut self, points: f32) -> Self {
                self.0.gap = points;
                self
            }
            /// Space inside the edges, in points.
            pub fn padding(mut self, points: f32) -> Self {
                self.0.padding = points;
                self
            }
            /// Where children sit across the stack.
            pub fn align(mut self, items: Items) -> Self {
                self.0.align = items;
                self
            }
            /// Show and remove what is inside at once. Otherwise it fades, and
            /// keeps its place until it is gone. Use this for a panel that
            /// swaps its contents.
            pub fn instant(mut self, instant: bool) -> Self {
                self.0.instant = instant;
                self
            }
            /// How leftover space is shared along the stack.
            pub fn justify(mut self, justify: Justify) -> Self {
                self.0.justify = justify;
                self
            }
            /// `Fill`, `Hug`, or points.
            pub fn width(mut self, size: Size) -> Self {
                self.0.width = size;
                self
            }
            /// `Fill`, `Hug`, or points.
            pub fn height(mut self, size: Size) -> Self {
                self.0.height = size;
                self
            }
            /// Appearance overrides.
            pub fn style(mut self, style: impl IntoStyle) -> Self {
                self.0.style = style.into_style();
                self
            }
            /// Append a child under a name that is unique in this container.
            pub fn child(self, name: &'static str, view: impl IntoView<Action>) -> Self {
                self.slot(name, Content::One(Box::new(view.into_view())))
            }
            /// Append a child when there is one.
            pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
                match view {
                    Some(view) => self.child(name, view),
                    None => self,
                }
            }
            /// Append keyed rows.
            pub fn rows(self, name: &'static str, rows: Rows<Action>) -> Self {
                self.slot(name, Content::Rows(rows))
            }
            fn slot(mut self, name: &'static str, content: Content<Action>) -> Self {
                self.0.slots.push(Slot { name, content });
                self
            }
        }
        impl<Action> IntoView<Action> for $name<Action> {
            fn into_view(self) -> View<Action> {
                View::new(Element::$name(self.0))
            }
        }
    )*};
}
containers!(
    /// Children from top to bottom.
    Column = Size::Hug,
    /// Children side by side.
    Row = Size::Hug,
    /// Children from top to bottom, moved by the wheel or a drag when they
    /// don't fit. It fills the height it is given, so put it where the
    /// height is bounded, such as the last child of a window-sized column.
    Scroll = Size::Fill
);

/// A run of text.
#[derive(Clone)]
pub struct Text {
    pub(crate) content: String,
    pub(crate) role: Option<Typography>,
    pub(crate) style: Style,
}
impl Text {
    /// Text in the default role.
    pub fn new(content: impl IntoText) -> Self {
        Self {
            content: content.into_text(),
            role: None,
            style: Style::new(),
        }
    }
    /// What the text is for. The theme decides how that looks.
    pub fn role(mut self, role: Typography) -> Self {
        self.role = Some(role);
        self
    }
    /// Appearance overrides.
    pub fn style(mut self, style: impl IntoStyle) -> Self {
        self.style = style.into_style();
        self
    }
}
impl<Action> IntoView<Action> for Text {
    fn into_view(self) -> View<Action> {
        View::new(Element::Text(self))
    }
}

/// A button.
#[derive(Clone)]
pub struct Button<Action> {
    pub(crate) label: String,
    pub(crate) icon: Option<Icon>,
    pub(crate) variant: ButtonVariant,
    pub(crate) enabled: bool,
    pub(crate) on_press: Option<Action>,
    pub(crate) tooltip: Option<String>,
    pub(crate) keys: Option<String>,
}
impl<Action> Button<Action> {
    /// An enabled secondary button.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            icon: None,
            variant: ButtonVariant::Secondary,
            enabled: true,
            on_press: None,
            tooltip: None,
            keys: None,
        }
    }
    /// A picture before the label. For a picture alone there is
    /// [`IconButton`].
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Keys that press it from anywhere in the window, such as `"Mod+S"`.
    /// `Mod` is Cmd on macOS and Ctrl elsewhere; see [`Shortcut`]. A button
    /// in a [`List`] row can't have keys, since every row would want them.
    pub fn keys(mut self, keys: impl IntoText) -> Self {
        self.keys = Some(keys.into_text());
        self
    }
    /// Shown beside it while the pointer rests on it or it has keyboard
    /// focus, and read after its name. Empty text shows nothing.
    pub fn tooltip(mut self, text: impl IntoText) -> Self {
        self.tooltip = Some(text.into_text()).filter(|t| !t.trim().is_empty());
        self
    }
    /// Visual emphasis.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
    /// A disabled button can't be focused or pressed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent on click, Enter or Space.
    pub fn on_press(mut self, action: Action) -> Self {
        self.on_press = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for Button<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Button(self))
    }
}

/// Turns what a widget reports into an action.
pub(crate) type Send<T, Action> = Rc<dyn Fn(T) -> Action>;

/// A single line of editable text.
#[derive(Clone)]
pub struct TextField<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) width: Size,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_submit: Option<Send<String, Action>>,
    pub(crate) error: Option<String>,
    pub(crate) help: String,
}
impl<Action> TextField<Action> {
    /// An empty field. The label is its accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            placeholder: String::new(),
            width: Size::Fill,
            on_change: None,
            on_submit: None,
            error: None,
            help: String::new(),
        }
    }
    /// `Fill`, or points. A filling field stays at least 120 points wide.
    pub fn width(mut self, width: Size) -> Self {
        self.width = width;
        self
    }
    /// What is wrong with the value, shown under it in the danger colour,
    /// read with it by assistive tech and marking it invalid. `None`, or
    /// empty text, when nothing is.
    pub fn error<T: IntoText>(mut self, error: Option<T>) -> Self {
        self.error = error.map(IntoText::into_text).filter(|e| !e.is_empty());
        self
    }
    /// A hint under it, shown and read while there is no error.
    pub fn help(mut self, text: impl IntoText) -> Self {
        self.help = text.into_text();
        self
    }
    /// The text the app has accepted. While it matches what is in the field,
    /// the field is left alone, so typing, the caret and IME composition are
    /// undisturbed. When it differs the field is replaced and the caret goes
    /// to the end. Without a value the app never writes the field.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// Shown while the field is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// Sent with the new text after each edit.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent with the text on Enter. In a [`Form`], Enter sends the form's
    /// `on_submit` instead unless the field has its own.
    pub fn on_submit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_submit = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for TextField<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::TextField(self))
    }
}

/// What is wrong with a control's value, or else a hint, shown under it.
#[derive(Clone, Default)]
pub(crate) struct Note {
    pub error: Option<String>,
    pub help: String,
}
impl Note {
    /// What assistive tech reads with the control: the error, or else the help.
    pub fn said(&self) -> String {
        self.error.clone().unwrap_or_else(|| self.help.clone())
    }
}

/// `error` and `help` for a builder with a `note`.
macro_rules! note_methods {
    () => {
        /// What is wrong with the value, shown under it in the danger
        /// colour, read with it by assistive tech and marking it invalid.
        /// `None`, or empty text, when nothing is.
        pub fn error<E: IntoText>(mut self, error: Option<E>) -> Self {
            self.note.error = error.map(IntoText::into_text).filter(|e| !e.is_empty());
            self
        }
        /// A hint under it, shown and read while there is no error.
        pub fn help(mut self, text: impl IntoText) -> Self {
            self.note.help = text.into_text();
            self
        }
    };
}

/// A labelled check box.
#[derive(Clone)]
pub struct Checkbox<Action> {
    pub(crate) label: String,
    pub(crate) checked: bool,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<bool, Action>>,
    pub(crate) note: Note,
}
impl<Action> Checkbox<Action> {
    /// An unchecked box.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            checked: false,
            enabled: true,
            on_change: None,
            note: Note::default(),
        }
    }
    /// The state the app has accepted.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    /// A disabled box can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the state the user asked for.
    pub fn on_change(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    note_methods!();
}
impl<Action> IntoView<Action> for Checkbox<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Checkbox(self))
    }
}

/// A labelled on/off switch. The label sits before it, and is also its
/// accessible name.
#[derive(Clone)]
pub struct Switch<Action> {
    pub(crate) label: String,
    pub(crate) checked: bool,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<bool, Action>>,
    pub(crate) note: Note,
}
impl<Action> Switch<Action> {
    /// A switch that is off.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            checked: false,
            enabled: true,
            on_change: None,
            note: Note::default(),
        }
    }
    /// The state the app has accepted: `true` is on.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    /// A disabled switch can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the state the user asked for.
    pub fn on_change(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    note_methods!();
}
impl<Action> IntoView<Action> for Switch<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Switch(self))
    }
}

/// A labelled slider over a range of numbers.
#[derive(Clone)]
pub struct Slider<Action> {
    pub(crate) label: String,
    pub(crate) value: f64,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) step: f64,
    pub(crate) enabled: bool,
    pub(crate) show_label: bool,
    pub(crate) on_change: Option<Send<f64, Action>>,
    pub(crate) on_release: Option<Action>,
    /// Shown as a [`NumberField`].
    pub(crate) stepper: bool,
    pub(crate) note: Note,
}
impl<Action> Slider<Action> {
    /// A slider from 0 to 100 in steps of 1, at 0.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: 0.0,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            enabled: true,
            show_label: true,
            on_change: None,
            on_release: None,
            stepper: false,
            note: Note::default(),
        }
    }
    /// The value the app has accepted. It shows clamped to the range and
    /// snapped to the step.
    pub fn value(mut self, value: impl Into<f64>) -> Self {
        self.value = value.into();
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
    /// How far an arrow key moves it. It must be above zero. Page Up and
    /// Page Down move ten steps.
    pub fn step(mut self, step: impl Into<f64>) -> Self {
        self.step = step.into();
        self
    }
    /// A disabled slider can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Whether the label is written over it. Without that it is still what a
    /// screen reader calls it. Hide it when the name is beside it already.
    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }
    /// Sent with the value the user asked for, already clamped and snapped,
    /// again and again in a drag.
    pub fn on_change(mut self, send: impl Fn(f64) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent when a drag that changed it ends, or right after a key did, such
    /// as to make the whole drag one step to undo.
    pub fn on_release(mut self, action: Action) -> Self {
        self.on_release = Some(action);
        self
    }
    note_methods!();
}
impl<Action> IntoView<Action> for Slider<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Slider(self))
    }
}

/// A number typed in, or stepped with its buttons and the arrow keys.
/// Builds like a [`Slider`]: `value`, `min`, `max`, `step`, `enabled` and
/// `on_change`, which gets the number clamped and snapped.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Copies(f64) }
///
/// #[view]
/// fn copies(n: u8) -> View<Act> {
///     NumberField("Copies", value = n, min = 1, max = 99, on_change = Copies)
/// }
/// assert!(matches!(copies(2).slide("", 120.0), Some(Act::Copies(n)) if n == 99.0));
/// ```
#[derive(Clone)]
pub struct NumberField<Action>(Slider<Action>);
impl<Action> NumberField<Action> {
    /// A field from 0 to 100 in steps of 1, at 0.
    pub fn new(label: impl IntoText) -> Self {
        Self(Slider {
            stepper: true,
            ..Slider::new(label)
        })
    }
    /// The number the app has accepted.
    pub fn value(self, value: impl Into<f64>) -> Self {
        Self(self.0.value(value))
    }
    /// The lowest number. It must be below `max`.
    pub fn min(self, min: impl Into<f64>) -> Self {
        Self(self.0.min(min))
    }
    /// The highest number. It must be above `min`.
    pub fn max(self, max: impl Into<f64>) -> Self {
        Self(self.0.max(max))
    }
    /// How far a step button or arrow key moves it. It must be above zero.
    pub fn step(self, step: impl Into<f64>) -> Self {
        Self(self.0.step(step))
    }
    /// A disabled field can't be focused or changed.
    pub fn enabled(self, enabled: bool) -> Self {
        Self(self.0.enabled(enabled))
    }
    /// Sent with the number the user asked for, clamped and snapped.
    pub fn on_change(self, send: impl Fn(f64) -> Action + 'static) -> Self {
        Self(self.0.on_change(send))
    }
    /// What is wrong with the number; see [`Slider::error`].
    pub fn error<T: IntoText>(self, error: Option<T>) -> Self {
        Self(self.0.error(error))
    }
    /// A hint under it; see [`Slider::help`].
    pub fn help(self, text: impl IntoText) -> Self {
        Self(self.0.help(text))
    }
}
impl<Action> IntoView<Action> for NumberField<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Slider(self.0))
    }
}

/// `value` as the slider would publish it, or `None` when its range is not valid.
pub(crate) fn snap<Action>(slider: &Slider<Action>, value: f64) -> Option<f64> {
    let valid = slider.min.is_finite()
        && slider.max.is_finite()
        && slider.min < slider.max
        && slider.step.is_finite()
        && slider.step > 0.0;
    let access = rndr_core::NumericAccess {
        value,
        min: slider.min,
        max: slider.max,
        step: slider.step,
        jump: slider.step * 10.0,
        horizontal: true,
    };
    valid.then(|| access.normalize(value)).flatten()
}

/// Builders for a single choice among values, each shown its own way.
macro_rules! choices {
    ($($(#[$doc:meta])* $name:ident => $look:ident,)*) => {$(
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name<Action, T> {
            label: String,
            options: Vec<(T, String)>,
            selected: Option<T>,
            enabled: bool,
            on_change: Option<Send<T, Action>>,
            note: Note,
        }
        impl<Action, T> $name<Action, T> {
            note_methods!();
            #[doc = concat!("A `", stringify!($name), "` with nothing to pick yet.")]
            pub fn new(label: impl IntoText) -> Self {
                Self {
                    label: label.into_text(),
                    options: Vec::new(),
                    selected: None,
                    enabled: true,
                    on_change: None,
                    note: Note::default(),
                }
            }
            /// What can be picked: each value with its label, in order.
            /// Options are told apart by place, so one that moves is a new
            /// option.
            pub fn options<L: IntoText>(
                mut self,
                options: impl IntoIterator<Item = (T, L)>,
            ) -> Self {
                let options = options.into_iter();
                self.options = options
                    .map(|(value, label)| (value, label.into_text()))
                    .collect();
                self
            }
            /// The value the app has accepted. A value that is not among the
            /// options shows as nothing picked.
            pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
                self.selected = value.into();
                self
            }
            /// A disabled choice can't be focused or changed.
            pub fn enabled(mut self, enabled: bool) -> Self {
                self.enabled = enabled;
                self
            }
            /// Sent with the value the user picked.
            pub fn on_change(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
                self.on_change = Some(Rc::new(send));
                self
            }
        }
        impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action>
            for $name<Action, T>
        {
            fn into_view(self) -> View<Action> {
                let selected = self
                    .selected
                    .and_then(|now| self.options.iter().position(|(value, _)| *value == now));
                let (values, labels): (Vec<T>, Vec<String>) = self.options.into_iter().unzip();
                let on_change = self.on_change.map(|send| -> Send<usize, Option<Action>> {
                    Rc::new(move |index| values.get(index).cloned().map(&*send))
                });
                View::new(Element::Select(Choice {
                    look: Look::$look,
                    label: self.label,
                    labels,
                    selected,
                    enabled: self.enabled,
                    on_change,
                    note: self.note,
                }))
            }
        }
    )*};
}

choices! {
    /// A pop-up list to pick one of `options`. The app gets back its own value.
    ///
    /// ```
    /// # use rndr_kit::{view, View};
    /// #[derive(Clone, Copy, PartialEq)]
    /// enum Size { Small, Large }
    /// #[derive(Clone)]
    /// enum Act { Pick(Size) }
    ///
    /// #[view]
    /// fn size(now: Size) -> View<Act> {
    ///     Select(
    ///         "Size",
    ///         options = [(Size::Small, "Small"), (Size::Large, "Large")],
    ///         selected = now,
    ///         on_change = Pick,
    ///     )
    /// }
    /// assert!(matches!(size(Size::Small).choose("", "Large"), Some(Act::Pick(Size::Large))));
    /// ```
    Select => Popup,
    /// Every option at once, one picked: a radio group. Builds like a
    /// [`Select`].
    ///
    /// ```
    /// # use rndr_kit::{view, View};
    /// #[derive(Clone)]
    /// enum Act { Ship(u8) }
    ///
    /// #[view]
    /// fn shipping(now: u8) -> View<Act> {
    ///     Radio("Shipping", options = [(0, "Standard"), (1, "Express")], selected = now, on_change = Ship)
    /// }
    /// assert!(matches!(shipping(0).choose("", "Express"), Some(Act::Ship(1))));
    /// ```
    Radio => Radio,
    /// A row of joined buttons, one picked: for a few short options that
    /// switch a mode. Builds like a [`Select`].
    Segmented => Segmented,
}

/// A [`Select`] once its values are put away: options by place.
#[derive(Clone)]
pub(crate) struct Choice<Action> {
    pub look: Look,
    pub label: String,
    pub labels: Vec<String>,
    pub selected: Option<usize>,
    pub enabled: bool,
    pub on_change: Option<Send<usize, Option<Action>>>,
    pub note: Note,
}

/// How far along a task is: a bar that fills, or a busy bar when nothing
/// says how far.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn upload(done: Option<f32>) -> View<()> {
///     Progress("Uploading", value = done)
/// }
/// # let _ = upload(Some(0.5));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub(crate) label: String,
    pub(crate) value: Option<f32>,
}
impl Progress {
    /// A busy bar. `label` names the task for assistive tech.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
        }
    }
    /// The fraction done, `0..=1`; `None` for busy.
    pub fn value(mut self, value: impl IntoFraction) -> Self {
        self.value = value.into_fraction();
        self
    }
}
impl<Action> IntoView<Action> for Progress {
    fn into_view(self) -> View<Action> {
        View::new(Element::Progress(self))
    }
}

/// A fraction for [`Progress`]: a number, or `None` when unknown.
pub trait IntoFraction {
    /// As `f32`.
    fn into_fraction(self) -> Option<f32>;
}
impl IntoFraction for f32 {
    fn into_fraction(self) -> Option<f32> {
        Some(self)
    }
}
impl IntoFraction for f64 {
    fn into_fraction(self) -> Option<f32> {
        Some(self as f32)
    }
}
impl<T: IntoFraction> IntoFraction for Option<T> {
    fn into_fraction(self) -> Option<f32> {
        self.and_then(T::into_fraction)
    }
}

/// A turning arc while something with no measure of its progress runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Spinner {
    pub(crate) label: String,
    pub(crate) size: f32,
}
impl Spinner {
    /// A 20 point spinner. `label` names what is running for assistive tech.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            size: 20.0,
        }
    }
    /// Its diameter in points.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
}
impl<Action> IntoView<Action> for Spinner {
    fn into_view(self) -> View<Action> {
        View::new(Element::Spinner(self))
    }
}

/// Text over several lines: notes, descriptions, messages. Enter starts a
/// new line. It is `min_lines` tall, grows with its text to `max_lines`,
/// then scrolls.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Note(String) }
///
/// #[view]
/// fn notes(text: &str) -> View<Act> {
///     TextArea("Notes", value = text, placeholder = "Anything to add?", on_change = Note)
/// }
/// assert!(matches!(notes("").input("", "Hi"), Some(Act::Note(t)) if t == "Hi"));
/// ```
#[derive(Clone)]
pub struct TextArea<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) min_lines: u32,
    pub(crate) max_lines: u32,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) error: Option<String>,
    pub(crate) help: String,
}
impl<Action> TextArea<Action> {
    /// An empty area three lines tall, growing to eight. The label is its
    /// accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            placeholder: String::new(),
            min_lines: 3,
            max_lines: 8,
            on_change: None,
            error: None,
            help: String::new(),
        }
    }
    /// What is wrong with the value, shown under it in the danger colour,
    /// read with it by assistive tech and marking it invalid. `None`, or
    /// empty text, when nothing is.
    pub fn error<T: IntoText>(mut self, error: Option<T>) -> Self {
        self.error = error.map(IntoText::into_text).filter(|e| !e.is_empty());
        self
    }
    /// A hint under it, shown and read while there is no error.
    pub fn help(mut self, text: impl IntoText) -> Self {
        self.help = text.into_text();
        self
    }
    /// The text the app has accepted; see [`TextField::value`].
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// Shown while the area is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// Its height while short, in lines.
    pub fn min_lines(mut self, lines: f32) -> Self {
        self.min_lines = lines.max(1.0) as u32;
        self
    }
    /// The lines it grows to before it scrolls.
    pub fn max_lines(mut self, lines: f32) -> Self {
        self.max_lines = lines.max(1.0) as u32;
        self
    }
    /// Sent with the new text after each edit.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for TextArea<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::TextArea(self))
    }
}

/// Panels under a row of tabs, one shown at a time. Each child is a
/// [`Tab`] with a label and a value; `selected` and `on_select` speak in
/// those values, like a [`Select`]. It fills the height it is given.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone, Copy, PartialEq)]
/// enum Page { General, About }
/// #[derive(Clone)]
/// enum Act { Show(Page) }
///
/// #[view]
/// fn pages(now: Page) -> View<Act> {
///     Tabs {
///         selected: now,
///         on_select: Show,
///         general: Tab { label: "General", value: Page::General, hello: Text("Hello") },
///         about: Tab { label: "About", value: Page::About, version: Text("1.0") },
///     }
/// }
/// assert!(matches!(pages(Page::General).choose("", "About"), Some(Act::Show(Page::About))));
/// ```
pub struct Tabs<Action, T> {
    label: String,
    selected: Option<T>,
    enabled: bool,
    on_select: Option<Send<T, Action>>,
    slots: Vec<Slot<Action>>,
}
impl<Action, T> Default for Tabs<Action, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action, T> Tabs<Action, T> {
    /// No tabs yet, named "Tabs" for assistive tech.
    pub fn new() -> Self {
        Self {
            label: "Tabs".into(),
            selected: None,
            enabled: true,
            on_select: None,
            slots: Vec::new(),
        }
    }
    /// The name assistive tech gives the row of tabs.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// The value of the tab the app shows. Another value shows the first tab.
    pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
        self.selected = value.into();
        self
    }
    /// Disabled tabs can't be focused or switched.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the value of the tab the user picked.
    pub fn on_select(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(send));
        self
    }
    /// Append a [`Tab`] under a name that is unique in these tabs.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a [`Tab`] when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action> for Tabs<Action, T> {
    fn into_view(self) -> View<Action> {
        let mut values = Vec::new();
        let mut valid = !self.slots.is_empty();
        for slot in &self.slots {
            let value = match &slot.content {
                Content::One(view) => match &view.element {
                    Element::Tab(tab) => tab.value.as_ref().and_then(|v| v.downcast_ref::<T>()),
                    _ => None,
                },
                Content::Rows(_) => None,
            };
            valid &= value.is_some();
            values.push(value.cloned());
        }
        let selected = self
            .selected
            .and_then(|now| values.iter().position(|v| v.as_ref() == Some(&now)));
        let on_select = self.on_select.map(|send| -> Send<usize, Option<Action>> {
            Rc::new(move |index| values.get(index).cloned().flatten().map(&*send))
        });
        View::new(Element::Tabs(TabsNode {
            label: self.label,
            selected,
            enabled: self.enabled,
            on_select,
            valid,
            slots: self.slots,
        }))
    }
}

/// [`Tabs`] once their values are put away: tabs by place.
#[derive(Clone)]
pub(crate) struct TabsNode<Action> {
    pub label: String,
    pub selected: Option<usize>,
    pub enabled: bool,
    pub on_select: Option<Send<usize, Option<Action>>>,
    /// Every child is a [`Tab`] whose value has the tabs' type.
    pub valid: bool,
    pub slots: Vec<Slot<Action>>,
}

/// One tab of [`Tabs`]: its label, its value, and what its panel shows,
/// top to bottom.
pub struct Tab<Action> {
    label: String,
    value: Option<Rc<dyn std::any::Any>>,
    stack: Stack<Action>,
}
impl<Action> Default for Tab<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Tab<Action> {
    /// A tab with no label or value yet.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            value: None,
            stack: Stack {
                gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                padding: 0.0, // design-lint: No spacing until the app sets a prop.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Hug,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
        }
    }
    /// What the tab says.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// What [`Tabs`] selects it by: the same type as theirs.
    pub fn value<T: 'static>(mut self, value: T) -> Self {
        self.value = Some(Rc::new(value));
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Space inside the panel's edges, in points.
    pub fn padding(mut self, points: f32) -> Self {
        self.stack.padding = points;
        self
    }
    /// Append a child under a name that is unique in this tab.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Tab<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Tab(TabBody {
            label: self.label,
            value: self.value,
            stack: self.stack,
        }))
    }
}

/// Fields that are filled in and sent together. Its children go top to
/// bottom, like a [`Column`], and its submit button, labelled `submit`,
/// goes last. Enter in any of its text fields sends `on_submit` too.
///
/// Whether the values are acceptable is the app's to decide, in `handle`:
/// give each field an `error` when it is not. When a submit leaves the
/// form with errors, focus moves to the first of them.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone, Debug, PartialEq)]
/// enum Act { Email(String), Join }
///
/// #[view]
/// fn join(email: &str, tried: bool) -> View<Act> {
///     let error = (tried && !email.contains('@')).then_some("Enter an email address");
///     Form {
///         gap: 8,
///         submit: "Join",
///         on_submit: Join,
///         email: TextField(
///             "Email",
///             value = email,
///             help = "We send one message a month",
///             error = error,
///             on_change = Email,
///         ),
///     }
/// }
/// assert_eq!(join("", false).press("submit"), Some(Act::Join));
/// ```
#[derive(Clone)]
pub struct Form<Action> {
    pub(crate) stack: Stack<Action>,
    pub(crate) submit: String,
    pub(crate) on_submit: Option<Action>,
}
impl<Action> Default for Form<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Form<Action> {
    /// A form with no fields and no submit button yet.
    pub fn new() -> Self {
        Self {
            stack: Stack {
                gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                padding: 0.0, // design-lint: No spacing until the app sets a prop.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Hug,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
            submit: String::new(),
            on_submit: None,
        }
    }
    /// What the submit button says. Without it there is no button, and
    /// only Enter submits.
    pub fn submit(mut self, label: impl IntoText) -> Self {
        self.submit = label.into_text();
        self
    }
    /// Sent by the submit button and by Enter in the form's text fields.
    pub fn on_submit(mut self, action: Action) -> Self {
        self.on_submit = Some(action);
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Space inside its edges, in points.
    pub fn padding(mut self, points: f32) -> Self {
        self.stack.padding = points;
        self
    }
    /// How children line up across it.
    pub fn align(mut self, items: Items) -> Self {
        self.stack.align = items;
        self
    }
    /// How children are spread along it.
    pub fn justify(mut self, justify: Justify) -> Self {
        self.stack.justify = justify;
        self
    }
    /// Its width.
    pub fn width(mut self, size: Size) -> Self {
        self.stack.width = size;
        self
    }
    /// Its height.
    pub fn height(mut self, size: Size) -> Self {
        self.stack.height = size;
        self
    }
    /// Its fill, colour, radius and opacity.
    pub fn style(mut self, style: impl IntoStyle) -> Self {
        self.stack.style = style.into_style();
        self
    }
    /// Append a child under a name that is unique in this form.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
    /// Whether it has a submit button.
    pub(crate) fn has_button(&self) -> bool {
        !self.submit.is_empty() && self.on_submit.is_some()
    }
}
impl<Action> IntoView<Action> for Form<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Form(self))
    }
}

/// How a [`Table`] is sorted: by the column with this name, one way or
/// the other. The table only shows it; the app orders its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    /// The name the column has in the table, such as `"name"` for
    /// `name: TableColumn("Name")`.
    pub column: &'static str,
    /// Smallest first.
    pub ascending: bool,
}

/// Rows in columns under a header, up to 256 of them; a [`List`] shows
/// more. Its children are [`TableColumn`]s, named, then one keyed `for` of
/// [`Row`](crate::Row)s whose children have the same names: the cell for
/// each column. A column a row leaves out is empty in that row.
///
/// Headers of `sortable` columns send `on_sort` with the [`Sort`] asked
/// for, the other way round when the table is already sorted by that
/// column. Order the rows and give it back as `sort`; the header shows it.
///
/// ```
/// # use rndr_kit::{view, Sort, View};
/// #[derive(Clone, Debug, PartialEq)]
/// enum Act { Sort(Sort), Open(u32) }
/// struct Person { id: u32, name: &'static str, age: u32 }
///
/// #[view]
/// fn people(people: &[Person], sort: Sort) -> View<Act> {
///     Table {
///         label: "People",
///         sort: Some(sort),
///         on_sort: Act::Sort,
///         on_activate: Open,
///         name: TableColumn("Name", width = 160, sortable = true),
///         age: TableColumn("Age", width = 80, align = End, sortable = true),
///         rows: for p in people {
///             Row {
///                 key: p.id,
///                 name: Text(p.name),
///                 age: Text("{p.age}"),
///             }
///         },
///     }
/// }
/// let by_name = Sort { column: "name", ascending: true };
/// let view = people(&[Person { id: 1, name: "Ada", age: 36 }], by_name);
/// assert_eq!(
///     view.press("name"),
///     Some(Act::Sort(Sort { column: "name", ascending: false })),
/// );
/// assert_eq!(
///     view.press("age"),
///     Some(Act::Sort(Sort { column: "age", ascending: true })),
/// );
/// ```
#[derive(Clone)]
pub struct Table<Action> {
    pub(crate) label: String,
    pub(crate) empty: String,
    pub(crate) height: f32,
    pub(crate) selected: Option<Key>,
    pub(crate) on_select: Option<Send<Key, Option<Action>>>,
    pub(crate) on_activate: Option<Send<Key, Option<Action>>>,
    pub(crate) sort: Option<Sort>,
    pub(crate) on_sort: Option<Send<Sort, Action>>,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Table<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Table<Action> {
    /// A table with no columns or rows yet, 280 points tall.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            empty: "Nothing here yet".to_string(),
            height: 280.0,
            selected: None,
            on_select: None,
            on_activate: None,
            sort: None,
            on_sort: None,
            slots: Vec::new(),
        }
    }
    /// What assistive tech calls it. Needed.
    pub fn label(mut self, text: impl IntoText) -> Self {
        self.label = text.into_text();
        self
    }
    /// Shown when there are no rows.
    pub fn empty(mut self, text: impl IntoText) -> Self {
        self.empty = text.into_text();
        self
    }
    /// The height of its rows' viewport, in points, from 80 to 2000. Rows
    /// past it scroll.
    pub fn height(mut self, points: f32) -> Self {
        self.height = points;
        self
    }
    /// The selected row's key.
    pub fn selected<K: IntoKey>(mut self, key: Option<K>) -> Self {
        self.selected = key.map(IntoKey::into_key);
        self
    }
    /// Sent with a row's key when the user selects it.
    pub fn on_select<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// Sent with a row's key on a double click or Enter.
    pub fn on_activate<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_activate = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// How the rows are sorted, shown on that column's header.
    pub fn sort(mut self, sort: Option<Sort>) -> Self {
        self.sort = sort;
        self
    }
    /// Sent with the sort a sortable column's header asks for.
    pub fn on_sort(mut self, send: impl Fn(Sort) -> Action + 'static) -> Self {
        self.on_sort = Some(Rc::new(send));
        self
    }
    /// Append a column, or the rows, under a name.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// See [`Self::child`].
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// The rows: one keyed `for` of rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
    /// Its columns, by name, in order.
    pub(crate) fn columns(&self) -> impl Iterator<Item = (&'static str, &TableColumn)> {
        self.slots.iter().filter_map(|slot| match &slot.content {
            Content::One(view) => match &view.element {
                Element::TableColumn(column) => Some((slot.name, column)),
                _ => None,
            },
            Content::Rows(_) => None,
        })
    }
    /// What pressing column `name`'s header sends.
    pub(crate) fn press_header(&self, name: &str) -> Option<Action> {
        let (column, header) = self.columns().find(|(n, _)| *n == name)?;
        let send = self.on_sort.as_ref().filter(|_| header.sortable)?;
        let ascending = match self.sort {
            Some(sort) if sort.column == column => !sort.ascending,
            _ => true,
        };
        Some(send(Sort { column, ascending }))
    }
}
impl<Action> IntoView<Action> for Table<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Table(self))
    }
}

/// A column of a [`Table`]: its header's text, its width and how its cells
/// line up.
#[derive(Clone)]
pub struct TableColumn {
    pub(crate) label: String,
    pub(crate) width: f32,
    pub(crate) align: Items,
    pub(crate) sortable: bool,
}
impl TableColumn {
    /// A column 120 points wide, its cells at the start.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            width: 120.0,
            align: Items::Start,
            sortable: false,
        }
    }
    /// Its width in points, from 48 to 2048.
    pub fn width(mut self, points: f32) -> Self {
        self.width = points;
        self
    }
    /// Where its cells sit: `Start`, `Center` or `End`, for numbers.
    pub fn align(mut self, items: Items) -> Self {
        self.align = items;
        self
    }
    /// Whether its header asks to sort by it.
    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }
}
impl<Action> IntoView<Action> for TableColumn {
    fn into_view(self) -> View<Action> {
        View::new(Element::TableColumn(self))
    }
}

/// What presses a back stack's back button.
pub(crate) const BACK_KEYS: &str = if cfg!(target_os = "macos") {
    "Cmd+["
} else {
    "Alt+Left"
};

/// A back stack: one [`Page`] per row of its keyed `for`, the last on
/// screen. The pages under it stay mounted but hidden, so going back finds
/// them as they were: scrolled, typed into and with the focus they had.
///
/// Above the page are its title and, when there is a page to go back to and
/// `on_back` is set, a button named after that page. Cmd+[ on macOS and
/// Alt+Left elsewhere press it too. The stack itself is the app's: keep the
/// pages in a `Vec`, push in `handle` to go forward and pop on `on_back`.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone, Debug, PartialEq)]
/// enum Act { Open(u32), Back }
/// enum Route { Inbox, Message(u32) }
///
/// #[view]
/// fn screens(stack: &[Route]) -> View<Act> {
///     Pages {
///         on_back: Back,
///         pages: for route in stack {
///             match route {
///                 Route::Inbox => Page {
///                     key: "inbox",
///                     title: "Inbox",
///                     open: Button("Open 7", on_press = Open(7)),
///                 },
///                 Route::Message(id) => Page {
///                     key: format!("message-{id}"),
///                     title: "Message {id}",
///                 },
///             }
///         },
///     }
/// }
/// assert_eq!(screens(&[Route::Inbox]).press("pages/inbox/open"), Some(Act::Open(7)));
/// assert_eq!(screens(&[Route::Inbox]).press("back"), None, "nothing to go back to");
///
/// let deeper = screens(&[Route::Inbox, Route::Message(7)]);
/// assert_eq!(deeper.press("back"), Some(Act::Back));
/// assert_eq!(deeper.press("pages/inbox/open"), None, "covered");
/// ```
#[derive(Clone)]
pub struct Pages<Action> {
    pub(crate) on_back: Option<Action>,
    pub(crate) transition: PageTransition,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Pages<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Pages<Action> {
    /// A stack with no pages yet.
    pub fn new() -> Self {
        Self {
            on_back: None,
            transition: PageTransition::Slide,
            slots: Vec::new(),
        }
    }
    /// How a pushed page arrives and a popped one goes: a slide, unless
    /// this says otherwise. Under reduced motion each fades or jumps.
    pub fn transition(mut self, transition: PageTransition) -> Self {
        self.transition = transition;
        self
    }
    /// Sent by the back button and the back keys, when there is a page to
    /// go back to. Pop the last page when it comes.
    pub fn on_back(mut self, action: Action) -> Self {
        self.on_back = Some(action);
        self
    }
    /// The pages, bottom first: one keyed `for` of [`Page`]s.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
    /// Anything but rows is refused when the stack is mounted.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::One(Box::new(view.into_view())),
        });
        self
    }
    /// See [`Self::child`].
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// The pages, bottom first, when they are one keyed `for`.
    pub(crate) fn pages(&self) -> Option<&Rows<Action>> {
        match self.slots.as_slice() {
            [Slot {
                content: Content::Rows(rows),
                ..
            }] => Some(rows),
            _ => None,
        }
    }
    /// What the back button says: the page it goes back to.
    pub(crate) fn back_to(&self) -> Option<String> {
        let list = &self.pages()?.list;
        let (_, under) = list.len().checked_sub(2).map(|i| &list[i])?;
        Some(match &under.element {
            Element::Page(page) if !page.title.is_empty() => page.title.clone(),
            _ => "Back".to_string(),
        })
    }
}
impl<Action> IntoView<Action> for Pages<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Pages(self))
    }
}

/// One page of [`Pages`], titled, its children top to bottom.
pub struct Page<Action> {
    title: String,
    stack: Stack<Action>,
}
impl<Action> Default for Page<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Page<Action> {
    /// A page with no title yet.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            stack: Stack {
                gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                padding: 0.0, // design-lint: No spacing until the app sets a prop.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Fill,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
        }
    }
    /// What the page is called, shown above it and on the back button of
    /// the page after it.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Space inside the page's edges, in points.
    pub fn padding(mut self, points: f32) -> Self {
        self.stack.padding = points;
        self
    }
    /// Append a child under a name that is unique in this page.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Page<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Page(PageBody {
            title: self.title,
            stack: self.stack,
        }))
    }
}

/// A [`Page`] as a view.
#[derive(Clone)]
pub(crate) struct PageBody<Action> {
    pub title: String,
    pub stack: Stack<Action>,
}

/// A [`Tab`] as a view.
#[derive(Clone)]
pub(crate) struct TabBody<Action> {
    pub label: String,
    pub value: Option<Rc<dyn std::any::Any>>,
    pub stack: Stack<Action>,
}

/// A window over the screen that keeps focus until it is answered: put it
/// in the view to open it, take it out to close it. Its title is shown as a
/// heading and names it for assistive tech; its children go under it, top
/// to bottom. Escape sends `on_close`; without one, Escape does nothing.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Cancel, Delete }
///
/// #[view]
/// fn confirm(open: bool) -> View<Act> {
///     Column {
///         ask: if open {
///             Dialog {
///                 title: "Delete this note?",
///                 on_close: Cancel,
///                 why: Text("It can't be undone."),
///                 delete: Button("Delete", on_press = Delete),
///             }
///         },
///     }
/// }
/// assert!(matches!(confirm(true).press("ask/delete"), Some(Act::Delete)));
/// ```
#[derive(Clone)]
pub struct Dialog<Action> {
    pub(crate) title: String,
    pub(crate) on_close: Option<Action>,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Default for Dialog<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Dialog<Action> {
    /// A dialog with no title yet. It needs one.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            on_close: None,
            stack: Stack {
                gap: 12.0,    // design-lint: Room between a dialog's heading, text and buttons.
                padding: 0.0, // design-lint: The dialog's own frame pads it.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Hug,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
        }
    }
    /// Its heading, and its name for assistive tech.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Sent on Escape.
    pub fn on_close(mut self, action: Action) -> Self {
        self.on_close = Some(action);
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Append a child under a name that is unique in this dialog.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Dialog<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Dialog(self))
    }
}

/// A button that opens a menu below itself. Its children are [`MenuItem`]s,
/// `Divider`s, `Text` headings and nested `Menu`s, which open beside it.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Sort(bool), Delete }
///
/// #[view]
/// fn actions(by_name: bool) -> View<Act> {
///     Menu {
///         label: "Actions",
///         heading: Text("Sort"),
///         name: MenuItem("By name", checked = by_name, on_pick = Sort(true)),
///         date: MenuItem("By date", checked = !by_name, on_pick = Sort(false)),
///         line: Divider,
///         delete: MenuItem("Delete", shortcut = "Del", danger = true, on_pick = Delete),
///     }
/// }
/// assert!(matches!(actions(true).press("delete"), Some(Act::Delete)));
/// ```
#[derive(Clone)]
pub struct Menu<Action> {
    pub(crate) label: String,
    pub(crate) enabled: bool,
    pub(crate) tooltip: Option<String>,
    pub(crate) slots: Vec<Slot<Action>>,
    /// A drawn menu bar's: a quiet button, like the bar's other menus.
    pub(crate) quiet: bool,
}
impl<Action> Default for Menu<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Menu<Action> {
    /// A menu with no label yet. It needs one.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            enabled: true,
            tooltip: None,
            slots: Vec::new(),
            quiet: false,
        }
    }
    /// The button's text, and the submenu row's in a menu.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// A disabled menu can't be opened.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Shown beside the button while the pointer rests on it or it has focus.
    pub fn tooltip(mut self, text: impl IntoText) -> Self {
        self.tooltip = Some(text.into_text());
        self
    }
    /// Append an entry under a name that is unique in this menu.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append an entry when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed entries, such as recent files.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Menu<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Menu(self))
    }
}

/// The app's menu bar: a [`Menu`] for each of File, Edit, View and so on.
/// On macOS and Windows it is the window's native menu bar, and takes no
/// room in the view; on Linux, which has none, the menus are a row of
/// quiet buttons where the bar is. Items' `keys` work on every platform,
/// and the native bar shows them beside the items.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { New, Quit, Zoom(bool) }
///
/// #[view]
/// fn menus(zoomed: bool) -> View<Act> {
///     MenuBar {
///         file: Menu {
///             label: "File",
///             new: MenuItem("New", keys = "Mod+N", on_pick = New),
///             line: Divider,
///             quit: MenuItem("Quit", keys = "Mod+Q", on_pick = Quit),
///         },
///         view: Menu {
///             label: "View",
///             zoom: MenuItem("Zoom", checked = zoomed, on_pick = Zoom(!zoomed)),
///         },
///     }
/// }
/// assert!(matches!(menus(false).press("file/new"), Some(Act::New)));
/// assert!(matches!(menus(false).shortcut("Mod+Q"), Some(Act::Quit)));
/// ```
#[derive(Clone)]
pub struct MenuBar<Action> {
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for MenuBar<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> MenuBar<Action> {
    /// A bar with no menus yet.
    pub fn new() -> Self {
        Self { slots: Vec::new() }
    }
    /// Append a [`Menu`] under a name that is unique in this bar.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a menu when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action> IntoView<Action> for MenuBar<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::MenuBar(self))
    }
}

/// A command palette: a search field over the app's commands, opened from
/// its `keys` (Mod+K unless you say otherwise) over the middle of the window.
/// Typing filters, arrows move, Enter picks, Escape closes; either way
/// focus goes back where it was.
///
/// It lists every item in the view's [`MenuBar`], grouped by menu, and
/// then its own children, which are what a [`Menu`] holds: [`MenuItem`]s,
/// `Text` headings that group the items after them, and nested `Menu`s
/// whose label groups their items. `menus = false` leaves the bar out.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Theme(bool), Go(usize) }
///
/// #[view]
/// fn commands(dark: bool, recent: &[&str]) -> View<Act> {
///     Palette {
///         theme: MenuItem("Toggle dark mode", on_pick = Theme(!dark)),
///         heading: Text("Recent"),
///         recent: for (i, name) in recent.iter().enumerate() {
///             MenuItem(*name, key = i, on_pick = Go(i))
///         },
///     }
/// }
/// assert!(matches!(commands(false, &["a"]).press("theme"), Some(Act::Theme(true))));
/// ```
#[derive(Clone)]
pub struct Palette<Action> {
    pub(crate) keys: String,
    pub(crate) placeholder: String,
    pub(crate) menus: bool,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Palette<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Palette<Action> {
    /// A palette that opens on Mod+K and lists the menu bar's items.
    pub fn new() -> Self {
        Self {
            keys: "Mod+K".into(),
            placeholder: "Search commands".into(),
            menus: true,
            slots: Vec::new(),
        }
    }
    /// The keys that open it, such as `"Mod+Shift+P"`.
    pub fn keys(mut self, keys: impl IntoText) -> Self {
        self.keys = keys.into_text();
        self
    }
    /// The field's hint while it is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// Whether it lists the menu bar's items. It does unless told not to.
    pub fn menus(mut self, menus: bool) -> Self {
        self.menus = menus;
        self
    }
    /// Append a command, heading or group under a name unique in the palette.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append one when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed commands, such as recent files.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Palette<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Palette(self))
    }
}

/// A menu that opens where the container it is in is right-clicked, or
/// Control-clicked on macOS, or from the Menu key or Shift+F10 while
/// something in it has focus. It holds what a [`Menu`] holds and takes no
/// room. The nearest one around the click opens.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Open(u32), Delete(u32) }
///
/// #[view]
/// fn row(id: u32) -> View<Act> {
///     Row {
///         name: Text("File {id}"),
///         menu: ContextMenu {
///             open: MenuItem("Open", on_pick = Open(id)),
///             delete: MenuItem("Delete", danger = true, on_pick = Delete(id)),
///         },
///     }
/// }
/// assert!(matches!(row(7).press("menu/delete"), Some(Act::Delete(7))));
/// ```
#[derive(Clone)]
pub struct ContextMenu<Action> {
    pub(crate) enabled: bool,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for ContextMenu<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> ContextMenu<Action> {
    /// An empty menu. It needs at least one entry.
    pub fn new() -> Self {
        Self {
            enabled: true,
            slots: Vec::new(),
        }
    }
    /// A disabled context menu does not open, and one around it opens
    /// instead.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Append an entry under a name that is unique in this menu.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append an entry when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed entries.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for ContextMenu<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::ContextMenu(self))
    }
}

/// Keys that send an action from anywhere in the window. It takes no room.
/// Each step needs `Mod`, `Ctrl`, `Alt` or `Cmd`, unless its key is F1 to
/// F24, so a shortcut never takes a key from typing; `Mod` is Cmd on macOS
/// and Ctrl elsewhere. A chord is steps with spaces between: `"Mod+K Mod+S"`.
/// A [`Button`] or [`MenuItem`] takes `keys` itself, which also shows them.
/// When two enabled things want the same keys, the first in the view has
/// them and the other is a [`Problem`](crate::Problem). Keys in a [`List`]
/// row are a problem too, since every row would want them.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Search }
///
/// #[view]
/// fn find() -> View<Act> {
///     Column {
///         search: Shortcut("Mod+K", on_press = Search),
///         hint: Text("Press Mod+K to search"),
///     }
/// }
/// assert!(matches!(find().shortcut("Mod+K"), Some(Act::Search)));
/// ```
#[derive(Clone)]
pub struct Shortcut<Action> {
    pub(crate) keys: String,
    pub(crate) enabled: bool,
    pub(crate) on_press: Option<Action>,
}
impl<Action> Shortcut<Action> {
    /// Keys such as `"Mod+S"`.
    pub fn new(keys: impl IntoText) -> Self {
        Self {
            keys: keys.into_text(),
            enabled: true,
            on_press: None,
        }
    }
    /// A disabled shortcut leaves its keys alone.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent when the keys are pressed.
    pub fn on_press(mut self, action: Action) -> Self {
        self.on_press = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for Shortcut<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Shortcut(self))
    }
}

/// A short message over the foot of the container it is in, with an
/// optional undo. It goes away by itself after `seconds`, when Dismiss is
/// pressed, or on Escape while it has focus; `on_close` says it went, so the
/// app can take it out of the view. A new message shows it again. Put it in
/// a container that fills the window, so its foot is the window's.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Restore, Forget }
///
/// #[view]
/// fn deleted(name: &str) -> View<Act> {
///     Toast("Deleted {name}", undo = "Undo", seconds = 6, on_undo = Restore, on_close = Forget)
/// }
/// assert!(matches!(deleted("a.txt").press("undo"), Some(Act::Restore)));
/// ```
#[derive(Clone)]
pub struct Toast<Action> {
    pub(crate) message: String,
    pub(crate) undo: Option<String>,
    pub(crate) seconds: f32,
    pub(crate) on_undo: Option<Action>,
    pub(crate) on_close: Option<Action>,
}
impl<Action> Toast<Action> {
    /// A toast that goes after four seconds.
    pub fn new(message: impl IntoText) -> Self {
        Self {
            message: message.into_text(),
            undo: None,
            seconds: 4.0,
            on_undo: None,
            on_close: None,
        }
    }
    /// The undo button's label. Pressing it sends `on_undo`, then `on_close`.
    pub fn undo(mut self, label: impl IntoText) -> Self {
        self.undo = Some(label.into_text());
        self
    }
    /// How long it stays while the pointer is not on it and it does not have
    /// focus. Zero keeps it until it is dismissed.
    pub fn seconds(mut self, seconds: f32) -> Self {
        self.seconds = seconds;
        self
    }
    /// Sent when undo is pressed, before `on_close`.
    pub fn on_undo(mut self, action: Action) -> Self {
        self.on_undo = Some(action);
        self
    }
    /// Sent when it goes, however it goes.
    pub fn on_close(mut self, action: Action) -> Self {
        self.on_close = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for Toast<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Toast(self))
    }
}

/// One pickable line of a [`Menu`] or [`ContextMenu`].
#[derive(Clone)]
pub struct MenuItem<Action> {
    pub(crate) label: String,
    pub(crate) shortcut: Option<String>,
    pub(crate) checked: Option<bool>,
    pub(crate) enabled: bool,
    pub(crate) danger: bool,
    pub(crate) on_pick: Option<Action>,
    pub(crate) keys: Option<String>,
}
impl<Action> MenuItem<Action> {
    /// An enabled item.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            shortcut: None,
            checked: None,
            enabled: true,
            danger: false,
            on_pick: None,
            keys: None,
        }
    }
    /// Keys that pick it from anywhere in the window, with its menu closed,
    /// such as `"Mod+Shift+R"`. They are shown at its trailing edge as the
    /// platform writes them. Items of a [`ContextMenu`] can't have keys,
    /// since each row would want the same ones: bind a [`Shortcut`] and show
    /// it with `shortcut`.
    pub fn keys(mut self, keys: impl IntoText) -> Self {
        self.keys = Some(keys.into_text());
        self
    }
    /// Text at the trailing edge, such as `"Ctrl+C"`. It is only shown; use
    /// `keys` to bind keys and show them.
    pub fn shortcut(mut self, text: impl IntoText) -> Self {
        self.shortcut = Some(text.into_text());
        self
    }
    /// Room for a check mark, drawn when `true`.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
    /// A disabled item is dimmed and skipped by the keyboard.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Drawn in the danger color, for something that destroys.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
    /// Sent when it is picked.
    pub fn on_pick(mut self, action: Action) -> Self {
        self.on_pick = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for MenuItem<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::MenuItem(self))
    }
}

/// How a [`Choice`] is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Popup,
    Radio,
    Segmented,
}
impl std::fmt::Debug for Look {
    /// The element's name.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Look::Popup => "Select",
            Look::Radio => "Radio",
            Look::Segmented => "Segmented",
        })
    }
}

/// A thin line across a column, or down a row.
#[derive(Clone, Copy, Default)]
pub struct Divider;
impl Divider {
    /// A divider.
    pub fn new() -> Self {
        Self
    }
}
impl<Action> IntoView<Action> for Divider {
    fn into_view(self) -> View<Action> {
        View::new(Element::Divider)
    }
}

/// Empty space along its container: all that is left, or a set size.
#[derive(Clone, Copy, Default)]
pub struct Spacer(Option<f32>);
impl Spacer {
    /// Takes the space its siblings leave, pushing what follows to the end.
    pub fn new() -> Self {
        Self(None)
    }
    /// Exactly this many points instead.
    pub fn size(self, points: f32) -> Self {
        Self(Some(points))
    }
}
impl<Action> IntoView<Action> for Spacer {
    fn into_view(self) -> View<Action> {
        View::new(Element::Spacer(self.0))
    }
}

/// Where an [`Image`]'s pixels come from.
///
/// Bytes are PNG, JPEG or WebP, decoded once per world by the desktop shell.
/// The same bytes, by address, are the same image, so `include_bytes!`
/// and a kept `Arc` decode once however often the view is described. The
/// kit keeps each `Arc` it has shown, so its address is never reused for
/// other bytes; a new picture needs a new `Arc`, not new contents.
#[derive(Clone)]
pub struct ImageSource {
    pub(crate) id: u64,
    pub(crate) bytes: Option<Bytes>,
}

#[derive(Clone)]
pub(crate) enum Bytes {
    Static(&'static [u8]),
    Shared(std::sync::Arc<[u8]>),
}
impl Bytes {
    pub fn get(&self) -> &[u8] {
        match self {
            Self::Static(bytes) => bytes,
            Self::Shared(bytes) => bytes,
        }
    }
}

/// A texture the app has already given the renderer, by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

/// Ids the kit picks for bytes, kept clear of an app's own [`ImageId`]s.
const KIT_IMAGES: u64 = 1 << 63;

impl ImageSource {
    fn from_bytes(bytes: Bytes) -> Self {
        let data = bytes.get();
        let mut hash = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&(data.as_ptr() as usize, data.len()), &mut hash);
        let id = std::hash::Hasher::finish(&hash) | KIT_IMAGES;
        Self {
            id,
            bytes: Some(bytes),
        }
    }
}

/// Something an [`Image`] can show.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an image",
    label = "expected image bytes or an `ImageId`",
    note = "use `include_bytes!(\"logo.png\")`, an `Arc<[u8]>`, or an `ImageId`"
)]
pub trait IntoImage {
    /// The source.
    fn into_image(self) -> ImageSource;
}
impl IntoImage for &'static [u8] {
    fn into_image(self) -> ImageSource {
        ImageSource::from_bytes(Bytes::Static(self))
    }
}
impl<const N: usize> IntoImage for &'static [u8; N] {
    fn into_image(self) -> ImageSource {
        ImageSource::from_bytes(Bytes::Static(self))
    }
}
impl IntoImage for std::sync::Arc<[u8]> {
    fn into_image(self) -> ImageSource {
        ImageSource::from_bytes(Bytes::Shared(self))
    }
}
impl IntoImage for &std::sync::Arc<[u8]> {
    fn into_image(self) -> ImageSource {
        ImageSource::from_bytes(Bytes::Shared(self.clone()))
    }
}
impl IntoImage for ImageId {
    fn into_image(self) -> ImageSource {
        ImageSource {
            id: self.0,
            bytes: None,
        }
    }
}
impl IntoImage for ImageSource {
    fn into_image(self) -> ImageSource {
        self
    }
}

/// A picture of a set size. Without a `label` it is decoration, and screen
/// readers pass over it.
#[derive(Clone)]
pub struct Image {
    pub(crate) source: ImageSource,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) radius: f32,
    pub(crate) label: Option<String>,
}
impl Image {
    /// A 64 by 64 point image with square corners.
    pub fn new(source: impl IntoImage) -> Self {
        Self {
            source: source.into_image(),
            width: 64.0,
            height: 64.0,
            radius: rndr_core::tokens::SQUARE,
            label: None,
        }
    }
    /// Width in points. The picture is stretched to fit.
    pub fn width(mut self, points: f32) -> Self {
        self.width = points;
        self
    }
    /// Height in points. The picture is stretched to fit.
    pub fn height(mut self, points: f32) -> Self {
        self.height = points;
        self
    }
    /// Corner radius in points. Half the size makes a circle.
    pub fn radius(mut self, points: f32) -> Self {
        self.radius = points;
        self
    }
    /// What the picture shows, for screen readers.
    pub fn label(mut self, text: impl IntoText) -> Self {
        self.label = Some(text.into_text());
        self
    }
}
impl<Action> IntoView<Action> for Image {
    fn into_view(self) -> View<Action> {
        View::new(Element::Image(self))
    }
}

/// A long list that only puts on screen the rows in view. Every row is
/// `row_height` points tall. It holds one keyed `for`; the key is how a row
/// is selected and told apart.
///
/// A frame costs the same for ten thousand rows as for twenty. An update
/// still describes every row, which costs in proportion to their number:
/// around 1 to 2 ms per thousand simple rows in a release build. Rows are
/// mounted as they scroll into view. A row that scrolls out is taken down, so keep what it shows in the
/// app, not in the row: a half-typed field in a row is lost when it leaves.
#[derive(Clone)]
pub struct List<Action> {
    pub(crate) label: String,
    pub(crate) empty: String,
    pub(crate) row_height: f32,
    pub(crate) width: Size,
    pub(crate) height: Size,
    pub(crate) selected: Option<Key>,
    pub(crate) on_select: Option<Send<Key, Option<Action>>>,
    pub(crate) on_activate: Option<Send<Key, Option<Action>>>,
    pub(crate) on_move: Option<crate::list::MoveSend<Action>>,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for List<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> List<Action> {
    /// Rows 32 points tall, filling the room it is given.
    pub fn new() -> Self {
        Self {
            label: "List".into(),
            empty: "Nothing here yet".into(),
            row_height: 32.0,
            width: Size::Fill,
            height: Size::Fill,
            selected: None,
            on_select: None,
            on_activate: None,
            on_move: None,
            slots: Vec::new(),
        }
    }
    /// The list's name for screen readers.
    pub fn label(mut self, text: impl IntoText) -> Self {
        self.label = text.into_text();
        self
    }
    /// Shown while there are no rows.
    pub fn empty(mut self, text: impl IntoText) -> Self {
        self.empty = text.into_text();
        self
    }
    /// The height of every row, in points.
    pub fn row_height(mut self, points: f32) -> Self {
        self.row_height = points;
        self
    }
    /// `Fill`, `Hug`, or points.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// `Fill` or points. A list needs a bounded height to scroll.
    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }
    /// The key of the row the app has selected, if any.
    pub fn selected<K: IntoKey>(mut self, key: Option<K>) -> Self {
        self.selected = key.map(IntoKey::into_key);
        self
    }
    /// Sent with the key of a row the user selects, by click or Space.
    pub fn on_select<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// Sent with the key of a row the user opens with Enter.
    pub fn on_activate<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_activate = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// Lets the user drag rows, and sends where one went as a
    /// [`Move`](crate::Move) with keys of the type `send` takes. Alt+Up and
    /// Alt+Down move the focused row. Nothing moves until `handle` changes
    /// the rows, as with [`Move::apply`](crate::Move::apply).
    pub fn on_move<K: FromKey>(
        mut self,
        send: impl Fn(crate::Move<K>) -> Action + 'static,
    ) -> Self {
        self.on_move = Some(Rc::new(move |(key, target, place, from, to)| {
            Some(send(crate::Move {
                key: K::from_key(&key)?,
                target: K::from_key(&target)?,
                place,
                from,
                to,
            }))
        }));
        self
    }
    /// The rows: one keyed `for`.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
    /// Anything but rows is refused when the list is mounted.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::One(Box::new(view.into_view())),
        });
        self
    }
    /// See [`Self::child`].
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action> IntoView<Action> for List<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::List(self))
    }
}

/// What a screen reader says for a row: its text, in order.
pub(crate) fn spoken<Action>(view: &View<Action>) -> String {
    fn walk<Action>(view: &View<Action>, out: &mut Vec<String>) {
        let text = match &view.element {
            Element::Text(t) => Some(&t.content),
            Element::Button(b) => Some(&b.label),
            Element::Checkbox(c) => Some(&c.label),
            Element::Switch(s) => Some(&s.label),
            Element::Select(c) => Some(&c.label),
            Element::MultiSelect(m) => Some(&m.label),
            Element::ComboBox(c) => Some(&c.label),
            Element::Image(i) => i.label.as_ref(),
            Element::Sidebar(s) => Some(&s.title),
            Element::SidebarSection(s) => Some(&s.title),
            Element::SidebarItem(i) => Some(&i.label),
            Element::Tree(t) => Some(&t.label),
            Element::TreeBranch(b) => Some(&b.label),
            Element::TreeItem(i) => Some(&i.label),
            _ => None,
        };
        out.extend(text.filter(|t| !t.trim().is_empty()).cloned());
        for slot in view.element.slots().unwrap_or_default() {
            match &slot.content {
                Content::One(view) => walk(view, out),
                Content::Rows(rows) => rows.list.iter().for_each(|(_, v)| walk(v, out)),
            }
        }
    }
    let mut out = Vec::new();
    walk(view, &mut out);
    out.join(", ")
}
