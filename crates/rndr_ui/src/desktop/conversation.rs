//! Conversation: messages between people as bubbles that fit their text.
//!
//! The host mounts the messages, oldest first. Messages sent close together
//! by one person form a run with one time under it, and each new day gets a
//! heading. The thread stays at the newest message until the reader scrolls
//! up, and then offers a way back. It paints no plane of its own, so it rests
//! on whatever surface holds it.
use super::*;
use crate::UiColor;

/// Messages between people.
pub struct Conversation;

/// What a [`Conversation`] shows around its messages.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationProps {
    /// Nonblank accessible name.
    pub label: String,
    /// Widest the column of messages gets. It centers in a wider parent.
    pub max_width: f32,
    /// Show who is talking above each run from someone else. Two people
    /// don't need it.
    pub names: bool,
}
impl ConversationProps {
    /// A thread between two people.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            max_width: 760.0,
            names: false,
        }
    }
}

/// One message in a [`Conversation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMessage {
    /// Host's identity, unique in the thread.
    pub id: u64,
    /// Written by the reader. Own messages sit on the trailing side.
    pub own: bool,
    /// Who wrote it.
    pub sender: String,
    /// What it says. May be empty when the host fills its
    /// [`ConversationHandle::extras`].
    pub text: String,
    /// When it was sent, in seconds from any fixed point.
    pub at: i64,
    /// Its day as it should read ("Today"). A change starts a new heading.
    pub day: String,
    /// Its time as it should read.
    pub time: String,
}

/// Retained conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationHandle {
    /// Stable root.
    pub root: Entity,
    /// The scrolling thread.
    pub thread: Entity,
}

#[derive(Clone)]
struct Row {
    message: ConversationMessage,
    place: Place,
    root: Entity,
    day: Entity,
    sender: Entity,
    line: Entity,
    bubble: Entity,
    text: Entity,
    extras: Entity,
    time: Entity,
    /// Width of the text on one line.
    natural: f32,
}
/// Where a message falls among its neighbors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Place {
    day: bool,
    first: bool,
    last: bool,
}
#[derive(Clone, PartialEq)]
struct Look {
    width: f32,
    own: Color,
    other: Color,
    style: TextStyle,
}
#[derive(Clone)]
struct ConversationState {
    props: ConversationProps,
    thread: Entity,
    lane: Entity,
    latest: Entity,
    icon: Entity,
    rows: Vec<Row>,
    /// What the rows were last sized and filled for.
    look: Option<Look>,
    following: bool,
    /// Scroll position after the last layout, unless it was just set.
    rest: Option<f32>,
}
impl Component for ConversationState {}
#[derive(Clone, Copy)]
struct MessageOf {
    control: Entity,
    id: u64,
}
impl Component for MessageOf {}
#[derive(Clone, Copy)]
struct LatestOf(Entity);
impl Component for LatestOf {}

/// A longer silence starts a new run.
const RUN: i64 = 5 * 60;
/// Bubbles take at most this share of the column, so sides stay readable.
const SHARE: f32 = 0.76;
const INSET: f32 = 12.0;
const CORNER: f32 = 18.0;
/// Corner between two bubbles of one run.
const JOINED: f32 = 6.0;
const LATEST: f32 = 32.0;

fn places(messages: &[ConversationMessage]) -> Vec<Place> {
    let joined = |a: &ConversationMessage, b: &ConversationMessage| {
        a.own == b.own && a.sender == b.sender && a.day == b.day && b.at.saturating_sub(a.at) <= RUN
    };
    (0..messages.len())
        .map(|i| {
            let (m, before) = (&messages[i], i.checked_sub(1).map(|i| &messages[i]));
            let after = messages.get(i + 1);
            Place {
                day: before.is_none_or(|b| b.day != m.day) && !m.day.trim().is_empty(),
                first: before.is_none_or(|b| !joined(b, m)),
                last: after.is_none_or(|a| !joined(m, a)),
            }
        })
        .collect()
}

impl Conversation {
    /// Mount or reconcile by key. A new message of the reader's own, or a
    /// thread that shares none of the messages it had, shows its end.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: ConversationProps,
        messages: &[ConversationMessage],
    ) -> Result<ConversationHandle, UiError> {
        let mut ids: Vec<u64> = messages.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        let sized = props.max_width.is_finite() && props.max_width > 0.0;
        if ids.len() != messages.len() || props.label.trim().is_empty() || !sized {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Conversation)? {
            Some(root) => root,
            None => build(world, parent, id, &props),
        };
        let thread = world
            .get::<ConversationState>(root)
            .ok_or(UiError::Stale)?
            .thread;
        let handle = ConversationHandle { root, thread };
        let mut s = handle.state(world)?;
        name(world, thread, &props.label);
        if s.props != props {
            s.props = props;
            s.look = None;
        }
        reconcile(world, root, &mut s, messages)?;
        world.insert(root, s);
        Ok(handle)
    }
}

fn reconcile(
    world: &mut World,
    root: Entity,
    s: &mut ConversationState,
    messages: &[ConversationMessage],
) -> Result<(), UiError> {
    let mut old: std::collections::HashMap<u64, Row> =
        s.rows.drain(..).map(|r| (r.message.id, r)).collect();
    let kept = messages.iter().any(|m| old.contains_key(&m.id));
    // Headless steps have no running clock, and would stay faded out.
    let moving = kept && world.resource::<Time>().is_some_and(|t| !t.delta.is_zero());
    let mut changed = false;
    for (m, place) in messages.iter().zip(places(messages)) {
        let row = match old.remove(&m.id) {
            Some(row) if row.message == *m && row.place == place => row,
            Some(mut row) => {
                changed = true;
                (row.message, row.place) = (m.clone(), place);
                write(world, s.props.names, &row);
                row
            }
            None => {
                changed = true;
                let row = build_row(world, root, s.lane, m, place)?;
                write(world, s.props.names, &row);
                s.following |= m.own || !kept;
                if moving {
                    motion::enter(
                        world,
                        row.line,
                        motion::Transition {
                            offset: [0.0, 10.0],
                            ..motion::Transition::fade()
                        },
                    );
                }
                row
            }
        };
        s.rows.push(row);
    }
    for row in old.into_values() {
        changed = true;
        remove(world, row.root);
    }
    if changed {
        if let Some(children) = world.get_mut::<Children>(s.lane) {
            children.list = s.rows.iter().map(|r| r.root).collect();
        }
        s.look = None;
    }
    Ok(())
}

/// Remove `entity` and everything in it.
fn remove(world: &mut World, entity: Entity) {
    let mut all = vec![entity];
    let mut i = 0;
    while i < all.len() {
        all.extend(children_of(world, all[i]));
        i += 1;
    }
    forget_interaction_targets(world, &all);
    despawn(world, entity);
}

impl ConversationHandle {
    fn state(self, world: &World) -> Result<ConversationState, UiError> {
        let s = world
            .get::<ConversationState>(self.root)
            .ok_or(UiError::Stale)?;
        let valid = s.thread == self.thread
            && world.has::<Scroll>(s.thread)
            && slot(world, self.root, s.thread, self.root)
            && slot(world, self.root, s.lane, s.thread)
            && s.rows.iter().all(|r| world.is_alive(r.root));
        valid.then(|| s.clone()).ok_or(UiError::Stale)
    }
    /// A column under a message's text for the host's own content, such as an
    /// attachment. The bubble takes its full width while this has children.
    pub fn extras(self, world: &World, message: u64) -> Result<Option<Entity>, UiError> {
        let s = self.state(world)?;
        let row = s.rows.iter().find(|r| r.message.id == message);
        Ok(row.map(|r| r.extras))
    }
    /// The bubble of a message.
    pub fn bubble(self, world: &World, message: u64) -> Result<Option<Entity>, UiError> {
        let s = self.state(world)?;
        let row = s.rows.iter().find(|r| r.message.id == message);
        Ok(row.map(|r| r.bubble))
    }
    /// Go back to the newest message and stay there.
    pub fn show_latest(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        latest(world, self.root);
        Ok(())
    }
    /// The message whose bubble holds `entity`, for one context menu on the
    /// whole thread.
    pub fn message_at(self, world: &World, entity: Entity) -> Option<u64> {
        let mut at = Some(entity);
        while let Some(e) = at.filter(|e| *e != self.root) {
            if let Some(m) = world.get::<MessageOf>(e) {
                return (m.control == self.root).then_some(m.id);
            }
            at = world.get::<Parent>(e).map(|p| p.entity);
        }
        None
    }
    /// Remove the conversation.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        destroy(world, self.root);
        Ok(())
    }
}

fn part(world: &mut World, root: Entity, parent: Entity, layout: Layout) -> Entity {
    let e = world.spawn((layout,));
    own(world, root, e, parent);
    e
}
fn wide(layout: Layout) -> Layout {
    Layout {
        width: Size::Fill,
        ..layout
    }
}

fn build(world: &mut World, parent: Entity, id: UiId, props: &ConversationProps) -> Entity {
    let tall = Layout {
        height: Size::Fill,
        ..wide(Layout::column())
    };
    let root = root(world, parent, id, Family::Conversation, tall);
    let thread = part(world, root, root, tall);
    world.insert(thread, Scroll::default());
    world.insert(thread, AccessMark(AccessRole::List));
    world.insert(
        thread,
        Align {
            items: Items::Center,
            ..Align::default()
        },
    );
    // A short thread rests beside the message box, not under the header.
    let lane = part(world, root, thread, wide(Layout::column()));
    world.insert(
        lane,
        Align {
            justify: Justify::End,
            ..Align::default()
        },
    );
    world.insert(lane, rndr_core::Padding::all(Space::X12.points()));
    let dock = part(world, root, root, wide(Layout::row()));
    world.insert(
        dock,
        Absolute {
            top: None,
            bottom: Some(Space::X12.points()),
            ..Absolute::fill(0.0)
        },
    );
    world.insert(dock, Align::center());
    world.insert(dock, PointerPassThrough);
    let latest = part(world, root, dock, box_size(LATEST, LATEST));
    world.insert(latest, Align::center());
    world.insert(latest, Radius(LATEST * 0.5));
    world.insert(latest, Hidden);
    world.insert(latest, LatestOf(root));
    world.insert(latest, Focusable);
    button(world, latest, "rndr-ui:conversation-latest", pick_latest);
    name(world, latest, "Show newest messages");
    let icon = world.spawn((
        Layout::column(),
        Label::new(Icon::ArrowDown.scalar().to_string()),
        LabelBox::CONTENT,
        IgnorePointer,
    ));
    own(world, root, icon, latest);
    world.insert(
        root,
        ConversationState {
            props: props.clone(),
            thread,
            lane,
            latest,
            icon,
            rows: Vec::new(),
            look: None,
            following: true,
            rest: None,
        },
    );
    root
}

fn caption(
    world: &mut World,
    root: Entity,
    parent: Entity,
    inset_y: f32,
) -> Result<Entity, UiError> {
    let e = crate::text(world, parent, "", Typography::Caption)?;
    world.insert(e, Owned(root));
    world.get_mut::<Layout>(e).unwrap().width = Size::Hug;
    world.insert(
        e,
        LabelBox {
            inset_x: Space::X4.points(),
            inset_y,
            min_height: 0.0,
        },
    );
    Ok(e)
}

fn build_row(
    world: &mut World,
    control: Entity,
    lane: Entity,
    m: &ConversationMessage,
    place: Place,
) -> Result<Row, UiError> {
    let root = part(world, control, lane, wide(Layout::column()));
    world.insert(root, AccessMark(AccessRole::ListItem));
    let day = caption(world, control, root, Space::X12.points())?;
    world.insert(day, AlignSelf(Items::Center));
    world.insert(day, AccessMark(AccessRole::Heading));
    let sender = caption(world, control, root, Space::X4.points())?;
    let line = part(world, control, root, wide(Layout::row()));
    let bubble = part(
        world,
        control,
        line,
        Layout {
            gap: Space::X8.points(),
            ..Layout::column()
        },
    );
    world.insert(
        bubble,
        rndr_core::Padding {
            top: Space::X8.points(),
            right: INSET,
            bottom: Space::X8.points(),
            left: INSET,
        },
    );
    world.insert(bubble, MessageOf { control, id: m.id });
    let text = crate::text(world, bubble, "", Typography::Reading)?;
    world.insert(text, Owned(control));
    world.insert(text, Selectable::default());
    let extras = part(
        world,
        control,
        bubble,
        Layout {
            gap: Space::X4.points(),
            ..wide(Layout::column())
        },
    );
    let time = caption(world, control, root, Space::X4.points())?;
    Ok(Row {
        message: m.clone(),
        place,
        root,
        day,
        sender,
        line,
        bubble,
        text,
        extras,
        time,
        natural: 0.0,
    })
}

fn set_text(world: &mut World, label: Entity, text: &str) {
    if let Some(l) = world.get_mut::<Label>(label) {
        if l.text != text {
            l.text = text.into();
        }
    }
}

/// Put a row's words, gaps, sides and corners in place.
fn write(world: &mut World, names: bool, row: &Row) {
    let (m, place) = (&row.message, row.place);
    let side = if m.own { Justify::End } else { Justify::Start };
    let edge = if m.own { Items::End } else { Items::Start };
    set_text(world, row.day, &m.day);
    set_text(world, row.sender, &m.sender);
    set_text(world, row.text, &m.text);
    set_text(world, row.time, &m.time);
    set_hidden(world, row.day, !place.day);
    set_hidden(world, row.sender, !(names && place.first && !m.own));
    set_hidden(world, row.text, m.text.is_empty());
    set_hidden(world, row.time, !place.last || m.time.is_empty());
    name(world, row.root, &format!("{}, {}", m.sender, m.time));
    world.insert(
        row.line,
        Align {
            justify: side,
            ..Align::default()
        },
    );
    for label in [row.sender, row.time] {
        world.insert(label, AlignSelf(edge));
    }
    world.insert(
        row.root,
        rndr_core::Padding {
            top: if place.first {
                Space::X4.points()
            } else {
                Space::X2.points()
            },
            ..rndr_core::Padding::all(0.0)
        },
    );
    let corner = |outer: bool| if outer { CORNER } else { JOINED };
    let (top, bottom) = (corner(place.first), corner(place.last));
    world.insert(
        row.bubble,
        Corners(if m.own {
            [CORNER, top, bottom, CORNER]
        } else {
            [top, CORNER, CORNER, bottom]
        }),
    );
}

fn pick_latest(world: &mut World, button: Entity) {
    if let Some(root) = world.get::<LatestOf>(button).map(|l| l.0) {
        latest(world, root);
    }
}
fn latest(world: &mut World, root: Entity) {
    if let Some(s) = world.get_mut::<ConversationState>(root) {
        (s.following, s.rest) = (true, None);
    }
}

/// How far the thread can scroll, as the offset at its end.
fn end(world: &World, thread: Entity) -> Option<f32> {
    let height = world.get::<Rect>(thread)?.h;
    Some((height - world.get::<Scroll>(thread)?.content[1]).min(0.0))
}

/// Per frame: stay at the newest message, fit bubbles to the column, and
/// follow the theme.
pub(crate) fn sync(world: &mut World) {
    let roots = world.entities_with::<ConversationState>();
    if roots.is_empty() {
        return;
    }
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    let visible = crate::style::focus_visible(world);
    for root in roots {
        let thread = world.get::<ConversationState>(root).unwrap().thread;
        let Ok(mut s) = (ConversationHandle { root, thread }).state(world) else {
            continue;
        };
        let offset = world.get::<Scroll>(thread).unwrap().offset[1];
        let port = world.get::<Rect>(thread).copied().unwrap_or_default();
        // Only the reader's own scrolling changes whether the thread follows.
        if let (Some(end), true) = (
            end(world, thread),
            s.rest.is_some_and(|r| (r - offset).abs() > 0.5),
        ) {
            s.following = offset <= end + 1.5;
        }
        s.rest = Some(offset);
        let refit = fit(world, &mut s, &theme, port);
        let ended = end(world, thread).is_some_and(|end| offset <= end + 0.5);
        if s.following && (refit || !ended) {
            // Layout brings this back to the end of what it measures.
            world.get_mut::<Scroll>(thread).unwrap().offset[1] = f32::MIN;
            s.rest = None;
        }
        set_hidden(world, s.latest, s.following || s.rows.is_empty());
        style_latest(world, &s, &theme, focus == Some(s.latest) && visible);
        world.insert(root, s);
    }
}

/// Size and fill the bubbles. Says whether heights may have changed.
fn fit(world: &mut World, s: &mut ConversationState, theme: &UiTheme, port: Rect) -> bool {
    let width = if port.w > 0.0 {
        port.w.min(s.props.max_width)
    } else {
        s.props.max_width
    };
    let lane = world.get_mut::<Layout>(s.lane).unwrap();
    (lane.width, lane.min_height) = (Size::Px(width), port.h);
    let look = Look {
        width,
        own: theme.color(Token::Accent).with_alpha(0.24),
        other: theme.color(Token::Text).with_alpha(0.08),
        style: theme.typography(Typography::Reading),
    };
    let engine = text_engine(world);
    let fresh = s.look.as_ref() != Some(&look);
    let most = (width - 2.0 * Space::X12.points()).max(0.0) * SHARE;
    for row in &mut s.rows {
        if fresh {
            row.natural = engine
                .measure(&row.message.text, &look.style, &[], f32::INFINITY)
                .width;
            let fill = if row.message.own {
                look.own
            } else {
                look.other
            };
            world.insert(
                row.bubble,
                UiRecipe(UiStyle {
                    background: Some(UiColor::Explicit(fill)), // design-lint: A theme ink at a fixed coverage.
                    ..UiStyle::default()
                }),
            );
        }
        let full = !children_of(world, row.extras).is_empty();
        set_hidden(world, row.extras, !full);
        let wanted = if full {
            most
        } else {
            (row.natural.ceil() + 1.0 + 2.0 * INSET).clamp(CORNER * 2.0, most.max(CORNER * 2.0))
        };
        let layout = world.get_mut::<Layout>(row.bubble).unwrap();
        if layout.width != Size::Px(wanted) {
            layout.width = Size::Px(wanted);
        }
    }
    s.look = Some(look);
    fresh
}

fn style_latest(world: &mut World, s: &ConversationState, theme: &UiTheme, focused: bool) {
    recipe(world, s.latest, Token::Overlay, None);
    let edge = if focused {
        crate::style::keyboard_focus_ring(theme)
    } else {
        Border {
            color: theme.color(Token::SubtleStroke),
            width: 1.0,
        }
    };
    world.insert(s.latest, edge);
    world.insert(
        s.icon,
        UiRecipe(UiStyle {
            foreground: Some(Token::Text.into()),
            typography: Some(Typography::Label),
            ..UiStyle::default()
        }),
    );
}
