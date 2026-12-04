//! Node-link graphs for rndr: a force-directed [`layout`] that runs
//! headlessly, a [`model`] of what each node and edge looks like, the
//! [`scene`] geometry of what is under a point, [`paint`] into an
//! `rndr_paint` canvas, and a [`view`] that puts it all on a pan-and-zoom
//! surface you drag nodes around in.
//!
//! What a node or edge means is the host's: it supplies each node's label,
//! shape, size and colors and each edge's rest length, pull and look, and
//! reads selections and activations back.
//!
//! The view is also usable from the keyboard and by assistive technology:
//! nodes are published as list items under a focusable group, with arrow-key
//! navigation by direction and activation by Enter, Space or Click.
#![deny(missing_docs)]

mod access;
pub mod layout;
pub mod model;
pub mod paint;
pub mod scene;
pub mod view;

pub use layout::{seed_near, ForceLayout, ForceSettings, LayoutLink, LayoutNode};
pub use model::{Bend, Edge, EdgeStyle, Graph, Node, NodeStyle, Shape};
pub use paint::{paint_graph, Focus, GraphTheme, Highlight};
pub use view::GraphView;
