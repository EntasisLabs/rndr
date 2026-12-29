//! Makes the surface and the bones of a person.

use std::collections::{BTreeMap, HashMap};

use glam::{Quat, Vec2, Vec3};
use rndr_core::Color;

use super::Person;
use crate::character::Character;
use crate::hair::{brow, scalp, Hair};
use crate::material::{Finish, Material};
use crate::mesh::{Corner, Mesh, PointId, ShapeKey, Weights};
use crate::near::Surface;
use crate::people::{People, Quad};
use crate::rig::{BoneId, Rig};
use crate::wear::{Cut, Garment, Where};

/// The top and shorts that everyone has on under what they wear.
const PLAIN: Finish = Finish::cloth(0.23, 0.24, 0.27);
/// How far out from the skin clothes are looked for that cover it.
const OUT: f32 = 0.075;

/// Someone while they are made.
struct Maker {
    people: &'static People,
    /// Where all points of the data are for them.
    now: Vec<Vec3>,
    body: Body,
    rig: Rig,
    /// How each point is moved.
    weights: Vec<Weights>,
    /// Which bones are arms, down from the upper one.
    arms: Vec<bool>,
    /// What a tie lies on.
    shirt: Garment,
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

/// A part of a person, once it is made.
struct Done {
    mesh: Mesh,
    material: Material,
    /// What covers it is on a higher one.
    layer: u8,
    hides: bool,
}

pub(super) fn character(person: &Person) -> Character {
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
        done.extend(maker.garment(garment, *layer));
    }
    for worn in &person.worn {
        done.extend(maker.worn(worn));
    }

    // What nobody sees, and what would only come through when they move.
    let skin = Done {
        mesh: maker.piece("body", |_| 1.0).mesh,
        material: Material {
            maps: person.skin_maps.clone(),
            ..person.skin.sane().material("Skin")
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
        hide_under(&mut done[at].mesh, &over);
    }

    done.extend(maker.head(person));
    done.extend(maker.hair(person));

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
fn hide_under(mesh: &mut Mesh, over: &Mesh) {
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
    let mut inside = covered.clone();
    for (_, face) in mesh.faces() {
        if face.corners.iter().any(|c| !covered[&c.point]) {
            for corner in &face.corners {
                inside.insert(corner.point, false);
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
        let faces = people.faces.iter().map(|face| {
            let moved = people.shapes[face.shape].1.iter();
            let moved = moved.map(|(point, by)| (*point, *by * grown)).collect();
            (face.name.clone(), moved)
        });
        let shirts = [Cut::Shirt, Cut::Tee, Cut::Tank].into_iter();
        let mut shirts = shirts.filter_map(|cut| person.clothes.iter().find(|g| g.cut == cut));
        let shirt = shirts.next().cloned();
        let weights: Vec<Weights> = weights.collect();
        let mesh = people.whole("body", &now, |at| weights[at]);
        let body = Body {
            normals: mesh.normals(&now),
            surface: Surface::new(&mesh, |_| true),
            mesh,
        };
        Self {
            people,
            shirt: shirt.unwrap_or_else(|| Garment::new(Cut::Shirt, PLAIN)),
            weights,
            faces: faces.collect(),
            now,
            body,
            rig,
            arms,
        }
    }

    fn bone(&self, name: &str) -> BoneId {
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
        let Body {
            normals, surface, ..
        } = &self.body;
        let own = piece.mesh.normals(&piece.mesh.places());
        let at = &piece.at;
        // New points of a cut are after those of the data.
        piece.mesh.shift(|id, point| {
            let index = id.0 as usize;
            let far = off(at.get(index).copied().unwrap_or_default());
            let to = point.at + own[index] * far;
            let Some(spot) = surface.nearest(to) else {
                return to - point.at;
            };
            let corners = surface.corners[spot.triangle];
            let shares = corners.iter().zip(spot.shares.to_array());
            let out: Vec3 = shares.map(|(c, share)| normals[c.0 as usize] * share).sum();
            let out = out.normalize_or(own[index]);
            let is = (to - spot.at).dot(out);
            // As far as it should be at least, or it would come through.
            to + out * (far.min(0.02) - is).max(0.0) - point.at
        });
    }

    fn garment(&self, garment: &Garment, layer: u8) -> Vec<Done> {
        if garment.cut == Cut::Glasses {
            return self.glasses(garment, layer);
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
        let Piece { mut mesh, at } = piece;
        mesh.shapes.retain(|shape| !shape.moves.is_empty());
        let name = match (layer, garment.cut) {
            (0, Cut::Tank) => "Plain top",
            (0, _) => "Plain shorts",
            (_, cut) => cut.name(),
        };
        let material = Material {
            maps: garment.maps.clone(),
            // A collar shows its inside where it is folded.
            two_sided: matches!(garment.cut, Cut::Skirt | Cut::Shirt | Cut::Blazer),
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
            let ear = self.now[self.ear()];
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

    /// The point at the top of where the left ear begins.
    fn ear(&self) -> usize {
        let target = Vec3::new(0.072, 0.752, 0.062);
        let body = self.people.mesh("body").iter().flatten();
        let near = body.map(|corner| corner[0] as usize);
        let far = |at: &usize| self.people.points[*at].distance_squared(target);
        near.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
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
    fn head(&self, person: &Person) -> Vec<Done> {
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
        done.push(part(white, glossy("Eyes", Color::rgb(0.93, 0.92, 0.90)))); // design-lint: A thing in the scene has it.
        done.push(part(iris, glossy("Irises", person.eyes)));
        done.push(part(pupil, glossy("Pupils", Color::rgb(0.02, 0.02, 0.02)))); // design-lint: A thing in the scene has it.

        let whole = |name: &str| {
            let mut mesh = self.piece(name, |_| 1.0).mesh;
            mesh.shapes.retain(|shape| !shape.moves.is_empty());
            mesh
        };
        let lashes = Material {
            two_sided: true,
            ..Material::new("Lashes", Color::rgb(0.05, 0.04, 0.04)) // design-lint: A thing in the scene has it.
        };
        done.push(part(whole("lashes"), lashes));
        done.push(part(
            whole("teeth"),
            Material::new("Teeth", Color::rgb(0.93, 0.91, 0.86)).rough(0.3), // design-lint: A thing in the scene has it.
        ));
        done.push(part(
            whole("tongue"),
            Material::new("Tongue", Color::rgb(0.65, 0.33, 0.32)).rough(0.4), // design-lint: A thing in the scene has it.
        ));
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
            mesh = finer_mesh(&mesh, &mut at);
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
        let spine = Weights::of(self.bone("Spine2"));
        let neck = Weights::of(self.bone("Neck"));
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
        let tail = tail.map(|by| from + by * grown);
        let wide = |along: f32| {
            let full = (along * 5.0).min(1.0) * (1.0 - along.powi(4));
            (0.010 + 0.022 * full * (1.0 - along * 0.35))
                * grown
                * if along > 0.99 { 0.2 } else { 1.0 }
        };
        let moves = |along: f32| {
            // Its end hangs down the back.
            let low = (along * 1.4 - 0.4).clamp(0.0, 1.0) * 0.5;
            Weights::mix([(&head, 1.0 - low), (&neck, low * 0.5), (&spine, low * 0.5)])
        };
        add_tube(mesh, &tail, false, wide, moves);
    }
}

/// Four faces for each. `at` says where points are in the data, and goes on for new ones.
fn finer_mesh(mesh: &Mesh, at: &mut Vec<Vec3>) -> Mesh {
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
        let id = fine.add_point(points.iter().map(|p| p.at).sum::<Vec3>() * share, weights);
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
                mesh.add_point(middle + out * size, weights)
            });
            row.collect::<Vec<_>>()
        });
        let rows: Vec<Vec<PointId>> = rows.collect();
        for rows in rows.windows(2) {
            for n in 0..SIDES {
                let next = (n + 1) % SIDES;
                let pick = |row: &[PointId], n: usize| row[n % row.len()];
                let mut corners = vec![pick(&rows[0], n)];
                corners.extend((rows[1].len() > 1).then(|| pick(&rows[1], n)));
                corners.push(pick(&rows[1], next));
                corners.extend((rows[0].len() > 1).then(|| pick(&rows[0], next)));
                let corners = corners.into_iter().map(|p| Corner::new(p, Vec2::ZERO));
                mesh.add_face(corners.collect(), 0);
            }
        }
    }
}
