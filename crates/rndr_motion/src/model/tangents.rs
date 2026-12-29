//! Smooth MikkTSpace-style vertex tangent generation and glTF tangent loading.
//!
//! Tangents follow the glTF 2.0 convention: `xyz` is a unit-length tangent vector
//! orthogonal to the vertex normal, and `w` is `+1.0` or `-1.0` such that the
//! bitangent is reconstructed as `B = w * cross(N, T)`. That goes up in a picture, which is
//! where V gets smaller, as bumps have Y up.

use glam::{Vec3, Vec4};

use super::Vertex;

/// Minimum squared magnitude / determinant threshold below which a vector or
/// triangle UV Jacobian is treated as degenerate.
const EPSILON: f32 = 1e-12;

/// Populates [`Vertex::tangent`] from explicit glTF `TANGENT` attributes,
/// orthogonalizing and normalizing against each vertex's normal and clamping
/// handedness to `{-1.0, +1.0}`.
pub(crate) fn from_gltf(vertices: &mut [Vertex], tangents: impl Iterator<Item = [f32; 4]>) {
    let mut filled = 0;
    for (vertex, raw) in vertices.iter_mut().zip(tangents) {
        let n = vertex.normal.try_normalize().unwrap_or(Vec3::Y);
        let t = Vec3::new(raw[0], raw[1], raw[2]);
        let ortho = t - n * n.dot(t);
        let len_sq = ortho.length_squared();
        vertex.tangent = if len_sq > EPSILON && len_sq.is_finite() {
            let unit = ortho / len_sq.sqrt();
            let w = if raw[3] < 0.0 { -1.0 } else { 1.0 };
            unit.extend(w)
        } else {
            fallback(n)
        };
        filled += 1;
    }
    for vertex in &mut vertices[filled..] {
        vertex.tangent = fallback(vertex.normal);
    }
}

/// Computes smooth per-vertex tangents from triangle positions and UVs via
/// area-weighted derivative accumulation, Gram-Schmidt orthogonalization against
/// each vertex normal, and bitangent handedness determination.
///
/// Vertices whose incident triangles have degenerate or absent UVs receive a
/// clean, deterministic orthonormal fallback tangent.
pub(crate) fn compute(vertices: &mut [Vertex], indices: &[u32]) {
    let count = vertices.len();
    let mut tan_acc = vec![Vec3::ZERO; count];
    let mut bitan_acc = vec![Vec3::ZERO; count];

    for corners in indices.as_chunks::<3>().0 {
        let [i0, i1, i2] = corners.map(|i| i as usize);
        let [p0, p1, p2] = [i0, i1, i2].map(|i| vertices[i].at);
        let [uv0, uv1, uv2] = [i0, i1, i2].map(|i| vertices[i].uv);

        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let area = e1.cross(e2).length();
        if !area.is_finite() || area <= EPSILON {
            continue;
        }

        let duv1 = uv1 - uv0;
        let duv2 = uv2 - uv0;
        let det = duv1.x * duv2.y - duv1.y * duv2.x;
        if !det.is_finite() || det.abs() <= EPSILON {
            continue;
        }

        let inv_det = 1.0 / det;
        let t_tri = (e1 * duv2.y - e2 * duv1.y) * inv_det;
        let b_tri = (e2 * duv1.x - e1 * duv2.x) * inv_det;
        let (Some(t_dir), Some(b_dir)) = (t_tri.try_normalize(), b_tri.try_normalize()) else {
            continue;
        };

        let t_weighted = t_dir * area;
        let b_weighted = b_dir * area;
        for idx in [i0, i1, i2] {
            tan_acc[idx] += t_weighted;
            bitan_acc[idx] += b_weighted;
        }
    }

    for (i, vertex) in vertices.iter_mut().enumerate() {
        let n = vertex.normal.try_normalize().unwrap_or(Vec3::Y);
        let t_acc = tan_acc[i];
        let ortho = t_acc - n * n.dot(t_acc);
        let len_sq = ortho.length_squared();
        vertex.tangent = if len_sq > EPSILON && len_sq.is_finite() {
            let t = ortho / len_sq.sqrt();
            let w = if n.cross(t).dot(bitan_acc[i]) > 0.0 {
                -1.0
            } else {
                1.0
            };
            t.extend(w)
        } else {
            fallback(n)
        };
    }
}

/// Deterministic unit tangent orthogonal to `normal`, with `+1.0` handedness.
pub(crate) fn fallback(normal: Vec3) -> Vec4 {
    let n = normal.try_normalize().unwrap_or(Vec3::Y);
    let reference = if n.y.abs() < 0.999 { Vec3::Y } else { Vec3::X };
    reference.cross(n).normalize().extend(1.0)
}

#[cfg(test)]
mod tests {
    use glam::{Vec3, Vec4};
    use serde_json::json;

    use super::*;
    use crate::model::{Model, Vertex};
    use crate::person;

    fn assert_valid_tangent(normal: Vec3, tangent: Vec4) {
        assert!(tangent.is_finite(), "tangent is not finite: {tangent}");
        let n = normal.try_normalize().unwrap_or(Vec3::Y);
        let t = tangent.truncate();
        assert!(
            (t.length() - 1.0).abs() < 1e-4,
            "tangent not unit length: {tangent} (len={})",
            t.length()
        );
        assert!(
            t.dot(n).abs() < 1e-4,
            "tangent not orthogonal to normal: T={t}, N={n}, T·N={}",
            t.dot(n)
        );
        assert!(
            tangent.w == 1.0 || tangent.w == -1.0,
            "handedness must be ±1, got {}",
            tangent.w
        );
    }

    fn build_mesh_glb(
        positions: &[[f32; 3]],
        normals: Option<&[[f32; 3]]>,
        uvs: Option<&[[f32; 2]]>,
        tangents: Option<&[[f32; 4]]>,
        indices: Option<&[u32]>,
    ) -> Vec<u8> {
        let mut bin = Vec::new();
        let mut buffer_views = Vec::new();
        let mut accessors = Vec::new();

        let mut push_f32s = |slice: &[f32],
                             count: usize,
                             ty: &str,
                             min_max: Option<([f32; 3], [f32; 3])>|
         -> usize {
            let offset = bin.len();
            for f in slice {
                bin.extend_from_slice(&f.to_le_bytes());
            }
            let len = bin.len() - offset;
            let view = buffer_views.len();
            buffer_views.push(json!({ "buffer": 0, "byteOffset": offset, "byteLength": len }));
            let mut acc = json!({
                "bufferView": view,
                "componentType": 5126,
                "count": count,
                "type": ty
            });
            if let Some((min, max)) = min_max {
                acc["min"] = json!(min);
                acc["max"] = json!(max);
            }
            let idx = accessors.len();
            accessors.push(acc);
            idx
        };

        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut pos_flat = Vec::with_capacity(positions.len() * 3);
        for p in positions {
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
            pos_flat.extend_from_slice(p);
        }
        let pos_acc = push_f32s(&pos_flat, positions.len(), "VEC3", Some((min, max)));
        let mut attributes = json!({ "POSITION": pos_acc });

        if let Some(norms) = normals {
            let flat: Vec<f32> = norms.iter().flatten().copied().collect();
            let acc = push_f32s(&flat, norms.len(), "VEC3", None);
            attributes["NORMAL"] = json!(acc);
        }
        if let Some(uvs) = uvs {
            let flat: Vec<f32> = uvs.iter().flatten().copied().collect();
            let acc = push_f32s(&flat, uvs.len(), "VEC2", None);
            attributes["TEXCOORD_0"] = json!(acc);
        }
        if let Some(tans) = tangents {
            let flat: Vec<f32> = tans.iter().flatten().copied().collect();
            let acc = push_f32s(&flat, tans.len(), "VEC4", None);
            attributes["TANGENT"] = json!(acc);
        }

        let mut primitive = json!({ "attributes": attributes });
        if let Some(idxs) = indices {
            let offset = bin.len();
            for i in idxs {
                bin.extend_from_slice(&i.to_le_bytes());
            }
            let len = bin.len() - offset;
            let view = buffer_views.len();
            buffer_views.push(json!({ "buffer": 0, "byteOffset": offset, "byteLength": len }));
            let acc = accessors.len();
            accessors.push(json!({
                "bufferView": view,
                "componentType": 5125,
                "count": idxs.len(),
                "type": "SCALAR"
            }));
            primitive["indices"] = json!(acc);
        }

        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }

        let root = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [primitive] }],
            "accessors": accessors,
            "bufferViews": buffer_views,
            "buffers": [{ "byteLength": bin.len() }]
        });

        let mut json_bytes = root.to_string().into_bytes();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn explicit_gltf_tangents_are_read_and_normalized() {
        let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let normals = [[0.0, 0.0, 1.0]; 3];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        // Mix of right-handed, left-handed, and unnormalized explicit tangents.
        let tangents = [
            [0.0, 1.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, -1.0],
            [0.0, -3.0, 0.0, -1.0],
        ];
        let glb = build_mesh_glb(
            &positions,
            Some(&normals),
            Some(&uvs),
            Some(&tangents),
            None,
        );
        let model = Model::read(glb).unwrap();
        let verts = &model.pieces[0].vertices;

        for v in verts {
            assert_valid_tangent(v.normal, v.tangent);
        }
        assert!(verts[0]
            .tangent
            .abs_diff_eq(Vec4::new(0.0, 1.0, 0.0, 1.0), 1e-5));
        assert!(verts[1]
            .tangent
            .abs_diff_eq(Vec4::new(1.0, 0.0, 0.0, -1.0), 1e-5));
        assert!(verts[2]
            .tangent
            .abs_diff_eq(Vec4::new(0.0, -1.0, 0.0, -1.0), 1e-5));
    }

    #[test]
    fn computed_tangents_match_uv_axes_and_handedness() {
        // Quad on XY plane facing +Z: +U = +X, +V = +Y. Up in the picture is -V, so
        // T = +X, w = -1.0, B = -Y.
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let normals = [[0.0, 0.0, 1.0]; 4];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let indices = [0, 1, 2, 0, 2, 3];

        let glb = build_mesh_glb(&positions, Some(&normals), Some(&uvs), None, Some(&indices));
        let model = Model::read(glb).unwrap();
        for v in &model.pieces[0].vertices {
            assert_valid_tangent(v.normal, v.tangent);
            assert!(
                v.tangent.abs_diff_eq(Vec4::new(1.0, 0.0, 0.0, -1.0), 1e-5),
                "expected (+1, 0, 0, -1), got {}",
                v.tangent
            );
            let b = v.normal.cross(v.tangent.truncate()) * v.tangent.w;
            assert!(b.abs_diff_eq(Vec3::NEG_Y, 1e-5), "bitangent={b}");
        }

        // Mirrored UVs (flipped U): +U = -X, +V = +Y => T = -X, w = +1.0, B = -Y
        let mirrored_uvs = [[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
        let glb = build_mesh_glb(
            &positions,
            Some(&normals),
            Some(&mirrored_uvs),
            None,
            Some(&indices),
        );
        let model = Model::read(glb).unwrap();
        for v in &model.pieces[0].vertices {
            assert_valid_tangent(v.normal, v.tangent);
            assert!(
                v.tangent.abs_diff_eq(Vec4::new(-1.0, 0.0, 0.0, 1.0), 1e-5),
                "expected (-1, 0, 0, +1), got {}",
                v.tangent
            );
            let b = v.normal.cross(v.tangent.truncate()) * v.tangent.w;
            assert!(b.abs_diff_eq(Vec3::NEG_Y, 1e-5), "bitangent={b}");
        }
    }

    #[test]
    fn computed_tangents_smooth_and_orthogonalize_across_curved_surface() {
        // Two angled triangles sharing an edge with smooth vertex normals.
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.5],
            [0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [1.0, 1.0, 0.5],
        ];
        let uvs = [[0.0, 0.0], [0.5, 0.0], [0.0, 1.0], [1.0, 0.0], [0.5, 1.0]];
        let indices = [0, 1, 2, 1, 4, 2, 1, 3, 4];

        let glb = build_mesh_glb(&positions, None, Some(&uvs), None, Some(&indices));
        let model = Model::read(glb).unwrap();
        for v in &model.pieces[0].vertices {
            assert_valid_tangent(v.normal, v.tangent);
        }
    }

    #[test]
    fn degenerate_and_absent_uvs_produce_deterministic_orthonormal_fallback() {
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let normals = [
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.577_350_3, 0.577_350_3, 0.577_350_3],
        ];
        let indices = [0, 1, 2, 0, 2, 3];

        // Case 1: no TEXCOORD_0 at all
        let glb_no_uv = build_mesh_glb(&positions, Some(&normals), None, None, Some(&indices));
        let m1 = Model::read(glb_no_uv.clone()).unwrap();
        let m2 = Model::read(glb_no_uv).unwrap();
        for (v1, v2) in m1.pieces[0].vertices.iter().zip(&m2.pieces[0].vertices) {
            assert_valid_tangent(v1.normal, v1.tangent);
            assert_eq!(v1.tangent, v2.tangent, "fallback must be deterministic");
        }

        // Case 2: collapsed constant UVs (zero Jacobian determinant)
        let collapsed_uvs = [[0.5, 0.5]; 4];
        let glb_collapsed = build_mesh_glb(
            &positions,
            Some(&normals),
            Some(&collapsed_uvs),
            None,
            Some(&indices),
        );
        let model = Model::read(glb_collapsed).unwrap();
        for v in &model.pieces[0].vertices {
            assert_valid_tangent(v.normal, v.tangent);
        }
    }

    #[test]
    fn fallback_handles_degenerate_normals() {
        for normal in [
            Vec3::ZERO,
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::NAN,
        ] {
            let t = fallback(normal);
            assert_valid_tangent(normal, t);
        }
        // Verify from_gltf also recovers from degenerate tangent vectors.
        let mut verts = vec![Vertex {
            at: Vec3::ZERO,
            normal: Vec3::Y,
            tangent: Vec4::ZERO,
            uv: glam::Vec2::ZERO,
            uv1: glam::Vec2::ZERO,
            color: Vec4::ONE,
            binds: [0; 4],
            shares: Vec4::X,
        }];
        from_gltf(&mut verts, std::iter::once([0.0, 1.0, 0.0, -1.0]));
        assert_valid_tangent(verts[0].normal, verts[0].tangent);
    }

    #[test]
    fn person_glb_has_valid_tangents_on_all_vertices() {
        let model = Model::read(person::glb()).unwrap();
        let mut total = 0usize;
        for piece in &model.pieces {
            for v in &piece.vertices {
                assert_valid_tangent(v.normal, v.tangent);
                total += 1;
            }
        }
        assert!(total > 0);
    }
}
