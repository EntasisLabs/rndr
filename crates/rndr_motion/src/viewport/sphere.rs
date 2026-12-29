//! Reuse the vertex shader's existing procedural IDs. The seam has two
//! different UVs and the poles use the cell midpoint rather than a column.
//! Keep pole corners verbatim, even where their positions nearly coincide.

use rndr_render::wgpu::{self, util::DeviceExt};

// Matches AROUND, DOWN and corner() in viewport.wgsl.
const AROUND: u32 = 128;
const DOWN: u32 = 64;
const CORNERS: [(u32, u32); 6] = [(0, 1), (1, 1), (1, 0), (0, 1), (1, 0), (0, 0)];
pub(super) const COUNT: u32 = AROUND * DOWN * 6;
const _: () = assert!(COUNT <= u16::MAX as u32 + 1);

fn coordinates(i: u32) -> (u32, u32) {
    let cell = i / 6;
    let (x, y) = CORNERS[(i % 6) as usize];
    (cell % AROUND + x, cell / AROUND + y)
}

fn representative(i: u32) -> u16 {
    let (column, row) = coordinates(i);
    if row == 0 || row == DOWN {
        return i as u16;
    }
    // Corners 0 and 1 are the bottom left and right of the cell above.
    let cell = (row - 1) * AROUND + column.min(AROUND - 1);
    (cell * 6 + u32::from(column == AROUND)) as u16
}

pub(super) fn upload(device: &wgpu::Device) -> wgpu::Buffer {
    let data: Vec<_> = (0..COUNT)
        .flat_map(|i| representative(i).to_le_bytes())
        .collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("motion-sphere-indices"),
        contents: &data,
        usage: wgpu::BufferUsages::INDEX,
    })
}

#[test]
fn every_procedural_corner_keeps_its_position_and_uv() {
    let mut used = std::collections::BTreeSet::new();
    for i in 0..COUNT {
        let j = u32::from(representative(i));
        assert_eq!(coordinates(i), coordinates(j));
        if matches!(coordinates(i).1, 0 | DOWN) {
            assert_eq!(i, j);
        }
        used.insert(j);
    }
    assert_eq!(used.len(), (129 * 63) + (128 * 6));
}
