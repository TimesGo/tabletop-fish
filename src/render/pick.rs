//! 只读鱼本身的透明度，不读桌面、阴影、食物或水花。与影子共用一次缩小采样。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::fish::{Placement, SHADOW};
use crate::fish::Variety;
use crate::textmap::Bounds;

const STRIDE: u32 = (SHADOW * 2).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);

pub(super) struct Picker {
    pub variety: Variety,
    buffer: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    pending: Option<u32>,
    center: (i32, i32),
    rows: Vec<Bounds>,
}

impl Picker {
    pub fn new(device: &wgpu::Device, variety: Variety) -> Self {
        Self {
            variety,
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fish silhouette"),
                size: u64::from(STRIDE * SHADOW),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            ready: Arc::default(),
            pending: None,
            center: (0, 0),
            rows: Vec::new(),
        }
    }

    pub fn copy(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        at: Placement,
    ) {
        if self.pending.is_some() && !self.ready.load(Ordering::Acquire) {
            let _ = device.poll(wgpu::PollType::Poll);
        }
        self.rows();
        // 读回异步完成。已有轮廓先跟着重心走，快速拖动时不等显卡。
        let half = at.size as i32 / 2;
        let center = (at.x + half, at.y + half);
        let (dx, dy) = (center.0 - self.center.0, center.1 - self.center.1);
        for [l, t, r, b] in &mut self.rows {
            *l += dx;
            *r += dx;
            *t += dy;
            *b += dy;
        }
        self.center = center;
        if self.pending.is_some() {
            return;
        }
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    bytes_per_row: Some(STRIDE),
                    ..Default::default()
                },
            },
            texture.size(),
        );
        self.pending = Some(at.size);
        let ready = self.ready.clone();
        enc.map_buffer_on_submit(&self.buffer, wgpu::MapMode::Read, .., move |_| {
            ready.store(true, Ordering::Release);
        });
    }

    pub fn rows(&mut self) -> &[Bounds] {
        if self.ready.swap(false, Ordering::Acquire)
            && let Some(size) = self.pending.take()
        {
            self.rows.clear();
            if let Ok(data) = self.buffer.get_mapped_range(..) {
                let half = size as i32 / 2;
                let origin = (self.center.0 - half, self.center.1 - half);
                spans(&data, origin, size, &mut self.rows);
                drop(data);
                self.buffer.unmap();
            }
        }
        &self.rows
    }
}

/// 每行只留下有鱼的连续区间，叉尾和弯身之间仍能点穿。
fn spans(pixels: &[u8], (x, y): (i32, i32), size: u32, out: &mut Vec<Bounds>) {
    let scale = |i: usize| ((i as u32 * size + SHADOW / 2) / SHADOW) as i32;
    for (j, line) in pixels.chunks(STRIDE as usize).enumerate() {
        let (t, b) = (y + scale(j), y + scale(j + 1));
        if t == b {
            continue;
        }
        let mut start = None;
        for i in 0..=SHADOW as usize {
            if i < SHADOW as usize && line[2 * i + 1] >= 48 {
                start.get_or_insert(i);
            } else if let Some(begin) = start.take() {
                let (l, r) = (x + scale(begin), x + scale(i));
                if l < r {
                    out.push([l, t, r, b]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_gaps_blur_and_padding_do_not_intercept_clicks() {
        let mut data = vec![0; STRIDE as usize * 2];
        // 红通道是模糊的影子，绿通道才是鱼。两条尾叶，中间空一格。
        data[..10].copy_from_slice(&[255, 0, 255, 255, 255, 160, 255, 0, 255, 100]);
        data[2 * SHADOW as usize..STRIDE as usize].fill(255);
        data[STRIDE as usize + 2 * SHADOW as usize - 1] = 255;
        let mut rows = vec![];
        spans(&data, (-700, 15), 2 * SHADOW, &mut rows);
        assert_eq!(
            rows,
            [
                [-698, 15, -694, 17],
                [-692, 15, -690, 17],
                [-382, 17, -380, 19]
            ]
        );
    }
}
