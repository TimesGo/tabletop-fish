//! 把影子、鱼和水效画到一块画面上。

use wgpu::util::DeviceExt;

use super::SURFACE_FORMAT;
use super::fish::FishRenderer;
use crate::fish::{MAX_BUBBLES, MAX_RIPPLES};

/// 与 composite.wgsl 的 Place 一致。
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Place {
    pub view: [f32; 2],
    pub tile: [f32; 2],
    pub shadow_offset: [f32; 2],
    pub shadow_alpha: f32,
    pub size: f32,
    pub opacity: f32,
    pub food_radius: f32,
    pub food_xy: [f32; 2],
}

pub struct Compositor {
    place_layout: wgpu::BindGroupLayout,
    tile_layout: wgpu::BindGroupLayout,
    shadow: wgpu::RenderPipeline,
    fish: wgpu::RenderPipeline,
    bubble: wgpu::RenderPipeline,
    pellet: wgpu::RenderPipeline,
    ripple: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

/// 要画的内容。
pub struct Layers<'a> {
    /// None 表示鱼不在这块屏幕上。
    pub fish: Option<&'a FishRenderer>,
    /// 水里的零碎：气泡和涟漪。
    pub water: &'a Water,
    /// 靠边巡游时所有图层共用的垂直范围，底端不含在内。
    pub rows: Option<(u32, u32)>,
}

/// 换算到某个窗口之后的水效。
#[derive(Default)]
pub struct Water {
    /// 每个气泡为中心 xy、半径（像素）、不透明度。
    pub bubbles: Vec<[f32; 4]>,
    /// 每圈涟漪为中心 xy、半径（像素）、压扁程度，不透明度、进度、两个对齐用的 0。
    pub ripples: Vec<[f32; 8]>,
}

impl Water {
    /// 从上方看时水面在鱼之上，从侧面看时在鱼之后。
    fn over_fish(&self) -> bool {
        self.ripples.first().is_some_and(|r| r[3] > OVERHEAD)
    }
}

/// 涟漪压扁程度超过它就算从上方看。
pub const OVERHEAD: f32 = 0.7;

/// 每个窗口各自的缓冲。
pub struct Slot {
    place: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bubbles: wgpu::Buffer,
    ripples: wgpu::Buffer,
}

impl Compositor {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("composite.wgsl"));
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout = |label, types: &[wgpu::BindingType]| {
            let entries: Vec<_> = (0..)
                .zip(types)
                .map(|(binding, &ty)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: both,
                    ty,
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let place_layout = layout(
            "place",
            &[wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            }],
        );
        let tile_layout = layout(
            "tile",
            &[
                texture,
                texture,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ],
        );
        let pipeline_layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("composite"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let with_tile = pipeline_layout(&[Some(&place_layout), Some(&tile_layout)]);
        let without_tile = pipeline_layout(&[Some(&place_layout)]);
        let pipeline = |name: &str, layout, buffers: &[Option<wgpu::VertexBufferLayout>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(&format!("vs_{name}")),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(&format!("fs_{name}")),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SURFACE_FORMAT,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // 每个实例是一组或两组 vec4。
        let instances = |stride, attributes| wgpu::VertexBufferLayout {
            array_stride: stride,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes,
        };
        const ONE: &[wgpu::VertexAttribute] = &wgpu::vertex_attr_array![0 => Float32x4];
        const TWO: &[wgpu::VertexAttribute] =
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        Self {
            shadow: pipeline("shadow", &with_tile, &[]),
            fish: pipeline("fish", &with_tile, &[]),
            bubble: pipeline("bubble", &without_tile, &[Some(instances(16, ONE))]),
            pellet: pipeline("pellet", &without_tile, &[]),
            ripple: pipeline("ripple", &without_tile, &[Some(instances(32, TWO))]),
            sampler: linear_sampler(device),
            place_layout,
            tile_layout,
        }
    }

    pub fn slot(&self, device: &wgpu::Device) -> Slot {
        let buffer = |label, size: usize, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &vec![0; size],
                usage: usage | wgpu::BufferUsages::COPY_DST,
            })
        };
        let place = buffer("place", size_of::<Place>(), wgpu::BufferUsages::UNIFORM);
        Slot {
            bind: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("place"),
                layout: &self.place_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: place.as_entire_binding(),
                }],
            }),
            bubbles: buffer("bubbles", MAX_BUBBLES * 16, wgpu::BufferUsages::VERTEX),
            ripples: buffer("ripples", MAX_RIPPLES * 32, wgpu::BufferUsages::VERTEX),
            place,
        }
    }

    /// 清空画面后重画。
    pub fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        slot: &Slot,
        place: &Place,
        layers: Layers,
    ) {
        let mut enc = device.create_command_encoder(&Default::default());
        self.encode(device, queue, &mut enc, (view, slot), place, layers);
        queue.submit([enc.finish()]);
    }

    pub(super) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        (view, slot): (&wgpu::TextureView, &Slot),
        place: &Place,
        Layers { fish, water, rows }: Layers,
    ) {
        queue.write_buffer(&slot.place, 0, bytemuck::bytes_of(place));
        let bubbles = &water.bubbles[..water.bubbles.len().min(MAX_BUBBLES)];
        queue.write_buffer(&slot.bubbles, 0, bytemuck::cast_slice(bubbles));
        let ripples = &water.ripples[..water.ripples.len().min(MAX_RIPPLES)];
        if !ripples.is_empty() {
            queue.write_buffer(&slot.ripples, 0, bytemuck::cast_slice(ripples));
        }
        let tile = fish.map(|fish| {
            fish.composite_bind(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tile"),
                    layout: &self.tile_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(fish.tile_view()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(fish.shadow_view()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
        });

        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &slot.bind, &[]);
            let [w, h] = place.view.map(|v| v as u32);
            let (top, bottom) = rows.unwrap_or((0, h));
            let bottom = bottom.min(h);
            if top >= bottom {
                return;
            }
            if rows.is_some() {
                pass.set_scissor_rect(0, top, w, bottom - top);
            }
            let draw_ripples = |pass: &mut wgpu::RenderPass, over: bool| {
                if !ripples.is_empty() && water.over_fish() == over {
                    pass.set_pipeline(&self.ripple);
                    pass.set_vertex_buffer(0, slot.ripples.slice(..));
                    pass.draw(0..4, 0..ripples.len() as u32);
                }
            };
            draw_ripples(&mut pass, false);
            if let (Some(tile), Some(fish)) = (tile, fish) {
                pass.set_bind_group(1, tile, &[]);
                let [x, y] = place.tile;
                let shadow = fish.shadow_area(place.size);
                for (pipeline, rect, [dx, dy]) in [
                    (&self.shadow, shadow, place.shadow_offset),
                    (&self.fish, fish.ink, [0.0, 0.0]),
                ] {
                    let [l, t, r, b] = rect.0;
                    let area = super::PixelRect([x + dx + l, y + dy + t, x + dx + r, y + dy + b]);
                    if let Some(c) = area.clip(w, bottom)
                        && c.y + c.h > top
                    {
                        let y = c.y.max(top);
                        pass.set_scissor_rect(c.x, y, c.w, c.y + c.h - y);
                        pass.set_pipeline(pipeline);
                        pass.draw(0..4, 0..1);
                    }
                }
                // 前景水效可以游离到鱼图以外。
                pass.set_scissor_rect(0, top, w, bottom - top);
            }
            draw_ripples(&mut pass, true);
            if place.food_radius > 0.0 {
                pass.set_pipeline(&self.pellet);
                pass.draw(0..4, 0..1);
            }
            if !bubbles.is_empty() {
                pass.set_pipeline(&self.bubble);
                pass.set_vertex_buffer(0, slot.bubbles.slice(..));
                pass.draw(0..4, 0..bubbles.len() as u32);
            }
        }
    }
}

pub fn linear_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    /// 着色器写错时指出在第几行。
    #[test]
    fn shaders_compile() {
        for source in [include_str!("composite.wgsl"), include_str!("shadow.wgsl")] {
            if let Err(e) = wgpu::naga::front::wgsl::parse_str(source) {
                panic!("{}", e.emit_to_string(source));
            }
        }
    }
}
