//! A small overview of the whole board in a corner of the canvas.
//!
//! The map shows where content is as a coarse silhouette, and the part of
//! the board in view as an outlined rectangle. Pressing or dragging on it
//! moves the view there. It is drawn by [`crate::view`] when
//! [`CanvasView::minimap`](crate::view::CanvasView::minimap) is on.
//!
//! The silhouette is an occupancy grid of the map's cells, merged into runs
//! along each row, so it costs the same to draw however many nodes there
//! are.
use rndr_canvas::{Camera, Content, Node, Rect as SceneRect, SceneIndex, Vec2};
use rndr_core::{Color, Rect};
use rndr_paint::{Canvas, FillRule, Path, Stroke};

/// Map size in view points.
pub const SIZE: [f32; 2] = [200.0, 136.0];
/// Gap between the map and the canvas edges.
pub const MARGIN: f32 = 16.0;
/// Inner padding between the map's edge and the board.
const PAD: f32 = 8.0;
/// Silhouette cell size in view points.
const CELL: f32 = 2.0;

/// Where the map sits in a canvas of `size` (view points, relative to the
/// canvas): the bottom-right corner. `None` when the canvas is too small to
/// spare the room.
pub fn placement(size: [f32; 2]) -> Option<Rect> {
    let (w, h) = (SIZE[0] + MARGIN * 2.0, SIZE[1] + MARGIN * 2.0);
    (size[0] >= w * 2.0 && size[1] >= h * 2.0).then(|| Rect {
        x: size[0] - SIZE[0] - MARGIN,
        y: size[1] - SIZE[1] - MARGIN,
        w: SIZE[0],
        h: SIZE[1],
    })
}

/// The scene rectangle in view of a camera over a canvas of `size`.
pub fn visible(camera: Camera, size: [f32; 2]) -> SceneRect {
    let a = camera.view_to_scene(Vec2::new(0.0, 0.0));
    let b = camera.view_to_scene(Vec2::new(f64::from(size[0]), f64::from(size[1])));
    SceneRect::new(a.x, a.y, b.x - a.x, b.y - a.y)
}

/// How the map relates scene points to map points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    /// The map, in view points.
    pub map: Rect,
    /// The scene rectangle the map shows: content and view together.
    pub world: SceneRect,
    /// The scene rectangle in view, outlined on the map.
    pub view: SceneRect,
    scale: f64,
    offset: [f64; 2],
}

impl Projection {
    /// Fits `world` into `map`, centred, keeping its proportions, with
    /// `view` outlined.
    pub fn new(map: Rect, world: SceneRect, view: SceneRect) -> Self {
        let inner = [
            f64::from(map.w - PAD * 2.0).max(1.0),
            f64::from(map.h - PAD * 2.0).max(1.0),
        ];
        let scale = (inner[0] / world.width.max(1.0)).min(inner[1] / world.height.max(1.0));
        let offset = [
            f64::from(map.x + PAD) + (inner[0] - world.width * scale) / 2.0 - world.x * scale,
            f64::from(map.y + PAD) + (inner[1] - world.height * scale) / 2.0 - world.y * scale,
        ];
        Self {
            map,
            world,
            view,
            scale,
            offset,
        }
    }

    /// A scene point on the map, in view points.
    pub fn to_map(&self, p: Vec2) -> [f32; 2] {
        [
            (p.x * self.scale + self.offset[0]) as f32,
            (p.y * self.scale + self.offset[1]) as f32,
        ]
    }

    /// The scene point under a map point.
    pub fn to_scene(&self, p: [f32; 2]) -> Vec2 {
        Vec2::new(
            (f64::from(p[0]) - self.offset[0]) / self.scale,
            (f64::from(p[1]) - self.offset[1]) / self.scale,
        )
    }

    fn rect_on_map(&self, r: SceneRect) -> Rect {
        let a = self.to_map(Vec2::new(r.x, r.y));
        let b = self.to_map(Vec2::new(r.x + r.width, r.y + r.height));
        Rect {
            x: a[0],
            y: a[1],
            w: b[0] - a[0],
            h: b[1] - a[1],
        }
    }
}

/// The projection for `nodes` seen through `camera` on a canvas of `size`,
/// or `None` when there is no room for the map.
pub fn projection(nodes: &[Node], camera: Camera, size: [f32; 2]) -> Option<Projection> {
    projection_of(content(nodes), camera, size)
}

/// Bounds of everything on the board, which with the view decide what the
/// map shows. `None` for an empty board.
pub fn content(nodes: &[Node]) -> Option<SceneRect> {
    SceneIndex::new(nodes).scene_bounds()
}

/// [`projection`] from content bounds already worked out.
pub fn projection_of(
    content: Option<SceneRect>,
    camera: Camera,
    size: [f32; 2],
) -> Option<Projection> {
    let map = placement(size)?;
    let view = visible(camera, size);
    let world = content.map_or(view, |content| content.union(view));
    Some(Projection::new(map, world, view))
}

/// Silhouette runs on the map for frames and for everything else, at any
/// depth: each visible node marks the cells its bounds cover, and marked
/// cells merge along rows. Groups draw only through their children.
fn runs(nodes: &[Node], projection: &Projection) -> [Vec<Rect>; 2] {
    let map = projection.map;
    let cols = (map.w / CELL).ceil() as usize;
    let rows = (map.h / CELL).ceil() as usize;
    let mut frames = vec![false; cols * rows];
    let mut shapes = vec![false; cols * rows];
    let index = SceneIndex::new(nodes);
    let cell = |v: f32, origin: f32, n: usize| {
        (((v - origin) / CELL).floor().max(0.0) as usize).min(n.saturating_sub(1))
    };
    for node in nodes {
        if !node.visible
            || matches!(node.content, Content::Group)
            || index.ancestors(node).iter().any(|a| !a.visible)
        {
            continue;
        }
        let r = projection.rect_on_map(index.bounds(node));
        let (x0, x1) = (cell(r.x, map.x, cols), cell(r.x + r.w, map.x, cols));
        let (y0, y1) = (cell(r.y, map.y, rows), cell(r.y + r.h, map.y, rows));
        let grid = if matches!(node.content, Content::Frame { .. }) {
            &mut frames
        } else {
            &mut shapes
        };
        for row in y0..=y1 {
            grid[row * cols + x0..=row * cols + x1].fill(true);
        }
    }
    [frames, shapes].map(|cells| {
        let mut runs = Vec::new();
        for row in 0..rows {
            let mut col = 0;
            while col < cols {
                if !cells[row * cols + col] {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < cols && cells[row * cols + col] {
                    col += 1;
                }
                runs.push(Rect {
                    x: map.x + start as f32 * CELL,
                    y: map.y + row as f32 * CELL,
                    w: (col - start) as f32 * CELL,
                    h: CELL,
                });
            }
        }
        runs
    })
}

fn fill_runs(canvas: &mut Canvas, runs: &[Rect], color: Color) {
    if runs.is_empty() {
        return;
    }
    let mut path = Path::builder();
    for r in runs {
        path.move_to([r.x, r.y])
            .line_to([r.x + r.w, r.y])
            .line_to([r.x + r.w, r.y + r.h])
            .line_to([r.x, r.y + r.h])
            .close();
    }
    canvas.fill(path.build(), color, FillRule::NonZero);
}

/// The content drawn on a map, kept to draw again while neither the nodes
/// nor what the map shows have changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Silhouette {
    map: Rect,
    world: SceneRect,
    frames: Vec<Rect>,
    shapes: Vec<Rect>,
}

impl Silhouette {
    pub fn new(nodes: &[Node], projection: &Projection) -> Self {
        let [frames, shapes] = runs(nodes, projection);
        Self {
            map: projection.map,
            world: projection.world,
            frames,
            shapes,
        }
    }

    /// Drawn for the same map of the same part of the board as
    /// `projection`, so it can stand for the same nodes.
    pub fn fits(&self, projection: &Projection) -> bool {
        self.map == projection.map && self.world == projection.world
    }
}

/// Map colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapTheme {
    pub fill: Color,
    pub border: Color,
    pub content: Color,
    pub view: Color,
}

/// Paints the map into `canvas`, whose current transform maps the canvas's
/// view points (origin at its top-left) to the window.
pub fn paint(canvas: &mut Canvas, nodes: &[Node], projection: &Projection, theme: MinimapTheme) {
    paint_silhouette(
        canvas,
        &Silhouette::new(nodes, projection),
        projection,
        theme,
    );
}

/// [`paint`] with content already worked out, for hosts that keep a
/// [`Silhouette`] between frames.
pub fn paint_silhouette(
    canvas: &mut Canvas,
    silhouette: &Silhouette,
    projection: &Projection,
    theme: MinimapTheme,
) {
    let map = projection.map;
    canvas.fill_stroke(
        Path::round_rect(map, 10.0),
        theme.fill,
        FillRule::NonZero,
        theme.border,
        Stroke::solid(1.0),
    );
    fill_runs(
        canvas,
        &silhouette.frames,
        theme.content.with_alpha(theme.content.a * 0.35),
    );
    fill_runs(canvas, &silhouette.shapes, theme.content);
    let view = projection.rect_on_map(projection.view);
    canvas.fill_stroke(
        Path::round_rect(view, 2.0),
        theme.view.with_alpha(theme.view.a * 0.12),
        FillRule::NonZero,
        theme.view,
        Stroke::solid(1.5),
    );
}

/// Marks points on the map, such as where other people's pointers are, as
/// small dots in their colours.
pub fn paint_marks(canvas: &mut Canvas, projection: &Projection, marks: &[(Vec2, Color)]) {
    let map = projection.map;
    for (at, color) in marks {
        let [x, y] = projection.to_map(*at);
        if map.contains(x, y) {
            canvas.fill_stroke(
                Path::ellipse([x, y], [3.0, 3.0]),
                *color,
                FillRule::NonZero,
                Color::rgba(1.0, 1.0, 1.0, 1.0),
                Stroke::solid(1.0),
            );
        }
    }
}
