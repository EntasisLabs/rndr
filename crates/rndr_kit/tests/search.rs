//! `SearchField`, `FindBar` and `MultiSelect`: a query the app follows, a
//! clear button that reports an empty query, matches the app counts, and a
//! set of options kept by key.

use rndr_core::{children_of, Entity, Label, Parent, World};
use rndr_kit::{view, Cx, Harness, UiConsumer, View};
use rndr_ui::selection::SelectionHandle;

#[derive(Default)]
struct Finder {
    query: String,
    queries: Vec<String>,
    submitted: Vec<String>,
    search_on: bool,
    find: String,
    current: Option<usize>,
    nexts: usize,
    previouses: usize,
    closes: usize,
    tags: Vec<u32>,
    sets: Vec<Vec<u32>>,
    /// Whether the app keeps the set the user asks for.
    refuse: bool,
    tags_on: bool,
    /// Shows the tags backwards, and without "Green".
    shuffled: bool,
    shortcut: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Query(String),
    Submit(String),
    Prefill,
    Find(String),
    Next,
    Previous,
    Close,
    Tags(Vec<u32>),
    Shuffle,
    Shortcut,
}

const TEXT: &str = "the quick fox and the lazy dog and the end";
const TAGS: [(u32, &str); 3] = [(1, "Red"), (2, "Green"), (3, "Blue")];

impl Finder {
    fn new() -> Self {
        Self {
            search_on: true,
            tags_on: true,
            ..Self::default()
        }
    }
    fn matches(&self) -> usize {
        if self.find.is_empty() {
            0
        } else {
            TEXT.matches(self.find.as_str()).count()
        }
    }
    fn tag_options(&self) -> Vec<(u32, &'static str)> {
        if self.shuffled {
            TAGS.iter().rev().copied().filter(|t| t.0 != 2).collect()
        } else {
            TAGS.to_vec()
        }
    }
}

impl UiConsumer for Finder {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            bar: Row {
                prefill: Button("Prefill", on_press = Prefill),
                shuffle: Button("Shuffle", on_press = Shuffle),
                hotkey: Shortcut("j", on_press = Shortcut),
            },
            search: SearchField(
                "Search notes",
                value = &self.query,
                placeholder = "Title or body",
                enabled = self.search_on,
                on_change = Query,
                on_submit = Submit,
            ),
            find: FindBar(
                "Find in note",
                query = &self.find,
                matches = self.matches(),
                current = self.current,
                on_change = Find,
                on_next = Next,
                on_previous = Previous,
                on_close = Close,
            ),
            tags: MultiSelect(
                "Tags",
                options = self.tag_options(),
                selected = self.tags.iter().copied(),
                enabled = self.tags_on,
                on_change = Tags,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Query(q) => {
                self.queries.push(q.clone());
                self.query = q;
            }
            Act::Submit(q) => self.submitted.push(q),
            Act::Prefill => self.query = "fox".into(),
            Act::Find(q) => {
                self.find = q;
                self.current = (self.matches() > 0).then_some(0);
            }
            Act::Next => {
                self.nexts += 1;
                let n = self.matches();
                self.current = self.current.map(|c| (c + 1) % n);
            }
            Act::Previous => {
                self.previouses += 1;
                let n = self.matches();
                self.current = self.current.map(|c| (c + n - 1) % n);
            }
            Act::Close => {
                self.closes += 1;
                self.find.clear();
                self.current = None;
            }
            Act::Tags(set) => {
                self.sets.push(set.clone());
                if !self.refuse {
                    self.tags = set;
                }
            }
            Act::Shuffle => self.shuffled = !self.shuffled,
            Act::Shortcut => self.shortcut += 1,
        }
    }
}

fn finder(setup: impl FnOnce(&mut Finder)) -> Harness<Finder> {
    let mut screen = Finder::new();
    setup(&mut screen);
    let mut ui = Harness::build(screen, (640.0, 480.0), |_| {});
    ui.frame();
    ui
}

fn entity(ui: &mut Harness<Finder>, path: &str) -> Entity {
    rndr_kit::entity::<Finder>(ui.app().world(), path).unwrap_or_else(|| panic!("no `{path}`"))
}

fn text(ui: &mut Harness<Finder>, path: &str) -> String {
    let field = entity(ui, path);
    ui.app().world().get::<Label>(field).unwrap().text.clone()
}

/// Every label's text under `root`, in order.
fn labels(world: &World, root: Entity) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(at) = stack.pop() {
        if let Some(label) = world.get::<Label>(at) {
            out.push(label.text.clone());
        }
        let mut children = children_of(world, at);
        children.reverse();
        stack.extend(children);
    }
    out
}

/// What the find bar says about its matches.
fn status(ui: &mut Harness<Finder>) -> String {
    let field = entity(ui, "find");
    let world = ui.app().world();
    let search = world.get::<Parent>(field).unwrap().entity;
    let bar = world.get::<Parent>(search).unwrap().entity;
    let said = labels(world, bar);
    said.into_iter()
        .find(|t| t.contains("match") || t.contains(" of "))
        .unwrap_or_default()
}

#[test]
fn typing_in_a_search_field_reports_each_query() {
    let mut ui = finder(|_| {});
    ui.type_text("search", "fox").unwrap();
    assert_eq!(ui.screen().queries, ["f", "fo", "fox"]);
    assert_eq!(ui.screen().query, "fox");
    assert_eq!(text(&mut ui, "search"), "fox");
    assert!(ui
        .tree()
        .contains("search: SearchField \"Search notes\" value=\"fox\""));
}

#[test]
fn the_clear_button_empties_the_field_and_reports_it() {
    let mut ui = finder(|_| {});
    // Nothing to clear yet.
    assert!(ui.press("search/clear").is_err());
    ui.type_text("search", "fox").unwrap();
    ui.press("search/clear").unwrap();
    assert_eq!(ui.screen().queries.last().map(String::as_str), Some(""));
    assert_eq!(ui.screen().query, "");
    assert_eq!(text(&mut ui, "search"), "");
    // The field has focus again, to type the next query.
    assert_eq!(ui.focused().as_deref(), Some("search"));
    assert!(ui.press("search/clear").is_err());
}

#[test]
fn enter_submits_the_query() {
    let mut ui = finder(|_| {});
    ui.type_text("search", "dog").unwrap();
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().submitted, ["dog"]);
}

#[test]
fn the_app_writes_the_query() {
    let mut ui = finder(|_| {});
    ui.press("bar/prefill").unwrap();
    assert_eq!(text(&mut ui, "search"), "fox");
    // Nothing was typed, so nothing was reported.
    assert!(ui.screen().queries.is_empty());
    // And the clear button can clear what the app wrote.
    ui.press("search/clear").unwrap();
    assert_eq!(ui.screen().queries, [""]);
}

#[test]
fn shortcuts_wait_while_the_search_field_has_focus() {
    let mut ui = finder(|_| {});
    ui.type_text("search", "j").unwrap();
    ui.key("j").unwrap();
    assert_eq!(ui.screen().shortcut, 0);
    assert_eq!(ui.screen().query, "jj");
}

#[test]
fn a_disabled_search_field_takes_no_typing() {
    let mut ui = finder(|s| {
        s.search_on = false;
        s.query = "fox".into();
    });
    let _ = ui.type_text("search", "x");
    assert!(ui.screen().queries.is_empty());
    assert_eq!(text(&mut ui, "search"), "fox");
    assert!(ui.press("search/clear").is_err());
    assert!(ui.tree().contains("[disabled]"));
}

#[test]
fn a_find_bar_shows_the_matches_the_app_counts() {
    let mut ui = finder(|_| {});
    assert_eq!(status(&mut ui), "");
    ui.type_text("find", "the").unwrap();
    assert_eq!(ui.screen().find, "the");
    assert_eq!(status(&mut ui), "1 of 3");
    ui.type_text("find", "x").unwrap();
    assert_eq!(status(&mut ui), "No matches");
    assert!(ui
        .tree()
        .contains("find: FindBar \"Find in note\" query=\"thex\" matches=0"));
}

#[test]
fn next_and_previous_move_through_the_matches() {
    let mut ui = finder(|_| {});
    // Nothing to move through yet.
    assert!(ui.press("find/next").is_err());
    assert!(ui.press("find/previous").is_err());
    ui.type_text("find", "and").unwrap();
    assert_eq!(status(&mut ui), "1 of 2");
    ui.press("find/next").unwrap();
    assert_eq!(status(&mut ui), "2 of 2");
    ui.press("find/previous").unwrap();
    ui.press("find/previous").unwrap();
    assert_eq!(status(&mut ui), "2 of 2");
    assert_eq!((ui.screen().nexts, ui.screen().previouses), (1, 2));
}

#[test]
fn enter_finds_the_next_match_and_escape_closes() {
    let mut ui = finder(|_| {});
    ui.type_text("find", "the").unwrap();
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().nexts, 1);
    assert_eq!(status(&mut ui), "2 of 3");
    ui.key("escape").unwrap();
    assert_eq!(ui.screen().closes, 1);
    // The app cleared its query, and the field follows.
    assert_eq!(text(&mut ui, "find"), "");
    assert_eq!(status(&mut ui), "");
    ui.press("find/close").unwrap();
    assert_eq!(ui.screen().closes, 2);
    // Enter with nothing found finds nothing.
    ui.type_text("find", "zzz").unwrap();
    ui.key("enter").unwrap();
    assert_eq!(ui.screen().nexts, 1);
}

#[test]
fn the_find_bar_clear_button_clears_the_query() {
    let mut ui = finder(|_| {});
    ui.type_text("find", "fox").unwrap();
    assert_eq!(status(&mut ui), "1 of 1");
    ui.press("find/clear").unwrap();
    assert_eq!(ui.screen().find, "");
    assert_eq!(status(&mut ui), "");
}

#[test]
fn choosing_checks_and_unchecks_options() {
    let mut ui = finder(|_| {});
    ui.choose("tags", "Blue").unwrap();
    ui.choose("tags", "Red").unwrap();
    // The set is in the options' order, not the order they were picked.
    assert_eq!(ui.screen().tags, [1, 3]);
    ui.choose("tags", "Blue").unwrap();
    assert_eq!(ui.screen().sets, [vec![3], vec![1, 3], vec![1]]);
    assert!(ui.tree().contains("selected=[\"Red\"]"));
    assert!(ui.choose("tags", "Purple").is_err());
}

#[test]
fn the_button_shows_what_is_picked() {
    let mut ui = finder(|s| s.tags = vec![2, 3]);
    let root = entity(&mut ui, "tags");
    let said = labels(ui.app().world(), root);
    assert!(said.iter().any(|t| t.contains("Green, Blue")), "{said:?}");
}

#[test]
fn a_refused_set_is_not_shown() {
    let mut ui = finder(|s| s.refuse = true);
    ui.choose("tags", "Green").unwrap();
    assert_eq!(ui.screen().sets, [vec![2]]);
    assert!(ui.screen().tags.is_empty());
    // Asked again, it is asked for again.
    ui.choose("tags", "Green").unwrap();
    assert_eq!(ui.screen().sets, [vec![2], vec![2]]);
}

/// The option row labelled `label` in the multiple choice at `path`.
fn row(ui: &mut Harness<Finder>, path: &str, label: &str) -> Option<Entity> {
    let root = entity(ui, path);
    let world = ui.app().world();
    let popup = SelectionHandle { root }.popup(world)?;
    let mut stack = vec![popup];
    while let Some(at) = stack.pop() {
        let said = labels(world, at);
        if world.has::<rndr_core::Button>(at) && said.iter().any(|t| t.ends_with(label)) {
            return Some(at);
        }
        stack.extend(children_of(world, at));
    }
    None
}

#[test]
fn options_are_kept_by_key_while_they_move() {
    let mut ui = finder(|s| s.tags = vec![1]);
    let red = row(&mut ui, "tags", "Red").unwrap();
    let blue = row(&mut ui, "tags", "Blue").unwrap();
    // Backwards, and without Green.
    ui.press("bar/shuffle").unwrap();
    assert_eq!(row(&mut ui, "tags", "Red"), Some(red));
    assert_eq!(row(&mut ui, "tags", "Blue"), Some(blue));
    assert!(row(&mut ui, "tags", "Green").is_none());
    // Red is still picked, and the set comes in the new order.
    ui.choose("tags", "Blue").unwrap();
    assert_eq!(ui.screen().tags, [3, 1]);
    // Green comes back unpicked, and is picked by its own key.
    ui.press("bar/shuffle").unwrap();
    ui.choose("tags", "Green").unwrap();
    assert_eq!(ui.screen().tags, [1, 2, 3]);
}

#[test]
fn a_disabled_multi_select_cannot_change() {
    let mut ui = finder(|s| s.tags_on = false);
    assert!(ui.choose("tags", "Red").is_err());
    assert!(ui.screen().sets.is_empty());
}

#[test]
fn without_a_window_the_view_answers() {
    let mut screen = Finder::new();
    screen.query = "fox".into();
    screen.find = "the".into();
    screen.current = Some(1);
    screen.tags = vec![3];
    let view = screen.view();
    assert_eq!(view.input("search", "dog"), Some(Act::Query("dog".into())));
    assert_eq!(view.press("search/clear"), Some(Act::Query(String::new())));
    assert_eq!(
        view.submit("search", "dog"),
        Some(Act::Submit("dog".into()))
    );
    assert_eq!(view.input("find", "a"), Some(Act::Find("a".into())));
    assert_eq!(view.press("find/next"), Some(Act::Next));
    assert_eq!(view.press("find/previous"), Some(Act::Previous));
    assert_eq!(view.press("find/close"), Some(Act::Close));
    assert_eq!(view.press("find/clear"), Some(Act::Find(String::new())));
    assert_eq!(view.close("find"), Some(Act::Close));
    assert_eq!(view.choose("tags", "Red"), Some(Act::Tags(vec![1, 3])));
    assert_eq!(view.choose("tags", "Blue"), Some(Act::Tags(vec![])));
    assert!(view.outline().contains("current=1"));
    screen.find = "zzz".into();
    let view = screen.view();
    assert_eq!(view.press("find/next"), None);
    assert!(!view.outline().contains("current="));
    screen.search_on = false;
    screen.tags_on = false;
    let view = screen.view();
    assert_eq!(view.press("search/clear"), None);
    assert_eq!(view.input("search", "dog"), None);
    assert_eq!(view.choose("tags", "Red"), None);
}

#[test]
fn arrows_move_the_caret_in_the_search_field() {
    let mut ui = finder(|_| {});
    ui.type_text("search", "ab").unwrap();
    ui.key("left").unwrap();
    ui.type_text("search", "c").unwrap();
    assert_eq!(ui.screen().query, "acb");
    assert_eq!(ui.focused().as_deref(), Some("search"));
    ui.type_text("find", "ab").unwrap();
    ui.key("left").unwrap();
    ui.type_text("find", "c").unwrap();
    assert_eq!(ui.screen().find, "acb");
}
