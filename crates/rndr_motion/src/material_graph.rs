//! Procedural node-based PBR material graph that bakes into [`BakedPbrMaps`]
//! for direct use with [`crate::PaintCanvas3d`].

use std::fmt;
use std::sync::{Arc, OnceLock};

use rndr_core::Color;
use serde::{Deserialize, Serialize};

use crate::paint3d::PaintCanvas3d;

/// Minimum physically plausible roughness (matches glTF and [`crate::PaintCanvas3d`]).
const MIN_ROUGHNESS: f32 = 0.04;

/// Maximum Perlin fBm octave count evaluated per texel.
const MAX_OCTAVES: u32 = 16;

/// Baked texture resolution for procedural [`MaterialPreset`] surfaces.
const PRESET_BAKE_SIZE: u32 = 128;

/// Opaque handle identifying a node inside a [`MaterialGraph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MatNodeId(pub usize);

/// Errors returned while validating or baking a [`MaterialGraph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaterialGraphError {
    /// No output node has been assigned via [`MaterialGraph::set_output`].
    MissingOutput,
    /// A node reference points outside the graph's node table.
    InvalidNode(usize),
    /// A directed dependency cycle was found among reachable nodes.
    CycleDetected,
    /// Requested bake dimensions were zero or overflowed buffer sizing.
    InvalidSize,
}

impl fmt::Display for MaterialGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingOutput => write!(f, "material graph has no output node configured"),
            Self::InvalidNode(id) => write!(f, "material graph references invalid node id {id}"),
            Self::CycleDetected => write!(f, "material graph contains a dependency cycle"),
            Self::InvalidSize => write!(f, "material graph bake dimensions must be non-zero"),
        }
    }
}

impl std::error::Error for MaterialGraphError {}

/// Single control point along a [`MatNode::ColorRamp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampStop {
    /// Normalized position along the ramp (typically in `0.0..=1.0`).
    pub t: f32,
    /// RGBA colour emitted at position `t`.
    pub color: Color,
}

/// Procedural shader node inside a [`MaterialGraph`].
#[derive(Clone, Debug, PartialEq)]
pub enum MatNode {
    /// Surface texture coordinates, returning `(u, v, 0, 1)`.
    Uv,
    /// Scales input UV coordinates (or default surface UV when `input` is `None`).
    TileUv {
        /// Optional UV source node; uses default surface UV when `None`.
        input: Option<MatNodeId>,
        /// Horizontal repeat scale factor.
        scale_u: f32,
        /// Vertical repeat scale factor.
        scale_v: f32,
    },
    /// Uniform scalar value broadcast to `(v, v, v, 1)`.
    Constant(f32),
    /// Uniform RGBA colour constant.
    ColorConst(Color),
    /// Deterministic 2D gradient fractal Brownian motion noise in `[0, 1]`.
    PerlinNoise {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Base spatial frequency.
        scale: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Deterministic anisotropic 2D gradient fractal Brownian motion noise in
    /// `[0, 1]` with independent U and V frequencies and seamless tile periods.
    AnisoPerlinNoise {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Base horizontal spatial frequency (tiles seamlessly when an integer `>= 2`).
        scale_u: f32,
        /// Base vertical spatial frequency (tiles seamlessly when an integer `>= 2`).
        scale_v: f32,
        /// Number of fBm octaves (clamped to `1..=16`).
        octaves: u32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Deterministic 2D Worley/Voronoi cellular distance field in `[0, 1]`.
    Voronoi {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of cellular tiles across unit UV space.
        scale: f32,
        /// Feature-point randomness in `[0, 1]`.
        jitter: f32,
        /// Deterministic hash seed.
        seed: u32,
        /// When `true`, emits `F2 - F1` crack/border distance instead of `F1`.
        edge_distance: bool,
    },
    /// Staggered running-bond brick height mask in `[0, 1]`.
    Brick {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of brick rows across unit V.
        rows: f32,
        /// Number of brick columns across unit U.
        cols: f32,
        /// Relative mortar thickness per cell in `[0, 0.49]`.
        mortar: f32,
        /// Smooth edge bevel width in `[0, 0.49]`.
        bevel: f32,
    },
    /// Alternating binary checkerboard pattern in `{0, 1}`.
    Checker {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of squares across unit UV space.
        scale: f32,
    },
    /// Linear ramp along U (`vertical = false`) or V (`vertical = true`) in `[0, 1]`.
    Gradient {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Selects the V axis when `true`, otherwise the U axis.
        vertical: bool,
    },
    /// Procedural concentric/turbulent wood ring pattern in `[0, 1]`.
    WoodGrain {
        /// Optional UV source node; uses default surface UV when `None`.
        uv: Option<MatNodeId>,
        /// Number of growth rings across the domain.
        rings: f32,
        /// Domain-warp turbulence amplitude.
        turbulence: f32,
        /// Deterministic hash seed.
        seed: u32,
    },
    /// Component-wise RGB addition of two node outputs.
    Add(MatNodeId, MatNodeId),
    /// Component-wise RGBA multiplication of two node outputs.
    Multiply(MatNodeId, MatNodeId),
    /// Linearly blends `a` and `b` using the scalar red channel of `factor`.
    Mix {
        /// Value selected when `factor == 0`.
        a: MatNodeId,
        /// Value selected when `factor == 1`.
        b: MatNodeId,
        /// Blend factor node (clamped to `[0, 1]`).
        factor: MatNodeId,
    },
    /// Clamps RGB channels of `input` into `[min, max]`.
    Clamp {
        /// Input node to clamp.
        input: MatNodeId,
        /// Lower clamp bound.
        min: f32,
        /// Upper clamp bound.
        max: f32,
    },
    /// Cubic Hermite smoothstep mapping `[edge0, edge1]` to `[0, 1]`.
    Smoothstep {
        /// Input node to remap.
        input: MatNodeId,
        /// Lower transition threshold.
        edge0: f32,
        /// Upper transition threshold.
        edge1: f32,
    },
    /// Computes `1.0 - x` on each RGB channel of the input node.
    Invert(MatNodeId),
    /// Raises non-negative RGB channels of `input` to `exponent`.
    Power {
        /// Input node.
        input: MatNodeId,
        /// Power exponent.
        exponent: f32,
    },
    /// Maps the scalar red channel of `input` through piecewise-linear colour stops.
    ColorRamp {
        /// Scalar input node.
        input: MatNodeId,
        /// Control points sorted by [`RampStop::t`] during evaluation.
        stops: Vec<RampStop>,
    },
    /// Terminal PBR output node packing albedo, metallic, roughness, and height.
    PbrOutput {
        /// Base albedo RGBA colour node.
        base_color: MatNodeId,
        /// Optional scalar metallic node (`0.0` when `None`).
        metallic: Option<MatNodeId>,
        /// Optional scalar roughness node (`0.5` when `None`).
        roughness: Option<MatNodeId>,
        /// Optional scalar height/bump node (`0.0` when `None`).
        height: Option<MatNodeId>,
        /// Tangent-space normal baking strength used by [`BakedPbrMaps::bake_normal_map`].
        normal_strength: f32,
    },
}

impl MatNode {
    fn collect_inputs(&self, out: &mut Vec<MatNodeId>) {
        out.clear();
        match self {
            Self::Uv | Self::Constant(_) | Self::ColorConst(_) => {}
            Self::TileUv { input, .. } => {
                if let Some(id) = *input {
                    out.push(id);
                }
            }
            Self::PerlinNoise { uv, .. }
            | Self::AnisoPerlinNoise { uv, .. }
            | Self::Voronoi { uv, .. }
            | Self::Brick { uv, .. }
            | Self::Checker { uv, .. }
            | Self::Gradient { uv, .. }
            | Self::WoodGrain { uv, .. } => {
                if let Some(id) = *uv {
                    out.push(id);
                }
            }
            Self::Add(a, b) | Self::Multiply(a, b) => {
                out.push(*a);
                out.push(*b);
            }
            Self::Mix { a, b, factor } => {
                out.push(*a);
                out.push(*b);
                out.push(*factor);
            }
            Self::Clamp { input, .. }
            | Self::Smoothstep { input, .. }
            | Self::Invert(input)
            | Self::Power { input, .. }
            | Self::ColorRamp { input, .. } => {
                out.push(*input);
            }
            Self::PbrOutput {
                base_color,
                metallic,
                roughness,
                height,
                ..
            } => {
                out.push(*base_color);
                if let Some(id) = *metallic {
                    out.push(id);
                }
                if let Some(id) = *roughness {
                    out.push(id);
                }
                if let Some(id) = *height {
                    out.push(id);
                }
            }
        }
    }
}

/// CPU-baked multi-channel PBR texture buffers produced by [`MaterialGraph::bake`].
#[derive(Clone, Debug, PartialEq)]
pub struct BakedPbrMaps {
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
    /// RGBA8 albedo pixel buffer of length `width * height * 4`.
    pub albedo_rgba8: Vec<u8>,
    /// RGBA8 metallic-roughness buffer in glTF layout (`[255, rough_u8, metal_u8, 255]`).
    pub metallic_roughness_rgba8: Vec<u8>,
    /// Row-major scalar height/bump field in `[-1.0, 1.0]` of length `width * height`.
    pub height_field: Vec<f32>,
    /// Normal-map baking strength forwarded to [`Self::bake_normal_map`].
    pub normal_strength: f32,
}

impl BakedPbrMaps {
    /// Bakes [`Self::height_field`] into an RGBA8 tangent-space normal map of
    /// length `width * height * 4` using a 3x3 Sobel kernel, matching
    /// [`crate::PaintCanvas3d::bake_normal_map`].
    ///
    /// A flat height field encodes to `[128, 128, 255, 255]`.
    pub fn bake_normal_map(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let Some(total) = w.checked_mul(h) else {
            return Vec::new();
        };
        if total == 0 || self.height_field.len() < total {
            return Vec::new();
        }

        let mut out = vec![0u8; total * 4];
        let strength = if self.normal_strength.is_finite() {
            self.normal_strength.max(0.0)
        } else {
            0.0
        };
        let scale = strength * 0.25;

        for y in 0..h {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let row_m = ym * w;
            let row_c = y * w;
            let row_p = yp * w;

            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);

                let tl = self.height_field[row_m + xm];
                let tc = self.height_field[row_m + x];
                let tr = self.height_field[row_m + xp];
                let ml = self.height_field[row_c + xm];
                let mr = self.height_field[row_c + xp];
                let bl = self.height_field[row_p + xm];
                let bc = self.height_field[row_p + x];
                let br = self.height_field[row_p + xp];

                let dx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
                let dy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);

                let nx = -dx * scale;
                let ny = -dy * scale;
                let nz = 1.0f32;
                let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();

                let idx4 = (row_c + x) * 4;
                out[idx4] = encode_normal_component(nx * inv_len);
                out[idx4 + 1] = encode_normal_component(ny * inv_len);
                out[idx4 + 2] = encode_normal_component(nz * inv_len);
                out[idx4 + 3] = 255;
            }
        }
        out
    }
}

/// Directed acyclic procedural shader graph that bakes into [`BakedPbrMaps`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialGraph {
    nodes: Vec<MatNode>,
    output: Option<MatNodeId>,
}

impl MaterialGraph {
    /// Creates an empty material graph with no nodes and no output set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a node to the graph and returns its [`MatNodeId`].
    pub fn add(&mut self, node: MatNode) -> MatNodeId {
        let id = MatNodeId(self.nodes.len());
        self.nodes.push(node);
        id
    }

    /// Sets the terminal output node evaluated by [`Self::validate`] and [`Self::bake`].
    pub fn set_output(&mut self, output: MatNodeId) {
        self.output = Some(output);
    }

    /// Returns the total number of nodes stored in this graph.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Validates that an output node is configured, all reachable references are
    /// in bounds, and the reachable subgraph is acyclic, returning the
    /// topological evaluation order (dependencies before dependents).
    pub fn validate(&self) -> Result<Vec<usize>, MaterialGraphError> {
        let out_id = self.output.ok_or(MaterialGraphError::MissingOutput)?;
        if out_id.0 >= self.nodes.len() {
            return Err(MaterialGraphError::InvalidNode(out_id.0));
        }

        // 0 = unvisited, 1 = visiting (on active DFS path), 2 = visited.
        let mut state = vec![0u8; self.nodes.len()];
        let mut order = Vec::new();
        let mut stack = vec![(out_id.0, false)];
        let mut deps = Vec::with_capacity(4);

        while let Some((idx, expanded)) = stack.pop() {
            if expanded {
                if state[idx] != 2 {
                    state[idx] = 2;
                    order.push(idx);
                }
                continue;
            }
            match state[idx] {
                2 => continue,
                1 => return Err(MaterialGraphError::CycleDetected),
                _ => {
                    state[idx] = 1;
                    stack.push((idx, true));
                    self.nodes[idx].collect_inputs(&mut deps);
                    for dep in deps.iter().rev().copied() {
                        if dep.0 >= self.nodes.len() {
                            return Err(MaterialGraphError::InvalidNode(dep.0));
                        }
                        match state[dep.0] {
                            1 => return Err(MaterialGraphError::CycleDetected),
                            0 => stack.push((dep.0, false)),
                            _ => {}
                        }
                    }
                }
            }
        }

        Ok(order)
    }

    /// Evaluates the validated graph at every texel center across a
    /// `width` × `height` grid and encodes the resulting PBR maps.
    pub fn bake(&self, width: u32, height: u32) -> Result<BakedPbrMaps, MaterialGraphError> {
        let Some(total) = (width as usize).checked_mul(height as usize) else {
            return Err(MaterialGraphError::InvalidSize);
        };
        if total == 0 || total.checked_mul(4).is_none() {
            return Err(MaterialGraphError::InvalidSize);
        }

        let order = self.validate()?;
        let out_idx = self.output.ok_or(MaterialGraphError::MissingOutput)?.0;

        // Pre-sort any ColorRamp stops once so the hot texel loop does zero allocations.
        let compiled_ramps: Vec<Option<Vec<RampStop>>> = self
            .nodes
            .iter()
            .map(|node| match node {
                MatNode::ColorRamp { stops, .. } => {
                    let mut sorted = stops.clone();
                    sorted.sort_by(|a, b| {
                        let ta = clamp_finite(a.t, f32::MIN, f32::MAX, 0.0);
                        let tb = clamp_finite(b.t, f32::MIN, f32::MAX, 0.0);
                        ta.total_cmp(&tb)
                    });
                    Some(sorted)
                }
                _ => None,
            })
            .collect();

        let (base_color_idx, metallic_idx, roughness_idx, height_idx, normal_strength) =
            match &self.nodes[out_idx] {
                MatNode::PbrOutput {
                    base_color,
                    metallic,
                    roughness,
                    height,
                    normal_strength,
                } => (
                    base_color.0,
                    metallic.map(|id| id.0),
                    roughness.map(|id| id.0),
                    height.map(|id| id.0),
                    if normal_strength.is_finite() {
                        normal_strength.max(0.0)
                    } else {
                        0.0
                    },
                ),
                _ => (out_idx, None, None, None, 1.0),
            };

        let mut albedo_rgba8 = vec![0u8; total * 4];
        let mut metallic_roughness_rgba8 = vec![0u8; total * 4];
        let mut height_field = vec![0.0f32; total];
        let mut values = vec![[0.0f32; 4]; self.nodes.len()];

        let inv_w = 1.0 / width as f32;
        let inv_h = 1.0 / height as f32;

        for y in 0..height as usize {
            let v = (y as f32 + 0.5) * inv_h;
            let row_offset = y * width as usize;

            for x in 0..width as usize {
                let u = (x as f32 + 0.5) * inv_w;

                for &node_idx in &order {
                    values[node_idx] = eval_node(
                        &self.nodes[node_idx],
                        compiled_ramps[node_idx].as_deref(),
                        &values,
                        u,
                        v,
                    );
                }

                let albedo = values[base_color_idx];
                let metallic = metallic_idx.map_or(0.0, |idx| values[idx][0]);
                let roughness = roughness_idx.map_or(0.5, |idx| values[idx][0]);
                let height_val = height_idx.map_or(0.0, |idx| values[idx][0]);

                let idx = row_offset + x;
                let idx4 = idx * 4;

                albedo_rgba8[idx4] = encode_u8(clamp_finite(albedo[0], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 1] = encode_u8(clamp_finite(albedo[1], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 2] = encode_u8(clamp_finite(albedo[2], 0.0, 1.0, 0.0));
                albedo_rgba8[idx4 + 3] = encode_u8(clamp_finite(albedo[3], 0.0, 1.0, 1.0));

                // glTF convention: G = roughness, B = metallic.
                let rough_u8 = encode_u8(clamp_finite(roughness, MIN_ROUGHNESS, 1.0, 0.5));
                let metal_u8 = encode_u8(clamp_finite(metallic, 0.0, 1.0, 0.0));
                metallic_roughness_rgba8[idx4] = 255;
                metallic_roughness_rgba8[idx4 + 1] = rough_u8;
                metallic_roughness_rgba8[idx4 + 2] = metal_u8;
                metallic_roughness_rgba8[idx4 + 3] = 255;

                height_field[idx] = clamp_finite(height_val, -1.0, 1.0, 0.0);
            }
        }

        Ok(BakedPbrMaps {
            width,
            height,
            albedo_rgba8,
            metallic_roughness_rgba8,
            height_field,
            normal_strength,
        })
    }

    /// Procedural terracotta brick wall with recessed grey mortar, rougher
    /// mortar joints, smoother clay bricks, and embossed brick bevel height.
    pub fn brick_wall() -> Self {
        let mut g = Self::new();
        let brick_mask = g.add(MatNode::Brick {
            uv: None,
            rows: 4.0,
            cols: 2.0,
            mortar: 0.14,
            bevel: 0.16,
        });
        let clay_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 6.0,
            octaves: 3,
            seed: 11,
        });
        let brick_color = g.add(MatNode::ColorRamp {
            input: clay_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.45, 0.17, 0.11), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.64, 0.25, 0.15), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.73, 0.33, 0.21), // design-lint: Procedural material preset.
                },
            ],
        });
        let mortar_color = g.add(MatNode::ColorConst(Color::rgb(0.58, 0.56, 0.53))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: mortar_color,
            b: brick_color,
            factor: brick_mask,
        });

        let metallic = g.add(MatNode::Constant(0.0));

        let brick_rough_lo = g.add(MatNode::Constant(0.56));
        let brick_rough_hi = g.add(MatNode::Constant(0.68));
        let brick_rough = g.add(MatNode::Mix {
            a: brick_rough_lo,
            b: brick_rough_hi,
            factor: clay_noise,
        });
        let mortar_rough = g.add(MatNode::Constant(0.92));
        let roughness = g.add(MatNode::Mix {
            a: mortar_rough,
            b: brick_rough,
            factor: brick_mask,
        });

        let brick_elevation = g.add(MatNode::Constant(0.85));
        let brick_h = g.add(MatNode::Multiply(brick_mask, brick_elevation));
        let grain_amp = g.add(MatNode::Constant(0.15));
        let grain_h = g.add(MatNode::Multiply(clay_noise, grain_amp));
        let height_sum = g.add(MatNode::Add(brick_h, grain_h));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 3.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural anisotropic brushed metal with stretched Perlin streaks,
    /// high metallic response (~0.92), and varied low roughness.
    pub fn brushed_metal() -> Self {
        let mut g = Self::new();
        let streaks = g.add(MatNode::AnisoPerlinNoise {
            uv: None,
            scale_u: 4.0,
            scale_v: 56.0,
            octaves: 4,
            seed: 23,
        });
        let base_color = g.add(MatNode::ColorRamp {
            input: streaks,
            stops: vec![
                RampStop {
                    t: 0.15,
                    color: Color::rgb(0.60, 0.63, 0.68), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.75, 0.78, 0.82), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.86, 0.88, 0.91), // design-lint: Procedural material preset.
                },
            ],
        });

        let metal_lo = g.add(MatNode::Constant(0.88));
        let metal_hi = g.add(MatNode::Constant(0.96));
        let metallic = g.add(MatNode::Mix {
            a: metal_lo,
            b: metal_hi,
            factor: streaks,
        });

        let rough_lo = g.add(MatNode::Constant(0.18));
        let rough_hi = g.add(MatNode::Constant(0.38));
        let roughness = g.add(MatNode::Mix {
            a: rough_lo,
            b: rough_hi,
            factor: streaks,
        });

        let groove_scale = g.add(MatNode::Constant(0.35));
        let height = g.add(MatNode::Multiply(streaks, groove_scale));

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 1.5,
        });
        g.set_output(out);
        g
    }

    /// Procedural cobblestone pavement with Voronoi `F2 - F1` mortar cracks,
    /// varied granite/slate tones, and pronounced normal relief.
    pub fn cobblestone() -> Self {
        let mut g = Self::new();
        let cracks = g.add(MatNode::Voronoi {
            uv: None,
            scale: 4.0,
            jitter: 0.85,
            seed: 37,
            edge_distance: true,
        });
        let stone_mask = g.add(MatNode::Smoothstep {
            input: cracks,
            edge0: 0.05,
            edge1: 0.18,
        });
        let stone_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 5.0,
            octaves: 4,
            seed: 41,
        });
        let stone_color = g.add(MatNode::ColorRamp {
            input: stone_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.28, 0.29, 0.31), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.46, 0.44, 0.40), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.85,
                    color: Color::rgb(0.59, 0.56, 0.51), // design-lint: Procedural material preset.
                },
            ],
        });
        let mortar_color = g.add(MatNode::ColorConst(Color::rgb(0.16, 0.14, 0.12))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: mortar_color,
            b: stone_color,
            factor: stone_mask,
        });

        let metallic = g.add(MatNode::Constant(0.02));

        let stone_rough_lo = g.add(MatNode::Constant(0.55));
        let stone_rough_hi = g.add(MatNode::Constant(0.76));
        let stone_rough = g.add(MatNode::Mix {
            a: stone_rough_lo,
            b: stone_rough_hi,
            factor: stone_noise,
        });
        let mortar_rough = g.add(MatNode::Constant(0.95));
        let roughness = g.add(MatNode::Mix {
            a: mortar_rough,
            b: stone_rough,
            factor: stone_mask,
        });

        let dome_amp = g.add(MatNode::Constant(0.45));
        let dome = g.add(MatNode::Multiply(cracks, dome_amp));
        let base_step_amp = g.add(MatNode::Constant(0.4));
        let base_step = g.add(MatNode::Multiply(stone_mask, base_step_amp));
        let relief = g.add(MatNode::Add(base_step, dome));
        let grit_amp = g.add(MatNode::Constant(0.15));
        let grit = g.add(MatNode::Multiply(stone_noise, grit_amp));
        let height_sum = g.add(MatNode::Add(relief, grit));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 4.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural warm timber planks with turbulent wood grain rings, plank
    /// seams, a warm walnut-to-pine colour ramp, and grain-modulated roughness.
    pub fn wood_planks() -> Self {
        let mut g = Self::new();
        let grain = g.add(MatNode::WoodGrain {
            uv: None,
            rings: 8.0,
            turbulence: 0.35,
            seed: 53,
        });
        let fiber = g.add(MatNode::AnisoPerlinNoise {
            uv: None,
            scale_u: 8.0,
            scale_v: 40.0,
            octaves: 3,
            seed: 59,
        });
        let fiber_blend = g.add(MatNode::Constant(0.2));
        let wood_pattern = g.add(MatNode::Mix {
            a: grain,
            b: fiber,
            factor: fiber_blend,
        });
        let wood_color = g.add(MatNode::ColorRamp {
            input: wood_pattern,
            stops: vec![
                RampStop {
                    t: 0.0,
                    color: Color::rgb(0.26, 0.14, 0.07), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.45,
                    color: Color::rgb(0.52, 0.31, 0.16), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.8,
                    color: Color::rgb(0.68, 0.46, 0.25), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 1.0,
                    color: Color::rgb(0.76, 0.56, 0.34), // design-lint: Procedural material preset.
                },
            ],
        });
        let plank_mask = g.add(MatNode::Brick {
            uv: None,
            rows: 4.0,
            cols: 1.0,
            mortar: 0.05,
            bevel: 0.06,
        });
        let seam_color = g.add(MatNode::ColorConst(Color::rgb(0.14, 0.08, 0.04))); // design-lint: Procedural material preset.
        let base_color = g.add(MatNode::Mix {
            a: seam_color,
            b: wood_color,
            factor: plank_mask,
        });

        let metallic = g.add(MatNode::Constant(0.0));

        let latewood_rough = g.add(MatNode::Constant(0.38));
        let earlywood_rough = g.add(MatNode::Constant(0.68));
        let grain_rough = g.add(MatNode::Mix {
            a: latewood_rough,
            b: earlywood_rough,
            factor: wood_pattern,
        });
        let seam_rough = g.add(MatNode::Constant(0.88));
        let roughness = g.add(MatNode::Mix {
            a: seam_rough,
            b: grain_rough,
            factor: plank_mask,
        });

        let plank_h_scale = g.add(MatNode::Constant(0.75));
        let plank_h = g.add(MatNode::Multiply(plank_mask, plank_h_scale));
        let grain_h_scale = g.add(MatNode::Constant(0.25));
        let grain_h = g.add(MatNode::Multiply(wood_pattern, grain_h_scale));
        let height_sum = g.add(MatNode::Add(plank_h, grain_h));
        let height = g.add(MatNode::Clamp {
            input: height_sum,
            min: 0.0,
            max: 1.0,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 2.0,
        });
        g.set_output(out);
        g
    }

    /// Procedural weathered iron blending shiny dark metal (`metallic ~ 0.95`)
    /// with matte orange iron oxide rust (`metallic ~ 0.05`).
    pub fn rusted_iron() -> Self {
        let mut g = Self::new();
        let corrosion_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 4.0,
            octaves: 4,
            seed: 71,
        });
        let rust_mask = g.add(MatNode::Smoothstep {
            input: corrosion_noise,
            edge0: 0.42,
            edge1: 0.60,
        });
        let detail_noise = g.add(MatNode::PerlinNoise {
            uv: None,
            scale: 8.0,
            octaves: 3,
            seed: 79,
        });

        let iron_color = g.add(MatNode::ColorRamp {
            input: detail_noise,
            stops: vec![
                RampStop {
                    t: 0.2,
                    color: Color::rgb(0.20, 0.21, 0.24), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.8,
                    color: Color::rgb(0.32, 0.34, 0.38), // design-lint: Procedural material preset.
                },
            ],
        });
        let rust_color = g.add(MatNode::ColorRamp {
            input: detail_noise,
            stops: vec![
                RampStop {
                    t: 0.15,
                    color: Color::rgb(0.38, 0.14, 0.06), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.55,
                    color: Color::rgb(0.58, 0.22, 0.08), // design-lint: Procedural material preset.
                },
                RampStop {
                    t: 0.9,
                    color: Color::rgb(0.71, 0.30, 0.10), // design-lint: Procedural material preset.
                },
            ],
        });
        let base_color = g.add(MatNode::Mix {
            a: iron_color,
            b: rust_color,
            factor: rust_mask,
        });

        let iron_metal = g.add(MatNode::Constant(0.95));
        let rust_metal = g.add(MatNode::Constant(0.05));
        let metallic = g.add(MatNode::Mix {
            a: iron_metal,
            b: rust_metal,
            factor: rust_mask,
        });

        let iron_rough = g.add(MatNode::Constant(0.22));
        let rust_rough = g.add(MatNode::Constant(0.90));
        let roughness = g.add(MatNode::Mix {
            a: iron_rough,
            b: rust_rough,
            factor: rust_mask,
        });

        let iron_height = g.add(MatNode::Constant(0.55));
        let pit_scale = g.add(MatNode::Constant(0.5));
        let rust_pits = g.add(MatNode::Multiply(detail_noise, pit_scale));
        let height = g.add(MatNode::Mix {
            a: iron_height,
            b: rust_pits,
            factor: rust_mask,
        });

        let out = g.add(MatNode::PbrOutput {
            base_color,
            metallic: Some(metallic),
            roughness: Some(roughness),
            height: Some(height),
            normal_strength: 2.5,
        });
        g.set_output(out);
        g
    }
}

/// Procedural PBR material presets selectable on scene objects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialPreset {
    /// No procedural material overlay; keeps the bare surface colour.
    #[default]
    None,
    /// Terracotta brick wall with recessed grey mortar.
    BrickWall,
    /// Anisotropic brushed metal with fine specular streaks.
    BrushedMetal,
    /// Cobblestone pavement with Voronoi mortar relief.
    Cobblestone,
    /// Warm timber planks with turbulent wood grain.
    WoodPlanks,
    /// Weathered iron blending bare metal with matte oxide rust.
    RustedIron,
}

impl MaterialPreset {
    /// All selectable material presets in cycling order.
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::BrickWall,
        Self::BrushedMetal,
        Self::Cobblestone,
        Self::WoodPlanks,
        Self::RustedIron,
    ];

    /// Returns `true` when no procedural material preset is active.
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// Short display label for UI controls.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "Bare",
            Self::BrickWall => "Brick",
            Self::BrushedMetal => "Metal",
            Self::Cobblestone => "Stone",
            Self::WoodPlanks => "Wood",
            Self::RustedIron => "Rust",
        }
    }

    /// Cycles to the next preset in [`Self::ALL`], wrapping back to [`Self::None`].
    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&preset| preset == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// Returns the procedural [`MaterialGraph`] for this preset, or `None` for [`Self::None`].
    pub fn graph(self) -> Option<MaterialGraph> {
        match self {
            Self::None => None,
            Self::BrickWall => Some(MaterialGraph::brick_wall()),
            Self::BrushedMetal => Some(MaterialGraph::brushed_metal()),
            Self::Cobblestone => Some(MaterialGraph::cobblestone()),
            Self::WoodPlanks => Some(MaterialGraph::wood_planks()),
            Self::RustedIron => Some(MaterialGraph::rusted_iron()),
        }
    }

    /// Returns the cached `128×128` procedural PBR [`PaintCanvas3d`] surface for
    /// this preset, lazily baking it once on first use.
    ///
    /// Returns `None` for [`Self::None`].
    pub fn surface(self) -> Option<Arc<PaintCanvas3d>> {
        static BRICK_WALL: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static BRUSHED_METAL: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static COBBLESTONE: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static WOOD_PLANKS: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();
        static RUSTED_IRON: OnceLock<Arc<PaintCanvas3d>> = OnceLock::new();

        let slot = match self {
            Self::None => return None,
            Self::BrickWall => &BRICK_WALL,
            Self::BrushedMetal => &BRUSHED_METAL,
            Self::Cobblestone => &COBBLESTONE,
            Self::WoodPlanks => &WOOD_PLANKS,
            Self::RustedIron => &RUSTED_IRON,
        };
        let surface = slot.get_or_init(|| {
            let baked = self
                .graph()
                .expect("non-None material preset always has a graph")
                .bake(PRESET_BAKE_SIZE, PRESET_BAKE_SIZE)
                .expect("built-in material preset graph must bake cleanly");
            Arc::new(PaintCanvas3d::from_baked(&baked))
        });
        Some(Arc::clone(surface))
    }
}

fn eval_node(
    node: &MatNode,
    sorted_stops: Option<&[RampStop]>,
    values: &[[f32; 4]],
    default_u: f32,
    default_v: f32,
) -> [f32; 4] {
    match node {
        MatNode::Uv => [default_u, default_v, 0.0, 1.0],
        MatNode::TileUv {
            input,
            scale_u,
            scale_v,
        } => {
            let (u, v) = resolve_uv(*input, values, default_u, default_v);
            let su = finite_or(*scale_u, 1.0);
            let sv = finite_or(*scale_v, 1.0);
            [u * su, v * sv, 0.0, 1.0]
        }
        MatNode::Constant(c) => {
            let v = finite_or(*c, 0.0);
            [v, v, v, 1.0]
        }
        MatNode::ColorConst(c) => [
            finite_or(c.r, 0.0),
            finite_or(c.g, 0.0),
            finite_or(c.b, 0.0),
            clamp_finite(c.a, 0.0, 1.0, 1.0),
        ],
        MatNode::PerlinNoise {
            uv,
            scale,
            octaves,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let n = perlin_fbm(u, v, *scale, *octaves, *seed);
            [n, n, n, 1.0]
        }
        MatNode::AnisoPerlinNoise {
            uv,
            scale_u,
            scale_v,
            octaves,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let n = perlin_fbm_aniso(u, v, *scale_u, *scale_v, *octaves, *seed);
            [n, n, n, 1.0]
        }
        MatNode::Voronoi {
            uv,
            scale,
            jitter,
            seed,
            edge_distance,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let d = voronoi_2d(u, v, *scale, *jitter, *seed, *edge_distance);
            [d, d, d, 1.0]
        }
        MatNode::Brick {
            uv,
            rows,
            cols,
            mortar,
            bevel,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let m = brick_mask(u, v, *rows, *cols, *mortar, *bevel);
            [m, m, m, 1.0]
        }
        MatNode::Checker { uv, scale } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let s = finite_or(*scale, 1.0).max(1e-4);
            let ix = finite_or(u * s, 0.0).floor() as i64;
            let iy = finite_or(v * s, 0.0).floor() as i64;
            let c = if ix.wrapping_add(iy).rem_euclid(2) == 0 {
                1.0
            } else {
                0.0
            };
            [c, c, c, 1.0]
        }
        MatNode::Gradient { uv, vertical } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let raw = if *vertical { v } else { u };
            let g = if (0.0..=1.0).contains(&raw) {
                raw
            } else {
                raw.rem_euclid(1.0)
            };
            [g, g, g, 1.0]
        }
        MatNode::WoodGrain {
            uv,
            rings,
            turbulence,
            seed,
        } => {
            let (u, v) = resolve_uv(*uv, values, default_u, default_v);
            let w = wood_grain(u, v, *rings, *turbulence, *seed);
            [w, w, w, 1.0]
        }
        MatNode::Add(a, b) => {
            let va = values[a.0];
            let vb = values[b.0];
            [
                va[0] + vb[0],
                va[1] + vb[1],
                va[2] + vb[2],
                va[3].max(vb[3]).clamp(0.0, 1.0),
            ]
        }
        MatNode::Multiply(a, b) => {
            let va = values[a.0];
            let vb = values[b.0];
            [
                va[0] * vb[0],
                va[1] * vb[1],
                va[2] * vb[2],
                (va[3] * vb[3]).clamp(0.0, 1.0),
            ]
        }
        MatNode::Mix { a, b, factor } => {
            let va = values[a.0];
            let vb = values[b.0];
            let t = clamp_finite(values[factor.0][0], 0.0, 1.0, 0.0);
            [
                va[0] + (vb[0] - va[0]) * t,
                va[1] + (vb[1] - va[1]) * t,
                va[2] + (vb[2] - va[2]) * t,
                va[3] + (vb[3] - va[3]) * t,
            ]
        }
        MatNode::Clamp { input, min, max } => {
            let v = values[input.0];
            let a = finite_or(*min, 0.0);
            let b = finite_or(*max, 1.0);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            [
                clamp_finite(v[0], lo, hi, lo),
                clamp_finite(v[1], lo, hi, lo),
                clamp_finite(v[2], lo, hi, lo),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::Smoothstep {
            input,
            edge0,
            edge1,
        } => {
            let v = values[input.0];
            let e0 = finite_or(*edge0, 0.0);
            let e1 = finite_or(*edge1, 1.0);
            [
                smoothstep(e0, e1, v[0]),
                smoothstep(e0, e1, v[1]),
                smoothstep(e0, e1, v[2]),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::Invert(input) => {
            let v = values[input.0];
            [1.0 - v[0], 1.0 - v[1], 1.0 - v[2], v[3]]
        }
        MatNode::Power { input, exponent } => {
            let v = values[input.0];
            let exp = finite_or(*exponent, 1.0);
            [
                safe_pow(v[0], exp),
                safe_pow(v[1], exp),
                safe_pow(v[2], exp),
                clamp_finite(v[3], 0.0, 1.0, 1.0),
            ]
        }
        MatNode::ColorRamp { input, stops } => {
            let t = finite_or(values[input.0][0], 0.0);
            let slice = sorted_stops.unwrap_or(stops.as_slice());
            eval_color_ramp(t, slice)
        }
        MatNode::PbrOutput { base_color, .. } => values[base_color.0],
    }
}

#[inline]
fn resolve_uv(
    input: Option<MatNodeId>,
    values: &[[f32; 4]],
    default_u: f32,
    default_v: f32,
) -> (f32, f32) {
    match input {
        Some(id) => (
            finite_or(values[id.0][0], default_u),
            finite_or(values[id.0][1], default_v),
        ),
        None => (default_u, default_v),
    }
}

fn eval_color_ramp(t: f32, stops: &[RampStop]) -> [f32; 4] {
    if stops.is_empty() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let first = stops[0];
    if stops.len() == 1 || t <= first.t {
        return [first.color.r, first.color.g, first.color.b, first.color.a];
    }
    let last = stops[stops.len() - 1];
    if t >= last.t {
        return [last.color.r, last.color.g, last.color.b, last.color.a];
    }
    for pair in stops.windows(2) {
        let s0 = pair[0];
        let s1 = pair[1];
        if t <= s1.t {
            let span = s1.t - s0.t;
            let f = if span.abs() <= f32::EPSILON {
                0.0
            } else {
                ((t - s0.t) / span).clamp(0.0, 1.0)
            };
            return [
                s0.color.r + (s1.color.r - s0.color.r) * f,
                s0.color.g + (s1.color.g - s0.color.g) * f,
                s0.color.b + (s1.color.b - s0.color.b) * f,
                s0.color.a + (s1.color.a - s0.color.a) * f,
            ];
        }
    }
    [last.color.r, last.color.g, last.color.b, last.color.a]
}

#[inline]
fn tile_period(scale: f32) -> i32 {
    if scale >= 2.0 && scale <= (1i32 << 30) as f32 && (scale - scale.round()).abs() < 1e-4 {
        scale.round() as i32
    } else {
        0
    }
}

fn perlin_fbm(u: f32, v: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    perlin_fbm_aniso(u, v, scale, scale, octaves, seed)
}

fn perlin_fbm_aniso(u: f32, v: f32, scale_u: f32, scale_v: f32, octaves: u32, seed: u32) -> f32 {
    let base_scale_u = finite_or(scale_u, 1.0).max(1e-4);
    let base_scale_v = finite_or(scale_v, 1.0).max(1e-4);
    let oct_count = octaves.clamp(1, MAX_OCTAVES);
    let mut period_u = tile_period(base_scale_u);
    let mut period_v = tile_period(base_scale_v);

    let mut sum = 0.0f32;
    let mut amp = 1.0f32;
    let mut amp_sum = 0.0f32;
    let mut freq_u = base_scale_u;
    let mut freq_v = base_scale_v;

    for oct in 0..oct_count {
        let oct_seed = seed.wrapping_add(oct.wrapping_mul(0x9e37_79b9));
        let n = perlin_2d(u * freq_u, v * freq_v, period_u, period_v, oct_seed);
        sum += n * amp;
        amp_sum += amp;
        amp *= 0.5;
        freq_u *= 2.0;
        freq_v *= 2.0;
        period_u = if period_u > 0 {
            period_u.checked_mul(2).unwrap_or(0)
        } else {
            0
        };
        period_v = if period_v > 0 {
            period_v.checked_mul(2).unwrap_or(0)
        } else {
            0
        };
    }

    let normalized = if amp_sum > 0.0 { sum / amp_sum } else { 0.0 };
    // Theoretical 2D unit-gradient Perlin range is [-sqrt(2)/2, sqrt(2)/2].
    (normalized * 0.78 + 0.5).clamp(0.0, 1.0)
}

fn perlin_2d(x: f32, y: f32, period_x: i32, period_y: i32, seed: u32) -> f32 {
    let mut x = finite_or(x, 0.0);
    let mut y = finite_or(y, 0.0);

    if period_x > 0 {
        x = x.rem_euclid(period_x as f32);
    }
    if period_y > 0 {
        y = y.rem_euclid(period_y as f32);
    }

    let x_floor = x.floor();
    let y_floor = y.floor();
    let x0 = x_floor as i32;
    let y0 = y_floor as i32;
    let fx = (x - x_floor).clamp(0.0, 1.0);
    let fy = (y - y_floor).clamp(0.0, 1.0);

    let ux = fade(fx);
    let uy = fade(fy);

    let (ix0, ix1) = if period_x > 0 {
        let i0 = x0.rem_euclid(period_x);
        let i1 = if i0 == period_x - 1 { 0 } else { i0 + 1 };
        (i0, i1)
    } else {
        (x0, x0.wrapping_add(1))
    };

    let (iy0, iy1) = if period_y > 0 {
        let i0 = y0.rem_euclid(period_y);
        let i1 = if i0 == period_y - 1 { 0 } else { i0 + 1 };
        (i0, i1)
    } else {
        (y0, y0.wrapping_add(1))
    };

    let n00 = grad_dot(ix0, iy0, fx, fy, seed);
    let n10 = grad_dot(ix1, iy0, fx - 1.0, fy, seed);
    let n01 = grad_dot(ix0, iy1, fx, fy - 1.0, seed);
    let n11 = grad_dot(ix1, iy1, fx - 1.0, fy - 1.0, seed);

    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    nx0 + (nx1 - nx0) * uy
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn grad_dot(ix: i32, iy: i32, dx: f32, dy: f32, seed: u32) -> f32 {
    // 16 evenly spaced unit gradients around the circle for isotropic Perlin noise.
    const GRADS: [(f32, f32); 16] = [
        (1.0, 0.0),
        (0.923_879_5, 0.382_683_43),
        (0.707_106_77, 0.707_106_77),
        (0.382_683_43, 0.923_879_5),
        (0.0, 1.0),
        (-0.382_683_43, 0.923_879_5),
        (-0.707_106_77, 0.707_106_77),
        (-0.923_879_5, 0.382_683_43),
        (-1.0, 0.0),
        (-0.923_879_5, -0.382_683_43),
        (-0.707_106_77, -0.707_106_77),
        (-0.382_683_43, -0.923_879_5),
        (0.0, -1.0),
        (0.382_683_43, -0.923_879_5),
        (0.707_106_77, -0.707_106_77),
        (0.923_879_5, -0.382_683_43),
    ];
    let idx = (hash_2d(ix, iy, seed) & 15) as usize;
    let (gx, gy) = GRADS[idx];
    gx * dx + gy * dy
}

fn voronoi_2d(u: f32, v: f32, scale: f32, jitter: f32, seed: u32, edge_distance: bool) -> f32 {
    let s = finite_or(scale, 1.0).max(1e-4);
    let jit = clamp_finite(jitter, 0.0, 1.0, 1.0);
    let period = tile_period(s);

    let mut px = finite_or(u * s, 0.0);
    let mut py = finite_or(v * s, 0.0);
    if period > 0 {
        let pf = period as f32;
        px = px.rem_euclid(pf);
        py = py.rem_euclid(pf);
    }

    let px_floor = px.floor();
    let py_floor = py.floor();
    let cx = px_floor as i32;
    let cy = py_floor as i32;
    let fx = (px - px_floor).clamp(0.0, 1.0);
    let fy = (py - py_floor).clamp(0.0, 1.0);

    let mut f1 = f32::MAX;
    let mut f2 = f32::MAX;

    for oy in -1..=1 {
        for ox in -1..=1 {
            let nx = cx.wrapping_add(ox);
            let ny = cy.wrapping_add(oy);
            let (hx, hy) = if period > 0 {
                (nx.rem_euclid(period), ny.rem_euclid(period))
            } else {
                (nx, ny)
            };
            let h1 = hash_2d(hx, hy, seed);
            let h2 = hash_2d(hx, hy, seed.wrapping_add(0x6c8e_9cf5));
            let rx = 0.5 + (hash_to_unit_f32(h1) - 0.5) * jit;
            let ry = 0.5 + (hash_to_unit_f32(h2) - 0.5) * jit;

            let dx = (ox as f32 + rx) - fx;
            let dy = (oy as f32 + ry) - fy;
            let dist = (dx * dx + dy * dy).sqrt();

            if dist < f1 {
                f2 = f1;
                f1 = dist;
            } else if dist < f2 {
                f2 = dist;
            }
        }
    }

    if edge_distance {
        (f2 - f1).clamp(0.0, 1.0)
    } else {
        f1.clamp(0.0, 1.0)
    }
}

fn brick_mask(u: f32, v: f32, rows: f32, cols: f32, mortar: f32, bevel: f32) -> f32 {
    let r = finite_or(rows, 4.0).max(1e-4);
    let c = finite_or(cols, 2.0).max(1e-4);
    let m = clamp_finite(mortar, 0.0, 0.49, 0.05);
    let bev = clamp_finite(bevel, 0.0, 0.49, 0.05);

    let vr = finite_or(v * r, 0.0);
    let uc = finite_or(u * c, 0.0);
    let row_idx = vr.floor() as i64;
    let stagger = if row_idx.rem_euclid(2) != 0 { 0.5 } else { 0.0 };

    let bu = (uc + stagger).rem_euclid(1.0);
    let bv = vr.rem_euclid(1.0);

    let du = bu.min(1.0 - bu);
    let dv = bv.min(1.0 - bv);

    let aspect = c / r;
    let hm_v = m * 0.5;
    let hm_u = (hm_v * aspect).min(0.45);
    let bev_v = bev.min((0.5 - hm_v).max(0.0));
    let bev_u = (bev * aspect).min((0.5 - hm_u).max(0.0));

    let mask_u = smoothstep(hm_u, hm_u + bev_u, du);
    let mask_v = smoothstep(hm_v, hm_v + bev_v, dv);
    (mask_u * mask_v).clamp(0.0, 1.0)
}

fn wood_grain(u: f32, v: f32, rings: f32, turbulence: f32, seed: u32) -> f32 {
    let ring_freq = finite_or(rings, 8.0).max(1e-4);
    let turb = finite_or(turbulence, 0.25).max(0.0);

    let warp = perlin_fbm(u * 1.5, v * 0.75, 4.0, 4, seed);
    let cu = (u - 0.5) * 2.0;
    let cv = (v - 0.5) * 0.35;
    let radial = (cu * cu + cv * cv).sqrt();
    let phase = (radial + (warp - 0.5) * turb) * ring_freq * std::f32::consts::TAU;
    let ring = 0.5 + 0.5 * phase.sin();
    clamp_finite(ring, 0.0, 1.0, 0.5)
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

#[inline]
fn hash_2d(ix: i32, iy: i32, seed: u32) -> u32 {
    let ux = ix as u32;
    let uy = iy as u32;
    let mixed = ux
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add(uy.wrapping_mul(0x85eb_ca77))
        .wrapping_add(seed.wrapping_mul(0xc2b2_ae3d));
    hash_u32(hash_u32(mixed) ^ ux.rotate_left(13) ^ uy.rotate_right(7))
}

#[inline]
fn hash_to_unit_f32(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let x = finite_or(x, edge0);
    let span = edge1 - edge0;
    if span.abs() <= f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn safe_pow(base: f32, exp: f32) -> f32 {
    let b = finite_or(base, 0.0).max(0.0);
    let p = b.powf(exp);
    if p.is_finite() {
        p
    } else {
        0.0
    }
}

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn clamp_finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

#[inline]
fn encode_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn encode_normal_component(v: f32) -> u8 {
    ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_output_and_invalid_node_errors() {
        let empty = MaterialGraph::new();
        assert_eq!(empty.validate(), Err(MaterialGraphError::MissingOutput));
        assert_eq!(empty.bake(8, 8), Err(MaterialGraphError::MissingOutput));

        let mut bad_out = MaterialGraph::new();
        bad_out.set_output(MatNodeId(42));
        assert_eq!(bad_out.validate(), Err(MaterialGraphError::InvalidNode(42)));

        let mut bad_ref = MaterialGraph::new();
        let inv = bad_ref.add(MatNode::Invert(MatNodeId(99)));
        let out = bad_ref.add(MatNode::PbrOutput {
            base_color: inv,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        bad_ref.set_output(out);
        assert_eq!(bad_ref.validate(), Err(MaterialGraphError::InvalidNode(99)));
        assert_eq!(bad_ref.bake(8, 8), Err(MaterialGraphError::InvalidNode(99)));

        let valid = MaterialGraph::brick_wall();
        assert_eq!(valid.bake(0, 16), Err(MaterialGraphError::InvalidSize));
        assert_eq!(valid.bake(16, 0), Err(MaterialGraphError::InvalidSize));
    }

    #[test]
    fn cycle_detection_catches_direct_and_indirect_cycles() {
        // Direct self-cycle: node 0 -> node 0.
        let mut self_cycle = MaterialGraph::new();
        let n0 = self_cycle.add(MatNode::Invert(MatNodeId(0)));
        let out = self_cycle.add(MatNode::PbrOutput {
            base_color: n0,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        self_cycle.set_output(out);
        assert_eq!(
            self_cycle.validate(),
            Err(MaterialGraphError::CycleDetected)
        );
        assert_eq!(
            self_cycle.bake(8, 8),
            Err(MaterialGraphError::CycleDetected)
        );

        // Indirect 2-node cycle: node 0 -> node 1 -> node 0.
        let mut indirect = MaterialGraph::new();
        let a = indirect.add(MatNode::Invert(MatNodeId(1)));
        let b = indirect.add(MatNode::Add(a, a));
        let out2 = indirect.add(MatNode::PbrOutput {
            base_color: b,
            metallic: None,
            roughness: None,
            height: None,
            normal_strength: 1.0,
        });
        indirect.set_output(out2);
        assert_eq!(indirect.validate(), Err(MaterialGraphError::CycleDetected));
    }

    #[test]
    fn diamond_dag_validates_in_topological_order() {
        let mut g = MaterialGraph::new();
        let uv = g.add(MatNode::Uv);
        let noise = g.add(MatNode::PerlinNoise {
            uv: Some(uv),
            scale: 4.0,
            octaves: 2,
            seed: 7,
        });
        let left = g.add(MatNode::Invert(noise));
        let right = g.add(MatNode::Power {
            input: noise,
            exponent: 2.0,
        });
        let merged = g.add(MatNode::Add(left, right));
        let out = g.add(MatNode::PbrOutput {
            base_color: merged,
            metallic: None,
            roughness: None,
            height: Some(merged),
            normal_strength: 1.0,
        });
        g.set_output(out);

        let order = g.validate().expect("diamond DAG must be valid");
        assert_eq!(order.len(), g.node_count());
        let pos = |id: MatNodeId| order.iter().position(|&n| n == id.0).unwrap();
        assert!(pos(uv) < pos(noise));
        assert!(pos(noise) < pos(left));
        assert!(pos(noise) < pos(right));
        assert!(pos(left) < pos(merged));
        assert!(pos(right) < pos(merged));
        assert!(pos(merged) < pos(out));
    }

    #[test]
    fn deterministic_baking_produces_bit_exact_buffers() {
        let graph = MaterialGraph::cobblestone();
        let first = graph.bake(32, 32).expect("first bake");
        let second = graph.bake(32, 32).expect("second bake");

        assert_eq!(first.width, second.width);
        assert_eq!(first.height, second.height);
        assert_eq!(first.albedo_rgba8, second.albedo_rgba8);
        assert_eq!(
            first.metallic_roughness_rgba8,
            second.metallic_roughness_rgba8
        );
        assert_eq!(first.height_field, second.height_field);
        assert_eq!(first.bake_normal_map(), second.bake_normal_map());
    }

    #[test]
    fn brick_wall_separates_mortar_from_brick_and_bakes_bevel_normals() {
        let graph = MaterialGraph::brick_wall();
        let baked = graph.bake(32, 32).expect("brick wall bake");

        // At 32x32 with rows=4, y=0 (v=0.5/32) lies in a horizontal mortar joint,
        // while y=3, x=8 lies squarely inside a terracotta brick face.
        let mortar_idx = 8; // (x=8, y=0)
        let brick_idx = 3 * 32 + 8; // (x=8, y=3)

        let mortar_albedo = &baked.albedo_rgba8[mortar_idx * 4..mortar_idx * 4 + 4];
        let brick_albedo = &baked.albedo_rgba8[brick_idx * 4..brick_idx * 4 + 4];
        // Terracotta bricks are noticeably redder than neutral grey mortar.
        assert!(
            brick_albedo[0] > brick_albedo[2] + 30,
            "expected warm terracotta brick, got {brick_albedo:?}"
        );
        assert!(
            (mortar_albedo[0] as i32 - mortar_albedo[2] as i32).abs() < 20,
            "expected neutral grey mortar, got {mortar_albedo:?}"
        );
        assert_ne!(mortar_albedo, brick_albedo);

        // Mortar roughness (G channel) is much rougher than brick interior.
        let mortar_rough = baked.metallic_roughness_rgba8[mortar_idx * 4 + 1];
        let brick_rough = baked.metallic_roughness_rgba8[brick_idx * 4 + 1];
        assert!(
            mortar_rough > brick_rough + 40,
            "expected rougher mortar ({mortar_rough}) than brick ({brick_rough})"
        );

        // Brick face sits higher than recessed mortar joint.
        let mortar_h = baked.height_field[mortar_idx];
        let brick_h = baked.height_field[brick_idx];
        assert!(
            brick_h > mortar_h + 0.5,
            "expected raised brick ({brick_h}) over mortar ({mortar_h})"
        );

        // Normal map must have non-flat tangent gradients along brick bevels.
        let normals = baked.bake_normal_map();
        assert_eq!(normals.len(), 32 * 32 * 4);
        let non_flat_count = normals
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| (px[0] as i32 - 128).abs() > 10 || (px[1] as i32 - 128).abs() > 10)
            .count();
        assert!(
            non_flat_count > 64,
            "expected strong bevel normal gradients, found only {non_flat_count} non-flat texels"
        );
    }

    #[test]
    fn rusted_iron_produces_both_high_metallic_iron_and_low_metallic_rust() {
        let graph = MaterialGraph::rusted_iron();
        let baked = graph.bake(32, 32).expect("rusted iron bake");

        // glTF convention: B channel (offset 2) encodes metallic.
        let high_metal_count = baked
            .metallic_roughness_rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[2] > 180)
            .count();
        let low_metal_count = baked
            .metallic_roughness_rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[2] < 80)
            .count();

        assert!(
            high_metal_count > 32,
            "expected shiny iron patches with B > 180, found {high_metal_count}"
        );
        assert!(
            low_metal_count > 32,
            "expected matte rust patches with B < 80, found {low_metal_count}"
        );
    }

    #[test]
    fn all_five_presets_validate_and_bake_non_constant_finite_maps() {
        let presets: [(&str, MaterialGraph); 5] = [
            ("brick_wall", MaterialGraph::brick_wall()),
            ("brushed_metal", MaterialGraph::brushed_metal()),
            ("cobblestone", MaterialGraph::cobblestone()),
            ("wood_planks", MaterialGraph::wood_planks()),
            ("rusted_iron", MaterialGraph::rusted_iron()),
        ];

        for (name, graph) in presets {
            let order = graph
                .validate()
                .unwrap_or_else(|e| panic!("{name} failed validate: {e}"));
            assert!(!order.is_empty(), "{name} order should be non-empty");

            let baked = graph
                .bake(32, 32)
                .unwrap_or_else(|e| panic!("{name} failed bake: {e}"));
            assert_eq!(baked.width, 32, "{name}");
            assert_eq!(baked.height, 32, "{name}");
            assert_eq!(baked.albedo_rgba8.len(), 32 * 32 * 4, "{name}");
            assert_eq!(baked.metallic_roughness_rgba8.len(), 32 * 32 * 4, "{name}");
            assert_eq!(baked.height_field.len(), 32 * 32, "{name}");

            assert!(
                baked
                    .height_field
                    .iter()
                    .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)),
                "{name} height field must be finite and within [-1, 1]"
            );

            // Albedo must not be flat/constant.
            let first_albedo: [u8; 4] = baked.albedo_rgba8[0..4].try_into().unwrap();
            assert!(
                baked
                    .albedo_rgba8
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&px| px != first_albedo),
                "{name} albedo should vary across texels"
            );

            // Roughness (G channel) must not be flat/constant.
            let first_rough = baked.metallic_roughness_rgba8[1];
            assert!(
                baked
                    .metallic_roughness_rgba8
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[1] != first_rough),
                "{name} roughness should vary across texels"
            );

            // Height field must have non-zero variance.
            let min_h = baked
                .height_field
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min);
            let max_h = baked
                .height_field
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                max_h - min_h > 0.05,
                "{name} height field should vary (min={min_h}, max={max_h})"
            );

            // Normal map must be properly sized and non-flat.
            let normals = baked.bake_normal_map();
            assert_eq!(normals.len(), 32 * 32 * 4, "{name}");
            assert!(
                normals
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[0] != 128 || px[1] != 128),
                "{name} normal map should contain surface relief"
            );
        }
    }

    #[test]
    fn checker_gradient_voronoi_f1_ramp_sorting_and_flat_normal_map() {
        // Checker + Invert + Clamp + Power + Gradient + unsorted ColorRamp.
        let mut g = MaterialGraph::new();
        let uv = g.add(MatNode::Uv);
        let tiled = g.add(MatNode::TileUv {
            input: Some(uv),
            scale_u: 2.0,
            scale_v: 2.0,
        });
        let checker = g.add(MatNode::Checker {
            uv: Some(tiled),
            scale: 2.0,
        });
        let grad = g.add(MatNode::Gradient {
            uv: None,
            vertical: true,
        });
        let vor_f1 = g.add(MatNode::Voronoi {
            uv: None,
            scale: 3.0,
            jitter: 0.7,
            seed: 5,
            edge_distance: false,
        });
        let inv = g.add(MatNode::Invert(checker));
        let powered = g.add(MatNode::Power {
            input: grad,
            exponent: 2.0,
        });
        let clamped = g.add(MatNode::Clamp {
            input: vor_f1,
            min: 0.1,
            max: 0.9,
        });
        // Intentionally unsorted stops to verify pre-sorting.
        let ramp = g.add(MatNode::ColorRamp {
            input: powered,
            stops: vec![
                RampStop {
                    t: 1.0,
                    color: Color::WHITE,
                },
                RampStop {
                    t: 0.0,
                    color: Color::BLACK,
                },
            ],
        });
        let flat_h = g.add(MatNode::Constant(0.0));
        let out = g.add(MatNode::PbrOutput {
            base_color: ramp,
            metallic: Some(inv),
            roughness: Some(clamped),
            height: Some(flat_h),
            normal_strength: 2.0,
        });
        g.set_output(out);

        let baked = g.bake(16, 16).expect("bake custom graph");
        // Top row has small v -> dark albedo; bottom row has large v -> bright albedo.
        assert!(baked.albedo_rgba8[0] < 16);
        assert!(baked.albedo_rgba8[(15 * 16) * 4] > 220);

        // Flat height field encodes every texel normal to [128, 128, 255, 255].
        let normals = baked.bake_normal_map();
        assert!(normals
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&px| px == [128, 128, 255, 255]));

        // Error Display formatting is non-empty for all variants.
        for err in [
            MaterialGraphError::MissingOutput,
            MaterialGraphError::InvalidNode(7),
            MaterialGraphError::CycleDetected,
            MaterialGraphError::InvalidSize,
        ] {
            assert!(!err.to_string().is_empty());
        }
    }

    #[test]
    fn brushed_metal_does_not_repeat_bands_and_tiles_seamlessly() {
        let w = 64usize;
        let h = 224usize;
        let baked = MaterialGraph::brushed_metal()
            .bake(w as u32, h as u32)
            .expect("brushed metal bake");
        let normals = baked.bake_normal_map();

        // Previously TileUv(1, 14) + PerlinNoise(scale=4) repeated identically
        // every 1/14th of V (every 16 rows at height 224).
        let mut max_albedo_diff = 0u8;
        let mut max_rough_diff = 0u8;
        let mut max_normal_diff = 0u8;
        for y in 0..(h - 16) {
            for x in 0..w {
                let i0 = (y * w + x) * 4;
                let i1 = ((y + 16) * w + x) * 4;
                for c in 0..3 {
                    max_albedo_diff = max_albedo_diff
                        .max(baked.albedo_rgba8[i0 + c].abs_diff(baked.albedo_rgba8[i1 + c]));
                }
                max_rough_diff = max_rough_diff.max(
                    baked.metallic_roughness_rgba8[i0 + 1]
                        .abs_diff(baked.metallic_roughness_rgba8[i1 + 1]),
                );
                for c in 0..2 {
                    max_normal_diff =
                        max_normal_diff.max(normals[i0 + c].abs_diff(normals[i1 + c]));
                }
            }
        }
        assert!(
            max_albedo_diff > 15,
            "brushed_metal albedo must not repeat in 14 identical bands (max_diff={max_albedo_diff})"
        );
        assert!(
            max_rough_diff > 15,
            "brushed_metal roughness must not repeat in 14 identical bands (max_diff={max_rough_diff})"
        );
        assert!(
            max_normal_diff > 15,
            "brushed_metal normals must not repeat in 14 identical bands (max_diff={max_normal_diff})"
        );

        // Verify exact mathematical periodicity across U=0..1 and V=0..1.
        for yi in 0..8 {
            for xi in 0..8 {
                let u = (xi as f32 + 0.37) / 8.0;
                let v = (yi as f32 + 0.61) / 8.0;
                let base = perlin_fbm_aniso(u, v, 4.0, 56.0, 4, 23);
                let wrap_u = perlin_fbm_aniso(u + 1.0, v, 4.0, 56.0, 4, 23);
                let wrap_v = perlin_fbm_aniso(u, v + 1.0, 4.0, 56.0, 4, 23);
                assert!(
                    (base - wrap_u).abs() < 1e-5,
                    "brushed_metal noise must tile seamlessly in U: {base} vs {wrap_u}"
                );
                assert!(
                    (base - wrap_v).abs() < 1e-5,
                    "brushed_metal noise must tile seamlessly in V: {base} vs {wrap_v}"
                );
            }
        }

        // Verify baked texture edges wrap continuously without a seam jump.
        let mut lr_seam_sum = 0u64;
        for y in 0..h {
            let left = (y * w) * 4;
            let right = (y * w + (w - 1)) * 4;
            lr_seam_sum += baked.albedo_rgba8[left].abs_diff(baked.albedo_rgba8[right]) as u64;
        }
        let mut lr_interior_sum = 0u64;
        for y in 0..h {
            for x in 0..(w - 1) {
                let a = (y * w + x) * 4;
                let b = (y * w + x + 1) * 4;
                lr_interior_sum += baked.albedo_rgba8[a].abs_diff(baked.albedo_rgba8[b]) as u64;
            }
        }
        let lr_seam_mean = lr_seam_sum as f32 / h as f32;
        let lr_interior_mean = lr_interior_sum as f32 / (h * (w - 1)) as f32;
        assert!(
            lr_seam_mean <= lr_interior_mean * 2.5 + 1.0,
            "brushed_metal left/right seam discontinuity: seam={lr_seam_mean}, interior={lr_interior_mean}"
        );

        let mut tb_seam_sum = 0u64;
        for x in 0..w {
            let top = x * 4;
            let bottom = ((h - 1) * w + x) * 4;
            tb_seam_sum += baked.albedo_rgba8[top].abs_diff(baked.albedo_rgba8[bottom]) as u64;
        }
        let mut tb_interior_sum = 0u64;
        for y in 0..(h - 1) {
            for x in 0..w {
                let a = (y * w + x) * 4;
                let b = ((y + 1) * w + x) * 4;
                tb_interior_sum += baked.albedo_rgba8[a].abs_diff(baked.albedo_rgba8[b]) as u64;
            }
        }
        let tb_seam_mean = tb_seam_sum as f32 / w as f32;
        let tb_interior_mean = tb_interior_sum as f32 / ((h - 1) * w) as f32;
        assert!(
            tb_seam_mean <= tb_interior_mean * 2.5 + 1.0,
            "brushed_metal top/bottom seam discontinuity: seam={tb_seam_mean}, interior={tb_interior_mean}"
        );
    }

    #[test]
    fn wood_planks_fiber_noise_does_not_repeat_bands_and_tiles_seamlessly() {
        let graph = MaterialGraph::wood_planks();
        let baked = graph.bake(128, 128).expect("wood planks bake");
        assert_eq!(baked.albedo_rgba8.len(), 128 * 128 * 4);

        let mut max_full_diff = 0u8;
        for y in 0..(128 - 13) {
            for x in 0..128 {
                let i0 = (y * 128 + x) * 4;
                let i1 = ((y + 13) * 128 + x) * 4;
                for c in 0..3 {
                    max_full_diff = max_full_diff
                        .max(baked.albedo_rgba8[i0 + c].abs_diff(baked.albedo_rgba8[i1 + c]));
                }
            }
        }
        assert!(
            max_full_diff > 15,
            "wood_planks albedo should vary across vertical bands (max_diff={max_full_diff})"
        );

        // Isolate the fiber noise node mixed with WoodGrain and verify it does
        // not repeat 10x vertically or 2x horizontally.
        let fiber_id = graph
            .nodes
            .iter()
            .find_map(|node| match node {
                MatNode::Mix { a, b, .. }
                    if matches!(graph.nodes[a.0], MatNode::WoodGrain { .. }) =>
                {
                    Some(*b)
                }
                _ => None,
            })
            .expect("wood_planks must mix WoodGrain with a fiber noise node");
        let mut fiber_graph = graph.clone();
        fiber_graph.set_output(fiber_id);
        let fw = 64usize;
        let fh = 160usize;
        let fiber_baked = fiber_graph
            .bake(fw as u32, fh as u32)
            .expect("wood_planks isolated fiber bake");

        let mut max_fiber_v_diff = 0u8;
        for y in 0..(fh - 16) {
            for x in 0..fw {
                let i0 = (y * fw + x) * 4;
                let i1 = ((y + 16) * fw + x) * 4;
                max_fiber_v_diff = max_fiber_v_diff
                    .max(fiber_baked.albedo_rgba8[i0].abs_diff(fiber_baked.albedo_rgba8[i1]));
            }
        }
        assert!(
            max_fiber_v_diff > 15,
            "wood_planks fiber noise must not repeat 10x vertically (max_diff={max_fiber_v_diff})"
        );

        let mut max_fiber_u_diff = 0u8;
        for y in 0..fh {
            for x in 0..(fw - 32) {
                let i0 = (y * fw + x) * 4;
                let i1 = (y * fw + x + 32) * 4;
                max_fiber_u_diff = max_fiber_u_diff
                    .max(fiber_baked.albedo_rgba8[i0].abs_diff(fiber_baked.albedo_rgba8[i1]));
            }
        }
        assert!(
            max_fiber_u_diff > 15,
            "wood_planks fiber noise must not repeat 2x horizontally (max_diff={max_fiber_u_diff})"
        );

        // Verify exact seamless tiling of the anisotropic fiber noise across [0, 1].
        for yi in 0..8 {
            for xi in 0..8 {
                let u = (xi as f32 + 0.29) / 8.0;
                let v = (yi as f32 + 0.73) / 8.0;
                let base = perlin_fbm_aniso(u, v, 8.0, 40.0, 3, 59);
                let wrap_u = perlin_fbm_aniso(u + 1.0, v, 8.0, 40.0, 3, 59);
                let wrap_v = perlin_fbm_aniso(u, v + 1.0, 8.0, 40.0, 3, 59);
                assert!(
                    (base - wrap_u).abs() < 1e-5,
                    "wood_planks fiber noise must tile seamlessly in U: {base} vs {wrap_u}"
                );
                assert!(
                    (base - wrap_v).abs() < 1e-5,
                    "wood_planks fiber noise must tile seamlessly in V: {base} vs {wrap_v}"
                );
            }
        }
    }

    #[test]
    fn large_uv_scale_bakes_without_integer_overflow_panic() {
        // Periodic Perlin with huge UV scale and maximum octaves previously
        // saturated x0 to i32::MAX and panicked on (x0 + 1) in debug builds.
        let mut g = MaterialGraph::new();
        let tiled = g.add(MatNode::TileUv {
            input: None,
            scale_u: 1e6,
            scale_v: 1.0,
        });
        let noise = g.add(MatNode::PerlinNoise {
            uv: Some(tiled),
            scale: 4.0,
            octaves: 16,
            seed: 1,
        });
        let out = g.add(MatNode::PbrOutput {
            base_color: noise,
            metallic: None,
            roughness: Some(noise),
            height: Some(noise),
            normal_strength: 1.0,
        });
        g.set_output(out);

        let baked = g
            .bake(4, 4)
            .expect("large UV scale Perlin must bake cleanly");
        assert_eq!(baked.albedo_rgba8.len(), 4 * 4 * 4);
        assert!(baked
            .height_field
            .iter()
            .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)));

        // Also cover AnisoPerlinNoise, non-periodic Perlin, Voronoi, Checker,
        // and Brick with extreme positive/negative UV scales.
        let mut extreme = MaterialGraph::new();
        let uv_aniso = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e6,
            scale_v: -1e6,
        });
        let aniso = extreme.add(MatNode::AnisoPerlinNoise {
            uv: Some(uv_aniso),
            scale_u: 4.0,
            scale_v: 56.0,
            octaves: 16,
            seed: 2,
        });
        let uv_huge = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e9,
            scale_v: 1e9,
        });
        let non_periodic = extreme.add(MatNode::PerlinNoise {
            uv: Some(uv_huge),
            scale: 4.5,
            octaves: 16,
            seed: 3,
        });
        let voronoi = extreme.add(MatNode::Voronoi {
            uv: Some(uv_huge),
            scale: 4.0,
            jitter: 0.8,
            seed: 4,
            edge_distance: true,
        });
        let uv_extreme = extreme.add(MatNode::TileUv {
            input: None,
            scale_u: 1e35,
            scale_v: 1e35,
        });
        let checker = extreme.add(MatNode::Checker {
            uv: Some(uv_extreme),
            scale: 1e12,
        });
        let brick = extreme.add(MatNode::Brick {
            uv: Some(uv_extreme),
            rows: 4.0,
            cols: 2.0,
            mortar: 0.1,
            bevel: 0.1,
        });
        let sum1 = extreme.add(MatNode::Add(aniso, non_periodic));
        let sum2 = extreme.add(MatNode::Add(voronoi, checker));
        let combined = extreme.add(MatNode::Mix {
            a: sum1,
            b: sum2,
            factor: brick,
        });
        let out2 = extreme.add(MatNode::PbrOutput {
            base_color: combined,
            metallic: Some(checker),
            roughness: Some(voronoi),
            height: Some(aniso),
            normal_strength: 1.0,
        });
        extreme.set_output(out2);

        let baked2 = extreme
            .bake(4, 4)
            .expect("extreme UV scales across all noise/pattern nodes must bake cleanly");
        assert_eq!(baked2.albedo_rgba8.len(), 4 * 4 * 4);
        assert!(baked2
            .height_field
            .iter()
            .all(|h| h.is_finite() && (-1.0..=1.0).contains(h)));
    }
}
