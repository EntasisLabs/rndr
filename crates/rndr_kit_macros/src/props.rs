//! What each built-in element accepts. Mirrors the methods in `rndr_kit::element`.

/// How a prop's value is read.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Left as written.
    Plain,
    /// Text, with `{expressions}` in literals.
    Text,
    /// Points or an amount. `8` works as well as `8.0`.
    Number,
    /// `Fill`, `Hug` or points.
    Size,
    /// A variant of this `rndr_kit` enum, without its prefix.
    Enum(&'static str),
    /// A `Style`, or an array of them.
    Style,
    /// An action.
    Action,
    /// An action that takes the event's value last.
    Send,
}

pub type Props = &'static [(&'static str, Kind)];

pub struct Element {
    pub name: &'static str,
    /// The unnamed first argument of a leaf. `None` for a container.
    pub first: Option<&'static str>,
    pub props: Props,
    /// Whether it can send an action.
    pub sends: bool,
    /// Written alone, `Divider`, or with props only, `Spacer(size = 8)`.
    pub bare: bool,
    /// Its value type, after the action, is left for Rust to infer.
    pub infer: bool,
    /// What a container's children may be.
    pub holds: Holds,
}

/// What a container's children may be.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// Any element, `if`, `match` or keyed `for`.
    Any,
    /// One keyed `for`.
    Rows,
    /// `Tab { .. }`, maybe under `if`.
    Tabs,
    /// `TableColumn(..)`s and one keyed `for` of rows.
    Table,
    /// `MenuItem(..)`, `Divider`, `Text(..)` and `Menu { .. }`, maybe under
    /// `if`, `match` or a keyed `for`.
    Menu,
    /// `SidebarItem(..)`, and in a `Sidebar` `SidebarSection { .. }`, maybe
    /// under `if`, `match` or a keyed `for`.
    Sidebar,
    /// `Menu { .. }`, maybe under `if` or `match`.
    MenuBar,
    /// `TreeItem(..)`s and `TreeBranch { .. }`es, a `for` of them, or a
    /// function that builds one.
    Tree,
}

const STACK: Props = &[
    ("gap", Kind::Number),
    ("padding", Kind::Number),
    ("align", Kind::Enum("Items")),
    ("justify", Kind::Enum("Justify")),
    ("width", Kind::Size),
    ("height", Kind::Size),
    ("style", Kind::Style),
];

pub const ELEMENTS: &[Element] = &[
    Element {
        name: "Column",
        first: None,
        props: STACK,
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Row",
        first: None,
        props: STACK,
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Scroll",
        first: None,
        props: STACK,
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Text",
        first: Some("text"),
        props: &[("role", Kind::Enum("Typography")), ("style", Kind::Style)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Button",
        first: Some("label"),
        props: &[
            ("variant", Kind::Enum("ButtonVariant")),
            ("enabled", Kind::Plain),
            ("on_press", Kind::Action),
            ("tooltip", Kind::Text),
            ("keys", Kind::Text),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "TextField",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("placeholder", Kind::Text),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
            ("on_submit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "SearchField",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("placeholder", Kind::Text),
            ("enabled", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_submit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "FindBar",
        first: Some("label"),
        props: &[
            ("query", Kind::Text),
            ("placeholder", Kind::Text),
            ("matches", Kind::Plain),
            ("current", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_next", Kind::Action),
            ("on_previous", Kind::Action),
            ("on_close", Kind::Action),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "MultiSelect",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "Checkbox",
        first: Some("label"),
        props: &[
            ("checked", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Switch",
        first: Some("label"),
        props: &[
            ("checked", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Slider",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("min", Kind::Number),
            ("max", Kind::Number),
            ("step", Kind::Number),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Range",
        first: Some("label"),
        props: &[
            ("low", Kind::Plain),
            ("high", Kind::Plain),
            ("min", Kind::Number),
            ("max", Kind::Number),
            ("step", Kind::Number),
            ("enabled", Kind::Plain),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "MonthPicker",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("enabled", Kind::Plain),
            ("width", Kind::Size),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "NumberField",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("min", Kind::Number),
            ("max", Kind::Number),
            ("step", Kind::Number),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Select",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "ComboBox",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("placeholder", Kind::Text),
            ("enabled", Kind::Plain),
            ("width", Kind::Number),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
            ("on_text", Kind::Send),
            ("on_submit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "Radio",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "Segmented",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("enabled", Kind::Plain),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "Progress",
        first: Some("label"),
        props: &[("value", Kind::Plain)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Spinner",
        first: Some("label"),
        props: &[("size", Kind::Number)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ProgressRing",
        first: Some("label"),
        props: &[("value", Kind::Plain), ("size", Kind::Number)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Skeleton",
        first: None,
        props: &[("width", Kind::Size), ("height", Kind::Number)],
        sends: false,
        bare: true,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "RollingNumber",
        first: Some("text"),
        props: &[("role", Kind::Enum("Typography"))],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Image",
        first: Some("image"),
        props: &[
            ("width", Kind::Number),
            ("height", Kind::Number),
            ("radius", Kind::Number),
            ("label", Kind::Text),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Badge",
        first: Some("text"),
        props: &[("tone", Kind::Enum("BadgeTone"))],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Keybind",
        first: Some("keys"),
        props: &[],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "HoverCard",
        first: None,
        props: &[("label", Kind::Text), ("width", Kind::Number)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "List",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("empty", Kind::Text),
            ("row_height", Kind::Number),
            ("width", Kind::Size),
            ("height", Kind::Size),
            ("selected", Kind::Plain),
            ("on_select", Kind::Send),
            ("on_activate", Kind::Send),
            ("on_move", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Rows,
    },
    Element {
        name: "TextArea",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("placeholder", Kind::Text),
            ("min_lines", Kind::Number),
            ("max_lines", Kind::Number),
            ("error", Kind::Plain),
            ("help", Kind::Text),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Tabs",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("selected", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_select", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Tabs,
    },
    Element {
        name: "Tab",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("value", Kind::Plain),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Accordion",
        first: None,
        props: &[("single", Kind::Plain)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "AccordionSection",
        first: None,
        props: &[
            ("title", Kind::Text),
            ("open", Kind::Plain),
            ("on_toggle", Kind::Send),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Composer",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("placeholder", Kind::Text),
            ("enabled", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_submit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Table",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("empty", Kind::Text),
            ("height", Kind::Number),
            ("selected", Kind::Plain),
            ("sort", Kind::Plain),
            ("on_select", Kind::Send),
            ("on_activate", Kind::Send),
            ("on_sort", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Table,
    },
    Element {
        name: "TableColumn",
        first: Some("label"),
        props: &[
            ("width", Kind::Number),
            ("align", Kind::Enum("Items")),
            ("sortable", Kind::Plain),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Form",
        first: None,
        props: &[
            ("submit", Kind::Text),
            ("on_submit", Kind::Action),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
            ("align", Kind::Enum("Items")),
            ("justify", Kind::Enum("Justify")),
            ("width", Kind::Size),
            ("height", Kind::Size),
            ("style", Kind::Style),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "DropZone",
        first: None,
        props: &[
            ("accepts", Kind::Plain),
            ("on_drop", Kind::Send),
            ("on_hover", Kind::Send),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
            ("align", Kind::Enum("Items")),
            ("justify", Kind::Enum("Justify")),
            ("width", Kind::Size),
            ("height", Kind::Size),
            ("style", Kind::Style),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "CodeEditor",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("readonly", Kind::Plain),
            ("gutter", Kind::Plain),
            ("width", Kind::Size),
            ("height", Kind::Size),
            ("on_change", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Diff",
        first: Some("label"),
        props: &[
            ("before", Kind::Text),
            ("after", Kind::Text),
            ("context", Kind::Number),
            ("empty", Kind::Text),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "DatePicker",
        first: Some("label"),
        props: &[
            ("selected", Kind::Plain),
            ("today", Kind::Plain),
            ("marked", Kind::Plain),
            ("enabled", Kind::Plain),
            ("width", Kind::Size),
            ("on_select", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "MonthView",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("month", Kind::Plain),
            ("selected", Kind::Plain),
            ("today", Kind::Plain),
            ("enabled", Kind::Plain),
            ("height", Kind::Size),
            ("on_select", Kind::Send),
            ("on_day", Kind::Send),
            ("on_more", Kind::Send),
            ("on_navigate", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Rows,
    },
    Element {
        name: "HourGrid",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("first", Kind::Plain),
            ("days", Kind::Number),
            ("now", Kind::Plain),
            ("selected", Kind::Plain),
            ("today", Kind::Plain),
            ("enabled", Kind::Plain),
            ("height", Kind::Size),
            ("on_select", Kind::Send),
            ("on_slot", Kind::Send),
            ("on_move", Kind::Send),
            ("on_create", Kind::Send),
            ("on_navigate", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Rows,
    },
    Element {
        name: "CalendarEvent",
        first: Some("title"),
        props: &[
            ("day", Kind::Plain),
            ("last", Kind::Plain),
            ("start", Kind::Plain),
            ("end", Kind::Plain),
            ("time", Kind::Text),
            ("fixed", Kind::Plain),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ColorPicker",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("swatches", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ColorWell",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("swatches", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Inspector",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("object", Kind::Plain),
            ("empty", Kind::Text),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Group",
        first: None,
        props: &[("label", Kind::Text)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "TextProperty",
        first: Some("label"),
        props: &[
            ("value", Kind::Text),
            ("max", Kind::Number),
            ("description", Kind::Text),
            ("error", Kind::Plain),
            ("readonly", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "NumberProperty",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("min", Kind::Number),
            ("max", Kind::Number),
            ("description", Kind::Text),
            ("error", Kind::Plain),
            ("readonly", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "BoolProperty",
        first: Some("label"),
        props: &[
            ("checked", Kind::Plain),
            ("description", Kind::Text),
            ("error", Kind::Plain),
            ("readonly", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ChoiceProperty",
        first: Some("label"),
        props: &[
            ("options", Kind::Plain),
            ("selected", Kind::Plain),
            ("description", Kind::Text),
            ("error", Kind::Plain),
            ("readonly", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Any,
    },
    Element {
        name: "Avatar",
        first: Some("name"),
        props: &[
            ("size", Kind::Number),
            ("image", Kind::Plain),
            ("status", Kind::Enum("AvatarStatus")),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Avatars",
        first: None,
        props: &[("max", Kind::Number), ("size", Kind::Number)],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Conversation",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("names", Kind::Plain),
            ("max_width", Kind::Number),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Message",
        first: Some("text"),
        props: &[
            ("own", Kind::Plain),
            ("sender", Kind::Text),
            ("at", Kind::Plain),
            ("day", Kind::Text),
            ("time", Kind::Text),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ImageZoom",
        first: Some("image"),
        props: &[
            ("label", Kind::Text),
            ("size", Kind::Plain),
            ("view", Kind::Plain),
            ("max_zoom", Kind::Number),
            ("radius", Kind::Number),
            ("on_change", Kind::Send),
            ("on_commit", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Workspace",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("selected", Kind::Plain),
            ("on_select", Kind::Send),
            ("on_close", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Document",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("icon", Kind::Enum("Icon")),
            ("dirty", Kind::Plain),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Pages",
        first: None,
        props: &[("on_back", Kind::Action)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Rows,
    },
    Element {
        name: "Page",
        first: None,
        props: &[
            ("title", Kind::Text),
            ("gap", Kind::Number),
            ("padding", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Menu",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("enabled", Kind::Plain),
            ("tooltip", Kind::Text),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Menu,
    },
    Element {
        name: "ContextMenu",
        first: None,
        props: &[("enabled", Kind::Plain)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Menu,
    },
    Element {
        name: "Shortcut",
        first: Some("keys"),
        props: &[("enabled", Kind::Plain), ("on_press", Kind::Action)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "SettingsSection",
        first: None,
        props: &[
            ("title", Kind::Text),
            ("detail", Kind::Text),
            ("gap", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "SettingsRow",
        first: None,
        props: &[("title", Kind::Text), ("detail", Kind::Text)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "NavigationRow",
        first: Some("title"),
        props: &[
            ("value", Kind::Text),
            ("enabled", Kind::Plain),
            ("on_press", Kind::Action),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "ShortcutRecorder",
        first: Some("label"),
        props: &[
            ("keys", Kind::Plain),
            ("enabled", Kind::Plain),
            ("on_change", Kind::Send),
            ("on_clear", Kind::Action),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "MenuItem",
        first: Some("label"),
        props: &[
            ("shortcut", Kind::Text),
            ("checked", Kind::Plain),
            ("enabled", Kind::Plain),
            ("danger", Kind::Plain),
            ("on_pick", Kind::Action),
            ("keys", Kind::Text),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Palette",
        first: None,
        props: &[
            ("keys", Kind::Text),
            ("placeholder", Kind::Text),
            ("menus", Kind::Plain),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Menu,
    },
    Element {
        name: "MenuBar",
        first: None,
        props: &[],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::MenuBar,
    },
    Element {
        name: "Sidebar",
        first: None,
        props: &[
            ("title", Kind::Text),
            ("width", Kind::Number),
            ("selected", Kind::Plain),
            ("on_select", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Sidebar,
    },
    Element {
        name: "SidebarSection",
        first: None,
        props: &[("title", Kind::Text)],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Sidebar,
    },
    Element {
        name: "SidebarItem",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("icon", Kind::Enum("Icon")),
            ("pinned", Kind::Plain),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Tree",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("selected", Kind::Plain),
            ("on_select", Kind::Send),
            ("on_activate", Kind::Send),
            ("on_move", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: true,
        holds: Holds::Tree,
    },
    Element {
        name: "TreeBranch",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("value", Kind::Plain),
            ("icon", Kind::Enum("Icon")),
            ("badge", Kind::Text),
            ("enabled", Kind::Plain),
            ("open", Kind::Plain),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Tree,
    },
    Element {
        name: "TreeItem",
        first: Some("label"),
        props: &[
            ("value", Kind::Plain),
            ("icon", Kind::Enum("Icon")),
            ("badge", Kind::Text),
            ("enabled", Kind::Plain),
        ],
        sends: false,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Split",
        first: None,
        props: &[
            ("label", Kind::Text),
            ("ratio", Kind::Number),
            ("vertical", Kind::Plain),
            ("min", Kind::Number),
            ("on_resize", Kind::Send),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Toast",
        first: Some("message"),
        props: &[
            ("undo", Kind::Text),
            ("seconds", Kind::Number),
            ("on_undo", Kind::Action),
            ("on_close", Kind::Action),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Dialog",
        first: None,
        props: &[
            ("title", Kind::Text),
            ("on_close", Kind::Action),
            ("gap", Kind::Number),
        ],
        sends: true,
        bare: false,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Divider",
        first: None,
        props: &[],
        sends: false,
        bare: true,
        infer: false,
        holds: Holds::Any,
    },
    Element {
        name: "Spacer",
        first: None,
        props: &[("size", Kind::Number)],
        sends: false,
        bare: true,
        infer: false,
        holds: Holds::Any,
    },
];

pub const STYLE: Props = &[
    ("fill", Kind::Enum("Token")),
    ("color", Kind::Enum("Token")),
    ("size", Kind::Number),
    ("radius", Kind::Number),
    ("padding", Kind::Number),
    ("opacity", Kind::Number),
];

/// Names people bring from other toolkits.
const ALIASES: &[(&str, &str)] = &[
    ("on_click", "on_press"),
    ("on_change", "on_select"),
    ("on_dismiss", "on_close"),
    ("on_select", "on_pick"),
    ("on_press", "on_pick"),
    ("hint", "tooltip"),
    ("duration", "seconds"),
    ("timeout", "seconds"),
    ("shortcut", "keys"),
    ("hotkey", "keys"),
    ("accelerator", "keys"),
    ("title", "tooltip"),
    ("on_cancel", "on_close"),
    ("on_tap", "on_press"),
    ("on_input", "on_change"),
    ("on_toggle", "on_change"),
    ("spacing", "gap"),
    ("disabled", "enabled"),
    ("background", "fill"),
    ("on", "checked"),
    ("is_on", "checked"),
    ("selected", "checked"),
    ("minimum", "min"),
    ("maximum", "max"),
    ("items", "options"),
    ("choices", "options"),
    ("value", "selected"),
    ("alt", "label"),
    ("on_open", "on_activate"),
    ("progress", "value"),
    ("fraction", "value"),
    ("item_height", "row_height"),
    ("src", "image"),
];

pub fn element(name: &str) -> Option<&'static Element> {
    ELEMENTS.iter().find(|e| e.name == name)
}

pub fn kind(props: Props, name: &str) -> Option<Kind> {
    props.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

pub fn suggest_prop(props: Props, typed: &str) -> Option<&'static str> {
    let alias = ALIASES.iter().find(|(from, _)| *from == typed);
    alias
        .map(|(_, to)| *to)
        .filter(|to| kind(props, to).is_some())
        .or_else(|| closest(typed, props.iter().map(|(n, _)| *n)))
}

/// The nearest name within two edits, or one for very short names.
pub fn closest(typed: &str, names: impl Iterator<Item = &'static str>) -> Option<&'static str> {
    let limit = if typed.len() <= 3 { 1 } else { 2 };
    names
        .map(|name| (edits(typed, name), name))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

/// Edit distance, with a swap of neighbours counted as one edit.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (
        a.to_lowercase().chars().collect(),
        b.to_lowercase().chars().collect(),
    );
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j - 1] + change)
                .min(d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_catch_typos_and_other_toolkits() {
        let button = element("Button").unwrap().props;
        assert_eq!(suggest_prop(button, "on_pres"), Some("on_press"));
        assert_eq!(suggest_prop(button, "onPress"), Some("on_press"));
        assert_eq!(suggest_prop(button, "on_click"), Some("on_press"));
        assert_eq!(suggest_prop(STACK, "gpa"), Some("gap"));
        assert_eq!(suggest_prop(STACK, "spacing"), Some("gap"));
        assert_eq!(suggest_prop(STACK, "toolbar"), None);
        let switch = element("Switch").unwrap().props;
        assert_eq!(suggest_prop(switch, "on"), Some("checked"));
        let slider = element("Slider").unwrap().props;
        assert_eq!(suggest_prop(slider, "minimum"), Some("min"));
        assert_eq!(suggest_prop(slider, "valeu"), Some("value"));
    }
}
