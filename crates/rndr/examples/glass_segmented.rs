//! One example-local optical segmented control; see glass_segmented/README.md.
#[path = "glass_segmented/gpu.rs"]
mod gpu;
#[cfg(test)]
#[path = "glass_segmented/tests.rs"]
mod tests;
use rndr_core::motion::MotionSettings;
use rndr_core::*;
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry, FillRule, Path, Stroke, TextSource};
const W: f32 = 960.0;
const H: f32 = 600.0;
const X: f32 = 80.0;
const Y: [f32; 2] = [228.0, 418.0];
const STEP: f32 = 264.0;
const PILL_W: f32 = 256.0;
const PILL_H: f32 = 64.0;
const NAMES: [&str; 3] = ["Focus", "Balanced", "Vivid"];

#[derive(Clone, Debug, Default, PartialEq)]
struct Slide {
    position: f32,
    velocity: f32,
}
impl Slide {
    // Exact critically damped spring integration: retarget without resetting velocity.
    fn advance(&mut self, target: f32, dt: f32, reduced: bool) -> bool {
        if reduced {
            self.position = target;
            self.velocity = 0.0;
            return false;
        }
        let d = self.position - target;
        let k = self.velocity + 22.0 * d;
        let decay = (-22.0 * dt.max(0.0)).exp();
        self.position = target + (d + k * dt.max(0.0)) * decay;
        self.velocity = (self.velocity - 22.0 * k * dt.max(0.0)) * decay;
        if (self.position - target).abs() < 0.025 && self.velocity.abs() < 0.25 {
            self.position = target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}
struct Demo {
    effect: Entity,
    groups: [Entity; 2],
    tabs: [[Entity; 3]; 2],
    scenery_button: Entity,
    motion_button: Entity,
    slides: [Slide; 2],
    targets: [f32; 2],
    revision: u32,
    snap: bool,
    reduced: bool,
    system_reduced: bool,
}
impl Component for Demo {}
fn absolute(w: &mut World, parent: Entity, x: f32, y: f32, width: f32, height: f32) -> Entity {
    let entity = w.spawn((
        Layout {
            width: Size::Px(width),
            height: Size::Px(height),
            ..Layout::column()
        },
        Absolute {
            left: Some(x),
            top: Some(y),
            ..Default::default()
        },
    ));
    set_parent(w, entity, parent);
    entity
}
fn action(w: &mut World, entity: Entity) {
    let demo = w.resource_mut::<Demo>().unwrap();
    if entity == demo.scenery_button {
        demo.revision = demo.revision.wrapping_add(1);
    }
    if entity == demo.motion_button {
        demo.snap = !demo.snap;
    }
}
fn sync(w: &mut World) {
    let selected = w
        .resource::<Demo>()
        .unwrap()
        .groups
        .map(|e| w.get::<Tabs>(e).unwrap().selected as f32);
    let system = system_appearance(w).reduced_motion
        || w.resource::<MotionSettings>()
            .is_some_and(|m| m.reduced_motion);
    let dt = w.resource::<Time>().map_or(0.0, |t| t.delta.as_secs_f32());
    let demo = w.resource_mut::<Demo>().unwrap();
    demo.system_reduced = system;
    demo.reduced = system || demo.snap;
    let mut active = false;
    for (i, target) in selected.into_iter().enumerate() {
        // Time.delta can span an arbitrarily long idle. A new destination starts
        // now, not at the previous redraw; retain current velocity on retarget.
        let elapsed = if demo.targets[i] != target { 0.0 } else { dt };
        demo.targets[i] = target;
        active |= demo.slides[i].advance(target * STEP, elapsed, demo.reduced);
    }
    let x = X + demo.slides[0].position;
    let effect = demo.effect;
    let motion_button = demo.motion_button;
    let motion_name = motion_label(demo);
    let motion_semantics = w.get_mut::<Semantics>(motion_button).unwrap();
    if motion_semantics.name.as_ref() != Some(&motion_name) {
        motion_semantics.name = Some(motion_name);
        motion_semantics.description =
            "Toggle the explicit snap fallback. System reduced motion always wins.".into();
    }
    let mut slot = EffectSlot::new(1)
        .with_backdrop()
        .with_data([x, Y[0], PILL_W, PILL_H]);
    slot.animated = active;
    // No animated flag after settle. Input/window/backdrop damage still draws on demand.
    if w.get::<EffectSlot>(effect) != Some(&slot) {
        w.insert(effect, slot);
    }
    if std::env::var_os("RNDR_SEGMENT_PROBE").is_some() {
        let demo = w.resource::<Demo>().unwrap();
        eprintln!(
            "segment selected={selected:?} x={x:.3} active={active} reduced={} revision={}",
            demo.reduced, demo.revision
        );
    }
}
fn motion_label(demo: &Demo) -> String {
    format!(
        "Snap motion: {}  /  system: {}",
        if demo.snap { "on" } else { "off" },
        if demo.system_reduced {
            "reduced"
        } else {
            "normal"
        }
    )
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
            max_width: W - x,
            origin: [x, y],
            color: Color::rgb(0.94, 0.97, 1.0),
        },
    );
}
fn rounded(x: f32, y: f32, width: f32, height: f32, r: f32) -> Path {
    Path::round_rect(
        Rect {
            x,
            y,
            w: width,
            h: height,
        },
        r,
    )
}
fn fill(c: &mut Canvas, x: f32, y: f32, width: f32, height: f32, color: Color) {
    c.fill(rounded(x, y, width, height, 0.0), color, FillRule::NonZero);
}
struct Backdrop;
impl CanvasPainter for Backdrop {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let demo = w.resource::<Demo>().unwrap();
        fill(c, 0.0, 0.0, W, H, Color::rgb(0.035, 0.055, 0.085));
        text(c, w, 64.0, 34.0, 30.0, "Appearance / workspace tone");
        text(
            c,
            w,
            64.0,
            82.0,
            16.0,
            "One control, two materials. Same scenery, input and selection cues.",
        );
        // The two rows repeat the exact same rendered scenery at translated y.
        // A deterministic content revision is independent of either selection.
        for (row, y) in Y.iter().copied().enumerate() {
            text(
                c,
                w,
                64.0,
                y - 53.0,
                20.0,
                if row == 0 {
                    "01   Live glass"
                } else {
                    "02   Plain comparator"
                },
            );
            for col in 0..50 {
                let x = 64.0 + col as f32 * 17.0;
                let phase = (col + demo.revision as usize * 3) % 9;
                let color = match phase {
                    0..=2 => Color::rgb(0.13, 0.41, 0.45),
                    3..=5 => Color::rgb(0.49, 0.24, 0.18),
                    _ => Color::rgb(0.20, 0.24, 0.45),
                };
                fill(c, x, y - 12.0, 17.0, 88.0, color);
            }
            for j in 0..5 {
                let yy = y - 8.0 + j as f32 * 18.0;
                fill(c, 64.0, yy, 832.0, 2.0, Color::rgb(0.62, 0.72, 0.73));
            }
            text(
                c,
                w,
                90.0,
                y + 22.0,
                19.0,
                format!(
                    "SCENERY {}   /   live rendered pixels beneath both controls",
                    demo.revision
                ),
            );
        }
    }
}
struct Foreground;
impl CanvasPainter for Foreground {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let demo = w.resource::<Demo>().unwrap();
        let focus = w.resource::<Focus>().and_then(|f| f.entity);
        for (row, y) in Y.iter().copied().enumerate() {
            let selected = w.get::<Tabs>(demo.groups[row]).unwrap().selected as usize;
            let pill_x = X + demo.slides[row].position;
            if row == 1 {
                c.fill(
                    rounded(pill_x, y, PILL_W, PILL_H, 32.0),
                    Color::rgb(0.12, 0.24, 0.30),
                    FillRule::NonZero,
                );
            }
            c.stroke(
                rounded(pill_x, y, PILL_W, PILL_H, 32.0),
                Color::rgb(0.78, 0.91, 0.96),
                Stroke::solid(2.0),
            );
            for (i, name) in NAMES.iter().enumerate() {
                let x = X + i as f32 * STEP;
                // Opaque stationary label plaques provide > 12:1 contrast, even over busy scenery.
                c.fill(
                    rounded(x + 48.0, y + 17.0, 160.0, 30.0, 8.0),
                    Color::rgb(0.025, 0.045, 0.065),
                    FillRule::NonZero,
                );
                text(c, w, x + 75.0, y + 20.0, 18.0, *name);
                if selected == i {
                    fill(
                        c,
                        x + 108.0,
                        y + 53.0,
                        40.0,
                        3.0,
                        Color::rgb(0.85, 0.97, 1.0),
                    );
                }
                if focus == Some(demo.tabs[row][i]) {
                    c.stroke(
                        rounded(x - 4.0, y - 4.0, PILL_W + 8.0, PILL_H + 8.0, 34.0),
                        Color::rgb(1.0, 0.81, 0.28),
                        Stroke::solid(3.0),
                    );
                }
            }
            text(
                c,
                w,
                80.0,
                y + 86.0,
                16.0,
                format!(
                    "{} workspace · {}",
                    NAMES[selected],
                    [
                        "Distractions held back",
                        "A little of everything",
                        "Color turned up"
                    ][selected]
                ),
            );
        }
        for (entity, x, width, label) in [
            (
                demo.scenery_button,
                64.0,
                300.0,
                format!("Change live scenery / {}", demo.revision),
            ),
            (demo.motion_button, 384.0, 512.0, motion_label(demo)),
        ] {
            c.fill(
                rounded(x, 112.0, width, 38.0, 10.0),
                Color::rgb(0.10, 0.18, 0.24),
                FillRule::NonZero,
            );
            text(c, w, x + 12.0, 121.0, 16.0, label);
            if focus == Some(entity) {
                c.stroke(
                    rounded(x - 3.0, 109.0, width + 6.0, 44.0, 12.0),
                    Color::rgb(1.0, 0.81, 0.28),
                    Stroke::solid(3.0),
                );
            }
        }
        text(
            c,
            w,
            64.0,
            563.0,
            14.0,
            "Tab / Shift-Tab · arrows / Home / End focus · Enter / Space select · click to select",
        );
    }
}
fn build(app: &mut App) {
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
    let effect = absolute(w, root, 0.0, 0.0, W, H);
    w.insert(
        effect,
        EffectSlot::new(1)
            .with_backdrop()
            .with_data([X, Y[0], PILL_W, PILL_H]),
    );
    let foreground = absolute(w, effect, 0.0, 0.0, W, H);
    w.insert(foreground, SurfaceSlot { id: 2 });
    let mut groups = vec![];
    let mut all_tabs = vec![];
    for (row, y) in Y.iter().copied().enumerate() {
        let group = absolute(w, foreground, X, y, STEP * 3.0, PILL_H);
        w.insert(group, Tabs { selected: 0 });
        w.insert(group, ManualTabs(TabOrientation::Horizontal));
        w.insert(
            group,
            Semantics {
                name: Some(format!(
                    "{} workspace tone",
                    if row == 0 { "Glass" } else { "Plain" }
                )),
                ..Default::default()
            },
        );
        let mut tabs = vec![];
        for (i, name) in NAMES.iter().enumerate() {
            let tab = absolute(w, group, i as f32 * STEP, 0.0, PILL_W, PILL_H);
            w.insert(tab, Tab { id: i as u64 });
            w.insert(tab, Focusable);
            w.insert(tab, ReleaseActivation);
            w.insert(
                tab,
                Semantics {
                    name: Some((*name).into()),
                    ..Default::default()
                },
            );
            let panel = absolute(w, foreground, 80.0, y + 82.0, 800.0, 28.0);
            w.insert(panel, TabPanel);
            w.insert(
                panel,
                Semantics {
                    name: Some(format!("{} workspace settings", name)),
                    ..Default::default()
                },
            );
            link_tab_panel(w, tab, group, panel).unwrap();
            tabs.push(tab);
        }
        groups.push(group);
        all_tabs.push(tabs.try_into().unwrap());
    }
    let scenery_button = absolute(w, foreground, 64.0, 112.0, 300.0, 38.0);
    let motion_button = absolute(w, foreground, 384.0, 112.0, 512.0, 38.0);
    for (e, name) in [
        (scenery_button, "Change live scenery"),
        (
            motion_button,
            "Toggle snap motion (system reduced motion always wins)",
        ),
    ] {
        w.insert(e, Button::new(name));
        w.insert(e, Focusable);
        w.insert(e, ReleaseActivation);
        w.insert(
            e,
            Semantics {
                name: Some(name.into()),
                ..Default::default()
            },
        );
        w.insert(e, ActivationHandler(action));
    }
    w.insert_resource(Demo {
        effect,
        groups: groups.try_into().unwrap(),
        tabs: all_tabs.try_into().unwrap(),
        scenery_button,
        motion_button,
        slides: Default::default(),
        targets: [0.0; 2],
        revision: 0,
        snap: false,
        reduced: false,
        system_reduced: false,
    });
    let mut registry = CanvasRegistry::new();
    registry.insert(1, Backdrop);
    registry.insert(2, Foreground);
    w.insert_resource(registry);
    let mut effects = rndr::GpuEffects::new();
    effects.insert(1, gpu::Shader::default());
    w.insert_resource(effects);
    app.add_system(Schedule::Update, sync);
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mut app = App::new();
    build(&mut app);
    app.world_mut().resource_mut::<Demo>().unwrap().snap =
        args.iter().any(|a| a == "--reduced-motion");
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        app.update();
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = rndr::Exporter::new()?;
        let image =
            exporter.render_frame(Some(app.world()), &frame, W as u32 * 2, H as u32 * 2, 2.0)?;
        std::fs::write(
            args.get(i + 1).ok_or("--capture needs path")?,
            rndr::encode_png(&image)?,
        )?;
    } else {
        app.world_mut().insert_resource(WindowConfig {
            title: "RNDR — Glass segmented control".into(),
            size: LogicalSize::new(W, H),
            resizable: false, // Fixed-size A/B fixture, not a responsive public component.
            ..Default::default()
        });
        rndr::run(app);
    }
    Ok(())
}
