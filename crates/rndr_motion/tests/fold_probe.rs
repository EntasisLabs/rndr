//! Run the same probe against both revisions. See docs/rndr-fold.md.
#![cfg(feature = "viewport")]

use rndr_core::{App, Color, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_motion::{
    glam::{self, Vec3},
    Cube, Floor, Model, OrbitCamera, Project, Scene3d, SharedScene, ViewMode, Viewport,
};
use rndr_render::{Exporter, GpuEffects};
use std::sync::Arc;
use std::time::Instant;
mod person;

fn fixture(blocks: usize, actors: usize) -> Scene3d {
    let mut scene = Scene3d {
        camera: OrbitCamera {
            target: Vec3::Y,
            yaw: 0.22,
            pitch: 0.42,
            distance: if actors + blocks <= 2 { 4.6 } else { 24.0 },
            ..Default::default()
        },
        floor: Floor::Plain,
        ..Default::default()
    };
    for i in 0..blocks {
        let side = (blocks as f32).sqrt();
        let x = i as f32 % side - (side - 1.0) * 0.5;
        let z = (i as f32 / side).floor() - (side - 1.0) * 0.5;
        let h = 0.2 + ((i * 43 + 11) % 73) as f32 * 0.03;
        let mut cube = Cube {
            position: Vec3::new(x, h * 0.5, z),
            scale: Vec3::new(0.8, h, 0.75),
            color: Color::rgb(0.25 + h * 0.2, 0.4 + z * 0.025, 0.6 + x * 0.02),
            ..Default::default()
        };
        if actors > 0 && i % 11 == 2 {
            cube.look.opacity = 0.45;
        }
        scene.cubes.push(cube);
    }
    if actors > 0 {
        let mut doc = Project::default();
        doc.add_model(
            Arc::new(Model::read(person::face::glb()).unwrap()),
            "Actor",
            Vec3::ZERO,
        )
        .unwrap();
        let source = doc.document().scene(0.0, scene.camera);
        let side = (actors as f32).sqrt();
        for i in 0..actors {
            let offset = Vec3::new(
                i as f32 % side - (side - 1.) * 0.5,
                0.,
                (i as f32 / side).floor() - (side - 1.) * 0.5,
            ) * 2.2;
            let mut skin = source.skins[0].clone();
            for at in &mut skin.bones {
                let mut bone = source.cubes[*at].clone();
                bone.position += offset;
                *at = scene.cubes.len();
                scene.cubes.push(bone);
            }
            if blocks > 0 && actors > 1 && i % 4 == 0 {
                scene.cubes[skin.bones[0]].look.opacity = 0.6;
            }
            skin.morphs = vec![0.0, 0.25, 0.0];
            scene.skins.push(skin);
        }
    }
    scene
}

#[test]
#[ignore = "release GPU probe with synchronous readback"]
fn fold_probe() {
    probe(&[
        ("single", 0, 1),
        ("crowd", 0, 64),
        ("blocks", 400, 0),
        ("mixed", 100, 16),
        ("spheres", 36, 0),
    ]);
}

#[test]
#[ignore = "extra visibility and local-light controls, see docs/rndr-fold.md"]
fn fold_stress() {
    probe(&[
        ("point", 100, 16),
        ("three", 100, 16),
        ("full", 100, 16),
        ("edge", 100, 16),
        ("outside", 36, 0),
        ("mapped", 0, 1),
    ]);
}

// Put all five PBR maps on the body. The hat retains its untextured slots.
fn mapped_actor() -> Model {
    use base64::prelude::{Engine, BASE64_STANDARD};
    use serde_json::json;
    let mut file = person::face::parts();
    let count = file.json["accessors"][0]["count"].as_u64().unwrap() as usize;
    let uv = file.floats(&vec![[0.5, 0.5]; count]);
    let png = rndr_render::encode_png(&rndr_render::RgbaImage {
        width: 1,
        height: 1,
        rgba: vec![136, 191, 220, 255],
    })
    .unwrap();
    let uri = format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png));
    file.json["images"] = json!([{"uri":uri}]);
    file.json["textures"] = json!([{"source":0}]);
    file.json["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(uv);
    file.json["materials"][0] = json!({
        "pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0}},
        "normalTexture":{"index":0}, "occlusionTexture":{"index":0},
        "emissiveTexture":{"index":0},"emissiveFactor":[0.3,0.15,0.45]
    });
    let model = Model::read(file.write()).unwrap();
    assert!(model.has_pictures());
    model
}

fn stress(name: &str, scene: &mut Scene3d) {
    use rndr_motion::{LocalLight, Shape};
    let count = match name {
        "mapped" => {
            scene.skins[0].model = Arc::new(mapped_actor());
            scene.ssr_strength = 0.6;
            3
        }
        "point" => 1,
        "three" => 3,
        "full" => 32,
        "edge" => {
            scene.ssr_strength = 0.6;
            scene.camera.distance = 7.;
            scene.camera.target = Vec3::new(3., 1., 3.);
            3
        }
        "outside" => {
            scene.camera.distance = 7.;
            for i in 0..128 {
                let angle = i as f32 * 0.18;
                scene.cubes.push(Cube {
                    shape: Shape::Sphere,
                    position: Vec3::new(angle.sin() * 30., 1., angle.cos() * 30.),
                    scale: Vec3::new(1.2, 2., 0.9),
                    ..Default::default()
                });
            }
            0
        }
        _ => 0,
    };
    for i in 0..count {
        let angle = i as f32 * 2.4;
        let at = Vec3::new(angle.sin() * 4., 4., angle.cos() * 4.);
        let light = match i % 3 {
            0 => LocalLight::point(at, Color::rgb(1., 0.2, 0.1), 5., 12.),
            1 => LocalLight::spot(at, -at, Color::rgb(0.1, 0.8, 1.), 12., 16., 0.3, 0.9),
            _ => LocalLight::area(
                at,
                Vec3::X,
                Vec3::Z,
                2.,
                3.,
                Color::rgb(0.2, 1., 0.4),
                6.,
                14.,
            ),
        };
        scene.lights.push(light);
    }
}

fn probe(cases: &[(&str, usize, usize)]) {
    let width = std::env::var("FOLD_WIDTH").map_or(640, |v| v.parse::<u32>().unwrap());
    let height = width * 9 / 16;
    let frames = std::env::var("FOLD_FRAMES").map_or(30, |v| v.parse::<usize>().unwrap());
    let captures = std::env::var_os("FOLD_CAPTURE").map(std::path::PathBuf::from);
    if let Some(dir) = &captures {
        std::fs::create_dir_all(dir).unwrap();
    }
    let scene = SharedScene::default();
    let mut app = App::new();
    let world = app.world_mut();
    world.insert_resource(WindowArea::new(width as f32, height as f32));
    let mut effects = GpuEffects::new();
    effects.insert(1, Viewport::new(Arc::clone(&scene)));
    world.insert_resource(effects);
    world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        EffectSlot::new(1),
    ));
    let mut gpu = Exporter::new().unwrap();
    println!("adapter={} size={width}x{height}", gpu.adapter_name());
    for &(name, blocks, actors) in cases {
        let sweep = std::env::var_os("FOLD_SWEEP").is_some();
        if sweep && name != "mixed" {
            continue;
        }
        let mut next = fixture(blocks, actors);
        if name == "spheres" {
            next.camera.distance = 10.0;
            for cube in &mut next.cubes {
                cube.shape = rndr_motion::Shape::Sphere;
            }
        }
        stress(name, &mut next);
        *scene.lock().unwrap() = next;
        let mut draw = |frame: usize, mode| {
            {
                let mut s = scene.lock().unwrap();
                s.view_mode = mode;
                s.camera.yaw = 0.22 + (frame % 30) as f32 * 0.012;
                for (i, skin) in s.skins.iter_mut().enumerate() {
                    skin.morphs[0] = ((frame + i) % 10) as f32 / 10.0;
                }
            }
            app.update();
            let frame = rndr_paint::frame(&mut app);
            gpu.render_frame(Some(app.world()), &frame, width, height, 1.)
                .unwrap()
        };
        if let Some(dir) = &captures {
            if sweep {
                // Reproduce the timed lit trajectory including the warm-up.
                for i in 0..8 {
                    draw(i, ViewMode::Lit);
                }
                for i in 0..30 {
                    let image = draw(i, ViewMode::Lit);
                    std::fs::write(dir.join(format!("mixed-{i:02}.rgba")), image.rgba).unwrap();
                }
                continue;
            }
            let modes = ViewMode::ALL.into_iter().chain([
                ViewMode::Lit,
                ViewMode::Wireframe,
                ViewMode::Lit,
            ]);
            for (i, mode) in modes.enumerate() {
                let image = draw(i, mode);
                std::fs::write(dir.join(format!("{name}-{i:02}-{mode:?}.rgba")), image.rgba)
                    .unwrap();
            }
        }
        for i in 0..8 {
            draw(i, ViewMode::Lit);
        }
        let mut times = Vec::new();
        for i in 0..frames {
            let start = Instant::now();
            let image = draw(i, ViewMode::Lit);
            times.push(start.elapsed().as_micros());
            std::hint::black_box(image);
        }
        println!("fold {name} us {times:?}");
    }
}

fn pedestrians() -> (rndr_motion::NavMesh, rndr_motion::CrowdSim) {
    use rndr_motion::{CrowdSim, NavAgent, NavMesh};
    let nav = NavMesh::from_grid([0.; 2], [64.; 2], 1., 0., &[]);
    let mut crowd = CrowdSim::new();
    for i in 0..128 {
        let start = Vec3::new(4. + (i % 16) as f32 * 2., 0., 4. + (i / 16) as f32 * 2.);
        let mut agent = NavAgent::new(start, 3., 0.35);
        agent.path = vec![start + Vec3::new(12., 0., 8.)];
        crowd.add_agent(agent);
    }
    (nav, crowd)
}

/// Sync 64 skinned actors and 64 simple proxies. The block grid is scenery,
/// not collision geometry. Move every bone by the root displacement.
fn sync_walkers(scene: &mut Scene3d, crowd: &rndr_motion::CrowdSim) {
    for (i, agent) in crowd.agents.iter().enumerate() {
        let p = agent.position - Vec3::new(19., 0., 11.);
        if let Some(skin) = scene.skins.get(i) {
            let delta = p - scene.cubes[skin.bones[0]].position;
            for &bone in &skin.bones {
                scene.cubes[bone].position += delta;
            }
        } else {
            let proxy = scene.cubes.len() - (crowd.agents.len() - i);
            scene.cubes[proxy].position = p + Vec3::Y * 0.5;
        }
    }
}

/// Deterministic simulation and editor traces. Capture outside the timed section.
#[test]
#[ignore = "release CPU probe"]
fn fold_pipeline() {
    let (nav, mut crowd) = pedestrians();
    let mut trace = Vec::new();
    let mut steps = Vec::new();
    for _ in 0..60 {
        let start = Instant::now();
        crowd.step(&nav, 1. / 60.);
        steps.push(start.elapsed().as_nanos());
        for a in &crowd.agents {
            for x in a
                .position
                .to_array()
                .into_iter()
                .chain(a.velocity.to_array())
            {
                trace.extend(x.to_le_bytes());
            }
            trace.extend(a.waypoint.to_le_bytes());
        }
    }
    println!("step_ns {steps:?}");
    let scene = fixture(400, 64);
    let mut picks = Vec::new();
    let mut count = 0;
    for frame in 0..24 {
        let points: Vec<_> = (0..256)
            .map(|i| {
                [
                    (i % 16) as f32 / 16. + frame as f32 / 384.,
                    (i / 16) as f32 / 16. + 0.03125,
                ]
            })
            .collect();
        let start = Instant::now();
        let hits = scene.pick_many(&points, 16. / 9.);
        picks.push(start.elapsed().as_nanos());
        for hit in hits {
            trace.push(u8::from(hit.is_some()));
            if let Some(h) = hit {
                count += 1;
                trace.extend(h.cube.to_le_bytes());
                trace.extend(format!("{:?}", h.face).bytes());
                for x in [h.uv[0], h.uv[1], h.distance] {
                    trace.extend(x.to_le_bytes());
                }
            }
        }
    }
    assert!(count > 0 && count < 24 * 256);
    println!("pick_ns {picks:?}");
    println!("hit_count {count}");
    if let Some(path) = std::env::var_os("FOLD_TRACE") {
        std::fs::write(path, trace).unwrap();
    }
}

#[test]
#[ignore = "submission vs GPU completion, plus changing actor data"]
fn fold_actors() {
    let (width, height) = (1280, 720);
    let scene = SharedScene::default();
    let mut app = App::new();
    let world = app.world_mut();
    world.insert_resource(WindowArea::new(width as f32, height as f32));
    let mut effects = GpuEffects::new();
    effects.insert(1, Viewport::new(Arc::clone(&scene)));
    world.insert_resource(effects);
    world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        EffectSlot::new(1),
    ));
    let mut gpu = Exporter::new().unwrap();
    let capture = std::env::var_os("FOLD_ACTORS").map(std::path::PathBuf::from);
    if let Some(dir) = &capture {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (name, stride) in [("still", 0), ("partial", 4), ("moving", 1), ("walk", 0)] {
        let (nav, mut crowd) = pedestrians();
        let walk = name == "walk";
        *scene.lock().unwrap() = fixture(100, 64);
        if walk {
            let mut s = scene.lock().unwrap();
            s.cubes.extend((0..64).map(|_| Cube {
                shape: rndr_motion::Shape::Cylinder,
                scale: Vec3::new(0.55, 1., 0.55),
                ..Default::default()
            }));
        }
        let mut pipeline = Vec::new();
        let mut submit = Vec::new();
        let mut total = Vec::new();
        for frame in 0..40 {
            let tick = Instant::now();
            if walk {
                crowd.step(&nav, 1. / 60.);
            }
            {
                let mut s = scene.lock().unwrap();
                if walk {
                    sync_walkers(&mut s, &crowd);
                }
                s.camera.yaw = 0.22 + frame as f32 * 0.012;
                for i in 0..s.skins.len() {
                    if stride > 0 && i % stride == 0 && s.skins[i].bones[0] < s.cubes.len() {
                        let root = s.skins[i].bones[0];
                        s.cubes[root].position.y = (frame as f32 * 0.23).sin() * 0.25;
                        s.cubes[root].look.glow = (frame % 5) as f32 * 0.15;
                    }
                    s.skins[i].morphs[0] = ((frame + i) % 10) as f32 / 10.;
                }
                if capture.is_some() && !walk {
                    match frame {
                        1 => s.skins.reverse(),
                        2 => s.skins[0].bones[0] = usize::MAX,
                        3 => {
                            s.skins.remove(0);
                        }
                        4 => {
                            let root = s.skins[0].bones[0];
                            s.cubes[root].look.opacity = 0.2;
                        }
                        5 => s.view_mode = ViewMode::Wireframe,
                        6 => s.view_mode = ViewMode::Lit,
                        7 => *s = fixture(100, 16),
                        _ => (),
                    }
                }
            }
            app.update();
            let paint = rndr_paint::frame(&mut app);
            if let Some(dir) = &capture {
                let image = gpu
                    .render_frame(Some(app.world()), &paint, width, height, 1.)
                    .unwrap();
                std::fs::write(dir.join(format!("{name}-{frame}.rgba")), image.rgba).unwrap();
                if !walk && frame == 8 {
                    break;
                }
                continue;
            }
            let start = Instant::now();
            gpu.submit_frame(Some(app.world()), &paint, width, height, 1.)
                .unwrap();
            let sent = start.elapsed();
            gpu.wait_submitted().unwrap();
            if frame >= 8 {
                submit.push(sent.as_micros());
                total.push(start.elapsed().as_micros());
                pipeline.push(tick.elapsed().as_micros());
            }
        }
        println!("{name}_pipeline_us {pipeline:?}");
        println!("{name}_submit_us {submit:?}");
        println!("{name}_total_us {total:?}");
    }
}

#[test]
fn batch_selection_matches_individual_rays() {
    use rndr_motion::Shape;
    let mut scene = fixture(16, 4);
    scene.camera.distance = 6.;
    scene.cubes[1].shape = Shape::Sphere;
    scene.cubes[2].shape = Shape::Cylinder;
    scene.cubes[3].shape = Shape::Plane;
    scene.cubes[4].scale = Vec3::ZERO;
    scene.cubes[5].scale.x = -1.;
    scene.cubes[6].rotation = glam::Quat::from_rotation_y(0.43);
    scene.cubes[7] = scene.cubes[8].clone();
    scene.skins[0].bones[0] = usize::MAX;
    let points: Vec<_> = (0..121)
        .map(|i| [(i % 11) as f32 / 10., (i / 11) as f32 / 10.])
        .collect();
    for samples in [&points[..0], &points[..1], &points[..]] {
        let reference: Vec<_> = samples.iter().map(|p| scene.pick(*p, 1.3)).collect();
        assert_eq!(scene.pick_many(samples, 1.3), reference);
    }
}
