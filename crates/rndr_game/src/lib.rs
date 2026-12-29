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
    retarget_bvh, Attack, AudioListener, BoneMask, BoneRegion, BoneTransform, BvhChannel, BvhJoint,
    BvhMotion, CameraRail, CameraRelativeLayers, CameraRigOutput, CameraShot, CameraTarget,
    CameraTransitionConfig, Corner, CrowdSim, Cube, Ease, Edit, Feeling, Fog, Foliage,
    FootIkTarget, Form, Frustum, GroundContact, HandIkTarget, Happening, Hides, IkPostPassConfig,
    IkSolveReport, Interactable, InteractionPrompt, InteractionScanner, LayerBlendMode,
    LayeredPoseMixer, LimbIkSolver, LimbIkTargets, Line, LocalLight, LocalLightKind, LodChain,
    Look, Make, MaterialGraph, MocapProfile, Model, Moment, NavAgent, NavMesh, NavObstacle, Object,
    ObjectId, OrbitCamera, PaintBrush, PaintCanvas3d, PairSolve, ParticleEmitter, ParticleSystem,
    PerspectiveMode, PerspectivePreset, Phase, Play, PlayEvent, PoseLayer, PostProcess,
    PresentationCamera, Project, Question, RetargetConfig, RetargetedClip, ReverbConfig, Role,
    Scene3d, Score, SculptBrush, SculptBrushKind, SculptMesh, SequenceEvent, Sequencer, Shape,
    SkeletonDescriptor, Sketch, SketchError, SkyKind, SourceId, Spark, SpatialMixer, SpatialSource,
    Speck, Spoken, SpringChain, SpringCollider, SpringConfig, StairSlopeSolver, Strength,
    SurfaceProbe, Terrain, Track, TraversalConfig, TraversalResult, ViewMode,
};
#[cfg(not(target_arch = "wasm32"))]
pub use rndr_motion_ui::Rehearsal;
pub use rndr_motion_ui::{
    paint_prompt_hud, shape_stick, ActionBinding, ActionFrameState, Ammo, Bag, BagItem, Board,
    BossBar, Chat, Clock, Combo, Compass, Count, Crosshair, Dial, Drawn, Goals, HeroCard, Hud,
    HudDesign, HudLook, HudPart, HudPicture, HudShape, HudSpot, HudText, HudTrouble, InputFrame,
    InputMap, InputSource, InputTracker, KeyTip, Letter, LookConfig, Mark, Meter, MiniMap,
    MouseBtn, Moves, News, PadButton, Picture, Piece, Player, PlayerAct, PromptHudModel,
    PromptOverlay, Radar, Rank, Sign, Slot, Stage, Title, ACTION_ATTACK, ACTION_BLOCK,
    ACTION_CROUCH, ACTION_INTERACT, ACTION_JUMP, ACTION_MOVE_BACK, ACTION_MOVE_FORWARD,
    ACTION_MOVE_LEFT, ACTION_MOVE_RIGHT, ACTION_PAUSE, ACTION_SPRINT, ACTION_TOGGLE_PERSPECTIVE,
};
pub use world_sim::{GameWorld, SpringAnchor};

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        paint_prompt_hud, retarget_bvh, shape_stick, ActionBinding, ActionFrameState, Ammo, Attack,
        Bag, BagItem, Board, BodyDesc, BodyId, BodyKind, BodyState, BoneMask, BoneRegion,
        BoneTransform, BossBar, BvhChannel, BvhJoint, BvhMotion, CameraRail, CameraRelativeLayers,
        CameraRigOutput, CameraShot, CameraTarget, CameraTransitionConfig, Chat, Clock,
        ColliderShape, Color, Combo, Compass, Count, Crosshair, CrowdSim, Cube, Dial, Drawn, Ease,
        Feeling, Fog, Foliage, FootIkTarget, GameWorld, Goals, GroundContact, Hand, HandIkTarget,
        Happening, HeroCard, Hud, HudDesign, HudLook, HudPart, HudPicture, HudShape, HudSpot,
        HudText, IkPostPassConfig, IkSolveReport, InputFrame, InputMap, InputSource, InputTracker,
        Interactable, InteractionPrompt, InteractionScanner, KeyCode, KeyTip, LayerBlendMode,
        LayeredPoseMixer, Letter, Level, LimbIkSolver, LimbIkTargets, Line, LocalLight,
        LocalLightKind, Look, LookConfig, Mark, MaterialGraph, Meter, MiniMap, MocapProfile, Model,
        Moment, MouseBtn, Moves, NavAgent, NavMesh, NavObstacle, News, Object, ObjectId,
        OrbitCamera, PadButton, PairSolve, ParticleEmitter, ParticleSystem, PerspectiveMode,
        PerspectivePreset, Phase, PhysicsEngine, Picture, Piece, Play, PlayEvent, Player,
        PlayerAct, PoseLayer, PostProcess, PresentationCamera, PromptHudModel, PromptOverlay, Quat,
        Question, Radar, Rank, RayHit, RetargetConfig, RetargetedClip, ReverbConfig, Role, Scene3d,
        SequenceEvent, Sequencer, Shape, Sign, SkeletonDescriptor, SkyKind, Slot, SourceId, Spark,
        SpatialMixer, SpatialSource, Speck, Spoken, SpringAnchor, SpringChain, SpringCollider,
        SpringConfig, Stage, StairSlopeSolver, Strength, SurfaceProbe, Terrain, Title, Track,
        TraversalConfig, TraversalResult, Vec2, Vec3, ACTION_ATTACK, ACTION_BLOCK, ACTION_CROUCH,
        ACTION_INTERACT, ACTION_JUMP, ACTION_MOVE_BACK, ACTION_MOVE_FORWARD, ACTION_MOVE_LEFT,
        ACTION_MOVE_RIGHT, ACTION_PAUSE, ACTION_SPRINT, ACTION_TOGGLE_PERSPECTIVE,
    };
}
