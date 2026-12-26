//! A two-handle slider over `rndr_ui`'s range.

use rndr_core::{Entity, World};
use rndr_ui::inputs::{NumberRange, Range as UiRange, SliderProps};
use rndr_ui::{UiError, UiId};

use super::{join, Route, Tree};
use crate::element::Range;

impl<A: Clone + 'static> Tree<A> {
    /// The range's handles are paths of their own, `low` and `high`, for
    /// keys and set-value.
    pub(super) fn range(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        range: Range<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let mut props = SliderProps::new(range.label);
        props.enabled = range.enabled && range.on_change.is_some();
        props.range = NumberRange {
            min: range.min,
            max: range.max,
            step: range.step,
            page: range.step * 10.0,
        };
        let handle = UiRange::mount(world, parent, id, props, range.low, range.high)?;
        self.paths.insert(join(path, "low"), handle.start);
        self.paths.insert(join(path, "high"), handle.end);
        if let Some(send) = range.on_change.filter(|_| range.enabled) {
            self.routes.insert(handle.root, Route::Range(send));
        }
        Ok(handle.root)
    }
}
