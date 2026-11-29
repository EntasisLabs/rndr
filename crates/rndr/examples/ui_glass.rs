//! Put a material on a normal container, then move it over live UI.
use rndr::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path, Stroke, TextSource};

const W: f32 = 780.;
const H: f32 = 540.;
const INK: Color = Color::rgb(0.065, 0.13, 0.21);
const BODY: [f32; 4] = [214., 231., 338., 124.];

struct Demo {
    panel: Entity,
    button: Entity,
    rect: [f32; 4],
    drag: Option<([f32; 2], [f32; 4], bool)>,
    scroll: f32,
    rough: bool,
    matched: bool,
    right_light: bool,
}

fn at(x: f32, y: f32) -> Absolute {
    Absolute {
        left: Some(x),
        top: Some(y),
        ..Default::default()
    }
}
fn sized(w: f32, h: f32) -> Layout {
    Layout {
        width: Size::Px(w),
        height: Size::Px(h),
        ..Layout::row()
    }
}
fn material(d: &Demo) -> Material {
    Material::glass()
        .thickness(8.)
        .bevel(20.)
        .roughness(if d.rough { 0.85 } else { 0.08 })
        .refractive_index(if d.matched { 1. } else { 1.5 })
}
fn light(d: &Demo) -> LightEnvironment {
    LightEnvironment {
        direction: [if d.right_light { 0.86 } else { -0.86 }, -0.23, -0.47],
        exposure: 1.,
    }
}
fn publish(w: &mut World) {
    let d = w.resource::<Demo>().unwrap();
    let (panel, [x, y, width, height], material, light) = (d.panel, d.rect, material(d), light(d));
    w.insert(panel, at(x, y));
    w.insert(panel, sized(width, height));
    w.insert(panel, material);
    w.insert_resource(light);
}
fn move_light(w: &mut World, _: Entity) {
    w.resource_mut::<Demo>().unwrap().right_light ^= true;
    publish(w);
}
fn update(w: &mut World) {
    let Some(input) = w.resource::<Input>() else {
        return;
    };
    let (pointer, scroll, keys) = (input.pointer, input.scroll[1], input.keys.clone());
    let d = w.resource::<Demo>().unwrap();
    let button = w.get::<Rect>(d.button).copied();
    let panel = w.get::<Rect>(d.panel).copied();
    let d = w.resource_mut::<Demo>().unwrap();
    let mut changed = false;
    for key in keys.into_iter().filter(|k| !k.released && !k.repeat) {
        match key.logical {
            LogicalKey::Named(NamedKey::F(2)) => d.matched ^= true,
            LogicalKey::Named(NamedKey::F(3)) => d.rough ^= true,
            LogicalKey::Named(NamedKey::F(4)) => d.right_light ^= true,
            LogicalKey::Named(NamedKey::F(5)) => {
                d.rect = BODY;
                d.scroll = 0.;
            }
            _ => continue,
        }
        changed = true;
    }
    d.scroll = (d.scroll + scroll).rem_euclid(48.);
    if pointer.pressed && pointer.button == PointerButton::Left {
        let [x, y] = pointer.press_at.unwrap_or(pointer.position);
        if let Some(r) = panel.filter(|r| r.contains(x, y)) {
            if !button.is_some_and(|b| b.contains(x, y)) {
                let resize = x >= r.x + r.w - 40. && y >= r.y + r.h - 40.;
                d.drag = Some(([x, y], d.rect, resize));
            }
        }
    }
    if pointer.down {
        if let Some(([x, y], [left, top, width, height], resize)) = d.drag {
            let [px, py] = pointer.position;
            d.rect = if resize {
                [
                    left,
                    top,
                    (width + px - x).clamp(324., (W - left - 34.).max(324.)),
                    (height + py - y).clamp(110., (H - top - 65.).max(110.)),
                ]
            } else {
                [
                    (left + px - x).clamp(34., (W - width - 34.).max(34.)),
                    (top + py - y).clamp(170., (H - height - 65.).max(170.)),
                    width,
                    height,
                ]
            };
            changed = true;
        }
    } else {
        d.drag = None;
    }
    if changed {
        publish(w);
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
fn fill(c: &mut Canvas, r: Rect, color: Color) {
    c.fill(Path::round_rect(r, 0.), color, FillRule::NonZero);
}
fn text(c: &mut Canvas, w: &World, x: f32, y: f32, value: &str, size: f32, color: Color) {
    c.text(
        w,
        TextSource {
            text: value.into(),
            style: TextStyle {
                size,
                ..Default::default()
            },
            origin: [x, y],
            color,
            max_width: W - x,
            spans: vec![],
        },
    );
}
struct Field;
impl CanvasPainter for Field {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let d = w.resource::<Demo>().unwrap();
        fill(c, rect(0., 0., W, H), Color::rgb(0.94, 0.96, 0.98));
        // Three broad colors give transmission context without relying on a tint.
        for (i, color) in [
            Color::rgb(0.66, 0.90, 0.92),
            Color::rgb(0.78, 0.87, 0.98),
            Color::rgb(0.88, 0.83, 0.96),
        ]
        .into_iter()
        .enumerate()
        {
            fill(c, rect(32. + i as f32 * 239., 140., 239., 343.), color);
        }
        for i in 0..27 {
            let x = -210. + i as f32 * 36. + d.scroll * 0.5;
            let mut line = Path::builder();
            line.move_to([x, 140.]).line_to([x + 256., 483.]);
            c.stroke(
                line.build(),
                Color::rgb(0.25, 0.47, 0.57),
                Stroke {
                    width: if i % 4 == 0 { 1.5 } else { 0.75 },
                    ..Default::default()
                },
            );
        }
        // Clean margins also crop the chart lines.
        fill(c, rect(0., 140., 32., 343.), Color::rgb(0.94, 0.96, 0.98));
        fill(c, rect(749., 140., 31., 343.), Color::rgb(0.94, 0.96, 0.98));
        for i in 0..6 {
            let y = 151. + (i as f32 * 48. + d.scroll).rem_euclid(288.);
            for x in [63., 282., 524.] {
                text(c, w, x, y, "NORTH   /   47.61°", 13., INK);
            }
        }
        text(c, w, 32., 22., "RNDR  /  MATERIALS", 13., INK);
        text(c, w, 32., 49., "Glass on a normal UI node", 30., INK);
        text(
            c,
            w,
            32.,
            96.,
            "Scroll the field   ·   Drag the glass   ·   Drag its bottom-right corner to resize",
            15.,
            INK,
        );
        let mode = if d.matched {
            "INDEX MATCHED  /  IOR 1.00"
        } else if d.rough {
            "FROSTED  /  IOR 1.50"
        } else {
            "CLEAR GLASS  /  IOR 1.50"
        };
        text(c, w, 32., 498., mode, 13., INK);
        text(
            c,
            w,
            365.,
            498.,
            "F2  Index    F3  Roughness    F4  Light    F5  Reset",
            13.,
            INK,
        );
    }
}

fn build() -> App {
    let mut app = App::new();
    app.add_plugin(GenericInteraction);
    let w = app.world_mut();
    w.insert_resource(Viewport::new(W, H));
    #[cfg(feature = "parley")]
    w.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
        rndr::ParleyText::bundled(),
    ));
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Field);
    w.insert_resource(registry);
    let root = w.spawn((sized(W, H), SurfaceSlot { id: 1 }));
    let panel = w.spawn((
        sized(BODY[2], BODY[3]),
        at(BODY[0], BODY[1]),
        Radius(31.),
        ClipRounded::radius(31.),
        Material::glass(),
    ));
    set_parent(w, panel, root);
    let label = w.spawn((
        sized(200., 32.),
        at(24., 45.),
        Label::new("Glass panel").with_color(INK),
        TextStyle {
            size: 22.,
            ..Default::default()
        },
    ));
    set_parent(w, label, panel);
    let button = w.spawn((
        sized(96., 34.),
        Absolute {
            right: Some(24.),
            top: Some(45.),
            ..Default::default()
        },
        Radius(17.),
        Color::rgb(0.92, 0.96, 1.),
        Button::new("Move light"),
    ));
    w.insert(button, Focusable);
    w.insert(button, ReleaseActivation);
    w.insert(button, ActivationHandler(move_light));
    let caption = w.spawn((
        sized(92., 34.),
        at(4., 0.),
        Label::new("Move light").with_color(INK),
        TextStyle {
            size: 14.,
            ..Default::default()
        },
    ));
    set_parent(w, caption, button);
    set_parent(w, button, panel);
    w.insert_resource(Demo {
        panel,
        button,
        rect: BODY,
        drag: None,
        scroll: 0.,
        rough: false,
        matched: false,
        right_light: false,
    });
    publish(w);
    app.add_system(Schedule::Update, update);
    app
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = build();
    let d = app.world_mut().resource_mut::<Demo>().unwrap();
    d.rough = args.iter().any(|a| a == "--rough");
    d.matched = args.iter().any(|a| a == "--matched");
    d.right_light = args.iter().any(|a| a == "--right-light");
    publish(app.world_mut());
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        app.update();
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
            title: "RNDR — Glass material".into(),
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
    use rndr_paint::Op;

    #[test]
    fn normal_layout_projects_material_before_the_controls() {
        let mut app = build();
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let (i, placed, surface) = frame
            .draws
            .iter()
            .enumerate()
            .find_map(|(i, p)| {
                if let Op::Material(op) = &p.op {
                    Some((i, p, op.clone()))
                } else {
                    None
                }
            })
            .expect("ordinary node projects a glass surface");
        assert_eq!(
            surface.geometry.rect,
            rect(BODY[0], BODY[1], BODY[2], BODY[3])
        );
        assert_eq!(surface.geometry.radius, 31.);
        assert!(frame.draws[..i].iter().any(|p| matches!(p.op, Op::Path(_))));
        assert!(frame.quads.len() > placed.z as usize);
        assert!(!frame
            .draws
            .iter()
            .any(|p| matches!(p.op, Op::EffectSlot(_))));
        let panel = app.world().resource::<Demo>().unwrap().panel;
        move_light(app.world_mut(), panel);
        app.world_mut().resource_mut::<Demo>().unwrap().rect = [137., 194., 390., 161.];
        publish(app.world_mut());
        app.update();
        let shifted = rndr_paint::frame(&mut app)
            .draws
            .into_iter()
            .find_map(|p| {
                if let Op::Material(op) = p.op {
                    Some(op)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(shifted.geometry.rect, rect(137., 194., 390., 161.));
        assert!(shifted.optics.light.direction[0] > 0.);
    }

    #[test]
    #[ignore = "requires a real GPU for renderer readback"]
    fn glass_pixels_index_scatter_and_light() {
        let mut app = build();
        let mut gpu = rndr::Exporter::new().expect("GPU required");
        let panel = app.world().resource::<Demo>().unwrap().panel;
        for scale in [1., 2.] {
            let mut render = |index, roughness, exposure, enabled| {
                let w = app.world_mut();
                if enabled {
                    w.insert(
                        panel,
                        Material::glass()
                            .bevel(20.)
                            .refractive_index(index)
                            .roughness(roughness),
                    );
                } else {
                    w.remove::<Material>(panel);
                }
                w.insert_resource(LightEnvironment {
                    exposure,
                    ..light(w.resource::<Demo>().unwrap())
                });
                app.update();
                let frame = rndr_paint::frame(&mut app);
                gpu.render_frame(
                    Some(app.world()),
                    &frame,
                    (W * scale) as u32,
                    (H * scale) as u32,
                    scale,
                )
                .unwrap()
                .rgba
            };
            let plain = render(1., 0., 0., false);
            let matched = render(1., 0., 0., true);
            let glass = render(1.5, 0., 0., true);
            let rough = render(1.5, 0.85, 0., true);
            let lit = render(1.5, 0., 1., true);
            let rgb = |rgba: &[u8], x, y| {
                let i = ((y * (W * scale) as usize + x) * 4) as usize;
                [rgba[i], rgba[i + 1], rgba[i + 2]]
            };
            let reach = Material::glass().bevel(20.).resolve(None).shadow_reach();
            let shadow = rect(
                BODY[0] - reach,
                BODY[1] - reach,
                BODY[2] + 2. * reach,
                BODY[3] + 2. * reach,
            );
            let mut shadowed = 0;
            let mut bent = 0;
            let mut scattered = 0;
            let mut reflected = 0;
            let mut polished_contrast = 0u32;
            let mut rough_contrast = 0u32;
            for y in 0..(H * scale) as usize {
                for x in 0..(W * scale) as usize {
                    let p = rgb(&plain, x, y);
                    let m = rgb(&matched, x, y);
                    let g = rgb(&glass, x, y);
                    let r = rgb(&rough, x, y);
                    let l = rgb(&lit, x, y);
                    assert!(
                        p[0].abs_diff(m[0]) <= 1
                            && p[1].abs_diff(m[1]) <= 1
                            && p[2].abs_diff(m[2]) <= 1,
                        "index match should preserve the scene at {x},{y} ({p:?} vs {m:?})"
                    );
                    let (px, py) = (x as f32 / scale, y as f32 / scale);
                    let extent = rect(BODY[0] - 1., BODY[1] - 1., BODY[2] + 2., BODY[3] + 2.);
                    if !extent.contains(px, py) {
                        // Unlit glass casts no shadow; lit glass may only darken
                        // the backdrop, and only within its shadow's reach.
                        assert_eq!(g, p);
                        assert_eq!(r, p);
                        if shadow.contains(px, py) {
                            assert!(l.iter().zip(p).all(|(l, p)| *l <= p), "{x},{y}");
                            shadowed += usize::from(l != p);
                        } else {
                            assert_eq!(l, p);
                        }
                    } else if py < BODY[1] + 18. {
                        bent += usize::from(g[0].abs_diff(p[0]) > 25);
                        reflected += usize::from(l[0].abs_diff(g[0]) > 5);
                    }
                    if rect(310., 329., 160., 10.).contains(px, py) {
                        scattered += usize::from(r[0].abs_diff(g[0]) > 5);
                        polished_contrast += u32::from(g[0].abs_diff(rgb(&glass, x + 1, y)[0]));
                        rough_contrast += u32::from(r[0].abs_diff(rgb(&rough, x + 1, y)[0]));
                    }
                    if rect(464., 284., 42., 13.).contains(px, py) {
                        assert_eq!(g, r, "opaque control interior stays sharp");
                    }
                }
            }
            assert!(
                bent > 100 && reflected > 100 && scattered > 100,
                "scale={scale}: bend={bent}, reflect={reflected}, scatter={scattered}"
            );
            assert!(
                shadowed > 100,
                "scale={scale}: lit glass must cast a shadow"
            );
            assert!(
                rough_contrast < polished_contrast / 2,
                "roughness should attenuate fine background contrast"
            );
        }
    }

    #[test]
    #[ignore = "requires a real GPU for renderer readback"]
    fn glass_parity_presence_dispersion_dome_and_corners() {
        let mut app = build();
        let mut gpu = rndr::Exporter::new().expect("GPU required");
        let panel = app.world().resource::<Demo>().unwrap().panel;
        let scale = 2.;
        let mut render = |material: Option<Material>, smoothing: f32| {
            let w = app.world_mut();
            match material {
                Some(m) => w.insert(panel, m),
                None => {
                    w.remove::<Material>(panel);
                }
            }
            w.insert(panel, CornerSmoothing(smoothing));
            app.update();
            let frame = rndr_paint::frame(&mut app);
            gpu.render_frame(
                Some(app.world()),
                &frame,
                (W * scale) as u32,
                (H * scale) as u32,
                scale,
            )
            .unwrap()
            .rgba
        };
        let glass = || Material::glass().bevel(20.);
        let plain = render(None, 0.);
        let absent = render(Some(glass().presence(0.)), 0.);
        let half = render(Some(glass().presence(0.5)), 0.);
        let clear = render(Some(glass()), 0.);
        let split = render(Some(glass().dispersion(0.1)), 0.);
        let domed = render(Some(glass().dome(12.)), 0.);
        let squircle = render(Some(glass()), 1.);
        let differs = |a: &[u8], b: &[u8], channel: usize| {
            a.chunks_exact(4)
                .zip(b.chunks_exact(4))
                .filter(|(a, b)| a[channel] != b[channel])
                .count()
        };
        let moved = (0..3).map(|c| differs(&plain, &absent, c)).sum::<usize>();
        assert_eq!(moved, 0, "presence 0 leaves the backdrop untouched");
        assert!(differs(&half, &clear, 0) > 1000 && differs(&half, &plain, 0) > 1000);
        // Dispersion bends red and blue about the unchanged green path.
        assert_eq!(differs(&split, &clear, 1), 0);
        assert!(differs(&split, &clear, 0) > 100 && differs(&split, &clear, 2) > 100);
        // A dome lenses the interior, far from the bevel, too.
        let (cx, cy) = (BODY[0] + BODY[2] * 0.3, BODY[1] + BODY[3] * 0.5);
        let mut interior = 0;
        for y in ((cy - 20.) * scale) as usize..((cy + 20.) * scale) as usize {
            for x in ((cx - 40.) * scale) as usize..((cx + 40.) * scale) as usize {
                let i = (y * (W * scale) as usize + x) * 4;
                interior += usize::from(domed[i..i + 3] != clear[i..i + 3]);
            }
        }
        assert!(interior > 500, "dome lensing inside: {interior}");
        // Continuous corners change only the corner regions of the slab.
        let corner = rect(BODY[0] - 2., BODY[1] - 2., 40., 40.);
        let mut at_corner = 0;
        for (i, (a, b)) in squircle
            .chunks_exact(4)
            .zip(clear.chunks_exact(4))
            .enumerate()
        {
            if a != b {
                let x = (i % (W * scale) as usize) as f32 / scale;
                let y = (i / (W * scale) as usize) as f32 / scale;
                at_corner += usize::from(corner.contains(x, y));
            }
        }
        assert!(at_corner > 50, "squircle corner differs: {at_corner}");
    }
}
