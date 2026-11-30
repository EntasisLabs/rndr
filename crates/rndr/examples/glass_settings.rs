//! Native Appearance page with shared optics and independent widget semantics.
#[path = "glass_settings/benchmark.rs"]
mod benchmark;
#[path = "glass_settings/components.rs"]
mod components;
#[path = "glass_settings/paint.rs"]
mod paint;
#[cfg(test)]
#[path = "glass_settings/tests.rs"]
mod tests;
#[path = "glass_settings/widgets.rs"]
mod widgets;
use rndr_core::*;
use widgets::*;
fn selected_button(world: &mut World, entity: Entity, selected: bool) {
    world.insert(
        entity,
        SelectionAccess {
            role: AccessRole::Button,
            checked: Some(selected),
            expanded: None,
            multiselect: false,
            controls: None,
            labelled_by: None,
            active_descendant: None,
        },
    );
}
const W: f32 = 760.0;
const H: f32 = 940.0;
const WINDOW_H: f32 = 880.0;
const PREVIEW: Rect = Rect {
    x: 50.0,
    y: 234.0,
    w: 660.0,
    h: 340.0,
};
const SURFACES: [GlassSurface; 4] = [
    GlassSurface::new(80.0, 310.0, 268.0, 108.0, 22.0),
    GlassSurface::new(80.0, 434.0, 268.0, 78.0, 22.0),
    GlassSurface::new(364.0, 286.0, 316.0, 152.0, 22.0),
    GlassSurface::new(364.0, 452.0, 316.0, 102.0, 22.0),
];
const SOUND: components::GlassSlider = components::GlassSlider {
    surface: SURFACES[0],
    label: "Sound",
    initial: 68.0,
};
const FOCUS: components::GlassToggle = components::GlassToggle {
    surface: SURFACES[1],
    label: "Focus mode",
    on_detail: "A little less interruption",
    off_detail: "All moments welcome",
    initial: true,
};
const MUSIC: components::CompactPlayer = components::CompactPlayer {
    surface: SURFACES[2],
    subtitle: "Demo transport · RNDR",
};
const NOTICE: components::NotificationCard = components::NotificationCard {
    surface: SURFACES[3],
    source: "RNDR",
};
const ACCENTS: [Color; 6] = [
    Color::rgb(0.25, 0.58, 1.0),
    Color::rgb(0.65, 0.43, 0.95),
    Color::rgb(0.94, 0.35, 0.54),
    Color::rgb(0.95, 0.55, 0.21),
    Color::rgb(0.3, 0.73, 0.52),
    Color::rgb(0.48, 0.53, 0.59),
];
#[derive(Clone, Copy, Debug, PartialEq)]
enum Appearance {
    Light,
    Dark,
    Auto,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum ProofMode {
    Original = 0,
    Optical = 1,
    IndexMatched = 2,
    NeutralInterface = 3,
}
struct Demo {
    shared_material: rndr::SharedOpticalScene,
    pulse: optical_material::MaterialPulse,
    content: Entity,
    effect: Entity,
    article: Entity,
    appearances: [Entity; 3],
    accents: Vec<Entity>,
    strength: Entity,
    volume: Entity,
    focus: Entity,
    play: Entity,
    previous: Entity,
    next: Entity,
    scrub: Entity,
    trigger: Entity,
    dismiss: Entity,
    motion: Entity,
    appearance: Appearance,
    accent: usize,
    material: widgets::Material,
    player: Player,
    notification: Notification,
    was_playing: bool,
    last_scrub: f32,
    reduced: bool,
    optical_mode: ProofMode,
    no_effect: bool,
    no_foreground: bool,
    focus_scrim: bool,
}
impl Component for Demo {}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
fn dark(world: &World) -> bool {
    match world.resource::<Demo>().unwrap().appearance {
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::Auto => system_appearance(world).dark.unwrap_or(true),
    }
}
fn action(world: &mut World, entity: Entity) {
    let demo = world.resource_mut::<Demo>().unwrap();
    if let Some(i) = demo.appearances.iter().position(|e| *e == entity) {
        demo.appearance = [Appearance::Light, Appearance::Dark, Appearance::Auto][i];
    }
    if let Some(i) = demo.accents.iter().position(|e| *e == entity) {
        demo.accent = i;
    }
    if entity == demo.play {
        demo.player.playing = !demo.player.playing;
        if demo.player.position >= demo.player.duration {
            demo.player.position = 0.0;
        }
    }
    if entity == demo.previous {
        demo.player.skip(-1);
    }
    if entity == demo.next {
        demo.player.skip(1);
    }
    if entity == demo.trigger {
        demo.notification.trigger();
    }
    if entity == demo.dismiss {
        demo.notification.dismiss();
    }
    // Keep the reusable scrub control synchronized with transport actions.
    let scrub = demo.scrub;
    let position = demo.player.position;
    set_slider(world, scrub, position);
    if !world.resource::<Demo>().unwrap().notification.visible {
        let dismiss = world.resource::<Demo>().unwrap().dismiss;
        if world.resource::<Focus>().and_then(|f| f.entity) == Some(dismiss) {
            let trigger = world.resource::<Demo>().unwrap().trigger;
            request_focus(world, trigger);
        }
    }
}
fn sync(world: &mut World) {
    let keys = world
        .resource::<Input>()
        .map(|i| i.keys.clone())
        .unwrap_or_default();
    for event in keys {
        if event.released
            || event.repeat
            || event.synthetic
            || event.modifiers.ctrl
            || event.modifiers.alt
            || event.modifiers.super_key
        {
            continue;
        }
        let d = world.resource_mut::<Demo>().unwrap();
        match event.logical {
            LogicalKey::Named(NamedKey::F(6)) => {
                d.optical_mode = if d.optical_mode == ProofMode::Original {
                    ProofMode::Optical
                } else {
                    ProofMode::Original
                }
            }
            LogicalKey::Named(NamedKey::F(7)) => {
                d.optical_mode = if d.optical_mode == ProofMode::IndexMatched {
                    ProofMode::Optical
                } else {
                    ProofMode::IndexMatched
                }
            }
            LogicalKey::Named(NamedKey::F(8)) => d.no_effect = !d.no_effect,
            LogicalKey::Named(NamedKey::F(9)) => {
                let mut s = d.shared_material.lock().unwrap();
                s.material = if s.material.roughness < 0.5 {
                    optical_material::OpticalMaterial::acrylic()
                } else {
                    Default::default()
                };
            }
            LogicalKey::Named(NamedKey::F(10)) => {
                let mut s = d.shared_material.lock().unwrap();
                s.material.light.direction[0] = -s.material.light.direction[0];
            }
            LogicalKey::Named(NamedKey::F(11)) => {
                let mut s = d.shared_material.lock().unwrap();
                s.opaque = !s.opaque;
            }
            LogicalKey::Named(NamedKey::F(12)) => d.focus_scrim = !d.focus_scrim,
            _ => {}
        }
    }
    widgets::drive(world);
    let (strength, scrub, motion) = {
        let d = world.resource::<Demo>().unwrap();
        (d.strength, d.scrub, d.motion)
    };
    let strength_value = world.get::<Slider>(strength).unwrap().fraction();
    let scrub_value = world.get::<Slider>(scrub).unwrap().value;
    let reduced = world.get::<Toggle>(motion).unwrap().on
        || system_appearance(world).reduced_motion
        || world
            .resource::<rndr_core::motion::MotionSettings>()
            .is_some_and(|m| m.reduced_motion);
    let dt = world
        .resource::<Time>()
        .map_or(0.0, |t| t.delta.as_secs_f32());
    let is_dark = dark(world);
    let origin = world
        .resource::<Demo>()
        .and_then(|d| world.get::<Rect>(d.content))
        .map_or([0., 0.], |r| [r.x, r.y]);
    let pressed = world.resource::<Input>().is_some_and(|i| {
        i.pointer.pressed
            && SURFACES.iter().any(|s| {
                s.rect.contains(
                    i.pointer.position[0] - origin[0],
                    i.pointer.position[1] - origin[1],
                )
            })
    });
    let d = world.resource_mut::<Demo>().unwrap();
    if pressed {
        d.pulse.trigger(reduced);
    }
    let pulse = d.pulse.advance(dt, reduced);
    let (light, opaque) = {
        let mut scene = d.shared_material.lock().unwrap();
        scene.pulse = pulse;
        scene.visible[3] = d.notification.visible;
        (scene.material.light, scene.opaque)
    };
    d.material.set(strength_value);
    d.reduced = reduced;
    // A rounded control value is a seek only when it changes. Feeding it
    // into the clock every frame would discard sub-second playback progress.
    if scrub_value != d.last_scrub {
        d.player.position = scrub_value;
    }
    // Idle delta predates a newly started transport and must not skip the song.
    if d.was_playing {
        d.player.advance(dt);
    }
    d.was_playing = d.player.playing;
    let position = d.player.position;
    let effect = d.effect;
    let content = d.content;
    let dismiss = d.dismiss;
    let visible = d.notification.visible;
    let play = d.play;
    let playing = d.player.playing;
    let appearances = d.appearances;
    let appearance = d.appearance;
    let accents = d.accents.clone();
    let accent = d.accent;
    let playback_description = format!(
        "{}; demo transport, {:.0} of {:.0} seconds. No audio is played.",
        d.player.titles[d.player.track], d.player.position, d.player.duration
    );
    let mut slot = EffectSlot::new(1).with_backdrop().with_data([
        d.material.strength,
        if is_dark { 1.0 } else { 0.0 },
        if visible { 1.0 } else { 0.0 },
        if d.no_effect {
            -1.0
        } else {
            d.optical_mode as u8 as f32
        },
    ]);
    slot.animated = playing || d.pulse.active();
    if d.no_effect {
        slot.backdrop = false;
    }
    let focus_card = d.focus;
    let focus_material = (!d.no_effect && !opaque).then(|| {
        rndr::Material::glass()
            .bevel(12.)
            .refractive_index(match d.optical_mode {
                ProofMode::IndexMatched | ProofMode::NeutralInterface => 1.,
                _ => 1.5,
            })
    });
    let focus_fill = (!d.no_effect && opaque).then(|| paint::palette(is_dark).1);
    world.insert_resource(light);
    if let Some(fill) = focus_fill {
        world.insert(focus_card, fill);
    } else if world.has::<Color>(focus_card) {
        world.remove::<Color>(focus_card);
    }
    if let Some(material) = focus_material {
        if world.get::<rndr::Material>(focus_card) != Some(&material) {
            world.insert(focus_card, material);
        }
    } else {
        world.remove::<rndr::Material>(focus_card);
    }
    let root = world.get::<Parent>(content).unwrap().entity;
    world.insert(root, paint::palette(is_dark).0);
    if world.get::<EffectSlot>(effect) != Some(&slot) {
        world.insert(effect, slot);
    }
    let notice_group = world.get::<Parent>(dismiss).unwrap().entity;
    if visible {
        world.remove::<Hidden>(notice_group);
    } else {
        world.insert(notice_group, Hidden);
    }
    for (i, e) in appearances.into_iter().enumerate() {
        selected_button(
            world,
            e,
            appearance == [Appearance::Light, Appearance::Dark, Appearance::Auto][i],
        );
    }
    for (i, e) in accents.into_iter().enumerate() {
        selected_button(world, e, accent == i);
    }
    let semantics = world.get_mut::<Semantics>(play).unwrap();
    semantics.name = Some(
        if playing {
            "Pause demo playback"
        } else {
            "Play demo playback"
        }
        .into(),
    );
    semantics.description = playback_description;
    set_slider(world, scrub, position);
    let published = world.get::<Slider>(scrub).unwrap().value;
    world.resource_mut::<Demo>().unwrap().last_scrub = published;
    if std::env::var_os("RNDR_SETTINGS_PROBE").is_some() {
        let d = world.resource::<Demo>().unwrap();
        let offset = world.get::<Scroll>(d.article).unwrap().offset[1];
        eprintln!("settings mode={:?} off={} dark={is_dark} material={:.2} volume={} focus={} playing={playing} position={position:.2} track={} notice={} accent={} article={offset:.1} reduced={reduced} animated={}",d.optical_mode,d.no_effect,d.material.strength,world.get::<Slider>(d.volume).unwrap().value,world.get::<Toggle>(d.focus).unwrap().on,d.player.track,d.notification.visible,d.accent,slot.animated);
    }
}
fn build(app: &mut App) {
    app.add_plugin(GenericInteraction);
    #[cfg(feature = "parley")]
    app.world_mut()
        .insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
            rndr::ParleyText::bundled(),
        ));
    let world = app.world_mut();
    world.insert_resource(Viewport::new(W, WINDOW_H));
    world.insert_resource(PointerDragOwner(widgets::owns_drag));
    let root = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Scroll::default(),
        Color::rgb(0.10, 0.105, 0.12),
    ));
    let content = world.spawn((
        Layout {
            width: Size::Px(W),
            height: Size::Px(H),
            ..Layout::column()
        },
        SurfaceSlot { id: 1 },
    ));
    set_parent(world, content, root);
    let effect = absolute(world, content, rect(0.0, 0.0, W, H));
    world.insert(effect, EffectSlot::new(1).with_backdrop());
    let foreground = absolute(world, effect, rect(0.0, 0.0, W, H));

    let article = absolute(world, foreground, PREVIEW);
    world.insert(article, Scroll::default());
    let article_content = world.spawn((Layout {
        width: Size::Px(PREVIEW.w),
        height: Size::Px(1500.0),
        ..Layout::column()
    },));
    set_parent(world, article_content, article);
    let appearances = [
        "Light appearance",
        "Dark appearance",
        "Automatic appearance",
    ]
    .map(|name| button(world, foreground, rect(0.0, 0.0, 1.0, 1.0), name, action));
    for (i, e) in appearances.iter().enumerate() {
        world.insert(
            *e,
            Absolute {
                left: Some(66.0 + i as f32 * 218.0),
                top: Some(94.0),
                ..Default::default()
            },
        );
        world.insert(
            *e,
            Layout {
                width: Size::Px(192.0),
                height: Size::Px(100.0),
                ..Layout::column()
            },
        );
    }
    let strength = slider(
        world,
        foreground,
        rect(72.0, 600.0, 616.0, 32.0),
        "Glass strength: Clear to Tinted",
        Slider::new(55.0, 0.0, 100.0, 1.0),
    );
    let volume = SOUND.mount(world, foreground);
    let focus = FOCUS.mount(world, foreground);
    world.insert(focus, Radius(FOCUS.surface.radius));
    let player = Player::default();
    let last_scrub = player.position;
    let components::PlayerControls {
        previous,
        play,
        next,
        scrub,
    } = MUSIC.mount(world, foreground, &player, action);
    let notification = Notification::default();
    let dismiss = NOTICE.mount(world, foreground, &notification, action);
    let trigger = button(
        world,
        foreground,
        rect(514.0, 824.0, 172.0, 36.0),
        "Show demo notification",
        action,
    );
    let accents = (0..6)
        .map(|i| {
            button(
                world,
                foreground,
                rect(388.0 + i as f32 * 48.0, 704.0, 36.0, 36.0),
                [
                    "Blue accent",
                    "Purple accent",
                    "Pink accent",
                    "Orange accent",
                    "Green accent",
                    "Graphite accent",
                ][i],
                action,
            )
        })
        .collect();
    let motion = toggle(
        world,
        foreground,
        rect(50.0, 762.0, 660.0, 50.0),
        "Reduce motion",
        false,
    );
    // Paint custom captions after the controls' own surfaces, while retaining
    // the established control hierarchy and focus order.
    let captions = absolute(world, foreground, rect(0.0, 0.0, W, H));
    world.insert(captions, SurfaceSlot { id: 2 });
    world.insert(captions, IgnorePointer);
    world.insert_resource(Demo {
        shared_material: Default::default(),
        pulse: Default::default(),
        content,
        effect,
        article,
        appearances,
        accents,
        strength,
        volume,
        focus,
        play,
        previous,
        next,
        scrub,
        trigger,
        dismiss,
        motion,
        appearance: Appearance::Dark,
        accent: 0,
        material: widgets::Material::default(),
        player,
        notification,
        was_playing: false,
        last_scrub,
        reduced: false,
        optical_mode: ProofMode::Optical,
        no_effect: false,
        no_foreground: false,
        focus_scrim: true,
    });
    let mut registry = rndr_paint::CanvasRegistry::new();
    registry.insert(1, paint::Backdrop);
    registry.insert(2, paint::Foreground);
    world.insert_resource(registry);
    let mut effects = rndr::GpuEffects::new();
    let mut shader = rndr::OpticalMaterialEffect::new(SURFACES.to_vec());
    shader.state = world.resource::<Demo>().unwrap().shared_material.clone();
    shader.state.lock().unwrap().visible[1] = false;
    effects.insert(1, shader);
    world.insert_resource(effects);
    app.add_system(Schedule::Update, apply_scroll);
    app.add_system(Schedule::Update, sync);
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|a| a == "--benchmark") {
        return benchmark::run();
    }
    let mut app = App::new();
    build(&mut app);
    let (strength, motion, article) = {
        let d = app.world_mut().resource_mut::<Demo>().unwrap();
        if args.iter().any(|a| a == "--light") {
            d.appearance = Appearance::Light;
        }
        if args.iter().any(|a| a == "--original") {
            d.optical_mode = ProofMode::Original;
        }
        if args.iter().any(|a| a == "--index-matched") {
            d.optical_mode = ProofMode::IndexMatched;
        }
        if args.iter().any(|a| a == "--neutral-interface") {
            d.optical_mode = ProofMode::NeutralInterface;
        }
        d.no_effect = args.iter().any(|a| a == "--no-effect");
        d.no_foreground = args.iter().any(|a| a == "--no-foreground");
        d.focus_scrim = !args.iter().any(|a| a == "--no-focus-scrim");
        (d.strength, d.motion, d.article)
    };
    {
        let d = app.world().resource::<Demo>().unwrap();
        let mut s = d.shared_material.lock().unwrap();
        if args.iter().any(|a| a == "--acrylic") {
            s.material = optical_material::OpticalMaterial::acrylic();
        }
        if args.iter().any(|a| a == "--right-light") {
            s.material.light.direction[0] = -s.material.light.direction[0];
        }
        s.opaque = args
            .iter()
            .any(|a| a == "--opaque" || a == "--reduced-transparency");
    }
    if args.iter().any(|a| a == "--clear") {
        set_slider(app.world_mut(), strength, 0.0);
    }
    if args.iter().any(|a| a == "--tinted") {
        set_slider(app.world_mut(), strength, 100.0);
    }
    if args.iter().any(|a| a == "--reduced-motion") {
        app.world_mut().get_mut::<Toggle>(motion).unwrap().on = true;
    }
    app.update();
    if args.iter().any(|a| a == "--scrolled") {
        app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = -178.0;
        app.update();
    }
    // Fractional-placement diagnostics exercise real native captions, not a new font sample.
    for (flag, page) in [("--page-offset", true), ("--article-offset", false)] {
        if let Some(i) = args.iter().position(|a| a == flag) {
            let offset: f32 = args.get(i + 1).ok_or("offset value required")?.parse()?;
            if !offset.is_finite() || offset > 0.0 {
                return Err("offset must be finite and <=0".into());
            }
            let owner = if page {
                let content = app.world().resource::<Demo>().unwrap().content;
                app.world().get::<Parent>(content).unwrap().entity
            } else {
                article
            };
            app.world_mut().get_mut::<Scroll>(owner).unwrap().offset[1] = offset;
            app.update();
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let scale = if args.iter().any(|a| a == "--scale-1") {
            1.0
        } else {
            2.0
        };
        app.world_mut().insert_resource(Viewport::new(W, H));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image = exporter.render_frame(
            Some(app.world()),
            &frame,
            (W * scale) as u32,
            (H * scale) as u32,
            scale,
        )?;
        std::fs::write(
            args.get(i + 1).ok_or("--capture requires path")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Appearance / Glass settings".into(),
            size: LogicalSize::new(W, WINDOW_H),
            min_size: Some(LogicalSize::new(W, 520.0)),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
