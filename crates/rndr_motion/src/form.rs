//! Shapes that people make: a flat outline, pulled thick or spun round.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::design::{Baked, Design, DesignError, Kept as Designed};
use crate::scene::Face;

mod hulls;
pub(crate) mod mesh;
pub(crate) mod smooth;
#[cfg(test)]
mod tests;

pub(crate) use hulls::Hull;
#[cfg(feature = "viewport")]
pub(crate) use mesh::VERTEX_FLOATS;
use mesh::{Detail, Mesh};

/// Corners in all of a sketch, holes in it, and how far from the middle it can go.
const MOST_CORNERS: usize = 400;
const MOST_HOLES: usize = 32;
const FARTHEST: f32 = 100.0;
/// Two corners are at least this far apart, and it is this thick and wide at least.
const LEAST: f32 = 1e-3;
const LEAST_SIZE: f32 = 0.01;

/// A corner of an outline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    /// To the right and up, in scene units.
    pub at: [f32; 2],
    /// How round it is, from 0 to 1. At 1 the bend starts halfway to the next corner,
    /// so a square of such corners is a circle.
    #[serde(default, skip_serializing_if = "is_sharp")]
    pub round: f32,
}

fn is_sharp(round: &f32) -> bool {
    *round == 0.0
}

impl Corner {
    /// A sharp one.
    pub fn sharp(at: [f32; 2]) -> Self {
        Self { at, round: 0.0 }
    }

    /// As round as it gets.
    pub fn round(at: [f32; 2]) -> Self {
        Self { at, round: 1.0 }
    }
}

/// What becomes of an outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Make {
    /// It is pulled thick, and stands up as it was drawn.
    #[default]
    Standing,
    /// It is pulled thick, and lies on the floor with its top away from the viewer.
    Lying,
    /// What is to the right of the middle is spun about that.
    Spun,
}

/// What a shape is made of. [`Form::new`] makes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    /// The corners around it, either way round.
    pub outline: Vec<Corner>,
    /// The corners around each hole in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<Corner>>,
    /// What becomes of it.
    #[serde(default)]
    pub make: Make,
    /// How thick it is, unless it is spun.
    pub thick: f32,
    /// How round the edges of a thick one are, from 0 to 1. At 1 they meet in the
    /// middle, if the outline has room for that.
    #[serde(default, skip_serializing_if = "is_sharp")]
    pub soft: f32,
}

/// Why nothing can be made of a [`Sketch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchError {
    /// It has fewer than three corners.
    Few,
    /// It has too many corners or holes.
    Many,
    /// A line crosses another, or goes back over itself.
    Crossing,
    /// A hole isn't inside the outline.
    Outside,
    /// There is next to nothing of it, or nothing right of the middle to spin.
    Small,
    /// A number is out of range.
    Number,
}

impl std::fmt::Display for SketchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Few => "It needs at least three corners",
            Self::Many => "It has too many corners or holes",
            Self::Crossing => "Its lines can't cross",
            Self::Outside => "A hole has to be inside",
            Self::Small => "There is too little of it",
            Self::Number => "It is too large",
        })
    }
}

impl std::error::Error for SketchError {}

impl Sketch {
    fn loops(&self) -> impl Iterator<Item = &Vec<Corner>> {
        std::iter::once(&self.outline).chain(&self.holes)
    }

    /// The lines around it and around each hole, bends and all, as they are drawn.
    pub fn lines(&self) -> Vec<Vec<[f32; 2]>> {
        let lines = mesh::oriented(self);
        let lines = lines.iter().map(|around| around.line(Detail::FINE, 0.0));
        lines
            .map(|line| line.into_iter().map(|at| at.to_array()).collect())
            .collect()
    }

    pub(crate) fn check(&self) -> Result<(), SketchError> {
        if self.loops().any(|corners| corners.len() < 3) {
            return Err(SketchError::Few);
        }
        if self.loops().map(Vec::len).sum::<usize>() > MOST_CORNERS || self.holes.len() > MOST_HOLES
        {
            return Err(SketchError::Many);
        }
        let share = |v: f32| (0.0..=1.0).contains(&v);
        let ok = |c: &Corner| c.at.iter().all(|v| v.abs() <= FARTHEST) && share(c.round);
        let thick = (LEAST_SIZE..=FARTHEST).contains(&self.thick);
        if !thick || !share(self.soft) || !self.loops().flatten().all(ok) {
            return Err(SketchError::Number);
        }
        for corners in self.loops() {
            let next = corners.iter().cycle().skip(1);
            let mut sides = corners.iter().zip(next);
            if sides.any(|(a, b)| Vec2::from(a.at).distance(b.at.into()) < LEAST) {
                return Err(SketchError::Crossing);
            }
        }
        let lines: Vec<Vec<Vec2>> = mesh::oriented(self)
            .iter()
            .map(|around| around.line(Detail::FINE, 0.0))
            .collect();
        if mesh::crosses(&lines) {
            return Err(SketchError::Crossing);
        }
        if !mesh::nests(&lines) {
            return Err(SketchError::Outside);
        }
        Ok(())
    }
}

/// A shape made of a [`Sketch`] or a [`Design`]. As a [`Shape`](crate::Shape) it is squeezed into a box
/// one unit on each side, and [`Self::size`] is how large it was drawn.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub struct Form {
    /// Of one that isn't made of a sketch it is empty.
    sketch: Sketch,
    size: Vec3,
    /// The middle of its box, from where the sketch has 0.
    middle: Vec3,
    mesh: Mesh,
    hulls: Vec<Hull>,
    edges: OnceLock<Vec<mesh::Edge>>,
    /// Holes were cut into it, so it isn't what the sketch says. Such a one is only for
    /// a scene, and no other is the same. 0 for all others.
    cut: u64,
    design: Option<Designed>,
}

/// A [`Form`] in a file: a sketch, or a design with what it came to.
#[derive(Serialize, Deserialize)]
struct Written {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    design: Option<Design>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baked: Option<Baked>,
    #[serde(flatten)]
    sketch: Option<Sketch>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The rest follows from it, and is long.
        let mut form = f.debug_tuple("Form");
        match self.design() {
            Some(design) => form.field(design),
            None => form.field(&self.sketch),
        };
        form.finish()
    }
}

impl PartialEq for Form {
    fn eq(&self, other: &Self) -> bool {
        self.cut == other.cut
            && self.sketch == other.sketch
            && match (&self.design, &other.design) {
                // What they came to goes by the steps.
                (Some(own), Some(other)) => Arc::ptr_eq(own, other) || own.0 == other.0,
                (None, None) => true,
                _ => false,
            }
    }
}

impl TryFrom<Sketch> for Form {
    type Error = SketchError;

    fn try_from(sketch: Sketch) -> Result<Self, SketchError> {
        Self::new(sketch)
    }
}

impl TryFrom<Written> for Form {
    type Error = DesignError;

    fn try_from(written: Written) -> Result<Self, DesignError> {
        match (written.design, written.baked, written.sketch) {
            (Some(design), Some(baked), _) => {
                design.check()?;
                Self::baked(design, baked)
            }
            (None, None, Some(sketch)) => Ok(Self::new(sketch)?),
            _ => Err(DesignError::Baked),
        }
    }
}

impl From<Form> for Written {
    fn from(form: Form) -> Self {
        let (design, baked) = form.design.map(Arc::unwrap_or_clone).unzip();
        Self {
            sketch: design.is_none().then_some(form.sketch),
            design,
            baked,
        }
    }
}

/// How alike the normals of two triangles are that bend into each other.
pub(crate) const BENDS: f64 = 0.95;
/// The shortest line of an outline, as a share of the longest side.
const CRUMB: f32 = 0.05;

impl Form {
    /// Make a shape of `sketch`.
    pub fn new(sketch: Sketch) -> Result<Self, SketchError> {
        sketch.check()?;
        let (mesh, [low, high]) = Mesh::new(&sketch, Detail::FINE).ok_or(SketchError::Small)?;
        let size = high - low;
        if size.min_element() < LEAST_SIZE {
            return Err(SketchError::Small);
        }
        Ok(Self {
            hulls: hulls::of(&sketch, [low, high]),
            size,
            middle: (low + high) * 0.5,
            mesh,
            sketch,
            edges: OnceLock::new(),
            cut: 0,
            design: None,
        })
    }

    /// The shape that `design` came to.
    pub(crate) fn baked(design: Design, baked: Baked) -> Result<Self, DesignError> {
        let places = &baked.surface.places;
        let low = places.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let high = places.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
        let (size, middle) = (high - low, (low + high) * 0.5);
        if !baked.is_ok() || size.min_element() < LEAST_SIZE {
            return Err(DesignError::Empty);
        }
        let exact: Vec<glam::DVec3> = places.iter().map(|at| at.as_dvec3()).collect();
        let corners = &baked.surface.corners;
        let normals = smooth::normals(&exact, corners, BENDS);
        let all = corners.iter().zip(normals).flat_map(|(corners, normals)| {
            [0, 1, 2].map(|at| {
                let place = (places[corners[at] as usize] - middle) / size;
                let normal = normals[at].as_vec3() * size;
                [place, normal.normalize_or_zero()]
            })
        });
        Ok(Self {
            sketch: nothing(),
            size,
            middle,
            mesh: Mesh::cut(all.collect()),
            hulls: baked.hulls(middle, size),
            edges: OnceLock::new(),
            cut: 0,
            design: Some(Arc::new((design, baked))),
        })
    }

    /// The steps it was made in, when it was.
    pub fn design(&self) -> Option<&Design> {
        self.design.as_ref().map(|own| &own.0)
    }

    /// Its places and triangles, when it was made of a design. They are closed.
    #[cfg(feature = "print")]
    pub(crate) fn surface(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        let surface = &self.design.as_ref()?.1.surface;
        Some((&surface.places, &surface.corners))
    }

    /// What is left of something once holes were cut into it: the corners of its
    /// triangles in its own space, each with its normal.
    #[cfg(feature = "print")]
    pub(crate) fn cut(corners: Vec<[Vec3; 2]>) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNT: AtomicU64 = AtomicU64::new(1);
        Self {
            sketch: nothing(),
            size: Vec3::ONE,
            middle: Vec3::ZERO,
            mesh: Mesh::cut(corners),
            hulls: Vec::new(),
            edges: OnceLock::new(),
            cut: COUNT.fetch_add(1, Ordering::Relaxed),
            design: None,
        }
    }

    /// The sketch it was made of, when it was. See [`Self::design`] for the others.
    pub fn sketch(&self) -> Option<&Sketch> {
        (!self.sketch.outline.is_empty()).then_some(&self.sketch)
    }

    /// How large it was drawn, which is the scale an object needs to be that large.
    pub fn size(&self) -> Vec3 {
        self.size
    }

    /// How many times as large as it was drawn it is with this [`Scale`], when that is the
    /// same on all three sides.
    ///
    /// [`Scale`]: crate::Property::Scale
    pub(crate) fn times(&self, scale: Vec3) -> Option<f32> {
        let times = scale / self.size;
        let once = times.x;
        if !(1e-3..=1e3).contains(&once) || (times - once).abs().max_element() > once * 1e-4 {
            return None;
        }
        Some(if (once - 1.0).abs() < 1e-4 { 1.0 } else { once })
    }

    /// The middle of its box, from where the sketch has 0.
    pub fn middle(&self) -> Vec3 {
        self.middle
    }

    /// How soft the edges are, which can be less than was asked for. They stay sharper
    /// where lines are close to each other.
    pub fn soft(&self) -> f32 {
        self.mesh.soft
    }

    /// The faces that it has. A thick one has two and [`Face::Right`], which goes all
    /// the way round it. A spun one only has [`Face::Front`], and a design has none that
    /// can be drawn on.
    pub fn faces(&self) -> &[Face] {
        if self.design.is_some() {
            return &[];
        }
        match self.sketch.make {
            Make::Standing => &[Face::Front, Face::Back, Face::Right],
            Make::Lying => &[Face::Top, Face::Bottom, Face::Right],
            Make::Spun => &[Face::Front],
        }
    }

    pub(crate) fn wraps(&self, face: Face) -> bool {
        match self.sketch.make {
            Make::Spun => face == Face::Front,
            // With holes, what is next to the edge is on something else.
            _ => face == Face::Right && self.sketch.holes.is_empty(),
        }
    }

    /// How much wider than high `face` is.
    pub(crate) fn ratio(&self, face: Face) -> f32 {
        let part = self.mesh.parts.iter().find(|part| part.face == face);
        part.map_or(1.0, |part| part.ratio)
    }

    /// The face that a ray meets first from outside, in its own space.
    pub(crate) fn hit(&self, start: Vec3, step: Vec3) -> Option<(Face, [f32; 2], f32)> {
        self.mesh.hit(start, step)
    }

    /// The corners of pieces that are enough for something that tumbles. It wouldn't come
    /// to rest on many small ones, so one with many is as if a sheet was around it.
    pub(crate) fn blocks(&self) -> Vec<Vec<Vec3>> {
        const MOST: usize = 8;
        // Those that go all the way from face to face.
        let axis = if self.sketch.make == Make::Lying {
            1
        } else {
            2
        };
        let is_whole = |hull: &&Hull| hull.points.iter().any(|at| at[axis] > 0.499);
        let whole: Vec<&Hull> = self.hulls.iter().filter(is_whole).collect();
        if self.sketch.make != Make::Spun && (1..=MOST).contains(&whole.len()) {
            whole.iter().map(|hull| hull.points.clone()).collect()
        } else {
            vec![self
                .hulls
                .iter()
                .flat_map(|hull| hull.points.clone())
                .collect()]
        }
    }

    /// What it is made of for things that bump into it, none of which has a dent.
    pub(crate) fn hulls(&self) -> &[Hull] {
        &self.hulls
    }

    /// Export this shape as a self-contained binary glTF 2.0 (`.glb`) asset with
    /// positions, normals, UVs, and a physically based metallic-roughness material.
    pub fn to_glb(&self, name: &str, color: rndr_core::Color, look: crate::Look) -> Vec<u8> {
        crate::design::export_glb::to_glb(self, name, color, look)
    }

    pub(crate) fn mesh(&self) -> &Mesh {
        &self.mesh
    }

    /// The lines where what can be seen from `eye` ends, in its own space.
    pub fn outline(&self, eye: Vec3) -> Vec<[Vec3; 2]> {
        let edges = self.edges.get_or_init(|| self.mesh.edges());
        let shown = edges.iter().filter(|edge| edge.shows(eye));
        let shown = shown.map(|edge| edge.ends).collect();
        if self.design.is_some() {
            self.without_crumbs(shown)
        } else {
            shown
        }
    }

    /// Without lines that end after a moment. Seen from the side, a few of the many small
    /// triangles of a bend face the other way than those around them.
    fn without_crumbs(&self, lines: Vec<[Vec3; 2]>) -> Vec<[Vec3; 2]> {
        let mut own: Vec<u32> = (0..lines.len() as u32).collect();
        let mut at_place: HashMap<[u32; 3], u32> = HashMap::new();
        for (at, ends) in lines.iter().enumerate() {
            for end in ends {
                let first = *at_place
                    .entry(end.to_array().map(f32::to_bits))
                    .or_insert(at as u32);
                let (a, b) = (
                    smooth::top(&mut own, at as u32),
                    smooth::top(&mut own, first),
                );
                own[a as usize] = b;
            }
        }
        let mut long = vec![0.0; lines.len()];
        for (at, [a, b]) in lines.iter().enumerate() {
            long[smooth::top(&mut own, at as u32) as usize] += ((*b - *a) * self.size).length();
        }
        let least = self.size.max_element() * CRUMB;
        let whole = |at: usize| long[smooth::top(&mut own, at as u32) as usize] >= least;
        let keep: Vec<bool> = (0..lines.len()).map(whole).collect();
        let kept = lines.into_iter().zip(keep);
        kept.filter_map(|(line, keep)| keep.then_some(line))
            .collect()
    }

    /// Triangles of it with less detail, in its own space, for a small picture.
    pub fn rough(&self) -> Vec<[Vec3; 3]> {
        if self.cut != 0 || self.design.is_some() {
            return self.mesh.triangles().collect();
        }
        let mesh = Mesh::new(&self.sketch, Detail::ROUGH);
        mesh.map_or_else(Vec::new, |(mesh, _)| mesh.triangles().collect())
    }
}

/// For what isn't made of a sketch. It has one face, as something spun does.
fn nothing() -> Sketch {
    Sketch {
        outline: Vec::new(),
        holes: Vec::new(),
        make: Make::Spun,
        thick: 1.0,
        soft: 0.0,
    }
}

/// Use one `Arc` for all that are the same, as the viewport keeps each once.
pub(crate) fn share<'a>(forms: impl Iterator<Item = &'a mut Arc<Form>>) {
    let mut known: Vec<Arc<Form>> = Vec::new();
    for form in forms {
        match known.iter().find(|k| k == &form) {
            Some(same) => *form = Arc::clone(same),
            None => known.push(Arc::clone(form)),
        }
    }
}

/// For serde: what it was made of is written.
pub(crate) mod shared {
    use serde::{Deserializer, Serializer};

    use super::*;

    pub fn serialize<S: Serializer>(form: &Arc<Form>, to: S) -> Result<S::Ok, S::Error> {
        form.as_ref().serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<Form>, D::Error> {
        Form::deserialize(from).map(Arc::new)
    }
}
