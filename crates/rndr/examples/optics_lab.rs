//! Native CPU-ray / RNDR-vector optics proof. See optics_lab/README.md.
#[path = "optics_lab/bench.rs"]
mod bench;
#[path = "optics_lab/glass.rs"]
mod glass;
#[path = "optics_lab/lens.rs"]
mod lens;
#[path = "optics_lab/math.rs"]
mod math;
use math::{End, V};
use rndr_core::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path, Stroke, TextSource};
const W: f32 = 1100.0;
const H: f32 = 740.0;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Experiment {
    #[default]
    Prism,
    Interface,
    Lens,
    Glass,
}
#[derive(Clone, Debug, PartialEq)]
struct Lab {
    experiment: Experiment,
    bench: bench::Bench,
    lens: lens::Lens,
    glass: glass::Glass,
    angle: f64,
    dispersion: bool,
    matched: bool,
    slab: bool,
    debug: bool,
    drag: Option<(f32, f64)>,
}
impl Default for Lab {
    fn default() -> Self {
        Self {
            experiment: Experiment::Prism,
            bench: bench::Bench::default(),
            lens: lens::Lens::default(),
            glass: glass::Glass::default(),
            angle: 0.0,
            dispersion: true,
            matched: false,
            slab: false,
            debug: false,
            drag: None,
        }
    }
}
fn navigate(world: &mut World) {
    let input = world.resource::<Input>().cloned().unwrap_or_default();
    let lab = world.resource_mut::<Lab>().unwrap();
    for key in input.keys.iter().filter(|k| {
        !k.released && !k.repeat && !k.synthetic && !k.modifiers.command() && !k.modifiers.alt
    }) {
        if let LogicalKey::Character(s) = &key.logical {
            let ch = s.to_ascii_lowercase();
            match ch {
                '1' => {
                    lab.glass.release();
                    lab.experiment = Experiment::Prism;
                    lab.drag = None;
                    lab.bench.release();
                    lab.lens.release();
                }
                '2' => {
                    lab.glass.release();
                    lab.experiment = Experiment::Interface;
                    lab.drag = None;
                    lab.bench.release();
                    lab.lens.release();
                }
                '3' => {
                    lab.glass.release();
                    lab.experiment = Experiment::Lens;
                    lab.drag = None;
                    lab.bench.release();
                    lab.lens.release();
                }
                '4' => {
                    lab.glass.release();
                    lab.experiment = Experiment::Glass;
                    lab.drag = None;
                    lab.bench.release();
                    lab.lens.release();
                }
                _ => {}
            }
            if lab.experiment != Experiment::Glass {
                lab.glass.release();
            }
            if lab.experiment == Experiment::Glass {
                lab.glass.key(ch);
                continue;
            }
            if lab.experiment == Experiment::Lens {
                lab.lens.key(ch);
                continue;
            }
            if lab.experiment == Experiment::Interface {
                lab.bench.key(ch);
                continue;
            }
            match ch {
                'd' => lab.dispersion = !lab.dispersion,
                'i' => lab.matched = !lab.matched,
                's' => lab.slab = !lab.slab,
                'n' => lab.debug = !lab.debug,
                'r' => {
                    let bench = lab.bench.clone();
                    let lens = lab.lens.clone();
                    let glass = lab.glass.clone();
                    *lab = Lab::default();
                    lab.bench = bench;
                    lab.lens = lens;
                    lab.glass = glass;
                }
                _ => {}
            }
        }
    }
    if input.pointer.pressed && input.pointer.button == PointerButton::Left {
        if let Some([x, y]) = input.pointer.press_at {
            if (20.0..=54.0).contains(&y) {
                let choice = if (420.0..=555.0).contains(&x) {
                    Some(Experiment::Prism)
                } else if (565.0..=740.0).contains(&x) {
                    Some(Experiment::Interface)
                } else if (750.0..=880.0).contains(&x) {
                    Some(Experiment::Lens)
                } else if (890.0..=1070.0).contains(&x) {
                    Some(Experiment::Glass)
                } else {
                    None
                };
                if let Some(choice) = choice {
                    lab.glass.release();
                    lab.experiment = choice;
                    lab.drag = None;
                    lab.bench.release();
                    lab.lens.release();
                }
            }
        }
    }
    if lab.experiment != Experiment::Lens {
        lab.lens.release();
    }
    if lab.experiment == Experiment::Lens {
        lab.lens.pointer(&input);
    }
    if lab.experiment == Experiment::Glass {
        lab.glass.pointer(&input);
    } else {
        lab.glass.release();
    }
    let data = [
        lab.lens.center[0],
        lab.lens.center[1],
        if lab.lens.matched { 1.0 } else { 1.5 },
        0.0,
    ];
    let active = lab.experiment == Experiment::Lens;
    let entity = world.resource::<lens::Slot>().unwrap().0;
    if active {
        world.remove::<Hidden>(entity);
        world.insert(entity, EffectSlot::new(3).with_backdrop().with_data(data));
    } else {
        world.insert(entity, Hidden);
    }
    glass::sync(world);
    let lab = world.resource_mut::<Lab>().unwrap();
    if lab.experiment == Experiment::Lens || lab.experiment == Experiment::Glass {
        return;
    }
    if lab.experiment == Experiment::Interface {
        lab.bench.pointer(&input);
        return;
    }
    // press_at is an edge, not persistent contact state. Keep the anchor until
    // release; mapping a pointer delta avoids snapping on press.
    if input.pointer.pressed
        && input.pointer.press_at.is_some_and(|p| p[1] > 100.0)
        && input.pointer.button == PointerButton::Left
    {
        lab.drag = Some((input.pointer.press_at.unwrap()[0], lab.angle));
    }
    if input.pointer.down {
        if let Some((x, angle)) = lab.drag {
            lab.angle = (angle + (input.pointer.position[0] - x) as f64 / 420.0).clamp(-0.7, 0.7);
        }
    } else {
        lab.drag = None;
    }
}
fn line(c: &mut Canvas, a: V, b: V, color: Color, width: f32) {
    c.stroke(Path::line(a.xy(), b.xy()), color, Stroke::solid(width));
}
fn text(c: &mut Canvas, w: &World, x: f32, y: f32, size: f32, s: impl Into<String>) {
    c.text(
        w,
        TextSource {
            text: s.into(),
            style: TextStyle {
                size,
                ..Default::default()
            },
            spans: vec![],
            max_width: 1060.0,
            origin: [x, y],
            color: Color::rgb(0.82, 0.87, 0.94),
        },
    );
}
struct Painter;
impl CanvasPainter for Painter {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let lab = w.resource::<Lab>().unwrap();
        let muted = Color::rgb(0.23, 0.31, 0.40);
        c.fill(
            Path::polygon(&[[0.0, 0.0], [W, 0.0], [W, H], [0.0, H]]),
            Color::rgb(0.025, 0.04, 0.065),
            FillRule::NonZero,
        );
        text(c, w, 30.0, 20.0, 28.0, "RNDR / OPTICS LAB");
        for (x, width, mode, label) in [
            (420.0, 135.0, Experiment::Prism, "1  Prism"),
            (565.0, 175.0, Experiment::Interface, "2  Interface"),
            (750.0, 130.0, Experiment::Lens, "3  Lens"),
            (890.0, 180.0, Experiment::Glass, "4  Glass Bench"),
        ] {
            c.fill(
                Path::polygon(&[[x, 20.0], [x + width, 20.0], [x + width, 54.0], [x, 54.0]]),
                if lab.experiment == mode {
                    Color::rgb(0.14, 0.28, 0.36)
                } else {
                    Color::rgb(0.06, 0.10, 0.14)
                },
                FillRule::NonZero,
            );
            text(c, w, x + 12.0, 25.0, 19.0, label);
        }
        if lab.experiment == Experiment::Glass {
            glass::paint(c, w, &lab.glass);
            return;
        }
        if lab.experiment == Experiment::Lens {
            lens::paint(c, w, &lab.lens);
            return;
        }
        if lab.experiment == Experiment::Interface {
            bench::paint(c, w, &lab.bench);
            return;
        }
        text(c,w,30.0,62.0,15.0,"Drag horizontally to rotate   ·   D dispersion   I index match   S slab   N normals   R reset");
        for x in (60..1000).step_by(40) {
            line(
                c,
                V(x as f64, 110.0),
                V(x as f64, 655.0),
                Color::rgb(0.05, 0.075, 0.10),
                0.7,
            );
        }
        for y in (120..660).step_by(40) {
            line(
                c,
                V(40.0, y as f64),
                V(1010.0, y as f64),
                Color::rgb(0.05, 0.075, 0.10),
                0.7,
            );
        }
        let poly = math::shape(lab.slab, lab.angle);
        c.fill_stroke(
            Path::polygon(&poly.iter().map(|p| p.xy()).collect::<Vec<_>>()),
            Color::rgba(0.20, 0.42, 0.58, 0.16),
            FillRule::NonZero,
            Color::rgb(0.32, 0.54, 0.67),
            Stroke::solid(1.5),
        );
        line(c, V(900.0, 120.0), V(900.0, 650.0), muted, 2.0);
        text(c, w, 860.0, 100.0, 13.0, "projection");
        text(c, w, 45.0, 242.0, 14.0, "white source");
        let source = V(60.0, 280.0);
        let mut transmitted = 0;
        let mut tir = 0;
        let mut missed = 0;
        let mut invalid = 0;
        // Discrete wavelengths produce discrete geometry, never a rainbow fill.
        for i in 0..27 {
            let nm = 680.0 - i as f64 * 10.0;
            let t = math::trace(
                source,
                V(1.0, 0.0),
                &poly,
                math::ior(nm, lab.dispersion, lab.matched),
            );
            let color = if lab.matched || !lab.dispersion {
                Color::rgb(0.95, 0.96, 1.0)
            } else {
                wavelength_color(nm)
            };
            if t.end == End::Invalid {
                invalid += 1;
            }
            if let Some(entry) = t.entry {
                if i == 0 {
                    line(c, source, entry.point, Color::rgb(0.96, 0.97, 1.0), 4.0);
                }
                if let Some(exit) = t.exit {
                    line(c, entry.point, exit.point, color, 1.2);
                    if let Some(d) = t.outgoing {
                        transmitted += 1;
                        let distance = if d.0 > 1e-6 {
                            (900.0 - exit.point.0) / d.0
                        } else {
                            600.0
                        };
                        let end = exit.point + d * distance.clamp(0.0, 1800.0);
                        line(c, exit.point, end, color, 1.4);
                        if (end.0 - 900.0).abs() < 0.1 && (120.0..650.0).contains(&end.1) {
                            line(c, end - V(0.0, 2.0), end + V(0.0, 2.0), color, 7.0);
                        }
                    } else if t.end == End::TotalInternalReflection {
                        tir += 1;
                        c.stroke(
                            Path::ellipse(exit.point.xy(), [7.0, 7.0]),
                            Color::rgb(1.0, 0.45, 0.2),
                            Stroke::solid(2.0),
                        );
                    }
                    if lab.debug && i == 13 {
                        for h in [entry, exit] {
                            line(
                                c,
                                h.point,
                                h.point + h.normal * 42.0,
                                Color::rgb(0.1, 1.0, 0.75),
                                2.0,
                            );
                            c.fill(
                                Path::ellipse(h.point.xy(), [3.0, 3.0]),
                                Color::rgb(1.0, 1.0, 1.0),
                                FillRule::NonZero,
                            );
                        }
                    }
                }
            } else {
                missed += 1;
                if i == 0 {
                    line(c, source, V(900.0, 280.0), Color::rgb(0.96, 0.97, 1.0), 3.0);
                }
            }
        }
        text(
            c,
            w,
            30.0,
            670.0,
            16.0,
            format!(
                "{}  |  dispersion {}  |  IOR {}  |  rotation {:+.1}°  |  normals {}",
                if lab.slab { "PARALLEL SLAB" } else { "PRISM" },
                if lab.dispersion { "ON" } else { "OFF" },
                if lab.matched {
                    "1.000 (air)"
                } else {
                    "Cauchy flint-like"
                },
                lab.angle.to_degrees(),
                if lab.debug { "ON" } else { "OFF" }
            ),
        );
        text(c,w,30.0,700.0,14.0,format!("27 samples / 420–680 nm   ·   transmitted {transmitted}   TIR {tir} (terminated, orange ring)   miss {missed}   invalid {invalid}"));
    }
}
/// Illustrative display colors only; no claim of spectral colorimetry.
fn wavelength_color(nm: f64) -> Color {
    let (r, g, b) = if nm < 460.0 {
        ((460.0 - nm) / 40.0, 0.0, 1.0)
    } else if nm < 500.0 {
        (0.0, (nm - 460.0) / 40.0, 1.0)
    } else if nm < 540.0 {
        (0.0, 1.0, (540.0 - nm) / 40.0)
    } else if nm < 590.0 {
        ((nm - 540.0) / 50.0, 1.0, 0.0)
    } else if nm < 640.0 {
        (1.0, (640.0 - nm) / 50.0, 0.0)
    } else {
        (1.0, 0.0, 0.0)
    };
    Color::rgb(r as f32, g as f32, b as f32)
}
fn build(app: &mut App) {
    #[cfg(feature = "parley")]
    app.world_mut()
        .insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
            rndr_render::ParleyText::bundled(),
        ));
    app.world_mut().insert_resource(Lab::default());
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Painter);
    registry.insert(2, lens::Foreground);
    registry.insert(3, glass::Foreground);
    app.world_mut().insert_resource(registry);
    let root = app.world_mut().spawn((
        Layout {
            width: Size::Px(W),
            height: Size::Px(H),
            ..Layout::column()
        },
        SurfaceSlot { id: 1 },
    ));
    lens::install(app.world_mut(), root);
    glass::install(app.world_mut(), root);
    app.add_system(Schedule::Update, navigate);
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = App::new();
    build(&mut app);
    if args.iter().any(|s| s == "--lens") {
        let lab = app.world_mut().resource_mut::<Lab>().unwrap();
        lab.experiment = Experiment::Lens;
        lab.lens.matched = args.iter().any(|s| s == "--matched");
        if let Some(i) = args.iter().position(|s| s == "--scroll") {
            let scroll = args
                .get(i + 1)
                .ok_or("--scroll needs points")?
                .parse::<f32>()?;
            if !scroll.is_finite() {
                return Err("scroll must be finite".into());
            }
            lab.lens.scroll = scroll.clamp(0.0, 1800.0);
        }
    }
    if args.iter().any(|s| s == "--glass") {
        let lab = app.world_mut().resource_mut::<Lab>().unwrap();
        lab.experiment = Experiment::Glass;
        lab.glass.index = if args.iter().any(|s| s == "--matched") {
            1.0
        } else {
            1.5
        };
        lab.glass.solid.second = args.iter().any(|s| s == "--second" || s == "--merged");
        if args.iter().any(|s| s == "--merged") {
            lab.glass.solid.centers[1] = glass::optics::P(620.0, 355.0, 0.0);
        }
        lab.glass.debug = args.iter().any(|s| s == "--paths");
        lab.glass.probe_inside = args.iter().any(|s| s == "--trapped");
        for (flag, ch) in [
            ("--no-reflection", 'f'),
            ("--no-caustic", 'c'),
            ("--squash", 'a'),
        ] {
            if args.iter().any(|s| s == flag) {
                lab.glass.key(ch);
            }
        }
        if let Some(i) = args.iter().position(|s| s == "--budget") {
            lab.glass.budget = args
                .get(i + 1)
                .ok_or("--budget needs 1..6")?
                .parse::<u32>()?
                .clamp(1, 6);
        }
    }
    navigate(app.world_mut());
    if let Some(pos) = args.iter().position(|s| s == "--png") {
        let path = args.get(pos + 1).ok_or("--png needs output path")?;
        app.world_mut().insert_resource(Viewport::new(W, H));
        let lab = app.world_mut().resource_mut::<Lab>().unwrap();
        if let Some(i) = args.iter().position(|s| s == "--angle") {
            let degrees: f64 = args.get(i + 1).ok_or("--angle needs degrees")?.parse()?;
            if !degrees.is_finite() {
                return Err("angle must be finite".into());
            }
            lab.angle = degrees.to_radians().clamp(-0.7, 0.7);
        }
        if args.iter().any(|s| s == "--bench") {
            lab.experiment = Experiment::Interface;
            if let Some(i) = args.iter().position(|s| s == "--incidence") {
                let degrees: f64 = args
                    .get(i + 1)
                    .ok_or("--incidence needs degrees")?
                    .parse()?;
                if !degrees.is_finite() {
                    return Err("incidence must be finite".into());
                }
                lab.bench.degrees = degrees.clamp(0.0, 90.0);
            }
            if let Some(i) = args.iter().position(|s| s == "--ior") {
                let index: f64 = args.get(i + 1).ok_or("--ior needs index")?.parse()?;
                if !index.is_finite() {
                    return Err("IOR must be finite".into());
                }
                lab.bench.index = index.clamp(1.0, 2.0);
            }
            lab.bench.reverse = args.iter().any(|s| s == "--reverse");
        }
        lab.debug = args.iter().any(|s| s == "--normals");
        lab.dispersion = !args.iter().any(|s| s == "--no-dispersion");
        lab.matched = args.iter().any(|s| s == "--matched");
        lab.slab = args.iter().any(|s| s == "--slab");
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr_render::Exporter::new()?;
        let image = exporter.render_frame(Some(app.world()), &frame, W as u32, H as u32, 1.0)?;
        std::fs::write(path, rndr_render::encode_png(&image)?)?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR Optics Lab".into(),
            size: LogicalSize::new(W, H),
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn lens_selection_drag_release_controls_and_modes() {
        let mut app = App::new();
        build(&mut app);
        let mut input = Input::default();
        input
            .keys
            .push(KeyEvent::character('3', Modifiers::default()));
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        assert_eq!(
            app.world().resource::<Lab>().unwrap().experiment,
            Experiment::Lens
        );
        let slot = app.world().resource::<lens::Slot>().unwrap().0;
        assert!(!app.world().has::<Hidden>(slot));
        assert!(!app.world().get::<EffectSlot>(slot).unwrap().animated);
        let mut input = Input::default();
        input.pointer.down = true;
        input.pointer.pressed = true;
        input.pointer.press_at = Some([550.0, 390.0]);
        input.pointer.position = [550.0, 390.0];
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = [590.0, 410.0];
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert_eq!(
            app.world().resource::<Lab>().unwrap().lens.center,
            [590.0, 410.0]
        );
        input.pointer.down = false;
        input.pointer.released = true;
        input.pointer.position = [600.0, 420.0];
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        assert_eq!(
            app.world().resource::<Lab>().unwrap().lens.center,
            [600.0, 420.0]
        );
        let mut input = Input::default();
        for ch in ['i', 'c', 'j', '2'] {
            input
                .keys
                .push(KeyEvent::character(ch, Modifiers::default()));
        }
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let saved = app.world().resource::<Lab>().unwrap().lens.clone();
        assert!(saved.matched);
        assert_eq!(saved.scroll, 60.0);
        assert!(app.world().has::<Hidden>(slot));
        let mut input = Input::default();
        for ch in ['1', 'r', '3'] {
            input
                .keys
                .push(KeyEvent::character(ch, Modifiers::default()));
        }
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        assert_eq!(app.world().resource::<Lab>().unwrap().lens, saved);
        app.world_mut().insert_resource(Input::default());
        for _ in 0..5 {
            navigate(app.world_mut());
        }
        assert_eq!(app.world().resource::<Lab>().unwrap().lens, saved);
        let mut input = Input::default();
        input.pointer.pressed = true;
        input.pointer.press_at = Some([300.0, 80.0]);
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        assert_eq!(
            app.world().resource::<Lab>().unwrap().lens,
            lens::Lens::default()
        );
    }
    #[test]
    fn bench_switch_inputs_preserve_prism_and_settle() {
        let mut app = App::new();
        build(&mut app);
        app.world_mut().resource_mut::<Lab>().unwrap().angle = 0.2;
        let mut input = Input::default();
        for ch in ['2', 'm', 'd', ']'] {
            input
                .keys
                .push(KeyEvent::character(ch, Modifiers::default()));
        }
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let lab = app.world().resource::<Lab>().unwrap();
        assert_eq!(lab.experiment, Experiment::Interface);
        assert_eq!(lab.bench.degrees, 36.0);
        assert_eq!(lab.bench.index, 1.55);
        assert!(lab.bench.reverse);
        assert_eq!(lab.angle, 0.2);
        let mut input = Input::default();
        input.pointer.pressed = true;
        input.pointer.down = true;
        input.pointer.press_at = Some([400.0, 280.0]);
        input.pointer.position = [400.0, 280.0];
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = [450.0, 280.0];
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert_eq!(app.world().resource::<Lab>().unwrap().bench.degrees, 46.0);
        input.pointer.down = false;
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let settled = app.world().resource::<Lab>().unwrap().clone();
        for _ in 0..5 {
            navigate(app.world_mut());
        }
        assert_eq!(*app.world().resource::<Lab>().unwrap(), settled);
        // Native canvas selector hit: switching must not begin a scene drag.
        let mut input = Input::default();
        input.pointer.pressed = true;
        input.pointer.down = true;
        input.pointer.press_at = Some([450.0, 35.0]);
        input.pointer.position = [450.0, 35.0];
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let lab = app.world().resource::<Lab>().unwrap();
        assert_eq!(lab.experiment, Experiment::Prism);
        assert_eq!(lab.angle, 0.2);
        assert!(lab.drag.is_none());
        assert_eq!(lab.bench.degrees, 46.0);
    }
    #[test]
    fn drag_continues_after_press_edge_and_settles_on_release() {
        let mut app = App::new();
        build(&mut app);
        let mut input = Input::default();
        input.pointer.position = [420.0, 280.0];
        input.pointer.press_at = Some([420.0, 280.0]);
        input.pointer.pressed = true;
        input.pointer.down = true;
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert_eq!(app.world().resource::<Lab>().unwrap().angle, 0.0);
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = [504.0, 280.0];
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert!((app.world().resource::<Lab>().unwrap().angle - 0.2).abs() < 1e-6);
        input.pointer.down = false;
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let settled = app.world().resource::<Lab>().unwrap().clone();
        for _ in 0..5 {
            navigate(app.world_mut());
        }
        assert_eq!(app.world().resource::<Lab>().unwrap(), &settled);
        assert_eq!(settled.drag, None);
    }
    #[test]
    fn mode_keys_use_chronological_queue_and_ignore_releases() {
        let mut app = App::new();
        build(&mut app);
        let mut input = Input::default();
        for ch in ['d', 'i', 's', 'n'] {
            input
                .keys
                .push(KeyEvent::character(ch, Modifiers::default()));
        }
        let mut release = KeyEvent::character('i', Modifiers::default());
        release.released = true;
        input.keys.push(release);
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let lab = app.world().resource::<Lab>().unwrap();
        assert!(!lab.dispersion && lab.matched && lab.slab && lab.debug);
    }
}
