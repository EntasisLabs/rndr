//! Retained desktop controls and settings compositions. All input goes through UiPlugin.
mod accordion;
mod avatar;
mod calendar;
mod color_picker;
mod combo;
mod composer;
mod conversation;
mod display;
mod image_zoom;
mod previews;
mod segmented;
pub(crate) use combo::drive as combo_drive;
pub use combo::{ComboBox, ComboBoxChanged, ComboBoxHandle, ComboOption};
pub(crate) use previews::{
    capture_escape as previews_escape, drive as previews_drive, place as previews_place,
};
pub use previews::{HoverCard, HoverCardHandle, ToastHandle, ToastStack, ToastStackHandle};
mod feedback;
mod radio;
mod rolling;
mod shortcut;
mod sidebar;
mod text_area;
use crate::lifecycle::{find_keyed_child, require_layout_parent};
use crate::{Corner, Space, Token, Typography, UiError, UiId, UiRecipe, UiStyle, UiTheme};
pub(crate) use accordion::sync as accordion_sync;
pub use accordion::{Accordion, AccordionHandle, AccordionSection, AccordionToggled};
pub(crate) use avatar::sync as avatar_sync;
pub use avatar::{Avatar, AvatarGroup, AvatarHandle, AvatarProps, AvatarStatus};
pub(crate) use calendar::{
    claims as calendar_claims, drive as calendar_drive, sync as calendar_sync,
};
pub use calendar::{
    CalendarDate, CalendarDragged, CalendarItem, CalendarPick, CalendarPicked, HourGrid,
    HourHandle, HourProps, MonthHandle, MonthPicker, MonthProps, MonthView,
};
pub(crate) use color_picker::{
    claims as color_picker_claims, drive as color_picker_drive, sync as color_picker_sync,
};
pub use color_picker::{
    color_hex, parse_color_hex, ColorChanged, ColorPicker, ColorPickerHandle, ColorPickerProps,
    ColorWell, ColorWellHandle, Hsv,
};
pub(crate) use composer::sync as composer_sync;
pub use composer::{Composer, ComposerHandle, ComposerSubmitted};
pub(crate) use conversation::sync as conversation_sync;
pub use conversation::{Conversation, ConversationHandle, ConversationMessage, ConversationProps};
pub(crate) use display::sync as display_sync;
pub use display::{Badge, BadgeTone, DisplayHandle, Keybind};
pub(crate) use feedback::sync as feedback_sync;
pub use feedback::{FeedbackHandle, ProgressBar, ProgressRing, Skeleton, Spinner};
pub(crate) use image_zoom::{
    claims as image_zoom_claims, drive as image_zoom_drive, sync as image_zoom_sync,
    wheel as image_zoom_wheel,
};
pub use image_zoom::{ImageZoom, ImageZoomHandle, ImageZoomProps, ZoomChanged, ZoomPan};
pub(crate) use radio::sync as radio_sync;
pub use radio::{RadioGroup, RadioHandle};
use rndr_core::*;
pub(crate) use rolling::sync as rolling_sync;
pub use rolling::{RollingNumber, RollingNumberHandle};
pub(crate) use segmented::sync as segmented_sync;
pub use segmented::{SegmentedControl, SegmentedHandle};
pub(crate) use shortcut::sync as shortcut_sync;
pub use shortcut::{ShortcutRecorded, ShortcutRecorder, ShortcutRecorderHandle};
pub(crate) use sidebar::sync as sidebar_sync;
pub use sidebar::{Sidebar, SidebarHandle, SidebarItem, SidebarProps, SidebarSection};
pub(crate) use text_area::sync as text_area_sync;
pub use text_area::{TextArea, TextAreaHandle, TextAreaProps};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Combo,
    Switch,
    Search,
    Row,
    Section,
    Sidebar,
    Progress,
    Ring,
    Skeleton,
    Badge,
    Keybind,
    Radio,
    Accordion,
    Segmented,
    Composer,
    Rolling,
    Avatar,
    AvatarGroup,
    Shortcut,
    TextArea,
    ColorPicker,
    ColorWell,
    ImageZoom,
    MonthPicker,
    MonthView,
    HourGrid,
    Conversation,
}
#[derive(Clone, Copy)]
struct Keyed(UiId, Family);
impl Component for Keyed {}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Owned(Entity);
impl Component for Owned {}

pub(crate) fn key_at(world: &World, e: Entity) -> Option<UiId> {
    world.get::<Keyed>(e).map(|k| k.0)
}
pub(crate) fn owns_entity(world: &World, e: Entity) -> bool {
    world.has::<Owned>(e)
}

fn existing(
    world: &World,
    parent: Entity,
    id: UiId,
    family: Family,
) -> Result<Option<Entity>, UiError> {
    require_layout_parent(world, parent)?;
    let entity = find_keyed_child(world, parent, id);
    if entity.is_some_and(|e| !world.get::<Keyed>(e).is_some_and(|k| k.1 == family)) {
        return Err(UiError::IdentityConflict);
    }
    Ok(entity)
}
fn root(world: &mut World, parent: Entity, id: UiId, family: Family, layout: Layout) -> Entity {
    let root = world.spawn((layout, Keyed(id, family)));
    world.insert(root, Owned(root));
    set_parent(world, root, parent);
    root
}
fn own(world: &mut World, root: Entity, child: Entity, parent: Entity) {
    world.insert(child, Owned(root));
    set_parent(world, child, parent);
}
fn slot(world: &World, root: Entity, e: Entity, parent: Entity) -> bool {
    world.get::<Owned>(e) == Some(&Owned(root))
        && world.has::<Layout>(e)
        && world.get::<Parent>(e).map(|p| p.entity) == Some(parent)
}
fn destroy(world: &mut World, root: Entity) {
    fn walk(world: &mut World, root: Entity, e: Entity, owned: &mut Vec<Entity>) {
        owned.push(e);
        for child in children_of(world, e) {
            if world.get::<Owned>(child) == Some(&Owned(root)) {
                walk(world, root, child, owned);
            } else {
                world.remove::<Parent>(child);
                world
                    .get_mut::<Children>(e)
                    .unwrap()
                    .list
                    .retain(|id| *id != child);
            }
        }
    }
    let mut owned = Vec::new();
    walk(world, root, root, &mut owned);
    forget_interaction_targets(world, &owned);
    despawn(world, root);
}
fn name(world: &mut World, e: Entity, title: &str) {
    if let Some(semantics) = world.get_mut::<Semantics>(e) {
        semantics.name = Some(title.into());
    } else {
        world.insert(
            e,
            Semantics {
                name: Some(title.into()),
                ..Default::default()
            },
        );
    }
}
fn set_hidden(world: &mut World, e: Entity, hidden: bool) {
    if hidden {
        world.insert(e, Hidden);
    } else {
        world.remove::<Hidden>(e);
    }
}
fn button(world: &mut World, e: Entity, action: &str, handler: fn(&mut World, Entity)) {
    world.insert(e, Button::new(action));
    world.insert(e, ReleaseActivation);
    world.insert(e, ActivationHandler(handler));
}
fn absolute(left: f32, top: f32) -> Absolute {
    Absolute {
        left: Some(left),
        top: Some(top),
        ..Default::default()
    }
}
fn box_size(w: f32, h: f32) -> Layout {
    Layout {
        width: Size::Px(w),
        height: Size::Px(h),
        ..Layout::column()
    }
}
fn recipe(world: &mut World, e: Entity, token: Token, corner: Option<Corner>) {
    world.insert(
        e,
        UiRecipe(UiStyle {
            background: Some(token.into()),
            corner,
            ..Default::default()
        }),
    );
}
fn ring(world: &mut World, e: Entity, theme: &UiTheme, token: Token) {
    let focused = world.resource::<Focus>().and_then(|f| f.entity) == Some(e);
    let border = if focused && crate::style::focus_visible(world) {
        crate::style::keyboard_focus_ring(theme)
    } else {
        Border {
            color: theme.color(token),
            width: 1.0,
        }
    };
    world.insert(e, border);
}

/// An on/off control with pointer, keyboard, and assistive-technology activation.
pub struct Switch;
/// Retained switch target. The visible row label can be separate; always supply a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchHandle {
    /// Stable interaction entity.
    pub root: Entity,
}
#[derive(Clone, Copy)]
struct SwitchState {
    checked: bool,
    track: Entity,
    thumb: Entity,
}
impl Component for SwitchState {}

/// User toggled a switch. Programmatic updates are silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchChanged {
    /// Switch that changed.
    pub entity: Entity,
    /// New on/off value.
    pub checked: bool,
}
impl Event for SwitchChanged {}
impl Switch {
    /// Mount or reconcile a switch by key. Use `SwitchChanged` to update the app's model.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        checked: bool,
        enabled: bool,
    ) -> Result<SwitchHandle, UiError> {
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let root = if let Some(root) = existing(world, parent, id, Family::Switch)? {
            SwitchHandle { root }.state(world)?;
            root
        } else {
            // Capsules: each corner is half its height.
            let (root_h, track_h, thumb_h) = (36.0, 24.0, 18.0);
            let root = root(world, parent, id, Family::Switch, box_size(52.0, root_h));
            let track = world.spawn((
                box_size(46.0, track_h),
                absolute(3.0, 6.0),
                Radius(track_h * 0.5),
            ));
            own(world, root, track, root);
            let thumb = world.spawn((
                box_size(thumb_h, thumb_h),
                absolute(3.0, 3.0),
                Radius(thumb_h * 0.5),
            ));
            own(world, root, thumb, track);
            world.insert(root, Radius(root_h * 0.5));
            button(world, root, "rndr-ui:switch", toggle);
            world.insert(
                root,
                SwitchState {
                    checked,
                    track,
                    thumb,
                },
            );
            root
        };
        name(world, root, label);
        world.get_mut::<Button>(root).ok_or(UiError::Stale)?.enabled = enabled;
        set_checked(world, root, checked);
        Ok(SwitchHandle { root })
    }
}
impl SwitchHandle {
    fn state(self, world: &World) -> Result<SwitchState, UiError> {
        world
            .get::<SwitchState>(self.root)
            .copied()
            .filter(|s| {
                world.has::<Layout>(self.root)
                    && world.has::<Button>(self.root)
                    && slot(world, self.root, s.track, self.root)
                    && slot(world, self.root, s.thumb, s.track)
            })
            .ok_or(UiError::Stale)
    }
    /// Read the current value.
    pub fn checked(self, world: &World) -> Result<bool, UiError> {
        Ok(self.state(world)?.checked)
    }
    /// Set the current value silently, without replacing the focus target.
    pub fn set_checked(self, world: &mut World, checked: bool) -> Result<(), UiError> {
        self.state(world)?;
        set_checked(world, self.root, checked);
        Ok(())
    }
    /// Remove owned chrome; detach borrowed children.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}
fn set_checked(world: &mut World, root: Entity, checked: bool) {
    world.get_mut::<SwitchState>(root).unwrap().checked = checked;
    world.insert(
        root,
        SelectionAccess {
            role: AccessRole::Switch,
            checked: Some(checked),
            expanded: None,
            multiselect: false,
            controls: None,
            labelled_by: None,
            active_descendant: None,
        },
    );
}
fn toggle(world: &mut World, entity: Entity) {
    let Ok(state) = (SwitchHandle { root: entity }).state(world) else {
        return;
    };
    set_checked(world, entity, !state.checked);
    send(
        world,
        SwitchChanged {
            entity,
            checked: !state.checked,
        },
    );
}

/// Single-line search recipe over the canonical TextField and a clear action.
pub struct SearchField;
/// Stable search entities. Draft input, IME, selection and submission belong to core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchHandle {
    /// Layout surface, suitable for a Toolbar or standalone use.
    pub root: Entity,
    /// Canonical TextField. Filter `TextChanged` and `Submitted` by this entity.
    pub field: Entity,
    /// Clear button (enabled when there is an editable, nonempty query).
    pub clear: Entity,
}
#[derive(Clone, Copy)]
struct SearchParts {
    icon: Entity,
    icon_slot: Entity,
    field: Entity,
    clear: Entity,
    clear_slot: Entity,
    clear_icon: Entity,
}
impl Component for SearchParts {}
#[derive(Clone, Copy)]
struct ClearFor(Entity);
#[derive(Clone, Copy)]
struct SearchFor(Entity);
impl Component for SearchFor {}
impl Component for ClearFor {}
const SEARCH_MIN_WIDTH: f32 = 148.0;
pub(crate) fn search_min_width(world: &World, root: Entity) -> Option<f32> {
    let parts = world.get::<SearchParts>(root)?;
    SearchHandle {
        root,
        field: parts.field,
        clear: parts.clear,
    }
    .validate(world)
    .ok()?;
    let layout = world.get::<Layout>(root)?;
    Some(layout.min_width.max(match layout.width {
        Size::Px(width) => width,
        _ => SEARCH_MIN_WIDTH,
    }))
}
impl SearchField {
    /// Mount or update the name and placeholder without rewriting the query.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        placeholder: &str,
    ) -> Result<SearchHandle, UiError> {
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let handle = if let Some(root) = existing(world, parent, id, Family::Search)? {
            let parts = *world.get::<SearchParts>(root).ok_or(UiError::Stale)?;
            let handle = SearchHandle {
                root,
                field: parts.field,
                clear: parts.clear,
            };
            handle.validate(world)?;
            handle
        } else {
            let root = root(
                world,
                parent,
                id,
                Family::Search,
                Layout {
                    width: Size::Fill,
                    min_width: SEARCH_MIN_WIDTH,
                    min_height: 36.0,
                    padding: Space::X4.points(),
                    gap: Space::X4.points(),
                    ..Layout::row()
                },
            );
            world.insert(root, UiRecipe(UiStyle::foreground_backing()));
            let icon_slot = world.spawn((box_size(28.0, 28.0), Align::center()));
            own(world, root, icon_slot, root);
            let icon = world.spawn((
                Layout::column(),
                Label::new(Icon::Search.scalar().to_string()),
                LabelBox::CONTENT,
            ));
            own(world, root, icon, icon_slot);
            let field = world.spawn((
                Layout {
                    width: Size::Fill,
                    min_height: 36.0,
                    ..Layout::column()
                },
                Label::new(""),
                TextField,
                Focusable,
                AccessMark(AccessRole::SearchInput),
            ));
            own(world, root, field, root);
            world.insert(field, SearchFor(root));
            world.insert(field, FieldTransactions(search_transaction));
            // Reserve this space even when the action isn't applicable: the
            // text field and its caret must not reflow on the first keystroke.
            let clear_slot = world.spawn((box_size(28.0, 28.0),));
            own(world, root, clear_slot, root);
            let clear = world.spawn((box_size(28.0, 28.0), Align::center()));
            own(world, root, clear, clear_slot);
            let clear_icon = world.spawn((
                Layout::column(),
                Label::new(Icon::X.scalar().to_string()),
                LabelBox::CONTENT,
                IgnorePointer,
            ));
            own(world, root, clear_icon, clear);
            world.insert(clear, ClearFor(root));
            button(world, clear, "rndr-ui:clear-search", clear_search);
            world.get_mut::<Button>(clear).unwrap().enabled = false;
            world.insert(clear, Hidden);
            world.insert(
                root,
                Align {
                    items: Items::Center,
                    ..Default::default()
                },
            );
            world.insert(field, Radius(Corner::Control.points()));
            name(world, clear, "Clear search");
            for entity in [icon, field, clear_icon] {
                world.insert(
                    entity,
                    UiRecipe(UiStyle {
                        foreground: Some(
                            if entity == field {
                                Token::Text
                            } else {
                                Token::Secondary
                            }
                            .into(),
                        ),
                        ..Default::default()
                    }),
                );
            }
            world.insert(
                root,
                SearchParts {
                    icon,
                    icon_slot,
                    field,
                    clear,
                    clear_slot,
                    clear_icon,
                },
            );
            SearchHandle { root, field, clear }
        };
        name(world, handle.field, label);
        world.insert(handle.field, Placeholder::new(placeholder));
        Ok(handle)
    }
}
impl SearchHandle {
    fn validate(self, world: &World) -> Result<(), UiError> {
        let parts = world.get::<SearchParts>(self.root).ok_or(UiError::Stale)?;
        if !world.has::<Layout>(self.root)
            || parts.field != self.field
            || parts.clear != self.clear
            || ![
                (parts.icon_slot, self.root),
                (parts.icon, parts.icon_slot),
                (parts.field, self.root),
                (parts.clear_slot, self.root),
                (parts.clear, parts.clear_slot),
                (parts.clear_icon, parts.clear),
            ]
            .into_iter()
            .all(|(e, parent)| slot(world, self.root, e, parent))
            || ![parts.icon, parts.field, parts.clear_icon]
                .into_iter()
                .all(|e| world.has::<Label>(e))
            || !world.has::<TextField>(self.field)
            || !world.has::<Button>(self.clear)
        {
            return Err(UiError::Stale);
        }
        Ok(())
    }
    /// Read the current draft.
    pub fn query(self, world: &World) -> Result<&str, UiError> {
        self.validate(world)?;
        Ok(&world.get::<Label>(self.field).unwrap().text)
    }
    /// Replace the draft silently. A changed value resets local editing history.
    pub fn set_query(self, world: &mut World, query: &str) -> Result<(), UiError> {
        if self.query(world)? != query {
            replace_field_text(world, self.field, query);
        }
        sync_clear(world, self);
        Ok(())
    }
    /// Remove owned field and chrome; detach borrowed children.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy(world, self.root);
        Ok(())
    }
}
fn sync_clear(world: &mut World, handle: SearchHandle) {
    let access = access_details(world, handle.field);
    let can_clear =
        access.focus && !access.readonly && handle.query(world).is_ok_and(|q| !q.is_empty());
    world.get_mut::<Button>(handle.clear).unwrap().enabled = can_clear;
    world.insert(handle.clear, TabStop(can_clear));
    let was_hidden = world.has::<Hidden>(handle.clear);
    if !can_clear && world.resource::<Focus>().and_then(|f| f.entity) == Some(handle.clear) {
        request_focus(world, handle.field);
    }
    let duration = crate::style::interaction_duration(world);
    if can_clear == was_hidden {
        set_hidden(world, handle.clear, !can_clear);
        if let Some(seconds) = duration.filter(|_| can_clear).map(|d| d.as_secs_f32()) {
            motion::enter(
                world,
                handle.clear,
                motion::Transition::fade()
                    .with_anim(motion::Curve::tween(seconds, motion::Easing::EaseOut).into()),
            );
        } else if motion::target(world, handle.clear, motion::Prop::Opacity).is_some() {
            motion::set(world, handle.clear, motion::Prop::Opacity, 1.0);
        }
    } else if can_clear && duration.is_none() && motion::is_animating(world, handle.clear) {
        motion::set(world, handle.clear, motion::Prop::Opacity, 1.0);
    }
}
fn search_transaction(world: &mut World, field: Entity, signal: FieldTransaction) {
    if !matches!(signal, FieldTransaction::Changed(_)) {
        return;
    }
    let Some(root) = world.get::<SearchFor>(field).map(|p| p.0) else {
        return;
    };
    let Some(parts) = world.get::<SearchParts>(root).copied() else {
        return;
    };
    let handle = SearchHandle {
        root,
        field,
        clear: parts.clear,
    };
    if handle.validate(world).is_ok() {
        sync_clear(world, handle);
    }
}
fn clear_search(world: &mut World, clear: Entity) {
    let Some(root) = world.get::<ClearFor>(clear).map(|p| p.0) else {
        return;
    };
    let Some(parts) = world.get::<SearchParts>(root).copied() else {
        return;
    };
    let handle = SearchHandle {
        root,
        field: parts.field,
        clear,
    };
    if !handle.query(world).is_ok_and(|q| !q.is_empty())
        || access_details(world, parts.field).readonly
        || !request_focus(world, parts.field)
    {
        return;
    }
    handle.set_query(world, "").unwrap();
    send(
        world,
        TextChanged {
            entity: parts.field,
            text: String::new(),
        },
    );
}

/// Label and optional explanation paired with an arbitrary caller-owned control.
pub struct SettingsRow;
/// Titled group for settings, rows or arbitrary caller-owned content.
pub struct SettingsSection;
/// Retained settings composition. Children mounted into `content` are borrowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsHandle {
    /// Stable layout root.
    pub root: Entity,
    /// Trailing control slot for a row, or full-width body for a section.
    pub content: Entity,
}
#[derive(Clone, Copy)]
struct SettingParts {
    content: Entity,
    text_group: Entity,
    label: Entity,
    detail: Entity,
}
impl Component for SettingParts {}
impl SettingsRow {
    /// Mount or reconcile a labelled row, preserving the control slot and its children.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        detail: &str,
    ) -> Result<SettingsHandle, UiError> {
        setting(world, parent, id, Family::Row, label, detail)
    }
}
impl SettingsSection {
    /// Mount or reconcile a titled section, preserving all caller rows.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        title: &str,
        detail: &str,
    ) -> Result<SettingsHandle, UiError> {
        setting(world, parent, id, Family::Section, title, detail)
    }
}
fn setting(
    world: &mut World,
    parent: Entity,
    id: UiId,
    family: Family,
    title: &str,
    detail: &str,
) -> Result<SettingsHandle, UiError> {
    if title.trim().is_empty() {
        return Err(UiError::InvalidProps);
    }
    let row = family == Family::Row;
    let root = if let Some(root) = existing(world, parent, id, family)? {
        root
    } else {
        let root = root(
            world,
            parent,
            id,
            family,
            Layout {
                width: Size::Fill,
                gap: Space::X12.points(),
                ..if row { Layout::row() } else { Layout::column() }
            },
        );
        if row {
            world.insert(
                root,
                Align {
                    items: Items::Center,
                    ..Default::default()
                },
            );
        }
        let text_group = world.spawn((Layout {
            width: Size::Fill,
            gap: Space::X4.points(),
            ..Layout::column()
        },));
        own(world, root, text_group, root);
        let label = crate::text(
            world,
            text_group,
            title,
            if row {
                Typography::Label
            } else {
                Typography::Heading
            },
        )?;
        let description = crate::text(world, text_group, detail, Typography::Secondary)?;
        for entity in [label, description] {
            world.insert(entity, Owned(root));
            world.get_mut::<Label>(entity).unwrap().overflow = TextOverflow::Wrap;
            world.get_mut::<Layout>(entity).unwrap().width = Size::Fill;
        }
        if !row {
            world.insert(label, AccessMark(AccessRole::Heading));
        }
        let content = world.spawn((Layout {
            width: if row { Size::Hug } else { Size::Fill },
            gap: Space::X8.points(),
            ..Layout::column()
        },));
        own(world, root, content, root);
        world.insert(
            root,
            SettingParts {
                content,
                text_group,
                label,
                detail: description,
            },
        );
        root
    };
    let parts = *world.get::<SettingParts>(root).ok_or(UiError::Stale)?;
    let handle = SettingsHandle {
        root,
        content: parts.content,
    };
    handle.validate(world)?;
    world.get_mut::<Label>(parts.label).unwrap().text = title.into();
    world.get_mut::<Label>(parts.detail).unwrap().text = detail.into();
    set_hidden(world, parts.detail, detail.is_empty());
    Ok(handle)
}
impl SettingsHandle {
    fn validate(self, world: &World) -> Result<(), UiError> {
        let s = world.get::<SettingParts>(self.root).ok_or(UiError::Stale)?;
        if !world.has::<Layout>(self.root)
            || s.content != self.content
            || !slot(world, self.root, s.content, self.root)
            || !slot(world, self.root, s.text_group, self.root)
            || ![s.label, s.detail]
                .into_iter()
                .all(|e| slot(world, self.root, e, s.text_group) && world.has::<Label>(e))
        {
            return Err(UiError::Stale);
        }
        Ok(())
    }
    /// Remove owned labels and layout; detach caller children unchanged.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

pub(crate) fn styles(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let hover = world.resource::<Input>().and_then(|input| {
        let [x, y] = input.pointer.position;
        hit_test(world, x, y)
    });
    let seconds = crate::style::interaction_duration(world).map(|d| d.as_secs_f32());
    for root in world.entities_with::<SwitchState>() {
        let Ok(s) = (SwitchHandle { root }).state(world) else {
            continue;
        };
        let available = access_details(world, root);
        let hovered = hover.is_some_and(|e| e == root || e == s.track || e == s.thumb);
        let fill = if !available.activate {
            Token::Raised
        } else if s.checked {
            Token::Accent
        } else if interaction_pressed(world, root) {
            Token::ControlPressed
        } else if hovered {
            Token::ControlHover
        } else {
            Token::Content
        };
        recipe(world, s.track, fill, None);
        let edge = if world.has::<rndr_core::Invalid>(root) {
            Token::DangerStroke
        } else {
            Token::StrongStroke
        };
        world.insert(
            s.track,
            Border {
                color: theme.color(edge),
                width: 1.0,
            },
        );
        world.insert(
            s.thumb,
            theme.color(if !available.activate {
                Token::Disabled
            } else if s.checked {
                Token::OnAccent
            } else {
                Token::Secondary
            }),
        );
        let x = if s.checked { 22.0 } else { 0.0 };
        let target = motion::target(world, s.thumb, motion::Prop::X);
        match (target, seconds) {
            (Some(last), Some(seconds)) if last != x => motion::animate(
                world,
                s.thumb,
                motion::Prop::X,
                x,
                motion::Curve::tween(seconds, motion::Easing::EaseInOut),
            ),
            (None, _) => motion::set(world, s.thumb, motion::Prop::X, x),
            (Some(_), None)
                if motion::value(world, s.thumb, motion::Prop::X) != Some(x)
                    || target != Some(x) =>
            {
                motion::set(world, s.thumb, motion::Prop::X, x)
            }
            _ => {}
        }
        if world.resource::<Focus>().and_then(|f| f.entity) == Some(root)
            && crate::style::focus_visible(world)
        {
            world.insert(root, crate::style::keyboard_focus_ring(&theme));
        } else {
            world.remove::<Border>(root);
        }
    }
    for root in world.entities_with::<SearchParts>() {
        let s = *world.get::<SearchParts>(root).unwrap();
        let handle = SearchHandle {
            root,
            field: s.field,
            clear: s.clear,
        };
        if handle.validate(world).is_err() {
            continue;
        }
        sync_clear(world, handle);
        ring(world, s.clear, &theme, Token::SubtleStroke);
        if world.resource::<Focus>().and_then(|f| f.entity) == Some(s.field)
            && crate::style::focus_visible(world)
        {
            world.insert(s.field, crate::style::keyboard_focus_ring(&theme));
        } else {
            world.remove::<Border>(s.field);
        }
        recipe(
            world,
            s.clear,
            if interaction_pressed(world, s.clear) {
                Token::ControlPressed
            } else if hover == Some(s.clear) {
                Token::ControlHover
            } else {
                Token::Content
            },
            Some(Corner::Control),
        );
    }
}
