//! Interactive and headless RNDR Material Studio UI, live PBR shaderball
//! state, node-graph [`CanvasPainter`], command reducer, and [`App`] builder.
//!
//! Spawns a 3-column dark-studio PBR workstation (`1440×900` default):
//!
//! - **Top Header Bar** — studio badge, preset switcher pills, preview channel
//!   selector pills, and live layer/node/bake telemetry.
//! - **Left Panel (`280px`)** — Substance-style top-to-bottom Layer Stack with
//!   active/muted badges, linear-to-sRGB swatch chips, SmartMask tags, blend
//!   mode & opacity progress bars, layer reorder/opacity controls, and the
//!   Selected Layer Inspector.
//! - **Center Canvas (`Fill`)** — interactive vector Material Node Graph
//!   rendered via [`rndr_paint::Canvas`] with dot grid, glowing cubic Bezier
//!   wires, color-coded node cards, typed sockets, and active layer glow.
//! - **Right Panel (`340px`)** — live GPU-uploaded 3D GGX PBR Shaderball
//!   [`ImageView`], clickable 4-tile baked channel breakdown strip, and active
//!   geometry masks legend.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rndr_core::{
    children_of, despawn, frame_wake, set_parent, Align, App, Axis, Border, Color, Component,
    Entity, FontStyle, ImageView, Input, Items, Justify, Key, KeyCode, Label, LabelBox, Layout,
    LogicalKey, LogicalSize, NamedKey, Padding, Plugin, PointerButton, Radius, Rect, Schedule,
    Size, SurfaceSlot, TextAlign, TextOverflow, TextStyle, Viewport, WindowConfig, World,
    FONT_WEIGHT_BOLD, FONT_WEIGHT_REGULAR,
};
use rndr_motion::{BakedPbrMaps, GeometryMasks};
use rndr_paint::{
    Canvas, CanvasPainter, CanvasRegistry, Cap, FillRule, Path, SceneLayer, Stroke, TextSource,
};
use rndr_pipeline::{MaterialStack, SmartMask};
use rndr_render::load_rgba;

use crate::preview::{
    blend_mode_label, generate_shaderball_masks, render_channel_thumbnail,
    render_shaderball_preview, smart_mask_detail, smart_mask_tag, GraphNodeCard, MaterialPreset,
    NodeCategory, NodeGraphLayout, PortKind, PreviewChannel, DEFAULT_BAKE_SIZE,
};
use crate::style::{graph as gtheme, linear_rgb_swatch, studio as theme};

/// Starting `SurfaceSlot::id` for Material Graph canvases (`"MTGR"` + counter).
const GRAPH_SLOT_BASE: u64 = 0x4D54_4752_0000_0001;

/// Starting texture ID base for Material Studio live preview images (`"MTIM"`).
const IMAGE_ID_BASE: u64 = 0x4D54_494D_0000_0001;

static NEXT_GRAPH_SLOT: AtomicU64 = AtomicU64::new(GRAPH_SLOT_BASE);
static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(IMAGE_ID_BASE);

/// Default key light azimuth angle in degrees.
pub const DEFAULT_LIGHT_YAW_DEG: f32 = 34.0;

/// Default shaderball preview raster resolution in pixels.
const DEFAULT_PREVIEW_PX: u32 = 288;

/// Default 4-tile channel thumbnail raster resolution in pixels.
const DEFAULT_THUMB_PX: u32 = 96;

/// Deterministic command processed by [`MaterialStudioState::apply`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterialStudioCommand {
    /// Switch the active curated [`MaterialPreset`] and rebuild the layer stack.
    SelectPreset(MaterialPreset),
    /// Switch the displayed shaderball [`PreviewChannel`].
    SelectChannel(PreviewChannel),
    /// Select the layer at `index` in [`MaterialStack::layers`].
    SelectLayer(usize),
    /// Toggle [`rndr_pipeline::MaterialLayer::enabled`] for the layer at `index`.
    ToggleLayer(usize),
    /// Add `delta` (`-1.0..=1.0`) to the opacity of the layer at `index`, clamped to `[0.0, 1.0]`.
    AdjustOpacity(usize, f32),
    /// Move the layer at `index` one step higher in compositing order (visually up in the list).
    MoveLayerUp(usize),
    /// Move the layer at `index` one step lower in compositing order (visually down in the list).
    MoveLayerDown(usize),
    /// Rotate the 3-point studio key light azimuth by `delta_deg` degrees.
    RotateLight(f32),
}

/// Authoritative world resource holding live Material Studio state, cached
/// shaderball geometry masks, baked PBR maps, and the laid-out node graph.
#[derive(Clone, Debug)]
pub struct MaterialStudioState {
    /// Currently loaded curated material preset.
    pub preset: MaterialPreset,
    /// Live editable bottom-to-top PBR material layer stack.
    pub stack: MaterialStack,
    /// Zero-based index into [`Self::stack`]`::layers` currently selected.
    pub selected_layer: usize,
    /// Active channel rendered on the main 3D shaderball preview.
    pub preview_channel: PreviewChannel,
    /// Studio key light azimuth angle in degrees (`-180..=180`).
    pub light_yaw_deg: f32,
    /// Set when [`Self::stack`] changed and requires recompilation + PBR rebake.
    pub dirty: bool,
    /// Set when the 3D shaderball or channel thumbnails need rasterization + GPU upload.
    pub preview_dirty: bool,
    /// Cached analytical beveled shaderball geometry masks.
    pub masks: GeometryMasks,
    /// Latest CPU-baked PBR texture maps produced by [`MaterialStack::bake`].
    pub baked: BakedPbrMaps,
    /// Latest non-overlapping layered [`NodeGraphLayout`] compiled from [`Self::stack`].
    pub graph_layout: NodeGraphLayout,
    /// Elapsed milliseconds of the most recent [`MaterialStack::bake`] pass.
    pub bake_ms: f64,
    /// Exact node count reported by [`rndr_motion::MaterialGraph::node_count`].
    pub compiled_node_count: usize,
    /// Texture ID bound to the main shaderball [`ImageView`].
    pub shaderball_img_id: u64,
    /// Texture ID bound to the Albedo thumbnail [`ImageView`].
    pub thumb_albedo_img_id: u64,
    /// Texture ID bound to the Curvature thumbnail [`ImageView`].
    pub thumb_curvature_img_id: u64,
    /// Texture ID bound to the Ambient Occlusion thumbnail [`ImageView`].
    pub thumb_ao_img_id: u64,
    /// Texture ID bound to the Roughness thumbnail [`ImageView`].
    pub thumb_roughness_img_id: u64,
    /// Texture resolution used for baking [`Self::masks`] and [`Self::baked`].
    pub bake_size: u32,
    /// Pixel resolution used for the main shaderball preview texture.
    pub preview_size: u32,
    /// Pixel resolution used for the 4-tile channel breakdown thumbnails.
    pub thumb_size: u32,
    /// Queue of pending [`MaterialStudioCommand`]s drained every `Schedule::Update`.
    pub pending_commands: Vec<MaterialStudioCommand>,
    /// Monotonic revision incremented whenever the left layer-stack UI needs refresh.
    layer_ui_revision: u64,
    /// Last revision synchronized into the spawned layer-stack row entities.
    synced_layer_ui_revision: u64,
    /// Whether the 4 channel thumbnails also need re-rendering (true after rebake).
    thumbs_dirty: bool,
}

impl MaterialStudioState {
    /// Construct initial studio state for `preset`, generating shaderball masks,
    /// compiling the [`NodeGraphLayout`], and baking the initial PBR maps.
    pub fn new(preset: MaterialPreset) -> Self {
        Self::with_sizes(
            preset,
            DEFAULT_BAKE_SIZE,
            DEFAULT_PREVIEW_PX,
            DEFAULT_THUMB_PX,
        )
    }

    /// Construct studio state with explicit bake, preview, and thumbnail pixel
    /// resolutions (useful for fast headless tests or high-resolution exports).
    pub fn with_sizes(
        preset: MaterialPreset,
        bake_size: u32,
        preview_size: u32,
        thumb_size: u32,
    ) -> Self {
        let bake_dim = bake_size.max(16);
        let stack = preset.build_stack();
        let masks = generate_shaderball_masks(bake_dim);
        let t0 = Instant::now();
        let baked = stack
            .bake(bake_dim, bake_dim, &masks)
            .expect("built-in material preset must bake cleanly");
        let bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let graph_layout = NodeGraphLayout::from_stack(&stack)
            .expect("built-in material preset must compile to MaterialGraph");
        let compiled_node_count = graph_layout.compiled_node_count;
        let selected_layer = stack.layers.len().saturating_sub(1);

        let base_img = NEXT_IMAGE_ID.fetch_add(5, Ordering::Relaxed);

        Self {
            preset,
            stack,
            selected_layer,
            preview_channel: PreviewChannel::Lit,
            light_yaw_deg: DEFAULT_LIGHT_YAW_DEG,
            dirty: false,
            preview_dirty: true,
            masks,
            baked,
            graph_layout,
            bake_ms,
            compiled_node_count,
            shaderball_img_id: base_img,
            thumb_albedo_img_id: base_img + 1,
            thumb_curvature_img_id: base_img + 2,
            thumb_ao_img_id: base_img + 3,
            thumb_roughness_img_id: base_img + 4,
            bake_size: bake_dim,
            preview_size: preview_size.max(32),
            thumb_size: thumb_size.max(16),
            pending_commands: Vec::new(),
            layer_ui_revision: 1,
            synced_layer_ui_revision: 0,
            thumbs_dirty: true,
        }
    }

    /// Enqueue a command to be processed on the next `Schedule::Update`.
    pub fn push_command(&mut self, cmd: MaterialStudioCommand) {
        self.pending_commands.push(cmd);
    }

    /// Deterministically apply one [`MaterialStudioCommand`], updating state and
    /// dirty flags without blocking on immediate texture baking.
    pub fn apply(&mut self, cmd: MaterialStudioCommand) {
        match cmd {
            MaterialStudioCommand::SelectPreset(preset) => {
                if self.preset != preset {
                    self.preset = preset;
                    self.stack = preset.build_stack();
                    self.selected_layer = self.stack.layers.len().saturating_sub(1);
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::SelectChannel(channel) => {
                if self.preview_channel != channel {
                    self.preview_channel = channel;
                    self.preview_dirty = true;
                }
            }
            MaterialStudioCommand::SelectLayer(index) => {
                if index < self.stack.layers.len() && self.selected_layer != index {
                    self.selected_layer = index;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::ToggleLayer(index) => {
                if let Some(layer) = self.stack.layers.get(index) {
                    let next = !layer.enabled;
                    if self.stack.set_layer_enabled(index, next).is_ok() {
                        self.selected_layer = index;
                        self.dirty = true;
                        self.preview_dirty = true;
                        self.thumbs_dirty = true;
                        self.bump_layer_ui();
                    }
                }
            }
            MaterialStudioCommand::AdjustOpacity(index, delta) => {
                if let Some(layer) = self.stack.layers.get(index) {
                    let next = (layer.opacity + delta).clamp(0.0, 1.0);
                    if (next - layer.opacity).abs() > 1e-4
                        && self.stack.set_layer_opacity(index, next).is_ok()
                    {
                        self.selected_layer = index;
                        self.dirty = true;
                        self.preview_dirty = true;
                        self.thumbs_dirty = true;
                        self.bump_layer_ui();
                    }
                }
            }
            MaterialStudioCommand::MoveLayerUp(index) => {
                // Layers are displayed top-to-bottom (highest stack index at top),
                // so moving visually up increases the stack index by 1.
                let len = self.stack.layers.len();
                if index + 1 < len && self.stack.move_layer(index, index + 1).is_ok() {
                    self.selected_layer = index + 1;
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::MoveLayerDown(index) => {
                // Moving visually down decreases the stack index by 1.
                if index > 0
                    && index < self.stack.layers.len()
                    && self.stack.move_layer(index, index - 1).is_ok()
                {
                    self.selected_layer = index - 1;
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::RotateLight(delta_deg) => {
                if delta_deg.is_finite() && delta_deg.abs() > 1e-4 {
                    let mut next = (self.light_yaw_deg + delta_deg) % 360.0;
                    if next > 180.0 {
                        next -= 360.0;
                    } else if next < -180.0 {
                        next += 360.0;
                    }
                    self.light_yaw_deg = next;
                    self.preview_dirty = true;
                }
            }
        }
    }

    /// Recompile [`Self::graph_layout`] and rebake [`Self::baked`] whenever
    /// [`Self::dirty`] is set, updating [`Self::bake_ms`] and
    /// [`Self::compiled_node_count`].
    ///
    /// Returns `Ok(true)` if a rebake occurred, or `Ok(false)` if already clean.
    pub fn rebake_if_needed(&mut self) -> Result<bool, String> {
        if !self.dirty {
            return Ok(false);
        }
        let t0 = Instant::now();
        let layout = NodeGraphLayout::from_stack(&self.stack)?;
        let baked = self
            .stack
            .bake(self.bake_size, self.bake_size, &self.masks)?;
        self.bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.compiled_node_count = layout.compiled_node_count;
        self.graph_layout = layout;
        self.baked = baked;
        self.dirty = false;
        self.preview_dirty = true;
        self.thumbs_dirty = true;
        Ok(true)
    }

    /// Format the live header telemetry badge string.
    pub fn telemetry_display(&self) -> String {
        let active = self.stack.layers.iter().filter(|l| l.enabled).count();
        let total = self.stack.layers.len();
        format!(
            "{active}/{total} layers · {} graph nodes · {:.1} ms bake",
            self.compiled_node_count, self.bake_ms
        )
    }

    fn bump_layer_ui(&mut self) {
        self.layer_ui_revision = self.layer_ui_revision.wrapping_add(1);
    }
}

/// Entity handles for every panel, interactive pill, image view, and telemetry
/// label spawned by [`spawn_material_studio`].
#[derive(Clone, Debug)]
pub struct MaterialStudioEntities {
    /// Full-viewport root container entity.
    pub root: Entity,
    /// Center node-graph [`SurfaceSlot`] entity.
    pub graph_slot: Entity,
    /// Allocated [`SurfaceSlot::id`] for [`Self::graph_slot`].
    pub graph_slot_id: u64,
    /// Header live telemetry pill entity.
    pub telemetry_label: Entity,
    /// Header preset buttons in [`MaterialPreset::ALL`] order.
    pub preset_buttons: Vec<(MaterialPreset, Entity)>,
    /// Header channel buttons in [`PreviewChannel::ALL`] order.
    pub channel_buttons: Vec<(PreviewChannel, Entity)>,
    /// Left-panel container holding dynamically synced top-to-bottom layer cards.
    pub layer_list_container: Entity,
    /// Left-panel quick action buttons (`TOGGLE`, `UP`, `DN`, `-10%`, `+10%`).
    pub btn_toggle_layer: Entity,
    /// Move selected layer up in compositing order.
    pub btn_move_up: Entity,
    /// Move selected layer down in compositing order.
    pub btn_move_down: Entity,
    /// Decrease selected layer opacity by 10%.
    pub btn_opacity_down: Entity,
    /// Increase selected layer opacity by 10%.
    pub btn_opacity_up: Entity,
    /// Selected Layer Inspector title & blend line.
    pub inspector_title: Entity,
    /// Selected Layer Inspector PBR scalar parameters readout.
    pub inspector_pbr: Entity,
    /// Selected Layer Inspector SmartMask breakdown readout.
    pub inspector_mask: Entity,
    /// Center graph header subtitle label.
    pub graph_header_meta: Entity,
    /// Right-panel active channel badge next to preview title.
    pub preview_channel_badge: Entity,
    /// Right-panel main shaderball [`ImageView`] entity.
    pub shaderball_image: Entity,
    /// Right-panel shaderball light & shading telemetry line.
    pub preview_meta_label: Entity,
    /// Clickable 4-tile channel thumbnail container entities.
    pub thumb_tiles: Vec<(PreviewChannel, Entity)>,
}

/// Private clickable control marker mapping a laid-out entity hit to a
/// [`MaterialStudioCommand`].
#[derive(Clone, Copy, Debug)]
struct StudioButton(MaterialStudioCommand);

impl Component for StudioButton {}

/// Private dynamic action button whose command depends on `selected_layer`.
#[derive(Clone, Copy, Debug)]
enum SelectedLayerAction {
    Toggle,
    MoveUp,
    MoveDown,
    OpacityDown,
    OpacityUp,
}

impl Component for SelectedLayerAction {}

/// Marker resource ensuring [`MaterialStudioPlugin`] installs idempotently.
#[derive(Clone, Copy, Debug, Default)]
struct MaterialStudioPluginInstalled;

/// Plugin wiring Material Studio keyboard shortcuts, button & node-graph click
/// hit-testing, lazy PBR rebaking + GPU [`load_rgba`] uploads, and UI telemetry
/// synchronization.
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialStudioPlugin;

impl Plugin for MaterialStudioPlugin {
    fn build(self, app: &mut App) {
        if app
            .world()
            .resource::<MaterialStudioPluginInstalled>()
            .is_some()
        {
            return;
        }
        app.world_mut()
            .insert_resource(MaterialStudioPluginInstalled);

        app.add_system(Schedule::Input, material_studio_input_system);
        app.add_system(Schedule::Update, material_studio_update_system);
        app.add_system(Schedule::PostUpdate, material_studio_sync_ui_system);
    }
}

/// High-level Material Studio host pairing a configured [`App`] with its
/// spawned [`MaterialStudioEntities`].
pub struct MaterialStudioApp {
    /// Configured [`rndr_core::App`] ready for headless stepping or `rndr_render::run`.
    pub app: App,
    /// Handles to the spawned Material Studio UI entities.
    pub entities: MaterialStudioEntities,
}

impl MaterialStudioApp {
    /// Create an interactive Material Studio pre-loaded with `preset` in a
    /// `1440×900` dark-studio window.
    pub fn new(preset: MaterialPreset) -> Self {
        let mut app = App::new();
        app.world_mut().insert_resource(WindowConfig {
            title: format!("RNDR Material Studio — {}", preset.label()),
            size: LogicalSize::new(1440.0, 900.0),
            min_size: Some(LogicalSize::new(1080.0, 680.0)),
            ..WindowConfig::default()
        });
        app.add_plugin(MaterialStudioPlugin);
        let entities = spawn_material_studio(app.world_mut(), preset);
        Self { app, entities }
    }

    /// Select an initial [`PreviewChannel`] before the first frame.
    pub fn with_channel(mut self, channel: PreviewChannel) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            state.apply(MaterialStudioCommand::SelectChannel(channel));
        }
        self
    }

    /// Set the initial key light azimuth in degrees before the first frame.
    pub fn with_light_yaw(mut self, yaw_deg: f32) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            let delta = yaw_deg - state.light_yaw_deg;
            state.apply(MaterialStudioCommand::RotateLight(delta));
        }
        self
    }

    /// Consume this builder and return the configured [`App`] for `rndr_render::run`.
    pub fn into_app(self) -> App {
        self.app
    }
}

/// Spawn the complete 3-column dark-studio Material Node Editor & Live PBR
/// Shaderball workstation into `world`, uploading initial shaderball and
/// 4-channel breakdown textures immediately via [`rndr_render::load_rgba`].
pub fn spawn_material_studio(world: &mut World, preset: MaterialPreset) -> MaterialStudioEntities {
    let graph_slot_id = NEXT_GRAPH_SLOT.fetch_add(1, Ordering::Relaxed);
    let mut studio_state = MaterialStudioState::new(preset);

    // Upload initial shaderball & 4-tile textures right away so even a single
    // headless render pass has valid GPU pixels on frame 0.
    upload_preview_textures(world, &mut studio_state);

    // Root full-viewport dark container.
    let root = world.spawn((
        Layout {
            axis: Axis::Column,
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        },
        theme::BG_APP,
    ));

    // =========================================================================
    // 1. TOP HEADER BAR
    // =========================================================================
    let header = spawn_child(
        world,
        root,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_MD,
                width: Size::Fill,
                height: Size::Px(theme::HEADER_HEIGHT),
                ..Layout::row()
            },
            Padding::symmetric(theme::PAD_NONE, theme::PAD_HEADER_X),
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
        ),
    );

    // Left: Brand pill + studio title.
    let header_left = spawn_child(
        world,
        header,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_SM,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ),
    );
    spawn_pill_label(
        world,
        header_left,
        "RNDR",
        theme::CORAL,
        theme::TEXT_PRIMARY,
        theme::CORAL,
        10.0,
        FONT_WEIGHT_BOLD,
        8.0,
        4.0,
    );
    spawn_text(
        world,
        header_left,
        "MATERIAL STUDIO",
        theme::TEXT_PRIMARY,
        12.0,
        FONT_WEIGHT_BOLD,
    );

    // Center-Left: Preset selector pills.
    let preset_group = spawn_child(
        world,
        header,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_XS,
                ..Layout::row()
            },
            Align {
                justify: Justify::Center,
                items: Items::Center,
            },
        ),
    );
    let mut preset_buttons = Vec::with_capacity(MaterialPreset::ALL.len());
    for p in MaterialPreset::ALL {
        let btn = spawn_button(
            world,
            preset_group,
            p.short_label(),
            MaterialStudioCommand::SelectPreset(p),
            false,
        );
        preset_buttons.push((p, btn));
    }

    // Center-Right: Preview channel pills.
    let channel_group = spawn_child(
        world,
        header,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_XXS,
                ..Layout::row()
            },
            Align {
                justify: Justify::Center,
                items: Items::Center,
            },
        ),
    );
    let mut channel_buttons = Vec::with_capacity(PreviewChannel::ALL.len());
    for ch in PreviewChannel::ALL {
        let btn = spawn_compact_button(
            world,
            channel_group,
            ch.short_label(),
            MaterialStudioCommand::SelectChannel(ch),
        );
        channel_buttons.push((ch, btn));
    }

    // Right: Live bake & graph telemetry pill.
    let telemetry_label = spawn_pill_label(
        world,
        header,
        &studio_state.telemetry_display(),
        theme::BG_STAGE_MATTE,
        theme::EMERALD,
        theme::BORDER_STRONG,
        10.0,
        FONT_WEIGHT_BOLD,
        10.0,
        4.0,
    );

    // =========================================================================
    // 2. MAIN 3-COLUMN WORKSPACE (Left 280px | Center Fill | Right 340px)
    // =========================================================================
    let body = spawn_child(
        world,
        root,
        (Layout {
            axis: Axis::Row,
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::row()
        },),
    );

    // -------------------------------------------------------------------------
    // LEFT PANEL (280px): LAYER STACK + SELECTED LAYER INSPECTOR
    // -------------------------------------------------------------------------
    let left_panel = spawn_child(
        world,
        body,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_SM,
                width: Size::Px(theme::LEFT_PANEL_WIDTH),
                height: Size::Fill,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_PANEL),
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
        ),
    );

    // Layer stack header + action buttons row.
    let stack_header_row = spawn_child(
        world,
        left_panel,
        (
            Layout {
                axis: Axis::Row,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
        ),
    );
    spawn_section_heading(world, stack_header_row, "LAYER STACK (TOP → BASE)");
    spawn_text(
        world,
        stack_header_row,
        "SUBSTANCE PBR",
        theme::CYAN,
        9.0,
        FONT_WEIGHT_BOLD,
    );

    let action_row = spawn_fill_row(world, left_panel, theme::GAP_XS);
    let btn_toggle_layer =
        spawn_action_button(world, action_row, "ON/OFF", SelectedLayerAction::Toggle);
    let btn_move_up = spawn_action_button(world, action_row, "▲ UP", SelectedLayerAction::MoveUp);
    let btn_move_down =
        spawn_action_button(world, action_row, "▼ DN", SelectedLayerAction::MoveDown);
    let btn_opacity_down =
        spawn_action_button(world, action_row, "-10%", SelectedLayerAction::OpacityDown);
    let btn_opacity_up =
        spawn_action_button(world, action_row, "+10%", SelectedLayerAction::OpacityUp);

    // Dynamic top-to-bottom Layer Cards container.
    let layer_list_container = spawn_child(
        world,
        left_panel,
        (Layout {
            axis: Axis::Column,
            gap: theme::GAP_TIGHT,
            width: Size::Fill,
            height: Size::Fill,
            min_height: 0.0,
            ..Layout::column()
        },),
    );

    // Selected Layer Inspector card pinned at bottom of Left Panel.
    spawn_section_heading(world, left_panel, "SELECTED LAYER INSPECTOR");
    let inspector_card = spawn_card(world, left_panel, theme::GAP_XS);
    let inspector_title = spawn_wrapped_text(
        world,
        inspector_card,
        "Layer",
        theme::TEXT_PRIMARY,
        11.0,
        FONT_WEIGHT_BOLD,
    );
    let inspector_pbr = spawn_wrapped_text(
        world,
        inspector_card,
        "Roughness 0.50 · Metallic 0.00 · Height +0.00",
        theme::CYAN,
        10.0,
        FONT_WEIGHT_BOLD,
    );
    let inspector_mask = spawn_wrapped_text(
        world,
        inspector_card,
        "Mask: Full",
        theme::TEXT_SECONDARY,
        9.5,
        FONT_WEIGHT_REGULAR,
    );
    spawn_wrapped_text(
        world,
        left_panel,
        "Keys: 1-3 Preset · Tab Ch · ↑↓ Layer · Space Mute · [/] Opac · ←→ Light",
        theme::TEXT_MUTED,
        9.0,
        FONT_WEIGHT_REGULAR,
    );

    // -------------------------------------------------------------------------
    // CENTER CANVAS (Fill): MATERIAL NODE GRAPH
    // -------------------------------------------------------------------------
    let center_wrap = spawn_child(
        world,
        body,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_SM,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_PANEL),
            theme::BG_APP,
        ),
    );

    let graph_bar = spawn_child(
        world,
        center_wrap,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_MD,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
        ),
    );
    spawn_section_heading(
        world,
        graph_bar,
        "MATERIAL NODE GRAPH · rndr_motion::MaterialGraph",
    );
    let graph_header_meta = spawn_text(
        world,
        graph_bar,
        "Click any layer node to inspect · Bezier typed sockets",
        theme::TEXT_SECONDARY,
        10.0,
        FONT_WEIGHT_REGULAR,
    );

    let graph_frame = spawn_child(
        world,
        center_wrap,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_BEZEL),
            theme::BG_STAGE_MATTE,
            Border {
                color: theme::BORDER_STRONG,
                width: theme::BORDER_THIN,
            },
            Radius(theme::RADIUS_LG),
        ),
    );
    let graph_slot = spawn_child(
        world,
        graph_frame,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            SurfaceSlot { id: graph_slot_id },
        ),
    );

    // Register MaterialGraphPainter in CanvasRegistry.
    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(
            graph_slot_id,
            MaterialGraphPainter {
                entity: graph_slot,
                slot: graph_slot_id,
            },
        );
    }

    // -------------------------------------------------------------------------
    // RIGHT PANEL (340px): LIVE SHADERBALL PREVIEW + 4-TILE STRIP + MASK LEGEND
    // -------------------------------------------------------------------------
    let right_panel = spawn_child(
        world,
        body,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_MD,
                width: Size::Px(theme::RIGHT_PANEL_WIDTH),
                height: Size::Fill,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_PANEL),
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
        ),
    );

    // Preview header + channel pill + light yaw controls.
    let preview_hdr = spawn_child(
        world,
        right_panel,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_XS,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
        ),
    );
    spawn_section_heading(world, preview_hdr, "LIVE SHADERBALL");
    let preview_hdr_right = spawn_child(
        world,
        preview_hdr,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_XS,
                ..Layout::row()
            },
            Align {
                justify: Justify::End,
                items: Items::Center,
            },
        ),
    );
    spawn_compact_button(
        world,
        preview_hdr_right,
        "◀ LGT",
        MaterialStudioCommand::RotateLight(-20.0),
    );
    spawn_compact_button(
        world,
        preview_hdr_right,
        "LGT ▶",
        MaterialStudioCommand::RotateLight(20.0),
    );
    let preview_channel_badge = spawn_pill_label(
        world,
        preview_hdr_right,
        studio_state.preview_channel.short_label(),
        theme::CYAN_BG,
        theme::CYAN,
        theme::CYAN,
        9.5,
        FONT_WEIGHT_BOLD,
        8.0,
        3.0,
    );

    // Main square shaderball bezel hosting ImageView.
    let shaderball_bezel = spawn_child(
        world,
        right_panel,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Px(theme::SHADERBALL_VIEW_SIZE + theme::PAD_BEZEL * 2.0),
                ..Layout::column()
            },
            Padding::all(theme::PAD_BEZEL),
            Align {
                justify: Justify::Center,
                items: Items::Center,
            },
            theme::BG_STAGE_MATTE,
            Border {
                color: theme::BORDER_STRONG,
                width: theme::BORDER_THIN,
            },
            Radius(theme::RADIUS_LG),
        ),
    );
    let shaderball_image = spawn_child(
        world,
        shaderball_bezel,
        (
            Layout {
                width: Size::Px(theme::SHADERBALL_VIEW_SIZE),
                height: Size::Px(theme::SHADERBALL_VIEW_SIZE),
                ..Layout::row()
            },
            ImageView::new(studio_state.shaderball_img_id).with_radius(theme::RADIUS_MD),
        ),
    );

    let preview_meta_label = spawn_text(
        world,
        right_panel,
        "GGX Cook-Torrance · ACES Filmic · Key +34°",
        theme::TEXT_SECONDARY,
        9.5,
        FONT_WEIGHT_REGULAR,
    );

    // 4-Tile Baked Channel Breakdown Strip.
    spawn_section_heading(
        world,
        right_panel,
        "BAKED CHANNEL BREAKDOWN (CLICK TO SOLO)",
    );
    let thumb_row = spawn_child(
        world,
        right_panel,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_SM,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
        ),
    );
    let thumb_specs = [
        (
            PreviewChannel::Albedo,
            "ALBEDO",
            studio_state.thumb_albedo_img_id,
        ),
        (
            PreviewChannel::Curvature,
            "CURVATURE",
            studio_state.thumb_curvature_img_id,
        ),
        (
            PreviewChannel::AmbientOcclusion,
            "AO",
            studio_state.thumb_ao_img_id,
        ),
        (
            PreviewChannel::Roughness,
            "ROUGHNESS",
            studio_state.thumb_roughness_img_id,
        ),
    ];
    let mut thumb_tiles = Vec::with_capacity(thumb_specs.len());
    for (ch, caption, img_id) in thumb_specs {
        let tile = spawn_child(
            world,
            thumb_row,
            (
                Layout {
                    axis: Axis::Column,
                    gap: theme::GAP_XXS,
                    width: Size::Hug,
                    height: Size::Hug,
                    ..Layout::column()
                },
                Padding::all(theme::PAD_TIGHT),
                Align {
                    justify: Justify::Center,
                    items: Items::Center,
                },
                theme::BG_SURFACE,
                Border {
                    color: theme::BORDER_SUBTLE,
                    width: theme::BORDER_THIN,
                },
                Radius(theme::RADIUS_SM),
            ),
        );
        world.insert(tile, StudioButton(MaterialStudioCommand::SelectChannel(ch)));
        spawn_child(
            world,
            tile,
            (
                Layout {
                    width: Size::Px(theme::THUMB_VIEW_SIZE - theme::PAD_TIGHT * 2.0),
                    height: Size::Px(theme::THUMB_VIEW_SIZE - theme::PAD_TIGHT * 2.0),
                    ..Layout::row()
                },
                ImageView::new(img_id).with_radius(theme::RADIUS_XS),
            ),
        );
        spawn_text(
            world,
            tile,
            caption,
            theme::TEXT_SECONDARY,
            8.5,
            FONT_WEIGHT_BOLD,
        );
        thumb_tiles.push((ch, tile));
    }

    // Active Geometry Masks Legend Card.
    spawn_section_heading(world, right_panel, "ACTIVE GEOMETRY MASKS");
    let legend_card = spawn_card(world, right_panel, theme::GAP_XS);
    let legend_items = [
        (
            theme::AMBER,
            "Curvature",
            "Convex bevels (>0.5) & seams (<0.5)",
        ),
        (theme::VIOLET, "AO", "Crevice & groove occlusion visibility"),
        (theme::CYAN, "WorldNormal", "Upward crown slope for TopDust"),
        (
            theme::EMERALD,
            "WorldPos",
            "Seamless triplanar & Y HeightBand",
        ),
        (
            theme::CORAL,
            "Thickness",
            "Thin lateral fins for SubsurfaceThin",
        ),
    ];
    for (dot_color, name, desc) in legend_items {
        let row = spawn_child(
            world,
            legend_card,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_SM,
                    width: Size::Fill,
                    height: Size::Hug,
                    ..Layout::row()
                },
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
            ),
        );
        spawn_child(
            world,
            row,
            (
                Layout {
                    width: Size::Px(theme::DOT_SIZE),
                    height: Size::Px(theme::DOT_SIZE),
                    ..Layout::row()
                },
                dot_color,
                Radius(theme::RADIUS_DOT),
            ),
        );
        spawn_text(world, row, name, theme::TEXT_PRIMARY, 9.5, FONT_WEIGHT_BOLD);
        spawn_text(
            world,
            row,
            desc,
            theme::TEXT_MUTED,
            9.0,
            FONT_WEIGHT_REGULAR,
        );
    }

    let entities = MaterialStudioEntities {
        root,
        graph_slot,
        graph_slot_id,
        telemetry_label,
        preset_buttons,
        channel_buttons,
        layer_list_container,
        btn_toggle_layer,
        btn_move_up,
        btn_move_down,
        btn_opacity_down,
        btn_opacity_up,
        inspector_title,
        inspector_pbr,
        inspector_mask,
        graph_header_meta,
        preview_channel_badge,
        shaderball_image,
        preview_meta_label,
        thumb_tiles,
    };

    world.insert_resource(studio_state);
    world.insert_resource(entities.clone());

    // Populate initial layer cards & button active states immediately.
    material_studio_sync_ui_system(world);

    entities
}

// =============================================================================
// SYSTEMS (Input -> Update -> PostUpdate)
// =============================================================================

fn material_studio_input_system(world: &mut World) {
    let Some(entities) = world.resource::<MaterialStudioEntities>().cloned() else {
        return;
    };
    let Some(input) = world.resource::<Input>().cloned() else {
        return;
    };

    let (layer_count, selected_layer, current_channel, graph_layout) = {
        let Some(state) = world.resource::<MaterialStudioState>() else {
            return;
        };
        (
            state.stack.layers.len(),
            state.selected_layer,
            state.preview_channel,
            state.graph_layout.clone(),
        )
    };

    let mut commands = Vec::new();

    // 1. Keyboard shortcuts.
    if !input.keys.is_empty() {
        for ev in &input.keys {
            if ev.released || ev.synthetic || ev.modifiers.ctrl || ev.modifiers.super_key {
                continue;
            }
            if let Some(cmd) = map_key_event(
                ev.logical,
                ev.code,
                selected_layer,
                layer_count,
                current_channel,
            ) {
                commands.push(cmd);
            }
        }
    } else if let Some(legacy) = input.key {
        if let Some(cmd) = map_legacy_key(legacy, selected_layer, layer_count, current_channel) {
            commands.push(cmd);
        }
    }

    // 2. Pointer clicks on studio buttons, layer cards, action buttons, and graph nodes.
    if input.pointer.pressed && input.pointer.button == PointerButton::Left {
        let [px, py] = input.pointer.position;
        let mut matched_cmd = None;

        for entity in world.entities_with::<StudioButton>() {
            if world
                .get::<Rect>(entity)
                .is_some_and(|r| r.contains(px, py))
            {
                if let Some(btn) = world.get::<StudioButton>(entity) {
                    matched_cmd = Some(btn.0);
                }
            }
        }

        if matched_cmd.is_none() {
            for entity in world.entities_with::<SelectedLayerAction>() {
                if world
                    .get::<Rect>(entity)
                    .is_some_and(|r| r.contains(px, py))
                {
                    if let Some(action) = world.get::<SelectedLayerAction>(entity).copied() {
                        matched_cmd = Some(match action {
                            SelectedLayerAction::Toggle => {
                                MaterialStudioCommand::ToggleLayer(selected_layer)
                            }
                            SelectedLayerAction::MoveUp => {
                                MaterialStudioCommand::MoveLayerUp(selected_layer)
                            }
                            SelectedLayerAction::MoveDown => {
                                MaterialStudioCommand::MoveLayerDown(selected_layer)
                            }
                            SelectedLayerAction::OpacityDown => {
                                MaterialStudioCommand::AdjustOpacity(selected_layer, -0.10)
                            }
                            SelectedLayerAction::OpacityUp => {
                                MaterialStudioCommand::AdjustOpacity(selected_layer, 0.10)
                            }
                        });
                    }
                }
            }
        }

        if matched_cmd.is_none() {
            if let Some(graph_rect) = world.get::<Rect>(entities.graph_slot).copied() {
                if let Some(layer_idx) = hit_test_graph_node(graph_rect, &graph_layout, [px, py]) {
                    matched_cmd = Some(MaterialStudioCommand::SelectLayer(layer_idx));
                }
            }
        }

        if let Some(cmd) = matched_cmd {
            commands.push(cmd);
        }
    }

    if !commands.is_empty() {
        if let Some(state) = world.resource_mut::<MaterialStudioState>() {
            state.pending_commands.extend(commands);
        }
        frame_wake(world).wake();
    }
}

fn map_key_event(
    logical: LogicalKey,
    code: Option<KeyCode>,
    selected_layer: usize,
    layer_count: usize,
    current_channel: PreviewChannel,
) -> Option<MaterialStudioCommand> {
    if matches!(logical, LogicalKey::Named(NamedKey::Tab)) || code == Some(KeyCode::Tab) {
        return Some(MaterialStudioCommand::SelectChannel(current_channel.next()));
    }
    if matches!(logical, LogicalKey::Named(NamedKey::Space))
        || matches!(logical, LogicalKey::Character(' '))
        || code == Some(KeyCode::Space)
    {
        return (layer_count > 0).then_some(MaterialStudioCommand::ToggleLayer(selected_layer));
    }
    if matches!(logical, LogicalKey::Named(NamedKey::ArrowUp)) || code == Some(KeyCode::ArrowUp) {
        // Visually up moves to a higher compositing index.
        if selected_layer + 1 < layer_count {
            return Some(MaterialStudioCommand::SelectLayer(selected_layer + 1));
        }
        return None;
    }
    if matches!(logical, LogicalKey::Named(NamedKey::ArrowDown)) || code == Some(KeyCode::ArrowDown)
    {
        if selected_layer > 0 {
            return Some(MaterialStudioCommand::SelectLayer(selected_layer - 1));
        }
        return None;
    }
    if matches!(logical, LogicalKey::Named(NamedKey::ArrowLeft)) || code == Some(KeyCode::ArrowLeft)
    {
        return Some(MaterialStudioCommand::RotateLight(-15.0));
    }
    if matches!(logical, LogicalKey::Named(NamedKey::ArrowRight))
        || code == Some(KeyCode::ArrowRight)
    {
        return Some(MaterialStudioCommand::RotateLight(15.0));
    }

    let ch = match logical {
        LogicalKey::Character(c) => Some(c),
        _ => match code {
            Some(KeyCode::Digit(d)) => char::from_digit(u32::from(d), 10),
            _ => None,
        },
    }?;

    match ch {
        '1' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::WornRobotArmor,
        )),
        '2' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::OrganicCreatureHide,
        )),
        '3' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::TacticalWovenCloth,
        )),
        '[' => {
            (layer_count > 0).then_some(MaterialStudioCommand::AdjustOpacity(selected_layer, -0.10))
        }
        ']' => {
            (layer_count > 0).then_some(MaterialStudioCommand::AdjustOpacity(selected_layer, 0.10))
        }
        _ => None,
    }
}

fn map_legacy_key(
    key: Key,
    selected_layer: usize,
    layer_count: usize,
    current_channel: PreviewChannel,
) -> Option<MaterialStudioCommand> {
    match key {
        Key::Tab => Some(MaterialStudioCommand::SelectChannel(current_channel.next())),
        Key::Up if selected_layer + 1 < layer_count => {
            Some(MaterialStudioCommand::SelectLayer(selected_layer + 1))
        }
        Key::Down if selected_layer > 0 => {
            Some(MaterialStudioCommand::SelectLayer(selected_layer - 1))
        }
        Key::Left => Some(MaterialStudioCommand::RotateLight(-15.0)),
        Key::Right => Some(MaterialStudioCommand::RotateLight(15.0)),
        _ => None,
    }
}

fn material_studio_update_system(world: &mut World) {
    let mut needs_upload = false;

    if let Some(state) = world.resource_mut::<MaterialStudioState>() {
        let cmds = std::mem::take(&mut state.pending_commands);
        for cmd in cmds {
            state.apply(cmd);
        }
        let _ = state.rebake_if_needed();
        needs_upload = state.preview_dirty;
    }

    if needs_upload {
        let state_opt = world.resource_mut::<MaterialStudioState>().cloned();
        if let Some(mut cloned) = state_opt {
            upload_preview_textures(world, &mut cloned);
            if let Some(state) = world.resource_mut::<MaterialStudioState>() {
                state.preview_dirty = false;
                state.thumbs_dirty = false;
            }
        }
    }
}

fn upload_preview_textures(world: &mut World, state: &mut MaterialStudioState) {
    let main_frame = render_shaderball_preview(
        &state.baked,
        &state.masks,
        state.preview_channel,
        state.preview_size,
        state.light_yaw_deg,
    );
    let _ = load_rgba(
        world,
        state.shaderball_img_id,
        main_frame.width,
        main_frame.height,
        main_frame.rgba,
    );

    if state.thumbs_dirty {
        let thumbs = [
            (PreviewChannel::Albedo, state.thumb_albedo_img_id),
            (PreviewChannel::Curvature, state.thumb_curvature_img_id),
            (PreviewChannel::AmbientOcclusion, state.thumb_ao_img_id),
            (PreviewChannel::Roughness, state.thumb_roughness_img_id),
        ];
        for (ch, img_id) in thumbs {
            let frame = render_channel_thumbnail(&state.baked, &state.masks, ch, state.thumb_size);
            let _ = load_rgba(world, img_id, frame.width, frame.height, frame.rgba);
        }
        state.thumbs_dirty = false;
    }

    state.preview_dirty = false;
}

fn material_studio_sync_ui_system(world: &mut World) {
    let Some(entities) = world.resource::<MaterialStudioEntities>().cloned() else {
        return;
    };
    let Some(snapshot) = world.resource::<MaterialStudioState>().cloned() else {
        return;
    };

    // 1. Header telemetry & active preset/channel pills.
    set_label_text(
        world,
        entities.telemetry_label,
        snapshot.telemetry_display(),
    );
    for &(preset, btn) in &entities.preset_buttons {
        let active = preset == snapshot.preset;
        style_toggle(world, btn, active, theme::CORAL_BG, theme::CORAL);
    }
    for &(channel, btn) in &entities.channel_buttons {
        let active = channel == snapshot.preview_channel;
        style_toggle(world, btn, active, theme::CYAN_BG, theme::CYAN);
    }

    // 2. Right preview channel pill, meta readout, and active thumbnail highlight.
    set_label_text(
        world,
        entities.preview_channel_badge,
        snapshot.preview_channel.short_label().to_string(),
    );
    set_label_text(
        world,
        entities.preview_meta_label,
        format!(
            "{} · Key {:+.0}° · {}×{} PBR",
            snapshot.preview_channel.label(),
            snapshot.light_yaw_deg,
            snapshot.bake_size,
            snapshot.bake_size
        ),
    );
    for &(ch, tile) in &entities.thumb_tiles {
        let active = ch == snapshot.preview_channel;
        if let Some(border) = world.get_mut::<Border>(tile) {
            border.color = if active {
                theme::BORDER_ACTIVE
            } else {
                theme::BORDER_SUBTLE
            };
        }
        if let Some(bg) = world.get_mut::<Color>(tile) {
            *bg = if active {
                theme::BG_SURFACE_ACTIVE
            } else {
                theme::BG_SURFACE
            };
        }
    }

    // 3. Center graph header metadata.
    set_label_text(
        world,
        entities.graph_header_meta,
        format!(
            "{} · {} UI nodes · {} compiled MatNodes",
            snapshot.preset.label(),
            snapshot.graph_layout.nodes.len(),
            snapshot.compiled_node_count
        ),
    );

    // 4. Rebuild Left Layer Stack cards whenever revision advances.
    if snapshot.layer_ui_revision != snapshot.synced_layer_ui_revision {
        rebuild_layer_stack_rows(world, entities.layer_list_container, &snapshot);
        if let Some(state) = world.resource_mut::<MaterialStudioState>() {
            state.synced_layer_ui_revision = snapshot.layer_ui_revision;
        }
    }

    // 5. Update Selected Layer Inspector card.
    if let Some(layer) = snapshot.stack.layers.get(snapshot.selected_layer) {
        let pct = (layer.opacity * 100.0).round() as u32;
        let status = if layer.enabled { "ACTIVE" } else { "MUTED" };
        set_label_text(
            world,
            entities.inspector_title,
            format!(
                "L{} · {}  [{status} · {} {pct}%]",
                snapshot.selected_layer + 1,
                layer.name,
                blend_mode_label(layer.blend_mode),
            ),
        );
        set_label_text(
            world,
            entities.inspector_pbr,
            format!(
                "Rough {:.2} · Metal {:.2} · Height {:+.2} · Var {:.2}",
                layer.surface.roughness,
                layer.surface.metallic,
                layer.surface.height_offset,
                layer.surface.color_variation,
            ),
        );
        set_label_text(
            world,
            entities.inspector_mask,
            smart_mask_detail(&layer.mask),
        );
    } else {
        set_label_text(world, entities.inspector_title, "No layers".to_string());
        set_label_text(world, entities.inspector_pbr, String::new());
        set_label_text(world, entities.inspector_mask, String::new());
    }
}

fn rebuild_layer_stack_rows(world: &mut World, container: Entity, snapshot: &MaterialStudioState) {
    let existing = children_of(world, container);
    for child in existing {
        despawn(world, child);
    }

    // Substance Painter convention: topmost composited layer (highest index) at top.
    for idx in (0..snapshot.stack.layers.len()).rev() {
        let layer = &snapshot.stack.layers[idx];
        let selected = idx == snapshot.selected_layer;
        let enabled = layer.enabled;

        let card_bg = if selected {
            theme::BG_SURFACE_ACTIVE
        } else if enabled {
            theme::BG_SURFACE
        } else {
            theme::BG_MUTED_ROW
        };
        let card_border = if selected {
            theme::BORDER_ACTIVE
        } else {
            theme::BORDER_SUBTLE
        };

        let card = spawn_child(
            world,
            container,
            (
                Layout {
                    axis: Axis::Column,
                    gap: theme::GAP_XS,
                    width: Size::Fill,
                    height: Size::Hug,
                    ..Layout::column()
                },
                Padding::all(theme::PAD_SM),
                card_bg,
                Border {
                    color: card_border,
                    width: theme::BORDER_THIN,
                },
                Radius(theme::RADIUS_MD),
                StudioButton(MaterialStudioCommand::SelectLayer(idx)),
            ),
        );

        // Top row: Active/Muted toggle pill + RGB swatch chip + Layer name.
        let top_row = spawn_child(
            world,
            card,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_SM,
                    width: Size::Fill,
                    height: Size::Hug,
                    ..Layout::row()
                },
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
            ),
        );

        let (badge_txt, badge_bg, badge_fg, badge_bdr) = if enabled {
            ("ON", theme::EMERALD_BG, theme::EMERALD, theme::EMERALD)
        } else {
            (
                "OFF",
                theme::SLATE_TAG_BG,
                theme::TEXT_MUTED,
                theme::BORDER_SUBTLE,
            )
        };
        let toggle_badge = spawn_pill_label(
            world,
            top_row,
            badge_txt,
            badge_bg,
            badge_fg,
            badge_bdr,
            8.5,
            FONT_WEIGHT_BOLD,
            5.0,
            2.0,
        );
        world.insert(
            toggle_badge,
            StudioButton(MaterialStudioCommand::ToggleLayer(idx)),
        );

        // Swatch chip showing linear-to-sRGB material color.
        spawn_child(
            world,
            top_row,
            (
                Layout {
                    width: Size::Px(theme::SWATCH_SIZE),
                    height: Size::Px(theme::SWATCH_SIZE),
                    ..Layout::row()
                },
                linear_rgb_swatch(layer.surface.base_color),
                Border {
                    color: theme::BORDER_STRONG,
                    width: theme::BORDER_THIN,
                },
                Radius(theme::RADIUS_XS),
            ),
        );

        // Layer title.
        let name_color = if enabled {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_MUTED
        };
        spawn_child(
            world,
            top_row,
            (
                Layout {
                    width: Size::Fill,
                    height: Size::Hug,
                    min_width: 0.0,
                    ..Layout::row()
                },
                Label::new(&layer.name)
                    .with_color(name_color)
                    .overflow(TextOverflow::Ellipsis),
                LabelBox::CONTENT,
                studio_text_style(10.5, FONT_WEIGHT_BOLD, TextAlign::Start),
            ),
        );

        // Bottom row: SmartMask tag pill + BlendMode & Opacity readout.
        let meta_row = spawn_child(
            world,
            card,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_SM,
                    width: Size::Fill,
                    height: Size::Hug,
                    ..Layout::row()
                },
                Align {
                    justify: Justify::SpaceBetween,
                    items: Items::Center,
                },
            ),
        );
        let (tag_bg, tag_fg) = smart_mask_tag_colors(&layer.mask, enabled);
        spawn_pill_label(
            world,
            meta_row,
            smart_mask_tag(&layer.mask),
            tag_bg,
            tag_fg,
            tag_bg,
            8.5,
            FONT_WEIGHT_BOLD,
            6.0,
            2.0,
        );
        let pct = (layer.opacity * 100.0).round() as u32;
        spawn_text(
            world,
            meta_row,
            &format!("{} · {pct}%", blend_mode_label(layer.blend_mode)),
            if enabled {
                theme::TEXT_SECONDARY
            } else {
                theme::TEXT_MUTED
            },
            9.0,
            FONT_WEIGHT_REGULAR,
        );

        // Opacity horizontal progress bar.
        let bar_track = spawn_child(
            world,
            card,
            (
                Layout {
                    axis: Axis::Row,
                    width: Size::Fill,
                    height: Size::Px(theme::BAR_HEIGHT),
                    ..Layout::row()
                },
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
                theme::BAR_TRACK,
                Radius(theme::RADIUS_BAR),
            ),
        );
        let bar_fill_color = if !enabled {
            theme::BAR_FILL_MUTED
        } else if selected {
            theme::BAR_FILL_ACTIVE
        } else {
            theme::BAR_FILL_NORMAL
        };
        let fill_px = (layer.opacity.clamp(0.0, 1.0) * 244.0).round().max(4.0);
        spawn_child(
            world,
            bar_track,
            (
                Layout {
                    width: Size::Px(fill_px),
                    height: Size::Px(theme::BAR_HEIGHT),
                    ..Layout::row()
                },
                bar_fill_color,
                Radius(theme::RADIUS_BAR),
            ),
        );
    }
}

fn smart_mask_tag_colors(mask: &SmartMask, enabled: bool) -> (Color, Color) {
    if !enabled {
        return (theme::SLATE_TAG_BG, theme::TEXT_MUTED);
    }
    match mask {
        SmartMask::Full | SmartMask::Uniform(_) => (theme::SLATE_TAG_BG, theme::TEXT_SECONDARY),
        SmartMask::ChamferWear { .. } | SmartMask::ChippedPaint { .. } => {
            (theme::AMBER_BG, theme::AMBER)
        }
        SmartMask::RecessGrime { .. } | SmartMask::HeightBand { .. } | SmartMask::Max(_, _) => {
            (theme::VIOLET_BG, theme::VIOLET)
        }
        SmartMask::SubsurfaceThin { .. } | SmartMask::Decal { .. } | SmartMask::Multiply(_, _) => {
            (theme::CORAL_BG, theme::CORAL)
        }
        SmartMask::TopDust { .. }
        | SmartMask::TriplanarNoise { .. }
        | SmartMask::FabricWeave { .. }
        | SmartMask::Invert(_) => (theme::CYAN_BG, theme::CYAN),
    }
}

// =============================================================================
// MATERIAL NODE GRAPH CANVAS PAINTER
// =============================================================================

struct MaterialGraphPainter {
    entity: Entity,
    slot: u64,
}

impl MaterialGraphPainter {
    fn resolve_rect(&self, world: &World) -> Option<Rect> {
        if let Some(rect) = world.get::<Rect>(self.entity).copied() {
            if rect.w > 0.0 && rect.h > 0.0 {
                return Some(rect);
            }
        }
        for entity in world.entities_with::<SurfaceSlot>() {
            if world
                .get::<SurfaceSlot>(entity)
                .is_some_and(|s| s.id == self.slot)
            {
                if let Some(rect) = world.get::<Rect>(entity).copied() {
                    if rect.w > 0.0 && rect.h > 0.0 {
                        return Some(rect);
                    }
                }
            }
        }
        world.resource::<Viewport>().and_then(|vp| {
            (vp.width > 0.0 && vp.height > 0.0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                w: vp.width,
                h: vp.height,
            })
        })
    }
}

impl CanvasPainter for MaterialGraphPainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(rect) = self.resolve_rect(world) else {
            return;
        };
        let Some(state) = world.resource::<MaterialStudioState>() else {
            return;
        };
        paint_material_graph(
            world,
            canvas,
            rect,
            &state.graph_layout,
            state.selected_layer,
        );
    }
}

#[derive(Clone, Copy)]
struct GraphViewportTransform {
    scale: f32,
    offset_x: f32,
    offset_y: f32,
}

impl GraphViewportTransform {
    fn fit(slot: Rect, bounds: Rect) -> Self {
        let avail_w = (slot.w - gtheme::CANVAS_FIT_MARGIN * 2.0).max(16.0);
        let avail_h = (slot.h - gtheme::CANVAS_FIT_MARGIN * 2.0).max(16.0);
        let scale = (avail_w / bounds.w.max(1.0))
            .min(avail_h / bounds.h.max(1.0))
            .clamp(0.38, 1.05);
        let drawn_w = bounds.w * scale;
        let drawn_h = bounds.h * scale;
        let offset_x = slot.x + (slot.w - drawn_w) * 0.5 - bounds.x * scale;
        let offset_y = slot.y + (slot.h - drawn_h) * 0.5 - bounds.y * scale;
        Self {
            scale,
            offset_x,
            offset_y,
        }
    }

    #[inline]
    fn pt(self, p: [f32; 2]) -> [f32; 2] {
        [
            p[0] * self.scale + self.offset_x,
            p[1] * self.scale + self.offset_y,
        ]
    }

    #[inline]
    fn rect(self, r: Rect) -> Rect {
        Rect {
            x: r.x * self.scale + self.offset_x,
            y: r.y * self.scale + self.offset_y,
            w: r.w * self.scale,
            h: r.h * self.scale,
        }
    }
}

/// Hit-test a pointer position inside the graph slot against all layer-linked
/// [`GraphNodeCard`]s, returning the matched layer index if any.
pub fn hit_test_graph_node(
    slot_rect: Rect,
    layout: &NodeGraphLayout,
    pointer: [f32; 2],
) -> Option<usize> {
    if !slot_rect.contains(pointer[0], pointer[1]) {
        return None;
    }
    let xf = GraphViewportTransform::fit(slot_rect, layout.bounds);
    for card in &layout.nodes {
        if let Some(layer_idx) = card.layer_index {
            if xf.rect(card.rect).contains(pointer[0], pointer[1]) {
                return Some(layer_idx);
            }
        }
    }
    None
}

/// Paint `layout` onto `canvas` inside `rect` with studio dot grid, column
/// headers, glowing cubic Bezier wires, color-coded node cards, material
/// swatches, typed sockets, and active-layer highlight.
pub fn paint_material_graph(
    world: &World,
    canvas: &mut Canvas,
    rect: Rect,
    layout: &NodeGraphLayout,
    selected_layer: usize,
) {
    if !rect.w.is_finite() || !rect.h.is_finite() || rect.w <= 4.0 || rect.h <= 4.0 {
        return;
    }

    canvas.push_layer(SceneLayer::scissor(rect));

    // 1. Dark studio canvas backdrop.
    canvas.fill(
        Path::round_rect(rect, 0.0),
        gtheme::CANVAS_BG,
        FillRule::NonZero,
    );

    // 2. Subtle studio dot grid.
    let step = gtheme::GRID_STEP;
    let cols = (rect.w / step).ceil() as i32;
    let rows = (rect.h / step).ceil() as i32;
    for r in 0..=rows {
        let y = rect.y + r as f32 * step + step * 0.5;
        if y > rect.y + rect.h {
            break;
        }
        for c in 0..=cols {
            let x = rect.x + c as f32 * step + step * 0.5;
            if x > rect.x + rect.w {
                break;
            }
            let major = r % 4 == 0 && c % 4 == 0;
            let dot_r = if major {
                gtheme::GRID_MAJOR_DOT_R
            } else {
                gtheme::GRID_DOT_R
            };
            let dot_col = if major {
                gtheme::GRID_DOT_MAJOR
            } else {
                gtheme::GRID_DOT_MINOR
            };
            canvas.fill(
                Path::ellipse([x, y], [dot_r, dot_r]),
                dot_col,
                FillRule::NonZero,
            );
        }
    }

    let xf = GraphViewportTransform::fit(rect, layout.bounds);

    // 3. Subtle column header labels.
    let col_headers = [
        (24.0f32, 148.0f32, "GEOMETRY MASKS"),
        (224.0, 166.0, "SMART MASKS"),
        (444.0, 178.0, "LAYER SURFACES"),
        (676.0, 166.0, "BLEND CASCADE"),
        (896.0, 166.0, "PBR OUTPUT"),
    ];
    let header_y = (layout.bounds.y + 18.0) * xf.scale + xf.offset_y;
    for (cx, cw, title) in col_headers {
        let band = xf.rect(Rect {
            x: cx - 6.0,
            y: layout.bounds.y + 12.0,
            w: cw + 12.0,
            h: layout.bounds.h - 24.0,
        });
        canvas.fill(
            Path::round_rect(band, gtheme::NODE_CORNER * xf.scale),
            gtheme::COLUMN_BAND_BG,
            FillRule::NonZero,
        );
        draw_canvas_text(
            world,
            canvas,
            title,
            [cx * xf.scale + xf.offset_x, header_y],
            cw * xf.scale,
            (9.5 * xf.scale).clamp(7.5, 11.0),
            FONT_WEIGHT_BOLD,
            gtheme::COLUMN_HEADER_TEXT,
            TextAlign::Center,
        );
    }

    // 4. Cubic Bezier wires (muted first, then active, then selected-layer glow on top).
    for pass in 0..2 {
        for wire in &layout.wires {
            let is_selected = wire.layer_index == Some(selected_layer);
            if (pass == 0 && is_selected) || (pass == 1 && !is_selected) {
                continue;
            }
            let p0 = xf.pt(wire.p0);
            let c1 = xf.pt(wire.c1);
            let c2 = xf.pt(wire.c2);
            let p1 = xf.pt(wire.p1);
            let mut pb = Path::builder();
            pb.move_to(p0);
            pb.cubic_to(c1, c2, p1);
            let path = pb.build();

            if !wire.enabled {
                canvas.stroke(
                    path,
                    gtheme::WIRE_MUTED,
                    Stroke::solid((1.3 * xf.scale).max(1.0)).with_cap(Cap::Round),
                );
                continue;
            }

            let (core_color, glow_color) = wire_colors(wire.kind);
            let glow_w = if is_selected { 6.2 } else { 4.0 } * xf.scale;
            let core_w = if is_selected { 2.4 } else { 1.7 } * xf.scale;
            canvas.stroke(
                path.clone(),
                glow_color,
                Stroke::solid(glow_w.max(2.0)).with_cap(Cap::Round),
            );
            canvas.stroke(
                path,
                core_color,
                Stroke::solid(core_w.max(1.2)).with_cap(Cap::Round),
            );
        }
    }

    // 5. Node cards.
    for card in &layout.nodes {
        let is_selected = card.layer_index == Some(selected_layer);
        paint_node_card(world, canvas, xf, card, is_selected);
    }

    canvas.pop_layer();
}

fn paint_node_card(
    world: &World,
    canvas: &mut Canvas,
    xf: GraphViewportTransform,
    card: &GraphNodeCard,
    selected: bool,
) {
    let r = xf.rect(card.rect);
    let corner = (gtheme::NODE_CORNER * xf.scale).max(3.0);

    // Subtle elevation shadow.
    let shadow = Rect {
        x: r.x + 2.0 * xf.scale,
        y: r.y + 3.5 * xf.scale,
        w: r.w,
        h: r.h,
    };
    canvas.fill(
        Path::round_rect(shadow, corner),
        gtheme::CARD_SHADOW,
        FillRule::NonZero,
    );

    // Active layer outer glow halo.
    if selected {
        let glow_rect = Rect {
            x: r.x - 2.5,
            y: r.y - 2.5,
            w: r.w + 5.0,
            h: r.h + 5.0,
        };
        canvas.stroke(
            Path::round_rect(glow_rect, corner + 2.0),
            gtheme::CARD_GLOW_SELECTED,
            Stroke::solid(4.0),
        );
    }

    let body_fill = if !card.enabled {
        gtheme::CARD_BODY_MUTED
    } else if selected {
        gtheme::CARD_BODY_SELECTED
    } else {
        gtheme::CARD_BODY
    };
    let border_col = if selected {
        gtheme::CARD_BORDER_SELECTED
    } else if !card.enabled {
        gtheme::CARD_BORDER_MUTED
    } else {
        gtheme::CARD_BORDER
    };

    // Card body.
    canvas.fill(Path::round_rect(r, corner), body_fill, FillRule::NonZero);

    // Category colored header strip.
    let hdr_h = (gtheme::HEADER_HEIGHT * xf.scale).min(r.h * 0.45);
    let hdr_rect = Rect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: hdr_h,
    };
    let (hdr_fill, accent_col) = category_colors(card.category, card.enabled);
    canvas.fill(
        Path::round_rect(hdr_rect, corner),
        hdr_fill,
        FillRule::NonZero,
    );

    // Crisp left accent stripe inside header.
    let stripe = Rect {
        x: r.x,
        y: r.y + 2.0,
        w: (3.2 * xf.scale).max(2.0),
        h: (hdr_h - 4.0).max(4.0),
    };
    canvas.fill(Path::round_rect(stripe, 1.5), accent_col, FillRule::NonZero);

    // Outer card border stroke.
    canvas.stroke(
        Path::round_rect(r, corner),
        border_col,
        Stroke::solid(if selected { 1.9 } else { 1.0 }),
    );

    // Optional material RGB swatch inside LayerSurface cards.
    let mut text_x_inset = 9.0 * xf.scale;
    if let Some(rgb) = card.swatch {
        let sw = (13.0 * xf.scale).clamp(8.0, 15.0);
        let sw_rect = Rect {
            x: r.x + 8.0 * xf.scale,
            y: r.y + hdr_h + ((r.h - hdr_h - sw) * 0.5).max(3.0),
            w: sw,
            h: sw,
        };
        canvas.fill_stroke(
            Path::round_rect(sw_rect, gtheme::SWATCH_CORNER * xf.scale),
            linear_rgb_swatch(rgb),
            FillRule::NonZero,
            gtheme::CARD_BORDER,
            Stroke::solid(1.0),
        );
        text_x_inset = 8.0 * xf.scale + sw + 6.0 * xf.scale;
    }

    // Header title text.
    let title_col = if card.enabled {
        gtheme::TEXT_TITLE
    } else {
        gtheme::TEXT_MUTED
    };
    let title_size = (10.5 * xf.scale).clamp(8.0, 12.0);
    draw_canvas_text(
        world,
        canvas,
        &card.title,
        [r.x + 9.0 * xf.scale, r.y + (hdr_h - title_size) * 0.42],
        (r.w - 16.0 * xf.scale).max(24.0),
        title_size,
        FONT_WEIGHT_BOLD,
        title_col,
        TextAlign::Start,
    );

    // Subtitle / parameter readout or PBR Output port labels.
    let sub_size = (9.0 * xf.scale).clamp(7.0, 10.5);
    if card.category == NodeCategory::PbrOutput {
        for port in &card.inputs {
            let p = xf.pt(port.pos);
            draw_canvas_text(
                world,
                canvas,
                &port.name,
                [r.x + 11.0 * xf.scale, p[1] - sub_size * 0.6],
                (r.w - 18.0 * xf.scale).max(24.0),
                sub_size,
                FONT_WEIGHT_BOLD,
                gtheme::TEXT_PORT,
                TextAlign::Start,
            );
        }
        draw_canvas_text(
            world,
            canvas,
            &card.subtitle,
            [r.x + 9.0 * xf.scale, r.y + r.h - sub_size - 6.0 * xf.scale],
            (r.w - 16.0 * xf.scale).max(24.0),
            (8.5 * xf.scale).clamp(6.8, 9.5),
            FONT_WEIGHT_REGULAR,
            gtheme::TEXT_SUBTITLE,
            TextAlign::Start,
        );
    } else {
        let sub_col = if card.enabled {
            gtheme::TEXT_SUBTITLE
        } else {
            gtheme::TEXT_MUTED
        };
        let sub_y = r.y + hdr_h + ((r.h - hdr_h - sub_size) * 0.44).max(4.0);
        draw_canvas_text(
            world,
            canvas,
            &card.subtitle,
            [r.x + text_x_inset, sub_y],
            (r.w - text_x_inset - 8.0 * xf.scale).max(24.0),
            sub_size,
            FONT_WEIGHT_REGULAR,
            sub_col,
            TextAlign::Start,
        );
    }

    // Typed port sockets on left (inputs) & right (outputs).
    let dot_r = (gtheme::PORT_DOT_R * xf.scale).clamp(2.8, 5.2);
    for port in card.inputs.iter().chain(card.outputs.iter()) {
        let p = xf.pt(port.pos);
        let col = if card.enabled {
            port_color(port.kind)
        } else {
            gtheme::ACCENT_MUTED
        };
        canvas.fill_stroke(
            Path::ellipse(p, [dot_r, dot_r]),
            gtheme::PORT_CORE,
            FillRule::NonZero,
            col,
            Stroke::solid((1.8 * xf.scale).max(1.2)),
        );
    }
}

fn category_colors(category: NodeCategory, enabled: bool) -> (Color, Color) {
    if !enabled {
        return (gtheme::HDR_MUTED, gtheme::ACCENT_MUTED);
    }
    match category {
        NodeCategory::GeometryInput => (gtheme::HDR_GEOMETRY, gtheme::ACCENT_GEOMETRY),
        NodeCategory::SmartMask => (gtheme::HDR_SMART_MASK, gtheme::ACCENT_SMART_MASK),
        NodeCategory::LayerSurface => (gtheme::HDR_SURFACE, gtheme::ACCENT_SURFACE),
        NodeCategory::LayerBlend => (gtheme::HDR_BLEND, gtheme::ACCENT_BLEND),
        NodeCategory::PbrOutput => (gtheme::HDR_OUTPUT, gtheme::ACCENT_OUTPUT),
    }
}

fn port_color(kind: PortKind) -> Color {
    match kind {
        PortKind::Geometry => gtheme::PORT_GEOMETRY,
        PortKind::Mask => gtheme::PORT_MASK,
        PortKind::Color => gtheme::PORT_COLOR,
        PortKind::Scalar => gtheme::PORT_SCALAR,
    }
}

fn wire_colors(kind: PortKind) -> (Color, Color) {
    match kind {
        PortKind::Geometry => (gtheme::PORT_GEOMETRY, gtheme::WIRE_GLOW_GEOMETRY),
        PortKind::Mask => (gtheme::PORT_MASK, gtheme::WIRE_GLOW_MASK),
        PortKind::Color => (gtheme::PORT_COLOR, gtheme::WIRE_GLOW_COLOR),
        PortKind::Scalar => (gtheme::PORT_SCALAR, gtheme::WIRE_GLOW_SCALAR),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_canvas_text(
    world: &World,
    canvas: &mut Canvas,
    text: &str,
    origin: [f32; 2],
    max_width: f32,
    size: f32,
    weight: u16,
    color: Color,
    align: TextAlign,
) {
    canvas.text(
        world,
        TextSource {
            text: text.to_string(),
            style: TextStyle {
                family: "Inter".into(),
                size,
                weight,
                style: FontStyle::Normal,
                align,
                line_height: Some(1.15),
                ..TextStyle::default()
            },
            spans: Vec::new(),
            max_width,
            origin,
            color,
        },
    );
}

// =============================================================================
// UI BUILDER HELPERS
// =============================================================================

fn spawn_child(world: &mut World, parent: Entity, bundle: impl rndr_core::Bundle) -> Entity {
    let entity = world.spawn(bundle);
    set_parent(world, entity, parent);
    entity
}

fn studio_text_style(size: f32, weight: u16, align: TextAlign) -> TextStyle {
    TextStyle {
        family: "Inter".into(),
        size,
        weight,
        style: FontStyle::Normal,
        align,
        line_height: Some(1.22),
        ..TextStyle::default()
    }
}

fn spawn_text(
    world: &mut World,
    parent: Entity,
    text: &str,
    color: Color,
    size: f32,
    weight: u16,
) -> Entity {
    let entity = world.spawn((
        Layout::row(),
        Label::new(text).with_color(color),
        LabelBox::CONTENT,
        studio_text_style(size, weight, TextAlign::Start),
    ));
    set_parent(world, entity, parent);
    entity
}

fn spawn_wrapped_text(
    world: &mut World,
    parent: Entity,
    text: &str,
    color: Color,
    size: f32,
    weight: u16,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Hug,
            min_width: 0.0,
            ..Layout::column()
        },
        Label::new(text)
            .with_color(color)
            .overflow(TextOverflow::Wrap),
        LabelBox::CONTENT,
        studio_text_style(size, weight, TextAlign::Start),
    ));
    set_parent(world, entity, parent);
    entity
}

fn spawn_section_heading(world: &mut World, parent: Entity, title: &str) -> Entity {
    spawn_text(
        world,
        parent,
        title,
        theme::TEXT_MUTED,
        9.2,
        FONT_WEIGHT_BOLD,
    )
}

fn spawn_card(world: &mut World, parent: Entity, gap: f32) -> Entity {
    spawn_child(
        world,
        parent,
        (
            Layout {
                axis: Axis::Column,
                gap,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::column()
            },
            Padding::all(theme::PAD_CARD),
            theme::BG_SURFACE,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
            Radius(theme::RADIUS_MD),
        ),
    )
}

fn spawn_fill_row(world: &mut World, parent: Entity, gap: f32) -> Entity {
    spawn_child(
        world,
        parent,
        (
            Layout {
                axis: Axis::Row,
                gap,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_pill_label(
    world: &mut World,
    parent: Entity,
    text: &str,
    bg: Color,
    fg: Color,
    border: Color,
    size: f32,
    weight: u16,
    inset_x: f32,
    inset_y: f32,
) -> Entity {
    let entity = world.spawn((
        Layout::row(),
        bg,
        Border {
            color: border,
            width: theme::BORDER_THIN,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text).with_color(fg),
        LabelBox {
            inset_x,
            inset_y,
            min_height: 0.0,
        },
    ));
    world.insert(entity, studio_text_style(size, weight, TextAlign::Center));
    set_parent(world, entity, parent);
    entity
}

fn spawn_button(
    world: &mut World,
    parent: Entity,
    text: &str,
    command: MaterialStudioCommand,
    fill_width: bool,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: if fill_width { Size::Fill } else { Size::Hug },
            height: Size::Px(theme::BUTTON_HEIGHT),
            min_width: 0.0,
            ..Layout::row()
        },
        theme::BG_CONTROL,
        Border {
            color: theme::BORDER_SUBTLE,
            width: theme::BORDER_THIN,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text)
            .with_color(theme::TEXT_PRIMARY)
            .overflow(TextOverflow::Ellipsis),
        LabelBox {
            inset_x: 8.0,
            inset_y: 4.0,
            min_height: 0.0,
        },
    ));
    world.insert(
        entity,
        studio_text_style(9.5, FONT_WEIGHT_BOLD, TextAlign::Center),
    );
    world.insert(entity, StudioButton(command));
    set_parent(world, entity, parent);
    entity
}

fn spawn_compact_button(
    world: &mut World,
    parent: Entity,
    text: &str,
    command: MaterialStudioCommand,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Hug,
            height: Size::Px(theme::SMALL_BUTTON_HEIGHT),
            min_width: 0.0,
            ..Layout::row()
        },
        theme::BG_CONTROL,
        Border {
            color: theme::BORDER_SUBTLE,
            width: theme::BORDER_THIN,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text).with_color(theme::TEXT_SECONDARY),
        LabelBox {
            inset_x: 6.0,
            inset_y: 3.0,
            min_height: 0.0,
        },
    ));
    world.insert(
        entity,
        studio_text_style(9.0, FONT_WEIGHT_BOLD, TextAlign::Center),
    );
    world.insert(entity, StudioButton(command));
    set_parent(world, entity, parent);
    entity
}

fn spawn_action_button(
    world: &mut World,
    parent: Entity,
    text: &str,
    action: SelectedLayerAction,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Px(theme::SMALL_BUTTON_HEIGHT),
            min_width: 0.0,
            ..Layout::row()
        },
        theme::BG_CONTROL,
        Border {
            color: theme::BORDER_SUBTLE,
            width: theme::BORDER_THIN,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text).with_color(theme::TEXT_PRIMARY),
        LabelBox {
            inset_x: 4.0,
            inset_y: 3.0,
            min_height: 0.0,
        },
    ));
    world.insert(
        entity,
        studio_text_style(8.8, FONT_WEIGHT_BOLD, TextAlign::Center),
    );
    world.insert(entity, action);
    set_parent(world, entity, parent);
    entity
}

fn set_label_text(world: &mut World, entity: Entity, text: String) {
    if let Some(label) = world.get_mut::<Label>(entity) {
        if label.text != text {
            label.text = text;
        }
    }
}

fn style_toggle(world: &mut World, entity: Entity, active: bool, active_bg: Color, accent: Color) {
    let (bg, fg, border) = if active {
        (active_bg, accent, accent)
    } else {
        (
            theme::BG_CONTROL,
            theme::TEXT_SECONDARY,
            theme::BORDER_SUBTLE,
        )
    };
    if let Some(col) = world.get_mut::<Color>(entity) {
        *col = bg;
    }
    if let Some(bdr) = world.get_mut::<Border>(entity) {
        bdr.color = border;
    }
    if let Some(label) = world.get_mut::<Label>(entity) {
        label.color = Some(fg);
    }
}
