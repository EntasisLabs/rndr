//! Project typed view-tree nodes onto `rndr_ui` widgets.
//!
//! This crate is the rndr side of a Grapheme view. It does not depend on any
//! Grapheme crate. A host such as grapheme-ui depends on `rndr_view`, feeds the
//! catalog document to the compiler, and implements [`ViewNode`] for its
//! evaluated tree.
//!
//! Bad props produce a [`Diagnostic`] and a usable fallback when the value can
//! be corrected. They do not panic. A widget that cannot be mounted returns
//! [`ViewError`].
//!
//! ```
//! use rndr_core::{App, Layout, Size};
//! use rndr_ui::UiPlugin;
//! use rndr_view::{NodeTree, ViewBindings};
//!
//! let mut app = App::new();
//! app.add_plugin(UiPlugin);
//! let parent = app.world_mut().spawn((Layout {
//!     width: Size::Px(240.0),
//!     height: Size::Px(80.0),
//!     ..Layout::column()
//! },));
//! let node = NodeTree::new("Text", "hello").prop("content", "Hi");
//! let mut bindings = ViewBindings::new();
//! let root = bindings.sync(app.world_mut(), parent, &node).unwrap();
//! assert!(app.world().is_alive(root));
//! ```

#![deny(missing_docs)]

mod catalog;
mod ctx;
mod elements;
mod error;
mod events;
mod node;
mod props;
mod reconcile;
mod registry;

pub use catalog::{
    catalog_json, CatalogElement, CatalogError, CatalogEvent, CatalogParam, CatalogProp,
    ElementCatalog, PropType, CATALOG_NAME,
};
pub use ctx::{EvictFn, ProjectCtx, ProjectFn, Projected, UpdateFn};
pub use error::{Diagnostic, ViewError};
pub use events::{
    route_action_intent, slider_value, EventRoute, PayloadField, PayloadValue, RoutedEvent,
};
pub use node::{NodeTree, OwnedProp, PropSlot, ViewNode};
pub use reconcile::{drain_events, Binding, ViewBindings};
pub use registry::{adapters, AdapterSet, ElementAdapter};
