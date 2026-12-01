//! Live tuning: named values an app reads while it runs, and a panel of
//! sliders and switches to adjust them.
//!
//! Read a value where it is used, every frame. The first read registers it
//! with its default and range; later reads return whatever the panel set.
//!
//! ```
//! use rndr_core::*;
//! use rndr_ui::tune;
//!
//! let mut world = World::new();
//! let bounce = tune::number(&mut world, "Bounce", 0.4, 0.0..=1.0);
//! assert_eq!(bounce, 0.4);
//! tune::set(&mut world, "Bounce", 0.7);
//! assert_eq!(tune::number(&mut world, "Bounce", 0.4, 0.0..=1.0), 0.7);
//! assert!(tune::values(&world).contains("Bounce = 0.7"));
//! ```
//!
//! [`TunePanel`] lists every registered value, adding rows as new ones
//! appear. Its Copy button puts `name = value` lines on the clipboard, to
//! paste back into code once a value feels right; Reset returns each value
//! to its default.
use std::ops::RangeInclusive;

use crate::controls::{Button, ButtonProps, HostIntent};
use crate::inputs::{NumberRange, Slider, SliderChange, SliderProps};
use crate::{Switch, SwitchChanged, Typography, UiError, UiId};
use rndr_core::*;

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Number { min: f64, max: f64, default: f64 },
    Toggle { default: bool },
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    name: String,
    value: f64,
    kind: Kind,
}

/// Every value registered with [`number`] or [`toggle`], in order.
#[derive(Clone, Debug, Default)]
pub struct Tuning {
    entries: Vec<Entry>,
}

impl Tuning {
    fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.name == name)
    }
}

fn tuning(world: &mut World) -> &mut Tuning {
    if world.resource::<Tuning>().is_none() {
        world.insert_resource(Tuning::default());
    }
    world.resource_mut::<Tuning>().expect("tuning")
}

/// The value named `name`, registering it at `default` within `range` on
/// first use.
pub fn number(world: &mut World, name: &str, default: f32, range: RangeInclusive<f32>) -> f32 {
    let t = tuning(world);
    if let Some(i) = t.find(name) {
        return t.entries[i].value as f32;
    }
    let (min, max) = (f64::from(*range.start()), f64::from(*range.end()));
    let (min, max) = if min < max {
        (min, max)
    } else {
        (min, min + 1.0)
    };
    let value = f64::from(default).clamp(min, max);
    t.entries.push(Entry {
        name: name.to_owned(),
        value,
        kind: Kind::Number {
            min,
            max,
            default: value,
        },
    });
    value as f32
}

/// The switch named `name`, registering it at `default` on first use.
pub fn toggle(world: &mut World, name: &str, default: bool) -> bool {
    let t = tuning(world);
    if let Some(i) = t.find(name) {
        return t.entries[i].value != 0.0;
    }
    t.entries.push(Entry {
        name: name.to_owned(),
        value: if default { 1.0 } else { 0.0 },
        kind: Kind::Toggle { default },
    });
    default
}

/// Set a registered value, clamped to its range. Returns false when no
/// value has that name.
pub fn set(world: &mut World, name: &str, value: f32) -> bool {
    let t = tuning(world);
    let Some(i) = t.find(name) else {
        return false;
    };
    let entry = &mut t.entries[i];
    entry.value = match entry.kind {
        Kind::Number { min, max, .. } => f64::from(value).clamp(min, max),
        Kind::Toggle { .. } => {
            if value != 0.0 {
                1.0
            } else {
                0.0
            }
        }
    };
    true
}

/// Return every value to its default.
pub fn reset(world: &mut World) {
    for entry in &mut tuning(world).entries {
        entry.value = match entry.kind {
            Kind::Number { default, .. } => default,
            Kind::Toggle { default } => {
                if default {
                    1.0
                } else {
                    0.0
                }
            }
        };
    }
}

/// Every value as `name = value` lines, in registration order.
pub fn values(world: &World) -> String {
    world
        .resource::<Tuning>()
        .map(|t| {
            t.entries
                .iter()
                .map(|e| format!("{} = {}", e.name, show(e)))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn show(entry: &Entry) -> String {
    match entry.kind {
        Kind::Toggle { .. } => (entry.value != 0.0).to_string(),
        Kind::Number { .. } => {
            let rounded = (entry.value * 1000.0).round() / 1000.0;
            format!("{rounded}")
        }
    }
}

const COPY: u64 = 0x7475_6e65_0001;
const RESET: u64 = 0x7475_6e65_0002;

/// Panel of sliders and switches for every registered value. Mount it once;
/// it keeps itself in step with [`Tuning`].
pub struct TunePanel;

/// A mounted [`TunePanel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TunePanelHandle {
    /// Panel root.
    pub root: Entity,
}

#[derive(Clone)]
struct PanelState {
    list: Entity,
    /// Each row's control and the value it edits, in order.
    rows: Vec<(Entity, Entity, String)>,
    copy: Entity,
    reset: Entity,
}
impl Component for PanelState {}

impl TunePanel {
    /// Mount the panel under `parent`.
    pub fn mount(world: &mut World, parent: Entity, id: UiId) -> Result<TunePanelHandle, UiError> {
        if !world.is_alive(parent) || !world.has::<Layout>(parent) {
            return Err(UiError::Stale);
        }
        let root = world.spawn((Layout {
            width: Size::Px(280.0),
            padding: crate::Space::X16.points(),
            gap: crate::Space::X8.points(),
            ..Layout::column()
        },));
        set_parent(world, root, parent);
        world.insert(
            root,
            crate::UiRecipe(crate::UiStyle {
                background: Some(crate::Token::Overlay.into()),
                corner: Some(crate::Corner::Overlay),
                ..Default::default()
            }),
        );
        world.insert(
            root,
            Semantics {
                name: Some("Tuning".into()),
                ..Default::default()
            },
        );
        world.insert(root, AccessMark(AccessRole::Group));
        crate::text(world, root, "Tuning", Typography::Emphasis)?;
        let list = world.spawn((Layout {
            width: Size::Fill,
            gap: crate::Space::X8.points(),
            ..Layout::column()
        },));
        set_parent(world, list, root);
        let buttons = world.spawn((Layout {
            width: Size::Fill,
            gap: crate::Space::X8.points(),
            ..Layout::row()
        },));
        set_parent(world, buttons, root);
        let copy = Button::mount(
            world,
            buttons,
            UiId(id.0 ^ 0x1),
            ButtonProps::new("Copy values", HostIntent::Command(COPY)),
        )?
        .root;
        let reset = Button::mount(
            world,
            buttons,
            UiId(id.0 ^ 0x2),
            ButtonProps::new("Reset", HostIntent::Command(RESET)),
        )?
        .root;
        world.insert(
            root,
            PanelState {
                list,
                rows: Vec::new(),
                copy,
                reset,
            },
        );
        drive(world);
        Ok(TunePanelHandle { root })
    }
}

/// Keep every panel's rows in step with [`Tuning`], and apply edits.
pub(crate) fn drive(world: &mut World) {
    let panels = world.entities_with::<PanelState>();
    if panels.is_empty() {
        return;
    }
    // Edits from the panel's controls.
    let sliders: Vec<SliderChange> = events::<SliderChange>(world).to_vec();
    let switches: Vec<SwitchChanged> = events::<SwitchChanged>(world).to_vec();
    let mut buttons = Vec::new();
    for panel in &panels {
        let Some(state) = world.get::<PanelState>(*panel).cloned() else {
            continue;
        };
        for change in &sliders {
            if let Some((_, _, name)) = state.rows.iter().find(|(c, ..)| *c == change.control) {
                set(world, name, change.value as f32);
            }
        }
        for change in &switches {
            if let Some((_, _, name)) = state.rows.iter().find(|(c, ..)| *c == change.entity) {
                set(world, name, if change.checked { 1.0 } else { 0.0 });
            }
        }
        buttons.push((state.copy, state.reset));
    }
    let pressed = take_action_intents_matching(world, |_, intent| {
        buttons
            .iter()
            .any(|(copy, reset)| intent.entity == *copy || intent.entity == *reset)
    });
    for intent in pressed {
        if buttons.iter().any(|(copy, _)| intent.entity == *copy) {
            let text = values(world);
            if world.resource::<Clipboard>().is_none() {
                world.insert_resource(Clipboard::default());
            }
            if let Some(clipboard) = world.resource_mut::<Clipboard>() {
                clipboard.text = text;
                clipboard.dirty = true;
            }
        } else {
            reset(world);
        }
    }
    // Rows for every value, in order, showing the current value.
    let entries = world
        .resource::<Tuning>()
        .map(|t| t.entries.clone())
        .unwrap_or_default();
    for panel in panels {
        let Some(mut state) = world.get::<PanelState>(panel).cloned() else {
            continue;
        };
        for (i, entry) in entries.iter().enumerate() {
            let id = UiId(0x7475_0000 + i as u64);
            let existing = state
                .rows
                .iter()
                .find(|(.., n)| *n == entry.name)
                .map(|(_, row, _)| *row);
            let row = match existing {
                Some(row) => row,
                None => {
                    // A slider with its value at the end, or a name and a switch.
                    let row = world.spawn((
                        Layout {
                            width: Size::Fill,
                            gap: crate::Space::X8.points(),
                            ..Layout::row()
                        },
                        Align {
                            items: Items::End,
                            ..Align::default()
                        },
                    ));
                    set_parent(world, row, state.list);
                    if let Kind::Toggle { .. } = entry.kind {
                        let name = crate::text(world, row, &entry.name, Typography::Label).ok();
                        if let Some(l) = name.and_then(|n| world.get_mut::<Layout>(n)) {
                            l.width = Size::Fill;
                        }
                    }
                    row
                }
            };
            let control = match entry.kind {
                Kind::Number { min, max, .. } => {
                    let mut props = SliderProps::new(entry.name.clone());
                    let span = max - min;
                    props.range = NumberRange {
                        min,
                        max,
                        step: span / 100.0,
                        page: span / 10.0,
                    };
                    let slider = Slider::mount(world, row, id, props, entry.value).map(|h| h.root);
                    if let Ok(root) = slider {
                        if let Some(l) = world.get_mut::<Layout>(root) {
                            l.width = Size::Fill;
                        }
                    }
                    // The value, after the slider.
                    let shown = show(entry);
                    let caption = children_of(world, row)
                        .into_iter()
                        .find(|e| Ok(*e) != slider && world.has::<Label>(*e));
                    match caption {
                        Some(c) => {
                            if let Some(l) = world.get_mut::<Label>(c) {
                                if l.text != shown {
                                    l.text = shown;
                                }
                            }
                        }
                        None => {
                            if let Ok(c) = crate::text(world, row, &shown, Typography::Secondary) {
                                if let Some(l) = world.get_mut::<Layout>(c) {
                                    l.width = Size::Px(44.0);
                                }
                            }
                        }
                    }
                    slider
                }
                Kind::Toggle { .. } => {
                    Switch::mount(world, row, id, &entry.name, entry.value != 0.0, true)
                        .map(|h| h.root)
                }
            };
            if let Ok(control) = control {
                if !state.rows.iter().any(|(.., n)| *n == entry.name) {
                    state.rows.push((control, row, entry.name.clone()));
                }
            }
        }
        world.insert(panel, state);
    }
}
