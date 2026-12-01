//! Copying nodes as text and pasting them with fresh ids.
use rndr_canvas::clipboard::{self, FORMAT};
use rndr_canvas::*;

fn shape(id: &str, x: f64, y: f64) -> Node {
    Node::new(
        id,
        Content::Shape {
            shape: ShapeKind::Rectangle,
            fill: "#ffffff".into(),
            stroke: "#000000".into(),
            stroke_width: 2.0,
            line: None,
        },
        Transform {
            x,
            y,
            width: 50.0,
            height: 40.0,
            rotation: 0.0,
        },
    )
}

fn arrow(id: &str, from: &str, to: &str) -> Node {
    let bind = |id: &str| {
        Some(Binding {
            node_id: id.into(),
            anchor: LinePoint { x: 0.5, y: 0.5 },
        })
    };
    Node::new(
        id,
        Content::Shape {
            shape: ShapeKind::Line,
            fill: "transparent".into(),
            stroke: "#000000".into(),
            stroke_width: 2.0,
            line: Some(Line {
                end_arrow: true,
                start_binding: bind(from),
                end_binding: bind(to),
                ..Line::new(LinePoint { x: 0.0, y: 0.5 }, LinePoint { x: 1.0, y: 0.5 })
            }),
        },
        Transform {
            x: 60.0,
            y: 0.0,
            width: 40.0,
            height: 1.0,
            rotation: 0.0,
        },
    )
}

fn scene() -> Vec<Node> {
    let frame = Node::new(
        "frame",
        Content::Frame {
            name: "F".into(),
            background: "#fff".into(),
        },
        Transform {
            x: 100.0,
            y: 200.0,
            width: 400.0,
            height: 300.0,
            rotation: 0.0,
        },
    );
    vec![
        frame,
        shape("a", 10.0, 20.0).with_parent("frame"),
        shape("b", 150.0, 20.0).with_parent("frame"),
        shape("c", 300.0, 20.0).with_parent("frame"),
        arrow("ab", "a", "b").with_parent("frame"),
        arrow("bc", "b", "c").with_parent("frame"),
    ]
}

#[test]
fn copied_roots_keep_their_place_in_the_scene() {
    let nodes = scene();
    let text = clipboard::copy(&nodes, &["a".into(), "b".into(), "ab".into()]).unwrap();
    assert!(text.contains(FORMAT));
    let copied = clipboard::parse(&text).unwrap();
    assert_eq!(
        copied.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        ["a", "b", "ab"],
        "paint order"
    );
    let a = &copied[0];
    assert_eq!(a.parent_id, None, "out of the frame");
    assert_eq!((a.transform.x, a.transform.y), (110.0, 220.0));
    let bounds = clipboard::bounds(&copied).unwrap();
    // The arrow sits at the frame's top edge, above `a`.
    assert_eq!(bounds.x, 110.0);
    assert!(bounds.y < 201.0 && bounds.y > 198.0, "{bounds:?}");
}

#[test]
fn pasting_renames_and_keeps_only_attachments_that_came_along() {
    let nodes = scene();
    let text = clipboard::copy(&nodes, &["b".into(), "ab".into(), "bc".into()]).unwrap();
    let copied = clipboard::parse(&text).unwrap();
    let mut n = 0;
    let (pasted, roots) = clipboard::paste(
        &copied,
        |_| {
            n += 1;
            format!("new{n}")
        },
        16.0,
        16.0,
    );
    assert_eq!(roots, ["new1", "new2", "new3"]);
    assert_eq!(
        (pasted[0].transform.x, pasted[0].transform.y),
        (266.0, 236.0)
    );
    let line = |node: &Node| match &node.content {
        Content::Shape { line: Some(l), .. } => l.clone(),
        _ => panic!("not a line"),
    };
    let ab = line(&pasted[1]);
    assert_eq!(ab.start_binding, None, "a was not copied");
    assert_eq!(ab.end_binding.unwrap().node_id, "new1", "b was");
    let bc = line(&pasted[2]);
    assert_eq!(bc.start_binding.unwrap().node_id, "new1");
    assert_eq!(bc.end_binding, None);
    // The pasted nodes are valid in the source document too.
    let mut all = nodes.clone();
    all.extend(pasted);
    let doc = Scene {
        nodes: all,
        ..Scene::default()
    };
    assert!(validate::validate_scene(&doc, &Default::default()).is_ok());
}

#[test]
fn a_copied_frame_brings_its_children() {
    let nodes = scene();
    let text = clipboard::copy(&nodes, &["frame".into()]).unwrap();
    let copied = clipboard::parse(&text).unwrap();
    assert_eq!(copied.len(), 6);
    let (pasted, roots) = clipboard::paste(&copied, |n| format!("{}2", n.id), 0.0, 0.0);
    assert_eq!(roots, ["frame2"]);
    assert!(pasted[1..]
        .iter()
        .all(|n| n.parent_id.as_deref() == Some("frame2")));
}

#[test]
fn other_text_is_not_nodes() {
    assert!(clipboard::parse("hello").is_none());
    assert!(clipboard::parse("{\"format\":\"other\",\"nodes\":[]}").is_none());
    assert!(clipboard::parse("{not json").is_none());
    assert!(clipboard::copy(&scene(), &[]).is_none());
}
