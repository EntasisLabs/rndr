#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod level;
mod world_sim;

pub use level::{Hand, Level};
pub use rndr_core::{Color, KeyCode};
pub use rndr_motion::glam::{Vec2, Vec3};
pub use rndr_motion::{
    Attack, AudioListener, BodyId, CameraRail, CameraShot, CameraTarget, ColliderShape, Corner,
    CrowdSim, Edit, Fog, Foliage, Form, Frustum, Happening, LocalLight, LocalLightKind, LodChain,
    Look, Make, MaterialGraph, Moment, NavAgent, NavMesh, NavObstacle, Object, ObjectId,
    PaintBrush, PaintCanvas3d, ParticleEmitter, ParticleSystem, Phase, PhysicsWorld, Play,
    PlayEvent, PostProcess, Project, Question, RayHit, ReverbConfig, RigidBody, Role, Score,
    SculptBrush, SculptBrushKind, SculptMesh, SequenceEvent, Sequencer, Shape, Sketch, SketchError,
    SkyKind, SpatialMixer, SpatialSource, SpringChain, SpringCollider, SpringConfig, Strength,
    Terrain, Track, ViewMode,
};
#[cfg(not(target_arch = "wasm32"))]
pub use rndr_motion_ui::Rehearsal;
pub use rndr_motion_ui::{PadButton, Piece, Player, Stage};
pub use world_sim::GameWorld;

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        Attack, Color, Fog, Foliage, GameWorld, Hand, Happening, KeyCode, Level, LocalLight, Look,
        MaterialGraph, Moment, NavMesh, Object, ObjectId, PadButton, ParticleEmitter,
        ParticleSystem, Phase, PhysicsWorld, Piece, Play, PlayEvent, Player, PostProcess, Question,
        ReverbConfig, RigidBody, Role, Sequencer, Shape, SkyKind, SpatialMixer, SpatialSource,
        Strength, Terrain, Track, Vec3,
    };
}
