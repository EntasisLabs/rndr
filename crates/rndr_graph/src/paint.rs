//! Records a laid-out graph into an `rndr_paint` [`Canvas`]: edges first,
//! then each node's glow, shape and label, with everything outside the focus
//! faded back. Content coordinates; the caller sets the camera.

use crate::layout::ForceLayout;
use crate::model::{Graph, Node, Shape};
use crate::scene::{edge_control, shape_points};
use rndr_core::{Color, Rect, World};
use rndr_paint::{Canvas, FillRule, Path, Stroke, TextSource};
use std::collections::BTreeSet;

/// The parts of a graph's look that are not per node or edge.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphTheme {
    /// Painted under the graph across the whole slot. Transparent shows what
    /// is behind it.
    pub backdrop: Color,
    /// Label text. `None` follows the app theme's text color
    /// ([`rndr_core::Theme::text`]).
    pub label: Option<Color>,
    /// Label font family.
    pub font: String,
    /// Label size in view points, kept as the camera zooms.
    pub label_size: f32,
    /// Labels show for every node once the view is zoomed in this far;
    /// below it only the hovered, selected and focused nodes have them.
    pub labels_from_zoom: f64,
    /// Opacity of what is outside the focus once it has faded.
    pub dim: f32,
    /// The keyboard focus ring. `None` follows the app theme's selection
    /// color ([`rndr_core::Theme::selection`]).
    pub focus_ring: Option<Color>,
}

impl Default for GraphTheme {
    fn default() -> Self {
        Self {
            backdrop: Color::TRANSPARENT,
            label: None,
            font: "Inter".into(),
            label_size: 11.0,
            labels_from_zoom: 1.1,
            dim: 0.16,
            focus_ring: None,
        }
    }
}

/// What stands out this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Highlight<'a> {
    /// The node under the pointer.
    pub hovered: Option<&'a str>,
    /// The selected node.
    pub selected: Option<&'a str>,
    /// The node with keyboard focus, ringed while the focus ring shows.
    pub keyboard: Option<&'a str>,
    /// What stays at full strength while the rest fades back.
    pub focus: Option<Focus<'a>>,
}

/// A node and its neighborhood held at full strength, the rest faded.
#[derive(Debug, Clone, Copy)]
pub struct Focus<'a> {
    /// The node in focus. Edges touching it stay.
    pub center: &'a str,
    /// Nodes that stay: the center and its neighbors.
    pub kept: &'a BTreeSet<String>,
    /// How far the rest have faded: 0 not at all, 1 down to
    /// [`GraphTheme::dim`].
    pub amount: f32,
}

impl Highlight<'_> {
    fn opacity(&self, id: &str, dim: f32) -> f32 {
        match self.focus {
            Some(f) if !f.kept.contains(id) => 1.0 - (1.0 - dim) * f.amount,
            _ => 1.0,
        }
    }

    fn edge_opacity(&self, from: &str, to: &str, dim: f32) -> f32 {
        match self.focus {
            Some(f) if f.center != from && f.center != to => 1.0 - (1.0 - dim) * f.amount,
            _ => 1.0,
        }
    }
}

fn faded(color: Color, opacity: f32) -> Color {
    color.with_alpha(color.a * opacity)
}

fn point(p: [f64; 2]) -> [f32; 2] {
    [p[0] as f32, p[1] as f32]
}

/// The path of `node`'s outline at `at`.
pub fn node_path(node: &Node, at: [f64; 2]) -> Path {
    let r = node.radius as f32;
    let c = point(at);
    match node.shape {
        Shape::Circle => Path::ellipse(c, [r, r]),
        Shape::RoundedSquare => {
            let side = r * 1.64;
            Path::round_rect(
                Rect {
                    x: c[0] - side / 2.0,
                    y: c[1] - side / 2.0,
                    w: side,
                    h: side,
                },
                r * 0.38,
            )
        }
        Shape::Diamond | Shape::Hexagon => {
            let points: Vec<[f32; 2]> = shape_points(node.shape, at, node.radius)
                .unwrap_or_default()
                .into_iter()
                .map(point)
                .collect();
            Path::polygon(&points)
        }
    }
}

fn overlaps(at: [f64; 2], reach: f64, visible: Option<[f64; 4]>) -> bool {
    visible.is_none_or(|[x, y, w, h]| {
        at[0] + reach >= x && at[0] - reach <= x + w && at[1] + reach >= y && at[1] - reach <= y + h
    })
}

/// Records `graph` at `layout`'s positions. `zoom` is the camera's, so
/// labels and strokes can keep their size on screen. Nodes and edges wholly
/// outside `visible` (content `[x, y, w, h]`) are skipped.
#[allow(clippy::too_many_arguments)]
pub fn paint_graph(
    canvas: &mut Canvas,
    world: &World,
    graph: &Graph,
    layout: &ForceLayout,
    theme: &GraphTheme,
    highlight: Highlight<'_>,
    zoom: f64,
    visible: Option<[f64; 4]>,
) {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let app_theme = rndr_core::theme_of(world);
    let label = theme.label.unwrap_or(app_theme.text);
    let focus_ring = theme.focus_ring.unwrap_or(app_theme.selection);
    for edge in &graph.edges {
        let (Some(a), Some(b)) = (layout.position(&edge.from), layout.position(&edge.to)) else {
            continue;
        };
        if graph.node(&edge.from).is_none() || graph.node(&edge.to).is_none() {
            continue;
        }
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let reach = (a[0] - b[0]).hypot(a[1] - b[1]) / 2.0 + 40.0;
        if !overlaps(mid, reach, visible) {
            continue;
        }
        let control = edge_control(a, b, edge.style.bend);
        let mut path = Path::builder();
        path.move_to(point(a)).quad_to(point(control), point(b));
        let opacity = highlight.edge_opacity(&edge.from, &edge.to, theme.dim);
        let stroke = Stroke::solid(edge.style.width).dashed(edge.style.dash.clone());
        canvas.stroke(path.build(), faded(edge.style.color, opacity), stroke);
    }
    for node in &graph.nodes {
        let Some(at) = layout.position(&node.id) else {
            continue;
        };
        if !overlaps(at, node.radius + 12.0, visible) {
            continue;
        }
        let opacity = highlight.opacity(&node.id, theme.dim);
        let selected = highlight.selected == Some(node.id.as_str());
        let hovered = highlight.hovered == Some(node.id.as_str());
        let (pad, glow) = if selected {
            (6.0, 1.0)
        } else if hovered {
            (4.0, 0.8)
        } else {
            (2.0, 0.4)
        };
        let ring = (node.radius + pad) as f32;
        canvas.stroke(
            Path::ellipse(point(at), [ring, ring]),
            faded(node.style.glow, glow * opacity),
            Stroke::solid(if selected { 3.0 } else { 2.0 }),
        );
        if highlight.keyboard == Some(node.id.as_str()) {
            // Two view points wide, clear of the glow, whatever the zoom.
            let r = (node.radius + pad + 4.0 / zoom) as f32;
            canvas.stroke(
                Path::ellipse(point(at), [r, r]),
                focus_ring,
                Stroke::solid((2.0 / zoom) as f32),
            );
        }
        canvas.fill_stroke(
            node_path(node, at),
            faded(node.style.fill, opacity),
            FillRule::NonZero,
            faded(node.style.stroke, opacity),
            Stroke::solid((1.4 / zoom) as f32),
        );
        let focused = highlight
            .focus
            .is_some_and(|f| f.amount > 0.5 && f.kept.contains(&node.id));
        let labelled = zoom >= theme.labels_from_zoom || selected || hovered || focused;
        if labelled && !node.label.is_empty() && label.a > 0.0 {
            let size = theme.label_size / zoom as f32;
            canvas.text(
                world,
                TextSource {
                    text: node.label.clone(),
                    style: rndr_core::TextStyle {
                        family: theme.font.clone(),
                        size,
                        weight: if selected { 600 } else { 500 },
                        ..rndr_core::TextStyle::default()
                    },
                    spans: Vec::new(),
                    max_width: f32::INFINITY,
                    origin: [
                        at[0] as f32 + node.radius as f32 + 6.0 / zoom as f32,
                        at[1] as f32 - size * 0.62,
                    ],
                    color: faded(label, opacity),
                },
            );
        }
    }
}
