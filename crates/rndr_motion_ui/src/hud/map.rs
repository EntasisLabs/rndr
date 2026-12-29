//! Parts that say where things are: a radar, a map and a compass.

use rndr_core::Color;
use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{Footprint, Play};
use rndr_paint::{Path, SceneLayer};

use super::live::Moved;
use super::look::HudShape;
use super::parts::Part;
use super::pen::{clear, large, mix, small, At, Pen, Words};
use super::sign::Sign;

/// How much higher than the feet of the heroes a floor can be that they walk on.
const STEP: f32 = 0.4;
/// What starts this far above them is a ceiling.
const HEAD: f32 = 2.4;

#[derive(Clone, Copy, Debug)]
struct Dot {
    at: Vec3,
    kind: DotKind,
}

#[derive(Clone, Copy, Debug)]
enum DotKind {
    /// Which one, and which way they look.
    Player(usize, Vec3),
    Foe,
    Sign(Sign, Option<Color>),
}

/// Where the heroes and the enemies of a game are, and what the camera sees.
#[derive(Clone, Debug)]
struct Around {
    middle: Vec3,
    /// How far the camera is turned.
    yaw: f32,
    /// How far it is to the edge.
    far: f32,
    dots: Vec<Dot>,
}

impl Around {
    fn new(game: &Play, far: f32) -> Self {
        let heroes = game.heroes().into_iter().enumerate();
        let players: Vec<Dot> = heroes
            .filter_map(|(n, who)| {
                let at = game.feet_of(who)?;
                let kind = DotKind::Player(n, game.front_of(who).unwrap_or(Vec3::ZERO));
                Some(Dot { at, kind })
            })
            .collect();
        let middle = players.iter().map(|dot| dot.at).sum::<Vec3>();
        let enemies = game.enemies().into_iter();
        let foes = enemies.filter_map(|enemy| game.feet_of(enemy));
        let foes = foes.map(|at| Dot {
            at,
            kind: DotKind::Foe,
        });
        Self {
            middle: middle / players.len().max(1) as f32,
            yaw: game.camera().yaw,
            far: far.max(0.1),
            dots: foes.chain(players).collect(),
        }
    }

    fn sign(&mut self, sign: Sign, at: Vec3, color: Option<Color>) {
        let kind = DotKind::Sign(sign, color);
        self.dots.push(Dot { at, kind });
    }

    /// Which way something is on screen, where up is where the camera looks.
    fn turned(&self, way: Vec3) -> Vec2 {
        turned(self.yaw, way)
    }
}

fn turned(yaw: f32, way: Vec3) -> Vec2 {
    let (sin, cos) = yaw.sin_cos();
    Vec2::new(way.x * cos - way.z * sin, way.x * sin + way.z * cos)
}

fn paint_dot(pen: &mut Pen, dot: Dot, at: Vec2, front: Vec2, is_near: bool) {
    let look = pen.look;
    let Vec2 { x, y } = at;
    match dot.kind {
        DotKind::Player(n, _) => {
            let color = look.player(n);
            if let Some(front) = front.try_normalize() {
                let on = |far: f32, side: f32| (at + front * far + front.perp() * side).to_array();
                let arrow = [on(17.0, 0.0), on(4.0, -8.0), on(4.0, 8.0)];
                pen.fill(Path::polygon(&arrow), Color::WHITE);
            }
            pen.fill(Path::ellipse([x, y], [7.5; 2]), Color::WHITE);
            pen.fill(Path::ellipse([x, y], [5.5; 2]), color);
        }
        DotKind::Foe if is_near => {
            let dot = Path::ellipse([x, y], [4.5; 2]);
            pen.glow(&dot, look.foe[1], 0.8);
            pen.fill(dot, look.foe[0]);
        }
        DotKind::Foe => pen.fill(Path::ellipse([x, y], [2.5; 2]), clear(look.foe[0], 0.7)),
        DotKind::Sign(sign, color) => {
            pen.fill(Path::ellipse([x, y], [11.0; 2]), look.back.with_alpha(0.85));
            pen.sign(sign, x, y, 16.0, color.unwrap_or(look.gold));
        }
    }
}

/// A round radar with everyone on it. Up on it is where the camera looks. For one that has
/// walls too, there is [`MiniMap`].
#[derive(Clone, Debug)]
pub struct Radar(Around);

impl Radar {
    /// Around the heroes of `game`, with them and all enemies on it. `far` is how far it
    /// is to its edge.
    pub fn around(game: &Play, far: f32) -> Self {
        Self(Around::new(game, far))
    }

    /// Something else on it. It stays on the edge when it is further away.
    pub fn sign(mut self, sign: impl Into<Sign>, at: Vec3) -> Self {
        self.0.sign(sign.into(), at, None);
        self
    }

    /// The same, in a colour.
    pub fn colored(mut self, sign: impl Into<Sign>, at: Vec3, color: Color) -> Self {
        self.0.sign(sign.into(), at, Some(color));
        self
    }
}

impl Part for Radar {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [172.0; 2]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // What is right in the game is right here too.
        pen.flip = false;
        let look = pen.look;
        let middle = pen.size[0] / 2.0;
        let r = middle - 6.0;
        let whole = |r: f32| Path::ellipse([middle; 2], [r; 2]);
        pen.fade(
            whole(r),
            [mix(look.back, look.power[1], 0.18), look.back],
            0.0,
            2.0 * middle,
        );
        for part in [0.36, 0.7] {
            pen.line(whole(r * part), clear(look.edge, 0.55), 1.0);
        }
        // What goes around it now and then.
        let wave = (moved.time * 0.45).fract();
        pen.line(
            whole(r * wave.max(0.02)),
            clear(look.power[0], (1.0 - wave) * 0.5),
            1.5,
        );
        pen.glow(&whole(r), look.power[1], 0.6);
        pen.line(whole(r), mix(look.edge, look.ink, 0.3), 2.0);
        for dot in &self.0.dots {
            let to = self.0.turned(dot.at - self.0.middle) / self.0.far;
            let is_near = to.length() <= 1.0;
            let at = to.clamp_length_max(1.0) * (r - 9.0) + Vec2::splat(middle);
            paint_dot(pen, *dot, at, Vec2::ZERO, is_near);
        }
    }
}

/// A map of the level from above, with its walls and floors, everyone on it, and signs for
/// where to go. It is made from what is there, so it is always right.
///
/// ```no_run
/// use rndr_motion_ui::{HudSpot, MiniMap, Player, Sign};
/// # use rndr_motion::glam::Vec3;
/// # let player: Player = todo!();
/// player.hud(|game, hud| {
///     let map = MiniMap::around(game, 14.0).name("The docks");
///     hud.put(HudSpot::TopRight, map.sign(Sign::Flag, Vec3::new(0.0, 0.0, 40.0)));
/// });
/// ```
#[derive(Clone, Debug)]
pub struct MiniMap {
    around: Around,
    plan: Vec<Footprint>,
    name: String,
    route: Vec<Vec3>,
    turns: bool,
    is_large: bool,
}

/// How much wider than high a large one is.
const LARGE: [f32; 2] = [720.0, 470.0];

impl MiniMap {
    /// Around the heroes of `game`. `far` is how far it is from the middle to the edge above.
    pub fn around(game: &Play, far: f32) -> Self {
        let around = Around::new(game, far);
        Self {
            // The corners are further away.
            plan: game.plan(around.middle, around.far * 1.6),
            around,
            name: String::new(),
            route: Vec::new(),
            turns: true,
            is_large: false,
        }
    }

    /// Where this is.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Something else on it. It stays on the edge when it is further away.
    pub fn sign(mut self, sign: impl Into<Sign>, at: Vec3) -> Self {
        self.around.sign(sign.into(), at, None);
        self
    }

    /// The same, in a colour.
    pub fn colored(mut self, sign: impl Into<Sign>, at: Vec3, color: Color) -> Self {
        self.around.sign(sign.into(), at, Some(color));
        self
    }

    /// A way to go, from place to place.
    pub fn route(mut self, places: impl IntoIterator<Item = Vec3>) -> Self {
        self.route = places.into_iter().collect();
        self
    }

    /// Have north, which is ahead along Z, always up. Otherwise up is where the camera
    /// looks.
    pub fn north_up(mut self) -> Self {
        self.turns = false;
        // The camera would look there.
        self.around.yaw = std::f32::consts::PI;
        self
    }

    /// A large one, for the [middle](super::HudSpot::Middle) of the screen while a key is
    /// held.
    pub fn large(mut self) -> Self {
        self.is_large = true;
        self
    }

    fn map(&self) -> [f32; 2] {
        if self.is_large {
            LARGE
        } else {
            [196.0; 2]
        }
    }

    /// Its outline, and how far something can be from its middle.
    fn frame(&self, look: HudShape) -> (Path, Vec2) {
        let [wide, high] = self.map();
        let half = Vec2::new(wide, high) / 2.0;
        match look {
            HudShape::Round if !self.is_large => {
                (Path::ellipse(half.to_array(), [half.x; 2]), half)
            }
            HudShape::Round => {
                let all = rndr_core::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: wide,
                    h: high,
                };
                (Path::round_rect(all, 26.0), half)
            }
            HudShape::Slanted => {
                let lean = high * 0.07;
                let points = [[lean, 0.0], [wide, 0.0], [wide - lean, high], [0.0, high]];
                (Path::polygon(&points), half - Vec2::X * lean)
            }
            HudShape::Cut => {
                let c = 16.0;
                let points = [
                    [c, 0.0],
                    [wide - c, 0.0],
                    [wide, c],
                    [wide, high - c],
                    [wide - c, high],
                    [c, high],
                    [0.0, high - c],
                    [0.0, c],
                ];
                (Path::polygon(&points), half)
            }
        }
    }

    fn paint_plan(&self, pen: &mut Pen, place: impl Fn(Vec2) -> Vec2) {
        let look = pen.look;
        let feet = self.around.middle.y;
        let back = look.back.with_alpha(1.0);
        for part in &self.plan {
            let [low, high] = part.ends;
            if part.outline.len() < 3 || low > feet + HEAD {
                continue;
            }
            let outline: Vec<[f32; 2]> = part
                .outline
                .iter()
                .map(|at| place(*at).to_array())
                .collect();
            let path = Path::polygon(&outline);
            if high <= feet + STEP {
                pen.fill(path, mix(back, part.color, 0.42).with_alpha(0.96));
            } else {
                // The higher, the lighter.
                let up = ((high - feet) / 6.0).clamp(0.0, 1.0);
                let color = mix(mix(back, part.color, 0.7), look.ink, 0.16 + 0.2 * up);
                pen.fill(path.clone(), color.with_alpha(1.0));
                pen.line(path, clear(look.ink, 0.6), 1.2);
            }
        }
    }

    fn paint_route(&self, pen: &mut Pen, place: impl Fn(Vec2) -> Vec2, time: f32) {
        const APART: f32 = 11.0;
        let points: Vec<Vec2> = self
            .route
            .iter()
            .map(|at| place(Vec2::new(at.x, at.z)))
            .collect();
        // It goes there.
        let mut next = (time * 14.0) % APART;
        for pair in points.windows(2) {
            let way = pair[1] - pair[0];
            let long = way.length();
            // One that leaves the map a long way isn't all painted.
            while next < long.min(1500.0) {
                let at = pair[0] + way * (next / long);
                let dot = Path::ellipse(at.to_array(), [2.6; 2]);
                pen.fill(dot, pen.look.gold);
                next += APART;
            }
            next = (next - long).max(0.0);
        }
    }
}

impl Part for MiniMap {
    fn size(&self, _: &Pen) -> [f32; 2] {
        let [wide, high] = self.map();
        let below = if self.name.is_empty() { 0.0 } else { 30.0 };
        [wide, high + below]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // What is right in the game is right here too.
        pen.flip = false;
        let look = pen.look;
        let map = self.map();
        let [wide, high] = map;
        let (frame, half) = self.frame(look.shape);
        let middle = Vec2::new(wide, high) / 2.0;
        let scale = high / 2.0 / self.around.far;
        let place = |at: Vec2| {
            let to = Vec3::new(at.x, 0.0, at.y) - self.around.middle.with_y(0.0);
            middle + self.around.turned(to) * scale
        };
        let back = look
            .back
            .with_alpha(if self.is_large { 0.96 } else { look.back.a });
        pen.fade(
            frame.clone(),
            [mix(back, look.power[1], 0.14), back],
            0.0,
            high,
        );
        pen.canvas.push_layer(SceneLayer::clip_path(frame.clone()));
        self.paint_plan(pen, place);
        self.paint_route(pen, place, moved.time);
        pen.canvas.pop_layer();
        pen.glow(&frame, look.power[1], 0.5);
        pen.line(frame, mix(look.edge, look.ink, 0.35), 2.0);

        let is_round = look.shape == HudShape::Round && !self.is_large;
        let inside = |at: Vec2, gap: f32| {
            let to = at - middle;
            let near = if is_round {
                to.clamp_length_max(half.x - gap)
            } else {
                to.clamp(gap - half, half - gap)
            };
            (middle + near, near == to)
        };
        for dot in &self.around.dots {
            let front = match dot.kind {
                DotKind::Player(_, front) => self.around.turned(front),
                _ => Vec2::ZERO,
            };
            let to = place(Vec2::new(dot.at.x, dot.at.z));
            let gap = if matches!(dot.kind, DotKind::Foe) {
                6.0
            } else {
                13.0
            };
            let (at, is_near) = inside(to, gap);
            // Who is far away isn't on it.
            if is_near || matches!(dot.kind, DotKind::Sign(..)) {
                paint_dot(pen, *dot, at, front, is_near);
            }
        }
        let north = middle + self.around.turned(Vec3::Z) * 2.0 * wide;
        let (at, _) = inside(north, 1.0);
        let north = Words {
            at: At::Middle,
            ..large("N", 17.0, look.gold)
        };
        pen.fill(
            Path::ellipse(at.to_array(), [10.0; 2]),
            look.back.with_alpha(0.9),
        );
        pen.write(north, at.x, at.y);
        if !self.name.is_empty() {
            let name = Words {
                at: At::Middle,
                ..large(&self.name, 20.0, look.ink)
            };
            pen.write(name, middle.x, high + 19.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.name]
    }

    fn told(&self) -> String {
        self.name.clone()
    }
}

/// A strip along the top that says which way the camera looks, with signs for places. North
/// is ahead along Z.
///
/// ```no_run
/// use rndr_motion_ui::{Compass, HudSpot, Player, Sign};
/// # use rndr_motion::glam::Vec3;
/// # let player: Player = todo!();
/// player.hud(|game, hud| {
///     hud.put(HudSpot::Top, Compass::of(game).sign(Sign::Flag, Vec3::Z * 30.0));
/// });
/// ```
#[derive(Clone, Debug)]
pub struct Compass {
    yaw: f32,
    from: Vec3,
    signs: Vec<(Sign, Option<Color>, Vec3)>,
}

/// How far to a side it goes, in turns.
const SIDE: f32 = 0.2;
const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

impl Compass {
    /// Which way the camera of `game` looks.
    pub fn of(game: &Play) -> Self {
        let camera = game.camera();
        Self {
            yaw: camera.yaw,
            from: camera.target,
            signs: Vec::new(),
        }
    }

    /// Something to go to. When it is behind, it waits at the end of the strip.
    pub fn sign(mut self, sign: impl Into<Sign>, at: Vec3) -> Self {
        self.signs.push((sign.into(), None, at));
        self
    }

    /// The same, in a colour.
    pub fn colored(mut self, sign: impl Into<Sign>, at: Vec3, color: Color) -> Self {
        self.signs.push((sign.into(), Some(color), at));
        self
    }

    /// How far to the right something is, in turns from -0.5 to 0.5.
    fn beside(&self, way: Vec3) -> f32 {
        let to = turned(self.yaw, way);
        to.x.atan2(-to.y) / std::f32::consts::TAU
    }
}

impl Part for Compass {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [600.0, 54.0]
    }

    fn paint(&self, pen: &mut Pen, _: &Moved) {
        let look = pen.look;
        let middle = pen.size[0] / 2.0;
        let place = |turn: f32| middle + turn / SIDE * (middle - 20.0);
        // It fades away at its ends.
        let shown = |turn: f32| 1.0 - (turn / SIDE).abs().min(1.0).powi(3);
        for step in 0..48 {
            let around = step as f32 / 48.0;
            let (sin, cos) = (around * std::f32::consts::TAU).sin_cos();
            // East is to the right of north.
            let turn = self.beside(Vec3::new(-sin, 0.0, cos));
            if turn.abs() >= SIDE {
                continue;
            }
            let (x, a) = (place(turn), shown(turn));
            if step % 6 == 0 {
                let is_main = step % 12 == 0;
                let color = if step == 0 { look.gold } else { look.ink };
                let words = Words {
                    at: At::Middle,
                    ..large(
                        NAMES[step / 6],
                        if is_main { 26.0 } else { 18.0 },
                        clear(color, a),
                    )
                };
                pen.write(words, x, 14.0);
            } else {
                let long = if step % 2 == 0 { 10.0 } else { 6.0 };
                let line = [[x, 14.0 - long / 2.0], [x, 14.0 + long / 2.0]];
                pen.stroke(&line, clear(look.ink, 0.6 * a), 2.0);
            }
        }
        let arrow = [[middle - 6.0, 28.0], [middle + 6.0, 28.0], [middle, 35.0]];
        let arrow = arrow.map(|[x, y]| [x, 63.0 - y]);
        pen.fill(Path::polygon(&arrow), look.gold);
        for (sign, color, at) in &self.signs {
            let to = *at - self.from;
            let turn = self.beside(to).clamp(-SIDE * 0.96, SIDE * 0.96);
            let (x, a) = (place(turn), shown(turn).max(0.45));
            let color = clear(color.unwrap_or(look.gold), a);
            pen.sign(*sign, x, 46.0, 19.0, color);
            let far = format!("{:.0} m", to.with_y(0.0).length());
            // Of those that are ahead.
            if turn.abs() < SIDE * 0.5 {
                pen.write(small(&far, 14.0, clear(look.ink, a)), x + 14.0, 46.0);
            }
        }
    }
}
