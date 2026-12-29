#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod level;
mod physics;
mod world_sim;

pub use level::{Hand, Level};
pub use physics::{BodyDesc, BodyId, BodyKind, BodyState, ColliderShape, PhysicsEngine, RayHit};
pub use rndr_core::{Color, KeyCode};
pub use rndr_motion::glam::{Quat, Vec2, Vec3};
pub use rndr_motion::{
    Attack, AudioListener, CameraRail, CameraShot, CameraTarget, Corner, CrowdSim, Cube, Ease,
    Edit, Feeling, Fog, Foliage, Form, Frustum, Happening, Line, LocalLight, LocalLightKind,
    LodChain, Look, Make, MaterialGraph, Model, Moment, NavAgent, NavMesh, NavObstacle, Object,
    ObjectId, OrbitCamera, PaintBrush, PaintCanvas3d, PairSolve, ParticleEmitter, ParticleSystem,
    Phase, Play, PlayEvent, PostProcess, Project, Question, ReverbConfig, Role, Scene3d, Score,
    SculptBrush, SculptBrushKind, SculptMesh, SequenceEvent, Sequencer, Shape, Sketch, SketchError,
    SkyKind, SourceId, Spark, SpatialMixer, SpatialSource, Speck, Spoken, SpringChain,
    SpringCollider, SpringConfig, Strength, Terrain, Track, ViewMode,
};
#[cfg(not(target_arch = "wasm32"))]
pub use rndr_motion_ui::Rehearsal;
pub use rndr_motion_ui::{PadButton, Piece, Player, Stage};
pub use world_sim::{GameWorld, SpringAnchor};

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        Attack, BodyDesc, BodyId, BodyKind, BodyState, CameraRail, CameraShot, CameraTarget,
        ColliderShape, Color, CrowdSim, Cube, Ease, Feeling, Fog, Foliage, GameWorld, Hand,
        Happening, KeyCode, Level, Line, LocalLight, LocalLightKind, Look, MaterialGraph, Model,
        Moment, NavAgent, NavMesh, NavObstacle, Object, ObjectId, OrbitCamera, PadButton,
        PairSolve, ParticleEmitter, ParticleSystem, Phase, PhysicsEngine, Piece, Play, PlayEvent,
        Player, PostProcess, Quat, Question, RayHit, ReverbConfig, Role, Scene3d, SequenceEvent,
        Sequencer, Shape, SkyKind, SourceId, Spark, SpatialMixer, SpatialSource, Speck, Spoken,
        SpringAnchor, SpringChain, SpringCollider, SpringConfig, Strength, Terrain, Track, Vec2,
        Vec3,
    };
}
