//! CRPG tactical presentation: dedicated orthographic/telephoto camera, heightfield
//! terrain picking, party formation & click-to-move navigation, color-coded ground
//! rings, building roof cutaways, and hero-occlusion prop fading.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_4, PI, TAU};

use rndr_core::Color;
use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{Cube, NavMesh, OrbitCamera, PostProcess, Scene3d, Shape, Terrain};

/// Default telephoto vertical field of view in degrees for [`TacticalLensMode::LongLens`].
pub const DEFAULT_LONG_LENS_FOV_DEGREES: f32 = 24.0;

/// Default exploration vertical field of view in degrees for [`TacticalLensMode::FreeOrbit`].
pub const DEFAULT_FREE_ORBIT_FOV_DEGREES: f32 = 42.0;

/// Default visible vertical world span for [`TacticalLensMode::Orthographic`].
pub const DEFAULT_ORTHO_HEIGHT: f32 = 16.0;

/// Target opacity applied to foreground props that occlude a hero (matching `rndr_motion` play fade).
pub const HERO_OCCLUSION_OPACITY: f32 = 0.22;

/// Exponential fade rate (1/s) for hero-occlusion prop fading (matching `rndr_motion` play fade).
pub const HERO_OCCLUSION_RATE: f32 = 9.0;

/// Exponential fade rate (1/s) for building roof cutaways.
pub const ROOF_CUTAWAY_RATE: f32 = 9.0;

/// Minimum body sample points that must be occluded before a prop fades out.
const HERO_OCCLUSION_MIN_PARTS: u32 = 2;

/// Hero body sample points `(lateral_half_width_fraction, height_fraction)` matching `rndr_motion::document::play::fade`.
const HERO_BODY_PARTS: [(f32, f32); 7] = [
    (0.0, 0.92),
    (-0.69, 0.76),
    (0.69, 0.76),
    (-0.47, 0.48),
    (0.47, 0.48),
    (-0.25, 0.22),
    (0.25, 0.22),
];

/// Default standing hero height (world units) for occlusion and ray-cylinder selection.
const DEFAULT_HERO_HEIGHT: f32 = 1.75;

/// Default hero half-width (world units) for multi-point occlusion visibility tests.
const DEFAULT_HERO_HALF_WIDTH: f32 = 0.32;

/// Default member ring radius (world units).
const DEFAULT_MEMBER_RING_RADIUS: f32 = 0.55;

/// Default member movement speed (world units per second).
const DEFAULT_MEMBER_MOVE_SPEED: f32 = 4.6;

/// Waypoint arrival distance threshold in XZ (world units).
const WAYPOINT_ARRIVAL_EPS: f32 = 0.05;

/// Exponential yaw turn rate (1/s) when party members rotate toward their travel direction.
const MEMBER_TURN_RATE: f32 = 12.0;

/// Binary search refinement steps for [`pick_terrain`] after coarse ray marching.
const TERRAIN_PICK_REFINE_STEPS: usize = 10;

/// Maximum coarse ray march steps in [`pick_terrain`].
const TERRAIN_PICK_MAX_STEPS: usize = 1024;

/// Maximum ray pick distance in world units.
const TERRAIN_PICK_MAX_DISTANCE: f32 = 400.0;

/// Extra framing multiplier applied to party spread when expanding tactical camera zoom.
const PARTY_SPREAD_ROOM: f32 = 1.65;

/// Selected ally tactical ring color (bright emerald-teal).
const RING_COLOR_SELECTED_ALLY: Color = Color::rgb(0.16, 0.88, 0.72); // design-lint: Tactical CRPG selected ally ring semantic color.

/// Unselected ally tactical ring color (soft sky blue).
const RING_COLOR_ALLY: Color = Color::rgb(0.42, 0.72, 0.94); // design-lint: Tactical CRPG unselected ally ring semantic color.

/// Hostile unit tactical ring color (crisp crimson).
const RING_COLOR_HOSTILE: Color = Color::rgb(0.92, 0.24, 0.26); // design-lint: Tactical CRPG hostile unit ring semantic color.

/// Hovered unit highlight ring color (warm ivory-gold).
const RING_COLOR_HOVERED: Color = Color::rgb(0.98, 0.92, 0.62); // design-lint: Tactical CRPG hovered unit ring semantic color.

/// Active move-order waypoint ring color (pulsing gold).
const RING_COLOR_WAYPOINT: Color = Color::rgb(0.96, 0.78, 0.24); // design-lint: Tactical CRPG move waypoint ring semantic color.

/// Path breadcrumb marker color (warm amber-gold).
const RING_COLOR_BREADCRUMB: Color = Color::rgb(0.92, 0.74, 0.34); // design-lint: Tactical CRPG path breadcrumb ring semantic color.

/// Optical projection mode for [`TacticalCamera`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TacticalLensMode {
    /// True isometric/orthographic tactical projection (`OrbitCamera::ortho_height = Some(height)`).
    Orthographic {
        /// Visible vertical viewport height in world units.
        height: f32,
    },
    /// Classic telephoto CRPG perspective (BG3/DOS2 diorama depth compression, `ortho_height: None`).
    LongLens {
        /// Vertical field of view in degrees (default `24.0`).
        fov_degrees: f32,
    },
    /// Wider perspective exploration mode (`ortho_height: None`).
    FreeOrbit {
        /// Vertical field of view in degrees (default `42.0`).
        fov_degrees: f32,
    },
}

impl Default for TacticalLensMode {
    fn default() -> Self {
        Self::LongLens {
            fov_degrees: DEFAULT_LONG_LENS_FOV_DEGREES,
        }
    }
}

impl TacticalLensMode {
    /// Creates an orthographic lens preset with the default visible vertical world height.
    pub const fn orthographic() -> Self {
        Self::Orthographic {
            height: DEFAULT_ORTHO_HEIGHT,
        }
    }

    /// Creates a telephoto CRPG lens preset (`24.0` degrees vertical FoV).
    pub const fn long_lens() -> Self {
        Self::LongLens {
            fov_degrees: DEFAULT_LONG_LENS_FOV_DEGREES,
        }
    }

    /// Creates a wider exploration lens preset (`42.0` degrees vertical FoV).
    pub const fn free_orbit() -> Self {
        Self::FreeOrbit {
            fov_degrees: DEFAULT_FREE_ORBIT_FOV_DEGREES,
        }
    }

    /// Returns `true` when this lens uses orthographic projection.
    pub const fn is_orthographic(self) -> bool {
        matches!(self, Self::Orthographic { .. })
    }
}

/// Configuration bounds, panning speeds, damping, and tabletop DoF for [`TacticalCamera`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TacticalCameraConfig {
    /// Minimum framed vertical world height (closest zoom in).
    pub min_zoom: f32,
    /// Maximum framed vertical world height (furthest zoom out).
    pub max_zoom: f32,
    /// Minimum pitch angle above the ground plane in radians.
    pub min_pitch: f32,
    /// Maximum pitch angle above the ground plane in radians.
    pub max_pitch: f32,
    /// Screen border thickness in pixels within which cursor edge-panning activates.
    pub edge_margin_px: f32,
    /// World units per second at full edge-pan push.
    pub edge_pan_speed: f32,
    /// World units per second at full keyboard/axis pan push.
    pub key_pan_speed: f32,
    /// Yaw rotation speed multiplier in radians per unit input.
    pub yaw_speed: f32,
    /// Exponential damping rate (1/s) applied to camera focus, angles, and zoom.
    pub smoothing: f32,
    /// Minimum `(x, z)` world bounds clamping camera ground focus.
    pub world_bounds_min: [f32; 2],
    /// Maximum `(x, z)` world bounds clamping camera ground focus.
    pub world_bounds_max: [f32; 2],
    /// Subtle tabletop tilt-shift depth-of-field aperture strength (`0.0..=1.0`).
    pub dof_aperture: f32,
    /// Shared party camera framing tightness (exponential follow rate in 1/s).
    pub follow_party_tightness: f32,
}

impl Default for TacticalCameraConfig {
    fn default() -> Self {
        Self {
            min_zoom: 6.0,
            max_zoom: 36.0,
            min_pitch: 0.45,
            max_pitch: 1.22,
            edge_margin_px: 24.0,
            edge_pan_speed: 14.0,
            key_pan_speed: 16.0,
            yaw_speed: 1.8,
            smoothing: 10.0,
            world_bounds_min: [-100.0, -100.0],
            world_bounds_max: [100.0, 100.0],
            dof_aperture: 0.18,
            follow_party_tightness: 6.0,
        }
    }
}

/// Per-frame user input fed into [`TacticalCamera::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TacticalCameraInput {
    /// Current pointer location in viewport pixels (`[0, 0]` at top-left), if inside the window.
    pub cursor_px: Option<[f32; 2]>,
    /// Current viewport dimensions `[width, height]` in pixels.
    pub viewport_px: [f32; 2],
    /// Keyboard/gamepad pan axes `[right, forward]` in `[-1.0, 1.0]`.
    pub pan_axes: [f32; 2],
    /// Incremental yaw orbit input (scaled by [`TacticalCameraConfig::yaw_speed`]).
    pub yaw_delta: f32,
    /// Incremental pitch orbit input in radians.
    pub pitch_delta: f32,
    /// Incremental zoom change (positive zooms out, negative zooms in).
    pub zoom_delta: f32,
    /// Whether cursor-at-border edge panning is enabled this frame.
    pub edge_pan_enabled: bool,
    /// When `true`, re-engages shared party framing and pulls the camera back to the party.
    pub recenter_on_party: bool,
}

/// Dedicated CRPG tactical camera supporting true orthographic isometric mode,
/// telephoto long-lens diorama perspective, edge panning, terrain elevation tracking,
/// shared party framing, and automatic DoF focus lock.
#[derive(Clone, Debug, PartialEq)]
pub struct TacticalCamera {
    /// Current smoothed ground focus `(x, z)`.
    current_xz: Vec2,
    /// Desired ground focus `(x, z)`.
    desired_xz: Vec2,
    /// Current smoothed ground elevation `y`.
    target_y: f32,
    /// Desired ground elevation `y`.
    desired_y: f32,
    /// Current smoothed yaw angle in radians.
    yaw: f32,
    /// Desired yaw angle in radians.
    desired_yaw: f32,
    /// Current smoothed pitch angle in radians.
    pitch: f32,
    /// Desired pitch angle in radians.
    desired_pitch: f32,
    /// Current smoothed vertical framing height (zoom scalar).
    zoom: f32,
    /// Desired vertical framing height (zoom scalar), including any party spread expansion.
    desired_zoom: f32,
    /// User's preferred baseline zoom before temporary party-spread expansion.
    base_zoom: f32,
    /// Active optical projection mode.
    pub lens: TacticalLensMode,
    /// Whether the camera automatically tracks and frames the active party.
    pub follow_party: bool,
    /// Tuning parameters, bounds, and tabletop DoF settings.
    pub config: TacticalCameraConfig,
}

impl TacticalCamera {
    /// Creates a new tactical camera focused on `start_target` with the given `lens` and `config`.
    pub fn new(start_target: Vec3, lens: TacticalLensMode, config: TacticalCameraConfig) -> Self {
        let min_zoom = config.min_zoom.max(1.0);
        let max_zoom = config.max_zoom.max(min_zoom);
        let min_pitch = config.min_pitch.clamp(0.1, 1.5);
        let max_pitch = config.max_pitch.clamp(min_pitch, 1.52);

        let initial_zoom = match lens {
            TacticalLensMode::Orthographic { height } if height.is_finite() && height > 0.0 => {
                height.clamp(min_zoom, max_zoom)
            }
            _ => DEFAULT_ORTHO_HEIGHT.clamp(min_zoom, max_zoom),
        };
        let clamped_xz = clamp_xz(
            Vec2::new(start_target.x, start_target.z),
            config.world_bounds_min,
            config.world_bounds_max,
        );
        let initial_pitch = 0.85_f32.clamp(min_pitch, max_pitch);
        let initial_yaw = FRAC_PI_4;
        let normalized_lens = match lens {
            TacticalLensMode::Orthographic { .. } => TacticalLensMode::Orthographic {
                height: initial_zoom,
            },
            other => other,
        };

        Self {
            current_xz: clamped_xz,
            desired_xz: clamped_xz,
            target_y: if start_target.y.is_finite() {
                start_target.y
            } else {
                0.0
            },
            desired_y: if start_target.y.is_finite() {
                start_target.y
            } else {
                0.0
            },
            yaw: initial_yaw,
            desired_yaw: initial_yaw,
            pitch: initial_pitch,
            desired_pitch: initial_pitch,
            zoom: initial_zoom,
            desired_zoom: initial_zoom,
            base_zoom: initial_zoom,
            lens: normalized_lens,
            follow_party: false,
            config,
        }
    }

    /// Returns the current smoothed 3D ground focus point.
    pub fn target(&self) -> Vec3 {
        Vec3::new(self.current_xz.x, self.target_y, self.current_xz.y)
    }

    /// Returns the current smoothed yaw angle in radians.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Returns the current smoothed pitch angle in radians.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Returns the current smoothed zoom scalar (framed vertical world height at the focus plane).
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Returns the current visible vertical world span at the ground focus plane.
    pub fn visible_height(&self) -> f32 {
        self.zoom
    }

    /// Immediately updates camera yaw and pitch (clamped to [`TacticalCameraConfig`]).
    pub fn set_angles(&mut self, yaw: f32, pitch: f32) {
        if yaw.is_finite() {
            let wrapped = wrap_angle(yaw);
            self.yaw = wrapped;
            self.desired_yaw = wrapped;
        }
        if pitch.is_finite() {
            let (min_p, max_p) = self.pitch_bounds();
            let clamped = pitch.clamp(min_p, max_p);
            self.pitch = clamped;
            self.desired_pitch = clamped;
        }
    }

    /// Sets the target zoom scalar (clamped to [`TacticalCameraConfig::min_zoom`]..=[`TacticalCameraConfig::max_zoom`]).
    pub fn set_zoom(&mut self, zoom: f32) {
        if !zoom.is_finite() {
            return;
        }
        let (min_z, max_z) = self.zoom_bounds();
        let clamped = zoom.clamp(min_z, max_z);
        self.base_zoom = clamped;
        self.desired_zoom = clamped;
        self.zoom = clamped;
        if let TacticalLensMode::Orthographic { height } = &mut self.lens {
            *height = clamped;
        }
    }

    /// Computes a normalized `[-1.0, 1.0]` screen-relative edge-pan direction `[right, forward]`
    /// from cursor pixel coordinates and viewport dimensions.
    ///
    /// Returns exact `[0.0, 0.0]` whenever the cursor lies inside the safe interior outside
    /// [`TacticalCameraConfig::edge_margin_px`].
    pub fn edge_pan_vector(&self, cursor_px: [f32; 2], viewport_px: [f32; 2]) -> [f32; 2] {
        let [cx, cy] = cursor_px;
        let [vw, vh] = viewport_px;
        if !cx.is_finite() || !cy.is_finite() || !vw.is_finite() || !vh.is_finite() {
            return [0.0, 0.0];
        }
        if vw <= 0.0 || vh <= 0.0 {
            return [0.0, 0.0];
        }
        let margin = self
            .config
            .edge_margin_px
            .max(0.0)
            .min(vw * 0.5)
            .min(vh * 0.5);
        if margin <= 1e-4 {
            return [0.0, 0.0];
        }

        let pan_x = if cx < margin {
            -((margin - cx.max(0.0)) / margin).clamp(0.0, 1.0)
        } else if cx > vw - margin {
            ((cx.min(vw) - (vw - margin)) / margin).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Top border (cy -> 0) pans forward (+1); bottom border (cy -> vh) pans backward (-1).
        let pan_y = if cy < margin {
            ((margin - cy.max(0.0)) / margin).clamp(0.0, 1.0)
        } else if cy > vh - margin {
            -((cy.min(vh) - (vh - margin)) / margin).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let len = pan_x.hypot(pan_y);
        if len > 1.0 {
            [pan_x / len, pan_y / len]
        } else {
            [pan_x, pan_y]
        }
    }

    /// Switches optical projection mode while preserving the perceived framing scale at the focus plane.
    ///
    /// When switching between [`TacticalLensMode::Orthographic`], [`TacticalLensMode::LongLens`],
    /// and [`TacticalLensMode::FreeOrbit`], the current vertical world span at [`Self::target`] is
    /// preserved so switching modes does not cause a jarring zoom jump. Calling this with a new
    /// height while already in [`TacticalLensMode::Orthographic`] smoothly targets that height.
    pub fn set_lens_mode(&mut self, lens: TacticalLensMode) {
        let same_ortho = matches!(
            (self.lens, lens),
            (
                TacticalLensMode::Orthographic { .. },
                TacticalLensMode::Orthographic { .. }
            )
        );
        match lens {
            TacticalLensMode::Orthographic { height } => {
                if same_ortho && height.is_finite() && height > 0.0 {
                    let (min_z, max_z) = self.zoom_bounds();
                    let clamped = height.clamp(min_z, max_z);
                    self.base_zoom = clamped;
                    self.desired_zoom = clamped;
                }
                self.lens = TacticalLensMode::Orthographic { height: self.zoom };
            }
            TacticalLensMode::LongLens { fov_degrees } => {
                let fov = if fov_degrees.is_finite() {
                    fov_degrees.clamp(10.0, 85.0)
                } else {
                    DEFAULT_LONG_LENS_FOV_DEGREES
                };
                self.lens = TacticalLensMode::LongLens { fov_degrees: fov };
            }
            TacticalLensMode::FreeOrbit { fov_degrees } => {
                let fov = if fov_degrees.is_finite() {
                    fov_degrees.clamp(15.0, 90.0)
                } else {
                    DEFAULT_FREE_ORBIT_FOV_DEGREES
                };
                self.lens = TacticalLensMode::FreeOrbit { fov_degrees: fov };
            }
        }
    }

    /// Frames all active `party_positions` by centering on their bounding-box midpoint and
    /// expanding zoom if the party spread exceeds the current framing comfort threshold.
    pub fn frame_party(&mut self, party_positions: &[Vec3]) {
        let Some((center_xz, center_y, required_zoom)) = self.party_frame_goal(party_positions)
        else {
            return;
        };
        let clamped_xz = clamp_xz(
            center_xz,
            self.config.world_bounds_min,
            self.config.world_bounds_max,
        );
        let (min_z, max_z) = self.zoom_bounds();
        let target_zoom = self.base_zoom.max(required_zoom).clamp(min_z, max_z);

        self.desired_xz = clamped_xz;
        self.current_xz = clamped_xz;
        self.desired_y = center_y;
        self.target_y = center_y;
        self.desired_zoom = target_zoom;
        self.zoom = target_zoom;
        self.follow_party = true;
        if let TacticalLensMode::Orthographic { height } = &mut self.lens {
            *height = self.zoom;
        }
    }

    /// Advances camera panning, orbiting, zooming, terrain elevation tracking, and optional
    /// shared party follow for `dt` seconds.
    ///
    /// Manual edge-pan or keyboard/axis pan automatically disengages [`Self::follow_party`],
    /// and [`TacticalCameraInput::recenter_on_party`] re-engages it.
    pub fn step(
        &mut self,
        dt: f32,
        input: &TacticalCameraInput,
        terrain: Option<&Terrain>,
        party_positions: &[Vec3],
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        if input.recenter_on_party {
            self.follow_party = true;
        }

        // Compute screen-relative pan vectors in world XZ from current yaw.
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let forward_xz = Vec2::new(-sin_yaw, -cos_yaw);
        let right_xz = Vec2::new(cos_yaw, -sin_yaw);

        let edge_vec = if input.edge_pan_enabled {
            input
                .cursor_px
                .map_or([0.0, 0.0], |c| self.edge_pan_vector(c, input.viewport_px))
        } else {
            [0.0, 0.0]
        };

        let key_x = if input.pan_axes[0].is_finite() {
            input.pan_axes[0].clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let key_y = if input.pan_axes[1].is_finite() {
            input.pan_axes[1].clamp(-1.0, 1.0)
        } else {
            0.0
        };

        let edge_active = edge_vec[0].abs() > 1e-4 || edge_vec[1].abs() > 1e-4;
        let key_active = key_x.abs() > 1e-4 || key_y.abs() > 1e-4;

        if edge_active || key_active {
            self.follow_party = false;
            let edge_delta = (right_xz * edge_vec[0] + forward_xz * edge_vec[1])
                * (self.config.edge_pan_speed.max(0.0) * dt);
            let key_delta =
                (right_xz * key_x + forward_xz * key_y) * (self.config.key_pan_speed.max(0.0) * dt);
            self.desired_xz = clamp_xz(
                self.desired_xz + edge_delta + key_delta,
                self.config.world_bounds_min,
                self.config.world_bounds_max,
            );
        }

        // Yaw & pitch orbit controls.
        if input.yaw_delta.is_finite() && input.yaw_delta != 0.0 {
            self.desired_yaw =
                wrap_angle(self.desired_yaw + input.yaw_delta * self.config.yaw_speed);
        }
        if input.pitch_delta.is_finite() && input.pitch_delta != 0.0 {
            let (min_p, max_p) = self.pitch_bounds();
            self.desired_pitch = (self.desired_pitch + input.pitch_delta).clamp(min_p, max_p);
        }

        // Zoom control.
        let (min_z, max_z) = self.zoom_bounds();
        if input.zoom_delta.is_finite() && input.zoom_delta != 0.0 {
            self.base_zoom = (self.base_zoom + input.zoom_delta).clamp(min_z, max_z);
        }
        self.desired_zoom = self.base_zoom.clamp(min_z, max_z);

        // Shared party camera framing when follow is engaged.
        let mut focus_rate = self.config.smoothing.max(0.0);
        if self.follow_party {
            if let Some((center_xz, center_y, required_zoom)) =
                self.party_frame_goal(party_positions)
            {
                self.desired_xz = clamp_xz(
                    center_xz,
                    self.config.world_bounds_min,
                    self.config.world_bounds_max,
                );
                self.desired_y = center_y;
                self.desired_zoom = self.base_zoom.max(required_zoom).clamp(min_z, max_z);
                focus_rate = self.config.follow_party_tightness.max(0.0);
            }
        }

        // Exponential damping for focus XZ, yaw, pitch, and zoom.
        let alpha_focus = damp_alpha(focus_rate, dt);
        let alpha_general = damp_alpha(self.config.smoothing.max(0.0), dt);

        self.current_xz = clamp_xz(
            self.current_xz.lerp(self.desired_xz, alpha_focus),
            self.config.world_bounds_min,
            self.config.world_bounds_max,
        );

        let yaw_diff = wrap_angle(self.desired_yaw - self.yaw);
        self.yaw = wrap_angle(self.yaw + yaw_diff * alpha_general);
        self.pitch += (self.desired_pitch - self.pitch) * alpha_general;
        self.zoom += (self.desired_zoom - self.zoom) * alpha_general;

        if let TacticalLensMode::Orthographic { height } = &mut self.lens {
            *height = self.zoom;
        }

        // Smooth terrain elevation tracking under the camera's ground focus point.
        if let Some(t) = terrain {
            let h = t.height_at(self.current_xz.x, self.current_xz.y);
            if h.is_finite() {
                self.desired_y = h;
            }
        }
        self.target_y += (self.desired_y - self.target_y) * alpha_general;
    }

    /// Converts the current tactical camera state into a ready-to-render [`OrbitCamera`].
    pub fn to_orbit_camera(&self) -> OrbitCamera {
        let target = self.target();
        match self.lens {
            TacticalLensMode::Orthographic { .. } => {
                let ortho_h = self.zoom.max(1.0);
                // Keep camera comfortably behind tall geometry while well within the far plane.
                let distance = (ortho_h * 2.5).clamp(12.0, 120.0);
                OrbitCamera {
                    target,
                    yaw: self.yaw,
                    pitch: self.pitch,
                    distance,
                    fov_y: DEFAULT_LONG_LENS_FOV_DEGREES.to_radians(),
                    fit: 0.0,
                    ortho_height: Some(ortho_h),
                }
            }
            TacticalLensMode::LongLens { fov_degrees } => {
                let fov_y = fov_degrees.clamp(10.0, 85.0).to_radians();
                let denom = (2.0 * (fov_y * 0.5).tan()).max(1e-4);
                let distance = (self.zoom / denom).clamp(1.0, 160.0);
                OrbitCamera {
                    target,
                    yaw: self.yaw,
                    pitch: self.pitch,
                    distance,
                    fov_y,
                    fit: 0.0,
                    ortho_height: None,
                }
            }
            TacticalLensMode::FreeOrbit { fov_degrees } => {
                let fov_y = fov_degrees.clamp(15.0, 90.0).to_radians();
                let denom = (2.0 * (fov_y * 0.5).tan()).max(1e-4);
                let distance = (self.zoom / denom).clamp(1.0, 160.0);
                OrbitCamera {
                    target,
                    yaw: self.yaw,
                    pitch: self.pitch,
                    distance,
                    fov_y,
                    fit: 0.0,
                    ortho_height: None,
                }
            }
        }
    }

    /// Builds a tabletop [`PostProcess`] profile with Bokeh depth-of-field focus locked
    /// to the camera's ground focus distance.
    pub fn to_post_process(&self) -> PostProcess {
        let orbit = self.to_orbit_camera();
        let aperture = if self.config.dof_aperture.is_finite() {
            self.config.dof_aperture.clamp(0.0, 1.0)
        } else {
            0.0
        };
        PostProcess {
            dof_focus_distance: orbit.distance,
            dof_aperture: aperture,
            dof_max_blur: if aperture > 1e-4 { 6.0 } else { 0.0 },
            vignette: 0.14,
            contrast: 1.03,
            ..PostProcess::neutral()
        }
    }

    fn zoom_bounds(&self) -> (f32, f32) {
        let min_z = if self.config.min_zoom.is_finite() {
            self.config.min_zoom.max(1.0)
        } else {
            6.0
        };
        let max_z = if self.config.max_zoom.is_finite() {
            self.config.max_zoom.max(min_z)
        } else {
            min_z.max(36.0)
        };
        (min_z, max_z)
    }

    fn pitch_bounds(&self) -> (f32, f32) {
        let min_p = if self.config.min_pitch.is_finite() {
            self.config.min_pitch.clamp(0.1, 1.5)
        } else {
            0.45
        };
        let max_p = if self.config.max_pitch.is_finite() {
            self.config.max_pitch.clamp(min_p, 1.52)
        } else {
            min_p.max(1.22)
        };
        (min_p, max_p)
    }

    fn party_frame_goal(&self, party_positions: &[Vec3]) -> Option<(Vec2, f32, f32)> {
        let mut iter = party_positions.iter().copied().filter(|p| p.is_finite());
        let first = iter.next()?;
        let (mut lo, mut hi) = (first, first);
        for p in iter {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let mid = (lo + hi) * 0.5;
        let spread = Vec2::new(hi.x - lo.x, hi.z - lo.z).length() * 0.5;
        let comfort_threshold = self.base_zoom * 0.30;
        let required_zoom = if spread > comfort_threshold {
            self.base_zoom + (spread - comfort_threshold) * PARTY_SPREAD_ROOM
        } else {
            self.base_zoom
        };
        Some((Vec2::new(mid.x, mid.z), mid.y, required_zoom))
    }
}

/// World-space surface hit returned by [`pick_terrain`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TacticalPickHit {
    /// World-space intersection point on the terrain surface or fallback ground plane.
    pub point: Vec3,
    /// Upward-pointing unit surface normal at [`Self::point`].
    pub normal: Vec3,
    /// Distance from the ray origin to [`Self::point`] in world units.
    pub distance: f32,
    /// `true` when the ray intersected a [`Terrain`] heightfield; `false` for the flat fallback plane.
    pub hit_terrain: bool,
}

/// Casts a viewport ray through `viewport_uv` (`[0, 0]` top-left to `[1, 1]` bottom-right)
/// against an optional [`Terrain`] heightfield (or flat `y = fallback_ground_y` plane).
///
/// Works identically in both [`TacticalLensMode::Orthographic`] and perspective modes via
/// [`OrbitCamera::ray`], performing coarse ray marching followed by 10-step binary refinement
/// for sub-millimeter heightfield accuracy.
pub fn pick_terrain(
    camera: &OrbitCamera,
    viewport_uv: [f32; 2],
    aspect: f32,
    terrain: Option<&Terrain>,
    fallback_ground_y: f32,
) -> Option<TacticalPickHit> {
    if !viewport_uv[0].is_finite()
        || !viewport_uv[1].is_finite()
        || !aspect.is_finite()
        || aspect <= 1e-4
        || !fallback_ground_y.is_finite()
    {
        return None;
    }

    let (origin, dir) = camera.ray(viewport_uv, aspect);
    if !origin.is_finite() || !dir.is_finite() || dir.length_squared() <= 1e-8 {
        return None;
    }
    let dir = dir.normalize();

    if let Some(terrain) = terrain {
        let size = if terrain.size.is_finite() && terrain.size > 1e-3 {
            terrain.size
        } else {
            1.0
        };
        let half = size * 0.5;
        let max_dist = (camera.distance * 4.0 + size * 2.0).clamp(64.0, TERRAIN_PICK_MAX_DISTANCE);

        if let Some((t_enter, t_exit)) = ray_xz_box(origin, dir, -half, half, -half, half) {
            let t_start = t_enter.max(0.0);
            let t_end = t_exit.min(max_dist);
            if t_start <= t_end {
                let res = terrain.resolution.clamp(2, 512) as f32;
                let cell = size / (res - 1.0);
                let span = (t_end - t_start).max(1e-4);
                let min_step = span / TERRAIN_PICK_MAX_STEPS as f32;
                let step = (cell * 0.5).clamp(0.15, 1.0).max(min_step);

                let eval = |t: f32| -> f32 {
                    let p = origin + dir * t;
                    p.y - terrain.height_at(p.x, p.z)
                };

                let mut t_prev = t_start;
                let mut f_prev = eval(t_prev);
                if f_prev <= 0.0 {
                    let p = origin + dir * t_prev;
                    let h = terrain.height_at(p.x, p.z);
                    let point = Vec3::new(p.x, h, p.z);
                    return Some(TacticalPickHit {
                        point,
                        normal: terrain.normal_at(p.x, p.z),
                        distance: origin.distance(point),
                        hit_terrain: true,
                    });
                }

                let mut t_curr = t_prev;
                while t_curr < t_end {
                    t_curr = (t_prev + step).min(t_end);
                    let f_curr = eval(t_curr);
                    if f_curr <= 0.0 {
                        let mut lo = t_prev;
                        let mut hi = t_curr;
                        for _ in 0..TERRAIN_PICK_REFINE_STEPS {
                            let mid = 0.5 * (lo + hi);
                            if eval(mid) > 0.0 {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        let t_hit = 0.5 * (lo + hi);
                        let p = origin + dir * t_hit;
                        let h = terrain.height_at(p.x, p.z);
                        let point = Vec3::new(p.x, h, p.z);
                        return Some(TacticalPickHit {
                            point,
                            normal: terrain.normal_at(p.x, p.z),
                            distance: origin.distance(point),
                            hit_terrain: true,
                        });
                    }
                    t_prev = t_curr;
                    f_prev = f_curr;
                }
                let _ = f_prev;
            }
        }
    }

    // Analytical fallback intersection with horizontal plane y = fallback_ground_y.
    if dir.y.abs() < 1e-6 {
        return None;
    }
    let t = (fallback_ground_y - origin.y) / dir.y;
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    let p = origin + dir * t;
    let point = Vec3::new(p.x, fallback_ground_y, p.z);
    Some(TacticalPickHit {
        point,
        normal: Vec3::Y,
        distance: t,
        hit_terrain: false,
    })
}

/// Tactical arrangement pattern for party movement orders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormationKind {
    /// Classic point-man, flankers, and rear-guard diamond.
    #[default]
    Diamond,
    /// Shoulder-to-shoulder horizontal battle line perpendicular to travel direction.
    Line,
    /// Forward-pointing V-shaped assault wedge.
    Wedge,
    /// Compact two-column marching block.
    TwoByTwo,
    /// Evenly spaced circular perimeter.
    Circle,
}

/// Pairing of a [`FormationKind`] and inter-member spacing in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartyFormation {
    /// Geometric arrangement pattern.
    pub kind: FormationKind,
    /// Nominal distance between neighboring formation slots in world units.
    pub spacing: f32,
}

impl Default for PartyFormation {
    fn default() -> Self {
        Self {
            kind: FormationKind::Diamond,
            spacing: 1.8,
        }
    }
}

impl PartyFormation {
    /// Creates a new party formation descriptor with `kind` and `spacing`.
    pub fn new(kind: FormationKind, spacing: f32) -> Self {
        Self { kind, spacing }
    }

    /// Computes grounded world-space slots for `count` party members around `center`.
    pub fn compute_slots(
        self,
        center: Vec3,
        forward_xz: Vec2,
        count: usize,
        terrain: Option<&Terrain>,
    ) -> Vec<Vec3> {
        compute_formation_slots(center, forward_xz, count, self.kind, self.spacing, terrain)
    }
}

/// Single controllable ally or hostile tactical unit managed by [`PartyController`].
#[derive(Clone, Debug, PartialEq)]
pub struct PartyMember {
    /// Unique stable unit identifier.
    pub id: u32,
    /// Display name for UI cards and diagnostics.
    pub name: String,
    /// Current world-space foot position.
    pub position: Vec3,
    /// Current yaw facing angle in radians (`0` faces `+Z`, `+PI/2` faces `+X`).
    pub facing: f32,
    /// Ground travel speed in world units per second.
    pub move_speed: f32,
    /// Selection / footprint ground ring radius in world units.
    pub ring_radius: f32,
    /// Whether this unit is currently selected for player orders.
    pub selected: bool,
    /// Whether this unit is hostile (non-commandable by player move orders).
    pub hostile: bool,
    /// Queued world-space path waypoints remaining to walk.
    pub waypoints: Vec<Vec3>,
}

impl PartyMember {
    /// Creates a selected allied party member with standard CRPG movement and ring defaults.
    pub fn ally(id: u32, name: impl Into<String>, position: Vec3) -> Self {
        Self {
            id,
            name: name.into(),
            position,
            facing: 0.0,
            move_speed: DEFAULT_MEMBER_MOVE_SPEED,
            ring_radius: DEFAULT_MEMBER_RING_RADIUS,
            selected: true,
            hostile: false,
            waypoints: Vec::new(),
        }
    }

    /// Creates a hostile unit with standard tactical ring defaults.
    pub fn hostile(id: u32, name: impl Into<String>, position: Vec3) -> Self {
        Self {
            id,
            name: name.into(),
            position,
            facing: 0.0,
            move_speed: DEFAULT_MEMBER_MOVE_SPEED,
            ring_radius: DEFAULT_MEMBER_RING_RADIUS,
            selected: false,
            hostile: true,
            waypoints: Vec::new(),
        }
    }
}

/// Computes deterministic rotated world-space formation slots for `count` units around `center`,
/// aligned to `forward_xz` and grounded onto `terrain` when provided.
pub fn compute_formation_slots(
    center: Vec3,
    forward_xz: Vec2,
    count: usize,
    kind: FormationKind,
    spacing: f32,
    terrain: Option<&Terrain>,
) -> Vec<Vec3> {
    if count == 0 {
        return Vec::new();
    }
    let spacing = if spacing.is_finite() && spacing > 1e-3 {
        spacing
    } else {
        1.5
    };
    let fwd = if forward_xz.is_finite() && forward_xz.length_squared() > 1e-8 {
        forward_xz.normalize()
    } else {
        Vec2::new(0.0, -1.0)
    };
    // Right-handed Y-up XZ right axis: (fwd.x, 0, fwd.y) x (0, 1, 0) = (-fwd.y, 0, fwd.x).
    let right = Vec2::new(-fwd.y, fwd.x);

    let ground = |local_right: f32, local_forward: f32| -> Vec3 {
        let wx = center.x + right.x * local_right + fwd.x * local_forward;
        let wz = center.z + right.y * local_right + fwd.y * local_forward;
        let wy = terrain.map_or(center.y, |t| t.height_at(wx, wz));
        Vec3::new(wx, wy, wz)
    };

    if count == 1 {
        return vec![ground(0.0, 0.0)];
    }

    let mut local_offsets: Vec<(f32, f32)> = Vec::with_capacity(count);
    match kind {
        FormationKind::Diamond => {
            for i in 0..count {
                let ring = (i / 4) as f32 + 1.0;
                let (lr, lf) = match i % 4 {
                    0 => (0.0, 0.90 * spacing * ring),
                    1 => (-0.68 * spacing * ring, 0.0),
                    2 => (0.68 * spacing * ring, 0.0),
                    _ => (0.0, -0.90 * spacing * ring),
                };
                local_offsets.push((lr, lf));
            }
        }
        FormationKind::Line => {
            let half = (count as f32 - 1.0) * 0.5;
            for i in 0..count {
                local_offsets.push(((i as f32 - half) * spacing, 0.0));
            }
        }
        FormationKind::Wedge => {
            local_offsets.push((0.0, 0.0));
            for i in 1..count {
                let rank = ((i - 1) / 2 + 1) as f32;
                let side = if i % 2 == 1 { -1.0 } else { 1.0 };
                local_offsets.push((side * rank * spacing * 0.8, -rank * spacing * 0.8));
            }
            let mean_f = local_offsets.iter().map(|(_, f)| *f).sum::<f32>() / count as f32;
            for (_, lf) in &mut local_offsets {
                *lf -= mean_f;
            }
        }
        FormationKind::TwoByTwo => {
            let rows = count.div_ceil(2);
            let half_rows = (rows as f32 - 1.0) * 0.5;
            for i in 0..count {
                let col = i % 2;
                let row = i / 2;
                let lr = (col as f32 - 0.5) * spacing;
                let lf = (half_rows - row as f32) * spacing;
                local_offsets.push((lr, lf));
            }
        }
        FormationKind::Circle => {
            let radius = (spacing * count as f32 / TAU).max(spacing * 0.85);
            for i in 0..count {
                let angle = (i as f32 / count as f32) * TAU + (PI / count as f32);
                local_offsets.push((angle.sin() * radius, angle.cos() * radius));
            }
        }
    }

    local_offsets
        .into_iter()
        .map(|(lr, lf)| ground(lr, lf))
        .collect()
}

/// Semantic visual category for a [`TacticalGroundRing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TacticalRingRole {
    /// Active selected allied party member.
    SelectedAlly,
    /// Unselected allied party member.
    Ally,
    /// Hostile enemy combatant.
    Hostile,
    /// Currently hovered unit outline highlight.
    HoveredUnit,
    /// Pulsing click-to-move destination marker.
    MoveWaypoint,
    /// Intermediate breadcrumb marker along an active movement path.
    PathBreadcrumb,
    /// Spell or tactical ability area-of-effect footprint.
    AreaOfEffect,
}

/// Render-agnostic ground ring or tactical floor marker emitted by [`PartyController::ground_rings`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TacticalGroundRing {
    /// World-space floor position of the ring center.
    pub position: Vec3,
    /// Ring radius in world units.
    pub radius: f32,
    /// Orientation yaw angle in radians (used for directional facing chevrons).
    pub facing: f32,
    /// Semantic role determining stroke styling and icon treatment.
    pub role: TacticalRingRole,
    /// Base ring color.
    pub color: Color,
    /// Opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Normalized animation pulse phase in `[0.0, 1.0]`.
    pub phase: f32,
    /// Draw-order priority (higher values render on top).
    pub priority: i32,
}

impl TacticalGroundRing {
    /// Converts this tactical ground ring into a terrain-conforming [`rndr_motion::WorldDecal`].
    pub fn to_world_decal(&self) -> rndr_motion::WorldDecal {
        let radius = self.radius.max(0.15);
        let mut decal = match self.role {
            TacticalRingRole::SelectedAlly
            | TacticalRingRole::Ally
            | TacticalRingRole::Hostile
            | TacticalRingRole::HoveredUnit => {
                rndr_motion::WorldDecal::selection_ring(self.position, radius, self.color)
            }
            TacticalRingRole::MoveWaypoint | TacticalRingRole::PathBreadcrumb => {
                rndr_motion::WorldDecal::move_marker(self.position, radius, self.color)
            }
            TacticalRingRole::AreaOfEffect => {
                rndr_motion::WorldDecal::area_indicator(self.position, radius, self.color)
            }
        };
        decal.rotation = rndr_motion::glam::Quat::from_rotation_y(self.facing);
        decal.opacity = self.opacity.clamp(0.0, 1.0);
        decal.phase = self.phase;
        decal.priority = self.priority;
        decal
    }
}

/// Converts a slice of [`TacticalGroundRing`]s into world-space decals ready for [`Scene3d::decals`].
pub fn ground_rings_to_decals(rings: &[TacticalGroundRing]) -> Vec<rndr_motion::WorldDecal> {
    rings
        .iter()
        .map(TacticalGroundRing::to_world_decal)
        .collect()
}

/// Party selection, formation click-to-move pathing, waypoint advancement, and ground ring emission.
#[derive(Clone, Debug, PartialEq)]
pub struct PartyController {
    /// All active party members and tracked hostile units.
    pub members: Vec<PartyMember>,
    /// Active formation arrangement for move orders.
    pub formation: FormationKind,
    /// Spacing between formation slots in world units.
    pub formation_spacing: f32,
    /// Currently active party move-order destination, cleared once selected members arrive.
    pub active_move_order: Option<Vec3>,
    /// Last hovered ground pick point in world space.
    pub hovered_point: Option<Vec3>,
    /// Identifier of the currently hovered unit, if any.
    pub hovered_member: Option<u32>,
}

impl Default for PartyController {
    fn default() -> Self {
        Self {
            members: Vec::new(),
            formation: FormationKind::Diamond,
            formation_spacing: 1.8,
            active_move_order: None,
            hovered_point: None,
            hovered_member: None,
        }
    }
}

impl PartyController {
    /// Creates a new party controller initialized with `members` and default diamond formation.
    pub fn new(members: Vec<PartyMember>) -> Self {
        Self {
            members,
            ..Self::default()
        }
    }

    /// Returns the active [`PartyFormation`] descriptor combining [`Self::formation`] and [`Self::formation_spacing`].
    pub fn party_formation(&self) -> PartyFormation {
        PartyFormation::new(self.formation, self.formation_spacing)
    }

    /// Issues a click-to-move order from normalized viewport coordinates `viewport_uv`.
    ///
    /// Picks the ground via [`pick_terrain`], computes rotated formation slots for every selected
    /// non-hostile member, plans paths through [`NavMesh::find_path`] when `navmesh` is `Some`
    /// (falling back gracefully to direct waypoints if outside the navmesh or `None`), and stores
    /// [`Self::active_move_order`].
    pub fn click_to_move(
        &mut self,
        camera: &OrbitCamera,
        viewport_uv: [f32; 2],
        aspect: f32,
        terrain: Option<&Terrain>,
        navmesh: Option<&NavMesh>,
    ) -> Option<Vec3> {
        let selected_indices: Vec<usize> = self
            .members
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (!m.hostile && m.selected).then_some(i))
            .collect();
        if selected_indices.is_empty() {
            return None;
        }

        let group_center = selected_indices
            .iter()
            .map(|&i| self.members[i].position)
            .sum::<Vec3>()
            / selected_indices.len() as f32;

        let hit = pick_terrain(camera, viewport_uv, aspect, terrain, group_center.y)?;

        let travel_xz = Vec2::new(hit.point.x - group_center.x, hit.point.z - group_center.z);
        let forward_xz = if travel_xz.length_squared() > 1e-5 {
            travel_xz.normalize()
        } else {
            let lead_facing = self.members[selected_indices[0]].facing;
            Vec2::new(lead_facing.sin(), lead_facing.cos())
        };

        let slots = compute_formation_slots(
            hit.point,
            forward_xz,
            selected_indices.len(),
            self.formation,
            self.formation_spacing,
            terrain,
        );

        for (&member_idx, slot) in selected_indices.iter().zip(slots) {
            let start = self.members[member_idx].position;
            let planned = navmesh.and_then(|nav| {
                nav.find_path(start, slot)
                    .or_else(|| nav.find_path(start, hit.point))
            });

            let mut waypoints = Vec::new();
            if let Some(path) = planned {
                for (idx, mut pt) in path.into_iter().enumerate() {
                    if idx == 0 && Vec2::new(pt.x - start.x, pt.z - start.z).length() < 0.08 {
                        continue;
                    }
                    if let Some(t) = terrain {
                        pt.y = t.height_at(pt.x, pt.z);
                    }
                    waypoints.push(pt);
                }
            }
            if waypoints.is_empty() {
                waypoints.push(slot);
            }
            self.members[member_idx].waypoints = waypoints;
        }

        self.active_move_order = Some(hit.point);
        Some(hit.point)
    }

    /// Performs ray-cylinder selection picking against [`Self::members`] at `viewport_uv`.
    ///
    /// Clicking an ally selects it exclusively (when `additive` is `false`) or toggles its
    /// selection (when `additive` is `true`). Clicking a hostile returns its `id` without
    /// altering ally selection.
    pub fn select_at_screen(
        &mut self,
        camera: &OrbitCamera,
        viewport_uv: [f32; 2],
        aspect: f32,
        additive: bool,
    ) -> Option<u32> {
        let hit_idx = self.pick_member_index(camera, viewport_uv, aspect)?;
        let hit_id = self.members[hit_idx].id;
        let is_hostile = self.members[hit_idx].hostile;

        if !is_hostile {
            if additive {
                self.members[hit_idx].selected = !self.members[hit_idx].selected;
            } else {
                for (idx, member) in self.members.iter_mut().enumerate() {
                    if !member.hostile {
                        member.selected = idx == hit_idx;
                    }
                }
            }
        }
        Some(hit_id)
    }

    /// Updates [`Self::hovered_member`] and [`Self::hovered_point`] from the current cursor UV.
    pub fn update_hover(
        &mut self,
        camera: &OrbitCamera,
        viewport_uv: [f32; 2],
        aspect: f32,
        terrain: Option<&Terrain>,
    ) {
        self.hovered_member = self
            .pick_member_index(camera, viewport_uv, aspect)
            .map(|idx| self.members[idx].id);
        self.hovered_point =
            pick_terrain(camera, viewport_uv, aspect, terrain, 0.0).map(|h| h.point);
    }

    /// Advances every moving member along its queued [`PartyMember::waypoints`], smoothly turns
    /// facing toward travel direction, grounds `position.y` onto `terrain`, and clears
    /// [`Self::active_move_order`] once all selected allies have arrived.
    pub fn step(&mut self, dt: f32, terrain: Option<&Terrain>) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let turn_alpha = damp_alpha(MEMBER_TURN_RATE, dt);

        for member in &mut self.members {
            let speed = if member.move_speed.is_finite() {
                member.move_speed.max(0.0)
            } else {
                0.0
            };
            let mut budget = speed * dt;

            while budget > 1e-6 && !member.waypoints.is_empty() {
                let target = member.waypoints[0];
                let delta_xz =
                    Vec2::new(target.x - member.position.x, target.z - member.position.z);
                let dist = delta_xz.length();

                if dist <= WAYPOINT_ARRIVAL_EPS {
                    member.position.x = target.x;
                    member.position.z = target.z;
                    member.position.y =
                        terrain.map_or(target.y, |t| t.height_at(target.x, target.z));
                    member.waypoints.remove(0);
                    continue;
                }

                let dir_xz = delta_xz / dist;
                let step_dist = budget.min(dist);
                member.position.x += dir_xz.x * step_dist;
                member.position.z += dir_xz.y * step_dist;

                let desired_facing = dir_xz.x.atan2(dir_xz.y);
                let yaw_err = wrap_angle(desired_facing - member.facing);
                member.facing = wrap_angle(member.facing + yaw_err * turn_alpha);

                if step_dist >= dist - WAYPOINT_ARRIVAL_EPS {
                    member.position.x = target.x;
                    member.position.z = target.z;
                    member.waypoints.remove(0);
                }
                budget -= step_dist;
            }

            if let Some(t) = terrain {
                member.position.y = t.height_at(member.position.x, member.position.z);
            }
        }

        if self.active_move_order.is_some() {
            let any_selected_moving = self
                .members
                .iter()
                .any(|m| !m.hostile && m.selected && !m.waypoints.is_empty());
            if !any_selected_moving {
                self.active_move_order = None;
            }
        }
    }

    /// Returns world-space positions of all currently selected allied party members.
    pub fn selected_positions(&self) -> Vec<Vec3> {
        self.members
            .iter()
            .filter(|m| !m.hostile && m.selected)
            .map(|m| m.position)
            .collect()
    }

    /// Returns world-space positions of all allied (non-hostile) party members.
    pub fn all_ally_positions(&self) -> Vec<Vec3> {
        self.members
            .iter()
            .filter(|m| !m.hostile)
            .map(|m| m.position)
            .collect()
    }

    /// Emits readable, color-coded CRPG ground rings for all units, hover highlights, active
    /// click-to-move waypoints, and path breadcrumbs sorted by draw priority.
    pub fn ground_rings(&self, time: f32) -> Vec<TacticalGroundRing> {
        let t = if time.is_finite() { time } else { 0.0 };
        let pulse = (t * 2.8).sin() * 0.5 + 0.5;
        let slow_pulse = (t * 1.6).sin() * 0.5 + 0.5;

        let mut rings = Vec::with_capacity(self.members.len() * 2 + 8);

        for member in &self.members {
            let (role, color, opacity, priority) = if member.hostile {
                (TacticalRingRole::Hostile, RING_COLOR_HOSTILE, 0.88, 25)
            } else if member.selected {
                (
                    TacticalRingRole::SelectedAlly,
                    RING_COLOR_SELECTED_ALLY,
                    0.95,
                    30,
                )
            } else {
                (TacticalRingRole::Ally, RING_COLOR_ALLY, 0.72, 20)
            };

            let base_radius = member.ring_radius.max(0.2);
            rings.push(TacticalGroundRing {
                position: member.position,
                radius: base_radius,
                facing: member.facing,
                role,
                color,
                opacity,
                phase: slow_pulse,
                priority,
            });

            if self.hovered_member == Some(member.id) {
                rings.push(TacticalGroundRing {
                    position: member.position,
                    radius: base_radius * 1.18,
                    facing: member.facing,
                    role: TacticalRingRole::HoveredUnit,
                    color: RING_COLOR_HOVERED,
                    opacity: 0.90,
                    phase: pulse,
                    priority: 35,
                });
            }

            if !member.hostile && member.selected && !member.waypoints.is_empty() {
                let mut prev = member.position;
                for (wp_idx, &wp) in member.waypoints.iter().enumerate() {
                    let seg = wp - prev;
                    let seg_len = Vec2::new(seg.x, seg.z).length();
                    let crumb_step = 1.6_f32;
                    if seg_len > crumb_step * 1.25 {
                        let steps = ((seg_len / crumb_step).floor() as usize).min(12);
                        for s in 1..steps {
                            let frac = s as f32 / steps as f32;
                            let pos = prev.lerp(wp, frac);
                            rings.push(TacticalGroundRing {
                                position: pos,
                                radius: 0.14, // design-lint: Tactical path breadcrumb marker radius in world units.
                                facing: seg.x.atan2(seg.z),
                                role: TacticalRingRole::PathBreadcrumb,
                                color: RING_COLOR_BREADCRUMB,
                                opacity: 0.62,
                                phase: (pulse + frac * 0.5) % 1.0,
                                priority: 10,
                            });
                        }
                    }
                    let is_last = wp_idx + 1 == member.waypoints.len();
                    if !is_last {
                        rings.push(TacticalGroundRing {
                            position: wp,
                            radius: 0.18, // design-lint: Tactical path corner breadcrumb radius in world units.
                            facing: seg.x.atan2(seg.z),
                            role: TacticalRingRole::PathBreadcrumb,
                            color: RING_COLOR_BREADCRUMB,
                            opacity: 0.72,
                            phase: pulse,
                            priority: 12,
                        });
                    }
                    prev = wp;
                }
            }
        }

        if let Some(order_pos) = self.active_move_order {
            let waypoint_radius = 0.42 + 0.10 * pulse; // design-lint: Tactical move-waypoint pulsing ground ring radius in world units.
            rings.push(TacticalGroundRing {
                position: order_pos,
                radius: waypoint_radius,
                facing: 0.0,
                role: TacticalRingRole::MoveWaypoint,
                color: RING_COLOR_WAYPOINT,
                opacity: 0.72 + 0.24 * pulse,
                phase: pulse,
                priority: 40,
            });
        }

        rings.sort_by_key(|r| r.priority);
        rings
    }

    fn pick_member_index(
        &self,
        camera: &OrbitCamera,
        viewport_uv: [f32; 2],
        aspect: f32,
    ) -> Option<usize> {
        if !viewport_uv[0].is_finite()
            || !viewport_uv[1].is_finite()
            || !aspect.is_finite()
            || aspect <= 1e-4
        {
            return None;
        }
        let (origin, dir) = camera.ray(viewport_uv, aspect);
        if !origin.is_finite() || !dir.is_finite() || dir.length_squared() <= 1e-8 {
            return None;
        }
        let dir = dir.normalize();

        let mut best: Option<(usize, f32)> = None;
        for (idx, member) in self.members.iter().enumerate() {
            let pick_r = member.ring_radius.max(0.35);
            if let Some(t) =
                ray_vertical_cylinder(origin, dir, member.position, pick_r, DEFAULT_HERO_HEIGHT)
            {
                if best.is_none_or(|(_, best_t)| t < best_t) {
                    best = Some((idx, t));
                }
            }
        }
        best.map(|(idx, _)| idx)
    }
}

/// Building interior volume whose associated roof cubes fade away when heroes enter or are hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofCutawayVolume {
    /// Unique identifier for this building / cutaway volume.
    pub id: String,
    /// Minimum world-space `(x, y, z)` corner of the walkable interior footprint.
    pub interior_min: Vec3,
    /// Maximum world-space `(x, y, z)` corner of the walkable interior footprint.
    pub interior_max: Vec3,
    /// Indices in [`Scene3d::cubes`] belonging to this building's roof.
    pub roof_cube_indices: Vec<usize>,
    /// Target opacity when cut away (`0.0` for clean removal, or e.g. `0.12` for ghosted outline).
    pub cutaway_opacity: f32,
}

impl RoofCutawayVolume {
    /// Creates a roof cutaway volume with full clean cutaway (`cutaway_opacity = 0.0`).
    pub fn new(
        id: impl Into<String>,
        interior_min: Vec3,
        interior_max: Vec3,
        roof_cube_indices: Vec<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            interior_min: interior_min.min(interior_max),
            interior_max: interior_min.max(interior_max),
            roof_cube_indices,
            cutaway_opacity: 0.0,
        }
    }

    /// Returns `true` if `point` lies inside this volume's interior footprint bounds.
    pub fn contains(&self, point: Vec3) -> bool {
        let lo = self.interior_min.min(self.interior_max);
        let hi = self.interior_min.max(self.interior_max);
        point.x >= lo.x
            && point.x <= hi.x
            && point.y >= lo.y
            && point.y <= hi.y
            && point.z >= lo.z
            && point.z <= hi.z
    }
}

/// Live cutaway opacity state tracked per [`RoofCutawayVolume`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofCutawayState {
    /// Whether this roof is currently triggered to cut away.
    pub cut_away: bool,
    /// Current smoothed opacity in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Target opacity (`cutaway_opacity` when triggered, `1.0` when clear).
    pub target_opacity: f32,
}

impl Default for RoofCutawayState {
    fn default() -> Self {
        Self {
            cut_away: false,
            opacity: 1.0,
            target_opacity: 1.0,
        }
    }
}

/// Coordinates building roof cutaways and multi-point hero-occlusion prop fading on a [`Scene3d`].
#[derive(Clone, Debug)]
pub struct OcclusionFadeController {
    /// Registered building roof cutaway volumes.
    pub roof_volumes: Vec<RoofCutawayVolume>,
    /// Candidate foreground prop/tree/pillar indices in [`Scene3d::cubes`] eligible for hero-occlusion fade.
    pub occludable_cubes: Vec<usize>,
    /// Standing hero height (world units) used for multi-point visibility rays.
    pub hero_height: f32,
    /// Hero half-width (world units) used for shoulder/hip/knee lateral offsets.
    pub hero_half_width: f32,
    roof_states: HashMap<String, RoofCutawayState>,
    prop_opacities: HashMap<usize, f32>,
}

impl Default for OcclusionFadeController {
    fn default() -> Self {
        Self {
            roof_volumes: Vec::new(),
            occludable_cubes: Vec::new(),
            hero_height: DEFAULT_HERO_HEIGHT,
            hero_half_width: DEFAULT_HERO_HALF_WIDTH,
            roof_states: HashMap::new(),
            prop_opacities: HashMap::new(),
        }
    }
}

impl OcclusionFadeController {
    /// Registers a [`RoofCutawayVolume`] for automatic interior/sightline roof fading.
    pub fn add_roof_volume(&mut self, volume: RoofCutawayVolume) {
        self.roof_states.entry(volume.id.clone()).or_default();
        self.roof_volumes.push(volume);
    }

    /// Registers a cube index in [`Scene3d::cubes`] as an occludable foreground prop.
    pub fn add_occludable_cube(&mut self, cube_index: usize) {
        if !self.occludable_cubes.contains(&cube_index) {
            self.occludable_cubes.push(cube_index);
        }
    }

    /// Returns the tracked [`RoofCutawayState`] for `id`, if registered.
    pub fn roof_state(&self, id: &str) -> Option<RoofCutawayState> {
        self.roof_states.get(id).copied()
    }

    /// Returns `true` when the roof volume `id` is currently cut away.
    pub fn is_roof_cut_away(&self, id: &str) -> bool {
        self.roof_states.get(id).is_some_and(|s| s.cut_away)
    }

    /// Returns the current smoothed opacity (`0.0..=1.0`) of roof volume `id` (`1.0` if unknown).
    pub fn roof_opacity(&self, id: &str) -> f32 {
        self.roof_states.get(id).map_or(1.0, |s| s.opacity)
    }

    /// Returns the current smoothed opacity (`0.0..=1.0`) applied to `scene.cubes[cube_index]`.
    pub fn cube_opacity(&self, cube_index: usize) -> f32 {
        let mut opacity = self.prop_opacities.get(&cube_index).copied().unwrap_or(1.0);
        for vol in &self.roof_volumes {
            if vol.roof_cube_indices.contains(&cube_index) {
                opacity = opacity.min(self.roof_opacity(&vol.id));
            }
        }
        opacity
    }

    /// Evaluates interior roof cutaways and hero-occlusion rays, smoothly updates opacities,
    /// and writes the resulting opacities directly to `scene.cubes[idx].look.opacity`.
    pub fn step(
        &mut self,
        dt: f32,
        camera: &OrbitCamera,
        hero_positions: &[Vec3],
        scene: &mut Scene3d,
    ) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        let roof_alpha = damp_alpha(ROOF_CUTAWAY_RATE, dt);
        let prop_alpha = damp_alpha(HERO_OCCLUSION_RATE, dt);

        // Build per-hero multi-point sight rays from the camera (perspective or orthographic).
        let hero_rays: Vec<[(Vec3, Vec3, f32); HERO_BODY_PARTS.len()]> = hero_positions
            .iter()
            .copied()
            .filter(|p| p.is_finite())
            .map(|feet| build_hero_rays(camera, feet, self.hero_height, self.hero_half_width))
            .collect();

        // 1. Update building roof cutaway volumes.
        let mut touched_cubes: HashSet<usize> = HashSet::new();
        for vol in &self.roof_volumes {
            let hero_inside = hero_positions
                .iter()
                .copied()
                .filter(|p| p.is_finite())
                .any(|p| vol.contains(p));

            let ray_blocked_by_roof = !hero_inside
                && hero_rays.iter().any(|rays| {
                    vol.roof_cube_indices.iter().any(|&cube_idx| {
                        let Some(cube) = scene.cubes.get(cube_idx) else {
                            return false;
                        };
                        // Check head and upper torso rays against roof cubes.
                        rays.iter()
                            .take(3)
                            .any(|&(origin, dir, far)| ray_hits_cube(cube, origin, dir, far))
                    })
                });

            let cut_away = hero_inside || ray_blocked_by_roof;
            let target_opacity = if cut_away {
                vol.cutaway_opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };

            let state = self.roof_states.entry(vol.id.clone()).or_default();
            state.cut_away = cut_away;
            state.target_opacity = target_opacity;
            let next = state.opacity + (target_opacity - state.opacity) * roof_alpha;
            state.opacity = if (next - target_opacity).abs() < 1e-3 {
                target_opacity
            } else {
                next.clamp(0.0, 1.0)
            };

            for &idx in &vol.roof_cube_indices {
                touched_cubes.insert(idx);
            }
        }

        // 2. Evaluate hero-occlusion fades across candidate foreground props.
        let mut occluded_props: HashSet<usize> = HashSet::new();
        for rays in &hero_rays {
            let mut hero_part_mask = 0_u32;
            let mut cube_masks: Vec<(usize, u32)> = Vec::new();
            for &cube_idx in &self.occludable_cubes {
                let Some(cube) = scene.cubes.get(cube_idx) else {
                    continue;
                };
                let mut mask = 0_u32;
                for (bit, &(origin, dir, far)) in rays.iter().enumerate() {
                    if ray_hits_cube(cube, origin, dir, far) {
                        mask |= 1_u32 << bit;
                    }
                }
                if mask != 0 {
                    hero_part_mask |= mask;
                    cube_masks.push((cube_idx, mask));
                }
            }
            if hero_part_mask.count_ones() >= HERO_OCCLUSION_MIN_PARTS {
                for (cube_idx, _) in cube_masks {
                    occluded_props.insert(cube_idx);
                }
            }
        }

        let mut active_prop_indices: HashSet<usize> =
            self.occludable_cubes.iter().copied().collect();
        active_prop_indices.extend(self.prop_opacities.keys().copied());

        for cube_idx in active_prop_indices {
            let is_occluding = occluded_props.contains(&cube_idx);
            let target = if is_occluding {
                HERO_OCCLUSION_OPACITY
            } else {
                1.0
            };
            let prev = self.prop_opacities.get(&cube_idx).copied().unwrap_or(1.0);
            let next = prev + (target - prev) * prop_alpha;
            let final_op = if (next - target).abs() < 1e-3 {
                target
            } else {
                next.clamp(0.0, 1.0)
            };
            if final_op >= 0.999 && !is_occluding {
                self.prop_opacities.remove(&cube_idx);
            } else {
                self.prop_opacities.insert(cube_idx, final_op);
            }
            touched_cubes.insert(cube_idx);
        }

        // 3. Apply combined opacities to Scene3d::cubes.
        for cube_idx in touched_cubes {
            if let Some(cube) = scene.cubes.get_mut(cube_idx) {
                cube.look.opacity = self.cube_opacity(cube_idx);
            }
        }
    }
}

/// Unified CRPG tactical presentation facade combining [`TacticalCamera`], [`PartyController`],
/// and [`OcclusionFadeController`].
#[derive(Clone, Debug)]
pub struct TacticalPresentation {
    /// Dedicated orthographic / long-lens tactical camera.
    pub camera: TacticalCamera,
    /// Party selection, formation click-to-move, and ground ring controller.
    pub party: PartyController,
    /// Building roof cutaway and foreground hero-occlusion fade controller.
    pub occlusion: OcclusionFadeController,
    /// Accumulated presentation clock in seconds for ring pulse animations.
    pub elapsed_time: f32,
}

impl TacticalPresentation {
    /// Creates a new unified tactical presentation facade.
    pub fn new(
        camera: TacticalCamera,
        party: PartyController,
        occlusion: OcclusionFadeController,
    ) -> Self {
        Self {
            camera,
            party,
            occlusion,
            elapsed_time: 0.0,
        }
    }

    /// Steps party movement, camera controls, roof cutaways, and hero-occlusion fades in one call,
    /// applies the resulting camera, post-processing, and cube opacities onto `scene`, and returns
    /// the frame's sorted [`TacticalGroundRing`] markers.
    pub fn step_and_apply(
        &mut self,
        dt: f32,
        input: &TacticalCameraInput,
        terrain: Option<&Terrain>,
        scene: &mut Scene3d,
    ) -> Vec<TacticalGroundRing> {
        if dt.is_finite() && dt > 0.0 {
            self.elapsed_time += dt;
        }
        self.party.step(dt, terrain);
        let allies = self.party.all_ally_positions();
        self.camera.step(dt, input, terrain, &allies);

        let orbit = self.camera.to_orbit_camera();
        scene.camera = orbit;
        scene.post = self.camera.to_post_process();

        self.occlusion.step(dt, &orbit, &allies, scene);
        self.party.ground_rings(self.elapsed_time)
    }

    /// Convenience wrapper issuing a click-to-move command using the current camera projection.
    pub fn click_to_move(
        &mut self,
        viewport_uv: [f32; 2],
        aspect: f32,
        terrain: Option<&Terrain>,
        navmesh: Option<&NavMesh>,
    ) -> Option<Vec3> {
        let orbit = self.camera.to_orbit_camera();
        self.party
            .click_to_move(&orbit, viewport_uv, aspect, terrain, navmesh)
    }

    /// Convenience wrapper performing unit selection using the current camera projection.
    pub fn select_at_screen(
        &mut self,
        viewport_uv: [f32; 2],
        aspect: f32,
        additive: bool,
    ) -> Option<u32> {
        let orbit = self.camera.to_orbit_camera();
        self.party
            .select_at_screen(&orbit, viewport_uv, aspect, additive)
    }
}

/// Computes an exponential damping interpolation factor `1 - e^(-rate * dt)`.
#[inline]
fn damp_alpha(rate: f32, dt: f32) -> f32 {
    if !rate.is_finite() || rate <= 0.0 || !dt.is_finite() || dt <= 0.0 {
        return 1.0;
    }
    (1.0 - (-rate * dt).exp()).clamp(0.0, 1.0)
}

/// Wraps an angle in radians into `(-PI, PI]`.
#[inline]
fn wrap_angle(angle: f32) -> f32 {
    let mut a = (angle + PI).rem_euclid(TAU) - PI;
    if a <= -PI {
        a += TAU;
    }
    a
}

/// Clamps an XZ coordinate pair against `[min, max]` bounds.
#[inline]
fn clamp_xz(p: Vec2, bounds_min: [f32; 2], bounds_max: [f32; 2]) -> Vec2 {
    let min_x = bounds_min[0].min(bounds_max[0]);
    let max_x = bounds_min[0].max(bounds_max[0]);
    let min_z = bounds_min[1].min(bounds_max[1]);
    let max_z = bounds_min[1].max(bounds_max[1]);
    Vec2::new(p.x.clamp(min_x, max_x), p.y.clamp(min_z, max_z))
}

/// Computes the `[t_enter, t_exit]` interval where ray `(origin, dir)` overlaps an XZ rectangle.
fn ray_xz_box(
    origin: Vec3,
    dir: Vec3,
    min_x: f32,
    max_x: f32,
    min_z: f32,
    max_z: f32,
) -> Option<(f32, f32)> {
    let mut t_min = f32::NEG_INFINITY;
    let mut t_max = f32::INFINITY;

    for (o, d, lo, hi) in [
        (origin.x, dir.x, min_x, max_x),
        (origin.z, dir.z, min_z, max_z),
    ] {
        if d.abs() < 1e-8 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (lo - o) * inv;
            let mut t1 = (hi - o) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_min > t_max {
                return None;
            }
        }
    }
    Some((t_min, t_max))
}

/// Intersects ray `(origin, dir)` against an upright vertical cylinder with base `base`,
/// radius `radius`, and height `height`. Returns the nearest non-negative hit distance.
fn ray_vertical_cylinder(
    origin: Vec3,
    dir: Vec3,
    base: Vec3,
    radius: f32,
    height: f32,
) -> Option<f32> {
    let r = radius.max(1e-4);
    let h = height.max(1e-4);
    let rel = origin - base;
    let mut best: Option<f32> = None;

    // Cylinder curved side wall in XZ.
    let a = dir.x * dir.x + dir.z * dir.z;
    if a > 1e-8 {
        let b = 2.0 * (rel.x * dir.x + rel.z * dir.z);
        let c = rel.x * rel.x + rel.z * rel.z - r * r;
        let disc = b * b - 4.0 * a * c;
        if disc >= 0.0 {
            let sqrt_d = disc.sqrt();
            let inv_2a = 0.5 / a;
            for t in [(-b - sqrt_d) * inv_2a, (-b + sqrt_d) * inv_2a] {
                if t >= 0.0 {
                    let y = rel.y + dir.y * t;
                    if (0.0..=h).contains(&y) && best.is_none_or(|b_t| t < b_t) {
                        best = Some(t);
                    }
                }
            }
        }
    }

    // Bottom and top caps.
    if dir.y.abs() > 1e-8 {
        for cap_y in [0.0, h] {
            let t = (cap_y - rel.y) / dir.y;
            if t >= 0.0 {
                let x = rel.x + dir.x * t;
                let z = rel.z + dir.z * t;
                if x * x + z * z <= r * r && best.is_none_or(|b_t| t < b_t) {
                    best = Some(t);
                }
            }
        }
    }

    best
}

/// Builds the 7 camera-to-hero visibility rays for a hero standing at `feet`.
fn build_hero_rays(
    camera: &OrbitCamera,
    feet: Vec3,
    hero_height: f32,
    hero_half_width: f32,
) -> [(Vec3, Vec3, f32); HERO_BODY_PARTS.len()] {
    let eye = camera.eye();
    let tall = hero_height.max(0.2);
    let half_w = hero_half_width.max(0.05);
    let is_ortho = camera
        .ortho_height
        .is_some_and(|h| h.is_finite() && h > 1e-3);

    if is_ortho {
        let forward = (camera.target - eye).normalize_or_zero();
        let dir = if forward.length_squared() > 1e-6 {
            forward
        } else {
            Vec3::NEG_Y
        };
        let mut side = Vec3::Y.cross(-dir);
        if side.length_squared() <= 1e-6 {
            side = Vec3::X;
        }
        let side = side.normalize() * half_w;
        HERO_BODY_PARTS.map(|(aside, up)| {
            let pt = feet + side * aside + Vec3::Y * (tall * up);
            let span = (pt - eye).dot(dir).max(camera.distance).max(half_w + 0.1);
            let origin = pt - dir * span;
            let far = (span - half_w).max(0.0);
            (origin, dir, far)
        })
    } else {
        let mut side = Vec3::Y.cross(eye - feet);
        if side.length_squared() <= 1e-6 {
            side = Vec3::X;
        }
        let side = side.normalize() * half_w;
        HERO_BODY_PARTS.map(|(aside, up)| {
            let pt = feet + side * aside + Vec3::Y * (tall * up);
            let delta = pt - eye;
            let dist = delta.length();
            let dir = if dist > 1e-6 {
                delta / dist
            } else {
                Vec3::NEG_Z
            };
            let far = (dist - half_w).max(0.0);
            (eye, dir, far)
        })
    }
}

/// Tests whether ray `(origin, dir)` hits `cube` strictly before `max_dist`.
fn ray_hits_cube(cube: &Cube, origin: Vec3, dir: Vec3, max_dist: f32) -> bool {
    if max_dist <= 1e-4 || cube.scale.min_element() <= 1e-5 || matches!(cube.shape, Shape::Bone) {
        return false;
    }
    let inv = cube.model().inverse();
    // Unnormalized local step keeps parametric `t` directly in world units.
    let start = inv.transform_point3(origin);
    let step = inv.transform_vector3(dir);

    match &cube.shape {
        Shape::Bone => false,
        Shape::Cube | Shape::Made(_) => ray_aabb_local(start, step, Vec3::splat(0.5))
            .is_some_and(|(t0, t1)| t1 > 0.0 && t0.max(0.0) < max_dist),
        Shape::Sphere => {
            let speed = step.length_squared();
            if speed <= 1e-10 {
                return false;
            }
            let nearest = -start.dot(step) / speed;
            let room = 0.25 - (start + step * nearest).length_squared();
            if room < 0.0 {
                return false;
            }
            let half_chord = (room / speed).sqrt();
            let t0 = nearest - half_chord;
            let t1 = nearest + half_chord;
            t1 > 0.0 && t0.max(0.0) < max_dist
        }
        Shape::Cylinder => ray_vertical_cylinder(start, step, Vec3::new(0.0, -0.5, 0.0), 0.5, 1.0)
            .is_some_and(|t| t < max_dist),
        Shape::Plane => {
            if step.y.abs() < 1e-8 {
                return false;
            }
            let t = -start.y / step.y;
            if t <= 0.0 || t >= max_dist {
                return false;
            }
            let p = start + step * t;
            p.x.abs() <= 0.5 && p.z.abs() <= 0.5
        }
    }
}

/// Slab intersection against a local-space AABB `[-half, +half]`.
fn ray_aabb_local(start: Vec3, step: Vec3, half: Vec3) -> Option<(f32, f32)> {
    let mut t_min = f32::NEG_INFINITY;
    let mut t_max = f32::INFINITY;
    for axis in 0..3 {
        let o = start[axis];
        let d = step[axis];
        let h = half[axis];
        if d.abs() < 1e-8 {
            if o < -h || o > h {
                return None;
            }
        } else {
            let inv_d = 1.0 / d;
            let mut t0 = (-h - o) * inv_d;
            let mut t1 = (h - o) * inv_d;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_min > t_max {
                return None;
            }
        }
    }
    Some((t_min, t_max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_motion::NavObstacle;

    fn sloped_terrain() -> Terrain {
        let res = 33_u32;
        let size = 40.0_f32;
        let half = size * 0.5;
        let mut heights = Vec::with_capacity((res * res) as usize);
        for iz in 0..res {
            let z = -half + (iz as f32 / (res - 1) as f32) * size;
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * size;
                // Smooth diagonal hill + gentle ramp for deterministic slope testing.
                let hill = 3.2 * (-(x * x + z * z) / 80.0).exp();
                let ramp = 0.12 * x - 0.08 * z + 1.0;
                heights.push(hill + ramp);
            }
        }
        Terrain {
            size,
            resolution: res,
            height_scale: 5.0,
            heights: Some(heights),
            ..Terrain::default()
        }
    }

    #[test]
    fn tactical_camera_edge_pan_bounds_and_lens_switching() {
        let config = TacticalCameraConfig {
            world_bounds_min: [-20.0, -20.0],
            world_bounds_max: [20.0, 20.0],
            edge_margin_px: 24.0,
            edge_pan_speed: 12.0,
            smoothing: 20.0,
            ..TacticalCameraConfig::default()
        };
        let mut cam = TacticalCamera::new(Vec3::ZERO, TacticalLensMode::orthographic(), config);
        cam.set_angles(0.0, 0.85);

        // Safe interior must return exact [0.0, 0.0].
        assert_eq!(
            cam.edge_pan_vector([640.0, 360.0], [1280.0, 720.0]),
            [0.0, 0.0]
        );
        assert_eq!(
            cam.edge_pan_vector([24.0, 24.0], [1280.0, 720.0]),
            [0.0, 0.0]
        );

        // Inside right & top borders triggers positive right and positive forward pan.
        let right_edge = cam.edge_pan_vector([1279.0, 360.0], [1280.0, 720.0]);
        assert!(right_edge[0] > 0.9 && right_edge[1].abs() < 1e-5);
        let top_edge = cam.edge_pan_vector([640.0, 0.0], [1280.0, 720.0]);
        assert!(top_edge[1] > 0.99 && top_edge[0].abs() < 1e-5);

        // Stepping with right-edge push at yaw = 0 moves target in +X and clamps to world bounds.
        let input = TacticalCameraInput {
            cursor_px: Some([1279.0, 360.0]),
            viewport_px: [1280.0, 720.0],
            edge_pan_enabled: true,
            ..TacticalCameraInput::default()
        };
        for _ in 0..120 {
            cam.step(0.05, &input, None, &[]);
        }
        assert!(cam.target().x > 19.5 && cam.target().x <= 20.0);

        // Verify Orthographic -> LongLens preserves perceived framing height.
        let ortho_orbit = cam.to_orbit_camera();
        assert!(ortho_orbit.ortho_height.is_some());
        let ortho_h = ortho_orbit.ortho_height.unwrap();

        cam.set_lens_mode(TacticalLensMode::long_lens());
        let persp_orbit = cam.to_orbit_camera();
        assert!(persp_orbit.ortho_height.is_none());
        let persp_visible_h = 2.0 * persp_orbit.distance * (persp_orbit.fov_y * 0.5).tan();
        assert!(
            (persp_visible_h - ortho_h).abs() < 1e-3,
            "expected preserved framing scale {ortho_h}, got {persp_visible_h}"
        );

        // PostProcess DoF focus distance must match camera distance to ground target.
        let post = cam.to_post_process();
        assert!((post.dof_focus_distance - persp_orbit.distance).abs() < 1e-4);
        assert!(post.dof_aperture > 0.0);
    }

    #[test]
    fn tactical_camera_frames_spread_party_and_breaks_follow_on_manual_pan() {
        let mut cam = TacticalCamera::new(
            Vec3::ZERO,
            TacticalLensMode::long_lens(),
            TacticalCameraConfig::default(),
        );
        let initial_zoom = cam.zoom();
        let spread_party = [
            Vec3::new(-12.0, 0.0, -6.0),
            Vec3::new(12.0, 0.0, 6.0),
            Vec3::new(0.0, 0.0, 8.0),
        ];
        cam.frame_party(&spread_party);
        assert!(cam.follow_party);
        assert!((cam.target().x - 0.0).abs() < 1e-3);
        assert!((cam.target().z - 1.0).abs() < 1e-3);
        assert!(
            cam.zoom() > initial_zoom,
            "spread party should expand camera zoom from {initial_zoom}, got {}",
            cam.zoom()
        );

        // Manual WASD pan disengages party follow.
        let pan_input = TacticalCameraInput {
            pan_axes: [1.0, 0.0],
            ..TacticalCameraInput::default()
        };
        cam.step(0.1, &pan_input, None, &spread_party);
        assert!(!cam.follow_party);

        // Recenter re-engages follow.
        let recenter = TacticalCameraInput {
            recenter_on_party: true,
            ..TacticalCameraInput::default()
        };
        cam.step(0.1, &recenter, None, &spread_party);
        assert!(cam.follow_party);
    }

    #[test]
    fn pick_terrain_hits_sloped_heightfield_in_ortho_and_long_lens() {
        let terrain = sloped_terrain();
        let focus_x = 3.5_f32;
        let focus_z = -2.0_f32;
        let focus_y = terrain.height_at(focus_x, focus_z);
        let focus = Vec3::new(focus_x, focus_y, focus_z);

        for lens in [
            TacticalLensMode::orthographic(),
            TacticalLensMode::long_lens(),
        ] {
            let cam = TacticalCamera::new(focus, lens, TacticalCameraConfig::default());
            let orbit = cam.to_orbit_camera();

            // Center viewport pick must land on the exact terrain focus point.
            let center_hit =
                pick_terrain(&orbit, [0.5, 0.5], 16.0 / 9.0, Some(&terrain), 0.0).unwrap();
            assert!(center_hit.hit_terrain);
            assert!(
                (center_hit.point - focus).length() < 0.02,
                "lens={lens:?} center hit {:?} vs focus {:?}",
                center_hit.point,
                focus
            );
            let expected_normal = terrain.normal_at(center_hit.point.x, center_hit.point.z);
            assert!((center_hit.normal - expected_normal).length() < 1e-4);

            // Off-center sloped pick must also lie accurately on the heightfield surface.
            let off_hit =
                pick_terrain(&orbit, [0.68, 0.36], 16.0 / 9.0, Some(&terrain), 0.0).unwrap();
            assert!(off_hit.hit_terrain);
            let sampled_h = terrain.height_at(off_hit.point.x, off_hit.point.z);
            assert!(
                (off_hit.point.y - sampled_h).abs() < 1e-3,
                "lens={lens:?} off-center pick y={} vs height_at={sampled_h}",
                off_hit.point.y
            );
        }

        // Fallback plane pick when terrain is None.
        let cam = TacticalCamera::new(
            Vec3::new(0.0, 2.0, 0.0),
            TacticalLensMode::long_lens(),
            TacticalCameraConfig::default(),
        );
        let fallback = pick_terrain(&cam.to_orbit_camera(), [0.5, 0.5], 1.5, None, 2.0).unwrap();
        assert!(!fallback.hit_terrain);
        assert!((fallback.point.y - 2.0).abs() < 1e-4);
        assert_eq!(fallback.normal, Vec3::Y);
    }

    #[test]
    fn formation_slots_are_distinct_rotated_and_grounded() {
        let terrain = sloped_terrain();
        let center = Vec3::new(2.0, terrain.height_at(2.0, -1.0), -1.0);
        let forward = Vec2::new(1.0, 1.0).normalize();
        let kinds = [
            FormationKind::Diamond,
            FormationKind::Line,
            FormationKind::Wedge,
            FormationKind::TwoByTwo,
            FormationKind::Circle,
        ];

        let mut all_sets = Vec::new();
        for kind in kinds {
            let slots = compute_formation_slots(center, forward, 4, kind, 2.0, Some(&terrain));
            assert_eq!(slots.len(), 4);
            // Every slot is distinct and accurately grounded onto the heightfield.
            for i in 0..slots.len() {
                let h = terrain.height_at(slots[i].x, slots[i].z);
                assert!((slots[i].y - h).abs() < 1e-4);
                for j in (i + 1)..slots.len() {
                    assert!(
                        slots[i].distance(slots[j]) > 0.5,
                        "formation {kind:?} slots {i} and {j} overlapped"
                    );
                }
            }
            all_sets.push((kind, slots));
        }

        // Every pair of formation kinds produces a measurably distinct geometry.
        for i in 0..all_sets.len() {
            for j in (i + 1)..all_sets.len() {
                let max_diff = all_sets[i]
                    .1
                    .iter()
                    .zip(&all_sets[j].1)
                    .map(|(a, b)| a.distance(*b))
                    .fold(0.0_f32, f32::max);
                assert!(
                    max_diff > 0.15,
                    "formations {:?} and {:?} were not distinct (max_diff={max_diff})",
                    all_sets[i].0,
                    all_sets[j].0
                );
            }
        }
    }

    #[test]
    fn party_click_to_move_navmesh_pathing_and_ground_rings() {
        let obstacle = NavObstacle::new(Vec3::new(-1.0, 0.0, -3.0), Vec3::new(1.0, 2.5, 3.0));
        let navmesh = NavMesh::from_grid([-12.0, -12.0], [12.0, 12.0], 1.0, 0.0, &[obstacle]);

        let mut party = PartyController::new(vec![
            PartyMember::ally(1, "Vanguard", Vec3::new(-5.0, 0.0, 0.0)),
            PartyMember::ally(2, "Arcanist", Vec3::new(-6.2, 0.0, 0.8)),
            PartyMember::hostile(99, "Goblin", Vec3::new(9.0, 0.0, 4.0)),
        ]);
        party.members[1].selected = true;

        // Aim tactical camera directly at destination (5, 0, 0) on the far side of the wall obstacle.
        let cam = TacticalCamera::new(
            Vec3::new(5.0, 0.0, 0.0),
            TacticalLensMode::long_lens(),
            TacticalCameraConfig::default(),
        );
        let orbit = cam.to_orbit_camera();

        let dest = party
            .click_to_move(&orbit, [0.5, 0.5], 16.0 / 9.0, None, Some(&navmesh))
            .expect("click_to_move should hit ground");
        assert!((dest.x - 5.0).abs() < 0.1 && dest.z.abs() < 0.1);
        assert!(party.active_move_order.is_some());

        // Path should route around the wall obstacle (multiple waypoints, not straight through x=0,z=0).
        assert!(
            party.members[0].waypoints.len() >= 2,
            "expected multi-waypoint detour around obstacle, got {:?}",
            party.members[0].waypoints
        );

        // Ground rings should include SelectedAlly, Hostile, MoveWaypoint, and PathBreadcrumb.
        let rings = party.ground_rings(0.5);
        assert!(rings
            .iter()
            .any(|r| r.role == TacticalRingRole::SelectedAlly));
        assert!(rings.iter().any(|r| r.role == TacticalRingRole::Hostile));
        assert!(rings
            .iter()
            .any(|r| r.role == TacticalRingRole::MoveWaypoint));
        assert!(rings
            .iter()
            .any(|r| r.role == TacticalRingRole::PathBreadcrumb));

        // Step until arrival.
        for _ in 0..240 {
            party.step(0.05, None);
        }
        assert!(party.active_move_order.is_none());
        assert!(party.members[0].waypoints.is_empty());
        assert!(party.members[1].waypoints.is_empty());
        assert!(
            party.members[0].position.distance(dest) < 2.5,
            "vanguard did not reach destination: {:?}",
            party.members[0].position
        );
    }

    #[test]
    fn occlusion_controller_roof_cutaway_and_pillar_hero_fade() {
        let mut scene = Scene3d::default();
        // Cube 0: cottage wall (must remain opaque).
        scene.cubes.push(Cube {
            position: Vec3::new(-3.0, 1.5, 0.0),
            scale: Vec3::new(0.4, 3.0, 6.0),
            ..Cube::default()
        });
        // Cube 1: cottage roof (should fade toward 0.0 when hero enters cottage interior).
        scene.cubes.push(Cube {
            position: Vec3::new(0.0, 3.2, 0.0),
            scale: Vec3::new(6.4, 0.4, 6.4),
            ..Cube::default()
        });
        // Cube 2: foreground stone pillar directly between camera and outdoor hero at (10, 0, 0).
        scene.cubes.push(Cube {
            position: Vec3::new(10.0, 1.5, 4.0),
            scale: Vec3::new(1.4, 3.0, 1.4),
            ..Cube::default()
        });
        // Cube 3: distant unrelated pillar (must remain opaque).
        scene.cubes.push(Cube {
            position: Vec3::new(-18.0, 1.5, -18.0),
            scale: Vec3::new(1.4, 3.0, 1.4),
            ..Cube::default()
        });

        let mut occlusion = OcclusionFadeController::default();
        occlusion.add_roof_volume(RoofCutawayVolume::new(
            "cottage",
            Vec3::new(-3.0, -0.5, -3.0),
            Vec3::new(3.0, 3.0, 3.0),
            vec![1],
        ));
        occlusion.add_occludable_cube(2);
        occlusion.add_occludable_cube(3);

        // Camera looking from +Z toward origin/outdoor hero.
        let camera = OrbitCamera {
            target: Vec3::new(10.0, 0.8, 0.0),
            yaw: 0.0,
            pitch: 0.35,
            distance: 14.0,
            fov_y: 24.0_f32.to_radians(),
            fit: 0.0,
            ortho_height: None,
        };

        // Hero 1 inside cottage, Hero 2 outdoors behind pillar (cube 2).
        let heroes_inside = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        for _ in 0..40 {
            occlusion.step(0.05, &camera, &heroes_inside, &mut scene);
        }

        assert!(occlusion.is_roof_cut_away("cottage"));
        assert!(
            occlusion.roof_opacity("cottage") < 0.02,
            "roof should cut away to ~0.0, got {}",
            occlusion.roof_opacity("cottage")
        );
        assert!(
            (scene.cubes[0].look.opacity - 1.0).abs() < 1e-4,
            "wall must stay opaque"
        );
        assert!(
            scene.cubes[1].look.opacity < 0.02,
            "roof cube must fade out"
        );
        assert!(
            (scene.cubes[2].look.opacity - HERO_OCCLUSION_OPACITY).abs() < 0.03,
            "occluding pillar should fade to {HERO_OCCLUSION_OPACITY}, got {}",
            scene.cubes[2].look.opacity
        );
        assert!(
            (scene.cubes[3].look.opacity - 1.0).abs() < 1e-4,
            "non-occluding pillar must stay opaque"
        );

        // Hero 1 steps outside cottage; roof should smoothly restore to 1.0.
        let heroes_outside = [Vec3::new(0.0, 0.0, 8.0), Vec3::new(10.0, 0.0, 0.0)];
        for _ in 0..40 {
            occlusion.step(0.05, &camera, &heroes_outside, &mut scene);
        }
        assert!(!occlusion.is_roof_cut_away("cottage"));
        assert!(
            (occlusion.roof_opacity("cottage") - 1.0).abs() < 0.02,
            "roof should restore to 1.0, got {}",
            occlusion.roof_opacity("cottage")
        );
        assert!((scene.cubes[1].look.opacity - 1.0).abs() < 0.02);
    }

    #[test]
    fn tactical_presentation_facade_end_to_end() {
        let terrain = sloped_terrain();
        let start = Vec3::new(0.0, terrain.height_at(0.0, 0.0), 0.0);
        let camera = TacticalCamera::new(
            start,
            TacticalLensMode::long_lens(),
            TacticalCameraConfig::default(),
        );
        let party = PartyController::new(vec![PartyMember::ally(1, "Ranger", start)]);
        let occlusion = OcclusionFadeController::default();

        let mut presentation = TacticalPresentation::new(camera, party, occlusion);
        let mut scene = Scene3d::default();
        let input = TacticalCameraInput {
            recenter_on_party: true,
            ..TacticalCameraInput::default()
        };

        let rings = presentation.step_and_apply(0.05, &input, Some(&terrain), &mut scene);
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].role, TacticalRingRole::SelectedAlly);
        assert!(scene.camera.ortho_height.is_none());
        assert!((scene.post.dof_focus_distance - scene.camera.distance).abs() < 1e-4);
    }

    #[test]
    fn party_select_at_screen_supports_exclusive_additive_and_hostile_picking() {
        let mut party = PartyController::new(vec![
            PartyMember::ally(10, "Paladin", Vec3::new(0.0, 0.0, 0.0)),
            PartyMember::ally(20, "Rogue", Vec3::new(4.0, 0.0, 0.0)),
            PartyMember::hostile(30, "Bandit", Vec3::new(-4.0, 0.0, 0.0)),
        ]);
        party.members[0].selected = true;
        party.members[1].selected = false;

        // Aim camera straight at Rogue at (4, 0.8, 0).
        let mut cam = TacticalCamera::new(
            Vec3::new(4.0, 0.8, 0.0),
            TacticalLensMode::orthographic(),
            TacticalCameraConfig::default(),
        );
        cam.set_angles(0.0, 0.6);

        // Additive click selects Rogue while keeping Paladin selected.
        let picked = party.select_at_screen(&cam.to_orbit_camera(), [0.5, 0.5], 16.0 / 9.0, true);
        assert_eq!(picked, Some(20));
        assert!(party.members[0].selected && party.members[1].selected);

        // Exclusive click selects only Rogue.
        let picked_excl =
            party.select_at_screen(&cam.to_orbit_camera(), [0.5, 0.5], 16.0 / 9.0, false);
        assert_eq!(picked_excl, Some(20));
        assert!(!party.members[0].selected && party.members[1].selected);

        // Clicking a hostile returns its id without breaking ally selection.
        let mut cam_hostile = TacticalCamera::new(
            Vec3::new(-4.0, 0.8, 0.0),
            TacticalLensMode::orthographic(),
            TacticalCameraConfig::default(),
        );
        cam_hostile.set_angles(0.0, 0.6);
        let picked_hostile = party.select_at_screen(
            &cam_hostile.to_orbit_camera(),
            [0.5, 0.5],
            16.0 / 9.0,
            false,
        );
        assert_eq!(picked_hostile, Some(30));
        assert!(!party.members[2].selected);
        assert!(party.members[1].selected);
    }

    #[test]
    fn occlusion_controller_fades_pillar_in_orthographic_projection() {
        let mut scene = Scene3d::default();
        // Pillar standing directly along +Z in front of an off-center hero in ortho view.
        scene.cubes.push(Cube {
            position: Vec3::new(6.0, 1.5, 3.0),
            scale: Vec3::new(1.5, 3.0, 1.5),
            ..Cube::default()
        });
        let mut occlusion = OcclusionFadeController::default();
        occlusion.add_occludable_cube(0);

        let ortho_cam = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.4,
            distance: 35.0,
            fov_y: 24.0_f32.to_radians(),
            fit: 0.0,
            ortho_height: Some(16.0),
        };
        let hero = [Vec3::new(6.0, 0.0, 0.0)];
        for _ in 0..40 {
            occlusion.step(0.05, &ortho_cam, &hero, &mut scene);
        }
        assert!(
            (scene.cubes[0].look.opacity - HERO_OCCLUSION_OPACITY).abs() < 0.03,
            "ortho pillar should fade to {HERO_OCCLUSION_OPACITY}, got {}",
            scene.cubes[0].look.opacity
        );
    }
}
