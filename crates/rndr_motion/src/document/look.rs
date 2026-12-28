//! What a scene looks like: its sky, and what each object is made of.

use super::*;

/// Which sky a [`Sky`] started as. That says what is in it besides its colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkyKind {
    /// Blue, with a few clouds.
    #[default]
    Day,
    /// The sun is low.
    Sunset,
    /// With stars and a moon.
    Night,
    /// Stars all round, and no ground.
    Space,
}

impl SkyKind {
    /// Every kind.
    pub const ALL: [Self; 4] = [Self::Day, Self::Sunset, Self::Night, Self::Space];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Sunset => "Sunset",
            Self::Night => "Night",
            Self::Space => "Space",
        }
    }

    /// The light that suits it.
    pub fn light(self) -> Light {
        let (angles, color, intensity, ambient, softness) = match self {
            Self::Day => ([-72.0, 46.0], [1.0, 0.94, 0.82], 1.0, 0.48, 0.03),
            Self::Sunset => ([32.0, 11.0], [1.0, 0.62, 0.34], 1.2, 0.5, 0.05),
            Self::Night => ([-60.0, 40.0], [0.62, 0.76, 1.0], 0.55, 0.32, 0.04),
            Self::Space => ([75.0, 35.0], [0.93, 0.95, 1.0], 1.0, 0.24, 0.01),
        };
        let [r, g, b] = color;
        let light = Light {
            color: Color::rgb(r, g, b), // design-lint: Reads a colour from a file or preset.
            intensity,
            ambient,
            softness,
            ..Light::default()
        };
        light.at_angles(angles)
    }
}

/// What is behind everything. Its sun stands where the [`Light`] comes from and has
/// its colour, and shapes in the shade are lit in the colours of the sky.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sky {
    /// What is in it.
    pub kind: SkyKind,
    /// Its colour overhead.
    #[serde(with = "color")]
    pub top: Color,
    /// Its colour at the horizon, which far things fade to.
    #[serde(with = "color")]
    pub horizon: Color,
    /// The colour of the ground, which goes on to the horizon. Space has none.
    #[serde(with = "color")]
    pub ground: Color,
    /// How soon things fade into the distance, from 0 for never to 1.
    #[serde(default)]
    pub fog: f32,
}

impl Default for Sky {
    fn default() -> Self {
        Self::new(SkyKind::Day)
    }
}

impl Sky {
    /// `kind` as it comes.
    pub fn new(kind: SkyKind) -> Self {
        let (top, horizon, ground, fog) = match kind {
            SkyKind::Day => (
                [0.16, 0.42, 0.80],
                [0.74, 0.86, 0.95],
                [0.47, 0.60, 0.40],
                0.25,
            ),
            SkyKind::Sunset => (
                [0.24, 0.24, 0.56],
                [1.0, 0.64, 0.44],
                [0.42, 0.40, 0.46],
                0.3,
            ),
            SkyKind::Night => (
                [0.03, 0.05, 0.14],
                [0.13, 0.20, 0.38],
                [0.20, 0.27, 0.33],
                0.25,
            ),
            SkyKind::Space => (
                [0.015, 0.015, 0.05],
                [0.03, 0.025, 0.09],
                [0.10, 0.10, 0.16],
                0.0,
            ),
        };
        let color = |[r, g, b]: [f32; 3]| Color::rgb(r, g, b); // design-lint: Reads a colour from a file or preset.
        Self {
            kind,
            top: color(top),
            horizon: color(horizon),
            ground: color(ground),
            fog,
        }
    }

    /// Whether its ground goes on to the horizon.
    pub fn has_ground(&self) -> bool {
        self.kind != SkyKind::Space
    }
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// What the surface of an [`Object`] is like, besides its colour. Each goes from 0
/// to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// How much light it gives off, in its own colour.
    pub glow: f32,
    /// How solid it is. At 0 it isn't seen.
    pub opacity: f32,
    /// How much it mirrors the light and the sky.
    pub shine: f32,
    /// How metallic the surface is, from 0 (dielectric) to 1 (conductor).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub metallic: f32,
    /// Microfacet roughness, from 0 (mirror) to 1 (matte). `None` derives from [`Self::shine`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    /// Clearcoat layer strength, from 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub clearcoat: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            glow: 0.0,
            opacity: 1.0,
            shine: 0.0,
            metallic: 0.0,
            roughness: None,
            clearcoat: 0.0,
        }
    }
}

impl Look {
    /// Microfacet roughness used for physically based shading, clamped to a stable range.
    pub fn effective_roughness(self) -> f32 {
        let raw = self
            .roughness
            .unwrap_or_else(|| (0.85 - 0.78 * self.shine).clamp(0.06, 0.95));
        raw.clamp(0.04, 1.0)
    }

    /// What something looks like in a game when nobody said.
    pub(super) fn of(role: Role) -> Self {
        match role {
            Role::Coin => Self {
                glow: 0.13,
                shine: 0.5,
                metallic: 0.85,
                roughness: Some(0.22),
                ..Self::default()
            },
            Role::Goal => Self {
                glow: 0.35,
                shine: 0.2,
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

impl Document {
    /// What is behind everything. Without one, nothing is.
    pub fn sky(&self) -> Option<Sky> {
        self.sky
    }

    /// The look someone gave an object, if anyone did. All bones of a model have
    /// that of the first, since they share a skin. Otherwise each object has its
    /// own, whatever it is attached to.
    pub fn look(&self, id: ObjectId) -> Option<Look> {
        self.object(self.looks_of(id))?.look
    }

    /// The look an object has when nobody gave it one: in a game its role can give
    /// it one, and elsewhere it is plain.
    pub fn first_look(&self, id: ObjectId, in_game: bool) -> Look {
        let role = if in_game { self.role(id) } else { Role::Solid };
        Look::of(role)
    }

    /// Whose look `id` has.
    fn looks_of(&self, id: ObjectId) -> ObjectId {
        let mut characters = self.characters.iter();
        let character = characters.find(|c| c.bones.contains(&id));
        character.map_or(id, |c| c.bones[0])
    }

    pub(super) fn set_look(&mut self, id: ObjectId, look: Option<Look>) -> Result<(), EditError> {
        look.as_ref().map_or(Ok(()), check_look)?;
        let id = self.looks_of(id);
        self.find(id)?.look = look;
        Ok(())
    }

    /// Change the sky to one as it comes. A light that nobody changed since the
    /// last one goes with it, and one that was only aimed keeps its direction.
    pub(super) fn pick_sky(&mut self, kind: Option<SkyKind>) {
        self.sky = kind.map(Sky::new);
        let new = kind.map_or(Light::default(), SkyKind::light);
        let first = || {
            let all = SkyKind::ALL.into_iter().map(SkyKind::light);
            all.chain([Light::default()])
        };
        let now = self.light;
        let aimed = |light: Light| Light {
            toward: now.toward,
            ..light
        };
        if first().any(|light| aimed(light) == now) {
            let toward = if first().any(|light| light.toward == now.toward) {
                new.toward
            } else {
                now.toward
            };
            self.light = Light { toward, ..new };
        }
    }

    /// The light that the document's sky came with, or the one without a sky.
    pub fn first_light(&self) -> Light {
        self.sky.map_or(Light::default(), |sky| sky.kind.light())
    }
}

pub(super) fn check_look(look: &Look) -> Result<(), EditError> {
    let fits = |v: f32| (0.0..=1.0).contains(&v);
    let all = fits(look.glow)
        && fits(look.opacity)
        && fits(look.shine)
        && fits(look.metallic)
        && fits(look.clearcoat)
        && look.roughness.is_none_or(fits);
    all.then_some(()).ok_or(EditError::Look)
}

pub(super) fn check_sky(sky: &Sky) -> Result<(), EditError> {
    if !(0.0..=1.0).contains(&sky.fog) {
        return Err(EditError::Fog);
    }
    [sky.top, sky.horizon, sky.ground]
        .into_iter()
        .try_for_each(check_color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    #[test]
    fn a_sky_and_looks_are_saved_and_undone_and_old_files_have_none() {
        let mut project = Project::default();
        let id = project.add(Object::cube("Lamp", Color::WHITE)).unwrap();
        let plain = project.document().clone();
        let text = plain.to_json();
        assert!(!text.contains("sky") && !text.contains("look"), "{text}");
        let old = Document::from_json(&text).unwrap();
        assert_eq!((old.sky(), old.look(id)), (None, None));

        project.edit(Edit::PickSky(Some(SkyKind::Sunset))).unwrap();
        let look = Look {
            glow: 0.5,
            opacity: 0.25,
            shine: 1.0,
            ..Look::default()
        };
        project.edit(Edit::SetLook(id, Some(look))).unwrap();
        let made = project.document().clone();
        assert_eq!(Document::from_json(&made.to_json()).unwrap(), made);
        let scene = made.scene(0.0, OrbitCamera::default());
        assert_eq!(scene.cubes[0].look, look);
        assert_eq!(scene.sky, Some(Sky::new(SkyKind::Sunset)));

        project.undo();
        project.undo();
        assert_eq!(project.document(), &plain, "each is one step");
    }

    #[test]
    fn the_light_goes_with_the_sky_until_someone_changes_it() {
        let mut project = Project::default();
        let pick = |project: &mut Project, kind| {
            project.edit(Edit::PickSky(kind)).unwrap();
            project.document().light()
        };
        for kind in SkyKind::ALL {
            assert_eq!(pick(&mut project, Some(kind)), kind.light());
        }
        let aimed = SkyKind::Space.light().at_angles([10.0, 20.0]);
        project.edit(Edit::SetLight(aimed)).unwrap();
        let day = pick(&mut project, Some(SkyKind::Day));
        assert_eq!(day.toward, aimed.toward);
        assert_eq!(day.color, SkyKind::Day.light().color);
        let own = Light {
            intensity: 0.123,
            ..day
        };
        project.edit(Edit::SetLight(own)).unwrap();
        assert_eq!(pick(&mut project, Some(SkyKind::Night)), own);
        assert_eq!(pick(&mut project, None), own);
    }

    #[test]
    fn numbers_that_make_no_sense_are_refused() {
        let mut project = Project::default();
        let id = project.add(Object::cube("Lamp", Color::WHITE)).unwrap();
        for bad in [-0.1, 1.1, f32::NAN] {
            let look = Look {
                glow: bad,
                ..Look::default()
            };
            let refused = project.edit(Edit::SetLook(id, Some(look)));
            assert_eq!(refused, Err(EditError::Look));
            let sky = Sky {
                fog: bad,
                ..Sky::default()
            };
            let refused = project.edit(Edit::SetSky(Some(sky)));
            assert_eq!(refused, Err(EditError::Fog));
        }
    }
}
