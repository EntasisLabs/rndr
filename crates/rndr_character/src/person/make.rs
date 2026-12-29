//! Makes the surface and the bones of a person.

use std::collections::{BTreeMap, HashMap};

use glam::{Quat, Vec2, Vec3};
use rndr_core::Color;

use super::{Person, Style};
use crate::alive;
use crate::character::Character;
use crate::hair::{brow, scalp, Hair};
use crate::material::{from_linear, Finish, Maps, Material, Stuff};
use crate::mesh::{Corner, Mesh, PointId, ShapeKey, Weights};
use crate::near::Surface;
use crate::people::{People, Quad};
use crate::real::comb::Head;
use crate::real::strands::{self, Put, Strip};
use crate::real::{cloth, eye, skin, Kept};
use crate::rig::{BoneId, Rig};
use crate::wear::{Cut, Garment, Where};

/// The top and shorts that everyone has on under what they wear.
const PLAIN: Finish = Finish::cloth(0.23, 0.24, 0.27);
/// How far out from the skin clothes are looked for that cover it.
const OUT: f32 = 0.075;

/// Someone while they are made.
pub(super) struct Maker {
    pub(super) people: &'static People,
    /// Where all points of the data are for them.
    pub(super) now: Vec<Vec3>,
    body: Body,
    rig: Rig,
    /// How each point is moved.
    pub(super) weights: Vec<Weights>,
    /// Which bones are arms, down from the upper one.
    arms: Vec<bool>,
    /// What a tie lies on.
    shirt: Garment,
    /// The point at the top of where the left ear begins.
    pub(super) ear: usize,
    /// What a face can do.
    faces: Vec<(String, HashMap<u32, Vec3>)>,
}

/// The whole body, to find what is near on it.
struct Body {
    mesh: Mesh,
    normals: Vec<Vec3>,
    surface: Surface,
}

/// A piece of the data, and where its points are on that.
struct Piece {
    mesh: Mesh,
    /// For each id.
    at: Vec<Vec3>,
}

/// Where something beside the head is on someone.
pub(super) struct Beside {
    pub at: Vec3,
    /// Which way is out of the skin there.
    pub out: Vec3,
    /// The corners of the face it is at, with their shares.
    pub near: [(PointId, f32); 3],
}

/// A part of a person, once it is made.
pub(super) struct Done {
    pub mesh: Mesh,
    pub material: Material,
    /// What covers it is on a higher one.
    pub layer: u8,
    pub hides: bool,
}

pub(super) fn character(person: &Person) -> Character {
    let is_real = person.style == Style::Real;
    let maker = Maker::new(person);
    let mut done = Vec::new();
    let mut clothes = Vec::new();
    // Nobody is without these.
    let top = Garment {
        loose: 0.0,
        ..Garment::new(Cut::Tank, PLAIN)
    };
    clothes.push((0, top));
    clothes.push((
        0,
        Garment {
            length: 0.12,
            loose: 0.0,
            ..Garment::new(Cut::Leggings, PLAIN)
        },
    ));
    clothes.extend(person.clothes.iter().map(|garment| {
        let mut garment = garment.clone();
        garment.finish = garment.finish.sane();
        (garment.cut.layer(), garment)
    }));
    for (layer, garment) in &clothes {
        done.extend(maker.garment(garment, *layer, is_real));
    }
    for worn in &person.worn {
        done.extend(maker.worn(worn));
    }

    // What nobody sees, and what would only come through when they move.
    let skin = Done {
        mesh: maker.piece("body", |_| 1.0).mesh,
        material: if is_real {
            maker.real_skin(person)
        } else {
            Material {
                maps: person.skin_maps.clone(),
                ..person.skin.sane().material("Skin")
            }
        },
        layer: 0,
        hides: false,
    };
    done.insert(0, skin);
    // The plain clothes hide the skin, and so are over it.
    for part in &mut done[1..] {
        part.layer += 1;
    }
    for at in 0..done.len() {
        let layer = done[at].layer;
        let mut over = Mesh::new();
        for other in done
            .iter()
            .filter(|other| other.hides && other.layer > layer)
        {
            over.append(&other.mesh, |_| 0);
        }
        // From near one can look in at a collar.
        hide_under(&mut done[at].mesh, &over, if is_real { 4 } else { 1 });
    }

    if is_real {
        // It is seen from near, so it has to be round.
        let body = &mut done[0].mesh;
        let normals = body.normals(&body.places());
        *body = finer_mesh(body, &mut body.places(), Some(&normals));
        let head = Head::new(maker.people);
        done.extend(maker.head(person, Some(&head)));
        let mut over = Mesh::new();
        for part in done.iter().filter(|part| part.layer > 1) {
            over.append(&part.mesh, |_| 0);
        }
        done.extend(maker.strands(person, &head, &over));
    } else {
        done.extend(maker.head(person, None));
        done.extend(maker.hair(person));
    }

    let mut character = Character {
        rig: maker.rig,
        ..Character::default()
    };
    for part in done {
        if part.mesh.faces().next().is_some() {
            let at = character.materials.len();
            character.materials.push(part.material);
            character.mesh.append(&part.mesh, |_| at);
        }
    }
    // Soles are lower than feet.
    let low = character
        .mesh
        .points()
        .map(|(_, p)| p.at.y)
        .fold(f32::INFINITY, f32::min);
    character.mesh.shift(|_, _| Vec3::NEG_Y * low);
    let bones: Vec<BoneId> = character.rig.bones().map(|(id, _)| id).collect();
    for id in bones {
        if let Some(bone) = character.rig.bone_mut(id) {
            bone.at.y -= low;
        }
    }
    character.motions = crate::moves::all(&character.rig);
    character
}

/// Take the faces of `mesh` out that are under `over`, but not those at its rim.
fn hide_under(mesh: &mut Mesh, over: &Mesh, beside: usize) {
    if over.faces().next().is_none() {
        return;
    }
    let surface = Surface::new(over, |_| true);
    let normals = mesh.normals(&mesh.places());
    let covered: HashMap<PointId, bool> = mesh
        .points()
        .map(|(id, point)| {
            let way = normals[id.0 as usize];
            // It may stick out a bit where it is bent.
            let from = point.at - way * 0.015;
            (id, surface.meets(from, way, OUT + 0.015))
        })
        .collect();
    // One that is beside something that shows stays, so that there is no gap when it moves.
    let mut inside = covered;
    for _ in 0..beside {
        let last = inside.clone();
        for (_, face) in mesh.faces() {
            if face.corners.iter().any(|c| !last[&c.point]) {
                for corner in &face.corners {
                    inside.insert(corner.point, false);
                }
            }
        }
    }
    let hidden = mesh
        .faces()
        .filter(|(_, face)| face.corners.iter().all(|c| inside[&c.point]));
    let hidden: Vec<_> = hidden.map(|(id, _)| id).collect();
    for id in hidden {
        mesh.remove_face(id);
    }
    mesh.tidy();
}

/// Fold the rims in, so that it looks as thick as that.
fn hem(mesh: &mut Mesh, thick: f32) {
    let normals = mesh.normals(&mesh.places());
    let mut inner: HashMap<PointId, PointId> = HashMap::new();
    for (face, [from, to]) in mesh.rims() {
        let material = mesh.face(face).map_or(0, |face| face.material);
        let mut fold = |mesh: &mut Mesh, corner: &Corner| {
            let known = inner.get(&corner.point).copied();
            let point = known.or_else(|| {
                let point = mesh.point(corner.point)?;
                let (at, weights) = (point.at, point.weights);
                let new = mesh.add_point(at - normals[corner.point.0 as usize] * thick, weights);
                for shape in &mut mesh.shapes {
                    if let Some(by) = shape.moves.get(&corner.point).copied() {
                        shape.moves.insert(new, by);
                    }
                }
                inner.insert(corner.point, new);
                Some(new)
            });
            point.map(|point| Corner::new(point, corner.uv))
        };
        let (a, b) = (fold(mesh, &from), fold(mesh, &to));
        if let (Some(a), Some(b)) = (a, b) {
            let corners = [to, from, a, b].map(|c| Corner::new(c.point, c.uv));
            mesh.add_face(corners.into(), material);
        }
    }
}

impl Maker {
    fn new(person: &Person) -> Self {
        let people = People::get();
        let now = person.build.points(people);
        let mut rig = Rig::new();
        let mut arms = Vec::new();
        for bone in &people.bones {
            let at = bone.at.iter().map(|at| now[*at]).sum::<Vec3>() / bone.at.len() as f32;
            let parent = bone.parent.map(|parent| BoneId(parent as u32));
            rig.add_bone(bone.name.clone(), parent, at);
            let name = bone
                .name
                .trim_start_matches("Left")
                .trim_start_matches("Right");
            arms.push(
                name.starts_with("Arm") || name.starts_with("ForeArm") || name.starts_with("Hand"),
            );
        }
        let weights = people.weights.iter().map(|shares| {
            Weights::new(
                shares
                    .iter()
                    .map(|(bone, share)| (BoneId(*bone as u32), *share)),
            )
        });
        // The shapes of a face are for one as large as that of the data.
        let grown = person.build.tall.clamp(1.4, 2.2) / 1.666;
        // Lids have further to go over eyes that are large or wide open.
        let [upper, lower] = [true, false].map(|n| strands::lid_points(people, true, n));
        let open = |all: &[Vec3]| {
            let high = |lid: &[u32]| {
                let middle = &lid[lid.len() / 3..lid.len() - lid.len() / 3];
                let sum: f32 = middle.iter().map(|at| all[*at as usize].y).sum();
                sum / middle.len() as f32
            };
            high(&upper) - high(&lower)
        };
        let lids = (open(&now) / (open(&people.points) * grown)).clamp(0.8, 1.8) * 1.12;
        let faces = people.faces.iter().map(|face| {
            let moved = people.shapes[face.shape].1.iter();
            let is_blink = face.name.starts_with("Blink");
            let much = if is_blink { lids } else { 1.0 } * grown;
            let moved = moved.map(|(point, by)| (*point, *by * much)).collect();
            (face.name.clone(), moved)
        });
        let shirts = [Cut::Shirt, Cut::Turtleneck, Cut::Tee, Cut::Tank].into_iter();
        let mut shirts = shirts.filter_map(|cut| person.clothes.iter().find(|g| g.cut == cut));
        let shirt = shirts.next().cloned();
        let weights: Vec<Weights> = weights.collect();
        let mesh = people.whole("body", &now, |at| weights[at]);
        let target = Vec3::new(0.072, 0.752, 0.062);
        let far = |at: &usize| people.points[*at].distance_squared(target);
        let ears = people.mesh("body").iter().flatten().map(|c| c[0] as usize);
        let ear = ears.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0);
        let body = Body {
            normals: mesh.normals(&now),
            surface: Surface::new(&mesh, |_| true),
            mesh,
        };
        let mut maker = Self {
            people,
            shirt: shirt.unwrap_or_else(|| Garment::new(Cut::Shirt, PLAIN)),
            weights,
            faces: faces.collect(),
            ear,
            now,
            body,
            rig,
            arms,
        };
        maker.hang_hair();
        maker
    }

    /// The bones that hair swings on.
    fn hang_hair(&mut self) {
        let head = self.bone("Head");
        let bone = &self.people.bones[head.0 as usize];
        let points = bone.at.iter().map(|at| self.people.points[*at]);
        let on_data = points.sum::<Vec3>() / bone.at.len() as f32;
        let (middle, size) = (self.at("Head"), self.head_size());
        for hanging in &alive::HANGING {
            let mut on = head;
            for (name, at) in hanging.bones.iter().zip(hanging.at) {
                let at = middle + (*at - on_data) * size;
                on = self.rig.add_bone(*name, Some(on), at).unwrap_or(on);
            }
        }
    }

    /// What moves hair at a place of the data. What doesn't swing goes with `rest`.
    fn swings(&self, hair: Hair, at: Vec3, rest: &Weights) -> Weights {
        let swings = alive::swings(hair, at);
        let left = 1.0 - swings.iter().map(|(_, share)| share).sum::<f32>();
        let bones = swings.iter().map(|(name, share)| (self.bone(name), *share));
        let rest = rest.shares().iter().map(|(id, share)| (*id, share * left));
        Weights::new(bones.chain(rest))
    }

    pub(super) fn bone(&self, name: &str) -> BoneId {
        self.rig.find(name).unwrap_or_default()
    }

    fn at(&self, name: &str) -> Vec3 {
        self.rig
            .bone(self.bone(name))
            .map_or(Vec3::ZERO, |bone| bone.at)
    }

    fn place(&self, at: Vec3, weights: &Weights) -> Where {
        Where::new(at, weights, |bone| {
            self.arms.get(bone as usize) == Some(&true)
        })
    }

    /// What of a mesh of the data `field` isn't negative for, on this person.
    fn piece(&self, name: &str, field: impl Fn(Where) -> f32) -> Piece {
        self.piece_of(self.people.mesh(name), field)
    }

    fn piece_of(&self, quads: &[Quad], field: impl Fn(Where) -> f32) -> Piece {
        // Faces that are out altogether are never made, as that is most of them.
        let mut values: HashMap<u32, f32> = HashMap::new();
        for corner in quads.iter().flatten() {
            let at = corner[0] as usize;
            let value = || field(self.place(self.people.points[at], &self.weights[at]));
            values.entry(corner[0]).or_insert_with(value);
        }
        let mut mesh = Mesh::new();
        let mut known: HashMap<u32, PointId> = HashMap::new();
        let mut keeps: Vec<f32> = Vec::new();
        // Shape 0 is where a point goes on this person. So points between two of them will
        // be between where those are.
        let mut shapes: Vec<ShapeKey> = std::iter::once("".to_owned())
            .chain(self.faces.iter().map(|(name, _)| name.clone()))
            .map(|name| ShapeKey {
                name,
                moves: BTreeMap::new(),
            })
            .collect();
        for quad in quads {
            if quad.iter().all(|corner| values[&corner[0]] < 0.0) {
                continue;
            }
            let count = if quad[2] == quad[3] { 3 } else { 4 };
            let corners = quad[..count].iter().map(|[point, uv]| {
                let id = *known.entry(*point).or_insert_with(|| {
                    let at = *point as usize;
                    let id = mesh.add_point(self.people.points[at], self.weights[at]);
                    keeps.push(values[point]);
                    shapes[0]
                        .moves
                        .insert(id, self.now[at] - self.people.points[at]);
                    for (shape, (_, moved)) in shapes[1..].iter_mut().zip(&self.faces) {
                        if let Some(by) = moved.get(point) {
                            shape.moves.insert(id, *by);
                        }
                    }
                    id
                });
                Corner::new(id, self.people.uvs[*uv as usize])
            });
            let corners = corners.collect();
            mesh.add_face(corners, 0);
        }
        mesh.shapes = shapes;
        mesh.cut(|id, _| keeps[id.0 as usize]);
        let at = mesh.places();
        let to = mesh.shapes.remove(0).moves;
        mesh.shift(|id, _| to.get(&id).copied().unwrap_or_default());
        Piece { mesh, at }
    }

    /// Move a piece off the body, and nowhere into it.
    fn put_on(&self, piece: &mut Piece, relaxed: usize, off: impl Fn(Vec3) -> f32) {
        piece.mesh.relax(relaxed, 0.5);
        let own = piece.mesh.normals(&piece.mesh.places());
        let at = &piece.at;
        // New points of a cut are after those of the data.
        let far = |id: PointId| off(at.get(id.0 as usize).copied().unwrap_or_default());
        piece.mesh.shift(|id, _| own[id.0 as usize] * far(id));
        // As far as it should be at least, or it would come through.
        self.keep_off(&mut piece.mesh, |id| far(id).min(0.02));
    }

    /// Have cloth go straight over where the data of a chest has very small faces.
    fn flatten(&self, mesh: &mut Mesh, at: &[Vec3]) {
        let far = |id: PointId| {
            let at = at[id.0 as usize];
            let off = Vec2::new(at.x.abs() - 0.083, at.y - 0.378).length();
            if at.z > 0.08 {
                off
            } else {
                f32::INFINITY
            }
        };
        // Places count for as much of the picture as there is around them, or the small faces
        // would win. What is even there is even on the cloth then, and so are its threads.
        let mut near: BTreeMap<PointId, (Vec2, f32)> = BTreeMap::new();
        for (_, face) in mesh.faces() {
            if face.corners.iter().all(|c| far(c.point) > 0.10) {
                continue;
            }
            let first = face.corners[0].uv;
            let sides = face.corners.windows(2);
            let area = sides.map(|two| (two[0].uv - first).perp_dot(two[1].uv - first).abs());
            let area: f32 = area.sum();
            for corner in &face.corners {
                near.entry(corner.point).or_insert((corner.uv, 0.0)).1 += area;
            }
        }
        let moved = near.iter().filter_map(|(id, (uv, _))| {
            let share = ((0.060 - far(*id)) / 0.035).clamp(0.0, 1.0);
            let own = mesh.point(*id).filter(|_| share > 0.0)?.at;
            let (mut sum, mut all) = (Vec3::ZERO, 0.0);
            for (id, (other, area)) in &near {
                let share = (-other.distance_squared(*uv) / (0.020 * 0.020)).exp() * area;
                sum += mesh.point(*id)?.at * share;
                all += share;
            }
            Some((*id, (sum / all.max(1e-12) - own) * share))
        });
        let moved: HashMap<PointId, Vec3> = moved.collect();
        mesh.shift(|id, _| moved.get(&id).copied().unwrap_or_default());
        // What was round is flatter now, and all of it has to be off the body.
        let off = moved
            .keys()
            .filter_map(|id| self.off_body(mesh.point(*id)?.at));
        let least = off.map(|(_, off)| off).fold(f32::INFINITY, f32::min);
        let by = (0.003 - least).clamp(0.0, 0.03);
        mesh.shift(|id, _| {
            let share = ((0.075 - far(id)) / 0.050).clamp(0.0, 1.0);
            Vec3::Z * by * share * share * (3.0 - 2.0 * share)
        });
    }

    /// Which way is out of the body where it is the nearest, and how far out `at` is.
    fn off_body(&self, at: Vec3) -> Option<(Vec3, f32)> {
        let Body {
            normals, surface, ..
        } = &self.body;
        let spot = surface.nearest(at)?;
        let corners = surface.corners[spot.triangle].iter();
        let shares = corners.zip(spot.shares.to_array());
        let out: Vec3 = shares.map(|(c, share)| normals[c.0 as usize] * share).sum();
        let out = out.try_normalize()?;
        Some((out, (at - spot.at).dot(out)))
    }

    /// Move what is nearer to the body than that away from it.
    fn keep_off(&self, mesh: &mut Mesh, least: impl Fn(PointId) -> f32) {
        mesh.shift(|id, point| {
            let Some((out, off)) = self.off_body(point.at) else {
                return Vec3::ZERO;
            };
            out * (least(id) - off).max(0.0)
        });
    }

    fn garment(&self, garment: &Garment, layer: u8, is_real: bool) -> Vec<Done> {
        match garment.cut {
            Cut::Glasses => return self.glasses(garment, layer),
            Cut::Headphones | Cut::Headband => return self.head_gear(garment, layer),
            _ => {}
        }
        let from = match garment.cut {
            Cut::Skirt => "skirt",
            // Goes straight over what the body has more of there.
            Cut::Trousers | Cut::Leggings | Cut::Shoes | Cut::Boots | Cut::Belt => "tights",
            _ => "body",
        };
        let on = if garment.cut == Cut::Tie {
            &self.shirt
        } else {
            garment
        };
        let mut piece = self.piece(from, |place| on.covers(place));
        if piece.mesh.faces().next().is_none() {
            return Vec::new();
        }
        // The plain clothes are as thin as can be, to be under all others.
        let thin = if layer == 0 { 0.4 } else { 1.0 };
        self.put_on(&mut piece, on.relaxed(), |at| on.off(at) * thin);
        if garment.cut == Cut::Tie {
            let Piece { mesh, at } = &mut piece;
            mesh.cut(|id, point| garment.covers(self.place(at[id.0 as usize], &point.weights)));
            let out = mesh.normals(&mesh.places());
            mesh.shift(|id, _| out[id.0 as usize] * 0.006);
        }
        // What nobody sees doesn't need folds.
        let is_sewn = is_real && layer > 0;
        if is_sewn && garment.cut != Cut::Tie {
            let Piece { mesh, at } = &mut piece;
            let out = mesh.normals(&mesh.places());
            *mesh = finer_mesh(mesh, at, Some(&out));
            if matches!(garment.cut, Cut::Jacket | Cut::Hoodie | Cut::Blazer) {
                self.hang(mesh, at);
                self.keep_off(mesh, |id| garment.off(at[id.0 as usize]).min(0.02));
            }
            self.flatten(mesh, at);
            let out = mesh.normals(&mesh.places());
            mesh.shift(|id, point| {
                let place = self.place(at[id.0 as usize], &point.weights);
                out[id.0 as usize] * cloth::folds(garment, place)
            });
        }
        let Piece { mut mesh, at } = piece;
        mesh.shapes.retain(|shape| !shape.moves.is_empty());
        let name = match (layer, garment.cut) {
            (0, Cut::Tank) => "Plain top",
            (0, _) => "Plain shorts",
            (_, cut) => cut.name(),
        };
        // Leather has no fibres, and neither has what is painted.
        let is_cloth = garment.finish.metallic < 0.1 && garment.finish.roughness > 0.55;
        let mut maps = garment.maps.clone();
        if is_sewn && garment.ends_at().is_some() {
            static MAPS: Kept<Maps> = Kept::new();
            let cut = (garment.cut, garment.sleeves, garment.length);
            let sewn = MAPS.get(&cut, || {
                let place = |point: u32| {
                    let at = point as usize;
                    self.place(self.people.points[at], &self.weights[at])
                };
                // Only what it is made of, and a bit around it.
                let quads = self.people.mesh(from).iter();
                let quads = quads.filter(|quad| {
                    let mut corners = quad.iter();
                    corners.any(|c| garment.covers(place(c[0])) > -0.01)
                });
                let quads: Vec<Quad> = quads.copied().collect();
                cloth::maps(garment, &quads, |point| place(point).is_arm)
            });
            for (own, sewn) in maps.all_mut().into_iter().zip(sewn.all()) {
                if own.is_none() {
                    own.clone_from(sewn);
                }
            }
        }
        let material = Material {
            maps,
            stuff: if is_sewn && is_cloth {
                Stuff::Cloth
            } else {
                Stuff::Plain
            },
            // A collar shows its inside where it is folded.
            two_sided: matches!(
                garment.cut,
                Cut::Skirt | Cut::Shirt | Cut::Blazer | Cut::Hoodie
            ),
            ..garment.finish.material(name)
        };
        let finish = |mesh: Mesh, material: Material| Done {
            mesh,
            material,
            layer,
            hides: garment.cut.hides(),
        };
        let mut done = Vec::new();
        match garment.cut {
            Cut::Shoes | Cut::Boots => {
                let (thick, color) = if garment.cut == Cut::Shoes {
                    (0.016, Finish::new(0.92, 0.91, 0.88, 0.0, 0.7))
                } else {
                    (0.028, Finish::new(0.07, 0.07, 0.07, 0.0, 0.75))
                };
                // Flat below, and the sole goes all around.
                let edge = 0.016;
                mesh.shift(|_, point| {
                    let y = point.at.y;
                    Vec3::Y * if y < 0.012 { -thick - y } else { 0.0 }
                });
                let mut sole = mesh.clone();
                sole.cut(|_, point| edge - point.at.y);
                mesh.cut(|_, point| point.at.y - edge);
                let out = sole.normals(&sole.places());
                sole.shift(|id, _| {
                    let out = out[id.0 as usize].with_y(0.0);
                    out.normalize_or_zero() * 0.004
                });
                hem(&mut sole, 0.006);
                let color = color.material(format!("{name} sole"));
                done.push(finish(sole, color));
                hem(&mut mesh, 0.006);
            }
            Cut::Shirt | Cut::Jacket | Cut::Blazer => {
                self.collar(&mut mesh, &at, garment);
                hem(&mut mesh, 0.005);
            }
            Cut::Hoodie => {
                done.push(self.hood(garment, layer, is_real));
                hem(&mut mesh, 0.005);
            }
            Cut::Belt => {
                hem(&mut mesh, 0.006);
                done.push(finish(
                    self.buckle(&mesh),
                    Finish::new(0.8, 0.78, 0.7, 1.0, 0.3).material("Buckle"),
                ));
            }
            Cut::Tie => hem(&mut mesh, 0.005),
            Cut::Gloves => hem(&mut mesh, 0.002),
            _ => hem(&mut mesh, if layer == 0 { 0.002 } else { 0.005 }),
        }
        done.push(finish(mesh, material));
        done
    }

    /// Have heavy cloth go straight from one part of the chest to the next, and hang down from
    /// there. `at` says where its points are on the data.
    fn hang(&self, mesh: &mut Mesh, at: &[Vec3]) {
        /// How many ways around.
        const WAYS: usize = 48;
        let turned =
            |way: usize| Vec2::from_angle(way as f32 / WAYS as f32 * std::f32::consts::TAU);
        let middle = self.at("Spine2").with_x(0.0);
        let off = |place: Vec3| Vec2::new(place.x - middle.x, place.z - middle.z);
        let is_body = |place: &Where| place.is_arm < 0.25;
        // How far out it is to each side, and from that how far a cloth around it is.
        let mut far = [0.0_f32; WAYS];
        for (id, point) in mesh.points() {
            let place = self.place(at[id.0 as usize], &point.weights);
            if is_body(&place) && (0.32..0.47).contains(&place.at.y) {
                for (way, far) in far.iter_mut().enumerate() {
                    *far = far.max(off(point.at).dot(turned(way)));
                }
            }
        }
        let around = |out: Vec2| {
            let all = far.iter().enumerate().map(|(way, far)| {
                let share = out.dot(turned(way));
                if share > 0.1 {
                    far / share
                } else {
                    f32::INFINITY
                }
            });
            all.fold(f32::INFINITY, f32::min)
        };
        // How much of a place hangs: none at the shoulders.
        let hangs = |id: PointId, point: &crate::mesh::Point| {
            let place = self.place(at[id.0 as usize], &point.weights);
            let low = ((0.50 - place.at.y) / 0.10).clamp(0.0, 1.0);
            let body = ((0.3 - place.is_arm) / 0.2).clamp(0.0, 1.0);
            (body * low * low * (3.0 - 2.0 * low), place.at.y)
        };
        mesh.shift(|id, point| {
            let (share, y) = hangs(id, point);
            let off = off(point.at);
            let Some(out) = off.try_normalize().filter(|_| share > 0.0) else {
                return Vec3::ZERO;
            };
            // It still goes in a bit to the hips.
            let least = around(out) * (0.98 - 0.42 * (0.36 - y).max(0.0));
            let by = out * (least - off.length()).max(0.0) * share;
            Vec3::new(by.x, 0.0, by.y)
        });
        // What was hollow has more cloth than it needs now.
        let mut even = mesh.clone();
        even.relax(220, 0.5);
        let even = even.places();
        mesh.shift(|id, point| (even[id.0 as usize] - point.at) * hangs(id, point).0);
    }

    /// Stand the rim at the neck up. That of a shirt or a blazer also folds back down.
    fn collar(&self, mesh: &mut Mesh, base: &[Vec3], garment: &Garment) {
        let (up, down) = match garment.cut {
            Cut::Shirt => (0.026, 0.03),
            Cut::Blazer => (0.012, 0.026),
            _ => (0.034, 0.0),
        };
        let middle = self.at("Neck");
        let mut rows: HashMap<PointId, Vec<PointId>> = HashMap::new();
        let at = |id: PointId| base.get(id.0 as usize).copied().unwrap_or_default();
        // The rims of the front and of the hem are elsewhere.
        let is_top = |id: PointId| garment.is_collar(at(id));
        let rims = mesh.rims();
        let rims: Vec<_> = rims
            .into_iter()
            .filter(|(_, ends)| ends.iter().all(|c| is_top(c.point)))
            .collect();
        for (face, [from, to]) in rims {
            let material = mesh.face(face).map_or(0, |face| face.material);
            let mut row = |mesh: &mut Mesh, id: PointId| -> Vec<PointId> {
                if let Some(row) = rows.get(&id) {
                    return row.clone();
                }
                let Some(point) = mesh.point(id) else {
                    return Vec::new();
                };
                let (from, weights) = (point.at, point.weights);
                let out = (from - middle).with_y(0.0).normalize_or(Vec3::Z);
                let mut steps = vec![
                    from + Vec3::Y * up * 0.55 - out * 0.002,
                    from + Vec3::Y * up,
                ];
                if down > 0.0 {
                    steps.push(from + Vec3::Y * (up + 0.001) + out * 0.006);
                    steps.push(from + Vec3::Y * (up - down) + out * 0.017);
                }
                let steps = steps.into_iter().map(|at| mesh.add_point(at, weights));
                let row: Vec<PointId> = std::iter::once(id).chain(steps).collect();
                rows.insert(id, row.clone());
                row
            };
            let (a, b) = (row(mesh, from.point), row(mesh, to.point));
            // That of a shirt is open at the front.
            let is_front = |c: &Corner| at(c.point).x.abs() < 0.012 && at(c.point).z > 0.0;
            let steps = if is_front(&from) || is_front(&to) {
                1
            } else {
                a.len()
            };
            for (a, b) in a.windows(2).zip(b.windows(2)).take(steps) {
                let corners = [
                    (b[0], to.uv),
                    (a[0], from.uv),
                    (a[1], from.uv),
                    (b[1], to.uv),
                ];
                let corners = corners.map(|(point, uv)| Corner::new(point, uv));
                mesh.add_face(corners.into(), material);
            }
        }
    }

    /// A plate at the front of a belt.
    fn buckle(&self, belt: &Mesh) -> Mesh {
        let front = belt
            .points()
            .filter(|(_, p)| p.at.x.abs() < 0.02 && p.at.z > 0.0);
        let front: Vec<_> = front.map(|(_, p)| p.at).collect();
        let mut mesh = Mesh::new();
        if front.is_empty() {
            return mesh;
        }
        let [low, high] = [f32::min, f32::max].map(|pick| {
            let all = front.iter().map(|at| at.y);
            all.reduce(pick).unwrap_or_default()
        });
        let z = front
            .iter()
            .map(|at| at.z)
            .fold(f32::NEG_INFINITY, f32::max);
        let middle = Vec3::new(0.0, (low + high) * 0.5, z);
        let half = Vec3::new(0.026, (high - low) * 0.5 + 0.004, 0.006);
        add_box(&mut mesh, middle, half, Weights::of(self.bone("Hips")));
        mesh
    }

    fn glasses(&self, garment: &Garment, layer: u8) -> Vec<Done> {
        let head = Weights::of(self.bone("Head"));
        let eyes = ["LeftEye", "RightEye"].map(|name| self.at(name));
        let apart = eyes[0].distance(eyes[1]);
        // In front of the lashes and the brows.
        let front = |x: f32| {
            let near = self
                .people
                .mesh("body")
                .iter()
                .flatten()
                .map(|c| self.now[c[0] as usize]);
            let near = near.filter(|at| {
                (at.x.abs() - x.abs()).abs() < 0.016 && (at.y - eyes[0].y).abs() < apart * 0.35
            });
            near.map(|at| at.z).fold(f32::NEG_INFINITY, f32::max)
        };
        let z = front(eyes[0].x) + 0.006;
        let (wide, high) = (apart * 0.40, apart * 0.30);
        let ring = |eye: Vec3, share: f32| -> Vec<Vec3> {
            (0..24)
                .map(|n| {
                    let turn = n as f32 / 24.0 * std::f32::consts::TAU;
                    // Between round and square.
                    let soft = |n: f32| n.signum() * n.abs().powf(0.7);
                    let (x, y) = (soft(turn.cos()) * wide, soft(turn.sin()) * high);
                    // It goes around the face a bit.
                    let out = (eye.x + x).abs() / apart;
                    let back = (out - 0.3).max(0.0).powi(2) * 0.028;
                    Vec3::new(eye.x + x * share, eye.y + y * share, z - back)
                })
                .collect()
        };
        let mut frame = Mesh::new();
        let mut glass = Mesh::new();
        for eye in eyes {
            add_tube(&mut frame, &ring(eye, 1.0), true, |_| 0.0021, |_| head);
            let rim = ring(eye, 0.99);
            let points: Vec<PointId> = rim.iter().map(|at| glass.add_point(*at, head)).collect();
            let corners = points.iter().map(|p| Corner::new(*p, Vec2::ZERO));
            glass.add_face(corners.collect(), 0);
        }
        let inner = eyes[0].x - wide;
        let bridge = [-1.0_f32, -0.4, 0.4, 1.0].map(|x| {
            let up = 0.003 * (1.0 - x * x);
            Vec3::new(inner * x, eyes[0].y + high * 0.35 + up, z)
        });
        add_tube(&mut frame, &bridge, false, |_| 0.0019, |_| head);
        for side in [1.0, -1.0] {
            // Over the ears, which are behind the eyes.
            let outer = eyes[0].x + wide;
            let out = outer / apart;
            let from = z - (out - 0.3).max(0.0).powi(2) * 0.028;
            let y = eyes[0].y + high * 0.35;
            let ear = self.now[self.ear];
            let x = ear.x.abs() - 0.004;
            let arm = [
                Vec3::new(outer * side, y, from),
                Vec3::new((outer + 0.004).max(x) * side, y + 0.002, from - 0.015),
                Vec3::new(x * side, y + 0.004, ear.z + 0.01),
                Vec3::new(x * side, y - 0.016, ear.z - 0.022),
            ];
            add_tube(&mut frame, &arm, false, |_| 0.0019, |_| head);
        }
        let glass_material = Material {
            two_sided: true,
            color: Color {
                a: 0.22,
                ..Color::rgb(0.7, 0.8, 0.85) // design-lint: A thing in the scene has it.
            },
            ..Material::new("Lenses", Color::WHITE).rough(0.05)
        };
        let part = |mesh, material| Done {
            mesh,
            material,
            layer,
            hides: false,
        };
        vec![
            part(frame, garment.finish.material(garment.cut.name())),
            part(glass, glass_material),
        ]
    }

    fn worn(&self, worn: &crate::wear::Worn) -> Vec<Done> {
        let fitted = worn.fit(&self.body.mesh, &self.now);
        let own = worn.own();
        let parts = own.materials.iter().enumerate().map(|(at, material)| {
            let mut mesh = fitted.clone();
            let others = mesh.faces().filter(|(_, face)| face.material != at);
            let others: Vec<_> = others.map(|(id, _)| id).collect();
            for id in others {
                mesh.remove_face(id);
            }
            mesh.tidy();
            let mut material = material.clone();
            if let Some(finish) = worn.finish {
                let finish = finish.sane();
                material.color = finish.color;
                material.metallic = finish.metallic;
                material.roughness = finish.roughness;
            }
            Done {
                mesh,
                material,
                layer: if worn.hides_skin { 3 } else { 7 },
                hides: worn.hides_skin,
            }
        });
        parts.collect()
    }

    /// Eyes, lashes, brows and what is in a mouth.
    fn head(&self, person: &Person, real: Option<&Head>) -> Vec<Done> {
        let part = |mesh, material| Done {
            mesh,
            material,
            layer: 0,
            hides: false,
        };
        let mut done = Vec::new();
        let head = self.at("Head");
        let mut rings: [Mesh; 3] = Default::default();
        for name in ["LeftEye", "RightEye"] {
            let is_left = name == "LeftEye";
            let points = self.people.mesh("eyes").iter().flatten();
            let points = points.map(|c| self.now[c[0] as usize]);
            let points: Vec<Vec3> = points.filter(|at| (at.x > head.x) == is_left).collect();
            let low = points.iter().copied().reduce(Vec3::min).unwrap_or_default();
            let high = points.iter().copied().reduce(Vec3::max).unwrap_or_default();
            let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5);
            let size = half.x.min(half.y);
            // Looks ahead, not apart.
            let weights = Weights::of(self.bone(name));
            add_eye(&mut rings, middle.with_z(high.z - size), size, weights);
        }
        let [pupil, iris, white] = rings;
        let glossy = |name, color| Material::new(name, color).rough(0.12);
        if real.is_some() {
            let mut whole = white;
            whole.append(&iris, |_| 0);
            whole.append(&pupil, |_| 0);
            let material = Material {
                stuff: Stuff::Eye,
                maps: Maps {
                    color: Some(eye::picture(skin::linear(person.eyes))),
                    ..Maps::default()
                },
                ..Material::new("Eyes", Color::WHITE).rough(0.35)
            };
            done.push(part(whole, material));
        } else {
            done.push(part(white, glossy("Eyes", Color::rgb(0.93, 0.92, 0.90)))); // design-lint: A thing in the scene has it.
            done.push(part(iris, glossy("Irises", person.eyes)));
            let black = Color::rgb(0.02, 0.02, 0.02); // design-lint: A thing in the scene has it.
            done.push(part(pupil, glossy("Pupils", black)));
        }

        let whole = |name: &str| {
            let mut mesh = self.piece(name, |_| 1.0).mesh;
            mesh.shapes.retain(|shape| !shape.moves.is_empty());
            mesh
        };
        let lashes = Material {
            two_sided: true,
            ..Material::new("Lashes", Color::rgb(0.05, 0.04, 0.04)) // design-lint: A thing in the scene has it.
        };
        if let Some(head) = real {
            let hairs = strands::lashes(self.people, 1.0);
            done.push(part(self.single(head, &hairs, true), lashes));
        } else {
            done.push(part(whole("lashes"), lashes));
        }
        let mut teeth = whole("teeth");
        if real.is_some() {
            // Lips that are almost closed don't show them.
            teeth.shift(|_, _| Vec3::NEG_Z * 0.008);
        }
        done.push(part(
            teeth,
            Material {
                // Light goes through them as it does through skin, so they aren't gray.
                stuff: if real.is_some() {
                    Stuff::Skin
                } else {
                    Stuff::Plain
                },
                ..Material::new("Teeth", Color::rgb(0.93, 0.91, 0.86)).rough(0.3) // design-lint: A thing in the scene has it.
            },
        ));
        done.push(part(
            whole("tongue"),
            Material::new("Tongue", Color::rgb(0.65, 0.33, 0.32)).rough(0.4), // design-lint: A thing in the scene has it.
        ));
        done
    }

    /// Skin with blood under it. A picture that someone chose goes over that.
    fn real_skin(&self, person: &Person) -> Material {
        let mut material = Material {
            stuff: Stuff::Skin,
            ..skin::finish(person.skin.sane()).material("Skin")
        };
        let own = &person.skin_maps;
        if own.color.is_some() {
            material.color = person.skin.sane().color;
            material.maps = own.clone();
        } else {
            static MAPS: Kept<Maps> = Kept::new();
            let on_it = (person.skin, person.complexion, person.hair_color);
            let made = MAPS.get(&(on_it, person.hair, person.beard), || skin::maps(person));
            material.maps = (*made).clone();
            for (to, from) in material.maps.all_mut().into_iter().zip(own.all()) {
                if from.is_some() {
                    to.clone_from(from);
                }
            }
        }
        material
    }

    /// How large the head is, to that of the data.
    pub(super) fn head_size(&self) -> f32 {
        // From an ear to the top.
        let high = |all: &[Vec3]| {
            let top = all.iter().map(|at| at.y).fold(f32::NEG_INFINITY, f32::max);
            top - all[self.ear].y
        };
        high(&self.now) / high(&self.people.points)
    }

    /// Where on them a place beside the head of the data is.
    pub(super) fn beside(&self, head: &Head, at: Vec3) -> Option<Beside> {
        let spot = head.surface.nearest(at)?;
        let corners = head.surface.corners[spot.triangle];
        let shares = spot.shares.to_array();
        let near = [0, 1, 2].map(|n| (corners[n], shares[n]));
        let sum = |all: &[Vec3]| -> Vec3 {
            near.iter()
                .map(|(id, share)| all[id.0 as usize] * share)
                .sum()
        };
        let on = sum(&self.now);
        Some(Beside {
            at: on + (at - spot.at) * self.head_size(),
            out: sum(&self.body.normals),
            near,
        })
    }

    /// Hairs that each have their own surface, such as lashes. They go with the face.
    fn single(&self, head: &Head, hairs: &[strands::Lash], on_lids: bool) -> Mesh {
        let mut mesh = Mesh::new();
        mesh.shapes = self
            .faces
            .iter()
            .map(|(name, _)| ShapeKey {
                name: name.clone(),
                moves: BTreeMap::new(),
            })
            .collect();
        let bone = Weights::of(self.bone("Head"));
        for hair in hairs {
            let first = hair.line.first();
            let Some(first) = first.and_then(|at| self.beside(head, *at)) else {
                continue;
            };
            let Beside {
                at: from,
                out,
                near,
            } = first;
            let line = hair
                .line
                .iter()
                .map(|at| from + (*at - hair.line[0]) * self.head_size());
            let line: Vec<Vec3> = line.collect();
            let moves = self
                .faces
                .iter()
                .enumerate()
                .filter_map(|(shape, (_, moved))| {
                    let by = near
                        .iter()
                        .filter_map(|(id, share)| Some(*moved.get(&id.0)? * *share));
                    let by: Vec3 = by.sum();
                    // A lid that closes takes lashes down, and they point down then.
                    let closed = (-by.y / self.head_size() / 0.006).clamp(0.0, 1.0);
                    let down = if on_lids { closed * 1.45 } else { 0.0 };
                    (by.length_squared() > 1e-10).then_some((shape, by, down))
                });
            let moves: Vec<_> = moves.collect();
            strands::add_lash(
                &mut mesh,
                &line,
                hair.wide * self.head_size(),
                bone,
                out,
                &moves,
            );
        }
        mesh.shapes.retain(|shape| !shape.moves.is_empty());
        mesh
    }

    /// Strips of hair, where they are on them.
    fn strips(&self, head: &Head, strips: &[Strip], clothes: &Mesh, hair: Option<Hair>) -> Mesh {
        let mut mesh = Mesh::new();
        let bone = Weights::of(self.bone("Head"));
        let clothes = Surface::new(clothes, |_| true);
        for strip in strips {
            let line = strip.line.iter().filter_map(|(at, out)| {
                let Beside {
                    at: place, near, ..
                } = self.beside(head, *at)?;
                // What hangs down goes with the neck and the shoulders.
                let low = ((0.655 - at.y) / 0.10).clamp(0.0, 1.0) * 0.8;
                let own = near
                    .iter()
                    .map(|(id, share)| (&self.weights[id.0 as usize], share * low));
                let rest = Weights::mix(own.chain([(&bone, 1.0 - low)]));
                Some(Put {
                    at: place,
                    out: *out,
                    weights: hair.map_or(rest, |hair| self.swings(hair, *at, &rest)),
                })
            });
            let mut line: Vec<Put> = line.collect();
            // Where it goes into clothes, it can't be seen any more.
            let ends = line.windows(2).position(|two| {
                let way = two[1].at - two[0].at;
                let far = way.length();
                let is_low = two[0].at.y < self.at("Head").y;
                is_low && far > 0.0 && clothes.meets(two[0].at, way / far, far)
            });
            line.truncate(ends.map_or(line.len(), |at| at + 2));
            strands::add(&mut mesh, strip, &line);
        }
        mesh
    }

    /// Hair, brows and a beard made of strands.
    fn strands(&self, person: &Person, head: &Head, clothes: &Mesh) -> Vec<Done> {
        let finish = person.hair_color.sane();
        let part = |mesh: Mesh, material: Material| Done {
            mesh,
            material,
            layer: 8,
            hides: false,
        };
        let brows = self.single(head, &strands::brows(self.people), false);
        let tone = skin::brow_color(
            skin::linear(finish.color),
            skin::linear(person.skin.sane().color),
        );
        let [r, g, b] = tone.map(from_linear).to_array();
        let brow = Finish::new(r, g, b, 0.0, 0.6);
        let mut done = vec![part(brows, brow.material("Brows"))];
        let picture = strands::picture();
        let made_of = |name: &str| {
            let mut material = strands::material(name, finish);
            material.maps.color = Some(picture.clone());
            material
        };
        if let Some(beard) = person.beard {
            done.push(part(
                self.strips(head, &head.beard(beard), clothes, None),
                made_of("Beard"),
            ));
        }
        if let Some(hair) = person.hair {
            static STRIPS: Kept<Vec<Strip>> = Kept::new();
            let style = (hair, person.fringe, person.locks);
            let strips = STRIPS.get(&style, || head.comb(style.0, style.1, style.2));
            done.push(part(
                self.strips(head, &strips, clothes, Some(hair)),
                made_of("Hair"),
            ));
        }
        done
    }

    fn hair(&self, person: &Person) -> Vec<Done> {
        let finish = person.hair_color.sane();
        let part = |mesh: Mesh, name: &str| Done {
            mesh,
            material: finish.material(name),
            layer: 8,
            hides: false,
        };
        let mut done = Vec::new();
        let brows = self.grown(|place| brow(place.at), 1, |_, _| (0.0022, Vec3::ZERO));
        done.push(part(brows, "Brows"));
        if let Some(beard) = person.beard {
            let mesh = self.grown(|p| beard.covers(p.at), 2, |at, deep| beard.grows(at, deep));
            done.push(part(mesh, "Beard"));
        }
        let Some(hair) = person.hair else {
            return done;
        };
        let mut mesh = self.grown(|place| scalp(place.at), 1, |at, deep| hair.grows(at, deep));
        match hair {
            Hair::Bob | Hair::Long => {
                let low = if hair == Hair::Bob { 0.63 } else { 0.50 };
                let mut around = self.piece("hair", |Where { at, .. }| {
                    // Parted, with the face free.
                    let face = Vec3::new(at.x * 1.15, (at.y - 0.71).max(0.0) * 0.72, 0.0);
                    let free = if at.z > 0.045 {
                        face.length() - 0.062
                    } else {
                        1.0
                    };
                    (at.y - low).min(free)
                });
                let at = &around.at;
                around.mesh.relax(1, 0.5);
                let out = around.mesh.normals(&around.mesh.places());
                around.mesh.shift(|id, _| {
                    let at = at.get(id.0 as usize).copied().unwrap_or_default();
                    let locks = (at.x.atan2(at.z - 0.04) * 17.0).sin();
                    out[id.0 as usize] * (0.006 + 0.0035 * locks)
                });
                let ids: Vec<_> = around
                    .mesh
                    .points()
                    .map(|(id, p)| (id, p.weights))
                    .collect();
                for (id, rest) in ids {
                    if let Some(at) = at.get(id.0 as usize) {
                        let weights = self.swings(hair, *at, &rest);
                        around.mesh.set_weights(id, weights);
                    }
                }
                hem(&mut around.mesh, 0.008);
                mesh.append(&around.mesh, |_| 0);
            }
            Hair::Ponytail | Hair::Bun => self.tied(&mut mesh, hair == Hair::Bun),
            _ => {}
        }
        mesh.shapes.retain(|shape| !shape.moves.is_empty());
        done.push(part(mesh, "Hair"));
        done
    }

    /// What grows out of the skin where `field` isn't negative.
    fn grown(
        &self,
        field: impl Fn(Where) -> f32,
        finer: usize,
        grows: impl Fn(Vec3, f32) -> (f32, Vec3),
    ) -> Mesh {
        let Piece { mut mesh, at } = self.piece("body", &field);
        let mut at = at;
        for _ in 0..finer {
            mesh = finer_mesh(&mesh, &mut at, None);
        }
        let out = mesh.normals(&mesh.places());
        mesh.shift(|id, point| {
            let index = id.0 as usize;
            let deep = field(self.place(at[index], &point.weights));
            let (long, way) = grows(at[index], deep.max(0.0));
            (out[index] + way).normalize_or(out[index]) * long
        });
        hem(&mut mesh, 0.004);
        mesh.shapes.retain(|shape| !shape.moves.is_empty());
        mesh
    }

    /// A ponytail, or a bun.
    fn tied(&self, mesh: &mut Mesh, bun: bool) {
        // Where the head goes back the most.
        let body = self.people.mesh("body").iter().flatten();
        let target = Vec3::new(0.0, 0.785, -0.04);
        let far = |at: &usize| self.people.points[*at].distance_squared(target);
        let near = body.map(|c| c[0] as usize);
        let near = near.min_by(|a, b| far(a).total_cmp(&far(b)));
        let from = near.map_or(self.at("Head"), |at| self.now[at]);
        let on_data = near.map_or(target, |at| self.people.points[at]);
        let head = Weights::of(self.bone("Head"));
        let grown = self.at("Head").distance(self.at("Neck")) / 0.108;
        if bun {
            let middle = from + Vec3::new(0.0, 0.026, -0.022) * grown;
            let turns = (0..=10).map(|n| {
                let along = n as f32 / 10.0 * std::f32::consts::PI;
                middle + Vec3::new(0.0, 0.5, -0.866) * -along.cos() * 0.034 * grown
            });
            let turns: Vec<Vec3> = turns.collect();
            let wide = |along: f32| {
                let around = (along * 2.0 - 1.0).clamp(-0.999, 0.999);
                // As a ball is, from one end to the other.
                (1.0 - (around * std::f32::consts::FRAC_PI_2).sin().powi(2)).sqrt() * 0.038 * grown
            };
            add_tube(mesh, &turns, false, wide, |_| head);
            return;
        }
        let tail = [
            Vec3::new(0.0, 0.0, 0.02),
            Vec3::new(0.0, 0.02, -0.025),
            Vec3::new(0.0, 0.0, -0.065),
            Vec3::new(0.0, -0.06, -0.09),
            Vec3::new(0.0, -0.14, -0.095),
            Vec3::new(0.0, -0.22, -0.09),
            Vec3::new(0.0, -0.29, -0.092),
            Vec3::new(0.0, -0.33, -0.10),
        ];
        let moves = |along: f32| {
            let at = along * (tail.len() - 1) as f32;
            let first = (at as usize).min(tail.len() - 2);
            let by = tail[first].lerp(tail[first + 1], at - first as f32);
            self.swings(Hair::Ponytail, on_data + by, &head)
        };
        let line = tail.map(|by| from + by * grown);
        let wide = |along: f32| {
            let full = (along * 5.0).min(1.0) * (1.0 - along.powi(4));
            (0.010 + 0.022 * full * (1.0 - along * 0.35))
                * grown
                * if along > 0.99 { 0.2 } else { 1.0 }
        };
        add_tube(mesh, &line, false, wide, moves);
    }
}

/// Four faces for each. `at` says where points are in the data, and goes on for new ones. With
/// the way it faces at each point, it is bent between them.
fn finer_mesh(mesh: &Mesh, at: &mut Vec<Vec3>, round: Option<&[Vec3]>) -> Mesh {
    let mut fine = Mesh::new();
    let mut known: HashMap<Vec<PointId>, PointId> = HashMap::new();
    let mut places: Vec<Vec3> = Vec::new();
    fine.shapes = mesh
        .shapes
        .iter()
        .map(|shape| ShapeKey {
            name: shape.name.clone(),
            moves: BTreeMap::new(),
        })
        .collect();
    let mut middle = |fine: &mut Mesh, mut ids: Vec<PointId>| {
        ids.sort();
        if let Some(id) = known.get(&ids) {
            return *id;
        }
        let share = 1.0 / ids.len() as f32;
        let points: Vec<_> = ids.iter().filter_map(|id| mesh.point(*id)).collect();
        let weights = Weights::mix(points.iter().map(|p| (&p.weights, share)));
        let mut middle = points.iter().map(|p| p.at).sum::<Vec3>() * share;
        if let Some(normals) = round {
            // On the planes that each of the points faces from.
            let by = ids.iter().zip(&points).map(|(id, point)| {
                let out = normals[id.0 as usize];
                out * (point.at - middle).dot(out)
            });
            middle += by.sum::<Vec3>() * share * 0.7;
        }
        let id = fine.add_point(middle, weights);
        places.push(ids.iter().map(|id| at[id.0 as usize]).sum::<Vec3>() * share);
        for (from, to) in mesh.shapes.iter().zip(&mut fine.shapes) {
            let by = ids.iter().filter_map(|id| from.moves.get(id)).sum::<Vec3>() * share;
            if by != Vec3::ZERO {
                to.moves.insert(id, by);
            }
        }
        known.insert(ids, id);
        id
    };
    for (_, face) in mesh.faces() {
        let count = face.corners.len();
        let ids: Vec<PointId> = face.corners.iter().map(|c| c.point).collect();
        let uv = face.corners.iter().map(|c| c.uv).sum::<Vec2>() / count as f32;
        let centre = Corner::new(middle(&mut fine, ids.clone()), uv);
        for n in 0..count {
            let (next, last) = ((n + 1) % count, (n + count - 1) % count);
            let mut half = |other: usize| {
                let point = middle(&mut fine, vec![ids[n], ids[other]]);
                Corner::new(point, (face.corners[n].uv + face.corners[other].uv) * 0.5)
            };
            let (after, before) = (half(next), half(last));
            let own = Corner::new(middle(&mut fine, vec![ids[n]]), face.corners[n].uv);
            fine.add_face(vec![own, after, centre, before], face.material);
        }
    }
    *at = places;
    fine
}

fn add_box(mesh: &mut Mesh, middle: Vec3, half: Vec3, weights: Weights) {
    for axis in 0..3 {
        for side in [1.0, -1.0] {
            let mut out = Vec3::ZERO;
            out[axis] = side;
            let mut across = Vec3::ZERO;
            across[(axis + 1) % 3] = 1.0;
            let up = out.cross(across);
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let corners = corners.map(|(x, y)| {
                let at = middle + (out + across * x + up * y) * half;
                Corner::new(mesh.add_point(at, weights), Vec2::new(x, y) * 0.5 + 0.5)
            });
            mesh.add_face(corners.into(), 0);
        }
    }
}

/// A round one along `line`. `wide` and `weights` are for how far along it is, from 0 to 1.
fn add_tube(
    mesh: &mut Mesh,
    line: &[Vec3],
    closed: bool,
    wide: impl Fn(f32) -> f32,
    weights: impl Fn(f32) -> Weights,
) {
    const SIDES: usize = 10;
    let count = line.len();
    let mut rows: Vec<Vec<PointId>> = Vec::new();
    let mut side = Vec3::ZERO;
    for (at, middle) in line.iter().enumerate() {
        let (before, after) = if closed {
            (line[(at + count - 1) % count], line[(at + 1) % count])
        } else {
            (line[at.saturating_sub(1)], line[(at + 1).min(count - 1)])
        };
        let way = (after - before).normalize_or(Vec3::Y);
        // It keeps to the side it had, or it would be wrung.
        let had = if at == 0 {
            way.any_orthonormal_vector()
        } else {
            side
        };
        side = (had - way * had.dot(way)).normalize_or(way.any_orthonormal_vector());
        let along = at as f32 / (count - 1).max(1) as f32;
        let row = (0..SIDES).map(|n| {
            let turn = n as f32 / SIDES as f32 * std::f32::consts::TAU;
            let out = Quat::from_axis_angle(way, turn) * side;
            mesh.add_point(*middle + out * wide(along).max(1e-4), weights(along))
        });
        rows.push(row.collect());
    }
    let mut join = |a: &[PointId], b: &[PointId]| {
        for n in 0..SIDES {
            let next = (n + 1) % SIDES;
            let corners = [a[n], a[next], b[next], b[n]];
            mesh.add_face(corners.map(|p| Corner::new(p, Vec2::ZERO)).into(), 0);
        }
    };
    for rows in rows.windows(2) {
        join(&rows[0], &rows[1]);
    }
    if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
        if closed {
            join(last, first);
        } else {
            let end = |ids: &mut dyn Iterator<Item = &PointId>| -> Vec<Corner> {
                ids.map(|p| Corner::new(*p, Vec2::ZERO)).collect()
            };
            mesh.add_face(end(&mut first.iter().rev()), 0);
            mesh.add_face(end(&mut last.iter()), 0);
        }
    }
}

/// A ball that looks along +Z: its pupil, its iris and the white of it.
fn add_eye(rings: &mut [Mesh; 3], middle: Vec3, size: f32, weights: Weights) {
    // How far each ring is from the middle of the pupil, in degrees.
    const RINGS: [&[f32]; 3] = [
        &[0.0, 6.0, 12.5],
        &[12.5, 20.0, 29.0],
        &[29.0, 40.0, 60.0, 90.0, 130.0, 180.0],
    ];
    const SIDES: usize = 24;
    for (mesh, rings) in rings.iter_mut().zip(RINGS) {
        let rows = rings.iter().map(|degrees| {
            let turn = degrees.to_radians();
            let count = if *degrees == 0.0 || *degrees == 180.0 {
                1
            } else {
                SIDES
            };
            let row = (0..count).map(|n| {
                let around = n as f32 / SIDES as f32 * std::f32::consts::TAU;
                let out = Vec3::new(
                    around.cos() * turn.sin(),
                    around.sin() * turn.sin(),
                    turn.cos(),
                );
                let far = eye::off_middle(*degrees);
                let uv = Vec2::new(around.cos(), -around.sin()) * far + 0.5;
                (mesh.add_point(middle + out * size, weights), uv)
            });
            row.collect::<Vec<_>>()
        });
        let rows: Vec<Vec<(PointId, Vec2)>> = rows.collect();
        for rows in rows.windows(2) {
            for n in 0..SIDES {
                let next = (n + 1) % SIDES;
                let pick = |row: &[(PointId, Vec2)], n: usize| row[n % row.len()];
                let mut corners = vec![pick(&rows[0], n)];
                corners.extend((rows[1].len() > 1).then(|| pick(&rows[1], n)));
                corners.push(pick(&rows[1], next));
                corners.extend((rows[0].len() > 1).then(|| pick(&rows[0], next)));
                let corners = corners.into_iter().map(|(p, uv)| Corner::new(p, uv));
                mesh.add_face(corners.collect(), 0);
            }
        }
    }
}
