//! 3D performance animation: BVH motion-capture retargeting, runtime foot/hand IK,
//! and masked skeletal gesture/blend layers.
//!
//! This module builds on the internal `reach` solver for two-bone limb inverse kinematics
//! and `body` for anatomical humanoid bone recognition, and interoperates directly with
//! [`BoneTransform`] and [`BoneMask`].

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::body::{Body, Skeleton};
use crate::model::Model;
use crate::reach;

pub use crate::spring::{BoneMask, BoneTransform};

// ---------------------------------------------------------------------------
// Internal math helpers
// ---------------------------------------------------------------------------

#[inline]
fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn normalize_quat(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q / len_sq.sqrt()
    } else {
        Quat::IDENTITY
    }
}

#[inline]
fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let len_sq = v.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        v / len_sq.sqrt()
    } else {
        fallback
    }
}

#[inline]
fn slerp_shortest(a: Quat, b: Quat, t: f32) -> Quat {
    let t = sanitize_unit(t);
    let qa = normalize_quat(a);
    let mut qb = normalize_quat(b);
    if qa.dot(qb) < 0.0 {
        qb = -qb;
    }
    normalize_quat(qa.slerp(qb, t))
}

/// Computes world-space transforms for a hierarchy with arbitrary bone ordering.
fn compute_world_transforms(
    parents: &[Option<usize>],
    local: &[BoneTransform],
    root_world: Mat4,
) -> Vec<Mat4> {
    let n = parents.len();
    let mut world = vec![Mat4::IDENTITY; n];
    let mut done = vec![false; n];

    fn eval(
        i: usize,
        parents: &[Option<usize>],
        local: &[BoneTransform],
        root_world: Mat4,
        world: &mut [Mat4],
        done: &mut [bool],
        visiting: &mut [bool],
    ) -> Mat4 {
        if done[i] {
            return world[i];
        }
        if visiting[i] {
            return root_world;
        }
        visiting[i] = true;
        let parent_mat = match parents[i] {
            Some(p) if p < parents.len() => {
                eval(p, parents, local, root_world, world, done, visiting)
            }
            _ => root_world,
        };
        let local_mat = local.get(i).copied().unwrap_or_default().to_mat4();
        let mat = parent_mat * local_mat;
        world[i] = mat;
        done[i] = true;
        visiting[i] = false;
        mat
    }

    let mut visiting = vec![false; n];
    for i in 0..n {
        if !done[i] {
            eval(
                i,
                parents,
                local,
                root_world,
                &mut world,
                &mut done,
                &mut visiting,
            );
        }
    }
    world
}

/// Computes world-space orientations for a hierarchy with arbitrary bone ordering.
fn compute_world_rotations(
    parents: &[Option<usize>],
    local: &[BoneTransform],
    root_rot: Quat,
) -> Vec<Quat> {
    let n = parents.len();
    let mut world = vec![Quat::IDENTITY; n];
    let mut done = vec![false; n];

    fn eval(
        i: usize,
        parents: &[Option<usize>],
        local: &[BoneTransform],
        root_rot: Quat,
        world: &mut [Quat],
        done: &mut [bool],
        visiting: &mut [bool],
    ) -> Quat {
        if done[i] {
            return world[i];
        }
        if visiting[i] {
            return root_rot;
        }
        visiting[i] = true;
        let parent_rot = match parents[i] {
            Some(p) if p < parents.len() => {
                eval(p, parents, local, root_rot, world, done, visiting)
            }
            _ => root_rot,
        };
        let local_rot = local
            .get(i)
            .map_or(Quat::IDENTITY, |b| normalize_quat(b.rotation));
        let rot = normalize_quat(parent_rot * local_rot);
        world[i] = rot;
        done[i] = true;
        visiting[i] = false;
        rot
    }

    let mut visiting = vec![false; n];
    for i in 0..n {
        if !done[i] {
            eval(
                i,
                parents,
                local,
                root_rot,
                &mut world,
                &mut done,
                &mut visiting,
            );
        }
    }
    world
}

// ---------------------------------------------------------------------------
// 1. BVH Motion-Capture Parser & Cross-Skeleton Retargeter
// ---------------------------------------------------------------------------

/// Naming and convention profile for motion-capture sources and target rigs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MocapProfile {
    /// Automatically infer naming conventions from the joint names.
    #[default]
    Auto,
    /// `rndr_character` humanoid rig naming (`Hips`, `Spine`, `LeftArm`, `LeftForeArm`, ...).
    RndrCharacter,
    /// Adobe Mixamo rig naming (`mixamorig:Hips`, `mixamorig:LeftArm`, ...).
    Mixamo,
    /// CMU Graphics Lab motion-capture database naming (`lfemur`, `ltibia`, `lhumerus`, ...).
    Cmu,
    /// Rokoko Studio motion-capture naming (`Hip`, `LeftUpperArm`, `LeftLowerArm`, ...).
    Rokoko,
    /// VRM / Unity Humanoid naming (`J_Bip_C_Hips`, `J_Bip_L_UpperArm`, `leftUpperArm`, ...).
    Vrm,
}

/// A single degree-of-freedom channel declared on a [`BvhJoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BvhChannel {
    /// Local translation along the X axis.
    XPos,
    /// Local translation along the Y axis.
    YPos,
    /// Local translation along the Z axis.
    ZPos,
    /// Local Euler rotation (degrees in file) about the X axis.
    XRot,
    /// Local Euler rotation (degrees in file) about the Y axis.
    YRot,
    /// Local Euler rotation (degrees in file) about the Z axis.
    ZRot,
}

/// A single joint parsed from the `HIERARCHY` section of a `.bvh` file.
#[derive(Clone, Debug, PartialEq)]
pub struct BvhJoint {
    /// Joint name as written in the BVH file.
    pub name: String,
    /// Index of the parent joint in [`BvhMotion::joints`], or `None` for root joints.
    pub parent: Option<usize>,
    /// Rest-pose translation offset relative to the parent joint.
    pub offset: Vec3,
    /// Ordered list of motion channels sampled per frame for this joint.
    pub channels: Vec<BvhChannel>,
    /// Optional terminal `End Site` offset relative to this joint.
    pub end_site: Option<Vec3>,
}

/// A parsed Biovision Hierarchy (`.bvh`) motion-capture clip.
#[derive(Clone, Debug, PartialEq)]
pub struct BvhMotion {
    /// Joint hierarchy in depth-first traversal order.
    pub joints: Vec<BvhJoint>,
    /// Seconds per frame (`Frame Time`).
    pub frame_time: f32,
    /// Raw channel values for each frame, flattened in joint/channel declaration order.
    pub frames: Vec<Vec<f32>>,
}

impl BvhMotion {
    /// Parses an ASCII `.bvh` document into a [`BvhMotion`].
    ///
    /// Supports `HIERARCHY`, `ROOT`, `JOINT`, `End Site`, `OFFSET`, `CHANNELS`
    /// with arbitrary Euler rotation orders, `MOTION`, `Frames:`, `Frame Time:`,
    /// and frame rows (including multi-line wrapped frames).
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines().enumerate();

        let Some((first_line, first_text)) = lines.find_map(|(idx, raw)| {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then_some((idx + 1, trimmed))
        }) else {
            return Err("BVH input is empty".into());
        };
        if !first_text.eq_ignore_ascii_case("HIERARCHY") {
            return Err(format!(
                "line {first_line}: expected 'HIERARCHY', found '{first_text}'"
            ));
        }

        // Expand lines so inline `{` and `}` become standalone tokens while preserving
        // multi-word joint names such as `JOINT Bip01 L Forearm`.
        #[derive(Debug)]
        struct LineToken {
            line: usize,
            text: String,
        }
        let mut tokens: Vec<LineToken> = Vec::new();
        let mut motion_start: Option<usize> = None;

        for (idx, raw) in lines {
            let line_no = idx + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.eq_ignore_ascii_case("MOTION") {
                motion_start = Some(idx + 1);
                break;
            }
            // Split off braces while keeping non-brace text intact.
            let mut buf = String::new();
            for ch in trimmed.chars() {
                if ch == '{' || ch == '}' {
                    let part = buf.trim();
                    if !part.is_empty() {
                        tokens.push(LineToken {
                            line: line_no,
                            text: part.to_string(),
                        });
                    }
                    buf.clear();
                    tokens.push(LineToken {
                        line: line_no,
                        text: ch.to_string(),
                    });
                } else {
                    buf.push(ch);
                }
            }
            let part = buf.trim();
            if !part.is_empty() {
                tokens.push(LineToken {
                    line: line_no,
                    text: part.to_string(),
                });
            }
        }

        let Some(motion_line_idx) = motion_start else {
            return Err("missing 'MOTION' section in BVH".into());
        };

        // Parse HIERARCHY tokens.
        enum BlockKind {
            Joint(usize),
            EndSite(usize),
        }

        let mut joints: Vec<BvhJoint> = Vec::new();
        let mut stack: Vec<BlockKind> = Vec::new();
        let mut expecting_open_brace: Option<BlockKind> = None;

        for tok in &tokens {
            let s = tok.text.as_str();
            if let Some(pending) = expecting_open_brace.take() {
                if s != "{" {
                    return Err(format!(
                        "line {}: expected '{{' to open block, found '{s}'",
                        tok.line
                    ));
                }
                stack.push(pending);
                continue;
            }

            if s == "{" {
                return Err(format!("line {}: unexpected '{{'", tok.line));
            }
            if s == "}" {
                if stack.pop().is_none() {
                    return Err(format!("line {}: unmatched '}}'", tok.line));
                }
                continue;
            }

            if let Some(rest) = strip_keyword(s, "ROOT") {
                if !stack.is_empty() {
                    return Err(format!(
                        "line {}: 'ROOT' must appear at top level of HIERARCHY",
                        tok.line
                    ));
                }
                let name = rest.trim();
                if name.is_empty() {
                    return Err(format!("line {}: 'ROOT' is missing a joint name", tok.line));
                }
                let idx = joints.len();
                joints.push(BvhJoint {
                    name: name.to_string(),
                    parent: None,
                    offset: Vec3::ZERO,
                    channels: Vec::new(),
                    end_site: None,
                });
                expecting_open_brace = Some(BlockKind::Joint(idx));
                continue;
            }

            if let Some(rest) = strip_keyword(s, "JOINT") {
                let Some(BlockKind::Joint(parent_idx)) = stack.last() else {
                    return Err(format!(
                        "line {}: 'JOINT' must be nested inside a parent joint",
                        tok.line
                    ));
                };
                let name = rest.trim();
                if name.is_empty() {
                    return Err(format!(
                        "line {}: 'JOINT' is missing a joint name",
                        tok.line
                    ));
                }
                let idx = joints.len();
                joints.push(BvhJoint {
                    name: name.to_string(),
                    parent: Some(*parent_idx),
                    offset: Vec3::ZERO,
                    channels: Vec::new(),
                    end_site: None,
                });
                expecting_open_brace = Some(BlockKind::Joint(idx));
                continue;
            }

            if is_end_site(s) {
                let Some(BlockKind::Joint(parent_idx)) = stack.last() else {
                    return Err(format!(
                        "line {}: 'End Site' must be nested inside a joint",
                        tok.line
                    ));
                };
                expecting_open_brace = Some(BlockKind::EndSite(*parent_idx));
                continue;
            }

            if let Some(rest) = strip_keyword(s, "OFFSET") {
                let offset = parse_vec3(rest, tok.line)?;
                match stack.last() {
                    Some(BlockKind::Joint(idx)) => joints[*idx].offset = offset,
                    Some(BlockKind::EndSite(idx)) => {
                        if joints[*idx].end_site.is_none() {
                            joints[*idx].end_site = Some(offset);
                        }
                    }
                    None => {
                        return Err(format!(
                            "line {}: 'OFFSET' found outside any joint block",
                            tok.line
                        ));
                    }
                }
                continue;
            }

            if let Some(rest) = strip_keyword(s, "CHANNELS") {
                let Some(BlockKind::Joint(idx)) = stack.last() else {
                    return Err(format!(
                        "line {}: 'CHANNELS' is only valid inside a joint block",
                        tok.line
                    ));
                };
                let parsed = parse_channels(rest, tok.line)?;
                joints[*idx].channels = parsed;
                continue;
            }

            return Err(format!(
                "line {}: unrecognized token in HIERARCHY: '{s}'",
                tok.line
            ));
        }

        if expecting_open_brace.is_some() {
            return Err("unexpected end of HIERARCHY while expecting '{'".into());
        }
        if !stack.is_empty() {
            return Err(format!(
                "unclosed HIERARCHY block(s): {} missing '}}'",
                stack.len()
            ));
        }
        if joints.is_empty() {
            return Err("BVH HIERARCHY defines no ROOT joint".into());
        }

        // Parse MOTION section.
        let mut motion_lines =
            text.lines()
                .enumerate()
                .skip(motion_line_idx)
                .filter_map(|(i, raw)| {
                    let t = raw.trim();
                    (!t.is_empty()).then_some((i + 1, t))
                });

        let Some((frames_line, frames_text)) = motion_lines.next() else {
            return Err("missing 'Frames:' header after MOTION".into());
        };
        let frame_count_str = strip_colon_header(frames_text, "Frames").ok_or_else(|| {
            format!("line {frames_line}: expected 'Frames: <N>', found '{frames_text}'")
        })?;
        let declared_frames: usize = frame_count_str
            .trim()
            .parse()
            .map_err(|_| format!("line {frames_line}: invalid frame count '{frame_count_str}'"))?;

        let Some((ft_line, ft_text)) = motion_lines.next() else {
            return Err("missing 'Frame Time:' header after Frames".into());
        };
        let frame_time_str = strip_colon_header(ft_text, "Frame Time").ok_or_else(|| {
            format!("line {ft_line}: expected 'Frame Time: <seconds>', found '{ft_text}'")
        })?;
        let frame_time: f32 = frame_time_str
            .trim()
            .parse()
            .map_err(|_| format!("line {ft_line}: invalid frame time '{frame_time_str}'"))?;
        if !frame_time.is_finite() || frame_time <= 0.0 {
            return Err(format!(
                "line {ft_line}: Frame Time must be positive and finite, got {frame_time}"
            ));
        }

        let total_channels: usize = joints.iter().map(|j| j.channels.len()).sum();
        let mut all_values: Vec<f32> = Vec::with_capacity(declared_frames * total_channels);
        for (line_no, row) in motion_lines {
            for word in row.split_whitespace() {
                let v: f32 = word.parse().map_err(|_| {
                    format!("line {line_no}: invalid float '{word}' in MOTION data")
                })?;
                if !v.is_finite() {
                    return Err(format!(
                        "line {line_no}: non-finite float '{word}' in MOTION data"
                    ));
                }
                all_values.push(v);
            }
        }

        let expected_values = declared_frames
            .checked_mul(total_channels)
            .ok_or_else(|| "BVH frame/channel count overflow".to_string())?;
        if all_values.len() < expected_values {
            return Err(format!(
                "incomplete MOTION data: expected {expected_values} values ({declared_frames} frames x {total_channels} channels), found {}",
                all_values.len()
            ));
        }
        if all_values.len() > expected_values {
            return Err(format!(
                "unexpected extra values in MOTION data: expected {expected_values} values ({declared_frames} frames x {total_channels} channels), found {}",
                all_values.len()
            ));
        }

        let mut frames = Vec::with_capacity(declared_frames);
        if total_channels == 0 {
            for _ in 0..declared_frames {
                frames.push(Vec::new());
            }
        } else {
            for chunk in all_values.chunks_exact(total_channels) {
                frames.push(chunk.to_vec());
            }
        }

        Ok(Self {
            joints,
            frame_time,
            frames,
        })
    }

    /// Playback frame rate in frames per second.
    pub fn fps(&self) -> f32 {
        if self.frame_time > 0.0 && self.frame_time.is_finite() {
            1.0 / self.frame_time
        } else {
            0.0
        }
    }

    /// Number of animation frames in this clip.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Duration in seconds from the first frame to the last frame.
    pub fn duration(&self) -> f32 {
        self.frames.len().saturating_sub(1) as f32 * self.frame_time
    }

    /// Returns the rest-pose local transforms (offsets with identity rotations).
    pub fn rest_local_pose(&self) -> Vec<BoneTransform> {
        self.joints
            .iter()
            .map(|j| BoneTransform {
                translation: j.offset,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .collect()
    }

    /// Samples the local-space [`BoneTransform`] for every joint at `frame_index`.
    ///
    /// Out-of-range frame indices clamp to the last frame; if there are no frames,
    /// returns the rest pose.
    pub fn sample_local_pose(&self, frame_index: usize) -> Vec<BoneTransform> {
        if self.joints.is_empty() {
            return Vec::new();
        }
        let Some(frame) = self
            .frames
            .get(frame_index.min(self.frames.len().saturating_sub(1)))
        else {
            return self.rest_local_pose();
        };

        let mut pose = Vec::with_capacity(self.joints.len());
        let mut cursor = 0usize;
        for joint in &self.joints {
            let mut translation = joint.offset;
            let mut rotation = Quat::IDENTITY;
            for &ch in &joint.channels {
                let val = frame.get(cursor).copied().unwrap_or(0.0);
                cursor += 1;
                match ch {
                    BvhChannel::XPos => translation.x += val,
                    BvhChannel::YPos => translation.y += val,
                    BvhChannel::ZPos => translation.z += val,
                    BvhChannel::XRot => {
                        rotation *= Quat::from_rotation_x(val.to_radians());
                    }
                    BvhChannel::YRot => {
                        rotation *= Quat::from_rotation_y(val.to_radians());
                    }
                    BvhChannel::ZRot => {
                        rotation *= Quat::from_rotation_z(val.to_radians());
                    }
                }
            }
            pose.push(BoneTransform {
                translation,
                rotation: normalize_quat(rotation),
                scale: Vec3::ONE,
            });
        }
        pose
    }

    /// Evaluates world-space joint positions for `frame_index` via forward kinematics.
    pub fn sample_world_positions(&self, frame_index: usize) -> Vec<Vec3> {
        let local = self.sample_local_pose(frame_index);
        let parents: Vec<Option<usize>> = self.joints.iter().map(|j| j.parent).collect();
        compute_world_transforms(&parents, &local, Mat4::IDENTITY)
            .into_iter()
            .map(|m| m.w_axis.truncate())
            .collect()
    }

    /// Evaluates world-space joint positions in the BVH rest pose (zero channel angles).
    fn rest_world_positions(&self) -> Vec<Vec3> {
        let local = self.rest_local_pose();
        let parents: Vec<Option<usize>> = self.joints.iter().map(|j| j.parent).collect();
        compute_world_transforms(&parents, &local, Mat4::IDENTITY)
            .into_iter()
            .map(|m| m.w_axis.truncate())
            .collect()
    }
}

fn strip_keyword<'a>(line: &'a str, kw: &str) -> Option<&'a str> {
    if line.len() < kw.len() {
        return None;
    }
    let (head, tail) = line.split_at(kw.len());
    if !head.eq_ignore_ascii_case(kw) {
        return None;
    }
    if tail.is_empty() || tail.starts_with(char::is_whitespace) {
        Some(tail.trim_start())
    } else {
        None
    }
}

fn is_end_site(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        [a, b] => a.eq_ignore_ascii_case("End") && b.eq_ignore_ascii_case("Site"),
        [a] => a.eq_ignore_ascii_case("EndSite"),
        _ => false,
    }
}

fn strip_colon_header<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let (lhs, rhs) = line.split_once(':')?;
    let lhs_norm: String = lhs.split_whitespace().collect::<Vec<_>>().join(" ");
    if lhs_norm.eq_ignore_ascii_case(label) {
        Some(rhs)
    } else {
        None
    }
}

fn parse_vec3(rest: &str, line: usize) -> Result<Vec3, String> {
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 3 {
        return Err(format!(
            "line {line}: OFFSET requires 3 coordinates, found {}",
            parts.len()
        ));
    }
    let mut vals = [0.0f32; 3];
    for (i, p) in parts.iter().enumerate() {
        let v: f32 = p
            .parse()
            .map_err(|_| format!("line {line}: invalid OFFSET value '{p}'"))?;
        if !v.is_finite() {
            return Err(format!("line {line}: non-finite OFFSET value '{p}'"));
        }
        vals[i] = v;
    }
    Ok(Vec3::from_array(vals))
}

fn parse_channels(rest: &str, line: usize) -> Result<Vec<BvhChannel>, String> {
    let mut iter = rest.split_whitespace();
    let Some(count_str) = iter.next() else {
        return Err(format!("line {line}: CHANNELS missing channel count"));
    };
    let count: usize = count_str
        .parse()
        .map_err(|_| format!("line {line}: invalid CHANNELS count '{count_str}'"))?;
    let mut channels = Vec::with_capacity(count);
    for token in iter {
        let ch = match token.to_ascii_lowercase().as_str() {
            "xposition" | "xpos" => BvhChannel::XPos,
            "yposition" | "ypos" => BvhChannel::YPos,
            "zposition" | "zpos" => BvhChannel::ZPos,
            "xrotation" | "xrot" => BvhChannel::XRot,
            "yrotation" | "yrot" => BvhChannel::YRot,
            "zrotation" | "zrot" => BvhChannel::ZRot,
            _ => {
                return Err(format!("line {line}: unknown BVH channel name '{token}'"));
            }
        };
        channels.push(ch);
    }
    if channels.len() != count {
        return Err(format!(
            "line {line}: CHANNELS declared {count} channels but listed {}",
            channels.len()
        ));
    }
    Ok(channels)
}

/// Lightweight target skeleton description for retargeting, runtime IK, and bone masking.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonDescriptor {
    /// Bone names in skeleton index order.
    pub bone_names: Vec<String>,
    /// Parent bone index for each bone, or `None` for root bones.
    pub parents: Vec<Option<usize>>,
    /// Rest-pose local transforms relative to each bone's parent.
    pub rest_local: Vec<BoneTransform>,
}

impl SkeletonDescriptor {
    /// Creates a descriptor from explicit bone names, parent links, and rest local poses.
    pub fn new(
        bone_names: Vec<String>,
        parents: Vec<Option<usize>>,
        rest_local: Vec<BoneTransform>,
    ) -> Self {
        Self {
            bone_names,
            parents,
            rest_local,
        }
    }

    /// Constructs a [`SkeletonDescriptor`] from a loaded glTF, FBX, or `rndr_character` [`Model`].
    pub fn from_model(model: &Model) -> Self {
        let bone_names = model.bones.iter().map(|b| b.name.clone()).collect();
        let parents = model.bones.iter().map(|b| b.parent).collect();
        let rest_local = model
            .bones
            .iter()
            .map(|b| {
                let translation = match b.parent {
                    Some(p) => b.joint - model.bones[p].joint,
                    None => b.joint,
                };
                BoneTransform {
                    translation,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                }
            })
            .collect();
        Self {
            bone_names,
            parents,
            rest_local,
        }
    }

    /// Returns the number of bones in the skeleton.
    pub fn bone_count(&self) -> usize {
        self.bone_names.len()
    }

    /// Looks up a bone index by exact name.
    pub fn find_bone(&self, name: &str) -> Option<usize> {
        self.bone_names.iter().position(|n| n == name)
    }

    /// Evaluates world-space joint positions in the rest pose.
    pub fn rest_world_positions(&self) -> Vec<Vec3> {
        compute_world_transforms(&self.parents, &self.rest_local, Mat4::IDENTITY)
            .into_iter()
            .map(|m| m.w_axis.truncate())
            .collect()
    }

    /// Evaluates world-space 4x4 matrices for `pose` rooted at `root_world`.
    pub fn world_transforms(&self, pose: &[BoneTransform], root_world: Mat4) -> Vec<Mat4> {
        compute_world_transforms(&self.parents, pose, root_world)
    }
}

/// Configuration options for cross-skeleton BVH retargeting via [`retarget_bvh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetargetConfig {
    /// Naming profile hint for source bone classification.
    pub profile: MocapProfile,
    /// Scales root translations by `target_hip_height / source_hip_height` so characters
    /// of differing heights neither float nor sink.
    pub normalize_hip_scale: bool,
    /// Extracts horizontal XZ root displacement into [`RetargetedClip::root_deltas`] while
    /// keeping the sampled skeleton in-place horizontally.
    pub extract_root_motion: bool,
    /// Stabilizes planted feet during low-speed ground contact to remove foot sliding.
    pub lock_foot_contacts: bool,
    /// Maximum height above ground (meters) at which a foot can lock onto the floor.
    pub foot_lock_height: f32,
    /// Maximum world-space foot speed (meters/sec) below which a low foot is locked.
    pub foot_lock_speed: f32,
}

impl Default for RetargetConfig {
    fn default() -> Self {
        Self {
            profile: MocapProfile::Auto,
            normalize_hip_scale: true,
            extract_root_motion: false,
            lock_foot_contacts: true,
            foot_lock_height: 0.08,
            foot_lock_speed: 0.35,
        }
    }
}

/// A retargeted skeletal animation clip ready for playback on a target skeleton.
#[derive(Clone, Debug, PartialEq)]
pub struct RetargetedClip {
    /// Clip display name.
    pub name: String,
    /// Playback frame rate in frames per second.
    pub fps: f32,
    /// Bone names corresponding 1-to-1 with each frame's transform vector.
    pub bone_names: Vec<String>,
    /// Local-space poses per frame.
    pub frames: Vec<Vec<BoneTransform>>,
    /// Per-frame horizontal XZ root-motion deltas (frame 0 is `Vec3::ZERO`).
    pub root_deltas: Vec<Vec3>,
    /// Number of target bones matched to source BVH joints.
    pub mapped_bones: usize,
}

impl RetargetedClip {
    /// Samples the clip at `time_secs` using linear translation/scale interpolation
    /// and shortest-path quaternion `slerp` between adjacent keyframes.
    pub fn sample(&self, time_secs: f32, looping: bool) -> Vec<BoneTransform> {
        if self.frames.is_empty() {
            return Vec::new();
        }
        if self.frames.len() == 1 || self.fps <= 0.0 || !time_secs.is_finite() {
            return self.frames[0].clone();
        }

        let n = self.frames.len();
        let raw_frame = time_secs * self.fps;
        let (i0, i1, alpha) = if looping {
            let wrapped = raw_frame.rem_euclid(n as f32);
            let f0 = wrapped.floor();
            let i0 = (f0 as usize) % n;
            let i1 = (i0 + 1) % n;
            (i0, i1, (wrapped - f0).clamp(0.0, 1.0))
        } else {
            let clamped = raw_frame.clamp(0.0, (n - 1) as f32);
            let f0 = clamped.floor();
            let i0 = (f0 as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            (i0, i1, (clamped - f0).clamp(0.0, 1.0))
        };

        if i0 == i1 || alpha <= 1e-6 {
            return self.frames[i0].clone();
        }
        if alpha >= 1.0 - 1e-6 {
            return self.frames[i1].clone();
        }

        let a = &self.frames[i0];
        let b = &self.frames[i1];
        a.iter()
            .zip(b.iter())
            .map(|(&ta, &tb)| BoneTransform::lerp(ta, tb, alpha))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Canonical Humanoid Bone Classification
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CanonicalBone {
    Hips,
    Spine,
    Spine1,
    Spine2,
    Neck,
    Head,
    LeftShoulder,
    LeftArm,
    LeftForeArm,
    LeftHand,
    RightShoulder,
    RightArm,
    RightForeArm,
    RightHand,
    LeftUpLeg,
    LeftLeg,
    LeftFoot,
    LeftToeBase,
    RightUpLeg,
    RightLeg,
    RightFoot,
    RightToeBase,
    Jaw,
    LeftEye,
    RightEye,
}

impl CanonicalBone {
    fn fallback_chain(self) -> &'static [CanonicalBone] {
        match self {
            Self::Spine2 => &[Self::Spine1, Self::Spine],
            Self::Spine1 => &[Self::Spine],
            _ => &[],
        }
    }
}

/// Splits camelCase, snake_case, kebab-case, colon-prefixed, and spaced bone names into lowercase tokens.
fn tokenize_bone_name(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut start_new = true;
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            start_new = true;
            continue;
        }
        let prev = i.checked_sub(1).map(|idx| chars[idx]);
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
        let camel = c.is_uppercase()
            && prev.is_some_and(|p| p.is_lowercase() || (p.is_uppercase() && next_lower));
        let num_boundary = prev.is_some_and(|p| p.is_numeric() != c.is_numeric());
        if start_new || camel || num_boundary {
            words.push(String::new());
        }
        start_new = false;
        if let Some(w) = words.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    words
}

fn is_helper_token(token: &str) -> bool {
    matches!(
        token,
        "ik" | "fk"
            | "pole"
            | "target"
            | "ctrl"
            | "control"
            | "twist"
            | "roll"
            | "aim"
            | "tweak"
            | "mch"
            | "org"
            | "end"
            | "tip"
            | "nub"
            | "helper"
            | "corrective"
    )
}

fn is_face_keyword(name: &str) -> bool {
    let tokens = tokenize_bone_name(name);
    tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "jaw"
                | "eye"
                | "eyes"
                | "eyeball"
                | "eyelid"
                | "lid"
                | "brow"
                | "eyebrow"
                | "lip"
                | "lips"
                | "mouth"
                | "cheek"
                | "nose"
                | "chin"
                | "tongue"
                | "face"
                | "teeth"
                | "ear"
        )
    })
}

fn detect_side(tokens: &[String]) -> Option<usize> {
    for t in tokens {
        match t.as_str() {
            "left" | "l" | "lft" => return Some(0),
            "right" | "r" | "rgt" => return Some(1),
            _ => {}
        }
    }
    None
}

/// Classifies a single bone name into a [`CanonicalBone`] using profile-aware rules.
fn classify_bone_name(name: &str, profile: MocapProfile) -> Option<CanonicalBone> {
    // Strip common rig prefixes like `mixamorig:`, `rig:`, `Bip01 `, `J_Bip_`.
    let cleaned = name.rsplit(':').next().unwrap_or(name).trim();
    let raw_tokens = tokenize_bone_name(cleaned);
    if raw_tokens.is_empty() {
        return None;
    }

    // Ignore pure IK/helper/end-tip bones.
    if raw_tokens.iter().any(|t| is_helper_token(t)) {
        return None;
    }

    // Check compact single-word CMU names first (e.g. `lfemur`, `rtibia`, `lhumerus`, `lradius`).
    let joined_lower: String = cleaned
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if matches!(profile, MocapProfile::Auto | MocapProfile::Cmu) {
        let cmu = match joined_lower.as_str() {
            "hips" | "root" | "pelvis" => Some(CanonicalBone::Hips),
            "lowerback" => Some(CanonicalBone::Spine),
            "spine" => Some(CanonicalBone::Spine1),
            "spine1" | "upperback" | "thorax" => Some(CanonicalBone::Spine2),
            "lowerneck" | "neck" | "neck1" => Some(CanonicalBone::Neck),
            "head" => Some(CanonicalBone::Head),
            "lclavicle" | "lcollar" => Some(CanonicalBone::LeftShoulder),
            "rclavicle" | "rcollar" => Some(CanonicalBone::RightShoulder),
            "lhumerus" => Some(CanonicalBone::LeftArm),
            "rhumerus" => Some(CanonicalBone::RightArm),
            "lradius" => Some(CanonicalBone::LeftForeArm),
            "rradius" => Some(CanonicalBone::RightForeArm),
            "lwrist" | "lhand" => Some(CanonicalBone::LeftHand),
            "rwrist" | "rhand" => Some(CanonicalBone::RightHand),
            "lfemur" => Some(CanonicalBone::LeftUpLeg),
            "rfemur" => Some(CanonicalBone::RightUpLeg),
            "ltibia" => Some(CanonicalBone::LeftLeg),
            "rtibia" => Some(CanonicalBone::RightLeg),
            "lfoot" | "lankle" => Some(CanonicalBone::LeftFoot),
            "rfoot" | "rankle" => Some(CanonicalBone::RightFoot),
            "ltoes" | "ltoe" => Some(CanonicalBone::LeftToeBase),
            "rtoes" | "rtoe" => Some(CanonicalBone::RightToeBase),
            _ => None,
        };
        if cmu.is_some() {
            return cmu;
        }
    }

    // Extract optional trailing numeric index (for `spine1`, `spine_02`, etc.).
    let trailing_num: Option<u32> = raw_tokens.last().and_then(|t| t.parse::<u32>().ok());
    let mut side = detect_side(&raw_tokens);

    // Filter out namespace, side, and generic filler tokens.
    let core: Vec<&str> = raw_tokens
        .iter()
        .map(String::as_str)
        .filter(|&t| {
            !matches!(
                t,
                "mixamorig"
                    | "rig"
                    | "bip"
                    | "bip01"
                    | "j"
                    | "c"
                    | "m"
                    | "def"
                    | "bone"
                    | "joint"
                    | "jnt"
                    | "bind"
                    | "left"
                    | "right"
                    | "l"
                    | "r"
                    | "lft"
                    | "rgt"
            ) && !t.chars().all(char::is_numeric)
        })
        .collect();

    if core.is_empty() {
        return None;
    }

    let mut stem = core.concat();
    // Handle single-word prefix like `lthigh`, `rshin`, `lforearm`.
    if side.is_none() && core.len() == 1 {
        if let Some(rest) = stem.strip_prefix('l') {
            if matches!(
                rest,
                "shoulder"
                    | "clavicle"
                    | "upperarm"
                    | "arm"
                    | "forearm"
                    | "lowerarm"
                    | "hand"
                    | "wrist"
                    | "upleg"
                    | "upperleg"
                    | "thigh"
                    | "leg"
                    | "lowerleg"
                    | "shin"
                    | "calf"
                    | "foot"
                    | "ankle"
                    | "toe"
                    | "toes"
                    | "toebase"
                    | "eye"
            ) {
                side = Some(0);
                stem = rest.to_string();
            }
        } else if let Some(rest) = stem.strip_prefix('r') {
            if matches!(
                rest,
                "shoulder"
                    | "clavicle"
                    | "upperarm"
                    | "arm"
                    | "forearm"
                    | "lowerarm"
                    | "hand"
                    | "wrist"
                    | "upleg"
                    | "upperleg"
                    | "thigh"
                    | "leg"
                    | "lowerleg"
                    | "shin"
                    | "calf"
                    | "foot"
                    | "ankle"
                    | "toe"
                    | "toes"
                    | "toebase"
                    | "eye"
            ) {
                side = Some(1);
                stem = rest.to_string();
            }
        }
    }

    // Face bones.
    if stem == "jaw" {
        return Some(CanonicalBone::Jaw);
    }
    if matches!(stem.as_str(), "eye" | "eyeball") {
        return match side {
            Some(0) => Some(CanonicalBone::LeftEye),
            Some(1) => Some(CanonicalBone::RightEye),
            _ => None,
        };
    }

    // Axial bones (no side).
    if side.is_none() {
        match stem.as_str() {
            "hips" | "hip" | "pelvis" => return Some(CanonicalBone::Hips),
            "lowerback" | "abdomen" | "waist" => return Some(CanonicalBone::Spine),
            "spine" => {
                return Some(match trailing_num {
                    Some(2) => CanonicalBone::Spine1,
                    Some(n) if n >= 3 => CanonicalBone::Spine2,
                    Some(1)
                        if matches!(
                            profile,
                            MocapProfile::Mixamo | MocapProfile::RndrCharacter | MocapProfile::Auto
                        ) && cleaned.to_ascii_lowercase().ends_with("spine1") =>
                    {
                        CanonicalBone::Spine1
                    }
                    _ => CanonicalBone::Spine,
                });
            }
            "chest" | "torso" | "ribcage" => return Some(CanonicalBone::Spine1),
            "upperchest" | "upperback" | "thorax" => return Some(CanonicalBone::Spine2),
            "neck" | "lowerneck" | "upperneck" => return Some(CanonicalBone::Neck),
            "head" => return Some(CanonicalBone::Head),
            _ => {}
        }
    }

    // Limb bones require a side.
    let s = side?;
    let pick = |l: CanonicalBone, r: CanonicalBone| if s == 0 { l } else { r };

    match stem.as_str() {
        "clavicle" | "collar" | "collarbone" | "scapula" | "shoulder" | "shldr" => Some(pick(
            CanonicalBone::LeftShoulder,
            CanonicalBone::RightShoulder,
        )),
        "arm" | "upperarm" | "uparm" | "armupper" | "humerus" | "bicep" => {
            Some(pick(CanonicalBone::LeftArm, CanonicalBone::RightArm))
        }
        "forearm" | "lowerarm" | "lowarm" | "armlower" | "elbow" | "radius" => Some(pick(
            CanonicalBone::LeftForeArm,
            CanonicalBone::RightForeArm,
        )),
        "hand" | "wrist" => Some(pick(CanonicalBone::LeftHand, CanonicalBone::RightHand)),
        "upleg" | "upperleg" | "legupper" | "thigh" | "femur" => {
            Some(pick(CanonicalBone::LeftUpLeg, CanonicalBone::RightUpLeg))
        }
        "leg" | "lowerleg" | "lowleg" | "leglower" | "shin" | "calf" | "knee" | "tibia" => {
            Some(pick(CanonicalBone::LeftLeg, CanonicalBone::RightLeg))
        }
        "foot" | "ankle" => Some(pick(CanonicalBone::LeftFoot, CanonicalBone::RightFoot)),
        "toe" | "toes" | "toebase" | "ball" => Some(pick(
            CanonicalBone::LeftToeBase,
            CanonicalBone::RightToeBase,
        )),
        _ => None,
    }
}

/// Maps every identifiable bone of a skeleton to its [`CanonicalBone`].
///
/// Uses [`Body::find`] for full standing humanoid disambiguation when available,
/// then fills in any remaining bones (including partial rigs, face bones, and
/// multi-spine hierarchies) via profile-aware canonical name matching.
fn classify_skeleton(
    names: &[&str],
    parents: &[Option<usize>],
    rest_world: &[Vec3],
    profile: MocapProfile,
) -> HashMap<CanonicalBone, usize> {
    let mut map: HashMap<CanonicalBone, usize> = HashMap::new();
    let mut used: HashSet<usize> = HashSet::new();

    // 1. Try full humanoid anatomical analysis from `crate::body::Body`.
    let skel = Skeleton {
        names: names.to_vec(),
        parents: parents.to_vec(),
        joints: rest_world.to_vec(),
        moved: vec![true; names.len()],
    };
    if let Some(body) = Body::find(&skel) {
        let mut insert = |cb: CanonicalBone, idx: usize| {
            if used.insert(idx) {
                map.insert(cb, idx);
            }
        };
        insert(CanonicalBone::Hips, body.hips);
        if let Some(&s0) = body.spine.first() {
            insert(CanonicalBone::Spine, s0);
        }
        if body.spine.len() == 2 {
            insert(CanonicalBone::Spine1, body.spine[1]);
        } else if body.spine.len() >= 3 {
            insert(CanonicalBone::Spine1, body.spine[1]);
            insert(CanonicalBone::Spine2, *body.spine.last().unwrap());
        }
        if let Some(&n0) = body.neck.first() {
            insert(CanonicalBone::Neck, n0);
        }
        if let Some(h) = body.head {
            insert(CanonicalBone::Head, h);
        }
        let [left, right] = &body.sides;
        if let Some(c) = left.collar {
            insert(CanonicalBone::LeftShoulder, c);
        }
        insert(CanonicalBone::LeftArm, left.arm[0]);
        insert(CanonicalBone::LeftForeArm, left.arm[1]);
        if let Some(h) = left.hand {
            insert(CanonicalBone::LeftHand, h);
        }
        insert(CanonicalBone::LeftUpLeg, left.leg[0]);
        insert(CanonicalBone::LeftLeg, left.leg[1]);
        insert(CanonicalBone::LeftFoot, left.leg[2]);
        if let Some(t) = left.toes {
            insert(CanonicalBone::LeftToeBase, t);
        }

        if let Some(c) = right.collar {
            insert(CanonicalBone::RightShoulder, c);
        }
        insert(CanonicalBone::RightArm, right.arm[0]);
        insert(CanonicalBone::RightForeArm, right.arm[1]);
        if let Some(h) = right.hand {
            insert(CanonicalBone::RightHand, h);
        }
        insert(CanonicalBone::RightUpLeg, right.leg[0]);
        insert(CanonicalBone::RightLeg, right.leg[1]);
        insert(CanonicalBone::RightFoot, right.leg[2]);
        if let Some(t) = right.toes {
            insert(CanonicalBone::RightToeBase, t);
        }
    }

    // 2. Fill in remaining or partial-skeleton bones by canonical name.
    for (idx, &name) in names.iter().enumerate() {
        if used.contains(&idx) {
            continue;
        }
        if let Some(cb) = classify_bone_name(name, profile) {
            if let std::collections::hash_map::Entry::Vacant(entry) = map.entry(cb) {
                entry.insert(idx);
                used.insert(idx);
            }
        }
    }

    // 3. Disambiguate rigs where `Shoulder` acts as the upper arm (no `Arm` bone present).
    for (shoulder, arm, forearm) in [
        (
            CanonicalBone::LeftShoulder,
            CanonicalBone::LeftArm,
            CanonicalBone::LeftForeArm,
        ),
        (
            CanonicalBone::RightShoulder,
            CanonicalBone::RightArm,
            CanonicalBone::RightForeArm,
        ),
    ] {
        if !map.contains_key(&arm) && map.contains_key(&forearm) {
            if let Some(sh_idx) = map.remove(&shoulder) {
                map.insert(arm, sh_idx);
            }
        }
    }

    map
}

fn plain_bone_key(name: &str) -> String {
    let base = name.rsplit(':').next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    match cleaned.strip_prefix("mixamorig") {
        Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()).into(),
        None => cleaned,
    }
}

/// Finds the canonical rest-pose limb direction from a bone to its primary child.
fn primary_limb_dir(
    idx: usize,
    parents: &[Option<usize>],
    rest_world: &[Vec3],
    mapped_set: &HashSet<usize>,
    end_site: Option<Vec3>,
) -> Option<Vec3> {
    let mapped_children: Vec<usize> = (0..parents.len())
        .filter(|&c| parents[c] == Some(idx) && mapped_set.contains(&c))
        .collect();
    if mapped_children.len() == 1 {
        let child = mapped_children[0];
        return (rest_world[child] - rest_world[idx]).try_normalize();
    }
    let all_children: Vec<usize> = (0..parents.len())
        .filter(|&c| parents[c] == Some(idx))
        .collect();
    if all_children.len() == 1 {
        let child = all_children[0];
        return (rest_world[child] - rest_world[idx]).try_normalize();
    }
    end_site.and_then(|e| e.try_normalize())
}

/// Retargets a parsed [`BvhMotion`] onto a target [`SkeletonDescriptor`].
///
/// Canonicalizes bone names across Mixamo, CMU, Rokoko, VRM, and `rndr_character`,
/// computes rest-pose coordinate-frame alignment (`q_target = q_rest_target * q_align * q_src_delta * q_align.inverse()`)
/// so T-pose and A-pose characters transfer without twisted limbs, and applies
/// optional hip-height scaling, root-motion extraction, and foot-contact locking.
pub fn retarget_bvh(
    name: impl Into<String>,
    bvh: &BvhMotion,
    target: &SkeletonDescriptor,
    config: &RetargetConfig,
) -> Result<RetargetedClip, String> {
    if bvh.joints.is_empty() {
        return Err("source BVH has no joints".into());
    }
    if target.bone_names.is_empty() {
        return Err("target skeleton has no bones".into());
    }

    let src_names: Vec<&str> = bvh.joints.iter().map(|j| j.name.as_str()).collect();
    let src_parents: Vec<Option<usize>> = bvh.joints.iter().map(|j| j.parent).collect();
    let src_rest_world = bvh.rest_world_positions();

    let tgt_names: Vec<&str> = target.bone_names.iter().map(String::as_str).collect();
    let tgt_rest_world = target.rest_world_positions();

    let src_canon = classify_skeleton(&src_names, &src_parents, &src_rest_world, config.profile);
    let tgt_canon = classify_skeleton(
        &tgt_names,
        &target.parents,
        &tgt_rest_world,
        MocapProfile::Auto,
    );

    // Build target_bone_index -> source_joint_index mapping.
    let mut tgt_to_src: Vec<Option<usize>> = vec![None; target.bone_count()];

    // 1. Canonical anatomical mapping (with spine fallback chain).
    for (&cb, &tgt_idx) in &tgt_canon {
        if let Some(&src_idx) = src_canon.get(&cb) {
            tgt_to_src[tgt_idx] = Some(src_idx);
        } else {
            for &fallback in cb.fallback_chain() {
                if let Some(&src_idx) = src_canon.get(&fallback) {
                    if !tgt_canon.contains_key(&fallback) {
                        tgt_to_src[tgt_idx] = Some(src_idx);
                        break;
                    }
                }
            }
        }
    }

    // 2. Fallback exact/plain name matching for any remaining unmapped bones (e.g. non-humanoid
    //    or custom extra joints with matching names).
    let mut src_by_plain: HashMap<String, usize> = HashMap::new();
    for (s_idx, joint) in bvh.joints.iter().enumerate() {
        src_by_plain
            .entry(plain_bone_key(&joint.name))
            .or_insert(s_idx);
    }
    for (t_idx, t_name) in target.bone_names.iter().enumerate() {
        if tgt_to_src[t_idx].is_none() {
            if let Some(&s_idx) = src_by_plain.get(&plain_bone_key(t_name)) {
                tgt_to_src[t_idx] = Some(s_idx);
            }
        }
    }

    let mapped_bones = tgt_to_src.iter().filter(|m| m.is_some()).count();
    if mapped_bones == 0 {
        return Err("no source BVH joints matched any target skeleton bones".into());
    }

    let mapped_src_set: HashSet<usize> = tgt_to_src.iter().flatten().copied().collect();
    let mapped_tgt_set: HashSet<usize> = tgt_to_src
        .iter()
        .enumerate()
        .filter_map(|(t, s)| s.map(|_| t))
        .collect();

    // Compute horizontal facing alignment (Y-axis rotation) between source and target.
    let facing = compute_facing_alignment(&src_canon, &src_rest_world, &tgt_canon, &tgt_rest_world);

    // Identify root/hips pair.
    let tgt_hips = tgt_canon
        .get(&CanonicalBone::Hips)
        .copied()
        .or_else(|| tgt_to_src.iter().position(Option::is_some))
        .unwrap_or(0);
    let src_hips = tgt_to_src[tgt_hips]
        .or_else(|| src_canon.get(&CanonicalBone::Hips).copied())
        .unwrap_or(0);

    // Compute hip-height scale factor.
    let src_floor_y = [
        CanonicalBone::LeftFoot,
        CanonicalBone::RightFoot,
        CanonicalBone::LeftToeBase,
        CanonicalBone::RightToeBase,
    ]
    .iter()
    .filter_map(|cb| src_canon.get(cb).map(|&i| src_rest_world[i].y))
    .reduce(f32::min)
    .unwrap_or_else(|| {
        src_rest_world
            .iter()
            .map(|p| p.y)
            .fold(f32::INFINITY, f32::min)
    });
    let tgt_floor_y = [
        CanonicalBone::LeftFoot,
        CanonicalBone::RightFoot,
        CanonicalBone::LeftToeBase,
        CanonicalBone::RightToeBase,
    ]
    .iter()
    .filter_map(|cb| tgt_canon.get(cb).map(|&i| tgt_rest_world[i].y))
    .reduce(f32::min)
    .unwrap_or_else(|| {
        tgt_rest_world
            .iter()
            .map(|p| p.y)
            .fold(f32::INFINITY, f32::min)
    });

    let src_hip_height = (src_rest_world[src_hips].y - src_floor_y).abs();
    let tgt_hip_height = (tgt_rest_world[tgt_hips].y - tgt_floor_y).abs();
    let hip_scale = if config.normalize_hip_scale && src_hip_height > 1e-4 && tgt_hip_height > 1e-4
    {
        tgt_hip_height / src_hip_height
    } else {
        1.0
    };

    // Detect standing-on-floor vs hanging-at-origin BVH root convention from frame 0.
    let mut src_hip_ref = src_rest_world[src_hips];
    if !bvh.frames.is_empty() && src_hip_height > 1e-4 {
        let f0_pos = bvh.sample_world_positions(0)[src_hips];
        let standing_y = src_hip_height;
        if (f0_pos.y - standing_y).abs() < (f0_pos.y - src_hip_ref.y).abs() * 0.5 {
            src_hip_ref.y = standing_y;
        }
    }

    // Rest world orientations of target bones.
    let tgt_rest_world_rot =
        compute_world_rotations(&target.parents, &target.rest_local, Quat::IDENTITY);

    // Precompute per-bone coordinate-frame alignment `q_align[t]` mapping source local
    // rotation axes into target bone `t`'s local frame (handling T-pose <-> A-pose & facing).
    let mut q_align: Vec<Quat> = vec![Quat::IDENTITY; target.bone_count()];
    let mut src_mapped_parent: Vec<Option<usize>> = vec![None; target.bone_count()];

    for t_idx in 0..target.bone_count() {
        let Some(s_idx) = tgt_to_src[t_idx] else {
            continue;
        };

        // Find nearest mapped ancestor in target hierarchy to accumulate skipped source bones.
        let mut anc = target.parents[t_idx];
        while let Some(p) = anc {
            if let Some(sp) = tgt_to_src[p] {
                src_mapped_parent[t_idx] = Some(sp);
                break;
            }
            anc = target.parents[p];
        }

        let q_frame = normalize_quat(tgt_rest_world_rot[t_idx].inverse() * facing);
        let q_pose_diff = if t_idx == tgt_hips {
            Quat::IDENTITY
        } else {
            let src_dir = primary_limb_dir(
                s_idx,
                &src_parents,
                &src_rest_world,
                &mapped_src_set,
                bvh.joints[s_idx].end_site,
            );
            let tgt_dir = primary_limb_dir(
                t_idx,
                &target.parents,
                &tgt_rest_world,
                &mapped_tgt_set,
                None,
            );
            match (src_dir, tgt_dir) {
                (Some(vs), Some(vt)) => {
                    let d_src_in_tgt = q_frame * vs;
                    let d_tgt_in_tgt = tgt_rest_world_rot[t_idx].inverse() * vt;
                    reach::arc(d_src_in_tgt, d_tgt_in_tgt)
                }
                _ => Quat::IDENTITY,
            }
        };
        q_align[t_idx] = normalize_quat(q_pose_diff * q_frame);
    }

    // Retarget every frame in world space (before optional foot locking & root extraction).
    let frame_count = bvh.frame_count();
    let mut frames: Vec<Vec<BoneTransform>> = Vec::with_capacity(frame_count);
    let mut hip_world_xz: Vec<Vec3> = Vec::with_capacity(frame_count);

    let tgt_hips_parent_rot =
        target.parents[tgt_hips].map_or(Quat::IDENTITY, |p| tgt_rest_world_rot[p]);
    let tgt_hips_parent_inv = tgt_hips_parent_rot.inverse();

    for f in 0..frame_count {
        let src_local = bvh.sample_local_pose(f);
        let src_world_mats = compute_world_transforms(&src_parents, &src_local, Mat4::IDENTITY);
        let src_world_rots = compute_world_rotations(&src_parents, &src_local, Quat::IDENTITY);

        let mut tgt_pose = target.rest_local.clone();

        for t_idx in 0..target.bone_count() {
            let Some(s_idx) = tgt_to_src[t_idx] else {
                continue;
            };
            let q_src_delta = match src_mapped_parent[t_idx] {
                Some(sp) => normalize_quat(src_world_rots[sp].inverse() * src_world_rots[s_idx]),
                None => src_world_rots[s_idx],
            };
            let qa = q_align[t_idx];
            let q_rest_target = normalize_quat(target.rest_local[t_idx].rotation);
            let q_target = normalize_quat(q_rest_target * qa * q_src_delta * qa.inverse());
            tgt_pose[t_idx].rotation = q_target;
        }

        // Apply hip translation scaled by hip height ratio and rotated by facing alignment.
        let src_hip_now = src_world_mats[src_hips].w_axis.truncate();
        let world_delta = (facing * (src_hip_now - src_hip_ref)) * hip_scale;
        tgt_pose[tgt_hips].translation =
            target.rest_local[tgt_hips].translation + tgt_hips_parent_inv * world_delta;

        hip_world_xz.push(Vec3::new(world_delta.x, 0.0, world_delta.z));
        frames.push(tgt_pose);
    }

    // Optional foot-contact locking in world space (before stripping horizontal root motion).
    if config.lock_foot_contacts && frames.len() >= 2 {
        apply_foot_contact_locking(target, &tgt_canon, &mut frames, bvh.frame_time, config);
    }

    // Optional root-motion extraction: strip horizontal XZ translation into `root_deltas`.
    let mut root_deltas = vec![Vec3::ZERO; frame_count];
    if config.extract_root_motion && frame_count > 0 {
        for f in 0..frame_count {
            if f > 0 {
                root_deltas[f] = hip_world_xz[f] - hip_world_xz[f - 1];
            }
            let horiz_local = tgt_hips_parent_inv * hip_world_xz[f];
            frames[f][tgt_hips].translation -= horiz_local;
        }
    }

    Ok(RetargetedClip {
        name: name.into(),
        fps: bvh.fps(),
        bone_names: target.bone_names.clone(),
        frames,
        root_deltas,
        mapped_bones,
    })
}

fn compute_facing_alignment(
    src_canon: &HashMap<CanonicalBone, usize>,
    src_rest: &[Vec3],
    tgt_canon: &HashMap<CanonicalBone, usize>,
    tgt_rest: &[Vec3],
) -> Quat {
    let across = |canon: &HashMap<CanonicalBone, usize>, rest: &[Vec3]| -> Option<Vec3> {
        let mut sum = Vec3::ZERO;
        let mut count = 0;
        for (l, r) in [
            (CanonicalBone::LeftUpLeg, CanonicalBone::RightUpLeg),
            (CanonicalBone::LeftArm, CanonicalBone::RightArm),
            (CanonicalBone::LeftShoulder, CanonicalBone::RightShoulder),
        ] {
            if let (Some(&li), Some(&ri)) = (canon.get(&l), canon.get(&r)) {
                sum += (rest[li] - rest[ri]).with_y(0.0);
                count += 1;
            }
        }
        (count > 0 && sum.length_squared() > 1e-6).then(|| sum.normalize())
    };

    let (Some(was), Some(to)) = (across(src_canon, src_rest), across(tgt_canon, tgt_rest)) else {
        return Quat::IDENTITY;
    };

    let angle = f32::atan2(was.z * to.x - was.x * to.z, was.x * to.x + was.z * to.z);
    let quarter = std::f32::consts::FRAC_PI_2;
    let snapped = (angle / quarter).round() * quarter;
    if snapped.abs() < 1e-4 {
        Quat::IDENTITY
    } else {
        Quat::from_rotation_y(snapped)
    }
}

fn apply_foot_contact_locking(
    target: &SkeletonDescriptor,
    tgt_canon: &HashMap<CanonicalBone, usize>,
    frames: &mut [Vec<BoneTransform>],
    frame_time: f32,
    config: &RetargetConfig,
) {
    let left_chain = match (
        tgt_canon.get(&CanonicalBone::LeftUpLeg),
        tgt_canon.get(&CanonicalBone::LeftLeg),
        tgt_canon.get(&CanonicalBone::LeftFoot),
    ) {
        (Some(&u), Some(&l), Some(&f)) => Some([u, l, f]),
        _ => None,
    };
    let right_chain = match (
        tgt_canon.get(&CanonicalBone::RightUpLeg),
        tgt_canon.get(&CanonicalBone::RightLeg),
        tgt_canon.get(&CanonicalBone::RightFoot),
    ) {
        (Some(&u), Some(&l), Some(&f)) => Some([u, l, f]),
        _ => None,
    };

    if left_chain.is_none() && right_chain.is_none() {
        return;
    }

    let dt = frame_time.max(1e-5);
    let n = frames.len();
    let rest_world = target.rest_world_positions();
    let ground_y = rest_world.iter().map(|p| p.y).fold(0.0f32, f32::min);

    let mut left_positions = vec![Vec3::ZERO; n];
    let mut right_positions = vec![Vec3::ZERO; n];
    for (f, pose) in frames.iter().enumerate() {
        let mats = target.world_transforms(pose, Mat4::IDENTITY);
        if let Some(chain) = left_chain {
            left_positions[f] = mats[chain[2]].w_axis.truncate();
        }
        if let Some(chain) = right_chain {
            right_positions[f] = mats[chain[2]].w_axis.truncate();
        }
    }

    let foot_speed = |positions: &[Vec3], f: usize| -> f32 {
        if f == 0 {
            positions[1].distance(positions[0]) / dt
        } else {
            positions[f].distance(positions[f - 1]) / dt
        }
    };

    let mut left_anchor: Option<Vec3> = None;
    let mut right_anchor: Option<Vec3> = None;

    let ik_config = IkPostPassConfig {
        max_pelvis_drop: 0.0,
        ..IkPostPassConfig::default()
    };

    for (f, pose) in frames.iter_mut().enumerate() {
        let mut targets = LimbIkTargets::default();

        if left_chain.is_some() {
            let pos = left_positions[f];
            let clearance = pos.y - ground_y;
            let speed = foot_speed(&left_positions, f);
            if clearance <= config.foot_lock_height + 1e-4 && speed <= config.foot_lock_speed {
                let anchor = *left_anchor.get_or_insert(pos);
                targets.left_foot = Some(FootIkTarget {
                    world_position: anchor,
                    surface_normal: Vec3::Y,
                    weight: 1.0,
                    ankle_height: 0.0,
                });
            } else {
                left_anchor = None;
            }
        }

        if right_chain.is_some() {
            let pos = right_positions[f];
            let clearance = pos.y - ground_y;
            let speed = foot_speed(&right_positions, f);
            if clearance <= config.foot_lock_height + 1e-4 && speed <= config.foot_lock_speed {
                let anchor = *right_anchor.get_or_insert(pos);
                targets.right_foot = Some(FootIkTarget {
                    world_position: anchor,
                    surface_normal: Vec3::Y,
                    weight: 1.0,
                    ankle_height: 0.0,
                });
            } else {
                right_anchor = None;
            }
        }

        if targets.left_foot.is_some() || targets.right_foot.is_some() {
            LimbIkSolver::solve_pose(target, pose, Mat4::IDENTITY, &targets, &ik_config);
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Runtime Foot & Hand IK Post-Pass
// ---------------------------------------------------------------------------

/// World-space ground contact target for a foot IK pass.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FootIkTarget {
    /// World-space sole contact position on the floor, stair, or slope.
    pub world_position: Vec3,
    /// Outward surface normal at the contact point (used for ankle slope alignment).
    pub surface_normal: Vec3,
    /// Blend weight in `[0.0, 1.0]`.
    pub weight: f32,
    /// Distance from the sole contact point along `surface_normal` up to the ankle joint.
    pub ankle_height: f32,
}

/// World-space reach target for a hand IK pass.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HandIkTarget {
    /// Desired world-space wrist/hand position.
    pub world_position: Vec3,
    /// Preferred elbow bend direction in world space (or `Vec3::ZERO` to use config default).
    pub pole_hint: Vec3,
    /// Optional desired world-space orientation for the hand bone.
    pub desired_rotation: Option<Quat>,
    /// Blend weight in `[0.0, 1.0]`.
    pub weight: f32,
}

/// Configuration parameters controlling pelvis adjustment, pole vectors, and ankle limits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IkPostPassConfig {
    /// Maximum downward pelvis offset (meters) so the lower foot on stairs/slopes can reach.
    pub max_pelvis_drop: f32,
    /// Knee bend hint direction in character local space (default `Vec3::Z`).
    pub foot_pole_forward: Vec3,
    /// Elbow bend hint direction in character local space (default `-Vec3::Z`).
    pub hand_pole_backward: Vec3,
    /// Maximum ankle tilt angle in radians when aligning to sloped surfaces (default `0.65`).
    pub max_ankle_tilt_rad: f32,
}

impl Default for IkPostPassConfig {
    fn default() -> Self {
        Self {
            max_pelvis_drop: 0.40,
            foot_pole_forward: Vec3::Z,
            hand_pole_backward: -Vec3::Z,
            max_ankle_tilt_rad: 0.65,
        }
    }
}

/// Collection of active foot and hand IK targets for a single pose solve.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LimbIkTargets {
    /// Optional left foot ground-contact target.
    pub left_foot: Option<FootIkTarget>,
    /// Optional right foot ground-contact target.
    pub right_foot: Option<FootIkTarget>,
    /// Optional left hand reach target.
    pub left_hand: Option<HandIkTarget>,
    /// Optional right hand reach target.
    pub right_hand: Option<HandIkTarget>,
}

/// Diagnostic report produced by [`LimbIkSolver::solve_pose`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IkSolveReport {
    /// Vertical world-space offset applied to the pelvis (negative when lowered).
    pub pelvis_offset_y: f32,
    /// Residual world-space distance error (meters) for the left ankle, or `0.0` if inactive.
    pub left_foot_error: f32,
    /// Residual world-space distance error (meters) for the right ankle, or `0.0` if inactive.
    pub right_foot_error: f32,
    /// Residual world-space distance error (meters) for the left hand, or `0.0` if inactive.
    pub left_hand_error: f32,
    /// Residual world-space distance error (meters) for the right hand, or `0.0` if inactive.
    pub right_hand_error: f32,
}

/// Runtime two-bone foot and hand IK post-pass solver backed by the internal `reach` solver.
pub struct LimbIkSolver;

impl LimbIkSolver {
    /// Solves pelvis drop, left/right leg IK with ankle slope alignment, and left/right arm IK
    /// in-place on `pose`.
    pub fn solve_pose(
        skeleton: &SkeletonDescriptor,
        pose: &mut [BoneTransform],
        root_world: Mat4,
        targets: &LimbIkTargets,
        config: &IkPostPassConfig,
    ) -> IkSolveReport {
        let mut report = IkSolveReport::default();
        if skeleton.bone_count() == 0 || pose.len() < skeleton.bone_count() {
            return report;
        }

        let names: Vec<&str> = skeleton.bone_names.iter().map(String::as_str).collect();
        let rest_world = skeleton.rest_world_positions();
        let canon = classify_skeleton(&names, &skeleton.parents, &rest_world, MocapProfile::Auto);

        let left_leg = match (
            canon.get(&CanonicalBone::LeftUpLeg),
            canon.get(&CanonicalBone::LeftLeg),
            canon.get(&CanonicalBone::LeftFoot),
        ) {
            (Some(&u), Some(&l), Some(&f)) => Some([u, l, f]),
            _ => None,
        };
        let right_leg = match (
            canon.get(&CanonicalBone::RightUpLeg),
            canon.get(&CanonicalBone::RightLeg),
            canon.get(&CanonicalBone::RightFoot),
        ) {
            (Some(&u), Some(&l), Some(&f)) => Some([u, l, f]),
            _ => None,
        };
        let left_arm = match (
            canon.get(&CanonicalBone::LeftArm),
            canon.get(&CanonicalBone::LeftForeArm),
            canon.get(&CanonicalBone::LeftHand),
        ) {
            (Some(&u), Some(&l), Some(&h)) => Some([u, l, h]),
            _ => None,
        };
        let right_arm = match (
            canon.get(&CanonicalBone::RightArm),
            canon.get(&CanonicalBone::RightForeArm),
            canon.get(&CanonicalBone::RightHand),
        ) {
            (Some(&u), Some(&l), Some(&h)) => Some([u, l, h]),
            _ => None,
        };

        let (_, root_rot_raw, _) = root_world.to_scale_rotation_translation();
        let root_rot = normalize_quat(root_rot_raw);
        let char_up = normalize_or(root_rot * Vec3::Y, Vec3::Y);

        // Compute desired ankle world positions.
        let ankle_goal = |t: FootIkTarget| -> (Vec3, Vec3) {
            let n = normalize_or(t.surface_normal, char_up);
            (t.world_position + n * t.ankle_height, n)
        };

        let initial_mats = skeleton.world_transforms(pose, root_world);

        // 1. Pelvis Y adjustment based on the lowest planted foot target.
        let max_drop = config.max_pelvis_drop.max(0.0);
        if max_drop > 0.0 {
            if let Some(&hips_idx) = canon.get(&CanonicalBone::Hips) {
                let mut required_drop = 0.0f32;
                for (chain, foot_opt) in [
                    (left_leg, targets.left_foot),
                    (right_leg, targets.right_foot),
                ] {
                    let (Some([u, l, f]), Some(target)) = (chain, foot_opt) else {
                        continue;
                    };
                    let w = sanitize_unit(target.weight);
                    if w <= 0.0 {
                        continue;
                    }
                    let (goal, _) = ankle_goal(target);
                    let hip_pos = initial_mats[u].w_axis.truncate();
                    let knee_pos = initial_mats[l].w_axis.truncate();
                    let ankle_pos = initial_mats[f].w_axis.truncate();
                    let leg_len =
                        (hip_pos.distance(knee_pos) + knee_pos.distance(ankle_pos)) * 0.995;
                    let horiz_sq = (goal.x - hip_pos.x).powi(2) + (goal.z - hip_pos.z).powi(2);
                    let max_vert = (leg_len * leg_len - horiz_sq).max(0.0).sqrt();
                    let lowest_reachable_y = hip_pos.y - max_vert;
                    if goal.y < lowest_reachable_y {
                        required_drop = required_drop.max((lowest_reachable_y - goal.y) * w);
                    }
                }

                let drop = required_drop.min(max_drop);
                if drop > 1e-6 {
                    report.pelvis_offset_y = -drop;
                    let world_shift = Vec3::new(0.0, report.pelvis_offset_y, 0.0);
                    let parent_mat =
                        skeleton.parents[hips_idx].map_or(root_world, |p| initial_mats[p]);
                    let local_shift = parent_mat.inverse().transform_vector3(world_shift);
                    pose[hips_idx].translation += local_shift;
                }
            }
        }

        // 2. Left & right two-bone leg IK + ankle slope alignment.
        let world_foot_pole = normalize_or(root_rot * config.foot_pole_forward, Vec3::Z);
        for (chain, foot_opt) in [
            (left_leg, targets.left_foot),
            (right_leg, targets.right_foot),
        ] {
            let (Some([u, l, f]), Some(target)) = (chain, foot_opt) else {
                continue;
            };
            let w = sanitize_unit(target.weight);
            if w <= 0.0 {
                continue;
            }
            let (goal, normal) = ankle_goal(target);
            let pre_mats = skeleton.world_transforms(pose, root_world);
            let orig_foot_world_rot = normalize_quat(pre_mats[f].to_scale_rotation_translation().1);

            solve_two_bone_chain(
                skeleton,
                pose,
                root_world,
                [u, l, f],
                goal,
                world_foot_pole,
                w,
            );

            // Ankle slope alignment using `reach::arc` clamped to `max_ankle_tilt_rad`.
            let post_mats = skeleton.world_transforms(pose, root_world);
            let shin_parent_idx = skeleton.parents[f].unwrap_or(l);
            let shin_world_rot =
                normalize_quat(post_mats[shin_parent_idx].to_scale_rotation_translation().1);

            let raw_tilt = reach::arc(char_up, normal);
            let (tilt_axis, tilt_angle) = raw_tilt.to_axis_angle();
            let max_tilt = config.max_ankle_tilt_rad.max(0.0);
            let clamped_tilt = if tilt_angle.is_finite() && tilt_angle > max_tilt {
                Quat::from_axis_angle(tilt_axis, max_tilt)
            } else {
                raw_tilt
            };

            let desired_foot_world_rot = normalize_quat(clamped_tilt * orig_foot_world_rot);
            let solved_foot_local =
                normalize_quat(shin_world_rot.inverse() * desired_foot_world_rot);
            pose[f].rotation = slerp_shortest(pose[f].rotation, solved_foot_local, w);
        }

        // 3. Left & right two-bone arm IK + optional hand world rotation.
        let default_hand_pole = normalize_or(root_rot * config.hand_pole_backward, -Vec3::Z);
        for (chain, hand_opt) in [
            (left_arm, targets.left_hand),
            (right_arm, targets.right_hand),
        ] {
            let (Some([u, l, h]), Some(target)) = (chain, hand_opt) else {
                continue;
            };
            let w = sanitize_unit(target.weight);
            if w <= 0.0 {
                continue;
            }
            let pole = if target.pole_hint.length_squared() > 1e-6 {
                target.pole_hint.normalize()
            } else {
                default_hand_pole
            };
            solve_two_bone_chain(
                skeleton,
                pose,
                root_world,
                [u, l, h],
                target.world_position,
                pole,
                w,
            );

            if let Some(desired_rot) = target.desired_rotation {
                let post_mats = skeleton.world_transforms(pose, root_world);
                let forearm_parent_idx = skeleton.parents[h].unwrap_or(l);
                let forearm_world_rot = normalize_quat(
                    post_mats[forearm_parent_idx]
                        .to_scale_rotation_translation()
                        .1,
                );
                let solved_hand_local =
                    normalize_quat(forearm_world_rot.inverse() * normalize_quat(desired_rot));
                pose[h].rotation = slerp_shortest(pose[h].rotation, solved_hand_local, w);
            }
        }

        // 4. Measure residual errors from the final solved world transforms.
        let final_mats = skeleton.world_transforms(pose, root_world);
        if let (Some([_, _, f]), Some(t)) = (left_leg, targets.left_foot) {
            if sanitize_unit(t.weight) > 0.0 {
                let (goal, _) = ankle_goal(t);
                report.left_foot_error = final_mats[f].w_axis.truncate().distance(goal);
            }
        }
        if let (Some([_, _, f]), Some(t)) = (right_leg, targets.right_foot) {
            if sanitize_unit(t.weight) > 0.0 {
                let (goal, _) = ankle_goal(t);
                report.right_foot_error = final_mats[f].w_axis.truncate().distance(goal);
            }
        }
        if let (Some([_, _, h]), Some(t)) = (left_arm, targets.left_hand) {
            if sanitize_unit(t.weight) > 0.0 {
                report.left_hand_error = final_mats[h].w_axis.truncate().distance(t.world_position);
            }
        }
        if let (Some([_, _, h]), Some(t)) = (right_arm, targets.right_hand) {
            if sanitize_unit(t.weight) > 0.0 {
                report.right_hand_error =
                    final_mats[h].w_axis.truncate().distance(t.world_position);
            }
        }

        report
    }
}

/// Solves a two-bone limb `[upper, lower, end]` toward `target_world` using
/// [`crate::reach::way_towards`] and [`crate::reach::bend`], blended by `weight`.
fn solve_two_bone_chain(
    skeleton: &SkeletonDescriptor,
    pose: &mut [BoneTransform],
    root_world: Mat4,
    [upper, lower, end]: [usize; 3],
    target_world: Vec3,
    pole_world: Vec3,
    weight: f32,
) {
    let mats = skeleton.world_transforms(pose, root_world);
    let limb = [
        mats[upper].w_axis.truncate(),
        mats[lower].w_axis.truncate(),
        mats[end].w_axis.truncate(),
    ];

    let bend_dir = reach::way_towards(limb, pole_world);
    let [first_delta, second_delta] = reach::bend(limb, target_world, bend_dir);

    let (_, root_rot, _) = root_world.to_scale_rotation_translation();
    let root_rot = normalize_quat(root_rot);

    let upper_parent_rot = skeleton.parents[upper].map_or(root_rot, |p| {
        normalize_quat(mats[p].to_scale_rotation_translation().1)
    });
    let upper_world_rot = normalize_quat(mats[upper].to_scale_rotation_translation().1);
    let lower_world_rot = normalize_quat(mats[lower].to_scale_rotation_translation().1);

    let solved_upper_world = normalize_quat(first_delta * upper_world_rot);
    let solved_upper_local = normalize_quat(upper_parent_rot.inverse() * solved_upper_world);

    let old_upper_local = pose[upper].rotation;
    let old_lower_local = pose[lower].rotation;

    // Temporarily compute full-weight lower local rotation under the solved upper rotation.
    pose[upper].rotation = solved_upper_local;
    let mid_mats = skeleton.world_transforms(pose, root_world);
    let lower_parent_rot = skeleton.parents[lower].map_or(root_rot, |p| {
        normalize_quat(mid_mats[p].to_scale_rotation_translation().1)
    });
    let solved_lower_world = normalize_quat(second_delta * lower_world_rot);
    let solved_lower_local = normalize_quat(lower_parent_rot.inverse() * solved_lower_world);

    // Blend both joints smoothly by `weight`.
    pose[upper].rotation = slerp_shortest(old_upper_local, solved_upper_local, weight);
    pose[lower].rotation = slerp_shortest(old_lower_local, solved_lower_local, weight);
}

// ---------------------------------------------------------------------------
// 3. Masked Layered Skeletal Blending & Gestures
// ---------------------------------------------------------------------------

/// High-level anatomical regions used to generate a [`BoneMask`] automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BoneRegion {
    /// Every bone in the skeleton.
    FullBody,
    /// Pelvis/hips and both legs (thighs, shins, feet, toes).
    LowerBody,
    /// Spine, chest, neck, head, face, and both arms/hands.
    UpperBody,
    /// Spine, chest, neck, head, and face (excluding both arms and lower body).
    SpineAndHead,
    /// Left shoulder/clavicle, upper arm, forearm, hand, and left fingers.
    LeftArm,
    /// Right shoulder/clavicle, upper arm, forearm, hand, and right fingers.
    RightArm,
    /// Both left and right arms, hands, and fingers.
    BothArms,
    /// Neck, head, and head descendants.
    Head,
    /// Facial bones (jaw, eyes, brows, lips, cheeks, etc.).
    Face,
}

/// Blending rule used by a [`PoseLayer`] inside [`LayeredPoseMixer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayerBlendMode {
    /// Replaces base transforms via weighted `lerp`/`slerp`.
    #[default]
    Override,
    /// Applies the transform delta relative to `reference_pose` (or identity) on top of base.
    Additive,
}

impl BoneMask {
    /// Builds a per-bone weight mask covering an anatomical [`BoneRegion`] of `skeleton`.
    ///
    /// Automatically classifies humanoid bones across Mixamo, CMU, Rokoko, VRM, and
    /// `rndr_character` naming conventions and propagates membership down ancestor/descendant
    /// subtrees (such as fingers under hands or facial bones under the head).
    pub fn for_region(skeleton: &SkeletonDescriptor, region: BoneRegion) -> Self {
        let count = skeleton.bone_count();
        if count == 0 {
            return Self::none(0);
        }
        if region == BoneRegion::FullBody {
            return Self::all(count);
        }

        let names: Vec<&str> = skeleton.bone_names.iter().map(String::as_str).collect();
        let rest_world = skeleton.rest_world_positions();
        let canon = classify_skeleton(&names, &skeleton.parents, &rest_world, MocapProfile::Auto);

        let is_descendant_of = |bone: usize, roots: &[usize]| -> bool {
            let mut cur = Some(bone);
            let mut steps = 0usize;
            while let Some(idx) = cur {
                if roots.contains(&idx) {
                    return true;
                }
                cur = skeleton.parents.get(idx).copied().flatten();
                steps += 1;
                if steps > count {
                    break;
                }
            }
            false
        };

        let collect = |bones: &[CanonicalBone]| -> Vec<usize> {
            bones
                .iter()
                .filter_map(|cb| canon.get(cb).copied())
                .collect()
        };

        let left_arm_roots = collect(&[
            CanonicalBone::LeftShoulder,
            CanonicalBone::LeftArm,
            CanonicalBone::LeftForeArm,
            CanonicalBone::LeftHand,
        ]);
        let right_arm_roots = collect(&[
            CanonicalBone::RightShoulder,
            CanonicalBone::RightArm,
            CanonicalBone::RightForeArm,
            CanonicalBone::RightHand,
        ]);
        let leg_roots = collect(&[
            CanonicalBone::LeftUpLeg,
            CanonicalBone::LeftLeg,
            CanonicalBone::LeftFoot,
            CanonicalBone::LeftToeBase,
            CanonicalBone::RightUpLeg,
            CanonicalBone::RightLeg,
            CanonicalBone::RightFoot,
            CanonicalBone::RightToeBase,
        ]);
        let spine_roots = collect(&[
            CanonicalBone::Spine,
            CanonicalBone::Spine1,
            CanonicalBone::Spine2,
            CanonicalBone::Neck,
            CanonicalBone::Head,
        ]);
        let head_roots = collect(&[CanonicalBone::Neck, CanonicalBone::Head]);
        let head_only = canon.get(&CanonicalBone::Head).copied();
        let hips = canon.get(&CanonicalBone::Hips).copied();

        let mut weights = vec![0.0f32; count];

        for (i, slot) in weights.iter_mut().enumerate() {
            let included = match region {
                BoneRegion::FullBody => true,
                BoneRegion::LeftArm => is_descendant_of(i, &left_arm_roots),
                BoneRegion::RightArm => is_descendant_of(i, &right_arm_roots),
                BoneRegion::BothArms => {
                    is_descendant_of(i, &left_arm_roots) || is_descendant_of(i, &right_arm_roots)
                }
                BoneRegion::LowerBody => Some(i) == hips || is_descendant_of(i, &leg_roots),
                BoneRegion::UpperBody => {
                    Some(i) != hips
                        && !is_descendant_of(i, &leg_roots)
                        && (is_descendant_of(i, &spine_roots)
                            || is_descendant_of(i, &left_arm_roots)
                            || is_descendant_of(i, &right_arm_roots))
                }
                BoneRegion::SpineAndHead => {
                    Some(i) != hips
                        && !is_descendant_of(i, &leg_roots)
                        && !is_descendant_of(i, &left_arm_roots)
                        && !is_descendant_of(i, &right_arm_roots)
                        && is_descendant_of(i, &spine_roots)
                }
                BoneRegion::Head => is_descendant_of(i, &head_roots),
                BoneRegion::Face => {
                    let is_strict_head_child =
                        head_only.is_some_and(|h| i != h && is_descendant_of(i, &[h]));
                    let canon_face = matches!(
                        classify_bone_name(names[i], MocapProfile::Auto),
                        Some(CanonicalBone::Jaw | CanonicalBone::LeftEye | CanonicalBone::RightEye)
                    );
                    canon_face
                        || (is_face_keyword(names[i])
                            && (head_only.is_none()
                                || is_strict_head_child
                                || Some(i) != head_only))
                }
            };
            *slot = if included { 1.0 } else { 0.0 };
        }

        Self { weights }
    }
}

/// A single masked animation layer evaluated by [`LayeredPoseMixer`].
#[derive(Clone, Debug, PartialEq)]
pub struct PoseLayer {
    /// Human-readable layer name (e.g. `"Wave"`, `"AimPitch"`, `"Breathing"`).
    pub name: String,
    /// Local-space bone transforms contributed by this layer.
    pub pose: Vec<BoneTransform>,
    /// Per-bone blend weights in `[0.0, 1.0]`.
    pub mask: BoneMask,
    /// Global layer blend weight in `[0.0, 1.0]`.
    pub weight: f32,
    /// Blending mode (`Override` or `Additive`).
    pub mode: LayerBlendMode,
    /// Reference pose for [`LayerBlendMode::Additive`] delta calculation.
    /// Defaults to [`BoneTransform::identity`] per bone when `None`.
    pub reference_pose: Option<Vec<BoneTransform>>,
}

/// Evaluates stacked masked skeletal pose layers (override + additive) on top of a base pose.
pub struct LayeredPoseMixer;

impl LayeredPoseMixer {
    /// Evaluates `layers` in order on top of `base` and returns the blended local-space pose.
    ///
    /// - [`LayerBlendMode::Override`] interpolates each bone toward `layer.pose[i]` by
    ///   `layer.weight * layer.mask.weight(i)` using `lerp` + shortest-path `slerp`.
    /// - [`LayerBlendMode::Additive`] computes the delta between `layer.pose[i]` and
    ///   `layer.reference_pose[i]` (or [`BoneTransform::identity`]) and applies the scaled
    ///   translation/scale offset and slerped rotation delta on top of the accumulated pose.
    pub fn evaluate(base: &[BoneTransform], layers: &[PoseLayer]) -> Vec<BoneTransform> {
        let mut out = base.to_vec();
        for layer in layers {
            let layer_weight = sanitize_unit(layer.weight);
            if layer_weight <= 0.0 {
                continue;
            }
            for (i, slot) in out.iter_mut().enumerate() {
                let Some(&layer_bone) = layer.pose.get(i) else {
                    continue;
                };
                let effective = sanitize_unit(layer_weight * layer.mask.weight(i));
                if effective <= 0.0 {
                    continue;
                }
                match layer.mode {
                    LayerBlendMode::Override => {
                        *slot = BoneTransform::lerp(*slot, layer_bone, effective);
                    }
                    LayerBlendMode::Additive => {
                        let reference = layer
                            .reference_pose
                            .as_ref()
                            .and_then(|r| r.get(i).copied())
                            .unwrap_or_else(BoneTransform::identity);
                        *slot = BoneTransform::additive(*slot, layer_bone, reference, effective);
                    }
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    /// Builds a standard standing humanoid skeleton in T-pose or A-pose (arms lowered 45°).
    fn make_humanoid_skeleton(
        a_pose: bool,
        height_scale: f32,
        with_face: bool,
    ) -> SkeletonDescriptor {
        let arm_dx = if a_pose { 0.25 * FRAC_PI_4.cos() } else { 0.25 };
        let arm_dy = if a_pose { -0.25 * FRAC_PI_4.sin() } else { 0.0 };

        let mut specs: Vec<(&str, Option<usize>, Vec3)> = vec![
            ("Hips", None, Vec3::new(0.0, 0.95, 0.0)),             // 0
            ("Spine", Some(0), Vec3::new(0.0, 0.15, 0.0)),         // 1
            ("Spine1", Some(1), Vec3::new(0.0, 0.15, 0.0)),        // 2
            ("Spine2", Some(2), Vec3::new(0.0, 0.15, 0.0)),        // 3
            ("Neck", Some(3), Vec3::new(0.0, 0.10, 0.0)),          // 4
            ("Head", Some(4), Vec3::new(0.0, 0.12, 0.0)),          // 5
            ("LeftShoulder", Some(3), Vec3::new(0.08, 0.05, 0.0)), // 6
            ("LeftArm", Some(6), Vec3::new(0.10, 0.0, 0.0)),       // 7
            ("LeftForeArm", Some(7), Vec3::new(arm_dx, arm_dy, 0.0)), // 8
            ("LeftHand", Some(8), Vec3::new(arm_dx, arm_dy, 0.0)), // 9
            ("RightShoulder", Some(3), Vec3::new(-0.08, 0.05, 0.0)), // 10
            ("RightArm", Some(10), Vec3::new(-0.10, 0.0, 0.0)),    // 11
            ("RightForeArm", Some(11), Vec3::new(-arm_dx, arm_dy, 0.0)), // 12
            ("RightHand", Some(12), Vec3::new(-arm_dx, arm_dy, 0.0)), // 13
            ("LeftUpLeg", Some(0), Vec3::new(0.10, -0.05, 0.0)),   // 14
            ("LeftLeg", Some(14), Vec3::new(0.0, -0.42, 0.02)),    // 15
            ("LeftFoot", Some(15), Vec3::new(0.0, -0.40, -0.02)),  // 16 (y = 0.08)
            ("LeftToes", Some(16), Vec3::new(0.0, -0.05, 0.12)),   // 17
            ("RightUpLeg", Some(0), Vec3::new(-0.10, -0.05, 0.0)), // 18
            ("RightLeg", Some(18), Vec3::new(0.0, -0.42, 0.02)),   // 19
            ("RightFoot", Some(19), Vec3::new(0.0, -0.40, -0.02)), // 20 (y = 0.08)
            ("RightToes", Some(20), Vec3::new(0.0, -0.05, 0.12)),  // 21
        ];
        if with_face {
            specs.push(("Jaw", Some(5), Vec3::new(0.0, -0.04, 0.05))); // 22
            specs.push(("LeftEye", Some(5), Vec3::new(0.03, 0.02, 0.08))); // 23
            specs.push(("RightEye", Some(5), Vec3::new(-0.03, 0.02, 0.08))); // 24
            specs.push(("LeftIndex1", Some(9), Vec3::new(0.06, 0.0, 0.01))); // 25
        }

        let bone_names = specs.iter().map(|(n, _, _)| (*n).to_string()).collect();
        let parents = specs.iter().map(|(_, p, _)| *p).collect();
        let rest_local = specs
            .iter()
            .map(|(_, _, off)| BoneTransform {
                translation: *off * height_scale,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .collect();
        SkeletonDescriptor::new(bone_names, parents, rest_local)
    }

    const SAMPLE_MIXAMO_BVH: &str = r#"HIERARCHY
ROOT mixamorig:Hips
{
    OFFSET 0.0 95.0 0.0
    CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
    JOINT mixamorig:Spine
    {
        OFFSET 0.0 20.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:Head
        {
            OFFSET 0.0 35.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            End Site
            {
                OFFSET 0.0 15.0 0.0
            }
        }
        JOINT mixamorig:LeftArm
        {
            OFFSET 18.0 25.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:LeftForeArm
            {
                OFFSET 28.0 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT mixamorig:LeftHand
                {
                    OFFSET 26.0 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    End Site
                    {
                        OFFSET 10.0 0.0 0.0
                    }
                }
            }
        }
        JOINT mixamorig:RightArm
        {
            OFFSET -18.0 25.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:RightForeArm
            {
                OFFSET -28.0 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT mixamorig:RightHand
                {
                    OFFSET -26.0 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    End Site
                    {
                        OFFSET -10.0 0.0 0.0
                    }
                }
            }
        }
    }
    JOINT mixamorig:LeftUpLeg
    {
        OFFSET 10.0 -5.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:LeftLeg
        {
            OFFSET 0.0 -42.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:LeftFoot
            {
                OFFSET 0.0 -40.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                End Site
                {
                    OFFSET 0.0 -8.0 12.0
                }
            }
        }
    }
    JOINT mixamorig:RightUpLeg
    {
        OFFSET -10.0 -5.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:RightLeg
        {
            OFFSET 0.0 -42.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:RightFoot
            {
                OFFSET 0.0 -40.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                End Site
                {
                    OFFSET 0.0 -8.0 12.0
                }
            }
        }
    }
}
MOTION
Frames: 3
Frame Time: 0.033333335
0.0 0.0 0.0 0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0
0.0 5.0 50.0 0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 30.0  0.0 90.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0
0.0 0.0 100.0 0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0
"#;

    #[test]
    fn bvh_parse_valid_and_sample_fk() {
        let bvh = BvhMotion::parse(SAMPLE_MIXAMO_BVH).expect("valid BVH should parse");
        assert_eq!(bvh.joints.len(), 15);
        assert_eq!(bvh.frame_count(), 3);
        assert!((bvh.fps() - 30.0).abs() < 1e-3);
        assert!((bvh.duration() - 2.0 * bvh.frame_time).abs() < 1e-5);
        assert_eq!(bvh.joints[0].name, "mixamorig:Hips");
        assert_eq!(bvh.joints[0].parent, None);
        assert_eq!(bvh.joints[2].end_site, Some(Vec3::new(0.0, 15.0, 0.0)));

        let pos0 = bvh.sample_world_positions(0);
        assert!((pos0[0] - Vec3::new(0.0, 95.0, 0.0)).length() < 1e-4);
        let head_idx = 2;
        assert!((pos0[head_idx] - Vec3::new(0.0, 150.0, 0.0)).length() < 1e-4);

        let pos2 = bvh.sample_world_positions(2);
        assert!((pos2[0] - Vec3::new(0.0, 95.0, 100.0)).length() < 1e-4);
    }

    #[test]
    fn bvh_parse_custom_euler_order_xyz_vs_zyx() {
        let make_bvh = |order: &str| {
            format!(
                "HIERARCHY\nROOT Root\n{{\n  OFFSET 0 0 0\n  CHANNELS 3 {order}\n  JOINT Tip\n  {{\n    OFFSET 0 1 0\n    CHANNELS 0\n  }}\n}}\nMOTION\nFrames: 1\nFrame Time: 0.04\n90 90 0\n"
            )
        };
        let bvh_xyz = BvhMotion::parse(&make_bvh("Xrotation Yrotation Zrotation")).unwrap();
        let bvh_yxz = BvhMotion::parse(&make_bvh("Yrotation Xrotation Zrotation")).unwrap();

        let p_xyz = bvh_xyz.sample_world_positions(0)[1];
        let p_yxz = bvh_yxz.sample_world_positions(0)[1];

        // R_x(90) * R_y(90) * (0,1,0) = R_x(90) * (0,1,0) = (0,0,1)
        assert!((p_xyz - Vec3::Z).length() < 1e-4, "got {p_xyz}");
        // R_y(90) * R_x(90) * (0,1,0) = R_y(90) * (0,0,1) = (1,0,0)
        assert!((p_yxz - Vec3::X).length() < 1e-4, "got {p_yxz}");
    }

    #[test]
    fn bvh_parse_rejects_malformed_inputs() {
        assert!(BvhMotion::parse("").is_err());
        assert!(BvhMotion::parse("MOTION\nFrames: 0\nFrame Time: 0.1\n").is_err());
        assert!(BvhMotion::parse("HIERARCHY\nROOT A { OFFSET 0 0 0 }\n").is_err());
        assert!(BvhMotion::parse(
            "HIERARCHY\nROOT A {\n OFFSET 0 0 0\n CHANNELS 2 Xrotation\n}\nMOTION\nFrames: 0\nFrame Time: 0.1\n"
        )
        .is_err());
        assert!(BvhMotion::parse(
            "HIERARCHY\nROOT A {\n OFFSET 0 0 0\n CHANNELS 1 Wrotation\n}\nMOTION\nFrames: 0\nFrame Time: 0.1\n"
        )
        .is_err());
        assert!(BvhMotion::parse(
            "HIERARCHY\nROOT A {\n OFFSET 0 0 0\n CHANNELS 1 Xrotation\n}\nMOTION\nFrames: 2\nFrame Time: 0.0\n0\n0\n"
        )
        .is_err());
        assert!(BvhMotion::parse(
            "HIERARCHY\nROOT A {\n OFFSET 0 0 0\n CHANNELS 1 Xrotation\n}\nMOTION\nFrames: 2\nFrame Time: 0.033\n10.0\n"
        )
        .is_err());
    }

    #[test]
    fn retarget_bvh_t_pose_to_a_pose_preserves_rest_and_twist_axis() {
        let bvh = BvhMotion::parse(SAMPLE_MIXAMO_BVH).unwrap();
        let target_a_pose = make_humanoid_skeleton(true, 1.0, false);

        let cfg = RetargetConfig {
            profile: MocapProfile::Mixamo,
            normalize_hip_scale: true,
            extract_root_motion: false,
            lock_foot_contacts: false,
            ..RetargetConfig::default()
        };
        let clip = retarget_bvh("Walk", &bvh, &target_a_pose, &cfg).unwrap();
        assert!(clip.mapped_bones >= 14);
        assert_eq!(clip.frames.len(), 3);

        // Frame 0 in BVH is rest pose -> target A-pose rotations must stay identical to rest!
        let left_arm_idx = target_a_pose.find_bone("LeftArm").unwrap();
        let left_forearm_idx = target_a_pose.find_bone("LeftForeArm").unwrap();
        assert!(
            clip.frames[0][left_arm_idx]
                .rotation
                .angle_between(target_a_pose.rest_local[left_arm_idx].rotation)
                < 1e-4
        );

        // Frame 1 in BVH twists LeftArm by 90° around X (the T-pose bone axis).
        // On the A-pose target, that twist must map to a 90° rotation around the A-pose
        // upper-arm axis, so the forearm joint position stays along the A-pose arm line!
        let mats0 = target_a_pose.world_transforms(&clip.frames[0], Mat4::IDENTITY);
        let mats1 = target_a_pose.world_transforms(&clip.frames[1], Mat4::IDENTITY);
        let arm_dir_0 = (mats0[left_forearm_idx].w_axis.truncate()
            - mats0[left_arm_idx].w_axis.truncate())
        .normalize();
        let arm_dir_1 = (mats1[left_forearm_idx].w_axis.truncate()
            - mats1[left_arm_idx].w_axis.truncate())
        .normalize();
        assert!(
            arm_dir_0.dot(arm_dir_1) > 0.999,
            "pure axial twist should not swing A-pose arm off axis: {arm_dir_0} vs {arm_dir_1}"
        );
        // And the arm itself must actually have rotated by ~90°.
        let angle = clip.frames[1][left_arm_idx]
            .rotation
            .angle_between(target_a_pose.rest_local[left_arm_idx].rotation);
        assert!(
            (angle - FRAC_PI_2).abs() < 1e-3,
            "expected ~pi/2, got {angle}"
        );
    }

    #[test]
    fn retarget_bvh_hip_scale_and_root_motion_extraction() {
        let bvh = BvhMotion::parse(SAMPLE_MIXAMO_BVH).unwrap();
        let tall_target = make_humanoid_skeleton(false, 2.0, false);

        // Source hip height is 95 - 8 = 87 cm; tall target hip height is (0.95 - 0.03) * 2 = 1.84 m.
        // Source moves +100 cm in Z over 2 frames.
        let cfg = RetargetConfig {
            profile: MocapProfile::Mixamo,
            normalize_hip_scale: true,
            extract_root_motion: true,
            lock_foot_contacts: false,
            ..RetargetConfig::default()
        };
        let clip = retarget_bvh("WalkTall", &bvh, &tall_target, &cfg).unwrap();

        // Horizontal XZ displacement in the pose must be extracted (in-place horizontally).
        let hips_idx = tall_target.find_bone("Hips").unwrap();
        for frame in &clip.frames {
            assert!(
                frame[hips_idx].translation.x.abs() < 1e-4,
                "hips X should remain in-place"
            );
            assert!(
                frame[hips_idx].translation.z.abs() < 1e-4,
                "hips Z should remain in-place"
            );
        }
        // Vertical Y bobbing (+5 cm on frame 1) must be preserved and scaled by hip ratio!
        let rest_y = tall_target.rest_local[hips_idx].translation.y;
        assert!(clip.frames[1][hips_idx].translation.y > rest_y + 0.05);

        // Sum of root_deltas equals total scaled Z displacement (~100 * (1.84 / 87) ≈ 2.11 m).
        let total_root: Vec3 = clip.root_deltas.iter().copied().sum();
        assert_eq!(clip.root_deltas[0], Vec3::ZERO);
        assert!(total_root.z > 1.8 && total_root.z < 2.5, "got {total_root}");
        assert!(total_root.y.abs() < 1e-5);

        // Smooth interpolation via RetargetedClip::sample.
        let mid_t = 0.5 / clip.fps;
        let sampled = clip.sample(mid_t, false);
        let expected_y =
            (clip.frames[0][hips_idx].translation.y + clip.frames[1][hips_idx].translation.y) * 0.5;
        assert!((sampled[hips_idx].translation.y - expected_y).abs() < 1e-4);

        // Looping wraps seamlessly back to frame 0.
        let looped = clip.sample(3.0 / clip.fps, true);
        assert!(
            (looped[hips_idx].translation - clip.frames[0][hips_idx].translation).length() < 1e-4
        );
    }

    #[test]
    fn retarget_bvh_cross_profile_cmu_to_rndr_character() {
        let cmu_bvh = r#"HIERARCHY
ROOT Hips
{
    OFFSET 0.0 0.0 0.0
    CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
    JOINT lfemur
    {
        OFFSET 0.1 -0.05 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT ltibia
        {
            OFFSET 0.0 -0.42 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT lfoot
            {
                OFFSET 0.0 -0.40 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
    JOINT rfemur
    {
        OFFSET -0.1 -0.05 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT rtibia
        {
            OFFSET 0.0 -0.42 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT rfoot
            {
                OFFSET 0.0 -0.40 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
    JOINT lowerback
    {
        OFFSET 0.0 0.15 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT thorax
        {
            OFFSET 0.0 0.25 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT head
            {
                OFFSET 0.0 0.20 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
            JOINT lhumerus
            {
                OFFSET 0.18 0.05 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT lradius
                {
                    OFFSET 0.25 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    JOINT lwrist
                    {
                        OFFSET 0.25 0.0 0.0
                        CHANNELS 3 Zrotation Xrotation Yrotation
                    }
                }
            }
            JOINT rhumerus
            {
                OFFSET -0.18 0.05 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT rradius
                {
                    OFFSET -0.25 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    JOINT rwrist
                    {
                        OFFSET -0.25 0.0 0.0
                        CHANNELS 3 Zrotation Xrotation Yrotation
                    }
                }
            }
        }
    }
}
MOTION
Frames: 2
Frame Time: 0.033333335
0 0.87 0 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
0 0.87 0 0 0 0  0 20 0  0 -40 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 45  0 0 0  0 0 0  0 0 0  0 0 0
"#;
        let bvh = BvhMotion::parse(cmu_bvh).unwrap();
        let target = make_humanoid_skeleton(false, 1.0, false);
        let cfg = RetargetConfig {
            profile: MocapProfile::Cmu,
            lock_foot_contacts: false,
            ..RetargetConfig::default()
        };
        let clip = retarget_bvh("CmuTest", &bvh, &target, &cfg).unwrap();
        assert!(clip.mapped_bones >= 15, "mapped {}", clip.mapped_bones);

        let left_forearm = target.find_bone("LeftForeArm").unwrap();
        let elbow_angle = clip.frames[1][left_forearm]
            .rotation
            .angle_between(Quat::IDENTITY);
        assert!(
            (elbow_angle - 45.0f32.to_radians()).abs() < 1e-3,
            "expected ~45° elbow bend, got {}",
            elbow_angle.to_degrees()
        );
    }

    #[test]
    fn retarget_bvh_foot_contact_locking_reduces_slide() {
        // Synthetic BVH where the hips drift forward slowly (0.008 m/frame = 0.24 m/s < 0.35 m/s)
        // while legs stay straight, causing the planted feet to slide horizontally unless locked.
        let bvh_text = r#"HIERARCHY
ROOT Hips
{
    OFFSET 0.0 0.95 0.0
    CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
    JOINT Spine
    {
        OFFSET 0.0 0.20 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT LeftArm
        {
            OFFSET 0.18 0.25 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT LeftForeArm
            {
                OFFSET 0.25 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
        JOINT RightArm
        {
            OFFSET -0.18 0.25 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT RightForeArm
            {
                OFFSET -0.25 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
    JOINT LeftUpLeg
    {
        OFFSET 0.10 -0.05 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT LeftLeg
        {
            OFFSET 0.0 -0.42 0.02
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT LeftFoot
            {
                OFFSET 0.0 -0.40 -0.02
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
    JOINT RightUpLeg
    {
        OFFSET -0.10 -0.05 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT RightLeg
        {
            OFFSET 0.0 -0.42 0.02
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT RightFoot
            {
                OFFSET 0.0 -0.40 -0.02
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
}
MOTION
Frames: 4
Frame Time: 0.033333335
0 0 0.000 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
0 0 0.008 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
0 0 0.016 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
0 0 0.024 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
"#;
        let bvh = BvhMotion::parse(bvh_text).unwrap();
        let target = make_humanoid_skeleton(false, 1.0, false);
        let left_foot = target.find_bone("LeftFoot").unwrap();

        let unlocked = retarget_bvh(
            "Unlocked",
            &bvh,
            &target,
            &RetargetConfig {
                lock_foot_contacts: false,
                ..RetargetConfig::default()
            },
        )
        .unwrap();
        let locked = retarget_bvh(
            "Locked",
            &bvh,
            &target,
            &RetargetConfig {
                lock_foot_contacts: true,
                foot_lock_height: 0.12,
                foot_lock_speed: 0.35,
                ..RetargetConfig::default()
            },
        )
        .unwrap();

        let drift = |clip: &RetargetedClip| {
            let p0 = target.world_transforms(&clip.frames[0], Mat4::IDENTITY)[left_foot]
                .w_axis
                .truncate();
            let p3 = target.world_transforms(&clip.frames[3], Mat4::IDENTITY)[left_foot]
                .w_axis
                .truncate();
            p0.distance(p3)
        };

        let drift_unlocked = drift(&unlocked);
        let drift_locked = drift(&locked);
        assert!(
            drift_unlocked > 0.02,
            "expected slide, got {drift_unlocked}"
        );
        assert!(
            drift_locked < 0.002,
            "foot contact locking should eliminate slide: got {drift_locked} vs {drift_unlocked}"
        );
    }

    #[test]
    fn skeleton_descriptor_from_model_works() {
        let model = Model::read(crate::person::glb()).expect("test person glb should load");
        let desc = SkeletonDescriptor::from_model(&model);
        assert_eq!(desc.bone_count(), model.bones.len());
        let rest_world = desc.rest_world_positions();
        for (i, bone) in model.bones.iter().enumerate() {
            assert!(
                rest_world[i].distance(bone.joint) < 1e-4,
                "bone {} mismatch: {} vs {}",
                bone.name,
                rest_world[i],
                bone.joint
            );
        }
    }

    #[test]
    fn limb_ik_solver_stairs_pelvis_drop_and_ankle_slope() {
        let skel = make_humanoid_skeleton(false, 1.0, false);
        let mut pose = skel.rest_local.clone();

        // Left foot on a higher stair (+0.20 m), right foot on a lower stair (-0.18 m) with 20° slope!
        let slope_angle = 20.0f32.to_radians();
        let slope_normal = Quat::from_rotation_x(slope_angle) * Vec3::Y;

        let targets = LimbIkTargets {
            left_foot: Some(FootIkTarget {
                world_position: Vec3::new(0.10, 0.20, 0.05),
                surface_normal: Vec3::Y,
                weight: 1.0,
                ankle_height: 0.08,
            }),
            right_foot: Some(FootIkTarget {
                world_position: Vec3::new(-0.10, -0.18, 0.0),
                surface_normal: slope_normal,
                weight: 1.0,
                ankle_height: 0.08,
            }),
            left_hand: None,
            right_hand: None,
        };
        let cfg = IkPostPassConfig::default();
        let report = LimbIkSolver::solve_pose(&skel, &mut pose, Mat4::IDENTITY, &targets, &cfg);

        assert!(
            report.pelvis_offset_y < -0.10 && report.pelvis_offset_y >= -cfg.max_pelvis_drop,
            "pelvis should drop for lower stair: {}",
            report.pelvis_offset_y
        );
        assert!(
            report.left_foot_error < 2e-3,
            "left foot error too high: {}",
            report.left_foot_error
        );
        assert!(
            report.right_foot_error < 2e-3,
            "right foot error too high: {}",
            report.right_foot_error
        );

        // Verify left knee bent forward (+Z).
        let mats = skel.world_transforms(&pose, Mat4::IDENTITY);
        let left_knee = skel.find_bone("LeftLeg").unwrap();
        assert!(
            mats[left_knee].w_axis.z > 0.15,
            "knee should bend forward (+Z), got {}",
            mats[left_knee].w_axis.z
        );

        // Verify right foot aligned with the 20° slope normal.
        let right_foot = skel.find_bone("RightFoot").unwrap();
        let foot_rot = mats[right_foot]
            .to_scale_rotation_translation()
            .1
            .normalize();
        let foot_up = foot_rot * Vec3::Y;
        assert!(
            foot_up.angle_between(slope_normal) < 0.02,
            "right foot up {foot_up} should align with slope normal {slope_normal}"
        );
    }

    #[test]
    fn limb_ik_solver_clamps_extreme_ankle_tilt_and_solves_hands_with_root_transform() {
        let skel = make_humanoid_skeleton(false, 1.0, false);
        let mut pose = skel.rest_local.clone();

        // Character translated and rotated 90° around Y in world space.
        let root_world = Mat4::from_rotation_translation(
            Quat::from_rotation_y(FRAC_PI_2),
            Vec3::new(3.0, 1.0, -2.0),
        );

        let right_hand_target = root_world.transform_point3(Vec3::new(-0.35, 1.35, 0.25));
        let desired_hand_rot = Quat::from_rotation_y(FRAC_PI_2) * Quat::from_rotation_x(0.4);
        let steep_normal = Quat::from_rotation_x(1.3) * Vec3::Y; // 1.3 rad > max 0.65 rad

        let targets = LimbIkTargets {
            left_foot: Some(FootIkTarget {
                world_position: root_world.transform_point3(Vec3::new(0.10, 0.0, 0.0)),
                surface_normal: steep_normal,
                weight: 1.0,
                ankle_height: 0.08,
            }),
            right_foot: None,
            left_hand: None,
            right_hand: Some(HandIkTarget {
                world_position: right_hand_target,
                pole_hint: Vec3::ZERO,
                desired_rotation: Some(desired_hand_rot),
                weight: 1.0,
            }),
        };
        let cfg = IkPostPassConfig::default();
        let report = LimbIkSolver::solve_pose(&skel, &mut pose, root_world, &targets, &cfg);

        assert!(
            report.right_hand_error < 2e-3,
            "right hand error too high: {}",
            report.right_hand_error
        );

        let mats = skel.world_transforms(&pose, root_world);
        let right_hand = skel.find_bone("RightHand").unwrap();
        let solved_hand_rot = mats[right_hand]
            .to_scale_rotation_translation()
            .1
            .normalize();
        assert!(
            solved_hand_rot.angle_between(desired_hand_rot) < 1e-3,
            "hand orientation mismatch"
        );

        // Steep normal must clamp to `cfg.max_ankle_tilt_rad`.
        let left_foot = skel.find_bone("LeftFoot").unwrap();
        let solved_foot_rot = mats[left_foot]
            .to_scale_rotation_translation()
            .1
            .normalize();
        let foot_up = solved_foot_rot * Vec3::Y;
        let tilt = foot_up.angle_between(Vec3::Y);
        assert!(
            (tilt - cfg.max_ankle_tilt_rad).abs() < 0.02,
            "expected clamped tilt ~{}, got {tilt}",
            cfg.max_ankle_tilt_rad
        );
    }

    #[test]
    fn bone_mask_for_region_classifies_all_regions() {
        let skel = make_humanoid_skeleton(false, 1.0, true);
        let idx = |n: &str| skel.find_bone(n).unwrap();

        let full = BoneMask::for_region(&skel, BoneRegion::FullBody);
        assert!(full.weights.iter().all(|&w| w == 1.0));

        let lower = BoneMask::for_region(&skel, BoneRegion::LowerBody);
        assert_eq!(lower.weight(idx("Hips")), 1.0);
        assert_eq!(lower.weight(idx("LeftUpLeg")), 1.0);
        assert_eq!(lower.weight(idx("RightFoot")), 1.0);
        assert_eq!(lower.weight(idx("Spine")), 0.0);
        assert_eq!(lower.weight(idx("LeftArm")), 0.0);

        let upper = BoneMask::for_region(&skel, BoneRegion::UpperBody);
        assert_eq!(upper.weight(idx("Hips")), 0.0);
        assert_eq!(upper.weight(idx("LeftUpLeg")), 0.0);
        assert_eq!(upper.weight(idx("Spine")), 1.0);
        assert_eq!(upper.weight(idx("Head")), 1.0);
        assert_eq!(upper.weight(idx("LeftArm")), 1.0);
        assert_eq!(upper.weight(idx("LeftIndex1")), 1.0);

        let spine_head = BoneMask::for_region(&skel, BoneRegion::SpineAndHead);
        assert_eq!(spine_head.weight(idx("Spine")), 1.0);
        assert_eq!(spine_head.weight(idx("Head")), 1.0);
        assert_eq!(spine_head.weight(idx("LeftArm")), 0.0);
        assert_eq!(spine_head.weight(idx("RightArm")), 0.0);
        assert_eq!(spine_head.weight(idx("Hips")), 0.0);

        let left_arm = BoneMask::for_region(&skel, BoneRegion::LeftArm);
        assert_eq!(left_arm.weight(idx("LeftShoulder")), 1.0);
        assert_eq!(left_arm.weight(idx("LeftArm")), 1.0);
        assert_eq!(left_arm.weight(idx("LeftHand")), 1.0);
        assert_eq!(left_arm.weight(idx("LeftIndex1")), 1.0);
        assert_eq!(left_arm.weight(idx("RightArm")), 0.0);

        let right_arm = BoneMask::for_region(&skel, BoneRegion::RightArm);
        assert_eq!(right_arm.weight(idx("RightArm")), 1.0);
        assert_eq!(right_arm.weight(idx("RightHand")), 1.0);
        assert_eq!(right_arm.weight(idx("LeftArm")), 0.0);

        let both_arms = BoneMask::for_region(&skel, BoneRegion::BothArms);
        assert_eq!(both_arms.weight(idx("LeftArm")), 1.0);
        assert_eq!(both_arms.weight(idx("RightArm")), 1.0);
        assert_eq!(both_arms.weight(idx("Spine")), 0.0);

        let head = BoneMask::for_region(&skel, BoneRegion::Head);
        assert_eq!(head.weight(idx("Neck")), 1.0);
        assert_eq!(head.weight(idx("Head")), 1.0);
        assert_eq!(head.weight(idx("Jaw")), 1.0);
        assert_eq!(head.weight(idx("Spine2")), 0.0);

        let face = BoneMask::for_region(&skel, BoneRegion::Face);
        assert_eq!(face.weight(idx("Jaw")), 1.0);
        assert_eq!(face.weight(idx("LeftEye")), 1.0);
        assert_eq!(face.weight(idx("RightEye")), 1.0);
        assert_eq!(face.weight(idx("Head")), 0.0);
        assert_eq!(face.weight(idx("Neck")), 0.0);
    }

    #[test]
    fn layered_pose_mixer_combines_walk_override_wave_and_additive_breathing() {
        let skel = make_humanoid_skeleton(false, 1.0, false);
        let idx = |n: &str| skel.find_bone(n).unwrap();

        // Layer 0 (base): walking leg swing + slight spine twist.
        let mut walk_base = skel.rest_local.clone();
        walk_base[idx("LeftUpLeg")].rotation = Quat::from_rotation_x(0.45);
        walk_base[idx("RightUpLeg")].rotation = Quat::from_rotation_x(-0.45);
        walk_base[idx("Spine")].rotation = Quat::from_rotation_y(0.15);

        // Layer 1 (Override on RightArm): waving right arm raised 90°.
        let mut wave_pose = skel.rest_local.clone();
        wave_pose[idx("RightArm")].rotation = Quat::from_rotation_z(FRAC_PI_2);
        wave_pose[idx("RightForeArm")].rotation = Quat::from_rotation_z(0.6);

        let wave_layer = PoseLayer {
            name: "Wave".into(),
            pose: wave_pose,
            mask: BoneMask::for_region(&skel, BoneRegion::RightArm),
            weight: 1.0,
            mode: LayerBlendMode::Override,
            reference_pose: None,
        };

        // Layer 2 (Additive on SpineAndHead): subtle breathing pitch + chest lift.
        let mut breath_pose = skel.rest_local.clone();
        breath_pose[idx("Spine")].rotation = Quat::from_rotation_x(-0.10);
        breath_pose[idx("Spine")].translation += Vec3::new(0.0, 0.02, 0.0);

        let breath_layer = PoseLayer {
            name: "Breathing".into(),
            pose: breath_pose,
            mask: BoneMask::for_region(&skel, BoneRegion::SpineAndHead),
            weight: 0.5,
            mode: LayerBlendMode::Additive,
            reference_pose: Some(skel.rest_local.clone()),
        };

        let result = LayeredPoseMixer::evaluate(&walk_base, &[wave_layer, breath_layer]);

        let quat_angle = |a: Quat, b: Quat| -> f32 {
            2.0 * a
                .normalize()
                .dot(b.normalize())
                .abs()
                .clamp(0.0, 1.0)
                .acos()
        };

        // Legs must keep their exact walk pose.
        assert_eq!(result[idx("LeftUpLeg")], walk_base[idx("LeftUpLeg")]);
        assert_eq!(result[idx("RightUpLeg")], walk_base[idx("RightUpLeg")]);

        // Right arm must take the wave override pose.
        assert!(
            quat_angle(
                result[idx("RightArm")].rotation,
                Quat::from_rotation_z(FRAC_PI_2)
            ) < 1e-5
        );
        assert!(
            quat_angle(
                result[idx("RightForeArm")].rotation,
                Quat::from_rotation_z(0.6)
            ) < 1e-5
        );

        // Spine must have base walk twist PLUS 50% of breathing pitch and +0.01 Y lift.
        let expected_spine_rot =
            (Quat::from_rotation_x(-0.05) * Quat::from_rotation_y(0.15)).normalize();
        assert!(quat_angle(result[idx("Spine")].rotation, expected_spine_rot) < 1e-4);
        let expected_spine_y = walk_base[idx("Spine")].translation.y + 0.01;
        assert!((result[idx("Spine")].translation.y - expected_spine_y).abs() < 1e-5);
    }

    #[test]
    fn retarget_bvh_vrm_and_rokoko_profiles() {
        let vrm_bvh = r#"HIERARCHY
ROOT J_Bip_C_Hips
{
    OFFSET 0 0.95 0
    CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
    JOINT J_Bip_C_Spine
    {
        OFFSET 0 0.15 0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT J_Bip_C_Chest
        {
            OFFSET 0 0.15 0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT J_Bip_C_Head
            {
                OFFSET 0 0.25 0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
            JOINT J_Bip_L_UpperArm
            {
                OFFSET 0.18 0.10 0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT J_Bip_L_LowerArm
                {
                    OFFSET 0.25 0 0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    JOINT J_Bip_L_Hand
                    {
                        OFFSET 0.25 0 0
                        CHANNELS 3 Zrotation Xrotation Yrotation
                    }
                }
            }
            JOINT J_Bip_R_UpperArm
            {
                OFFSET -0.18 0.10 0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT J_Bip_R_LowerArm
                {
                    OFFSET -0.25 0 0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    JOINT J_Bip_R_Hand
                    {
                        OFFSET -0.25 0 0
                        CHANNELS 3 Zrotation Xrotation Yrotation
                    }
                }
            }
        }
    }
    JOINT J_Bip_L_UpperLeg
    {
        OFFSET 0.10 -0.05 0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT J_Bip_L_LowerLeg
        {
            OFFSET 0 -0.42 0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT J_Bip_L_Foot
            {
                OFFSET 0 -0.40 0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
    JOINT J_Bip_R_UpperLeg
    {
        OFFSET -0.10 -0.05 0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT J_Bip_R_LowerLeg
        {
            OFFSET 0 -0.42 0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT J_Bip_R_Foot
            {
                OFFSET 0 -0.40 0
                CHANNELS 3 Zrotation Xrotation Yrotation
            }
        }
    }
}
MOTION
Frames: 2
Frame Time: 0.033333335
0 0 0 0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
0 0 0 0 0 0  0 0 0  0 0 0  0 0 30  0 0 0  0 0 60  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0  0 0 0
"#;
        let bvh = BvhMotion::parse(vrm_bvh).unwrap();
        let target = make_humanoid_skeleton(false, 1.0, false);
        let cfg = RetargetConfig {
            profile: MocapProfile::Vrm,
            lock_foot_contacts: false,
            ..RetargetConfig::default()
        };
        let clip = retarget_bvh("VrmTest", &bvh, &target, &cfg).unwrap();
        assert!(clip.mapped_bones >= 16, "mapped {}", clip.mapped_bones);
        let head = target.find_bone("Head").unwrap();
        let head_angle = 2.0
            * clip.frames[1][head]
                .rotation
                .dot(Quat::IDENTITY)
                .abs()
                .clamp(0.0, 1.0)
                .acos();
        assert!((head_angle - 30.0f32.to_radians()).abs() < 1e-3);

        // Rokoko profile bone name classification check.
        assert_eq!(
            classify_bone_name("LeftUpperArm", MocapProfile::Rokoko),
            Some(CanonicalBone::LeftArm)
        );
        assert_eq!(
            classify_bone_name("RightLowerArm", MocapProfile::Rokoko),
            Some(CanonicalBone::RightForeArm)
        );
        assert_eq!(
            classify_bone_name("LeftThigh", MocapProfile::Rokoko),
            Some(CanonicalBone::LeftUpLeg)
        );
        assert_eq!(
            classify_bone_name("RightShin", MocapProfile::Rokoko),
            Some(CanonicalBone::RightLeg)
        );
    }

    #[test]
    fn limb_ik_solver_weight_zero_and_unreachable_target() {
        let skel = make_humanoid_skeleton(false, 1.0, false);
        let original = skel.rest_local.clone();
        let mut pose = original.clone();

        // Weight 0 leaves pose completely unchanged.
        let targets_zero = LimbIkTargets {
            left_foot: Some(FootIkTarget {
                world_position: Vec3::new(0.10, 0.30, 0.20),
                surface_normal: Vec3::Y,
                weight: 0.0,
                ankle_height: 0.08,
            }),
            right_foot: None,
            left_hand: Some(HandIkTarget {
                world_position: Vec3::new(2.0, 2.0, 2.0),
                pole_hint: -Vec3::Z,
                desired_rotation: None,
                weight: 0.0,
            }),
            right_hand: None,
        };
        let rep0 = LimbIkSolver::solve_pose(
            &skel,
            &mut pose,
            Mat4::IDENTITY,
            &targets_zero,
            &IkPostPassConfig::default(),
        );
        assert_eq!(pose, original);
        assert_eq!(rep0.pelvis_offset_y, 0.0);
        assert_eq!(rep0.left_foot_error, 0.0);
        assert_eq!(rep0.left_hand_error, 0.0);

        // Unreachable hand target preserves bone lengths and stays finite with positive error.
        let targets_far = LimbIkTargets {
            left_hand: Some(HandIkTarget {
                world_position: Vec3::new(5.0, 1.5, 0.0),
                pole_hint: -Vec3::Z,
                desired_rotation: None,
                weight: 1.0,
            }),
            ..LimbIkTargets::default()
        };
        let rep_far = LimbIkSolver::solve_pose(
            &skel,
            &mut pose,
            Mat4::IDENTITY,
            &targets_far,
            &IkPostPassConfig::default(),
        );
        assert!(rep_far.left_hand_error > 3.0 && rep_far.left_hand_error.is_finite());
        assert!(pose
            .iter()
            .all(|b| b.rotation.is_finite() && b.translation.is_finite()));
    }

    #[test]
    fn full_pipeline_model_bvh_layers_and_ik() {
        let model = Model::read(crate::person::glb()).unwrap();
        let desc = SkeletonDescriptor::from_model(&model);
        let bvh = BvhMotion::parse(SAMPLE_MIXAMO_BVH).unwrap();

        let clip = retarget_bvh(
            "PipelineWalk",
            &bvh,
            &desc,
            &RetargetConfig {
                profile: MocapProfile::Mixamo,
                normalize_hip_scale: true,
                extract_root_motion: true,
                lock_foot_contacts: false,
                ..RetargetConfig::default()
            },
        )
        .unwrap();
        assert!(clip.mapped_bones >= 14);

        let base = clip.sample(0.5 / clip.fps, true);
        let mut wave = desc.rest_local.clone();
        if let Some(arm) = desc.find_bone("RightArm") {
            wave[arm].rotation = Quat::from_rotation_z(1.0);
        }
        let layer = PoseLayer {
            name: "Salute".into(),
            pose: wave,
            mask: BoneMask::for_region(&desc, BoneRegion::RightArm),
            weight: 1.0,
            mode: LayerBlendMode::Override,
            reference_pose: None,
        };
        let mut blended = LayeredPoseMixer::evaluate(&base, &[layer]);

        let ik_report = LimbIkSolver::solve_pose(
            &desc,
            &mut blended,
            Mat4::IDENTITY,
            &LimbIkTargets {
                left_foot: Some(FootIkTarget {
                    world_position: Vec3::new(0.1, 0.05, 0.0),
                    surface_normal: Vec3::Y,
                    weight: 1.0,
                    ankle_height: 0.08,
                }),
                ..LimbIkTargets::default()
            },
            &IkPostPassConfig::default(),
        );
        assert!(ik_report.left_foot_error < 2e-3);
        assert!(blended.iter().all(|b| b.rotation.is_finite()));
    }

    #[test]
    fn config_types_serde_roundtrip() {
        let rc = RetargetConfig::default();
        let rc_json = serde_json::to_string(&rc).unwrap();
        assert_eq!(
            serde_json::from_str::<RetargetConfig>(&rc_json).unwrap(),
            rc
        );

        let ik = IkPostPassConfig::default();
        let ik_json = serde_json::to_string(&ik).unwrap();
        assert_eq!(
            serde_json::from_str::<IkPostPassConfig>(&ik_json).unwrap(),
            ik
        );

        let regions = [
            BoneRegion::FullBody,
            BoneRegion::LowerBody,
            BoneRegion::UpperBody,
            BoneRegion::SpineAndHead,
            BoneRegion::LeftArm,
            BoneRegion::RightArm,
            BoneRegion::BothArms,
            BoneRegion::Head,
            BoneRegion::Face,
        ];
        for r in regions {
            let s = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<BoneRegion>(&s).unwrap(), r);
        }

        let modes = [LayerBlendMode::Override, LayerBlendMode::Additive];
        for m in modes {
            let s = serde_json::to_string(&m).unwrap();
            assert_eq!(serde_json::from_str::<LayerBlendMode>(&s).unwrap(), m);
        }
    }
}
