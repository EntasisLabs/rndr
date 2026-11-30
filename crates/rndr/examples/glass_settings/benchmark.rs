//! Submit-only diagnostic: no ordinary pixel readback and no native timing claim.
use super::*;
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut exporter = rndr::Exporter::new()?;
    println!("adapter={} CPU encode+submit timings; 60 warmup/240 measured; no readback; target reused; GPU timestamps not collected (CPU-only probe)",exporter.adapter_name());
    for scale in [1., 2.] {
        for clustered in [false, true] {
            for count in [0, 1, 4, 16] {
                let mut app = App::new();
                let w = app.world_mut();
                w.insert_resource(Viewport::new(760., 940.));
                let root = w.spawn((
                    Layout {
                        width: Size::Px(760.),
                        height: Size::Px(940.),
                        ..Layout::column()
                    },
                    Color::rgb(0.4, 0.55, 0.7),
                ));
                let state: rndr::SharedOpticalScene = Default::default();
                if count > 0 {
                    let shapes = (0..count)
                        .map(|i| {
                            let (x, y, width, height) = if clustered {
                                (
                                    100. + (i % 4) as f32 * 120.,
                                    180. + (i / 4) as f32 * 140.,
                                    180.,
                                    170.,
                                )
                            } else {
                                (
                                    45. + (i % 4) as f32 * 180.,
                                    65. + (i / 4) as f32 * 210.,
                                    90.,
                                    60.,
                                )
                            };
                            GlassSurface::new(x, y, width, height, 20.)
                        })
                        .collect();
                    let mut shader = rndr::OpticalMaterialEffect::new(shapes);
                    shader.state = state.clone();
                    let mut effects = rndr::GpuEffects::new();
                    effects.insert(1, shader);
                    w.insert_resource(effects);
                    let effect = absolute(
                        w,
                        root,
                        Rect {
                            x: 0.,
                            y: 0.,
                            w: 760.,
                            h: 940.,
                        },
                    );
                    w.insert(
                        effect,
                        EffectSlot::new(1)
                            .with_backdrop()
                            .with_data([0.55, 0., 1., 1.]),
                    );
                }
                app.update();
                let frame = rndr_paint::frame(&mut app);
                let width = (760. * scale) as u32;
                let height = (940. * scale) as u32;
                for _ in 0..60 {
                    exporter.submit_frame(Some(app.world()), &frame, width, height, scale)?;
                }
                exporter.wait_submitted()?;
                let before = state.lock().unwrap().stats.clone();
                let mut times = Vec::new();
                for i in 0..240 {
                    let t = std::time::Instant::now();
                    exporter.submit_frame(Some(app.world()), &frame, width, height, scale)?;
                    times.push(t.elapsed().as_secs_f64() * 1000.);
                    if i % 16 == 15 {
                        exporter.wait_submitted()?;
                    }
                }
                exporter.wait_submitted()?;
                times.sort_by(f64::total_cmp);
                let after = state.lock().unwrap().stats.clone();
                let copies = if count > 0 { 1u64 } else { 0 };
                let bytes = copies * u64::from(width) * u64::from(height) * 4;
                assert_eq!(after.scratch_created, before.scratch_created);
                assert_eq!(after.uniform_created, before.uniform_created);
                assert_eq!(after.pipelines_created, before.pipelines_created);
                println!("participants={count} coverage={} scale={scale} p50_ms={:.4} p95_ms={:.4} derived_backdrop_copies_per_frame={copies} derived_bytes_per_frame={bytes} actual_draws={} actual_scratch_created={} actual_scratch_reused={} actual_uniform_created={} actual_pipeline_created={} actual_blur_pixels_per_frame={} derived_scratch_bytes={} readbacks=0",if clustered{"clustered"}else{"sparse"},times[119],times[227],after.draws-before.draws,after.scratch_created-before.scratch_created,after.scratch_reused-before.scratch_reused,after.uniform_created-before.uniform_created,after.pipelines_created-before.pipelines_created,(after.blur_pixels-before.blur_pixels)/240,if count>0 {u64::from(width)*u64::from(height)*8}else{0});
            }
        }
    }
    Ok(())
}
