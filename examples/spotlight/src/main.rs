//! A launcher on [`rndr_ui::palette::CommandPalette`]: centered over the
//! window, lens tabs in the palette's header, two-line rows with badges and a
//! verb, a preview of the active command beside the list, and an Activity
//! lens that swaps the results for the host's own body.
//!
//! Tab and Shift+Tab move between lenses through the palette's key hook;
//! clicking a lens works too. Enter prints the command; Escape closes and
//! Ctrl+K (Cmd+K on macOS) opens it again.
//!
//! ```text
//! cargo run -p spotlight
//! cargo run -p spotlight -- --export spotlight.png             # results and preview
//! cargo run -p spotlight -- --export activity.png --activity   # the swapped body
//! ```

use rndr_core::{
    children_of, despawn, events, set_parent, Align, App, Entity, Icon, Items, Justify, KeyEvent,
    Layout, LogicalKey, LogicalSize, NamedKey, Schedule, Size, TextEngine, Viewport, WindowConfig,
    World,
};
use rndr_ui::collections::ItemId;
use rndr_ui::palette::{
    CommandPalette, PaletteActivated, PaletteBody, PaletteCommand, PaletteHandle, PalettePlacement,
    PaletteProps,
};
use rndr_ui::selection::{OptionId, SelectOption, SelectionChange, SelectionProps, SelectionValue};
use rndr_ui::style::OverlayChrome;
use rndr_ui::{
    apply_theme_bridge, separator, text, Appearance, Badge, BadgeTone, Card, Corner, Keybind,
    SegmentedControl, Space, Token, Typography, UiId, UiPlugin, UiStyle, UiTheme,
};
use std::sync::Arc;

const WIDTH: f32 = 1100.0;
const HEIGHT: f32 = 720.0;
const LENSES: [&str; 4] = ["Overview", "Recent", "Actions", "Activity"];
const ACTIVITY: usize = 3;
const LENS_KEY: UiId = UiId(1);

/// The launcher's own state; the palette owns only its widgets.
struct Spotlight {
    palette: PaletteHandle,
    lens: usize,
    /// The lens drawn last, so a change rebuilds the header and catalog once.
    shown_lens: Option<usize>,
    lens_bar: Option<Entity>,
    /// The command the preview shows.
    previewing: Option<ItemId>,
    /// The launcher has opened itself once.
    launched: bool,
}

struct Entry {
    id: u64,
    group: &'static str,
    title: &'static str,
    subtitle: &'static str,
    icon: Icon,
    verb: &'static str,
    badge: Option<(&'static str, BadgeTone)>,
    lenses: &'static [usize],
    preview: &'static str,
    /// What the command is, shown on the preview.
    kind: &'static str,
}

const CATALOG: &[Entry] = &[
    Entry { id: 1, group: "Suggested", title: "Resume launch checklist", subtitle: "Note · edited 12 minutes ago", icon: Icon::File, verb: "Open", badge: None, lenses: &[0, 1], preview: "Pricing page copy is final. Two open items: the status page link and the changelog entry for the palette work.", kind: "Note" },
    Entry { id: 2, group: "Suggested", title: "Research agent", subtitle: "Waiting on your answer since 10:42", icon: Icon::Sparkles, verb: "Reply", badge: Some(("Needs attention", BadgeTone::Warning)), lenses: &[0], preview: "Asked: should the comparison include self-hosted options, or only managed services?", kind: "Bot" },
    Entry { id: 3, group: "Continue", title: "Caching strategy thread", subtitle: "Conversation · 34 messages", icon: Icon::MessageCircle, verb: "Continue", badge: None, lenses: &[0, 1], preview: "Last reply: invalidate on write for the session store, keep a five-minute TTL for search results.", kind: "Conversation" },
    Entry { id: 4, group: "Continue", title: "Nightly sync", subtitle: "Script · last run 6 hours ago", icon: Icon::Play, verb: "Run", badge: Some(("Failed", BadgeTone::Danger)), lenses: &[0, 2], preview: "Exit 1 after 3m 12s: the remote refused the token. Re-authenticate the sync bot, then run again.", kind: "Script" },
    Entry { id: 5, group: "Bots", title: "Release notes writer", subtitle: "Bot · drafts from merged pull requests", icon: Icon::Sparkles, verb: "Open", badge: None, lenses: &[0, 1], preview: "Reads merged pull requests since the last tag and drafts grouped notes for review.", kind: "Bot" },
    Entry { id: 6, group: "Recent", title: "Ranking ideas", subtitle: "Note · yesterday", icon: Icon::File, verb: "Open", badge: None, lenses: &[1], preview: "Blend recency with use: a command used daily should beat one opened once last week.", kind: "Note" },
    Entry { id: 7, group: "Actions", title: "New conversation", subtitle: "Start a chat on this desktop", icon: Icon::Plus, verb: "Create", badge: None, lenses: &[2], preview: "Opens a new conversation in the focused desktop with the default agent.", kind: "Action" },
    Entry { id: 8, group: "Actions", title: "Toggle sidebar", subtitle: "Show or hide navigation", icon: Icon::PanelLeft, verb: "Toggle", badge: None, lenses: &[2], preview: "Shows or hides the navigation sidebar.", kind: "Action" },
];

/// Title, (status, detail) and tone of each work item.
const WORK: &[(&str, (&str, &str), BadgeTone)] = &[
    (
        "Nightly sync",
        ("Failed", "Script · 6 hours ago · exit 1 after 3m 12s"),
        BadgeTone::Danger,
    ),
    (
        "Research agent",
        ("Waiting", "Bot · asked a question at 10:42"),
        BadgeTone::Warning,
    ),
    (
        "Index vault notes",
        ("Running", "Job · 41% of 1,284 notes"),
        BadgeTone::Info,
    ),
    (
        "Release notes writer",
        ("Done", "Bot · drafted 14 notes 2 hours ago"),
        BadgeTone::Success,
    ),
];

fn catalog(lens: usize) -> Vec<PaletteCommand> {
    CATALOG
        .iter()
        .filter(|e| e.lenses.contains(&lens))
        .map(|e| {
            let mut c = PaletteCommand::new(e.id, e.title);
            c.group = Some(e.group.into());
            c.subtitle = e.subtitle.into();
            c.icon = Some(e.icon);
            c.verb = e.verb.into();
            if let Some((badge, tone)) = e.badge {
                c.badge = badge.into();
                c.badge_tone = tone;
            }
            c
        })
        .collect()
}

/// Tab and Shift+Tab move between lenses; everything else goes on.
fn keys(world: &mut World, _palette: Entity, key: &KeyEvent) -> bool {
    if key.released || key.logical != LogicalKey::Named(NamedKey::Tab) {
        return false;
    }
    if let Some(s) = world.resource_mut::<Spotlight>() {
        let n = LENSES.len();
        s.lens = if key.modifiers.shift {
            (s.lens + n - 1) % n
        } else {
            (s.lens + 1) % n
        };
    }
    true
}

fn clear(world: &mut World, parent: Entity) {
    for child in children_of(world, parent) {
        despawn(world, child);
    }
}

/// A plain column or row with token spacing.
fn stack(world: &mut World, parent: Entity, row: bool, gap: Space, pad: Space) -> Entity {
    let base = if row { Layout::row() } else { Layout::column() };
    let e = world.spawn((Layout {
        width: Size::Fill,
        gap: gap.points(),
        padding: pad.points(),
        ..base
    },));
    if row {
        world.insert(
            e,
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        );
    }
    set_parent(world, e, parent);
    e
}

/// A plane filled with a theme token.
fn plane(
    world: &mut World,
    parent: Entity,
    layout: Layout,
    token: Token,
    corner: Corner,
) -> Entity {
    let e = world.spawn((
        layout,
        UiStyle {
            background: Some(token.into()),
            corner: Some(corner),
            ..UiStyle::default()
        },
    ));
    set_parent(world, e, parent);
    e
}

/// Text that takes only its own width in a row.
fn hug(world: &mut World, parent: Entity, value: &str, role: Typography) {
    if let Ok(e) = text(world, parent, value, role) {
        if let Some(layout) = world.get_mut::<Layout>(e) {
            layout.width = Size::Hug;
        }
    }
}

/// A key chip and what it does, for the preview's footer.
fn hint(world: &mut World, parent: Entity, id: u64, keys: &[&str], what: &str) {
    let _ = Keybind::mount(world, parent, UiId(id), keys);
    hug(world, parent, what, Typography::Secondary);
}

/// Header, catalog and body for the current lens.
fn sync_lens(world: &mut World) {
    let Some((palette, lens, shown)) = world
        .resource::<Spotlight>()
        .map(|s| (s.palette, s.lens, s.shown_lens))
    else {
        return;
    };
    if shown == Some(lens) {
        return;
    }
    let options: Vec<SelectOption> = LENSES
        .iter()
        .enumerate()
        .map(|(i, l)| SelectOption::new(i as u64, *l))
        .collect();
    let bar = SegmentedControl::mount(
        world,
        palette.header,
        LENS_KEY,
        SelectionProps::new("Lens"),
        &options,
        Some(OptionId(lens as u64)),
    )
    .ok()
    .map(|h| h.root);
    if lens == ACTIVITY {
        clear(world, palette.body);
        let top = stack(world, palette.body, true, Space::X8, Space::X8);
        hug(world, top, "Running and recent work", Typography::Emphasis);
        hug(
            world,
            top,
            &format!("{} items", WORK.len()),
            Typography::Secondary,
        );
        for (title, status, tone) in WORK {
            let row = plane(
                world,
                palette.body,
                Layout {
                    width: Size::Fill,
                    gap: Space::X12.points(),
                    padding: Space::X12.points(),
                    ..Layout::row()
                },
                Token::Raised,
                Corner::Group,
            );
            world.insert(
                row,
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
            );
            let lines = stack(world, row, false, Space::X2, Space::Zero);
            let _ = text(world, lines, title, Typography::Label);
            let _ = text(world, lines, status.1, Typography::Secondary);
            let _ = Badge::mount(world, row, UiId(1), status.0, *tone);
        }
        let _ = palette.set_body(world, PaletteBody::Custom);
    } else {
        let _ = palette.set_commands(world, &catalog(lens));
        palette.activate_first(world);
        let _ = palette.set_body(world, PaletteBody::Results);
    }
    if let Some(s) = world.resource_mut::<Spotlight>() {
        s.shown_lens = Some(lens);
        s.lens_bar = bar;
        s.previewing = None;
    }
}

/// The preview card follows the active command.
fn sync_preview(world: &mut World) {
    let Some((palette, previewing)) = world
        .resource::<Spotlight>()
        .map(|s| (s.palette, s.previewing))
    else {
        return;
    };
    let active = palette.active(world);
    if active == previewing {
        return;
    }
    clear(world, palette.detail);
    if let Some(entry) = active.and_then(|id| CATALOG.iter().find(|e| e.id == id.0)) {
        {
            let card = plane(
                world,
                palette.detail,
                Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },
                Token::Raised,
                Corner::Group,
            );
            let body = stack(world, card, false, Space::X12, Space::X16);
            if let Some(layout) = world.get_mut::<Layout>(body) {
                layout.height = Size::Fill;
            }
            let kind = stack(world, body, true, Space::X8, Space::Zero);
            let _ = Badge::mount(world, kind, UiId(1), entry.kind, BadgeTone::Accent);
            if let Some((badge, tone)) = entry.badge {
                let _ = Badge::mount(world, kind, UiId(2), badge, tone);
            }
            let _ = text(world, body, entry.title, Typography::Heading);
            let _ = text(world, body, entry.subtitle, Typography::Secondary);
            let _ = separator(world, body);
            let _ = text(world, body, entry.preview, Typography::Reading);
            let spring = world.spawn((Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },));
            set_parent(world, spring, body);
            let keys = stack(world, body, true, Space::X8, Space::Zero);
            hint(world, keys, 20, &["↵"], entry.verb);
            hint(world, keys, 21, &["Tab"], "Next lens");
        }
    }
    if let Some(s) = world.resource_mut::<Spotlight>() {
        s.previewing = active;
    }
}

fn update(world: &mut World) {
    let bar = world.resource::<Spotlight>().and_then(|s| s.lens_bar);
    let picked = events::<SelectionChange>(world)
        .iter()
        .filter(|c| Some(c.control) == bar)
        .find_map(|c| match &c.value {
            SelectionValue::Selected(ids) => ids.first().map(|id| id.0 as usize),
            SelectionValue::Checked(_) => None,
        });
    if let (Some(lens), Some(s)) = (picked, world.resource_mut::<Spotlight>()) {
        s.lens = lens;
        // A click focused the lens; typing belongs to the field.
        let field = s.palette.field;
        rndr_core::request_focus(world, field);
    }
    for hit in events::<PaletteActivated>(world).to_vec() {
        if let Some(entry) = CATALOG.iter().find(|e| e.id == hit.id.0) {
            println!("{} {}", entry.verb, entry.title);
        }
    }
    let reopen = world.resource::<rndr_core::Input>().is_some_and(|i| {
        i.keys.iter().any(|k| {
            !k.released
                && k.modifiers.command()
                && matches!(k.logical, LogicalKey::Character(c) if c.eq_ignore_ascii_case(&'k'))
        })
    });
    if let Some(palette) = world.resource::<Spotlight>().map(|s| s.palette) {
        if reopen && !palette.is_open(world) {
            palette.open(world);
        }
    }
    sync_lens(world);
    sync_preview(world);
}

/// The app behind the launcher: a sidebar and a home page of cards, so the
/// blur and the dimmed backdrop have something to work on.
fn backdrop(world: &mut World) -> Entity {
    let window = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::row()
    },));
    let side = plane(
        world,
        window,
        Layout {
            width: Size::Px(220.0),
            height: Size::Fill,
            ..Layout::column()
        },
        Token::Navigation,
        Corner::Square,
    );
    let nav = stack(world, side, false, Space::X8, Space::X24);
    let _ = text(world, nav, "Workshop", Typography::Heading);
    let _ = text(world, nav, "DESKTOPS", Typography::Overline);
    for item in ["Home", "Research", "Launch", "Ops"] {
        let _ = text(world, nav, item, Typography::Label);
    }
    let _ = text(world, nav, "BOTS", Typography::Overline);
    for item in ["Research agent", "Release notes writer", "Sync bot"] {
        let _ = text(world, nav, item, Typography::Label);
    }
    let main = plane(
        world,
        window,
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Token::Canvas,
        Corner::Square,
    );
    let page = stack(world, main, false, Space::X16, Space::X32);
    let anchor = text(world, page, "Good afternoon", Typography::Title).expect("title");
    let _ = text(
        world,
        page,
        "Three conversations moved since this morning. Press Ctrl+K (Cmd+K on macOS) for the launcher.",
        Typography::Secondary,
    );
    let cards = [
        (
            "Caching strategy thread",
            "Invalidate on write for sessions; five-minute TTL for search.",
        ),
        (
            "Launch checklist",
            "Two open items: the status page link and the changelog entry.",
        ),
        (
            "Nightly sync",
            "Failed at 03:12 after the remote refused the token.",
        ),
        (
            "Ranking ideas",
            "Blend recency with use so daily commands rise to the top.",
        ),
        (
            "Pricing FAQ",
            "Answers drafted for the annual plan and team seats.",
        ),
        (
            "Index vault notes",
            "41% through 1,284 notes; embeddings refresh tonight.",
        ),
    ];
    for (r, pair) in cards.chunks(3).enumerate() {
        let row = stack(world, page, true, Space::X16, Space::Zero);
        if let Some(align) = world.get_mut::<Align>(row) {
            align.items = Items::Start;
        }
        for (c, (title, line)) in pair.iter().enumerate() {
            let Ok(card) = Card::mount(world, row, UiId((r * 3 + c) as u64), title) else {
                continue;
            };
            let _ = text(world, card.content, line, Typography::Secondary);
        }
    }
    anchor
}

fn app(lens: usize) -> App {
    let mut app = App::new();
    let engine: Arc<dyn TextEngine> = Arc::new(rndr_render::ParleyText::bundled());
    app.world_mut().insert_resource(engine);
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
    let world = app.world_mut();
    let anchor = backdrop(world);
    let mut props = PaletteProps::new("Launcher");
    props.placeholder = "Search conversations, notes, bots and actions".into();
    props.width = 860.0;
    props.list_height = 400.0;
    props.subtitle_row_height = Some(52.0);
    props.detail_width = Some(320.0);
    props.placement = PalettePlacement::Centered;
    props.chrome = OverlayChrome {
        blur: Some(24.0),
        shadow: true,
    };
    let palette = CommandPalette::mount(world, anchor, UiId(1), props).expect("palette");
    palette.set_keys(world, Some(keys)).expect("keys");
    world.insert_resource(Spotlight {
        palette,
        lens,
        shown_lens: None,
        lens_bar: None,
        previewing: None,
        launched: false,
    });
    app.add_system(Schedule::Update, update);
    app
}

fn export(path: &str, lens: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = app(lens);
    rndr_paint::frame(&mut app);
    let palette = app
        .world()
        .resource::<Spotlight>()
        .map(|s| s.palette)
        .ok_or("no palette")?;
    palette.open(app.world_mut());
    for _ in 0..30 {
        rndr_paint::frame(&mut app);
    }
    let frame = rndr_paint::frame(&mut app);
    let image = rndr_render::Exporter::new()?.render_frame(
        Some(app.world()),
        &frame,
        WIDTH as u32,
        HEIGHT as u32,
        1.0,
    )?;
    std::fs::write(path, rndr_render::encode_png(&image)?)?;
    println!("wrote {path} ({}x{})", image.width, image.height);
    Ok(())
}

fn live(lens: usize) -> App {
    let mut app = app(lens);
    app.add_system(Schedule::Update, |world: &mut World| {
        // Open once at launch; after that Ctrl+K (Cmd+K) does.
        let first = world
            .resource_mut::<Spotlight>()
            .and_then(|s| (!std::mem::replace(&mut s.launched, true)).then_some(s.palette));
        if let Some(palette) = first {
            palette.open(world);
        }
    });
    app
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lens = if args.iter().any(|a| a == "--activity") {
        ACTIVITY
    } else {
        0
    };
    if let Some(path) = args
        .iter()
        .position(|a| a == "--export")
        .and_then(|i| args.get(i + 1))
    {
        if let Err(err) = export(path, lens) {
            eprintln!("export: {err}");
            std::process::exit(1);
        }
        return;
    }
    let mut app = live(lens);
    app.world_mut().insert_resource(WindowConfig {
        title: "Spotlight".into(),
        size: LogicalSize {
            width: WIDTH,
            height: HEIGHT,
        },
        ..WindowConfig::default()
    });
    rndr_render::run(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::{Input, Modifiers};

    fn press(app: &mut App, key: NamedKey) {
        app.world_mut().resource_mut::<Input>().unwrap().keys =
            vec![KeyEvent::named(key, Modifiers::default())];
        rndr_paint::frame(app);
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .keys
            .clear();
        rndr_paint::frame(app);
    }

    #[test]
    fn opens_once_at_launch_and_stays_dismissed() {
        for lens in [0, ACTIVITY] {
            let mut app = live(lens);
            for _ in 0..4 {
                rndr_paint::frame(&mut app);
            }
            let palette = app.world().resource::<Spotlight>().unwrap().palette;
            assert!(palette.is_open(app.world()), "lens {lens} did not open");
            press(&mut app, NamedKey::Escape);
            for _ in 0..4 {
                rndr_paint::frame(&mut app);
            }
            assert!(!palette.is_open(app.world()), "lens {lens} reopened");
        }
    }
}
