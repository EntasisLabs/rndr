//! Interactive RNDR Material Studio & 3D Finish Review binary with headless
//! `--snap` Vulkan screenshot export.

use std::path::PathBuf;

use rndr_pipeline_ui::{
    MaterialPreset, MaterialStudioApp, PreviewChannel, StudioLayoutMode, DEFAULT_LIGHT_YAW_DEG,
    DEFAULT_VIEWPORT_YAW_DEG,
};
use rndr_render::run;

const DEFAULT_SNAP_WIDTH: u32 = 1440;
const DEFAULT_SNAP_HEIGHT: u32 = 900;

struct CliOptions {
    snap: Option<PathBuf>,
    width: u32,
    height: u32,
    mode: StudioLayoutMode,
    preset: MaterialPreset,
    channel: PreviewChannel,
    patina: Option<f32>,
    viewport_yaw: f32,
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

    let mut studio = MaterialStudioApp::new_with_mode(opts.preset, opts.mode)
        .with_channel(opts.channel)
        .with_light_yaw(opts.light_yaw)
        .with_viewport_yaw(opts.viewport_yaw);

    if let Some(patina) = opts.patina {
        studio = studio.with_patina_strength(patina);
    }

    run(studio.into_app());
}

fn print_usage() {
    eprintln!(
        "\
RNDR Material Studio & 3D Finish Review — interactive PBR node editor, shaderball & 3D look-dev

USAGE:
    rndr_pipeline_ui [OPTIONS]

OPTIONS:
    --mode <MODE>        Workspace mode: studio | finish-review (default: studio)
    --preset <NAME>      Material preset: axle | brute | robot | creature | cloth
    --patina <0..100>    Optional patina strength override in percent (0 = Base Finish, 65 = Aged)
    --yaw <DEG>          3D Finish Review viewport orbit azimuth in degrees (default: 32)
    --channel <NAME>     Node Studio preview channel: lit | albedo | metallic | roughness | curvature | ao | normal | height
    --light-yaw <DEG>    Shaderball studio key light azimuth in degrees (default: 34)
    --snap <OUT.PNG>     Render a headless Vulkan studio screenshot to <OUT.PNG> (requires --features export)
    --width <PX>         Snapshot width in pixels (default: 1440)
    --height <PX>        Snapshot height in pixels (default: 900)
    -h, --help           Show this help message

KEYBOARD SHORTCUTS (LIVE WINDOW):
    1..5                 Switch preset (AXLE_07 / Brute / Robot / Creature / Cloth)
    M                    Toggle 3D Finish Review <-> Node Studio layout
    B / A                Base Finish (0% patina) / Aged Finish (65% patina)
    - / +                Decrease / increase patina strength by 15%
    Tab                  Cycle preview channel (Node Studio)
    Up / Down            Select previous / next finish layer
    Space                Toggle selected layer on / off
    [ / ]                Decrease / increase selected layer opacity by 10%
    Left / Right         Orbit 3D viewport (Finish Review) or rotate key light (Node Studio)"
    );
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut args = std::env::args().skip(1);
    let mut snap: Option<PathBuf> = None;
    let mut width = DEFAULT_SNAP_WIDTH;
    let mut height = DEFAULT_SNAP_HEIGHT;
    let mut mode = StudioLayoutMode::NodeStudio;
    let mut preset_opt: Option<MaterialPreset> = None;
    let mut channel = PreviewChannel::Lit;
    let mut patina: Option<f32> = None;
    let mut viewport_yaw = DEFAULT_VIEWPORT_YAW_DEG;
    let mut light_yaw = DEFAULT_LIGHT_YAW_DEG;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--mode" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--mode requires a mode name".to_string())?;
                mode = StudioLayoutMode::from_slug(&value).ok_or_else(|| {
                    format!("unknown --mode '{value}' (expected: studio, finish-review)")
                })?;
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
                let parsed = MaterialPreset::from_slug(&value).ok_or_else(|| {
                    format!(
                        "unknown --preset '{value}' (expected: axle, brute, robot, creature, cloth)"
                    )
                })?;
                preset_opt = Some(parsed);
            }
            "--patina" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--patina requires a percent value in 0..=100".to_string())?;
                let parsed: f32 = value
                    .parse()
                    .map_err(|_| format!("invalid --patina value: {value}"))?;
                if !parsed.is_finite() || !(0.0..=100.0).contains(&parsed) {
                    return Err("--patina must be between 0 and 100".to_string());
                }
                patina = Some(parsed / 100.0);
            }
            "--yaw" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--yaw requires a numeric degree value".to_string())?;
                let parsed: f32 = value
                    .parse()
                    .map_err(|_| format!("invalid --yaw value: {value}"))?;
                if !parsed.is_finite() {
                    return Err("--yaw must be finite".to_string());
                }
                viewport_yaw = parsed;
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

    let preset = preset_opt.unwrap_or(match mode {
        StudioLayoutMode::FinishReview3d => MaterialPreset::CobaltAxleMech,
        StudioLayoutMode::NodeStudio => MaterialPreset::WornRobotArmor,
    });

    Ok(Some(CliOptions {
        snap,
        width,
        height,
        mode,
        preset,
        channel,
        patina,
        viewport_yaw,
        light_yaw,
    }))
}

#[cfg(feature = "export")]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    use std::fs;

    use rndr_paint::frame_with_snapshot_frame;
    use rndr_pipeline_ui::{
        spawn_material_studio_with_mode, MaterialStudioCommand, MaterialStudioPlugin,
        MaterialStudioState,
    };
    use rndr_render::sequence::CaptureApp;
    use rndr_render::{encode_png, Exporter};

    let mut capture = CaptureApp::new(opts.width, opts.height, 1.0)
        .map_err(|err| format!("failed to initialize headless capture app: {err}"))?;

    capture.app.add_plugin(MaterialStudioPlugin);
    let _entities =
        spawn_material_studio_with_mode(capture.app.world_mut(), opts.preset, opts.mode);

    if let Some(state) = capture
        .app
        .world_mut()
        .resource_mut::<MaterialStudioState>()
    {
        if opts.channel != PreviewChannel::Lit {
            state.apply(MaterialStudioCommand::SelectChannel(opts.channel));
        }
        if let Some(patina) = opts.patina {
            state.apply(MaterialStudioCommand::SetPatinaStrength(patina));
        }
        let light_delta = opts.light_yaw - state.light_yaw_deg;
        if light_delta.abs() > 1e-3 {
            state.apply(MaterialStudioCommand::RotateLight(light_delta));
        }
        let yaw_delta = opts.viewport_yaw - state.viewport_yaw_deg;
        if yaw_delta.abs() > 1e-3 {
            state.apply(MaterialStudioCommand::OrbitViewport(yaw_delta));
        }
    }

    // Run update pass so patina/channel/yaw overrides rebake & hot-swap before Vulkan render.
    capture.app.update();

    let patina_pct = capture
        .app
        .world()
        .resource::<MaterialStudioState>()
        .map(|s| (s.stack.patina_strength * 100.0).round() as u32)
        .unwrap_or(100);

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
        "Saved {}x{} {} snapshot (preset={}, patina={}%, yaw={:+.0}°, channel={}) -> {}",
        opts.width,
        opts.height,
        opts.mode.label(),
        opts.preset.label(),
        patina_pct,
        opts.viewport_yaw,
        opts.channel.label(),
        out_path.display()
    );
    Ok(())
}

#[cfg(not(feature = "export"))]
fn run_snap(out_path: &std::path::Path, opts: &CliOptions) -> Result<(), String> {
    Err(format!(
        "headless --snap ({}x{}, mode={}, preset={} -> {}) requires the `export` feature.\nRun: cargo run -p rndr_pipeline_ui --features export -- --mode {} --preset {} --snap {}",
        opts.width,
        opts.height,
        opts.mode.slug(),
        opts.preset.slug(),
        out_path.display(),
        opts.mode.slug(),
        opts.preset.slug(),
        out_path.display()
    ))
}
