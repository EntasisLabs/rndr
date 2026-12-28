//! Getting something ready for a 3D printer: holes are cut into what is solid, it is
//! checked, and becomes a file.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{DMat4, DVec3, Mat4, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, MeshGL64, OpType};
use rndr_core::Color;

use crate::document::{Document, Edit, Look, ObjectId, Printer, Shift};
use crate::form::Form;
use crate::scene::{Cube, Scene3d, Shape};

mod file;
#[cfg(test)]
mod tests;

pub use file::Printout;

/// Places are whole numbers of these in a millimetre, so that two sides which are as good
/// as in one place really are.
const FINE: f64 = 32768.0;
/// How far a side of something round is from being round, in millimetres.
const ROUND: f32 = 0.04;
/// Two things this close to each other are printed as one, in millimetres.
const TOUCHES: f64 = 0.02;
/// How far something can be off the bed without that being a mistake.
const LEVEL: f64 = 0.05;
/// What is thinner isn't printed, or breaks.
const THIN: f32 = 0.8;
/// How much of an overhang is no trouble yet, in square millimetres.
const HANGS: f64 = 25.0;
/// How much room is left between things that are put beside each other on the bed.
const GAP: f64 = 5.0;
/// Two triangles whose normals are at least this alike are of one bend.
const BEND: f64 = 0.85;
/// How a hole looks: mostly clear.
const HOLE: Color = Color {
    r: 0.86,
    g: 0.24,
    b: 0.22,
    a: 1.0,
};

/// What is wrong with something to print.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// There is nothing solid.
    Empty,
    /// These can't be printed: a sheet without a thickness, or someone from a file.
    Unprintable,
    /// The holes leave nothing of them.
    Gone,
    /// They are larger than the printer has room for.
    Large,
    /// They don't all fit beside each other.
    Crowded,
    /// They aren't over the bed.
    OffBed,
    /// They hang in the air, or go through the bed.
    Floating,
    /// They are so thin that they aren't printed, or break.
    Thin,
    /// They hang over so much that the printer has to hold them up.
    Steep,
}

/// A trouble, what it is about, and what would put an end to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    /// What is wrong.
    pub trouble: Trouble,
    /// With what, in the order of the document.
    pub about: Vec<ObjectId>,
    /// What puts an end to it, if anything does by itself.
    pub edit: Option<Edit>,
}

/// Something in its place, as far as its solid goes.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    shape: Shape,
    model: Mat4,
}

impl Key {
    fn of(cube: &Cube) -> Self {
        Self {
            shape: cube.shape.clone(),
            model: cube.model(),
        }
    }
}

struct Solid {
    key: Key,
    is_used: bool,
    what: Arc<Manifold>,
}

/// Something with holes in it.
struct Cut {
    key: Key,
    holes: Vec<Key>,
    is_used: bool,
    what: Arc<Manifold>,
    /// What to show of it, in its own space.
    form: Option<Arc<Form>>,
}

/// An object with its holes.
struct Part {
    /// Where it is in the document.
    index: usize,
    id: ObjectId,
    color: Color,
    what: Arc<Manifold>,
    /// Those that cut it.
    holes: Vec<ObjectId>,
    /// What to show in place of it, when there are any.
    form: Option<Arc<Form>>,
}

/// A piece of a part that isn't connected to the rest of that.
struct Piece {
    /// Which of the parts it is of.
    part: usize,
    what: Manifold,
}

/// Pieces that are one thing once they are printed.
struct Lump {
    pieces: Vec<Piece>,
    low: DVec3,
    high: DVec3,
}

/// Cuts the holes into what is to be printed. It remembers what it has cut, so ask one
/// for everything.
#[derive(Default)]
pub struct Workshop {
    solids: Vec<Solid>,
    cuts: Vec<Cut>,
}

impl std::fmt::Debug for Workshop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workshop")
            .field("solids", &self.solids.len())
            .field("cuts", &self.cuts.len())
            .finish()
    }
}

impl Workshop {
    /// Have `scene`, which [`Document::scene`] gave for `frame`, show the holes in what
    /// they are in. With `shows_holes` they are there themselves too, mostly clear.
    pub fn show(
        &mut self,
        scene: &mut Scene3d,
        document: &Document,
        frame: f32,
        shows_holes: bool,
    ) {
        for part in self.parts(document, frame) {
            let Some(cube) = scene.cubes.get_mut(part.index) else {
                continue;
            };
            if let Some(form) = part.form {
                cube.shape = Shape::Made(form);
                // Its faces are others now.
                cube.canvases.clear();
            } else if part.what.is_empty() {
                // Nothing is left, so this is only to be able to find it.
                cube.look.opacity = 0.2;
            }
        }
        for (object, cube) in document.objects().iter().zip(&mut scene.cubes) {
            if object.hole {
                cube.color = HOLE;
                cube.canvases.clear();
                cube.look = Look {
                    opacity: if shows_holes { 0.3 } else { 0.0 },
                    ..Look::default()
                };
                // Or it would flicker with the sides of what it cut.
                cube.scale *= 0.999;
            }
        }
    }

    /// What is wrong with it, the worst first. Nothing is when it can be printed.
    pub fn check(&mut self, document: &Document, frame: f32) -> Vec<Fix> {
        let Some(printer) = document.printer() else {
            return Vec::new();
        };
        let parts = self.parts(document, frame);
        let mut fixes = Vec::new();
        let mut find = |trouble, about: Vec<ObjectId>, edit| {
            if !about.is_empty() {
                fixes.push(Fix {
                    trouble,
                    about,
                    edit,
                });
            }
        };
        let solid = |id: &ObjectId| parts.iter().any(|part| part.id == *id);
        let objects = document.objects().iter().filter(|o| !o.hole);
        let others = objects.map(|o| o.id()).filter(|id| !solid(id));
        find(Trouble::Unprintable, tops(document, others), None);
        let gone = parts.iter().filter(|part| part.what.is_empty());
        find(Trouble::Gone, gone.map(|part| part.id).collect(), None);
        let lumps = lumps(&parts);
        let ids = |lumps: &mut dyn Iterator<Item = &Lump>| {
            let all = lumps.flat_map(|lump| &lump.pieces);
            let mut all: Vec<usize> = all.map(|piece| piece.part).collect();
            all.sort_unstable();
            all.dedup();
            all.into_iter().map(|at| parts[at].id).collect::<Vec<_>>()
        };
        // What moves with a lump, so that it stays as it is.
        let whole = |lump: &Lump| {
            let own = lump.pieces.iter().map(|piece| &parts[piece.part]);
            let mut all: Vec<ObjectId> = Vec::new();
            for part in own {
                all.extend(part.holes.iter().chain([&part.id]));
            }
            all.sort_unstable();
            all.dedup();
            all
        };
        let unit = f64::from(Printer::UNIT);
        let shift = |lump: &Lump, by: DVec3| {
            let by = (by / unit).as_vec3();
            Edit::Shift(Shift::by(whole(lump), by, frame as u32))
        };
        let room = printer.room().as_dvec3() * unit;
        let fits = |size: DVec3| size.cmple(room + LEVEL).all();
        let large = |lump: &&Lump| !fits(lump.high - lump.low);
        let is_floating = |lump: &&Lump| lump.low.y.abs() > LEVEL;
        let off = |lump: &&Lump| {
            let far = lump.low.abs().max(lump.high.abs()) * 2.0;
            far.x > room.x + LEVEL || far.z > room.z + LEVEL
        };
        let all = |edits: Vec<Edit>| (!edits.is_empty()).then_some(Edit::All(edits));
        if lumps.iter().any(|lump| large(&lump)) {
            let shrink = |lump: &Lump| {
                let share = room / (lump.high - lump.low);
                let middle = ((lump.low + lump.high) * 0.5).with_y(lump.low.y);
                Edit::Shift(Shift {
                    // A little to spare, as nothing prints right to the edge.
                    grow: (share.min_element() * 0.95) as f32,
                    about: (middle / unit).as_vec3(),
                    ..Shift::by(whole(lump), Vec3::ZERO, frame as u32)
                })
            };
            let edits = lumps.iter().filter(large).map(shrink).collect();
            let about = ids(&mut lumps.iter().filter(large));
            find(Trouble::Large, about, all(edits));
        } else if lumps.iter().any(|lump| off(&lump)) {
            let about = ids(&mut lumps.iter().filter(off));
            match arrange(&lumps, room) {
                Some(by) => {
                    let moved = lumps.iter().zip(by).filter(|(_, by)| *by != DVec3::ZERO);
                    let edits = moved.map(|(lump, by)| shift(lump, by)).collect();
                    find(Trouble::OffBed, about, all(edits));
                }
                None => find(Trouble::Crowded, about, None),
            }
        }
        let edits = lumps.iter().filter(is_floating);
        let edits = edits.map(|lump| shift(lump, DVec3::Y * -lump.low.y));
        let edits = all(edits.collect());
        let about = ids(&mut lumps.iter().filter(is_floating));
        find(Trouble::Floating, about, edits);
        let thin = parts.iter().filter(|part| {
            let size = document.placed(part.id, frame).map(|p| p.cube.scale);
            size.is_some_and(|size| size.min_element() * Printer::UNIT < THIN - 1e-3)
        });
        find(Trouble::Thin, thin.map(|part| part.id).collect(), None);
        let steep = |lump: &&Lump| {
            let pieces = lump.pieces.iter().map(|piece| &piece.what);
            let hangs = hangs(&add_up(pieces), lump.low.y);
            hangs > HANGS
        };
        let steep = ids(&mut lumps.iter().filter(steep));
        find(Trouble::Steep, steep, None);
        if lumps.is_empty() {
            fixes.insert(
                0,
                Fix {
                    trouble: Trouble::Empty,
                    about: Vec::new(),
                    edit: None,
                },
            );
        }
        fixes
    }

    /// What a printer gets, or `None` when nothing in it is solid.
    pub fn print(&mut self, document: &Document, frame: f32) -> Option<Printout> {
        let parts = self.parts(document, frame);
        let lumps = lumps(&parts);
        let lumps = lumps.iter().map(|lump| {
            let mut colors: Vec<(Color, Vec<&Manifold>)> = Vec::new();
            for piece in &lump.pieces {
                let color = parts[piece.part].color;
                match colors.iter_mut().find(|(own, _)| *own == color) {
                    Some((_, all)) => all.push(&piece.what),
                    None => colors.push((color, vec![&piece.what])),
                }
            }
            let mut solids: Vec<(Color, Manifold)> = Vec::new();
            for (color, own) in colors {
                let own = add_up(own.into_iter());
                // Where two are, the one that was added last is.
                for (_, before) in &mut solids {
                    if overlaps(before, &own) {
                        *before = before.difference(&own);
                    }
                }
                solids.push((color, own));
            }
            solids.retain(|(_, solid)| !solid.is_empty());
            solids
        });
        let lumps: Vec<_> = lumps.collect();
        (!lumps.is_empty()).then(|| Printout::new(&lumps))
    }

    /// Everything solid, with its holes cut into it.
    fn parts(&mut self, document: &Document, frame: f32) -> Vec<Part> {
        self.solids.iter_mut().for_each(|s| s.is_used = false);
        self.cuts.iter_mut().for_each(|c| c.is_used = false);
        let cubes = document.scene(frame, Default::default()).cubes;
        let placed: Vec<_> = document.objects().iter().zip(&cubes).collect();
        let holes: Vec<_> = placed
            .iter()
            .filter(|(object, _)| object.hole)
            .filter_map(|(object, cube)| {
                let only = object.parent().map(|_| document.whole(object.id()));
                Some((object.id(), only, Key::of(cube), self.solid(cube)?))
            })
            .collect();
        let mut parts = Vec::new();
        for (index, (object, cube)) in placed.iter().enumerate() {
            if object.hole {
                continue;
            }
            let Some(solid) = self.solid(cube) else {
                continue;
            };
            let whole = document.whole(object.id());
            let own = holes.iter().filter(|(_, only, _, hole)| {
                only.is_none_or(|only| only == whole) && overlaps(hole, &solid)
            });
            let own: Vec<_> = own.collect();
            let (what, form) = if own.is_empty() {
                (solid, None)
            } else {
                let keys = own.iter().map(|(_, _, key, _)| key.clone()).collect();
                let solids = own.iter().map(|(_, _, _, hole)| hole.as_ref());
                self.cut(cube, &solid, keys, solids)
            };
            parts.push(Part {
                index,
                id: object.id(),
                color: object.color,
                what,
                holes: own.iter().map(|(id, ..)| *id).collect(),
                form,
            });
        }
        self.solids.retain(|s| s.is_used);
        self.cuts.retain(|c| c.is_used);
        parts
    }

    /// `None` when it has no inside.
    fn solid(&mut self, cube: &Cube) -> Option<Arc<Manifold>> {
        let key = Key::of(cube);
        if let Some(known) = self.solids.iter_mut().find(|s| s.key == key) {
            known.is_used = true;
            return Some(Arc::clone(&known.what));
        }
        let what = Arc::new(solid(cube)?);
        self.solids.push(Solid {
            key,
            is_used: true,
            what: Arc::clone(&what),
        });
        Some(what)
    }

    fn cut<'a>(
        &mut self,
        cube: &Cube,
        solid: &Arc<Manifold>,
        holes: Vec<Key>,
        solids: impl Iterator<Item = &'a Manifold>,
    ) -> (Arc<Manifold>, Option<Arc<Form>>) {
        let key = Key::of(cube);
        let known = self.cuts.iter_mut();
        if let Some(known) = known.into_iter().find(|c| c.key == key && c.holes == holes) {
            known.is_used = true;
            return (Arc::clone(&known.what), known.form.clone());
        }
        // All at once is a good deal faster when there are many.
        let what = Arc::new(solid.difference(&add_up(solids)));
        let form = (!what.is_empty()).then(|| Arc::new(shown(&what, cube)));
        self.cuts.push(Cut {
            key,
            holes,
            is_used: true,
            what: Arc::clone(&what),
            form: form.clone(),
        });
        (what, form)
    }
}

/// Each of `ids` as what it is a part of, once.
fn tops(document: &Document, ids: impl Iterator<Item = ObjectId>) -> Vec<ObjectId> {
    let mut tops: Vec<ObjectId> = ids.map(|id| document.whole(id)).collect();
    tops.dedup();
    tops
}

fn bounds(solid: &Manifold) -> [DVec3; 2] {
    let bounds = solid.bounding_box();
    [bounds.min, bounds.max].map(|at| DVec3::new(at.x, at.y, at.z))
}

fn is_near(a: &Manifold, b: &Manifold, by: f64) -> bool {
    let ([low, high], [other_low, other_high]) = (bounds(a), bounds(b));
    low.cmplt(other_high + by).all() && high.cmpgt(other_low - by).all()
}

fn overlaps(a: &Manifold, b: &Manifold) -> bool {
    is_near(a, b, 0.0)
}

fn add_up<'a>(solids: impl Iterator<Item = &'a Manifold>) -> Manifold {
    let solids: Vec<Manifold> = solids.cloned().collect();
    match &solids[..] {
        [only] => only.clone(),
        all => Manifold::batch_boolean(all, OpType::Add),
    }
}

/// Everything that is left, by what is connected.
fn lumps(parts: &[Part]) -> Vec<Lump> {
    let mut pieces = Vec::new();
    for (part, own) in parts.iter().enumerate() {
        let own = own.what.decompose().into_iter();
        pieces.extend(own.map(|what| Piece { part, what }));
    }
    // The number of the lump that each is in.
    let mut lump: Vec<usize> = (0..pieces.len()).collect();
    for at in 0..pieces.len() {
        for other in 0..at {
            let (a, b) = (&pieces[at].what, &pieces[other].what);
            if lump[at] != lump[other] && is_near(a, b, TOUCHES) && touches(a, b) {
                let [from, to] = [lump[at], lump[other]];
                lump.iter_mut()
                    .filter(|l| **l == from)
                    .for_each(|l| *l = to);
            }
        }
    }
    let mut lumps: Vec<(usize, Lump)> = Vec::new();
    for (piece, number) in pieces.into_iter().zip(lump) {
        let [low, high] = bounds(&piece.what);
        match lumps.iter_mut().find(|(own, _)| *own == number) {
            Some((_, lump)) => {
                lump.low = lump.low.min(low);
                lump.high = lump.high.max(high);
                lump.pieces.push(piece);
            }
            None => lumps.push((
                number,
                Lump {
                    pieces: vec![piece],
                    low,
                    high,
                },
            )),
        }
    }
    lumps.into_iter().map(|(_, lump)| lump).collect()
}

fn touches(a: &Manifold, b: &Manifold) -> bool {
    // One can be all inside the other, with nothing of their sides near each other.
    a.min_gap(b, TOUCHES * 2.0) <= TOUCHES || !a.intersection(b).is_empty()
}

/// How far to move each, so that all are on the bed. They stay as they are beside each
/// other when they can.
fn arrange(lumps: &[Lump], room: DVec3) -> Option<Vec<DVec3>> {
    let low = lumps.iter().map(|l| l.low).reduce(DVec3::min)?;
    let high = lumps.iter().map(|l| l.high).reduce(DVec3::max)?;
    let size = high - low;
    if size.x <= room.x && size.z <= room.z {
        let by = ((low + high) * -0.5).with_y(0.0);
        return Some(vec![by; lumps.len()]);
    }
    // In rows, the deepest first.
    let mut order: Vec<usize> = (0..lumps.len()).collect();
    let size = |at: usize| lumps[at].high - lumps[at].low;
    order.sort_by(|a, b| size(*b).z.total_cmp(&size(*a).z));
    let mut by = vec![DVec3::ZERO; lumps.len()];
    let (mut at, mut deep) = (room * -0.5, 0.0);
    for index in order {
        let size = size(index);
        if at.x + size.x > room.x * 0.5 {
            (at.x, at.z, deep) = (room.x * -0.5, at.z + deep + GAP, 0.0);
        }
        if at.z + size.z > room.z * 0.5 {
            return None;
        }
        by[index] = (at - lumps[index].low).with_y(0.0);
        at.x += size.x + GAP;
        deep = size.z.max(deep);
    }
    Some(by)
}

/// How much of it faces down with nothing under it to hold it, in square millimetres.
fn hangs(solid: &Manifold, ground: f64) -> f64 {
    triangles(solid)
        .filter_map(|[a, b, c]| {
            // As long as twice its area.
            let normal = (b - a).cross(c - a);
            let is_up = a.y.max(b.y).max(c.y) > ground + 0.3;
            // Up to 45 degrees each layer rests on the one before.
            (is_up && normal.y < -0.72 * normal.length()).then_some(-normal.y * 0.5)
        })
        .sum()
}

fn places(mesh: &MeshGL64) -> Vec<DVec3> {
    let count = mesh.num_prop as usize;
    let all = mesh.vert_properties.chunks_exact(count);
    all.map(|v| DVec3::new(v[0], v[1], v[2])).collect()
}

fn triangles(solid: &Manifold) -> impl Iterator<Item = [DVec3; 3]> {
    let mesh = solid.get_mesh_gl64(-1);
    let places = places(&mesh);
    let count = mesh.num_tri();
    (0..count).map(move |at| mesh.get_tri_verts(at).map(|v| places[v as usize]))
}

/// The solid of `cube` in millimetres, or `None` when it has no inside.
fn solid(cube: &Cube) -> Option<Manifold> {
    let (places, mut corners) = match &cube.shape {
        Shape::Cube => block(),
        Shape::Sphere => ball(steps(cube.scale.max_element())),
        Shape::Cylinder => pole(steps(cube.scale.x.max(cube.scale.z))),
        Shape::Made(form) => made(form),
        Shape::Plane | Shape::Bone => return None,
    };
    let unit = f64::from(Printer::UNIT);
    let round = |v: DVec3| (v * FINE).round() / FINE;
    // Only so that what is side by side has its sides in just the same places.
    let model = cube.model().as_dmat4();
    let [x, y, z, at] = [model.x_axis, model.y_axis, model.z_axis, model.w_axis];
    let [x, y, z, at] = [x, y, z, at].map(|axis| round(axis.truncate() * unit * 0.5) * 2.0);
    let place = |v: &DVec3| x * v.x + y * v.y + z * v.z + at;
    if x.cross(y).dot(z) < 0.0 {
        corners.iter_mut().for_each(|corner| corner.swap(1, 2));
    }
    let mesh = MeshGL64 {
        num_prop: 3,
        vert_properties: places.iter().flat_map(|v| place(v).to_array()).collect(),
        tri_verts: corners.into_flattened(),
        ..MeshGL64::default()
    };
    let solid = Manifold::from_mesh_gl64(&mesh);
    (solid.status() == Error::NoError).then_some(solid)
}

type Corners = (Vec<DVec3>, Vec<[u64; 3]>);

/// Steps around something round that is this wide.
fn steps(wide: f32) -> u64 {
    let radius = (wide * Printer::UNIT * 0.5).max(ROUND);
    let turn = (1.0 - ROUND / radius).clamp(-1.0, 1.0).acos();
    let steps = std::f32::consts::PI / turn;
    // As many in each quarter, so that it is as wide as it says.
    (steps / 4.0).ceil().clamp(6.0, 32.0) as u64 * 4
}

fn block() -> Corners {
    let places = (0..8u8).map(|at| {
        let side = |bit: u8| f64::from(at >> bit & 1) - 0.5;
        DVec3::new(side(0), side(1), side(2))
    });
    let mut corners = Vec::new();
    for [a, b, c, d] in [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ] {
        corners.extend([[a, b, c], [a, c, d]]);
    }
    (places.collect(), corners)
}

/// The cosine and the sine of each step around, exact at the quarters.
fn around(steps: u64) -> impl Iterator<Item = [f64; 2]> + Clone {
    (0..steps).map(move |at| {
        let quarter = at * 4 / steps;
        let turn = (at * 4 % steps) as f64 / steps as f64 * std::f64::consts::FRAC_PI_2;
        let (sin, cos) = turn.sin_cos();
        match quarter {
            0 => [cos, sin],
            1 => [-sin, cos],
            2 => [-cos, -sin],
            _ => [sin, -cos],
        }
    })
}

/// Rings around Y from the bottom up, with a point below and one above them.
fn rings(steps: u64, rings: &[[f64; 2]]) -> Corners {
    let mut places = vec![DVec3::Y * -0.5];
    for [radius, y] in rings {
        places.extend(around(steps).map(|[cos, sin]| DVec3::new(cos * radius, *y, sin * radius)));
    }
    places.push(DVec3::Y * 0.5);
    let (count, last) = (rings.len() as u64, places.len() as u64 - 1);
    let at = |ring: u64, step: u64| 1 + ring * steps + step % steps;
    let mut corners = Vec::new();
    for step in 0..steps {
        corners.push([0, at(0, step), at(0, step + 1)]);
        for ring in 1..count {
            let [a, b] = [at(ring - 1, step), at(ring - 1, step + 1)];
            let [c, d] = [at(ring, step), at(ring, step + 1)];
            corners.extend([[a, c, d], [a, d, b]]);
        }
        corners.push([last, at(count - 1, step + 1), at(count - 1, step)]);
    }
    (places, corners)
}

fn pole(steps: u64) -> Corners {
    rings(steps, &[[0.5, -0.5], [0.5, 0.5]])
}

fn ball(steps: u64) -> Corners {
    let from_top = around(steps).take(steps as usize / 2 + 1).skip(1);
    let mut own: Vec<[f64; 2]> = from_top.map(|[cos, sin]| [sin * 0.5, cos * 0.5]).collect();
    // The last is the point below.
    own.pop();
    own.reverse();
    rings(steps, &own)
}

/// Each corner once.
fn made(form: &Form) -> Corners {
    // The sides of its box are just that.
    let exact = |v: f32| {
        let side = 0.5f64.copysign(v.into());
        let v = f64::from(v);
        if (v - side).abs() < 1e-6 {
            side
        } else {
            v
        }
    };
    let key = |at: Vec3| (at * 262_144.0).round().as_ivec3();
    let mut known = HashMap::new();
    let mut places = Vec::new();
    let mut corners = Vec::new();
    for triangle in form.mesh().triangles() {
        let [a, b, c] = triangle.map(|at| {
            *known.entry(key(at)).or_insert_with(|| {
                places.push(DVec3::new(exact(at.x), exact(at.y), exact(at.z)));
                places.len() as u64 - 1
            })
        });
        if a != b && b != c && a != c {
            corners.push([a, b, c]);
        }
    }
    (places, corners)
}

/// What to show of `solid`, in the space of `cube`. Its bends are smooth.
fn shown(solid: &Manifold, cube: &Cube) -> Form {
    let mesh = solid.get_mesh_gl64(-1);
    let places = places(&mesh);
    let corners: Vec<[usize; 3]> = (0..mesh.num_tri())
        .map(|at| mesh.get_tri_verts(at).map(|v| v as usize))
        .collect();
    let normals: Vec<DVec3> = corners
        .iter()
        .map(|c| {
            let [a, b, c] = c.map(|v| places[v]);
            (b - a).cross(c - a).normalize_or_zero()
        })
        .collect();
    // Which triangles meet at each corner, and with how wide an angle. That is how much each
    // counts, or it would matter how a flat side is cut into triangles.
    let mut meet: Vec<Vec<(usize, f64)>> = vec![Vec::new(); places.len()];
    for (at, own) in corners.iter().enumerate() {
        for corner in 0..3 {
            let [v, next, last] = [0, 1, 2].map(|step| own[(corner + step) % 3]);
            let ways = [next, last].map(|to| places[to] - places[v]);
            meet[v].push((at, ways[0].angle_between(ways[1])));
        }
    }
    let model = cube.model();
    let to_own =
        (DMat4::from_scale(DVec3::splat(Printer::UNIT.into())) * model.as_dmat4()).inverse();
    let mut all = Vec::with_capacity(corners.len() * 3);
    for (own, normal) in corners.iter().zip(&normals) {
        for v in own {
            let others = meet[*v].iter().map(|(at, wide)| (normals[*at], *wide));
            let alike = others.filter(|(other, _)| other.dot(*normal) > BEND);
            let sum: DVec3 = alike.map(|(other, wide)| other * wide).sum();
            let normal = sum.normalize_or(*normal).as_vec3();
            all.push([
                to_own.transform_point3(places[*v]).as_vec3(),
                // The way back from how normals go into the scene.
                (model.transpose().transform_vector3(normal)).normalize_or_zero(),
            ]);
        }
    }
    Form::cut(all)
}
