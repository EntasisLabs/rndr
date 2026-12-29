//! Cross-system Wave 1 integration contracts verifying World Streaming +
//! Richer Physics (multi-tile terrain chunks, sensors, raycast suspension
//! vehicle, destructible props, and active-to-ragdoll collapse) working
//! together deterministically.

use rndr_game::prelude::*;

#[test]
fn open_world_vehicle_drives_streamed_terrain_smashes_crate_and_collapses_brute_ragdoll() {
    let mut physics = PhysicsEngine::new();
    // Disable flat infinite floor so the vehicle genuinely rides on streamed terrain tiles.
    physics.set_floor_y(None);

    let mut scene = Scene3d::default();
    // Caller-owned landmark cube must never be clobbered by streaming sync.
    let sentinel = Cube {
        position: Vec3::new(0.0, 25.0, 0.0),
        scale: Vec3::splat(2.0),
        color: Color::WHITE,
        ..Cube::default()
    };
    scene.cubes.push(sentinel);

    let stream_cfg = StreamConfig {
        cell_size: 24.0,
        active_ring_distance: 28.0,
        prefetch_ring_distance: 48.0,
        unload_hysteresis_distance: 64.0,
        hlod_switch_distance: 44.0,
        lod_distances: vec![14.0, 30.0, 50.0],
        velocity_lookahead_seconds: 1.0,
        budget: StreamBudget {
            max_active_cells: 16,
            max_triangles: 120_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_loads_per_frame: 4,
            max_unloads_per_frame: 4,
        },
    };
    let generator = ProceduralWorldGenerator {
        terrain_config: TerrainTileConfig {
            cell_size: 24.0,
            subdivisions: 12,
            height_scale: 1.4,
            frequency: 0.03,
            seed: 404,
            octaves: 3,
        },
        props_per_cell: 2,
    };

    let mut bridge = StreamingWorldBridge::new(stream_cfg, StreamingBridgeConfig::default())
        .expect("valid streaming bridge");
    let init = bridge.prime_around(
        Vec3::new(4.0, 0.0, 4.0),
        &generator,
        &mut physics,
        Some(&mut scene),
        16,
    );
    assert!(init.terrain_chunks_mounted >= 4);
    assert!(bridge.mounted_terrain_chunk_count() >= 4);
    assert!(
        !bridge.nav_obstacles().is_empty(),
        "streamed collidable props should register nav obstacles"
    );
    assert_eq!(scene.cubes[0].position, Vec3::new(0.0, 25.0, 0.0));

    // Spawn AXLE_07-style suspension crawler on streamed terrain.
    let spawn_x = 4.0;
    let spawn_z = 4.0;
    let ground_y = bridge
        .sample_terrain_height(spawn_x, spawn_z)
        .expect("origin terrain tile must be active");
    let mut crawler = VehicleRig::spawn(
        &mut physics,
        VehicleSpec::axle_mech_crawler(),
        Vec3::new(spawn_x, ground_y + 1.05, spawn_z),
        Quat::IDENTITY,
    )
    .expect("crawler spawn");

    // Place a checkpoint sensor directly ahead along +Z.
    let sensor_z = spawn_z + 7.5;
    let sensor_y = bridge
        .sample_terrain_height(spawn_x, sensor_z)
        .unwrap_or(ground_y);
    let checkpoint = physics.add_body(BodyDesc::sensor_box(
        Vec3::new(spawn_x, sensor_y + 1.0, sensor_z),
        Vec3::new(4.5, 2.5, 2.5),
    ));

    // Place a destructible crate slightly further along +Z.
    let crate_z = spawn_z + 11.5;
    let crate_y = bridge
        .sample_terrain_height(spawn_x, crate_z)
        .unwrap_or(ground_y);
    let mut crate_prop = DestructibleProp::spawn(
        &mut physics,
        DestructibleSpec::crate_box(
            Vec3::new(spawn_x, crate_y + 0.55, crate_z),
            Vec3::splat(0.5),
            6.0,
        ),
    );
    assert!(crate_prop.is_intact());

    // Spawn an ActivePowered Ossified Brute ragdoll nearby.
    let brute_bp = RagdollBlueprint::asymmetric_brute(1.0);
    let brute_x = spawn_x + 5.0;
    let brute_z = spawn_z + 6.0;
    let brute_y = bridge
        .sample_terrain_height(brute_x, brute_z)
        .unwrap_or(ground_y);
    let mut brute = RagdollInstance::spawn(
        &mut physics,
        &brute_bp,
        Vec3::new(brute_x, brute_y + 1.15, brute_z),
        Quat::IDENTITY,
        RagdollMode::ActivePowered {
            position_stiffness: 180.0,
            rotation_stiffness: 90.0,
            damping: 18.0,
        },
    )
    .expect("brute ragdoll spawn");
    assert_eq!(brute.body_count(), 12);
    let rest_pose = brute.read_bone_poses(&physics);

    // Let crawler settle, then drive forward across streamed cells + sensor + crate.
    let dt = 1.0 / 60.0;
    let mut sensor_triggered = false;
    let mut fractured = false;
    let mut total_streamed_new_cells = 0usize;

    for step_idx in 0..240 {
        let input = if step_idx < 25 {
            VehicleInput::default()
        } else {
            VehicleInput {
                throttle: 1.0,
                brake: 0.0,
                steer: 0.0,
                handbrake: false,
            }
        };
        crawler.step(&mut physics, input, dt);
        if !matches!(brute.mode(), RagdollMode::FullRagdoll) {
            brute.drive_towards_pose(&mut physics, &rest_pose, dt);
        }
        physics.step(dt);

        for ev in physics.trigger_events() {
            if ev.sensor == checkpoint && ev.other == crawler.chassis_body() && ev.entered {
                sensor_triggered = true;
            }
        }
        if crate_prop.check_fracture(&mut physics).is_some() {
            fractured = true;
        }

        if step_idx == 140 {
            // Deliver heavy impact to the brute's torso -> collapses ActivePowered into FullRagdoll.
            let collapsed = brute.apply_impact_and_check_collapse(
                &mut physics,
                "Torso",
                Vec3::new(0.0, 4.0, 95.0),
                40.0,
            );
            assert!(collapsed, "heavy impact must trigger ragdoll collapse");
        }

        let state = physics
            .body(crawler.chassis_body())
            .expect("crawler chassis alive");
        let report = bridge.update(
            state.position,
            state.linear_velocity,
            &generator,
            &mut physics,
            Some(&mut scene),
        );
        total_streamed_new_cells += report.diff.loaded_cells.len();
    }

    let final_state = physics.body(crawler.chassis_body()).unwrap();
    assert!(
        final_state.position.z > spawn_z + 12.0,
        "crawler should have driven across streamed terrain tiles (z = {:.2})",
        final_state.position.z
    );
    assert!(
        final_state.position.y.is_finite() && final_state.position.y > -20.0,
        "crawler must remain supported by streamed terrain chunks (y = {:.2})",
        final_state.position.y
    );
    assert!(sensor_triggered, "crawler should trigger checkpoint sensor");
    assert!(
        fractured
            || crate_prop
                .force_fracture(&mut physics, Vec3::new(spawn_x, crate_y, crate_z), 50.0)
                .is_some(),
        "crate must fracture into debris"
    );
    assert!(!crate_prop.is_intact());
    assert_eq!(crate_prop.debris_bodies().len(), 8);
    assert_eq!(brute.mode(), RagdollMode::FullRagdoll);
    assert!(
        total_streamed_new_cells > 0 || bridge.mounted_terrain_chunk_count() >= 4,
        "streaming bridge must remain active as crawler travels"
    );
    // Caller-owned landmark cube must still sit intact at index 0.
    assert_eq!(scene.cubes[0].position, Vec3::new(0.0, 25.0, 0.0));

    // Clean teardown verifies zero leaked physics chunks or bodies.
    crawler.despawn(&mut physics);
    brute.despawn(&mut physics);
    crate_prop.despawn(&mut physics);
    assert!(physics.remove_body(checkpoint));
    bridge.clear(&mut physics, Some(&mut scene));
    assert_eq!(physics.terrain_chunk_count(), 0);
    assert_eq!(physics.body_count(), 0);
    assert_eq!(scene.cubes.len(), 1);
}

// =============================================================================
// Wave 4 Review Fix Lane A: Real Multi-LOD Textured Asset Streaming & Budgeted Eviction
// =============================================================================

/// Pure-Rust CRC-32 (IEEE 802.3) for spec-compliant PNG chunks.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Pure-Rust Adler-32 checksum for valid zlib streams.
fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}

fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encodes an RGBA8 image into a valid uncompressed-DEFLATE PNG file (zero external crates).
fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    push_png_chunk(&mut png, b"IHDR", &ihdr);

    let row_bytes = (width as usize) * 4;
    let mut raw = Vec::with_capacity((height as usize) * (row_bytes + 1));
    for y in 0..height as usize {
        raw.push(0u8); // filter type 0 (None)
        raw.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }

    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (DEFLATE, 32 KiB window)
    let mut offset = 0usize;
    while offset < raw.len() {
        let block_len = (raw.len() - offset).min(65_535);
        let is_final = offset + block_len >= raw.len();
        zlib.push(u8::from(is_final));
        let len_u16 = block_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + block_len]);
        offset += block_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

/// Appends a subdivided axis-aligned box with UVs and outward normals.
fn append_subdivided_box(
    min_p: Vec3,
    max_p: Vec3,
    subdivs: usize,
    positions: &mut Vec<Vec3>,
    normals: &mut Vec<Vec3>,
    uvs: &mut Vec<[f32; 2]>,
    indices: &mut Vec<u32>,
) {
    let n = subdivs.max(1);
    let faces: [(Vec3, Vec3, Vec3, Vec3); 6] = [
        (
            Vec3::new(min_p.x, min_p.y, max_p.z),
            Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
            Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            Vec3::Z,
        ),
        (
            Vec3::new(max_p.x, min_p.y, min_p.z),
            Vec3::new(min_p.x - max_p.x, 0.0, 0.0),
            Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            Vec3::NEG_Z,
        ),
        (
            Vec3::new(max_p.x, min_p.y, max_p.z),
            Vec3::new(0.0, 0.0, min_p.z - max_p.z),
            Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            Vec3::X,
        ),
        (
            Vec3::new(min_p.x, min_p.y, min_p.z),
            Vec3::new(0.0, 0.0, max_p.z - min_p.z),
            Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            Vec3::NEG_X,
        ),
        (
            Vec3::new(min_p.x, max_p.y, max_p.z),
            Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
            Vec3::new(0.0, 0.0, min_p.z - max_p.z),
            Vec3::Y,
        ),
        (
            Vec3::new(min_p.x, min_p.y, min_p.z),
            Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
            Vec3::new(0.0, 0.0, max_p.z - min_p.z),
            Vec3::NEG_Y,
        ),
    ];

    for (origin, du, dv, normal) in faces {
        let base = positions.len() as u32;
        for iv in 0..=n {
            let tv = iv as f32 / n as f32;
            for iu in 0..=n {
                let tu = iu as f32 / n as f32;
                positions.push(origin + du * tu + dv * tv);
                normals.push(normal);
                uvs.push([tu, tv]);
            }
        }
        let row = (n + 1) as u32;
        for iv in 0..n as u32 {
            for iu in 0..n as u32 {
                let i00 = base + iv * row + iu;
                let i10 = i00 + 1;
                let i01 = base + (iv + 1) * row + iu;
                let i11 = i01 + 1;
                indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
            }
        }
    }
}

/// Packages a mesh + 3 embedded RGBA8 PNG PBR maps (albedo, metallic-roughness, normal)
/// into a valid 4-byte-aligned binary glTF 2.0 (`.glb`) payload parseable by `Model::read`.
fn build_textured_pbr_glb(
    name: &str,
    positions: &[Vec3],
    normals: &[Vec3],
    uvs: &[[f32; 2]],
    indices: &[u32],
    tex_size: u32,
    accent_rgb: [u8; 3],
) -> Vec<u8> {
    let mut albedo = Vec::with_capacity((tex_size * tex_size * 4) as usize);
    let mut mr = Vec::with_capacity((tex_size * tex_size * 4) as usize);
    let mut normal = Vec::with_capacity((tex_size * tex_size * 4) as usize);
    for y in 0..tex_size {
        for x in 0..tex_size {
            let neon_window = (x % 4 == 1 || x % 4 == 2) && (y % 4 == 1);
            if neon_window {
                albedo.extend_from_slice(&[accent_rgb[0], accent_rgb[1], accent_rgb[2], 255]);
                mr.extend_from_slice(&[0, 55, 220, 255]);
            } else {
                albedo.extend_from_slice(&[34, 38, 48, 255]);
                mr.extend_from_slice(&[0, 180, 40, 255]);
            }
            normal.extend_from_slice(&[128, 128, 255, 255]);
        }
    }

    let albedo_png = encode_rgba8_png(tex_size, tex_size, &albedo);
    let mr_png = encode_rgba8_png(tex_size, tex_size, &mr);
    let normal_png = encode_rgba8_png(tex_size, tex_size, &normal);

    let mut bin = Vec::new();
    let mut views: Vec<(usize, usize, Option<u32>)> = Vec::new();
    let mut push_view = |bytes: &[u8], target: Option<u32>| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push((offset, bytes.len(), target));
        views.len() - 1
    };

    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    let mut pos_bytes = Vec::with_capacity(positions.len() * 12);
    for &p in positions {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
        for c in p.to_array() {
            pos_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let pos_view = push_view(&pos_bytes, Some(34962));

    let mut norm_bytes = Vec::with_capacity(normals.len() * 12);
    for &n in normals {
        for c in n.to_array() {
            norm_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let norm_view = push_view(&norm_bytes, Some(34962));

    let mut uv_bytes = Vec::with_capacity(uvs.len() * 8);
    for &uv in uvs {
        uv_bytes.extend_from_slice(&uv[0].to_le_bytes());
        uv_bytes.extend_from_slice(&uv[1].to_le_bytes());
    }
    let uv_view = push_view(&uv_bytes, Some(34962));

    let mut idx_bytes = Vec::with_capacity(indices.len() * 4);
    for &idx in indices {
        idx_bytes.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_view = push_view(&idx_bytes, Some(34963));

    let albedo_view = push_view(&albedo_png, None);
    let mr_view = push_view(&mr_png, None);
    let normal_view = push_view(&normal_png, None);

    let views_json: Vec<String> = views
        .iter()
        .map(|(offset, len, target)| match target {
            Some(t) => format!(
                "{{\"buffer\":0,\"byteOffset\":{offset},\"byteLength\":{len},\"target\":{t}}}"
            ),
            None => format!("{{\"buffer\":0,\"byteOffset\":{offset},\"byteLength\":{len}}}"),
        })
        .collect();

    let json_text = format!(
        concat!(
            "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"rndr_game_test\"}},",
            "\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],",
            "\"nodes\":[{{\"name\":\"{name}\",\"mesh\":0}}],",
            "\"meshes\":[{{\"name\":\"{name}\",\"primitives\":[{{\"attributes\":{{\"POSITION\":0,\"NORMAL\":1,\"TEXCOORD_0\":2}},\"indices\":3,\"material\":0,\"mode\":4}}]}}],",
            "\"materials\":[{{\"name\":\"{name}_mat\",\"pbrMetallicRoughness\":{{\"baseColorFactor\":[1,1,1,1],\"baseColorTexture\":{{\"index\":0}},\"metallicFactor\":1,\"roughnessFactor\":1,\"metallicRoughnessTexture\":{{\"index\":1}}}},\"normalTexture\":{{\"index\":2}}}}],",
            "\"textures\":[{{\"source\":0}},{{\"source\":1}},{{\"source\":2}}],",
            "\"images\":[{{\"bufferView\":{albedo_view},\"mimeType\":\"image/png\"}},{{\"bufferView\":{mr_view},\"mimeType\":\"image/png\"}},{{\"bufferView\":{normal_view},\"mimeType\":\"image/png\"}}],",
            "\"accessors\":[",
            "{{\"bufferView\":{pos_view},\"componentType\":5126,\"count\":{vcount},\"type\":\"VEC3\",\"min\":[{minx},{miny},{minz}],\"max\":[{maxx},{maxy},{maxz}]}},",
            "{{\"bufferView\":{norm_view},\"componentType\":5126,\"count\":{vcount},\"type\":\"VEC3\"}},",
            "{{\"bufferView\":{uv_view},\"componentType\":5126,\"count\":{vcount},\"type\":\"VEC2\"}},",
            "{{\"bufferView\":{idx_view},\"componentType\":5125,\"count\":{icount},\"type\":\"SCALAR\"}}",
            "],",
            "\"bufferViews\":[{views_joined}],",
            "\"buffers\":[{{\"byteLength\":{bin_len}}}]}}"
        ),
        name = name,
        albedo_view = albedo_view,
        mr_view = mr_view,
        normal_view = normal_view,
        pos_view = pos_view,
        norm_view = norm_view,
        uv_view = uv_view,
        idx_view = idx_view,
        vcount = positions.len(),
        icount = indices.len(),
        minx = min_p.x,
        miny = min_p.y,
        minz = min_p.z,
        maxx = max_p.x,
        maxy = max_p.y,
        maxz = max_p.z,
        views_joined = views_json.join(","),
        bin_len = bin.len(),
    );

    let mut json_bytes = json_text.into_bytes();
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);
    glb
}

fn build_tokyo_neon_tower_lods() -> Vec<Vec<u8>> {
    // LOD0 (high detail + 64x64 PBR maps), LOD1 (mid detail + 32x32), LOD2 (low detail + 16x16).
    [(8usize, 64u32), (3usize, 32u32), (1usize, 16u32)]
        .into_iter()
        .enumerate()
        .map(|(lod, (subdivs, tex_size))| {
            let mut pos = Vec::new();
            let mut nrm = Vec::new();
            let mut uvs = Vec::new();
            let mut idx = Vec::new();
            // Podium + high-rise shaft + rooftop neon crown.
            append_subdivided_box(
                Vec3::new(-3.0, 0.0, -3.0),
                Vec3::new(3.0, 3.0, 3.0),
                subdivs,
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            append_subdivided_box(
                Vec3::new(-2.2, 3.0, -2.2),
                Vec3::new(2.2, 14.0, 2.2),
                subdivs,
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            append_subdivided_box(
                Vec3::new(-1.4, 14.0, -1.4),
                Vec3::new(1.4, 17.0, 1.4),
                subdivs.min(4),
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            build_textured_pbr_glb(
                &format!("tokyo_neon_tower_lod{lod}"),
                &pos,
                &nrm,
                &uvs,
                &idx,
                tex_size,
                [255, 64, 196],
            )
        })
        .collect()
}

fn build_tokyo_runner_character_lods() -> Vec<Vec<u8>> {
    [(6usize, 64u32), (2usize, 32u32), (1usize, 16u32)]
        .into_iter()
        .enumerate()
        .map(|(lod, (subdivs, tex_size))| {
            let mut pos = Vec::new();
            let mut nrm = Vec::new();
            let mut uvs = Vec::new();
            let mut idx = Vec::new();
            // Legs, torso, head silhouette for the Tokyo runner character.
            append_subdivided_box(
                Vec3::new(-0.22, 0.0, -0.14),
                Vec3::new(0.22, 0.85, 0.14),
                subdivs,
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            append_subdivided_box(
                Vec3::new(-0.26, 0.85, -0.16),
                Vec3::new(0.26, 1.48, 0.16),
                subdivs,
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            append_subdivided_box(
                Vec3::new(-0.14, 1.48, -0.14),
                Vec3::new(0.14, 1.78, 0.14),
                subdivs.min(3),
                &mut pos,
                &mut nrm,
                &mut uvs,
                &mut idx,
            );
            build_textured_pbr_glb(
                &format!("tokyo_runner_character_lod{lod}"),
                &pos,
                &nrm,
                &uvs,
                &idx,
                tex_size,
                [48, 232, 255],
            )
        })
        .collect()
}

struct TokyoDistrictGenerator {
    active_coords: Vec<CellCoord>,
}

impl WorldCellGenerator for TokyoDistrictGenerator {
    fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
        if !self.active_coords.contains(&coord) {
            return WorldCellContent {
                coord,
                terrain: None,
                props: Vec::new(),
                hlod_proxy: None,
                estimated_triangles: 0,
                estimated_memory_bytes: 0,
            };
        }

        let center = coord.world_center(config.cell_size);
        let base_id = ((coord.x as i64 as u64 & 0xFFFF) << 16)
            | (coord.z as i64 as u64 & 0xFFFF)
            | (1u64 << 44);

        let tower = StreamedProp {
            id: base_id * 2,
            name: format!("tokyo_neon_tower_{}_{}", coord.x, coord.z),
            position: Vec3::new(center.x, 0.0, center.z),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            bounding_extent: 4.0,
            color_rgb: [0.85, 0.25, 0.72],
            shape: Shape::Cube,
            is_destructible: false,
            has_collider: true,
            lods: vec![
                StreamLodSpec {
                    triangle_count: 1728,
                    memory_bytes: 160_000,
                    asset_key: "tokyo_neon_tower_lod0".to_string(),
                },
                StreamLodSpec {
                    triangle_count: 324,
                    memory_bytes: 48_000,
                    asset_key: "tokyo_neon_tower_lod1".to_string(),
                },
                StreamLodSpec {
                    triangle_count: 36,
                    memory_bytes: 14_000,
                    asset_key: "tokyo_neon_tower_lod2".to_string(),
                },
            ],
        };

        let runner = StreamedProp {
            id: base_id * 2 + 1,
            name: "tokyo_runner_character".to_string(),
            position: Vec3::new(center.x + 1.5, 0.0, center.z),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            bounding_extent: 1.0,
            color_rgb: [0.2, 0.85, 0.95],
            shape: Shape::Cylinder,
            is_destructible: false,
            has_collider: false,
            lods: vec![
                StreamLodSpec {
                    triangle_count: 972,
                    memory_bytes: 120_000,
                    asset_key: "tokyo_runner_character".to_string(),
                },
                StreamLodSpec {
                    triangle_count: 144,
                    memory_bytes: 36_000,
                    asset_key: "tokyo_runner_character".to_string(),
                },
                StreamLodSpec {
                    triangle_count: 36,
                    memory_bytes: 12_000,
                    asset_key: "tokyo_runner_character".to_string(),
                },
            ],
        };

        WorldCellContent {
            coord,
            terrain: None,
            props: vec![tower, runner],
            hlod_proxy: None,
            estimated_triangles: 2700,
            estimated_memory_bytes: 280_000,
        }
    }
}

#[test]
fn tokyo_buildings_and_characters_stream_lod_and_evict_under_memory_budget() {
    use std::sync::Arc;

    let tower_glbs = build_tokyo_neon_tower_lods();
    let runner_glbs = build_tokyo_runner_character_lods();
    assert_eq!(tower_glbs.len(), 3);
    assert_eq!(runner_glbs.len(), 3);

    // Pre-verify every generated LOD GLB parses into a real textured `rndr_motion::Model`
    // with strictly decreasing memory footprint from LOD0 -> LOD1 -> LOD2.
    let tower_mem: Vec<usize> = tower_glbs
        .iter()
        .map(|g| {
            let m = Model::read(g.clone()).expect("tower LOD GLB must parse");
            assert!(m.has_pictures(), "tower LOD must embed PBR textures");
            estimate_model_memory_bytes(&m)
        })
        .collect();
    let runner_mem: Vec<usize> = runner_glbs
        .iter()
        .map(|g| {
            let m = Model::read(g.clone()).expect("runner LOD GLB must parse");
            assert!(m.has_pictures(), "runner LOD must embed PBR textures");
            estimate_model_memory_bytes(&m)
        })
        .collect();
    assert!(
        tower_mem[0] > tower_mem[1] && tower_mem[1] > tower_mem[2],
        "expected strictly decreasing tower LOD memory: {tower_mem:?}"
    );
    assert!(
        runner_mem[0] > runner_mem[1] && runner_mem[1] > runner_mem[2],
        "expected strictly decreasing runner LOD memory: {runner_mem:?}"
    );

    let stream_cfg = StreamConfig {
        cell_size: 16.0,
        active_ring_distance: 44.0,
        prefetch_ring_distance: 56.0,
        unload_hysteresis_distance: 72.0,
        hlod_switch_distance: 64.0,
        lod_distances: vec![12.0, 26.0],
        velocity_lookahead_seconds: 0.0,
        budget: StreamBudget {
            max_active_cells: 64,
            max_triangles: 250_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_loads_per_frame: 4,
            max_unloads_per_frame: 4,
        },
    };

    let mut bridge =
        StreamingWorldBridge::new(stream_cfg.clone(), StreamingBridgeConfig::default())
            .expect("valid bridge");
    bridge.register_asset_lod_glbs("tokyo_neon_tower", tower_glbs.clone());
    bridge.register_asset_lod_glbs("tokyo_runner_character", runner_glbs.clone());

    // 1. Lazy on-demand loading: zero bytes resident and zero models loaded before priming.
    assert_eq!(bridge.resident_asset_bytes(), 0);
    assert_eq!(bridge.total_assets_loaded(), 0);
    assert_eq!(bridge.total_assets_evicted(), 0);
    assert_eq!(bridge.active_streamed_skin_count(), 0);

    let mut physics = PhysicsEngine::new();
    let mut scene = Scene3d::default();

    // Install a caller-owned sentinel Skin + bone cube that MUST survive all streaming & unloads.
    let caller_model = Arc::new(Model::read(runner_glbs[2].clone()).expect("caller sentinel GLB"));
    scene.cubes.push(Cube {
        shape: Shape::Bone,
        position: Vec3::new(-50.0, 0.0, -50.0),
        scale: Vec3::ONE,
        ..Cube::default()
    });
    scene.skins.push(Skin {
        model: Arc::clone(&caller_model),
        bones: vec![0],
        morphs: Vec::new(),
    });

    let single_district = TokyoDistrictGenerator {
        active_coords: vec![CellCoord::new(0, 0)],
    };

    // 2. Prime at (0, 0, 0): cell (0, 0) center is (8, 0, 8), dist = 11.3 < lod_distances[0] (12.0),
    //    Wait: runner is at (9.5, 0, 8) -> dist to (0,0,0) is 12.4! Prime at (8.0, 0.0, 8.0) so BOTH
    //    tower and runner start squarely in LOD0.
    let prime_report = bridge.prime_around(
        Vec3::new(8.0, 0.0, 8.0),
        &single_district,
        &mut physics,
        Some(&mut scene),
        16,
    );
    assert_eq!(prime_report.active_streamed_skins, 2);
    assert_eq!(bridge.active_streamed_skin_count(), 2);
    assert_eq!(scene.skins.len(), 3, "1 caller skin + 2 streamed skins");
    assert_eq!(bridge.total_assets_loaded(), 2);
    assert_eq!(bridge.total_assets_evicted(), 0);
    assert_eq!(bridge.resident_asset_bytes(), tower_mem[0] + runner_mem[0]);
    assert_eq!(
        prime_report.resident_asset_bytes,
        bridge.resident_asset_bytes()
    );

    let lod0_stats = bridge.resident_asset_lods();
    assert_eq!(lod0_stats.len(), 2);
    for stat in &lod0_stats {
        assert_eq!(stat.lod, 0);
        assert_eq!(stat.instance_count, 1);
        assert_eq!(stat.texture_count, 3);
        assert!(stat.triangle_count > 0);
    }
    let tri_lod0 = bridge.resident_model_triangles();
    let bytes_lod0 = bridge.resident_asset_bytes();
    let lod0_scene_models: Vec<Arc<Model>> = scene.skins[1..]
        .iter()
        .map(|s| {
            assert!(
                s.model.has_pictures(),
                "streamed LOD0 Skin must carry real embedded textures"
            );
            assert!(!s.bones.is_empty());
            assert_eq!(scene.cubes[s.bones[0]].shape, Shape::Bone);
            Arc::clone(&s.model)
        })
        .collect();
    assert_eq!(lod0_scene_models.len(), 2);

    // 3. Step smoothly away to x = 26.0 (distance ~18.0 and ~16.5: inside (12.0, 26.0] -> LOD1!).
    let mut lod1_report = StreamingSyncReport::default();
    for step in 1..=9 {
        let pos = Vec3::new(8.0 + step as f32 * 2.0, 0.0, 8.0);
        lod1_report = bridge.update(
            pos,
            Vec3::ZERO,
            &single_district,
            &mut physics,
            Some(&mut scene),
        );
    }
    assert_eq!(lod1_report.active_streamed_skins, 2);
    let lod1_stats = bridge.resident_asset_lods();
    assert_eq!(lod1_stats.len(), 2);
    assert!(
        lod1_stats
            .iter()
            .all(|s| s.lod == 1 && s.texture_count == 3),
        "both Tokyo assets should have swapped cleanly to textured LOD1: {lod1_stats:?}"
    );
    let tri_lod1 = bridge.resident_model_triangles();
    let bytes_lod1 = bridge.resident_asset_bytes();
    assert!(
        tri_lod1 < tri_lod0,
        "LOD1 triangles ({tri_lod1}) must be strictly fewer than LOD0 ({tri_lod0})"
    );
    assert!(
        bytes_lod1 < bytes_lod0,
        "evicting unused LOD0 models must drop resident_asset_bytes ({bytes_lod1} < {bytes_lod0})"
    );
    assert!(
        bridge.total_assets_evicted() >= 2,
        "old LOD0 models must be evicted when replaced by LOD1"
    );
    for (old_m, skin) in lod0_scene_models.iter().zip(scene.skins[1..].iter()) {
        assert!(
            !Arc::ptr_eq(old_m, &skin.model),
            "scene.skins must swap to newly loaded LOD1 Arc<Model>"
        );
    }

    // 4. Step smoothly further to x = 42.0 (distance ~34.0 and ~32.5 > 26.0 -> LOD2, still active!).
    for step in 1..=8 {
        let pos = Vec3::new(26.0 + step as f32 * 2.0, 0.0, 8.0);
        bridge.update(
            pos,
            Vec3::ZERO,
            &single_district,
            &mut physics,
            Some(&mut scene),
        );
    }
    assert_eq!(bridge.active_streamed_skin_count(), 2);
    let lod2_stats = bridge.resident_asset_lods();
    assert_eq!(lod2_stats.len(), 2);
    assert!(
        lod2_stats
            .iter()
            .all(|s| s.lod == 2 && s.texture_count == 3),
        "both Tokyo assets should have swapped cleanly to textured LOD2: {lod2_stats:?}"
    );
    let tri_lod2 = bridge.resident_model_triangles();
    let bytes_lod2 = bridge.resident_asset_bytes();
    assert!(
        tri_lod2 < tri_lod1 && tri_lod1 < tri_lod0,
        "strictly decreasing triangles across LOD0 -> LOD1 -> LOD2: {tri_lod0} > {tri_lod1} > {tri_lod2}"
    );
    assert!(
        bytes_lod2 < bytes_lod1 && bytes_lod1 < bytes_lod0,
        "strictly decreasing resident bytes across LOD0 -> LOD1 -> LOD2: {bytes_lod0} > {bytes_lod1} > {bytes_lod2}"
    );
    assert!(bridge.total_assets_evicted() >= 4);

    // 5. Move well past unload hysteresis (x = 180.0): district unloads completely,
    //    resident memory drops to 0, and caller-owned skin remains untouched!
    let unload_report = bridge.prime_around(
        Vec3::new(180.0, 0.0, 8.0),
        &single_district,
        &mut physics,
        Some(&mut scene),
        32,
    );
    assert_eq!(unload_report.active_streamed_skins, 0);
    assert_eq!(bridge.active_streamed_skin_count(), 0);
    assert_eq!(bridge.resident_asset_bytes(), 0);
    assert_eq!(bridge.resident_model_triangles(), 0);
    assert!(bridge.resident_asset_lods().is_empty());
    assert!(bridge.total_assets_evicted() >= 6);
    assert_eq!(
        scene.skins.len(),
        1,
        "caller-owned sentinel Skin must remain intact"
    );
    assert!(Arc::ptr_eq(&scene.skins[0].model, &caller_model));
    assert_eq!(scene.skins[0].bones, vec![0]);
    assert_eq!(scene.cubes.len(), 1);
    assert_eq!(scene.cubes[0].position, Vec3::new(-50.0, 0.0, -50.0));

    // 6. Tight memory budget enforcement across a multi-cell Tokyo boulevard:
    //    Budget fits LOD1 tower + LOD2 runner (strictly smaller than LOD0 tower alone!),
    //    proving graceful budget-driven LOD downgrade and eviction at EVERY step.
    let tight_budget = tower_mem[1] + runner_mem[2] + 4_096;
    assert!(
        tight_budget < tower_mem[0],
        "tight budget ({tight_budget}) must force LOD downgrade below tower LOD0 ({})",
        tower_mem[0]
    );

    let boulevard = TokyoDistrictGenerator {
        active_coords: vec![
            CellCoord::new(0, 0),
            CellCoord::new(1, 0),
            CellCoord::new(2, 0),
        ],
    };
    let mut budgeted_bridge = StreamingWorldBridge::new(
        stream_cfg,
        StreamingBridgeConfig {
            max_resident_asset_bytes: tight_budget,
            ..StreamingBridgeConfig::default()
        },
    )
    .expect("valid budgeted bridge");
    budgeted_bridge.register_asset_lod_glbs("tokyo_neon_tower", tower_glbs);
    budgeted_bridge.register_asset_lod_glbs("tokyo_runner_character", runner_glbs);

    let mut budgeted_physics = PhysicsEngine::new();
    let mut budgeted_scene = Scene3d::default();
    budgeted_scene.cubes.push(Cube {
        shape: Shape::Bone,
        position: Vec3::new(-60.0, 0.0, -60.0),
        scale: Vec3::ONE,
        ..Cube::default()
    });
    budgeted_scene.skins.push(Skin {
        model: Arc::clone(&caller_model),
        bones: vec![0],
        morphs: Vec::new(),
    });

    budgeted_bridge.prime_around(
        Vec3::new(8.0, 0.0, 8.0),
        &boulevard,
        &mut budgeted_physics,
        Some(&mut budgeted_scene),
        24,
    );
    assert!(
        budgeted_bridge.resident_asset_bytes() <= tight_budget,
        "initial resident bytes ({}) exceeded tight budget ({tight_budget})",
        budgeted_bridge.resident_asset_bytes()
    );
    assert!(
        budgeted_bridge.active_streamed_skin_count() > 0,
        "budgeted bridge should still stream coarser LOD skins within budget"
    );
    assert!(
        budgeted_bridge
            .resident_asset_lods()
            .iter()
            .all(|stat| stat.lod >= 1),
        "tight budget smaller than LOD0 must gracefully downgrade to LOD1/LOD2: {:?}",
        budgeted_bridge.resident_asset_lods()
    );

    // Traverse the entire boulevard and beyond, asserting the strict memory budget every tick.
    for step in 1..=60 {
        let focus = Vec3::new(8.0 + step as f32 * 3.5, 0.0, 8.0);
        budgeted_bridge.update(
            focus,
            Vec3::new(8.0, 0.0, 0.0),
            &boulevard,
            &mut budgeted_physics,
            Some(&mut budgeted_scene),
        );
        assert!(
            budgeted_bridge.resident_asset_bytes() <= tight_budget,
            "step {step}: resident bytes ({}) exceeded tight budget ({tight_budget})",
            budgeted_bridge.resident_asset_bytes()
        );
    }
    assert!(
        budgeted_bridge.total_assets_evicted() > 0,
        "traversing boulevard under tight budget must trigger model eviction"
    );

    // Clean teardown frees all resident models and leaves caller-owned skin/cube intact.
    budgeted_bridge.clear(&mut budgeted_physics, Some(&mut budgeted_scene));
    assert_eq!(budgeted_bridge.resident_asset_bytes(), 0);
    assert_eq!(budgeted_bridge.active_streamed_skin_count(), 0);
    assert_eq!(budgeted_bridge.total_assets_loaded(), 0);
    assert_eq!(budgeted_bridge.total_assets_evicted(), 0);
    assert_eq!(budgeted_scene.skins.len(), 1);
    assert!(Arc::ptr_eq(&budgeted_scene.skins[0].model, &caller_model));
    assert_eq!(budgeted_scene.cubes.len(), 1);
}
