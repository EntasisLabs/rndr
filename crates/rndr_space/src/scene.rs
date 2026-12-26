//! What is in the space: points a person can choose, the strands they sit
//! on, and what surrounds them.
//!
//! A [`Scene`] is checked once, when it is made, so everything downstream
//! can rely on its ids being unique and its numbers finite.

use crate::curve::{add, finite, length, mix3, scale, spline, sub, V3};
use rndr_core::Color;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Most fibers one [`Strand`] is drawn with.
pub const MAX_FIBERS: u32 = 1024;

/// The host's name for a point or a strand. Cheap to clone, and usable as a
/// `&str`. Points and strands have separate names.
///
/// Everything a view remembers, it remembers by id: reordering a scene
/// changes nothing, and a point that leaves is forgotten rather than
/// replaced by whatever took its place.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(Arc<str>);

impl std::ops::Deref for Id {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for Id {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Id {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl From<String> for Id {
    fn from(id: String) -> Self {
        Self(id.into())
    }
}

impl From<&Id> for Id {
    fn from(id: &Id) -> Self {
        id.clone()
    }
}

impl PartialEq<str> for Id {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for Id {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Course {
    Knots(Vec<V3>),
    Link { from: Id, to: Id, bow: V3 },
}

/// A curve through the space, drawn as a bundle of fine fibers. The fibers
/// gather to one line at each point on the strand and fray apart between.
///
/// Positions along it are in knots: `0.0` is the first, `1.5` is halfway
/// from the second to the third.
#[derive(Clone, Debug, PartialEq)]
pub struct Strand {
    pub(crate) id: Id,
    course: Course,
    pub(crate) color: Color,
    pub(crate) fibers: u32,
    pub(crate) spread: f32,
    pub(crate) brightness: f32,
    pub(crate) core: f32,
    pub(crate) through: f32,
    pub(crate) taper: [f32; 2],
    pub(crate) drift: f32,
    pub(crate) glints: Vec<f32>,
}

impl Strand {
    fn with_course(id: Id, course: Course) -> Self {
        Self {
            id,
            course,
            color: Color::rgb(0.32, 0.34, 1.0), // design-lint: Light a strand gives off.
            fibers: 72,
            spread: 0.039,
            brightness: 1.0,
            core: 0.0,
            through: 0.0015,
            taper: [0.65, 0.65],
            drift: 1.0,
            glints: Vec::new(),
        }
    }

    /// A smooth curve through `knots`, at least two of them.
    pub fn new(id: impl Into<Id>, knots: impl IntoIterator<Item = [f32; 3]>) -> Self {
        Self::with_course(id.into(), Course::Knots(knots.into_iter().collect()))
    }

    /// A curve between two free points ([`Point::at`]), following them when
    /// a new scene moves them.
    pub fn link(id: impl Into<Id>, from: impl Into<Id>, to: impl Into<Id>) -> Self {
        let course = Course::Link {
            from: from.into(),
            to: to.into(),
            bow: [0.0; 3],
        };
        Self {
            taper: [0.0, 0.0],
            ..Self::with_course(id.into(), course)
        }
    }

    /// How far a [link](Self::link)'s middle bends off the straight line, in
    /// world units. Does nothing to a curve through knots.
    pub fn bow(mut self, by: [f32; 3]) -> Self {
        if let Course::Link { bow, .. } = &mut self.course {
            *bow = by;
        }
        self
    }

    /// The light its fibers add. Channels may exceed 1 to glow hotter.
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// How many fibers, 1 to [`MAX_FIBERS`]. The strand stays about as
    /// bright; more fibers are finer.
    pub fn fibers(mut self, fibers: u32) -> Self {
        self.fibers = fibers.clamp(1, MAX_FIBERS);
        self
    }

    /// How far fibers stray from the curve, in world units.
    pub fn spread(mut self, spread: f32) -> Self {
        self.spread = spread;
        self
    }

    /// Overall brightness; 1 is a strand of interest, 0.3 is background.
    pub fn brightness(mut self, brightness: f32) -> Self {
        self.brightness = brightness;
        self
    }

    /// Brightness of a single clean line along the curve itself, which stays
    /// visible through a [`Shell`]. 0, the default, draws none.
    pub fn core(mut self, core: f32) -> Self {
        self.core = core;
        self
    }

    /// How much of the bundle shows from outside a [`Shell`], 0 to 1.
    pub fn through(mut self, through: f32) -> Self {
        self.through = through.clamp(0.0, 1.0);
        self
    }

    /// Lengths, in knots, over which the two ends fade in and out.
    pub fn taper(mut self, start: f32, end: f32) -> Self {
        self.taper = [start.max(0.0), end.max(0.0)];
        self
    }

    /// How much it sways; 1 is gentle, 0 is still. It never sways at a point.
    pub fn drift(mut self, drift: f32) -> Self {
        self.drift = drift;
        self
    }

    /// Small decorative lights along it. They have no id and can't be chosen;
    /// use a [`Point`] for something that can.
    pub fn glints(mut self, at: impl IntoIterator<Item = f32>) -> Self {
        self.glints = at.into_iter().collect();
        self
    }

    /// Its id.
    pub fn id(&self) -> &Id {
        &self.id
    }

    fn finite(&self) -> bool {
        let numbers = [
            self.color.r,
            self.color.g,
            self.color.b,
            self.spread,
            self.brightness,
            self.core,
            self.through,
            self.drift,
        ];
        finite(&numbers) && finite(&self.taper) && finite(&self.glints)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Free(V3),
    On { strand: Id, t: f32 },
}

/// Something in the space that can be seen, pointed at and chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub(crate) id: Id,
    place: Place,
    pub(crate) name: Option<String>,
    pub(crate) radius: f32,
    pub(crate) color: Option<Color>,
    pub(crate) beacon: bool,
}

impl Point {
    fn with_place(id: Id, place: Place) -> Self {
        Self {
            id,
            place,
            name: None,
            radius: 9.0, // design-lint: A point drawn in the scene.
            color: None,
            beacon: false,
        }
    }

    /// On `strand`, `t` knots along it. It is drawn exactly on the curve, and
    /// the strand's fibers gather through it.
    pub fn on(id: impl Into<Id>, strand: impl Into<Id>, t: f32) -> Self {
        let place = Place::On {
            strand: strand.into(),
            t,
        };
        Self::with_place(id.into(), place)
    }

    /// Free in the world.
    pub fn at(id: impl Into<Id>, position: [f32; 3]) -> Self {
        Self::with_place(id.into(), Place::Free(position))
    }

    /// What a screen reader says, which also puts it on the keyboard. An
    /// unnamed point can still be pointed at.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Radius on screen, in points in a slot about 940 high.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Its color. Without one it takes its strand's.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Visible from outside a [`Shell`], to steer by on the way in.
    pub fn beacon(mut self) -> Self {
        self.beacon = true;
        self
    }

    /// Its id.
    pub fn id(&self) -> &Id {
        &self.id
    }

    /// Its spoken name.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

/// A sphere of flowing light around the origin that the camera can pass
/// through. It fades as the camera nears it, and hides points that aren't
/// [beacons](Point::beacon) from outside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    /// World radius.
    pub radius: f32,
    /// How many fine rings it is woven from.
    pub rings: u32,
    /// Overall brightness.
    pub brightness: f32,
    /// The two colors it flows between.
    pub colors: [Color; 2],
    /// The color of its lit upper-left edge.
    pub warm: Color,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            radius: 1.0, // design-lint: World units.
            rings: 432,
            brightness: 1.0,
            colors: [Color::rgb(0.165, 0.36, 1.0), Color::rgb(0.568, 0.345, 1.01)], // design-lint: Light the shell gives off.
            warm: Color::rgb(1.75, 0.85, 0.67), // design-lint: Light, brighter than white.
        }
    }
}

/// The dark behind everything, and how light spreads into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    /// Color in the middle of the slot.
    pub center: Color,
    /// Color toward its edges.
    pub edge: Color,
    /// How far light spreads; 0 is none, 1 is a soft glow.
    pub bloom: f32,
    /// Brightness of all light before it is fitted to the screen.
    pub exposure: f32,
}

impl Default for Backdrop {
    fn default() -> Self {
        Self {
            center: Color::rgb(7.0 / 255.0, 10.0 / 255.0, 35.0 / 255.0), // design-lint: The dark behind the light.
            edge: Color::rgb(3.0 / 255.0, 4.0 / 255.0, 21.0 / 255.0), // design-lint: The dark behind the light.
            bloom: 1.0,
            exposure: 1.0,
        }
    }
}

/// Why a [`Scene`] was refused.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SceneError {
    /// Two points share this id.
    DuplicatePoint(Id),
    /// Two strands share this id.
    DuplicateStrand(Id),
    /// A point is on a strand that isn't in the scene.
    UnknownStrand {
        /// The point.
        point: Id,
        /// The strand it asked for.
        strand: Id,
    },
    /// A link ends at something other than a free point in the scene.
    UnknownEnd {
        /// The link.
        strand: Id,
        /// The end it asked for.
        point: Id,
    },
    /// A strand has fewer than two knots.
    TooFewKnots(Id),
    /// A point or glint is past either end of this strand.
    PastEnd(Id),
    /// This point or strand has a number that is infinite or not a number.
    NotFinite(Id),
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicatePoint(id) => write!(f, "two points are called {id:?}"),
            Self::DuplicateStrand(id) => write!(f, "two strands are called {id:?}"),
            Self::UnknownStrand { point, strand } => {
                write!(f, "point {point:?} is on {strand:?}, which isn't a strand")
            }
            Self::UnknownEnd { strand, point } => {
                write!(f, "link {strand:?} ends at {point:?}, not a free point")
            }
            Self::TooFewKnots(id) => write!(f, "strand {id:?} needs at least two knots"),
            Self::PastEnd(id) => write!(f, "something is placed past the end of strand {id:?}"),
            Self::NotFinite(id) => write!(f, "{id:?} has a number that isn't finite"),
        }
    }
}

impl std::error::Error for SceneError {}

/// A strand's knots, and where along it fibers gather and never sway.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Laid {
    pub knots: Vec<V3>,
    pub held: Vec<f32>,
    /// From the id, so a strand looks the same wherever it is in the list.
    pub seed: u32,
}

/// A point's position, and the strands that pass through it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Placed {
    pub at: V3,
    pub strands: Vec<usize>,
}

/// Points and strands, checked and ready to show. Empty by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub(crate) strands: Vec<Strand>,
    pub(crate) laid: Vec<Laid>,
    pub(crate) points: Vec<Point>,
    pub(crate) placed: Vec<Placed>,
    pub(crate) shell: Option<Shell>,
    pub(crate) backdrop: Backdrop,
}

impl Scene {
    /// Everything in the scene, in any order. Later in a list only matters
    /// to the keyboard's Home and End, which follow the order of `points`.
    pub fn new(
        strands: impl IntoIterator<Item = Strand>,
        points: impl IntoIterator<Item = Point>,
    ) -> Result<Self, SceneError> {
        let strands: Vec<Strand> = strands.into_iter().collect();
        let points: Vec<Point> = points.into_iter().collect();

        let mut free: HashMap<&str, V3> = HashMap::new();
        let mut seen = HashSet::new();
        for point in &points {
            if !seen.insert(&point.id) {
                return Err(SceneError::DuplicatePoint(point.id.clone()));
            }
            let color = point.color.unwrap_or(Color::WHITE);
            let place = match &point.place {
                Place::Free(at) => {
                    free.insert(&point.id, *at);
                    finite(at)
                }
                Place::On { t, .. } => t.is_finite(),
            };
            if !place || !finite(&[point.radius, color.r, color.g, color.b]) {
                return Err(SceneError::NotFinite(point.id.clone()));
            }
        }

        let mut index: HashMap<&str, usize> = HashMap::new();
        let mut laid = Vec::with_capacity(strands.len());
        for (n, strand) in strands.iter().enumerate() {
            if index.insert(&strand.id, n).is_some() {
                return Err(SceneError::DuplicateStrand(strand.id.clone()));
            }
            let (knots, held) = match &strand.course {
                Course::Knots(knots) => (knots.clone(), Vec::new()),
                Course::Link { from, to, bow } => {
                    let end = |id: &Id| {
                        free.get(&**id).copied().ok_or(SceneError::UnknownEnd {
                            strand: strand.id.clone(),
                            point: id.clone(),
                        })
                    };
                    let (a, b) = (end(from)?, end(to)?);
                    let knots: Vec<V3> = (0..5)
                        .map(|k| {
                            let u = k as f32 / 4.0;
                            add(mix3(a, b, u), scale(*bow, 4.0 * u * (1.0 - u)))
                        })
                        .collect();
                    let last = (knots.len() - 1) as f32;
                    (knots, vec![0.0, last])
                }
            };
            if knots.len() < 2 {
                return Err(SceneError::TooFewKnots(strand.id.clone()));
            }
            if !strand.finite() || !finite(knots.as_flattened()) {
                return Err(SceneError::NotFinite(strand.id.clone()));
            }
            let last = (knots.len() - 1) as f32;
            if strand.glints.iter().any(|t| !(0.0..=last).contains(t)) {
                return Err(SceneError::PastEnd(strand.id.clone()));
            }
            let seed = strand.id.bytes().fold(0x811c_9dc5u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            });
            laid.push(Laid { knots, held, seed });
        }

        let mut placed = Vec::with_capacity(points.len());
        for point in &points {
            placed.push(match &point.place {
                Place::Free(at) => Placed {
                    at: *at,
                    strands: strands
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| {
                            matches!(&s.course, Course::Link { from, to, .. }
                                if *from == point.id || *to == point.id)
                        })
                        .map(|(n, _)| n)
                        .collect(),
                },
                Place::On { strand, t } => {
                    let n = *index
                        .get(&**strand)
                        .ok_or_else(|| SceneError::UnknownStrand {
                            point: point.id.clone(),
                            strand: strand.clone(),
                        })?;
                    let last = (laid[n].knots.len() - 1) as f32;
                    if !(0.0..=last).contains(t) {
                        return Err(SceneError::PastEnd(strand.clone()));
                    }
                    laid[n].held.push(*t);
                    Placed {
                        at: spline(&laid[n].knots, *t),
                        strands: vec![n],
                    }
                }
            });
        }
        // The order points were listed in must not reach the shader's sums.
        for strand in &mut laid {
            strand.held.sort_by(f32::total_cmp);
            strand.held.dedup();
        }
        Ok(Self {
            strands,
            laid,
            points,
            placed,
            shell: None,
            backdrop: Backdrop::default(),
        })
    }

    /// Surrounded by `shell`.
    pub fn with_shell(mut self, shell: Shell) -> Self {
        self.shell = Some(shell);
        self
    }

    /// In front of `backdrop`.
    pub fn with_backdrop(mut self, backdrop: Backdrop) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// Its points, in the order given.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// Its strands, in the order given.
    pub fn strands(&self) -> &[Strand] {
        &self.strands
    }

    /// The point called `id`.
    pub fn point(&self, id: &str) -> Option<&Point> {
        self.points.iter().find(|p| p.id == *id)
    }

    /// Where the point called `id` is in the world.
    pub fn position(&self, id: &str) -> Option<[f32; 3]> {
        self.points
            .iter()
            .zip(&self.placed)
            .find(|(p, _)| p.id == *id)
            .map(|(_, placed)| placed.at)
    }

    /// Something in it moves by itself, as time goes by.
    pub(crate) fn sways(&self) -> bool {
        self.shell.is_some() || !self.strands.is_empty()
    }

    /// The center and radius of a sphere around every point and the shell.
    /// `None` when there is neither.
    pub fn bounds(&self) -> Option<([f32; 3], f32)> {
        if let Some(shell) = self.shell {
            return Some(([0.0; 3], shell.radius));
        }
        let first = self.placed.first()?.at;
        let (mut lo, mut hi) = (first, first);
        for p in &self.placed {
            for n in 0..3 {
                lo[n] = lo[n].min(p.at[n]);
                hi[n] = hi[n].max(p.at[n]);
            }
        }
        let middle = mix3(lo, hi, 0.5);
        let radius = self
            .placed
            .iter()
            .map(|p| length(sub(p.at, middle)))
            .fold(0.0, f32::max);
        Some((middle, radius))
    }
}
