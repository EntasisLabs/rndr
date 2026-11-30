//! Composer: a message field and a round send button in a glass capsule.
//! Enter or the send button submits the draft as [`ComposerSubmitted`] and
//! clears it; an empty or blank draft cannot be sent. Editing, IME and
//! selection belong to the core text field.
use super::*;
use crate::SurfaceAppearance;

/// A message field with a send button.
pub struct Composer;

/// Retained composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposerHandle {
    /// Stable layout root: the capsule.
    pub root: Entity,
    /// Canonical text field.
    pub field: Entity,
    /// Send button.
    pub send: Entity,
}

/// The user sent a message. The composer has cleared its draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerSubmitted {
    /// The composer root.
    pub composer: Entity,
    /// The draft as sent, untrimmed.
    pub text: String,
}
impl Event for ComposerSubmitted {}

#[derive(Clone, Copy)]
struct ComposerParts {
    field: Entity,
    send: Entity,
    icon: Entity,
}
impl Component for ComposerParts {}

#[derive(Clone, Copy)]
struct SendFor(Entity);
impl Component for SendFor {}

const SEND: f32 = 44.0;

impl Composer {
    /// Mount or reconcile by key. `label` names the field for assistive
    /// tech; `placeholder` shows while it is empty. The draft is kept.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        placeholder: &str,
    ) -> Result<ComposerHandle, UiError> {
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let handle = match existing(world, parent, id, Family::Composer)? {
            Some(root) => {
                let p = *world.get::<ComposerParts>(root).ok_or(UiError::Stale)?;
                ComposerHandle {
                    root,
                    field: p.field,
                    send: p.send,
                }
            }
            None => build(world, parent, id)?,
        };
        handle.validate(world)?;
        name(world, handle.field, label);
        world.insert(handle.field, Placeholder::new(placeholder));
        Ok(handle)
    }
}

impl ComposerHandle {
    fn validate(self, world: &World) -> Result<(), UiError> {
        let p = world
            .get::<ComposerParts>(self.root)
            .ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && p.field == self.field
            && p.send == self.send
            && slot(world, self.root, p.field, self.root)
            && slot(world, self.root, p.send, self.root)
            && slot(world, self.root, p.icon, p.send)
            && world.has::<TextField>(p.field);
        valid.then_some(()).ok_or(UiError::Stale)
    }
    /// The current draft.
    pub fn text(self, world: &World) -> Result<String, UiError> {
        self.validate(world)?;
        Ok(world
            .get::<Label>(self.field)
            .map(|l| l.text.clone())
            .unwrap_or_default())
    }
    /// Replace the draft without sending it.
    pub fn set_text(self, world: &mut World, text: &str) -> Result<(), UiError> {
        self.validate(world)?;
        replace_field_text(world, self.field, text);
        Ok(())
    }
    /// Remove the composer.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn build(world: &mut World, parent: Entity, id: UiId) -> Result<ComposerHandle, UiError> {
    let root = root(
        world,
        parent,
        id,
        Family::Composer,
        Layout {
            width: Size::Fill,
            min_height: SEND + 2.0 * Space::X12.points(),
            gap: Space::X8.points(),
            ..Layout::row()
        },
    );
    world.insert(
        root,
        Padding {
            top: Space::X12.points(),
            right: Space::X12.points(),
            bottom: Space::X12.points(),
            left: Space::X24.points(),
        },
    );
    // The send button stays on the last line as the draft grows.
    world.insert(
        root,
        Align {
            justify: Justify::Start,
            items: Items::End,
        },
    );
    world.insert(root, CornerSmoothing::CONTINUOUS);
    world.insert(
        root,
        SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content),
    );
    let field = world.spawn((
        Layout {
            width: Size::Fill,
            min_height: 36.0,
            ..Layout::column()
        },
        Label::new(""),
        TextField,
        Focusable,
    ));
    own(world, root, field, root);
    // Enter sends; Shift+Enter starts a new line, up to six before scrolling.
    world.insert(
        field,
        Prompt {
            submit_on_enter: true,
            max_lines: 6,
            scroll: 0.0,
        },
    );
    world.insert(
        field,
        UiRecipe(UiStyle {
            foreground: Some(Token::Text.into()),
            typography: Some(Typography::Label),
            ..UiStyle::default()
        }),
    );
    let send = world.spawn((box_size(SEND, SEND), Align::center()));
    own(world, root, send, root);
    world.insert(send, Radius(SEND * 0.5));
    world.insert(
        send,
        SurfaceAppearance::glass(
            Material::glass().thickness(4.0).bevel(10.0).roughness(0.2),
            Token::Selected,
        ),
    );
    button(world, send, "rndr-ui:composer-send", send_draft);
    world.insert(send, SendFor(root));
    name(world, send, "Send");
    let icon = world.spawn((
        Layout::column(),
        Label::new(Icon::ArrowUp.scalar().to_string()),
        LabelBox::CONTENT,
        IgnorePointer,
    ));
    own(world, root, icon, send);
    world.insert(root, ComposerParts { field, send, icon });
    Ok(ComposerHandle { root, field, send })
}

/// Send the draft if it has any non-blank text, then clear it.
fn submit(world: &mut World, root: Entity) {
    let Some(p) = world.get::<ComposerParts>(root).copied() else {
        return;
    };
    let text = world
        .get::<Label>(p.field)
        .map(|l| l.text.clone())
        .unwrap_or_default();
    if text.trim().is_empty() || access_details(world, p.field).readonly {
        return;
    }
    replace_field_text(world, p.field, "");
    send(
        world,
        ComposerSubmitted {
            composer: root,
            text,
        },
    );
}

fn send_draft(world: &mut World, button: Entity) {
    if let Some(root) = world.get::<SendFor>(button).map(|s| s.0) {
        submit(world, root);
    }
}

/// Per frame: Enter submits, the send button enables with a draft, focus
/// and colours follow the theme.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    let submitted: Vec<Entity> = events::<Submitted>(world)
        .iter()
        .map(|s| s.entity)
        .collect();
    for root in world.entities_with::<ComposerParts>() {
        let p = *world.get::<ComposerParts>(root).unwrap();
        if (ComposerHandle {
            root,
            field: p.field,
            send: p.send,
        })
        .validate(world)
        .is_err()
        {
            continue;
        }
        if submitted.contains(&p.field) {
            submit(world, root);
        }
        let draft = world
            .get::<Label>(p.field)
            .is_some_and(|l| !l.text.trim().is_empty());
        if let Some(b) = world.get_mut::<Button>(p.send) {
            b.enabled = draft;
        }
        if let Some(r) = world.get::<Rect>(root).copied() {
            world.insert(root, Radius(r.h * 0.5));
        }
        // The keyboard ring marks a focused send button; the field shows
        // its caret.
        if focus == Some(p.send) && visible {
            world.insert(p.send, crate::style::keyboard_focus_ring(&theme));
        } else {
            world.remove::<Border>(p.send);
        }
        world.insert(
            p.icon,
            UiRecipe(UiStyle {
                foreground: Some(if draft { Token::Text } else { Token::Tertiary }.into()),
                typography: Some(Typography::Heading),
                ..UiStyle::default()
            }),
        );
    }
}
