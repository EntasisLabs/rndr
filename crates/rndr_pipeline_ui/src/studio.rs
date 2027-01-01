//! Interactive and headless RNDR Material Studio & 3D Finish Review
//! workstation UI, live Vulkan [`rndr_motion::Viewport`] integration,
//! shader-editor [`CanvasPainter`]s, command reducer, and [`App`] builder.
//!
//! Supports two live-switchable workstation layouts (`1440×900` default):
//!
//! - [`StudioLayoutMode::NodeStudio`] — 3-column dark-studio PBR workstation
//!   with Substance-style Layer Stack + Patina controls (`280px`), full
//!   5-column vector Material Node Graph (`Fill`), and live GGX 3D Shaderball
//!   + 4-tile channel breakdown (`340px`).
//! - [`StudioLayoutMode::FinishReview3d`] — Blender Shading / Finish Review
//!   workstation with Scene Collection outliner + Finish Layers + Patina
//!   strength + `Base Finish` / `Aged Finish` sidebar (`300px`), live 3D
//!   Vulkan [`rndr_motion::Viewport`] (`72%` height) hot-swapping real
//!   ray-baked `.glb` models, and bottom Shader Editor node strip + 4-tile
//!   channel breakdown + inspection console (`28%` height).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use rndr_core::{
    children_of, despawn, frame_wake, set_parent, Align, App, Axis, Border, Color, Component,
    EffectSlot, Entity, FontStyle, ImageView, Input, Items, Justify, Key, KeyCode, Label, LabelBox,
    Layout, LogicalKey, LogicalSize, NamedKey, Padding, Plugin, PointerButton, Radius, Rect,
    Schedule, Size, SurfaceSlot, TextAlign, TextOverflow, TextStyle, Viewport as CoreViewport,
    WindowConfig, World, FONT_WEIGHT_BOLD, FONT_WEIGHT_REGULAR,
};
use rndr_motion::{BakedPbrMaps, GeometryMasks, Model, SharedScene, Viewport as Viewport3d};
use rndr_paint::{
    Canvas, CanvasPainter, CanvasRegistry, Cap, FillRule, Path, SceneLayer, Stroke, TextSource,
};
use rndr_pipeline::{MaterialStack, SmartMask};
use rndr_render::{load_rgba, GpuEffects};

use crate::preview::{
    blend_mode_label, build_finish_review_scene, build_review_mesh, build_review_model_glb,
    generate_shaderball_masks, render_channel_thumbnail, render_shaderball_preview,
    smart_mask_compact_params, smart_mask_detail, smart_mask_tag, CachedReviewMesh, GraphNodeCard,
    MaterialPreset, NodeCategory, NodeGraphLayout, PortKind, PreviewChannel, ReviewMeshKind,
    DEFAULT_BAKE_SIZE,
};
use crate::style::{graph as gtheme, linear_rgb_swatch, studio as theme};

/// Starting `SurfaceSlot::id` for Material Graph canvases (`"MTGR"` + counter).
const GRAPH_SLOT_BASE: u64 = 0x4D54_4752_0000_0001;

/// Starting `SurfaceSlot::id` for Finish Review bottom shader strips (`"MTSS"` + counter).
const STRIP_SLOT_BASE: u64 = 0x4D54_5353_0000_0001;

/// Starting `EffectSlot::id` for live 3D Vulkan Finish Review viewports (`"MTVP"` + counter).
const VIEWPORT_EFFECT_BASE: u64 = 0x4D54_5650_0000_0001;

/// Starting texture ID base for Material Studio live preview images (`"MTIM"`).
const IMAGE_ID_BASE: u64 = 0x4D54_494D_0000_0001;

static NEXT_GRAPH_SLOT: AtomicU64 = AtomicU64::new(GRAPH_SLOT_BASE);
static NEXT_STRIP_SLOT: AtomicU64 = AtomicU64::new(STRIP_SLOT_BASE);
static NEXT_VIEWPORT_EFFECT: AtomicU64 = AtomicU64::new(VIEWPORT_EFFECT_BASE);
static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(IMAGE_ID_BASE);

/// Default key light azimuth angle in degrees for the 2D shaderball preview.
pub const DEFAULT_LIGHT_YAW_DEG: f32 = 34.0;

/// Default 3D Finish Review viewport camera orbit azimuth in degrees.
pub const DEFAULT_VIEWPORT_YAW_DEG: f32 = 32.0;

/// Default patina strength restored by [`MaterialStudioCommand::SetAgedFinish`].
pub const AGED_FINISH_PATINA: f32 = 0.65;

/// Default shaderball preview raster resolution in pixels.
const DEFAULT_PREVIEW_PX: u32 = 288;

/// Default 4-tile channel thumbnail raster resolution in pixels.
const DEFAULT_THUMB_PX: u32 = 96;

/// Workstation layout mode for [`MaterialStudioState`] and [`MaterialStudioApp`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StudioLayoutMode {
    /// Classic 3-column Material Node Editor + live GGX Shaderball preview.
    #[default]
    NodeStudio,
    /// Blender-inspired 3D Finish Review workstation with Outliner, Finish
    /// Layers, Patina strength, live 3D Vulkan [`rndr_motion::Viewport`], and
    /// bottom Shader Editor node strip.
    FinishReview3d,
}

impl StudioLayoutMode {
    /// CLI slug (`"studio"` or `"finish-review"`).
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::NodeStudio => "studio",
            Self::FinishReview3d => "finish-review",
        }
    }

    /// Parse a CLI or config layout mode slug case-insensitively.
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "studio" | "node" | "node-studio" | "node_studio" => Some(Self::NodeStudio),
            "finish-review" | "finish_review" | "finish" | "3d" | "viewport" => {
                Some(Self::FinishReview3d)
            }
            _ => None,
        }
    }

    /// Full human-readable display label.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NodeStudio => "Node Studio",
            Self::FinishReview3d => "3D Finish Review",
        }
    }

    /// Return the opposite layout mode.
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::NodeStudio => Self::FinishReview3d,
            Self::FinishReview3d => Self::NodeStudio,
        }
    }
}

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
    /// Set global [`MaterialStack::patina_strength`] directly (`0.0..=1.0`).
    SetPatinaStrength(f32),
    /// Set global patina strength to `0.0` (clean factory base coating).
    SetBaseFinish,
    /// Set global patina strength to `0.65` (aged weathered look-dev finish).
    SetAgedFinish,
    /// Toggle between [`StudioLayoutMode::NodeStudio`] and [`StudioLayoutMode::FinishReview3d`].
    ToggleLayoutMode,
    /// Orbit the live 3D Finish Review viewport camera yaw by `delta_deg` degrees.
    OrbitViewport(f32),
}

/// Authoritative world resource holding live Material Studio & Finish Review
/// state, cached shaderball and 3D review geometry masks, baked PBR maps,
/// laid-out node graph, and live 3D [`SharedScene`].
#[derive(Clone, Debug)]
pub struct MaterialStudioState {
    /// Active workstation layout mode (`NodeStudio` vs `FinishReview3d`).
    pub layout_mode: StudioLayoutMode,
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
    /// Live 3D Finish Review viewport camera orbit azimuth in degrees (`-180..=180`).
    pub viewport_yaw_deg: f32,
    /// Set when [`Self::stack`] changed and requires recompilation + PBR rebake.
    pub dirty: bool,
    /// Set when the 2D shaderball or channel thumbnails need rasterization + GPU upload.
    pub preview_dirty: bool,
    /// Set when the 3D Vulkan [`SharedScene`] needs a fresh `.glb` hot-swap.
    pub viewport_dirty: bool,
    /// Set when only the 3D viewport camera orbit angle changed.
    pub camera_dirty: bool,
    /// Cached analytical beveled shaderball geometry masks (used in `NodeStudio`).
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
    /// GPU [`EffectSlot`] ID bound to the live 3D Vulkan [`Viewport3d`].
    pub viewport_effect_id: u64,
    /// Shared 3D look-dev scene rendered live by [`Viewport3d`].
    pub shared_scene: SharedScene,
    /// Texture resolution used for baking geometry masks and PBR maps.
    pub bake_size: u32,
    /// Pixel resolution used for the main shaderball preview texture.
    pub preview_size: u32,
    /// Pixel resolution used for the 4-tile channel breakdown thumbnails.
    pub thumb_size: u32,
    /// Queue of pending [`MaterialStudioCommand`]s drained every `Schedule::Update`.
    pub pending_commands: Vec<MaterialStudioCommand>,
    /// Cached ray-baked 3D `AXLE_07` mech review mesh.
    cached_axle_mesh: Option<Arc<CachedReviewMesh>>,
    /// Cached ray-baked 3D Ossified Brute bust review mesh.
    cached_brute_mesh: Option<Arc<CachedReviewMesh>>,
    /// Monotonic revision incremented whenever layer list rows need rebuild.
    layer_ui_revision: u64,
    /// Last synced layer UI revision.
    synced_layer_ui_revision: u64,
    /// Monotonic revision incremented whenever layout mode switches.
    layout_ui_revision: u64,
    /// Last synced layout mode revision.
    synced_layout_ui_revision: u64,
    /// Whether the 4 channel thumbnails need re-rendering.
    thumbs_dirty: bool,
}

impl MaterialStudioState {
    /// Construct initial studio state for `preset` in
    /// [`StudioLayoutMode::NodeStudio`] mode.
    pub fn new(preset: MaterialPreset) -> Self {
        Self::with_sizes_and_mode(
            preset,
            StudioLayoutMode::NodeStudio,
            DEFAULT_BAKE_SIZE,
            DEFAULT_PREVIEW_PX,
            DEFAULT_THUMB_PX,
        )
    }

    /// Construct initial studio state for `preset` in the specified
    /// [`StudioLayoutMode`].
    pub fn new_with_mode(preset: MaterialPreset, mode: StudioLayoutMode) -> Self {
        Self::with_sizes_and_mode(
            preset,
            mode,
            DEFAULT_BAKE_SIZE,
            DEFAULT_PREVIEW_PX,
            DEFAULT_THUMB_PX,
        )
    }

    /// Construct studio state with explicit bake, preview, and thumbnail pixel
    /// resolutions in [`StudioLayoutMode::NodeStudio`] mode.
    pub fn with_sizes(
        preset: MaterialPreset,
        bake_size: u32,
        preview_size: u32,
        thumb_size: u32,
    ) -> Self {
        Self::with_sizes_and_mode(
            preset,
            StudioLayoutMode::NodeStudio,
            bake_size,
            preview_size,
            thumb_size,
        )
    }

    /// Construct studio state with explicit layout mode and raster sizes.
    pub fn with_sizes_and_mode(
        preset: MaterialPreset,
        layout_mode: StudioLayoutMode,
        bake_size: u32,
        preview_size: u32,
        thumb_size: u32,
    ) -> Self {
        let bake_dim = bake_size.max(16);
        let stack = preset.build_stack();
        let masks = generate_shaderball_masks(bake_dim);
        let graph_layout = NodeGraphLayout::from_stack(&stack)
            .expect("built-in material preset must compile to MaterialGraph");
        let compiled_node_count = graph_layout.compiled_node_count;
        let selected_layer = default_selected_layer(&stack);

        let base_img = NEXT_IMAGE_ID.fetch_add(5, Ordering::Relaxed);
        let viewport_effect_id = NEXT_VIEWPORT_EFFECT.fetch_add(1, Ordering::Relaxed);
        let shared_scene = SharedScene::default();

        let (baked, bake_ms, cached_axle_mesh, cached_brute_mesh) = match layout_mode {
            StudioLayoutMode::NodeStudio => {
                let t0 = Instant::now();
                let baked = stack
                    .bake(bake_dim, bake_dim, &masks)
                    .expect("built-in material preset must bake cleanly");
                let bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
                (baked, bake_ms, None, None)
            }
            StudioLayoutMode::FinishReview3d => {
                let kind = preset.review_mesh_kind();
                let cached = Arc::new(
                    build_review_mesh(kind, bake_dim)
                        .expect("built-in 3D review mesh must build cleanly"),
                );
                let t0 = Instant::now();
                let baked = stack
                    .bake(bake_dim, bake_dim, &cached.geometry_masks)
                    .expect("built-in preset must bake against 3D review mesh");
                let bake_ms = t0.elapsed().as_secs_f64() * 1000.0;

                if let Ok(glb) = build_review_model_glb(&cached, &baked) {
                    if let Ok(model) = Model::read(glb) {
                        if let Ok(scene) = build_finish_review_scene(
                            Arc::new(model),
                            kind,
                            DEFAULT_VIEWPORT_YAW_DEG,
                        ) {
                            if let Ok(mut guard) = shared_scene.lock() {
                                *guard = scene;
                            }
                        }
                    }
                }

                let (axle, brute) = match kind {
                    ReviewMeshKind::AxleMech => (Some(cached), None),
                    ReviewMeshKind::OssifiedBrute => (None, Some(cached)),
                };
                (baked, bake_ms, axle, brute)
            }
        };

        Self {
            layout_mode,
            preset,
            stack,
            selected_layer,
            preview_channel: PreviewChannel::Lit,
            light_yaw_deg: DEFAULT_LIGHT_YAW_DEG,
            viewport_yaw_deg: DEFAULT_VIEWPORT_YAW_DEG,
            dirty: false,
            preview_dirty: true,
            viewport_dirty: false,
            camera_dirty: false,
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
            viewport_effect_id,
            shared_scene,
            bake_size: bake_dim,
            preview_size: preview_size.max(32),
            thumb_size: thumb_size.max(16),
            pending_commands: Vec::new(),
            cached_axle_mesh,
            cached_brute_mesh,
            layer_ui_revision: 1,
            synced_layer_ui_revision: 0,
            layout_ui_revision: 1,
            synced_layout_ui_revision: 0,
            thumbs_dirty: true,
        }
    }

    /// Return the active [`GeometryMasks`] currently backing [`Self::baked`]
    /// (the real 3D review mesh masks in [`StudioLayoutMode::FinishReview3d`],
    /// or the analytical shaderball masks in [`StudioLayoutMode::NodeStudio`]).
    pub fn active_geometry_masks(&self) -> &GeometryMasks {
        if self.layout_mode == StudioLayoutMode::FinishReview3d {
            let cached = match self.preset.review_mesh_kind() {
                ReviewMeshKind::AxleMech => self.cached_axle_mesh.as_deref(),
                ReviewMeshKind::OssifiedBrute => self.cached_brute_mesh.as_deref(),
            };
            if let Some(mesh) = cached {
                return &mesh.geometry_masks;
            }
        }
        &self.masks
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
                    self.selected_layer = default_selected_layer(&self.stack);
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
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
                        self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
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
                        self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
                        self.bump_layer_ui();
                    }
                }
            }
            MaterialStudioCommand::MoveLayerUp(index) => {
                let len = self.stack.layers.len();
                if index + 1 < len && self.stack.move_layer(index, index + 1).is_ok() {
                    self.selected_layer = index + 1;
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::MoveLayerDown(index) => {
                if index > 0
                    && index < self.stack.layers.len()
                    && self.stack.move_layer(index, index - 1).is_ok()
                {
                    self.selected_layer = index - 1;
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::RotateLight(delta_deg) => {
                if delta_deg.is_finite() && delta_deg.abs() > 1e-4 {
                    self.light_yaw_deg = wrap_angle_deg(self.light_yaw_deg + delta_deg);
                    self.preview_dirty = true;
                }
            }
            MaterialStudioCommand::SetPatinaStrength(strength) => {
                let clamped = if strength.is_finite() {
                    strength.clamp(0.0, 1.0)
                } else {
                    self.stack.patina_strength
                };
                if (clamped - self.stack.patina_strength).abs() > 1e-4 {
                    self.stack.set_patina_strength(clamped);
                    self.dirty = true;
                    self.preview_dirty = true;
                    self.thumbs_dirty = true;
                    self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
                    self.bump_layer_ui();
                }
            }
            MaterialStudioCommand::SetBaseFinish => {
                self.apply(MaterialStudioCommand::SetPatinaStrength(0.0));
            }
            MaterialStudioCommand::SetAgedFinish => {
                self.apply(MaterialStudioCommand::SetPatinaStrength(AGED_FINISH_PATINA));
            }
            MaterialStudioCommand::ToggleLayoutMode => {
                self.layout_mode = self.layout_mode.toggle();
                self.dirty = true;
                self.preview_dirty = true;
                self.thumbs_dirty = true;
                self.viewport_dirty = self.layout_mode == StudioLayoutMode::FinishReview3d;
                self.layout_ui_revision = self.layout_ui_revision.wrapping_add(1);
                self.bump_layer_ui();
            }
            MaterialStudioCommand::OrbitViewport(delta_deg) => {
                if delta_deg.is_finite() && delta_deg.abs() > 1e-4 {
                    self.viewport_yaw_deg = wrap_angle_deg(self.viewport_yaw_deg + delta_deg);
                    self.camera_dirty = true;
                }
            }
        }
    }

    /// Recompile [`Self::graph_layout`], rebake [`Self::baked`] whenever
    /// [`Self::dirty`] is set, and hot-swap the 3D [`Self::shared_scene`] when
    /// running in [`StudioLayoutMode::FinishReview3d`].
    ///
    /// Returns `Ok(true)` if a rebake occurred, or `Ok(false)` if already clean.
    pub fn rebake_if_needed(&mut self) -> Result<bool, String> {
        let mut did_rebake = false;

        if self.dirty {
            let layout = NodeGraphLayout::from_stack(&self.stack)?;
            if self.layout_mode == StudioLayoutMode::FinishReview3d {
                let kind = self.preset.review_mesh_kind();
                let mesh = self.ensure_review_mesh(kind)?;
                let t0 = Instant::now();
                let baked =
                    self.stack
                        .bake(self.bake_size, self.bake_size, &mesh.geometry_masks)?;
                self.bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
                self.baked = baked;
                self.viewport_dirty = true;
            } else {
                let t0 = Instant::now();
                let baked = self
                    .stack
                    .bake(self.bake_size, self.bake_size, &self.masks)?;
                self.bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
                self.baked = baked;
            }
            self.compiled_node_count = layout.compiled_node_count;
            self.graph_layout = layout;
            self.dirty = false;
            self.preview_dirty = true;
            self.thumbs_dirty = true;
            did_rebake = true;
        }

        if self.layout_mode == StudioLayoutMode::FinishReview3d && self.viewport_dirty {
            let kind = self.preset.review_mesh_kind();
            let mesh = self.ensure_review_mesh(kind)?;
            let glb = build_review_model_glb(&mesh, &self.baked)?;
            let model = Arc::new(
                Model::read(glb).map_err(|err| format!("Model::read hot-swap failed: {err}"))?,
            );
            let scene = build_finish_review_scene(model, kind, self.viewport_yaw_deg)?;
            if let Ok(mut guard) = self.shared_scene.lock() {
                *guard = scene;
            }
            self.viewport_dirty = false;
            self.camera_dirty = false;
        } else if self.camera_dirty {
            if let Ok(mut guard) = self.shared_scene.lock() {
                guard.camera.yaw = self.viewport_yaw_deg.to_radians();
                guard.camera_cut = true;
            }
            self.camera_dirty = false;
        }

        Ok(did_rebake)
    }

    fn ensure_review_mesh(
        &mut self,
        kind: ReviewMeshKind,
    ) -> Result<Arc<CachedReviewMesh>, String> {
        let slot = match kind {
            ReviewMeshKind::AxleMech => &mut self.cached_axle_mesh,
            ReviewMeshKind::OssifiedBrute => &mut self.cached_brute_mesh,
        };
        if let Some(existing) = slot {
            if existing.bake_size == self.bake_size {
                return Ok(Arc::clone(existing));
            }
        }
        let built = Arc::new(build_review_mesh(kind, self.bake_size)?);
        *slot = Some(Arc::clone(&built));
        Ok(built)
    }

    /// Format the live header telemetry badge string.
    pub fn telemetry_display(&self) -> String {
        let active = self.stack.layers.iter().filter(|l| l.enabled).count();
        let total = self.stack.layers.len();
        let patina_pct = (self.stack.patina_strength.clamp(0.0, 1.0) * 100.0).round() as u32;
        format!(
            "Patina {patina_pct}% · {active}/{total} layers · {} nodes · {:.1} ms",
            self.compiled_node_count, self.bake_ms
        )
    }

    fn bump_layer_ui(&mut self) {
        self.layer_ui_revision = self.layer_ui_revision.wrapping_add(1);
    }
}

fn default_selected_layer(stack: &MaterialStack) -> usize {
    // Highlight "Fine Scuffs" on AXLE_07 (matching reference look-dev view) or
    // the top active layer on other presets.
    stack
        .layers
        .iter()
        .position(|l| l.name.eq_ignore_ascii_case("Fine Scuffs"))
        .unwrap_or_else(|| stack.layers.len().saturating_sub(1))
}

#[inline]
fn wrap_angle_deg(raw: f32) -> f32 {
    let mut next = raw % 360.0;
    if next > 180.0 {
        next -= 360.0;
    } else if next < -180.0 {
        next += 360.0;
    }
    next
}

/// Entity handles for the active studio UI hierarchy spawned by
/// [`spawn_material_studio`] or [`spawn_material_studio_with_mode`].
#[derive(Clone, Debug)]
pub struct MaterialStudioEntities {
    /// Full-viewport root container entity.
    pub root: Entity,
    /// Dynamic workspace body container rebuilt when switching layout modes.
    pub body_container: Entity,
    /// Header title text entity (`MATERIAL STUDIO` vs `FINISH REVIEW`).
    pub header_title: Entity,
    /// Header live telemetry pill entity.
    pub telemetry_label: Entity,
    /// Header preset buttons in [`MaterialPreset::ALL`] order.
    pub preset_buttons: Vec<(MaterialPreset, Entity)>,
    /// Header layout mode switch buttons (`FinishReview3d` and `NodeStudio`).
    pub mode_buttons: Vec<(StudioLayoutMode, Entity)>,
    /// Allocated [`SurfaceSlot::id`] for the full 5-column Material Node Graph.
    pub graph_slot_id: u64,
    /// Allocated [`SurfaceSlot::id`] for the bottom Finish Review Shader Editor strip.
    pub strip_slot_id: u64,
    /// Center node-graph [`SurfaceSlot`] entity (present in `NodeStudio` mode).
    pub graph_slot: Option<Entity>,
    /// Left-panel container holding dynamically synced top-to-bottom layer cards.
    pub layer_list_container: Option<Entity>,
    /// Left-panel scene outliner container (present in `FinishReview3d` mode).
    pub outliner_container: Option<Entity>,
    /// Patina strength percentage label.
    pub patina_pct_label: Option<Entity>,
    /// Patina progress bar fill entity.
    pub patina_bar_fill: Option<Entity>,
    /// Instant `Base Finish` (`0%`) button entity.
    pub btn_base_finish: Option<Entity>,
    /// Instant `Aged Finish` (`65%`) button entity.
    pub btn_aged_finish: Option<Entity>,
    /// Selected Layer Inspector title & blend line.
    pub inspector_title: Option<Entity>,
    /// Selected Layer Inspector PBR scalar parameters readout.
    pub inspector_pbr: Option<Entity>,
    /// Selected Layer Inspector SmartMask breakdown readout.
    pub inspector_mask: Option<Entity>,
    /// Center graph or viewport HUD readout label.
    pub viewport_hud_label: Option<Entity>,
    /// Channel buttons in [`PreviewChannel::ALL`] order (`NodeStudio` mode).
    pub channel_buttons: Vec<(PreviewChannel, Entity)>,
    /// Right-panel active channel badge (`NodeStudio` mode).
    pub preview_channel_badge: Option<Entity>,
    /// Right-panel shaderball light & shading telemetry line (`NodeStudio` mode).
    pub preview_meta_label: Option<Entity>,
    /// Clickable 4-tile channel thumbnail container entities.
    pub thumb_tiles: Vec<(PreviewChannel, Entity)>,
    /// Finish Review bottom-right console telemetry label.
    pub console_label: Option<Entity>,
    /// Finish Review material surface summary line.
    pub surface_summary_label: Option<Entity>,
}

/// Private clickable control marker mapping a laid-out entity hit to a
/// [`MaterialStudioCommand`].
#[derive(Clone, Copy, Debug)]
struct StudioButton(MaterialStudioCommand);

impl Component for StudioButton {}

/// Private dynamic action button whose command depends on `selected_layer` or
/// `patina_strength`.
#[derive(Clone, Copy, Debug)]
enum DynamicAction {
    ToggleLayer,
    MoveLayerUp,
    MoveLayerDown,
    OpacityDown,
    OpacityUp,
    PatinaDown,
    PatinaUp,
    SetMode(StudioLayoutMode),
}

impl Component for DynamicAction {}

/// Marker resource ensuring [`MaterialStudioPlugin`] installs idempotently.
#[derive(Clone, Copy, Debug, Default)]
struct MaterialStudioPluginInstalled;

/// Plugin wiring Material Studio & Finish Review keyboard shortcuts, pointer
/// hit-testing, lazy PBR rebaking, live 3D Vulkan `.glb` hot-swap, GPU
/// [`load_rgba`] uploads, and UI synchronization.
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

/// High-level Material Studio & Finish Review host pairing a configured [`App`]
/// with its spawned [`MaterialStudioEntities`].
pub struct MaterialStudioApp {
    /// Configured [`rndr_core::App`] ready for headless stepping or `rndr_render::run`.
    pub app: App,
    /// Handles to the spawned Material Studio UI entities.
    pub entities: MaterialStudioEntities,
}

impl MaterialStudioApp {
    /// Create an interactive Material Studio pre-loaded with `preset` in
    /// [`StudioLayoutMode::NodeStudio`] mode (`1440×900` default window).
    pub fn new(preset: MaterialPreset) -> Self {
        Self::new_with_mode(preset, StudioLayoutMode::NodeStudio)
    }

    /// Create an interactive Material Studio or 3D Finish Review workstation
    /// pre-loaded with `preset` and `mode` (`1440×900` default window).
    pub fn new_with_mode(preset: MaterialPreset, mode: StudioLayoutMode) -> Self {
        let mut app = App::new();
        let title_prefix = match mode {
            StudioLayoutMode::NodeStudio => "RNDR Material Studio",
            StudioLayoutMode::FinishReview3d => "RNDR Finish Review",
        };
        app.world_mut().insert_resource(WindowConfig {
            title: format!("{title_prefix} — {}", preset.label()),
            size: LogicalSize::new(1440.0, 900.0),
            min_size: Some(LogicalSize::new(1080.0, 680.0)),
            ..WindowConfig::default()
        });
        app.add_plugin(MaterialStudioPlugin);
        let entities = spawn_material_studio_with_mode(app.world_mut(), preset, mode);
        Self { app, entities }
    }

    /// Select an initial [`PreviewChannel`] before the first frame.
    pub fn with_channel(mut self, channel: PreviewChannel) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            state.apply(MaterialStudioCommand::SelectChannel(channel));
        }
        self
    }

    /// Set the initial shaderball key light azimuth in degrees before the first frame.
    pub fn with_light_yaw(mut self, yaw_deg: f32) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            let delta = yaw_deg - state.light_yaw_deg;
            state.apply(MaterialStudioCommand::RotateLight(delta));
        }
        self
    }

    /// Override the initial global patina strength (`0.0..=1.0`) before the first frame.
    pub fn with_patina_strength(mut self, patina: f32) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            state.apply(MaterialStudioCommand::SetPatinaStrength(patina));
        }
        self
    }

    /// Set the initial 3D Finish Review viewport orbit yaw in degrees before the first frame.
    pub fn with_viewport_yaw(mut self, yaw_deg: f32) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<MaterialStudioState>() {
            let delta = yaw_deg - state.viewport_yaw_deg;
            state.apply(MaterialStudioCommand::OrbitViewport(delta));
        }
        self
    }

    /// Consume this builder and return the configured [`App`] for `rndr_render::run`.
    pub fn into_app(self) -> App {
        self.app
    }
}

/// Spawn the Material Studio UI in [`StudioLayoutMode::NodeStudio`] mode into
/// `world`.
pub fn spawn_material_studio(world: &mut World, preset: MaterialPreset) -> MaterialStudioEntities {
    spawn_material_studio_with_mode(world, preset, StudioLayoutMode::NodeStudio)
}

/// Spawn the complete dark-studio Material Studio or 3D Finish Review
/// workstation into `world`, registering the live 3D Vulkan [`Viewport3d`] in
/// [`GpuEffects`] and uploading initial preview textures via [`load_rgba`].
pub fn spawn_material_studio_with_mode(
    world: &mut World,
    preset: MaterialPreset,
    mode: StudioLayoutMode,
) -> MaterialStudioEntities {
    let graph_slot_id = NEXT_GRAPH_SLOT.fetch_add(1, Ordering::Relaxed);
    let strip_slot_id = NEXT_STRIP_SLOT.fetch_add(1, Ordering::Relaxed);
    let mut studio_state = MaterialStudioState::new_with_mode(preset, mode);

    // Register live 3D Vulkan Viewport in GpuEffects so FinishReview3d renders natively.
    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        effects.insert(
            studio_state.viewport_effect_id,
            Viewport3d::new(Arc::clone(&studio_state.shared_scene)),
        );
    }

    // Upload initial preview & 4-tile channel textures so frame 0 is immediately populated.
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
    // 1. TOP HEADER BAR (Shared across both NodeStudio & FinishReview3d)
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

    // Left: Brand pill + dynamic mode title.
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
    let header_title = spawn_text(
        world,
        header_left,
        mode_header_title(mode),
        theme::TEXT_PRIMARY,
        12.0,
        FONT_WEIGHT_BOLD,
    );

    // Center-Left: All 5 curated Preset pills.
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

    // Center-Right: Mode switcher pills (3D VIEWPORT | NODE STUDIO).
    let mode_group = spawn_child(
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
    let btn_mode_3d = spawn_dynamic_button(
        world,
        mode_group,
        "3D VIEWPORT",
        DynamicAction::SetMode(StudioLayoutMode::FinishReview3d),
        false,
    );
    let btn_mode_node = spawn_dynamic_button(
        world,
        mode_group,
        "NODE STUDIO",
        DynamicAction::SetMode(StudioLayoutMode::NodeStudio),
        false,
    );
    let mode_buttons = vec![
        (StudioLayoutMode::FinishReview3d, btn_mode_3d),
        (StudioLayoutMode::NodeStudio, btn_mode_node),
    ];

    // Right: Live patina, layer, graph node, and bake telemetry pill.
    let telemetry_label = spawn_pill_label(
        world,
        header,
        &studio_state.telemetry_display(),
        theme::BG_STAGE_MATTE,
        theme::EMERALD,
        theme::BORDER_STRONG,
        9.8,
        FONT_WEIGHT_BOLD,
        10.0,
        4.0,
    );

    // =========================================================================
    // 2. DYNAMIC WORKSPACE BODY CONTAINER
    // =========================================================================
    let body_container = spawn_child(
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

    let entities = MaterialStudioEntities {
        root,
        body_container,
        header_title,
        telemetry_label,
        preset_buttons,
        mode_buttons,
        graph_slot_id,
        strip_slot_id,
        graph_slot: None,
        layer_list_container: None,
        outliner_container: None,
        patina_pct_label: None,
        patina_bar_fill: None,
        btn_base_finish: None,
        btn_aged_finish: None,
        inspector_title: None,
        inspector_pbr: None,
        inspector_mask: None,
        viewport_hud_label: None,
        channel_buttons: Vec::new(),
        preview_channel_badge: None,
        preview_meta_label: None,
        thumb_tiles: Vec::new(),
        console_label: None,
        surface_summary_label: None,
    };

    world.insert_resource(studio_state);
    world.insert_resource(entities);

    // Build initial workspace body and populate layer/outliner/patina widgets.
    material_studio_sync_ui_system(world);

    world
        .resource::<MaterialStudioEntities>()
        .cloned()
        .expect("material studio entities")
}

fn mode_header_title(mode: StudioLayoutMode) -> &'static str {
    match mode {
        StudioLayoutMode::NodeStudio => "MATERIAL STUDIO",
        StudioLayoutMode::FinishReview3d => "FINISH REVIEW",
    }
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

    let (layer_count, selected_layer, current_channel, layout_mode, patina_strength, graph_layout) = {
        let Some(state) = world.resource::<MaterialStudioState>() else {
            return;
        };
        (
            state.stack.layers.len(),
            state.selected_layer,
            state.preview_channel,
            state.layout_mode,
            state.stack.patina_strength,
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
                layout_mode,
                patina_strength,
            ) {
                commands.push(cmd);
            }
        }
    } else if let Some(legacy) = input.key {
        if let Some(cmd) = map_legacy_key(
            legacy,
            selected_layer,
            layer_count,
            current_channel,
            layout_mode,
        ) {
            commands.push(cmd);
        }
    }

    // 2. Pointer clicks on static buttons, dynamic actions, and graph nodes.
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
            for entity in world.entities_with::<DynamicAction>() {
                if world
                    .get::<Rect>(entity)
                    .is_some_and(|r| r.contains(px, py))
                {
                    if let Some(action) = world.get::<DynamicAction>(entity).copied() {
                        matched_cmd = match action {
                            DynamicAction::ToggleLayer => {
                                Some(MaterialStudioCommand::ToggleLayer(selected_layer))
                            }
                            DynamicAction::MoveLayerUp => {
                                Some(MaterialStudioCommand::MoveLayerUp(selected_layer))
                            }
                            DynamicAction::MoveLayerDown => {
                                Some(MaterialStudioCommand::MoveLayerDown(selected_layer))
                            }
                            DynamicAction::OpacityDown => {
                                Some(MaterialStudioCommand::AdjustOpacity(selected_layer, -0.10))
                            }
                            DynamicAction::OpacityUp => {
                                Some(MaterialStudioCommand::AdjustOpacity(selected_layer, 0.10))
                            }
                            DynamicAction::PatinaDown => {
                                Some(MaterialStudioCommand::SetPatinaStrength(
                                    (patina_strength - 0.15).clamp(0.0, 1.0),
                                ))
                            }
                            DynamicAction::PatinaUp => {
                                Some(MaterialStudioCommand::SetPatinaStrength(
                                    (patina_strength + 0.15).clamp(0.0, 1.0),
                                ))
                            }
                            DynamicAction::SetMode(target) => (target != layout_mode)
                                .then_some(MaterialStudioCommand::ToggleLayoutMode),
                        };
                    }
                }
            }
        }

        if matched_cmd.is_none() {
            if let Some(graph_entity) = entities.graph_slot {
                if let Some(graph_rect) = world.get::<Rect>(graph_entity).copied() {
                    if let Some(layer_idx) =
                        hit_test_graph_node(graph_rect, &graph_layout, [px, py])
                    {
                        matched_cmd = Some(MaterialStudioCommand::SelectLayer(layer_idx));
                    }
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
    layout_mode: StudioLayoutMode,
    patina_strength: f32,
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
        return Some(match layout_mode {
            StudioLayoutMode::NodeStudio => MaterialStudioCommand::RotateLight(-15.0),
            StudioLayoutMode::FinishReview3d => MaterialStudioCommand::OrbitViewport(-15.0),
        });
    }
    if matches!(logical, LogicalKey::Named(NamedKey::ArrowRight))
        || code == Some(KeyCode::ArrowRight)
    {
        return Some(match layout_mode {
            StudioLayoutMode::NodeStudio => MaterialStudioCommand::RotateLight(15.0),
            StudioLayoutMode::FinishReview3d => MaterialStudioCommand::OrbitViewport(15.0),
        });
    }

    let ch = match logical {
        LogicalKey::Character(c) => Some(c.to_ascii_lowercase()),
        _ => match code {
            Some(KeyCode::Letter(c)) => Some(c.to_ascii_lowercase()),
            Some(KeyCode::Digit(d)) => char::from_digit(u32::from(d), 10),
            _ => None,
        },
    }?;

    match ch {
        '1' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::CobaltAxleMech,
        )),
        '2' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::OssifiedBruteFlesh,
        )),
        '3' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::WornRobotArmor,
        )),
        '4' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::OrganicCreatureHide,
        )),
        '5' => Some(MaterialStudioCommand::SelectPreset(
            MaterialPreset::TacticalWovenCloth,
        )),
        'm' => Some(MaterialStudioCommand::ToggleLayoutMode),
        'b' => Some(MaterialStudioCommand::SetBaseFinish),
        'a' => Some(MaterialStudioCommand::SetAgedFinish),
        '-' => Some(MaterialStudioCommand::SetPatinaStrength(
            (patina_strength - 0.15).clamp(0.0, 1.0),
        )),
        '=' | '+' => Some(MaterialStudioCommand::SetPatinaStrength(
            (patina_strength + 0.15).clamp(0.0, 1.0),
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
    layout_mode: StudioLayoutMode,
) -> Option<MaterialStudioCommand> {
    match key {
        Key::Tab => Some(MaterialStudioCommand::SelectChannel(current_channel.next())),
        Key::Up if selected_layer + 1 < layer_count => {
            Some(MaterialStudioCommand::SelectLayer(selected_layer + 1))
        }
        Key::Down if selected_layer > 0 => {
            Some(MaterialStudioCommand::SelectLayer(selected_layer - 1))
        }
        Key::Left => Some(match layout_mode {
            StudioLayoutMode::NodeStudio => MaterialStudioCommand::RotateLight(-15.0),
            StudioLayoutMode::FinishReview3d => MaterialStudioCommand::OrbitViewport(-15.0),
        }),
        Key::Right => Some(match layout_mode {
            StudioLayoutMode::NodeStudio => MaterialStudioCommand::RotateLight(15.0),
            StudioLayoutMode::FinishReview3d => MaterialStudioCommand::OrbitViewport(15.0),
        }),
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
        let state_opt = world.resource::<MaterialStudioState>().cloned();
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
    // Only rasterize the 2D shaderball when in NodeStudio mode.
    if state.layout_mode == StudioLayoutMode::NodeStudio {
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
    }

    if state.thumbs_dirty {
        let active_masks = state.active_geometry_masks().clone();
        let thumbs = [
            (PreviewChannel::Albedo, state.thumb_albedo_img_id),
            (PreviewChannel::Curvature, state.thumb_curvature_img_id),
            (PreviewChannel::AmbientOcclusion, state.thumb_ao_img_id),
            (PreviewChannel::Roughness, state.thumb_roughness_img_id),
        ];
        for (ch, img_id) in thumbs {
            let frame = render_channel_thumbnail(&state.baked, &active_masks, ch, state.thumb_size);
            let _ = load_rgba(world, img_id, frame.width, frame.height, frame.rgba);
        }
        state.thumbs_dirty = false;
    }

    state.preview_dirty = false;
}

fn material_studio_sync_ui_system(world: &mut World) {
    let Some(snapshot) = world.resource::<MaterialStudioState>().cloned() else {
        return;
    };
    let Some(mut entities) = world.resource::<MaterialStudioEntities>().cloned() else {
        return;
    };

    // 1. Rebuild entire workspace body if layout mode changed.
    if snapshot.layout_ui_revision != snapshot.synced_layout_ui_revision {
        rebuild_workspace_body(world, &mut entities, &snapshot);
        world.insert_resource(entities.clone());
        if let Some(state) = world.resource_mut::<MaterialStudioState>() {
            state.synced_layout_ui_revision = snapshot.layout_ui_revision;
            // Force layer/outliner population right after workspace rebuild.
            state.synced_layer_ui_revision = state.layer_ui_revision.wrapping_sub(1);
        }
    }

    let snapshot = world
        .resource::<MaterialStudioState>()
        .cloned()
        .unwrap_or(snapshot);

    // 2. Refresh shared Top Header Bar.
    set_label_text(
        world,
        entities.header_title,
        mode_header_title(snapshot.layout_mode).to_string(),
    );
    set_label_text(
        world,
        entities.telemetry_label,
        snapshot.telemetry_display(),
    );
    for &(preset, btn) in &entities.preset_buttons {
        let active = preset == snapshot.preset;
        style_toggle(world, btn, active, theme::CORAL_BG, theme::CORAL);
    }
    for &(mode, btn) in &entities.mode_buttons {
        let active = mode == snapshot.layout_mode;
        style_toggle(world, btn, active, theme::BLUE_BG, theme::BLUE);
    }

    // 3. Refresh Patina strength bar & Base/Aged finish toggles.
    let patina_pct = (snapshot.stack.patina_strength.clamp(0.0, 1.0) * 100.0).round() as u32;
    if let Some(lbl) = entities.patina_pct_label {
        set_label_text(world, lbl, format!("{patina_pct}%"));
    }
    if let Some(fill) = entities.patina_bar_fill {
        let track_w = match snapshot.layout_mode {
            StudioLayoutMode::FinishReview3d => 260.0,
            StudioLayoutMode::NodeStudio => 244.0,
        };
        let fill_px = (snapshot.stack.patina_strength.clamp(0.0, 1.0) * track_w)
            .round()
            .max(3.0);
        if let Some(layout) = world.get_mut::<Layout>(fill) {
            layout.width = Size::Px(fill_px);
        }
    }
    if let Some(btn_base) = entities.btn_base_finish {
        let is_base = snapshot.stack.patina_strength <= 0.01;
        style_toggle(world, btn_base, is_base, theme::BLUE_BG, theme::BLUE);
    }
    if let Some(btn_aged) = entities.btn_aged_finish {
        let is_aged = snapshot.stack.patina_strength > 0.01;
        style_toggle(world, btn_aged, is_aged, theme::BLUE_BG, theme::BLUE);
    }

    // 4. Refresh Mode-specific HUD & channel indicators.
    match snapshot.layout_mode {
        StudioLayoutMode::NodeStudio => {
            for &(channel, btn) in &entities.channel_buttons {
                let active = channel == snapshot.preview_channel;
                style_toggle(world, btn, active, theme::CYAN_BG, theme::CYAN);
            }
            if let Some(badge) = entities.preview_channel_badge {
                set_label_text(
                    world,
                    badge,
                    snapshot.preview_channel.short_label().to_string(),
                );
            }
            if let Some(meta) = entities.preview_meta_label {
                set_label_text(
                    world,
                    meta,
                    format!(
                        "{} · Key {:+.0}° · {}×{} PBR",
                        snapshot.preview_channel.label(),
                        snapshot.light_yaw_deg,
                        snapshot.bake_size,
                        snapshot.bake_size
                    ),
                );
            }
            if let Some(hud) = entities.viewport_hud_label {
                set_label_text(
                    world,
                    hud,
                    format!(
                        "{} · {} UI nodes · {} compiled MatNodes",
                        snapshot.preset.label(),
                        snapshot.graph_layout.nodes.len(),
                        snapshot.compiled_node_count
                    ),
                );
            }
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
        }
        StudioLayoutMode::FinishReview3d => {
            let kind = snapshot.preset.review_mesh_kind();
            if let Some(hud) = entities.viewport_hud_label {
                let mode_tag = if snapshot.stack.patina_strength <= 0.01 {
                    "Base Finish"
                } else {
                    "Aged Finish"
                };
                set_label_text(
                    world,
                    hud,
                    format!(
                        "User Perspective  ·  {}  ·  {mode_tag} ({patina_pct}%)  ·  Orbit {:+.0}°",
                        kind.hud_part_label(),
                        snapshot.viewport_yaw_deg
                    ),
                );
            }
            if let Some(surf_lbl) = entities.surface_summary_label {
                if let Some(base) = snapshot.stack.layers.first() {
                    set_label_text(
                        world,
                        surf_lbl,
                        format!(
                            "Principled PBR  ·  Metal {:.2}  ·  Rough {:.2}",
                            base.surface.metallic, base.surface.roughness
                        ),
                    );
                }
            }
            if let Some(console) = entities.console_label {
                let layer_line = snapshot
                    .stack
                    .layers
                    .get(snapshot.selected_layer)
                    .map(|l| {
                        let eff = (snapshot
                            .stack
                            .effective_layer_opacity(snapshot.selected_layer, l)
                            * 100.0)
                            .round() as u32;
                        format!(
                            "Surface {} / {} ({} {eff}%)\nMask    {}",
                            snapshot.preset.short_label(),
                            l.name,
                            blend_mode_label(l.blend_mode),
                            smart_mask_compact_params(&l.mask)
                        )
                    })
                    .unwrap_or_default();
                set_label_text(
                    world,
                    console,
                    format!(
                        ">>> Inspect(\"{}\")\n{layer_line}\n[{:.1} ms] Patina {patina_pct}% · {} MatNodes",
                        kind.hud_part_label(),
                        snapshot.bake_ms,
                        snapshot.compiled_node_count
                    ),
                );
            }
        }
    }

    // 5. Rebuild Layer Stack & Scene Outliner rows whenever revision advances.
    if snapshot.layer_ui_revision != snapshot.synced_layer_ui_revision {
        if let Some(container) = entities.layer_list_container {
            match snapshot.layout_mode {
                StudioLayoutMode::NodeStudio => {
                    rebuild_node_studio_layer_rows(world, container, &snapshot);
                }
                StudioLayoutMode::FinishReview3d => {
                    rebuild_finish_review_layer_rows(world, container, &snapshot);
                }
            }
        }
        if let Some(outliner) = entities.outliner_container {
            rebuild_outliner_rows(world, outliner, snapshot.preset.review_mesh_kind());
        }
        if let Some(state) = world.resource_mut::<MaterialStudioState>() {
            state.synced_layer_ui_revision = snapshot.layer_ui_revision;
        }
    }

    // 6. Update Selected Layer Inspector (when present).
    if let (Some(title_e), Some(pbr_e), Some(mask_e)) = (
        entities.inspector_title,
        entities.inspector_pbr,
        entities.inspector_mask,
    ) {
        if let Some(layer) = snapshot.stack.layers.get(snapshot.selected_layer) {
            let eff_pct = (snapshot
                .stack
                .effective_layer_opacity(snapshot.selected_layer, layer)
                * 100.0)
                .round() as u32;
            let status = if layer.enabled { "ACTIVE" } else { "MUTED" };
            set_label_text(
                world,
                title_e,
                format!(
                    "L{} · {}  [{status} · {} {eff_pct}%]",
                    snapshot.selected_layer + 1,
                    layer.name,
                    blend_mode_label(layer.blend_mode),
                ),
            );
            set_label_text(
                world,
                pbr_e,
                format!(
                    "Rough {:.2} · Metal {:.2} · Height {:+.2} · Var {:.2}",
                    layer.surface.roughness,
                    layer.surface.metallic,
                    layer.surface.height_offset,
                    layer.surface.color_variation,
                ),
            );
            set_label_text(world, mask_e, smart_mask_detail(&layer.mask));
        }
    }
}

// =============================================================================
// WORKSPACE BODY BUILDERS (NodeStudio vs FinishReview3d)
// =============================================================================

fn rebuild_workspace_body(
    world: &mut World,
    entities: &mut MaterialStudioEntities,
    snapshot: &MaterialStudioState,
) {
    for child in children_of(world, entities.body_container) {
        despawn(world, child);
    }

    // Reset mode-specific entity handles.
    entities.graph_slot = None;
    entities.layer_list_container = None;
    entities.outliner_container = None;
    entities.patina_pct_label = None;
    entities.patina_bar_fill = None;
    entities.btn_base_finish = None;
    entities.btn_aged_finish = None;
    entities.inspector_title = None;
    entities.inspector_pbr = None;
    entities.inspector_mask = None;
    entities.viewport_hud_label = None;
    entities.channel_buttons.clear();
    entities.preview_channel_badge = None;
    entities.preview_meta_label = None;
    entities.thumb_tiles.clear();
    entities.console_label = None;
    entities.surface_summary_label = None;

    match snapshot.layout_mode {
        StudioLayoutMode::NodeStudio => build_node_studio_body(world, entities, snapshot),
        StudioLayoutMode::FinishReview3d => build_finish_review_body(world, entities, snapshot),
    }
}

fn build_finish_review_body(
    world: &mut World,
    entities: &mut MaterialStudioEntities,
    snapshot: &MaterialStudioState,
) {
    let body = entities.body_container;

    // -------------------------------------------------------------------------
    // LEFT SIDEBAR (300px): SCENE COLLECTION + FINISH LAYERS + PATINA CONTROLS
    // -------------------------------------------------------------------------
    let left_sidebar = spawn_child(
        world,
        body,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_SM,
                width: Size::Px(theme::LEFT_OUTLINER_WIDTH),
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

    // Top Section: Scene Collection Outliner.
    let outliner_hdr = spawn_child(
        world,
        left_sidebar,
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
    spawn_section_heading(world, outliner_hdr, "SCENE COLLECTION");
    spawn_text(
        world,
        outliner_hdr,
        "OUTLINER",
        theme::BLUE,
        8.8,
        FONT_WEIGHT_BOLD,
    );

    let outliner_container = spawn_card(world, left_sidebar, theme::GAP_XXS);
    entities.outliner_container = Some(outliner_container);

    // Bottom Section: Material Properties / Finish Layers.
    let finish_hdr = spawn_child(
        world,
        left_sidebar,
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
    spawn_section_heading(world, finish_hdr, "FINISH LAYERS");
    spawn_text(
        world,
        finish_hdr,
        "SHADING",
        theme::CYAN,
        8.8,
        FONT_WEIGHT_BOLD,
    );

    let surface_card = spawn_card(world, left_sidebar, theme::GAP_XXS);
    let surface_summary = spawn_text(
        world,
        surface_card,
        "Principled PBR · Metal 0.62 · Rough 0.30",
        theme::TEXT_SECONDARY,
        9.4,
        FONT_WEIGHT_BOLD,
    );
    entities.surface_summary_label = Some(surface_summary);

    // Quick layer stack actions.
    let action_row = spawn_fill_row(world, left_sidebar, theme::GAP_XS);
    spawn_dynamic_button(
        world,
        action_row,
        "ON/OFF",
        DynamicAction::ToggleLayer,
        true,
    );
    spawn_dynamic_button(world, action_row, "▲ UP", DynamicAction::MoveLayerUp, true);
    spawn_dynamic_button(
        world,
        action_row,
        "▼ DN",
        DynamicAction::MoveLayerDown,
        true,
    );
    spawn_dynamic_button(world, action_row, "-10%", DynamicAction::OpacityDown, true);
    spawn_dynamic_button(world, action_row, "+10%", DynamicAction::OpacityUp, true);

    // Compact Finish Layers list (fits all 7 AXLE_07 layers cleanly).
    let layer_list_container = spawn_child(
        world,
        left_sidebar,
        (Layout {
            axis: Axis::Column,
            gap: theme::GAP_XS,
            width: Size::Fill,
            height: Size::Fill,
            min_height: 0.0,
            ..Layout::column()
        },),
    );
    entities.layer_list_container = Some(layer_list_container);

    // Patina strength + Base Finish / Aged Finish panel (matching photo-2.png!).
    spawn_patina_controls(world, left_sidebar, entities, 260.0);

    spawn_wrapped_text(
        world,
        left_sidebar,
        "Keys: 1-5 Preset · M Mode · B Base · A Aged · -/+ Patina · ←→ Orbit",
        theme::TEXT_MUTED,
        8.8,
        FONT_WEIGHT_REGULAR,
    );

    // -------------------------------------------------------------------------
    // RIGHT MAIN AREA (Fill): TOP 72% LIVE 3D VULKAN VIEWPORT + BOTTOM 28% STRIP
    // -------------------------------------------------------------------------
    let main_col = spawn_child(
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

    // Top 72%: Live 3D Vulkan Viewport frame + HUD bar.
    let viewport_frame = spawn_child(
        world,
        main_col,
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

    let hud_bar = spawn_child(
        world,
        viewport_frame,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_SM,
                width: Size::Fill,
                height: Size::Px(theme::VIEWPORT_HUD_HEIGHT),
                ..Layout::row()
            },
            Padding::symmetric(theme::PAD_NONE, theme::PAD_CARD),
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
            theme::BG_HUD_BAR,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
        ),
    );
    let viewport_hud_label = spawn_text(
        world,
        hud_bar,
        "User Perspective · AXLE_07 | Sensor Head · Aged Finish (65%)",
        theme::TEXT_PRIMARY,
        10.0,
        FONT_WEIGHT_BOLD,
    );
    entities.viewport_hud_label = Some(viewport_hud_label);

    let hud_controls = spawn_child(
        world,
        hud_bar,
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
        hud_controls,
        "◀ ORBIT",
        MaterialStudioCommand::OrbitViewport(-20.0),
    );
    spawn_compact_button(
        world,
        hud_controls,
        "ORBIT ▶",
        MaterialStudioCommand::OrbitViewport(20.0),
    );

    // Real live 3D Vulkan EffectSlot wired to Viewport3d in GpuEffects.
    spawn_child(
        world,
        viewport_frame,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            EffectSlot::new(snapshot.viewport_effect_id).animated(),
        ),
    );

    // Bottom 28%: Shader Editor Node Strip (Left) + 4 Mini Channel Tiles & Console (Right).
    let bottom_row = spawn_child(
        world,
        main_col,
        (Layout {
            axis: Axis::Row,
            gap: theme::GAP_SM,
            width: Size::Fill,
            height: Size::Px(theme::FINISH_BOTTOM_HEIGHT),
            min_width: 0.0,
            ..Layout::row()
        },),
    );

    // Bottom Left: Shader Editor live Bezier strip.
    let strip_frame = spawn_child(
        world,
        bottom_row,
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
            Radius(theme::RADIUS_MD),
        ),
    );
    let strip_hdr = spawn_child(
        world,
        strip_frame,
        (
            Layout {
                axis: Axis::Row,
                width: Size::Fill,
                height: Size::Px(22.0),
                ..Layout::row()
            },
            Padding::symmetric(theme::PAD_NONE, theme::PAD_CARD),
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
            theme::BG_HUD_BAR,
        ),
    );
    spawn_section_heading(
        world,
        strip_hdr,
        "SHADER EDITOR · ACTIVE FINISH LAYER CHAIN",
    );
    spawn_text(
        world,
        strip_hdr,
        "Geometry → Mask → Surface → Mix → Principled PBR",
        theme::TEXT_MUTED,
        9.0,
        FONT_WEIGHT_REGULAR,
    );

    let strip_slot = spawn_child(
        world,
        strip_frame,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            SurfaceSlot {
                id: entities.strip_slot_id,
            },
        ),
    );

    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(
            entities.strip_slot_id,
            ShaderStripPainter {
                entity: strip_slot,
                slot: entities.strip_slot_id,
            },
        );
    }

    // Bottom Right: 4 Mini Baked Channel Thumbnails + Finish Inspection Console.
    let right_dock = spawn_child(
        world,
        bottom_row,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_SM,
                width: Size::Px(theme::FINISH_THUMBS_WIDTH),
                height: Size::Fill,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_CARD),
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
            Radius(theme::RADIUS_MD),
        ),
    );
    spawn_section_heading(world, right_dock, "BAKED MESH PBR & GEOMETRY MAPS");

    let mini_row = spawn_child(
        world,
        right_dock,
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
    let thumb_specs = [
        (
            PreviewChannel::Albedo,
            "ALBEDO",
            snapshot.thumb_albedo_img_id,
        ),
        (
            PreviewChannel::Curvature,
            "CURV",
            snapshot.thumb_curvature_img_id,
        ),
        (
            PreviewChannel::AmbientOcclusion,
            "AO",
            snapshot.thumb_ao_img_id,
        ),
        (
            PreviewChannel::Roughness,
            "ROUGH",
            snapshot.thumb_roughness_img_id,
        ),
    ];
    for (ch, caption, img_id) in thumb_specs {
        let tile = spawn_child(
            world,
            mini_row,
            (
                Layout {
                    axis: Axis::Column,
                    gap: theme::GAP_XXS,
                    width: Size::Hug,
                    height: Size::Hug,
                    ..Layout::column()
                },
                Padding::all(theme::PAD_BEZEL),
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
        spawn_child(
            world,
            tile,
            (
                Layout {
                    width: Size::Px(theme::MINI_THUMB_SIZE),
                    height: Size::Px(theme::MINI_THUMB_SIZE),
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
            8.2,
            FONT_WEIGHT_BOLD,
        );
        entities.thumb_tiles.push((ch, tile));
    }

    // Finish Inspection Console readout card (matching bottom-right of photo-2.png).
    spawn_section_heading(world, right_dock, "FINISH INSPECTION CONSOLE");
    let console_card = spawn_child(
        world,
        right_dock,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(theme::PAD_SM),
            theme::BG_STAGE_MATTE,
            Border {
                color: theme::BORDER_SUBTLE,
                width: theme::BORDER_THIN,
            },
            Radius(theme::RADIUS_SM),
        ),
    );
    let console_label = spawn_wrapped_text(
        world,
        console_card,
        ">>> Inspect(\"AXLE_07.SensorHead\")",
        theme::EMERALD,
        9.0,
        FONT_WEIGHT_REGULAR,
    );
    entities.console_label = Some(console_label);
}

fn build_node_studio_body(
    world: &mut World,
    entities: &mut MaterialStudioEntities,
    snapshot: &MaterialStudioState,
) {
    let body = entities.body_container;

    // -------------------------------------------------------------------------
    // LEFT PANEL (280px): LAYER STACK + PATINA CONTROLS + LAYER INSPECTOR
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
    spawn_dynamic_button(
        world,
        action_row,
        "ON/OFF",
        DynamicAction::ToggleLayer,
        true,
    );
    spawn_dynamic_button(world, action_row, "▲ UP", DynamicAction::MoveLayerUp, true);
    spawn_dynamic_button(
        world,
        action_row,
        "▼ DN",
        DynamicAction::MoveLayerDown,
        true,
    );
    spawn_dynamic_button(world, action_row, "-10%", DynamicAction::OpacityDown, true);
    spawn_dynamic_button(world, action_row, "+10%", DynamicAction::OpacityUp, true);

    let layer_list_container = spawn_child(
        world,
        left_panel,
        (Layout {
            axis: Axis::Column,
            gap: theme::GAP_XS,
            width: Size::Fill,
            height: Size::Fill,
            min_height: 0.0,
            ..Layout::column()
        },),
    );
    entities.layer_list_container = Some(layer_list_container);

    // Patina strength + Base/Aged finish controls inside NodeStudio too!
    spawn_patina_controls(world, left_panel, entities, 244.0);

    spawn_section_heading(world, left_panel, "SELECTED LAYER INSPECTOR");
    let inspector_card = spawn_card(world, left_panel, theme::GAP_XS);
    let inspector_title = spawn_wrapped_text(
        world,
        inspector_card,
        "Layer",
        theme::TEXT_PRIMARY,
        10.5,
        FONT_WEIGHT_BOLD,
    );
    let inspector_pbr = spawn_wrapped_text(
        world,
        inspector_card,
        "Roughness 0.50 · Metallic 0.00 · Height +0.00",
        theme::CYAN,
        9.5,
        FONT_WEIGHT_BOLD,
    );
    let inspector_mask = spawn_wrapped_text(
        world,
        inspector_card,
        "Mask: Full",
        theme::TEXT_SECONDARY,
        9.0,
        FONT_WEIGHT_REGULAR,
    );
    entities.inspector_title = Some(inspector_title);
    entities.inspector_pbr = Some(inspector_pbr);
    entities.inspector_mask = Some(inspector_mask);

    // -------------------------------------------------------------------------
    // CENTER CANVAS (Fill): 5-COLUMN MATERIAL NODE GRAPH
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
        "Click any layer node to inspect",
        theme::TEXT_SECONDARY,
        10.0,
        FONT_WEIGHT_REGULAR,
    );
    entities.viewport_hud_label = Some(graph_header_meta);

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
            SurfaceSlot {
                id: entities.graph_slot_id,
            },
        ),
    );
    entities.graph_slot = Some(graph_slot);

    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(
            entities.graph_slot_id,
            MaterialGraphPainter {
                entity: graph_slot,
                slot: entities.graph_slot_id,
            },
        );
    }

    // -------------------------------------------------------------------------
    // RIGHT PANEL (340px): LIVE SHADERBALL + CHANNEL PILLS + 4-TILE STRIP
    // -------------------------------------------------------------------------
    let right_panel = spawn_child(
        world,
        body,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_SM,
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
        snapshot.preview_channel.short_label(),
        theme::CYAN_BG,
        theme::CYAN,
        theme::CYAN,
        9.5,
        FONT_WEIGHT_BOLD,
        8.0,
        3.0,
    );
    entities.preview_channel_badge = Some(preview_channel_badge);

    // 2x4 Channel selector strip right above the shaderball.
    for row_slice in PreviewChannel::ALL.chunks(4) {
        let ch_row = spawn_fill_row(world, right_panel, theme::GAP_XS);
        for &ch in row_slice {
            let btn = spawn_button(
                world,
                ch_row,
                ch.short_label(),
                MaterialStudioCommand::SelectChannel(ch),
                true,
            );
            entities.channel_buttons.push((ch, btn));
        }
    }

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
    spawn_child(
        world,
        shaderball_bezel,
        (
            Layout {
                width: Size::Px(theme::SHADERBALL_VIEW_SIZE),
                height: Size::Px(theme::SHADERBALL_VIEW_SIZE),
                ..Layout::row()
            },
            ImageView::new(snapshot.shaderball_img_id).with_radius(theme::RADIUS_MD),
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
    entities.preview_meta_label = Some(preview_meta_label);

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
            snapshot.thumb_albedo_img_id,
        ),
        (
            PreviewChannel::Curvature,
            "CURVATURE",
            snapshot.thumb_curvature_img_id,
        ),
        (
            PreviewChannel::AmbientOcclusion,
            "AO",
            snapshot.thumb_ao_img_id,
        ),
        (
            PreviewChannel::Roughness,
            "ROUGHNESS",
            snapshot.thumb_roughness_img_id,
        ),
    ];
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
        entities.thumb_tiles.push((ch, tile));
    }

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
}

fn spawn_patina_controls(
    world: &mut World,
    parent: Entity,
    entities: &mut MaterialStudioEntities,
    track_w: f32,
) {
    let card = spawn_card(world, parent, theme::GAP_TIGHT);

    let top_row = spawn_child(
        world,
        card,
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
    spawn_text(
        world,
        top_row,
        "Patina strength",
        theme::TEXT_SECONDARY,
        10.0,
        FONT_WEIGHT_BOLD,
    );
    let pct_lbl = spawn_text(world, top_row, "65%", theme::BLUE, 10.5, FONT_WEIGHT_BOLD);
    entities.patina_pct_label = Some(pct_lbl);

    // Visual Patina strength progress bar.
    let bar_track = spawn_child(
        world,
        card,
        (
            Layout {
                axis: Axis::Row,
                width: Size::Fill,
                height: Size::Px(theme::PATINA_BAR_HEIGHT),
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
    let bar_fill = spawn_child(
        world,
        bar_track,
        (
            Layout {
                width: Size::Px((track_w * AGED_FINISH_PATINA).round()),
                height: Size::Px(theme::PATINA_BAR_HEIGHT),
                ..Layout::row()
            },
            theme::PATINA_FILL,
            Radius(theme::RADIUS_BAR),
        ),
    );
    entities.patina_bar_fill = Some(bar_fill);

    // Step buttons (-15% / +15%) + instant Base Finish / Aged Finish pills.
    let btn_row = spawn_fill_row(world, card, theme::GAP_XS);
    spawn_dynamic_button(world, btn_row, "-15%", DynamicAction::PatinaDown, false);
    let btn_base = spawn_button(
        world,
        btn_row,
        "Base Finish",
        MaterialStudioCommand::SetBaseFinish,
        true,
    );
    let btn_aged = spawn_button(
        world,
        btn_row,
        "Aged Finish",
        MaterialStudioCommand::SetAgedFinish,
        true,
    );
    spawn_dynamic_button(world, btn_row, "+15%", DynamicAction::PatinaUp, false);

    entities.btn_base_finish = Some(btn_base);
    entities.btn_aged_finish = Some(btn_aged);
}

fn rebuild_outliner_rows(world: &mut World, container: Entity, kind: ReviewMeshKind) {
    for child in children_of(world, container) {
        despawn(world, child);
    }

    // Root collection row.
    spawn_text(
        world,
        container,
        &format!("▼  {}", kind.collection_name()),
        theme::TEXT_PRIMARY,
        10.0,
        FONT_WEIGHT_BOLD,
    );

    for &(name, active) in kind.outliner_items() {
        let row = spawn_child(
            world,
            container,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_SM,
                    width: Size::Fill,
                    height: Size::Px(19.0),
                    ..Layout::row()
                },
                Padding::symmetric(theme::PAD_NONE, theme::PAD_SM),
                Align {
                    justify: Justify::SpaceBetween,
                    items: Items::Center,
                },
                if active {
                    theme::BG_OUTLINER_ACTIVE
                } else {
                    theme::BG_SURFACE
                },
                Radius(theme::RADIUS_XS),
            ),
        );
        let prefix = if name.contains("Light") {
            "*"
        } else if name.contains("Camera") {
            "○"
        } else {
            "▪"
        };
        spawn_text(
            world,
            row,
            &format!("  {prefix}  {name}"),
            if active {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            },
            9.2,
            if active {
                FONT_WEIGHT_BOLD
            } else {
                FONT_WEIGHT_REGULAR
            },
        );
        spawn_text(
            world,
            row,
            "●",
            if active {
                theme::CYAN
            } else {
                theme::TEXT_MUTED
            },
            8.0,
            FONT_WEIGHT_REGULAR,
        );
    }
}

fn rebuild_finish_review_layer_rows(
    world: &mut World,
    container: Entity,
    snapshot: &MaterialStudioState,
) {
    for child in children_of(world, container) {
        despawn(world, child);
    }

    // Compact 1-row Finish Layers cards matching photo-2.png so all 7 layers fit effortlessly.
    for idx in (0..snapshot.stack.layers.len()).rev() {
        let layer = &snapshot.stack.layers[idx];
        let selected = idx == snapshot.selected_layer;
        let eff = snapshot.stack.effective_layer_opacity(idx, layer);
        let active = layer.enabled && eff > 1e-4;

        let card_bg = if selected {
            theme::BG_OUTLINER_ACTIVE
        } else if active {
            theme::BG_SURFACE
        } else {
            theme::BG_MUTED_ROW
        };
        let card_border = if selected {
            theme::BLUE
        } else {
            theme::BORDER_SUBTLE
        };

        let row = spawn_child(
            world,
            container,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_SM,
                    width: Size::Fill,
                    height: Size::Px(28.0),
                    ..Layout::row()
                },
                Padding::symmetric(theme::PAD_NONE, theme::PAD_SM),
                Align {
                    justify: Justify::SpaceBetween,
                    items: Items::Center,
                },
                card_bg,
                Border {
                    color: card_border,
                    width: theme::BORDER_THIN,
                },
                Radius(theme::RADIUS_SM),
            ),
        );
        world.insert(row, StudioButton(MaterialStudioCommand::SelectLayer(idx)));

        let left_group = spawn_child(
            world,
            row,
            (
                Layout {
                    axis: Axis::Row,
                    gap: theme::GAP_TIGHT,
                    width: Size::Fill,
                    height: Size::Hug,
                    min_width: 0.0,
                    ..Layout::row()
                },
                Align {
                    justify: Justify::Start,
                    items: Items::Center,
                },
            ),
        );

        let (badge_txt, badge_bg, badge_fg, badge_bdr) = if layer.enabled {
            ("ON", theme::EMERALD_BG, theme::EMERALD, theme::EMERALD)
        } else {
            (
                "OFF",
                theme::SLATE_TAG_BG,
                theme::TEXT_MUTED,
                theme::BORDER_SUBTLE,
            )
        };
        let toggle = spawn_pill_label(
            world,
            left_group,
            badge_txt,
            badge_bg,
            badge_fg,
            badge_bdr,
            8.0,
            FONT_WEIGHT_BOLD,
            4.5,
            2.0,
        );
        world.insert(
            toggle,
            StudioButton(MaterialStudioCommand::ToggleLayer(idx)),
        );

        spawn_child(
            world,
            left_group,
            (
                Layout {
                    width: Size::Px(theme::SWATCH_SMALL),
                    height: Size::Px(theme::SWATCH_SMALL),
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

        spawn_child(
            world,
            left_group,
            (
                Layout {
                    width: Size::Fill,
                    height: Size::Hug,
                    min_width: 0.0,
                    ..Layout::row()
                },
                Label::new(&layer.name)
                    .with_color(if active || selected {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_MUTED
                    })
                    .overflow(TextOverflow::Ellipsis),
                LabelBox::CONTENT,
                studio_text_style(9.6, FONT_WEIGHT_BOLD, TextAlign::Start),
            ),
        );

        let eff_pct = (eff * 100.0).round() as u32;
        let mode_str = if idx == 0 {
            format!("Base {eff_pct}%")
        } else {
            format!("{} {eff_pct}%", blend_mode_label(layer.blend_mode))
        };
        spawn_text(
            world,
            row,
            &mode_str,
            if selected {
                theme::TEXT_PRIMARY
            } else if active {
                theme::TEXT_SECONDARY
            } else {
                theme::TEXT_MUTED
            },
            8.6,
            FONT_WEIGHT_REGULAR,
        );
    }
}

fn rebuild_node_studio_layer_rows(
    world: &mut World,
    container: Entity,
    snapshot: &MaterialStudioState,
) {
    for child in children_of(world, container) {
        despawn(world, child);
    }

    for idx in (0..snapshot.stack.layers.len()).rev() {
        let layer = &snapshot.stack.layers[idx];
        let selected = idx == snapshot.selected_layer;
        let eff = snapshot.stack.effective_layer_opacity(idx, layer);
        let active = layer.enabled && eff > 1e-4;

        let card_bg = if selected {
            theme::BG_SURFACE_ACTIVE
        } else if active {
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
                    gap: theme::GAP_XXS,
                    width: Size::Fill,
                    height: Size::Hug,
                    ..Layout::column()
                },
                Padding::all(theme::PAD_TIGHT),
                card_bg,
                Border {
                    color: card_border,
                    width: theme::BORDER_THIN,
                },
                Radius(theme::RADIUS_MD),
                StudioButton(MaterialStudioCommand::SelectLayer(idx)),
            ),
        );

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

        let (badge_txt, badge_bg, badge_fg, badge_bdr) = if layer.enabled {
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
            8.2,
            FONT_WEIGHT_BOLD,
            5.0,
            1.5,
        );
        world.insert(
            toggle_badge,
            StudioButton(MaterialStudioCommand::ToggleLayer(idx)),
        );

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

        let name_color = if active {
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
                studio_text_style(10.0, FONT_WEIGHT_BOLD, TextAlign::Start),
            ),
        );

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
        let (tag_bg, tag_fg) = smart_mask_tag_colors(&layer.mask, active);
        spawn_pill_label(
            world,
            meta_row,
            smart_mask_tag(&layer.mask),
            tag_bg,
            tag_fg,
            tag_bg,
            8.2,
            FONT_WEIGHT_BOLD,
            5.0,
            1.5,
        );
        let eff_pct = (eff * 100.0).round() as u32;
        spawn_text(
            world,
            meta_row,
            &format!("{} · {eff_pct}%", blend_mode_label(layer.blend_mode)),
            if active {
                theme::TEXT_SECONDARY
            } else {
                theme::TEXT_MUTED
            },
            8.8,
            FONT_WEIGHT_REGULAR,
        );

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
        let bar_fill_color = if !active {
            theme::BAR_FILL_MUTED
        } else if selected {
            theme::BAR_FILL_ACTIVE
        } else {
            theme::BAR_FILL_NORMAL
        };
        let fill_px = (eff.clamp(0.0, 1.0) * 244.0).round().max(4.0);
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
        | SmartMask::Invert(_)
        | SmartMask::Voronoi { .. }
        | SmartMask::Streaks { .. }
        | SmartMask::Breakup { .. } => (theme::CYAN_BG, theme::CYAN),
        SmartMask::Cavity { .. }
        | SmartMask::Concavity { .. }
        | SmartMask::Occlusion { .. }
        | SmartMask::HeightGradient { .. }
        | SmartMask::Add(_, _)
        | SmartMask::Subtract(_, _)
        | SmartMask::Min(_, _)
        | SmartMask::Levels { .. } => (theme::VIOLET_BG, theme::VIOLET),
        SmartMask::Convexity { .. } => (theme::AMBER_BG, theme::AMBER),
    }
}

// =============================================================================
// FINISH REVIEW BOTTOM SHADER EDITOR STRIP PAINTER
// =============================================================================

struct ShaderStripPainter {
    entity: Entity,
    slot: u64,
}

impl ShaderStripPainter {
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
        None
    }
}

impl CanvasPainter for ShaderStripPainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(rect) = self.resolve_rect(world) else {
            return;
        };
        let Some(state) = world.resource::<MaterialStudioState>() else {
            return;
        };
        paint_active_shader_strip(world, canvas, rect, &state.stack, state.selected_layer);
    }
}

/// Paint the compact Blender-style horizontal Shader Editor node strip for the
/// currently selected layer inside `rect`:
/// `[Geometry Mask] -> [Smart Mask] -> [Color Ramp / Swatch] -> [Mix Color] -> [Principled PBR]`.
pub fn paint_active_shader_strip(
    world: &World,
    canvas: &mut Canvas,
    rect: Rect,
    stack: &MaterialStack,
    selected_layer: usize,
) {
    if !rect.w.is_finite() || !rect.h.is_finite() || rect.w <= 8.0 || rect.h <= 8.0 {
        return;
    }

    canvas.push_layer(SceneLayer::scissor(rect));
    paint_dot_grid(canvas, rect);

    let Some(layer) = stack.layers.get(selected_layer) else {
        canvas.pop_layer();
        return;
    };

    let eff = stack.effective_layer_opacity(selected_layer, layer);
    let eff_pct = (eff * 100.0).round() as u32;
    let patina_pct = (stack.patina_strength.clamp(0.0, 1.0) * 100.0).round() as u32;
    let active = layer.enabled && eff > 1e-4;

    let pad_x = 18.0;
    let wire_span = 26.0;
    let count = 5usize;
    let card_w = ((rect.w - pad_x * 2.0 - wire_span * (count as f32 - 1.0)) / count as f32)
        .clamp(92.0, 178.0);
    let card_h = (rect.h - 32.0).clamp(84.0, 134.0);
    let total_w = card_w * count as f32 + wire_span * (count as f32 - 1.0);
    let start_x = rect.x + (rect.w - total_w) * 0.5;
    let start_y = rect.y + (rect.h - card_h) * 0.5;

    let geo_label = match &layer.mask {
        SmartMask::ChamferWear { .. } | SmartMask::ChippedPaint { .. } => {
            ("Geometry: Curvature", "Convex bevels > 0.5")
        }
        SmartMask::RecessGrime { .. } => ("Geometry: AO + Cav", "Recess occlusion 0..1"),
        SmartMask::SubsurfaceThin { .. } => ("Geometry: Thickness", "Thin anatomy SSS"),
        SmartMask::TopDust { .. } => ("Geometry: WorldNrm", "Upward slope Ny"),
        SmartMask::HeightBand { .. } | SmartMask::Max(_, _) => {
            ("Geometry: WorldPos", "Vertical Y + AO")
        }
        _ => ("Geometry: Triplanar", "Seamless 3D Pos"),
    };

    let specs = [
        (
            NodeCategory::GeometryInput,
            geo_label.0.to_string(),
            geo_label.1.to_string(),
            None,
            PortKind::Geometry,
        ),
        (
            NodeCategory::SmartMask,
            smart_mask_tag(&layer.mask).to_string(),
            smart_mask_compact_params(&layer.mask),
            None,
            PortKind::Mask,
        ),
        (
            NodeCategory::LayerSurface,
            "Color Ramp / Surface".to_string(),
            format!(
                "R {:.2} · M {:.2} · H {:+.2}",
                layer.surface.roughness, layer.surface.metallic, layer.surface.height_offset
            ),
            Some(layer.surface.base_color),
            PortKind::Color,
        ),
        (
            NodeCategory::LayerBlend,
            format!("Mix · {}", blend_mode_label(layer.blend_mode)),
            format!("Eff {eff_pct}% (Patina {patina_pct}%)"),
            None,
            PortKind::Color,
        ),
        (
            NodeCategory::PbrOutput,
            "Principled PBR".to_string(),
            format!("Bump {:.1}x · Live 3D", stack.bump_strength),
            None,
            PortKind::Scalar,
        ),
    ];

    let mut rects = Vec::with_capacity(count);
    for i in 0..count {
        rects.push(Rect {
            x: start_x + i as f32 * (card_w + wire_span),
            y: start_y,
            w: card_w,
            h: card_h,
        });
    }

    // Draw smooth glowing cubic Bezier wires connecting the 5 cards.
    for i in 0..(count - 1) {
        let r0 = rects[i];
        let r1 = rects[i + 1];
        let p0 = [r0.x + r0.w, r0.y + r0.h * 0.58];
        let p1 = [r1.x, r1.y + r1.h * 0.58];
        let handle = (wire_span * 0.55).max(16.0);
        let mut pb = Path::builder();
        pb.move_to(p0);
        pb.cubic_to([p0[0] + handle, p0[1]], [p1[0] - handle, p1[1]], p1);
        let path = pb.build();

        if active || i == 0 {
            let (core, glow) = wire_colors(specs[i].4);
            canvas.stroke(path.clone(), glow, Stroke::solid(5.0).with_cap(Cap::Round));
            canvas.stroke(path, core, Stroke::solid(2.0).with_cap(Cap::Round));
        } else {
            canvas.stroke(
                path,
                gtheme::WIRE_MUTED,
                Stroke::solid(1.5).with_cap(Cap::Round),
            );
        }
    }

    // Draw the 5 horizontal shader cards.
    for (i, (cat, title, sub, swatch, out_kind)) in specs.iter().enumerate() {
        let r = rects[i];
        let card_enabled = active || i == 0 || i == count - 1;
        let highlight = i == 3;
        let corner = gtheme::NODE_CORNER;

        let shadow = Rect {
            x: r.x + 2.0,
            y: r.y + 3.0,
            w: r.w,
            h: r.h,
        };
        canvas.fill(
            Path::round_rect(shadow, corner),
            gtheme::CARD_SHADOW,
            FillRule::NonZero,
        );

        let body_col = if !card_enabled {
            gtheme::CARD_BODY_MUTED
        } else if highlight {
            gtheme::CARD_BODY_SELECTED
        } else {
            gtheme::CARD_BODY
        };
        canvas.fill(Path::round_rect(r, corner), body_col, FillRule::NonZero);

        let hdr_h = gtheme::HEADER_HEIGHT;
        let (hdr_col, accent_col) = category_colors(*cat, card_enabled);
        canvas.fill(
            Path::round_rect(
                Rect {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: hdr_h,
                },
                corner,
            ),
            hdr_col,
            FillRule::NonZero,
        );
        canvas.fill(
            Path::round_rect(
                Rect {
                    x: r.x,
                    y: r.y + 2.0,
                    w: 3.0,
                    h: hdr_h - 4.0,
                },
                1.5,
            ),
            accent_col,
            FillRule::NonZero,
        );
        canvas.stroke(
            Path::round_rect(r, corner),
            if highlight {
                gtheme::CARD_BORDER_SELECTED
            } else {
                gtheme::CARD_BORDER
            },
            Stroke::solid(if highlight { 1.6 } else { 1.0 }),
        );

        draw_canvas_text(
            world,
            canvas,
            title,
            [r.x + 8.0, r.y + 5.0],
            (r.w - 14.0).max(20.0),
            9.6,
            FONT_WEIGHT_BOLD,
            if card_enabled {
                gtheme::TEXT_TITLE
            } else {
                gtheme::TEXT_MUTED
            },
            TextAlign::Start,
        );

        // Optional swatch bar inside Color Ramp / Surface card.
        let mut sub_y = r.y + hdr_h + 14.0;
        if let Some(rgb) = swatch {
            let sw_rect = Rect {
                x: r.x + 9.0,
                y: r.y + hdr_h + 10.0,
                w: (r.w - 18.0).max(16.0),
                h: 14.0,
            };
            canvas.fill_stroke(
                Path::round_rect(sw_rect, gtheme::SWATCH_CORNER),
                linear_rgb_swatch(*rgb),
                FillRule::NonZero,
                gtheme::CARD_BORDER,
                Stroke::solid(1.0),
            );
            sub_y = sw_rect.y + sw_rect.h + 8.0;
        }

        draw_canvas_text(
            world,
            canvas,
            sub,
            [r.x + 9.0, sub_y],
            (r.w - 16.0).max(20.0),
            8.8,
            FONT_WEIGHT_REGULAR,
            if card_enabled {
                gtheme::TEXT_SUBTITLE
            } else {
                gtheme::TEXT_MUTED
            },
            TextAlign::Start,
        );

        // Input & output circular sockets.
        let py = r.y + r.h * 0.58;
        if i > 0 {
            canvas.fill_stroke(
                Path::ellipse([r.x, py], [gtheme::PORT_DOT_R, gtheme::PORT_DOT_R]),
                gtheme::PORT_CORE,
                FillRule::NonZero,
                port_color(specs[i - 1].4),
                Stroke::solid(1.8),
            );
        }
        if i + 1 < count {
            canvas.fill_stroke(
                Path::ellipse([r.x + r.w, py], [gtheme::PORT_DOT_R, gtheme::PORT_DOT_R]),
                gtheme::PORT_CORE,
                FillRule::NonZero,
                port_color(*out_kind),
                Stroke::solid(1.8),
            );
        }
    }

    canvas.pop_layer();
}

// =============================================================================
// FULL 5-COLUMN MATERIAL NODE GRAPH CANVAS PAINTER (NodeStudio Mode)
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
        world.resource::<CoreViewport>().and_then(|vp| {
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

fn paint_dot_grid(canvas: &mut Canvas, rect: Rect) {
    canvas.fill(
        Path::round_rect(rect, 0.0),
        gtheme::CANVAS_BG,
        FillRule::NonZero,
    );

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
    paint_dot_grid(canvas, rect);

    let xf = GraphViewportTransform::fit(rect, layout.bounds);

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

    canvas.fill(Path::round_rect(r, corner), body_fill, FillRule::NonZero);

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

    let stripe = Rect {
        x: r.x,
        y: r.y + 2.0,
        w: (3.2 * xf.scale).max(2.0),
        h: (hdr_h - 4.0).max(4.0),
    };
    canvas.fill(Path::round_rect(stripe, 1.5), accent_col, FillRule::NonZero);

    canvas.stroke(
        Path::round_rect(r, corner),
        border_col,
        Stroke::solid(if selected { 1.9 } else { 1.0 }),
    );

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
        9.0,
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
            Padding::all(theme::PAD_SM),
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
            inset_x: 7.0,
            inset_y: 4.0,
            min_height: 0.0,
        },
    ));
    world.insert(
        entity,
        studio_text_style(9.2, FONT_WEIGHT_BOLD, TextAlign::Center),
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
        studio_text_style(8.8, FONT_WEIGHT_BOLD, TextAlign::Center),
    );
    world.insert(entity, StudioButton(command));
    set_parent(world, entity, parent);
    entity
}

fn spawn_dynamic_button(
    world: &mut World,
    parent: Entity,
    text: &str,
    action: DynamicAction,
    fill_width: bool,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: if fill_width { Size::Fill } else { Size::Hug },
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
            inset_x: 6.0,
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
