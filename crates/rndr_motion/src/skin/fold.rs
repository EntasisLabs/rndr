//! Lossless skin geometry. Keep the importer's vertex identity (including seams
//! and morph targets), and only expand corners when that is actually cheaper
//! or the shader needs their ordinal for wireframe barycentrics.

use super::{buffer, Piece, SkinView, VERTEX_BYTES};
use crate::rndr_fold::{Views, Visibility};
use glam::{Mat4, Vec3, Vec4};
use rndr_render::{wgpu, EffectContext};
use wgpu::IndexFormat;

pub(super) struct Geometry {
    vertices: wgpu::Buffer,
    indices: Option<(wgpu::Buffer, IndexFormat)>,
    count: u32,
    blocks: Vec<(Vec3, Vec3)>,
    // Rest pose for morphable pieces, in exactly the same order as the GPU.
    plain: Vec<u8>,
}

fn layout(vertices: usize, corners: usize, wireframe: bool) -> Option<IndexFormat> {
    if wireframe || vertices >= corners {
        return None;
    }
    let (format, width) = if vertices <= usize::from(u16::MAX) + 1 {
        (IndexFormat::Uint16, 2)
    } else {
        (IndexFormat::Uint32, 4)
    };
    let cost = (corners * width).next_multiple_of(4);
    (cost < (corners - vertices) * VERTEX_BYTES).then_some(format)
}

fn index_bytes(indices: &[u32], format: IndexFormat) -> Vec<u8> {
    match format {
        IndexFormat::Uint16 => {
            let mut bytes: Vec<_> = indices
                .iter()
                .flat_map(|&i| (i as u16).to_le_bytes())
                .collect();
            // Queue writes need whole words. Padding isn't part of the draw count.
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            bytes
        }
        IndexFormat::Uint32 => indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
    }
}

fn order(piece: &Piece, indexed: bool) -> impl ExactSizeIterator<Item = usize> + '_ {
    let len = if indexed {
        piece.vertices.len()
    } else {
        piece.indices.len()
    };
    (0..len).map(move |i| {
        if indexed {
            i
        } else {
            piece.indices[i] as usize
        }
    })
}

fn pack(piece: &Piece, indexed: bool) -> Vec<u8> {
    let ids = order(piece, indexed);
    let mut vertices = Vec::with_capacity(ids.len() * VERTEX_BYTES);
    for i in ids {
        let v = &piece.vertices[i];
        let before =
            v.at.to_array()
                .into_iter()
                .chain(v.normal.to_array())
                .chain(v.uv.to_array())
                .chain(v.color.to_array());
        vertices.extend(before.flat_map(f32::to_le_bytes));
        vertices.extend(v.binds.into_iter().flat_map(u16::to_le_bytes));
        vertices.extend(v.shares.to_array().into_iter().flat_map(f32::to_le_bytes));
        vertices.extend(v.tangent.to_array().into_iter().flat_map(f32::to_le_bytes));
        vertices.extend(v.uv1.to_array().into_iter().flat_map(f32::to_le_bytes));
    }
    vertices
}

fn deform(piece: &Piece, indexed: bool, vertices: &mut [u8], shaped: &[[Vec3; 2]]) {
    let all = vertices.as_chunks_mut::<VERTEX_BYTES>().0;
    for (vertex, idx) in all.iter_mut().zip(order(piece, indexed)) {
        let numbers = shaped[idx].iter().flat_map(|v| v.to_array());
        for (into, number) in vertex.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
            *into = number.to_le_bytes();
        }
    }
}

impl Geometry {
    pub(super) fn upload(cx: &EffectContext<'_>, piece: &Piece, wireframe: bool) -> Self {
        let format = layout(piece.vertices.len(), piece.indices.len(), wireframe);
        let vertices = pack(piece, format.is_some());
        let indices = format.map(|format| {
            let data = index_bytes(&piece.indices, format);
            (
                buffer(cx, "motion-skin-indices", &data, wgpu::BufferUsages::INDEX),
                format,
            )
        });
        Self {
            vertices: buffer(cx, "motion-skin", &vertices, wgpu::BufferUsages::VERTEX),
            indices,
            count: piece.indices.len() as u32,
            blocks: blocks(piece),
            plain: if piece.morphs.is_empty() {
                Vec::new()
            } else {
                vertices
            },
        }
    }

    pub(super) fn shaped(
        &self,
        cx: &EffectContext<'_>,
        piece: &Piece,
        weights: &[f32],
    ) -> Option<wgpu::Buffer> {
        let shaped = piece.shaped(weights)?;
        let mut vertices = self.plain.clone();
        deform(piece, self.indices.is_some(), &mut vertices, &shaped);
        Some(buffer(
            cx,
            "motion-face",
            &vertices,
            wgpu::BufferUsages::VERTEX,
        ))
    }

    pub(super) fn schedule(&self, pose: &[Mat4], views: &Views, work: &mut Work) {
        work.0.clear();
        if self.blocks.is_empty() || pose.is_empty() || !pose[0].is_finite() {
            return;
        }
        work.0.extend(
            self.blocks
                .iter()
                .map(|&(lo, hi)| views.block(pose[0], lo, hi)),
        );
    }

    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        shaped: Option<&wgpu::Buffer>,
        work: &Work,
        view: SkinView,
    ) {
        let mut bound = false;
        work.each(self.count, view, |range| {
            if !bound {
                pass.set_vertex_buffer(0, shaped.unwrap_or(&self.vertices).slice(..));
                if let Some((indices, format)) = &self.indices {
                    pass.set_index_buffer(indices.slice(..), *format);
                }
                bound = true;
            }
            if self.indices.is_some() {
                pass.draw_indexed(range, 0, 0..1);
            } else {
                pass.draw(range, 0..1);
            }
        });
    }

    pub(super) fn gpu_bytes(&self) -> usize {
        self.vertices.size() as usize
            + self
                .indices
                .as_ref()
                .map_or(0, |(indices, _)| indices.size() as usize)
    }

    pub(super) fn triangle_count(&self) -> usize {
        (self.count as usize) / 3
    }
}

// Contiguous triangle ranges preserve primitive order, even for blending,
// and absolute vertex indices preserve wireframe barycentrics.
const BLOCK: usize = 512 * 3;
fn blocks(piece: &Piece) -> Vec<(Vec3, Vec3)> {
    if !piece.morphs.is_empty()
        || piece.indices.len() < 192
        || !piece
            .vertices
            .iter()
            .all(|v| v.binds[0] == 0 && v.shares == Vec4::X && v.at.is_finite())
    {
        return Vec::new();
    }
    piece
        .indices
        .chunks(BLOCK)
        .map(|ids| {
            let mut low = Vec3::splat(f32::INFINITY);
            let mut high = Vec3::splat(f32::NEG_INFINITY);
            for &i in ids {
                let p = piece.vertices[i as usize].at;
                low = low.min(p);
                high = high.max(p);
            }
            (low, high)
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Work(Vec<Visibility>);

impl Work {
    fn each(&self, count: u32, view: SkinView, mut emit: impl FnMut(std::ops::Range<u32>)) {
        if self.0.is_empty() {
            emit(0..count);
            return;
        }
        let visible = match view {
            SkinView::Lamp => {
                emit(0..count);
                return;
            }
            SkinView::Camera => None,
            SkinView::Cascade(layer) => Some(layer),
        };
        let mut start = None;
        for (i, mask) in self.0.iter().enumerate() {
            let offset = (i * BLOCK) as u32;
            if visible.map_or(mask.camera, |layer| mask.casts(layer)) {
                start.get_or_insert(offset);
            } else if let Some(first) = start.take() {
                emit(first..offset);
            }
        }
        if let Some(first) = start {
            emit(first..count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{person, Model};

    #[test]
    fn ranges_preserve_gaps_order_and_the_last_partial_block() {
        let views = Views::new(Mat4::IDENTITY, None);
        let block = |x| views.block(Mat4::from_translation(Vec3::X * x), Vec3::ZERO, Vec3::ONE);
        let work = Work(vec![block(0.), block(0.), block(5.), block(0.)]);
        let size = BLOCK as u32;
        let mut got = Vec::new();
        work.each(3 * size + 3, SkinView::Camera, |r| got.push(r));
        assert_eq!(got, [0..2 * size, 3 * size..3 * size + 3]);
        work.each(3 * size + 3, SkinView::Cascade(0), |_| {
            panic!("no active shadows")
        });
        let mut plain = Vec::new();
        work.each(3 * size + 3, SkinView::Lamp, |r| plain.push(r));
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0], 0..3 * size + 3);
        plain.clear();
        Work::default().each(33, SkinView::Camera, |r| plain.push(r));
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0], 0..33);
    }

    #[test]
    fn choose_by_total_bytes_and_preserve_corner_numbers_for_wireframe() {
        assert_eq!(layout(65536, 90000, false), Some(IndexFormat::Uint16));
        assert_eq!(layout(65537, 90000, false), Some(IndexFormat::Uint32));
        assert_eq!(layout(4, 6, true), None);
        assert_eq!(layout(50, 51, false), None);
        assert_eq!(layout(300, 3, false), None);
        assert_eq!(
            index_bytes(&[0, 65535, 1], IndexFormat::Uint16),
            [0, 0, 255, 255, 1, 0, 0, 0]
        );
        assert_eq!(index_bytes(&[65536], IndexFormat::Uint32), [0, 0, 1, 0]);
    }

    #[test]
    fn every_corner_matches_in_rest_and_morphed_poses() {
        let model = Model::read(person::face::glb()).unwrap();
        let (mut old, mut new, mut morph_old, mut morph_new) = (0, 0, 0, 0);
        for piece in &model.pieces {
            let format = layout(piece.vertices.len(), piece.indices.len(), false).unwrap();
            let mut expanded = pack(piece, false);
            let mut folded = pack(piece, true);
            assert_eq!(expanded.len(), piece.indices.len() * VERTEX_BYTES);
            assert_eq!(folded.len(), piece.vertices.len() * VERTEX_BYTES);
            old += expanded.len();
            new += folded.len() + index_bytes(&piece.indices, format).len();
            for weights in [[0.; 3], [0.75, 0.25, 0.5]] {
                if let Some(shaped) = piece.shaped(&weights) {
                    deform(piece, false, &mut expanded, &shaped);
                    deform(piece, true, &mut folded, &shaped);
                    morph_old += expanded.len();
                    morph_new += folded.len();
                }
                let unique = folded.as_chunks::<VERTEX_BYTES>().0;
                for (i, corner) in expanded.as_chunks::<VERTEX_BYTES>().0.iter().enumerate() {
                    assert_eq!(*corner, unique[piece.indices[i] as usize]);
                }
            }
        }
        println!("skin bytes {old} -> {new}, active morph upload {morph_old} -> {morph_new}");
        assert!(new < old && morph_new < morph_old);
    }
}
