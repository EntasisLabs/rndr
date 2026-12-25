//! Inline editable choices using the palette's matcher, rows and input interpreter.
use super::*;
use crate::collections::{ItemId, VirtualListPolicy, VirtualViewHandle};
use crate::palette::{
    CommandPalette, PaletteActivated, PaletteCommand, PaletteHandle, PaletteProps,
};

/// One stable choice. Disabled choices remain discoverable but cannot commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboOption {
    /// Stable application identity, not a row index. Leave the high bit clear.
    pub id: ItemId,
    /// Visible label and accessible option name.
    pub title: String,
    /// Disabled choices remain visible but cannot be selected.
    pub enabled: bool,
}
impl ComboOption {
    /// An enabled choice.
    pub fn new(id: u64, title: impl Into<String>) -> Self {
        Self {
            id: ItemId(id),
            title: title.into(),
            enabled: true,
        }
    }
}
fn commands(choices: &[ComboOption]) -> Vec<PaletteCommand> {
    choices
        .iter()
        .map(|c| {
            let mut command = PaletteCommand::new(c.id.0, &c.title);
            command.enabled = c.enabled;
            command
        })
        .collect()
}
/// An inline editable combobox. Text edits are drafts; only Enter or a row click commits.
pub struct ComboBox;
/// Retained inline field and its detached, nonmodal listbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComboBoxHandle {
    /// Inline layout root.
    pub root: Entity,
    /// Editable field and sole Tab stop.
    pub field: Entity,
    /// Detached list surface, hidden while closed.
    pub popup: Entity,
    /// Virtual listbox.
    pub list: Entity,
}
/// A user committed an enabled choice. Draft text and highlighting do not emit this event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComboBoxChanged {
    /// Inline combobox root.
    pub root: Entity,
    /// Stable committed choice.
    pub id: ItemId,
}
impl Event for ComboBoxChanged {}
struct State {
    handle: ComboBoxHandle,
    palette: PaletteHandle,
    choices: Vec<ComboOption>,
    selected: Option<ItemId>,
    was_focused: bool,
    /// Turns with the list; decorative.
    chevron: Entity,
}
impl Component for State {}

/// Room on the field's trailing edge for the chevron.
const CHEVRON_ROOM: f32 = 32.0;
#[derive(Clone, Copy)]
struct Link(Entity);
impl Component for Link {}

impl ComboBox {
    /// Mount or update by parent/key. `props` supplies the accessible name, width,
    /// placeholder and list metrics shared with CommandPalette. Prefix modes and
    /// async catalogs are intentionally not exposed. Invalid updates are atomic.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: PaletteProps,
        choices: &[ComboOption],
    ) -> Result<ComboBoxHandle, UiError> {
        // Validate choices before creating either the inline root or popup.
        let mut ids = std::collections::HashSet::new();
        if choices
            .iter()
            .any(|c| c.id.0 >= (1 << 63) || c.title.trim().is_empty() || !ids.insert(c.id))
        {
            return Err(UiError::InvalidProps);
        }
        crate::palette::validate_props(&props)?;
        let commands = commands(choices);
        let width = props.width;
        if let Some(root) = existing(world, parent, id, Family::Combo)? {
            let h = world.get::<State>(root).ok_or(UiError::Stale)?.handle;
            let p = CommandPalette::mount(world, root, id, props)?;
            p.set_commands(world, &commands)?;
            world.get_mut::<Layout>(root).ok_or(UiError::Stale)?.width = Size::Px(width);
            let state = world.get_mut::<State>(root).ok_or(UiError::Stale)?;
            state.choices = choices.to_vec();
            if !choices
                .iter()
                .any(|c| c.enabled && Some(c.id) == state.selected)
            {
                state.selected = None;
            }
            return Ok(h);
        }
        let root = super::root(
            world,
            parent,
            id,
            Family::Combo,
            Layout {
                width: Size::Px(width),
                ..Layout::column()
            },
        );
        let p = CommandPalette::mount(world, root, id, props)?;
        super::own(world, root, p.field, root);
        world.insert(p.root, PassivePopup);
        world.insert(p.root, crate::palette::InlineChoices);
        world.insert(p.root, FocusOwner(root));
        world.insert(p.field, Link(root));
        world.insert(p.field, KeyNavigation(on_key));
        world.insert(p.field, BeforePopupNavigation);
        world.insert(
            p.list,
            VirtualListPolicy {
                hover_navigation: true,
                selection_follows_navigation: false,
                double_click_activate: false,
                focus_owner: Some(p.field),
            },
        );
        p.set_commands(world, &commands)?;
        world.insert(p.list, crate::collections::ActivateOnClick);
        world.insert(
            p.field,
            Padding {
                top: Space::X8.points(),
                right: CHEVRON_ROOM,
                bottom: Space::X8.points(),
                left: Space::X12.points(),
            },
        );
        let chevron = world.spawn((
            Layout {
                width: Size::Hug,
                height: Size::Hug,
                ..Layout::column()
            },
            Absolute {
                right: Some(12.0),
                top: Some(0.0),
                ..Default::default()
            },
            Label::new(Icon::ChevronDown.scalar().to_string()),
            LabelBox::CONTENT,
        ));
        super::own(world, root, chevron, root);
        let h = ComboBoxHandle {
            root,
            field: p.field,
            popup: p.root,
            list: p.list,
        };
        world.insert(
            root,
            State {
                handle: h,
                palette: p,
                choices: choices.to_vec(),
                selected: None,
                was_focused: false,
                chevron,
            },
        );
        Ok(h)
    }
}
impl ComboBoxHandle {
    /// Current committed choice, independent of editable text and active row.
    pub fn selected(self, world: &World) -> Option<ItemId> {
        world.get::<State>(self.root).and_then(|s| s.selected)
    }
    /// Current draft text.
    pub fn text(self, world: &World) -> Option<String> {
        world
            .get::<State>(self.root)?
            .palette
            .query(world)
            .map(|q| q.text)
    }
    /// Replace the committed choice without a user-change event. `None` clears it.
    pub fn set_selected(self, world: &mut World, id: Option<ItemId>) -> Result<(), UiError> {
        let state = world.get::<State>(self.root).ok_or(UiError::Stale)?;
        let title = match id {
            Some(id) => state
                .choices
                .iter()
                .find(|c| c.id == id && c.enabled)
                .ok_or(UiError::InvalidProps)?
                .title
                .clone(),
            None => String::new(),
        };
        let palette = state.palette;
        palette.set_query(world, &title)?;
        let _ = (VirtualViewHandle { root: self.list }).select(world, id);
        world.get_mut::<State>(self.root).unwrap().selected = id;
        Ok(())
    }
    /// What assistive tech reads with the field, such as a hint or what is
    /// wrong with the choice, in place of the usage hint. Empty restores it.
    pub fn set_description(self, world: &mut World, text: &str) -> Result<(), UiError> {
        if !world.has::<State>(self.root) {
            return Err(UiError::Stale);
        }
        if text.is_empty() {
            world.remove::<crate::palette::FieldNote>(self.field);
        } else if world
            .get::<crate::palette::FieldNote>(self.field)
            .is_none_or(|n| n.0 != text)
        {
            world.insert(self.field, crate::palette::FieldNote(text.to_string()));
        }
        project(world, self);
        Ok(())
    }
    /// Open without changing focus. Returns false when unavailable or covered.
    pub fn open(self, world: &mut World) -> bool {
        if !world.has::<State>(self.root) || !access_details(world, self.field).focus {
            return false;
        }
        let layer = ancestor_with::<Layer>(world, self.field)
            .and_then(|e| world.get::<Layer>(e))
            .map(|l| l.0)
            .unwrap_or(0);
        world.insert(self.popup, Layer(layer.saturating_add(1)));
        world.remove::<Hidden>(self.popup);
        project(world, self);
        true
    }
    /// Dismiss the list, retaining the draft and focus. Tab uses this policy.
    pub fn close(self, world: &mut World) {
        if world.has::<State>(self.root) {
            world.insert(self.popup, Hidden);
            project(world, self);
        }
    }
    /// Destroy inline and detached owned trees.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<State>(self.root) {
            return Err(UiError::Stale);
        }
        despawn(world, self.popup);
        super::destroy(world, self.root);
        Ok(())
    }
}
/// A composition is in progress, as core decides for Tab: an enabled input
/// method alone is not composing. Enter's IME policy stays in the palette.
fn composing(world: &World) -> bool {
    world
        .resource::<Input>()
        .is_some_and(|i| !i.ime_preedit.is_empty() || !i.ime_commit.is_empty())
}
fn on_key(world: &mut World, field: Entity, key: &KeyEvent) -> bool {
    let Some(root) = world.get::<Link>(field).map(|l| l.0) else {
        return false;
    };
    let Some(h) = world.get::<State>(root).map(|s| s.handle) else {
        return false;
    };
    if key.released || key.synthetic || key.modifiers.command() || key.modifiers.alt {
        return false;
    }
    if composing(world) {
        return key.logical == LogicalKey::Named(NamedKey::Tab);
    }
    match key.logical {
        LogicalKey::Named(NamedKey::Escape) if !key.repeat => {
            if world.has::<Hidden>(h.popup) {
                return false;
            }
            let id = h.selected(world);
            let _ = h.set_selected(world, id);
            h.close(world);
            true
        }
        LogicalKey::Named(NamedKey::Tab) => {
            h.close(world);
            // Inside a popup that does not cycle Tab, decline so core runs
            // that popup's Tab dismissal and traverses from returned focus.
            if in_passing_popup(world, h.root) {
                return false;
            }
            if !key.repeat {
                move_focus(
                    world,
                    if key.modifiers.shift {
                        TabFocusMove::Previous
                    } else {
                        TabFocusMove::Next
                    },
                );
            }
            true
        }
        // Nothing to pick: the list goes, and the field hears Enter, as
        // free text.
        LogicalKey::Named(NamedKey::Enter)
            if !world.has::<Hidden>(h.popup)
                && (VirtualViewHandle { root: h.list }).active(world).is_none() =>
        {
            h.close(world);
            false
        }
        LogicalKey::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
            h.open(world);
            crate::palette::on_key(world, field, key)
        }
        _ if !world.has::<Hidden>(h.popup) => crate::palette::on_key(world, field, key),
        _ => false,
    }
}
/// An open enclosing popup whose Tab dismisses rather than cycles.
fn in_passing_popup(world: &World, mut e: Entity) -> bool {
    while let Some(parent) = world.get::<Parent>(e).map(|p| p.entity) {
        if world.has::<AnchoredPopup>(parent)
            && !world.has::<Hidden>(parent)
            && !world.has::<PassivePopup>(parent)
            && !world.has::<PopupTabCycle>(parent)
        {
            return true;
        }
        e = parent;
    }
    false
}
fn commit(world: &mut World, h: ComboBoxHandle, id: ItemId) {
    if h.set_selected(world, Some(id)).is_ok() {
        h.close(world);
        send(world, ComboBoxChanged { root: h.root, id });
    }
}
pub(crate) fn drive(world: &mut World) {
    for popup in world.entities_with::<crate::palette::InlineChoices>() {
        if world
            .get::<AnchoredPopup>(popup)
            .is_none_or(|p| !world.is_alive(p.anchor))
        {
            despawn(world, popup);
        }
    }
    for root in world.entities_with::<State>() {
        let state = world.get::<State>(root).unwrap();
        let h = state.handle;
        let focused = world.resource::<Focus>().and_then(|f| f.entity) == Some(h.field);
        let palette = state.palette;
        let selected = state.selected;
        let entered = focused && !state.was_focused;
        world.get_mut::<State>(root).unwrap().was_focused = focused;
        // The live field wins over a delayed TextChanged from an earlier draft.
        if let Some(text) = world.get::<Label>(h.field).map(|l| l.text.clone()) {
            if palette.query(world).is_some_and(|q| q.text != text) {
                let _ = palette.set_query(world, &text);
            }
        }
        let view = VirtualViewHandle { root: h.list };
        if view.select(world, selected).is_err() {
            let _ = view.select(world, None);
        }
        let activated = events::<PaletteActivated>(world)
            .iter()
            .find(|e| e.palette == h.popup)
            .map(|e| e.id);
        if !world.has::<Hidden>(h.popup) {
            if let Some(id) = activated {
                commit(world, h, id);
            } else if !focused
                || !access_details(world, h.field).focus
                || events::<WindowFocus>(world).contains(&WindowFocus::Blurred)
            {
                h.close(world);
            }
        } else if entered && !composing(world) {
            h.open(world);
        }
        let edited = events::<TextChanged>(world)
            .iter()
            .any(|e| e.entity == h.field);
        let clicked_field = world.resource::<Input>().is_some_and(|i| {
            i.pointer.pressed
                && world
                    .get::<Rect>(h.field)
                    .is_some_and(|r| r.contains(i.pointer.position[0], i.pointer.position[1]))
        });
        if (edited || clicked_field) && focused && !composing(world) {
            h.open(world);
        }
        project(world, h);
        paint(world, h);
    }
}

/// Per frame: the inline field, a translucent surface with a hairline that
/// takes the accent while focused, and its chevron. The palette's row
/// composer paints the rows.
fn paint(world: &mut World, h: ComboBoxHandle) {
    let Some(state) = world.get::<State>(h.root) else {
        return;
    };
    let chevron = state.chevron;
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let ink = theme.color(Token::Text);
    let accent = theme.color(Token::Accent);
    let focused = world.resource::<Focus>().and_then(|f| f.entity) == Some(h.field);
    let open = !world.has::<Hidden>(h.popup);
    let invalid = world.has::<Invalid>(h.field);
    // An owner that disables the box greys its text and chevron.
    let disabled = world.has::<ControlDisabled>(h.root);
    world.insert(
        h.field,
        UiStyle {
            background: Some(crate::UiColor::Explicit(ink.with_alpha(0.06))), // design-lint: Wash the field with Text ink at a fixed coverage.
            foreground: disabled.then(|| Token::Disabled.into()),
            corner: Some(Corner::Control),
            ..UiStyle::default()
        },
    );
    world.insert(h.field, CornerSmoothing::CONTINUOUS);
    let border = if focused && crate::style::focus_visible(world) {
        crate::style::keyboard_focus_ring(&theme)
    } else if invalid {
        Border {
            color: theme.color(Token::DangerStroke),
            width: if focused { 1.5 } else { 1.0 },
        }
    } else if focused {
        Border {
            color: accent,
            width: 1.5,
        }
    } else {
        Border {
            color: ink.with_alpha(0.16),
            width: 1.0,
        }
    };
    world.insert(h.field, border);
    // Centre the chevron on the field and turn it while the list is open.
    let field = world.get::<Rect>(h.field).copied();
    let glyph = world.get::<Rect>(chevron).copied();
    if let (Some(field), Some(glyph)) = (field, glyph) {
        world.insert(
            chevron,
            Absolute {
                right: Some(12.0),
                top: Some(((field.h - glyph.h) * 0.5).max(0.0)),
                ..Default::default()
            },
        );
    }
    world.insert(
        chevron,
        crate::UiRecipe(UiStyle {
            foreground: Some(
                if disabled {
                    Token::Disabled
                } else {
                    Token::Secondary
                }
                .into(),
            ),
            typography: Some(Typography::Label),
            ..UiStyle::default()
        }),
    );
    let turn = if open { std::f32::consts::PI } else { 0.0 };
    if motion::target(world, chevron, motion::Prop::Rotate) != Some(turn) {
        match crate::style::interaction_duration(world) {
            Some(d) if motion::target(world, chevron, motion::Prop::Rotate).is_some() => {
                motion::animate(
                    world,
                    chevron,
                    motion::Prop::Rotate,
                    turn,
                    motion::Curve::tween(d.as_secs_f32().max(0.18), motion::Easing::EaseInOut),
                )
            }
            _ => motion::set(world, chevron, motion::Prop::Rotate, turn),
        }
    }
}
fn project(world: &mut World, h: ComboBoxHandle) {
    crate::palette::project_access(world, h.popup);
}
