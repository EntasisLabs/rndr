//! Canvases drawn into a texture by an effect, then shown by that effect.

use std::sync::{Arc, Mutex};

use rndr_core::{App, Color, EffectSlot, Layout, Rect, Size, TextStyle, Viewport};
use rndr_paint::{Canvas, FillRule, Path, Scene, TextSource};
use rndr_render::{
    load_rgba, wgpu, EffectContext, Exporter, GpuEffect, GpuEffects, RgbaImage, ScenePainter,
};

const SIZE: f32 = 64.0;

/// Copies a painted scene over its slot, with a painter for each slot.
struct Show {
    scenes: Arc<Mutex<Vec<Scene>>>,
    painters: [ScenePainter; 2],
}

const SHADER: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0, 0.0, 1.0);
}
@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(p.xy) % vec2<i32>(textureDimensions(picture)), 0);
}
"#;

impl GpuEffect for Show {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let slot = cx.site.data[0] as usize;
        let scene = self.scenes.lock().unwrap()[slot].clone();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: SIZE,
            h: SIZE,
        };
        let view = self.painters[slot]
            .paint(cx, &scene, rect, 1.0)
            .unwrap()
            .clone();
        let module = cx
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
        let pipeline = cx
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    targets: &[Some(cx.site.format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: cx.site.samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });
        let bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        // The clip is the parent's, so keep to this slot's own cell.
        let [x, y, w, h] = cx.site.rect.map(|v| v as u32);
        let mut pass = cx.begin_pass();
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// An app showing `slots` side by side, each naming a scene.
fn app(slots: usize) -> (App, Arc<Mutex<Vec<Scene>>>) {
    let mut app = App::new();
    let world = app.world_mut();
    world.insert_resource(Viewport::new(SIZE * slots as f32, SIZE));
    let scenes = Arc::new(Mutex::new(Vec::new()));
    let mut effects = GpuEffects::new();
    effects.insert(
        1,
        Show {
            scenes: Arc::clone(&scenes),
            painters: Default::default(),
        },
    );
    world.insert_resource(effects);
    let root = world.spawn((Layout::row(),));
    for slot in 0..slots {
        let cell = world.spawn((
            Layout {
                width: Size::Px(SIZE),
                height: Size::Px(SIZE),
                ..Layout::column()
            },
            EffectSlot::new(1).with_data([slot as f32, 0.0, 0.0, 0.0]),
        ));
        rndr_core::set_parent(world, cell, root);
    }
    app.update();
    (app, scenes)
}

fn draw(app: &mut App, gpu: &mut Exporter, slots: usize) -> RgbaImage {
    let frame = rndr_paint::frame(app);
    let width = SIZE as u32 * slots as u32;
    gpu.render_frame(Some(app.world()), &frame, width, SIZE as u32, 1.0)
        .unwrap()
}

fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

fn block(x: f32, y: f32, w: f32, h: f32) -> Path {
    Path::polygon(&[[x, y], [x + w, y], [x + w, y + h], [x, y + h]])
}

#[test]
fn painters_in_one_frame_do_not_disturb_each_other() {
    let (mut app, scenes) = app(2);
    let mut gpu = Exporter::new().unwrap();
    for (color, path) in [
        (Color::rgb(1.0, 0.0, 0.0), block(0.0, 0.0, 32.0, 64.0)),
        (Color::rgb(0.0, 0.0, 1.0), block(32.0, 0.0, 32.0, 64.0)),
    ] {
        let mut canvas = Canvas::new();
        canvas.fill(path, color, FillRule::NonZero);
        scenes.lock().unwrap().push(canvas.into_scene());
    }
    let image = draw(&mut app, &mut gpu, 2);
    assert_eq!(pixel(&image, 16, 32), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 48, 32), [0; 4]);
    assert_eq!(pixel(&image, 80, 32), [0; 4]);
    assert_eq!(pixel(&image, 112, 32), [0, 0, 255, 255]);
}

#[test]
fn a_scene_draws_the_frames_images_and_text() {
    let (mut app, scenes) = app(1);
    let mut gpu = Exporter::new().unwrap();
    load_rgba(app.world_mut(), 9, 1, 1, vec![0, 255, 0, 255]).unwrap();
    let mut canvas = Canvas::new();
    let dest = Rect {
        x: 0.0,
        y: 32.0,
        w: SIZE,
        h: 32.0,
    };
    canvas.image(9, dest, [0.0, 0.0, 1.0, 1.0], 0.0);
    canvas.text(
        app.world(),
        TextSource {
            text: "HHHH".into(),
            style: TextStyle::default(),
            spans: Vec::new(),
            max_width: f32::INFINITY,
            origin: [2.0, 2.0],
            color: Color::WHITE,
        },
    );
    scenes.lock().unwrap().push(canvas.into_scene());
    for _ in 0..2 {
        let image = draw(&mut app, &mut gpu, 1);
        assert_eq!(pixel(&image, 32, 48), [0, 255, 0, 255], "the image");
        let inked = (0..32)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter(|(x, y)| pixel(&image, *x, *y)[3] > 200)
            .count();
        assert!((20..900).contains(&inked), "{inked} text pixels");
    }
}
