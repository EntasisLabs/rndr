//! Shadows of lamps, spots and glowing panels.
//!
//! A spot sees what is in its way in one square map, and a lamp in six around it. A map
//! is only drawn again when something in it has changed.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use glam::{Mat4, Vec3};
use rndr_render::{wgpu, EffectContext};

use crate::lights::{PackedLight, MAX_LOCAL_LIGHTS};
use crate::lod::{BoundingBox, Frustum};
use crate::scene::{Cube, LocalLight, LocalLightKind, Scene3d, Shape};
use crate::viewport::{bytes, is_gone, look_of, DEPTH, PASS_VIEW_FLOATS};

/// The most maps that all lights have together. It is enough for six lamps.
pub(crate) const MOST_VIEWS: usize = 36;
/// Texels to a side of a map.
const SIZE: u32 = 768;
/// How many layers are added at once when more are needed.
const MORE_LAYERS: usize = 6;
/// What is nearer to a lamp than this is in no map. `lamps.wgsl` has it too.
const NEAR: f32 = 0.04;
/// How much of a map is past the edge of what it is for, so that samples beside a place are
/// in the same map.
const MARGIN: f32 = 4.0 * 2.0 / SIZE as f32;
/// A spot that is wider to each side has maps all around, like a lamp.
const WIDEST_SPOT: f32 = 1.2;
/// Something that glows and is this near to a lamp is taken for the lamp itself.
const IN_LAMP: f32 = 0.25;
/// How much more important than the first light without shadows one has to be for its own
/// to be as dark as they get.
const SURE: f32 = 1.6;
/// `LampShadows` in `lamps.wgsl`.
pub(crate) const FLOATS: usize = MAX_LOCAL_LIGHTS * 4 + MOST_VIEWS * 20;

/// The maps that the lights of a scene need.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Plan {
    /// For each light as it is packed: its first view, how many it has, how strong its
    /// shadows are, and how many samples there are to each side.
    lamps: Vec<[f32; 4]>,
    /// What each map sees, and the place it is seen from.
    views: Vec<(Mat4, Vec3)>,
}

impl Plan {
    /// Whether no light has shadows.
    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    /// For `lights`, of which `packed` are drawn. The most important ones have shadows,
    /// and those of the last ones fade before others are more important.
    pub fn new(lights: &[LocalLight], packed: &[PackedLight]) -> Self {
        let mut plan = Self {
            lamps: vec![[0.0; 4]; packed.len()],
            views: Vec::new(),
        };
        let mut order: Vec<usize> = (0..packed.len())
            .filter(|slot| lights[packed[*slot].original_index].shadows)
            .collect();
        order.sort_by(|a, b| {
            let [a, b] = [a, b].map(|slot| &packed[*slot]);
            let first = b.importance.total_cmp(&a.importance);
            first.then(a.original_index.cmp(&b.original_index))
        });
        let mut views = Vec::new();
        let mut left_out = 0.0;
        let mut have = Vec::new();
        for slot in order {
            let kind = lights[packed[slot].original_index].kind;
            let around = views_of(&packed[slot], kind);
            if views.len() + around.len() > MOST_VIEWS {
                left_out = packed[slot].importance;
                break;
            }
            have.push((slot, views.len(), around.len()));
            views.extend(around);
        }
        for (slot, first, count) in have {
            let over = packed[slot].importance / left_out.max(f32::MIN_POSITIVE);
            let along = ((over - 1.0) / (SURE - 1.0)).clamp(0.0, 1.0);
            let strong = along * along * (3.0 - 2.0 * along);
            let kind = lights[packed[slot].original_index].kind;
            let wide = if matches!(kind, LocalLightKind::Area { .. }) {
                2.0
            } else {
                1.0
            };
            plan.lamps[slot] = [first as f32, count as f32, strong, wide];
        }
        plan.views = views;
        plan
    }
}

/// What the maps of a light see, in the order `lamp_side` in `lamps.wgsl` has them.
fn views_of(light: &PackedLight, kind: LocalLightKind) -> Vec<(Mat4, Vec3)> {
    let at = Vec3::from_slice(&light.data[0..3]);
    let far = light.data[3].max(NEAR * 2.0);
    let view = |ahead: Vec3, up: Vec3, half: f32| {
        let wide = 2.0 * (half.tan() / (1.0 - MARGIN)).atan();
        let seen = Mat4::perspective_rh(wide, 1.0, NEAR, far);
        (seen * Mat4::look_to_rh(at, ahead, up), at)
    };
    let quarter = std::f32::consts::FRAC_PI_4;
    let around = |x: Vec3, y: Vec3, z: Vec3| {
        [(z, y), (x, y), (-x, y), (y, z), (-y, z), (-z, y)]
            .map(|(ahead, up)| view(ahead, up, quarter))
    };
    match kind {
        LocalLightKind::Spot { outer_cone, .. } if outer_cone <= WIDEST_SPOT => {
            let ahead = Vec3::from_slice(&light.data[8..11]);
            let half = light.data[15].clamp(-1.0, 1.0).acos().max(0.01);
            vec![view(ahead, ahead.any_orthonormal_vector(), half)]
        }
        LocalLightKind::Area { .. } => {
            let [x, y, z] = [8, 12, 16].map(|from| Vec3::from_slice(&light.data[from..from + 3]));
            // It shines to one side only.
            around(x, y, z)[..5].to_vec()
        }
        _ => around(Vec3::X, Vec3::Y, Vec3::Z).to_vec(),
    }
}

/// Something that can be in the way of light.
pub(crate) struct Caster {
    pub what: Casts,
    bounds: BoundingBox,
    /// Different when it would look different in a map.
    looks: u64,
}

/// What a [`Caster`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Casts {
    /// The shape of this number.
    Cube(usize),
    /// The model of this number, without those that miss a bone.
    Skin(usize),
    Terrain,
}

/// Everything in `scene` that light doesn't get through. `terrain` is different when the
/// terrain is.
pub(crate) fn casters(scene: &Scene3d, terrain: u64) -> Vec<Caster> {
    let hash = |add: &dyn Fn(&mut DefaultHasher)| {
        let mut hasher = DefaultHasher::new();
        add(&mut hasher);
        hasher.finish()
    };
    let add_place = |at: &Mat4, to: &mut DefaultHasher| {
        at.to_cols_array().map(f32::to_bits).hash(to);
    };
    let mut all = Vec::new();
    for (number, cube) in scene.cubes.iter().enumerate() {
        if cube.shape == Shape::Bone || is_gone(cube.look) {
            continue;
        }
        let model = cube.model();
        let corners = (0..8).map(|corner| {
            let side = |bit: u32| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
            model.transform_point3(Vec3::new(side(0), side(1), side(2)))
        });
        let looks = hash(&|to| {
            0u8.hash(to);
            add_place(&model, to);
            look_of(cube.look)[0].to_bits().hash(to);
            std::mem::discriminant(&cube.shape).hash(to);
            if let Shape::Made(form) = &cube.shape {
                std::sync::Arc::as_ptr(form).hash(to);
            }
        });
        all.extend(caster(Casts::Cube(number), corners, looks));
    }
    let mut number = 0;
    for skin in &scene.skins {
        let Some(boxes) = skin.boxes(&scene.cubes) else {
            continue;
        };
        let whole = skin.bones.first().and_then(|at| scene.cubes.get(*at));
        let look = whole.map_or_else(Default::default, |cube| cube.look);
        if !is_gone(look) {
            let looks = hash(&|to| {
                1u8.hash(to);
                boxes.iter().for_each(|at| add_place(at, to));
                skin.morphs.iter().for_each(|m| m.to_bits().hash(to));
                look_of(look)[0].to_bits().hash(to);
                std::sync::Arc::as_ptr(&skin.model).hash(to);
            });
            let corners = skin.model.corners(&boxes, &skin.morphs);
            all.extend(caster(Casts::Skin(number), corners, looks));
        }
        number += 1;
    }
    if let Some(ground) = &scene.terrain {
        let (low, high) = ground.bounds();
        let wind = ground.foliage.as_ref();
        let wind = wind.map(|own| [own.wind_time, own.wind_strength].map(f32::to_bits));
        // Leaves stand on it.
        let tall = ground.foliage.as_ref().map_or(0.0, |own| own.blade_height);
        let looks = hash(&|to| (2u8, terrain, wind).hash(to));
        let corners = [low, high + Vec3::Y * tall * 2.0].into_iter();
        all.extend(caster(Casts::Terrain, corners, looks));
    }
    all
}

fn caster(what: Casts, points: impl Iterator<Item = Vec3>, looks: u64) -> Option<Caster> {
    let empty = [Vec3::INFINITY, Vec3::NEG_INFINITY];
    let [min, max] = points.fold(empty, |[low, high], at| [low.min(at), high.max(at)]);
    (max - min).is_finite().then_some(Caster {
        what,
        bounds: BoundingBox { min, max },
        looks,
    })
}

/// Whether `cube` is the lamp that shines from `at`, or something solid that it is in.
fn holds_lamp(cube: &Cube, at: Vec3) -> bool {
    let near = cube.model().inverse().transform_point3(at).abs() - Vec3::splat(0.5);
    let apart = (near.max(Vec3::ZERO) * cube.scale.abs()).length();
    let is_solid = !matches!(cube.shape, Shape::Made(_) | Shape::Plane);
    match cube.look.glow > 0.0 {
        true => apart <= IN_LAMP,
        // A shape that someone made may be a room or a shade.
        false => is_solid && apart <= 1e-3,
    }
}

/// A map that has to be drawn.
pub(crate) struct Task {
    pub layer: usize,
    pub what: Vec<Casts>,
}

/// The maps, and what is in them.
pub(crate) struct LampMaps {
    uniform: wgpu::Buffer,
    all: wgpu::TextureView,
    layers: Vec<Layer>,
    layout: wgpu::BindGroupLayout,
}

struct Layer {
    view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    /// What it was drawn from.
    has: Option<u64>,
}

impl LampMaps {
    /// `layout` is for the uniform of a pass that draws depth.
    pub fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let uniform = uniform(device, FLOATS);
        // There has to be something to bind.
        let (all, _) = maps(device, 1, 2);
        Self {
            uniform,
            all,
            layers: Vec::new(),
            layout: layout.clone(),
        }
    }

    /// All maps, for `lamp_maps` in `lamps.wgsl`.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.all
    }

    /// For `lamp_shadows` in `lamps.wgsl`.
    pub fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform
    }

    /// Where to draw a layer, and the group to draw it with.
    pub fn target(&self, layer: usize) -> (&wgpu::TextureView, &wgpu::BindGroup) {
        (&self.layers[layer].view, &self.layers[layer].bind)
    }

    /// Get ready for `plan`, and say which maps have to be drawn.
    pub fn prepare(
        &mut self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        plan: &Plan,
        casters: &[Caster],
    ) -> Vec<Task> {
        let wanted: Vec<Option<(u64, Vec<Casts>)>> = plan
            .views
            .iter()
            .map(|view| seen(scene, *view, casters))
            .collect();
        let count = wanted.iter().flatten().count();
        if count > self.layers.len() {
            let count = count.next_multiple_of(MORE_LAYERS).min(MOST_VIEWS);
            self.grow(cx.device, count);
        }
        let has: Vec<Option<u64>> = self.layers.iter().map(|layer| layer.has).collect();
        let keys = wanted.iter().map(|w| w.as_ref().map(|(key, _)| *key));
        let places = places(&has, &keys.collect::<Vec<_>>());
        cx.write_buffer(&self.uniform, 0, &bytes(&floats(plan, &places)));
        // What isn't seen now isn't kept: a shape could be made anew where an old one was.
        self.layers.iter_mut().for_each(|layer| layer.has = None);
        let mut tasks = Vec::new();
        for ((place, want), (matrix, from)) in places.iter().zip(wanted).zip(&plan.views) {
            let (Some(at), Some((key, what))) = (*place, want) else {
                continue;
            };
            let layer = &mut self.layers[at];
            layer.has = Some(key);
            if has[at] != Some(key) {
                let mut data = matrix.to_cols_array().to_vec();
                data.extend(from.extend(0.0).to_array());
                cx.write_buffer(&layer.uniform, 0, &bytes(&data));
                tasks.push(Task { layer: at, what });
            }
        }
        tasks
    }

    fn grow(&mut self, device: &wgpu::Device, count: usize) {
        let size = SIZE.min(device.limits().max_texture_dimension_2d);
        let (all, layers) = maps(device, size, count as u32);
        self.all = all;
        let layers = layers.into_iter().map(|view| {
            let uniform = uniform(device, PASS_VIEW_FLOATS);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion-lamp-view"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                }],
            });
            Layer {
                view,
                uniform,
                bind,
                has: None,
            }
        });
        self.layers = layers.collect();
    }
}

/// What is in a map, and a number that differs when that does. `None` when it is empty.
fn seen(scene: &Scene3d, view: (Mat4, Vec3), casters: &[Caster]) -> Option<(u64, Vec<Casts>)> {
    let (matrix, from) = view;
    let reach = Frustum::from_view_projection(matrix);
    let mut hasher = DefaultHasher::new();
    matrix.to_cols_array().map(f32::to_bits).hash(&mut hasher);
    let mut what = Vec::new();
    for caster in casters {
        let is_lamp = match caster.what {
            Casts::Cube(number) => holds_lamp(&scene.cubes[number], from),
            _ => false,
        };
        if !is_lamp && reach.intersects_box(caster.bounds) {
            caster.looks.hash(&mut hasher);
            what.push(caster.what);
        }
    }
    (!what.is_empty()).then(|| (hasher.finish(), what))
}

/// The layer for each of `keys`. One that `has` the same already is used again.
fn places(has: &[Option<u64>], keys: &[Option<u64>]) -> Vec<Option<usize>> {
    let mut free: Vec<bool> = vec![true; has.len()];
    let mut places = vec![None; keys.len()];
    for again in [true, false] {
        for (place, key) in places.iter_mut().zip(keys) {
            if key.is_none() || place.is_some() {
                continue;
            }
            let fits = |at: &usize| free[*at] && (!again || has[*at] == *key);
            *place = (0..has.len()).find(fits);
            if let Some(at) = *place {
                free[at] = false;
            }
        }
    }
    places
}

/// `LampShadows` in `lamps.wgsl`.
fn floats(plan: &Plan, places: &[Option<usize>]) -> Vec<f32> {
    let mut out = vec![0.0; FLOATS];
    for (lamp, to) in plan.lamps.iter().zip(out.as_chunks_mut::<4>().0) {
        *to = *lamp;
    }
    let views = out[MAX_LOCAL_LIGHTS * 4..].as_chunks_mut::<20>().0;
    for (((matrix, _), place), to) in plan.views.iter().zip(places).zip(views) {
        to[..16].copy_from_slice(&matrix.to_cols_array());
        to[16] = place.map_or(-1.0, |layer| layer as f32);
    }
    out
}

fn uniform(device: &wgpu::Device, floats: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("motion-lamps"),
        size: (floats * 4) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// So many square maps, as one and each on its own.
fn maps(
    device: &wgpu::Device,
    size: u32,
    count: u32,
) -> (wgpu::TextureView, Vec<wgpu::TextureView>) {
    let maps = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-lamp-maps"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: count,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = |dimension, from, count| {
        maps.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-lamp-maps"),
            dimension: Some(dimension),
            base_array_layer: from,
            array_layer_count: Some(count),
            ..Default::default()
        })
    };
    let each = (0..count).map(|at| view(wgpu::TextureViewDimension::D2, at, 1));
    let each = each.collect();
    (view(wgpu::TextureViewDimension::D2Array, 0, count), each)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::choose_lights;
    use rndr_core::Color;

    fn lamp(x: f32, intensity: f32) -> LocalLight {
        LocalLight::point(Vec3::X * x, Color::WHITE, intensity, 10.0)
    }

    fn plan(lights: &[LocalLight]) -> Plan {
        Plan::new(lights, &choose_lights(lights, Vec3::ZERO))
    }

    #[test]
    fn a_place_is_in_the_view_of_its_side() {
        let lights = [
            lamp(1.0, 5.0),
            LocalLight::area(Vec3::Y, Vec3::X, Vec3::Z, 1.0, 1.0, Color::WHITE, 5.0, 10.0),
            LocalLight::spot(Vec3::ZERO, Vec3::Z, Color::WHITE, 5.0, 10.0, 0.2, 0.4),
        ];
        let plan = plan(&lights);
        let counts: Vec<f32> = plan.lamps.iter().map(|lamp| lamp[1]).collect();
        assert_eq!(counts, [6.0, 5.0, 1.0]);
        assert_eq!(plan.views.len(), 12);
        let sees = |lamp: usize, side: usize, at: Vec3| {
            let first = plan.lamps[lamp][0] as usize;
            let seen = plan.views[first + side].0 * at.extend(1.0);
            seen.w > NEAR && seen.truncate().truncate().abs().max_element() <= seen.w
        };
        let sides = [
            Vec3::Z,
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::NEG_Z,
        ];
        for (side, ahead) in sides.into_iter().enumerate() {
            for (view, _) in sides.iter().enumerate() {
                let at = Vec3::X + ahead * 3.0;
                assert_eq!(sees(0, view, at), view == side, "{at} in {view}");
            }
        }
        // Its light goes the way that `right` and `up` say, which is down.
        assert!(sees(1, 0, Vec3::NEG_Y) && sees(2, 0, Vec3::Z * 3.0));
        assert!(!sees(2, 0, Vec3::new(3.0, 0.0, 3.0)));
    }

    #[test]
    fn the_last_shadows_fade_before_others_are_more_important() {
        // Eight lamps in a row, and room for six.
        let mut before: Option<Vec<f32>> = None;
        for step in 0..400 {
            let from = step as f32 * 0.02;
            let lights: Vec<_> = (0..8).map(|n| lamp(n as f32 * 3.0 - from, 5.0)).collect();
            let plan = plan(&lights);
            assert_eq!(plan.views.len(), MOST_VIEWS);
            let strong: Vec<f32> = plan.lamps.iter().map(|lamp| lamp[2]).collect();
            assert!(strong.iter().filter(|s| **s == 1.0).count() >= 3);
            if let Some(before) = before {
                for (a, b) in before.iter().zip(&strong) {
                    assert!((a - b).abs() < 0.1, "{before:?} {strong:?}");
                }
            }
            before = Some(strong);
        }
        // With room for all of them, none fade.
        let all = plan(&[
            lamp(1.0, 5.0),
            lamp(9.0, 0.1).without_shadows(),
            lamp(9.0, 0.1),
        ]);
        let strong: Vec<f32> = all.lamps.iter().map(|lamp| lamp[2]).collect();
        assert_eq!(strong, [1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_map_is_only_drawn_again_when_it_changed() {
        let has = [Some(1), Some(2), None, Some(4)];
        let found = places(&has, &[Some(4), None, Some(9), Some(2), Some(7)]);
        assert_eq!(found, [Some(3), None, Some(0), Some(1), Some(2)]);

        let cube = |x| Cube {
            position: Vec3::X * x,
            ..Cube::default()
        };
        let mut scene = Scene3d {
            cubes: vec![cube(3.0), cube(-3.0)],
            ..Scene3d::default()
        };
        let plan = plan(&[lamp(0.0, 5.0)]);
        let look = |scene: &Scene3d| -> Vec<_> {
            let casters = casters(scene, 0);
            let views = plan.views.iter();
            views.map(|view| seen(scene, *view, &casters)).collect()
        };
        let before = look(&scene);
        let in_way: Vec<_> = before.iter().map(Option::is_some).collect();
        assert_eq!(in_way, [false, true, true, false, false, false]);
        scene.cubes[1].rotation = glam::Quat::from_rotation_y(0.3);
        scene.cubes[0].color = Color::BLACK;
        let after = look(&scene);
        assert_eq!(before[1], after[1]);
        assert!(before[2] != after[2]);
    }
}
