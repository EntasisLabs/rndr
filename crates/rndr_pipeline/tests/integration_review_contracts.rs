//! Regression contracts from the creature/asset integration review.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use glam::Vec3;
use rndr_pipeline::{
    bake_high_to_low, bake_high_to_low_with_options, bake_memory_pool_bytes,
    bake_memory_pool_waiters, bake_memory_reserved_bytes, embed_bake_detail_maps,
    estimate_bake_memory_bytes, reserve_bake_memory, set_bake_memory_pool_bytes, AssetPipeline,
    AssetRecipe, BakeConfig, BakeQualityOptions, BakeStageSpec, BakeTriMesh, FullPipelineExecutor,
    GeometrySource, HalfEdgeMesh, LayerSurface, LinearRgb, MaterialLayer, MaterialSlotSpec,
    MaterialStack, Modifier, ModifierStack, MultiresSculpt, MultiresStrokeSpec, PipelineCache,
    RetopoStageSpec, SculptBrushKind, SdfBoolOp, SdfField, SdfPrimitive, SmartMask, StageKind,
    StagePayload, StrokeAlpha, StrokeCurveKind, StrokePoint, MAX_SCULPT_VERTEX_BUDGET,
};

static BAKE_POOL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_bake_pool_test() -> MutexGuard<'static, ()> {
    BAKE_POOL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct RestoreBakePool {
    previous: u64,
}

impl RestoreBakePool {
    fn set(bytes: u64) -> Self {
        let previous = bake_memory_pool_bytes();
        set_bake_memory_pool_bytes(bytes);
        Self { previous }
    }
}

impl Drop for RestoreBakePool {
    fn drop(&mut self) {
        set_bake_memory_pool_bytes(self.previous);
    }
}

fn quad_bake_mesh() -> BakeTriMesh {
    BakeTriMesh {
        positions: vec![
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, 0.5),
            Vec3::new(-0.5, 0.0, 0.5),
        ],
        normals: vec![Vec3::Y; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        triangle_materials: vec![0, 0],
    }
}

fn box_mesh() -> HalfEdgeMesh {
    HalfEdgeMesh::box_mesh(Vec3::splat(1.0))
}

#[test]
fn poly_subdivide_respects_the_vertex_budget() {
    let mut stack = ModifierStack::new(box_mesh());
    stack.push(Modifier::Subdivide { levels: 12 });
    let err = stack
        .evaluate()
        .expect_err("twelve Catmull-Clark levels must hit the vertex budget");
    assert!(
        err.contains("vertex budget"),
        "subdivision should report the memory guard, got {err}"
    );
}

#[test]
fn multires_add_subdivision_level_stops_at_the_vertex_budget() {
    let mesh = box_mesh();
    let positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
    let mut faces = Vec::new();
    for fi in 0..mesh.face_count() {
        let verts = mesh.face_vertices(rndr_pipeline::FaceId(fi as u32));
        for i in 1..verts.len() - 1 {
            faces.push([verts[0].0, verts[i].0, verts[i + 1].0]);
        }
    }
    let mut sculpt = MultiresSculpt::from_triangles(positions, faces);
    for _ in 0..16 {
        let last = sculpt.add_subdivision_level();
        let count = sculpt
            .level(last)
            .map(|level| level.positions.len())
            .unwrap_or(0);
        assert!(
            count <= MAX_SCULPT_VERTEX_BUDGET,
            "multires level {last} grew to {count} vertices"
        );
        if sculpt.next_subdivision_vertex_count() > MAX_SCULPT_VERTEX_BUDGET {
            let before = sculpt.max_level();
            let after = sculpt.add_subdivision_level();
            assert_eq!(before, after);
            break;
        }
    }
}

#[test]
fn embedded_displacement_uses_the_custom_range() {
    let _lock = lock_bake_pool_test();
    let high = BakeTriMesh {
        positions: vec![
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, 0.5),
            Vec3::new(-0.5, 0.0, 0.5),
        ],
        normals: vec![Vec3::Y; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        triangle_materials: vec![0, 0],
    };
    let mut low = high.clone();
    for p in &mut low.positions {
        p.y = 0.0;
    }
    let mut raised = high.clone();
    for p in &mut raised.positions {
        p.y = 0.04;
    }
    let maps = bake_high_to_low(
        &raised,
        &low,
        &BakeConfig {
            width: 16,
            height: 16,
            ao_samples: 2,
            thickness_samples: 1,
            dilation_px: 1,
            ..BakeConfig::default()
        },
    )
    .expect("tiny bake");
    let custom = 0.25;
    assert_ne!(
        maps.displacement_rgba8(custom),
        maps.displacement_rgba8(maps.max_abs_displacement()),
        "a custom displacement_range must change the encoded texels"
    );

    let glb = minimal_glb();
    let embedded = embed_bake_detail_maps(&glb, &maps, custom, 0.02).expect("embed detail maps");
    let json_len = u32::from_le_bytes(embedded[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&embedded[20..20 + json_len]).expect("glb json");
    assert!(
        json.contains("\"max_abs_meters\":0.25") || json.contains("\"max_abs_meters\": 0.25"),
        "embedded GLB must record the custom displacement range, got {json}"
    );
}

fn slot_stack(name: &str, color: LinearRgb, roughness: f32) -> MaterialStack {
    MaterialStack::new(name).with_layer(MaterialLayer::new(
        "Base",
        LayerSurface::solid(color, roughness, 0.0),
        SmartMask::Full,
    ))
}

fn slot_recipe(stack: MaterialStack) -> AssetRecipe {
    let mut field = SdfField::new();
    field.push_with_material(
        SdfBoolOp::Union,
        SdfPrimitive::Sphere {
            center: Vec3::ZERO,
            extent: 0.4,
        },
        0,
    );
    let mut recipe = AssetRecipe::new(
        "slot_cache_prop",
        GeometrySource::Sdf {
            field,
            voxel_size: 0.14,
            narrow_band_voxels: 2.5,
            smooth_iterations: 1,
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 80,
        uv_angle_threshold_deg: 66.0,
        uv_gutter_px: 2,
        uv_atlas_size: 64,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        ao_samples: 4,
        thickness_samples: 2,
        dilation_px: 1,
        supersample: 1,
        ..BakeStageSpec::default()
    };
    recipe.rig.enabled = false;
    recipe.material_slots = vec![MaterialSlotSpec {
        slot: 0,
        name: "flesh".to_string(),
        stack,
    }];
    recipe
}

#[test]
fn material_slot_layer_change_invalidates_the_cached_cook() {
    let _lock = lock_bake_pool_test();
    let mut recipe = slot_recipe(slot_stack("flesh", LinearRgb::new(0.46, 0.32, 0.28), 0.62));
    let first_hash = recipe.stage_hashes()[&StageKind::MaterialCook];
    let mut cache = PipelineCache::new();
    let executor = FullPipelineExecutor::new();
    let first = AssetPipeline::compile(&recipe, &mut cache, &executor).expect("first slot cook");
    let first_albedo = first
        .baked_pbr
        .as_ref()
        .expect("first pbr")
        .albedo_rgba8
        .clone();

    recipe.material_slots[0].stack.layers[0].surface.base_color = LinearRgb::new(0.12, 0.55, 0.18);
    recipe.material_slots[0].stack.layers[0].surface.roughness = 0.21;
    let second_hash = recipe.stage_hashes()[&StageKind::MaterialCook];
    assert_ne!(
        first_hash, second_hash,
        "changing slot layer settings under the same name must change the material cache key"
    );

    let second = AssetPipeline::compile(&recipe, &mut cache, &executor).expect("second slot cook");
    assert!(
        second
            .report
            .stages_executed()
            .contains(&StageKind::MaterialCook),
        "changed slot layers must recook materials, executed={:?}",
        second.report.stages_executed()
    );
    let second_albedo = &second.baked_pbr.as_ref().expect("second pbr").albedo_rgba8;
    assert_ne!(
        first_albedo, *second_albedo,
        "recooked slot layers must change the baked albedo"
    );
}

fn write_gray_png(path: &std::path::Path, value: u8) {
    let file = std::fs::File::create(path).expect("create alpha png");
    let mut encoder = png::Encoder::new(file, 4, 4);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(&[value; 16]).expect("png pixels");
}

fn stroke_recipe(path: &std::path::Path) -> AssetRecipe {
    let mesh = HalfEdgeMesh::box_mesh(Vec3::splat(0.6));
    let mut recipe = AssetRecipe::new(
        "alpha_cache_prop",
        GeometrySource::Multires {
            base_mesh: mesh,
            subdivision_levels: 1,
            stamps: Vec::new(),
            strokes: vec![MultiresStrokeSpec {
                brush: SculptBrushKind::Inflate,
                curve: StrokeCurveKind::Polyline,
                points: vec![StrokePoint {
                    position: Vec3::new(0.0, 0.6, 0.0),
                    radius: 0.35,
                    pressure: 1.0,
                }],
                strength: 0.2,
                spacing: 0.5,
                alpha: StrokeAlpha::ImagePath {
                    path: path.to_string_lossy().into_owned(),
                },
                mirror: None,
                level: 1,
            }],
        },
    );
    recipe.retopo.enabled = false;
    recipe.bake.enabled = false;
    recipe.rig.enabled = false;
    recipe
}

#[test]
fn replaced_stroke_image_at_the_same_path_invalidates_source_geometry() {
    let dir = std::env::temp_dir().join(format!(
        "rndr_stroke_alpha_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("alpha.png");
    write_gray_png(&path, 255);

    let recipe = stroke_recipe(&path);
    let first_hash = recipe.stage_hashes()[&StageKind::SourceGeometry];
    let mut cache = PipelineCache::new();
    let executor = FullPipelineExecutor::new();
    let first =
        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("first stroke compile");
    let first_positions = first.high_poly.positions.clone();

    write_gray_png(&path, 0);
    let second_hash = recipe.stage_hashes()[&StageKind::SourceGeometry];
    assert_ne!(
        first_hash, second_hash,
        "replacing image bytes at the same path must change the source cache key"
    );
    let second =
        AssetPipeline::compile(&recipe, &mut cache, &executor).expect("second stroke compile");
    assert!(
        second
            .report
            .stages_executed()
            .contains(&StageKind::SourceGeometry),
        "replaced alpha image must rebuild source geometry, executed={:?}",
        second.report.stages_executed()
    );
    assert_ne!(
        first_positions, second.high_poly.positions,
        "replaced alpha image must change sculpted positions"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn detail_recipe() -> AssetRecipe {
    let mut field = SdfField::new();
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::Sphere {
            center: Vec3::ZERO,
            extent: 0.4,
        },
    );
    let mut recipe = AssetRecipe::new(
        "shared_bake_maps",
        GeometrySource::Sdf {
            field,
            voxel_size: 0.14,
            narrow_band_voxels: 2.5,
            smooth_iterations: 1,
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 80,
        uv_angle_threshold_deg: 66.0,
        uv_gutter_px: 2,
        uv_atlas_size: 64,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        ao_samples: 4,
        thickness_samples: 2,
        dilation_px: 1,
        supersample: 1,
        export_detail_maps: true,
        ..BakeStageSpec::default()
    };
    recipe.rig.enabled = false;
    recipe
}

#[test]
fn bake_over_budget_is_refused_and_detail_maps_are_shared() {
    let _lock = lock_bake_pool_test();
    let high = BakeTriMesh {
        positions: vec![
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, 0.5),
            Vec3::new(-0.5, 0.0, 0.5),
        ],
        normals: vec![Vec3::Y; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        triangle_materials: vec![0, 0],
    };
    let err = bake_high_to_low_with_options(
        &high,
        &high,
        &BakeQualityOptions {
            base: BakeConfig {
                width: 64,
                height: 64,
                ao_samples: 2,
                thickness_samples: 1,
                dilation_px: 1,
                ..BakeConfig::default()
            },
            supersample: 1,
            tile_size: 0,
            memory_budget_bytes: 1024,
        },
    )
    .expect_err("64x64 bake must exceed a 1024-byte budget");
    assert!(
        err.contains("bake memory budget exceeded"),
        "over-budget bake should name the budget, got {err}"
    );

    let mut recipe = detail_recipe();
    recipe.bake.memory_budget_bytes = 1024;
    let mut refused_cache = PipelineCache::new();
    let refused = AssetPipeline::compile(&recipe, &mut refused_cache, &FullPipelineExecutor::new())
        .expect_err("pipeline bake over budget must fail");
    assert!(
        refused.contains("bake memory budget exceeded"),
        "pipeline refusal should name the budget, got {refused}"
    );

    recipe.bake.memory_budget_bytes = 0;
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &FullPipelineExecutor::new())
        .expect("shared-map compile");
    let exported = compiled.detail_maps.as_ref().expect("detail maps retained");
    let bake_hash = recipe.stage_hashes()[&StageKind::HighToLowBake];
    let cached = match cache.get(StageKind::HighToLowBake, bake_hash) {
        Some(StagePayload::HighToLowBake(Some(result))) => {
            result.maps.as_ref().expect("cached bake maps")
        }
        other => panic!("expected cached bake maps, got {other:?}"),
    };
    assert!(
        Arc::ptr_eq(exported, cached),
        "compiled detail maps must share the cached bake atlas"
    );
    let cloned = compiled.clone();
    assert!(
        Arc::ptr_eq(
            compiled.detail_maps.as_ref().unwrap(),
            cloned.detail_maps.as_ref().unwrap()
        ),
        "cloning a compiled asset must not duplicate bake maps"
    );
}

#[test]
fn concurrent_bakes_that_exceed_the_pool_serialize_and_both_succeed() {
    let _lock = lock_bake_pool_test();
    let width = 256;
    let height = 256;
    let needed = estimate_bake_memory_bytes(width, height, 1, 0);
    let _restore = RestoreBakePool::set(needed + needed / 2);
    let mesh = quad_bake_mesh();
    let options = BakeQualityOptions {
        base: BakeConfig {
            width,
            height,
            ao_samples: 24,
            thickness_samples: 8,
            dilation_px: 2,
            ..BakeConfig::default()
        },
        supersample: 1,
        tile_size: 0,
        memory_budget_bytes: 0,
    };

    let first_mesh = mesh.clone();
    let first_options = options;
    let first = thread::spawn(move || {
        bake_high_to_low_with_options(&first_mesh, &first_mesh, &first_options)
    });

    let start = Instant::now();
    while bake_memory_reserved_bytes() < needed {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "first bake never reserved pool capacity"
        );
        thread::sleep(Duration::from_millis(5));
    }

    let second_mesh = mesh.clone();
    let second =
        thread::spawn(move || bake_high_to_low_with_options(&second_mesh, &second_mesh, &options));

    let wait_start = Instant::now();
    let mut saw_waiter = false;
    while wait_start.elapsed() < Duration::from_secs(10) {
        if bake_memory_pool_waiters() > 0 {
            saw_waiter = true;
            break;
        }
        if second.is_finished() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        saw_waiter,
        "second bake should wait while the first holds the pool"
    );

    first
        .join()
        .expect("first bake thread")
        .expect("first bake should succeed");
    second
        .join()
        .expect("second bake thread")
        .expect("second bake should succeed after waiting");
    assert_eq!(bake_memory_reserved_bytes(), 0);
}

#[test]
fn bake_memory_reservation_is_released_after_an_error() {
    let _lock = lock_bake_pool_test();
    let needed = estimate_bake_memory_bytes(64, 64, 1, 0);
    let before = bake_memory_reserved_bytes();
    let result: Result<(), String> = (|| {
        let _reservation = reserve_bake_memory(needed, 0)?;
        assert!(bake_memory_reserved_bytes() >= before + needed);
        Err("forced bake failure after reservation".to_string())
    })();
    assert!(result.is_err());
    assert_eq!(
        bake_memory_reserved_bytes(),
        before,
        "reservation must release when the bake returns an error"
    );

    let panicked = std::panic::catch_unwind(|| {
        let _reservation = reserve_bake_memory(needed, 0).expect("reserve before panic");
        panic!("forced bake panic after reservation");
    });
    assert!(panicked.is_err());
    assert_eq!(
        bake_memory_reserved_bytes(),
        before,
        "reservation must release when the bake panics"
    );
}

fn minimal_glb() -> Vec<u8> {
    let json = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":0}],"materials":[{"name":"slot"}]}"#;
    let json_pad = (4 - (json.len() % 4)) % 4;
    let json_len = json.len() + json_pad;
    let total = 12 + 8 + json_len;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_len as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json);
    out.extend(std::iter::repeat_n(b' ', json_pad));
    out
}
