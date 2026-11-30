//! People and forms: avatars and an avatar group, shortcut recorders, a
//! multi-line notes field and the composer's growing draft, on glass.
//! Click a shortcut field and press a chord to record it; Escape cancels,
//! Backspace clears.
//!
//! `--capture PATH` writes a 2x PNG with one recorder listening.
use rndr::ui::{
    self, Avatar, AvatarGroup, AvatarProps, AvatarStatus, Composer, ShortcutRecorded,
    ShortcutRecorder, SurfaceAppearance, TextArea, TextAreaProps, Token, Typography, UiId,
};
use rndr::*;

const W: f32 = 760.;
const H: f32 = 440.;

/// Shortcut rows: label, key id, default.
const SHORTCUTS: [(&str, u64); 3] = [
    ("Command palette", 21),
    ("Toggle sidebar", 22),
    ("New chat", 23),
];

struct Screen {
    list: Entity,
    values: [Option<Keystroke>; 3],
}

fn card(w: &mut World, parent: Entity, width: Size) -> Entity {
    let card = w.spawn((
        Layout {
            width,
            height: Size::Fill,
            padding: 20.,
            gap: 14.,
            ..Layout::column()
        },
        Radius(24.),
        CornerSmoothing::CONTINUOUS,
    ));
    w.insert(
        card,
        SurfaceAppearance::glass(Material::glass().roughness(0.3), Token::Content),
    );
    set_parent(w, card, parent);
    card
}

fn row(w: &mut World, parent: Entity, gap: f32) -> Entity {
    let row = w.spawn((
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
    set_parent(w, row, parent);
    row
}

fn mount_shortcuts(w: &mut World) {
    let (list, values) = {
        let s = w.resource::<Screen>().unwrap();
        (s.list, s.values)
    };
    for ((label, id), value) in SHORTCUTS.iter().zip(values) {
        ShortcutRecorder::mount(w, list, UiId(*id), label, value).unwrap();
    }
}

fn update(w: &mut World) {
    let recorded: Vec<ShortcutRecorded> = events::<ShortcutRecorded>(w).to_vec();
    if recorded.is_empty() {
        return;
    }
    let list = w.resource::<Screen>().unwrap().list;
    let roots: Vec<Entity> = children_of(w, list);
    for r in recorded {
        if let Some(i) = roots.iter().position(|e| *e == r.recorder) {
            w.resource_mut::<Screen>().unwrap().values[i] = r.shortcut;
        }
    }
    mount_shortcuts(w);
}

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    ui::apply_theme_bridge(
        w,
        ui::UiTheme {
            appearance: ui::Appearance::Dark,
            ..Default::default()
        },
    );
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: 24.,
            gap: 24.,
            ..Layout::row()
        },
        Gradient::Linear {
            angle: -0.9,
            stops: vec![
                GradientStop::new(0., Color::rgb(0.13, 0.20, 0.30)),
                GradientStop::new(0.5, Color::rgb(0.22, 0.42, 0.50)),
                GradientStop::new(1., Color::rgb(0.45, 0.33, 0.50)),
            ],
        },
        Color::rgb(0.2, 0.36, 0.45),
    ));

    // Left: who you are, your team, and your shortcuts.
    let left = card(w, root, Size::Px(320.));
    let me = row(w, left, 12.);
    Avatar::mount(
        w,
        me,
        UiId(1),
        AvatarProps::new("Dana Vega")
            .size(48.)
            .status(AvatarStatus::Online),
    )
    .unwrap();
    let who = w.spawn((Layout {
        width: Size::Fill,
        gap: 2.,
        ..Layout::column()
    },));
    set_parent(w, who, me);
    ui::text(w, who, "Dana Vega", Typography::Emphasis).unwrap();
    ui::text(w, who, "Design systems", Typography::Secondary).unwrap();
    let team = row(w, left, 10.);
    let people: Vec<AvatarProps> = [
        ("Ana Lima", Some(AvatarStatus::Online)),
        ("Ben Ito", Some(AvatarStatus::Away)),
        ("Caro Diaz", None),
        ("Dee Moss", Some(AvatarStatus::Busy)),
        ("Eli Park", None),
        ("Fay Chen", None),
    ]
    .into_iter()
    .map(|(name, status)| {
        let p = AvatarProps::new(name);
        match status {
            Some(s) => p.status(s),
            None => p,
        }
    })
    .collect();
    AvatarGroup::mount(w, team, UiId(2), &people, 4, 30.).unwrap();
    ui::text(w, team, "6 collaborators", Typography::Secondary).unwrap();
    ui::text(w, left, "Keyboard shortcuts", Typography::Overline).unwrap();
    let list = w.spawn((Layout {
        width: Size::Fill,
        gap: 8.,
        ..Layout::column()
    },));
    set_parent(w, list, left);
    w.insert_resource(Screen {
        list,
        values: [Some(Keystroke::character('k').primary()), None, None],
    });
    mount_shortcuts(w);

    // Right: notes and the composer.
    let right = card(w, root, Size::Fill);
    ui::text(w, right, "Notes", Typography::Heading).unwrap();
    let notes = TextArea::mount(
        w,
        right,
        UiId(30),
        TextAreaProps::new("Notes")
            .placeholder("Jot something down…")
            .lines(3, 6),
    )
    .unwrap();
    notes
        .set_text(
            w,
            "Glass rows now tint on hover.\nShip the rolling totals on the dashboard.\nAsk Ben about the shortcut defaults.",
        )
        .unwrap();
    let spacer = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    set_parent(w, spacer, right);
    let composer = Composer::mount(w, right, UiId(31), "Message", "Message the team…").unwrap();
    composer
        .set_text(w, "Shift+Enter adds a line,\nEnter sends.")
        .unwrap();
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        for _ in 0..3 {
            app.update();
        }
        // Show the second recorder listening.
        let list = app.world().resource::<Screen>().unwrap().list;
        let recorder = children_of(app.world(), list)[1];
        try_activate(app.world_mut(), recorder);
        for _ in 0..3 {
            app.update();
        }
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, 2 * W as u32, 2 * H as u32, 2.)?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — People and forms".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
