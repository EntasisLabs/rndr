//! Scenes, projection, picking and travel, without a window or a GPU.

use rndr_space::{Camera, Frame, Id, Point, Route, Scene, SceneError, Shell, Shot, Strand, NEAR};
use std::sync::Arc;

const SIZE: [f32; 2] = [900.0, 600.0];

fn knots() -> Vec<[f32; 3]> {
    vec![
        [-0.8, 0.3, 0.2],
        [-0.3, 0.0, 0.1],
        [0.1, 0.1, -0.2],
        [0.5, -0.2, 0.0],
        [0.9, -0.3, 0.3],
    ]
}

fn scene(points: Vec<Point>) -> Arc<Scene> {
    Arc::new(Scene::new([Strand::new("s", knots())], points).unwrap())
}

fn frame(scene: &Arc<Scene>, camera: Camera) -> Frame {
    Frame::new(scene, Shot::new(camera), SIZE)
}

#[test]
fn bad_scenes_are_refused_by_name() {
    let strand = || Strand::new("s", knots());
    let made = |strands: Vec<Strand>, points: Vec<Point>| Scene::new(strands, points).err();
    let id = |s: &str| Id::from(s);
    assert_eq!(
        made(
            vec![],
            vec![Point::at("a", [0.0; 3]), Point::at("a", [1.0; 3])]
        ),
        Some(SceneError::DuplicatePoint(id("a")))
    );
    assert_eq!(
        made(vec![strand(), strand()], vec![]),
        Some(SceneError::DuplicateStrand(id("s")))
    );
    assert_eq!(
        made(vec![strand()], vec![Point::on("a", "t", 1.0)]),
        Some(SceneError::UnknownStrand {
            point: id("a"),
            strand: id("t")
        })
    );
    assert_eq!(
        made(
            vec![strand(), Strand::link("l", "a", "b")],
            vec![Point::at("a", [0.0; 3]), Point::on("b", "s", 1.0)]
        ),
        Some(SceneError::UnknownEnd {
            strand: id("l"),
            point: id("b")
        }),
        "a link ends at free points only"
    );
    assert_eq!(
        made(vec![Strand::new("s", [[0.0; 3]])], vec![]),
        Some(SceneError::TooFewKnots(id("s")))
    );
    for t in [-0.1, 4.01] {
        assert_eq!(
            made(vec![strand()], vec![Point::on("a", "s", t)]),
            Some(SceneError::PastEnd(id("s")))
        );
        assert_eq!(
            made(vec![strand().glints([t])], vec![]),
            Some(SceneError::PastEnd(id("s")))
        );
    }
    assert_eq!(
        made(vec![strand()], vec![Point::on("a", "s", f32::NAN)]),
        Some(SceneError::NotFinite(id("a")))
    );
    assert_eq!(
        made(
            vec![Strand::new("s", [[0.0; 3], [f32::INFINITY, 0.0, 0.0]])],
            vec![]
        ),
        Some(SceneError::NotFinite(id("s")))
    );
}

#[test]
fn an_empty_scene_has_a_frame_and_nothing_in_it() {
    let empty = Arc::new(Scene::default());
    assert_eq!(empty.bounds(), None);
    let route = Route::suiting(&empty);
    let f = frame(&empty, route.outside);
    assert!(f.points().is_empty() && f.items().is_empty());
    assert_eq!(f.pick([450.0, 300.0]), None);
}

#[test]
fn projection_and_its_inverse_agree_at_any_angle() {
    for (yaw, pitch) in [(0.0, 0.0), (0.7, 0.3), (-2.4, -0.9)] {
        let p = Camera::new([0.1, -0.2, 0.3], 2.5)
            .turned(yaw, pitch)
            .projection(SIZE);
        let middle = p.project([0.1, -0.2, 0.3]).unwrap();
        assert!((middle.at[0] - 450.0).abs() < 1e-2 && (middle.at[1] - 300.0).abs() < 1e-2);
        assert!((middle.depth - 2.5).abs() < 1e-4);
        let world = p.unproject([123.0, 456.0], 1.7);
        let back = p.project(world).unwrap();
        assert!((back.at[0] - 123.0).abs() < 1e-2 && (back.at[1] - 456.0).abs() < 1e-2);
        assert!((back.depth - 1.7).abs() < 1e-4);
    }
    // +y is down, as on screen, and nearer is larger.
    let p = Camera::new([0.0; 3], 3.0).projection(SIZE);
    let low = p.project([0.0, 0.5, 0.0]).unwrap();
    let near = p.project([0.0, 0.5, 1.0]).unwrap();
    assert!(low.at[1] > 300.0 && near.at[1] > low.at[1]);
}

#[test]
fn nothing_too_near_behind_or_unreal_is_projected_or_picked() {
    let camera = Camera::new([0.0; 3], 1.0);
    let p = camera.projection(SIZE);
    assert!(p.project([0.0, 0.0, 1.0 - NEAR * 1.1]).is_some());
    assert!(p.project([0.0, 0.0, 1.0 - NEAR * 0.9]).is_none());
    assert!(p.project([0.0, 0.0, 1.0]).is_none());
    assert!(p.project([0.0, 0.0, 5.0]).is_none(), "behind");
    for bad in [f32::NAN, f32::INFINITY] {
        assert!(p.project([bad, 0.0, 0.0]).is_none());
        assert!(p.project([0.0, 0.0, bad]).is_none());
    }
    // Behind the camera, a point would mirror onto the middle of the slot.
    let behind = scene(vec![Point::at("a", [0.0, 0.0, 4.0]).named("A")]);
    let f = frame(&behind, camera);
    assert!(f.point("a").is_none() && f.items().is_empty());
    assert_eq!(f.pick([450.0, 300.0]), None);
    // In front but outside the slot: known, not choosable, even at its spot.
    let aside = scene(vec![Point::at("a", [2.0, 0.0, 0.0]).named("A")]);
    let f = frame(&aside, camera);
    let at = f.point("a").unwrap().at;
    assert!(at[0] > SIZE[0]);
    assert_eq!(f.pick(at), None);
    assert!(f.items().is_empty());
}

#[test]
fn points_stay_on_their_curve_as_it_sways_and_the_camera_moves() {
    // At a knot and between two, on one strand.
    let scene = scene(vec![
        Point::on("knot", "s", 1.0),
        Point::on("mid", "s", 2.6),
    ]);
    let mut camera = Camera::new([0.0; 3], 3.0);
    for step in 0..60 {
        camera.distance = 3.0 * 0.97f32.powi(step);
        let shot = Shot {
            phase: step as f32 * 0.1,
            ..Shot::new(camera)
        };
        let f = Frame::new(&scene, shot, SIZE);
        for id in ["knot", "mid"] {
            let world = scene.position(id).unwrap();
            let expected = f.projection().project(world).unwrap().at;
            let seen = f.point(id).unwrap();
            assert_eq!(seen.at, expected);
            if f.choosable(seen) {
                assert_eq!(f.pick(seen.at).unwrap(), id, "reprojected at {step}");
            }
        }
    }
}

#[test]
fn overlapping_points_are_picked_the_same_whatever_their_order() {
    let camera = Camera::new([0.0; 3], 3.0);
    let picked = |points: Vec<Point>, at: [f32; 2]| {
        let mut reversed = points.clone();
        reversed.reverse();
        let a = frame(&scene(points), camera).pick(at).cloned();
        let b = frame(&scene(reversed), camera).pick(at).cloned();
        assert_eq!(a, b, "order must not matter");
        a.unwrap()
    };
    let middle = [450.0, 300.0];
    // In one place: the first by id.
    let same = vec![Point::at("b", [0.0; 3]), Point::at("a", [0.0; 3])];
    assert_eq!(picked(same, middle), "a");
    // Along one line of sight: the nearer.
    let line = vec![
        Point::at("a", [0.0, 0.0, -1.0]),
        Point::at("b", [0.0, 0.0, 1.0]),
    ];
    assert_eq!(picked(line, middle), "b");
    // Close together on screen: the closer to the pointer, though deeper.
    let beside = vec![
        Point::at("a", [0.0, 0.0, 1.0]),
        Point::at("b", [0.05, 0.0, 0.0]),
    ];
    assert_eq!(picked(beside, [459.0, 300.0]), "b");
}

#[test]
fn a_shell_hides_all_but_beacons_until_it_opens() {
    let scene = Arc::new(
        Scene::new(
            [Strand::new("s", knots())],
            [
                Point::on("lamp", "s", 1.0).beacon(),
                Point::on("note", "s", 3.0),
            ],
        )
        .unwrap()
        .with_shell(Shell::default()),
    );
    let seen = |reveal: f32| {
        let shot = Shot {
            reveal,
            ..Shot::new(Camera::new([0.0; 3], 3.0))
        };
        let f = Frame::new(&scene, shot, SIZE);
        ["lamp", "note"].map(|id| f.choosable(f.point(id).unwrap()))
    };
    assert_eq!(seen(0.0), [true, false]);
    assert_eq!(seen(1.0), [true, true]);
}

#[test]
fn focus_dims_the_rest_and_hides_it_from_picking() {
    let scene = scene(vec![
        Point::on("a", "s", 1.0),
        Point::at("b", [0.4, 0.4, 0.0]),
    ]);
    let shot = Shot {
        focus: vec![("a".into(), 1.0)],
        ..Shot::new(Camera::new([0.0; 3], 3.0))
    };
    let f = Frame::new(&scene, shot, SIZE);
    assert_eq!(f.point("a").unwrap().visibility, 1.0);
    let other = f.point("b").unwrap();
    assert!(other.visibility < 0.1);
    assert_eq!(f.pick(other.at), None);
}

#[test]
fn links_run_from_point_to_point() {
    let scene = Scene::new(
        [Strand::link("ab", "a", "b").bow([0.0, -0.5, 0.0])],
        [
            Point::at("a", [-1.0, 0.0, 0.0]),
            Point::at("b", [1.0, 0.0, 0.0]),
        ],
    )
    .unwrap();
    assert_eq!(scene.bounds(), Some(([0.0; 3], 1.0)));
    assert_eq!(scene.strands()[0].id(), &"ab");
}
