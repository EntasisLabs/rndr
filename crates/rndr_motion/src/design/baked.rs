//! What a [`Design`](super::Design) came to, so that nobody has to make it again to show it.

use base64::prelude::{Engine, BASE64_STANDARD};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::{DesignError, FARTHEST};
use crate::form::Hull;

/// More than anyone needs, and few enough to show.
const MOST: usize = 400_000;
const MOST_PIECES: usize = 256;

/// Triangles, against the clock from outside.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub(crate) struct Surface {
    pub places: Vec<Vec3>,
    pub corners: Vec<[u32; 3]>,
}

/// The numbers of a [`Surface`], one after the other with the lowest byte first.
#[derive(Serialize, Deserialize)]
struct Written {
    places: String,
    corners: String,
}

impl From<Surface> for Written {
    fn from(surface: Surface) -> Self {
        let places = surface.places.iter().flat_map(|at| at.to_array());
        let places: Vec<u8> = places.flat_map(f32::to_le_bytes).collect();
        let corners = surface.corners.iter().flatten();
        let corners: Vec<u8> = corners.flat_map(|v| v.to_le_bytes()).collect();
        Self {
            places: BASE64_STANDARD.encode(places),
            corners: BASE64_STANDARD.encode(corners),
        }
    }
}

impl TryFrom<Written> for Surface {
    type Error = DesignError;

    fn try_from(written: Written) -> Result<Self, DesignError> {
        let bytes = |text: &str| BASE64_STANDARD.decode(text).ok();
        let read = || {
            let (places, corners) = (bytes(&written.places)?, bytes(&written.corners)?);
            let (places, left) = places.as_chunks::<4>();
            let (corners, more) = corners.as_chunks::<4>();
            let places: Vec<f32> = places.iter().map(|v| f32::from_le_bytes(*v)).collect();
            let corners: Vec<u32> = corners.iter().map(|v| u32::from_le_bytes(*v)).collect();
            let (places, rest) = places.as_chunks::<3>();
            let (corners, others) = corners.as_chunks::<3>();
            let is_whole =
                left.is_empty() && more.is_empty() && rest.is_empty() && others.is_empty();
            let surface = Self {
                places: places.iter().map(|at| Vec3::from_array(*at)).collect(),
                corners: corners.to_vec(),
            };
            (is_whole && surface.is_ok()).then_some(surface)
        };
        read().ok_or(DesignError::Baked)
    }
}

impl Surface {
    fn is_ok(&self) -> bool {
        let count = self.places.len();
        // A blend can bend out a little beyond what it goes through.
        let near = |at: &Vec3| at.is_finite() && at.abs().max_element() <= FARTHEST * 4.0;
        (4..=MOST).contains(&count)
            && (4..=MOST).contains(&self.corners.len())
            && self.places.iter().all(near)
            && self.corners.iter().flatten().all(|v| (*v as usize) < count)
    }
}

/// A finished [`Design`](super::Design).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Parts")]
pub(crate) struct Baked {
    /// Its outside.
    pub surface: Surface,
    /// Pieces without dents that are about as large, for what bumps into it.
    pub pieces: Vec<Surface>,
}

#[derive(Deserialize)]
struct Parts {
    surface: Surface,
    pieces: Vec<Surface>,
}

impl TryFrom<Parts> for Baked {
    type Error = DesignError;

    fn try_from(parts: Parts) -> Result<Self, DesignError> {
        let Parts { surface, pieces } = parts;
        let baked = Self { surface, pieces };
        baked.is_ok().then_some(baked).ok_or(DesignError::Baked)
    }
}

impl Baked {
    pub fn is_ok(&self) -> bool {
        (1..=MOST_PIECES).contains(&self.pieces.len())
            && self.surface.is_ok()
            && self.pieces.iter().all(Surface::is_ok)
    }

    /// The pieces, moved and squeezed as the surface is.
    pub fn hulls(&self, middle: Vec3, size: Vec3) -> Vec<Hull> {
        let pieces = self.pieces.iter().map(|piece| {
            let places = piece.places.iter().map(|at| (*at - middle) / size);
            Hull::new(places.collect(), &piece.corners)
        });
        pieces.collect()
    }
}
