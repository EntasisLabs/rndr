//! Colour picking: a [`ColorPicker`] panel and a [`ColorWell`] that opens one
//! in a popover.
//!
//! The panel has an exact saturation/value square and a hue strip (both
//! drawn per pixel in sRGB by [`fx::ColorField`], so the colour under the
//! pointer is the colour picked), a preview, a hex field and optional
//! swatches. Drag or click the square and strip, or focus them and use the
//! arrow keys (Shift for bigger steps). Colours are opaque sRGB.
//!
//! The picker keeps the user's draft while they work and reports every
//! change as [`ColorChanged`]; `committed` is set when a drag ends, on Enter
//! in the hex field, on a swatch and on arrow keys. Mounting with a different
//! value adopts it; remounting with the same value leaves the draft alone.
use super::*;
use crate::{OverlayHandle, Popover, SurfaceAppearance};

/// A colour picking panel.
pub struct ColorPicker;
/// A swatch button that opens a [`ColorPicker`] in a popover.
pub struct ColorWell;

/// A colour as hue (degrees), saturation and value (`0..=1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    /// Hue in degrees, `0..360`.
    pub h: f32,
    /// Saturation, `0..=1`.
    pub s: f32,
    /// Value (brightness), `0..=1`.
    pub v: f32,
}
impl Hsv {
    /// The HSV of an sRGB colour. Grey keeps hue 0.
    pub fn from_color(c: Color) -> Self {
        let (r, g, b) = (
            c.r.clamp(0.0, 1.0),
            c.g.clamp(0.0, 1.0),
            c.b.clamp(0.0, 1.0),
        );
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Self {
            h,
            s: if max <= f32::EPSILON { 0.0 } else { d / max },
            v: max,
        }
    }
    /// The opaque sRGB colour.
    pub fn to_color(self) -> Color {
        let h = self.h.rem_euclid(360.0);
        let s = self.s.clamp(0.0, 1.0);
        let v = self.v.clamp(0.0, 1.0);
        let f = |n: f32| {
            let k = (n + h / 60.0).rem_euclid(6.0);
            v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
        };
        Color::rgb(f(5.0), f(3.0), f(1.0)) // design-lint: Convert the picked HSV value to sRGB.
    }
}

/// `#RRGGBB` for an sRGB colour.
pub fn color_hex(c: Color) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(c.r), byte(c.g), byte(c.b))
}

/// Parse `#RGB`, `#RRGGBB`, with or without `#`, any case.
pub fn parse_color_hex(text: &str) -> Option<Color> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let full: String = match t.len() {
        3 => t.chars().flat_map(|c| [c, c]).collect(),
        6 => t.to_string(),
        _ => return None,
    };
    let n = u32::from_str_radix(&full, 16).ok()?;
    let ch = |shift: u32| ((n >> shift) & 0xFF) as f32 / 255.0;
    Some(Color::rgb(ch(16), ch(8), ch(0))) // design-lint: Decode the typed hex colour.
}

/// A picker's colour changed. `source` is the control the host mounted: the
/// [`ColorPicker`] root, or the [`ColorWell`] root for a well's picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorChanged {
    /// The control the host mounted.
    pub source: Entity,
    /// The new colour, opaque sRGB.
    pub color: Color,
    /// The user finished this change (drag released, Enter, swatch, key).
    pub committed: bool,
}
impl Event for ColorChanged {}

/// What a [`ColorPicker`] offers.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPickerProps {
    /// Accessible name of the panel ("Accent colour").
    pub label: String,
    /// Preset colours shown as a row of buttons. Empty hides the row.
    pub swatches: Vec<Color>,
}
impl ColorPickerProps {
    /// A picker with no swatches.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            swatches: Vec::new(),
        }
    }
    /// Same picker with preset swatches.
    pub fn swatches(mut self, colors: impl IntoIterator<Item = Color>) -> Self {
        self.swatches = colors.into_iter().collect();
        self
    }
}

/// Retained colour picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorPickerHandle {
    /// Stable layout root.
    pub root: Entity,
    /// The saturation/value square (focusable).
    pub square: Entity,
    /// The hue strip (focusable).
    pub hue: Entity,
    /// The hex text field.
    pub hex: Entity,
}

const WIDTH: f32 = 232.0;
const SQUARE_H: f32 = 156.0;
const SQUARE_THUMB: f32 = 16.0;
const HUE_H: f32 = 12.0;
const HUE_THUMB: f32 = 18.0;
const SWATCH: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Square,
    Hue,
}
/// Marks a draggable part (and its padded container) with its picker.
#[derive(Clone, Copy)]
struct PartOf(Entity, Part);
impl Component for PartOf {}
#[derive(Clone, Copy)]
struct HexFor(Entity);
impl Component for HexFor {}
#[derive(Clone, Copy)]
struct SwatchOf(Entity, Color);
impl Component for SwatchOf {}

#[derive(Clone, Debug)]
struct State {
    label: String,
    hsv: Hsv,
    /// Last value the host mounted; a remount only adopts a different one.
    mounted: Color,
    /// Who [`ColorChanged`] names.
    source: Entity,
    square: Entity,
    square_thumb: Entity,
    hue: Entity,
    hue_thumb: Entity,
    preview: Entity,
    hex: Entity,
    swatches: Entity,
}
impl Component for State {}

/// Pointer drag in progress on a picker part.
#[derive(Clone, Copy, Default)]
struct ColorDrag(Option<(Entity, Part)>);

/// The press is on a picker part, which owns the drag.
pub(crate) fn claims(world: &World, e: Entity) -> bool {
    world.has::<PartOf>(e)
}

fn thumb(world: &mut World, root: Entity, parent: Entity, size: f32) -> Entity {
    let t = world.spawn((
        box_size(size, size),
        Absolute {
            left: Some(0.0),
            top: Some(0.0),
            ..Absolute::default()
        },
        IgnorePointer,
    ));
    world.insert(t, Radius(size * 0.5));
    world.insert(
        t,
        Shadows(vec![Shadow {
            offset: [0.0, 1.0],
            blur: 4.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.35), // design-lint: Thumb lift over any picked colour, not surface elevation.
            inset: false,
        }]),
    );
    own(world, root, t, parent);
    t
}

/// A focusable field part inside a container padded by half its thumb.
fn part(
    world: &mut World,
    root: Entity,
    kind: Part,
    height: f32,
    pad: [f32; 2],
    name_text: &str,
) -> (Entity, Entity) {
    let frame = world.spawn((Layout {
        width: Size::Fill,
        ..Layout::column()
    },));
    world.insert(
        frame,
        Padding {
            top: pad[1],
            right: pad[0],
            bottom: pad[1],
            left: pad[0],
        },
    );
    own(world, root, frame, root);
    world.insert(frame, PartOf(root, kind));
    let field = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(height),
            ..Layout::column()
        },
        Focusable,
        Color::rgb(0.5, 0.5, 0.5), // design-lint: Neutral placeholder until the exact colour field paints.
    ));
    own(world, root, field, frame);
    world.insert(field, PartOf(root, kind));
    world.insert(field, KeyNavigation(on_key));
    world.insert(field, AccessMark(AccessRole::Slider));
    name(world, field, name_text);
    (frame, field)
}

impl ColorPicker {
    /// Mount or reconcile by key with the colour the host keeps.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: ColorPickerProps,
        value: Color,
    ) -> Result<ColorPickerHandle, UiError> {
        if props.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::ColorPicker)? {
            Some(root) => root,
            None => build(world, parent, id, value),
        };
        let mut state = world.get::<State>(root).cloned().ok_or(UiError::Stale)?;
        state.label = props.label.trim().to_string();
        if color_hex(state.mounted) != color_hex(value) {
            state.mounted = value;
            state.hsv = Hsv::from_color(value);
        }
        // Swatches: rebuild when they change.
        let old: Vec<Color> = children_of(world, state.swatches)
            .into_iter()
            .filter_map(|e| world.get::<SwatchOf>(e).map(|s| s.1))
            .collect();
        if old != props.swatches {
            for e in children_of(world, state.swatches) {
                forget_interaction_targets(world, &[e]);
                despawn(world, e);
            }
            for color in &props.swatches {
                let s = world.spawn((box_size(SWATCH, SWATCH),));
                own(world, root, s, state.swatches);
                world.insert(s, Radius(SWATCH * 0.5));
                world.insert(s, *color);
                world.insert(s, Focusable);
                world.insert(s, SwatchOf(root, *color));
                button(world, s, "rndr-ui:color-swatch", pick_swatch);
                name(world, s, &color_hex(*color));
            }
        }
        set_hidden(world, state.swatches, props.swatches.is_empty());
        let handle = ColorPickerHandle {
            root,
            square: state.square,
            hue: state.hue,
            hex: state.hex,
        };
        world.insert(root, state);
        name(world, root, props.label.trim());
        world.insert(root, AccessMark(AccessRole::Group));
        Ok(handle)
    }
}

fn build(world: &mut World, parent: Entity, id: UiId, value: Color) -> Entity {
    let root = root(
        world,
        parent,
        id,
        Family::ColorPicker,
        Layout {
            width: Size::Px(WIDTH),
            gap: Space::X8.points(),
            ..Layout::column()
        },
    );
    let pad = SQUARE_THUMB * 0.5;
    let (square_frame, square) = part(
        world,
        root,
        Part::Square,
        SQUARE_H,
        [pad, pad],
        "Saturation and brightness",
    );
    world.insert(square, Radius(Corner::Overlay.points()));
    world.insert(square, CornerSmoothing::CONTINUOUS);
    world.insert(square, fx::ColorField::SaturationValue { hue: 0.0 });
    let square_thumb = thumb(world, root, square_frame, SQUARE_THUMB);
    let (hue_frame, hue) = part(
        world,
        root,
        Part::Hue,
        HUE_H,
        [HUE_THUMB * 0.5, (HUE_THUMB - HUE_H) * 0.5],
        "Hue",
    );
    world.insert(hue, Radius(HUE_H * 0.5));
    world.insert(hue, fx::ColorField::Hue);
    let hue_thumb = thumb(world, root, hue_frame, HUE_THUMB);
    // Preview and hex.
    let row = world.spawn((
        Layout {
            width: Size::Fill,
            gap: Space::X8.points(),
            ..Layout::row()
        },
        Align {
            justify: Justify::Start,
            items: Items::Center,
        },
    ));
    own(world, root, row, root);
    let preview_size = 28.0;
    let preview = world.spawn((box_size(preview_size, preview_size),));
    own(world, root, preview, row);
    world.insert(preview, Radius(preview_size * 0.5));
    let hex = world.spawn((
        Layout {
            width: Size::Fill,
            min_height: 32.0,
            ..Layout::column()
        },
        Label::new(color_hex(value)),
        TextField,
        Focusable,
    ));
    own(world, root, hex, row);
    world.insert(hex, HexFor(root));
    world.insert(hex, FieldTransactions(hex_transaction));
    world.insert(hex, AccessMark(AccessRole::TextInput));
    name(world, hex, "Hex colour");
    let swatches = world.spawn((Layout {
        width: Size::Fill,
        gap: Space::X8.points(),
        ..Layout::row()
    },));
    own(world, root, swatches, root);
    world.insert(
        root,
        State {
            label: String::new(),
            hsv: Hsv::from_color(value),
            mounted: value,
            source: root,
            square,
            square_thumb,
            hue,
            hue_thumb,
            preview,
            hex,
            swatches,
        },
    );
    root
}

impl ColorPickerHandle {
    /// The colour the picker shows now, including an uncommitted drag.
    pub fn color(self, world: &World) -> Result<Color, UiError> {
        Ok(world
            .get::<State>(self.root)
            .ok_or(UiError::Stale)?
            .hsv
            .to_color())
    }
    /// The colour as HSV, keeping hue at zero saturation or brightness.
    pub fn hsv(self, world: &World) -> Result<Hsv, UiError> {
        Ok(world.get::<State>(self.root).ok_or(UiError::Stale)?.hsv)
    }
    /// Destroy every owned entity.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<State>(self.root) {
            return Err(UiError::Stale);
        }
        super::destroy(world, self.root);
        Ok(())
    }
}

/// Retained colour well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorWellHandle {
    /// Stable layout root; the button that opens the popover.
    pub root: Entity,
    /// The picker inside the popover.
    pub picker: ColorPickerHandle,
    /// The popover holding the picker.
    pub popover: OverlayHandle,
}

#[derive(Clone, Copy, Debug)]
struct Well {
    picker: ColorPickerHandle,
    popover: OverlayHandle,
    dot: Entity,
    text: Entity,
}
impl Component for Well {}

impl ColorWell {
    /// Mount or reconcile by key. The well shows the colour and its hex
    /// code; activating it opens a [`ColorPicker`] in a glass popover.
    /// [`ColorChanged::source`] is the well's root.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: ColorPickerProps,
        value: Color,
    ) -> Result<ColorWellHandle, UiError> {
        if props.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let label = props.label.trim().to_string();
        let well = match existing(world, parent, id, Family::ColorWell)? {
            Some(root) => *world.get::<Well>(root).ok_or(UiError::Stale)?,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::ColorWell,
                    Layout {
                        width: Size::Hug,
                        min_height: 36.0,
                        gap: Space::X8.points(),
                        ..Layout::row()
                    },
                );
                world.insert(
                    root,
                    Padding {
                        top: Space::X4.points(),
                        right: Space::X12.points(),
                        bottom: Space::X4.points(),
                        left: Space::X8.points(),
                    },
                );
                world.insert(
                    root,
                    Align {
                        justify: Justify::Start,
                        items: Items::Center,
                    },
                );
                world.insert(root, Focusable);
                button(world, root, "rndr-ui:color-well", toggle_well);
                let dot_size = 22.0;
                let dot = world.spawn((box_size(dot_size, dot_size), IgnorePointer));
                own(world, root, dot, root);
                world.insert(dot, Radius(dot_size * 0.5));
                let text = world.spawn((
                    Layout {
                        width: Size::Hug,
                        ..Layout::column()
                    },
                    Label::new(color_hex(value)).overflow(TextOverflow::Visible),
                    LabelBox::CONTENT,
                    IgnorePointer,
                ));
                own(world, root, text, root);
                let popover = Popover::new(world, root, &label)?;
                popover.set_appearance(
                    world,
                    Some(SurfaceAppearance::glass(
                        Material::glass().roughness(0.35),
                        Token::Content,
                    )),
                )?;
                let picker =
                    ColorPicker::mount(world, popover.root, UiId(1), props.clone(), value)?;
                world.get_mut::<State>(picker.root).unwrap().source = root;
                let well = Well {
                    picker,
                    popover,
                    dot,
                    text,
                };
                world.insert(root, well);
                well
            }
        };
        let root = world
            .get::<Parent>(well.dot)
            .map(|p| p.entity)
            .ok_or(UiError::Stale)?;
        let picker = ColorPicker::mount(world, well.popover.root, UiId(1), props, value)?;
        name(world, root, &label);
        Ok(ColorWellHandle {
            root,
            picker,
            popover: well.popover,
        })
    }
}

impl ColorWellHandle {
    /// The colour the well shows now.
    pub fn color(self, world: &World) -> Result<Color, UiError> {
        self.picker.color(world)
    }
    /// Destroy the well, its popover and the picker.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<Well>(self.root) {
            return Err(UiError::Stale);
        }
        let _ = self.popover.destroy(world);
        super::destroy(world, self.root);
        Ok(())
    }
}

fn toggle_well(world: &mut World, root: Entity) {
    let Some(well) = world.get::<Well>(root).copied() else {
        return;
    };
    if well.popover.is_open(world) {
        let _ = well.popover.close(world);
    } else {
        let _ = well.popover.open(world, Some(well.picker.square));
    }
}

/// Set the draft and report it.
fn change(world: &mut World, root: Entity, hsv: Hsv, committed: bool) {
    let Some(state) = world.get_mut::<State>(root) else {
        return;
    };
    let before = state.hsv;
    state.hsv = Hsv {
        h: hsv.h.rem_euclid(360.0),
        s: hsv.s.clamp(0.0, 1.0),
        v: hsv.v.clamp(0.0, 1.0),
    };
    let after = state.hsv;
    let source = state.source;
    if after != before || committed {
        send(
            world,
            ColorChanged {
                source,
                color: after.to_color(),
                committed,
            },
        );
    }
}

fn hsv_at(world: &World, root: Entity, part: Part, at: [f32; 2]) -> Option<Hsv> {
    let state = world.get::<State>(root)?;
    let mut hsv = state.hsv;
    match part {
        Part::Square => {
            let r = world.get::<Rect>(state.square)?;
            hsv.s = ((at[0] - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
            hsv.v = 1.0 - ((at[1] - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
        }
        Part::Hue => {
            let r = world.get::<Rect>(state.hue)?;
            // 360 would wrap to red; stop just short at the right end.
            hsv.h = ((at[0] - r.x) / r.w.max(1.0)).clamp(0.0, 0.9999) * 360.0;
        }
    }
    Some(hsv)
}

fn drive_pointer(world: &mut World) {
    let Some(pointer) = world.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    if pointer.pressed && pointer.button == PointerButton::Left {
        let hit = hit_test(world, pointer.position[0], pointer.position[1]);
        if let Some(PartOf(root, part)) = hit.and_then(|e| world.get::<PartOf>(e).copied()) {
            world.insert_resource(ColorDrag(Some((root, part))));
            if let Some(state) = world.get::<State>(root) {
                let focus = if part == Part::Square {
                    state.square
                } else {
                    state.hue
                };
                request_focus(world, focus);
            }
        }
    }
    let Some((root, part)) = world.resource::<ColorDrag>().and_then(|d| d.0) else {
        return;
    };
    if pointer.down {
        if let Some(hsv) = hsv_at(world, root, part, pointer.position) {
            change(world, root, hsv, false);
        }
    } else {
        world.insert_resource(ColorDrag(None));
        if let Some(hsv) = hsv_at(world, root, part, pointer.position) {
            change(world, root, hsv, true);
        }
    }
}

fn on_key(world: &mut World, field: Entity, key: &KeyEvent) -> bool {
    let Some(PartOf(root, part)) = world.get::<PartOf>(field).copied() else {
        return false;
    };
    if key.released || key.synthetic {
        return false;
    }
    let Some(mut hsv) = world.get::<State>(root).map(|s| s.hsv) else {
        return false;
    };
    let big = key.modifiers.shift;
    let unit = if big { 0.1 } else { 0.01 };
    let degrees = if big { 10.0 } else { 1.0 };
    let LogicalKey::Named(named) = key.logical else {
        return false;
    };
    match (part, named) {
        (Part::Square, NamedKey::ArrowLeft) => hsv.s -= unit,
        (Part::Square, NamedKey::ArrowRight) => hsv.s += unit,
        (Part::Square, NamedKey::ArrowUp) => hsv.v += unit,
        (Part::Square, NamedKey::ArrowDown) => hsv.v -= unit,
        (Part::Hue, NamedKey::ArrowLeft | NamedKey::ArrowDown) => {
            hsv.h = (hsv.h - degrees).max(0.0)
        }
        (Part::Hue, NamedKey::ArrowRight | NamedKey::ArrowUp) => {
            hsv.h = (hsv.h + degrees).min(359.0)
        }
        (Part::Hue, NamedKey::Home) => hsv.h = 0.0,
        (Part::Hue, NamedKey::End) => hsv.h = 359.0,
        _ => return false,
    }
    change(world, root, hsv, true);
    true
}

fn hex_transaction(world: &mut World, field: Entity, signal: FieldTransaction) {
    let Some(HexFor(root)) = world.get::<HexFor>(field).copied() else {
        return;
    };
    let Some(current) = world.get::<State>(root).map(|s| s.hsv) else {
        return;
    };
    match signal {
        // A complete colour applies live while typing.
        FieldTransaction::Changed(text) => {
            let digits = text.trim().trim_start_matches('#').len();
            if let (6, Some(c)) = (digits, parse_color_hex(&text)) {
                change(world, root, keep_hue(current, c), false);
            }
        }
        FieldTransaction::Submit(text) => match parse_color_hex(&text) {
            Some(c) => {
                change(world, root, keep_hue(current, c), true);
                replace_field_text(world, field, &color_hex(c));
            }
            None => {
                replace_field_text(world, field, &color_hex(current.to_color()));
            }
        },
        FieldTransaction::Cancel | FieldTransaction::FocusLost(_) => {
            replace_field_text(world, field, &color_hex(current.to_color()));
        }
    }
}

/// HSV of `c`, keeping the current hue for greys so the square stays put.
fn keep_hue(current: Hsv, c: Color) -> Hsv {
    let mut hsv = Hsv::from_color(c);
    if hsv.s <= f32::EPSILON || hsv.v <= f32::EPSILON {
        hsv.h = current.h;
    }
    hsv
}

fn pick_swatch(world: &mut World, swatch: Entity) {
    if let Some(SwatchOf(root, color)) = world.get::<SwatchOf>(swatch).copied() {
        let current = world.get::<State>(root).map(|s| s.hsv);
        if let Some(current) = current {
            change(world, root, keep_hue(current, color), true);
        }
    }
}

/// Pointer drags on the square and hue strip, during Input like the other
/// controls, so hosts read [`ColorChanged`] in the same frame's Update.
pub(crate) fn drive(world: &mut World) {
    drive_pointer(world);
}

/// Thumbs, field hue, preview, hex text and names.
pub(crate) fn sync(world: &mut World) {
    sync_pickers(world);
    sync_wells(world);
}

fn sync_pickers(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    for root in world.entities_with::<State>() {
        let s = world.get::<State>(root).cloned().unwrap();
        let color = s.hsv.to_color();
        world.insert(s.square, fx::ColorField::SaturationValue { hue: s.hsv.h });
        let pure = Hsv {
            s: 1.0,
            v: 1.0,
            ..s.hsv
        }
        .to_color();
        if let Some(r) = world.get::<Rect>(s.square).copied() {
            world.insert(
                s.square_thumb,
                Absolute {
                    left: Some(s.hsv.s * r.w),
                    top: Some((1.0 - s.hsv.v) * r.h),
                    ..Absolute::default()
                },
            );
        }
        if let Some(r) = world.get::<Rect>(s.hue).copied() {
            world.insert(
                s.hue_thumb,
                Absolute {
                    left: Some(s.hsv.h / 360.0 * r.w),
                    top: Some(0.0),
                    ..Absolute::default()
                },
            );
        }
        let ring = |focused: bool| Border {
            color: if focused && visible {
                theme.color(Token::Focus)
            } else {
                Color::rgb(1.0, 1.0, 1.0) // design-lint: A white thumb ring reads on every hue in either theme.
            },
            width: if focused && visible { 3.0 } else { 2.5 },
        };
        world.insert(s.square_thumb, color);
        world.insert(s.square_thumb, ring(focus == Some(s.square)));
        world.insert(s.hue_thumb, pure);
        world.insert(s.hue_thumb, ring(focus == Some(s.hue)));
        world.insert(s.preview, color);
        world.insert(
            s.preview,
            Border {
                color: theme.color(Token::Text).with_alpha(0.2),
                width: 1.0,
            },
        );
        // The hex text follows the colour unless the user is typing in it.
        let hex = color_hex(color);
        if focus != Some(s.hex) && world.get::<Label>(s.hex).is_some_and(|l| l.text != hex) {
            replace_field_text(world, s.hex, &hex);
        }
        world.insert(
            s.hex,
            UiRecipe(UiStyle {
                foreground: Some(Token::Text.into()),
                typography: Some(Typography::Code),
                ..UiStyle::default()
            }),
        );
        world.insert(s.hex, theme.color(Token::Text).with_alpha(0.06));
        world.insert(s.hex, Radius(Corner::Group.points()));
        name(
            world,
            s.square,
            &format!(
                "Saturation {}%, brightness {}%",
                (s.hsv.s * 100.0).round(),
                (s.hsv.v * 100.0).round()
            ),
        );
        name(world, s.hue, &format!("Hue {}°", s.hsv.h.round()));
        for swatch in children_of(world, s.swatches) {
            let Some(SwatchOf(_, c)) = world.get::<SwatchOf>(swatch).copied() else {
                continue;
            };
            let chosen = color_hex(c) == hex;
            world.insert(
                swatch,
                Border {
                    color: if chosen {
                        theme.color(Token::Text)
                    } else {
                        theme.color(Token::Text).with_alpha(0.18)
                    },
                    width: if chosen { 2.0 } else { 1.0 },
                },
            );
        }
    }
}

/// Wells follow their picker's colour.
fn sync_wells(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for root in world.entities_with::<Well>() {
        let w = *world.get::<Well>(root).unwrap();
        let Ok(color) = w.picker.color(world) else {
            continue;
        };
        let hex = color_hex(color);
        world.insert(w.dot, color);
        world.insert(
            w.dot,
            Border {
                color: theme.color(Token::Text).with_alpha(0.25),
                width: 1.0,
            },
        );
        if let Some(label) = world.get_mut::<Label>(w.text) {
            if label.text != hex {
                label.text = hex.clone();
            }
        }
        world.insert(
            w.text,
            UiRecipe(UiStyle {
                foreground: Some(Token::Text.into()),
                typography: Some(Typography::Code),
                ..UiStyle::default()
            }),
        );
        world.insert(root, theme.color(Token::Text).with_alpha(0.06));
        world.insert(
            root,
            Border {
                color: theme.color(Token::Text).with_alpha(0.14),
                width: 1.0,
            },
        );
        if let Some(r) = world.get::<Rect>(root).copied() {
            world.insert(root, Radius(r.h * 0.5));
        }
        let label = world
            .get::<Semantics>(root)
            .and_then(|s| s.name.clone())
            .unwrap_or_default();
        let base = label.split(", #").next().unwrap_or("").to_string();
        name(world, root, &format!("{base}, {hex}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips_primaries_and_greys() {
        for (c, h, s, v) in [
            (Color::rgb(1.0, 0.0, 0.0), 0.0, 1.0, 1.0),
            (Color::rgb(0.0, 1.0, 0.0), 120.0, 1.0, 1.0),
            (Color::rgb(0.0, 0.0, 1.0), 240.0, 1.0, 1.0),
            (Color::rgb(0.5, 0.5, 0.5), 0.0, 0.0, 0.5),
        ] {
            let hsv = Hsv::from_color(c);
            assert!(
                (hsv.h - h).abs() < 0.01 && (hsv.s - s).abs() < 0.01 && (hsv.v - v).abs() < 0.01
            );
            assert_eq!(color_hex(hsv.to_color()), color_hex(c));
        }
        let odd = Color::rgb(0.2, 0.6, 0.35);
        assert_eq!(color_hex(Hsv::from_color(odd).to_color()), color_hex(odd));
    }

    #[test]
    fn hex_parses_short_and_long_forms_and_refuses_junk() {
        assert_eq!(
            parse_color_hex("#ff8000").map(color_hex).as_deref(),
            Some("#FF8000")
        );
        assert_eq!(
            parse_color_hex("f80").map(color_hex).as_deref(),
            Some("#FF8800")
        );
        assert_eq!(
            parse_color_hex(" #ABCDEF ").map(color_hex).as_deref(),
            Some("#ABCDEF")
        );
        for bad in ["", "#12", "#12345", "#gg0000", "12345678"] {
            assert!(parse_color_hex(bad).is_none(), "{bad}");
        }
    }
}
