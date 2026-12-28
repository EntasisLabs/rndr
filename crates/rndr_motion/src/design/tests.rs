use super::*;
use crate::scene::Shape;

fn block(size: Vec3) -> Design {
    Bench::default().design_of(&Shape::Cube, size).unwrap()
}

fn build(design: &Design) -> Built {
    let built = Bench::default().build(design, true).unwrap();
    assert_eq!(built.problems, []);
    built
}

/// How much is inside, from the triangles that are shown.
fn volume(built: &Built) -> f32 {
    let size = built.form.size().as_dvec3();
    let all = built.form.rough().into_iter().map(|corners| {
        let [a, b, c] = corners.map(|at| at.as_dvec3() * size);
        a.dot(b.cross(c)) / 6.0
    });
    all.sum::<f64>() as f32
}

fn close(a: f32, b: f32, by: f32) {
    assert!((a - b).abs() <= by, "{a} isn't {b}");
}

fn edges(built: &Built, is: impl Fn(&EdgeLine) -> bool) -> Vec<EdgeId> {
    let all = built.edges().into_iter().filter(|edge| is(edge));
    all.map(|edge| edge.id).collect()
}

fn beveled(design: &Design, size: f32, round: bool, is: impl Fn(&EdgeLine) -> bool) -> Design {
    let edges = edges(&build(design), is);
    assert!(!edges.is_empty());
    let mut design = design.clone();
    design.add(What::Bevel { edges, size, round });
    design
}

const PI: f32 = std::f32::consts::PI;

#[test]
fn shapes_become_steps_and_stay_as_they_are() {
    let size = Vec3::new(2.0, 1.0, 3.0);
    let built = build(&block(size));
    assert_eq!(built.form.size(), size);
    close(volume(&built), 6.0, 1e-4);
    assert_eq!(built.edges().len(), 12);
    assert!(built
        .edges()
        .iter()
        .all(|edge| edge.sticks_out && edge.line.len() == 2));
    let mut bench = Bench::default();
    let pole = bench
        .design_of(&Shape::Cylinder, Vec3::new(2.0, 3.0, 2.0))
        .unwrap();
    let pole = build(&pole);
    close(volume(&pole), PI * 3.0, 0.05);
    // One edge all the way around each end.
    assert_eq!(pole.edges().len(), 2);
    let ball = bench.design_of(&Shape::Sphere, Vec3::splat(2.0)).unwrap();
    let ball = build(&ball);
    close(volume(&ball), PI * 4.0 / 3.0, 0.03);
    assert_eq!(ball.edges(), []);
    assert_eq!(bench.design_of(&Shape::Plane, Vec3::ONE), None);
}

#[test]
fn round_edges_take_off_just_what_they_should() {
    let r = 0.2;
    let corner = |round: bool| {
        if round {
            r * r * (1.0 - PI / 4.0)
        } else {
            r * r / 2.0
        }
    };
    let block = block(Vec3::new(2.0, 1.0, 3.0));
    for round in [true, false] {
        // One along the length.
        let one = beveled(&block, r, round, |e| e.id.at.x > 0.9 && e.id.at.y > 0.4);
        let one = build(&one);
        close(volume(&one), 6.0 - corner(round) * 3.0, 2e-3);
        assert_eq!(one.form.size(), Vec3::new(2.0, 1.0, 3.0));
    }
    // All of them: what is left is a block with a quarter of a pole along each edge, and
    // an eighth of a ball at each corner.
    let all = build(&beveled(&block, r, true, |_| true));
    let inner = Vec3::new(2.0, 1.0, 3.0) - 2.0 * r;
    let sides = 2.0 * r * (inner.x * inner.y + inner.y * inner.z + inner.z * inner.x);
    let poles = PI * r * r * inner.element_sum();
    let expected = inner.element_product() + sides + poles + PI * 4.0 / 3.0 * r.powi(3);
    close(volume(&all), expected, 6e-3);
    // Nothing sharp is left.
    assert_eq!(all.edges(), []);
}

#[test]
fn a_bevel_follows_round_edges_and_fills_inner_ones() {
    let mut bench = Bench::default();
    let pole = bench
        .design_of(&Shape::Cylinder, Vec3::new(2.0, 1.0, 2.0))
        .unwrap();
    let whole = volume(&build(&pole));
    let top = build(&beveled(&pole, 0.2, true, |e| e.id.at.y > 0.0));
    // What goes off is turned about the middle, by Pappus.
    let off = 0.04 * (1.0 - PI / 4.0);
    let far = 1.0 - 0.2 * (1.0 - (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let far = far.max(0.9);
    close(volume(&top), whole - off * 2.0 * PI * far, 4e-3);
    assert_eq!(top.edges().len(), 1);

    // A smaller block on top of a larger one, with the edge around its foot filled.
    let mut two = block(Vec3::new(3.0, 1.0, 3.0));
    let top = Side {
        step: 0,
        part: Side::FRONT,
        mirrored: false,
    };
    let spot = Spot {
        on: Some(top),
        ..Spot::facing(Vec3::Y * 0.5, Vec3::Y)
    };
    two.add(What::Pull {
        spot,
        drawing: Flat::rectangle(1.0, 1.0),
        range: [0.0, 1.0],
        cuts: false,
    });
    let before = build(&two);
    close(volume(&before), 10.0, 1e-3);
    let foot = beveled(&two, 0.1, true, |e| !e.sticks_out);
    let foot = build(&foot);
    let more = 0.01 * (1.0 - PI / 4.0) * 4.0;
    close(volume(&foot), 10.0 + more, 1.5e-3);
}

#[test]
fn an_inner_corner_is_beveled_halfway() {
    let corners = [
        [0.0, 0.0],
        [2.0, 0.0],
        [2.0, 1.0],
        [1.0, 1.0],
        [1.0, 2.0],
        [0.0, 2.0],
    ];
    let design = Design::new(What::Pull {
        spot: Spot::LYING,
        drawing: Flat::of(corners.map(Corner::sharp).to_vec()),
        range: [0.0, 1.0],
        cuts: false,
    });
    let top = beveled(&design, 0.1, false, |e| {
        e.line.iter().all(|at| at.y > 0.999)
    });
    let built = build(&top);
    // It is as long as the middle of what goes off, which is a third in from the outline.
    let off = 0.005 * (8.0 - 8.0 * 0.1 / 3.0);
    close(volume(&built), 3.0 - off, 1e-4);
}

#[test]
fn cuts_go_in_from_where_they_are_drawn_and_move_with_the_side() {
    let mut design = block(Vec3::splat(2.0));
    let front = Side {
        step: 0,
        part: Side::along(0),
        mirrored: false,
    };
    let built = build(&design);
    let touch = built.touch(Vec3::new(0.1, 0.2, 5.0), Vec3::NEG_Z).unwrap();
    assert_eq!(touch.side, front);
    assert_eq!((touch.out, touch.far), (Vec3::Z, 4.0));
    let cut = design.add(What::Pull {
        spot: Spot {
            on: Some(front),
            ..Spot::facing(Vec3::Z, Vec3::Z)
        },
        drawing: Flat::rectangle(1.0, 1.0),
        range: [-0.5, 0.0],
        cuts: true,
    });
    close(volume(&build(&design)), 7.5, 1e-4);
    // Its floor.
    let built = build(&design);
    let floor = built.touch(Vec3::Z * 5.0, Vec3::NEG_Z).unwrap();
    assert_eq!(
        floor.side,
        Side {
            step: cut,
            part: Side::BACK,
            mirrored: false
        }
    );
    // Pushed in further, and then the block is made longer.
    let design = design.moved(floor.side, -0.25).unwrap();
    close(volume(&build(&design)), 7.25, 1e-4);
    let design = design.moved(front, 1.0).unwrap();
    let built = build(&design);
    close(volume(&built), 12.0 - 0.75, 1e-3);
    close(
        built.touch(Vec3::Z * 5.0, Vec3::NEG_Z).unwrap().at.z,
        1.25,
        1e-4,
    );
}

#[test]
fn a_bevel_stays_on_its_edge_when_an_earlier_step_changes() {
    let design = beveled(&block(Vec3::splat(2.0)), 0.2, true, |e| {
        e.id.at.y > 0.9 && e.id.at.z > 0.9
    });
    let top = Side {
        step: 0,
        part: Side::FRONT,
        mirrored: false,
    };
    let taller = design.moved(top, 3.0).unwrap();
    let built = build(&taller);
    close(volume(&built), 20.0 - 0.04 * (1.0 - PI / 4.0) * 2.0, 2e-3);
    // It is the one at the top and the front.
    let bend = built.touch(Vec3::new(0.0, 3.95, 5.0), Vec3::NEG_Z).unwrap();
    assert_eq!(bend.side.step, 1);

    // Once there is no such edge it says so, and the rest is still made.
    let mut gone = design.clone();
    gone.steps[0].what = What::Spin {
        spot: Spot::STANDING,
        drawing: Flat::round(2.0, 2.0),
        cuts: false,
    };
    let built = Bench::default().build(&gone, true).unwrap();
    assert_eq!(built.problems, [(1, Problem::NoEdges)]);
    let mut large = design;
    let What::Bevel { size, .. } = &mut large.steps[1].what else {
        unreachable!()
    };
    *size = 2.5;
    let built = Bench::default().build(&large, true).unwrap();
    assert_eq!(built.problems, [(1, Problem::TooLarge)]);
}

#[test]
fn the_other_half_is_like_the_first() {
    let mut design = block(Vec3::new(2.0, 1.0, 1.0));
    // Something on the right alone.
    design.add(What::Pull {
        spot: Spot::facing(Vec3::new(0.6, 0.5, 0.0), Vec3::Y),
        drawing: Flat::rectangle(0.4, 0.4),
        range: [-0.1, 0.5],
        cuts: false,
    });
    close(volume(&build(&design)), 2.08, 1e-4);
    design.add(What::Mirror {
        toward: Vec3::NEG_X,
        middle: 0.0,
    });
    let built = build(&design);
    close(volume(&built), 2.16, 1e-4);
    let sides = [0.6, -0.6].map(|x| {
        built
            .touch(Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y)
            .unwrap()
            .side
    });
    assert_eq!(
        sides[1],
        Side {
            mirrored: true,
            ..sides[0]
        }
    );
    // No seam in the middle.
    assert!(built
        .edges()
        .iter()
        .all(|edge| edge.line.iter().any(|at| at.x.abs() > 0.01)));
}

fn body() -> Design {
    let rib = |at: f32, wide: f32, high: f32| {
        let (x, y) = (wide * 0.5, high);
        let corners = [
            ([-x, 0.0], 0.1),
            ([x, 0.0], 0.1),
            ([x * 0.8, y], 0.5),
            ([-x * 0.8, y], 0.5),
        ];
        let outline = corners.map(|(at, round)| Corner { at, round }).to_vec();
        Rib { at, outline }
    };
    Design::new(What::Blend {
        spot: Spot::STANDING,
        ribs: vec![
            rib(-2.0, 1.4, 0.7),
            rib(-1.0, 1.8, 1.3),
            rib(0.5, 1.8, 1.2),
            rib(2.0, 1.3, 0.5),
        ],
        smooth: true,
        cuts: false,
    })
}

#[test]
fn a_blend_goes_through_its_sections_and_its_ends_can_be_round() {
    let body = body();
    let built = build(&body);
    let size = built.form.size();
    close(size.z, 4.0, 1e-4);
    // Never out beyond the widest and the highest.
    assert!((1.75..=1.8).contains(&size.x), "{size}");
    close(size.y, 1.3, 1e-4);
    let top = |z: f32| {
        built
            .touch(Vec3::new(0.0, 5.0, z), Vec3::NEG_Y)
            .unwrap()
            .at
            .y
    };
    close(top(0.5), 1.2, 1e-3);
    assert!((0.5..1.2).contains(&top(1.2)));
    // All the way around the front and the back.
    let round = beveled(&body, 0.1, true, |e| {
        e.id.between.iter().any(|side| side.part <= Side::BACK)
    });
    let round = build(&round);
    assert!(volume(&round) < volume(&built) - 0.005);
    assert!(volume(&round) > volume(&built) - 0.05);
}

#[test]
fn it_opens_as_it_was_saved_without_being_made_again() {
    let design = beveled(&body(), 0.1, true, |e| e.id.at.z > 1.9);
    let built = build(&design);
    let text = serde_json::to_string(&Shape::Made(Arc::clone(&built.form))).unwrap();
    let Shape::Made(read) = serde_json::from_str::<Shape>(&text).unwrap() else {
        unreachable!()
    };
    assert_eq!(read, built.form);
    assert_eq!(read.size(), built.form.size());
    assert_eq!(read.rough(), built.form.rough());
    assert_eq!(read.hulls().len(), built.form.hulls().len());
    assert!(!read.hulls().is_empty());
    for (from, to) in [
        ("\"places\":\"", "\"places\":\"AAAA"),
        ("\"smooth\":true", "\"smooth\":1"),
    ] {
        let broken = text.replacen(from, to, 1);
        assert_ne!(broken, text);
        assert!(serde_json::from_str::<Shape>(&broken).is_err());
    }
}

#[test]
fn an_arch_can_be_walked_through() {
    let mut design = block(Vec3::new(4.0, 3.0, 1.0));
    design.add(What::Pull {
        spot: Spot::facing(Vec3::new(0.0, -0.5, 0.0), Vec3::Z),
        drawing: Flat::rectangle(1.6, 2.0),
        range: [-2.0, 2.0],
        cuts: true,
    });
    let form = build(&design).form;
    let size = form.size();
    let hits = |at: Vec3| {
        form.hulls()
            .iter()
            .any(|h| h.nearest(at, size, 0.01).is_some())
    };
    assert!(!hits(Vec3::new(0.0, -0.8, 0.0)));
    assert!(hits(Vec3::new(1.5, 0.0, 0.0)) && hits(Vec3::new(0.0, 1.2, 0.0)));
}

/// Things with all kinds of edges next to each other.
fn odd_ones() -> Vec<(&'static str, Design)> {
    let top = |step: u32| Side {
        step,
        part: Side::FRONT,
        mirrored: false,
    };
    let on_top = Spot {
        on: Some(top(0)),
        ..Spot::facing(Vec3::Y * 0.5, Vec3::Y)
    };
    let pull = |spot: Spot, drawing: Flat, range: [f32; 2], cuts: bool| What::Pull {
        spot,
        drawing,
        range,
        cuts,
    };
    let base = || block(Vec3::new(3.0, 1.0, 2.0));
    let star: Vec<Corner> = (0..10)
        .map(|i| {
            let far = if i % 2 == 0 { 1.0 } else { 0.5 };
            let (sin, cos) = (i as f32 * PI / 5.0).sin_cos();
            Corner::sharp([sin * far, cos * far])
        })
        .collect();
    let mut holed = base();
    holed.add(pull(on_top, Flat::round(0.8, 0.8), [-2.0, 0.0], true));
    let mut pocket = base();
    pocket.add(pull(on_top, Flat::rectangle(1.5, 1.0), [-0.5, 0.0], true));
    let mut slot = base();
    slot.add(pull(on_top, Flat::rectangle(0.6, 2.0), [-0.4, 0.0], true));
    let mut boss = base();
    boss.add(pull(on_top, Flat::round(1.0, 1.0), [0.0, 0.6], false));
    let mut askew = base();
    let tilted = Spot::facing(Vec3::new(1.5, 0.5, 0.0), Vec3::new(1.0, 1.0, 0.0));
    askew.add(pull(tilted, Flat::rectangle(4.0, 4.0), [-0.4, 2.0], true));
    let mut crossed = Bench::default()
        .design_of(&Shape::Cylinder, Vec3::new(1.0, 3.0, 1.0))
        .unwrap();
    crossed.add(pull(
        Spot::STANDING,
        Flat::round(0.7, 0.7),
        [-1.2, 1.2],
        false,
    ));
    let star = Design::new(pull(Spot::LYING, Flat::of(star), [0.0, 0.5], false));
    vec![
        ("star", star),
        ("holed", holed),
        ("pocket", pocket),
        ("slot", slot),
        ("boss", boss),
        ("askew", askew),
        ("crossed", crossed),
        ("body", body()),
    ]
}

#[test]
fn every_edge_of_odd_things_can_be_beveled() {
    let mut wrong = Vec::new();
    for (name, design) in odd_ones() {
        let before = build(&design);
        let ids: Vec<EdgeLine> = before.edges();
        let mut all: Vec<Vec<EdgeId>> = ids.iter().map(|e| vec![e.id]).collect();
        all.push(ids.iter().filter(|e| e.sticks_out).map(|e| e.id).collect());
        all.push(ids.iter().map(|e| e.id).collect());
        for (which, edges) in all.into_iter().enumerate() {
            for (size, round) in [
                (0.05, true),
                (0.05, false),
                (0.013, true),
                (0.24, true),
                (0.24, false),
            ] {
                let mut design = design.clone();
                design.add(What::Bevel {
                    edges: edges.clone(),
                    size,
                    round,
                });
                let built = Bench::default().build(&design, false).unwrap();
                let off = volume(&before) - volume(&built);
                // It is as much as goes off along each, and no more than that.
                let long =
                    |line: &[Vec3]| line.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
                let least = size * size * if round { 0.02 } else { 0.05 };
                let picked = ids.iter().filter(|e| edges.contains(&e.id));
                let long: f32 = picked.map(|e| long(&e.line)).sum();
                let far = built.form.size() - before.form.size();
                // A large one can have no room, but then nothing changes.
                let is_large = size > 0.2;
                if is_large && !built.problems.is_empty() && off == 0.0 {
                    continue;
                }
                if !built.problems.is_empty()
                    || off.abs() > size * size * long + 1e-4
                    || (edges.len() == 1 && !is_large && off.abs() < least * long * 0.5)
                    || far.max_element() > 1e-3
                {
                    wrong.push(format!(
                        "{name} {which} of {} {size} {round}: {off} of {long} {far} {:?}",
                        ids.len(),
                        built.problems
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_object_is_modeled_where_it_is_and_the_others_like_it_stay() {
    use crate::{Edit, EditError, Object, Project};
    use rndr_core::Color;
    let mut project = Project::default();
    let mut cube = Object::cube("Cube", Color::WHITE).at(Vec3::new(1.0, 2.0, 3.0));
    cube.scale = crate::Track::new(Vec3::new(2.0, 1.0, 1.0));
    let id = project.add(cube.clone()).unwrap();
    let other = project.add(cube).unwrap();
    let mut design = block(Vec3::new(2.0, 1.0, 1.0));
    let right = Side {
        step: 0,
        part: Side::along(1),
        mirrored: false,
    };
    let form = build(&design).form;
    project.edit(Edit::Remake { id, to: form }).unwrap();
    design = design.moved(right, 1.0).unwrap();
    let form = build(&design).form;
    project
        .edit(Edit::Remake {
            id,
            to: Arc::clone(&form),
        })
        .unwrap();
    let bounds = |project: &Project, id| project.document().bounds(&[id], 0.0).unwrap();
    assert_eq!(
        bounds(&project, id),
        [Vec3::new(0.0, 1.5, 2.5), Vec3::new(3.0, 2.5, 3.5)]
    );
    assert_eq!(bounds(&project, other)[1], Vec3::new(2.0, 2.5, 3.5));
    // Also when it is half as large by now, or stands on its underside.
    let object = project.document().object(id).unwrap().clone();
    assert_eq!(object.scale.at(0.0), form.size());
    let mut small = object;
    small.scale = crate::Track::new(form.size() * 0.5);
    small.joint = Vec3::NEG_Y * 0.5;
    let small = project.add(small).unwrap();
    let before = bounds(&project, small);
    let shape = Shape::Made(Arc::clone(&form));
    let design = Bench::default()
        .design_of(&shape, form.size() * 0.5)
        .unwrap();
    let top = Side {
        step: 0,
        part: Side::FRONT,
        mirrored: false,
    };
    let form = build(&design.moved(top, 1.0).unwrap()).form;
    project
        .edit(Edit::Remake {
            id: small,
            to: form.clone(),
        })
        .unwrap();
    let after = bounds(&project, small);
    assert_eq!((after[0], after[1]), (before[0], before[1] + Vec3::Y));
    let plane = project
        .add(Object::new(Shape::Plane, "Plane", Color::WHITE))
        .unwrap();
    let refused = project.edit(Edit::Remake {
        id: plane,
        to: form,
    });
    assert_eq!(refused, Err(EditError::NoInside));
    // Twice as large is the same in every step.
    let grown = beveled(&body(), 0.1, true, |e| e.id.at.z > 1.9);
    let (once, twice) = (build(&grown), build(&grown.grown(2.0)));
    close(volume(&twice), volume(&once) * 8.0, 0.05);
}

#[cfg(feature = "viewport")]
#[test]
fn light_bends_over_what_is_round_and_not_over_what_is_flat() {
    let round = beveled(&block(Vec3::ONE), 0.2, true, |_| true);
    let form = build(&round).form;
    let bent = form.mesh().vertices.iter().filter(|v| v.bent).count();
    assert!(bent > 300, "{bent}");
    let block = build(&block(Vec3::ONE)).form;
    assert!(block.mesh().vertices.iter().all(|v| !v.bent));
}

/// How many parts there are that don't touch.
fn parts(built: &Built) -> usize {
    let mut parts: Vec<Vec<[u32; 3]>> = Vec::new();
    for corners in built.form.rough() {
        let mut one = corners.map(|at| at.to_array().map(f32::to_bits)).to_vec();
        parts.retain_mut(|part| {
            let touches = part.iter().any(|at| one[..3].contains(at));
            if touches {
                one.append(part);
            }
            !touches
        });
        parts.push(one);
    }
    parts.len()
}

#[test]
fn what_is_hollow_stays_hollow() {
    let mut design = block(Vec3::splat(2.0));
    design.add(What::Spin {
        spot: Spot::STANDING,
        drawing: Flat::round(1.0, 1.0),
        cuts: true,
    });
    let hollow = volume(&build(&design));
    close(hollow, 8.0 - PI / 6.0, 0.02);
    // The same with a speck of its own size next to nothing beside it.
    design.add(What::Pull {
        spot: Spot::facing(Vec3::X * 3.0, Vec3::Y),
        drawing: Flat::rectangle(0.003, 0.003),
        range: [0.0, 0.003],
        cuts: false,
    });
    let built = build(&design);
    close(volume(&built), hollow, 1e-4);
    assert_eq!(parts(&built), 2);
}

#[test]
fn cutting_leaves_no_specks_behind() {
    // Two dents in the side of a body, with a lip around each.
    let mut design = body();
    for z in [-1.2, 1.1] {
        design.add(What::Pull {
            spot: Spot::facing(Vec3::new(0.9, 0.4, z), Vec3::X),
            drawing: Flat::round(0.7, 0.7),
            range: [-0.4, 0.4],
            cuts: true,
        });
    }
    let mut design = beveled(&design, 0.02, true, |edge| {
        let mut steps = edge.id.between.iter().map(|side| side.step);
        steps.any(|step| step == 0) && edge.id.between.iter().any(|side| side.step > 0)
    });
    design.add(What::Mirror {
        toward: Vec3::NEG_X,
        middle: 0.0,
    });
    let built = build(&design);
    assert_eq!(parts(&built), 1);
}
