//! A sphere woven from light with a bright pearl inside. Drag to turn it,
//! scroll and the camera passes through the surface while the pearl stays in
//! view and the fibers part into named threads. Choose one to read its card,
//! and press Escape to go back the way you came.
//!
//! The control at the top right shows a network with no sphere through the
//! same view.
//!
//! ```text
//! cargo run -p space-orb
//! cargo run -p space-orb -- --stations
//! # A still, headlessly: outside, crossing, inside or focused.
//! cargo run -p space-orb -- --export inside.png --at inside [--stations] [--scale 2]
//! ```

mod fixtures;
#[cfg(test)]
mod tests;

use fixtures::{Fixture, FIXTURES};
use rndr_core::{
    events, request_focus, set_parent, Absolute, App, BackdropBlur, Border, Color, Entity, Hidden,
    IgnorePointer, Input, Label, LabelBox, Layout, LogicalKey, LogicalSize, ManualClock, Opacity,
    Padding, Radius, Rect, Schedule, Shadow, Shadows, Size, TextEngine, TextOverflow, TextStyle,
    Titlebar, Viewport, WindowConfig, WindowDrag, World,
};
use rndr_render::{encode_png, Exporter, RgbaImage};
use rndr_space::{gpu::SpaceRenderer, Id, Level, Picture, Space, SpacePlugin, SpaceView, Tag};
use rndr_ui::selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue};
use rndr_ui::{apply_theme_bridge, Appearance, SegmentedControl, UiId, UiPlugin, UiTheme};
use std::sync::Arc;
use std::time::Duration;

const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 780.0;
const BAND: f32 = 64.0;
const CARD: [f32; 2] = [488.0, 132.0];

const BRIGHT: Color = Color::rgb(0.98, 0.98, 1.0);
const SOFT: Color = Color::rgb(0.75, 0.80, 0.95);

/// A label: a title over a subtitle, beside its point.
struct Caption {
    id: &'static str,
    root: Entity,
}

struct Demo {
    fixture: usize,
    space: Space,
    picker: Entity,
    place: Entity,
    hint: Entity,
    captions: Vec<Caption>,
    card: Card,
}

#[derive(Clone, Copy)]
struct Card {
    root: Entity,
    title: Entity,
    subtitle: Entity,
    detail: Entity,
}

fn text(
    world: &mut World,
    parent: Entity,
    value: &str,
    size: f32,
    weight: u16,
    color: Color,
) -> Entity {
    let label = Label {
        color: Some(color),
        ..Label::new(value)
    };
    let style = TextStyle {
        family: "Inter".into(),
        size,
        weight,
        ..TextStyle::default()
    };
    let hug = Layout {
        width: Size::Hug,
        height: Size::Hug,
        ..Layout::column()
    };
    let entity = world.spawn((hug, label, style, LabelBox::CONTENT));
    set_parent(world, entity, parent);
    entity
}

fn say(world: &mut World, entity: Entity, value: &str) {
    if let Some(label) = world.get_mut::<Label>(entity) {
        if label.text != value {
            label.text = value.into();
        }
    }
}

/// Shows `entity` at `opacity`, taking it out of layout and reach at zero.
fn fade(world: &mut World, entity: Entity, opacity: f32) {
    if opacity < 0.01 {
        world.insert(entity, Hidden);
    } else {
        world.remove::<Hidden>(entity);
        world.insert(entity, Opacity(opacity));
    }
}

fn pinned(
    left: Option<f32>,
    top: Option<f32>,
    right: Option<f32>,
    bottom: Option<f32>,
) -> Absolute {
    Absolute {
        left,
        top,
        right,
        bottom,
    }
}

fn setup(world: &mut World, fixture: usize) {
    let fill = Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    };
    let stage = world.spawn((fill,));

    let (scene, route) = (FIXTURES[fixture].make)().expect("the sample scenes are valid");
    let space = SpaceView::spawn(world, FIXTURES[fixture].name, scene, route);
    set_parent(world, space.view, stage);
    world.insert(space.view, Absolute::fill(0.0));

    let band = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(BAND),
            ..Layout::row()
        },
        pinned(Some(0.0), Some(0.0), Some(0.0), None),
        WindowDrag,
    ));
    set_parent(world, band, stage);
    let place = text(world, stage, "", 15.0, 620, BRIGHT);
    // Clear of the traffic lights.
    world.insert(place, pinned(Some(92.0), Some(23.0), None, None));
    world.insert(place, IgnorePointer);
    let hint = text(world, stage, "", 13.5, 420, SOFT);
    world.insert(hint, IgnorePointer);

    let hug = Layout {
        width: Size::Hug,
        height: Size::Hug,
        ..Layout::column()
    };
    let picker = world.spawn((hug, pinned(None, Some(6.0), Some(16.0), None)));
    set_parent(world, picker, stage);

    // Beside the view rather than inside it, so a press on the card is the
    // card's and doesn't reach the threads behind it.
    let root = world.spawn((
        Layout {
            width: Size::Px(CARD[0]),
            height: Size::Px(CARD[1]),
            gap: 5.0,
            ..Layout::column()
        },
        Padding::symmetric(20.0, 22.0),
        Radius(18.0),
        Color::rgba(0.055, 0.063, 0.135, 0.72),
        BackdropBlur(18.0),
    ));
    let edge = Border {
        color: Color::rgba(0.62, 0.68, 1.0, 0.16),
        width: 1.0,
    };
    world.insert(root, edge);
    let shadow = Shadow::drop(12.0, 36.0, Color::rgba(0.0, 0.0, 0.0, 0.45));
    world.insert(root, Shadows(vec![shadow]));
    set_parent(world, root, stage);
    let title = text(world, root, "", 19.0, 620, BRIGHT);
    let subtitle = text(world, root, "", 13.5, 420, SOFT);
    let gap = world.spawn((Layout {
        height: Size::Px(2.0),
        ..Layout::column()
    },));
    set_parent(world, gap, root);
    let detail = text(world, root, "", 14.5, 420, BRIGHT);
    if let Some(label) = world.get_mut::<Label>(detail) {
        label.overflow = TextOverflow::Wrap;
    }
    if let Some(layout) = world.get_mut::<Layout>(detail) {
        layout.width = Size::Fill;
    }
    let card = Card {
        root,
        title,
        subtitle,
        detail,
    };

    world.insert_resource(Demo {
        fixture,
        space,
        picker,
        place,
        hint,
        captions: Vec::new(),
        card,
    });
    caption(world);
    pick(world);
    request_focus(world, space.surface);
}

/// Rebuilds the labels for the current fixture.
fn caption(world: &mut World) {
    let demo = world.resource_mut::<Demo>().expect("set up first");
    let (surface, fixture) = (demo.space.surface, demo.fixture);
    for old in std::mem::take(&mut demo.captions) {
        rndr_core::despawn(world, old.root);
    }
    let captions = FIXTURES[fixture]
        .topics
        .iter()
        .enumerate()
        .map(|(n, topic)| {
            let root = world.spawn((
                Layout {
                    width: Size::Hug,
                    height: Size::Hug,
                    gap: 3.0,
                    ..Layout::column()
                },
                pinned(Some(0.0), Some(0.0), None, None),
                // Laid out, so it can be measured, but not yet shown.
                Opacity(0.0),
            ));
            set_parent(world, root, surface);
            // The first topic leads.
            let lead = if n == 0 { 4.0 } else { 0.0 };
            text(world, root, topic.title, 18.0 + lead, 620, BRIGHT);
            text(world, root, topic.subtitle, 13.5 + lead / 4.0, 420, SOFT);
            Caption { id: topic.id, root }
        })
        .collect();
    if let Some(demo) = world.resource_mut::<Demo>() {
        demo.captions = captions;
    }
}

/// Mounts the fixture picker with the current choice.
fn pick(world: &mut World) {
    let demo = world.resource::<Demo>().expect("set up first");
    let (parent, chosen) = (demo.picker, demo.fixture as u64);
    let options: Vec<SelectOption> = FIXTURES
        .iter()
        .enumerate()
        .map(|(n, f)| SelectOption::new(n as u64, f.name))
        .collect();
    SegmentedControl::mount(
        world,
        parent,
        UiId(1),
        SelectionProps::new("Sample"),
        &options,
        Some(OptionId(chosen)),
    )
    .expect("the sample names are valid");
}

fn switch(world: &mut World, to: usize) {
    let Some(demo) = world.resource_mut::<Demo>() else {
        return;
    };
    if demo.fixture == to || to >= FIXTURES.len() {
        return;
    }
    demo.fixture = to;
    let space = demo.space;
    let (scene, route) = (FIXTURES[to].make)().expect("the sample scenes are valid");
    if let Some(view) = world.get_mut::<SpaceView>(space.view) {
        view.show(scene, route);
    }
    caption(world);
    pick(world);
    request_focus(world, space.surface);
}

/// The host's own input: the picker, and number keys for topics.
fn act(world: &mut World) {
    let picked = events::<SelectionChange>(world)
        .iter()
        .find_map(|change| match &change.value {
            SelectionValue::Selected(ids) => ids.first().map(|id| id.0 as usize),
            _ => None,
        });
    if let Some(to) = picked {
        switch(world, to);
    }
    let digit = world.resource::<Input>().and_then(|input| {
        input
            .keys
            .iter()
            .filter(|k| !k.released && !k.repeat && !k.modifiers.command() && !k.modifiers.alt)
            .find_map(|k| match k.logical {
                LogicalKey::Character(c) => c.to_digit(10),
                _ => None,
            })
    });
    let Some(demo) = world.resource::<Demo>() else {
        return;
    };
    let topics = FIXTURES[demo.fixture].topics;
    let view = demo.space.view;
    let topic = digit.and_then(|n| topics.get((n as usize).checked_sub(1)?));
    if let (Some(topic), Some(view)) = (topic, world.get_mut::<SpaceView>(view)) {
        view.choose(topic.id);
    }
}

/// Words, labels and the card, from where the view is this frame.
fn dress(world: &mut World) {
    let Some(demo) = world.resource::<Demo>() else {
        return;
    };
    let (space, card, place, hint) = (demo.space, demo.card, demo.place, demo.hint);
    let fixture: &Fixture = &FIXTURES[demo.fixture];
    let captions: Vec<(&'static str, Entity)> =
        demo.captions.iter().map(|c| (c.id, c.root)).collect();
    let picker = demo.picker;
    let keep_clear: Vec<Rect> = [picker, place]
        .into_iter()
        .filter_map(|e| world.get::<Rect>(e).copied())
        .collect();
    let tags: Vec<Tag> = captions
        .iter()
        .zip(fixture.topics)
        .map(|((id, root), topic)| {
            let size = world.get::<Rect>(*root).map_or([0.0; 2], |r| [r.w, r.h]);
            Tag::new(*id, size).toward(topic.side)
        })
        .collect();

    let Some(view) = world.get_mut::<SpaceView>(space.view) else {
        return;
    };
    let level = view.travel.level();
    let paused = view.travel.paused();
    let focus = view.travel.focus().map(|(id, amount)| (id.clone(), amount));
    let away = 1.0 - focus.as_ref().map_or(0.0, |(_, amount)| *amount);
    // Laid out before the first frame: nothing to say yet.
    let placed = view.place_labels(&tags, &keep_clear);
    let shown = |id: &str| -> f32 {
        view.frame()
            .and_then(|f| f.point(id))
            .map_or(0.0, |p| p.visibility)
    };
    let visible: Vec<f32> = captions.iter().map(|(id, _)| shown(id)).collect();
    let open = view.travel.depth() >= view.travel.route().open_at * 0.94;
    let unsupported = view.picture() == Picture::Unsupported;
    let height = view.frame().map_or(HEIGHT, |f| f.size()[1]);
    let width = view.frame().map_or(WIDTH, |f| f.size()[0]);

    for (((_, root), rect), visible) in captions.iter().zip(placed).zip(visible) {
        let opacity = match rect {
            Some(rect) if open => {
                world.insert(*root, pinned(Some(rect.x), Some(rect.y), None, None));
                ((visible - 0.55) / 0.4).clamp(0.0, 1.0) * ((away - 0.6) / 0.4).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        world.insert(*root, Opacity(opacity));
    }

    let named = |id: &Id| fixture.topics.iter().find(|t| *id == *t.id);
    let trail = match &level {
        Level::Outside => fixture.name.to_string(),
        Level::Inside => format!("{}   ›   {}", fixture.name, fixture.inside),
        Level::Focused(id) => format!(
            "{}   ›   {}   ›   {}",
            fixture.name,
            fixture.inside,
            named(id).map_or("", |t| t.title)
        ),
    };
    say(world, place, &trail);
    let help = match &level {
        _ if unsupported => "This device can't draw the view. Its points still work by keyboard.",
        Level::Outside if fixture.name == "Notebook" => "Scroll to go inside   ·   Drag to turn",
        Level::Outside => "Choose a point, or press its number   ·   Drag to turn",
        Level::Inside => "Choose a point, or press its number   ·   Esc to go back",
        Level::Focused(_) => "Esc to go back",
    };
    let help = format!(
        "{help}   ·   Space to {}",
        if paused { "resume" } else { "pause" }
    );
    say(world, hint, &help);
    let hint_width = world.get::<Rect>(hint).map_or(0.0, |r| r.w);
    world.insert(
        hint,
        pinned(
            Some(((width - hint_width) / 2.0).round()),
            Some(height - 40.0),
            None,
            None,
        ),
    );

    let (topic, amount) = focus
        .as_ref()
        .and_then(|(id, amount)| Some((named(id)?, *amount)))
        .map_or((None, 0.0), |(topic, amount)| (Some(topic), amount));
    if let Some(topic) = topic {
        say(world, card.title, topic.title);
        say(world, card.subtitle, topic.subtitle);
        say(world, card.detail, topic.detail);
    }
    let arrived = ((amount - 0.6) / 0.4).clamp(0.0, 1.0);
    let lift = (1.0 - arrived) * 14.0;
    world.insert(
        card.root,
        pinned(
            Some(((width - CARD[0]) / 2.0).round()),
            Some((height - 64.0 - CARD[1] + lift).round()),
            None,
            None,
        ),
    );
    fade(world, card.root, arrived);
}

fn app(fixture: usize) -> App {
    let mut app = App::new();
    let engine: Arc<dyn TextEngine> = Arc::new(rndr_render::ParleyText::bundled());
    app.world_mut().insert_resource(engine);
    install(&mut app, fixture);
    app
}

fn install(app: &mut App, fixture: usize) {
    app.add_plugin(UiPlugin);
    apply_theme_bridge(
        app.world_mut(),
        UiTheme {
            appearance: Appearance::Dark,
            ..UiTheme::default()
        },
    );
    app.world_mut()
        .insert_resource(Viewport::new(WIDTH, HEIGHT));
    app.add_plugin(SpacePlugin).add_plugin(SpaceRenderer);
    setup(app.world_mut(), fixture);
    app.add_system(Schedule::Update, act);
    app.add_system(Schedule::Layout, dress);
}

/// Where a still is taken.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Outside,
    Crossing,
    Inside,
    Focused,
}

/// Travels to `at` on a stepped clock and draws it, the same on every run.
fn still(
    exporter: &mut Exporter,
    fixture: usize,
    at: At,
    scale: f32,
) -> Result<(RgbaImage, App), Box<dyn std::error::Error>> {
    let mut app = app(fixture);
    let clock = ManualClock::handle();
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    let mut viewport = Viewport::new(WIDTH, HEIGHT);
    viewport.scale = scale;
    app.world_mut().insert_resource(viewport);
    for step in 0..150 {
        clock.advance(Duration::from_millis(16));
        if step == 2 {
            let space = app.world().resource::<Demo>().expect("set up").space;
            if let Some(view) = app.world_mut().get_mut::<SpaceView>(space.view) {
                match at {
                    At::Outside => {}
                    At::Crossing => view.travel.wheel(360.0 * 0.62),
                    At::Inside => view.travel.enter(),
                    At::Focused => {
                        view.choose(FIXTURES[fixture].topics[0].id);
                    }
                }
            }
        }
        rndr_paint::frame(&mut app);
    }
    let frame = rndr_paint::frame(&mut app);
    let size = [WIDTH * scale, HEIGHT * scale].map(|v| v.round() as u32);
    let image = exporter.render_frame(Some(app.world()), &frame, size[0], size[1], scale)?;
    Ok((image, app))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        let at = args.iter().position(|a| a == flag)?;
        args.get(at + 1).map(String::as_str)
    };
    let fixture = usize::from(args.iter().any(|a| a == "--stations"));
    if let Some(path) = value("--export") {
        let at = match value("--at") {
            None | Some("outside") => At::Outside,
            Some("crossing") => At::Crossing,
            Some("inside") => At::Inside,
            Some("focused") => At::Focused,
            Some(other) => return Err(format!("--at {other}: not a place").into()),
        };
        let scale = value("--scale").map_or(Ok(1.0), str::parse)?;
        let mut exporter = Exporter::new()?;
        let (image, _) = still(&mut exporter, fixture, at, scale)?;
        std::fs::write(path, encode_png(&image)?)?;
        println!(
            "wrote {path} ({}x{}, {})",
            image.width,
            image.height,
            exporter.adapter_name()
        );
        return Ok(());
    }
    let mut app = app(fixture);
    app.world_mut().insert_resource(WindowConfig {
        title: "Space".into(),
        size: LogicalSize {
            width: WIDTH,
            height: HEIGHT,
        },
        min_size: Some(LogicalSize {
            width: 720.0,
            height: 520.0,
        }),
        titlebar: Some(Titlebar::new(BAND)),
        ..WindowConfig::default()
    });
    rndr_render::run(app);
    Ok(())
}
