//! Pages: separate canvases in one document.
use rndr_canvas::pages::{nodes_on, on_page};
use rndr_canvas::*;

fn rect(id: &str) -> Node {
    Node::new(
        id,
        Content::Shape {
            shape: ShapeKind::Rectangle,
            fill: "#336699".into(),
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
    )
}

fn on(id: &str, page: &str) -> Node {
    Node {
        page: Some(page.into()),
        ..rect(id)
    }
}

fn page(id: &str, name: &str) -> Page {
    Page {
        id: id.into(),
        name: name.into(),
    }
}

fn group(id: &str) -> Node {
    Node::new(id, Content::Group, Transform::default())
}

fn ids(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.id.as_str()).collect()
}

struct Board {
    store: MemoryStore,
    rev: u64,
    n: u32,
}

impl Board {
    fn new(nodes: Vec<Node>) -> Self {
        let store = MemoryStore::new();
        let doc = store
            .create(CreateRequest {
                id: "doc".into(),
                title: "Doc".into(),
                scene: Scene {
                    nodes,
                    ..Scene::default()
                },
            })
            .unwrap();
        Self {
            store,
            rev: doc.revision,
            n: 0,
        }
    }

    fn edit(&mut self, operations: Vec<Operation>) -> Result<Document, CanvasError> {
        self.n += 1;
        let m = self.store.transact(
            "doc",
            Transaction {
                id: format!("t{}", self.n),
                expected_revision: self.rev,
                label: "Edit".into(),
                operations,
            },
        )?;
        self.rev = m.document.revision;
        Ok(m.document)
    }

    fn undo(&mut self) -> Document {
        self.n += 1;
        let m = self
            .store
            .history(
                "doc",
                HistoryRequest {
                    id: format!("h{}", self.n),
                    expected_revision: self.rev,
                    redo: false,
                },
            )
            .unwrap();
        self.rev = m.document.revision;
        m.document
    }
}

#[test]
fn a_scene_without_pages_is_one_page_and_saves_as_before() {
    let scene = Scene {
        nodes: vec![rect("a"), rect("b")],
        ..Scene::default()
    };
    let json = serde_json::to_string(&scene).unwrap();
    assert!(
        !json.contains("\"pages\"") && !json.contains("\"page\""),
        "{json}"
    );
    assert_eq!(ids(&nodes_on(&scene.pages, &scene.nodes, None)), ["a", "b"]);
    assert!(on_page(&scene.pages, &scene.nodes[0], Some("anything")));
}

#[test]
fn nodes_belong_to_their_page_with_their_descendants() {
    let pages = vec![page("p1", "One"), page("p2", "Two")];
    let nodes = vec![
        rect("a"),
        on("b", "p2"),
        group("g").with_parent_page("p2"),
        rect("c").with_parent("g"),
        on("d", "p1"),
    ];
    assert_eq!(ids(&nodes_on(&pages, &nodes, None)), ["a", "d"]);
    assert_eq!(ids(&nodes_on(&pages, &nodes, Some("p1"))), ["a", "d"]);
    assert_eq!(ids(&nodes_on(&pages, &nodes, Some("p2"))), ["b", "g", "c"]);
}

trait OnPage {
    fn with_parent_page(self, page: &str) -> Self;
}
impl OnPage for Node {
    fn with_parent_page(mut self, page: &str) -> Self {
        self.page = Some(page.into());
        self
    }
}

#[test]
fn pages_are_validated() {
    let mut board = Board::new(vec![rect("a")]);
    let unknown = board.edit(vec![Operation::put(on("b", "nope"))]);
    assert!(unknown.is_err(), "a node on an unknown page");
    board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p1", "One"), page("p2", "Two")],
        }])
        .unwrap();
    let mut child = on("c", "p2");
    child.parent_id = Some("a".into());
    assert!(
        board.edit(vec![Operation::put(child)]).is_err(),
        "children name no page"
    );
    for bad in [
        vec![page("p1", "One"), page("p1", "Again")],
        vec![page("p1", "  ")],
        vec![page("bad id!", "One")],
        vec![],
    ] {
        assert!(
            board
                .edit(vec![Operation::SetPages { pages: bad.clone() }])
                .is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn removing_a_page_removes_what_is_on_it_and_undo_restores_it() {
    let mut board = Board::new(vec![rect("a")]);
    board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p1", "One"), page("p2", "Two")],
        }])
        .unwrap();
    board
        .edit(vec![
            Operation::put(on("b", "p2")),
            Operation::put(group("g").with_parent_page("p2")),
            Operation::put(rect("c").with_parent("g")),
        ])
        .unwrap();
    let doc = board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p1", "One")],
        }])
        .unwrap();
    assert_eq!(ids(&doc.scene.nodes), ["a"]);
    let doc = board.undo();
    assert_eq!(doc.scene.pages.len(), 2);
    assert_eq!(ids(&doc.scene.nodes), ["a", "b", "g", "c"]);
}

#[test]
fn moving_the_first_page_keeps_its_nodes_on_it() {
    let mut board = Board::new(vec![rect("a")]);
    board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p1", "One"), page("p2", "Two")],
        }])
        .unwrap();
    board.edit(vec![Operation::put(on("b", "p2"))]).unwrap();
    // "a" names no page, so it is on the first. Put "Two" first.
    let doc = board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p2", "Two"), page("p1", "One")],
        }])
        .unwrap();
    let ps = &doc.scene.pages;
    assert_eq!(ids(&nodes_on(ps, &doc.scene.nodes, Some("p1"))), ["a"]);
    assert_eq!(ids(&nodes_on(ps, &doc.scene.nodes, None)), ["b"]);
    // Removing the page now first removes what is on it.
    let doc = board
        .edit(vec![Operation::SetPages {
            pages: vec![page("p1", "One")],
        }])
        .unwrap();
    assert_eq!(ids(&doc.scene.nodes), ["a"]);
}

#[test]
fn pages_and_set_pages_have_the_documented_json() {
    let op = Operation::SetPages {
        pages: vec![page("p_one", "Page 1")],
    };
    let json = serde_json::to_value(&op).unwrap();
    assert_eq!(
        json,
        serde_json::json!({ "op": "set_pages", "pages": [{ "id": "p_one", "name": "Page 1" }] })
    );
    let scene = Scene {
        nodes: vec![rect("a"), on("b", "p_two")],
        pages: vec![page("p_one", "Page 1"), page("p_two", "Ideas")],
        ..Scene::default()
    };
    let json = serde_json::to_value(&scene).unwrap();
    assert_eq!(json["pages"][1]["name"], "Ideas");
    assert_eq!(json["nodes"][1]["page"], "p_two");
    assert!(json["nodes"][0].get("page").is_none());
    let back: Scene = serde_json::from_value(json).unwrap();
    assert_eq!(back, scene);
}
