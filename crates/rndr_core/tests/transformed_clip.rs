//! Layout clips inside a transformed subtree start from the transformed node.
//!
//! Paint scissors a transformed group with its parent's clip after the
//! transform, and hit testing checks that clip before inverting it, so the
//! layout clip of a descendant must not also be cut by the parent in
//! untransformed space.

use rndr_core::motion::{self, Prop};
use rndr_core::{hit_test, set_parent, Clip, Entity, Layout, Rect, Sim, Size, Viewport};

const LINE: f32 = 36.0;
const LINES: usize = 10;

/// A one-line window over a ten-line column translated to show `shown`.
fn scene(height: f32, shown: usize) -> (Sim, Entity, Entity, Entity, Vec<Entity>) {
    let mut sim = Sim::new();
    let w = sim.world();
    w.insert_resource(Viewport::new(200.0, height));
    let root = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    let window = w.spawn((Layout {
        width: Size::Px(120.0),
        height: Size::Px(LINE),
        ..Layout::column()
    },));
    set_parent(w, window, root);
    let column = w.spawn((Layout {
        width: Size::Px(120.0),
        height: Size::Hug,
        ..Layout::column()
    },));
    set_parent(w, column, window);
    let lines = (0..LINES)
        .map(|_| {
            let line = w.spawn((Layout {
                width: Size::Fill,
                height: Size::Px(LINE),
                ..Layout::column()
            },));
            set_parent(w, line, column);
            line
        })
        .collect();
    motion::set(w, column, Prop::Y, -(shown as f32) * LINE);
    sim.update();
    (sim, root, window, column, lines)
}

fn non_empty(clip: Clip) -> bool {
    clip.w > 0.0 && clip.h > 0.0
}

#[test]
fn descendants_of_a_transformed_node_keep_their_own_clip() {
    let (mut sim, _, window, column, lines) = scene(360.0, 7);
    let w = sim.world();
    let column_rect = *w.get::<Rect>(column).unwrap();
    assert_eq!(column_rect.h, LINE * LINES as f32);
    assert_eq!(
        *w.get::<Clip>(column).unwrap(),
        Clip::from_rect(column_rect)
    );
    for line in &lines {
        let rect = *w.get::<Rect>(*line).unwrap();
        assert_eq!(*w.get::<Clip>(*line).unwrap(), Clip::from_rect(rect));
    }
    // An untransformed child is still cut by its parent.
    assert_eq!(w.get::<Clip>(window).unwrap().h, LINE);
}

#[test]
fn an_untransformed_overflow_is_still_clipped_by_its_parent() {
    let (mut sim, _, _, column, lines) = scene(360.0, 7);
    motion::set(sim.world(), column, Prop::Y, 0.0);
    sim.update();
    let w = sim.world();
    assert_eq!(w.get::<Clip>(column).unwrap().h, LINE);
    assert!(non_empty(*w.get::<Clip>(lines[0]).unwrap()));
    assert!(!non_empty(*w.get::<Clip>(lines[7]).unwrap()));
}

#[test]
fn hit_testing_follows_the_translated_content() {
    let (mut sim, root, _, _, lines) = scene(360.0, 7);
    let w = sim.world();
    // Line 7 is drawn in the one-line window.
    assert_eq!(hit_test(w, 60.0, LINE * 0.5), Some(lines[7]));
    // Below the window the group is cut by the parent's clip, including the
    // layout position of line 7 and the translated position of line 8.
    assert_eq!(hit_test(w, 60.0, LINE * 1.5), Some(root));
    assert_eq!(hit_test(w, 60.0, LINE * 7.5), Some(root));
}

#[test]
fn hit_testing_reaches_lines_translated_in_from_past_the_viewport() {
    let (mut sim, root, _, _, lines) = scene(120.0, 7);
    let w = sim.world();
    assert_eq!(hit_test(w, 60.0, LINE * 0.5), Some(lines[7]));
    assert_eq!(hit_test(w, 60.0, LINE * 2.5), Some(root));
}
