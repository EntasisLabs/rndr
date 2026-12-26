//! One to seven days, hour by hour.
use super::blocks::{above, place, Block, DAY};
use super::drag::{dates, minute_at, Drag};
use super::*;

/// A few days side by side, with timed events where their hours are. It grows
/// with its parent and scrolls through the day.
pub struct HourGrid;

/// What an [`HourGrid`] shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HourProps {
    /// Nonblank accessible name.
    pub label: String,
    /// First day.
    pub first: CalendarDate,
    /// How many days, 1 to 7.
    pub days: usize,
    /// The chosen day. It is also the grid's Tab stop.
    pub selected: Option<CalendarDate>,
    /// Today and the minutes after midnight, marked in the accent colour.
    /// Mount again as time passes.
    pub now: Option<(CalendarDate, u16)>,
    /// Disabled grids cannot be picked from.
    pub enabled: bool,
    /// Dragging makes, moves and resizes events, reported as
    /// [`CalendarDragged`]. Otherwise it scrolls.
    pub editable: bool,
}
impl HourProps {
    /// An enabled grid of `days` days from `first`.
    pub fn new(label: impl Into<String>, first: CalendarDate, days: usize) -> Self {
        Self {
            label: label.into(),
            first,
            days,
            selected: None,
            now: None,
            enabled: true,
            editable: false,
        }
    }
}

/// Retained hour grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HourHandle {
    /// Stable root.
    pub root: Entity,
    /// Everything under the day names. Style it to give the grid a surface.
    pub sheet: Entity,
    /// The hours' scroll port.
    pub port: Entity,
}

#[derive(Clone, Copy)]
pub(super) struct Column {
    /// Day name and number, over the sheet.
    head: Entity,
    name: Entity,
    badge: Entity,
    number: Entity,
    /// The day's hours.
    pub body: Entity,
    /// Holds the day's blocks, over every hour line.
    blocks: Entity,
    /// Holds what is being dragged.
    ghost: Entity,
    now_slot: Entity,
    now: Entity,
}
#[derive(Clone)]
pub(super) struct HourState {
    pub props: HourProps,
    sheet: Entity,
    port: Entity,
    all_day: Entity,
    lanes: Entity,
    /// Glides when the dates change.
    area: Entity,
    pub columns: Vec<Column>,
    lines: Vec<Entity>,
    pub events: Arc<[CalendarItem]>,
    bars: Vec<Bar>,
    stale: bool,
    /// Scrolled to a useful hour once it had room.
    aimed: bool,
    follow: Option<CalendarDate>,
    pub drag: Option<Drag>,
    /// The range the ghosts show.
    ghost: Option<[i32; 2]>,
}
impl Component for HourState {}
/// Which ends of its event a block has.
#[derive(Clone, Copy)]
pub(super) struct Edges {
    pub begins: bool,
    pub ends: bool,
}
impl Component for Edges {}

/// Height of the day names.
const HEAD: f32 = 56.0;
/// Width of the hour names.
const GUTTER: f32 = 56.0;
pub(super) const HOUR: f32 = 52.0;
const HOUR_NAME: f32 = 16.0;
/// Most rows of all-day events.
const LANES: usize = 4;
const NOW: f32 = 2.0;
const NOW_DOT: f32 = 8.0;
/// Blocks at least this tall show their time under the title.
const TALL: f32 = 38.0;
/// The place of an event's bar above the hours, past any day's.
const ALL_DAY: usize = 7;

fn points(minutes: u16) -> f32 {
    f32::from(minutes) / 60.0 * HOUR
}
fn across() -> Layout {
    Layout {
        height: Size::Hug,
        ..fill(Layout::row())
    }
}

impl HourGrid {
    /// Mount or reconcile by key. Events lasting a day or more sit above the
    /// hours. Overlapping ones share their day's width.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: HourProps,
        events: &[CalendarItem],
    ) -> Result<HourHandle, UiError> {
        if props.label.trim().is_empty() || !(1..=7).contains(&props.days) {
            return Err(UiError::InvalidProps);
        }
        unique(events)?;
        let (root, fresh) = match existing(world, parent, id, Family::HourGrid)? {
            Some(root) => (root, false),
            None => (build(world, parent, id, &props)?, true),
        };
        let s = world.get::<HourState>(root).ok_or(UiError::Stale)?;
        let handle = HourHandle {
            root,
            sheet: s.sheet,
            port: s.port,
        };
        let mut s = handle.state(world)?;
        name(world, root, &props.label);
        if props.enabled {
            world.remove::<ControlDisabled>(root);
        } else {
            world.insert(root, ControlDisabled);
        }
        let (from, to) = (s.props.first, props.first);
        let moved = from != to || s.props.days != props.days;
        if moved || s.drag.as_ref().is_some_and(|d| d.settle.is_some()) {
            s.drag = None;
        }
        s.props = props;
        if *s.events != *events {
            s.events = events.into();
            s.stale = true;
        }
        if fresh || moved {
            s.stale = true;
            for (i, c) in s.columns.iter().enumerate() {
                let date = to.add_days(i as i32);
                let hidden = i >= s.props.days;
                for e in [c.head, c.body, c.blocks, c.ghost, c.now_slot] {
                    set_hidden(world, e, hidden);
                }
                world.get_mut::<Label>(c.name).unwrap().text =
                    date::WEEKDAYS[date.weekday()][..3].into();
                world.get_mut::<Label>(c.number).unwrap().text = date.ymd().2.to_string();
                let pick = CalendarPick::Day(date);
                for (e, spoken) in [
                    (c.head, date.long_name()),
                    (c.body, format!("Hours of {}", date.long_name())),
                ] {
                    name(world, e, &spoken);
                    let control = root;
                    world.insert(e, PickOf { control, pick });
                }
            }
        }
        if !fresh && moved {
            glide(world, s.area, to >= from);
        }
        let follow = s.follow.take().filter(|d| s.props.selected == Some(*d));
        let target = follow.and_then(|d| column(&s, d));
        world.insert(root, s);
        if let Some(c) = target {
            request_focus(world, c.head);
        }
        Ok(handle)
    }
}

impl HourHandle {
    fn state(self, world: &World) -> Result<HourState, UiError> {
        let s = world.get::<HourState>(self.root).ok_or(UiError::Stale)?;
        let valid = world.has::<Layout>(self.root)
            && slot(world, self.root, s.sheet, self.root)
            && slot(world, self.root, s.port, s.sheet)
            && [s.all_day, s.lanes, s.area]
                .iter()
                .chain(s.columns.iter().flat_map(|c| [&c.head, &c.body, &c.blocks]))
                .all(|e| world.is_alive(*e));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// The hours of `date`, when shown. Read its rect; midnight is at its top.
    pub fn day(self, world: &World, date: CalendarDate) -> Result<Option<Entity>, UiError> {
        let s = self.state(world)?;
        Ok(column(&s, date).map(|c| c.body))
    }
    /// What picking `entity`, or the day or event holding it, would pick. Use
    /// it to hang one menu from the grid: events are rebuilt when they change.
    pub fn pick_at(self, world: &World, entity: Entity) -> Option<CalendarPick> {
        pick_at(world, self.root, entity)
    }
    /// The bar or block showing event `id`, above the hours or on the first
    /// day it shows on, once the grid has been laid out. It keeps its entity
    /// while its event stays there, whatever else changes.
    pub fn event(self, world: &World, id: u64) -> Result<Option<Entity>, UiError> {
        let s = self.state(world)?;
        Ok(first_bar(&s.bars, id))
    }
    /// The day and the minutes after midnight under a point, to the hour or
    /// half hour. `None` outside the hours.
    pub fn time_at(self, world: &World, at: [f32; 2]) -> Option<(CalendarDate, u16)> {
        let s = self.state(world).ok()?;
        let port = world.get::<Rect>(s.port)?;
        let inside = at[1] >= port.y && at[1] < port.y + port.h;
        let minute = minute_at(world, &s, at).filter(|_| inside)?;
        let ([day, _], [start, _]) =
            dates(s.props.first, [minute / 30 * 30, minute / 30 * 30 + 30]);
        Some((day, start))
    }
    /// Remove the grid.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn column(s: &HourState, date: CalendarDate) -> Option<Column> {
    let index = usize::try_from(date.days_since(s.props.first)).ok()?;
    s.columns[..s.props.days].get(index).copied()
}

fn build(
    world: &mut World,
    parent: Entity,
    id: UiId,
    props: &HourProps,
) -> Result<Entity, UiError> {
    let root = root(world, parent, id, Family::HourGrid, fill(Layout::column()));
    let heads = part(
        world,
        root,
        root,
        Layout {
            height: Size::Px(HEAD),
            ..fill(Layout::row())
        },
    );
    // As in the month view: pinned, so a frosted sheet does not smear them.
    world.insert(
        heads,
        Absolute {
            bottom: None,
            left: Some(GUTTER),
            ..Absolute::fill(0.0)
        },
    );
    world.insert(
        root,
        rndr_core::Padding {
            top: HEAD,
            ..rndr_core::Padding::all(0.0)
        },
    );
    let sheet = part(world, root, root, fill(Layout::column()));
    let all_day = part(world, root, sheet, across());
    let side = part(world, root, all_day, box_size(GUTTER, BAR));
    world.insert(
        side,
        Align {
            items: Items::End,
            justify: Justify::Center,
        },
    );
    world.insert(
        side,
        rndr_core::Padding {
            right: Space::X8.points(),
            ..rndr_core::Padding::all(0.0)
        },
    );
    let label = words(world, root, side, "All day", Typography::Caption)?;
    ink(world, label, Token::Secondary, Typography::Caption);
    let lanes = part(
        world,
        root,
        all_day,
        Layout {
            height: Size::Hug,
            ..fill(Layout::column())
        },
    );
    world.insert(
        all_day,
        rndr_core::Padding {
            top: Space::X4.points(),
            bottom: Space::X4.points(),
            ..rndr_core::Padding::all(0.0)
        },
    );
    let port = part(world, root, sheet, fill(Layout::column()));
    world.insert(port, Scroll::default());
    let day = part(
        world,
        root,
        port,
        Layout {
            height: Size::Px(HOUR * 24.0),
            ..fill(Layout::row())
        },
    );
    let side = part(
        world,
        root,
        day,
        Layout {
            width: Size::Px(GUTTER),
            ..fill(Layout::column())
        },
    );
    let area = part(world, root, day, fill(Layout::row()));
    let layer = |world: &mut World| {
        let e = part(world, root, area, fill(Layout::row()));
        world.insert(e, Absolute::fill(0.0));
        world.insert(e, PointerPassThrough);
        e
    };
    let (rules, blocks) = (layer(world), layer(world));
    let (ghosts, nows) = (layer(world), layer(world));
    let mut lines = Vec::new();
    for hour in 1..24 {
        let top = hour as f32 * HOUR;
        let at = |top| Absolute {
            bottom: None,
            top: Some(top),
            ..Absolute::fill(0.0)
        };
        let row = part(
            world,
            root,
            side,
            Layout {
                height: Size::Px(HOUR_NAME),
                ..fill(Layout::column())
            },
        );
        world.insert(row, at(top - HOUR_NAME * 0.5));
        world.insert(
            row,
            Align {
                items: Items::End,
                justify: Justify::Center,
            },
        );
        world.insert(
            row,
            rndr_core::Padding {
                right: Space::X8.points(),
                ..rndr_core::Padding::all(0.0)
            },
        );
        let text = format!("{hour:02}:00");
        let label = words(world, root, row, &text, Typography::Caption)?;
        ink(world, label, Token::Secondary, Typography::Caption);
        let line = part(
            world,
            root,
            rules,
            Layout {
                height: Size::Px(1.0),
                ..fill(Layout::row())
            },
        );
        world.insert(line, at(top));
        world.insert(line, PointerPassThrough);
        lines.push(line);
    }
    let mut columns = Vec::new();
    for _ in 0..7 {
        let head = part(world, root, heads, fill(Layout::column()));
        world.insert(head, Align::center());
        let caption = words(world, root, head, "Sun", Typography::Caption)?;
        ink(world, caption, Token::Secondary, Typography::Caption);
        let badge = part(world, root, head, box_size(BADGE, BADGE));
        world.insert(badge, Align::center());
        world.insert(badge, Radius(BADGE * 0.5));
        let number = words(world, root, badge, "0", Typography::Label)?;
        let body = part(world, root, area, fill(Layout::column()));
        for e in [head, body] {
            button(world, e, "rndr-ui:hour-day", pick_bar);
            world.insert(e, Focusable);
            world.insert(e, KeyNavigation(navigate));
        }
        world.insert(body, TabStop(false));
        let over = part(world, root, blocks, fill(Layout::column()));
        world.insert(over, PointerPassThrough);
        let ghost = part(world, root, ghosts, fill(Layout::column()));
        world.insert(ghost, IgnorePointer);
        let now_slot = part(world, root, nows, fill(Layout::column()));
        world.insert(now_slot, PointerPassThrough);
        // As tall as its dot, with the line through the middle.
        let now = part(
            world,
            root,
            now_slot,
            Layout {
                height: Size::Px(NOW_DOT),
                ..fill(Layout::row())
            },
        );
        let line = part(
            world,
            root,
            now,
            Layout {
                height: Size::Px(NOW),
                ..fill(Layout::row())
            },
        );
        world.insert(
            line,
            Absolute {
                top: Some((NOW_DOT - NOW) * 0.5),
                bottom: None,
                ..Absolute::fill(0.0)
            },
        );
        let dot = part(world, root, now, box_size(NOW_DOT, NOW_DOT));
        world.insert(dot, absolute(0.0, 0.0));
        world.insert(dot, Radius(NOW_DOT * 0.5));
        for e in [now, line, dot] {
            world.insert(e, PointerPassThrough);
        }
        for e in [line, dot] {
            recipe(world, e, Token::Accent, None);
        }
        columns.push(Column {
            head,
            name: caption,
            badge,
            number,
            body,
            blocks: over,
            ghost,
            now_slot,
            now,
        });
    }
    world.insert(
        root,
        HourState {
            props: props.clone(),
            sheet,
            port,
            all_day,
            lanes,
            area,
            columns,
            lines,
            events: Arc::new([]),
            bars: Vec::new(),
            stale: true,
            aimed: false,
            follow: None,
            drag: None,
            ghost: None,
        },
    );
    Ok(root)
}

/// Left and right move by day, Home and End to the ends of the row, Page Up
/// and Page Down by as many days as it shows. Focus follows once accepted.
fn navigate(world: &mut World, day: Entity, key: &KeyEvent) -> bool {
    let Some(PickOf {
        control,
        pick: CalendarPick::Day(date),
    }) = world.get::<PickOf>(day).copied()
    else {
        return false;
    };
    let (Some(s), LogicalKey::Named(named)) = (world.get_mut::<HourState>(control), key.logical)
    else {
        return false;
    };
    let days = s.props.days as i32;
    let to = match named {
        NamedKey::ArrowLeft => date.add_days(-1),
        NamedKey::ArrowRight => date.add_days(1),
        NamedKey::Home => s.props.first,
        NamedKey::End => s.props.first.add_days(days - 1),
        NamedKey::PageUp => date.add_days(-days),
        NamedKey::PageDown => date.add_days(days),
        _ => return false,
    };
    if key.released || key.synthetic {
        return !key.released;
    }
    s.follow = Some(to);
    send_pick(world, control, CalendarPick::Day(to));
    true
}

fn rebuild(world: &mut World, root: Entity, s: &mut HourState) -> Result<(), UiError> {
    let (first, days) = (s.props.first, s.props.days);
    let mut pool = Pool::lift(world, &s.bars);
    clear(world, s.lanes);
    let long: Vec<_> = s.events.iter().filter(|e| above(e)).cloned().collect();
    let rows = plan(first, days, &long, LANES);
    set_hidden(world, s.all_day, rows.is_empty());
    // All-day bars by a place no day column has.
    let at = (root, &mut pool, ALL_DAY);
    s.bars = build_rows(world, at, s.lanes, (first, days), &long, rows, false);
    let mut built = Ok(());
    for (i, c) in s.columns.iter().enumerate() {
        clear(world, c.blocks);
        if i < days && built.is_ok() {
            for block in place(first.add_days(i as i32), &s.events) {
                let at = (root, &mut pool, i);
                match build_block(world, at, c.blocks, &s.events[block.index], block) {
                    Ok(bar) => s.bars.push(bar),
                    Err(e) => {
                        built = Err(e);
                        break;
                    }
                }
            }
        }
    }
    pool.drain(world);
    built
}

fn build_block(
    world: &mut World,
    (control, pool, at): (Entity, &mut Pool, usize),
    day: Entity,
    e: &CalendarItem,
    block: Block,
) -> Result<Bar, UiError> {
    let height = points(block.bottom - block.top);
    let layout = Layout {
        height: Size::Px(height),
        ..fill(Layout::row())
    };
    let row = tracks(world, control, day, block.of, layout);
    world.insert(
        row,
        Absolute {
            top: Some(points(block.top)),
            bottom: None,
            ..Absolute::fill(0.0)
        },
    );
    skip(world, control, row, block.column);
    // The slot takes its share of the day exactly; the block sits inside it.
    let slot = part(
        world,
        control,
        row,
        Layout {
            height: Size::Px(height),
            ..fill(Layout::row())
        },
    );
    world.insert(slot, GridSpan(block.span));
    world.insert(slot, PointerPassThrough);
    world.insert(
        slot,
        rndr_core::Padding {
            top: 1.0,
            left: Space::X2.points(),
            right: Space::X2.points(),
            bottom: 1.0,
        },
    );
    let pick = CalendarPick::Event(e.id);
    let root = pool.take(world, control, slot, fill(Layout::column()), (pick, at));
    let tall = height >= TALL;
    world.insert(
        root,
        rndr_core::Padding {
            top: if tall { Space::X4.points() } else { 0.0 },
            left: if block.of > 2 {
                Space::X4.points()
            } else {
                Space::X8.points()
            },
            right: Space::X2.points(),
            bottom: 0.0,
        },
    );
    if !tall {
        world.insert(
            root,
            Align {
                items: Items::Start,
                justify: Justify::Center,
            },
        );
    }
    // Cut square where it carries on into another day.
    let corner = |here: bool| if here { Space::X4.points() } else { 0.0 };
    let (t, b) = (corner(block.begins), corner(block.ends));
    world.insert(root, Corners([t, t, b, b]));
    button(world, root, "rndr-ui:hour-event", pick_bar);
    world.insert(root, Focusable);
    name(world, root, &spoken(e));
    world.insert(root, PickOf { control, pick });
    world.insert(
        root,
        Edges {
            begins: block.begins,
            ends: block.ends,
        },
    );
    let line = |world: &mut World, value: &str| {
        let label = words(world, control, root, value, Typography::Caption)?;
        world.get_mut::<Layout>(label).unwrap().width = Size::Fill;
        world.get_mut::<Label>(label).unwrap().overflow = TextOverflow::Ellipsis;
        Ok(label)
    };
    let label = line(world, titled(&e.title))?;
    if tall {
        let time = line(world, &e.time)?;
        ink(world, time, Token::Secondary, Typography::Caption);
    }
    Ok(Bar {
        root,
        label,
        pick,
        place: at,
        filled: true,
    })
}

/// Draw the range being dragged over the events.
fn build_ghost(world: &mut World, root: Entity, s: &HourState) -> Result<(), UiError> {
    for c in &s.columns {
        clear(world, c.ghost);
    }
    let Some((drag, to)) = s.drag.as_ref().zip(s.ghost) else {
        return Ok(());
    };
    let ([first, last], minutes) = dates(s.props.first, to);
    let clock = |m: u16| format!("{:02}:{:02}", m / 60 % 24, m % 60);
    let event = s.events.iter().find(|e| Some(e.id) == drag.event);
    let item = CalendarItem {
        id: drag.event.unwrap_or_default(),
        title: event.map_or("New event", |e| &e.title).into(),
        time: format!("{} – {}", clock(minutes[0]), clock(minutes[1])),
        first,
        last,
        minutes: Some(minutes),
        fixed: true,
    };
    let accent = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let accent = accent.color(Token::Accent);
    for (i, c) in s.columns[..s.props.days].iter().enumerate() {
        for block in place(
            s.props.first.add_days(i as i32),
            std::slice::from_ref(&item),
        ) {
            let at = (root, &mut Pool::default(), i);
            let bar = build_block(world, at, c.ghost, &item, block)?;
            world.remove::<Button>(bar.root);
            world.remove::<Focusable>(bar.root);
            wash(world, bar.root, accent.with_alpha(0.5));
            let border = Border {
                color: accent,
                width: 1.0,
            };
            world.insert(bar.root, border);
            ink(world, bar.label, Token::Text, Typography::Caption);
        }
    }
    Ok(())
}

/// Open near the current time, or else the first event or the morning.
fn aim(world: &mut World, s: &HourState) -> bool {
    let room = world.get::<Rect>(s.port).map_or(0.0, |r| r.h);
    let today = s.props.now.filter(|(day, _)| column(s, *day).is_some());
    let first = (0..s.props.days)
        .filter_map(|i| {
            Some(
                place(s.props.first.add_days(i as i32), &s.events)
                    .first()?
                    .top,
            )
        })
        .min();
    let Some(scroll) = world.get_mut::<Scroll>(s.port) else {
        return false;
    };
    if room <= 0.0 || scroll.content[1] <= 0.0 {
        return false;
    }
    let top = match today {
        Some((_, minute)) => points(minute) - room * 0.3,
        None => points(first.unwrap_or(8 * 60)) - HOUR * 0.5,
    };
    scroll.offset[1] = -top.clamp(0.0, (scroll.content[1] - room).max(0.0));
    true
}

pub(super) fn roots(world: &World) -> Vec<Entity> {
    world.entities_with::<HourState>()
}

pub(super) fn sync(world: &mut World, paint: &Paint, roots: Vec<Entity>) {
    for root in roots {
        let Some(s) = world.get::<HourState>(root) else {
            continue;
        };
        let (sheet, port) = (s.sheet, s.port);
        let Ok(mut s) = (HourHandle { root, sheet, port }).state(world) else {
            continue;
        };
        if s.stale || !s.aimed {
            if s.stale {
                let _ = rebuild(world, root, &mut s);
                s.stale = false;
            }
            s.aimed = s.aimed || aim(world, &s);
            world.insert(root, s.clone());
        }
        if let Some(left) = s.drag.as_mut().and_then(|d| d.settle.as_mut()) {
            *left = left.saturating_sub(1);
            if *left == 0 {
                s.drag = None;
            }
            world.insert(root, s.clone());
            frame_wake(world).wake();
        }
        let live = s.drag.as_ref().filter(|d| d.live);
        let (to, lifted) = (live.map(|d| d.to), live.and_then(|d| d.event));
        if s.ghost != to {
            s.ghost = to;
            let _ = build_ghost(world, root, &s);
            world.insert(root, s.clone());
        }
        let line = paint.theme.color(Token::SubtleStroke);
        for e in &s.lines {
            wash(world, *e, line);
        }
        let sides = |widths| BorderSides {
            color: line,
            widths,
            dash: None,
        };
        world.insert(s.all_day, sides([0.0, 0.0, 1.0, 0.0]));
        let today = s.props.now.map(|n| n.0);
        let stop = [s.props.selected, today]
            .into_iter()
            .flatten()
            .find(|d| column(&s, *d).is_some())
            .unwrap_or(s.props.first);
        for (i, c) in s.columns[..s.props.days].iter().enumerate() {
            let date = s.props.first.add_days(i as i32);
            let is = (today == Some(date), s.props.selected == Some(date));
            let (on, pressed, hovered) = paint.state(world, c.head);
            let token = if on { Token::Text } else { Token::Disabled };
            let idle = paint.touch(pressed, hovered);
            paint.badge(world, (c.badge, c.number), is, idle, token);
            paint.ring(world, c.badge, paint.focus == Some(c.head));
            world.insert(c.head, TabStop(date == stop));
            world.insert(c.head, SelectedState(is.1));
            let tint = if is.0 && s.props.days > 1 {
                paint.accent.with_alpha(0.06)
            } else {
                Color::TRANSPARENT
            };
            wash(world, c.body, tint);
            world.insert(c.body, sides([0.0, 0.0, 0.0, 1.0]));
            set_hidden(world, c.now, !is.0);
            if let Some((_, minute)) = s.props.now.filter(|_| is.0) {
                let top = points(minute.min(DAY)) - NOW_DOT * 0.5;
                world.insert(
                    c.now,
                    Absolute {
                        top: Some(top),
                        bottom: None,
                        ..Absolute::fill(0.0)
                    },
                );
            }
        }
        for b in &s.bars {
            paint.bar(world, b);
            if lifted.is_some_and(|id| b.pick == CalendarPick::Event(id)) {
                wash(world, b.root, paint.accent.with_alpha(0.1));
            }
        }
    }
}
