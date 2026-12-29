//! Interactive RNDR Material Studio binary with headless `--snap` Vulkan
//! screenshot export.

use std::path::PathBuf;

use rndr_pipeline_ui::{MaterialPreset, MaterialStudioApp, PreviewChannel, DEFAULT_LIGHT_YAW_DEG};
use rndr_render::run;

const DEFAULT_SNAP_WIDTH: u32 = 1440;
const DEFAULT_SNAP_HEIGHT: u32 = 900;

struct CliOptions {
    snap: Option<PathBuf>,
    width: u32,
    height: u32,
    preset: MaterialPreset,
    channel: PreviewChannel,
    light_yaw: f32,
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
            eprintln!("rndr_pipeline_ui --snap failed: {err}");
            std::process::exit(1);
        }
        return;
    }

    let studio = MaterialStudioApp::new(opts.preset)
        .with_channel(opts.channel)
        .with_light_yaw(opts.light_yaw);

    run(studio.into_app());
}

fn print_usage() {
    eprintln!(
        "\
RNDR Material Studio — interactive PBR material node editor & live shaderball preview

USAGE:
    rndr_pipeline_ui [OPTIONS]

OPTIONS:
    --snap <OUT.PNG>     Render a headless studio screenshot to <OUT.PNG> (requires --features export)
    --preset <NAME>      Material preset: robot | creature | cloth (default: robot)
    --channel <NAME>     Preview channel: lit | albedo | metallic | roughness | curvature | ao | normal | height
    --width <PX>         Snapshot width in pixels (default: 1440)
    --height <PX>        Snapshot height in pixels (default: 900)
    --light-yaw <DEG>    Studio key light azimuth in degrees (default: 34)
    -h, --help           Show this help message

KEYBOARD SHORTCUTS (LIVE WINDOW):
    1 / 2 / 3            Switch material preset (Robot Armor / Creature Hide / Woven Cloth)
    Tab                  Cycle preview channel (Lit / Albedo / Metal / Rough / Curv / AO / Normal / Height)
    Up / Down            Select previous / next layer in stack
    Space                Toggle selected layer on / off
    [ / ]                Decrease / increase selected layer opacity by 10%
    Left / Right         Rotate studio key light azimuth -15° / +15°"
    );
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut args = std::env::args().skip(1);
    let mut snap: Option<PathBuf> = None;
    let mut width = DEFAULT_SNAP_WIDTH;
    let mut height = DEFAULT_SNAP_HEIGHT;
    let mut preset = MaterialPreset::WornRobotArmor;
    let mut channel = PreviewChannel::Lit;
    let mut light_yaw = DEFAULT_LIGHT_YAW_DEG;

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
            "--preset" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--preset requires a preset name".to_string())?;
                preset = MaterialPreset::from_slug(&value).ok_or_else(|| {
                    format!("unknown --preset '{value}' (expected: robot, creature, cloth)")
                })?;
            }
            "--channel" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--channel requires a channel name".to_string())?;
                channel = PreviewChannel::from_slug(&value).ok_or_else(|| {
                    format!(
                        "unknown --channel '{value}' (expected: lit, albedo, metallic, roughness, curvature, ao, normal, height)"
                    )
                })?;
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
            "--light-yaw" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--light-yaw requires a numeric degree value".to_string())?;
                let parsed: f32 = value
                    .parse()
                    .map_err(|_| format!("invalid --light-yaw value: {value}"))?;
                if !parsed.is_finite() {
                    return Err("--light-yaw must be finite".to_string());
                }
                light_yaw = parsed;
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
        preset,
        channel,
        light_yaw,
    }))
}

#[cfg(feature = "export")]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    use std::fs;

    use rndr_paint::frame_with_snapshot_frame;
    use rndr_pipeline_ui::{
        spawn_material_studio, MaterialStudioCommand, MaterialStudioPlugin, MaterialStudioState,
    };
    use rndr_render::sequence::CaptureApp;
    use rndr_render::{encode_png, Exporter};

    let mut capture = CaptureApp::new(opts.width, opts.height, 1.0)
        .map_err(|err| format!("failed to initialize headless capture app: {err}"))?;

    capture.app.add_plugin(MaterialStudioPlugin);
    let _entities = spawn_material_studio(capture.app.world_mut(), opts.preset);

    if let Some(state) = capture
        .app
        .world_mut()
        .resource_mut::<MaterialStudioState>()
    {
        if opts.channel != PreviewChannel::Lit {
            state.apply(MaterialStudioCommand::SelectChannel(opts.channel));
        }
        let yaw_delta = opts.light_yaw - state.light_yaw_deg;
        if yaw_delta.abs() > 1e-3 {
            state.apply(MaterialStudioCommand::RotateLight(yaw_delta));
        }
    }

    // Run update pass so any channel/light changes render & upload to GPU ImageStore.
    capture.app.update();

    let mut exporter = Exporter::new().map_err(|err| format!("GPU exporter init failed: {err}"))?;
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, opts.width, opts.height, 1.0)
    });
    let image =
        rendered.map_err(|err| format!("offscreen material studio render failed: {err}"))?;
    let png = encode_png(&image).map_err(|err| format!("PNG encode failed: {err}"))?;

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create output directory: {err}"))?;
    }
    fs::write(out_path, png)
        .map_err(|err| format!("failed to write {}: {err}", out_path.display()))?;

    println!(
        "Saved {}x{} material studio snapshot (preset={}, channel={}, light={:+.0}°) -> {}",
        opts.width,
        opts.height,
        opts.preset.label(),
        opts.channel.label(),
        opts.light_yaw,
        out_path.display()
    );
    Ok(())
}

#[cfg(not(feature = "export"))]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    Err(format!(
        "headless --snap ({}x{}, preset={}, channel={} -> {}) requires the `export` feature.\nRun: cargo run -p rndr_pipeline_ui --features export -- --snap {}",
        opts.width,
        opts.height,
        opts.preset.slug(),
        opts.channel.slug(),
        out_path.display(),
        out_path.display()
    ))
}
