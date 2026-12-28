//! The sky, and what the selected object is made of, in the inspector.

use rndr_core::Color;
use rndr_kit::{view, View};
use rndr_motion::{Edit, Look, Object, ObjectId, Role, Sky, SkyKind};

use crate::editor::{write_color, Act, Drag, Editor, Field};
use crate::pieces::read_color;
use crate::style;

/// Something about the looks of a scene that goes from 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookNumber {
    /// [`Look::glow`] of the selected object.
    Glow,
    /// How far from [solid](Look::opacity) the selected object is.
    SeeThrough,
    /// [`Look::shine`] of the selected object.
    Shine,
    /// [`Look::metallic`] of the selected object.
    Metallic,
    /// [`Look::effective_roughness`] of the selected object.
    Roughness,
    /// [`Look::clearcoat`] of the selected object.
    Clearcoat,
    /// [`Sky::fog`].
    Fog,
}

/// A colour of the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkyColor {
    /// [`Sky::top`].
    Top,
    /// [`Sky::horizon`].
    Horizon,
    /// [`Sky::ground`].
    Ground,
}

const LOOK: [(&str, LookNumber); 6] = [
    ("Glow", LookNumber::Glow),
    ("See-through", LookNumber::SeeThrough),
    ("Shine", LookNumber::Shine),
    ("Metallic", LookNumber::Metallic),
    ("Roughness", LookNumber::Roughness),
    ("Clearcoat", LookNumber::Clearcoat),
];
const COLORS: [(&str, SkyColor); 3] = [
    ("Sky color", SkyColor::Top),
    ("Horizon color", SkyColor::Horizon),
    ("Ground color", SkyColor::Ground),
];

impl SkyColor {
    fn of(self, sky: &mut Sky) -> &mut Color {
        match self {
            Self::Top => &mut sky.top,
            Self::Horizon => &mut sky.horizon,
            Self::Ground => &mut sky.ground,
        }
    }
}

impl Editor {
    /// What the selected object looks like when it is played.
    fn look(&self) -> Look {
        let id = self.object().map(Object::id);
        id.map_or_else(Look::default, |id| self.look_of(id))
    }

    fn look_of(&self, id: ObjectId) -> Look {
        let document = self.document();
        let own = document.look(id);
        own.unwrap_or_else(|| document.first_look(id, true))
    }

    /// From 0 to 1.
    fn amount(&self, which: LookNumber) -> f32 {
        let look = self.look();
        match which {
            LookNumber::Glow => look.glow,
            LookNumber::SeeThrough => 1.0 - look.opacity,
            LookNumber::Shine => look.shine,
            LookNumber::Metallic => look.metallic,
            LookNumber::Roughness => look.effective_roughness(),
            LookNumber::Clearcoat => look.clearcoat,
            LookNumber::Fog => self.document().sky().map_or(0.0, |sky| sky.fog),
        }
    }

    pub(crate) fn percent(&self, which: LookNumber) -> f32 {
        (self.amount(which) * 1000.0).round() / 10.0
    }

    pub(crate) fn sky_color(&self, which: SkyColor) -> String {
        let sky = self.document().sky();
        sky.map_or_else(String::new, |mut sky| write_color(*which.of(&mut sky)))
    }

    /// The change that makes `which` this much, from 0 to 1.
    fn look_edit(&self, which: LookNumber, amount: f32) -> Option<Edit> {
        if which == LookNumber::Fog {
            let sky = self.document().sky()?;
            return Some(Edit::SetSky(Some(Sky { fog: amount, ..sky })));
        }
        // Each that is selected keeps what else it looks like.
        let edit = |id| {
            let mut look = self.look_of(id);
            match which {
                LookNumber::Glow => look.glow = amount,
                LookNumber::SeeThrough => look.opacity = 1.0 - amount,
                LookNumber::Shine | LookNumber::Fog => look.shine = amount,
                LookNumber::Metallic => look.metallic = amount,
                LookNumber::Roughness => look.roughness = Some(amount),
                LookNumber::Clearcoat => look.clearcoat = amount,
            }
            Edit::SetLook(id, Some(look))
        };
        let mut edits: Vec<Edit> = self.selection().into_iter().map(edit).collect();
        match edits.len() {
            0 | 1 => edits.pop(),
            _ => Some(Edit::All(edits)),
        }
    }

    /// What typing a percentage asks for.
    pub(crate) fn read_look(&self, which: LookNumber, text: &str) -> Option<Edit> {
        let typed: f32 = text.trim_end_matches('%').trim().parse().ok()?;
        self.look_edit(which, typed / 100.0)
    }

    pub(crate) fn read_sky(&self, which: SkyColor, text: &str) -> Option<Edit> {
        let mut sky = self.document().sky()?;
        *which.of(&mut sky) = read_color(text)?;
        Some(Edit::SetSky(Some(sky)))
    }

    /// A slider was dragged to `amount`.
    pub(crate) fn slide_look(&mut self, which: LookNumber, amount: f32) {
        match self.drag {
            // Until the button is let go.
            Some(Drag::GivenUp) => return,
            Some(Drag::Look(last)) if last == which => {}
            _ => {
                self.finish_drag();
                self.project.begin();
                self.drag = Some(Drag::Look(which));
            }
        }
        if let Some(edit) = self.look_edit(which, amount.clamp(0.0, 1.0)) {
            self.preview(edit);
        }
    }

    pub(crate) fn reset_look(&mut self) {
        self.edit_each(|id| Edit::SetLook(id, None));
    }

    #[view]
    fn amount_row(&self, name: &str, which: LookNumber) -> View<Act> {
        Column {
            head: Row {
                align: Center,
                justify: SpaceBetween,
                name: Text(name, role = Label),
                value: TextField(
                    "{name} amount",
                    value = self.text(Field::Look(which)),
                    width = 64,
                    on_change = Type(Field::Look(which)),
                    on_submit = Submit(Field::Look(which)),
                ),
            },
            slider: Slider(
                name,
                value = self.amount(which),
                max = 1,
                step = 0.01,
                show_label = false,
                on_change = move |to| Act::SlideLook(which, to as f32),
                on_release = LetGo,
            ),
        }
    }

    /// What the selected object is made of.
    #[view]
    pub(crate) fn surface(&self) -> View<Act> {
        let id = self.object().map(Object::id);
        let own = id.and_then(|id| self.document().look(id));
        let role = id.map_or(Role::default(), |id| self.document().role(id));
        let by_itself = match role {
            Role::Coin => Some("A coin glows and turns when you play, until you change this."),
            Role::Goal => Some("A goal glows when you play, until you change this."),
            _ => None,
        };
        Column {
            gap: style::SMALL,
            head: Row {
                align: Center,
                justify: SpaceBetween,
                title: Text("Look", role = Label),
                reset: if own.is_some() {
                    Button("Reset look", variant = Quiet, on_press = ResetLook)
                },
            },
            number: for (name, which) in LOOK {
                Column {
                    key: name,
                    set: self.amount_row(name, which),
                }
            },
            note: if let Some(note) = by_itself.filter(|_| own.is_none()) {
                Text(note, role = Caption)
            },
        }
    }

    /// Which sky is behind everything.
    #[view]
    pub(crate) fn sky(&self) -> View<Act> {
        let kind = self.document().sky().map(|sky| sky.kind);
        let kinds: Vec<_> = [None].into_iter().chain(SkyKind::ALL.map(Some)).collect();
        Column {
            gap: style::SMALL,
            title: Text("Sky", role = Label),
            rows: for (at, kinds) in kinds.chunks(3).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    kind: for one in kinds.iter().copied() {
                        Button(
                            one.map_or("None", SkyKind::name),
                            key = one.map_or("None", SkyKind::name),
                            variant = if one == kind { Secondary } else { Quiet },
                            on_press = Act::Sky(one),
                        )
                    },
                }
            },
        }
    }

    /// The colours of the sky there is. They come after the light, so that its pad
    /// isn't pushed out of the panel.
    #[view]
    pub(crate) fn air(&self) -> View<Act> {
        let sky = self.document().sky();
        Column {
            gap: style::PANEL,
            color: for (name, which) in COLORS {
                if sky.is_some_and(|sky| which != SkyColor::Ground || sky.has_ground()) {
                    Row {
                        key: name,
                        align: Center,
                        justify: SpaceBetween,
                        name: Text(name, role = Label),
                        value: TextField(
                            name,
                            value = self.text(Field::Sky(which)),
                            width = 96,
                            on_change = Type(Field::Sky(which)),
                            on_submit = Submit(Field::Sky(which)),
                        ),
                    }
                }
            },
            fog: self.amount_row("Fog", LookNumber::Fog),
        }
    }
}
