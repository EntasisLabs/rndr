//! Hair and beards, grown out of the skin where they are.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// How someone has their hair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hair {
    /// Hardly any.
    Buzz,
    /// Short all over.
    Short,
    /// Long on top and combed back, with short sides.
    Swept,
    /// In spikes.
    Spiky,
    /// Down to the chin.
    Bob,
    /// Down to the shoulders.
    Long,
    /// Tied at the back, with the rest hanging down.
    Ponytail,
    /// Tied up into a ball.
    Bun,
}

impl Hair {
    /// All of them.
    pub const ALL: [Self; 8] = [
        Self::Buzz,
        Self::Short,
        Self::Swept,
        Self::Spiky,
        Self::Bob,
        Self::Long,
        Self::Ponytail,
        Self::Bun,
    ];

    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Buzz => "Buzz cut",
            Self::Short => "Short",
            Self::Swept => "Swept back",
            Self::Spiky => "Spiky",
            Self::Bob => "Bob",
            Self::Long => "Long",
            Self::Ponytail => "Ponytail",
            Self::Bun => "Bun",
        }
    }

    /// How far it stands off the head at a place of the data, `deep` in from where it
    /// begins, and which way it goes from straight out.
    pub(crate) fn grows(self, at: Vec3, deep: f32) -> (f32, Vec3) {
        let ramp = |from: f32, to: f32, n: f32| {
            let t = ((n - from) / (to - from)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let begins = ramp(0.0, 0.03, deep);
        // Locks that go from the front to the back.
        let around = at.x.atan2(at.y - 0.74);
        let locks = (around * 13.0 + (at.z * 40.0).sin() * 0.7).sin();
        let tufts = (at.x * 95.0 + at.z * 30.0).sin() * (at.z * 85.0 - at.x * 25.0).sin();
        let top = ramp(0.765, 0.81, at.y);
        match self {
            Self::Buzz => (0.003 + 0.002 * begins, Vec3::ZERO),
            Self::Short => {
                let long = 0.006 + begins * (0.007 + 0.011 * top + 0.003 * locks * top);
                (long, Vec3::ZERO)
            }
            Self::Swept => {
                // Highest right behind the forehead.
                let front = ramp(-0.02, 0.10, at.z);
                let long = 0.004 + begins * top * (0.018 + 0.028 * front + 0.004 * locks);
                (long, Vec3::new(0.0, 0.25, -0.5) * top)
            }
            Self::Spiky => {
                let spikes = tufts.max(0.0).powf(0.7);
                let long = 0.007 + begins * (0.008 + (0.012 + 0.045 * top) * spikes);
                (long, Vec3::new(0.0, 0.5, 0.25) * top)
            }
            Self::Ponytail | Self::Bun => (0.005 + begins * (0.004 + 0.0015 * locks), Vec3::ZERO),
            Self::Bob | Self::Long => (0.004, Vec3::ZERO),
        }
    }
}

/// How far inside of where hair grows on a head a place of the data is.
pub(crate) fn scalp(at: Vec3) -> f32 {
    // How low it goes, from the back to the front.
    const LINE: [(f32, f32); 8] = [
        (-0.10, 0.655),
        (-0.02, 0.665),
        (0.02, 0.700),
        (0.045, 0.765),
        (0.085, 0.762),
        (0.100, 0.775),
        (0.120, 0.800),
        (0.200, 0.808),
    ];
    let after = LINE.partition_point(|(z, _)| *z <= at.z);
    let low = match (after.checked_sub(1).map(|n| LINE[n]), LINE.get(after)) {
        (Some((from, a)), Some((to, b))) => a + (b - a) * (at.z - from) / (to - from),
        (Some((_, low)), None) => low,
        (None, _) => LINE[0].1,
    };
    // Ears stand out from under it.
    let ear = Vec3::new(
        (at.x.abs() - 0.082) * 2.0,
        at.y - 0.717,
        (at.z - 0.06) * 1.6,
    );
    let ear = ear.length() - 0.056;
    (at.y - low).min(ear)
}

/// How someone has their beard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Beard {
    /// Only over the mouth.
    Moustache,
    /// Around the mouth.
    Goatee,
    /// All over the jaw, and short.
    Short,
    /// All over the jaw, and long.
    Full,
}

impl Beard {
    /// All of them.
    pub const ALL: [Self; 4] = [Self::Moustache, Self::Goatee, Self::Short, Self::Full];

    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Moustache => "Moustache",
            Self::Goatee => "Goatee",
            Self::Short => "Short beard",
            Self::Full => "Full beard",
        }
    }

    /// How far inside of where it grows a place of the data is.
    pub(crate) fn covers(self, at: Vec3) -> f32 {
        let x = at.x.abs();
        // Around the lips.
        let mouth = Vec3::new(x * 0.5, at.y - 0.661, 0.0).length() - 0.0125;
        let front = at.z - 0.06;
        let moustache = (0.6845 - 0.3 * x - at.y).min(0.034 - x).min(at.y - 0.655);
        let moustache = moustache.min(front);
        let goatee = (0.029 - x).min(0.683 - at.y).min(at.y - 0.608).min(front);
        // From below the ears along the jaw.
        let cheek = (0.655 + 1.1 * (x - 0.03).max(0.0)).min(0.725) - at.y;
        let cheek = cheek.max((0.6845 - at.y).min(0.036 - x));
        let throat = at.y - 0.603 - 0.45 * (0.10 - at.z).max(0.0);
        let jaw = cheek.min(throat).min(at.z - 0.055);
        match self {
            Self::Moustache => moustache.min(mouth),
            Self::Goatee => goatee.min(mouth),
            Self::Short | Self::Full => jaw.min(mouth),
        }
    }

    /// How far it stands off the face, `deep` in from where it begins.
    pub(crate) fn grows(self, at: Vec3, deep: f32) -> (f32, Vec3) {
        let begins = (deep / 0.012).clamp(0.0, 1.0);
        let chin = ((0.655 - at.y) / 0.03).clamp(0.0, 1.0);
        let locks = (at.x * 260.0).sin() * 0.0012;
        match self {
            Self::Moustache => (0.0015 + begins * 0.005, Vec3::ZERO),
            Self::Goatee => (0.0015 + begins * (0.004 + 0.008 * chin), Vec3::ZERO),
            Self::Short => (0.0015 + begins * 0.004, Vec3::ZERO),
            Self::Full => {
                let long = 0.0015 + begins * (0.008 + 0.022 * chin + locks);
                (long, Vec3::new(0.0, -0.6, 0.0) * chin)
            }
        }
    }
}

/// How far inside of an eyebrow a place of the data is.
pub(crate) fn brow(at: Vec3) -> f32 {
    let x = at.x.abs();
    // From beside the nose, up a bit, and down again.
    let along = (x - 0.012) / 0.044;
    let middle = 0.7492 + 0.0035 * (along * 2.6).min(3.6).sin() - 0.002 * along.max(0.0);
    let wide = 0.0037 * (1.0 - 0.75 * along.max(0.0) * along.max(0.0));
    let ends = (x - 0.012).min(0.056 - x);
    (wide - (at.y - middle).abs()).min(ends).min(at.z - 0.09)
}
