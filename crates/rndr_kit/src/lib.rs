//! Declarative views for rndr.
//!
//! A screen is a struct. Its [`view`](macro@view) describes what is on screen,
//! and its [`handle`](UiConsumer::handle) changes the struct when something
//! happens. Events are plain values of an action enum. Work that takes time,
//! such as loading a file or waiting before a search, is asked for on the
//! [`Cx`] that `handle` is given, and comes back to `handle` as an action.
//!
//! ```
//! use rndr_kit::{view, Cx, UiConsumer, View};
//!
//! #[derive(Default)]
//! struct Counter {
//!     count: i32,
//! }
//!
//! #[derive(Clone, Debug, PartialEq)]
//! enum CounterAction {
//!     Add(i32),
//!     Reset,
//! }
//!
//! impl UiConsumer for Counter {
//!     type Action = CounterAction;
//!
//!     #[view]
//!     fn view(&self) -> View<CounterAction> {
//!         Column {
//!             gap: 8,
//!             value: Text("Count: {self.count}"),
//!             buttons: Row {
//!                 gap: 4,
//!                 add: Button("Add 5", on_press = Add(5)),
//!                 reset: if self.count != 0 {
//!                     Button("Reset", on_press = Reset)
//!                 },
//!             },
//!         }
//!     }
//!
//!     fn handle(&mut self, action: CounterAction, _: &mut Cx<Self>) {
//!         match action {
//!             CounterAction::Add(by) => self.count += by,
//!             CounterAction::Reset => self.count = 0,
//!         }
//!     }
//! }
//!
//! let mut counter = Counter::default();
//! let action = counter.view().press("buttons/add").unwrap();
//! assert_eq!(action, CounterAction::Add(5));
//! counter.handle(action, &mut Cx::new());
//! assert!(counter.view().press("buttons/reset").is_some());
//! ```
//!
//! [`mount`] puts a screen in a [`World`](rndr_core::World) and keeps it there.
#![deny(missing_docs)]

mod appearance;
mod diff;
mod effects;
mod element;
mod harness;
mod keys;
mod list;
mod mount;
mod outline;
mod reorder;
#[cfg(feature = "desktop")]
mod shell;
mod style;
mod surface;
mod tree;

pub use appearance::Appearance;
pub use effects::{Ask, Cx, Sink, Stopped};
pub use element::ComboBox;
pub use element::{Accordion, AccordionSection, Composer};
pub use element::{
    Avatar, Avatars, BoolProperty, Button, Checkbox, ChoiceProperty, CodeEditor, ColorPicker,
    ColorWell, Column, ContextMenu, Conversation, DatePicker, Dialog, Diff, Divider, Document,
    DropZone, Form, Group, Image, ImageId, ImageSource, ImageZoom, Inspector, IntoFraction,
    IntoImage, IntoText, List, Menu, MenuBar, MenuItem, Message, NumberField, NumberProperty, Page,
    Pages, Palette, Progress, Radio, Row, Scroll, Segmented, Select, Shortcut, Sidebar,
    SidebarItem, SidebarSection, Slider, Sort, Spacer, Spinner, Split, Switch, Tab, Table,
    TableColumn, Tabs, Text, TextArea, TextField, TextProperty, Toast, Tree, TreeBranch, TreeItem,
    Workspace,
};
pub use element::{Badge, HoverCard, Keybind};
pub use element::{CalendarEvent, CalendarSlot, CalendarSpan, EventMove, HourGrid, MonthView};
pub use element::{Callout, Card, IconButton, Sheet, Toolbar};
pub use element::{Canvas, PointerEvent, PointerKind};
pub use element::{FindBar, MultiSelect, SearchField};
pub use element::{FlipAxis, FlipCard, PageTransition, SplitFlap};
pub use element::{IntoKeys, NavigationRow, SettingsRow, SettingsSection, ShortcutRecorder};
pub use element::{MonthPicker, Range};
pub use element::{ProgressRing, RollingNumber, Skeleton};
pub use harness::{Harness, ScriptError, Side};
pub use mount::Problem;
pub use reorder::{Move, Place, TreeMove};
pub use rndr_core::Color;
pub use rndr_core::{
    FileDialog, FileDialogKind, FileFilter, Icon, Items, Justify, PointerButton, Size,
};
pub use rndr_kit_macros::view;
pub use rndr_ui::BadgeTone;
pub use rndr_ui::{controls::ButtonVariant, Token, Typography};
pub use rndr_ui::{sheet::SheetEdge, Feedback};
pub use rndr_ui::{AvatarStatus, CalendarDate, ZoomPan};
#[cfg(feature = "desktop")]
pub use shell::{run, Shell};
pub use style::{IntoStyle, Style};
pub use surface::{entity, mount, problems, screen, update};
pub use tree::{FromKey, IntoKey, IntoView, Key, Rows, UiComponent, UiConsumer, View};

/// A held event argument, once per event. `#[view]` calls this instead of
/// `clone` so ids that are `Copy` don't trip clippy in the app's code.
#[doc(hidden)]
pub fn again<T: Clone>(held: &T) -> T {
    held.clone()
}

/// The README's examples, compiled and run as doc tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
