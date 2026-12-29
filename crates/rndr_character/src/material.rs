//! What surfaces look like.

use std::sync::Arc;

use rndr_core::Color;
use serde::{Deserialize, Serialize};

/// The file of a picture, a `.png` or `.jpg`. Several materials can share one.
#[derive(Clone, PartialEq)]
pub struct Picture(Arc<[u8]>);

impl Picture {
    /// Take the contents of a `.png` or `.jpg` file.
    pub fn new(file: Vec<u8>) -> Result<Self, String> {
        let is_known = file.starts_with(b"\x89PNG\r\n\x1a\n") || file.starts_with(b"\xFF\xD8\xFF");
        if is_known {
            Ok(Self(file.into()))
        } else {
            Err("it isn't a PNG or JPEG picture".into())
        }
    }

    /// The contents of the file.
    pub fn file(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn kind(&self) -> &'static str {
        if self.0.starts_with(b"\x89PNG") {
            "image/png"
        } else {
            "image/jpeg"
        }
    }

    pub(crate) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} bytes)", self.0.len())
    }
}

/// The pictures of a [`Material`]. What is `None` is the same all over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Maps {
    /// Its colour. [`Material::color`] goes over it.
    pub color: Option<Picture>,
    /// Small bumps, as a normal map with Y up.
    pub bumps: Option<Picture>,
    /// How rough it is in green, and how metallic in blue. Both are times what the
    /// material has.
    pub surface: Option<Picture>,
    /// How much light gets into its folds, in red.
    pub shade: Option<Picture>,
    /// Where it glows. [`Material::glow`] goes over it.
    pub glow: Option<Picture>,
}

impl Maps {
    /// Each of them.
    pub(crate) fn all(&self) -> [&Option<Picture>; 5] {
        let Self {
            color,
            bumps,
            surface,
            shade,
            glow,
        } = self;
        [color, bumps, surface, shade, glow]
    }

    pub(crate) fn all_mut(&mut self) -> [&mut Option<Picture>; 5] {
        let Self {
            color,
            bumps,
            surface,
            shade,
            glow,
        } = self;
        [color, bumps, surface, shade, glow]
    }
}

/// What light does in something, for a renderer that knows. Others show it by its colour and
/// how rough it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Stuff {
    /// It stays at the surface, as with plastic, metal and wood.
    #[default]
    Plain,
    /// It goes in a bit and comes out red.
    Skin,
    /// It goes along strands, which go down a picture.
    Hair,
    /// It is behind something clear and wet.
    Eye,
    /// Short fibres stand out from it.
    Cloth,
}

impl Stuff {
    /// All of them.
    pub const ALL: [Self; 5] = [Self::Plain, Self::Skin, Self::Hair, Self::Eye, Self::Cloth];

    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::Skin => "Skin",
            Self::Hair => "Hair",
            Self::Eye => "Eye",
            Self::Cloth => "Cloth",
        }
    }
}

/// Optional advanced PBR surface extensions exported via glTF 2.0 material
/// extensions (`KHR_materials_clearcoat`, `KHR_materials_sheen`,
/// `KHR_materials_anisotropy`) and `rndr_subsurface` extras.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PbrExtensions {
    /// Clearcoat layer intensity in `0.0..=1.0` (`KHR_materials_clearcoat`).
    pub clearcoat_factor: f32,
    /// Clearcoat layer roughness in `0.0..=1.0` (`KHR_materials_clearcoat`).
    pub clearcoat_roughness: f32,
    /// Linear RGB sheen color factor (`KHR_materials_sheen`).
    pub sheen_color: [f32; 3],
    /// Sheen layer roughness in `0.0..=1.0` (`KHR_materials_sheen`).
    pub sheen_roughness: f32,
    /// Anisotropy strength in `0.0..=1.0` (`KHR_materials_anisotropy`).
    pub anisotropy_strength: f32,
    /// Anisotropy direction rotation in radians (`KHR_materials_anisotropy`).
    pub anisotropy_rotation: f32,
    /// Subsurface scattering intensity in `0.0..=1.0` (`rndr_subsurface` extras).
    pub subsurface_strength: f32,
    /// Linear RGB subsurface scatter color (`rndr_subsurface` extras).
    pub subsurface_color: [f32; 3],
    /// Subsurface scatter distance in world meters (`rndr_subsurface` extras).
    pub subsurface_extent: f32,
}

impl Default for PbrExtensions {
    fn default() -> Self {
        Self {
            clearcoat_factor: 0.0,
            clearcoat_roughness: 0.0,
            sheen_color: [0.0, 0.0, 0.0],
            sheen_roughness: 0.0,
            anisotropy_strength: 0.0,
            anisotropy_rotation: 0.0,
            subsurface_strength: 0.0,
            subsurface_color: [0.0, 0.0, 0.0],
            subsurface_extent: 0.0,
        }
    }
}

impl PbrExtensions {
    /// Whether all extension parameters are at their default zero values.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `KHR_materials_clearcoat` is active (`clearcoat_factor > 0.0`).
    pub fn has_clearcoat(&self) -> bool {
        self.clearcoat_factor.is_finite() && self.clearcoat_factor > 0.0
    }

    /// Whether `KHR_materials_sheen` is active (any linear `sheen_color` channel `> 0.0`).
    pub fn has_sheen(&self) -> bool {
        self.sheen_color.iter().any(|&c| c.is_finite() && c > 0.0)
    }

    /// Whether `KHR_materials_anisotropy` is active (`anisotropy_strength > 0.0`).
    pub fn has_anisotropy(&self) -> bool {
        self.anisotropy_strength.is_finite() && self.anisotropy_strength > 0.0
    }

    /// Whether `rndr_subsurface` scattering is active (`subsurface_strength > 0.0`).
    pub fn has_subsurface(&self) -> bool {
        self.subsurface_strength.is_finite() && self.subsurface_strength > 0.0
    }
}

/// What a part of a character is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// What it is called.
    pub name: String,
    /// The colour of it. With an alpha below 1 it is seen through.
    pub color: Color,
    /// From 0, for all but metals, to 1.
    pub metallic: f32,
    /// From 0, for a mirror, to 1.
    pub roughness: f32,
    /// The colour of its own light. Black is none.
    pub glow: Color,
    /// Less of [`Maps::color`] than this is a hole, as between leaves. `None` has none.
    pub holes: Option<f32>,
    /// Whether it is seen from behind too.
    pub two_sided: bool,
    /// What light does in it.
    pub stuff: Stuff,
    /// Its pictures.
    pub maps: Maps,
    /// Advanced PBR extensions such as clearcoat, sheen, anisotropy, and subsurface scattering.
    pub extensions: PbrExtensions,
}

impl Material {
    /// Something rather dull of one colour.
    pub fn new(name: impl Into<String>, color: Color) -> Self {
        Self {
            name: name.into(),
            color,
            metallic: 0.0,
            roughness: 0.8,
            glow: Color::rgb(0.0, 0.0, 0.0), // design-lint: A thing in the scene has it.
            holes: None,
            two_sided: false,
            stuff: Stuff::Plain,
            maps: Maps::default(),
            extensions: PbrExtensions::default(),
        }
    }

    /// The same, but that smooth.
    pub(crate) fn rough(self, roughness: f32) -> Self {
        Self { roughness, ..self }
    }
}

/// A colour and how it shines, to give to a piece of clothing, hair or skin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f32; 5]", into = "[f32; 5]")]
pub struct Finish {
    /// The colour.
    pub color: Color,
    /// From 0, for all but metals, to 1.
    pub metallic: f32,
    /// From 0, for a mirror, to 1.
    pub roughness: f32,
}

impl Finish {
    /// Cloth of that colour.
    pub const fn cloth(red: f32, green: f32, blue: f32) -> Self {
        Self::new(red, green, blue, 0.0, 0.9)
    }

    /// Leather of that colour.
    pub const fn leather(red: f32, green: f32, blue: f32) -> Self {
        Self::new(red, green, blue, 0.0, 0.42)
    }

    /// Anything, by red, green, blue, how metallic and how rough it is.
    pub const fn new(r: f32, g: f32, b: f32, metallic: f32, roughness: f32) -> Self {
        Self {
            color: Color { r, g, b, a: 1.0 },
            metallic,
            roughness,
        }
    }

    pub(crate) fn sane(self) -> Self {
        let share = |n: f32| {
            if n.is_finite() {
                n.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        let Color { r, g, b, .. } = self.color;
        Self::new(
            share(r),
            share(g),
            share(b),
            share(self.metallic),
            share(self.roughness),
        )
    }

    pub(crate) fn material(self, name: impl Into<String>) -> Material {
        Material {
            metallic: self.metallic,
            roughness: self.roughness,
            ..Material::new(name, self.color)
        }
    }
}

impl From<[f32; 5]> for Finish {
    fn from([r, g, b, metallic, roughness]: [f32; 5]) -> Self {
        Self::new(r, g, b, metallic, roughness).sane()
    }
}

impl From<Finish> for [f32; 5] {
    fn from(finish: Finish) -> Self {
        let Color { r, g, b, .. } = finish.color;
        [r, g, b, finish.metallic, finish.roughness]
    }
}

pub(crate) fn to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn from_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}
