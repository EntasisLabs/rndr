//! An image viewer over `rndr_ui`'s.

use rndr_core::{Entity, World};
use rndr_ui::{ImageZoom as UiZoom, ImageZoomProps, UiError, UiId};

use super::{load_image, Route, Tree};
use crate::element::{pixel_size, ImageZoom};

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn image_zoom(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        zoom: ImageZoom<A>,
    ) -> Result<Entity, UiError> {
        let size = zoom
            .size
            .or_else(|| zoom.source.bytes.as_ref().and_then(|b| pixel_size(b.get())))
            .ok_or(UiError::InvalidProps)?;
        load_image(world, &zoom.source);
        let props = ImageZoomProps::new(zoom.label, zoom.source.id, size)
            .max_zoom(zoom.max_zoom)
            .radius(zoom.radius);
        let handle = UiZoom::mount(world, parent, id, props, zoom.view)?;
        let (change, commit) = (zoom.on_change, zoom.on_commit);
        self.routes
            .insert(handle.root, Route::Zoom { change, commit });
        Ok(handle.root)
    }
}
