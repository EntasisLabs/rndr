//! Segmented control: a few mutually exclusive options in a capsule, with a
//! lighter pill that glides to the selected one. It shares `RadioGroup`'s
//! contract (selection props, option identities, [`SelectionChange`]
//! requests the host accepts by mounting again) and its accessibility: a
//! radio group, one Tab stop, arrow keys that move and request.
use super::*;
use crate::selection::{
    ChangeHandler, OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue,
    MAX_OPTIONS,
};
use crate::SurfaceAppearance;

/// Mutually exclusive options in a glass capsule.
pub struct SegmentedControl;

/// Retained segmented control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentedHandle {
    /// Stable root: the capsule and accessible radio group.
    pub root: Entity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    id: OptionId,
    row: Entity,
    label: Entity,
}

#[derive(Clone)]
struct SegmentedState {
    props: SelectionProps,
    options: Vec<SelectOption>,
    selected: Option<OptionId>,
    requested: Option<OptionId>,
    /// Absolute layer under the segments, holding the pill. Absolute
    /// children paint after in-flow ones, so both layers are absolute and
    /// paint in child order.
    under: Entity,
    /// Absolute layer that hugs the segments; the capsule takes its size.
    list: Entity,
    pill: Entity,
    segments: Vec<Segment>,
}
impl Component for SegmentedState {}

#[derive(Clone, Copy)]
struct SegmentOf {
    control: Entity,
    id: OptionId,
}
impl Component for SegmentOf {}

/// Capsule padding around the segments.
const INSET: f32 = 6.0;

impl SegmentedControl {
    /// Mount or reconcile by key with the host's accepted `selected` value.
    /// The capsule sizes to its segments one frame after they lay out.
    /// Changing which options exist, or their order, rebuilds the segments.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: SelectionProps,
        options: &[SelectOption],
        selected: Option<OptionId>,
    ) -> Result<SegmentedHandle, UiError> {
        let mut seen = Vec::new();
        let valid = !props.label.trim().is_empty()
            && !options.is_empty()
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
        let root = match existing(world, parent, id, Family::Segmented)? {
            Some(root) => root,
            None => build(world, parent, id)?,
        };
        let handle = SegmentedHandle { root };
        let mut state = handle.state(world)?;
        let same = state.options.len() == options.len()
            && state.options.iter().zip(options).all(|(a, b)| a.id == b.id);
        if !same {
            for s in std::mem::take(&mut state.segments) {
                let mut owned = vec![s.row];
                let mut i = 0;
                while i < owned.len() {
                    owned.extend(children_of(world, owned[i]));
                    i += 1;
                }
                forget_interaction_targets(world, &owned);
                despawn(world, s.row);
            }
            for option in options {
                state
                    .segments
                    .push(build_segment(world, root, state.list, option)?);
            }
        }
        for (s, option) in state.segments.iter().zip(options) {
            world.get_mut::<Label>(s.label).unwrap().text = option.label.clone();
            name(world, s.row, &option.label);
            if option.enabled {
                world.remove::<ControlDisabled>(s.row);
            } else {
                world.insert(s.row, ControlDisabled);
            }
        }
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
        Ok(handle)
    }
}

impl SegmentedHandle {
    fn state(self, world: &World) -> Result<SegmentedState, UiError> {
        let s = world
            .get::<SegmentedState>(self.root)
            .ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && slot(world, self.root, s.under, self.root)
            && slot(world, self.root, s.list, self.root)
            && slot(world, self.root, s.pill, s.under)
            && s.segments
                .iter()
                .all(|g| slot(world, self.root, g.row, s.list));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// The accepted selection.
    pub fn selected(self, world: &World) -> Result<Option<OptionId>, UiError> {
        Ok(self.state(world)?.selected)
    }
    /// The segment for an option: focus it, or read its rect.
    pub fn option(self, world: &World, id: OptionId) -> Result<Option<Entity>, UiError> {
        Ok(self
            .state(world)?
            .segments
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.row))
    }
    /// Remove the control.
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

fn build(world: &mut World, parent: Entity, id: UiId) -> Result<Entity, UiError> {
    let root = root(world, parent, id, Family::Segmented, box_size(0.0, 0.0));
    world.insert(root, CornerSmoothing::CONTINUOUS);
    world.insert(
        root,
        SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content),
    );
    let under = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute::fill(0.0),
    ));
    own(world, root, under, root);
    let list = world.spawn((
        Layout {
            width: Size::Hug,
            height: Size::Hug,
            padding: INSET,
            gap: Space::X2.points(),
            ..Layout::row()
        },
        absolute(0.0, 0.0),
    ));
    own(world, root, list, root);
    let pill = world.spawn((
        box_size(0.0, 0.0),
        absolute(0.0, 0.0),
        CornerSmoothing::CONTINUOUS,
        SurfaceAppearance::glass(
            Material::glass().thickness(4.0).bevel(10.0).roughness(0.2),
            Token::Selected,
        ),
        motion::LayoutMotion(motion::Spring::SNAPPY.into()),
    ));
    world.insert(pill, Hidden);
    own(world, root, pill, under);
    world.insert(
        root,
        SegmentedState {
            props: SelectionProps::new("Segmented control"),
            options: Vec::new(),
            selected: None,
            requested: None,
            under,
            list,
            pill,
            segments: Vec::new(),
        },
    );
    Ok(root)
}

fn build_segment(
    world: &mut World,
    control: Entity,
    list: Entity,
    option: &SelectOption,
) -> Result<Segment, UiError> {
    let row = world.spawn((Layout {
        width: Size::Hug,
        min_height: 40.0,
        min_width: 72.0,
        ..Layout::row()
    },));
    own(world, control, row, list);
    world.insert(row, Align::center());
    button(world, row, "rndr-ui:segment", activate);
    world.insert(row, Focusable);
    world.insert(row, KeyNavigation(navigate));
    world.insert(
        row,
        SegmentOf {
            control,
            id: option.id,
        },
    );
    let label = crate::text(world, row, &option.label, Typography::Label)?;
    world.insert(label, Owned(control));
    world.get_mut::<Layout>(label).unwrap().width = Size::Hug;
    world.insert(
        label,
        LabelBox {
            inset_x: 20.0,
            inset_y: 2.0,
            min_height: 0.0,
        },
    );
    world.get_mut::<Label>(label).unwrap().overflow = TextOverflow::Visible;
    Ok(Segment {
        id: option.id,
        row,
        label,
    })
}

fn request(world: &mut World, control: Entity, id: OptionId) {
    let Some(s) = world.get::<SegmentedState>(control).cloned() else {
        return;
    };
    let allowed =
        s.props.enabled && !s.props.readonly && s.options.iter().any(|o| o.id == id && o.enabled);
    if !allowed || s.requested == Some(id) {
        return;
    }
    world.get_mut::<SegmentedState>(control).unwrap().requested = Some(id);
    let value = SelectionValue::Selected(vec![id]);
    if let Some(h) = world.get::<ChangeHandler>(control).copied() {
        (h.0)(world, control, &value);
    } else {
        send(world, SelectionChange { control, value });
    }
}

fn activate(world: &mut World, row: Entity) {
    if let Some(o) = world.get::<SegmentOf>(row).copied() {
        request(world, o.control, o.id);
    }
}

/// Left/Up and Right/Down move to the previous or next enabled segment,
/// wrapping, and request it; Home and End go to the ends.
fn navigate(world: &mut World, row: Entity, key: &KeyEvent) -> bool {
    let Some(o) = world.get::<SegmentOf>(row).copied() else {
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
    let Some(s) = world.get::<SegmentedState>(o.control).cloned() else {
        return false;
    };
    let enabled: Vec<_> = s
        .segments
        .iter()
        .filter(|g| s.options.iter().any(|op| op.id == g.id && op.enabled))
        .copied()
        .collect();
    let Some(at) = enabled.iter().position(|g| g.row == row) else {
        return true;
    };
    let n = enabled.len();
    let next = match k {
        NamedKey::Home => 0,
        NamedKey::End => n - 1,
        NamedKey::ArrowUp | NamedKey::ArrowLeft => (at + n - 1) % n,
        _ => (at + 1) % n,
    };
    request_focus(world, enabled[next].row);
    request(world, o.control, enabled[next].id);
    true
}

/// Per frame: capsule size from its segments, the pill on the selected
/// segment, roving Tab stop, accessibility and colours.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    for root in world.entities_with::<SegmentedState>() {
        let Ok(s) = (SegmentedHandle { root }).state(world) else {
            continue;
        };
        if let Some(list) = world.get::<Rect>(s.list).copied() {
            world.insert(root, box_size(list.w, list.h));
            world.insert(root, Radius(list.h * 0.5));
        }
        if world.has::<rndr_core::Invalid>(root) {
            world.insert(
                root,
                Border {
                    color: theme.color(Token::DangerStroke),
                    width: 1.0,
                },
            );
        } else {
            world.remove::<Border>(root);
        }
        let enabled = |id: OptionId| s.options.iter().any(|o| o.id == id && o.enabled);
        let stop = s
            .selected
            .filter(|id| enabled(*id))
            .or_else(|| s.options.iter().find(|o| o.enabled).map(|o| o.id));
        for g in &s.segments {
            let on = s.selected == Some(g.id);
            world.insert(g.row, TabStop(Some(g.id) == stop));
            world.insert(g.row, access(AccessRole::RadioButton, Some(on)));
            world.insert(g.row, SelectedState(on));
            let available = access_details(world, g.row).activate;
            if focus == Some(g.row) && visible {
                world.insert(g.row, crate::style::keyboard_focus_ring(&theme));
            } else {
                world.remove::<Border>(g.row);
            }
            if let Some(r) = world.get::<Rect>(g.row).copied() {
                world.insert(g.row, Radius(r.h * 0.5));
            }
            world.insert(
                g.label,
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
        let target = s
            .selected
            .and_then(|id| s.segments.iter().find(|g| g.id == id))
            .and_then(|g| world.get::<Rect>(g.row).copied())
            .zip(world.get::<Rect>(s.under).copied())
            .filter(|(r, _)| r.w > 0.0 && r.h > 0.0);
        match target {
            Some((r, under)) => {
                world.insert(s.pill, absolute(r.x - under.x, r.y - under.y));
                world.insert(s.pill, box_size(r.w, r.h));
                world.insert(s.pill, Radius(r.h * 0.5));
                world.remove::<Hidden>(s.pill);
            }
            None => world.insert(s.pill, Hidden),
        }
    }
}
