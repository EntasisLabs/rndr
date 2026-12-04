//! Render a display list into an RGBA image and encode it as PNG.
//!
//! The target is [`wgpu::TextureFormat::Rgba8UnormSrgb`] when that format can
//! be rendered, so an authored red channel reads back near 255. Paths use the
//! same multisampled layer as an on-screen frame. The output is capped at
//! [`EXPORT_MAX_SIDE`] pixels on a side and [`EXPORT_MAX_PIXELS`] in total.
//!
//! [`render_scene_rgba`] maps `rect` to the top-left of the image. The scene
//! camera is the on-screen view and is not applied: `rect` and `scale` are the
//! export camera. Device pixels are world units times `scale`.

use std::fmt;
use std::sync::{Mutex, MutexGuard};

use rndr_core::{text_engine, Rect, World};
use rndr_paint::{atlas_r8, Affine, Frame, Op, Placed, Scene, ATLAS_H, ATLAS_W};

use crate::images::{self, CpuImage};
use crate::scene::{choose_samples, SceneGpu};

/// Largest width or height [`render_frame_rgba`] will allocate.
pub const EXPORT_MAX_SIDE: u32 = 8192;

/// Largest `width * height` [`render_frame_rgba`] will allocate.
pub const EXPORT_MAX_PIXELS: u32 = 32_000_000;

/// Straight RGBA, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Why an export did not produce an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    /// The rounded size is empty, or `scale` is not a positive finite number.
    Empty,
    /// The rounded size exceeds [`EXPORT_MAX_SIDE`] or [`EXPORT_MAX_PIXELS`].
    TooLarge {
        /// Requested width in pixels.
        width: u32,
        /// Requested height in pixels.
        height: u32,
    },
    /// No graphics adapter was available.
    NoAdapter,
    /// The device rejected the target, or the readback did not map.
    Device,
    /// The PNG encoder rejected the buffer.
    Png,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "export size is empty"),
            Self::TooLarge { width, height } => {
                write!(f, "export {width}x{height} exceeds the size cap")
            }
            Self::NoAdapter => write!(f, "no graphics adapter"),
            Self::Device => write!(f, "export device or readback failed"),
            Self::Png => write!(f, "png encode failed"),
        }
    }
}

impl std::error::Error for ExportError {}

/// Headless renderer. Reuse one for several exports so pipelines stay compiled.
///
/// Lavapipe faults when several threads create, submit, and destroy wgpu
/// devices at the same time. Every headless export takes one process-wide
/// lock around device creation, submission, and destruction, and the queue is
/// drained before the device is dropped.
pub struct Exporter {
    inner: Option<ExporterGpu>,
}

/// Device resources. Drop order is declaration order: the scene and the atlas
/// textures go first, then the queue waits for idle, then the device, then
/// the instance.
struct ExporterGpu {
    scene: SceneGpu,
    submit_target: Option<([u32; 2], wgpu::Texture, wgpu::TextureView)>,
    format: wgpu::TextureFormat,
    name: String,
    coverage: wgpu::Texture,
    coverage_view: wgpu::TextureView,
    coverage_size: (u32, u32),
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    color_size: (u32, u32),
    color_format: wgpu::TextureFormat,
    /// Color target and readback buffer for the last exported size.
    /// Reused so a sequence does not allocate a texture and buffer per frame.
    readback: Option<Readback>,
    queue: wgpu::Queue,
    device: wgpu::Device,
    /// Kept alive for the device.
    _instance: wgpu::Instance,
}

/// Offscreen target plus the tightly staged readback buffer for one size.
struct Readback {
    size: [u32; 2],
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
}

fn headless_gpu_lock() -> MutexGuard<'static, ()> {
    static HEADLESS: Mutex<()> = Mutex::new(());
    HEADLESS.lock().unwrap_or_else(|err| err.into_inner())
}

impl Exporter {
    /// Open a device with no window. Fails with [`ExportError::NoAdapter`] when
    /// the process has no graphics adapter.
    pub fn new() -> Result<Self, ExportError> {
        let _guard = headless_gpu_lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: None,
            ..Default::default()
        }))
        .map_err(|_| ExportError::NoAdapter)?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("export"),
            ..Default::default()
        }))
        .map_err(|_| ExportError::Device)?;
        let format = export_format(&adapter);
        let samples = choose_samples(&adapter, format);
        let scene = SceneGpu::new(device.clone(), queue.clone(), format, samples);
        let color_format = if format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let (coverage, coverage_view) = atlas_texture(&device, 1, 1, wgpu::TextureFormat::R8Unorm);
        let (color_tex, color_view) = atlas_texture(&device, 1, 1, color_format);
        let name = adapter.get_info().name;
        Ok(Self {
            inner: Some(ExporterGpu {
                scene,
                submit_target: None,
                format,
                name,
                coverage,
                coverage_view,
                coverage_size: (1, 1),
                color_tex,
                color_view,
                color_size: (1, 1),
                color_format,
                readback: None,
                queue,
                device,
                _instance: instance,
            }),
        })
    }

    /// Adapter name, for a benchmark line.
    pub fn adapter_name(&self) -> &str {
        self.inner
            .as_ref()
            .map(|gpu| gpu.name.as_str())
            .unwrap_or("")
    }

    fn gpu(&mut self) -> &mut ExporterGpu {
        self.inner.as_mut().expect("exporter still open")
    }

    /// Draw `frame` at `scale` device pixels per logical point.
    ///
    /// `world` supplies decoded images and glyph atlases. Pass `None` for a
    /// frame that has neither. The CPU image copies are left in place.
    pub fn render_frame(
        &mut self,
        world: Option<&World>,
        frame: &Frame,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<RgbaImage, ExportError> {
        let _guard = headless_gpu_lock();
        check_size(width, height)?;
        if let Some(world) = world {
            self.sync_atlases(world);
        }
        let images = world.map(images::pending).unwrap_or_default();
        let budget = world
            .map(images::budget_of)
            .unwrap_or(images::IMAGE_BUDGET_DEFAULT);
        self.draw(world, frame, &images, budget, width, height, scale)
    }

    /// Encode and submit a diagnostic frame without CPU pixel readback.
    ///
    /// Reuses the target at unchanged size. This is a CPU encode/submit probe,
    /// not GPU timing or native presentation. It does not wait for GPU completion;
    /// call [`Self::wait_submitted`] outside a timed sample batch. Atlas sync and
    /// ordinary effect captures still occur, preserving the normal paint order.
    pub fn submit_frame(
        &mut self,
        world: Option<&World>,
        frame: &Frame,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<(), ExportError> {
        let _guard = headless_gpu_lock();
        check_size(width, height)?;
        if let Some(world) = world {
            self.sync_atlases(world);
        }
        let images = world.map(images::pending).unwrap_or_default();
        let budget = world
            .map(images::budget_of)
            .unwrap_or(images::IMAGE_BUDGET_DEFAULT);
        let gpu = self.gpu();
        if gpu
            .submit_target
            .as_ref()
            .is_none_or(|t| t.0 != [width, height])
        {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("submit-only-diagnostic"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: gpu.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            gpu.submit_target = Some(([width, height], texture, view));
        }
        let (_, texture, view) = gpu.submit_target.as_ref().unwrap();
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("submit-only-diagnostic"),
            });
        gpu.scene.render(
            &mut encoder,
            view,
            Some(texture),
            frame,
            &images,
            budget,
            &gpu.coverage_view,
            &gpu.color_view,
            width,
            height,
            scale,
            wgpu::Color::TRANSPARENT,
            world,
        );
        gpu.queue.submit(Some(encoder.finish()));
        Ok(())
    }

    /// Wait for submitted diagnostic work, without mapping or reading pixels.
    pub fn wait_submitted(&mut self) -> Result<(), ExportError> {
        let _guard = headless_gpu_lock();
        self.gpu()
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|_| ExportError::Device)?;
        Ok(())
    }

    /// Capture-only resource isolation: never reuse stale image IDs, and never
    /// report success if the ordinary cache budget omitted/evicted a used image.
    #[cfg(feature = "observe")]
    pub(crate) fn render_capture_frame(
        &mut self,
        world: &World,
        frame: &Frame,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<Option<RgbaImage>, ExportError> {
        let _guard = headless_gpu_lock();
        check_size(width, height)?;
        let ids: Vec<_> = frame
            .draws
            .iter()
            .filter_map(|draw| match &draw.op {
                Op::Image(image) => Some(image.id),
                _ => None,
            })
            .collect();
        let images: Vec<_> = images::pending(world)
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .collect();
        if ids
            .iter()
            .any(|id| !images.iter().any(|(available, _)| available == id))
        {
            return Ok(None);
        }
        self.sync_atlases(world);
        self.gpu().scene.reset_capture_images();
        let image = self.draw(
            Some(world),
            frame,
            &images,
            images::budget_of(world),
            width,
            height,
            scale,
        )?;
        Ok(self.gpu().scene.has_capture_images(&ids).then_some(image))
    }

    /// Draw `scene` so `rect`'s top-left is the image origin.
    ///
    /// `scale` is device pixels per world unit. The scene camera is not
    /// applied.
    pub fn render_scene(
        &mut self,
        world: &World,
        scene: &Scene,
        rect: Rect,
        scale: f32,
    ) -> Result<RgbaImage, ExportError> {
        let (width, height) = pixel_size(rect, scale)?;
        let frame = frame_for_rect(scene, rect);
        self.render_frame(Some(world), &frame, width, height, scale)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        world: Option<&World>,
        frame: &Frame,
        images: &[(u64, CpuImage)],
        budget: u64,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<RgbaImage, ExportError> {
        self.ensure_readback(width, height);
        let image = self.copy_readback(world, frame, images, budget, width, height, scale);
        if image.is_err() {
            // Drop a target that failed mid-map so the next export allocates
            // a fresh one, matching a per-frame target that went out of scope.
            self.gpu().readback = None;
        }
        image
    }

    fn ensure_readback(&mut self, width: u32, height: u32) {
        let gpu = self.gpu();
        if gpu
            .readback
            .as_ref()
            .is_some_and(|readback| readback.size == [width, height])
        {
            return;
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("export"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: gpu.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let padded = row_stride(width);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("export-read"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        gpu.readback = Some(Readback {
            size: [width, height],
            texture,
            view,
            buffer,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn copy_readback(
        &mut self,
        world: Option<&World>,
        frame: &Frame,
        images: &[(u64, CpuImage)],
        budget: u64,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<RgbaImage, ExportError> {
        let gpu = self.gpu();
        let readback = gpu.readback.as_ref().expect("readback");
        let texture = &readback.texture;
        let view = &readback.view;
        let buffer = &readback.buffer;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("export"),
            });
        gpu.scene.render(
            &mut encoder,
            view,
            Some(texture),
            frame,
            images,
            budget,
            &gpu.coverage_view,
            &gpu.color_view,
            width,
            height,
            scale,
            wgpu::Color::TRANSPARENT,
            world,
        );
        let padded = row_stride(width);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (send, recv) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = send.send(result);
        });
        if gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .is_err()
        {
            return Err(ExportError::Device);
        }
        recv.recv()
            .map_err(|_| ExportError::Device)?
            .map_err(|_| ExportError::Device)?;
        let mapped = match slice.get_mapped_range() {
            Ok(mapped) => mapped,
            Err(_) => {
                buffer.unmap();
                return Err(ExportError::Device);
            }
        };
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        let row = width as usize * 4;
        let stride = padded as usize;
        for y in 0..height as usize {
            let from = y * stride;
            let to = y * row;
            rgba[to..to + row].copy_from_slice(&mapped[from..from + row]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(RgbaImage {
            width,
            height,
            rgba,
        })
    }

    fn sync_atlases(&mut self, world: &World) {
        let engine = text_engine(world);
        if let Some(atlas) = engine.coverage_atlas() {
            self.ensure_coverage(atlas.width, atlas.height, &atlas.r8);
        } else {
            let pixels = atlas_r8();
            self.ensure_coverage(ATLAS_W, ATLAS_H, &pixels);
        }
        if let Some(atlas) = engine.color_atlas() {
            if atlas.width > 0 && atlas.height > 0 {
                self.ensure_color(atlas.width, atlas.height, &atlas.rgba);
            }
        }
    }

    fn ensure_coverage(&mut self, width: u32, height: u32, pixels: &[u8]) {
        let width = width.max(1);
        let height = height.max(1);
        let gpu = self.gpu();
        if gpu.coverage_size != (width, height) {
            let (texture, view) =
                atlas_texture(&gpu.device, width, height, wgpu::TextureFormat::R8Unorm);
            gpu.coverage = texture;
            gpu.coverage_view = view;
            gpu.coverage_size = (width, height);
        }
        write_atlas(&gpu.queue, &gpu.coverage, width, height, 1, pixels);
    }

    fn ensure_color(&mut self, width: u32, height: u32, pixels: &[u8]) {
        let width = width.max(1);
        let height = height.max(1);
        let gpu = self.gpu();
        if gpu.color_size != (width, height) {
            let (texture, view) = atlas_texture(&gpu.device, width, height, gpu.color_format);
            gpu.color_tex = texture;
            gpu.color_view = view;
            gpu.color_size = (width, height);
        }
        write_atlas(&gpu.queue, &gpu.color_tex, width, height, 4, pixels);
    }
}

impl Drop for Exporter {
    fn drop(&mut self) {
        let _guard = headless_gpu_lock();
        let Some(inner) = self.inner.take() else {
            return;
        };
        let _ = inner.device.poll(wgpu::PollType::wait_indefinitely());
        drop(inner);
    }
}

/// Draw `frame` with a fresh device. Prefer [`Exporter`] for more than one image.
pub fn render_frame_rgba(
    world: Option<&World>,
    frame: &Frame,
    width: u32,
    height: u32,
    scale: f32,
) -> Result<RgbaImage, ExportError> {
    check_size(width, height)?;
    Exporter::new()?.render_frame(world, frame, width, height, scale)
}

/// Draw `scene` with a fresh device. See [`Exporter::render_scene`].
pub fn render_scene_rgba(
    world: &World,
    scene: &Scene,
    rect: Rect,
    scale: f32,
) -> Result<RgbaImage, ExportError> {
    let (width, height) = pixel_size(rect, scale)?;
    let frame = frame_for_rect(scene, rect);
    render_frame_rgba(Some(world), &frame, width, height, scale)
}

/// Encode `image` as an 8-bit RGBA PNG.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, ExportError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|_| ExportError::Png)?;
    writer
        .write_image_data(&image.rgba)
        .map_err(|_| ExportError::Png)?;
    drop(writer);
    Ok(out)
}

fn export_format(adapter: &wgpu::Adapter) -> wgpu::TextureFormat {
    let srgb = wgpu::TextureFormat::Rgba8UnormSrgb;
    let flags = adapter.get_texture_format_features(srgb).flags;
    if flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE) {
        srgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    }
}

fn atlas_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("export-atlas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn write_atlas(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    bpp: u32,
    pixels: &[u8],
) {
    let need = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(bpp as usize);
    if pixels.len() < need || need == 0 {
        return;
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels[..need],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * bpp),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn frame_for_rect(scene: &Scene, rect: Rect) -> Frame {
    let shift = Affine::translate(-rect.x, -rect.y);
    let mut draws = Vec::with_capacity(scene.commands.len() + 2);
    draws.push(Placed {
        z: 0,
        op: Op::PushTransform(shift),
    });
    for op in &scene.commands {
        draws.push(Placed {
            z: 0,
            op: op.clone(),
        });
    }
    draws.push(Placed {
        z: 0,
        op: Op::PopTransform,
    });
    Frame {
        quads: Vec::new(),
        slots: Vec::new(),
        draws,
    }
}

fn pixel_size(rect: Rect, scale: f32) -> Result<(u32, u32), ExportError> {
    if !scale.is_finite() || scale <= 0.0 || !rect.w.is_finite() || !rect.h.is_finite() {
        return Err(ExportError::Empty);
    }
    let width = rect.w * scale;
    let height = rect.h * scale;
    if !(1.0..u32::MAX as f32).contains(&width) || !(1.0..u32::MAX as f32).contains(&height) {
        return Err(ExportError::Empty);
    }
    let width = width.round() as u32;
    let height = height.round() as u32;
    check_size(width, height)?;
    Ok((width, height))
}

pub(crate) fn check_size(width: u32, height: u32) -> Result<(), ExportError> {
    if width == 0 || height == 0 {
        return Err(ExportError::Empty);
    }
    let pixels = u64::from(width) * u64::from(height);
    if width > EXPORT_MAX_SIDE || height > EXPORT_MAX_SIDE || pixels > u64::from(EXPORT_MAX_PIXELS)
    {
        return Err(ExportError::TooLarge { width, height });
    }
    Ok(())
}

fn row_stride(width: u32) -> u32 {
    let bytes = width.saturating_mul(4);
    bytes.div_ceil(256) * 256
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_opacity_group_stays_small_as_the_viewport_grows() {
        use rndr_core::{set_parent, App, Color, Layout, Opacity, Size, Viewport};
        let mut exporter = Exporter::new().expect("graphics adapter");
        for (w, h) in [(600, 400), (1000, 700)] {
            let mut app = App::new();
            app.world_mut()
                .insert_resource(Viewport::new(w as f32, h as f32));
            let root = app.world_mut().spawn((
                Layout {
                    width: Size::Px(w as f32),
                    height: Size::Px(h as f32),
                    padding: 32.5,
                    ..Layout::row()
                },
                Color::rgb(1.0, 1.0, 1.0),
            ));
            let faded = app.world_mut().spawn((
                Layout {
                    width: Size::Px(120.0),
                    height: Size::Px(120.0),
                    ..Layout::row()
                },
                Color::rgb(1.0, 0.0, 0.0),
                Opacity(0.5),
            ));
            set_parent(app.world_mut(), faded, root);
            let frame = rndr_paint::frame(&mut app);
            let image = exporter
                .render_frame(Some(app.world()), &frame, w * 2, h * 2, 2.0)
                .expect("render");
            let pixel = |x: u32, y: u32| {
                let offset = ((y * image.width + x) * 4) as usize;
                <[u8; 4]>::try_from(&image.rgba[offset..offset + 4]).unwrap()
            };
            let [r, g, b, a] = pixel(100, 100);
            assert!(r > 245 && (120..205).contains(&g) && g == b && a == 255);
            for (x, y) in [(10, 10), (60, 100), (100, 60), (310, 100), (100, 310)] {
                assert_eq!(pixel(x, y), [255; 4], "outside the layer at {x}, {y}");
            }
            // One 240×240 texture with a one-pixel guard on every side,
            // resolved color plus up to 4× MSAA color. No stencil or spares.
            let bytes = exporter.gpu().scene.pool_bytes();
            assert!(
                bytes > 0 && bytes <= 242 * 242 * (4 + 16),
                "pool held {bytes} bytes"
            );
        }
    }

    /// A window resize asks for a new layer size every frame. The pool keeps
    /// only a bounded spare set, not one target per size it has seen.
    #[test]
    fn resizing_does_not_keep_a_layer_target_per_size() {
        use rndr_core::{set_parent, App, Color, Layout, Opacity, Size, Transform, Viewport};
        let mut exporter = match Exporter::new() {
            Ok(exporter) => exporter,
            Err(ExportError::NoAdapter) => panic!("no graphics adapter"),
            Err(err) => panic!("{err}"),
        };
        let mut most = 0;
        for step in 0..30u32 {
            let (w, h) = (600.0 + step as f32 * 7.0, 400.0 + step as f32 * 5.0);
            let mut app = App::new();
            app.world_mut().insert_resource(Viewport::new(w, h));
            let root = app.world_mut().spawn((
                Layout {
                    width: Size::Px(w),
                    height: Size::Px(h),
                    ..Layout::row()
                },
                Color::rgb(1.0, 1.0, 1.0),
            ));
            let faded = app.world_mut().spawn((
                Layout {
                    width: Size::Px(120.0),
                    height: Size::Px(120.0),
                    ..Layout::row()
                },
                Color::rgb(1.0, 0.0, 0.0),
            ));
            set_parent(app.world_mut(), faded, root);
            app.world_mut().insert(faded, Opacity(0.5));
            // A post-raster transform still takes the viewport-sized path.
            app.world_mut()
                .insert(faded, Transform::translate(1.0, 0.0));
            let frame = rndr_paint::frame(&mut app);
            exporter
                .render_frame(Some(app.world()), &frame, w as u32 * 2, h as u32 * 2, 2.0)
                .expect("render");
            most = most.max(exporter.gpu().scene.pool_bytes());
        }
        // The largest frame's layer: resolved color and up to 4× MSAA color.
        let layer = 803 * 2 * 545 * 2 * (4 + 16) as u64;
        assert!(
            most <= crate::scene::POOL_SPARE_BYTES + layer,
            "pool held {most} bytes"
        );
    }

    #[test]
    fn rejects_an_oversized_export() {
        let err = pixel_size(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 9000.0,
                h: 16.0,
            },
            1.0,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            ExportError::TooLarge {
                width: 9000,
                height: 16
            }
        ));
        let err = pixel_size(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 8192.0,
                h: 8192.0,
            },
            1.0,
        )
        .unwrap_err();
        assert!(matches!(err, ExportError::TooLarge { .. }));
        let err = pixel_size(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 0.0,
            },
            1.0,
        )
        .unwrap_err();
        assert_eq!(err, ExportError::Empty);
    }

    #[test]
    fn reused_readback_matches_a_fresh_device() {
        use rndr_core::{App, Color, Layout, Size, Viewport};
        let mut app = App::new();
        app.world_mut().insert_resource(Viewport::new(32.0, 24.0));
        app.world_mut().spawn((
            Layout {
                width: Size::Px(32.0),
                height: Size::Px(24.0),
                ..Layout::row()
            },
            Color::rgb(1.0, 0.0, 0.0),
        ));
        let frame = rndr_paint::frame(&mut app);
        let mut exporter = Exporter::new().expect("graphics adapter");
        let first = exporter
            .render_frame(Some(app.world()), &frame, 32, 24, 1.0)
            .expect("first");
        let second = exporter
            .render_frame(Some(app.world()), &frame, 32, 24, 1.0)
            .expect("reused");
        assert_eq!(first, second);
        let wide = exporter
            .render_frame(Some(app.world()), &frame, 40, 24, 1.0)
            .expect("resized");
        assert_eq!((wide.width, wide.height), (40, 24));
        let again = exporter
            .render_frame(Some(app.world()), &frame, 32, 24, 1.0)
            .expect("restored");
        assert_eq!(first, again);
        let fresh = Exporter::new()
            .expect("graphics adapter")
            .render_frame(Some(app.world()), &frame, 32, 24, 1.0)
            .expect("fresh");
        assert_eq!(first, fresh);
        let offset = (12 * first.width + 16) as usize * 4;
        assert!(first.rgba[offset] > 200, "center pixel was not red");
    }
}
