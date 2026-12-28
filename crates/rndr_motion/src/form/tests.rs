use super::*;

fn corners(all: &[[f32; 2]]) -> Vec<Corner> {
    all.iter().map(|at| Corner::sharp(*at)).collect()
}

fn round_square([x, y]: [f32; 2], half: f32) -> Vec<Corner> {
    let all = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    all.map(|[a, b]| Corner::round([x + a * half, y + b * half]))
        .into()
}

pub(crate) fn sketch(outline: Vec<Corner>, make: Make) -> Sketch {
    Sketch {
        outline,
        holes: Vec::new(),
        make,
        thick: 0.5,
        soft: 0.0,
    }
}

/// An L that is two wide and two high, with arms one wide.
fn corner_piece() -> Vec<Corner> {
    corners(&[
        [-1.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [0.0, 2.0],
        [-1.0, 2.0],
    ])
}

fn star() -> Vec<Corner> {
    let tip = |i: usize| {
        let far = if i.is_multiple_of(2) { 1.0 } else { 0.45 };
        let (sin, cos) = (i as f32 * std::f32::consts::TAU / 10.0).sin_cos();
        Corner::sharp([sin * far, cos * far + 1.0])
    };
    (0..10).map(tip).collect()
}

fn all() -> Vec<Sketch> {
    let mut all = Vec::new();
    for make in [Make::Standing, Make::Lying, Make::Spun] {
        for outline in [corner_piece(), star(), round_square([0.0, 1.0], 1.0)] {
            for soft in [0.0, 0.4, 1.0] {
                let mut one = sketch(outline.clone(), make);
                one.soft = soft;
                all.push(one.clone());
                for corner in &mut one.outline {
                    corner.round = 0.6;
                }
                all.push(one);
            }
        }
        // A ring, or a hollow ball.
        let mut ring = sketch(round_square([0.0, 1.0], 1.0), make);
        ring.holes = vec![round_square([0.0, 1.0], 0.5)];
        all.push(ring.clone());
        ring.soft = 0.5;
        all.push(ring);
        // Beside the middle, which spins into a ring too.
        all.push(sketch(round_square([1.0, 0.5], 0.4), make));
        all.push(sketch(round_square([-1.0, 0.5], 0.4), make));
    }
    all
}

#[test]
fn soft_edges_stop_where_a_hole_is_close() {
    let mut thick = sketch(round_square([0.0, 1.0], 1.0), Make::Standing);
    for corner in &mut thick.outline {
        corner.round = 0.0;
    }
    thick.holes = vec![round_square([0.0, 1.0], 0.5)];
    (thick.thick, thick.soft) = (3.0, 0.9);
    let form = Form::new(thick.clone()).unwrap();
    assert!((form.size() - Vec3::new(2.0, 2.0, 3.0)).length() < 1e-3);
    assert!(form.soft() > 0.05 && form.soft() < 0.3, "{}", form.soft());
    // Nothing is in the way in the middle of the hole.
    let through = form.mesh.hit(Vec3::Z * 2.0, Vec3::NEG_Z);
    assert!(through.is_none(), "{through:?}");
    thick.holes.clear();
    thick.soft = 0.6;
    let form = Form::new(thick).unwrap();
    assert!((form.soft() - 0.6).abs() < 1e-6, "{}", form.soft());
}

fn volume(triangles: impl Iterator<Item = [Vec3; 3]>) -> f32 {
    triangles.map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
}

#[test]
fn every_surface_is_closed_and_faces_out() {
    for sketch in all() {
        let form = Form::new(sketch.clone()).unwrap();
        let key = |at: Vec3| (at * 16384.0).round().as_ivec3();
        let mut open = std::collections::HashMap::new();
        for [a, b, c] in form.mesh.triangles() {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let (from, to) = (key(from), key(to));
                if from != to {
                    *open.entry((from, to)).or_insert(0) += 1;
                    *open.entry((to, from)).or_insert(0) -= 1;
                }
            }
        }
        let gaps = open.values().filter(|count| **count != 0).count();
        assert_eq!(gaps, 0, "{sketch:?}");
        assert!(volume(form.mesh.triangles()) > 0.01, "{sketch:?}");
        for corners in form.mesh.vertices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| corners[i].at);
            // As it was drawn, since squeezing it turns its normals.
            let size = form.size();
            let across = ((b - a) * size).cross((c - a) * size);
            if across.length() < 1e-6 {
                continue;
            }
            for corner in corners {
                let out = (corner.normal / size).normalize();
                let facing = out.dot(across.normalize());
                assert!(facing > 0.7, "{facing} {sketch:?}");
                assert!((-0.001..1.001).contains(&corner.uv.x), "{corner:?}");
                assert!((-0.001..1.001).contains(&corner.uv.y), "{corner:?}");
            }
        }
    }
}

#[test]
fn it_is_as_large_as_it_was_drawn() {
    let form = Form::new(sketch(corner_piece(), Make::Standing)).unwrap();
    assert_eq!(form.size(), Vec3::new(2.0, 2.0, 0.5));
    assert_eq!(form.middle(), Vec3::new(0.0, 1.0, 0.0));
    let of = |sketch| {
        let form = Form::new(sketch).unwrap();
        volume(form.mesh.triangles()) * form.size().element_product()
    };
    assert!((of(sketch(corner_piece(), Make::Standing)) - 1.5).abs() < 1e-4);
    let lying = Form::new(sketch(corner_piece(), Make::Lying)).unwrap();
    assert_eq!(lying.size(), Vec3::new(2.0, 0.5, 2.0));
    // One on top of the other, half as wide as the whole.
    let mut spun = corner_piece();
    for corner in &mut spun {
        corner.at[0] += 1.0;
    }
    let want = std::f32::consts::PI * (4.0 + 1.0);
    assert!((of(sketch(spun, Make::Spun)) / want - 1.0).abs() < 0.01);
    // Round corners make a circle of a square.
    let circle = of(sketch(round_square([0.0; 2], 1.0), Make::Standing));
    let want = std::f32::consts::PI * 0.5;
    assert!((circle / want - 1.0).abs() < 0.01, "{circle}");
}

#[test]
fn a_ray_meets_the_side_it_comes_from_and_goes_through_holes() {
    let mut ring = sketch(round_square([0.0; 2], 1.0), Make::Standing);
    ring.holes = vec![round_square([0.0; 2], 0.5)];
    let form = Form::new(ring).unwrap();
    let hit = |x: f32, y: f32, z: f32| form.hit(Vec3::new(x, y, z), Vec3::Z * -z.signum());
    assert_eq!(hit(0.0, 0.0, 5.0), None, "through the hole");
    let (face, uv, far) = hit(0.4, 0.0, 5.0).unwrap();
    assert_eq!(face, Face::Front);
    assert!((far - 4.5).abs() < 1e-4);
    assert!((uv[0] - 0.9).abs() < 1e-4 && (uv[1] - 0.5).abs() < 1e-4);
    let (face, uv, _) = hit(0.4, 0.0, -5.0).unwrap();
    assert_eq!(face, Face::Back);
    assert!((uv[0] - 0.1).abs() < 1e-4);
    let (face, ..) = form.hit(Vec3::new(5.0, 0.0, 0.0), Vec3::NEG_X).unwrap();
    assert_eq!(face, Face::Right);
    // From in the hole, it meets the far side of that.
    let (face, _, far) = form.hit(Vec3::ZERO, Vec3::X).unwrap();
    assert_eq!(face, Face::Right);
    assert!((far - 0.25).abs() < 0.01, "{far}");
}

/// Pieces that things bump into fill the same space as what is seen.
#[test]
fn its_pieces_are_where_it_is() {
    for sketch in all() {
        let form = Form::new(sketch.clone()).unwrap();
        assert!(!form.hulls().is_empty(), "{sketch:?}");
        let size = form.size();
        let is_in = |at: Vec3| {
            // As often out as in, from any place that isn't in it.
            let mut crossed = 0;
            let way = Vec3::new(0.013, 0.021, 1.0);
            for [a, b, c] in form.mesh.triangles() {
                let hits = |a, b, c| mesh::triangle_hit([a, b, c], at, way).is_some();
                crossed += i32::from(hits(a, b, c)) - i32::from(hits(a, c, b));
            }
            crossed != 0
        };
        let mut wrong = 0;
        let mut inside = 0;
        for i in 0..9_i32.pow(3) {
            let at = Vec3::new((i % 9) as f32, (i / 9 % 9) as f32, (i / 81) as f32);
            let at = (at - 4.0) * 0.119 + 0.0031;
            let hulls = form.hulls().iter();
            let near = hulls.filter_map(|hull| hull.nearest(at * size, size, f32::MAX));
            let far = near.map(|near| near.distance(at * size));
            let far = far.fold(f32::MAX, f32::min);
            let is_in = is_in(at);
            inside += u32::from(is_in);
            // Nobody bumps into nothing.
            wrong += u32::from(!is_in && far < 1e-6);
            // A little off is what makes them simple.
            assert!(
                !is_in || far < size.max_element() * 0.03,
                "{far} {sketch:?}"
            );
        }
        assert!(inside > 9, "{inside} {sketch:?}");
        let few = inside / 8;
        assert!(wrong <= few + 2, "{wrong} of {inside} {sketch:?}");
    }
}

#[test]
fn what_cant_be_made_says_why() {
    let of = |outline: &[[f32; 2]]| Form::new(sketch(corners(outline), Make::Standing));
    let why = |made: Result<Form, SketchError>| made.err();
    assert_eq!(why(of(&[[0.0, 0.0], [1.0, 0.0]])), Some(SketchError::Few));
    let bow = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]];
    assert_eq!(why(of(&bow)), Some(SketchError::Crossing));
    let thin = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]];
    assert_eq!(why(of(&thin)), Some(SketchError::Crossing));
    let wide = [[0.0, 0.0], [f32::NAN, 0.0], [1.0, 1.0]];
    assert_eq!(why(of(&wide)), Some(SketchError::Number));
    let mut ring = sketch(corner_piece(), Make::Standing);
    ring.holes = vec![round_square([0.5, 1.5], 0.2)];
    assert_eq!(why(Form::new(ring.clone())), Some(SketchError::Outside));
    ring.holes = vec![round_square([0.5, 0.9], 0.2)];
    assert_eq!(why(Form::new(ring.clone())), Some(SketchError::Crossing));
    ring.holes = vec![round_square([0.5, 0.5], 0.3), round_square([0.5, 0.5], 0.1)];
    assert_eq!(why(Form::new(ring.clone())), Some(SketchError::Outside));
    ring.holes = vec![round_square([0.5, 0.5], 0.3)];
    assert!(Form::new(ring).is_ok());
}

#[test]
fn a_file_only_has_what_was_drawn_and_bad_ones_are_refused() {
    let mut sketch = sketch(star(), Make::Lying);
    sketch.outline[0].round = 0.5;
    let form = Form::new(sketch).unwrap();
    let text = serde_json::to_string(&form).unwrap();
    assert!(text.len() < 700, "{text}");
    assert_eq!(serde_json::from_str::<Form>(&text).unwrap(), form);
    let bad = text.replace("\"thick\":0.5", "\"thick\":-1.0");
    assert!(serde_json::from_str::<Form>(&bad).is_err());
}

#[test]
fn the_edge_of_what_is_seen_goes_around_it() {
    let form = Form::new(sketch(corner_piece(), Make::Standing)).unwrap();
    // Straight ahead, only the front face is seen, which has six sides.
    assert_eq!(form.outline(Vec3::Z * 5.0).len(), 6);
    let count = form.rough().len();
    assert!((16..40).contains(&count), "{count}");
}
