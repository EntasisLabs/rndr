//! Two independently owned controls share a smooth composed optical surface.
use optical_material::RoundedGeometry as GlassSurface;
use rndr_core::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path, Stroke, TextSource};
fn absolute(w: &mut World, parent: Entity, r: Rect) -> Entity {
    let e = w.spawn((
        Layout {
            width: Size::Px(r.w),
            height: Size::Px(r.h),
            ..Layout::column()
        },
        Absolute {
            left: Some(r.x),
            top: Some(r.y),
            ..Default::default()
        },
    ));
    set_parent(w, e, parent);
    e
}
fn button(
    w: &mut World,
    parent: Entity,
    r: Rect,
    name: &str,
    handler: fn(&mut World, Entity),
) -> Entity {
    let e = absolute(w, parent, r);
    w.insert(e, Button::new(name));
    w.insert(e, Focusable);
    w.insert(e, ReleaseActivation);
    w.insert(e, ActivationHandler(handler));
    w.insert(
        e,
        Semantics {
            name: Some(name.into()),
            ..Default::default()
        },
    );
    e
}
const W: f32 = 760.;
const H: f32 = 600.;
const SHAPES: [GlassSurface; 2] = [
    GlassSurface::new(170., 280., 180., 110., 36.),
    GlassSurface::new(410., 280., 180., 110., 36.),
];
struct Lab {
    state: rndr::SharedOpticalScene,
    nodes: [Entity; 2],
    effect: Entity,
    joined: bool,
    selected: [bool; 2],
    progress: f32,
    target: f32,
    pulse: optical_material::MaterialPulse,
    reduced: bool,
    mode: f32,
    light: bool,
}
impl Component for Lab {}
fn activate(w: &mut World, e: Entity) {
    let l = w.resource_mut::<Lab>().unwrap();
    if let Some(i) = l.nodes.iter().position(|n| *n == e) {
        l.selected[i] = !l.selected[i];
        l.pulse.trigger(l.reduced);
    }
}
fn update(w: &mut World) {
    let keys = w
        .resource::<Input>()
        .map(|i| i.keys.clone())
        .unwrap_or_default();
    let dt = w
        .resource::<Time>()
        .map_or(0., |t| t.delta.as_secs_f32())
        .clamp(0., 0.05);
    let system_reduced = system_appearance(w).reduced_motion;
    let l = w.resource_mut::<Lab>().unwrap();
    for k in keys {
        if k.released || k.repeat {
            continue;
        }
        match k.logical {
            LogicalKey::Named(NamedKey::F(2)) => {
                l.joined = !l.joined;
                l.target = if l.joined { 1. } else { 0. };
            }
            LogicalKey::Named(NamedKey::F(3)) => {
                l.reduced = !l.reduced;
            }
            LogicalKey::Named(NamedKey::F(4)) => {
                l.light = !l.light;
                l.state.lock().unwrap().material.light.direction[0] =
                    if l.light { 0.8 } else { -0.8 };
            }
            LogicalKey::Named(NamedKey::F(5)) => {
                let mut s = l.state.lock().unwrap();
                s.material = if s.material.roughness < 0.5 {
                    optical_material::OpticalMaterial::acrylic()
                } else {
                    Default::default()
                };
            }
            LogicalKey::Named(NamedKey::F(6)) => {
                l.mode = if l.mode == 0. { 1. } else { 0. };
            }
            LogicalKey::Named(NamedKey::F(7)) => {
                l.mode = if l.mode == 2. { 1. } else { 2. };
            }
            LogicalKey::Named(NamedKey::F(8)) => {
                l.mode = if l.mode < 0. { 1. } else { -1. };
            }
            LogicalKey::Named(NamedKey::F(9)) => {
                let mut s = l.state.lock().unwrap();
                s.opaque = !s.opaque;
            }
            _ => {}
        }
    }
    let reduced = l.reduced || system_reduced;
    if reduced {
        l.progress = l.target;
    } else {
        let step = dt / 0.6;
        l.progress += (l.target - l.progress).clamp(-step, step);
    }
    let a = l.progress * l.progress * (3. - 2. * l.progress);
    let pulse = l.pulse.advance(dt, reduced);
    {
        let mut s = l.state.lock().unwrap();
        s.group_width = 24.;
        s.offsets[0][0] = a * 42.;
        s.offsets[1][0] = -a * 42.;
        s.pulse = pulse;
    }
    let nodes = l.nodes;
    let effect = l.effect;
    let selected = l.selected;
    let mut slot = EffectSlot::new(1)
        .with_backdrop()
        .with_data([0.55, 0., 1., l.mode]);
    slot.animated = l.progress != l.target || l.pulse.active();
    if l.mode < 0. {
        slot.backdrop = false;
    }
    for (i, e) in nodes.into_iter().enumerate() {
        let x = SHAPES[i].rect.x + if i == 0 { a * 42. } else { -a * 42. };
        w.insert(
            e,
            Absolute {
                left: Some(x),
                top: Some(280.),
                ..Default::default()
            },
        );
        w.insert(
            e,
            SelectionAccess {
                role: AccessRole::Button,
                checked: Some(selected[i]),
                expanded: None,
                multiselect: false,
                controls: None,
                labelled_by: None,
                active_descendant: None,
            },
        );
    }
    w.insert(effect, slot);
    if std::env::var_os("RNDR_LAB_PROBE").is_some() {
        let l = w.resource::<Lab>().unwrap();
        eprintln!(
            "lab progress={:.4} target={} selected={:?} reduced={} mode={} animated={} stats={:?}",
            l.progress,
            l.target,
            l.selected,
            reduced,
            l.mode,
            slot.animated,
            l.state.lock().unwrap().stats
        );
    }
}
fn text(c: &mut Canvas, w: &World, p: [f32; 2], s: impl Into<String>, size: f32) {
    c.text(
        w,
        TextSource {
            text: s.into(),
            style: TextStyle {
                size,
                ..Default::default()
            },
            origin: p,
            color: Color::rgb(0.08, 0.10, 0.15),
            max_width: 700.,
            spans: vec![],
        },
    );
}
struct Backdrop;
impl CanvasPainter for Backdrop {
    fn paint(&self, w: &World, c: &mut Canvas) {
        c.fill(
            Path::round_rect(
                Rect {
                    x: 0.,
                    y: 0.,
                    w: W,
                    h: H,
                },
                0.,
            ),
            Color::rgb(0.91, 0.94, 0.96),
            FillRule::NonZero,
        );
        text(
            c,
            w,
            [40., 28.],
            "Shared optical material / continuity",
            26.,
        );
        text(
            c,
            w,
            [40., 76.],
            "F2 join / separate · F3 reduced motion · F4 move light",
            15.,
        );
        text(
            c,
            w,
            [40., 103.],
            "F5 glass / acrylic · F6 baseline · F7 matched · F8 off · F9 opaque",
            14.,
        );
        text(
            c,
            w,
            [40., 132.],
            "Tab between the two independent buttons; Enter / Space activates each.",
            14.,
        );
        for i in 0..13 {
            text(
                c,
                w,
                [45., 195. + i as f32 * 23.],
                "Geometry carries light. Each participant retains its own input and focus.",
                15.,
            );
        }
    }
}
struct Foreground;
impl CanvasPainter for Foreground {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let l = w.resource::<Lab>().unwrap();
        for (i, e) in l.nodes.into_iter().enumerate() {
            let r = w.get::<Rect>(e).copied().unwrap_or_default();
            text(
                c,
                w,
                [r.x + 26., r.y + 32.],
                format!(
                    "{} · {}",
                    if i == 0 { "One" } else { "Two" },
                    if l.selected[i] { "on" } else { "off" }
                ),
                19.,
            );
            if w.resource::<Focus>().and_then(|f| f.entity) == Some(e) {
                c.stroke(
                    Path::round_rect(
                        Rect {
                            x: r.x + 5.,
                            y: r.y + 5.,
                            w: r.w - 10.,
                            h: r.h - 10.,
                        },
                        30.,
                    ),
                    Color::rgb(0.12, 0.36, 0.9),
                    Stroke::solid(2.),
                );
            }
        }
    }
}
fn build() -> App {
    let mut app = App::new();
    app.add_plugin(GenericInteraction);
    #[cfg(feature = "parley")]
    app.world_mut()
        .insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
            rndr::ParleyText::bundled(),
        ));
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    let root = w.spawn((
        Layout {
            width: Size::Px(W),
            height: Size::Px(H),
            ..Layout::column()
        },
        SurfaceSlot { id: 1 },
    ));
    let effect = absolute(
        w,
        root,
        Rect {
            x: 0.,
            y: 0.,
            w: W,
            h: H,
        },
    );
    w.insert(effect, EffectSlot::new(1).with_backdrop());
    let fg = absolute(
        w,
        effect,
        Rect {
            x: 0.,
            y: 0.,
            w: W,
            h: H,
        },
    );
    w.insert(fg, SurfaceSlot { id: 2 });
    let nodes = [
        button(
            w,
            fg,
            SHAPES[0].rect,
            "Independent participant one",
            activate,
        ),
        button(
            w,
            fg,
            SHAPES[1].rect,
            "Independent participant two",
            activate,
        ),
    ];
    let state: rndr::SharedOpticalScene = Default::default();
    let mut shader = rndr::OpticalMaterialEffect::new(SHAPES.to_vec());
    shader.state = state.clone();
    let mut effects = rndr::GpuEffects::new();
    effects.insert(1, shader);
    w.insert_resource(effects);
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Backdrop);
    registry.insert(2, Foreground);
    w.insert_resource(registry);
    w.insert_resource(Lab {
        state,
        nodes,
        effect,
        joined: false,
        selected: [false; 2],
        progress: 0.,
        target: 0.,
        pulse: Default::default(),
        reduced: false,
        mode: 1.,
        light: false,
    });
    if std::env::var_os("RNDR_LAB_PROBE").is_some() {
        w.insert_resource(FrameTimings::new(1024));
    }
    app.add_system(Schedule::Update, update);
    app
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    {
        let l = app.world_mut().resource_mut::<Lab>().unwrap();
        if args.iter().any(|a| a == "--joined") {
            l.progress = 1.;
            l.target = 1.;
            l.joined = true;
        }
        l.reduced = args.iter().any(|a| a == "--reduced-motion");
    }
    app.update();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        let mut exporter = rndr::Exporter::new()?;
        let scale = if args.iter().any(|a| a == "--scale-1") {
            1.
        } else {
            2.
        };
        let frame = rndr_paint::frame(&mut app);
        let image = exporter.render_frame(
            Some(app.world()),
            &frame,
            (W * scale) as u32,
            (H * scale) as u32,
            scale,
        )?;
        std::fs::write(
            args.get(i + 1).ok_or("capture path required")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — shared optical material lab".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouping_retains_independent_nodes_focus_and_settles() {
        let mut app = build();
        app.update();
        let nodes = app.world().resource::<Lab>().unwrap().nodes;
        assert_ne!(nodes[0], nodes[1]);
        for e in nodes {
            request_focus(app.world_mut(), e);
            assert_eq!(app.world().resource::<Focus>().unwrap().entity, Some(e));
            activate(app.world_mut(), e);
        }
        {
            let l = app.world_mut().resource_mut::<Lab>().unwrap();
            l.reduced = true;
            l.target = 1.;
        }
        app.update();
        let l = app.world().resource::<Lab>().unwrap();
        assert_eq!(l.selected, [true; 2]);
        assert_eq!(l.progress, 1.);
        assert!(!effects_animating(app.world()));
        assert_eq!(
            app.world()
                .get::<Semantics>(nodes[0])
                .unwrap()
                .name
                .as_deref(),
            Some("Independent participant one")
        );
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;
    struct Uniform;
    impl CanvasPainter for Uniform {
        fn paint(&self, _: &World, c: &mut Canvas) {
            c.fill(
                Path::round_rect(
                    Rect {
                        x: 0.,
                        y: 0.,
                        w: W,
                        h: H,
                    },
                    0.,
                ),
                Color::rgb(0.35, 0.5, 0.65),
                FillRule::NonZero,
            );
        }
    }
    #[test]
    #[ignore = "real GPU smooth grouping continuity at 1x/2x"]
    fn gpu_group_has_no_internal_seam_and_connects_separates() {
        let mut app = build();
        let mut registry = CanvasRegistry::new();
        registry.insert(1, Uniform);
        app.world_mut().insert_resource(registry);
        let mut exporter = rndr::Exporter::new().expect("GPU required");
        for scale in [1., 2.] {
            let mut images = vec![];
            for progress in [0., 0.25, 0.5, 0.75, 1.] {
                {
                    let l = app.world_mut().resource_mut::<Lab>().unwrap();
                    l.progress = progress;
                    l.target = progress;
                    l.reduced = true;
                }
                app.update();
                let frame = rndr_paint::frame(&mut app);
                let image = exporter
                    .render_frame(
                        Some(app.world()),
                        &frame,
                        (W * scale) as u32,
                        (H * scale) as u32,
                        scale,
                    )
                    .unwrap();
                let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../local-captures/shared-material");
                std::fs::create_dir_all(&out).unwrap();
                std::fs::write(
                    out.join(format!("group-{progress}-{scale}x.png")),
                    rndr::encode_png(&image).unwrap(),
                )
                .unwrap();
                images.push(image);
            }
            let image = images.last().unwrap();
            let at = |im: &rndr::RgbaImage, x: f32, y: f32| {
                let i = (((y * scale) as u32 * im.width + (x * scale) as u32) * 4) as usize;
                im.rgba[i..i + 3].to_vec()
            };
            assert_ne!(
                at(&images[0], 380., 345.),
                at(image, 380., 345.),
                "gap must become a material bridge"
            );
            let center = at(image, 380., 345.);
            for x in 354..406 {
                let pixel = at(image, x as f32, 345.);
                for c in 0..3 {
                    assert!(
                        pixel[c].abs_diff(center[c]) <= 1,
                        "internal rim at {x}, {scale}x"
                    );
                }
            }
            {
                let l = app.world_mut().resource_mut::<Lab>().unwrap();
                l.progress = 0.;
                l.target = 0.;
            }
            app.update();
            let frame = rndr_paint::frame(&mut app);
            let separate = exporter
                .render_frame(
                    Some(app.world()),
                    &frame,
                    (W * scale) as u32,
                    (H * scale) as u32,
                    scale,
                )
                .unwrap();
            assert_eq!(
                separate.rgba, images[0].rgba,
                "separation must be reversible without cached seams"
            );
        }
    }
}

#[cfg(test)]
mod system_reduced_tests {
    use super::*;
    #[test]
    fn injected_system_reduced_motion_snaps_native_and_optical_geometry_together() {
        let mut app = build();
        app.update();
        let nodes = app.world().resource::<Lab>().unwrap().nodes;
        {
            let l = app.world_mut().resource_mut::<Lab>().unwrap();
            l.target = 1.;
            l.pulse.trigger(false);
        }
        publish_system_appearance(
            app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..Default::default()
            },
        );
        app.update();
        let l = app.world().resource::<Lab>().unwrap();
        assert_eq!(l.progress, 1.);
        assert!(!effects_animating(app.world()));
        let s = l.state.lock().unwrap();
        assert_eq!(s.pulse, 0.);
        for (i, e) in nodes.into_iter().enumerate() {
            let r = app.world().get::<Rect>(e).unwrap();
            assert_eq!(r.x, SHAPES[i].rect.x + s.offsets[i][0]);
        }
    }
}
