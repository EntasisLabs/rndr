//! Two unrelated sets of sample data for the same view: a sphere of notes to
//! go inside, and an open ring of peers.

use rndr_core::Color;
use rndr_space::{Backdrop, Camera, Point, Route, Scene, SceneError, Shell, Strand};

/// What the example says about one point. The scene knows only the id.
#[derive(Clone, Copy)]
pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub detail: &'static str,
    /// The side of the point its label goes on when there's room.
    pub side: [f32; 2],
}

const fn topic(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    detail: &'static str,
    side: [f32; 2],
) -> Topic {
    Topic {
        id,
        title,
        subtitle,
        detail,
        side,
    }
}

/// Something to show, and the words around it.
pub struct Fixture {
    pub name: &'static str,
    /// What the breadcrumb calls the level where points can be chosen.
    pub inside: &'static str,
    pub topics: &'static [Topic],
    pub make: fn() -> Result<(Scene, Route), SceneError>,
}

pub const FIXTURES: [Fixture; 2] = [
    Fixture {
        name: "Notebook",
        inside: "Threads",
        topics: &NOTES,
        make: notebook,
    },
    Fixture {
        name: "Stations",
        inside: "Network",
        topics: &STATIONS,
        make: stations,
    },
];

const NOTES: [Topic; 4] = [
    topic(
        "tidewater",
        "Tidewater",
        "The morning survey",
        "Low water was eleven minutes later than the table. The gauge by the steps agrees.",
        [1.0, 1.0],
    ),
    topic(
        "lantern",
        "Lantern",
        "Signal timing",
        "Four seconds lit, two dark. The north light runs slow when it is cold.",
        [1.0, -1.0],
    ),
    topic(
        "juniper",
        "Juniper",
        "Seed catalog",
        "Thirty-one packets, nine of them unlabeled. Start with the ones from the ridge.",
        [0.0, -1.0],
    ),
    topic(
        "harbor",
        "Harbor",
        "Where the boats winter",
        "The slip needs a new cradle before October. Ask for the drawings first.",
        [1.0, -1.0],
    ),
];

// The composition was drawn as knots on a 1600 by 1024 picture taken from
// inside: x and y on the picture, then distance from the camera. That belongs
// to this example. The scene gets world coordinates.
type Drawn = [f32; 3];

const EYE: [f32; 3] = [0.13, 0.015, 0.54];

fn world(knots: &[Drawn]) -> Vec<[f32; 3]> {
    knots
        .iter()
        .map(|&[x, y, away]| {
            [
                EYE[0] + (x - 800.0) * away / 899.0,
                EYE[1] + (y - 476.0) * away / 899.0,
                EYE[2] - away,
            ]
        })
        .collect()
}

const WARM: Color = Color::rgb(1.0, 0.372, 0.195);

fn notebook() -> Result<(Scene, Route), SceneError> {
    let tide = Strand::new(
        "tide",
        world(&[
            [-500.0, 1000.0, 0.506],
            [-135.0, 826.0, 0.365],
            [266.0, 682.0, 0.36],
            [453.0, 565.0, 0.414],
            [580.0, 510.0, 0.45],
            [813.0, 473.0, 0.505],
            [997.0, 434.0, 0.62],
            [1124.0, 341.0, 0.753],
            [1278.0, 298.0, 0.81],
            [1457.0, 245.0, 0.848],
            [1775.0, 150.0, 0.68],
        ]),
    )
    .color(WARM)
    .spread(0.024)
    .core(1.62)
    .through(0.02)
    .glints([2.0, 4.0, 6.0, 8.0]);
    let light = Strand::new(
        "light",
        world(&[
            [-700.0, 925.0, 0.418],
            [-50.0, 576.0, 0.32],
            [125.0, 404.0, 0.42],
            [264.0, 277.0, 0.62],
            [419.0, 333.0, 0.78],
            [554.0, 312.0, 0.94],
            [679.0, 126.0, 1.03],
            [670.0, -96.0, 1.1],
            [835.0, -260.0, 0.9],
        ]),
    )
    .color(Color::rgb(0.52, 0.24, 1.0));
    let seed = Strand::new(
        "seed",
        world(&[
            [390.0, -385.0, 0.76],
            [726.0, 48.0, 1.06],
            [802.0, 217.0, 1.19],
            [940.0, 279.0, 1.073],
            [1125.0, 288.0, 0.758],
            [1340.0, 342.0, 0.617],
            [1582.0, 485.0, 0.398],
            [2058.0, 701.0, 0.376],
        ]),
    )
    .color(Color::rgb(0.14, 0.36, 1.0));
    let slip = Strand::new(
        "slip",
        world(&[
            [525.0, 655.0, 1.34],
            [590.0, 622.0, 1.2],
            [628.0, 654.0, 0.997],
            [743.0, 682.0, 0.923],
            [905.0, 660.0, 0.803],
            [1054.0, 674.0, 0.661],
            [1005.0, 786.0, 0.432],
            [1104.0, 886.0, 0.335],
            [1640.0, 1093.0, 0.26],
            [2360.0, 1020.0, 0.34],
        ]),
    )
    .color(Color::rgb(0.277, 0.216, 1.0))
    .taper(3.0, 0.65);
    // Two currents with nothing on them, for depth.
    let above = Strand::new(
        "above",
        world(&[
            [-1082.0, 128.0, 0.42],
            [-200.0, 274.0, 0.238],
            [214.0, 154.0, 0.218],
            [518.0, 161.0, 0.3],
            [739.0, 57.0, 0.4],
            [1129.0, -425.0, 0.516],
        ]),
    )
    .color(Color::rgb(0.43, 0.21, 1.0));
    let below = Strand::new(
        "below",
        world(&[
            [1830.0, 286.0, 0.579],
            [1514.0, 560.0, 0.273],
            [1412.0, 783.0, 0.226],
            [1175.0, 969.0, 0.201],
            [389.0, 1300.0, 0.239],
        ]),
    )
    .color(Color::rgb(0.082, 0.19, 1.0));
    let quiet = |strand: Strand| strand.spread(0.03).brightness(0.46).fibers(96);

    let points = NOTES.iter().map(|note| {
        let point = match note.id {
            "tidewater" => Point::on(note.id, "tide", 5.0).radius(13.0).beacon(),
            "lantern" => Point::on(note.id, "light", 3.0),
            "juniper" => Point::on(note.id, "seed", 4.0),
            _ => Point::on(note.id, "slip", 5.0),
        };
        point.named(format!("{}, {}", note.title, note.subtitle))
    });
    let scene = Scene::new(
        [tide, light, seed, slip, quiet(above), quiet(below)],
        points,
    )?
    .with_shell(Shell::default());

    let outside = Camera {
        distance: 3.67,
        yaw: 0.26,
        focal: 1.085,
        center: [0.5, 0.47],
        ..Camera::default()
    };
    let inside = Camera {
        target: [EYE[0], EYE[1], 0.0],
        distance: EYE[2],
        focal: 0.956,
        center: [0.5, 0.48],
        ..Camera::default()
    };
    Ok((scene, Route::through(outside, inside)))
}

const STATIONS: [Topic; 8] = [
    topic(
        "mill",
        "Mill",
        "Hub",
        "Relays for the whole valley. Two spare channels.",
        [1.0, 0.0],
    ),
    topic(
        "ridge",
        "Ridge",
        "Up 41 days",
        "Best view of the others, and the most wind.",
        [0.0, -1.0],
    ),
    topic(
        "quarry",
        "Quarry",
        "Up 12 days",
        "Restarted after the storm. Nothing was lost.",
        [1.0, 0.0],
    ),
    topic(
        "orchard",
        "Orchard",
        "Up 88 days",
        "Runs on the panel by the gate.",
        [-1.0, 0.0],
    ),
    topic(
        "ferry",
        "Ferry",
        "Up 5 days",
        "Only reachable at high water.",
        [0.0, 1.0],
    ),
    topic(
        "chapel",
        "Chapel",
        "Up 63 days",
        "The bell tower has the antenna.",
        [1.0, 0.0],
    ),
    topic(
        "weir",
        "Weir",
        "Up 30 days",
        "Reports the river level every hour.",
        [-1.0, 0.0],
    ),
    topic(
        "beacon",
        "Beacon",
        "Up 140 days",
        "The oldest one still on its first battery.",
        [0.0, -1.0],
    ),
];

fn stations() -> Result<(Scene, Route), SceneError> {
    let place = |id: &str| match id {
        "mill" => [0.05, 0.08, 0.05],
        "ridge" => [-0.35, -0.78, -0.30],
        "quarry" => [0.98, -0.28, 0.12],
        "orchard" => [-1.12, 0.02, 0.22],
        "ferry" => [-0.42, 0.80, 0.42],
        "chapel" => [0.72, 0.62, -0.48],
        "weir" => [-0.72, 0.40, -0.72],
        _ => [0.52, -0.80, -0.62],
    };
    let points = STATIONS.iter().map(|station| {
        let hub = station.id == "mill";
        Point::at(station.id, place(station.id))
            .named(format!("{}, {}", station.title, station.subtitle))
            .radius(if hub { 11.0 } else { 7.5 })
            .color(if hub {
                Color::rgb(1.0, 0.62, 0.30)
            } else {
                Color::rgb(0.25, 0.72, 0.78)
            })
    });
    let teal = Color::rgb(0.08, 0.52, 0.62);
    let green = Color::rgb(0.14, 0.62, 0.36);
    let amber = Color::rgb(1.0, 0.46, 0.18);
    let links = [
        ("mill", "ridge", amber, [-0.20, 0.0, 0.18]),
        ("mill", "quarry", amber, [0.0, -0.16, 0.20]),
        ("mill", "orchard", amber, [0.0, 0.18, 0.16]),
        ("mill", "chapel", amber, [0.0, 0.10, 0.16]),
        ("ridge", "beacon", teal, [0.0, -0.16, -0.10]),
        ("beacon", "quarry", teal, [0.16, -0.08, 0.0]),
        ("orchard", "ridge", teal, [-0.16, -0.12, 0.0]),
        ("orchard", "weir", green, [-0.12, 0.10, 0.0]),
        ("weir", "ferry", green, [-0.06, 0.16, 0.0]),
        ("ferry", "chapel", green, [0.0, 0.22, 0.12]),
        ("chapel", "quarry", teal, [0.18, 0.06, 0.0]),
    ]
    .map(|(from, to, color, bow)| {
        Strand::link(format!("{from}-{to}"), from, to)
            .bow(bow)
            .color(color)
            .spread(0.05)
            .fibers(40)
            .brightness(0.8)
    });
    let scene = Scene::new(links, points)?.with_backdrop(Backdrop {
        center: Color::rgb(0.020, 0.052, 0.068),
        edge: Color::rgb(0.010, 0.022, 0.034),
        ..Backdrop::default()
    });
    let camera = Camera {
        distance: 3.5,
        yaw: 0.22,
        pitch: 0.12,
        ..Camera::default()
    };
    Ok((scene, Route::open(camera)))
}
