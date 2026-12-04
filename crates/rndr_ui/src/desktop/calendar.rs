//! Month calendars: a compact picker, and a full month with events.
//!
//! Both show six weeks from Sunday and are controlled: the host mounts the
//! month, the selected day and today, and a pick arrives as a [`MonthPicked`]
//! the host accepts by mounting again. Neither paints a plane of its own, so
//! each rests on whatever surface holds it.
mod date;
mod lanes;
use super::*;
use crate::UiColor;
pub use date::CalendarDate;
use lanes::{plan, Item, Slot};
use std::sync::Arc;

/// A compact month for choosing a day. Marked days carry a dot.
pub struct MonthPicker;
/// A full month of events that grows with its parent.
pub struct MonthView;

/// What both month calendars show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonthProps {
    /// Nonblank accessible name.
    pub label: String,
    /// Any day in the month to show.
    pub month: CalendarDate,
    /// The chosen day. It is also the calendar's Tab stop.
    pub selected: Option<CalendarDate>,
    /// Today, marked in the accent colour.
    pub today: Option<CalendarDate>,
    /// Disabled calendars cannot be picked from.
    pub enabled: bool,
}
impl MonthProps {
    /// An enabled calendar of the month holding `month`.
    pub fn new(label: impl Into<String>, month: CalendarDate) -> Self {
        Self {
            label: label.into(),
            month,
            selected: None,
            today: None,
            enabled: true,
        }
    }
}

/// One event in a [`MonthView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonthEvent {
    /// Host's identity, unique in the list.
    pub id: u64,
    /// Visible title.
    pub title: String,
    /// Start time as it should read. Blank for an all-day event.
    pub time: String,
    /// First day.
    pub first: CalendarDate,
    /// Last day, inclusive.
    pub last: CalendarDate,
}

/// What a person picked in a month calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthPick {
    /// A day, by pointer, keyboard or assistive technology.
    Day(CalendarDate),
    /// An event, by [`MonthEvent::id`].
    Event(u64),
    /// The count of events a day had no room for.
    More(CalendarDate),
}

/// A pick the host has not necessarily accepted yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonthPicked {
    /// Calendar root.
    pub control: Entity,
    /// What was picked.
    pub pick: MonthPick,
}
impl Event for MonthPicked {}

/// Retained month calendar of either kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonthHandle {
    /// Stable root.
    pub root: Entity,
    /// The six weeks, without the weekday names. Style it to give the month a
    /// surface.
    pub sheet: Entity,
}

#[derive(Clone, Copy)]
struct Cell {
    root: Entity,
    badge: Entity,
    label: Entity,
    dot: Option<Entity>,
}
#[derive(Clone, Copy)]
struct Bar {
    root: Entity,
    label: Entity,
    pick: MonthPick,
    filled: bool,
}
#[derive(Clone)]
struct MonthState {
    props: MonthProps,
    sheet: Entity,
    /// Glides when the month changes.
    body: Entity,
    cells: Vec<Cell>,
    /// Over each week's cells, holding its event rows. Empty in a picker.
    overlays: Vec<Entity>,
    marked: Arc<[CalendarDate]>,
    events: Arc<[MonthEvent]>,
    bars: Vec<Bar>,
    /// Event rows that fit and whether times do, when `bars` were built.
    fit: Option<(usize, bool)>,
    /// Keyboard movement waiting for the host to accept its day.
    follow: Option<CalendarDate>,
}
impl Component for MonthState {}
#[derive(Clone, Copy)]
struct CellOf {
    control: Entity,
    index: i32,
}
impl Component for CellOf {}
#[derive(Clone, Copy)]
struct BarOf {
    control: Entity,
    pick: MonthPick,
}
impl Component for BarOf {}

/// Height of the weekday names.
const NAMES: f32 = 24.0;
const BADGE: f32 = 26.0;
const PICKER_ROW: f32 = 34.0;
const DOT: f32 = 4.0;
/// Event rows start under the day numbers.
const EVENTS_TOP: f32 = 34.0;
const BAR: f32 = 22.0;
/// Days at least this wide show start times.
const TIMES: f32 = 150.0;
/// Event rows before the first layout says how many fit.
const FIRST_LANES: usize = 2;

impl MonthPicker {
    /// Mount or reconcile by key. `marked` days show a dot.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: MonthProps,
        marked: &[CalendarDate],
    ) -> Result<MonthHandle, UiError> {
        let handle = mount(world, parent, id, props, Family::MonthPicker)?;
        world.get_mut::<MonthState>(handle.root).unwrap().marked = marked.into();
        Ok(handle)
    }
}
impl MonthView {
    /// Mount or reconcile by key. Events on one day show in the order given,
    /// after any that span more days. Days without room say how many are left.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: MonthProps,
        events: &[MonthEvent],
    ) -> Result<MonthHandle, UiError> {
        let mut seen: Vec<u64> = events.iter().map(|e| e.id).collect();
        seen.sort_unstable();
        seen.dedup();
        if seen.len() != events.len() {
            return Err(UiError::InvalidProps);
        }
        let handle = mount(world, parent, id, props, Family::MonthView)?;
        let state = world.get_mut::<MonthState>(handle.root).unwrap();
        if *state.events != *events {
            state.events = events.into();
            state.fit = None;
        }
        Ok(handle)
    }
}

impl MonthHandle {
    fn state(self, world: &World) -> Result<MonthState, UiError> {
        let s = world.get::<MonthState>(self.root).ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && slot(world, self.root, s.sheet, self.root)
            && slot(world, self.root, s.body, s.sheet)
            && s.cells.iter().all(|c| world.is_alive(c.root));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// The cell showing `date`, when the month shows it. Focus it, or read its
    /// rect. Cells stay put while the month changes under them.
    pub fn day(self, world: &World, date: CalendarDate) -> Result<Option<Entity>, UiError> {
        let s = self.state(world)?;
        Ok(cell(&s, date).map(|c| c.root))
    }
    /// What picking `entity`, or the day or event holding it, would pick. Use
    /// it to hang one menu from the calendar: event bars are rebuilt when the
    /// events or the room for them changes.
    pub fn pick_at(self, world: &World, entity: Entity) -> Option<MonthPick> {
        let mut at = Some(entity);
        while let Some(e) = at.filter(|e| *e != self.root) {
            if let Some((control, date)) = date_of(world, e) {
                return (control == self.root).then_some(MonthPick::Day(date));
            }
            if let Some(bar) = world.get::<BarOf>(e) {
                return (bar.control == self.root).then_some(bar.pick);
            }
            at = world.get::<Parent>(e).map(|p| p.entity);
        }
        None
    }
    /// Remove the calendar.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

/// The first day shown: the Sunday on or before the 1st.
fn first(props: &MonthProps) -> CalendarDate {
    props.month.month_start().week_start()
}
fn cell(s: &MonthState, date: CalendarDate) -> Option<Cell> {
    let index = usize::try_from(date.days_since(first(&s.props))).ok()?;
    s.cells.get(index).copied()
}

fn mount(
    world: &mut World,
    parent: Entity,
    id: UiId,
    props: MonthProps,
    family: Family,
) -> Result<MonthHandle, UiError> {
    if props.label.trim().is_empty() {
        return Err(UiError::InvalidProps);
    }
    let (root, fresh) = match existing(world, parent, id, family)? {
        Some(root) => (root, false),
        None => (build(world, parent, id, family, &props)?, true),
    };
    let sheet = world.get::<MonthState>(root).ok_or(UiError::Stale)?.sheet;
    let handle = MonthHandle { root, sheet };
    let mut s = handle.state(world)?;
    name(world, root, &props.label);
    if props.enabled {
        world.remove::<ControlDisabled>(root);
    } else {
        world.insert(root, ControlDisabled);
    }
    let (from, to) = (s.props.month.month_start(), props.month.month_start());
    s.props = props;
    if fresh || from != to {
        s.fit = None;
        let start = first(&s.props);
        for (i, c) in s.cells.iter().enumerate() {
            let date = start.add_days(i as i32);
            world.get_mut::<Label>(c.label).unwrap().text = date.ymd().2.to_string();
            name(world, c.root, &date.long_name());
        }
    }
    // Headless steps have no running clock, and would stay faded out.
    let live = world.resource::<Time>().is_some_and(|t| !t.delta.is_zero());
    if !fresh && from != to && live {
        let offset = if to > from { 24.0 } else { -24.0 };
        motion::enter(
            world,
            s.body,
            motion::Transition {
                offset: [offset, 0.0],
                ..motion::Transition::fade()
            },
        );
    }
    let follow = s.follow.take().filter(|d| s.props.selected == Some(*d));
    let target = follow.and_then(|d| cell(&s, d));
    world.insert(root, s);
    if let Some(c) = target {
        request_focus(world, c.root);
    }
    Ok(handle)
}

fn part(world: &mut World, root: Entity, parent: Entity, layout: Layout) -> Entity {
    let e = world.spawn((layout,));
    own(world, root, e, parent);
    e
}
fn fill(layout: Layout) -> Layout {
    Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..layout
    }
}
/// Text at its own size, without a control's insets.
fn words(
    world: &mut World,
    root: Entity,
    parent: Entity,
    value: &str,
    kind: Typography,
) -> Result<Entity, UiError> {
    let label = crate::text(world, parent, value, kind)?;
    world.insert(label, Owned(root));
    world.get_mut::<Layout>(label).unwrap().width = Size::Hug;
    world.insert(
        label,
        LabelBox {
            inset_x: 0.0,
            inset_y: 0.0,
            min_height: 0.0,
        },
    );
    world.get_mut::<Label>(label).unwrap().overflow = TextOverflow::Visible;
    Ok(label)
}

fn build(
    world: &mut World,
    parent: Entity,
    id: UiId,
    family: Family,
    props: &MonthProps,
) -> Result<Entity, UiError> {
    let compact = family == Family::MonthPicker;
    let tall = |layout: Layout| Layout {
        height: if compact { Size::Hug } else { Size::Fill },
        ..fill(layout)
    };
    let root = root(world, parent, id, family, tall(Layout::column()));
    let names = part(
        world,
        root,
        root,
        Layout {
            height: Size::Px(NAMES),
            ..fill(Layout::row())
        },
    );
    // Pinned over the space kept above the sheet, so they paint after it and
    // a frosted sheet does not smear them.
    world.insert(
        names,
        Absolute {
            bottom: None,
            ..Absolute::fill(0.0)
        },
    );
    world.insert(
        root,
        rndr_core::Padding {
            top: NAMES,
            ..rndr_core::Padding::all(0.0)
        },
    );
    for day in date::WEEKDAYS {
        let slot = part(world, root, names, fill(Layout::column()));
        world.insert(slot, Align::center());
        let text = &day[..if compact { 1 } else { 3 }];
        let label = words(world, root, slot, text, Typography::Caption)?;
        ink(world, label, Token::Secondary, Typography::Caption);
    }
    let sheet = part(world, root, root, tall(Layout::column()));
    let body = part(world, root, sheet, tall(Layout::column()));
    let (mut cells, mut overlays) = (Vec::new(), Vec::new());
    for week in 0..6 {
        let row = part(
            world,
            root,
            body,
            Layout {
                height: if compact {
                    Size::Px(PICKER_ROW)
                } else {
                    Size::Fill
                },
                ..fill(Layout::row())
            },
        );
        for day in 0..7 {
            cells.push(build_cell(world, root, row, week * 7 + day, compact)?);
        }
        if !compact {
            let over = part(world, root, row, fill(Layout::column()));
            world.insert(
                over,
                Absolute {
                    top: Some(EVENTS_TOP),
                    ..Absolute::fill(0.0)
                },
            );
            world.insert(over, PointerPassThrough);
            overlays.push(over);
        }
    }
    world.insert(
        root,
        MonthState {
            props: props.clone(),
            sheet,
            body,
            cells,
            overlays,
            marked: Arc::new([]),
            events: Arc::new([]),
            bars: Vec::new(),
            fit: None,
            follow: None,
        },
    );
    Ok(root)
}

fn build_cell(
    world: &mut World,
    control: Entity,
    row: Entity,
    index: i32,
    compact: bool,
) -> Result<Cell, UiError> {
    let root = part(world, control, row, fill(Layout::column()));
    let align = if compact {
        Align::center()
    } else {
        world.insert(root, rndr_core::Padding::all(Space::X4.points()));
        Align {
            items: Items::Center,
            ..Align::default()
        }
    };
    world.insert(root, align);
    button(world, root, "rndr-ui:month-day", pick_day);
    world.insert(root, Focusable);
    world.insert(root, KeyNavigation(navigate));
    world.insert(root, CellOf { control, index });
    let badge = part(world, control, root, box_size(BADGE, BADGE));
    world.insert(badge, Align::center());
    world.insert(badge, Radius(BADGE * 0.5));
    let label = words(world, control, badge, "0", Typography::Label)?;
    let dot = compact.then(|| {
        let dot = part(world, control, badge, box_size(DOT, DOT));
        let left = (BADGE - DOT) * 0.5;
        world.insert(dot, absolute(left, BADGE - DOT));
        world.insert(dot, Radius(DOT * 0.5));
        dot
    });
    Ok(Cell {
        root,
        badge,
        label,
        dot,
    })
}

fn send_pick(world: &mut World, control: Entity, pick: MonthPick) {
    if world
        .get::<MonthState>(control)
        .is_some_and(|s| s.props.enabled)
    {
        send(world, MonthPicked { control, pick });
    }
}
fn date_of(world: &World, cell: Entity) -> Option<(Entity, CalendarDate)> {
    let c = world.get::<CellOf>(cell)?;
    let s = world.get::<MonthState>(c.control)?;
    Some((c.control, first(&s.props).add_days(c.index)))
}
fn pick_day(world: &mut World, cell: Entity) {
    if let Some((control, date)) = date_of(world, cell) {
        send_pick(world, control, MonthPick::Day(date));
    }
}
fn pick_bar(world: &mut World, bar: Entity) {
    if let Some(b) = world.get::<BarOf>(bar).copied() {
        send_pick(world, b.control, b.pick);
    }
}

/// Arrows move by day and week, Home and End to the ends of the week, Page Up
/// and Page Down by month. Focus follows once the host accepts the day.
fn navigate(world: &mut World, cell: Entity, key: &KeyEvent) -> bool {
    let Some((control, date)) = date_of(world, cell) else {
        return false;
    };
    let LogicalKey::Named(named) = key.logical else {
        return false;
    };
    let to = match named {
        NamedKey::ArrowLeft => date.add_days(-1),
        NamedKey::ArrowRight => date.add_days(1),
        NamedKey::ArrowUp => date.add_days(-7),
        NamedKey::ArrowDown => date.add_days(7),
        NamedKey::Home => date.week_start(),
        NamedKey::End => date.week_start().add_days(6),
        NamedKey::PageUp => date.add_months(-1),
        NamedKey::PageDown => date.add_months(1),
        _ => return false,
    };
    if key.released || key.synthetic {
        return !key.released;
    }
    world.get_mut::<MonthState>(control).unwrap().follow = Some(to);
    send_pick(world, control, MonthPick::Day(to));
    true
}

fn ink(world: &mut World, label: Entity, token: Token, typography: Typography) {
    world.insert(
        label,
        UiRecipe(UiStyle {
            foreground: Some(token.into()),
            typography: Some(typography),
            ..UiStyle::default()
        }),
    );
}
fn wash(world: &mut World, e: Entity, color: Color) {
    world.insert(
        e,
        UiRecipe(UiStyle {
            background: Some(UiColor::Explicit(color)), // design-lint: A theme ink at the computed coverage, or clear.
            ..UiStyle::default()
        }),
    );
}

fn build_bars(world: &mut World, root: Entity, s: &mut MonthState, lanes: usize, times: bool) {
    for over in s.overlays.clone() {
        for row in children_of(world, over) {
            let mut owned = vec![row];
            let mut i = 0;
            while i < owned.len() {
                owned.extend(children_of(world, owned[i]));
                i += 1;
            }
            forget_interaction_targets(world, &owned);
            despawn(world, row);
        }
    }
    s.bars.clear();
    let start = first(&s.props);
    for (week, over) in s.overlays.clone().into_iter().enumerate() {
        let week = start.add_days(week as i32 * 7);
        for items in plan(week, &s.events, lanes) {
            let row = part(
                world,
                root,
                over,
                Layout {
                    height: Size::Px(BAR),
                    ..fill(Layout::row())
                },
            );
            world.insert(row, Grid::equal(7, 0.0));
            world.insert(row, PointerPassThrough);
            let mut column = 0;
            for item in items {
                if item.column > column {
                    let gap = part(world, root, row, fill(Layout::row()));
                    world.insert(gap, GridSpan(item.column - column));
                    world.insert(gap, PointerPassThrough);
                }
                column = item.column + item.span;
                if let Ok(bar) = build_bar(world, root, row, s, week, item, times) {
                    s.bars.push(bar);
                }
            }
        }
    }
}

fn build_bar(
    world: &mut World,
    control: Entity,
    row: Entity,
    s: &MonthState,
    week: CalendarDate,
    item: Item,
    times: bool,
) -> Result<Bar, UiError> {
    // The slot spans its days exactly; the bar sits a little inside it.
    let slot = part(
        world,
        control,
        row,
        Layout {
            height: Size::Px(BAR),
            padding: Space::X2.points(),
            ..fill(Layout::row())
        },
    );
    world.insert(slot, GridSpan(item.span));
    world.insert(slot, PointerPassThrough);
    let root = part(
        world,
        control,
        slot,
        Layout {
            gap: Space::X4.points(),
            ..fill(Layout::row())
        },
    );
    world.insert(
        root,
        Align {
            items: Items::Center,
            ..Align::default()
        },
    );
    world.insert(
        root,
        rndr_core::Padding {
            left: Space::X4.points(),
            right: Space::X4.points(),
            ..rndr_core::Padding::all(0.0)
        },
    );
    button(world, root, "rndr-ui:month-event", pick_bar);
    world.insert(root, Focusable);
    let (pick, filled, title, spoken) = match item.slot {
        Slot::Event {
            index,
            begins,
            ends,
        } => {
            let e = &s.events[index];
            // A bar that carries on into another week is cut square there.
            let corner = |here: bool| if here { Space::X4.points() } else { 0.0 };
            let (l, r) = (corner(begins), corner(ends));
            world.insert(root, Corners([l, r, r, l]));
            let when = if e.time.is_empty() {
                "All day"
            } else {
                &e.time
            };
            let spoken = format!("{}, {when}, {}", e.title, e.first.long_name());
            let filled = e.time.is_empty() || e.last > e.first;
            (MonthPick::Event(e.id), filled, e.title.clone(), spoken)
        }
        Slot::More(count) => {
            let date = week.add_days(item.column as i32);
            let spoken = format!("{count} more events on {}", date.long_name());
            world.insert(root, Corners([Space::X4.points(); 4]));
            (
                MonthPick::More(date),
                false,
                format!("{count} more"),
                spoken,
            )
        }
    };
    name(world, root, &spoken);
    world.insert(root, BarOf { control, pick });
    if matches!(pick, MonthPick::Event(_)) && !filled {
        let dot = part(world, control, root, box_size(DOT + 2.0, DOT + 2.0));
        world.insert(dot, Radius(DOT * 0.5 + 1.0));
        recipe(world, dot, Token::Accent, None);
    }
    let shown = if title.trim().is_empty() {
        "Untitled"
    } else {
        &title
    };
    let label = words(world, control, root, shown, Typography::Caption)?;
    world.get_mut::<Layout>(label).unwrap().width = Size::Fill;
    world.get_mut::<Label>(label).unwrap().overflow = TextOverflow::Ellipsis;
    if let (true, Slot::Event { index, .. }) = (times, item.slot) {
        if !s.events[index].time.is_empty() {
            let time = words(
                world,
                control,
                root,
                &s.events[index].time,
                Typography::Caption,
            )?;
            ink(world, time, Token::Secondary, Typography::Caption);
        }
    }
    Ok(Bar {
        root,
        label,
        pick,
        filled,
    })
}

/// Per frame: event rows for the room there is, then fills, inks and focus.
pub(crate) fn sync(world: &mut World) {
    let roots = world.entities_with::<MonthState>();
    if roots.is_empty() {
        return;
    }
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let accent = theme.color(Token::Accent);
    // A neutral answer to the pointer, over whatever holds the month.
    let touch = |pressed: bool, hovered: bool| match (pressed, hovered) {
        (true, _) => theme.color(Token::ControlPressed),
        (_, true) => theme.color(Token::ControlHover),
        _ => Color::TRANSPARENT,
    };
    let half = |color: Color| color.with_alpha(color.a * 0.5);
    let mut hover = world.resource::<Input>().and_then(|input| {
        let [x, y] = input.pointer.position;
        hit_test(world, x, y)
    });
    while let Some(e) = hover.filter(|e| !world.has::<CellOf>(*e) && !world.has::<BarOf>(*e)) {
        hover = world.get::<Parent>(e).map(|p| p.entity);
    }
    let focus = world
        .resource::<Focus>()
        .and_then(|f| f.entity)
        .filter(|_| crate::style::focus_visible(world));
    let ring = |world: &mut World, e: Entity, focused: bool| {
        if focused {
            world.insert(e, crate::style::keyboard_focus_ring(&theme));
        } else {
            world.remove::<Border>(e);
        }
    };
    for root in roots {
        let Some(sheet) = world.get::<MonthState>(root).map(|s| s.sheet) else {
            continue;
        };
        let Ok(mut s) = (MonthHandle { root, sheet }).state(world) else {
            continue;
        };
        if let Some(over) = s.overlays.first() {
            let fit = world
                .get::<Rect>(*over)
                .filter(|r| r.w > 0.0)
                .map_or((FIRST_LANES, false), |r| {
                    ((r.h / BAR).max(0.0) as usize, r.w / 7.0 >= TIMES)
                });
            if s.fit != Some(fit) {
                build_bars(world, root, &mut s, fit.0, fit.1);
                s.fit = Some(fit);
                world.insert(root, s.clone());
            }
        }
        let (start, month) = (first(&s.props), s.props.month.month_start());
        let end = start.add_days(s.cells.len() as i32);
        let shown = |d: &CalendarDate| (start..end).contains(d);
        let stop = s
            .props
            .selected
            .filter(shown)
            .or(s.props.today.filter(shown))
            .unwrap_or(month);
        let state = |world: &World, e: Entity| {
            let on = access_details(world, e).activate;
            let pressed = on && interaction_pressed(world, e);
            (on, pressed, on && hover == Some(e))
        };
        for (i, c) in s.cells.iter().enumerate() {
            let date = start.add_days(i as i32);
            let (today, selected) = (s.props.today == Some(date), s.props.selected == Some(date));
            let (on, pressed, hovered) = state(world, c.root);
            let touched = touch(pressed, hovered);
            // The picker answers on its round badge, the month on its cell.
            let badge = if today {
                accent
            } else if selected {
                accent.with_alpha(0.3)
            } else if c.dot.is_some() {
                touched
            } else {
                Color::TRANSPARENT
            };
            wash(world, c.badge, badge);
            let outside = date.month_start() != month;
            let label = if !on {
                Token::Disabled
            } else if today {
                Token::OnAccent
            } else if outside {
                Token::Faint
            } else {
                Token::Text
            };
            let weight = if today || selected {
                Typography::Emphasis
            } else {
                Typography::Label
            };
            ink(world, c.label, label, weight);
            match c.dot {
                Some(dot) => {
                    let token = if today {
                        Token::OnAccent
                    } else {
                        Token::Accent
                    };
                    recipe(world, dot, token, None);
                    set_hidden(world, dot, !s.marked.contains(&date));
                    ring(world, c.badge, focus == Some(c.root));
                }
                None => {
                    let lit = if selected && !pressed && !hovered {
                        theme.color(Token::Selected)
                    } else {
                        touched
                    };
                    wash(world, c.root, half(lit));
                    if focus == Some(c.root) {
                        world.remove::<BorderSides>(c.root);
                        ring(world, c.root, true);
                    } else {
                        ring(world, c.root, false);
                        let line = |inner: bool| if inner { 1.0 } else { 0.0 };
                        world.insert(
                            c.root,
                            BorderSides {
                                color: theme.color(Token::SubtleStroke),
                                widths: [0.0, line(i % 7 < 6), line(i < 35), 0.0],
                                dash: None,
                            },
                        );
                    }
                }
            }
            world.insert(c.root, TabStop(date == stop));
            world.insert(c.root, SelectedState(selected));
        }
        for b in &s.bars {
            let (on, pressed, hovered) = state(world, b.root);
            let fill = match (b.filled, pressed || hovered) {
                (true, false) => accent.with_alpha(0.22),
                (true, true) => accent.with_alpha(0.34),
                (false, _) => touch(pressed, hovered),
            };
            wash(world, b.root, fill);
            let quiet = matches!(b.pick, MonthPick::More(_));
            let token = match (on, quiet) {
                (false, _) => Token::Disabled,
                (true, true) => Token::Secondary,
                (true, false) => Token::Text,
            };
            ink(world, b.label, token, Typography::Caption);
            ring(world, b.root, focus == Some(b.root));
        }
    }
}
