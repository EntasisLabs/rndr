//! Editor chrome drawn over the scene: hover outline, selection frame and
//! handles, marquee, lasso, eraser trail and snap guides. Drawn in scene
//! coordinates with sizes divided by the zoom, so it keeps a constant size
//! on screen.

use crate::editor::{handle_points, rotate_point, CanvasEditor, HANDLE_SIZE};
use rndr_canvas::layout::Axis;
use rndr_canvas::text::TextMeasure;
use rndr_canvas::{LineGeometry, Rect as CanvasRect, SceneIndex, Vec2};
use rndr_core::{Color, Rect};
use rndr_paint::{Canvas, Cap, FillRule, Path, Stroke};

/// Overlay colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayTheme {
    pub accent: Color,
    pub handle_fill: Color,
    pub guide: Color,
    pub marquee_fill: Color,
    pub eraser: Color,
    /// The laser pointer's fading trail.
    pub laser: Color,
    /// The board overview, when [`crate::view::CanvasView::minimap`] is on.
    pub minimap: crate::minimap::MinimapTheme,
    /// Dots of the background grid.
    pub grid: Color,
}

impl Default for OverlayTheme {
    fn default() -> Self {
        Self::from_theme(&rndr_ui::UiTheme::default())
    }
}

impl OverlayTheme {
    /// Selection, guides and the eraser trail in `theme`'s colors, so an
    /// application palette reaches the canvas chrome too.
    pub fn from_theme(theme: &rndr_ui::UiTheme) -> Self {
        use rndr_ui::Token;
        Self {
            accent: theme.color(Token::Accent),
            handle_fill: theme.color(Token::OnAccent),
            guide: theme.color(Token::HuePink),
            marquee_fill: theme.color(Token::Accent).with_alpha(0.08),
            eraser: theme.color(Token::Secondary).with_alpha(0.35),
            laser: theme.color(Token::HueRed),
            minimap: crate::minimap::MinimapTheme {
                fill: theme.color(Token::Raised).with_alpha(0.94),
                border: theme.color(Token::SubtleStroke),
                content: theme.color(Token::Tertiary).with_alpha(0.55),
                view: theme.color(Token::Accent),
            },
            grid: theme.color(Token::Secondary).with_alpha(0.35),
        }
    }
}

fn p(v: Vec2) -> [f32; 2] {
    [v.x as f32, v.y as f32]
}

fn outline(canvas: &mut Canvas, points: &[Vec2], color: Color, width: f32) {
    if points.len() < 2 {
        return;
    }
    let pts: Vec<[f32; 2]> = points.iter().map(|v| p(*v)).collect();
    canvas.stroke(Path::polygon(&pts), color, Stroke::solid(width));
}

fn square(canvas: &mut Canvas, at: Vec2, size: f32, theme: &OverlayTheme, width: f32) {
    let half = size / 2.0;
    let rect = Rect {
        x: at.x as f32 - half,
        y: at.y as f32 - half,
        w: size,
        h: size,
    };
    canvas.fill_stroke(
        Path::round_rect(rect, size * 0.2),
        theme.handle_fill,
        FillRule::NonZero,
        theme.accent,
        Stroke::solid(width),
    );
}

fn corners(r: CanvasRect) -> Vec<Vec2> {
    r.corners().to_vec()
}

/// Paints the editor's overlay; call after painting the scene with the
/// same camera.
pub fn paint_overlay(
    canvas: &mut Canvas,
    editor: &CanvasEditor,
    measure: &dyn TextMeasure,
    theme: &OverlayTheme,
) {
    let zoom = editor.camera.zoom.max(1e-6) as f32;
    let px = 1.0 / zoom;
    let nodes = editor.shown_nodes();
    let index = SceneIndex::with_measure(&nodes, measure);
    let state = editor.overlay();

    let node_outline = |canvas: &mut Canvas, id: &str, width: f32| {
        let Some(node) = index.get(id) else { return };
        let m = index.world_matrix(node);
        if let Some(line) = LineGeometry::of(node) {
            // Along the curve of a bent line.
            let mut b = Path::builder();
            b.move_to(p(m.apply(line.start)))
                .quad_to(p(m.apply(line.control())), p(m.apply(line.end)));
            canvas.stroke(
                b.build(),
                theme.accent,
                Stroke::solid(width).with_cap(Cap::Round),
            );
            return;
        }
        let (w, h) = index.dimensions(node);
        let pts: Vec<Vec2> = CanvasRect::new(0.0, 0.0, w, h)
            .corners()
            .iter()
            .map(|c| m.apply(*c))
            .collect();
        outline(canvas, &pts, theme.accent, width);
    };

    if let Some(hover) = &state.hover {
        if !editor.selection().contains(hover) {
            node_outline(canvas, hover, px * 1.5);
        }
    }
    if let Some(id) = editor.editing_text() {
        node_outline(canvas, id, px);
    }
    let selected = index.selection_roots(editor.selection());
    if selected.len() > 1 {
        for node in &selected {
            node_outline(canvas, &node.id, px);
        }
    }
    let frame = state
        .rotating
        .or_else(|| index.selection_frame(editor.selection()));
    if let (Some(frame), false) = (frame, selected.is_empty()) {
        let single_line = selected.len() == 1 && LineGeometry::of(selected[0]).is_some();
        if single_line {
            let node = selected[0];
            let line = LineGeometry::of(node).expect("checked above");
            let m = index.world_matrix(node);
            node_outline(canvas, &node.id, px);
            for end in [line.start, line.end] {
                square(canvas, m.apply(end), HANDLE_SIZE * px, theme, px);
            }
            // The bend handle, round, at the middle of the curve.
            let mid = m.apply(line.point_at(0.5));
            let r = HANDLE_SIZE * px * 0.45;
            canvas.fill_stroke(
                Path::ellipse(p(mid), [r, r]),
                theme.handle_fill,
                FillRule::NonZero,
                theme.accent,
                Stroke::solid(px),
            );
        } else {
            let box_points: Vec<Vec2> =
                corners(CanvasRect::new(0.0, 0.0, frame.width, frame.height))
                    .into_iter()
                    .map(|c| frame.matrix.apply(c))
                    .collect();
            outline(canvas, &box_points, theme.accent, px * 1.5);
            let top = frame.matrix.apply(Vec2::new(frame.width / 2.0, 0.0));
            let knob = rotate_point(&frame, editor.camera.zoom);
            canvas.stroke(Path::line(p(top), p(knob)), theme.accent, Stroke::solid(px));
            canvas.fill_stroke(
                Path::ellipse(p(knob), [HANDLE_SIZE * px * 0.6; 2]),
                theme.handle_fill,
                FillRule::NonZero,
                theme.accent,
                Stroke::solid(px),
            );
            for (_, at) in handle_points(&frame) {
                square(canvas, at, HANDLE_SIZE * px, theme, px);
            }
        }
    }
    if let Some(m) = state.marquee {
        let r = Rect {
            x: m.x as f32,
            y: m.y as f32,
            w: m.width as f32,
            h: m.height as f32,
        };
        canvas.fill_stroke(
            Path::round_rect(r, 0.0),
            theme.marquee_fill,
            FillRule::NonZero,
            theme.accent,
            Stroke::solid(px),
        );
    }
    if state.lasso.len() > 1 {
        let pts: Vec<[f32; 2]> = state.lasso.iter().map(|v| p(*v)).collect();
        canvas.fill_stroke(
            Path::polygon(&pts),
            theme.marquee_fill,
            FillRule::EvenOdd,
            theme.accent,
            Stroke::solid(px).dashed(vec![4.0 * px, 3.0 * px]),
        );
    }
    let trail = &state.eraser;
    for pair in trail.windows(2) {
        canvas.stroke(
            Path::line(p(pair[0]), p(pair[1])),
            theme.eraser,
            Stroke::solid(8.0 * px).with_cap(Cap::Round),
        );
    }
    // The laser trail narrows and fades toward its tail.
    let fade = crate::editor::LASER_FADE_MS;
    for pair in state.laser.windows(2) {
        let life = (1.0 - pair[1].1 / fade).clamp(0.0, 1.0) as f32;
        if life <= 0.0 {
            continue;
        }
        canvas.stroke(
            Path::line(p(pair[0].0), p(pair[1].0)),
            theme.laser.with_alpha(theme.laser.a * life),
            Stroke::solid((2.0 + 3.0 * life) * px).with_cap(Cap::Round),
        );
    }
    if let [(at, age)] = state.laser.as_slice() {
        let life = (1.0 - age / fade).clamp(0.0, 1.0) as f32;
        canvas.fill(
            Path::ellipse(p(*at), [2.5 * px, 2.5 * px]),
            theme.laser.with_alpha(theme.laser.a * life),
            FillRule::NonZero,
        );
    }
    for guide in &state.guides {
        let (a, b) = match guide.axis {
            Axis::X => (
                Vec2::new(guide.value, guide.from),
                Vec2::new(guide.value, guide.to),
            ),
            Axis::Y => (
                Vec2::new(guide.from, guide.value),
                Vec2::new(guide.to, guide.value),
            ),
        };
        canvas.stroke(Path::line(p(a), p(b)), theme.guide, Stroke::solid(px));
    }
}

/// Draws other people on the board ([`CanvasEditor::peers`]): each one's
/// selection outlined in their colour, and their pointer as an arrow with
/// their name beside it, the same size at any zoom. Call after
/// [`paint_overlay`], with the canvas transform still mapping scene points.
pub fn paint_peers(
    canvas: &mut Canvas,
    world: &rndr_core::World,
    editor: &CanvasEditor,
    measure: &dyn TextMeasure,
) {
    let peers: Vec<&crate::editor::Peer> = editor.peers_here().collect();
    if peers.is_empty() {
        return;
    }
    let camera = editor.camera;
    let px = 1.0 / camera.zoom.max(1e-6) as f32;
    let nodes = editor.shown_nodes();
    let index = SceneIndex::with_measure(&nodes, measure);
    for peer in &peers {
        let color = crate::paint::parse_color(&peer.color);
        for node in peer.selection.iter().filter_map(|id| index.get(id)) {
            let m = index.world_matrix(node);
            if let Some(line) = LineGeometry::of(node) {
                let pts: Vec<[f32; 2]> = (0..=16)
                    .map(|i| p(m.apply(line.point_at(f64::from(i) / 16.0))))
                    .collect();
                let mut path = Path::builder();
                path.move_to(pts[0]);
                for q in &pts[1..] {
                    path.line_to(*q);
                }
                canvas.stroke(
                    path.build(),
                    color,
                    Stroke::solid(2.0 * px).with_cap(Cap::Round),
                );
                continue;
            }
            let (w, h) = index.dimensions(node);
            let corners =
                [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| p(m.apply(Vec2::new(x, y))));
            canvas.stroke(Path::polygon(&corners), color, Stroke::solid(2.0 * px));
        }
    }
    // Pointers and names in view points.
    canvas.push_transform(crate::paint::affine(camera.matrix().inverse()));
    let font = editor.style.font_family.clone();
    for peer in &peers {
        let Some(at) = peer.pointer else { continue };
        let color = crate::paint::parse_color(&peer.color);
        let o = camera.scene_to_view(at);
        let [x, y] = [o.x as f32, o.y as f32];
        let arrow =
            [[0.0, 0.0], [0.0, 17.0], [4.6, 13.0], [11.5, 12.5]].map(|[dx, dy]| [x + dx, y + dy]);
        canvas.fill_stroke(
            Path::polygon(&arrow),
            color,
            FillRule::NonZero,
            Color::rgba(1.0, 1.0, 1.0, 1.0),
            Stroke::solid(1.5),
        );
        if peer.name.is_empty() {
            continue;
        }
        let size = 12.0;
        let width = measure.width(
            &peer.name,
            &rndr_canvas::text::Font {
                family: &font,
                size: f64::from(size),
                weight: 600,
                style: rndr_canvas::FontStyle::Normal,
            },
        ) as f32;
        let pill = Rect {
            x: x + 10.0,
            y: y + 18.0,
            w: width + 12.0,
            h: size + 8.0,
        };
        canvas.fill(
            Path::round_rect(pill, pill.h / 2.0),
            color,
            FillRule::NonZero,
        );
        canvas.text(
            world,
            rndr_paint::TextSource {
                text: peer.name.clone(),
                style: rndr_core::TextStyle {
                    family: font.clone(),
                    size,
                    weight: 600,
                    ..rndr_core::TextStyle::default()
                },
                spans: Vec::new(),
                max_width: f32::INFINITY,
                origin: [pill.x + 6.0, pill.y + 3.0],
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            },
        );
    }
    canvas.pop_transform();
}
