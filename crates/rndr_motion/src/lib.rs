//! 3D scenes whose surfaces are live 2D canvases.
//!
//! [`Scene3d`] is plain data: a camera, a light, and solid shapes: cubes, spheres,
//! cylinders and planes. Any face of one can carry a [`FaceCanvas`], which is an ordinary recorded
//! [`rndr_paint::Canvas`]. [`Scene3d::pick`] goes the other way, from a point
//! in the viewport to a point on that canvas, so a face can be drawn on.
//!
//! A shape can also be made: a [`Form`] is a flat [`Sketch`] pulled thick or spun round,
//! with holes and with round corners and edges.
//!
//! A [`Project`] is what an editor works on: a [`Document`] of named objects
//! whose position, rotation and scale can have keyframes, with undo. An object
//! can be attached to another, so that it moves and turns with it, and has a
//! joint that it turns about. Enough of them make a figure, and
//! [`Edit::Reach`] poses it by pulling on a part. A foot can be planted, and
//! then its leg bends to reach it on every frame.
//!
//! A [`Model`] is read from a glTF or FBX file. [`Project::add_model`] makes each of its
//! bones an object, so it is posed and animated as a figure is, and its skin
//! bends with them. [`Edit::Perform`] makes keys of an animation that is in the
//! file, or in another one read as [`Motions`].
//! Each is a [`Block`] on the timeline, and where two overlap, one turns into the
//! other.
//!
//! A [`Sound`] is read from a WAV, MP3 or M4A file. A document can have one, as a
//! [`SoundTrack`]. Playing it is up to the application.
//!
//! [`Play`] walks around in a document as one of its characters. What each object
//! is in it, its [`Role`], makes that a game to win or lose.
//!
//! A document can have a [`Sky`], and each object a [`Look`]: how much it glows,
//! shines and lets through. In a game coins and goals glow without one, and what
//! happens throws up [`Spark`]s.
//!
//! A [`Form`] can also be modeled: its [`Design`] is a list of [`Step`]s, such as a drawing
//! pulled out of a side, a bevel, a smooth body or a mirror. With the `design` feature a
//! `Bench` makes the solid of that, and does the later steps again when an earlier one
//! changes. What was made is kept in the document, so it shows without that feature.
//!
//! With the `print` feature, a `Workshop` cuts the objects that are a hole out of the
//! others, finds what a 3D printer can't make, and gives a `Printout` to save as a 3MF or
//! STL file. A document for that has a [`Printer`].
//!
//! [`Document::scene`] gives the scene at any frame. [`Gizmo`] is the maths of
//! moving, turning and scaling with a pointer. None of it needs a GPU.
//!
//! With the `viewport` feature, [`Viewport`] draws a scene at an
//! [`EffectSlot`](rndr_core::EffectSlot), in a window or a headless export.
//!
//! ```
//! use rndr_motion::{Cube, Face, Scene3d};
//!
//! let mut scene = Scene3d::default();
//! scene.cubes.push(Cube::default());
//! scene.camera.yaw = 0.0;
//! scene.camera.pitch = 0.0;
//! let hit = scene.pick([0.5, 0.5], 1.0).unwrap();
//! assert_eq!(hit.face, Face::Front);
//! assert!((hit.uv[0] - 0.5).abs() < 1e-5);
//! ```
#![deny(missing_docs)]

#[cfg(feature = "viewport")]
mod bloom;
mod body;
mod borrow;
mod clip;
mod decals;
mod design;
mod document;
mod fbx;
#[cfg(feature = "viewport")]
mod fog;
mod form;
mod gizmo;
#[cfg(feature = "viewport")]
mod gtao;
mod history;
#[cfg(feature = "viewport")]
mod ibl;
#[cfg(feature = "viewport")]
mod lamps;
mod lightmap;
#[cfg(feature = "viewport")]
mod lights;
mod lod;
mod material_graph;
mod model;
mod morph;
mod nav;
mod paint3d;
mod particles;
pub mod performance;
#[cfg(test)]
#[path = "../tests/person/mod.rs"]
mod person;
#[cfg(feature = "viewport")]
mod postfx;
pub mod presentation;
#[cfg(feature = "print")]
mod print;
mod probes;
mod quantized;
mod reach;
#[cfg(feature = "viewport")]
mod rndr_fold;
mod scene;
mod sculpt;
mod sequencer;
#[cfg(feature = "viewport")]
mod shadow;
mod sides;
mod sight;
#[cfg(feature = "viewport")]
mod skin;
#[cfg(feature = "viewport")]
mod sky;
mod sound;
mod spatial_audio;
mod speech;
mod spring;
#[cfg(feature = "viewport")]
mod ssr;
mod streaming;
mod taa;
mod terrain;
mod terrain_materials;
mod track;
mod vegetation;
#[cfg(feature = "viewport")]
mod viewport;
mod volumetric;
mod water;

pub use borrow::Motions;
pub use clip::Clip;
pub use decals::{
    decal_local_coords, pack_decals_uniform, DecalKind, WorldDecal, DECALS_UNIFORM_FLOATS,
    DECAL_GPU_FLOATS, DECAL_HEADER_FLOATS, MAX_WORLD_DECALS,
};
pub use design::{ArrayKind, Design, DesignError, EdgeId, Flat, Rib, Side, Spot, Step, What};
#[cfg(feature = "design")]
pub use design::{Bench, Built, EdgeLine, Problem, Touch};
pub use document::{
    Attack, Block, BlockId, Camera, CameraPart, Controls, Copied, Document, Drawing, Edit,
    EditError, Feeling, Footprint, Happening, Hides, Ink, Kept, Line, Look, Moment, NewsItem,
    Object, ObjectId, PairSolve, Phase, Placed, Play, PlayEvent, Printer, Property, Question, Role,
    Rub, Score, Shift, Sky, SkyKind, Spoken, Strength, DRAWING_SIZE,
};
pub use form::{Corner, Form, Make, Sketch, SketchError};
pub use gizmo::{Gizmo, Grab, Tool, View};
pub use glam;
pub use history::Project;
pub use lightmap::{
    bake_scene_lightmap, bake_scene_lightmap_with_canopies, extract_character_probes,
    LightmapBakeStats, LightmapConfig, LightmapSample, SceneLightmap, LIGHTMAP_UNIFORM_FLOATS,
};
pub use lod::{
    simplify_mesh, simplify_skinned_mesh, BoundingBox, BoundingSphere, Frustum, LodChain, LodLevel,
    MaterialPrimitiveRange, MorphTargetDelta, Quadric, SimplifiedMesh, SimplifyOptions,
    SkinInfluence, SkinnedLodChain, SkinnedLodLevel, SkinnedMeshInput, SkinnedSimplifiedMesh,
    SkinnedSimplifyOptions,
};
pub use material_graph::{
    BakedPbrMaps, GeometryMasks, LayerBlendMode as MaterialLayerBlendMode, MatNode, MatNodeId,
    MaterialGraph, MaterialGraphError, MaterialPreset, RampStop, SurfaceContext,
};
pub use model::Model;
pub use nav::{CrowdSim, NavAgent, NavMesh, NavObstacle, NavPoly, NavPortal};
pub use paint3d::{paint_pick_hit, PaintBrush, PaintCanvas3d, PaintChannel};
pub use particles::{
    ColorGradient, ColorStop, EmitterShape, Particle, ParticleBurst, ParticleEmitter,
    ParticleSystem, SizeCurve, SizeStop,
};
pub use performance::{
    retarget_bvh, BoneRegion, BvhChannel, BvhJoint, BvhMotion, FootIkTarget, HandIkTarget,
    IkPostPassConfig, IkSolveReport, LayerBlendMode, LayeredPoseMixer, LimbIkSolver, LimbIkTargets,
    MocapProfile, PoseLayer, RetargetConfig, RetargetedClip, SkeletonDescriptor,
};
pub use presentation::{
    CameraRelativeLayers, CameraRigOutput, CameraTransitionConfig, GroundContact, Interactable,
    InteractionPrompt, InteractionScanner, PerspectiveMode, PerspectivePreset, PresentationCamera,
    StairSlopeSolver, SurfaceProbe, TraversalConfig, TraversalResult,
};
#[cfg(feature = "print")]
pub use print::{Fix, Printout, Trouble, Workshop};
pub use probes::{eval_sh_l1, probe_box_weight, LightProbe, MAX_LOCAL_PROBES};
pub use scene::{
    Cube, Face, FaceCanvas, Floor, Fog, Hit, Light, LocalLight, LocalLightKind, OrbitCamera,
    PostProcess, Scene3d, Shape, Skin, Spark, Speck, TonemapMode, ViewMode,
};
pub use sculpt::{
    BrushAlpha, SculptBrush, SculptBrushKind, SculptBvh, SculptHit, SculptLayer, SculptMesh,
    SculptVertex, SparseUndoDelta, VertexDelta,
};
pub use sequencer::{
    CameraRail, CameraShot, CameraTarget, ScalarKey, ScalarTrack, SequenceEvent, SequenceSample,
    Sequencer, TRACK_DOF_APERTURE, TRACK_EXPOSURE, TRACK_FOG_DENSITY, TRACK_LIGHT_INTENSITY,
    TRACK_SSR_STRENGTH,
};
#[cfg(feature = "viewport")]
pub use skin::ResidentSkinStats;
pub use sound::{Cue, Sound, SoundTrack};
pub use spatial_audio::{
    AudioListener, DistanceAttenuation, DistanceModel, ReverbConfig, SoundCone, SourceId,
    SpatialMixer, SpatialSource,
};
pub use spring::{
    AnimClipSource, AnimState, AnimStateMachine, BlendSample1D, BlendSample2D, BlendSpace1D,
    BlendSpace2D, BoneMask, BoneTransform, Pose, SpringChain, SpringCollider, SpringConfig,
    SpringNode,
};
pub use streaming::{
    sample_procedural_height, CellCoord, CellState, HlodProxy, LodTransition,
    ProceduralWorldGenerator, StreamBudget, StreamConfig, StreamDiff, StreamLodSpec, StreamedProp,
    TerrainTile, TerrainTileConfig, WorldCellContent, WorldCellGenerator, WorldStreamer,
};
pub use taa::{
    apply_projection_jitter, halton, halton_jitter_ndc, halton_jitter_pixels, TaaConfig,
    TAA_HALTON_PHASES,
};
pub use terrain::{Foliage, Terrain};
pub use terrain_materials::{
    height_blend_weights, triplanar_axis_weights, TerrainLayerPreset, TerrainLayerTextures,
    TerrainMaterialLayer, TerrainMaterialStack, TerrainSplatMap, DEFAULT_TERRAIN_TILE_SIZE,
    TERRAIN_LAYER_COUNT,
};
pub use track::{Ease, Key, Track, TrackEdit};
pub use vegetation::{
    build_species_meshes, canopy_spheres, scatter_vegetation, BiomeSpeciesRule, SpeciesMesh,
    SpeciesMeshLibrary, VegetationChunk, VegetationField, VegetationInstance, VegetationLod,
    VegetationMask, VegetationResidencyStats, VegetationSpeciesBatch, VegetationSpeciesKind,
    VegetationVertex,
};
#[cfg(feature = "viewport")]
pub use viewport::{SharedScene, Viewport};
pub use volumetric::{ray_slab_interval, GroundMist, VolumetricAtmosphere, VolumetricClouds};
pub use water::{
    beer_lambert_transmittance, schlick_fresnel, shoreline_foam_mask, wet_sand_factor, WaterSurface,
};

#[cfg(all(test, feature = "viewport"))]
pub(crate) fn test_gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
