//! Small display pieces: badges and keyboard-shortcut chips. Colours
//! are theme ink at low alpha, resolved every frame, so they read on glass and
//! solid surfaces alike. None of them takes input.
use super::*;

/// A short capsule label: a status, a count, a tag.
pub struct Badge;
/// A keyboard shortcut drawn as one chip per key.
pub struct Keybind;

/// Colour family of a [`Badge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeTone {
    /// Quiet ink.
    #[default]
    Neutral,
    /// The theme accent.
    Accent,
    /// Informational.
    Info,
    /// Done or healthy.
    Success,
    /// Needs attention.
    Warning,
    /// Failed or destructive.
    Danger,
}

/// Retained display piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayHandle {
    /// Stable layout root.
    pub root: Entity,
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Badge { tone: BadgeTone, label: Entity },
    Keybind { keys: Vec<Entity> },
}
#[derive(Clone, Debug)]
struct DisplayState(Piece);
impl Component for DisplayState {}

impl Badge {
    /// Mount or reconcile by key. The text is also the accessible name.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        text: &str,
        tone: BadgeTone,
    ) -> Result<DisplayHandle, UiError> {
        if text.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Badge)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Badge,
                    Layout {
                        width: Size::Hug,
                        ..Layout::row()
                    },
                );
                let label = crate::text(world, root, text, Typography::Caption)?;
                world.insert(label, Owned(root));
                world.get_mut::<Layout>(label).unwrap().width = Size::Hug;
                world.insert(
                    label,
                    LabelBox {
                        inset_x: 8.0,
                        inset_y: 1.0,
                        min_height: 0.0,
                    },
                );
                world.get_mut::<Label>(label).unwrap().overflow = TextOverflow::Visible;
                world.insert(root, DisplayState(Piece::Badge { tone, label }));
                root
            }
        };
        let handle = DisplayHandle { root };
        let Piece::Badge { label, .. } = handle.piece(world)? else {
            return Err(UiError::Stale);
        };
        world.insert(root, DisplayState(Piece::Badge { tone, label }));
        world.get_mut::<Label>(label).unwrap().text = text.into();
        name(world, root, text);
        world.insert(root, AccessMark(AccessRole::Label));
        Ok(handle)
    }
}

impl Keybind {
    /// Mount or reconcile by key. `keys` are shown in order, one chip each,
    /// such as `["⌘", "K"]` or `["Ctrl", "Shift", "P"]`. The accessible name
    /// spells out symbols ("Command K").
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        keys: &[&str],
    ) -> Result<DisplayHandle, UiError> {
        if keys.is_empty() || keys.iter().any(|k| k.trim().is_empty()) {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Keybind)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Keybind,
                    Layout {
                        width: Size::Hug,
                        gap: Space::X4.points(),
                        ..Layout::row()
                    },
                );
                world.insert(root, DisplayState(Piece::Keybind { keys: Vec::new() }));
                root
            }
        };
        let handle = DisplayHandle { root };
        let Piece::Keybind { keys: old } = handle.piece(world)? else {
            return Err(UiError::Stale);
        };
        // Chips are cheap and own nothing else: rebuild when the count changes.
        let chips = if old.len() == keys.len() {
            old
        } else {
            for chip in old {
                forget_interaction_targets(world, &[chip]);
                despawn(world, chip);
            }
            let mut chips = Vec::new();
            for key in keys {
                let chip = world.spawn((Layout {
                    width: Size::Hug,
                    min_width: 20.0,
                    ..Layout::row()
                },));
                own(world, root, chip, root);
                world.insert(chip, Radius(Corner::ControlFace.points()));
                world.insert(chip, CornerSmoothing::CONTINUOUS);
                world.insert(chip, Align::center());
                let label = crate::text(world, chip, key, Typography::Caption)?;
                world.insert(label, Owned(root));
                world.get_mut::<Layout>(label).unwrap().width = Size::Hug;
                world.insert(
                    label,
                    LabelBox {
                        inset_x: 5.0,
                        inset_y: 1.0,
                        min_height: 0.0,
                    },
                );
                chips.push(chip);
            }
            chips
        };
        for (chip, key) in chips.iter().zip(keys) {
            if let Some(label) = children_of(world, *chip).first().copied() {
                if let Some(l) = world.get_mut::<Label>(label) {
                    l.text = (*key).into();
                }
            }
        }
        world.insert(root, DisplayState(Piece::Keybind { keys: chips }));
        let spoken: Vec<&str> = keys.iter().map(|k| spoken_key(k)).collect();
        name(world, root, &spoken.join(" "));
        world.insert(root, AccessMark(AccessRole::Label));
        Ok(handle)
    }
}

/// Words for the shortcut symbols screen readers do not read well.
fn spoken_key(key: &str) -> &str {
    match key.trim() {
        "⌘" => "Command",
        "⇧" => "Shift",
        "⌥" => "Option",
        "⌃" => "Control",
        "↵" | "⏎" | "↩" => "Return",
        "⌫" => "Delete",
        "⌦" => "Forward Delete",
        "⎋" => "Escape",
        "⇥" => "Tab",
        "↑" => "Up",
        "↓" => "Down",
        "←" => "Left",
        "→" => "Right",
        "␣" => "Space",
        other => other,
    }
}

impl DisplayHandle {
    fn piece(self, world: &World) -> Result<Piece, UiError> {
        let s = world.get::<DisplayState>(self.root).ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && match &s.0 {
                Piece::Badge { label, .. } => {
                    world.get::<Parent>(*label).map(|p| p.entity) == Some(self.root)
                        && world.has::<Label>(*label)
                }
                Piece::Keybind { keys } => {
                    keys.iter().all(|k| slot(world, self.root, *k, self.root))
                }
            };
        valid.then(|| s.0.clone()).ok_or(UiError::Stale)
    }
    /// Remove the piece.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.piece(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

/// Per frame: theme colours.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let ink = theme.color(Token::Text);
    let ink_style = |token: Token| {
        UiRecipe(UiStyle {
            foreground: Some(token.into()),
            typography: Some(Typography::Caption),
            ..UiStyle::default()
        })
    };
    for root in world.entities_with::<DisplayState>() {
        let Ok(piece) = (DisplayHandle { root }).piece(world) else {
            continue;
        };
        match piece {
            Piece::Badge { tone, label } => {
                let token = match tone {
                    BadgeTone::Neutral => Token::Text,
                    BadgeTone::Accent => Token::Accent,
                    BadgeTone::Info => Token::InfoText,
                    BadgeTone::Success => Token::SuccessText,
                    BadgeTone::Warning => Token::WarningText,
                    BadgeTone::Danger => Token::DangerText,
                };
                let tint = if tone == BadgeTone::Neutral {
                    0.10
                } else {
                    0.18
                };
                world.insert(root, theme.color(token).with_alpha(tint));
                world.insert(label, ink_style(token));
                // A capsule at whatever height the text lays out to.
                if let Some(r) = world.get::<Rect>(root).copied() {
                    world.insert(root, Radius(r.h * 0.5));
                }
            }
            Piece::Keybind { keys } => {
                for chip in keys {
                    world.insert(chip, ink.with_alpha(0.08));
                    world.insert(
                        chip,
                        Border {
                            color: ink.with_alpha(0.16),
                            width: 1.0,
                        },
                    );
                    if let Some(label) = children_of(world, chip).first().copied() {
                        world.insert(label, ink_style(Token::Secondary));
                    }
                }
            }
        }
    }
}
