//! Interactive Material Node Editor, live PBR Shaderball preview, and 3D
//! Finish Review workstation for `rndr_pipeline`.
//!
//! Provides two switchable dark-studio workstations ([`StudioLayoutMode`]):
//!
//! - [`StudioLayoutMode::NodeStudio`] — 3-column Material Node Editor + live
//!   GGX Cook-Torrance shaderball preview ([`render_shaderball_preview`]).
//! - [`StudioLayoutMode::FinishReview3d`] — Blender Shading / Finish Review
//!   workstation with Scene Collection outliner, Finish Layers, Patina
//!   strength (`Base Finish` / `Aged Finish`), live 3D Vulkan
//!   [`rndr_motion::Viewport`] asset hot-swap, and bottom Shader Editor strip.

#![deny(missing_docs)]

pub mod preview;
pub mod studio;
pub mod style;

pub use preview::{
    blend_mode_label, build_finish_review_scene, build_review_mesh, build_review_model_glb,
    generate_shaderball_masks, render_channel_thumbnail, render_shaderball_preview,
    smart_mask_compact_params, smart_mask_detail, smart_mask_tag, CachedReviewMesh, GraphNodeCard,
    GraphWire, MaterialPreset, NodeCategory, NodeGraphLayout, NodePort, PortKind, PreviewChannel,
    PreviewFrame, ReviewMeshKind, DEFAULT_BAKE_SIZE,
};
pub use studio::{
    hit_test_graph_node, paint_active_shader_strip, paint_material_graph, spawn_material_studio,
    spawn_material_studio_with_mode, MaterialStudioApp, MaterialStudioCommand,
    MaterialStudioEntities, MaterialStudioPlugin, MaterialStudioState, StudioLayoutMode,
    AGED_FINISH_PATINA, DEFAULT_LIGHT_YAW_DEG, DEFAULT_VIEWPORT_YAW_DEG,
};

#[cfg(test)]
mod tests {
    use rndr_core::{Rect, World};
    use rndr_motion::Model;
    use rndr_paint::Canvas;

    use super::*;

    fn mean_luma(rgba: &[u8]) -> f64 {
        let (px, _) = rgba.as_chunks::<4>();
        let sum: f64 = px
            .iter()
            .map(|p| 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64)
            .sum();
        sum / (px.len().max(1) as f64)
    }

    fn luma_stddev(rgba: &[u8]) -> f64 {
        let mean = mean_luma(rgba);
        let (px, _) = rgba.as_chunks::<4>();
        let var: f64 = px
            .iter()
            .map(|p| {
                let l = 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
                let d = l - mean;
                d * d
            })
            .sum::<f64>()
            / (px.len().max(1) as f64);
        var.sqrt()
    }

    fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
        assert_eq!(a.len(), b.len());
        let sum: f64 = a
            .iter()
            .zip(b.iter())
            .map(|(&x, &y)| (x as f64 - y as f64).abs())
            .sum();
        sum / (a.len().max(1) as f64)
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        let sep_x = a.x + a.w <= b.x || b.x + b.w <= a.x;
        let sep_y = a.y + a.h <= b.y || b.y + b.h <= a.y;
        !(sep_x || sep_y)
    }

    #[test]
    fn shaderball_masks_cover_full_geometry_feature_ranges() {
        let masks = generate_shaderball_masks(64);
        assert_eq!(masks.width, 64);
        assert_eq!(masks.height, 64);
        assert_eq!(masks.curvature.len(), 64 * 64);
        assert_eq!(masks.ambient_occlusion.len(), 64 * 64);
        assert_eq!(masks.thickness.len(), 64 * 64);
        assert_eq!(masks.world_position.len(), 64 * 64);
        assert_eq!(masks.world_normal.len(), 64 * 64);

        let min_curv = masks
            .curvature
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let max_curv = masks
            .curvature
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            min_curv < 0.22,
            "expected concave grooves (<0.22), got {min_curv}"
        );
        assert!(
            max_curv > 0.80,
            "expected convex chamfers (>0.80), got {max_curv}"
        );

        let min_ao = masks
            .ambient_occlusion
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let max_ao = masks
            .ambient_occlusion
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            min_ao < 0.25,
            "expected deep recess AO (<0.25), got {min_ao}"
        );
        assert!(
            max_ao > 0.90,
            "expected exposed surface AO (>0.90), got {max_ao}"
        );

        let min_thk = masks
            .thickness
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let max_thk = masks
            .thickness
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            min_thk < 0.20,
            "expected thin side lobes (<0.20), got {min_thk}"
        );
        assert!(max_thk > 0.82, "expected thick core (>0.82), got {max_thk}");

        let mut max_ny = f32::NEG_INFINITY;
        for n in &masks.world_normal {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!(
                (len - 1.0).abs() < 1e-3,
                "expected unit normal, got len {len}"
            );
            max_ny = max_ny.max(n[1]);
        }
        assert!(
            max_ny > 0.85,
            "expected upward crown normal.y > 0.85, got {max_ny}"
        );

        let min_y = masks
            .world_position
            .iter()
            .map(|p| p[1])
            .fold(f32::INFINITY, f32::min);
        let max_y = masks
            .world_position
            .iter()
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            min_y < -0.9 && max_y > 0.9,
            "expected spherical Y span, got [{min_y}, {max_y}]"
        );
    }

    #[test]
    fn shaderball_preview_renders_distinct_rich_frames_across_all_five_presets() {
        let masks = generate_shaderball_masks(48);
        let mut frames = Vec::new();
        for preset in MaterialPreset::ALL {
            let stack = preset.build_stack();
            let pbr = stack.bake(48, 48, &masks).expect("preset bake");
            let frame = render_shaderball_preview(&pbr, &masks, PreviewChannel::Lit, 72, 34.0);
            assert_eq!(frame.width, 72);
            assert_eq!(frame.height, 72);
            assert_eq!(frame.rgba.len(), 72 * 72 * 4);
            let std = luma_stddev(&frame.rgba);
            assert!(
                std > 10.0,
                "preset {} rendered too flat (stddev={std:.2})",
                preset.label()
            );
            frames.push(frame);
        }

        // Every pair of presets should produce visibly distinct shaderball frames.
        for i in 0..frames.len() {
            for j in (i + 1)..frames.len() {
                assert!(
                    mean_abs_diff(&frames[i].rgba, &frames[j].rgba) > 3.0,
                    "presets {} and {} rendered too similarly",
                    MaterialPreset::ALL[i].label(),
                    MaterialPreset::ALL[j].label()
                );
            }
        }
    }

    #[test]
    fn preview_channels_and_thumbnails_produce_distinct_maps() {
        let masks = generate_shaderball_masks(64);
        let stack = MaterialPreset::WornRobotArmor.build_stack();
        let pbr = stack.bake(64, 64, &masks).expect("robot bake");

        let lit = render_shaderball_preview(&pbr, &masks, PreviewChannel::Lit, 64, 34.0);
        let albedo = render_shaderball_preview(&pbr, &masks, PreviewChannel::Albedo, 64, 34.0);
        let metal = render_shaderball_preview(&pbr, &masks, PreviewChannel::Metallic, 64, 34.0);
        let curv = render_shaderball_preview(&pbr, &masks, PreviewChannel::Curvature, 64, 34.0);
        let ao =
            render_shaderball_preview(&pbr, &masks, PreviewChannel::AmbientOcclusion, 64, 34.0);
        let normal = render_shaderball_preview(&pbr, &masks, PreviewChannel::Normal, 64, 34.0);
        let height = render_shaderball_preview(&pbr, &masks, PreviewChannel::Height, 64, 34.0);

        assert!(mean_abs_diff(&lit.rgba, &albedo.rgba) > 5.0);
        assert!(mean_abs_diff(&metal.rgba, &curv.rgba) > 5.0);
        assert!(mean_abs_diff(&ao.rgba, &normal.rgba) > 5.0);
        assert!(mean_abs_diff(&normal.rgba, &height.rgba) > 5.0);

        for ch in [
            PreviewChannel::Albedo,
            PreviewChannel::Curvature,
            PreviewChannel::AmbientOcclusion,
            PreviewChannel::Roughness,
        ] {
            let thumb = render_channel_thumbnail(&pbr, &masks, ch, 48);
            assert_eq!(thumb.width, 48);
            assert_eq!(thumb.height, 48);
            assert_eq!(thumb.rgba.len(), 48 * 48 * 4);
            assert!(
                luma_stddev(&thumb.rgba) > 2.0,
                "thumbnail for {} should show spatial detail",
                ch.label()
            );
        }
    }

    #[test]
    fn node_graph_layout_has_zero_overlapping_cards_and_reflects_patina() {
        for preset in MaterialPreset::ALL {
            let stack = preset.build_stack();
            let layout = NodeGraphLayout::from_stack(&stack).expect("graph layout");
            assert!(layout.compiled_node_count >= stack.layers.len() * 3);
            assert!(!layout.nodes.is_empty());
            assert!(!layout.wires.is_empty());

            for i in 0..layout.nodes.len() {
                for j in (i + 1)..layout.nodes.len() {
                    assert!(
                        !rects_overlap(layout.nodes[i].rect, layout.nodes[j].rect),
                        "preset {}: node {} ({}) overlaps node {} ({})",
                        preset.label(),
                        i,
                        layout.nodes[i].title,
                        j,
                        layout.nodes[j].title
                    );
                }
            }

            for wire in &layout.wires {
                assert!(wire.from_node < layout.nodes.len());
                assert!(wire.to_node < layout.nodes.len());
                assert!(wire.from_port < layout.nodes[wire.from_node].outputs.len());
                assert!(wire.to_port < layout.nodes[wire.to_node].inputs.len());
                for pt in [wire.p0, wire.c1, wire.c2, wire.p1] {
                    assert!(pt[0].is_finite() && pt[1].is_finite());
                }
            }
        }

        // Base finish (0% patina) disables weathering blend cards while keeping base layer 0 active.
        let mut axle = MaterialPreset::CobaltAxleMech.build_stack();
        axle.set_patina_strength(0.0);
        let base_layout = NodeGraphLayout::from_stack(&axle).expect("base finish layout");
        let base_blend = base_layout
            .nodes
            .iter()
            .find(|n| n.category == NodeCategory::LayerBlend && n.layer_index == Some(0))
            .expect("base blend card");
        assert!(base_blend.enabled);
        let wear_blend = base_layout
            .nodes
            .iter()
            .find(|n| n.category == NodeCategory::LayerBlend && n.layer_index == Some(2))
            .expect("chamfer wear blend card");
        assert!(
            !wear_blend.enabled,
            "weathering layer should be inactive at 0% patina"
        );
    }

    #[test]
    fn patina_base_vs_aged_finish_produces_measurable_pixel_delta() {
        let mut state = MaterialStudioState::with_sizes(MaterialPreset::CobaltAxleMech, 48, 64, 24);
        assert!((state.stack.patina_strength - 0.65).abs() < 1e-3);
        let aged_frame = render_shaderball_preview(
            &state.baked,
            &state.masks,
            PreviewChannel::Lit,
            64,
            DEFAULT_LIGHT_YAW_DEG,
        );
        let aged_albedo = state.baked.albedo_rgba8.clone();

        state.apply(MaterialStudioCommand::SetBaseFinish);
        assert!(state.dirty);
        assert!((state.stack.patina_strength - 0.0).abs() < 1e-4);
        assert!(state.rebake_if_needed().expect("rebake at base finish"));
        assert!(!state.dirty);

        let base_frame = render_shaderball_preview(
            &state.baked,
            &state.masks,
            PreviewChannel::Lit,
            64,
            DEFAULT_LIGHT_YAW_DEG,
        );
        assert!(
            mean_abs_diff(&aged_albedo, &state.baked.albedo_rgba8) > 3.0,
            "expected clear baked albedo delta between Aged (65%) and Base (0%) finish"
        );
        assert!(
            mean_abs_diff(&aged_frame.rgba, &base_frame.rgba) > 2.5,
            "expected visible lit shaderball delta between Aged (65%) and Base (0%) finish"
        );

        // Switching back to Aged Finish restores 0.65 patina cleanly.
        state.apply(MaterialStudioCommand::SetAgedFinish);
        assert!((state.stack.patina_strength - AGED_FINISH_PATINA).abs() < 1e-4);
        assert!(state.rebake_if_needed().expect("rebake back to aged"));
    }

    #[test]
    fn finish_review_3d_builds_axle_and_brute_glbs_and_transitions_state() {
        let mut state = MaterialStudioState::with_sizes_and_mode(
            MaterialPreset::CobaltAxleMech,
            StudioLayoutMode::FinishReview3d,
            48,
            48,
            24,
        );
        assert_eq!(state.layout_mode, StudioLayoutMode::FinishReview3d);
        assert_eq!(state.stack.layers.len(), 7);
        assert!(
            !state
                .shared_scene
                .lock()
                .expect("scene lock")
                .skins
                .is_empty(),
            "FinishReview3d must mount live 3D model into SharedScene"
        );

        // Orbit viewport should only update camera yaw without rebaking PBR maps.
        let prev_yaw = state.viewport_yaw_deg;
        state.apply(MaterialStudioCommand::OrbitViewport(20.0));
        assert!(!state.dirty);
        assert!(state.camera_dirty);
        assert!(!state.rebake_if_needed().expect("orbit camera update"));
        assert!((state.viewport_yaw_deg - (prev_yaw + 20.0)).abs() < 1e-3);
        assert!(!state.camera_dirty);

        // Switching to OssifiedBruteFlesh swaps to sculpted brute bust GLB.
        state.apply(MaterialStudioCommand::SelectPreset(
            MaterialPreset::OssifiedBruteFlesh,
        ));
        assert_eq!(state.stack.layers.len(), 5);
        assert!(state.dirty);
        assert!(state.viewport_dirty);
        assert!(state.rebake_if_needed().expect("brute rebake & hot-swap"));
        assert!(!state.viewport_dirty);
        assert!(
            !state
                .shared_scene
                .lock()
                .expect("scene lock")
                .skins
                .is_empty(),
            "OssifiedBruteFlesh must mount sculpted brute bust into SharedScene"
        );

        // Direct GLB round-trip sanity check.
        let mesh = build_review_mesh(ReviewMeshKind::AxleMech, 32).expect("axle mesh");
        let pbr = MaterialPreset::CobaltAxleMech
            .build_stack()
            .bake(32, 32, &mesh.geometry_masks)
            .expect("axle bake");
        let glb = build_review_model_glb(&mesh, &pbr).expect("axle glb");
        let model = Model::read(glb).expect("Model::read parses packed GLB");
        assert!(
            model.has_pictures(),
            "packed GLB should embed baked PNG PBR textures"
        );

        // Toggling layout mode switches back to NodeStudio cleanly.
        state.apply(MaterialStudioCommand::ToggleLayoutMode);
        assert_eq!(state.layout_mode, StudioLayoutMode::NodeStudio);
        assert!(state.dirty);
        assert!(state.rebake_if_needed().expect("rebake back to NodeStudio"));
    }

    #[test]
    fn studio_state_commands_toggle_opacity_reorder_preset_and_rebake() {
        let mut state = MaterialStudioState::with_sizes(MaterialPreset::WornRobotArmor, 32, 48, 24);
        assert!(!state.dirty);
        let initial_albedo = state.baked.albedo_rgba8.clone();
        let top_idx = state.stack.layers.len() - 1;
        let top_name = state.stack.layers[top_idx].name.clone();

        state.apply(MaterialStudioCommand::ToggleLayer(top_idx));
        assert!(state.dirty);
        assert!(!state.stack.layers[top_idx].enabled);
        assert!(state.rebake_if_needed().expect("rebake after toggle"));
        assert!(!state.dirty);

        state.apply(MaterialStudioCommand::ToggleLayer(top_idx));
        state.apply(MaterialStudioCommand::AdjustOpacity(top_idx, -0.50));
        assert!(state.dirty);
        assert!(state.stack.layers[top_idx].opacity < 0.50);
        assert!(state.rebake_if_needed().expect("rebake after opacity"));

        state.apply(MaterialStudioCommand::MoveLayerDown(top_idx));
        assert_eq!(state.selected_layer, top_idx - 1);
        assert_eq!(state.stack.layers[top_idx - 1].name, top_name);
        assert!(state.dirty);
        assert!(state.rebake_if_needed().expect("rebake after move down"));

        state.apply(MaterialStudioCommand::MoveLayerUp(top_idx - 1));
        assert_eq!(state.selected_layer, top_idx);
        assert_eq!(state.stack.layers[top_idx].name, top_name);
        assert!(state.rebake_if_needed().expect("rebake after move up"));

        state.apply(MaterialStudioCommand::SelectPreset(
            MaterialPreset::OrganicCreatureHide,
        ));
        assert_eq!(state.preset, MaterialPreset::OrganicCreatureHide);
        assert!(state.dirty);
        assert!(state
            .rebake_if_needed()
            .expect("rebake after preset switch"));
        assert!(!state.dirty);
        assert!(mean_abs_diff(&initial_albedo, &state.baked.albedo_rgba8) > 5.0);
    }

    #[test]
    fn light_rotation_and_channel_switch_skip_material_rebake() {
        let mut state =
            MaterialStudioState::with_sizes(MaterialPreset::TacticalWovenCloth, 32, 48, 24);
        state.preview_dirty = false;

        state.apply(MaterialStudioCommand::RotateLight(25.0));
        assert!(
            !state.dirty,
            "rotating key light must not require PBR rebake"
        );
        assert!(
            state.preview_dirty,
            "rotating key light must refresh preview"
        );
        assert!(!state.rebake_if_needed().expect("no rebake needed"));

        state.preview_dirty = false;
        state.apply(MaterialStudioCommand::SelectChannel(
            PreviewChannel::Curvature,
        ));
        assert!(!state.dirty);
        assert!(state.preview_dirty);
        assert_eq!(state.preview_channel, PreviewChannel::Curvature);
    }

    #[test]
    fn preset_channel_and_layout_mode_slugs_roundtrip() {
        for preset in MaterialPreset::ALL {
            assert_eq!(MaterialPreset::from_slug(preset.slug()), Some(preset));
        }
        for channel in PreviewChannel::ALL {
            assert_eq!(PreviewChannel::from_slug(channel.slug()), Some(channel));
        }
        for mode in [
            StudioLayoutMode::NodeStudio,
            StudioLayoutMode::FinishReview3d,
        ] {
            assert_eq!(StudioLayoutMode::from_slug(mode.slug()), Some(mode));
        }
        assert_eq!(MaterialPreset::from_slug("unknown"), None);
        assert_eq!(PreviewChannel::from_slug("unknown"), None);
        assert_eq!(StudioLayoutMode::from_slug("unknown"), None);
    }

    #[test]
    fn studio_app_headless_update_and_canvas_painters_emit_ops() {
        let mut studio = MaterialStudioApp::new(MaterialPreset::CobaltAxleMech)
            .with_channel(PreviewChannel::Lit)
            .with_light_yaw(42.0);
        studio.app.update();

        let (layout, stack, selected) = {
            let state = studio
                .app
                .world()
                .resource::<MaterialStudioState>()
                .expect("studio state");
            assert_eq!(state.preset, MaterialPreset::CobaltAxleMech);
            assert!((state.light_yaw_deg - 42.0).abs() < 1e-3);
            (
                state.graph_layout.clone(),
                state.stack.clone(),
                state.selected_layer,
            )
        };

        let world = World::new();
        let slot_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 640.0,
        };
        let mut canvas = Canvas::new();
        paint_material_graph(&world, &mut canvas, slot_rect, &layout, selected);
        let ops = canvas.finish_clipped(slot_rect);
        assert!(
            ops.len() > 40,
            "expected rich graph canvas draw ops, got {}",
            ops.len()
        );

        let strip_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 760.0,
            h: 190.0,
        };
        let mut strip_canvas = Canvas::new();
        paint_active_shader_strip(&world, &mut strip_canvas, strip_rect, &stack, selected);
        let strip_ops = strip_canvas.finish_clipped(strip_rect);
        assert!(
            strip_ops.len() > 20,
            "expected rich shader strip draw ops, got {}",
            strip_ops.len()
        );

        let target_card = layout
            .nodes
            .iter()
            .find(|n| n.layer_index == Some(0))
            .expect("layer 0 node card");
        let scale_w = (slot_rect.w - 40.0) / layout.bounds.w;
        let scale_h = (slot_rect.h - 40.0) / layout.bounds.h;
        let scale = scale_w.min(scale_h).clamp(0.38, 1.05);
        let ox =
            slot_rect.x + (slot_rect.w - layout.bounds.w * scale) * 0.5 - layout.bounds.x * scale;
        let oy =
            slot_rect.y + (slot_rect.h - layout.bounds.h * scale) * 0.5 - layout.bounds.y * scale;
        let cx = (target_card.rect.x + target_card.rect.w * 0.5) * scale + ox;
        let cy = (target_card.rect.y + target_card.rect.h * 0.5) * scale + oy;
        assert_eq!(hit_test_graph_node(slot_rect, &layout, [cx, cy]), Some(0));
    }
}
