//! Headless 3D asset production pipeline for `rndr`.
//!
//! `rndr_pipeline` provides deterministic, GPU-free 3D authoring and asset
//! compilation tools that interoperate directly with [`rndr_motion`]:
//!
//! - [`sdf_sculpt`]: sparse chunked voxel SDF remeshing, smooth organic CSG,
//!   Surface Nets manifold extraction, multiresolution displacement layers, and
//!   procedural brush alphas.
//! - [`poly_edit`]: production half-edge topology ([`HalfEdgeMesh`]), edge loop
//!   and ring tools, inset/extrude/bridge/weld/bevel, hard normals,
//!   non-destructive [`ModifierStack`], and [`KitbashAssembly`] over
//!   [`rndr_motion::Form`].

#![deny(missing_docs)]

pub mod poly_edit;
pub mod sdf_sculpt;

pub use poly_edit::{
    AssemblyNode, EdgeAttrs, EdgeId, FaceId, HalfEdge, HalfEdgeId, HalfEdgeMesh, KitbashAssembly,
    KitbashPart, Modifier, ModifierStack, PolyEdge, PolyFace, PolyVertex, RenderTriMesh,
    SymmetryAxis, VertId,
};
pub use sdf_sculpt::{
    extract_surface_mesh, extract_surface_nets, ExtractedMesh, MultiresAlpha, MultiresLevel,
    MultiresSculpt, SdfBoolOp, SdfField, SdfNode, SdfPrimitive, SparseSdfGrid, CHUNK_DIM,
};
