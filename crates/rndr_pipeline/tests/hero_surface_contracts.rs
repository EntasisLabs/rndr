//! Contracts for sculpt-grade surfaces, per-region materials, and asset framing.

use glam::Vec3;
use rndr_pipeline::{
    build_sculpt_surface, extract_surface_mesh, fit_asset_camera, AssetPipeline, AssetRecipe,
    AssetView, BakeStageSpec, FullPipelineExecutor, GeometrySource, LayerSurface, LinearRgb,
    MaterialLayer, MaterialSlotSpec, MaterialStack, PipelineCache, RetopoStageSpec,
    SculptSurfaceSpec, SdfBoolOp, SdfField, SdfPrimitive, SmartMask, SparseSdfGrid,
};

fn two_slot_field() -> SdfField {
    let mut field = SdfField::new();
    field.push_with_material(
        SdfBoolOp::Union,
        SdfPrimitive::Sphere {
            center: Vec3::new(0.0, 0.55, 0.0),
            extent: 0.42,
        },
        0,
    );
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Sphere {
            center: Vec3::new(0.0, 1.05, 0.0),
            extent: 0.22,
        },
        1,
    );
    field
}

fn solid_stack(name: &str, color: LinearRgb, roughness: f32, metallic: f32) -> MaterialStack {
    MaterialStack::new(name).with_layer(MaterialLayer::new(
        "Base",
        LayerSurface::solid(color, roughness, metallic),
        SmartMask::Full,
    ))
}

#[test]
fn sculpt_surface_projects_closer_than_voxel_extract() {
    let field = two_slot_field();
    let voxel = 0.05;
    let grid = SparseSdfGrid::sample_from_field(&field, voxel, 2.5);
    let raw = extract_surface_mesh(&grid, Some(&field));
    let sculpt = build_sculpt_surface(&SculptSurfaceSpec {
        field: field.clone(),
        voxel_size: voxel,
        subdivision_levels: 1,
        ..SculptSurfaceSpec::default()
    })
    .expect("sculpt surface");

    let raw_err = mean_sdf_error(&raw.positions, &field);
    let sculpt_err = mean_sdf_error(&sculpt.positions, &field);
    assert!(
        sculpt_err < raw_err,
        "sculpt SDF error {sculpt_err} should beat voxel error {raw_err}"
    );
}

#[test]
fn sculpt_surface_recipe_keeps_material_ids_and_slot_cook() {
    let field = two_slot_field();
    let mut recipe = AssetRecipe::new(
        "two_slot_hero",
        GeometrySource::SculptSurface {
            field,
            voxel_size: 0.045,
            narrow_band_voxels: 2.5,
            subdivision_levels: 1,
            project_to_sdf: true,
            crease_angle_deg: 40.0,
            max_vertices: 80_000,
            micro_amplitude: 0.004,
            micro_frequency: 22.0,
            micro_octaves: 3,
            micro_seed: 7,
            chain_runs: Vec::new(),
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 2_400,
        uv_angle_threshold_deg: 60.0,
        uv_gutter_px: 2,
        uv_atlas_size: 256,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 128,
        texture_height: 128,
        cage_offset: 0.04,
        max_ray_distance: 0.2,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        supersample: 1,
        ..BakeStageSpec::default()
    };
    recipe.material_slots = vec![
        MaterialSlotSpec {
            slot: 0,
            name: "flesh".to_string(),
            stack: solid_stack("flesh", LinearRgb::new(0.46, 0.32, 0.28), 0.62, 0.0),
        },
        MaterialSlotSpec {
            slot: 1,
            name: "bone".to_string(),
            stack: solid_stack("bone", LinearRgb::new(0.78, 0.74, 0.66), 0.48, 0.0),
        },
    ];

    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &FullPipelineExecutor::new())
        .expect("compile sculpt surface recipe");
    assert!(compiled.high_poly.triangle_count() > 200);
    assert!(
        compiled.high_poly.triangle_materials.contains(&1),
        "head slot should survive onto the high-poly mesh"
    );
    let pbr = compiled.baked_pbr.expect("slot cook");
    let mut saw_flesh = false;
    let mut saw_bone = false;
    for px in pbr.albedo_rgba8.as_chunks::<4>().0 {
        if px[0] > 140 && px[1] > 130 {
            saw_bone = true;
        }
        if px[0] > 90 && px[0] < 140 && px[1] < 100 {
            saw_flesh = true;
        }
    }
    assert!(
        saw_flesh && saw_bone,
        "slot cook should write both flesh and bone albedo"
    );
    let glb = compiled.glb_bytes.expect("glb");
    assert!(glb.starts_with(b"glTF"));
}

#[test]
fn existing_sdf_defaults_still_compile() {
    let mut field = SdfField::new();
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::Sphere {
            center: Vec3::Y * 0.5,
            extent: 0.4,
        },
    );
    let recipe = AssetRecipe::new(
        "legacy_sdf",
        GeometrySource::Sdf {
            field,
            voxel_size: 0.12,
            narrow_band_voxels: 2.5,
            smooth_iterations: 0,
        },
    );
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &FullPipelineExecutor::new())
        .expect("legacy sdf compile");
    assert!(compiled.high_poly.triangle_count() > 0);
}

#[test]
fn fit_camera_frames_tall_and_small_bounds() {
    let tall = fit_asset_camera(
        [Vec3::new(-0.5, 0.0, -0.3), Vec3::new(0.5, 2.3, 0.3)],
        AssetView::ThreeQuarter,
        16.0 / 9.0,
    );
    let visible = 2.0 * tall.distance * (tall.fov_y * 0.5).tan();
    assert!(visible > 2.3);
    let small = fit_asset_camera(
        [Vec3::new(-0.05, 0.0, -0.05), Vec3::new(0.05, 0.18, 0.05)],
        AssetView::Front,
        1.0,
    );
    assert!(small.distance < tall.distance);
}

fn mean_sdf_error(positions: &[Vec3], field: &SdfField) -> f32 {
    let mut sum = 0.0;
    for &p in positions {
        sum += field.evaluate(p).abs();
    }
    sum / positions.len().max(1) as f32
}
