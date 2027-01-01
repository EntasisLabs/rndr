//! End-to-end integration contracts for `rndr_pipeline` Wave 1 + Wave 2.
//!
//! Verifies that BOTH an organic SDF creature (horned winged dragon) and a
//! hard-surface kitbash robot (asymmetric mech with chamfer wear) compile cleanly
//! through all 7 stages of [`AssetPipeline`] via [`FullPipelineExecutor`] into
//! valid `rndr_motion::Model` `.glb` assets, with exact Merkle cache reuse.

use std::f32::consts::FRAC_PI_2;
use std::io::Cursor;

use glam::{Quat, Vec3};
use rndr_character::{Character, PbrExtensions};
use rndr_core::Color;
use rndr_motion::{BrushAlpha, Form, Model, SculptBrush};
use rndr_pipeline::{
    auto_retopologize, bake_high_to_low, bake_high_to_low_with_options, compute_uv_stretch,
    compute_vertex_tangents, extract_surface_mesh, unwrap_and_pack_uvs,
    unwrap_and_pack_uvs_with_options, AnatomyAttachment, AnatomyKind, AssemblyNode, AssetPipeline,
    AssetRecipe, BakeConfig, BakeQualityOptions, BakeStageSpec, BakeTriMesh, ClothCollider,
    ClothSimConfig, ClothSimulator, CorrectiveShapeSpec, CreatureMaterialSpec, CustomMaskBitmap,
    EdgeId, FullPipelineExecutor, GeometrySource, HalfEdgeMesh, KitbashAssembly, KitbashPart,
    LayerSurface, LinearRgb, LodStageSpec, MaterialLayer, MaterialStack, MaterialStageSpec,
    MultiresAlphaKind, MultiresStampSpec, PbrSurfaceHints, PipelineCache, ProxyBuildConfig,
    RetopoConfig, RetopoStageSpec, RigStageSpec, SdfBoolOp, SdfField, SdfPrimitive, SmartMask,
    SparseSdfGrid, StageKind, UvPackOptions, UvPackingMode, UvUnwrapConfig,
};

fn decode_png_rgba8(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("valid PNG frame");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn parse_glb_chunks(glb: &[u8]) -> (serde_json::Value, &[u8]) {
    assert!(glb.len() >= 28, "GLB too short");
    assert_eq!(&glb[0..4], b"glTF");
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    assert_eq!(&glb[16..20], b"JSON");
    let json_end = 20 + json_len;
    let doc: serde_json::Value =
        serde_json::from_slice(&glb[20..json_end]).expect("valid glTF JSON chunk");
    let bin_len = u32::from_le_bytes(glb[json_end..json_end + 4].try_into().unwrap()) as usize;
    assert_eq!(&glb[json_end + 4..json_end + 8], b"BIN\0");
    let bin_start = json_end + 8;
    let bin = &glb[bin_start..bin_start + bin_len];
    (doc, bin)
}

fn glb_image_bytes<'a>(doc: &serde_json::Value, bin: &'a [u8], image_idx: usize) -> &'a [u8] {
    let img = &doc["images"][image_idx];
    assert_eq!(img["mimeType"].as_str(), Some("image/png"));
    let view_idx = img["bufferView"].as_u64().expect("image bufferView") as usize;
    let view = &doc["bufferViews"][view_idx];
    let offset = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let length = view["byteLength"].as_u64().expect("bufferView byteLength") as usize;
    &bin[offset..offset + length]
}

fn build_creature_sdf() -> SdfField {
    let mut field = SdfField::new();
    // Torso
    field.push_with_material(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.02, 0.15),
            half_axes: Vec3::new(0.32, 0.28, 0.62),
        },
        0,
    );
    // Neck + head
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.12 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.0, 1.08, 0.58),
            end: Vec3::new(0.0, 1.36, 1.02),
            thickness: 0.14,
        },
        0,
    );
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::Sphere {
            center: Vec3::new(0.0, 1.38, 1.08),
            extent: 0.20,
        },
        0,
    );
    // Sculpted horns blended seamlessly into skull
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::CurvedHorn {
            base: Vec3::new(0.11, 1.50, 1.00),
            mid: Vec3::new(0.24, 1.72, 0.88),
            tip: Vec3::new(0.22, 1.88, 0.66),
            base_thickness: 0.055,
            tip_thickness: 0.015,
        },
        1,
    );
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::CurvedHorn {
            base: Vec3::new(-0.11, 1.50, 1.00),
            mid: Vec3::new(-0.24, 1.72, 0.88),
            tip: Vec3::new(-0.22, 1.88, 0.66),
            base_thickness: 0.055,
            tip_thickness: 0.015,
        },
        1,
    );
    // Tapered tail
    field.push_with_material(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 0.96, -0.45),
            end: Vec3::new(0.0, 0.82, -1.45),
            start_thickness: 0.16,
            end_thickness: 0.04,
        },
        0,
    );
    field
}

#[test]
fn creature_end_to_end_full_pipeline_and_incremental_material_cache() {
    let mut recipe = AssetRecipe::new(
        "wyvern_creature",
        GeometrySource::Sdf {
            field: build_creature_sdf(),
            voxel_size: 0.11,
            narrow_band_voxels: 2.5,
            smooth_iterations: 1,
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 320,
        uv_angle_threshold_deg: 66.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        cage_offset: 0.06,
        max_ray_distance: 0.30,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "organic_creature_hide".to_string(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig = RigStageSpec {
        enabled: true,
        template_name: "winged_dragon".to_string(),
        scale: 1.0,
        revision_tag: 1,
    };
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.6, 0.35],
        distances: vec![10.0, 25.0, 60.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let executor = FullPipelineExecutor::new()
        .with_material(CreatureMaterialSpec::new("Hide", Color::WHITE, 0.55, 0.0))
        .with_material(CreatureMaterialSpec::new("Horn", Color::WHITE, 0.35, 0.05))
        .with_material(CreatureMaterialSpec::new("Wing", Color::WHITE, 0.45, 0.0))
        .with_attachment(AnatomyAttachment {
            name: "left_crown_horn".to_string(),
            attach_bone: "LeftHornSocket".to_string(),
            local_offset: Vec3::ZERO,
            local_rotation: Quat::IDENTITY,
            kind: AnatomyKind::CurvedHorn {
                length: 0.42,
                base_thickness: 0.055,
                tip_thickness: 0.012,
                curl_angle_rad: 0.75,
                segments: 8,
                sides: 6,
            },
            material_slot: 1,
        })
        .with_attachment(AnatomyAttachment {
            name: "right_crown_horn".to_string(),
            attach_bone: "RightHornSocket".to_string(),
            local_offset: Vec3::ZERO,
            local_rotation: Quat::IDENTITY,
            kind: AnatomyKind::CurvedHorn {
                length: 0.42,
                base_thickness: 0.055,
                tip_thickness: 0.012,
                curl_angle_rad: -0.75,
                segments: 8,
                sides: 6,
            },
            material_slot: 1,
        })
        .with_attachment(AnatomyAttachment {
            name: "left_wing_membrane".to_string(),
            attach_bone: "LeftWingShoulder".to_string(),
            local_offset: Vec3::ZERO,
            local_rotation: Quat::IDENTITY,
            kind: AnatomyKind::WingMembrane {
                span: 1.8,
                chord: 0.85,
                subdivisions: 6,
            },
            material_slot: 2,
        })
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "wing_fold_bulge".to_string(),
            driven_bone: "LeftWingShoulder".to_string(),
            trigger_axis: Vec3::Z,
            trigger_angle_rad: 0.85,
            bulge_direction: Vec3::Y,
            bulge_amplitude: 0.04,
            influence_extent: 0.55,
        });

    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("creature full pipeline compile should succeed");

    // 1. Cold run executed all 7 stages.
    assert_eq!(compiled.report.stages_executed().len(), 7);
    assert!(compiled.report.stages_cached().is_empty());

    // 2. Retopo + UV unwrap produced valid reduced mesh in [0, 1]^2.
    assert!(compiled.high_poly.triangle_count() > 0);
    assert!(compiled.low_poly.triangle_count() > 0);
    assert!(compiled.low_poly.triangle_count() <= compiled.high_poly.triangle_count());
    for &[u, v] in &compiled.low_poly.uvs {
        assert!(
            (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v),
            "UV ({u}, {v}) out of [0, 1]^2"
        );
    }

    // 3. High-to-low bake + smart material stack produced real 32x32 PBR maps.
    let masks = compiled
        .geometry_masks
        .as_ref()
        .expect("high-to-low bake must output GeometryMasks");
    assert_eq!((masks.width, masks.height), (32, 32));
    let pbr = compiled
        .baked_pbr
        .as_ref()
        .expect("material cook must output BakedPbrMaps");
    assert_eq!((pbr.width, pbr.height), (32, 32));
    assert_eq!(pbr.albedo_rgba8.len(), 32 * 32 * 4);
    assert_eq!(pbr.metallic_roughness_rgba8.len(), 32 * 32 * 4);
    assert_eq!(pbr.height_field.len(), 32 * 32);

    // 4. Rig produced 38 dragon bones + corrective morph + skin-aware LODs.
    let rig = compiled.rig.as_ref().expect("creature rig must be built");
    assert_eq!(rig.bone_count, 38);
    assert_eq!(rig.morph_count, 1);
    assert!(!rig.skin_input.skin.is_empty());
    assert_eq!(rig.skin_input.morph_targets.len(), 1);
    assert_eq!(compiled.lod_chain.levels().len(), 3);
    assert!(
        compiled.lod_chain.levels()[0].mesh.triangle_count()
            >= compiled.lod_chain.levels()[1].mesh.triangle_count()
    );
    assert!(
        compiled.lod_chain.levels()[1].mesh.triangle_count()
            >= compiled.lod_chain.levels()[2].mesh.triangle_count()
    );

    // 5. Final .glb parses cleanly with BOTH rndr_motion::Model::read and rndr_character::Character::read,
    //    embedding the cooked PBR albedo, normal, and metallic-roughness PNG textures.
    let glb = compiled
        .glb_bytes
        .as_ref()
        .expect("compiled creature must emit .glb bytes");
    let model =
        Model::read(glb.clone()).expect("creature .glb must parse as valid rndr_motion::Model");
    assert!(model.has_pictures());
    assert!(model.bone_names().len() >= 38);
    assert!(model.morph_names().contains(&"wing_fold_bulge"));

    let character =
        Character::read(glb.clone()).expect("creature .glb must parse as valid Character");
    assert_eq!(character.rig.bones().count(), 38);
    assert_eq!(character.mesh.shapes.len(), 1);
    let mat0 = &character.materials[0];
    let color_pic = mat0
        .maps
        .color
        .as_ref()
        .expect("creature .glb material[0] must embed baseColorTexture");
    let bumps_pic = mat0
        .maps
        .bumps
        .as_ref()
        .expect("creature .glb material[0] must embed normalTexture");
    let surface_pic = mat0
        .maps
        .surface
        .as_ref()
        .expect("creature .glb material[0] must embed metallicRoughnessTexture");

    let (w, h, initial_glb_albedo) = decode_png_rgba8(color_pic.file());
    assert_eq!((w, h), (32, 32));
    assert_eq!(initial_glb_albedo, pbr.albedo_rgba8);
    let (_, _, initial_glb_bumps) = decode_png_rgba8(bumps_pic.file());
    assert_eq!(initial_glb_bumps, pbr.bake_normal_map());
    let (_, _, initial_glb_surface) = decode_png_rgba8(surface_pic.file());
    assert_eq!(initial_glb_surface, pbr.metallic_roughness_rgba8);

    // 6. Warm recompile hits 100% cache.
    let cached_run = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("warm recompile should succeed");
    assert!(cached_run.report.stages_executed().is_empty());
    assert_eq!(cached_run.report.stages_cached().len(), 7);

    // 7. Tweaking ONLY material color re-executes ONLY MaterialCook + GlbPackage
    //    and updates the embedded baseColorTexture inside the exported .glb while
    //    preserving the full 38-bone rig and corrective morph targets.
    let mut recolored = recipe.clone();
    recolored
        .material
        .colors
        .insert("base_skin".to_string(), [0.42, 0.16, 0.14]);
    let tweaked = AssetPipeline::compile(&recolored, &mut cache, &executor)
        .expect("material tweak recompile should succeed");
    assert_eq!(
        tweaked.report.stages_executed(),
        vec![StageKind::MaterialCook, StageKind::GlbPackage]
    );
    assert_eq!(tweaked.report.stages_cached().len(), 5);
    let tweaked_pbr = tweaked
        .baked_pbr
        .as_ref()
        .expect("recolored compile must produce BakedPbrMaps");
    assert_ne!(tweaked_pbr.albedo_rgba8, pbr.albedo_rgba8);

    let tweaked_glb = tweaked
        .glb_bytes
        .as_ref()
        .expect("recolored creature must emit updated .glb bytes");
    assert_ne!(tweaked_glb, glb);

    let tweaked_model = Model::read(tweaked_glb.clone())
        .expect("recolored creature .glb must parse as valid rndr_motion::Model");
    assert!(tweaked_model.has_pictures());
    assert!(tweaked_model.bone_names().len() >= 38);
    assert!(tweaked_model.morph_names().contains(&"wing_fold_bulge"));

    let tweaked_char = Character::read(tweaked_glb.clone())
        .expect("recolored creature .glb must parse as valid Character");
    assert_eq!(tweaked_char.rig.bones().count(), 38);
    assert_eq!(tweaked_char.mesh.shapes.len(), 1);
    let tweaked_mat0 = &tweaked_char.materials[0];
    assert!(tweaked_mat0.maps.bumps.is_some());
    assert!(tweaked_mat0.maps.surface.is_some());
    let (_, _, tweaked_glb_albedo) = decode_png_rgba8(
        tweaked_mat0
            .maps
            .color
            .as_ref()
            .expect("recolored .glb must embed baseColorTexture")
            .file(),
    );
    assert_ne!(tweaked_glb_albedo, initial_glb_albedo);
    assert_eq!(tweaked_glb_albedo, tweaked_pbr.albedo_rgba8);
}

fn build_robot_kitbash() -> KitbashAssembly {
    let mut chassis = HalfEdgeMesh::box_mesh(Vec3::new(0.38, 0.44, 0.28));
    let all_edges: Vec<EdgeId> = (0..chassis.edge_count() as u32).map(EdgeId).collect();
    for &edge in &all_edges {
        chassis.set_bevel_weight(edge, 1.0).expect("bevel weight");
    }
    chassis
        .bevel_edges(&all_edges, 0.06)
        .expect("chassis bevel");

    // Reuse rndr_motion::Form parametric CAD extrusion for armored shoulder housing.
    let housing_sketch = rndr_motion::Sketch {
        outline: vec![
            rndr_motion::Corner::sharp([-0.14, -0.14]),
            rndr_motion::Corner::sharp([0.14, -0.14]),
            rndr_motion::Corner::sharp([0.18, 0.14]),
            rndr_motion::Corner::sharp([-0.18, 0.14]),
        ],
        holes: Vec::new(),
        make: rndr_motion::Make::Standing,
        thick: 0.35,
        soft: 0.0,
    };
    let housing_form = Form::new(housing_sketch).expect("cannon housing form");

    let barrel = HalfEdgeMesh::cylinder_mesh(0.11, 0.65, 10);

    let mut assembly = KitbashAssembly::new();
    assembly.add_part(KitbashPart {
        name: "chassis".to_string(),
        pivot: Vec3::ZERO,
        mesh: chassis,
    });
    assembly
        .add_form_part("cannon_housing", Vec3::ZERO, &housing_form)
        .expect("add_form_part");
    assembly.add_part(KitbashPart {
        name: "cannon_barrel".to_string(),
        pivot: Vec3::ZERO,
        mesh: barrel,
    });

    let torso = assembly
        .add_node(AssemblyNode {
            name: "torso".to_string(),
            part_name: "chassis".to_string(),
            parent: None,
            translation: Vec3::new(0.0, 1.75, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        })
        .expect("torso node");
    let housing = assembly
        .add_node(AssemblyNode {
            name: "cannon_mount".to_string(),
            part_name: "cannon_housing".to_string(),
            parent: Some(torso),
            translation: Vec3::new(-0.56, 0.15, 0.05),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        })
        .expect("cannon mount node");
    assembly
        .add_node(AssemblyNode {
            name: "right_cannon".to_string(),
            part_name: "cannon_barrel".to_string(),
            parent: Some(housing),
            translation: Vec3::new(0.0, 0.0, 0.30),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            scale: Vec3::ONE,
        })
        .expect("cannon barrel node");
    assembly
}

#[test]
fn robot_end_to_end_full_pipeline_and_incremental_lod_cache() {
    let mut recipe = AssetRecipe::new(
        "vanguard_mech",
        GeometrySource::Kitbash {
            assembly: build_robot_kitbash(),
            auto_smooth_deg: 35.0,
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 0, // preserve hard-surface chamfer silhouette while unwrapping UVs
        uv_angle_threshold_deg: 45.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        cage_offset: 0.05,
        max_ray_distance: 0.25,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "worn_robot_armor".to_string(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig = RigStageSpec {
        enabled: true,
        template_name: "asymmetric_mech".to_string(),
        scale: 1.0,
        revision_tag: 1,
    };
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.65, 0.40],
        distances: vec![12.0, 30.0, 75.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let executor = FullPipelineExecutor::new()
        .with_material(CreatureMaterialSpec::new("Armor", Color::WHITE, 0.42, 0.25))
        .with_material(CreatureMaterialSpec::new("Steel", Color::WHITE, 0.24, 0.90))
        .with_attachment(AnatomyAttachment {
            name: "chest_plate".to_string(),
            attach_bone: "Torso".to_string(),
            local_offset: Vec3::new(0.0, 0.06, 0.34),
            local_rotation: Quat::IDENTITY,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.52, 0.36, 0.07),
                bevel: 0.015,
            },
            material_slot: 0,
        })
        .with_attachment(AnatomyAttachment {
            name: "cannon_shield".to_string(),
            attach_bone: "RightCannonArm0".to_string(),
            local_offset: Vec3::new(-0.08, 0.04, 0.18),
            local_rotation: Quat::IDENTITY,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.24, 0.28, 0.05),
                bevel: 0.01,
            },
            material_slot: 1,
        })
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "claw_hydraulic_flex".to_string(),
            driven_bone: "LeftClawArm1".to_string(),
            trigger_axis: Vec3::X,
            trigger_angle_rad: 1.0,
            bulge_direction: Vec3::Z,
            bulge_amplitude: 0.02,
            influence_extent: 0.35,
        });

    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("robot full pipeline compile should succeed");

    assert_eq!(compiled.report.stages_executed().len(), 7);
    assert!(compiled.geometry_masks.is_some());
    assert!(compiled.baked_pbr.is_some());

    let rig = compiled.rig.as_ref().expect("robot rig must be built");
    assert_eq!(rig.bone_count, 20);
    assert_eq!(compiled.lod_chain.levels().len(), 3);
    assert!(
        compiled.lod_chain.levels()[0].mesh.triangle_count()
            >= compiled.lod_chain.levels()[2].mesh.triangle_count()
    );

    let glb = compiled
        .glb_bytes
        .as_ref()
        .expect("compiled robot must emit .glb bytes");
    let model =
        Model::read(glb.clone()).expect("robot .glb must parse as valid rndr_motion::Model");
    assert!(model.has_pictures());
    assert!(model.bone_names().len() >= 20);

    let robot_char =
        Character::read(glb.clone()).expect("robot .glb must parse as valid Character");
    let robot_mat0 = &robot_char.materials[0];
    let robot_color = robot_mat0
        .maps
        .color
        .as_ref()
        .expect("robot .glb must embed baseColorTexture");
    assert!(robot_mat0.maps.bumps.is_some());
    assert!(robot_mat0.maps.surface.is_some());
    let (_, _, robot_albedo) = decode_png_rgba8(robot_color.file());
    assert_eq!(
        robot_albedo,
        compiled.baked_pbr.as_ref().unwrap().albedo_rgba8
    );

    // Tweaking ONLY LOD ratios re-runs ONLY SkinAwareLods + GlbPackage.
    let mut lod_tweak = recipe.clone();
    lod_tweak.lods.ratios = vec![1.0, 0.5, 0.25];
    let updated = AssetPipeline::compile(&lod_tweak, &mut cache, &executor)
        .expect("lod tweak recompile should succeed");
    assert_eq!(
        updated.report.stages_executed(),
        vec![StageKind::SkinAwareLods, StageKind::GlbPackage]
    );
    assert_eq!(updated.report.stages_cached().len(), 5);
}

#[test]
fn unrigged_static_asset_embeds_cooked_pbr_textures_in_glb() {
    let mut recipe = AssetRecipe::new(
        "armored_supply_crate",
        GeometrySource::Kitbash {
            assembly: build_robot_kitbash(),
            auto_smooth_deg: 35.0,
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 0,
        uv_angle_threshold_deg: 50.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        cage_offset: 0.05,
        max_ray_distance: 0.25,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "worn_robot_armor".to_string(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig.enabled = false;
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.5],
        distances: vec![15.0, 45.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let executor = FullPipelineExecutor::new();
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("unrigged static asset compile should succeed");

    assert!(compiled.rig.is_none());
    let pbr = compiled
        .baked_pbr
        .as_ref()
        .expect("unrigged asset must cook BakedPbrMaps");
    let glb = compiled
        .glb_bytes
        .as_ref()
        .expect("unrigged asset must emit .glb bytes");

    let model =
        Model::read(glb.clone()).expect("unrigged .glb must parse as valid rndr_motion::Model");
    assert!(model.has_pictures());
    // `rndr_motion::Model::read` always synthesizes 1 rigid root transform for an unskinned mesh.
    assert_eq!(model.bone_names().len(), 1);

    let (doc, bin) = parse_glb_chunks(glb);
    assert!(
        doc.get("skins").is_none(),
        "unrigged GLB must have no skins"
    );
    let nodes = doc["nodes"].as_array().expect("nodes array");
    assert_eq!(nodes.len(), 1, "unrigged GLB must have only the mesh node");
    assert!(
        nodes[0].get("skin").is_none(),
        "unrigged mesh node must not reference a skin"
    );
    let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
    assert!(attrs.get("JOINTS_0").is_none());
    assert!(attrs.get("WEIGHTS_0").is_none());
    let mat0 = &doc["materials"][0];
    let pbr_mr = &mat0["pbrMetallicRoughness"];
    assert_eq!(
        pbr_mr["baseColorFactor"],
        serde_json::json!([1.0, 1.0, 1.0, 1.0])
    );
    assert_eq!(pbr_mr["metallicFactor"], serde_json::json!(1.0));
    assert_eq!(pbr_mr["roughnessFactor"], serde_json::json!(1.0));
    let color_idx = pbr_mr["baseColorTexture"]["index"]
        .as_u64()
        .expect("baseColorTexture index") as usize;
    let mr_idx = pbr_mr["metallicRoughnessTexture"]["index"]
        .as_u64()
        .expect("metallicRoughnessTexture index") as usize;
    let norm_idx = mat0["normalTexture"]["index"]
        .as_u64()
        .expect("normalTexture index") as usize;

    let (_, _, initial_albedo) = decode_png_rgba8(glb_image_bytes(&doc, bin, color_idx));
    let (_, _, initial_mr) = decode_png_rgba8(glb_image_bytes(&doc, bin, mr_idx));
    let (_, _, initial_norm) = decode_png_rgba8(glb_image_bytes(&doc, bin, norm_idx));
    assert_eq!(initial_albedo, pbr.albedo_rgba8);
    assert_eq!(initial_mr, pbr.metallic_roughness_rgba8);
    assert_eq!(initial_norm, pbr.bake_normal_map());

    // Recoloring the static asset re-runs only MaterialCook + GlbPackage and updates
    // the embedded PNG image payload inside the unrigged .glb.
    let mut repainted = recipe.clone();
    repainted
        .material
        .colors
        .insert("paint".to_string(), [0.85, 0.14, 0.12]);
    let updated = AssetPipeline::compile(&repainted, &mut cache, &executor)
        .expect("repainted static asset compile should succeed");
    assert_eq!(
        updated.report.stages_executed(),
        vec![StageKind::MaterialCook, StageKind::GlbPackage]
    );
    assert_eq!(updated.report.stages_cached().len(), 5);

    let updated_pbr = updated
        .baked_pbr
        .as_ref()
        .expect("repainted asset must produce BakedPbrMaps");
    let updated_glb = updated
        .glb_bytes
        .as_ref()
        .expect("repainted asset must emit updated .glb bytes");
    assert_ne!(updated_glb, glb);

    let updated_model =
        Model::read(updated_glb.clone()).expect("repainted unrigged .glb must parse as Model");
    assert!(updated_model.has_pictures());
    assert_eq!(updated_model.bone_names().len(), 1);

    let (updated_doc, updated_bin) = parse_glb_chunks(updated_glb);
    let updated_color_idx = updated_doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]
        ["index"]
        .as_u64()
        .expect("updated baseColorTexture index") as usize;
    let (_, _, updated_albedo) = decode_png_rgba8(glb_image_bytes(
        &updated_doc,
        updated_bin,
        updated_color_idx,
    ));
    assert_ne!(updated_albedo, initial_albedo);
    assert_eq!(updated_albedo, updated_pbr.albedo_rgba8);
}

#[test]
fn cloth_cape_simulation_determinism_and_body_collision() {
    let origin = Vec3::new(-0.35, 1.50, 0.25);
    let colliders = vec![
        ClothCollider::Capsule {
            start: Vec3::new(0.0, 0.70, 0.0),
            end: Vec3::new(0.0, 1.45, 0.0),
            thickness: 0.22,
        },
        ClothCollider::Sphere {
            center: Vec3::new(0.0, 1.48, 0.0),
            extent: 0.24,
        },
    ];
    let cfg = ClothSimConfig {
        wind: Vec3::new(0.35, 0.0, 0.6),
        bend_stiffness: 0.35,
        ..ClothSimConfig::default()
    };

    let mut run_a = ClothSimulator::grid(7, 8, [0.70, 0.85], origin, true);
    let mut run_b = ClothSimulator::grid(7, 8, [0.70, 0.85], origin, true);

    let pinned_before: Vec<Vec3> = (0..7).map(|i| run_a.positions()[i]).collect();

    for _ in 0..45 {
        run_a.step(1.0 / 60.0, &cfg, &colliders);
        run_b.step(1.0 / 60.0, &cfg, &colliders);
    }

    // Exact bit-for-bit determinism across independent runs.
    assert_eq!(run_a.positions(), run_b.positions());

    // Pinned shoulder row stays fixed; unpinned hem falls under gravity and clears colliders.
    for (i, &expected) in pinned_before.iter().enumerate() {
        assert!((run_a.positions()[i] - expected).length() < 1e-6);
    }
    let bottom_center = run_a.positions()[7 * 7 + 3];
    assert!(bottom_center.y < origin.y - 0.35);

    for (idx, &p) in run_a.positions().iter().enumerate() {
        assert!(p.is_finite());
        if !run_a.is_pinned(idx) {
            let sphere_dist = (p - Vec3::new(0.0, 1.48, 0.0)).length();
            assert!(
                sphere_dist >= 0.24 - 1e-3,
                "cloth vertex {idx} penetrated shoulder sphere collider ({sphere_dist})"
            );
        }
    }

    let normals = run_a.compute_normals();
    assert_eq!(normals.len(), run_a.positions().len());
    for n in normals {
        assert!(n.is_finite());
        assert!((n.length() - 1.0).abs() < 1e-3);
    }
}

#[test]
fn sdf_sculpt_to_retopo_bake_and_custom_bitmap_material_bridge() {
    let mut field = SdfField::new();
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::RoundedBox {
            center: Vec3::ZERO,
            half_extents: Vec3::splat(0.45),
            rounding: 0.06,
        },
    );
    let grid = SparseSdfGrid::sample_from_field(&field, 0.09, 2.5);
    let extracted = extract_surface_mesh(&grid, Some(&field));

    // Wave 1 bridge: sculpt with BVH + sparse delta undo + brush alpha, then hand off to Wave 2 baker.
    let mut sculpt = extracted.to_sculpt_mesh();
    let alpha = BrushAlpha::scales(16);
    let brush = SculptBrush::default();
    sculpt.begin_stroke();
    let touched = sculpt.apply_brush_with_alpha(
        &brush,
        Vec3::new(0.0, 0.45, 0.0),
        Vec3::Y,
        Vec3::X,
        Vec3::ZERO,
        &alpha,
    );
    assert!(touched > 0);
    sculpt.end_stroke();
    assert!(sculpt.can_undo());

    let high = BakeTriMesh::from_extracted(&extracted);
    let retopo = auto_retopologize(
        &high,
        &RetopoConfig {
            target_triangle_count: 140,
            relax_iterations: 2,
            ..RetopoConfig::default()
        },
    )
    .expect("auto_retopologize");
    let unwrapped = unwrap_and_pack_uvs(
        &retopo.mesh,
        &[],
        &UvUnwrapConfig {
            angle_threshold_deg: 60.0,
            gutter_px: 2,
            atlas_size: 128,
            split_by_material: true,
        },
    )
    .expect("unwrap_and_pack_uvs");
    assert!(!unwrapped.charts.is_empty());

    let baked = bake_high_to_low(
        &high,
        &unwrapped.mesh,
        &BakeConfig {
            width: 32,
            height: 32,
            ao_samples: 8,
            thickness_samples: 4,
            dilation_px: 2,
            ..BakeConfig::default()
        },
    )
    .expect("bake_high_to_low");

    // Paint a custom stencil stripe bitmap onto a worn robot armor stack.
    let mut stripe = vec![0.0f32; 16 * 16];
    for y in 4..12 {
        for x in 0..16 {
            stripe[y * 16 + x] = 1.0;
        }
    }
    let bitmap = CustomMaskBitmap::new(16, 16, stripe).expect("valid custom bitmap");
    let stack = MaterialStack::worn_robot_armor(
        LinearRgb::new(0.20, 0.30, 0.42),
        LinearRgb::new(0.78, 0.80, 0.82),
        LinearRgb::new(0.45, 0.16, 0.06),
        LinearRgb::new(0.09, 0.08, 0.07),
        LinearRgb::new(0.90, 0.62, 0.12),
    )
    .with_layer(
        MaterialLayer::new(
            "Squad Stripe",
            LayerSurface::solid(LinearRgb::new(0.92, 0.20, 0.12), 0.38, 0.0),
            SmartMask::Full,
        )
        .with_custom_mask(bitmap),
    );

    let pbr = stack
        .bake(32, 32, &baked.to_geometry_masks())
        .expect("smart material stack with custom bitmap should bake");
    assert_eq!(pbr.albedo_rgba8.len(), 32 * 32 * 4);
    assert_eq!(pbr.metallic_roughness_rgba8.len(), 32 * 32 * 4);
}

#[test]
fn asset_fidelity_v2_multires_supersampled_bake_tangents_pbr_extensions_and_streaming_bundle() {
    // 1. Build a multires sculpted asset with RivetRing + SoftDome stamps on a cube base.
    let base_mesh = HalfEdgeMesh::box_mesh(Vec3::new(0.425, 0.425, 0.425));
    let stamps = vec![
        MultiresStampSpec {
            level: 1,
            center: Vec3::new(0.0, 0.425, 0.0),
            extent: 0.35,
            strength: 0.06,
            alpha: MultiresAlphaKind::SoftDome,
        },
        MultiresStampSpec {
            level: 1,
            center: Vec3::new(0.425, 0.0, 0.0),
            extent: 0.28,
            strength: 0.04,
            alpha: MultiresAlphaKind::RivetRing,
        },
    ];

    let mut recipe = AssetRecipe::new(
        "multires_armored_carapace",
        GeometrySource::Multires {
            base_mesh,
            subdivision_levels: 1,
            stamps,
            strokes: Vec::new(),
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 64,
        uv_angle_threshold_deg: 55.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        cage_offset: 0.06,
        max_ray_distance: 0.30,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        supersample: 1,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "cobalt_axle_mech".to_string(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig = RigStageSpec {
        enabled: true,
        template_name: "asymmetric_mech".to_string(),
        scale: 1.0,
        revision_tag: 1,
    };
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.6],
        distances: vec![12.0, 40.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let rich_ext = PbrExtensions {
        clearcoat_factor: 0.85,
        clearcoat_roughness: 0.12,
        sheen_color: [0.35, 0.42, 0.58],
        sheen_roughness: 0.45,
        anisotropy_strength: 0.65,
        anisotropy_rotation: 0.52,
        subsurface_strength: 0.40,
        subsurface_color: [0.85, 0.25, 0.18],
        subsurface_extent: 0.035,
    };

    let executor = FullPipelineExecutor::new().with_material(
        CreatureMaterialSpec::new("CarapaceClearcoat", Color::WHITE, 0.32, 0.20)
            .with_extensions(rich_ext),
    );

    let mut cache = PipelineCache::new();
    let compiled_1x = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("1x multires compile should succeed");
    assert_eq!(compiled_1x.report.stages_executed().len(), 7);

    // 2. Flipping bake supersample 1 -> 2 must invalidate HighToLowBake -> MaterialCook -> GlbPackage
    //    while keeping SourceGeometry, RetopoAndUv, RigAndCorrectives, and SkinAwareLods cached.
    let mut recipe_2x = recipe.clone();
    recipe_2x.bake.supersample = 2;
    let compiled_2x = AssetPipeline::compile(&recipe_2x, &mut cache, &executor)
        .expect("2x RGSS multires compile should succeed");
    assert_eq!(
        compiled_2x.report.stages_executed(),
        vec![
            StageKind::HighToLowBake,
            StageKind::MaterialCook,
            StageKind::GlbPackage,
        ]
    );
    assert_eq!(compiled_2x.report.stages_cached().len(), 4);

    // 3. Verify conformal rotated-skyline UV unwrap, stretch metric, 2x2 RGSS bent normals,
    //    signed displacement, and MikkTSpace-style tangents directly on the compiled meshes.
    let high_bake = compiled_2x.high_poly.to_bake_tri_mesh();
    let unwrapped = unwrap_and_pack_uvs_with_options(
        &compiled_2x.low_poly.to_bake_tri_mesh(),
        &[],
        &UvPackOptions {
            base: UvUnwrapConfig {
                angle_threshold_deg: 55.0,
                gutter_px: 2,
                atlas_size: 128,
                split_by_material: true,
            },
            conformal_iterations: 6,
            packing_mode: UvPackingMode::RotatedSkyline,
        },
    )
    .expect("conformal rotated-skyline unwrap should succeed");
    let stretch = compute_uv_stretch(&unwrapped.mesh);
    assert!(stretch.is_finite() && stretch >= 1.0);
    assert!((stretch - unwrapped.mean_stretch).abs() < 1e-4);

    let baked_2x = bake_high_to_low_with_options(
        &high_bake,
        &unwrapped.mesh,
        &BakeQualityOptions {
            base: BakeConfig {
                width: 32,
                height: 32,
                ao_samples: 8,
                thickness_samples: 4,
                dilation_px: 2,
                ..BakeConfig::default()
            },
            supersample: 2,
            tile_size: 0,
            memory_budget_bytes: 0,
        },
    )
    .expect("2x2 RGSS bake should succeed");
    assert_eq!(baked_2x.bent_normal.len(), 32 * 32);
    assert_eq!(baked_2x.displacement.len(), 32 * 32);
    assert_eq!(baked_2x.bent_normal_rgba8().len(), 32 * 32 * 4);
    assert_eq!(baked_2x.displacement_rgba8(0.25).len(), 32 * 32 * 4);
    for bn in &baked_2x.bent_normal {
        let len = Vec3::from_array(*bn).length();
        assert!(
            (len - 1.0).abs() < 1e-3,
            "bent normal not unit length: {len}"
        );
    }

    let tangents = compute_vertex_tangents(
        &unwrapped.mesh.positions,
        &unwrapped.mesh.normals,
        &unwrapped.mesh.uvs,
        &unwrapped.mesh.indices,
    );
    assert_eq!(tangents.len(), unwrapped.mesh.positions.len());
    for (t, n) in tangents.iter().zip(&unwrapped.mesh.normals) {
        let tv = Vec3::new(t[0], t[1], t[2]);
        assert!((tv.length() - 1.0).abs() < 1e-3);
        assert!(tv.dot(n.normalize_or(Vec3::Y)).abs() < 1e-3);
        assert!(t[3] == 1.0 || t[3] == -1.0);
    }

    // 4. Verify rigged GLB exports explicit TANGENT (VEC4) + all KHR PBR extensions + extras,
    //    and round-trips through BOTH Character::read and Model::read.
    let rigged_glb = compiled_2x
        .glb_bytes
        .as_ref()
        .expect("rigged multires compile must emit GLB");
    let (rigged_doc, _) = parse_glb_chunks(rigged_glb);
    assert!(
        rigged_doc["meshes"][0]["primitives"][0]["attributes"]["TANGENT"].is_u64(),
        "rigged GLB must export explicit TANGENT attribute"
    );
    let used: Vec<&str> = rigged_doc["extensionsUsed"]
        .as_array()
        .expect("rigged GLB must declare extensionsUsed")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(used.contains(&"KHR_materials_clearcoat"));
    assert!(used.contains(&"KHR_materials_sheen"));
    assert!(used.contains(&"KHR_materials_anisotropy"));

    let parsed_char =
        Character::read(rigged_glb.clone()).expect("rigged GLB must parse via Character::read");
    let roundtrip_ext = parsed_char.materials[0].extensions;
    assert!((roundtrip_ext.clearcoat_factor - rich_ext.clearcoat_factor).abs() < 1e-4);
    assert!((roundtrip_ext.clearcoat_roughness - rich_ext.clearcoat_roughness).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_color[0] - rich_ext.sheen_color[0]).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_roughness - rich_ext.sheen_roughness).abs() < 1e-4);
    assert!((roundtrip_ext.anisotropy_strength - rich_ext.anisotropy_strength).abs() < 1e-4);
    assert!((roundtrip_ext.anisotropy_rotation - rich_ext.anisotropy_rotation).abs() < 1e-4);
    assert!((roundtrip_ext.subsurface_strength - rich_ext.subsurface_strength).abs() < 1e-4);
    assert!((roundtrip_ext.subsurface_extent - rich_ext.subsurface_extent).abs() < 1e-4);

    let parsed_model =
        Model::read(rigged_glb.clone()).expect("rigged GLB must parse via Model::read");
    assert!(parsed_model.has_pictures());

    // 5. Verify unrigged GLB through FullPipelineExecutor ALSO exports TANGENT + PBR extensions.
    let mut unrigged_recipe = recipe_2x.clone();
    unrigged_recipe.name = "multires_static_carapace".to_string();
    unrigged_recipe.rig.enabled = false;
    let compiled_static = AssetPipeline::compile(&unrigged_recipe, &mut cache, &executor)
        .expect("unrigged multires compile should succeed");
    let static_glb = compiled_static
        .glb_bytes
        .as_ref()
        .expect("unrigged compile must emit GLB");
    let (static_doc, _) = parse_glb_chunks(static_glb);
    assert!(static_doc["meshes"][0]["primitives"][0]["attributes"]["TANGENT"].is_u64());
    let static_ext = &static_doc["materials"][0]["extensions"];
    assert!(static_ext["KHR_materials_clearcoat"]["clearcoatFactor"].is_number());
    assert!(static_ext["KHR_materials_sheen"]["sheenColorFactor"].is_array());
    assert!(static_ext["KHR_materials_anisotropy"]["anisotropyStrength"].is_number());
    assert!(static_doc["materials"][0]["extras"]["rndr_subsurface"]["strength"].is_number());
    let static_model =
        Model::read(static_glb.clone()).expect("unrigged GLB must parse via Model::read");
    assert!(static_model.has_pictures());
    assert!(static_doc.get("skins").is_none());
    assert_eq!(static_model.bone_names().len(), 1);

    // 6. Verify StreamingAssetBundle generation (convex hull + compound boxes + Forsyth ACMR + JSON).
    let hints = PbrSurfaceHints::from(rich_ext);
    let bundle = compiled_2x.to_streaming_bundle(&ProxyBuildConfig::default(), hints);
    assert_eq!(bundle.name, recipe_2x.name);
    assert!(bundle.collision_proxy.convex_hull.points.len() >= 4);
    assert!(bundle.collision_proxy.convex_hull.points.len() <= 48);
    assert!(!bundle.collision_proxy.compound_boxes.is_empty());
    assert_eq!(bundle.lods.len(), compiled_2x.lod_chain.levels().len());
    for entry in &bundle.lods {
        assert!(entry.triangle_count > 0);
        assert!(entry.estimated_bytes > 0);
        assert!(
            entry.acmr_after <= entry.acmr_before + 1e-3,
            "Forsyth ACMR regressed: before={} after={}",
            entry.acmr_before,
            entry.acmr_after
        );
    }
    assert_eq!(PbrExtensions::from(bundle.pbr_hints), rich_ext);
    let json = serde_json::to_string(&bundle).expect("bundle should serialize");
    let decoded: rndr_pipeline::StreamingAssetBundle =
        serde_json::from_str(&json).expect("bundle should deserialize");
    assert_eq!(decoded, bundle);
}

#[test]
fn cinematic_detail_maps_embed_named_bake_outputs_without_changing_default_glb() {
    let mut recipe = AssetRecipe::new(
        "detail_map_prop",
        GeometrySource::Sdf {
            field: {
                let mut field = SdfField::new();
                field.push_with_material(
                    SdfBoolOp::Union,
                    SdfPrimitive::Sphere {
                        center: Vec3::ZERO,
                        extent: 0.45,
                    },
                    0,
                );
                field
            },
            voxel_size: 0.12,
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

    let mut cache = PipelineCache::new();
    let executor = FullPipelineExecutor::new();
    let baseline = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("baseline compile without detail maps");
    let baseline_glb = baseline.glb_bytes.clone().expect("baseline glb");
    assert!(baseline.detail_maps.is_none());
    let baseline_json_len = u32::from_le_bytes(baseline_glb[12..16].try_into().unwrap()) as usize;
    let baseline_json = std::str::from_utf8(&baseline_glb[20..20 + baseline_json_len]).unwrap();
    assert!(!baseline_json.contains("rndr_bake_maps"));

    recipe.bake.export_detail_maps = true;
    recipe.bake.tile_size = 8;
    let mut detail_cache = PipelineCache::new();
    let detailed =
        AssetPipeline::compile(&recipe, &mut detail_cache, &executor).expect("detail-map compile");
    let maps = detailed.detail_maps.as_ref().expect("detail maps retained");
    assert_eq!(maps.width, 32);
    assert_eq!(maps.cavity_channel().len(), 32 * 32);
    let glb = detailed.glb_bytes.expect("detail glb");
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
    assert!(json.contains("rndr_bake_maps"));
    assert!(json.contains("rndr_cavity"));
    assert!(json.contains("rndr_curvature"));
    assert!(json.contains("rndr_displacement"));
    assert!(json.contains("rndr_height"));
    assert!(json.contains("occlusionTexture"));
    let _model = Model::read(glb).expect("Model::read loads detail-map GLB");
}
