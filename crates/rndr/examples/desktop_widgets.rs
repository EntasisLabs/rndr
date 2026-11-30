//! A downstream-style app: only `rndr` and its public `ui` feature.
use rndr::ui::{
    self,
    controls::{host_intent, ButtonProps, HostIntent, IconButton, Toolbar, ToolbarHandle},
    inputs::{Slider, SliderProps},
};
use rndr::*;

const W: f32 = 740.;
const H: f32 = 520.;
const PREFERENCES: u64 = 1;
const DETAILS: u64 = 2;
const DONE: u64 = 3;

#[derive(Clone, Copy)]
struct Screen {
    root: Entity,
    scroll: Entity,
    // Read by the example's tests.
    #[cfg_attr(not(test), allow(dead_code))]
    toolbar: ToolbarHandle,
    #[cfg_attr(not(test), allow(dead_code))]
    search: ui::SearchHandle,
    glass: ui::SwitchHandle,
    dark: ui::SwitchHandle,
    #[cfg(test)]
    card: ui::UiHandle,
    #[cfg(test)]
    slider: ui::inputs::SliderHandle,
    preferences: ui::OverlayHandle,
    details: ui::OverlayHandle,
}
fn glass_face() -> ui::SurfaceAppearance {
    ui::SurfaceAppearance::glass(
        Material::glass().thickness(7.).bevel(12.).roughness(0.18),
        ui::Token::Content,
    )
}
fn icon(w: &mut World, parent: Entity, glyph: Icon, name: &str, command: u64) -> Entity {
    let button = IconButton::icon(
        w,
        parent,
        ui::UiId(command),
        glyph,
        name,
        ButtonProps::new(name, HostIntent::Command(command)),
    )
    .unwrap();
    w.insert(button.root, ui::controls::ToolbarContentWidth);
    button.root
}
fn update(w: &mut World) {
    let s = *w.resource::<Screen>().unwrap();
    let width = w.resource::<Viewport>().map_or(W, |v| v.content_width());
    Toolbar::mount(w, s.root, ui::UiId(10), (width - 36.).max(32.)).unwrap();
    for request in take_action_intents(w) {
        match host_intent(w, &request) {
            Some(HostIntent::Command(PREFERENCES)) => {
                s.preferences.open(w, Some(s.glass.root)).unwrap()
            }
            Some(HostIntent::Command(DETAILS)) => s.details.open(w, None).unwrap(),
            Some(HostIntent::Command(DONE)) => s.preferences.close(w).unwrap(),
            _ => {}
        }
    }
    for key in w
        .resource::<Input>()
        .into_iter()
        .flat_map(|i| i.keys.iter())
        .filter(|k| !k.released && !k.repeat)
        .cloned()
        .collect::<Vec<_>>()
    {
        if key.logical == LogicalKey::Named(NamedKey::F(6)) {
            s.glass
                .set_checked(w, !s.glass.checked(w).unwrap())
                .unwrap();
        } else if key.logical == LogicalKey::Named(NamedKey::F(7)) {
            s.dark.set_checked(w, !s.dark.checked(w).unwrap()).unwrap();
        }
    }
    let appearance = if s.dark.checked(w).unwrap() {
        ui::Appearance::Dark
    } else {
        ui::Appearance::Light
    };
    let mut theme = w.resource::<ui::UiTheme>().cloned().unwrap_or_default();
    if theme.appearance != appearance || !w.has_resource::<Theme>() {
        theme.appearance = appearance;
        ui::apply_theme_bridge(w, theme);
    }
    let transparency = if s.glass.checked(w).unwrap() {
        ui::Transparency::Enabled
    } else {
        ui::Transparency::Reduced
    };
    if w.resource::<ui::Transparency>() != Some(&transparency) {
        w.insert_resource(transparency);
    }
}
fn build(photo: Option<Raster>) -> (App, Screen) {
    let mut app = App::new();
    app.add_plugin(ui::UiPlugin);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(ParleyText::bundled()));
    let root = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        ui::UiRecipe(ui::UiStyle {
            background: Some(ui::Token::Canvas.into()),
            ..Default::default()
        }),
    ));
    let scroll = w.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            gap: 12.,
            ..Layout::column()
        },
        Padding {
            top: 92.,
            ..Padding::all(26.)
        },
        Scroll::default(),
    ));
    set_parent(w, scroll, root);
    ui::text(w, scroll, "FIELD NOTES / NO. 08", ui::Typography::Overline).unwrap();
    ui::text(
        w,
        scroll,
        "An afternoon on the coast",
        ui::Typography::Title,
    )
    .unwrap();
    ui::text(
        w,
        scroll,
        "A short walk through the dunes, past wind-cut rock and a long stretch of open water.",
        ui::Typography::Reading,
    )
    .unwrap();
    if let Some(raster) = photo {
        load_rgba(w, 1, raster.width, raster.height, raster.rgba).expect("decoded photo");
        let image = w.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Px(260.),
                ..Layout::column()
            },
            ImageView::new(1).with_radius(16.),
        ));
        set_parent(w, image, scroll);
    } else {
        let graphic = w.spawn((Layout {
            width: Size::Fill,
            height: Size::Px(220.),
            ..Layout::row()
        },));
        set_parent(w, graphic, scroll);
        for c in [
            [0.12, 0.20, 0.29],
            [0.20, 0.43, 0.54],
            [0.47, 0.65, 0.65],
            [0.89, 0.75, 0.53],
            [0.72, 0.43, 0.30],
        ] {
            let band = w.spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },
                Color::rgb(c[0], c[1], c[2]),
            ));
            set_parent(w, band, graphic);
        }
    }
    let card = ui::Card::mount(w, scroll, ui::UiId(20), "Reading settings").unwrap();
    card.set_appearance(w, Some(glass_face())).unwrap();
    let section = ui::SettingsSection::mount(
        w,
        card.content,
        ui::UiId(21),
        "Display",
        "These controls are part of the document, not the toolbar.",
    )
    .unwrap();
    let row = ui::SettingsRow::mount(
        w,
        section.content,
        ui::UiId(22),
        "Reading level",
        "A standard RNDR slider in the row's trailing slot.",
    )
    .unwrap();
    w.get_mut::<Layout>(row.content).unwrap().width = Size::Px(190.);
    let _slider = Slider::mount(
        w,
        row.content,
        ui::UiId(23),
        SliderProps::new("Reading level"),
        62.0,
    )
    .unwrap();
    for i in 0..7 {
        ui::text(
            w,
            scroll,
            &format!(
                "0{} / Along the headland — low clouds break up the light over the water.",
                i + 1
            ),
            ui::Typography::Reading,
        )
        .unwrap();
    }
    let toolbar = Toolbar::mount(w, root, ui::UiId(10), W - 36.).unwrap();
    w.insert(
        toolbar.root,
        Absolute {
            left: Some(18.),
            top: Some(16.),
            right: Some(18.),
            bottom: None,
        },
    );
    w.insert(
        toolbar.root,
        ui::UiStyle {
            padding: Some(ui::Space::X8),
            ..Default::default()
        },
    );
    toolbar.set_appearance(w, Some(glass_face())).unwrap();
    let options = icon(w, toolbar.root, Icon::Settings, "Preferences", PREFERENCES);
    let info = icon(w, toolbar.root, Icon::Info, "About this article", DETAILS);
    let search = ui::SearchField::mount(
        w,
        toolbar.root,
        ui::UiId(11),
        "Search field notes",
        "Search field notes",
    )
    .unwrap();
    w.insert(search.root, MaxSize::width(330.));
    let preferences = ui::Dialog::new(w, options, "Appearance preferences").unwrap();
    let group = ui::SettingsSection::mount(
        w,
        preferences.root,
        ui::UiId(30),
        "Appearance",
        "Changes apply without rebuilding the document.",
    )
    .unwrap();
    let row = ui::SettingsRow::mount(
        w,
        group.content,
        ui::UiId(31),
        "Optical glass",
        "Use a solid surface when switched off.",
    )
    .unwrap();
    let glass =
        ui::Switch::mount(w, row.content, ui::UiId(32), "Optical glass", true, true).unwrap();
    let row = ui::SettingsRow::mount(
        w,
        group.content,
        ui::UiId(33),
        "Dark appearance",
        "Switch the toolkit's theme in place.",
    )
    .unwrap();
    let dark =
        ui::Switch::mount(w, row.content, ui::UiId(34), "Dark appearance", false, true).unwrap();
    ui::controls::Button::mount(
        w,
        preferences.root,
        ui::UiId(35),
        ButtonProps::new("Done", HostIntent::Command(DONE)),
    )
    .unwrap();
    let details = ui::Popover::new(w, info, "About this article").unwrap();
    details.set_appearance(w, Some(glass_face())).unwrap();
    let title = ui::text(
        w,
        details.root,
        "About this article",
        ui::Typography::Heading,
    )
    .unwrap();
    w.insert(title, ui::UiStyle::foreground_backing());
    let s = Screen {
        root,
        scroll,
        toolbar,
        search,
        glass,
        dark,
        #[cfg(test)]
        card,
        #[cfg(test)]
        slider: _slider,
        preferences,
        details,
    };
    w.insert_resource(s);
    app.add_system(Schedule::Update, update);
    (app, s)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let arg = |name| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
    };
    let photo = arg("--photo")
        .map(std::fs::read)
        .transpose()?
        .map(|b| decode(&b))
        .transpose()
        .map_err(|e| format!("cannot decode photo: {e:?}"))?;
    let (mut app, s) = build(photo);
    if let Some(path) = arg("--capture") {
        let clock = std::sync::Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.update();
        let w = app.world_mut();
        w.get_mut::<Scroll>(s.scroll).unwrap().offset[1] = if args.iter().any(|a| a == "--text") {
            -125.
        } else {
            -220.
        };
        s.glass
            .set_checked(w, !args.iter().any(|a| a == "--solid"))
            .unwrap();
        s.dark
            .set_checked(w, args.iter().any(|a| a == "--dark"))
            .unwrap();
        if args.iter().any(|a| a == "--dialog") {
            s.preferences.open(w, None).unwrap();
        }
        app.update();
        clock.advance(std::time::Duration::from_millis(350));
        let frame = frame(&mut app);
        let image = Exporter::new()?.render_frame(
            Some(app.world()),
            &frame,
            2 * W as u32,
            2 * H as u32,
            2.,
        )?;
        std::fs::write(path, encode_png(&image)?)?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "Field Notes — RNDR".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        run(app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(app: &mut App, keys: Vec<KeyEvent>) {
        app.world_mut().insert_resource(Input {
            keys,
            ..Default::default()
        });
        app.update();
    }
    fn named(key: NamedKey) -> KeyEvent {
        KeyEvent::named(key, Modifiers::default())
    }

    #[test]
    fn search_clear_does_not_reflow_and_keeps_keyboard_focus() {
        let (mut app, s) = build(None);
        for scale in [1., 2.] {
            for width in [W, 340.] {
                let w = app.world_mut();
                w.insert_resource(Viewport {
                    scale,
                    ..Viewport::new(width, H)
                });
                app.update();
                let w = app.world_mut();
                let before = *w.get::<Rect>(s.search.field).unwrap();
                assert!(before.w > 0. && w.has::<Hidden>(s.search.clear));
                let search = *w.get::<Rect>(s.search.root).unwrap();
                assert!((before.y + before.h / 2. - search.y - search.h / 2.).abs() <= 0.5);
                assert!(request_focus(w, s.search.field));
                keys(
                    &mut app,
                    vec![KeyEvent::character('a', Modifiers::default())],
                );
                let w = app.world_mut();
                assert_eq!(w.get::<Rect>(s.search.field), Some(&before));
                assert!(access_details(w, s.search.clear).activate);
                assert!(request_focus(w, s.search.clear));
                s.search.set_query(w, "").unwrap();
                keys(&mut app, vec![]);
                let w = app.world();
                assert_eq!(w.get::<Rect>(s.search.field), Some(&before));
                assert!(!access_details(w, s.search.clear).activate);
                assert_eq!(w.resource::<Focus>().unwrap().entity, Some(s.search.field));
            }
        }
    }

    #[test]
    fn switch_retargets_in_place_and_reduced_motion_finishes_it() {
        use std::{sync::Arc, time::Duration};
        let (mut app, s) = build(None);
        let clock = Arc::new(ManualClock::new());
        app.set_clock(clock.clone());
        app.update();
        s.preferences
            .open(app.world_mut(), Some(s.glass.root))
            .unwrap();
        clock.advance(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        let dialog = w.get::<Transform>(s.preferences.root).unwrap();
        assert_eq!(dialog.translate, [0., 0.]);
        assert!(dialog.scale[0] < 1.);
        let track = children_of(w, s.glass.root)[0];
        let thumb = children_of(w, track)[0];
        let rect = *w.get::<Rect>(thumb).unwrap();
        assert_eq!(motion::value(w, thumb, motion::Prop::X), Some(22.));
        s.glass.set_checked(w, false).unwrap();
        clock.advance(Duration::from_millis(16));
        app.update();
        clock.advance(Duration::from_millis(45));
        app.update();
        let w = app.world_mut();
        let x = motion::value(w, thumb, motion::Prop::X).unwrap();
        assert!(x > 0. && x < 22.);
        assert_eq!(w.get::<Rect>(thumb), Some(&rect));
        assert_eq!(s.glass.checked(w), Ok(false));
        assert_eq!(w.resource::<Focus>().unwrap().entity, Some(s.glass.root));
        s.glass.set_checked(w, true).unwrap();
        clock.advance(Duration::from_millis(16));
        app.update();
        let w = app.world_mut();
        assert_eq!(motion::target(w, thumb, motion::Prop::X), Some(22.));
        let x = motion::value(w, thumb, motion::Prop::X).unwrap();
        assert!(x > 0. && x < 22.);
        publish_system_appearance(
            w,
            SystemAppearance {
                reduced_motion: true,
                ..Default::default()
            },
        );
        clock.advance(Duration::from_millis(16));
        app.update();
        assert_eq!(
            motion::value(app.world(), thumb, motion::Prop::X),
            Some(22.)
        );
        assert!(!motion::is_animating(app.world(), thumb));
    }

    #[test]
    fn appearance_updates_preserve_search_edit_focus_scroll_and_slider() {
        let (mut app, s) = build(None);
        app.update();
        let w = app.world_mut();
        assert_eq!(w.get::<Layout>(s.toolbar.root).unwrap().axis, Axis::Row);
        assert!(w.has::<Material>(s.toolbar.root) && w.has::<Material>(s.card.root));
        assert!(request_focus(w, s.search.field));
        w.get_mut::<Scroll>(s.scroll).unwrap().offset[1] = -120.;
        keys(
            &mut app,
            vec![
                KeyEvent::character('a', Modifiers::default()),
                KeyEvent::character('b', Modifiers::default()),
                KeyEvent::named(
                    NamedKey::ArrowLeft,
                    Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                ),
            ],
        );
        let w = app.world_mut();
        assert_eq!(s.search.query(w), Ok("ab"));
        let before = *w.get::<Caret>(s.search.field).unwrap();
        let offset = w.get::<Scroll>(s.scroll).unwrap().offset;
        assert!(offset[1] < 0.);
        let slider = s.slider.value(w).unwrap();
        s.glass.set_checked(w, false).unwrap();
        s.dark.set_checked(w, true).unwrap();
        keys(&mut app, vec![]);
        let w = app.world_mut();
        assert_eq!(s.search.query(w), Ok("ab"));
        assert_eq!(w.resource::<Focus>().unwrap().entity, Some(s.search.field));
        let caret = w.get::<Caret>(s.search.field).unwrap();
        assert_eq!((before.index, before.anchor), (caret.index, caret.anchor));
        assert_eq!(w.get::<Scroll>(s.scroll).unwrap().offset, offset);
        assert_eq!(s.slider.value(w), Some(slider));
        assert!(!w.has::<Material>(s.toolbar.root) && !w.has::<Material>(s.card.root));
        assert_eq!(w.get::<Color>(s.toolbar.root).unwrap().a, 1.);
        assert_eq!(
            w.resource::<ui::UiTheme>().unwrap().appearance,
            ui::Appearance::Dark
        );
        s.glass.set_checked(w, true).unwrap();
        w.resource_mut::<ui::UiTheme>().unwrap().contrast = ui::Contrast::High;
        keys(&mut app, vec![]);
        assert!(!app.world().has::<Material>(s.toolbar.root));
    }

    #[test]
    fn search_clear_and_dialog_use_canonical_keys_and_accessibility() {
        let (mut app, s) = build(None);
        app.update();
        let w = app.world_mut();
        assert!(request_focus(w, s.search.field));
        keys(
            &mut app,
            vec![
                KeyEvent::character('x', Modifiers::default()),
                named(NamedKey::Tab),
            ],
        );
        let w = app.world();
        assert_eq!(w.resource::<Focus>().unwrap().entity, Some(s.search.clear));
        let tree = access_tree(w);
        let node = tree
            .nodes
            .iter()
            .find(|n| n.id == access_id(s.search.field))
            .unwrap();
        assert_eq!(
            (node.role, node.name.as_str(), node.value.as_str()),
            (AccessRole::SearchInput, "Search field notes", "x")
        );
        keys(&mut app, vec![named(NamedKey::Enter)]);
        assert_eq!(s.search.query(app.world()), Ok(""));
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(s.search.field)
        );
        let w = app.world_mut();
        let anchor = w.get::<AnchoredPopup>(s.preferences.root).unwrap().anchor;
        assert_eq!(try_activate(w, anchor), ActivationResult::Accepted);
        keys(&mut app, vec![]);
        let w = app.world();
        assert!(s.preferences.is_open(w));
        assert_eq!(w.resource::<Focus>().unwrap().entity, Some(s.glass.root));
        assert!(!access_details(w, s.search.field).focus);
        assert_eq!(
            access_tree(w)
                .nodes
                .iter()
                .find(|n| n.id == access_id(s.preferences.root))
                .unwrap()
                .role,
            AccessRole::Dialog
        );
        assert_eq!(
            access_tree(w)
                .nodes
                .iter()
                .find(|n| n.id == access_id(s.glass.root))
                .unwrap()
                .role,
            AccessRole::Switch
        );
        keys(&mut app, vec![named(NamedKey::Enter), named(NamedKey::Tab)]);
        assert_eq!(s.glass.checked(app.world()), Ok(false));
        assert_eq!(
            access_details(app.world(), s.glass.root).checked,
            Some(false)
        );
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(s.dark.root)
        );
        keys(&mut app, vec![named(NamedKey::Escape)]);
        assert!(!s.preferences.is_open(app.world()));
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(anchor)
        );
    }
    #[test]
    fn overlay_outside_click_policy_and_focus_restore() {
        let (mut app, s) = build(None);
        app.update();
        for (overlay, remains_open) in [(s.details, false), (s.preferences, true)] {
            let w = app.world_mut();
            let anchor = w.get::<AnchoredPopup>(overlay.root).unwrap().anchor;
            overlay.open(w, None).unwrap();
            keys(&mut app, vec![]);
            app.world_mut().insert_resource(Input {
                pointer: Pointer {
                    position: [3., H - 3.],
                    pressed: true,
                    released: true,
                    ..Default::default()
                },
                ..Default::default()
            });
            app.update();
            let w = app.world_mut();
            assert_eq!(overlay.is_open(w), remains_open);
            overlay.close(w).unwrap();
            assert_eq!(w.resource::<Focus>().unwrap().entity, Some(anchor));
        }
    }

    #[test]
    #[ignore = "requires GPU readback"]
    fn toolbar_backdrop_changes_with_scroll_but_opaque_face_does_not() {
        // Deterministic raster with both coarse and fine spatial detail. The
        // capture command can use a real photograph without making tests depend on one.
        let mut rgba = Vec::new();
        for y in 0..128 {
            for x in 0..256 {
                rgba.extend_from_slice(&[
                    if (x / 5 + y / 7) % 2 == 0 { 160 } else { 40 },
                    y as u8,
                    x as u8,
                    255,
                ]);
            }
        }
        let (mut app, s) = build(Some(Raster {
            width: 256,
            height: 128,
            rgba,
        }));
        app.update();
        let mut gpu = Exporter::new().expect("GPU required");
        for scale in [1., 2.] {
            let mut render = |offset, glass| {
                let w = app.world_mut();
                w.get_mut::<Scroll>(s.scroll).unwrap().offset[1] = offset;
                s.glass.set_checked(w, glass).unwrap();
                app.update();
                let frame = frame(&mut app);
                let toolbar = *app.world().get::<Rect>(s.toolbar.root).unwrap();
                assert_eq!(
                    frame
                        .draws
                        .iter()
                        .any(|d| matches!(&d.op, Op::Material(m) if m.geometry.rect == toolbar)),
                    glass
                );
                assert!(frame.draws.iter().any(|d| matches!(&d.op, Op::Image(_))));
                let image = gpu
                    .render_frame(
                        Some(app.world()),
                        &frame,
                        (W * scale) as u32,
                        (H * scale) as u32,
                        scale,
                    )
                    .unwrap();
                let mut patch = Vec::new();
                for y in (21. * scale) as usize..(26. * scale) as usize {
                    for x in (170. * scale) as usize..(570. * scale) as usize {
                        let i = (y * image.width as usize + x) * 4;
                        patch.extend_from_slice(&image.rgba[i..i + 3]);
                    }
                }
                patch
            };
            let g1 = render(-155., true);
            let g2 = render(-220., true);
            let s1 = render(-155., false);
            let s2 = render(-220., false);
            assert!(
                g1.iter()
                    .zip(&g2)
                    .filter(|(a, b)| a.abs_diff(**b) > 10)
                    .count()
                    > g1.len() / 8
            );
            assert_eq!(s1, s2);
        }
    }
}
