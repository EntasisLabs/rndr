#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod alive;
mod build;
mod character;
mod hair;
mod material;
mod mesh;
mod motion;
mod moves;
mod near;
mod people;
mod person;
mod real;
mod rig;
mod wear;

pub use build::{sliders, Build, Slider};
pub use character::Character;
pub use glam;
pub use hair::{Beard, Hair};
pub use material::{Finish, Maps, Material, PbrExtensions, Picture, Stuff};
pub use mesh::{Corner, Face, FaceId, Mesh, Point, PointId, ShapeKey, Weights};
pub use motion::{BoneTrack, Motion};
pub use person::{Person, Style};
pub use real::skin::Complexion;
pub use rig::{Bone, BoneId, Brush, Paint, Rig};
pub use wear::{Cut, Garment, Worn};
