//! Rows of a `List` and nodes of a `Tree` that the user drags.

use rndr_kit::{
    view, Cx, Harness, IntoKey, IntoView, Move, Place, Rows, TreeBranch, TreeItem, TreeMove,
    UiConsumer, View,
};

struct Chores {
    chores: Vec<(u32, &'static str)>,
    /// Hide the first chore, so the list shows only some of them.
    skip_first: bool,
    /// Take moves, or ignore them.
    obey: bool,
    moves: Vec<Move<u32>>,
}

#[derive(Clone)]
enum Act {
    Moved(Move<u32>),
}

impl UiConsumer for Chores {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let shown = self.chores.iter().skip(usize::from(self.skip_first));
        Column {
            list: List {
                label: "Chores",
                height: 300,
                on_move: Moved,
                rows: for (id, name) in shown {
                    Text(*name, key = *id)
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        let Act::Moved(moved) = action;
        if self.obey {
            if self.skip_first {
                assert!(moved.apply_by_key(&mut self.chores, |(id, _)| *id));
            } else {
                moved.apply(&mut self.chores);
            }
        }
        self.moves.push(moved);
    }
}

fn chores(skip_first: bool, obey: bool) -> Harness<Chores> {
    let screen = Chores {
        chores: vec![(1, "Dishes"), (2, "Laundry"), (3, "Plants"), (4, "Bins")],
        skip_first,
        obey,
        moves: Vec::new(),
    };
    let mut ui = Harness::build(screen, (320.0, 400.0), |_| {});
    ui.frame();
    ui
}

fn order(ui: &Harness<Chores>) -> Vec<u32> {
    ui.screen().chores.iter().map(|(id, _)| *id).collect()
}

#[test]
fn a_dragged_row_sends_where_it_went_and_the_app_moves_it() {
    let mut ui = chores(false, true);
    ui.drag("list/rows/3", Place::Before, "list/rows/1")
        .unwrap();
    assert_eq!(
        ui.screen().moves,
        [Move {
            key: 3,
            target: 1,
            place: Place::Before,
            from: 2,
            to: 0
        }]
    );
    assert_eq!(order(&ui), [3, 1, 2, 4]);
    // The next view shows it, and the next drag starts from there.
    ui.drag("list/rows/3", Place::After, "list/rows/2").unwrap();
    assert_eq!(order(&ui), [1, 2, 3, 4]);
    assert_eq!((ui.screen().moves[1].from, ui.screen().moves[1].to), (0, 2));
    // Where it already is, nothing is sent.
    let error = ui
        .drag("list/rows/1", Place::Before, "list/rows/2")
        .unwrap_err();
    assert!(error.contains("refused"), "{error}");
    assert_eq!(ui.screen().moves.len(), 2);
}

#[test]
fn a_filtered_list_moves_by_key_and_an_ignored_move_stays_put() {
    let mut ui = chores(true, true);
    ui.drag("list/rows/4", Place::Before, "list/rows/2")
        .unwrap();
    let moved = &ui.screen().moves[0];
    // Positions are among the rows shown; the keys find them in the app's data.
    assert_eq!((moved.from, moved.to), (2, 0));
    assert_eq!(order(&ui), [1, 4, 2, 3]);

    let mut ui = chores(false, false);
    ui.drag("list/rows/1", Place::After, "list/rows/4").unwrap();
    assert_eq!(ui.screen().moves.len(), 1);
    assert_eq!(order(&ui), [1, 2, 3, 4]);
    let outline = ui.tree();
    let first = outline.find("Dishes").unwrap();
    assert!(first < outline.find("Bins").unwrap(), "{outline}");
}

/// Folders and notes, each with a parent, in order.
struct Notebook {
    nodes: Vec<(u32, Option<u32>, &'static str, bool)>,
    moves: Vec<TreeMove<u32>>,
}

#[derive(Clone)]
enum Nb {
    Moved(TreeMove<u32>),
}

impl Notebook {
    fn under(&self, parent: Option<u32>) -> Rows<Nb> {
        let mut rows = Rows::new();
        for &(id, _, name, folder) in self.nodes.iter().filter(|n| n.1 == parent) {
            let node = if folder {
                TreeBranch::new()
                    .label(name)
                    .value(id)
                    .open(true)
                    .rows("kids", self.under(Some(id)))
                    .into_view()
            } else {
                TreeItem::new(name).value(id).into_view()
            };
            rows.push(id.into_key(), node);
        }
        rows
    }
}

impl UiConsumer for Notebook {
    type Action = Nb;

    fn view(&self) -> View<Nb> {
        rndr_kit::Tree::new()
            .label("Notebook")
            .selected(0u32)
            .on_move(Nb::Moved)
            .rows("top", self.under(None))
            .into_view()
    }

    fn handle(&mut self, action: Nb, _: &mut Cx<Self>) {
        let Nb::Moved(moved) = action;
        let at = self.nodes.iter().position(|n| n.0 == moved.value).unwrap();
        let mut node = self.nodes.remove(at);
        let target = self.nodes.iter().position(|n| n.0 == moved.target).unwrap();
        match moved.place {
            Place::Into => {
                node.1 = Some(moved.target);
                self.nodes.push(node);
            }
            Place::Before | Place::After => {
                node.1 = self.nodes[target].1;
                let at = target + usize::from(moved.place == Place::After);
                self.nodes.insert(at, node);
            }
        }
        self.moves.push(moved);
    }
}

#[test]
fn a_tree_node_goes_into_a_branch_but_not_into_an_item_or_itself() {
    let screen = Notebook {
        nodes: vec![
            (1, None, "Work", true),
            (2, Some(1), "Plan", false),
            (3, None, "Ideas", true),
            (4, Some(3), "Garden", false),
            (5, None, "Inbox", false),
        ],
        moves: Vec::new(),
    };
    let mut ui = Harness::build(screen, (320.0, 400.0), |_| {});
    ui.frame();
    ui.drag("top/5", Place::Into, "top/1").unwrap();
    assert_eq!(
        ui.screen().moves,
        [TreeMove {
            value: 5,
            target: 1,
            place: Place::Into
        }]
    );
    // It is in Work now, at a new path.
    ui.frame();
    ui.drag("top/1/kids/5", Place::Before, "top/1/kids/2")
        .unwrap();
    assert_eq!(ui.screen().moves[1].place, Place::Before);
    let parents: Vec<_> = ui.screen().nodes.iter().map(|n| (n.0, n.1)).collect();
    assert_eq!(
        parents,
        [
            (1, None),
            (5, Some(1)),
            (2, Some(1)),
            (3, None),
            (4, Some(3))
        ]
    );

    // A note holds nothing, and a folder can't go inside itself.
    let error = ui
        .drag("top/3/kids/4", Place::Into, "top/1/kids/2")
        .unwrap_err();
    assert!(error.contains("refused"), "{error}");
    let error = ui.drag("top/1", Place::Into, "top/1/kids/2").unwrap_err();
    assert!(error.contains("refused"), "{error}");
    assert_eq!(ui.screen().moves.len(), 2);
}

#[derive(Default)]
struct Still;

impl UiConsumer for Still {
    type Action = ();

    // At the root, so its rows' paths start at `rows`.
    #[view]
    fn view(&self) -> View<()> {
        List {
            label: "Fixed",
            height: 200,
            rows: for n in [1u32, 2] {
                Text("Row {n}", key = n)
            },
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
}

#[test]
fn without_on_move_nothing_drags_and_scripts_say_so() {
    let mut ui = Harness::build(Still, (320.0, 240.0), |_| {});
    ui.frame();
    ui.run("expect rows/2 \"Row 2\"").unwrap();
    let error = ui.drag("rows/1", Place::After, "rows/2").unwrap_err();
    assert!(error.contains("no `on_move`"), "{error}");
    let error = ui.run("drag rows/1 sideways rows/2").unwrap_err();
    assert!(error.message.contains("before|after|into"), "{error:?}");

    let mut ui = chores(false, true);
    ui.run("drag list/rows/4 before list/rows/1\ndrag list/rows/2 after list/rows/3")
        .unwrap();
    assert_eq!(order(&ui), [4, 1, 3, 2]);
}

/// Keyboard focus on the row or node at `path`, as a click would leave it.
fn focus_row(ui: &mut Harness<Chores>, path: &str) {
    let world = ui.app().world_mut();
    let at = rndr_kit::entity::<Chores>(world, path).unwrap();
    let row = rndr_core::ancestor_with::<rndr_core::Focusable>(world, at).unwrap();
    rndr_core::request_focus(world, row);
    ui.frame();
}

#[test]
fn alt_and_the_arrows_move_the_focused_row() {
    let mut ui = chores(false, true);
    focus_row(&mut ui, "list/rows/1");
    ui.run("key alt+down").unwrap();
    assert_eq!(order(&ui), [2, 1, 3, 4]);
    let moved = &ui.screen().moves[0];
    assert_eq!((moved.key, moved.target, moved.place), (1, 2, Place::After));
}
