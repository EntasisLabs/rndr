//! One-call deterministic headless cutscene export (`export` feature).
//!
//! Renders [`Cutscene`] frames through [`rndr_render::sequence::CaptureApp`]
//! and [`rndr_render::Exporter`] with both [`AnimationPlugin`] and (by default)
//! [`AnimationGpuPlugin`] active, producing RGBA images, storyboard keyframe
//! PNGs, numbered PNG sequences, or H.264 MP4 videos via
//! [`rndr_render::sequence::FfmpegPipe`].

use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rndr_core::{publish_system_appearance, Entity, SystemAppearance};
use rndr_paint::frame_with_snapshot_frame;
use rndr_render::sequence::{
    CaptureApp, FfmpegPipe, FrameSequence, FrameSink, PngSequence, SequenceError,
};
use rndr_render::{encode_png, ExportError, Exporter, RgbaImage};

use crate::cue::FiredCue;
use crate::director::Cutscene;
use crate::gpu::AnimationGpuPlugin;
use crate::stage::{AnimationPlugin, AnimationStage};

/// Configuration for headless deterministic cutscene export.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutsceneExportConfig {
    /// Output width in physical pixels (default `1280`).
    pub width: u32,
    /// Output height in physical pixels (default `720`).
    pub height: u32,
    /// Physical pixels per logical point (default `1.0`).
    pub scale: f32,
    /// Optional frames-per-second override; when `None`, uses [`Cutscene::frame_rate`].
    pub fps_override: Option<f64>,
    /// Optional total frame count override; when `None`, uses `cutscene.total_frames().max(1)`.
    pub frame_count: Option<u64>,
    /// Whether to publish [`SystemAppearance::reduced_motion`] as `true` (default `false`).
    pub reduced_motion: bool,
    /// Whether to install [`AnimationGpuPlugin`] alongside [`AnimationPlugin`] (default `true`).
    pub enable_gpu_fx: bool,
}

impl Default for CutsceneExportConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            scale: 1.0,
            fps_override: None,
            frame_count: None,
            reduced_motion: false,
            enable_gpu_fx: true,
        }
    }
}

impl CutsceneExportConfig {
    /// Create a configuration with `width` by `height` physical pixels and default settings.
    #[inline]
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            scale: 1.0,
            fps_override: None,
            frame_count: None,
            reduced_motion: false,
            enable_gpu_fx: true,
        }
    }

    /// Set the physical-pixels-per-logical-point [`Self::scale`].
    #[inline]
    pub const fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Override the export frame rate in frames per second.
    #[inline]
    pub const fn with_fps(mut self, fps: f64) -> Self {
        self.fps_override = Some(fps);
        self
    }

    /// Override the number of frames rendered by sequence and video exports.
    #[inline]
    pub const fn with_frame_count(mut self, frames: u64) -> Self {
        self.frame_count = Some(frames);
        self
    }

    /// Enable or disable [`SystemAppearance::reduced_motion`] during export.
    #[inline]
    pub const fn with_reduced_motion(mut self, reduced_motion: bool) -> Self {
        self.reduced_motion = reduced_motion;
        self
    }

    /// Enable or disable [`AnimationGpuPlugin`] WGSL VFX and post-FX passes.
    #[inline]
    pub const fn with_gpu_fx(mut self, enable_gpu_fx: bool) -> Self {
        self.enable_gpu_fx = enable_gpu_fx;
        self
    }

    fn validate_dimensions(&self) -> Result<(), CutsceneExportError> {
        if self.width == 0 || self.height == 0 {
            return Err(CutsceneExportError::InvalidConfig(format!(
                "export dimensions must be non-zero (got {}x{})",
                self.width, self.height
            )));
        }
        if !self.scale.is_finite() || self.scale <= 0.0 {
            return Err(CutsceneExportError::InvalidConfig(format!(
                "export scale must be finite and positive (got {})",
                self.scale
            )));
        }
        Ok(())
    }

    fn resolve_fps(&self, cutscene: &Cutscene) -> Result<f64, CutsceneExportError> {
        let fps = self
            .fps_override
            .unwrap_or_else(|| cutscene.frame_rate.fps());
        if !fps.is_finite() || fps <= 0.0 {
            return Err(CutsceneExportError::InvalidConfig(format!(
                "export fps must be finite and positive (got {fps})"
            )));
        }
        Ok(fps)
    }

    fn resolve_frame_count(&self, cutscene: &Cutscene) -> Result<u64, CutsceneExportError> {
        let frames = self
            .frame_count
            .unwrap_or_else(|| cutscene.total_frames().max(1));
        if frames == 0 {
            return Err(CutsceneExportError::InvalidConfig(
                "export frame_count must be at least 1".into(),
            ));
        }
        Ok(frames)
    }
}

/// Summary returned by cutscene keyframe, PNG sequence, and MP4 export calls.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportReport {
    /// Number of frames rendered and written.
    pub frames_rendered: u64,
    /// Output width in physical pixels.
    pub width: u32,
    /// Output height in physical pixels.
    pub height: u32,
    /// Frames per second used for the export.
    pub fps: f64,
    /// Chronological [`FiredCue`]s emitted across the exported frames.
    pub cues_fired: Vec<FiredCue>,
}

/// Errors returned by headless cutscene export functions.
#[derive(Debug)]
pub enum CutsceneExportError {
    /// One or more export configuration or frame parameters were invalid.
    InvalidConfig(String),
    /// Headless GPU rendering or PNG encoding failed.
    Export(ExportError),
    /// Deterministic frame sequence or encoder pipe failed.
    Sequence(SequenceError),
    /// Filesystem I/O failed while creating directories or writing files.
    Io(std::io::Error),
}

impl fmt::Display for CutsceneExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(msg) => write!(f, "invalid cutscene export config: {msg}"),
            Self::Export(err) => write!(f, "cutscene GPU export failed: {err}"),
            Self::Sequence(err) => write!(f, "cutscene frame sequence failed: {err}"),
            Self::Io(err) => write!(f, "cutscene export I/O failed: {err}"),
        }
    }
}

impl std::error::Error for CutsceneExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidConfig(_) => None,
            Self::Export(err) => Some(err),
            Self::Sequence(err) => Some(err),
            Self::Io(err) => Some(err),
        }
    }
}

impl From<ExportError> for CutsceneExportError {
    fn from(err: ExportError) -> Self {
        Self::Export(err)
    }
}

impl From<SequenceError> for CutsceneExportError {
    fn from(err: SequenceError) -> Self {
        Self::Sequence(err)
    }
}

impl From<std::io::Error> for CutsceneExportError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

fn setup_capture(
    cutscene: Arc<Cutscene>,
    config: &CutsceneExportConfig,
) -> Result<(CaptureApp, Entity), CutsceneExportError> {
    let mut capture = CaptureApp::new(config.width, config.height, config.scale)?;
    if config.reduced_motion {
        publish_system_appearance(
            capture.app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
    }
    capture.app.add_plugin(AnimationPlugin);
    if config.enable_gpu_fx {
        capture.app.add_plugin(AnimationGpuPlugin);
    }
    let entity = AnimationStage::spawn(capture.app.world_mut(), cutscene);
    Ok((capture, entity))
}

fn render_sought_frame(
    capture: &mut CaptureApp,
    entity: Entity,
    exporter: &mut Exporter,
    frame: f64,
    config: &CutsceneExportConfig,
) -> Result<RgbaImage, CutsceneExportError> {
    if let Some(stage) = capture.app.world_mut().get_mut::<AnimationStage>(entity) {
        stage.player_mut().pause();
        stage.player_mut().seek_frame(frame);
        stage.sync_fx_params(config.reduced_motion);
    }
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(
            Some(world),
            painted,
            config.width,
            config.height,
            config.scale,
        )
    });
    Ok(rendered?)
}

fn run_sequence<S: FrameSink>(
    cutscene: Arc<Cutscene>,
    config: &CutsceneExportConfig,
    fps: f64,
    frame_count: u64,
    sink: &mut S,
) -> Result<ExportReport, CutsceneExportError> {
    let (mut capture, entity) = setup_capture(cutscene, config)?;
    let mut exporter = Exporter::new()?;
    let sequence = FrameSequence::new(fps, config.width, config.height, config.scale)?
        .with_max_substep(Duration::ZERO);

    let mut cues_fired = Vec::new();
    sequence.render(
        &mut capture,
        &mut exporter,
        frame_count,
        sink,
        |_index, _time, app| {
            if let Some(stage) = app.world_mut().get_mut::<AnimationStage>(entity) {
                cues_fired.extend(stage.take_cues());
            }
        },
    )?;
    if let Some(stage) = capture.app.world_mut().get_mut::<AnimationStage>(entity) {
        cues_fired.extend(stage.take_cues());
    }

    Ok(ExportReport {
        frames_rendered: frame_count,
        width: config.width,
        height: config.height,
        fps,
        cues_fired,
    })
}

/// Render a single sought cutscene `frame` to an 8-bit [`RgbaImage`].
///
/// Spawns a headless [`CaptureApp`] with [`AnimationPlugin`] (plus
/// [`AnimationGpuPlugin`] when [`CutsceneExportConfig::enable_gpu_fx`] is
/// `true`), seeks directly to `frame`, and renders through [`Exporter`].
pub fn render_frame_rgba(
    cutscene: Arc<Cutscene>,
    frame: f64,
    config: &CutsceneExportConfig,
) -> Result<RgbaImage, CutsceneExportError> {
    config.validate_dimensions()?;
    if !frame.is_finite() {
        return Err(CutsceneExportError::InvalidConfig(format!(
            "frame index must be finite (got {frame})"
        )));
    }
    let (mut capture, entity) = setup_capture(cutscene, config)?;
    let mut exporter = Exporter::new()?;
    render_sought_frame(&mut capture, entity, &mut exporter, frame, config)
}

/// Export a list of `(filename, frame)` storyboard keyframes as PNG files in `out_dir`.
///
/// Reuses one [`CaptureApp`] and one [`Exporter`] across all keyframes so GPU
/// pipelines stay compiled. Appends `.png` to any keyframe filename that does
/// not already end with `.png`.
pub fn export_keyframes(
    cutscene: Arc<Cutscene>,
    keyframes: &[(&str, f64)],
    out_dir: impl AsRef<Path>,
    config: &CutsceneExportConfig,
) -> Result<ExportReport, CutsceneExportError> {
    config.validate_dimensions()?;
    let fps = config.resolve_fps(&cutscene)?;
    for &(name, frame) in keyframes {
        if name.is_empty() {
            return Err(CutsceneExportError::InvalidConfig(
                "keyframe filename must not be empty".into(),
            ));
        }
        if !frame.is_finite() {
            return Err(CutsceneExportError::InvalidConfig(format!(
                "keyframe '{name}' has non-finite frame index ({frame})"
            )));
        }
    }

    let out_dir = out_dir.as_ref();
    fs::create_dir_all(out_dir)?;

    if keyframes.is_empty() {
        return Ok(ExportReport {
            frames_rendered: 0,
            width: config.width,
            height: config.height,
            fps,
            cues_fired: Vec::new(),
        });
    }

    let (mut capture, entity) = setup_capture(cutscene, config)?;
    let mut exporter = Exporter::new()?;

    for &(name, frame) in keyframes {
        let image = render_sought_frame(&mut capture, entity, &mut exporter, frame, config)?;
        let png = encode_png(&image)?;
        let file_name = if name.ends_with(".png") {
            name.to_string()
        } else {
            format!("{name}.png")
        };
        fs::write(out_dir.join(file_name), png)?;
    }

    Ok(ExportReport {
        frames_rendered: keyframes.len() as u64,
        width: config.width,
        height: config.height,
        fps,
        cues_fired: Vec::new(),
    })
}

/// Export a deterministic numbered PNG sequence into `out_dir` matching `pattern`.
///
/// `pattern` must follow [`PngSequence::new`] rules (for example
/// `"frame_{index:04}.png"`). All [`FiredCue`]s emitted across the exported
/// frames are collected in [`ExportReport::cues_fired`].
pub fn export_png_sequence(
    cutscene: Arc<Cutscene>,
    out_dir: impl AsRef<Path>,
    pattern: &str,
    config: &CutsceneExportConfig,
) -> Result<ExportReport, CutsceneExportError> {
    config.validate_dimensions()?;
    let fps = config.resolve_fps(&cutscene)?;
    let frame_count = config.resolve_frame_count(&cutscene)?;

    let mut sink = PngSequence::new(out_dir.as_ref().to_path_buf(), pattern)?;
    run_sequence(cutscene, config, fps, frame_count, &mut sink)
}

/// Export a deterministic H.264 MP4 movie to `out_path` via [`FfmpegPipe`].
///
/// Creates parent directories of `out_path` if needed. Requires `ffmpeg` on
/// `PATH` (or standard Homebrew/MacPorts locations) and even output dimensions.
/// All [`FiredCue`]s emitted across the exported frames are collected in
/// [`ExportReport::cues_fired`].
pub fn export_mp4(
    cutscene: Arc<Cutscene>,
    out_path: impl AsRef<Path>,
    config: &CutsceneExportConfig,
) -> Result<ExportReport, CutsceneExportError> {
    config.validate_dimensions()?;
    let fps = config.resolve_fps(&cutscene)?;
    let frame_count = config.resolve_frame_count(&cutscene)?;

    let out_path = out_path.as_ref();
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let mut pipe = FfmpegPipe::new(out_path, config.width, config.height, fps)?;
    run_sequence(cutscene, config, fps, frame_count, &mut pipe)
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;
    use crate::director::Shot;
    use crate::timing::FrameRate;

    fn tiny_cutscene() -> Arc<Cutscene> {
        Arc::new(
            Cutscene::new("config_test")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(Shot::new("s0", 6)),
        )
    }

    #[test]
    fn config_defaults_and_builders_match_contract() {
        let def = CutsceneExportConfig::default();
        assert_eq!(def.width, 1280);
        assert_eq!(def.height, 720);
        assert_eq!(def.scale, 1.0);
        assert_eq!(def.fps_override, None);
        assert_eq!(def.frame_count, None);
        assert!(!def.reduced_motion);
        assert!(def.enable_gpu_fx);

        let custom = CutsceneExportConfig::new(640, 360)
            .with_scale(2.0)
            .with_fps(30.0)
            .with_frame_count(12)
            .with_reduced_motion(true)
            .with_gpu_fx(false);
        assert_eq!(custom.width, 640);
        assert_eq!(custom.height, 360);
        assert_eq!(custom.scale, 2.0);
        assert_eq!(custom.fps_override, Some(30.0));
        assert_eq!(custom.frame_count, Some(12));
        assert!(custom.reduced_motion);
        assert!(!custom.enable_gpu_fx);
    }

    #[test]
    fn invalid_configs_fail_fast_with_invalid_config_error() {
        let cutscene = tiny_cutscene();

        let bad_dims = CutsceneExportConfig::new(0, 180);
        assert!(matches!(
            render_frame_rgba(Arc::clone(&cutscene), 0.0, &bad_dims),
            Err(CutsceneExportError::InvalidConfig(_))
        ));

        let bad_scale = CutsceneExportConfig::new(320, 180).with_scale(f32::NAN);
        assert!(matches!(
            render_frame_rgba(Arc::clone(&cutscene), 0.0, &bad_scale),
            Err(CutsceneExportError::InvalidConfig(_))
        ));

        let ok_cfg = CutsceneExportConfig::new(320, 180);
        assert!(matches!(
            render_frame_rgba(Arc::clone(&cutscene), f64::INFINITY, &ok_cfg),
            Err(CutsceneExportError::InvalidConfig(_))
        ));

        let zero_frames = CutsceneExportConfig::new(320, 180).with_frame_count(0);
        assert!(matches!(
            export_png_sequence(
                Arc::clone(&cutscene),
                std::env::temp_dir(),
                "f_{index:04}.png",
                &zero_frames
            ),
            Err(CutsceneExportError::InvalidConfig(_))
        ));

        let bad_fps = CutsceneExportConfig::new(320, 180).with_fps(-24.0);
        assert!(matches!(
            export_keyframes(
                Arc::clone(&cutscene),
                &[("a", 0.0)],
                std::env::temp_dir(),
                &bad_fps
            ),
            Err(CutsceneExportError::InvalidConfig(_))
        ));
    }

    #[test]
    fn error_conversions_display_and_source_work() {
        let e_cfg = CutsceneExportError::InvalidConfig("bad".into());
        assert!(e_cfg.to_string().contains("bad"));
        assert!(e_cfg.source().is_none());

        let e_exp: CutsceneExportError = ExportError::Empty.into();
        assert!(matches!(e_exp, CutsceneExportError::Export(_)));
        assert!(e_exp.source().is_some());

        let e_seq: CutsceneExportError = SequenceError::InvalidFps.into();
        assert!(matches!(e_seq, CutsceneExportError::Sequence(_)));
        assert!(e_seq.source().is_some());

        let e_io: CutsceneExportError = std::io::Error::other("disk").into();
        assert!(matches!(e_io, CutsceneExportError::Io(_)));
        assert!(e_io.source().is_some());
    }
}
