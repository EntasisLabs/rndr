//! A year's months to pick one from, composed in the kit from `rndr_ui`
//! buttons: the year under a header with its own buttons, then the months
//! in rows of four.

use rndr_core::{request_focus, set_parent, take_action_intents_matching, Align};
use rndr_core::{Component, Entity, Icon, Items, Justify, KeyEvent, KeyNavigation, Label, Layout};
use rndr_core::{LogicalKey, NamedKey, Size, World};
use rndr_ui::controls::{Button as UiButton, ButtonProps, ButtonVariant, HostIntent, IconButton};
use rndr_ui::{CalendarDate, Space, Typography, UiError, UiId, UiTheme};

use super::pickers::{clock_today, MONTHS};
use super::{Route, Tree};
use crate::element::MonthPicker;

/// What a month picker shows, kept so its year buttons can change the year
/// between views.
#[derive(Clone)]
struct MonthState {
    title: Entity,
    prev: Entity,
    next: Entity,
    rows: [Entity; 3],
    cells: [Entity; 12],
    /// The year shown.
    year: i32,
    /// The first of the month the view last gave.
    asked: Option<CalendarDate>,
    label: String,
    enabled: bool,
}
impl Component for MonthState {}

/// A month's button: its picker and which month, from 1.
#[derive(Clone, Copy)]
struct MonthCell {
    host: Entity,
    month: u32,
}
impl Component for MonthCell {}

/// Months in a row.
const ACROSS: usize = 4;

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn month_picker(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        picker: MonthPicker<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if picker.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let asked = picker.value.map(CalendarDate::month_start);
        let enabled = picker.enabled && picker.on_change.is_some();
        let old = old.and_then(|host| Some((host, world.get::<MonthState>(host).cloned()?)));
        let (host, state) = match old {
            Some((host, mut state)) => {
                // A newly given month shows its year; otherwise the year
                // stays where the buttons left it.
                if asked != state.asked {
                    state.year = asked.map_or(state.year, |d| d.ymd().0);
                }
                state.asked = asked;
                state.label = picker.label;
                state.enabled = enabled;
                state.cells = self.show_year(world, host, &state)?;
                if let Some(layout) = world.get_mut::<Layout>(host) {
                    layout.width = picker.width;
                }
                world.insert(host, state.clone());
                (host, state)
            }
            None => {
                let host = self.build_months(world, parent, picker.label, asked, enabled)?;
                if let Some(layout) = world.get_mut::<Layout>(host) {
                    layout.width = picker.width;
                }
                let state = world
                    .get::<MonthState>(host)
                    .cloned()
                    .ok_or(UiError::Stale)?;
                (host, state)
            }
        };
        let send = picker.on_change.filter(|_| enabled);
        for (n, cell) in state.cells.iter().enumerate() {
            self.paths.insert(format!("{path}/{}", n + 1), *cell);
            if let Some(send) = &send {
                let send = send.clone();
                self.routes.insert(*cell, Route::Month { host, send });
            }
        }
        self.routes
            .insert(state.prev, Route::MonthNav { host, step: -1 });
        self.routes
            .insert(state.next, Route::MonthNav { host, step: 1 });
        self.paths.insert(format!("{path}/prev"), state.prev);
        self.paths.insert(format!("{path}/next"), state.next);
        Ok(host)
    }

    fn build_months(
        &mut self,
        world: &mut World,
        parent: Entity,
        label: String,
        asked: Option<CalendarDate>,
        enabled: bool,
    ) -> Result<Entity, UiError> {
        if !world.is_alive(parent) || !world.has::<Layout>(parent) {
            return Err(UiError::Stale);
        }
        let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
        let gap = theme.space(Space::X4);
        let host = world.spawn((Layout {
            gap,
            ..Layout::column()
        },));
        set_parent(world, host, parent);
        let header = world.spawn((
            Layout {
                width: Size::Fill,
                gap,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ));
        set_parent(world, header, host);
        let title = rndr_ui::text(world, header, "", Typography::Emphasis)?;
        super::hug(world, title);
        let space = world.spawn((Layout {
            width: Size::Fill,
            ..Layout::row()
        },));
        set_parent(world, space, header);
        let button = |world: &mut World, n: u64, icon: Icon, name: &str| {
            let mut props = ButtonProps::new("", HostIntent::Command(n));
            props.variant = ButtonVariant::Quiet;
            IconButton::icon(world, header, UiId(n), icon, name, props).map(|h| h.root)
        };
        let prev = button(world, 1, Icon::ChevronLeft, "Previous year")?;
        let next = button(world, 2, Icon::ChevronRight, "Next year")?;
        // Side by side at the end, rather than sharing the header's room.
        super::hug(world, prev);
        super::hug(world, next);
        let row = |world: &mut World| {
            let row = world.spawn((Layout {
                width: Size::Fill,
                gap,
                ..Layout::row()
            },));
            set_parent(world, row, host);
            row
        };
        let rows = [row(world), row(world), row(world)];
        let year = asked.unwrap_or_else(clock_today).ymd().0;
        let mut state = MonthState {
            title,
            prev,
            next,
            rows,
            cells: [host; 12],
            year,
            asked,
            label,
            enabled,
        };
        state.cells = self.show_year(world, host, &state)?;
        world.insert(host, state);
        Ok(host)
    }

    /// Name the year and mount its months, the one asked for marked.
    fn show_year(
        &mut self,
        world: &mut World,
        host: Entity,
        state: &MonthState,
    ) -> Result<[Entity; 12], UiError> {
        if let Some(label) = world.get_mut::<Label>(state.title) {
            let name = state.year.to_string();
            if label.text != name {
                label.text = name;
            }
        }
        let mut cells = [host; 12];
        for (n, name) in MONTHS.iter().enumerate() {
            let month = n as u32 + 1;
            let date = CalendarDate::new(state.year, month, 1).ok_or(UiError::InvalidProps)?;
            let picked = state.asked == Some(date);
            let mut props = ButtonProps::new(&name[..3], HostIntent::Command(month as u64));
            props.name = Some(format!("{name} {}", state.year));
            if picked {
                props.description = format!("{} picked", state.label);
            }
            props.variant = if picked {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Quiet
            };
            props.enabled = state.enabled;
            let row = state.rows[n / ACROSS];
            let cell = UiButton::mount(world, row, UiId(month as u64), props)?.root;
            if let Some(layout) = world.get_mut::<Layout>(cell) {
                layout.width = Size::Fill;
            }
            world.insert(cell, MonthCell { host, month });
            world.insert(cell, KeyNavigation(month_key));
            cells[n] = cell;
        }
        Ok(cells)
    }

    /// A month picker's buttons: a month picks it in the year shown, and the
    /// year's buttons show the year before or after, picking nothing.
    pub(crate) fn month_picks(&mut self, world: &mut World) -> Vec<A> {
        let routes = &self.routes;
        let pressed = take_action_intents_matching(world, |_, intent| {
            matches!(
                routes.get(&intent.entity),
                Some(Route::Month { .. } | Route::MonthNav { .. })
            )
        });
        let mut actions = Vec::new();
        for intent in pressed {
            match self.routes.get(&intent.entity) {
                Some(Route::Month { host, send }) => {
                    let Some(state) = world.get::<MonthState>(*host) else {
                        continue;
                    };
                    let Some(cell) = world.get::<MonthCell>(intent.entity) else {
                        continue;
                    };
                    let Some(date) = CalendarDate::new(state.year, cell.month, 1) else {
                        continue;
                    };
                    // The month the view gave is its own echo.
                    if state.asked != Some(date) {
                        actions.push(send(date));
                    }
                }
                Some(&Route::MonthNav { host, step }) => {
                    let Some(mut state) = world.get::<MonthState>(host).cloned() else {
                        continue;
                    };
                    state.year += step;
                    if self.show_year(world, host, &state).is_ok() {
                        world.insert(host, state);
                    }
                }
                _ => {}
            }
        }
        actions
    }
}

/// Arrows move between months: left and right one, up and down a row.
fn month_key(world: &mut World, entity: Entity, event: &KeyEvent) -> bool {
    if event.released || event.modifiers.ctrl || event.modifiers.super_key || event.modifiers.alt {
        return false;
    }
    let Some(cell) = world.get::<MonthCell>(entity).copied() else {
        return false;
    };
    let by: i32 = match event.logical {
        LogicalKey::Named(NamedKey::ArrowLeft) => -1,
        LogicalKey::Named(NamedKey::ArrowRight) => 1,
        LogicalKey::Named(NamedKey::ArrowUp) => -(ACROSS as i32),
        LogicalKey::Named(NamedKey::ArrowDown) => ACROSS as i32,
        _ => return false,
    };
    let to = cell.month as i32 + by;
    if !(1..=12).contains(&to) {
        // At an edge the key is still the picker's.
        return true;
    }
    let Some(state) = world.get::<MonthState>(cell.host) else {
        return false;
    };
    let target = state.cells[to as usize - 1];
    request_focus(world, target);
    true
}
