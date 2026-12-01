use rndr_canvas::*;
use rndr_canvas_ui::editor::*;
use std::sync::Arc;

struct Rig {
    editor: CanvasEditor,
    time: f64,
}

impl Rig {
    fn new() -> Self {
        let store = Arc::new(MemoryStore::new());
        store
            .create(CreateRequest {
                id: "doc".into(),
                title: "Doc".into(),
                scene: Scene::default(),
            })
            .unwrap();
        Self {
            editor: CanvasEditor::open(store, "doc").unwrap(),
            time: 0.0,
        }
    }

    fn frame(
        &mut self,
        pointer: Option<PointerInput>,
        keys: Vec<(Key, Modifiers)>,
        mods: Modifiers,
    ) {
        self.time += 16.0;
        let input = EditorInput {
            pointer,
            modifiers: mods,
            keys,
            viewport: [800.0, 600.0],
            time_ms: self.time,
            ..EditorInput::default()
        };
        self.editor.handle(&input, &EstimateMeasure);
    }

    fn drag(&mut self, from: [f32; 2], to: [f32; 2], mods: Modifiers) {
        let p = |position, pressed, down, released| PointerInput {
            position,
            pressed,
            down,
            released,
            ..PointerInput::default()
        };
        self.frame(Some(p(from, true, true, false)), vec![], mods);
        let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        self.frame(Some(p(mid, false, true, false)), vec![], mods);
        self.frame(Some(p(to, false, true, false)), vec![], mods);
        self.frame(Some(p(to, false, false, true)), vec![], mods);
        self.time += 1000.0;
    }

    fn click(&mut self, at: [f32; 2], mods: Modifiers) {
        self.frame(
            Some(PointerInput {
                position: at,
                pressed: true,
                down: true,
                ..PointerInput::default()
            }),
            vec![],
            mods,
        );
        self.frame(
            Some(PointerInput {
                position: at,
                released: true,
                ..PointerInput::default()
            }),
            vec![],
            mods,
        );
    }

    fn key(&mut self, key: Key, mods: Modifiers) {
        self.frame(None, vec![(key, mods)], mods);
    }

    fn nodes(&self) -> Vec<Node> {
        self.editor.mutation().document.scene.nodes.clone()
    }
}

const NONE: Modifiers = Modifiers {
    shift: false,
    alt: false,
    primary: false,
};
const CMD: Modifiers = Modifiers {
    shift: false,
    alt: false,
    primary: true,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    alt: false,
    primary: false,
};

#[test]
fn drawing_a_rectangle_is_one_undoable_step() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [110.0, 60.0], NONE);
    let nodes = rig.nodes();
    assert_eq!(nodes.len(), 1);
    let t = nodes[0].transform;
    assert_eq!((t.x, t.y, t.width, t.height), (10.0, 10.0, 100.0, 50.0));
    assert_eq!(rig.editor.selection(), [nodes[0].id.clone()]);
    assert_eq!(rig.editor.tool(), Tool::Select);
    assert_eq!(rig.editor.mutation().document.revision, 1);
    rig.key(Key::Char('z'), CMD);
    assert!(rig.nodes().is_empty());
    rig.key(Key::Char('z'), Modifiers { shift: true, ..CMD });
    assert_eq!(rig.nodes().len(), 1);
}

#[test]
fn select_move_with_preview_then_commit() {
    let mut rig = Rig::new();
    rig.editor.style.fill = "#ff0000".into();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    rig.key(Key::Escape, NONE);
    assert!(rig.editor.selection().is_empty());
    let p = |position, pressed, down, released| PointerInput {
        position,
        pressed,
        down,
        released,
        ..PointerInput::default()
    };
    rig.frame(Some(p([30.0, 30.0], true, true, false)), vec![], NONE);
    rig.frame(Some(p([130.0, 30.0], false, true, false)), vec![], NONE);
    // Mid-gesture the document is unchanged; the preview moved.
    assert_eq!(rig.nodes()[0].transform.x, 10.0);
    assert_eq!(rig.editor.nodes()[0].transform.x, 110.0);
    rig.frame(Some(p([130.0, 30.0], false, false, true)), vec![], NONE);
    assert_eq!(rig.nodes()[0].transform.x, 110.0);
    assert_eq!(rig.editor.mutation().undo_label.as_deref(), Some("Move"));
}

#[test]
fn marquee_group_duplicate_and_delete() {
    let mut rig = Rig::new();
    for x in [10.0, 100.0] {
        rig.editor.set_tool(Tool::Ellipse);
        rig.drag([x, 10.0], [x + 40.0, 50.0], NONE);
    }
    rig.key(Key::Escape, NONE);
    rig.drag([0.0, 0.0], [200.0, 100.0], NONE);
    assert_eq!(rig.editor.selection().len(), 2);
    rig.key(Key::Char('g'), CMD);
    let groups = rig
        .nodes()
        .iter()
        .filter(|n| matches!(n.content, Content::Group))
        .count();
    assert_eq!(groups, 1);
    assert_eq!(rig.editor.selection().len(), 1);
    rig.key(Key::Char('d'), CMD);
    assert_eq!(rig.nodes().len(), 6);
    rig.key(Key::Delete, NONE);
    assert_eq!(rig.nodes().len(), 3);
    let group = rig
        .nodes()
        .iter()
        .find(|n| matches!(n.content, Content::Group))
        .unwrap()
        .id
        .clone();
    rig.editor.select(&[group]);
    rig.key(Key::Char('g'), Modifiers { shift: true, ..CMD });
    assert_eq!(rig.nodes().len(), 2);
}

#[test]
fn pen_strokes_record_pressure_and_erasing_splits_them() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Pen);
    let samples: Vec<Sample> = (0..=20)
        .map(|i| Sample {
            position: [10.0 + i as f32 * 10.0, 50.0],
            pressure: Some(0.7),
            tilt: None,
            time_ms: i as f64 * 8.0,
        })
        .collect();
    let pen = |pressed, down, released, samples: Vec<Sample>| PointerInput {
        position: samples.last().map_or([210.0, 50.0], |s| s.position),
        pressed,
        down,
        released,
        kind: PointerKind::Pen,
        samples,
        ..PointerInput::default()
    };
    rig.frame(
        Some(pen(true, true, false, samples[..1].to_vec())),
        vec![],
        NONE,
    );
    rig.frame(
        Some(pen(false, true, false, samples[1..].to_vec())),
        vec![],
        NONE,
    );
    rig.frame(Some(pen(false, false, true, vec![])), vec![], NONE);
    let nodes = rig.nodes();
    let Content::Ink { points, input, .. } = &nodes[0].content else {
        panic!()
    };
    assert_eq!(*input, InputKind::Pen);
    assert_eq!(points.len(), 21);
    assert_eq!(points[3].pressure, Some(0.699999988079071));
    rig.editor.set_tool(Tool::Eraser);
    rig.drag([110.0, 40.0], [110.0, 60.0], NONE);
    let inks = rig
        .nodes()
        .iter()
        .filter(|n| matches!(n.content, Content::Ink { .. }))
        .count();
    assert_eq!(inks, 2);
}

#[test]
fn typing_creates_text_and_double_click_edits_it() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Text);
    rig.click([50.0, 50.0], NONE);
    assert!(rig.editor.editing_text().is_some());
    rig.editor.handle(
        &EditorInput {
            text: "Hi".into(),
            viewport: [800.0, 600.0],
            ..EditorInput::default()
        },
        &EstimateMeasure,
    );
    assert!(rig.nodes().is_empty(), "nothing is saved while typing");
    rig.key(Key::Escape, NONE);
    let nodes = rig.nodes();
    assert!(matches!(&nodes[0].content, Content::Text { text, .. } if text == "Hi"));
    rig.editor.set_tool(Tool::Select);
    let at = [
        nodes[0].transform.x as f32 + 5.0,
        nodes[0].transform.y as f32 + 10.0,
    ];
    rig.click(at, NONE);
    rig.click(at, NONE);
    assert!(rig.editor.editing_text().is_some());
    rig.editor.handle(
        &EditorInput {
            text: "!".into(),
            viewport: [800.0, 600.0],
            ..EditorInput::default()
        },
        &EstimateMeasure,
    );
    rig.key(Key::Escape, NONE);
    assert!(matches!(&rig.nodes()[0].content, Content::Text { text, .. } if text == "Hi!"));
}

#[test]
fn resize_handle_and_arrows_and_wheel_zoom() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [110.0, 110.0], NONE);
    rig.drag([110.0, 110.0], [210.0, 160.0], NONE);
    let t = rig.nodes()[0].transform;
    assert_eq!((t.width, t.height), (200.0, 150.0));
    rig.key(Key::Right, SHIFT);
    assert_eq!(rig.nodes()[0].transform.x, 20.0);
    rig.editor.set_tool(Tool::Arrow);
    rig.drag([300.0, 300.0], [400.0, 310.0], SHIFT);
    let arrow = rig.nodes().last().cloned().unwrap();
    let line = LineGeometry::of(&arrow).unwrap();
    assert!(
        line.end_arrow && (line.end.y - line.start.y).abs() < 1e-9,
        "snapped flat: {line:?}"
    );
    let before = rig.editor.camera;
    rig.editor.handle(
        &EditorInput {
            pointer: Some(PointerInput {
                position: [100.0, 100.0],
                ..PointerInput::default()
            }),
            scroll: [0.0, 50.0],
            modifiers: CMD,
            viewport: [800.0, 600.0],
            ..EditorInput::default()
        },
        &EstimateMeasure,
    );
    assert!(rig.editor.camera.zoom > before.zoom);
    let still = rig.editor.camera.view_to_scene(Vec2::new(100.0, 100.0));
    assert!((still.x - 100.0).abs() < 1e-9 && (still.y - 100.0).abs() < 1e-9);
}

#[test]
fn shapes_drawn_inside_a_frame_become_its_children() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Frame);
    rig.drag([0.0, 0.0], [300.0, 300.0], NONE);
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([50.0, 50.0], [100.0, 100.0], NONE);
    let nodes = rig.nodes();
    let frame = nodes
        .iter()
        .find(|n| matches!(n.content, Content::Frame { .. }))
        .unwrap();
    let rect = nodes
        .iter()
        .find(|n| matches!(n.content, Content::Shape { .. }))
        .unwrap();
    assert_eq!(rect.parent_id.as_ref(), Some(&frame.id));
    rig.editor.toggle_locked(&frame.id);
    rig.editor.set_tool(Tool::Select);
    rig.click([75.0, 75.0], NONE);
    assert!(
        rig.editor.selection().is_empty(),
        "locked frame's child is not editable"
    );
}

#[test]
fn line_arrow_and_frame_preview_follow_the_drag() {
    for tool in [Tool::Rectangle, Tool::Line, Tool::Arrow, Tool::Frame] {
        let mut rig = Rig::new();
        rig.editor.set_tool(tool);
        let p = |position: [f32; 2], pressed| PointerInput {
            position,
            pressed,
            down: true,
            ..PointerInput::default()
        };
        rig.frame(Some(p([10.0, 10.0], true)), vec![], NONE);
        rig.frame(Some(p([60.0, 30.0], false)), vec![], NONE);
        rig.frame(Some(p([210.0, 110.0], false)), vec![], NONE);
        let draft = rig.editor.nodes();
        assert_eq!(draft.len(), 1, "{tool:?}");
        let bounds = SceneIndex::new(&draft).bounds(&draft[0]);
        assert!(bounds.width >= 199.0, "{tool:?}: {bounds:?}");
    }
}

#[test]
fn distribute_spaces_three_objects_and_zoom_fits_the_selection() {
    let mut rig = Rig::new();
    let shape = |id: &str, x: f64| {
        Operation::put(Node::new(
            id,
            Content::Shape {
                shape: ShapeKind::Rectangle,
                fill: "#ffd166".into(),
                stroke: "transparent".into(),
                stroke_width: 0.0,
                line: None,
            },
            Transform {
                x,
                y: 0.0,
                width: 20.0,
                height: 20.0,
                rotation: 0.0,
            },
        ))
    };
    rig.editor.commit(
        "Seed",
        vec![shape("a", 0.0), shape("b", 30.0), shape("c", 200.0)],
    );
    let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    rig.editor.select(&ids[..2]);
    assert!(!rig.editor.distribute(Axis::X), "needs three");
    rig.editor.select(&ids);
    assert!(rig.editor.distribute(Axis::X));
    let x = |id: &str| {
        rig.editor
            .nodes()
            .into_iter()
            .find(|n| n.id == id)
            .unwrap()
            .transform
            .x
    };
    assert_eq!(x("b"), 100.0);

    rig.editor.select(&["c".to_string()]);
    rig.editor
        .zoom_to_selection([400.0, 400.0], &rndr_canvas::EstimateMeasure);
    let center = rig.editor.camera.scene_to_view(Vec2::new(210.0, 10.0));
    assert!((center.x - 200.0).abs() < 1.0 && (center.y - 200.0).abs() < 1.0);
    assert!(rig.editor.camera.zoom > 2.0, "{}", rig.editor.camera.zoom);
}

#[test]
fn a_preview_shows_proposed_edits_without_saving_them() {
    let mut rig = Rig::new();
    let note = Operation::put(Node::new(
        "proposed",
        Content::Shape {
            shape: ShapeKind::Ellipse,
            fill: "#8ecae6".into(),
            stroke: "transparent".into(),
            stroke_width: 0.0,
            line: None,
        },
        Transform {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            rotation: 0.0,
        },
    ));
    rig.editor.set_preview(Some(vec![note]));
    assert!(rig.editor.previewing());
    assert_eq!(rig.editor.nodes().len(), 1);
    assert!(
        rig.editor.mutation().document.scene.nodes.is_empty(),
        "nothing saved"
    );
    assert_eq!(rig.editor.mutation().document.revision, 0);
    rig.editor.set_preview(None);
    assert!(rig.editor.nodes().is_empty());
}

mod arrows {
    use super::*;

    fn arrow_of(nodes: &[Node]) -> Node {
        nodes
            .iter()
            .find(|n| matches!(&n.content, Content::Shape { line: Some(l), .. } if l.end_arrow))
            .cloned()
            .expect("an arrow")
    }

    fn bindings(node: &Node) -> (Option<String>, Option<String>) {
        match &node.content {
            Content::Shape { line: Some(l), .. } => (
                l.start_binding.as_ref().map(|b| b.node_id.clone()),
                l.end_binding.as_ref().map(|b| b.node_id.clone()),
            ),
            _ => (None, None),
        }
    }

    fn end(nodes: &[Node], arrow: &Node) -> Vec2 {
        let index = SceneIndex::new(nodes);
        let g = LineGeometry::of(arrow).unwrap();
        index.world_matrix(arrow).apply(g.end)
    }

    /// Two boxes, 100 wide, at x 50 and x 400.
    fn boxes(rig: &mut Rig) -> (String, String) {
        rig.editor.set_tool(Tool::Rectangle);
        rig.drag([50.0, 100.0], [150.0, 200.0], Modifiers::default());
        rig.editor.set_tool(Tool::Rectangle);
        rig.drag([400.0, 100.0], [500.0, 200.0], Modifiers::default());
        // New nodes go to the front of the paint order; find them by place.
        let at = |x: f64| {
            rig.nodes()
                .iter()
                .find(|n| (n.transform.x - x).abs() < 1.0)
                .map(|n| n.id.clone())
                .expect("box")
        };
        (at(50.0), at(400.0))
    }

    #[test]
    fn an_arrow_drawn_between_shapes_attaches_to_both() {
        let mut rig = Rig::new();
        let (a, b) = boxes(&mut rig);
        rig.editor.set_tool(Tool::Arrow);
        rig.drag([100.0, 150.0], [450.0, 150.0], Modifiers::default());
        let nodes = rig.nodes();
        let arrow = arrow_of(&nodes);
        assert_eq!(bindings(&arrow), (Some(a), Some(b)));
        // It stops short of the second box's left edge.
        let e = end(&nodes, &arrow);
        assert!(
            (e.x - (400.0 - rndr_canvas::bindings::GAP)).abs() < 0.5,
            "{e:?}"
        );
    }

    #[test]
    fn moving_a_shape_brings_its_arrow_in_the_same_undo_step() {
        let mut rig = Rig::new();
        let (_, b) = boxes(&mut rig);
        rig.editor.set_tool(Tool::Arrow);
        rig.drag([100.0, 150.0], [450.0, 150.0], Modifiers::default());
        let before = end(&rig.nodes(), &arrow_of(&rig.nodes()));
        rig.editor.set_tool(Tool::Select);
        rig.editor.select(&[]);
        // Hollow boxes are picked up by their outline, away from handles.
        rig.drag([475.0, 100.0], [475.0, 300.0], Modifiers::default());
        let moved = rig.nodes().iter().find(|n| n.id == b).unwrap().transform;
        assert_eq!(
            (moved.y, moved.height),
            (300.0, 100.0),
            "moved, not resized"
        );
        let after = end(&rig.nodes(), &arrow_of(&rig.nodes()));
        assert!(
            after.y > before.y + 100.0,
            "followed: {before:?} -> {after:?}"
        );
        rig.editor.undo();
        let undone = end(&rig.nodes(), &arrow_of(&rig.nodes()));
        assert!(undone.distance(before) < 0.01, "one step restores both");
    }

    #[test]
    fn dragging_the_bend_handle_bows_the_arrow() {
        let mut rig = Rig::new();
        rig.editor.set_tool(Tool::Arrow);
        rig.drag([100.0, 300.0], [400.0, 300.0], Modifiers::default());
        let arrow = arrow_of(&rig.nodes());
        rig.editor.select(std::slice::from_ref(&arrow.id));
        // The middle handle sits at (250, 300); pull it up 60.
        rig.drag([250.0, 300.0], [250.0, 240.0], Modifiers::default());
        let arrow = arrow_of(&rig.nodes());
        let g = LineGeometry::of(&arrow).unwrap();
        assert!((g.bend - 60.0).abs() < 1.0, "bend {}", g.bend);
        let m = SceneIndex::new(&rig.nodes()).world_matrix(&arrow);
        let mid = m.apply(g.point_at(0.5));
        assert!(
            (mid.y - 240.0).abs() < 1.0,
            "the curve passes the handle: {mid:?}"
        );
    }
}

#[test]
fn shape_tools_draw_their_shapes_and_have_keys() {
    let mut rig = Rig::new();
    let kinds = [
        (Tool::Triangle, 'g', ShapeKind::Triangle),
        (Tool::Diamond, 'd', ShapeKind::Diamond),
        (Tool::Star, 's', ShapeKind::Star),
        (Tool::Hexagon, 'x', ShapeKind::Hexagon),
    ];
    for (i, (tool, key, kind)) in kinds.into_iter().enumerate() {
        rig.key(Key::Char(key), NONE);
        assert_eq!(rig.editor.tool(), tool);
        assert_eq!(tool.shape(), Some(kind));
        let x = 10.0 + i as f32 * 120.0;
        rig.drag([x, 10.0], [x + 100.0, 90.0], NONE);
        let nodes = rig.nodes();
        let last = nodes.last().unwrap();
        let Content::Shape { shape, .. } = &last.content else {
            panic!("{tool:?} drew {:?}", last.content)
        };
        assert_eq!(*shape, kind);
    }
    assert_eq!(rig.nodes().len(), 4);
    let mut keys: Vec<char> = Tool::ALL.iter().map(|t| t.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), Tool::ALL.len(), "every tool has its own key");
}

#[test]
fn the_highlighter_draws_wide_translucent_ink() {
    let mut rig = Rig::new();
    rig.key(Key::Char('y'), NONE);
    assert_eq!(rig.editor.tool(), Tool::Highlighter);
    rig.drag([10.0, 50.0], [200.0, 50.0], NONE);
    let nodes = rig.nodes();
    let Content::Ink { brush, .. } = &nodes[0].content else {
        panic!()
    };
    assert_eq!(brush.kind, BrushKind::Highlighter);
    assert!(brush.size >= 16.0 && brush.opacity < 1.0, "{brush:?}");
    rig.editor.set_tool(Tool::Pen);
    rig.drag([10.0, 80.0], [200.0, 80.0], NONE);
    let nodes = rig.nodes();
    let Content::Ink { brush, .. } = &nodes.last().unwrap().content else {
        panic!()
    };
    assert_eq!(brush.kind, BrushKind::Pen, "the pen is unchanged");
}

#[test]
fn the_laser_leaves_a_fading_trail_and_no_nodes() {
    let mut rig = Rig::new();
    rig.key(Key::Char('k'), NONE);
    assert_eq!(rig.editor.tool(), Tool::Laser);
    let revision = rig.editor.mutation().can_undo;
    let p = |position, pressed, down, released| PointerInput {
        position,
        pressed,
        down,
        released,
        ..PointerInput::default()
    };
    rig.frame(Some(p([10.0, 10.0], true, true, false)), vec![], NONE);
    for i in 1..=5 {
        let at = [10.0 + i as f32 * 20.0, 10.0];
        rig.frame(Some(p(at, false, true, false)), vec![], NONE);
    }
    assert!(rig.editor.overlay().laser.len() >= 5);
    assert!(rig.editor.animating());
    // Held still, the head stays lit past the fade time.
    for _ in 0..60 {
        rig.frame(Some(p([110.0, 10.0], false, true, false)), vec![], NONE);
    }
    assert_eq!(rig.editor.overlay().laser.len(), 1, "only the head remains");
    rig.frame(Some(p([110.0, 10.0], false, false, true)), vec![], NONE);
    // Released, the rest fades with no further input.
    for _ in 0..60 {
        rig.frame(None, vec![], NONE);
    }
    assert!(rig.editor.overlay().laser.is_empty());
    assert!(!rig.editor.animating());
    assert!(rig.nodes().is_empty(), "the laser never draws");
    assert_eq!(
        rig.editor.mutation().can_undo,
        revision,
        "nor edits history"
    );
}

fn first_xy(nodes: &[Node], id: &str) -> (f64, f64) {
    let n = nodes.iter().find(|n| n.id == id).unwrap();
    (n.transform.x, n.transform.y)
}

#[test]
fn copy_and_paste_land_in_place_then_step_down_and_right() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([100.0, 100.0], [200.0, 180.0], NONE);
    let original = rig.nodes()[0].id.clone();
    rig.editor.select(std::slice::from_ref(&original));
    let text = rig.editor.copy().expect("something to copy");
    assert!(rig.editor.paste(&text, [800.0, 600.0], &EstimateMeasure));
    let nodes = rig.nodes();
    assert_eq!(nodes.len(), 2);
    let first = rig.editor.selection()[0].clone();
    assert_ne!(first, original);
    assert_eq!(first_xy(&nodes, &first), first_xy(&nodes, &original));
    assert!(rig.editor.paste(&text, [800.0, 600.0], &EstimateMeasure));
    let nodes = rig.nodes();
    let second = rig.editor.selection()[0].clone();
    let (x0, y0) = first_xy(&nodes, &original);
    assert_eq!(first_xy(&nodes, &second), (x0 + 16.0, y0 + 16.0));
    // One undo per paste.
    rig.editor.undo();
    assert_eq!(rig.nodes().len(), 2);
}

#[test]
fn a_paste_out_of_view_lands_in_the_middle() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([100.0, 100.0], [200.0, 180.0], NONE);
    let original = rig.nodes()[0].id.clone();
    rig.editor.select(&[original]);
    let text = rig.editor.copy().unwrap();
    rig.editor.camera.pan_x -= 5000.0;
    assert!(rig.editor.paste(&text, [800.0, 600.0], &EstimateMeasure));
    let nodes = rig.nodes();
    let id = rig.editor.selection()[0].clone();
    let node = nodes.iter().find(|n| n.id == id).unwrap();
    let centre = rig.editor.camera.view_to_scene(Vec2::new(400.0, 300.0));
    let mid = (
        node.transform.x + node.transform.width / 2.0,
        node.transform.y + node.transform.height / 2.0,
    );
    assert!((mid.0 - centre.x).abs() < 1.0 && (mid.1 - centre.y).abs() < 1.0);
}

#[test]
fn cut_removes_and_plain_text_pastes_as_a_text_node() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Ellipse);
    rig.drag([100.0, 100.0], [200.0, 180.0], NONE);
    let id = rig.nodes()[0].id.clone();
    rig.editor.select(&[id]);
    let text = rig.editor.cut().unwrap();
    assert!(rig.nodes().is_empty());
    assert!(rig.editor.paste(&text, [800.0, 600.0], &EstimateMeasure));
    assert_eq!(rig.nodes().len(), 1, "cut then paste puts it back");
    assert!(rig
        .editor
        .paste("two\r\nlines", [800.0, 600.0], &EstimateMeasure));
    let nodes = rig.nodes();
    let Content::Text { text, .. } = &nodes.last().unwrap().content else {
        panic!("a text node")
    };
    assert_eq!(text, "two\nlines");
    assert!(!rig.editor.paste("   ", [800.0, 600.0], &EstimateMeasure));
    assert!(rig.editor.copy().is_some(), "the text node is selected");
}

#[test]
fn pasting_while_typing_adds_to_the_text() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Text);
    rig.click([100.0, 100.0], NONE);
    rig.editor.handle(
        &EditorInput {
            text: "Hi ".into(),
            viewport: [800.0, 600.0],
            ..EditorInput::default()
        },
        &EstimateMeasure,
    );
    assert!(rig.editor.copy().is_none(), "typing owns copy");
    assert!(rig.editor.paste("there", [800.0, 600.0], &EstimateMeasure));
    rig.key(Key::Escape, NONE);
    let nodes = rig.nodes();
    let Content::Text { text, .. } = &nodes[0].content else {
        panic!()
    };
    assert_eq!(text, "Hi there");
}

#[test]
fn shown_nodes_borrow_until_a_gesture_draws_a_draft() {
    use std::borrow::Cow;
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [90.0, 90.0], NONE);
    assert!(matches!(rig.editor.shown_nodes(), Cow::Borrowed(_)));
    let p = |position, pressed, released: bool| PointerInput {
        position,
        pressed,
        down: !released,
        released,
        ..PointerInput::default()
    };
    // On its outline: a new rectangle is hollow.
    rig.frame(Some(p([10.0, 50.0], true, false)), vec![], NONE);
    rig.frame(Some(p([40.0, 80.0], false, false)), vec![], NONE);
    let shown = rig.editor.shown_nodes();
    assert!(matches!(shown, Cow::Owned(_)), "the move draft is shown");
    assert_eq!(shown[0].transform.x, 40.0);
    rig.frame(Some(p([40.0, 80.0], false, true)), vec![], NONE);
    assert!(matches!(rig.editor.shown_nodes(), Cow::Borrowed(_)));
    assert_eq!(rig.nodes()[0].transform.x, 40.0, "saved");
}

#[test]
fn presence_follows_the_pointer_and_selection() {
    let mut rig = Rig::new();
    assert_eq!(rig.editor.presence(), Presence::default());
    rig.editor.camera = Camera {
        pan_x: 100.0,
        pan_y: 0.0,
        zoom: 2.0,
    };
    rig.frame(
        Some(PointerInput {
            position: [300.0, 80.0],
            ..PointerInput::default()
        }),
        vec![],
        NONE,
    );
    assert_eq!(rig.editor.presence().pointer, Some(Vec2::new(100.0, 40.0)));
    rig.frame(None, vec![], NONE);
    assert_eq!(rig.editor.presence().pointer, None, "off the board");
    rig.editor.camera = Camera {
        pan_x: 0.0,
        pan_y: 0.0,
        zoom: 1.0,
    };
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    let id = rig.nodes()[0].id.clone();
    rig.editor.select(std::slice::from_ref(&id));
    assert_eq!(rig.editor.presence().selection, std::slice::from_ref(&id));
    let peer = Peer {
        id: "p1".into(),
        name: "Ada".into(),
        color: "#7048e8".into(),
        pointer: Some(Vec2::new(5.0, 5.0)),
        selection: vec![id, "gone".into()],
        page: None,
    };
    rig.editor.set_peers(vec![peer.clone()]);
    assert_eq!(rig.editor.peers(), [peer]);
    // Peers paint outlines and a cursor, and ignore ids not in the document.
    let world = rndr_core::World::new();
    let mut canvas = rndr_paint::Canvas::new();
    rndr_canvas_ui::overlay::paint_peers(&mut canvas, &world, &rig.editor, &EstimateMeasure);
    assert!(canvas.into_scene().commands.len() >= 3);
    rig.editor.set_peers(Vec::new());
    let mut canvas = rndr_paint::Canvas::new();
    rndr_canvas_ui::overlay::paint_peers(&mut canvas, &world, &rig.editor, &EstimateMeasure);
    assert!(canvas.into_scene().commands.is_empty());
}

#[test]
fn generation_moves_with_every_saved_change() {
    let mut rig = Rig::new();
    let g0 = rig.editor.generation();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    let g1 = rig.editor.generation();
    assert!(g1 > g0, "a save");
    rig.editor.camera.pan_x += 50.0;
    rig.frame(None, vec![], NONE);
    assert_eq!(rig.editor.generation(), g1, "panning changes nothing saved");
    rig.editor.undo();
    assert!(rig.editor.generation() > g1, "an undo");
    let g2 = rig.editor.generation();
    rig.editor.redo();
    assert!(rig.editor.generation() > g2, "a redo");
}

fn ids_of(nodes: &[Node]) -> Vec<String> {
    nodes.iter().map(|n| n.id.clone()).collect()
}

#[test]
fn pages_are_separate_canvases() {
    let mut rig = Rig::new();
    assert!(rig.editor.pages().is_empty() && rig.editor.page().is_none());
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    let first = ids_of(&rig.editor.nodes());
    rig.editor.camera.pan_x = 123.0;

    assert!(rig.editor.add_page(None));
    let names: Vec<&str> = rig.editor.pages().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Page 1", "Page 2"]);
    assert_eq!(rig.editor.page().unwrap().name, "Page 2");
    assert!(rig.editor.nodes().is_empty(), "a new page is empty");
    assert_eq!(rig.editor.camera.pan_x, 0.0, "with its own camera");

    // Drawing lands on the shown page.
    rig.editor.set_tool(Tool::Ellipse);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([100.0, 10.0], [160.0, 60.0], NONE);
    let second = ids_of(&rig.editor.nodes());
    assert_eq!(second.len(), 2);
    let page2 = rig.editor.page().unwrap().id.clone();
    let doc = rig.editor.mutation().document.clone();
    for node in doc.scene.nodes.iter().filter(|n| second.contains(&n.id)) {
        assert_eq!(node.page.as_deref(), Some(page2.as_str()));
    }
    // Select all picks this page's nodes only.
    rig.key(Key::Char('a'), CMD);
    assert_eq!(rig.editor.selection(), second.as_slice());
    // Bring the first forward; the other page's order is untouched.
    rig.editor.select(&second[..1]);
    rig.key(Key::Char(']'), NONE);
    assert_eq!(
        ids_of(&rig.editor.nodes()),
        [second[1].clone(), second[0].clone()]
    );
    let whole = ids_of(&rig.editor.mutation().document.scene.nodes);
    assert_eq!(whole[0], first[0], "page 1's node keeps its place");

    // Copy here, paste on page 1: it lands there.
    rig.editor.select(&second[..1]);
    let clip = rig.editor.copy().unwrap();
    let page1 = rig.editor.pages()[0].id.clone();
    assert!(rig.editor.set_page(&page1));
    assert_eq!(ids_of(&rig.editor.nodes()), first);
    assert_eq!(rig.editor.camera.pan_x, 123.0, "page 1's camera is back");
    assert!(rig.editor.paste(&clip, [800.0, 600.0], &EstimateMeasure));
    assert_eq!(rig.editor.nodes().len(), 2);
    assert!(!rig.editor.set_page("nope"));
}

#[test]
fn pages_rename_move_and_delete_with_undo() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    rig.editor.add_page(Some("Ideas"));
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    let ideas = rig.editor.page().unwrap().id.clone();
    rig.editor.add_page(None);
    let third = rig.editor.page().unwrap().id.clone();
    let names =
        |rig: &Rig| -> Vec<String> { rig.editor.pages().iter().map(|p| p.name.clone()).collect() };
    assert_eq!(names(&rig), ["Page 1", "Ideas", "Page 3"]);
    assert!(rig.editor.rename_page(&third, "Later"));
    assert!(rig.editor.move_page(&third, 0));
    assert_eq!(names(&rig), ["Later", "Page 1", "Ideas"]);
    assert_eq!(
        rig.editor.page().unwrap().id,
        third,
        "still shown after moving"
    );
    assert!(rig.editor.set_page(&ideas));
    assert_eq!(rig.editor.nodes().len(), 1);
    assert!(rig.editor.delete_page(&ideas));
    assert_eq!(names(&rig), ["Later", "Page 1"]);
    assert_eq!(
        rig.editor.page().unwrap().name,
        "Page 1",
        "the page before it"
    );
    assert_eq!(
        rig.editor.mutation().document.scene.nodes.len(),
        1,
        "its node went with it"
    );
    rig.editor.undo();
    assert_eq!(names(&rig), ["Later", "Page 1", "Ideas"]);
    assert_eq!(rig.editor.mutation().document.scene.nodes.len(), 2);
    // The last page stays.
    let mut only = Rig::new();
    only.editor.add_page(None);
    let pages: Vec<String> = only.editor.pages().iter().map(|p| p.id.clone()).collect();
    assert!(only.editor.delete_page(&pages[1]));
    assert!(!only.editor.delete_page(&pages[0]));
}

#[test]
fn switching_pages_moves_generation_and_scopes_peers() {
    let mut rig = Rig::new();
    rig.editor.add_page(None);
    let pages: Vec<String> = rig.editor.pages().iter().map(|p| p.id.clone()).collect();
    assert_eq!(
        rig.editor.presence().page.as_deref(),
        Some(pages[1].as_str())
    );
    let peer = |id: &str, page: Option<&str>| Peer {
        id: id.into(),
        name: id.into(),
        color: "#000000".into(),
        pointer: Some(Vec2::new(0.0, 0.0)),
        selection: Vec::new(),
        page: page.map(str::to_string),
    };
    rig.editor.set_peers(vec![
        peer("here", Some(&pages[1])),
        peer("there", Some(&pages[0])),
        peer("anywhere", None),
    ]);
    let here: Vec<&str> = rig.editor.peers_here().map(|p| p.id.as_str()).collect();
    assert_eq!(here, ["here", "anywhere"]);
    let g = rig.editor.generation();
    assert!(rig.editor.set_page(&pages[0]));
    assert!(rig.editor.generation() > g, "what is shown changed");
    let here: Vec<&str> = rig.editor.peers_here().map(|p| p.id.as_str()).collect();
    assert_eq!(here, ["there", "anywhere"]);
}

#[test]
fn naming_the_only_page_gives_the_board_its_first_page() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    assert!(rig.editor.pages().is_empty());
    assert!(rig.editor.rename_shown_page("Sketches"));
    assert_eq!(rig.editor.page().unwrap().name, "Sketches");
    assert_eq!(rig.editor.nodes().len(), 1, "everything is on it");
    assert!(rig.editor.rename_shown_page("Final"));
    assert_eq!(rig.editor.pages().len(), 1);
    assert_eq!(rig.editor.page().unwrap().name, "Final");
    rig.editor.undo();
    rig.editor.undo();
    assert!(
        rig.editor.pages().is_empty(),
        "undo takes the board back to no pages"
    );
}

#[test]
fn a_reopened_board_edits_only_the_page_shown() {
    let store = Arc::new(MemoryStore::new());
    store
        .create(CreateRequest {
            id: "doc".into(),
            title: "Doc".into(),
            scene: Scene::default(),
        })
        .unwrap();
    let open = || Rig {
        editor: CanvasEditor::open(store.clone(), "doc").unwrap(),
        time: 0.0,
    };
    let mut rig = open();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    rig.editor.add_page(None);
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    let second = ids_of(&rig.editor.nodes());

    let mut rig = open();
    assert_eq!(rig.editor.nodes().len(), 1, "the first page is shown");
    rig.key(Key::Char('a'), CMD);
    assert!(rig.editor.delete_selection());
    assert_eq!(
        ids_of(&rig.nodes()),
        second,
        "the other page keeps its node"
    );
}

#[test]
fn grouping_works_on_a_board_with_pages() {
    let mut rig = Rig::new();
    rig.editor.set_tool(Tool::Rectangle);
    rig.drag([10.0, 10.0], [60.0, 60.0], NONE);
    rig.editor.add_page(None);
    for x in [10.0, 100.0] {
        rig.editor.set_tool(Tool::Rectangle);
        rig.drag([x, 10.0], [x + 50.0, 60.0], NONE);
    }
    let page = rig.editor.page().unwrap().id.clone();
    rig.key(Key::Char('a'), CMD);
    assert!(rig.editor.group());
    assert_eq!(rig.editor.nodes().len(), 3);
    let group = rig.editor.selection()[0].clone();
    let doc = rig.editor.mutation().document.clone();
    let node = doc.scene.nodes.iter().find(|n| n.id == group).unwrap();
    assert_eq!(node.page.as_deref(), Some(page.as_str()));
    assert_eq!(doc.scene.nodes.len(), 4);
    assert!(rig.editor.ungroup());
    assert_eq!(rig.editor.nodes().len(), 2);
    assert_eq!(rig.nodes().len(), 3);
}
