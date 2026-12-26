//! A month to pick a day from, under a header the kit keeps, and colour
//! pickers over `rndr_ui`'s.

use rndr_core::{children_of, Align, Color, Items, Justify, Semantics, Size, World};
use rndr_core::{set_parent, take_action_intents_matching, Component, Entity, Icon, Label, Layout};
use rndr_ui::controls::{ButtonProps, ButtonVariant, HostIntent, IconButton};
use rndr_ui::desktop::{color_hex, ColorPicker as UiPicker, ColorPickerProps, ColorWell as UiWell};
use rndr_ui::{CalendarDate, MonthPicker, MonthProps, Space, Typography, UiError, UiId, UiTheme};

use super::{Route, Tree};
use crate::element::{ColorPicker, ColorWell, Colors, DatePicker};

/// What a date picker shows, kept so its own buttons can change the month
/// between views.
#[derive(Clone)]
struct DateState {
    title: Entity,
    prev: Entity,
    next: Entity,
    month: Entity,
    /// The first of the month shown.
    shown: CalendarDate,
    /// The day the view last chose.
    asked: Option<CalendarDate>,
    props: MonthProps,
    marked: Vec<CalendarDate>,
    path: String,
}
impl Component for DateState {}

pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "December 2026".
fn month_name(date: CalendarDate) -> String {
    let (year, month, _) = date.ymd();
    format!("{} {year}", MONTHS[month as usize - 1])
}

/// Today by the system clock, in UTC.
pub(super) fn clock_today() -> CalendarDate {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400);
    let epoch = CalendarDate::new(1970, 1, 1).expect("1970-01-01 exists");
    epoch.add_days(days.min(i32::MAX as u64) as i32)
}

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn date_picker(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        date: DatePicker<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if date.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let state = old.and_then(|host| world.get::<DateState>(host).cloned());
        let host = match old.filter(|_| state.is_some()) {
            Some(host) => host,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let gap = world
                    .resource::<UiTheme>()
                    .cloned()
                    .unwrap_or_default()
                    .space(Space::X4);
                let host = world.spawn((Layout {
                    gap,
                    ..Layout::column()
                },));
                set_parent(world, host, parent);
                host
            }
        };
        if let Some(layout) = world.get_mut::<Layout>(host) {
            layout.width = date.width;
        }
        // The month follows a newly chosen day; otherwise it stays where
        // the buttons left it.
        let shown = match &state {
            Some(state) if date.selected == state.asked => state.shown,
            Some(state) => date.selected.map_or(state.shown, CalendarDate::month_start),
            None => date
                .selected
                .or(date.today)
                .unwrap_or_else(clock_today)
                .month_start(),
        };
        let (title, prev, next) = match &state {
            Some(state) => (state.title, state.prev, state.next),
            None => {
                let gap = world.get::<Layout>(host).map_or(0.0, |l| l.gap);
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
                let gap = world.spawn((Layout {
                    width: Size::Fill,
                    ..Layout::row()
                },));
                set_parent(world, gap, header);
                let button = |world: &mut World, n: u64, icon: Icon, name: &str| {
                    let mut props = ButtonProps::new("", HostIntent::Command(n));
                    props.variant = ButtonVariant::Quiet;
                    IconButton::icon(world, header, UiId(n), icon, name, props).map(|h| h.root)
                };
                let prev = button(world, 1, Icon::ChevronLeft, "Previous month")?;
                let next = button(world, 2, Icon::ChevronRight, "Next month")?;
                (title, prev, next)
            }
        };
        let mut props = MonthProps::new(date.label, shown);
        props.selected = date.selected;
        props.today = date.today;
        props.enabled = date.enabled;
        let mut state = DateState {
            title,
            prev,
            next,
            month: host,
            shown,
            asked: date.selected,
            props,
            marked: date.marked,
            path: path.to_string(),
        };
        self.show_month(world, host, &mut state)?;
        let send = date.on_select.filter(|_| date.enabled);
        let selected = date.selected;
        self.routes
            .insert(state.month, Route::Date { send, selected });
        self.routes.insert(prev, Route::DateNav { host, step: -1 });
        self.routes.insert(next, Route::DateNav { host, step: 1 });
        self.paths.insert(format!("{path}/prev"), prev);
        self.paths.insert(format!("{path}/next"), next);
        world.insert(host, state);
        Ok(host)
    }

    /// Mount the month `state` says, name it, and give its days paths.
    fn show_month(
        &mut self,
        world: &mut World,
        host: Entity,
        state: &mut DateState,
    ) -> Result<(), UiError> {
        state.props.month = state.shown;
        let handle = MonthPicker::mount(world, host, UiId(1), state.props.clone(), &state.marked)?;
        state.month = handle.root;
        if let Some(label) = world.get_mut::<Label>(state.title) {
            let name = month_name(state.shown);
            if label.text != name {
                label.text = name;
            }
        }
        let prefix = format!("{}/day/", state.path);
        self.paths.retain(|path, _| !path.starts_with(&prefix));
        let mut day = state.shown;
        while day.month_start() == state.shown {
            if let Ok(Some(cell)) = handle.day(world, day) {
                self.paths.insert(format!("{prefix}{}", day.ymd().2), cell);
            }
            day = day.add_days(1);
        }
        Ok(())
    }

    /// The months either side, from a date picker's own buttons. Nothing is
    /// chosen, so the app hears nothing.
    pub(crate) fn date_nav(&mut self, world: &mut World) {
        let routes = &self.routes;
        let pressed = take_action_intents_matching(world, |_, intent| {
            matches!(routes.get(&intent.entity), Some(Route::DateNav { .. }))
        });
        for intent in pressed {
            let Some(&Route::DateNav { host, step }) = self.routes.get(&intent.entity) else {
                continue;
            };
            let Some(mut state) = world.get::<DateState>(host).cloned() else {
                continue;
            };
            state.shown = state.shown.add_months(step);
            if self.show_month(world, host, &mut state).is_ok() {
                world.insert(host, state);
            }
        }
    }

    pub(super) fn color_picker(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        picker: ColorPicker<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let Colors {
            label,
            value,
            swatches,
            on_change,
            on_commit,
        } = picker.0;
        let props = ColorPickerProps::new(label).swatches(swatches.clone());
        let handle = UiPicker::mount(world, parent, id, props, value)?;
        self.name_swatches(world, handle.root, &swatches, path);
        self.routes.insert(
            handle.root,
            Route::Color {
                change: on_change,
                commit: on_commit,
            },
        );
        // Its path names the square, which takes focus and arrows.
        self.targets.insert(handle.root, handle.square);
        Ok(handle.root)
    }

    pub(super) fn color_well(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        well: ColorWell<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let Colors {
            label,
            value,
            swatches,
            on_change,
            on_commit,
        } = well.0;
        let props = ColorPickerProps::new(label).swatches(swatches.clone());
        let handle = UiWell::mount(world, parent, id, props, value)?;
        self.name_swatches(world, handle.picker.root, &swatches, path);
        self.routes.insert(
            handle.root,
            Route::Color {
                change: on_change,
                commit: on_commit,
            },
        );
        Ok(handle.root)
    }

    /// `{path}/swatch/{n}` for each swatch, found by the hex code it is
    /// named by, in the picker under `root`.
    fn name_swatches(&mut self, world: &World, root: Entity, swatches: &[Color], path: &str) {
        let mut found = Vec::new();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if world.has::<rndr_core::Focusable>(e) {
                if let Some(name) = world.get::<Semantics>(e).and_then(|s| s.name.clone()) {
                    found.push((e, name));
                }
            }
            stack.extend(children_of(world, e));
        }
        let mut taken = Vec::new();
        for (n, color) in swatches.iter().enumerate() {
            let hex = color_hex(*color);
            let swatch = found
                .iter()
                .find(|(e, name)| *name == hex && !taken.contains(e))
                .map(|(e, _)| *e);
            if let Some(swatch) = swatch {
                taken.push(swatch);
                self.paths.insert(format!("{path}/swatch/{n}"), swatch);
            }
        }
    }
}
