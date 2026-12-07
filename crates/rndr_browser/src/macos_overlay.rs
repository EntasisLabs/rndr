//! Trusted host alpha images in native siblings above a WebKit view: an
//! artifact preview's or an ordinary browsing view's. An image that asks for
//! frost gets a system blur under it, which blurs the page beneath.
use crate::{ArtifactError, ClientRect, OverlayBackdrop, OverlayBitmap};
use objc2::mutability::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{declare_class, msg_send, msg_send_id, ClassType, DeclaredClass};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSImageScaling, NSImageView,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::cell::Cell;

pub(crate) struct Ivars {
    pointer: Cell<Option<ClientRect>>,
}
declare_class!(
    struct OverlayView;
    unsafe impl ClassType for OverlayView {
        type Super = NSImageView;
        type Mutability = MainThreadOnly;
        const NAME: &'static str = "RndrTrustedArtifactOverlay";
    }
    impl DeclaredClass for OverlayView { type Ivars = Ivars; }
    unsafe impl NSObjectProtocol for OverlayView {}
    unsafe impl OverlayView {
        #[method_id(hitTest:)]
        unsafe fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // Points arrive in the parent's coordinate system. The host popup
            // receives native events through winit's existing parent NSView;
            // the image view itself never becomes an input/keyboard target.
            let parent=self.superview();
            let mut capture = false;
            if let (Some(rect),Some(parent))=(self.ivars().pointer.get(),parent.as_ref()) {
                let local=self.convertPoint_fromView(point,Some(parent));
                let bounds=self.bounds();
                let inside=local.x>=bounds.origin.x && local.y>=bounds.origin.y
                    && local.x<bounds.origin.x+bounds.size.width && local.y<bounds.origin.y+bounds.size.height;
                let pb=parent.bounds();
                let x=point.x-pb.origin.x;
                let y=if parent.isFlipped(){point.y-pb.origin.y}else{pb.origin.y+pb.size.height-point.y};
                if !self.isHidden() && inside
                    && x >= f64::from(rect.x) && x < f64::from(rect.x)+f64::from(rect.width)
                    && y >= f64::from(rect.y) && y < f64::from(rect.y)+f64::from(rect.height) {
                    capture = true;
                }
            }
            if capture { parent } else { None }
        }
    }
);

declare_class!(
    /// The blur under a frosted image. It never takes the pointer: the image
    /// above it decides where clicks go.
    struct BackdropView;
    unsafe impl ClassType for BackdropView {
        type Super = NSVisualEffectView;
        type Mutability = MainThreadOnly;
        const NAME: &'static str = "RndrTrustedOverlayBackdrop";
    }
    impl DeclaredClass for BackdropView { type Ivars = (); }
    unsafe impl NSObjectProtocol for BackdropView {}
    unsafe impl BackdropView {
        #[method_id(hitTest:)]
        unsafe fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }
    }
);

/// One overlay's native views: its blur, if it asked for one, then its image.
struct Placed {
    backdrop: Option<Retained<BackdropView>>,
    image: Retained<OverlayView>,
}

#[derive(Default)]
pub(crate) struct OverlayPlane {
    revision: Option<u64>,
    views: Vec<Placed>,
}
impl OverlayPlane {
    pub fn clear(&mut self) {
        for placed in self.views.drain(..) {
            unsafe {
                if let Some(backdrop) = placed.backdrop {
                    backdrop.removeFromSuperview();
                }
                placed.image.removeFromSuperview();
            }
        }
        self.revision = None;
    }
    pub fn apply(
        &mut self,
        parent: &NSView,
        revision: u64,
        images: &[OverlayBitmap],
        visible: bool,
    ) -> Result<(), ArtifactError> {
        if self.revision != Some(revision) {
            let mut next = Vec::with_capacity(images.len());
            for image in images {
                next.push(Placed {
                    backdrop: image.backdrop.map(make_backdrop).transpose()?.flatten(),
                    image: make_view(image)?,
                });
            }
            // All images have been admitted and allocated before changing the
            // native tree. Old views retire before the new top-to-bottom set;
            // each blur goes in just under its own image.
            self.clear();
            for placed in &next {
                unsafe {
                    if let Some(backdrop) = &placed.backdrop {
                        parent.addSubview(backdrop);
                    }
                    parent.addSubview(&placed.image);
                }
            }
            self.views = next;
            self.revision = Some(revision);
        }
        for (placed, image) in self.views.iter().zip(images) {
            place(parent, &placed.image, image.bounds, visible);
            if let (Some(view), Some(backdrop)) = (&placed.backdrop, image.backdrop) {
                place(parent, view, backdrop.bounds, visible);
            }
        }
        Ok(())
    }
}
impl Drop for OverlayPlane {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Puts `view` at `r`, in client coordinates, and shows it with the page.
fn place(parent: &NSView, view: &NSView, r: ClientRect, visible: bool) {
    let pb = parent.bounds();
    let placed = crate::geometry::place_in_parent(
        crate::geometry::ParentBounds {
            flipped: parent.isFlipped(),
            origin_x: pb.origin.x,
            origin_y: pb.origin.y,
            width: pb.size.width,
            height: pb.size.height,
        },
        r,
    );
    let frame = NSRect::new(
        NSPoint::new(placed.x, placed.y),
        NSSize::new(placed.width, placed.height),
    );
    unsafe {
        if view.frame() != frame {
            view.setFrame(frame);
        }
        if view.isHidden() == visible {
            view.setHidden(!visible);
        }
    }
}

/// A system blur of what is beneath, within the window, rounded like the
/// popup. None when the theme asked for no blur.
fn make_backdrop(frost: OverlayBackdrop) -> Result<Option<Retained<BackdropView>>, ArtifactError> {
    if frost.blur <= 0. {
        return Ok(None);
    }
    let mtm = MainThreadMarker::new().ok_or(ArtifactError::Overlay("not on UI thread"))?;
    unsafe {
        let view: Retained<BackdropView> = msg_send_id![super(mtm.alloc::<BackdropView>().set_ivars(())), initWithFrame: NSRect::ZERO];
        view.setHidden(true);
        view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        view.setMaterial(NSVisualEffectMaterial::Popover);
        view.setState(NSVisualEffectState::Active);
        let name = if frost.dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        };
        view.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        // The system blur has one radius; a lighter frost lets more of the
        // sharp page through.
        view.setAlphaValue(f64::from((frost.blur / crate::FULL_FROST).min(1.)));
        view.setWantsLayer(true);
        let layer: Option<Retained<AnyObject>> = msg_send_id![&*view, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: f64::from(frost.radius)];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
        }
        Ok(Some(view))
    }
}

fn make_view(image: &OverlayBitmap) -> Result<Retained<OverlayView>, ArtifactError> {
    let mtm = MainThreadMarker::new().ok_or(ArtifactError::Overlay("not on UI thread"))?;
    unsafe {
        // AppKit allocates and owns the copy. No pointer into caller memory is
        // retained, and WebKit never receives this image or its bytes.
        let bitmap=NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            mtm.alloc(), std::ptr::null_mut(), image.width as isize,image.height as isize,
            8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::AlphaNonpremultiplied,image.width as isize*4,32
        ).ok_or(ArtifactError::Overlay("bitmap allocation failed"))?;
        let data = bitmap.bitmapData();
        if data.is_null() {
            return Err(ArtifactError::Overlay("bitmap storage unavailable"));
        }
        std::ptr::copy_nonoverlapping(image.rgba.as_ptr(), data, image.rgba.len());
        let native = NSImage::initWithSize(
            mtm.alloc(),
            NSSize::new(f64::from(image.width), f64::from(image.height)),
        );
        native.addRepresentation(&bitmap);
        let view: Retained<OverlayView> = msg_send_id![super(mtm.alloc::<OverlayView>().set_ivars(Ivars{pointer:Cell::new(image.pointer_bounds)})),initWithFrame:NSRect::ZERO];
        view.setHidden(true);
        view.setWantsLayer(true);
        view.setImage(Some(&native));
        view.setImageScaling(NSImageScaling::NSImageScaleAxesIndependently);
        Ok(view)
    }
}
