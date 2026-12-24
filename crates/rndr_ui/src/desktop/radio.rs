//! Inline single choice: a radio group. It shares the selection family's
//! props, option identities and change contract with `SingleSelect`, so a
//! host handles both the same way: user input requests a value through
//! [`SelectionChange`] (or a [`ChangeHandler`]), and the host re-mounts with
//! the value it accepts.
use super::*;
use crate::selection::{
    ChangeHandler, OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue,
    MAX_OPTIONS,
};

/// A labelled set of mutually exclusive options shown inline.
pub struct RadioGroup;

/// Retained radio group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadioHandle {
    /// Stable root: the accessible radio group.
    pub root: Entity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RadioRow {
    id: OptionId,
    row: Entity,
    ring: Entity,
    dot: Entity,
    label: Entity,
}

#[derive(Clone)]
struct RadioState {
    props: SelectionProps,
    options: Vec<SelectOption>,
    selected: Option<OptionId>,
    /// Last value requested by user input, so repeated input is not resent.
    requested: Option<OptionId>,
    heading: Entity,
    rows: Vec<RadioRow>,
}
impl Component for RadioState {}

/// On each row: the group it belongs to.
#[derive(Clone, Copy)]
struct RadioOwner {
    group: Entity,
    id: OptionId,
}
impl Component for RadioOwner {}

const RING: f32 = 18.0;
const DOT: f32 = 8.0;

impl RadioGroup {
    /// Mount or reconcile by key with the host's accepted `selected` value. A
    /// stale identity shows as no selection. Changing which options exist, or
    /// their order, rebuilds the rows.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: SelectionProps,
        options: &[SelectOption],
        selected: Option<OptionId>,
    ) -> Result<RadioHandle, UiError> {
        let mut seen = Vec::new();
        let valid = !props.label.trim().is_empty()
            && options.len() <= MAX_OPTIONS
            && options.iter().all(|o| {
                let fresh = !seen.contains(&o.id);
                seen.push(o.id);
                fresh && !o.label.trim().is_empty()
            });
        if !valid {
            return Err(UiError::InvalidProps);
        }
        let selected = selected.filter(|s| options.iter().any(|o| o.id == *s));
        let root = match existing(world, parent, id, Family::Radio)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Radio,
                    Layout {
                        width: Size::Fill,
                        gap: Space::X4.points(),
                        ..Layout::column()
                    },
                );
                let heading = crate::text(world, root, &props.label, Typography::Label)?;
                world.insert(heading, Owned(root));
                world.insert(
                    root,
                    RadioState {
                        props: props.clone(),
                        options: Vec::new(),
                        selected,
                        requested: selected,
                        heading,
                        rows: Vec::new(),
                    },
                );
                root
            }
        };
        let handle = RadioHandle { root };
        let mut state = handle.state(world)?;
        let same = state.options.len() == options.len()
            && state.options.iter().zip(options).all(|(a, b)| a.id == b.id);
        if !same {
            for r in std::mem::take(&mut state.rows) {
                let mut owned = vec![r.row];
                let mut i = 0;
                while i < owned.len() {
                    owned.extend(children_of(world, owned[i]));
                    i += 1;
                }
                forget_interaction_targets(world, &owned);
                despawn(world, r.row);
            }
            for option in options {
                state.rows.push(build_row(world, root, option)?);
            }
        }
        for (r, option) in state.rows.iter().zip(options) {
            world.get_mut::<Label>(r.label).unwrap().text = option.label.clone();
            name(world, r.row, &option.label);
            if option.enabled {
                world.remove::<ControlDisabled>(r.row);
            } else {
                world.insert(r.row, ControlDisabled);
            }
        }
        world.get_mut::<Label>(state.heading).unwrap().text = props.label.clone();
        world.insert(
            root,
            Semantics {
                name: Some(props.label.clone()),
                description: props.description.clone(),
                readonly: props.readonly,
            },
        );
        world.insert(root, access(AccessRole::RadioGroup, None));
        if props.enabled {
            world.remove::<ControlDisabled>(root);
        } else {
            world.insert(root, ControlDisabled);
        }
        state.props = props;
        state.options = options.to_vec();
        state.selected = selected;
        state.requested = selected;
        world.insert(root, state);
        rove(world, root);
        Ok(handle)
    }
}

impl RadioHandle {
    fn state(self, world: &World) -> Result<RadioState, UiError> {
        let s = world.get::<RadioState>(self.root).ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && slot(world, self.root, s.heading, self.root)
            && s.rows
                .iter()
                .all(|r| slot(world, self.root, r.row, self.root));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// The accepted selection.
    pub fn selected(self, world: &World) -> Result<Option<OptionId>, UiError> {
        Ok(self.state(world)?.selected)
    }
    /// The row for an option: focus it, or read its rect.
    pub fn option(self, world: &World, id: OptionId) -> Result<Option<Entity>, UiError> {
        Ok(self
            .state(world)?
            .rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.row))
    }
    /// Remove the group and its rows.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn access(role: AccessRole, checked: Option<bool>) -> SelectionAccess {
    SelectionAccess {
        role,
        checked,
        expanded: None,
        multiselect: false,
        controls: None,
        labelled_by: None,
        active_descendant: None,
    }
}

fn build_row(world: &mut World, group: Entity, option: &SelectOption) -> Result<RadioRow, UiError> {
    let row = world.spawn((Layout {
        width: Size::Fill,
        gap: Space::X8.points(),
        padding: Space::X4.points(),
        min_height: 32.0,
        ..Layout::row()
    },));
    own(world, group, row, group);
    world.insert(row, Align::center());
    world.insert(row, Radius(Corner::FocusGap.points()));
    button(world, row, "rndr-ui:radio", activate);
    world.insert(row, Focusable);
    world.insert(row, KeyNavigation(navigate));
    world.insert(
        row,
        RadioOwner {
            group,
            id: option.id,
        },
    );
    let ring = world.spawn((box_size(RING, RING), Radius(RING * 0.5)));
    own(world, group, ring, row);
    world.insert(ring, Align::center());
    let dot = world.spawn((box_size(DOT, DOT), Radius(DOT * 0.5)));
    own(world, group, dot, ring);
    let label = crate::text(world, row, &option.label, Typography::Label)?;
    world.insert(label, Owned(group));
    Ok(RadioRow {
        id: option.id,
        row,
        ring,
        dot,
        label,
    })
}

/// One Tab stop: the selected option, else the first enabled one.
fn rove(world: &mut World, group: Entity) {
    let Some(s) = world.get::<RadioState>(group).cloned() else {
        return;
    };
    let enabled = |id: OptionId| s.options.iter().any(|o| o.id == id && o.enabled);
    let stop = s
        .selected
        .filter(|id| enabled(*id))
        .or_else(|| s.options.iter().find(|o| o.enabled).map(|o| o.id));
    for r in &s.rows {
        world.insert(r.row, TabStop(Some(r.id) == stop));
    }
}

/// Request `id` from user input, unless it is already requested or the
/// group cannot change.
fn request(world: &mut World, group: Entity, id: OptionId) {
    let Some(s) = world.get::<RadioState>(group).cloned() else {
        return;
    };
    let allowed =
        s.props.enabled && !s.props.readonly && s.options.iter().any(|o| o.id == id && o.enabled);
    if !allowed || s.requested == Some(id) {
        return;
    }
    world.get_mut::<RadioState>(group).unwrap().requested = Some(id);
    let value = SelectionValue::Selected(vec![id]);
    if let Some(h) = world.get::<ChangeHandler>(group).copied() {
        (h.0)(world, group, &value);
    } else {
        send(
            world,
            SelectionChange {
                control: group,
                value,
            },
        );
    }
}

fn activate(world: &mut World, row: Entity) {
    if let Some(o) = world.get::<RadioOwner>(row).copied() {
        request(world, o.group, o.id);
    }
}

/// Arrow keys move focus to the previous or next enabled option, wrapping,
/// and request it; Home and End go to the ends.
fn navigate(world: &mut World, row: Entity, key: &KeyEvent) -> bool {
    let Some(o) = world.get::<RadioOwner>(row).copied() else {
        return false;
    };
    let LogicalKey::Named(
        k @ (NamedKey::ArrowUp
        | NamedKey::ArrowDown
        | NamedKey::ArrowLeft
        | NamedKey::ArrowRight
        | NamedKey::Home
        | NamedKey::End),
    ) = key.logical
    else {
        return false;
    };
    if key.released || key.synthetic {
        return !key.released;
    }
    let Some(s) = world.get::<RadioState>(o.group).cloned() else {
        return false;
    };
    let enabled: Vec<_> = s
        .rows
        .iter()
        .filter(|r| s.options.iter().any(|op| op.id == r.id && op.enabled))
        .copied()
        .collect();
    let Some(at) = enabled.iter().position(|r| r.row == row) else {
        return true;
    };
    let n = enabled.len();
    let next = match k {
        NamedKey::Home => 0,
        NamedKey::End => n - 1,
        NamedKey::ArrowUp | NamedKey::ArrowLeft => (at + n - 1) % n,
        _ => (at + 1) % n,
    };
    let target = enabled[next];
    request_focus(world, target.row);
    request(world, o.group, target.id);
    true
}

/// Per frame: rings, dots and labels from the theme, focus and hover.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let ink = theme.color(Token::Text);
    let hover = world.resource::<Input>().and_then(|input| {
        let [x, y] = input.pointer.position;
        hit_test(world, x, y)
    });
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    let seconds = crate::style::interaction_duration(world).map(|d| d.as_secs_f32());
    for group in world.entities_with::<RadioState>() {
        let Ok(s) = (RadioHandle { root: group }).state(world) else {
            continue;
        };
        rove(world, group);
        let invalid = world.has::<rndr_core::Invalid>(group);
        for r in &s.rows {
            let on = s.selected == Some(r.id);
            let available = access_details(world, r.row).activate;
            world.insert(r.row, access(AccessRole::RadioButton, Some(on)));
            world.insert(r.row, SelectedState(on));
            let hovered =
                available && hover.is_some_and(|e| e == r.row || ancestor_is(world, e, r.row));
            world.insert(
                r.row,
                if hovered {
                    ink.with_alpha(0.06)
                } else {
                    Color::TRANSPARENT
                },
            );
            if focus == Some(r.row) && visible {
                world.insert(r.row, crate::style::keyboard_focus_ring(&theme));
            } else {
                world.remove::<Border>(r.row);
            }
            let tone = if !available {
                theme.color(Token::Disabled)
            } else if on {
                theme.color(Token::Accent)
            } else if invalid {
                theme.color(Token::DangerStroke)
            } else {
                ink.with_alpha(0.45)
            };
            world.insert(r.ring, Color::TRANSPARENT);
            world.insert(
                r.ring,
                Border {
                    color: tone,
                    width: if on { 2.0 } else { 1.5 },
                },
            );
            world.insert(r.dot, tone);
            // The dot grows in and out with the interaction duration.
            let scale = if on { 1.0 } else { 0.0 };
            if motion::target(world, r.dot, motion::Prop::Scale) != Some(scale) {
                match seconds {
                    Some(t) if motion::target(world, r.dot, motion::Prop::Scale).is_some() => {
                        motion::animate(
                            world,
                            r.dot,
                            motion::Prop::Scale,
                            scale,
                            motion::Curve::tween(t, motion::Easing::EaseOut),
                        )
                    }
                    _ => motion::set(world, r.dot, motion::Prop::Scale, scale),
                }
            }
            world.insert(
                r.label,
                UiRecipe(UiStyle {
                    foreground: Some(
                        if available {
                            Token::Text
                        } else {
                            Token::Disabled
                        }
                        .into(),
                    ),
                    typography: Some(Typography::Label),
                    ..UiStyle::default()
                }),
            );
        }
    }
}

fn ancestor_is(world: &World, mut e: Entity, target: Entity) -> bool {
    for _ in 0..8 {
        match world.get::<Parent>(e) {
            Some(p) if p.entity == target => return true,
            Some(p) => e = p.entity,
            None => return false,
        }
    }
    false
}
