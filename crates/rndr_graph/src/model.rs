//! What a graph shows: nodes with a label, shape, size and colors, and edges
//! with a rest length, pull and look. The host decides all of it.

use crate::layout::{LayoutLink, LayoutNode};
use rndr_core::Color;
use std::collections::BTreeSet;

/// The outline a node is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// A circle of the node's radius.
    #[default]
    Circle,
    /// A square with rounded corners, inside the node's radius.
    RoundedSquare,
    /// A square on its point.
    Diamond,
    /// A flat-topped hexagon.
    Hexagon,
}

/// A node's colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeStyle {
    /// Inside the shape.
    pub fill: Color,
    /// The shape's outline.
    pub stroke: Color,
    /// The soft ring around it; brighter when hovered or selected.
    pub glow: Color,
}

/// One node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Stable id. Selection, pins and positions follow it.
    pub id: String,
    /// Shown beside the node when there is room, and its accessible name.
    pub label: String,
    /// Its outline.
    pub shape: Shape,
    /// Radius in content points.
    pub radius: f64,
    /// Inertia and charge in the layout. 1 is ordinary.
    pub mass: f64,
    /// Its colors.
    pub style: NodeStyle,
    /// Where it starts when it first appears; see [`crate::seed_near`].
    pub seed: Option<[f64; 2]>,
}

/// How far an edge bows to the right of its direction, as seen on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bend {
    /// A fixed distance in content points; 0 is straight.
    Fixed(f64),
    /// A share of the edge's length, up to `max` content points, so long
    /// edges curve more.
    Proportional {
        /// Share of the length.
        ratio: f64,
        /// Most it bows.
        max: f64,
    },
}

/// An edge's look.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeStyle {
    /// Its color, including how faint it is.
    pub color: Color,
    /// Stroke width in content points.
    pub width: f32,
    /// Dash and gap lengths in content points; empty is solid.
    pub dash: Vec<f32>,
    /// How it bows.
    pub bend: Bend,
}

/// One edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Id of one end.
    pub from: String,
    /// Id of the other end.
    pub to: String,
    /// Rest length in the layout, in content points.
    pub distance: f64,
    /// Pull toward its rest length, from 0 to about 0.5.
    pub strength: f64,
    /// Its pull while a node is dragged: 1 keeps it, 0 lets it go slack.
    pub while_dragging: f64,
    /// Its look.
    pub style: EdgeStyle,
}

/// Nodes and edges, drawn in order: later nodes on top.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Graph {
    /// The nodes.
    pub nodes: Vec<Node>,
    /// The edges. Edges to ids that are not nodes are ignored.
    pub edges: Vec<Edge>,
}

impl Graph {
    /// Node `id`.
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// `id` and the nodes one edge away from it.
    pub fn neighborhood(&self, id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::from([id.to_string()]);
        for e in &self.edges {
            if e.from == id {
                out.insert(e.to.clone());
            } else if e.to == id {
                out.insert(e.from.clone());
            }
        }
        out
    }

    /// The nodes as the layout sees them.
    pub fn layout_nodes(&self) -> Vec<LayoutNode> {
        self.nodes
            .iter()
            .map(|n| LayoutNode {
                id: n.id.clone(),
                radius: n.radius,
                mass: n.mass,
                seed: n.seed,
            })
            .collect()
    }

    /// The edges as the layout sees them.
    pub fn layout_links(&self) -> Vec<LayoutLink> {
        self.edges
            .iter()
            .map(|e| LayoutLink {
                from: e.from.clone(),
                to: e.to.clone(),
                distance: e.distance,
                strength: e.strength,
                while_dragging: e.while_dragging,
            })
            .collect()
    }
}
