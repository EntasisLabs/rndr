//! `DropZone`: where files dragged in from the desktop land.

use std::path::PathBuf;
use std::rc::Rc;

use rndr_core::{Items, Justify, Size};

use super::{Element, Send, Stack};
use crate::style::{IntoStyle, Style};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// A column that takes files dragged onto it from the desktop. A drop
/// sends `on_drop` with the paths, in the order the platform gave them;
/// with `accepts`, only those with one of its extensions, and nothing when
/// none has one. While files it would take are over it, it has a dashed
/// border in the accent colour, and `on_hover` hears when they come and go.
///
/// The drop goes to the smallest zone under the pointer, so zones can sit
/// inside a larger one. Where the platform gives no point, it goes to the
/// screen's only zone, and to none when there are several.
///
/// A drop needs a pointer, so give the same files another way in too: a
/// button that asks [`Cx::pick_file`](crate::Cx::pick_file).
///
/// ```
/// # use rndr_kit::{view, View};
/// # use std::path::PathBuf;
/// #[derive(Clone)]
/// enum Act { Add(Vec<PathBuf>), Over(bool), Browse }
///
/// #[view]
/// fn uploads(over: bool) -> View<Act> {
///     DropZone {
///         accepts: ["png", "jpg"],
///         on_drop: Add,
///         on_hover: Over,
///         padding: 24,
///         hint: Text(if over { "Let go to add them" } else { "Drop images here" }),
///         browse: Button("Choose…", on_press = Browse),
///     }
/// }
/// # let _ = uploads(false);
/// ```
#[derive(Clone)]
pub struct DropZone<Action> {
    pub(crate) stack: Stack<Action>,
    pub(crate) accepts: Vec<String>,
    pub(crate) on_drop: Option<Send<Vec<PathBuf>, Action>>,
    pub(crate) on_hover: Option<Send<bool, Action>>,
}
impl<Action> Default for DropZone<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> DropZone<Action> {
    /// A zone that fills its width and takes any file.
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
                style: Style::new(),
                slots: Vec::new(),
            },
            accepts: Vec::new(),
            on_drop: None,
            on_hover: None,
        }
    }
    /// The extensions it takes, without the dot, in any case: `["png"]`
    /// takes `a.PNG`. Empty, the default, takes any file.
    pub fn accepts<S: AsRef<str>>(mut self, extensions: impl IntoIterator<Item = S>) -> Self {
        self.accepts = extensions
            .into_iter()
            .map(|e| e.as_ref().trim_start_matches('.').to_ascii_lowercase())
            .collect();
        self
    }
    /// Sent with the files dropped on it that it takes.
    pub fn on_drop(mut self, send: impl Fn(Vec<PathBuf>) -> Action + 'static) -> Self {
        self.on_drop = Some(Rc::new(send));
        self
    }
    /// Sent `true` when files it takes come over it, and `false` when they
    /// leave, are dropped, or the drag is called off.
    pub fn on_hover(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.on_hover = Some(Rc::new(send));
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
    /// Append a child under a name that is unique in this zone.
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
    /// Whether it takes the file at `path`.
    pub(crate) fn takes(accepts: &[String], path: &std::path::Path) -> bool {
        accepts.is_empty()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| accepts.iter().any(|a| a.eq_ignore_ascii_case(e)))
    }
}
impl<Action> IntoView<Action> for DropZone<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::DropZone(self))
    }
}
