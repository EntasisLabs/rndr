//! Avatars: a person or agent as a circle with initials, an optional photo
//! and a status dot, plus an overlapping group with a "+N" overflow chip.
//!
//! The tint comes from a hash of the name, so a person keeps their colour
//! across screens and sessions. A photo covers the initials once its texture
//! has decoded; until then, or if it never loads, the initials show. Colours
//! are theme tones at low alpha, resolved every frame, so avatars read on
//! glass and solid surfaces alike. None of them takes input.
use super::*;

/// A person or agent: initials, an optional photo and a status dot.
pub struct Avatar;
/// Overlapping avatars with a "+N" chip for the rest.
pub struct AvatarGroup;

/// Presence shown as a dot on an [`Avatar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarStatus {
    /// Available.
    Online,
    /// Idle or away.
    Away,
    /// Do not disturb.
    Busy,
    /// Not connected.
    Offline,
}
impl AvatarStatus {
    fn word(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Away => "away",
            Self::Busy => "busy",
            Self::Offline => "offline",
        }
    }
    fn token(self) -> Token {
        match self {
            Self::Online => Token::SuccessText,
            Self::Away => Token::WarningText,
            Self::Busy => Token::DangerText,
            Self::Offline => Token::Secondary,
        }
    }
}

/// What an [`Avatar`] shows.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarProps {
    /// Full name: the accessible name, the source of the initials and the tint.
    pub name: String,
    /// Diameter in logical points. Clamped to 16–128.
    pub size: f32,
    /// Texture id of a photo, as for [`ImageView`]. Initials show until it loads.
    pub image: Option<u64>,
    /// Presence dot.
    pub status: Option<AvatarStatus>,
}
impl AvatarProps {
    /// A 32-point avatar with initials only.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            size: 32.0,
            image: None,
            status: None,
        }
    }
    /// Same avatar at `points` across.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// Same avatar with a photo.
    pub fn image(mut self, texture: u64) -> Self {
        self.image = Some(texture);
        self
    }
    /// Same avatar with a presence dot.
    pub fn status(mut self, status: AvatarStatus) -> Self {
        self.status = Some(status);
        self
    }
    fn diameter(&self) -> f32 {
        if self.size.is_finite() {
            self.size.clamp(16.0, 128.0)
        } else {
            32.0
        }
    }
    fn spoken(&self) -> String {
        match self.status {
            Some(s) => format!("{}, {}", self.name.trim(), s.word()),
            None => self.name.trim().to_string(),
        }
    }
}

/// Retained avatar or avatar group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AvatarHandle {
    /// Stable layout root.
    pub root: Entity,
}

/// Up to two initials: the first letters of the first and last words.
pub(crate) fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
    };
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one).unwrap_or_default(),
        [a, .., b] => format!(
            "{}{}",
            first(a).unwrap_or_default(),
            first(b).unwrap_or_default()
        ),
    }
}

/// A stable tone for `name` (FNV-1a over its trimmed, lowercased bytes).
fn tone(name: &str) -> Token {
    const TONES: [Token; 5] = [
        Token::Accent,
        Token::InfoText,
        Token::SuccessText,
        Token::WarningText,
        Token::DangerText,
    ];
    let mut h: u32 = 0x811c_9dc5;
    for b in name.trim().to_lowercase().bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    TONES[(h % TONES.len() as u32) as usize]
}

#[derive(Clone, Debug)]
struct Face {
    props: AvatarProps,
    label: Entity,
    status: Option<Entity>,
    /// Ring that separates overlapping faces in a group.
    ringed: bool,
}

#[derive(Clone, Debug)]
enum Piece {
    Single,
    Group { more: Option<Entity> },
}
#[derive(Clone, Debug)]
struct AvatarState(Piece);
impl Component for AvatarState {}
impl Component for Face {}

/// A face under `parent`, owned by `root`.
fn face(world: &mut World, root: Entity, parent: Entity, props: &AvatarProps) -> Entity {
    let d = props.diameter();
    let e = world.spawn((box_size(d, d), Align::center()));
    own(world, root, e, parent);
    face_parts(world, root, e, props, true);
    e
}

/// Initials, photo and status dot on face `e`, owned by `root`.
fn face_parts(world: &mut World, root: Entity, e: Entity, props: &AvatarProps, ringed: bool) {
    let d = props.diameter();
    world.insert(e, Radius(d * 0.5));
    let label = world.spawn((
        Layout {
            width: Size::Hug,
            ..Layout::column()
        },
        Label::new(initials(&props.name)).overflow(TextOverflow::Visible),
        LabelBox::CONTENT,
        IgnorePointer,
    ));
    own(world, root, label, e);
    if let Some(texture) = props.image {
        let photo = world.spawn((
            box_size(d, d),
            Absolute::fill(0.0),
            ImageView {
                radius: d * 0.5,
                ..ImageView::new(texture)
            },
            IgnorePointer,
        ));
        own(world, root, photo, e);
    }
    let status = props.status.map(|_| {
        let dot = (d * 0.3).max(8.0);
        let s = world.spawn((
            box_size(dot, dot),
            Absolute {
                right: Some(0.0),
                bottom: Some(0.0),
                ..Absolute::default()
            },
            IgnorePointer,
        ));
        world.insert(s, Radius(dot * 0.5));
        own(world, root, s, e);
        s
    });
    world.insert(
        e,
        Face {
            props: props.clone(),
            label,
            status,
            ringed,
        },
    );
}

fn clear_children(world: &mut World, root: Entity) {
    for child in children_of(world, root) {
        if world.get::<Owned>(child) == Some(&Owned(root)) {
            forget_interaction_targets(world, &[child]);
            despawn(world, child);
        }
    }
}

impl Avatar {
    /// Mount or reconcile by key. The name must not be blank.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: AvatarProps,
    ) -> Result<AvatarHandle, UiError> {
        if props.name.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let d = props.diameter();
        let root = match existing(world, parent, id, Family::Avatar)? {
            Some(root) => {
                clear_children(world, root);
                root
            }
            None => root(world, parent, id, Family::Avatar, Layout::column()),
        };
        // The root is the face itself.
        world.insert(root, box_size(d, d));
        world.insert(root, Align::center());
        world.remove::<Face>(root);
        face_parts(world, root, root, &props, false);
        world.insert(root, AvatarState(Piece::Single));
        name(world, root, &props.spoken());
        world.insert(root, AccessMark(AccessRole::Image));
        Ok(AvatarHandle { root })
    }
}

impl AvatarGroup {
    /// Mount or reconcile by key. Shows up to `max` faces (at least one)
    /// overlapping left to right, then a "+N" chip for the rest. Every face
    /// is `size` across. The group reads as "Ana, Ben and 3 others".
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        people: &[AvatarProps],
        max: usize,
        size: f32,
    ) -> Result<AvatarHandle, UiError> {
        if people.is_empty() || people.iter().any(|p| p.name.trim().is_empty()) {
            return Err(UiError::InvalidProps);
        }
        let d = AvatarProps::new("x").size(size).diameter();
        let shown = people.len().min(max.max(1));
        let rest = people.len() - shown;
        let slots = shown + usize::from(rest > 0);
        let step = d * 0.8;
        let width = d + step * (slots as f32 - 1.0);
        let root = match existing(world, parent, id, Family::AvatarGroup)? {
            Some(root) => {
                clear_children(world, root);
                root
            }
            None => root(world, parent, id, Family::AvatarGroup, Layout::column()),
        };
        world.insert(root, box_size(width, d));
        for (i, person) in people.iter().take(shown).enumerate() {
            let props = AvatarProps {
                size: d,
                ..person.clone()
            };
            let e = face(world, root, root, &props);
            world.insert(
                e,
                Absolute {
                    left: Some(step * i as f32),
                    top: Some(0.0),
                    ..Absolute::default()
                },
            );
        }
        let more = (rest > 0).then(|| {
            let chip = world.spawn((box_size(d, d), Align::center()));
            own(world, root, chip, root);
            world.insert(chip, Radius(d * 0.5));
            world.insert(
                chip,
                Absolute {
                    left: Some(step * shown as f32),
                    top: Some(0.0),
                    ..Absolute::default()
                },
            );
            let label = world.spawn((
                Layout {
                    width: Size::Hug,
                    ..Layout::column()
                },
                Label::new(format!("+{rest}")).overflow(TextOverflow::Visible),
                LabelBox::CONTENT,
                IgnorePointer,
            ));
            own(world, root, label, chip);
            chip
        });
        world.insert(root, AvatarState(Piece::Group { more }));
        let names: Vec<&str> = people.iter().take(shown).map(|p| p.name.trim()).collect();
        let spoken = match (names.as_slice(), rest) {
            ([one], 0) => one.to_string(),
            (_, 0) => {
                let (last, head) = names.split_last().unwrap();
                format!("{} and {last}", head.join(", "))
            }
            (_, 1) => format!("{} and 1 other", names.join(", ")),
            (_, n) => format!("{} and {n} others", names.join(", ")),
        };
        name(world, root, &spoken);
        world.insert(root, AccessMark(AccessRole::Image));
        Ok(AvatarHandle { root })
    }
}

impl AvatarHandle {
    /// Destroy every owned entity.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<AvatarState>(self.root) {
            return Err(UiError::Stale);
        }
        super::destroy(world, self.root);
        Ok(())
    }
}

/// `tone` laid over `base` at `amount`, opaque: a face must hide whatever
/// overlaps behind it in a group.
fn over(base: Color, tone: Color, amount: f32) -> Color {
    let mix = |a: f32, b: f32| a + (b - a) * amount;
    Color::rgb(
        // design-lint: Interpolate the avatar tint and the surface supplied by the theme.
        mix(base.r, tone.r),
        mix(base.g, tone.g),
        mix(base.b, tone.b),
    )
}

/// Resolve tints, initials type and status colours from the theme.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let base = theme.color(Token::Content);
    // A light hairline edge separates overlapping faces on glass or solid.
    let edge = theme.color(Token::Text).with_alpha(0.28);
    for e in world.entities_with::<Face>() {
        let f = world.get::<Face>(e).cloned().unwrap();
        let d = f.props.diameter();
        let token = tone(&f.props.name);
        world.insert(e, over(base, theme.color(token), 0.32));
        if f.ringed {
            world.insert(
                e,
                Border {
                    color: edge,
                    width: 1.5,
                },
            );
        }
        let mut style = theme.typography(Typography::Label);
        style.size = (d * 0.4).max(8.0);
        style.weight = 600;
        style.line_height = Some(1.0);
        if world.get::<TextStyle>(f.label) != Some(&style) {
            world.insert(f.label, style);
        }
        world.insert(
            f.label,
            UiRecipe(UiStyle {
                foreground: Some(token.into()),
                ..UiStyle::default()
            }),
        );
        if let (Some(dot), Some(status)) = (f.status, f.props.status) {
            world.insert(dot, theme.color(status.token()));
            world.insert(
                dot,
                Border {
                    color: base,
                    width: 2.0,
                },
            );
        }
    }
    for root in world.entities_with::<AvatarState>() {
        let Some(AvatarState(Piece::Group {
            more: Some(chip), ..
        })) = world.get::<AvatarState>(root).cloned()
        else {
            continue;
        };
        world.insert(chip, over(base, theme.color(Token::Text), 0.14));
        world.insert(
            chip,
            Border {
                color: edge,
                width: 1.5,
            },
        );
        if let Some(label) = children_of(world, chip).first().copied() {
            world.insert(
                label,
                UiRecipe(UiStyle {
                    foreground: Some(Token::Secondary.into()),
                    typography: Some(Typography::Caption),
                    ..UiStyle::default()
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_the_first_and_last_words() {
        assert_eq!(initials("Ana Lima"), "AL");
        assert_eq!(initials("  ana maria de lima "), "AL");
        assert_eq!(initials("Medousa"), "M");
        assert_eq!(initials("élodie"), "É");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn tone_is_stable_and_ignores_case_and_padding() {
        assert_eq!(tone("Ana Lima"), tone("  ana lima "));
    }
}
