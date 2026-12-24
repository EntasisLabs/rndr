//! A multi-line text field: notes, descriptions, longer messages.
//!
//! Enter inserts a newline. The field is at least `min_lines` tall, grows
//! with wrapped text up to `max_lines`, then scrolls to keep the caret in
//! view. Editing, undo, clipboard and IME are core's [`Prompt`] on a
//! [`TextField`]; listen for [`TextChanged`] on [`TextAreaHandle::field`].
use super::*;

/// A multi-line text field.
pub struct TextArea;

/// What a [`TextArea`] shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TextAreaProps {
    /// Accessible name ("Description").
    pub label: String,
    /// Shown while the field is empty.
    pub placeholder: String,
    /// Height in lines while short. At least 1.
    pub min_lines: u32,
    /// Lines it grows to before scrolling. At least `min_lines`.
    pub max_lines: u32,
}
impl TextAreaProps {
    /// Three lines tall, growing to eight.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            placeholder: String::new(),
            min_lines: 3,
            max_lines: 8,
        }
    }
    /// Same field with placeholder text.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }
    /// Same field with its height range in lines.
    pub fn lines(mut self, min: u32, max: u32) -> Self {
        self.min_lines = min;
        self.max_lines = max;
        self
    }
    fn range(&self) -> (u32, u32) {
        let min = self.min_lines.max(1);
        (min, self.max_lines.max(min))
    }
}

/// Retained text area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextAreaHandle {
    /// Stable layout root: the field's chrome.
    pub root: Entity,
    /// The editable field. [`TextChanged`] names this entity.
    pub field: Entity,
}

#[derive(Clone, Copy, Debug)]
struct Parts {
    field: Entity,
    min_lines: u32,
}
impl Component for Parts {}

impl TextArea {
    /// Mount or reconcile by key. The draft is kept across remounts.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: TextAreaProps,
    ) -> Result<TextAreaHandle, UiError> {
        if props.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let (min_lines, max_lines) = props.range();
        let root = match existing(world, parent, id, Family::TextArea)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::TextArea,
                    Layout {
                        width: Size::Fill,
                        ..Layout::column()
                    },
                );
                world.insert(
                    root,
                    // The field keeps its own text inset; this only frames it.
                    Padding {
                        top: Space::X4.points(),
                        right: Space::X4.points(),
                        bottom: Space::X4.points(),
                        left: Space::X4.points(),
                    },
                );
                let field = world.spawn((
                    Layout {
                        width: Size::Fill,
                        ..Layout::column()
                    },
                    Label::new(""),
                    TextField,
                    Focusable,
                ));
                own(world, root, field, root);
                world.insert(
                    field,
                    UiRecipe(UiStyle {
                        foreground: Some(Token::Text.into()),
                        typography: Some(Typography::Label),
                        ..UiStyle::default()
                    }),
                );
                world.insert(root, Parts { field, min_lines });
                root
            }
        };
        let mut parts = *world.get::<Parts>(root).ok_or(UiError::Stale)?;
        let handle = TextAreaHandle {
            root,
            field: parts.field,
        };
        handle.validate(world)?;
        parts.min_lines = min_lines;
        world.insert(root, parts);
        let scroll = world.get::<Prompt>(parts.field).map_or(0.0, |p| p.scroll);
        world.insert(
            parts.field,
            Prompt {
                submit_on_enter: false,
                max_lines,
                scroll,
            },
        );
        world.insert(parts.field, Placeholder::new(&props.placeholder));
        name(world, parts.field, props.label.trim());
        Ok(handle)
    }
}

impl TextAreaHandle {
    fn validate(self, world: &World) -> Result<(), UiError> {
        let ok = world
            .get::<Parts>(self.root)
            .is_some_and(|p| p.field == self.field)
            && slot(world, self.root, self.field, self.root)
            && world.has::<TextField>(self.field);
        ok.then_some(()).ok_or(UiError::Stale)
    }
    /// The current text.
    pub fn text(self, world: &World) -> Result<String, UiError> {
        self.validate(world)?;
        Ok(world
            .get::<Label>(self.field)
            .map(|l| l.text.clone())
            .unwrap_or_default())
    }
    /// Replace the text, as an edit the user can undo.
    pub fn set_text(self, world: &mut World, text: &str) -> Result<(), UiError> {
        self.validate(world)?;
        replace_field_text(world, self.field, text);
        Ok(())
    }
    /// Remove the text area.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

/// Size the field to its minimum lines and draw its chrome and focus ring,
/// in the danger colour while the field is [`rndr_core::Invalid`].
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let line = {
        let style = theme.typography(Typography::Label);
        style.size * style.line_height.unwrap_or(1.25)
    };
    for root in world.entities_with::<Parts>() {
        let p = *world.get::<Parts>(root).unwrap();
        if !world.is_alive(p.field) {
            continue;
        }
        let min = line * p.min_lines as f32;
        if let Some(layout) = world.get_mut::<Layout>(p.field) {
            if layout.min_height != min {
                layout.min_height = min;
            }
        }
        let focused = focus == Some(p.field);
        // A field marked invalid keeps the danger colour, focused or not.
        let invalid = world.has::<rndr_core::Invalid>(p.field);
        world.insert(root, theme.color(Token::Text).with_alpha(0.05));
        world.insert(
            root,
            Border {
                color: match (invalid, focused) {
                    (true, _) => theme.color(Token::DangerStroke),
                    (false, true) => theme.color(Token::Focus),
                    (false, false) => theme.color(Token::Text).with_alpha(0.14),
                },
                width: if focused { 2.0 } else { 1.0 },
            },
        );
        world.insert(root, Radius(theme.radius(crate::RadiusRole::Input) + 4.0));
        world.insert(root, CornerSmoothing::CONTINUOUS);
    }
}
