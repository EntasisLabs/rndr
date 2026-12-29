//! App GPU passes drawn at [`rndr_core::EffectSlot`]s, in paint order.

use std::collections::HashMap;
use std::sync::Mutex;

/// `Send` except on single-threaded wasm.
///
/// Native targets, and `wasm32` with atomics, keep the [`Send`] bound
/// [`GpuEffect`] has always had. `wasm32` without atomics implements this for
/// every type: wgpu's WebGL resources are `!Send` and `!Sync`, and that target
/// has one thread. [`Sync`] stays off the trait. The registry stores each
/// effect in a [`Mutex`], which is `Sync` when the effect is `Send`. Requiring
/// `Sync` on native would reject `Send + !Sync` effects, including
/// [`crate::ShaderEffect`]'s `FnMut` filler.
///
/// A `wasm32` build with `+atomics` keeps [`Send`]. The WebGL backend does not
/// build there.
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub trait MaybeSend: Send {}
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
impl<T: ?Sized + Send> MaybeSend for T {}

/// See [`MaybeSend`]. Empty on `wasm32` without atomics.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub trait MaybeSend {}
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
impl<T: ?Sized> MaybeSend for T {}

/// GPU drawing for one effect id.
///
/// The renderer calls [`Self::draw`] once per shown slot with that id, at the
/// slot's place in paint order. Everything painted before the slot is already
/// in the target; everything after draws over it. Inside a faded or transformed
/// group the target is the group's offscreen layer, and the group's opacity
/// and transform then apply to what the effect drew.
///
/// # WebGL2
///
/// With the `webgl` feature, a browser without WebGPU uses WebGL2. These are
/// unavailable there, and a pass that needs one should skip itself rather than
/// create the resource:
///
/// - Compute shaders ([`EffectContext::supports_compute`]).
/// - Storage textures ([`EffectContext::supports_storage_textures`]).
/// - `Rgba16Float` targets on contexts without the half-float color extension
///   ([`EffectContext::float_color_target`]). Glass blur draws the glass shader
///   into the slot instead.
/// - Multisampling when [`EffectContext::can_render`] is false for that format
///   and sample count. The frame target already uses 1 sample in that case;
///   [`EffectSite::samples`] is the count to build pipelines with.
/// - Path clips when the depth-stencil format is not a render attachment. The
///   layer still draws; only the stencil clip is left out.
///
/// The slot's own format and sample count are the ones the device accepted.
/// Creating a texture or pipeline the device cannot do still panics inside
/// wgpu. Ask [`EffectContext::can_render`] first.
pub trait GpuEffect: MaybeSend {
    /// Record GPU work for one slot into [`EffectContext::encoder`].
    fn draw(&mut self, cx: &mut EffectContext<'_>);
}

/// Effects keyed by [`rndr_core::EffectSlot::id`].
///
/// Insert this resource into the app's world. A slot whose id has no effect
/// draws nothing.
#[derive(Default)]
pub struct GpuEffects {
    effects: HashMap<u64, Mutex<Box<dyn GpuEffect>>>,
}

impl GpuEffects {
    /// Empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `effect` for `id`, replacing any earlier one.
    pub fn insert(&mut self, id: u64, effect: impl GpuEffect + 'static) {
        self.effects.insert(id, Mutex::new(Box::new(effect)));
    }

    /// Drop the effect for `id`.
    pub fn remove(&mut self, id: u64) -> bool {
        self.effects.remove(&id).is_some()
    }

    /// `true` when `id` has an effect.
    pub fn contains(&self, id: u64) -> bool {
        self.effects.contains_key(&id)
    }

    pub(crate) fn run(&self, id: u64, cx: &mut EffectContext<'_>) {
        if let Some(effect) = self.effects.get(&id) {
            let mut effect = effect.lock().unwrap_or_else(|poison| poison.into_inner());
            effect.draw(cx);
        }
    }
}

// SAFETY: `wasm32` without atomics cannot spawn a thread, so this registry
// never leaves the page's main thread. Effects may hold WebGL resources that
// are `!Send`. The explicit impl keeps [`GpuEffects`] a world resource.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
unsafe impl Send for GpuEffects {}
// SAFETY: same single thread as the `Send` impl. Sharing the registry across
// threads is not possible on this target.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
unsafe impl Sync for GpuEffects {}

/// Where one slot draws this frame. Pixel values are in the target's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectSite {
    /// [`rndr_core::EffectSlot::id`].
    pub id: u64,
    /// [`rndr_core::EffectSlot::data`].
    pub data: [f32; 4],
    /// Slot rect `[x, y, w, h]` in target pixels.
    pub rect: [f32; 4],
    /// Scissor `[x, y, w, h]` from the slot's parent clip, inside the target.
    pub clip: [u32; 4],
    /// Target pixels per logical point.
    pub scale: f32,
    /// Target size in pixels.
    pub size: [u32; 2],
    /// Colour format of the target. Build pipelines for this format.
    pub format: wgpu::TextureFormat,
    /// Sample count of the target. Build pipelines with this count.
    pub samples: u32,
    /// `true` inside a faded or transformed group's offscreen layer.
    pub in_layer: bool,
    /// [`rndr_core::Time::now`] in seconds, or zero without that resource.
    pub time: f32,
}

/// GPU access for one slot.
pub struct EffectContext<'a> {
    /// The renderer's device.
    pub device: &'a wgpu::Device,
    /// The renderer's queue. A `write_buffer` here lands before the whole
    /// frame runs; use [`Self::write_buffer`] for data that must be ordered
    /// with other slots of the same effect.
    pub queue: &'a wgpu::Queue,
    /// The frame's encoder, after everything painted before the slot.
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// This slot.
    pub site: EffectSite,
    pub(crate) adapter: &'a wgpu::Adapter,
    pub(crate) target: &'a wgpu::TextureView,
    pub(crate) resolve: Option<&'a wgpu::TextureView>,
    pub(crate) backdrop: Option<&'a wgpu::TextureView>,
    pub(crate) coverage: &'a wgpu::TextureView,
    pub(crate) color_atlas: &'a wgpu::TextureView,
    pub(crate) images: &'a HashMap<u64, crate::scene::GpuImage>,
    /// What every `ScenePainter` of this renderer draws with.
    pub(crate) painting: &'a std::sync::Mutex<Vec<crate::scene_painter::PainterTools>>,
}

impl<'a> EffectContext<'a> {
    /// Compute shaders. False on WebGL2.
    pub fn supports_compute(&self) -> bool {
        self.adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
    }

    /// Fragment storage textures. False on WebGL2.
    pub fn supports_storage_textures(&self) -> bool {
        self.adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE)
    }

    /// `Rgba16Float` can be rendered and sampled with a linear filter.
    ///
    /// False on WebGL2 contexts that lack the half-float color-buffer
    /// extension. Glass then draws without its blur pass.
    pub fn float_color_target(&self) -> bool {
        sampled_color_target(self.adapter, wgpu::TextureFormat::Rgba16Float)
    }

    /// `format` can be a render attachment at `samples`.
    ///
    /// Counts above 1 also need resolve support, except depth and stencil
    /// formats, which are not resolved. False means skip that target. The
    /// frame's own [`EffectSite::samples`] is already a count the surface
    /// format accepted.
    pub fn can_render(&self, format: wgpu::TextureFormat, samples: u32) -> bool {
        renderable(self.adapter, format, samples)
    }

    /// Copy of the target as painted before this slot, in [`EffectSite::format`]
    /// and [`EffectSite::size`]. `None` unless the slot asked for a backdrop
    /// and the target can be copied.
    pub fn backdrop(&self) -> Option<&wgpu::TextureView> {
        self.backdrop
    }

    /// Open a render pass on the target that keeps its contents, with the
    /// scissor on [`EffectSite::clip`].
    pub fn begin_pass(&mut self) -> wgpu::RenderPass<'_> {
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("effect"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.target,
                depth_slice: None,
                resolve_target: self.resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let [x, y, w, h] = self.site.clip;
        pass.set_scissor_rect(x, y, w, h);
        pass
    }

    /// Write `bytes` into `buffer` at `offset` in encoder order, so two slots
    /// of one effect can share a buffer region. `buffer` needs `COPY_DST`;
    /// `offset` and `bytes.len()` must be multiples of 4.
    pub fn write_buffer(&mut self, buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]) {
        assert!(
            offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                && (bytes.len() as u64).is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
            "effect buffer writes must be 4-byte aligned"
        );
        if bytes.is_empty() {
            return;
        }
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effect-staging"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&staging, 0, bytes);
        self.encoder
            .copy_buffer_to_buffer(&staging, 0, buffer, offset, bytes.len() as u64);
    }
}

/// `format` can be rendered at `samples`. Depth and stencil skip the color resolve flag.
pub(crate) fn renderable(
    adapter: &wgpu::Adapter,
    format: wgpu::TextureFormat,
    samples: u32,
) -> bool {
    let features = adapter.get_texture_format_features(format);
    if !features
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
    {
        return false;
    }
    let samples = samples.max(1);
    if !features.flags.sample_count_supported(samples) {
        return false;
    }
    samples == 1
        || depth_or_stencil(format)
        || features
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
}

/// Rendered and linearly sampled, which a half-float glass blur needs.
pub(crate) fn sampled_color_target(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> bool {
    let features = adapter.get_texture_format_features(format);
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    features.allowed_usages.contains(usage)
        && features
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
}

fn depth_or_stencil(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Depth16Unorm
            | wgpu::TextureFormat::Depth24Plus
            | wgpu::TextureFormat::Depth24PlusStencil8
            | wgpu::TextureFormat::Depth32Float
            | wgpu::TextureFormat::Depth32FloatStencil8
            | wgpu::TextureFormat::Stencil8
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn registry_stays_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::GpuEffects>();
    }
}
