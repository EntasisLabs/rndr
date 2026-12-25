//! `ImageZoom`: an image to zoom into and pan around.

use std::rc::Rc;

use rndr_ui::ZoomPan;

use super::{Element, ImageSource, IntoImage, IntoText, Send};
use crate::tree::{IntoView, View};

/// An image filling its space, whole at first, to zoom into and pan around:
/// drag to pan, Ctrl/⌘ and the wheel or a pinch to zoom about the pointer,
/// the wheel to pan once zoomed in, and a double-click to go between the
/// whole image and twice as close. With focus, `+` and `-` zoom, `0` shows
/// it whole, `1` shows actual pixels and the arrows pan.
///
/// Where it looks is a `ZoomPan`: how far in, and the point of the image at
/// the middle. Give `view` to say where; a new one moves there, and the
/// same one again leaves the user's view alone. `on_change` hears every
/// move as it happens; `on_commit` hears finished ones (a drag let go, a
/// wheel tick, a key).
///
/// The kit reads a PNG's or JPEG's size from its bytes; for anything else,
/// or an `ImageId`, give `size` in pixels.
///
/// ```
/// # use rndr_kit::{view, View, ZoomPan};
/// static PHOTO: &[u8] = include_bytes!("../../../../docs/images/effects.png");
///
/// #[derive(Clone)]
/// enum Act { Look(ZoomPan) }
///
/// #[view]
/// fn photo(at: ZoomPan) -> View<Act> {
///     ImageZoom(PHOTO, label = "Effects", view = at, on_commit = Look)
/// }
/// # let _ = photo(ZoomPan::FIT);
/// ```
#[derive(Clone)]
pub struct ImageZoom<Action> {
    pub(crate) source: ImageSource,
    pub(crate) label: String,
    pub(crate) size: Option<[f32; 2]>,
    pub(crate) view: ZoomPan,
    pub(crate) max_zoom: f32,
    pub(crate) radius: f32,
    pub(crate) on_change: Option<Send<ZoomPan, Action>>,
    pub(crate) on_commit: Option<Send<ZoomPan, Action>>,
}
impl<Action> ImageZoom<Action> {
    /// The whole image, up to eight times closer, named "Image".
    pub fn new(image: impl IntoImage) -> Self {
        Self {
            source: image.into_image(),
            label: "Image".into(),
            size: None,
            view: ZoomPan::FIT,
            max_zoom: 8.0,
            radius: 0.0, // design-lint: Square until the app rounds it.
            on_change: None,
            on_commit: None,
        }
    }
    /// What the image shows, for assistive tech.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// Its size in pixels, when the kit can't read it from the bytes.
    pub fn size(mut self, (width, height): (u32, u32)) -> Self {
        self.size = Some([width as f32, height as f32]);
        self
    }
    /// Where it looks.
    pub fn view(mut self, view: ZoomPan) -> Self {
        self.view = view;
        self
    }
    /// The closest it goes, as times the whole image.
    pub fn max_zoom(mut self, zoom: f32) -> Self {
        self.max_zoom = zoom;
        self
    }
    /// How round its corners are.
    pub fn radius(mut self, points: f32) -> Self {
        self.radius = points;
        self
    }
    /// Sent with every move as it happens.
    pub fn on_change(mut self, send: impl Fn(ZoomPan) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent when a move is finished.
    pub fn on_commit(mut self, send: impl Fn(ZoomPan) -> Action + 'static) -> Self {
        self.on_commit = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for ImageZoom<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::ImageZoom(self))
    }
}

/// The pixel size of PNG or JPEG bytes, from their header.
pub(crate) fn pixel_size(bytes: &[u8]) -> Option<[f32; 2]> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.starts_with(PNG) && bytes.get(12..16) == Some(b"IHDR") {
        let word = |at: usize| {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        return Some([word(16)? as f32, word(20)? as f32]);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        // Walk the segments to the first start-of-frame.
        let mut at = 2;
        while at + 4 <= bytes.len() {
            if bytes[at] != 0xFF {
                return None;
            }
            let marker = bytes[at + 1];
            let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
            let frame = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
            if frame {
                let half = |at: usize| {
                    bytes
                        .get(at..at + 2)
                        .map(|b| u16::from_be_bytes([b[0], b[1]]))
                };
                let (height, width) = (half(at + 5)?, half(at + 7)?);
                return Some([width as f32, height as f32]);
            }
            at += 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::pixel_size;

    #[test]
    fn png_and_jpeg_sizes_come_from_their_headers() {
        let png = include_bytes!("../../../../examples/desktop/icons/window.png");
        let size = pixel_size(png).expect("a png");
        assert!(size[0] > 0.0 && size[1] > 0.0, "{size:?}");
        // A JPEG: SOI, an APP0 segment, then a baseline frame 640 wide, 480 tall.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x01,
            0xE0, 0x02, 0x80, 0x01, 0x01, 0x11, 0x00,
        ];
        assert_eq!(pixel_size(&jpeg), Some([640.0, 480.0]));
        assert_eq!(pixel_size(b"not an image"), None);
        assert_eq!(pixel_size(&[0xFF, 0xD8, 0x00]), None);
    }
}
