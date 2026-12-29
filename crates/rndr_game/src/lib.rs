#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod level;
mod physics;
mod ragdoll;
mod vehicle;
mod world_sim;
mod world_stream;

pub use level::{Hand, Level};
pub use physics::{
    BodyDesc, BodyId, BodyKind, BodyState, ColliderShape, CollisionGroup, ContactEvent, JointId,
    JointKind, JointMotor, PhysicsEngine, RayHit, TriggerEvent,
};
pub use ragdoll::{
    DebrisPieceSpec, DestructibleProp, DestructibleSpec, FractureResult, RagdollBlueprint,
    RagdollBonePose, RagdollInstance, RagdollJointLimit, RagdollLimbSpec, RagdollMode, RagdollPose,
};
pub use rndr_core::{Color, KeyCode};
pub use rndr_motion::glam::{Quat, Vec2, Vec3};
pub use rndr_motion::{
    retarget_bvh, sample_procedural_height, Attack, AudioListener, BoneMask, BoneRegion,
    BoneTransform, BvhChannel, BvhJoint, BvhMotion, CameraRail, CameraRelativeLayers,
    CameraRigOutput, CameraShot, CameraTarget, CameraTransitionConfig, CellCoord, CellState,
    Corner, CrowdSim, Cube, Ease, Edit, Feeling, Fog, Foliage, FootIkTarget, Form, Frustum,
    GroundContact, HandIkTarget, Happening, Hides, HlodProxy, IkPostPassConfig, IkSolveReport,
    Interactable, InteractionPrompt, InteractionScanner, LayerBlendMode, LayeredPoseMixer,
    LimbIkSolver, LimbIkTargets, Line, LocalLight, LocalLightKind, LodChain, LodTransition, Look,
    Make, MaterialGraph, MocapProfile, Model, Moment, NavAgent, NavMesh, NavObstacle, Object,
    ObjectId, OrbitCamera, PaintBrush, PaintCanvas3d, PairSolve, ParticleEmitter, ParticleSystem,
    PerspectiveMode, PerspectivePreset, Phase, Play, PlayEvent, PoseLayer, PostProcess,
    PresentationCamera, ProceduralWorldGenerator, Project, Question, RetargetConfig,
    RetargetedClip, ReverbConfig, Role, Scene3d, Score, SculptBrush, SculptBrushKind, SculptMesh,
    SequenceEvent, Sequencer, Shape, SkeletonDescriptor, Sketch, SketchError, Skin, SkyKind,
    SourceId, Spark, SpatialMixer, SpatialSource, Speck, Spoken, SpringChain, SpringCollider,
    SpringConfig, StairSlopeSolver, StreamBudget, StreamConfig, StreamDiff, StreamLodSpec,
    StreamedProp, Strength, SurfaceProbe, Terrain, TerrainTile, TerrainTileConfig, Track,
    TraversalConfig, TraversalResult, ViewMode, WorldCellContent, WorldCellGenerator,
    WorldStreamer,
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
pub use vehicle::{VehicleInput, VehicleRig, VehicleSpec, WheelSpec, WheelState, WheelTransform};
pub use world_sim::{GameWorld, SpringAnchor};
pub use world_stream::{
    estimate_model_memory_bytes, ResidentAssetLodStats, StreamingBridgeConfig, StreamingSyncReport,
    StreamingWorldBridge, DEFAULT_MAX_RESIDENT_ASSET_BYTES,
};

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        estimate_model_memory_bytes, paint_prompt_hud, retarget_bvh, sample_procedural_height,
        shape_stick, ActionBinding, ActionFrameState, Ammo, Attack, Bag, BagItem, Board, BodyDesc,
        BodyId, BodyKind, BodyState, BoneMask, BoneRegion, BoneTransform, BossBar, BvhChannel,
        BvhJoint, BvhMotion, CameraRail, CameraRelativeLayers, CameraRigOutput, CameraShot,
        CameraTarget, CameraTransitionConfig, CellCoord, CellState, Chat, Clock, ColliderShape,
        CollisionGroup, Color, Combo, Compass, ContactEvent, Count, Crosshair, CrowdSim, Cube,
        DebrisPieceSpec, DestructibleProp, DestructibleSpec, Dial, Drawn, Ease, Feeling, Fog,
        Foliage, FootIkTarget, FractureResult, GameWorld, Goals, GroundContact, Hand, HandIkTarget,
        Happening, HeroCard, HlodProxy, Hud, HudDesign, HudLook, HudPart, HudPicture, HudShape,
        HudSpot, HudText, IkPostPassConfig, IkSolveReport, InputFrame, InputMap, InputSource,
        InputTracker, Interactable, InteractionPrompt, InteractionScanner, JointId, JointKind,
        JointMotor, KeyCode, KeyTip, LayerBlendMode, LayeredPoseMixer, Letter, Level, LimbIkSolver,
        LimbIkTargets, Line, LocalLight, LocalLightKind, LodTransition, Look, LookConfig, Mark,
        MaterialGraph, Meter, MiniMap, MocapProfile, Model, Moment, MouseBtn, Moves, NavAgent,
        NavMesh, NavObstacle, News, Object, ObjectId, OrbitCamera, PadButton, PairSolve,
        ParticleEmitter, ParticleSystem, PerspectiveMode, PerspectivePreset, Phase, PhysicsEngine,
        Picture, Piece, Play, PlayEvent, Player, PlayerAct, PoseLayer, PostProcess,
        PresentationCamera, ProceduralWorldGenerator, PromptHudModel, PromptOverlay, Quat,
        Question, Radar, RagdollBlueprint, RagdollBonePose, RagdollInstance, RagdollJointLimit,
        RagdollLimbSpec, RagdollMode, RagdollPose, Rank, RayHit, ResidentAssetLodStats,
        RetargetConfig, RetargetedClip, ReverbConfig, Role, Scene3d, SequenceEvent, Sequencer,
        Shape, Sign, SkeletonDescriptor, Skin, SkyKind, Slot, SourceId, Spark, SpatialMixer,
        SpatialSource, Speck, Spoken, SpringAnchor, SpringChain, SpringCollider, SpringConfig,
        Stage, StairSlopeSolver, StreamBudget, StreamConfig, StreamDiff, StreamLodSpec,
        StreamedProp, StreamingBridgeConfig, StreamingSyncReport, StreamingWorldBridge, Strength,
        SurfaceProbe, Terrain, TerrainTile, TerrainTileConfig, Title, Track, TraversalConfig,
        TraversalResult, TriggerEvent, Vec2, Vec3, VehicleInput, VehicleRig, VehicleSpec,
        WheelSpec, WheelState, WheelTransform, WorldCellContent, WorldCellGenerator, WorldStreamer,
        ACTION_ATTACK, ACTION_BLOCK, ACTION_CROUCH, ACTION_INTERACT, ACTION_JUMP, ACTION_MOVE_BACK,
        ACTION_MOVE_FORWARD, ACTION_MOVE_LEFT, ACTION_MOVE_RIGHT, ACTION_PAUSE, ACTION_SPRINT,
        ACTION_TOGGLE_PERSPECTIVE, DEFAULT_MAX_RESIDENT_ASSET_BYTES,
    };
}
