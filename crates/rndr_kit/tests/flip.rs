//! `FlipCard`, `SplitFlap` and the turning and wiping page transitions.

use rndr_core::filter::{Wipe, WipePattern};
use rndr_core::motion::MotionSettings;
use rndr_core::{access_tree, AccessRole, Entity, Hidden, Perspective, World};
use rndr_kit::{view, Cx, Harness, PageTransition, UiConsumer, View};

struct Quiz {
    flipped: bool,
    vertical: bool,
    heard: Vec<&'static str>,
}

#[derive(Clone)]
enum Act {
    Turn,
    Heard(&'static str),
}

impl UiConsumer for Quiz {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            turn: Button("Turn", on_press = Turn),
            card: FlipCard {
                flipped: self.flipped,
                axis: if self.vertical { Vertical } else { Horizontal },
                front: Column {
                    ask: Text("What is the capital of Peru?"),
                    hint: Button("Hint", on_press = Heard("hint")),
                },
                back: Column {
                    answer: Text("Lima"),
                    next: Button("Next", on_press = Heard("next")),
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Turn => self.flipped = !self.flipped,
            Act::Heard(what) => self.heard.push(what),
        }
    }
}

fn quiz(flipped: bool, reduced: bool) -> Harness<Quiz> {
    let screen = Quiz {
        flipped,
        vertical: false,
        heard: Vec::new(),
    };
    Harness::build(screen, (480.0, 360.0), |world| {
        if reduced {
            world.insert_resource(MotionSettings {
                reduced_motion: true,
                ..MotionSettings::default()
            });
        }
    })
}

/// Change the screen from outside, as an app's own system would.
fn change<C>(ui: &mut Harness<C>, f: impl FnOnce(&mut C))
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    rndr_kit::update::<C, _>(ui.app().world_mut(), f).expect("a screen");
}

fn at<C: UiConsumer + 'static>(world: &World, path: &str) -> Entity {
    rndr_kit::entity::<C>(world, path).unwrap_or_else(|| panic!("no `{path}`"))
}

/// The names assistive tech hears, in tree order.
fn heard(world: &World) -> Vec<String> {
    access_tree(world)
        .nodes
        .iter()
        .filter(|n| n.role != AccessRole::Window)
        .map(|n| n.name.clone())
        .filter(|n| !n.is_empty())
        .collect()
}

/// A flip card's front and back, whichever faces the viewer.
fn faces(world: &World) -> (Entity, Entity) {
    let card = at::<Quiz>(world, "card");
    let faces = rndr_core::children_of(world, card);
    (faces[0], faces[1])
}

fn turn(world: &World, entity: Entity) -> Perspective {
    world.get::<Perspective>(entity).copied().expect("a turn")
}

#[test]
fn only_the_side_facing_the_viewer_is_there_to_use() {
    let mut ui = quiz(false, false);
    ui.frame();
    let names = heard(ui.app().world());
    assert!(names.iter().any(|n| n == "Hint"), "{names:?}");
    assert!(
        !names.iter().any(|n| n == "Next" || n == "Lima"),
        "{names:?}"
    );
    // The back is out of reach: its button has no path, and the view's
    // own `press` finds nothing there either.
    assert!(rndr_kit::entity::<Quiz>(ui.app().world(), "card/back/next").is_none());
    assert!(ui.press("card/back/next").is_err());
    assert!(ui.screen().view().press("card/back/next").is_none());
    ui.press("card/front/hint").unwrap();
    assert_eq!(ui.screen().heard, ["hint"]);

    // Tab goes from Turn to Hint and round again, never into the back.
    ui.key("tab").unwrap();
    ui.key("tab").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("card/front/hint"));
    ui.key("tab").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("turn"));
}

#[test]
fn a_new_flipped_turns_the_card_over_in_perspective() {
    let mut ui = quiz(false, false);
    ui.frame();
    let world = ui.app().world();
    let (front, back) = faces(world);
    assert_eq!(turn(world, front).rotate_y, 0.0);
    assert!(world.has::<Hidden>(back), "the back starts turned away");
    assert_eq!(turn(world, front).backface, rndr_core::Backface::Hidden);

    ui.press("turn").unwrap();
    // A moment in, the front is partway round and still shows; the back is
    // still away.
    ui.wait(100);
    let world = ui.app().world();
    let mid = turn(world, front).rotate_y;
    assert!(mid > 0.05 && mid < std::f32::consts::FRAC_PI_2, "{mid}");
    assert!(!world.has::<Hidden>(front));
    assert!(world.has::<Hidden>(back));
    // Its paths went at once: a turning-away side takes no presses.
    assert!(ui.press("card/front/hint").is_err());

    ui.wait(600);
    let world = ui.app().world();
    assert!((turn(world, front).rotate_y - std::f32::consts::PI).abs() < 1e-3);
    assert!(turn(world, back).rotate_y.abs() < 1e-3);
    assert!(world.has::<Hidden>(front), "the front faces away");
    assert!(!world.has::<Hidden>(back));
    let names = heard(world);
    assert!(names.iter().any(|n| n == "Next"), "{names:?}");
    assert!(!names.iter().any(|n| n == "Hint"), "{names:?}");
    ui.press("card/back/next").unwrap();
    assert_eq!(ui.screen().heard, ["next"]);

    // And back again the other way round.
    ui.press("turn").unwrap();
    ui.wait(700);
    let world = ui.app().world();
    assert!(turn(world, front).rotate_y.abs() < 1e-3);
    assert!((turn(world, back).rotate_y + std::f32::consts::PI).abs() < 1e-3);
    assert!(!world.has::<Hidden>(front));
    ui.press("card/front/hint").unwrap();
}

#[test]
fn focus_in_a_side_that_turns_away_is_let_go() {
    let mut ui = quiz(false, false);
    ui.frame();
    ui.key("tab").unwrap();
    ui.key("tab").unwrap();
    assert_eq!(ui.focused().as_deref(), Some("card/front/hint"));
    change(&mut ui, |quiz| quiz.flipped = true);
    ui.frame();
    // Let go at once, not only once the side has turned edge-on.
    let world = ui.app().world();
    let focus = world.resource::<rndr_core::Focus>().and_then(|f| f.entity);
    assert_eq!(focus, None);
}

#[test]
fn a_card_starts_as_flipped_says_without_turning() {
    let mut ui = quiz(true, false);
    ui.frame();
    let world = ui.app().world();
    let (_, back) = faces(world);
    assert_eq!(turn(world, back).rotate_y, 0.0);
    assert!(rndr_kit::entity::<Quiz>(world, "card/front/hint").is_none());
    ui.press("card/back/next").unwrap();
}

#[test]
fn a_vertical_card_turns_about_its_horizontal_middle() {
    let mut ui = quiz(false, false);
    change(&mut ui, |quiz| quiz.vertical = true);
    ui.frame();
    ui.press("turn").unwrap();
    ui.wait(700);
    let world = ui.app().world();
    let (front, back) = faces(world);
    assert!((turn(world, front).rotate_x - std::f32::consts::PI).abs() < 1e-3);
    assert_eq!(turn(world, front).rotate_y, 0.0);
    assert!(!world.has::<Hidden>(back));
}

#[test]
fn under_reduced_motion_a_card_turns_over_at_once() {
    let mut ui = quiz(false, true);
    ui.frame();
    ui.press("turn").unwrap();
    ui.frame();
    ui.frame();
    let world = ui.app().world();
    let (_, back) = faces(world);
    assert!(turn(world, back).rotate_y.abs() < 1e-3);
    assert!(!world.has::<Hidden>(back));
    ui.press("card/back/next").unwrap();
}

#[test]
fn a_card_needs_a_front_and_a_back() {
    struct Lopsided;
    impl UiConsumer for Lopsided {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            FlipCard {
                front: Text("Only a front"),
            }
        }
        fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
    }
    let ui = Harness::new(Lopsided);
    assert!(ui.tree().contains("InvalidProps"), "{}", ui.tree());
}

struct Board {
    value: String,
    cycle: bool,
}

impl UiConsumer for Board {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            gate: SplitFlap("{self.value}", cycle = self.cycle, cells = 4),
        }
    }

    fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
}

fn board(value: &str, cycle: bool, reduced: bool) -> Harness<Board> {
    let screen = Board {
        value: value.into(),
        cycle,
    };
    Harness::build(screen, (480.0, 200.0), |world| {
        if reduced {
            world.insert_resource(MotionSettings {
                reduced_motion: true,
                ..MotionSettings::default()
            });
        }
    })
}

/// What each card's resting top half shows, left to right.
fn tops(world: &World) -> String {
    let root = at::<Board>(world, "gate");
    rndr_core::children_of(world, root)
        .into_iter()
        .map(|cell| {
            let top = rndr_core::children_of(world, cell)[0];
            let frame = rndr_core::children_of(world, top)[0];
            let label = rndr_core::children_of(world, frame)[0];
            world.get::<rndr_core::Label>(label).unwrap().text.clone()
        })
        .collect()
}

/// The card halves at rest and in flight: top, bottom, landing, folding.
fn halves(world: &World, cell: usize) -> Vec<Entity> {
    let root = at::<Board>(world, "gate");
    let cell = rndr_core::children_of(world, root)[cell];
    rndr_core::children_of(world, cell)
}

#[test]
fn a_split_flap_is_read_as_its_whole_value() {
    let mut ui = board("12", false, false);
    ui.frame();
    let world = ui.app().world();
    let names = heard(world);
    assert_eq!(names, ["12"], "one name, not a card each");
    assert_eq!(tops(world), "  12", "padded to four cards");
    change(&mut ui, |b| b.value = "13".into());
    ui.frame();
    assert_eq!(heard(ui.app().world()), ["13"], "the new value at once");
}

#[test]
fn a_changed_card_folds_its_old_top_down_and_lands_the_new_bottom() {
    let mut ui = board("12", false, false);
    ui.frame();
    change(&mut ui, |b| b.value = "13".into());
    ui.frame();
    ui.wait(50);
    let world = ui.app().world();
    // The last card changed; its old top half is folding down about the
    // split, the new bottom half is still standing out, waiting.
    let parts = halves(world, 3);
    let (fold, land) = (parts[3], parts[2]);
    let folding = turn(world, fold);
    assert_eq!(folding.origin, [0.5, 1.0], "hinged at the split");
    assert!(folding.rotate_x < -0.05, "{}", folding.rotate_x);
    assert!(!world.has::<Hidden>(fold));
    assert!((turn(world, land).rotate_x - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    assert_eq!(turn(world, land).origin, [0.5, 0.0]);
    // An unchanged card is still.
    let still = halves(world, 2);
    assert!(world.has::<Hidden>(still[3]));
    assert_eq!(tops(world), "  13", "the new top shows behind the fold");

    ui.wait(400);
    let world = ui.app().world();
    assert!(world.has::<Hidden>(fold), "folded flat to the split");
    assert!(turn(world, land).rotate_x.abs() < 1e-3, "landed");
    let label = |half: Entity| {
        let frame = rndr_core::children_of(world, half)[0];
        let label = rndr_core::children_of(world, frame)[0];
        world.get::<rndr_core::Label>(label).unwrap().text.clone()
    };
    assert_eq!(label(land), "3");
}

#[test]
fn with_cycle_a_card_rolls_through_the_characters_between() {
    let mut ui = board("A", true, false);
    ui.frame();
    change(&mut ui, |b| b.value = "E".into());
    ui.frame();
    let mut seen = String::from("A");
    for _ in 0..80 {
        ui.wait(16);
        let top = tops(ui.app().world()).chars().last().unwrap();
        if !seen.ends_with(top) {
            seen.push(top);
        }
    }
    assert_eq!(seen, "ABCDE");
    // Without it, straight there.
    let mut ui = board("A", false, false);
    ui.frame();
    change(&mut ui, |b| b.value = "E".into());
    ui.frame();
    ui.wait(16);
    assert!(tops(ui.app().world()).ends_with('E'));
}

#[test]
fn cards_start_one_after_another_from_the_left() {
    let mut ui = board("0000", false, false);
    ui.frame();
    change(&mut ui, |b| b.value = "1111".into());
    ui.frame();
    ui.wait(16);
    let world = ui.app().world();
    assert_eq!(tops(world), "1000", "only the first has started");
    ui.wait(250);
    assert_eq!(tops(ui.app().world()), "1111");
}

#[test]
fn under_reduced_motion_split_flap_cards_jump() {
    let mut ui = board("A", true, true);
    ui.frame();
    change(&mut ui, |b| b.value = "Z".into());
    ui.frame();
    ui.frame();
    let world = ui.app().world();
    assert_eq!(tops(world), "   Z");
    let parts = halves(world, 3);
    assert!(world.has::<Hidden>(parts[3]), "no fold in flight");
    assert!(turn(world, parts[2]).rotate_x.abs() < 1e-3);
}

#[test]
fn a_longer_value_rolls_each_place_from_what_it_showed() {
    struct Wide(String);
    impl UiConsumer for Wide {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            Column {
                n: SplitFlap("{self.0}"),
            }
        }
        fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
    }
    let mut ui = Harness::new(Wide("99".into()));
    ui.frame();
    change(&mut ui, |w| w.0 = "100".into());
    ui.frame();
    let world = ui.app().world();
    let root = at::<Wide>(world, "n");
    assert_eq!(rndr_core::children_of(world, root).len(), 3);
    ui.wait(600);
    assert_eq!(heard(ui.app().world()), ["100"]);
}

struct Stack {
    pages: Vec<u32>,
    transition: PageTransition,
}

#[derive(Clone)]
enum Nav {
    Push,
    Back,
}

impl UiConsumer for Stack {
    type Action = Nav;

    #[view]
    fn view(&self) -> View<Nav> {
        Pages {
            transition: self.transition,
            on_back: Back,
            pages: for n in &self.pages {
                Page {
                    key: *n,
                    title: "Page {n}",
                    more: Button("More", on_press = Push),
                }
            },
        }
    }

    fn handle(&mut self, action: Nav, _: &mut Cx<Self>) {
        match action {
            Nav::Push => self.pages.push(self.pages.len() as u32 + 1),
            Nav::Back => {
                self.pages.pop();
            }
        }
    }
}

fn stack(transition: PageTransition, reduced: bool) -> Harness<Stack> {
    let screen = Stack {
        pages: vec![1],
        transition,
    };
    Harness::build(screen, (480.0, 360.0), |world| {
        if reduced {
            world.insert_resource(MotionSettings {
                reduced_motion: true,
                ..MotionSettings::default()
            });
        }
    })
}

#[test]
fn a_flip_page_turns_in_and_turns_back_out() {
    let mut ui = stack(PageTransition::Flip, false);
    ui.frame();
    ui.press("pages/1/more").unwrap();
    ui.wait(100);
    let world = ui.app().world();
    let page = at::<Stack>(world, "pages/2");
    let mid = turn(world, page);
    assert!(
        mid.rotate_y > 0.05 && mid.rotate_y < 1.5,
        "{}",
        mid.rotate_y
    );
    assert_eq!(mid.origin, [0.5, 0.5]);
    ui.wait(600);
    let world = ui.app().world();
    assert!(turn(world, page).rotate_y.abs() < 1e-3);

    ui.press("back").unwrap();
    ui.wait(100);
    let world = ui.app().world();
    assert!(world.is_alive(page), "it turns out before it goes");
    assert!(turn(world, page).rotate_y > 0.05);
    ui.wait(700);
    assert!(!ui.app().world().is_alive(page));
}

#[test]
fn a_fold_page_turns_about_its_leading_edge() {
    let mut ui = stack(PageTransition::Fold, false);
    ui.frame();
    ui.press("pages/1/more").unwrap();
    ui.wait(100);
    let world = ui.app().world();
    let page = turn(world, at::<Stack>(world, "pages/2"));
    assert_eq!(page.origin, [0.0, 0.5]);
    // The free edge swings round from away, like a book cover.
    assert!(
        page.rotate_y > 0.05 && page.rotate_y < 1.5,
        "{}",
        page.rotate_y
    );
}

#[test]
fn blinds_and_iris_pages_wipe_in_and_out() {
    for (transition, pattern) in [
        (
            PageTransition::Blinds,
            WipePattern::Blinds {
                count: 8,
                angle: std::f32::consts::FRAC_PI_2,
            },
        ),
        (PageTransition::Iris, WipePattern::Iris),
    ] {
        let mut ui = stack(transition, false);
        ui.frame();
        ui.press("pages/1/more").unwrap();
        ui.wait(100);
        let world = ui.app().world();
        let page = at::<Stack>(world, "pages/2");
        let wipe = *world.get::<Wipe>(page).expect("a wipe");
        assert_eq!(wipe.pattern, pattern);
        assert!(wipe.amount > 0.05 && wipe.amount < 0.95, "{}", wipe.amount);
        ui.wait(600);
        let world = ui.app().world();
        assert!(world.get::<Wipe>(page).unwrap().amount < 1e-3);
        ui.press("back").unwrap();
        ui.wait(150);
        let world = ui.app().world();
        assert!(world.is_alive(page));
        let gone = world.get::<Wipe>(page).unwrap().amount;
        assert!(gone > 0.05 && gone < 0.95, "{gone}");
        assert_eq!(
            world.get::<rndr_core::Opacity>(page).map_or(1.0, |o| o.0),
            1.0
        );
        ui.wait(700);
        assert!(!ui.app().world().is_alive(page));
    }
}

#[test]
fn slide_stays_the_default_and_fade_only_fades() {
    for transition in [PageTransition::Slide, PageTransition::Fade] {
        let mut ui = stack(transition, false);
        ui.frame();
        ui.press("pages/1/more").unwrap();
        ui.wait(50);
        let world = ui.app().world();
        let page = at::<Stack>(world, "pages/2");
        assert!(world
            .get::<Perspective>(page)
            .is_none_or(|p| p.is_identity()));
        assert!(world.get::<Wipe>(page).is_none());
        let moved = world
            .get::<rndr_core::Transform>(page)
            .is_some_and(|t| !t.is_identity());
        assert_eq!(moved, transition == PageTransition::Slide, "{transition:?}");
    }
    assert_eq!(PageTransition::default(), PageTransition::Slide);
}

#[test]
fn under_reduced_motion_turning_pages_jump() {
    let mut ui = stack(PageTransition::Flip, true);
    ui.frame();
    ui.press("pages/1/more").unwrap();
    ui.frame();
    ui.frame();
    let world = ui.app().world();
    let page = at::<Stack>(world, "pages/2");
    assert!(turn(world, page).rotate_y.abs() < 1e-3);
    let mut ui = stack(PageTransition::Iris, true);
    ui.frame();
    ui.press("pages/1/more").unwrap();
    ui.frame();
    ui.frame();
    let world = ui.app().world();
    let page = at::<Stack>(world, "pages/2");
    // A wipe under reduced motion is a short fade, with no cut at all.
    assert!(world.get::<Wipe>(page).is_none_or(|w| w.amount < 1e-3));
}

/// Click the pointer at `at`, in window points, as a mouse would.
fn click_at<C>(ui: &mut Harness<C>, at: [f32; 2])
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    for (pressed, down, released) in [
        (true, true, false),
        (false, false, true),
        (false, false, false),
    ] {
        if let Some(input) = ui.app().world_mut().resource_mut::<rndr_core::Input>() {
            let pointer = &mut input.pointer;
            pointer.position = at;
            pointer.button = rndr_core::PointerButton::Left;
            pointer.press_at = down.then_some(at);
            (pointer.pressed, pointer.down, pointer.released) = (pressed, down, released);
        }
        ui.frame();
    }
}

#[test]
fn mid_turn_a_control_on_the_near_face_is_pressed_where_it_is_drawn() {
    let mut ui = quiz(false, false);
    ui.frame();
    ui.press("turn").unwrap();
    // On into the second half, where the back has come round to face the
    // viewer but is still turned; then hold it there.
    let mut angle = f32::NAN;
    for _ in 0..40 {
        ui.frame();
        let world = ui.app().world();
        let (_, back) = faces(world);
        angle = turn(world, back).rotate_y;
        if !world.has::<Hidden>(back) && angle > -0.9 && angle < -0.4 {
            break;
        }
    }
    assert!(angle > -0.9 && angle < -0.4, "{angle}");
    ui.app().world_mut().insert_resource(MotionSettings {
        time_scale: 0.0,
        ..MotionSettings::default()
    });
    ui.frame();

    let world = ui.app().world();
    let (_, back) = faces(world);
    let face = *world.get::<rndr_core::Rect>(back).unwrap();
    let button = *world
        .get::<rndr_core::Rect>(at::<Quiz>(world, "card/back/next"))
        .unwrap();
    // Turned by the face's Perspective, then scaled by its Transform to
    // stay inside the card, as paint draws it.
    let h = turn(world, back).homography(face);
    let m = world
        .get::<rndr_core::Transform>(back)
        .copied()
        .unwrap_or_default()
        .matrix(face);
    let draw = |p: [f32; 2]| {
        let [x, y] = rndr_core::homography::project(h, p).unwrap();
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    };
    let mid = [button.x + button.w / 2.0, button.y + button.h / 2.0];
    let drawn = draw(mid);
    let left = draw([button.x, mid[1]]);
    // The turn has moved the button: its left edge is drawn well inside
    // where it is laid out.
    assert!(left[0] > button.x + 6.0, "{left:?} vs {button:?}");

    // Where it was laid out, but no longer drawn, presses nothing.
    click_at(&mut ui, [button.x + 2.0, mid[1]]);
    assert!(ui.screen().heard.is_empty(), "{:?}", ui.screen().heard);
    // Where it is drawn presses it.
    click_at(&mut ui, drawn);
    assert_eq!(ui.screen().heard, ["next"]);
}

/// Where `entity`'s layout corners are drawn: turned by its `Perspective`,
/// then moved by its `Transform`, as paint draws it.
fn drawn_corners(world: &World, entity: Entity) -> Vec<[f32; 2]> {
    let rect = *world.get::<rndr_core::Rect>(entity).unwrap();
    let h = world
        .get::<Perspective>(entity)
        .copied()
        .unwrap_or_default()
        .homography(rect);
    let m = world
        .get::<rndr_core::Transform>(entity)
        .copied()
        .unwrap_or_default()
        .matrix(rect);
    [
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x, rect.y + rect.h],
        [rect.x + rect.w, rect.y + rect.h],
    ]
    .into_iter()
    .filter_map(|p| rndr_core::homography::project(h, p))
    .map(|[x, y]| [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]])
    .collect()
}

fn inside(rect: rndr_core::Rect, p: [f32; 2]) -> bool {
    let slack = 0.5;
    p[0] >= rect.x - slack
        && p[0] <= rect.x + rect.w + slack
        && p[1] >= rect.y - slack
        && p[1] <= rect.y + rect.h + slack
}

#[test]
fn a_turning_card_never_draws_past_its_own_rect() {
    for vertical in [false, true] {
        let mut ui = quiz(false, false);
        change(&mut ui, |quiz| quiz.vertical = vertical);
        ui.frame();
        ui.press("turn").unwrap();
        let mut turned = 0;
        for _ in 0..45 {
            ui.frame();
            let world = ui.app().world();
            let card = *world
                .get::<rndr_core::Rect>(at::<Quiz>(world, "card"))
                .unwrap();
            let (front, back) = faces(world);
            for face in [front, back] {
                if world.has::<Hidden>(face) {
                    continue;
                }
                let p = turn(world, face);
                if !p.is_identity() {
                    turned += 1;
                }
                for corner in drawn_corners(world, face) {
                    assert!(inside(card, corner), "{corner:?} outside {card:?} at {p:?}");
                }
            }
        }
        assert!(turned > 10, "it turned in view: {turned}");
    }
}

#[test]
fn a_flipping_page_stays_inside_the_stack() {
    for transition in [PageTransition::Flip, PageTransition::Fold] {
        let mut ui = stack(transition, false);
        ui.frame();
        ui.press("pages/1/more").unwrap();
        let mut seen = 0;
        for _ in 0..40 {
            ui.frame();
            let world = ui.app().world();
            let page = at::<Stack>(world, "pages/2");
            let room = *world.get::<rndr_core::Rect>(page).unwrap();
            if !turn(world, page).is_identity() {
                seen += 1;
            }
            for corner in drawn_corners(world, page) {
                assert!(
                    inside(room, corner),
                    "{transition:?}: {corner:?} outside {room:?}"
                );
            }
        }
        assert!(seen > 5, "{transition:?} turned: {seen}");
    }
}
