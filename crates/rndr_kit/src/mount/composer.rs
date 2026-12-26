//! Composers over `rndr_ui`'s.

use rndr_core::{ControlDisabled, Entity, World};
use rndr_ui::{Composer as UiComposer, UiError, UiId};

use super::accordion::join;
use super::{Route, Tree};
use crate::element::Composer;

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's composer. Its path names the field; `send` under it names
    /// the button.
    pub(super) fn composer(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        composer: Composer<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let handle = UiComposer::mount(world, parent, id, &composer.label, &composer.placeholder)?;
        if let Some(value) = &composer.value {
            if handle.text(world)? != *value {
                handle.set_text(world, value)?;
            }
        }
        if !composer.enabled {
            world.insert(handle.root, ControlDisabled);
        } else {
            world.remove::<ControlDisabled>(handle.root);
            if let Some(change) = composer.on_change {
                let route = Route::Field {
                    change: Some(change),
                    submit: None,
                };
                self.routes.insert(handle.field, route);
            }
            if let Some(send) = composer.on_submit {
                self.routes.insert(handle.root, Route::Composer(send));
            }
        }
        self.targets.insert(handle.root, handle.field);
        self.paths.insert(join(path, "send"), handle.send);
        Ok(handle.root)
    }
}
