//! Regression contracts from the creature/asset integration review.

use glam::Vec3;
use rndr_pipeline::{
    bake_high_to_low, embed_bake_detail_maps, BakeConfig, BakeTriMesh, HalfEdgeMesh, Modifier,
    ModifierStack, MultiresSculpt, MAX_SCULPT_VERTEX_BUDGET,
};

fn box_mesh() -> HalfEdgeMesh {
    HalfEdgeMesh::box_mesh(Vec3::splat(1.0))
}

#[test]
fn poly_subdivide_respects_the_vertex_budget() {
    let mut stack = ModifierStack::new(box_mesh());
    stack.push(Modifier::Subdivide { levels: 12 });
    let err = stack
        .evaluate()
        .expect_err("twelve Catmull-Clark levels must hit the vertex budget");
    assert!(
        err.contains("vertex budget"),
        "subdivision should report the memory guard, got {err}"
    );
}

#[test]
fn multires_add_subdivision_level_stops_at_the_vertex_budget() {
    let mesh = box_mesh();
    let positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
    let mut faces = Vec::new();
    for fi in 0..mesh.face_count() {
        let verts = mesh.face_vertices(rndr_pipeline::FaceId(fi as u32));
        for i in 1..verts.len() - 1 {
            faces.push([verts[0].0, verts[i].0, verts[i + 1].0]);
        }
    }
    let mut sculpt = MultiresSculpt::from_triangles(positions, faces);
    for _ in 0..16 {
        let last = sculpt.add_subdivision_level();
        let count = sculpt
            .level(last)
            .map(|level| level.positions.len())
            .unwrap_or(0);
        assert!(
            count <= MAX_SCULPT_VERTEX_BUDGET,
            "multires level {last} grew to {count} vertices"
        );
        if sculpt.next_subdivision_vertex_count() > MAX_SCULPT_VERTEX_BUDGET {
            let before = sculpt.max_level();
            let after = sculpt.add_subdivision_level();
            assert_eq!(before, after);
            break;
        }
    }
}

#[test]
fn embedded_displacement_uses_the_custom_range() {
    let high = BakeTriMesh {
        positions: vec![
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, 0.5),
            Vec3::new(-0.5, 0.0, 0.5),
        ],
        normals: vec![Vec3::Y; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        triangle_materials: vec![0, 0],
    };
    let mut low = high.clone();
    for p in &mut low.positions {
        p.y = 0.0;
    }
    let mut raised = high.clone();
    for p in &mut raised.positions {
        p.y = 0.04;
    }
    let maps = bake_high_to_low(
        &raised,
        &low,
        &BakeConfig {
            width: 16,
            height: 16,
            ao_samples: 2,
            thickness_samples: 1,
            dilation_px: 1,
            ..BakeConfig::default()
        },
    )
    .expect("tiny bake");
    let custom = 0.25;
    assert_ne!(
        maps.displacement_rgba8(custom),
        maps.displacement_rgba8(maps.max_abs_displacement()),
        "a custom displacement_range must change the encoded texels"
    );

    let glb = minimal_glb();
    let embedded = embed_bake_detail_maps(&glb, &maps, custom, 0.02).expect("embed detail maps");
    let json_len = u32::from_le_bytes(embedded[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&embedded[20..20 + json_len]).expect("glb json");
    assert!(
        json.contains("\"max_abs_meters\":0.25") || json.contains("\"max_abs_meters\": 0.25"),
        "embedded GLB must record the custom displacement range, got {json}"
    );
}

fn minimal_glb() -> Vec<u8> {
    let json = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":0}],"materials":[{"name":"slot"}]}"#;
    let json_pad = (4 - (json.len() % 4)) % 4;
    let json_len = json.len() + json_pad;
    let total = 12 + 8 + json_len;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_len as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json);
    out.extend(std::iter::repeat_n(b' ', json_pad));
    out
}
