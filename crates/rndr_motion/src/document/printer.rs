//! What a 3D printer has room for.

use super::*;

/// The smallest and the largest that a side of a printer can be.
const SIDES: std::ops::RangeInclusive<f32> = 20.0..=1000.0;

/// How large something can be to fit a 3D printer, in millimetres. One unit of a scene
/// is [`Self::UNIT`] of them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Printer {
    /// From left to right.
    pub wide: f32,
    /// From front to back.
    pub deep: f32,
    /// From the bed up.
    pub high: f32,
}

impl Default for Printer {
    /// As many of them are.
    fn default() -> Self {
        Self {
            wide: 220.0,
            deep: 220.0,
            high: 250.0,
        }
    }
}

impl Printer {
    /// Millimetres in one unit of a scene.
    pub const UNIT: f32 = 10.0;

    /// The room it has in units of a scene, with Y up.
    pub fn room(&self) -> Vec3 {
        Vec3::new(self.wide, self.high, self.deep) / Self::UNIT
    }

    pub(super) fn check(&self) -> Result<(), EditError> {
        let sides = [self.wide, self.deep, self.high];
        let fits = sides.iter().all(|side| SIDES.contains(side));
        fits.then_some(()).ok_or(EditError::Printer)
    }
}

impl Document {
    /// The printer that it is for, when it is something to print.
    pub fn printer(&self) -> Option<Printer> {
        self.printer
    }

    /// Whether it is there to model something in.
    pub fn models(&self) -> bool {
        self.models
    }
}
