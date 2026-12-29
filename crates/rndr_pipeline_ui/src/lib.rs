//! Interactive Material Node Editor and live PBR Shaderball preview for
//! `rndr_pipeline`.
//!
//! Provides a 3-column dark-studio workstation ([`MaterialStudioApp`],
//! [`spawn_material_studio`], [`MaterialStudioPlugin`]), an analytical beveled
//! shaderball geometry mask generator ([`generate_shaderball_masks`]), a
//! physically-based GGX Cook-Torrance shaderball renderer
//! ([`render_shaderball_preview`]), and a hierarchical [`NodeGraphLayout`]
//! engine compiling [`rndr_pipeline::MaterialStack`] into
//! [`rndr_motion::MaterialGraph`].

#![deny(missing_docs)]

pub mod preview;
pub mod studio;
pub mod style;

pub use preview::{
    blend_mode_label, generate_shaderball_masks, render_channel_thumbnail,
    render_shaderball_preview, smart_mask_compact_params, smart_mask_detail, smart_mask_tag,
    GraphNodeCard, GraphWire, MaterialPreset, NodeCategory, NodeGraphLayout, NodePort, PortKind,
    PreviewChannel, PreviewFrame, DEFAULT_BAKE_SIZE,
};
pub use studio::{
    hit_test_graph_node, paint_material_graph, spawn_material_studio, MaterialStudioApp,
    MaterialStudioCommand, MaterialStudioEntities, MaterialStudioPlugin, MaterialStudioState,
    DEFAULT_LIGHT_YAW_DEG,
};

#[cfg(test)]
mod tests {
    use rndr_core::{Rect, World};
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
    fn shaderball_preview_renders_distinct_rich_frames_across_presets() {
        let masks = generate_shaderball_masks(64);
        let mut frames = Vec::new();
        for preset in MaterialPreset::ALL {
            let stack = preset.build_stack();
            let pbr = stack.bake(64, 64, &masks).expect("preset bake");
            let frame = render_shaderball_preview(&pbr, &masks, PreviewChannel::Lit, 96, 34.0);
            assert_eq!(frame.width, 96);
            assert_eq!(frame.height, 96);
            assert_eq!(frame.rgba.len(), 96 * 96 * 4);
            let std = luma_stddev(&frame.rgba);
            assert!(
                std > 12.0,
                "preset {} rendered too flat (stddev={std:.2})",
                preset.label()
            );
            frames.push(frame);
        }

        assert!(
            mean_abs_diff(&frames[0].rgba, &frames[1].rgba) > 4.0,
            "robot and creature presets should look clearly distinct"
        );
        assert!(
            mean_abs_diff(&frames[0].rgba, &frames[2].rgba) > 4.0,
            "robot and cloth presets should look clearly distinct"
        );
        assert!(
            mean_abs_diff(&frames[1].rgba, &frames[2].rgba) > 4.0,
            "creature and cloth presets should look clearly distinct"
        );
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
    fn node_graph_layout_has_zero_overlapping_cards_and_valid_wires() {
        for preset in MaterialPreset::ALL {
            let stack = preset.build_stack();
            let layout = NodeGraphLayout::from_stack(&stack).expect("graph layout");
            assert!(layout.compiled_node_count >= stack.layers.len() * 3);
            assert!(!layout.nodes.is_empty());
            assert!(!layout.wires.is_empty());

            // Strict pairwise non-overlap across all laid-out node cards.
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

            // Every wire must point to valid node & port indices with finite Bezier points.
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
    }

    #[test]
    fn studio_state_commands_toggle_opacity_reorder_preset_and_rebake() {
        let mut state = MaterialStudioState::with_sizes(MaterialPreset::WornRobotArmor, 32, 48, 24);
        assert!(!state.dirty);
        let initial_albedo = state.baked.albedo_rgba8.clone();
        let top_idx = state.stack.layers.len() - 1;
        let top_name = state.stack.layers[top_idx].name.clone();

        // 1. Toggle top layer off -> sets dirty flag -> rebake changes baked output.
        state.apply(MaterialStudioCommand::ToggleLayer(top_idx));
        assert!(state.dirty);
        assert!(!state.stack.layers[top_idx].enabled);
        assert!(state.rebake_if_needed().expect("rebake after toggle"));
        assert!(!state.dirty);

        // Toggle back on & adjust opacity.
        state.apply(MaterialStudioCommand::ToggleLayer(top_idx));
        state.apply(MaterialStudioCommand::AdjustOpacity(top_idx, -0.50));
        assert!(state.dirty);
        assert!(state.stack.layers[top_idx].opacity < 0.50);
        assert!(state.rebake_if_needed().expect("rebake after opacity"));

        // 2. Reorder layer down and back up.
        state.apply(MaterialStudioCommand::MoveLayerDown(top_idx));
        assert_eq!(state.selected_layer, top_idx - 1);
        assert_eq!(state.stack.layers[top_idx - 1].name, top_name);
        assert!(state.dirty);
        assert!(state.rebake_if_needed().expect("rebake after move down"));

        state.apply(MaterialStudioCommand::MoveLayerUp(top_idx - 1));
        assert_eq!(state.selected_layer, top_idx);
        assert_eq!(state.stack.layers[top_idx].name, top_name);
        assert!(state.rebake_if_needed().expect("rebake after move up"));

        // 3. Switch preset -> replaces stack, sets dirty, rebakes cleanly to different albedo.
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
    fn preset_and_channel_slugs_roundtrip() {
        for preset in MaterialPreset::ALL {
            assert_eq!(MaterialPreset::from_slug(preset.slug()), Some(preset));
        }
        for channel in PreviewChannel::ALL {
            assert_eq!(PreviewChannel::from_slug(channel.slug()), Some(channel));
        }
        assert_eq!(MaterialPreset::from_slug("unknown"), None);
        assert_eq!(PreviewChannel::from_slug("unknown"), None);
    }

    #[test]
    fn studio_app_headless_update_and_graph_canvas_paint() {
        let mut studio = MaterialStudioApp::new(MaterialPreset::WornRobotArmor)
            .with_channel(PreviewChannel::Lit)
            .with_light_yaw(42.0);
        studio.app.update();

        let (layout, selected) = {
            let state = studio
                .app
                .world()
                .resource::<MaterialStudioState>()
                .expect("studio state");
            assert_eq!(state.preset, MaterialPreset::WornRobotArmor);
            assert!((state.light_yaw_deg - 42.0).abs() < 1e-3);
            (state.graph_layout.clone(), state.selected_layer)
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

        // Hit-testing the center of a layer-linked card resolves that exact layer.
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
