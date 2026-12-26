//! The example through RNDR's own input, the crate's shader and commands on a
//! device with no hardware, and, when asked for, real pixels.

use super::*;
use rndr_core::{KeyEvent, Modifiers, NamedKey, Pointer};
use rndr_render::EffectSite;
use rndr_space::gpu::SpaceEffect;
use rndr_space::Frame;
use std::future::Future;
use std::task::{Context, Poll, Waker};

struct Drive {
    app: App,
    clock: Arc<ManualClock>,
}

impl Drive {
    fn new(fixture: usize) -> Self {
        let mut app = app(fixture);
        let clock = ManualClock::handle();
        app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
        app.world_mut().insert_resource(Input::default());
        let mut drive = Self { app, clock };
        drive.settle();
        drive
    }

    fn frame(&mut self, input: Input) {
        self.app.world_mut().insert_resource(input);
        self.clock.advance(Duration::from_millis(16));
        self.app.update();
        self.app.world_mut().insert_resource(Input::default());
    }

    fn settle(&mut self) {
        for _ in 0..130 {
            self.frame(Input::default());
        }
    }

    fn click(&mut self, at: [f32; 2]) {
        for released in [false, true] {
            self.frame(Input {
                pointer: Pointer {
                    position: at,
                    pressed: !released,
                    down: !released,
                    released,
                    press_at: Some(at),
                    ..Pointer::default()
                },
                ..Input::default()
            });
        }
    }

    fn key(&mut self, key: KeyEvent) {
        let mut input = Input::default();
        input.keys.push(key);
        self.frame(input);
    }

    fn demo(&self) -> &Demo {
        self.app.world().resource::<Demo>().unwrap()
    }

    fn view(&self) -> &SpaceView {
        let view = self.demo().space.view;
        self.app.world().get::<SpaceView>(view).unwrap()
    }

    fn at(&self, id: &str) -> [f32; 2] {
        self.view().frame().unwrap().point(id).unwrap().at
    }

    fn focused(&self) -> Option<String> {
        match self.view().travel.level() {
            Level::Focused(id) => Some(id.to_string()),
            _ => None,
        }
    }

    fn rect(&self, entity: Entity) -> Rect {
        *self.app.world().get::<Rect>(entity).unwrap()
    }

    fn label(&self, entity: Entity) -> &str {
        &self.app.world().get::<Label>(entity).unwrap().text
    }
}

fn middle(r: Rect) -> [f32; 2] {
    [r.x + r.w / 2.0, r.y + r.h / 2.0]
}

#[test]
fn in_through_the_shell_to_a_card_and_all_the_way_back() {
    let mut d = Drive::new(0);
    let card = d.demo().card;
    let pearl = d.at("tidewater");
    // Past the surface by wheel, with the pearl in view the whole way.
    for _ in 0..40 {
        let mut input = Input::default();
        input.pointer.position = [600.0, 390.0];
        input.scroll = [0.0, -12.0];
        d.frame(input);
        let seen = d.view().frame().unwrap().point("tidewater").unwrap();
        assert_eq!(seen.visibility, 1.0);
        assert!((0.0..WIDTH).contains(&seen.at[0]) && (0.0..HEIGHT).contains(&seen.at[1]));
    }
    d.settle();
    assert_eq!(d.view().travel.level(), Level::Inside);
    assert!(d.app.world().has::<Hidden>(card.root));

    d.click(d.at("juniper"));
    d.settle();
    assert_eq!(d.focused().as_deref(), Some("juniper"));
    assert!(!d.app.world().has::<Hidden>(card.root));
    assert_eq!(d.label(card.title), "Juniper");

    // The card has its own presses; the threads behind it don't get them.
    d.click(middle(d.rect(card.root)));
    d.settle();
    assert_eq!(d.focused().as_deref(), Some("juniper"));

    d.key(KeyEvent::named(NamedKey::Escape, Modifiers::default()));
    d.settle();
    assert_eq!(d.view().travel.level(), Level::Inside);
    d.key(KeyEvent::named(NamedKey::Escape, Modifiers::default()));
    d.settle();
    assert_eq!(d.view().travel.level(), Level::Outside);
    let back = d.at("tidewater");
    assert!((back[0] - pearl[0]).hypot(back[1] - pearl[1]) < 0.01);
}

#[test]
fn a_label_is_its_point() {
    let mut d = Drive::new(1);
    let quarry = d.demo().captions.iter().find(|c| c.id == "quarry").unwrap();
    let label = d.rect(quarry.root);
    let at = d.at("quarry");
    let end = [label.x + label.w - 3.0, label.y + label.h - 3.0];
    assert!((end[0] - at[0]).hypot(end[1] - at[1]) > 50.0);
    d.click(end);
    d.settle();
    assert_eq!(d.focused().as_deref(), Some("quarry"));
}

#[test]
fn switching_samples_selects_nothing() {
    let mut d = Drive::new(0);
    d.key(KeyEvent::character('2', Modifiers::default()));
    d.settle();
    assert_eq!(d.focused().as_deref(), Some("lantern"));
    let picker = d.rect(d.demo().picker);
    d.click([picker.x + picker.w * 0.75, picker.y + picker.h / 2.0]);
    d.settle();
    assert_eq!(d.demo().fixture, 1);
    assert_eq!(d.focused(), None);
    assert_eq!(d.view().cursor(), None);
    assert!(d.view().travel.focus().is_none());
    assert_eq!(d.demo().captions.len(), 8);
    // Nowhere to go back to from here, so it isn't offered.
    assert!(!d.label(d.demo().hint).contains("Esc"));
    // Every one of them can be chosen where it is.
    for topic in FIXTURES[1].topics {
        d.click(d.at(topic.id));
        d.settle();
        assert_eq!(d.focused().as_deref(), Some(topic.id));
        d.key(KeyEvent::named(NamedKey::Escape, Modifiers::default()));
        d.settle();
    }
    // And back.
    let picker = d.rect(d.demo().picker);
    d.click([picker.x + picker.w * 0.25, picker.y + picker.h / 2.0]);
    d.settle();
    assert_eq!(d.demo().fixture, 0);
    assert_eq!(d.view().travel.level(), Level::Outside);
}

const SHADER: &str = include_str!("../../../crates/rndr_space/src/space.wgsl");

fn shader() -> (naga::Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(SHADER)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
    (module, info)
}

#[test]
fn the_shader_is_valid_and_translates_to_metal() {
    use naga::back::msl;
    let (module, info) = shader();
    let mut resources = msl::EntryPointResources {
        sizes_buffer: Some(8),
        ..Default::default()
    };
    let mut bind = |group, binding, target| {
        resources
            .resources
            .insert(naga::ResourceBinding { group, binding }, target);
    };
    for n in 0..4 {
        let target = msl::BindTarget {
            buffer: Some(n as u8),
            ..Default::default()
        };
        bind(0, n, target);
    }
    let texture = msl::BindTarget {
        texture: Some(0),
        ..Default::default()
    };
    bind(1, 0, texture);
    let sampler = msl::BindTarget {
        sampler: Some(msl::BindSamplerTarget::Resource(0)),
        ..Default::default()
    };
    bind(1, 1, sampler);
    let mut options = msl::Options {
        fake_missing_bindings: false,
        lang_version: (2, 2),
        ..Default::default()
    };
    for entry in &module.entry_points {
        options
            .per_entry_point_map
            .insert(entry.name.clone(), resources.clone());
    }
    let (source, report) =
        msl::write_string(&module, &info, &options, &Default::default()).unwrap();
    assert_eq!(report.entry_point_names.len(), 9);
    for name in report.entry_point_names {
        assert!(source.contains(&name.unwrap()));
    }
}

/// For futures that are ready at once, as the no-op backend's are.
fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the no-op backend never waits"),
    }
}

/// A device that checks every command and runs none.
fn device(limits: wgpu::Limits) -> (wgpu::Device, wgpu::Queue) {
    let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
    wanted.backends = wgpu::Backends::NOOP;
    wanted.backend_options.noop.enable = true;
    let adapter = now(wgpu::Instance::new(wanted).request_adapter(&Default::default())).unwrap();
    now(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: limits,
        ..Default::default()
    }))
    .unwrap()
}

/// Records one frame of `view`, panicking on any validation error.
fn record(
    effect: &mut SpaceEffect,
    (device, queue): &(wgpu::Device, wgpu::Queue),
    format: wgpu::TextureFormat,
    samples: u32,
    size: [u32; 2],
    float: bool,
) -> bool {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let site = EffectSite {
        id: 1,
        data: [0.0; 4],
        rect: [0.0, 0.0, size[0] as f32, size[1] as f32],
        clip: [0, 0, size[0], size[1]],
        scale: 1.0,
        size,
        format,
        samples,
        in_layer: false,
        time: 0.0,
    };
    let view = target.create_view(&Default::default());
    let drawn = effect.record(device, queue, &view, &site, float);
    if let Some(error) = now(scope.pop()) {
        panic!("{format:?} ×{samples} at {size:?}: {error}");
    }
    drawn
}

#[test]
fn every_command_is_valid_for_any_target_size_and_scene() {
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba16Float};
    let gpu = device(wgpu::Limits::default());
    let mut d = Drive::new(0);
    let mut effect = SpaceEffect::new(d.view());
    // One effect throughout, so what it keeps has to be remade when it
    // should be: target, size, and a scene with more or less in it.
    for scene in 0..3 {
        match scene {
            0 => {}
            1 => {
                switch(d.app.world_mut(), 1);
                d.settle();
            }
            _ => {
                let view = d.demo().space.view;
                let view = d.app.world_mut().get_mut::<SpaceView>(view).unwrap();
                view.set_scene(rndr_space::Scene::default());
                d.settle();
            }
        }
        for (format, samples, float) in [
            (Bgra8UnormSrgb, 1, true),
            (Bgra8Unorm, 4, true),
            (Rgba16Float, 1, false),
        ] {
            for size in [[1200, 780], [2400, 1560], [3, 1], [4000, 40]] {
                assert!(record(&mut effect, &gpu, format, samples, size, float));
                let picture = if float {
                    Picture::Full
                } else {
                    Picture::Reduced
                };
                assert_eq!(d.view().picture(), picture);
            }
        }
    }
}

#[test]
fn a_scene_too_big_for_the_device_is_refused_before_anything_is_made() {
    let small = wgpu::Limits {
        max_storage_buffer_binding_size: 512,
        ..Default::default()
    };
    let gpu = device(small);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let d = Drive::new(0);
    let mut effect = SpaceEffect::new(d.view());
    assert!(!record(&mut effect, &gpu, format, 1, [800, 600], true));
    assert_eq!(d.view().picture(), Picture::Unsupported);
    // The same view is fine on a device with room.
    let gpu = device(wgpu::Limits::default());
    assert!(record(&mut effect, &gpu, format, 1, [800, 600], true));
    assert_eq!(d.view().picture(), Picture::Full);
}

fn pixel(image: &RgbaImage, at: [f32; 2], scale: f32) -> [i32; 3] {
    let [x, y] = at.map(|v| (v * scale) as usize);
    let i = (y * image.width as usize + x) * 4;
    [0, 1, 2].map(|c| i32::from(image.rgba[i + c]))
}

fn seen(app: &App) -> Arc<Frame> {
    let space = app.world().resource::<Demo>().unwrap().space;
    let view = app.world().get::<SpaceView>(space.view).unwrap();
    assert_eq!(view.picture(), Picture::Full);
    Arc::clone(view.frame().unwrap())
}

/// Needs a GPU: `cargo test -p space-orb gpu_pixels -- --ignored`
#[test]
#[ignore = "needs a GPU"]
fn gpu_pixels() {
    let mut exporter = Exporter::new().expect("a GPU");
    println!("on {}", exporter.adapter_name());
    let sum = |p: [i32; 3]| p.iter().sum::<i32>();
    for scale in [1.0, 2.0] {
        // The pearl is bright and warm where the frame says it is, whether
        // outside, passing through the shell, or inside.
        for at in [At::Outside, At::Crossing, At::Inside, At::Focused] {
            let (image, app) = still(&mut exporter, 0, at, scale).unwrap();
            let pearl = seen(&app).point("tidewater").unwrap().at;
            let [r, g, b] = pixel(&image, pearl, scale);
            assert!(
                r > 215 && r >= g && r > b,
                "pearl {:?} at {scale}×",
                [r, g, b]
            );
            let corner = pixel(&image, [12.0, HEIGHT - 12.0], scale);
            assert!(sum(corner) < 90, "quiet field {corner:?}");
        }
        // Every station is lit, with nothing of the sphere around them.
        let (image, app) = still(&mut exporter, 1, At::Outside, scale).unwrap();
        for p in seen(&app).points() {
            assert!(sum(pixel(&image, p.at, scale)) > 420, "{:?}", p.id);
        }
        assert!(sum(pixel(&image, [600.0, 130.0], scale)) < 90);
    }
    // The same moment is the same picture.
    let (a, _) = still(&mut exporter, 0, At::Inside, 1.0).unwrap();
    let (b, _) = still(&mut exporter, 0, At::Inside, 1.0).unwrap();
    assert!(a.rgba == b.rgba);
}

/// What the view adds to a frame, submitted and read back, over the same
/// window with the view hidden. Needs a GPU, and optimized code to mean much:
/// `cargo test --release -p space-orb gpu_timing -- --ignored --nocapture`
#[test]
#[ignore = "needs a GPU"]
fn gpu_timing() {
    let mut exporter = Exporter::new().expect("a GPU");
    println!("on {}", exporter.adapter_name());
    let scale = 2.0;
    let median = |exporter: &mut Exporter, app: &mut App| {
        let mut times: Vec<f64> = (0..60)
            .map(|_| {
                let begun = std::time::Instant::now();
                let frame = rndr_paint::frame(app);
                exporter
                    .render_frame(Some(app.world()), &frame, 2400, 1560, scale)
                    .unwrap();
                begun.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    };
    for (fixture, at, name) in [
        (0, At::Outside, "outside"),
        (0, At::Crossing, "crossing"),
        (0, At::Inside, "inside"),
        (1, At::Outside, "stations"),
    ] {
        let (_, mut app) = still(&mut exporter, fixture, at, scale).unwrap();
        let shown = median(&mut exporter, &mut app);
        let view = app.world().resource::<Demo>().unwrap().space.view;
        app.world_mut().insert(view, Hidden);
        let hidden = median(&mut exporter, &mut app);
        println!(
            "{name}: {shown:.2} ms, {hidden:.2} ms hidden, view {:.2} ms",
            shown - hidden
        );
    }
}
