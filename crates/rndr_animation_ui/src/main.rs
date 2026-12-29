//! Interactive RNDR Animation Studio binary with headless `--snap` screenshot support.

use std::path::PathBuf;

use rndr_animation_ui::{PostFxPreset, StudioApp};
use rndr_render::run;

const DEFAULT_SNAP_WIDTH: u32 = 1440;
const DEFAULT_SNAP_HEIGHT: u32 = 900;
const DEFAULT_SNAP_FRAME: f64 = 33.0;

struct CliOptions {
    snap: Option<PathBuf>,
    width: u32,
    height: u32,
    frame: Option<f64>,
    onion: Option<bool>,
    skeleton: Option<bool>,
    reduced_motion: bool,
    preset: PostFxPreset,
}

fn main() {
    let opts = match parse_args() {
        Ok(Some(opts)) => opts,
        Ok(None) => return,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            std::process::exit(2);
        }
    };

    if let Some(ref out_path) = opts.snap {
        if let Err(err) = run_snap(out_path, &opts) {
            eprintln!("rndr_animation_ui --snap failed: {err}");
            std::process::exit(1);
        }
        return;
    }

    let mut studio = StudioApp::demo()
        .with_onion_skin(opts.onion.unwrap_or(false))
        .with_skeleton_debug(opts.skeleton.unwrap_or(false))
        .with_reduced_motion(opts.reduced_motion)
        .with_post_fx_preset(opts.preset);

    if let Some(frame) = opts.frame {
        studio = studio.with_initial_frame(frame).with_paused(true);
    }

    run(studio.into_app());
}

fn print_usage() {
    eprintln!(
        "\
RNDR Animation Studio — interactive anime cutscene workstation

USAGE:
    rndr_animation_ui [OPTIONS]

OPTIONS:
    --snap <OUT.PNG>     Render a headless studio screenshot to <OUT.PNG> (requires --features export)
    --width <PX>         Snapshot width in pixels (default: 1440)
    --height <PX>        Snapshot height in pixels (default: 900)
    --frame <F>          Seek to global frame <F> (default: 33 for --snap, 0 for live)
    --onion              Enable animator onion-skin ghost overlays (default on in --snap)
    --no-onion           Disable onion-skin overlays
    --skeleton           Enable skeleton bone & IK debug overlay (default on in --snap)
    --no-skeleton        Disable skeleton debug overlay
    --reduced-motion     Enable reduced-motion accessibility mode
    --preset <NAME>      GPU Post-FX look: track | clean | cinema | sakuga | shockwave | halftone
    -h, --help           Show this help message

KEYBOARD SHORTCUTS (LIVE WINDOW):
    Space                Play / Pause
    Left / Right         Step -1 / +1 frame
    Shift+Left / Right   Jump previous / next shot
    O / K / M / L        Toggle Onion Skin / Skeleton IK / Reduced Motion / Loop
    R / P / 1..9         Restart / Cycle Post-FX Preset / Jump to shot 1..9"
    );
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut args = std::env::args().skip(1);
    let mut snap: Option<PathBuf> = None;
    let mut width = DEFAULT_SNAP_WIDTH;
    let mut height = DEFAULT_SNAP_HEIGHT;
    let mut frame: Option<f64> = None;
    let mut onion: Option<bool> = None;
    let mut skeleton: Option<bool> = None;
    let mut reduced_motion = false;
    let mut preset = PostFxPreset::AuthorTrack;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--snap" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--snap requires an output PNG file path".to_string())?;
                snap = Some(PathBuf::from(value));
            }
            "--width" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--width requires a positive integer".to_string())?;
                let parsed: u32 = value
                    .parse()
                    .map_err(|_| format!("invalid --width value: {value}"))?;
                if parsed == 0 {
                    return Err("--width must be greater than 0".to_string());
                }
                width = parsed;
            }
            "--height" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--height requires a positive integer".to_string())?;
                let parsed: u32 = value
                    .parse()
                    .map_err(|_| format!("invalid --height value: {value}"))?;
                if parsed == 0 {
                    return Err("--height must be greater than 0".to_string());
                }
                height = parsed;
            }
            "--frame" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--frame requires a numeric frame index".to_string())?;
                let parsed: f64 = value
                    .parse()
                    .map_err(|_| format!("invalid --frame value: {value}"))?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err("--frame must be a finite non-negative number".to_string());
                }
                frame = Some(parsed);
            }
            "--onion" => {
                onion = Some(true);
            }
            "--no-onion" => {
                onion = Some(false);
            }
            "--skeleton" => {
                skeleton = Some(true);
            }
            "--no-skeleton" => {
                skeleton = Some(false);
            }
            "--reduced-motion" => {
                reduced_motion = true;
            }
            "--preset" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--preset requires a preset name".to_string())?;
                preset = PostFxPreset::from_slug(&value).ok_or_else(|| {
                    format!(
                        "unknown --preset '{value}' (expected: track, clean, cinema, sakuga, shockwave, halftone)"
                    )
                })?;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    Ok(Some(CliOptions {
        snap,
        width,
        height,
        frame,
        onion,
        skeleton,
        reduced_motion,
        preset,
    }))
}

#[cfg(feature = "export")]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    use std::fs;
    use std::sync::Arc;

    use rndr_animation_ui::{
        build_demo_cutscene, spawn_studio, StudioCommand, StudioPlugin, StudioState,
    };
    use rndr_core::{publish_system_appearance, SystemAppearance};
    use rndr_paint::frame_with_snapshot_frame;
    use rndr_render::sequence::CaptureApp;
    use rndr_render::{encode_png, Exporter};

    let target_frame = opts.frame.unwrap_or(DEFAULT_SNAP_FRAME);
    let enable_onion = opts.onion.unwrap_or(true);
    let enable_skeleton = opts.skeleton.unwrap_or(true);

    let mut capture = CaptureApp::new(opts.width, opts.height, 1.0)
        .map_err(|err| format!("failed to initialize headless capture app: {err}"))?;

    if opts.reduced_motion {
        publish_system_appearance(
            capture.app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
    }

    capture.app.add_plugin(StudioPlugin);
    let _entities = spawn_studio(capture.app.world_mut(), Arc::new(build_demo_cutscene()));

    if let Some(state) = capture.app.world_mut().resource_mut::<StudioState>() {
        if enable_onion && !state.onion_skin {
            state.apply(StudioCommand::ToggleOnionSkin);
        }
        if enable_skeleton && !state.skeleton_debug {
            state.apply(StudioCommand::ToggleSkeletonDebug);
        }
        if opts.reduced_motion && !state.reduced_motion {
            state.apply(StudioCommand::ToggleReducedMotion);
        }
        if opts.preset != PostFxPreset::AuthorTrack {
            state.apply(StudioCommand::SelectPostFxPreset(opts.preset));
        }
        state.apply(StudioCommand::SeekFrame(target_frame));
        state.apply(StudioCommand::Pause);
    }

    // Settle layout & synced GPU effect child rects before final offscreen capture.
    capture.app.update();

    let mut exporter = Exporter::new().map_err(|err| format!("GPU exporter init failed: {err}"))?;
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, opts.width, opts.height, 1.0)
    });
    let image = rendered.map_err(|err| format!("offscreen studio render failed: {err}"))?;
    let png = encode_png(&image).map_err(|err| format!("PNG encode failed: {err}"))?;

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create output directory: {err}"))?;
    }
    fs::write(out_path, png)
        .map_err(|err| format!("failed to write {}: {err}", out_path.display()))?;

    println!(
        "Saved {}x{} studio snapshot at frame {:.1} (onion={}, skeleton={}, preset={}) -> {}",
        opts.width,
        opts.height,
        target_frame,
        enable_onion,
        enable_skeleton,
        opts.preset.label(),
        out_path.display()
    );
    Ok(())
}

#[cfg(not(feature = "export"))]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    let target_frame = opts.frame.unwrap_or(DEFAULT_SNAP_FRAME);
    Err(format!(
        "headless --snap ({}x{} @ frame {:.1} -> {}) requires the `export` feature.\nRun: cargo run -p rndr_animation_ui --features export -- --snap {}",
        opts.width,
        opts.height,
        target_frame,
        out_path.display(),
        out_path.display()
    ))
}
