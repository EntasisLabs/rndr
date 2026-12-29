//! What people wear: clothes that are cut from the body, and things from files.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::build::Build;
use crate::character::Character;
use crate::material::{Finish, Maps};
use crate::mesh::{Mesh, Weights};
use crate::near::Surface;
use crate::people::People;

/// What kind of clothes something is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cut {
    /// A top without sleeves.
    Tank,
    /// A T-shirt, or anything like that with longer sleeves.
    Tee,
    /// A shirt with a collar.
    Shirt,
    /// A jacket that is open at the front, with a collar that stands.
    Jacket,
    /// The same with a hood that hangs down the back.
    Hoodie,
    /// The jacket of a suit.
    Blazer,
    /// A tight top with a collar that goes up the neck.
    Turtleneck,
    /// Trousers, or shorts when they aren't long.
    Trousers,
    /// Trousers that are tight all the way.
    Leggings,
    /// A skirt.
    Skirt,
    /// Low shoes with a pale sole.
    Shoes,
    /// Boots with a dark sole.
    Boots,
    /// Gloves.
    Gloves,
    /// A belt.
    Belt,
    /// A tie, for a shirt.
    Tie,
    /// Glasses.
    Glasses,
    /// Headphones that go over the ears.
    Headphones,
    /// A band that holds the hair back.
    Headband,
}

impl Cut {
    /// All of them.
    pub const ALL: [Self; 18] = [
        Self::Tank,
        Self::Tee,
        Self::Shirt,
        Self::Turtleneck,
        Self::Jacket,
        Self::Hoodie,
        Self::Blazer,
        Self::Trousers,
        Self::Leggings,
        Self::Skirt,
        Self::Shoes,
        Self::Boots,
        Self::Gloves,
        Self::Belt,
        Self::Tie,
        Self::Glasses,
        Self::Headphones,
        Self::Headband,
    ];

    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tank => "Tank top",
            Self::Tee => "T-shirt",
            Self::Shirt => "Shirt",
            Self::Jacket => "Jacket",
            Self::Hoodie => "Hooded jacket",
            Self::Blazer => "Blazer",
            Self::Turtleneck => "Turtleneck",
            Self::Trousers => "Trousers",
            Self::Leggings => "Leggings",
            Self::Skirt => "Skirt",
            Self::Shoes => "Shoes",
            Self::Boots => "Boots",
            Self::Gloves => "Gloves",
            Self::Belt => "Belt",
            Self::Tie => "Tie",
            Self::Glasses => "Glasses",
            Self::Headphones => "Headphones",
            Self::Headband => "Headband",
        }
    }

    /// How long its sleeves are at first, from 0 at the shoulder to 1 at the wrist. `None`
    /// has no sleeves.
    pub fn sleeves(self) -> Option<f32> {
        match self {
            Self::Tee => Some(0.33),
            Self::Shirt | Self::Turtleneck | Self::Jacket | Self::Hoodie | Self::Blazer => {
                Some(1.0)
            }
            _ => None,
        }
    }

    /// How long it is at first, from 0 to 1. `None` is always as long.
    pub fn length(self) -> Option<f32> {
        match self {
            Self::Tank | Self::Tee | Self::Shirt | Self::Turtleneck => Some(0.5),
            Self::Jacket | Self::Hoodie => Some(0.45),
            Self::Blazer => Some(0.8),
            Self::Trousers | Self::Leggings => Some(1.0),
            Self::Skirt => Some(0.45),
            Self::Boots => Some(0.5),
            Self::Gloves => Some(0.4),
            Self::Shoes
            | Self::Belt
            | Self::Tie
            | Self::Glasses
            | Self::Headphones
            | Self::Headband => None,
        }
    }

    /// How loose it is at first, from 0, tight, to 1. `None` is always as it is.
    pub fn loose(self) -> Option<f32> {
        match self {
            Self::Tank | Self::Shirt | Self::Blazer => Some(0.25),
            Self::Tee | Self::Trousers => Some(0.35),
            Self::Turtleneck => Some(0.0),
            Self::Jacket | Self::Hoodie => Some(0.45),
            Self::Skirt => Some(0.3),
            _ => None,
        }
    }

    /// What is worn over what.
    pub(crate) fn layer(self) -> u8 {
        match self {
            Self::Leggings => 1,
            // Loose trousers go over boots, and tight ones into them.
            Self::Tank
            | Self::Shirt
            | Self::Turtleneck
            | Self::Shoes
            | Self::Boots
            | Self::Gloves => 2,
            Self::Trousers | Self::Skirt => 3,
            Self::Belt => 4,
            Self::Tee | Self::Tie => 5,
            Self::Jacket | Self::Hoodie | Self::Blazer => 6,
            Self::Glasses | Self::Headphones | Self::Headband => 7,
        }
    }

    /// Whether what is right under it is never seen.
    pub(crate) fn hides(self) -> bool {
        !matches!(
            self,
            Self::Skirt
                | Self::Glasses
                | Self::Tie
                | Self::Belt
                | Self::Headphones
                | Self::Headband
        )
    }
}

/// Something to wear that is cut from the body of whoever has it on, so it always fits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Garment {
    /// What kind it is.
    pub cut: Cut,
    /// Its colour, and how it shines.
    pub finish: Finish,
    /// Pictures for it, laid out as MakeHuman has them for the body.
    #[serde(skip)]
    pub maps: Maps,
    /// How long the sleeves are, when it has any: from 0 at the shoulder to 1 at the wrist.
    pub sleeves: f32,
    /// How long it is, from 0 to 1.
    pub length: f32,
    /// How loose it is, from 0 to 1.
    pub loose: f32,
}

impl Garment {
    /// One as they usually are.
    pub fn new(cut: Cut, finish: Finish) -> Self {
        Self {
            cut,
            finish,
            maps: Maps::default(),
            sleeves: cut.sleeves().unwrap_or(0.0),
            length: cut.length().unwrap_or(0.0),
            loose: cut.loose().unwrap_or(0.0),
        }
    }
}

/// Something to wear that came from a file, such as hair, a beard or a suit. It goes along
/// when who wears it is built in another way, and when they move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Worn {
    /// What it is called.
    pub name: String,
    /// Whether to leave out the skin that it covers. That is right for clothes, and not for
    /// hair.
    pub hides_skin: bool,
    /// A colour for all of it, in place of what the file has.
    #[serde(default)]
    pub finish: Option<Finish>,
    /// Who it was made to fit.
    made_for: Build,
    #[serde(skip)]
    file: std::sync::Arc<Vec<u8>>,
    #[serde(skip)]
    own: std::sync::Arc<Character>,
}

impl Worn {
    /// Read a `.glb` or `.fbx` file of something that fits someone who is built like
    /// `made_for` and stands with their feet on 0, as [`Person::to_glb`] has them. Bones of
    /// its own aren't used: it goes along with the body.
    ///
    /// [`Person::to_glb`]: crate::Person::to_glb
    pub fn read(name: impl Into<String>, file: Vec<u8>, made_for: &Build) -> Result<Self, String> {
        let mut worn = Self {
            name: name.into(),
            hides_skin: false,
            finish: None,
            made_for: made_for.clone(),
            file: Default::default(),
            own: Default::default(),
        };
        worn.load(file)?;
        // What is mostly below the neck is something to put on.
        let points = made_for.points(People::get());
        let neck = points[754].y;
        let all = worn.own.mesh.points().count();
        let low = worn.own.mesh.points().filter(|(_, p)| p.at.y < neck);
        worn.hides_skin = low.count() * 2 > all;
        Ok(worn)
    }

    pub(crate) fn load(&mut self, file: Vec<u8>) -> Result<(), String> {
        let mut own = Character::read(file.clone())?;
        // A face that it has wouldn't know how to go along.
        own.mesh.shapes.clear();
        self.own = own.into();
        self.file = file.into();
        Ok(())
    }

    pub(crate) fn file(&self) -> &[u8] {
        &self.file
    }

    pub(crate) fn own(&self) -> &Character {
        &self.own
    }

    /// Its surface on a body that is now at `now`. Both have the same points.
    pub(crate) fn fit(&self, body: &Mesh, now: &[Vec3]) -> Mesh {
        let before = self.made_for.points(People::get());
        let mut then = body.clone();
        then.shift(|id, point| before[id.0 as usize] - point.at);
        let surface = Surface::new(&then, |_| true);
        let mut mesh = self.own.mesh.clone();
        let fitted: Vec<_> = mesh
            .points()
            .filter_map(|(id, point)| {
                let spot = surface.nearest(point.at)?;
                let corners = surface.corners[spot.triangle].map(|c| c.0 as usize);
                let [from, to] = [&before[..], now].map(|all| Frame::new(corners.map(|c| all[c])));
                let off = from.turn.transpose() * (point.at - spot.at);
                let shares = spot.shares.to_array();
                let on = corners.iter().zip(shares);
                let on: Vec3 = on.map(|(c, share)| now[*c] * share).sum();
                // It gets larger with what it is on, but no thicker than that.
                let at = on + to.turn * off * (to.size / from.size).clamp(0.5, 2.0);
                Some((id, at, surface.weights(body, &spot)))
            })
            .collect();
        let places: std::collections::HashMap<_, _> =
            fitted.iter().map(|(id, at, _)| (*id, *at)).collect();
        mesh.shift(|id, point| places.get(&id).map_or(Vec3::ZERO, |at| *at - point.at));
        for (id, _, weights) in fitted {
            mesh.set_weights(id, weights);
        }
        even_out(&mut mesh);
        mesh
    }
}

/// How a triangle is turned, and how large it is.
struct Frame {
    turn: glam::Mat3,
    size: f32,
}

impl Frame {
    fn new([a, b, c]: [Vec3; 3]) -> Self {
        let along = (b - a).normalize_or(Vec3::X);
        let out = (b - a).cross(c - a);
        let size = out.length().sqrt().max(1e-6);
        let out = out
            .try_normalize()
            .unwrap_or_else(|| along.any_orthonormal_vector());
        Self {
            turn: glam::Mat3::from_cols(along, out.cross(along), out),
            size,
        }
    }
}

/// Points beside each other can hang from quite different places of a body. So have the bones
/// move them more alike.
fn even_out(mesh: &mut Mesh) {
    crate::rig::smooth(mesh, |_| 0.5);
}

/// Where something is on the body of the data, whoever is made of it: every length is that
/// of the data, whose hips are near 0.
#[derive(Clone, Copy)]
pub(crate) struct Where {
    pub at: Vec3,
    /// How far down an arm: 0 at the shoulder, 1 at the elbow, 2 at the wrist and 3 at the
    /// knuckles. It is 0 for all that isn't an arm.
    pub arm: f32,
    /// Whether an arm moves it, from 0 to 1.
    pub is_arm: f32,
}

/// The joints of the left arm, down to the knuckles.
const ARM: [Vec3; 4] = [
    Vec3::new(0.168, 0.525, 0.015),
    Vec3::new(0.313, 0.349, 0.013),
    Vec3::new(0.431, 0.245, 0.176),
    Vec3::new(0.461, 0.189, 0.248),
];

fn ramp(from: f32, to: f32, at: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Where {
    /// `is_arm_bone` says whether a bone is one from the upper arm down.
    pub fn new(at: Vec3, weights: &Weights, is_arm_bone: impl Fn(u32) -> bool) -> Self {
        let shares = weights.shares().iter();
        let is_arm: f32 = shares
            .filter(|(bone, _)| is_arm_bone(bone.0))
            .map(|s| s.1)
            .sum();
        Self::with_arm(at, is_arm)
    }

    /// The same, when it is known how much of it arms move.
    pub fn with_arm(at: Vec3, is_arm: f32) -> Self {
        let side = at.with_x(at.x.abs());
        let mut arm = (f32::INFINITY, 0.0);
        for (n, ends) in ARM.windows(2).enumerate() {
            let way = ends[1] - ends[0];
            let along = ((side - ends[0]).dot(way) / way.length_squared()).clamp(0.0, 1.0);
            let far = side.distance(ends[0] + way * along);
            if far < arm.0 {
                arm = (far, n as f32 + along);
            }
        }
        Self {
            at,
            arm: arm.1 * ramp(0.15, 0.6, is_arm),
            is_arm,
        }
    }
}

/// A share that someone chose, or half when it is no number.
fn share(n: f32) -> f32 {
    if n.is_finite() {
        n.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// How far from the middle of the neck something is that goes around it.
fn neck(at: Vec3) -> f32 {
    let off = at - Vec3::new(0.0, 0.61, 0.025);
    Vec3::new(off.x, off.y * 0.8, off.z).length()
}

impl Garment {
    /// Where it is: not below 0. The field is about in metres.
    pub(crate) fn covers(&self, place: Where) -> f32 {
        let Where { at, arm, is_arm } = place;
        let length = share(self.length);
        let x = at.x.abs();
        // An arm hangs beside the hips, and is no part of them.
        let not_arm = (0.5 - is_arm) * 0.2;
        let sleeve = (self.sleeve_end() - arm) * 0.2;
        // Where it ends below.
        let hem = at.y - self.ends_at().unwrap_or(f32::NEG_INFINITY);
        // The head is far from the neck too.
        let off_neck = |far: f32| (neck(at) - far).min(0.6 - at.y);
        match self.cut {
            Cut::Tank => {
                let dip = 0.035 * ramp(0.04, 0.09, at.z);
                let top = off_neck(0.09 + dip);
                // Only above the armpits.
                let straps = (0.137 - x).max((0.40 - at.y) * 0.6);
                top.min(straps).min(hem).min((0.1 - arm) * 0.2)
            }
            Cut::Tee => off_neck(0.09).min(sleeve).min(hem),
            Cut::Shirt => off_neck(self.collar()).min(sleeve).min(hem),
            Cut::Turtleneck => {
                // Under the chin, and higher behind it.
                let top = 0.628 - at.y - 0.32 * at.z;
                top.min(sleeve).min(hem)
            }
            Cut::Jacket | Cut::Hoodie => {
                let open = if at.z > 0.0 { x - 0.045 } else { f32::MAX };
                off_neck(self.collar()).min(sleeve).min(hem).min(open)
            }
            Cut::Blazer => {
                // Closed at one button, and apart above and below it.
                let button = 0.2;
                let apart =
                    0.004 + 0.24 * (at.y - button).max(0.0) + 0.3 * (button - 0.05 - at.y).max(0.0);
                let open = if at.z > 0.0 { x - apart } else { f32::MAX };
                off_neck(self.collar()).min(sleeve).min(hem).min(open)
            }
            Cut::Trousers | Cut::Leggings => (0.165 - at.y).min(hem).min(not_arm),
            Cut::Skirt => hem.min(0.165 - at.y),
            Cut::Shoes => (-0.728 - at.y - 0.25 * (at.z - 0.02).max(0.0)).min(not_arm),
            Cut::Boots => (-0.70 + 0.36 * length - at.y).min(not_arm),
            Cut::Gloves => (arm - 1.97 + 0.5 * length) * 0.2,
            Cut::Belt => (0.158 - at.y).min(at.y - 0.122).min(not_arm),
            Cut::Tie => {
                let blade = (0.011 + 0.075 * (0.49 - at.y)).min(0.031);
                let blade = blade.min((at.y - 0.14) * 0.9);
                // The knot is wider at the top.
                let knot = 0.011 + 0.25 * (at.y - 0.49);
                let wide = if at.y > 0.49 { knot } else { blade };
                let front = if at.z > 0.0 { f32::MAX } else { -1.0 };
                (wide - x).min(front).min(off_neck(0.074))
            }
            Cut::Glasses | Cut::Headphones | Cut::Headband => -1.0,
        }
    }

    /// Where its sleeves end, as in [`Where::arm`].
    pub(crate) fn sleeve_end(&self) -> f32 {
        0.12 + share(self.sleeves) * 1.86
    }

    /// How high its hem is on the data, when it has one.
    pub(crate) fn ends_at(&self) -> Option<f32> {
        let (long, short) = match self.cut {
            Cut::Tank => (0.02, 0.22),
            Cut::Tee => (0.0, 0.24),
            Cut::Shirt | Cut::Turtleneck => (0.0, 0.2),
            Cut::Jacket | Cut::Hoodie => (-0.02, 0.24),
            Cut::Blazer => (-0.02, 0.12),
            Cut::Trousers | Cut::Leggings => (-0.755, -0.06),
            Cut::Skirt => (-0.70, -0.04),
            _ => return None,
        };
        Some(short + (long - short) * share(self.length))
    }

    /// How far from the middle of the neck its collar is.
    fn collar(&self) -> f32 {
        if self.cut == Cut::Blazer {
            0.079
        } else {
            0.073
        }
    }

    /// Whether a place at its rim is at the collar.
    pub(crate) fn is_collar(&self, at: Vec3) -> bool {
        (neck(at) - self.collar()).abs() < 0.004 && at.y > 0.45
    }

    /// How far off the body it is there, in metres.
    pub(crate) fn off(&self, at: Vec3) -> f32 {
        let loose = if self.loose.is_finite() {
            self.loose.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // It is tucked in there.
        let waist = ramp(0.24, 0.17, at.y);
        let under_hood = ramp(0.115, 0.075, neck(at));
        let layer = match self.cut {
            Cut::Leggings => 0.004,
            Cut::Gloves => 0.003,
            Cut::Tank | Cut::Shirt => 0.007 - 0.004 * waist,
            // Folded over at the neck.
            Cut::Turtleneck => {
                0.0055 - 0.0025 * waist + 0.004 * ramp(0.574, 0.582, at.y + 0.32 * at.z)
            }
            Cut::Trousers | Cut::Skirt => 0.009,
            Cut::Shoes => 0.009,
            Cut::Boots => 0.012,
            Cut::Belt => 0.02,
            // Over the trousers.
            Cut::Tee => 0.008 + 0.014 * waist,
            // Its hood goes over it there.
            Cut::Hoodie => 0.018 + 0.01 * waist - 0.012 * under_hood,
            Cut::Jacket | Cut::Blazer => 0.018 + 0.01 * waist,
            Cut::Tie | Cut::Glasses | Cut::Headphones | Cut::Headband => 0.0,
        };
        let more = match self.cut {
            // Wider toward the feet.
            Cut::Trousers => 0.02 + 0.03 * (-at.y / 0.7).clamp(0.0, 1.0),
            Cut::Skirt => 0.16 * ((0.16 - at.y) / 0.8).clamp(0.0, 1.0),
            Cut::Hoodie => 0.035 * (1.0 - under_hood),
            Cut::Jacket => 0.035,
            Cut::Tank | Cut::Shirt | Cut::Turtleneck => 0.03 * (1.0 - waist),
            _ => 0.03,
        };
        layer + more * loose
    }

    /// How often its folds of the body are smoothed out.
    pub(crate) fn relaxed(&self) -> usize {
        match self.cut {
            Cut::Leggings | Cut::Gloves => 1,
            Cut::Turtleneck => 3,
            Cut::Belt => 2,
            Cut::Tank => 8,
            Cut::Shoes | Cut::Boots => 6,
            Cut::Skirt => 3,
            // Heavy, so it hangs over what is under it.
            Cut::Jacket | Cut::Hoodie => 16 + (self.loose.clamp(0.0, 1.0) * 24.0) as usize,
            _ => 8 + (self.loose.clamp(0.0, 1.0) * 14.0) as usize,
        }
    }
}
