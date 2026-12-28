//! 把鱼画到一张离屏小图上。小图与屏幕像素一一对应，贴到窗口时不再缩放。

use std::sync::{Arc, OnceLock};

use glam::{Mat3, Mat3A, Mat4, Vec2, Vec3, Vec4, vec3};
use wgpu::util::DeviceExt;

use super::PixelRect;
use super::composite::linear_sampler;
use super::pick::Picker;
use crate::fish::mesh::{Mesh, Vertex};
use crate::fish::{Form, Pose, SPINE_LENGTH, SPINE_POINTS, TILT, Variety, spine};

pub const TILE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
/// 足够容纳 300% 缩放下最大的鱼。
const MAX_TILE: u32 = 4096;
// 默认体长在 100% 缩放下的常用画布。再大的主图不留给缩略图。
const SMALL_TILE: u32 = 320;
const COUNT: usize = Variety::ALL.len();
const CAMERA: f32 = Pose::CAMERA;
/// 视角改变时灯光跟着转多少，1 为完全跟随。
const LIGHT_FOLLOWS: f32 = 0.75;
/// 影子图边长，与 shadow.wgsl 的 STEP 对应。影子本来就模糊，不需要高分辨率。
pub(super) const SHADOW: u32 = 160;
const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// 小图在鱼身取样之外多留的边（体长），容得下鳍的摆动和划水：
/// 平常的量，大姿态时再加一份，鳍越软加得越多。
const MARGIN: (f32, f32, f32) = (0.08, 0.06, 0.13);
/// 部位编号，与 mesh.rs 一致。
const DORSAL_PART: f32 = 3.0;
const TAIL_PART: f32 = 4.0;
const PECTORAL_PART: f32 = 5.0;
const PELVIC_PART: f32 = 6.0;
const ANAL_PART: f32 = 7.0;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Scene {
    view_proj: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    eye: [f32; 4],
    params: [f32; 4],
    pivot: [f32; 4],
    view: [f32; 4],
    head: [f32; 4],
    form: [f32; 4],
    swim: [f32; 4],
    act: [f32; 4],
    spine: [[f32; 4]; SPINE_POINTS],
    turns: [[f32; 4]; SPINE_POINTS],
}

/// 小图在虚拟桌面上的位置（物理像素，左上角）和边长。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub size: u32,
}

struct Tile {
    /// 纹理边长。每帧只用左上角 `Placement::size` 大小的一块。
    size: u32,
    borrowed_small: bool,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    // 绑定随画布更换，旧画布和旧绑定一起释放。
    resolve: OnceLock<wgpu::BindGroup>,
    blur: [OnceLock<wgpu::BindGroup>; 2],
    composite: OnceLock<wgpu::BindGroup>,
}

pub struct FishRenderer {
    opaque: wgpu::RenderPipeline,
    fins: wgpu::RenderPipeline,
    scene: wgpu::Buffer,
    /// 两条管线的自动布局互不通用，各需要一个绑定组。
    binds: [OnceLock<[wgpu::BindGroup; 2]>; COUNT],
    materials: Materials,
    bodies: Arc<[Body; COUNT]>,
    tile: Option<Tile>,
    filters: Filters,
    picker: Option<Picker>,
    /// 小图内可能有鱼的区域（物理像素），供阴影和窗口合成裁剪。
    pub(super) ink: PixelRect,
}

/// 每台设备只上传一次。切换体形和打开设置时都不再建网格。
struct Body {
    form: Form,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// 此前的索引是不透明部分。
    split: u32,
    count: u32,
}

impl Body {
    fn new(device: &wgpu::Device, shape: Variety) -> Self {
        let mesh = Mesh::new(shape);
        OUTLINES[shape as usize].get_or_init(|| sample_outline(&mesh.vertices));
        let buffer = |label, contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        Self {
            form: shape.form(),
            vertices: buffer(
                "vertices",
                bytemuck::cast_slice(&mesh.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                "indices",
                bytemuck::cast_slice(&mesh.indices),
                wgpu::BufferUsages::INDEX,
            ),
            split: mesh.opaque,
            count: mesh.indices.len() as u32,
        }
    }
}

struct Filters {
    resolve: Option<wgpu::RenderPipeline>,
    blur: [wgpu::RenderPipeline; 2],
    /// 中间结果和最终结果。
    views: [wgpu::TextureView; 2],
    used: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

impl FishRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        // 软件渲染时尽早发起每份网格的复制，与下一份建模和管线准备重叠。
        // 否则复制会集中在首帧提交，开场游动中途会停顿。
        let software = device.adapter_info().device_type == wgpu::DeviceType::Cpu;
        let upload = software.then(|| device.queue());
        let bodies = Arc::new(Variety::ALL.map(|(shape, ..)| {
            let body = Body::new(device, shape);
            if let Some(queue) = &upload {
                queue.submit([]);
            }
            body
        }));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fish"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("fish.wgsl"), include_str!("species.wgsl")).into(),
            ),
        });
        let opaque = pipeline(device, &module, true);
        let fins = pipeline(device, &module, false);
        let scene = scene_buffer(device);
        let materials = Materials::new(device);
        Self {
            binds: [const { OnceLock::new() }; COUNT],
            materials,
            bodies,
            tile: Some(Tile::new(device, 256, None, software)),
            filters: Filters::new(device, software),
            picker: None,
            ink: PixelRect([0.0; 4]),
            opaque,
            fins,
            scene,
        }
    }

    /// 同时画另一条鱼。共享着色器和只读网格，姿态和画布各自独立。
    pub fn another(&self, device: &wgpu::Device, (w, h): (u32, u32)) -> Self {
        self.with_tile_limit(device, w.max(h))
    }

    /// 缩略图在主图合成后绘制，可以复用它的小型多重采样和深度附件。
    pub(super) fn for_thumbnails(&self, device: &wgpu::Device) -> Self {
        self.with_tile_limit(device, SMALL_TILE)
    }

    fn with_tile_limit(&self, device: &wgpu::Device, limit: u32) -> Self {
        let scene = scene_buffer(device);
        let shared = self.tile.as_ref().filter(|t| t.size <= limit);
        Self {
            binds: [const { OnceLock::new() }; COUNT],
            materials: self.materials.clone(),
            bodies: self.bodies.clone(),
            tile: Some(Tile::new(device, 256, shared, self.software())),
            filters: self.filters.another(device),
            picker: None,
            ink: PixelRect([0.0; 4]),
            opaque: self.opaque.clone(),
            fins: self.fins.clone(),
            scene,
        }
    }

    pub(super) fn software(&self) -> bool {
        self.filters.resolve.is_some()
    }

    pub(super) fn pick(&mut self, device: &wgpu::Device, variety: Option<Variety>) {
        if self.picker.as_ref().map(|p| p.variety) != variety {
            self.picker = variety.map(|v| Picker::new(device, v));
        }
    }

    pub(super) fn hit_rows(&mut self) -> &[crate::textmap::Bounds] {
        self.picker.as_mut().map_or(&[], Picker::rows)
    }

    /// 要让整条鱼（而不是重心）居中在 (cx, cy)，应当把它放在哪里。
    pub fn centered(pose: &Pose, (cx, cy, length): (f64, f64, f64)) -> (f64, f64, f64) {
        let (right, down) = middle(pose, &pose.variety.form());
        (cx - right * length, cy - down * length, length)
    }

    /// 小图边长是几个体长。平常就是体形的值，摆出大姿态时平滑地放大，免得裁边。
    fn framing(pose: &Pose) -> (f64, Vec2, Vec2) {
        // 俯仰和侧滚时给小图多留些边，不能让这部分余量带着预览镜头变焦。
        let tilt = (pose.pitch.abs() * 2.0).max(pose.roll.abs() * 3.0);
        let (low, high) = projected_bounds(pose, tilt);
        let need = 2.0 * low.abs().max(high.abs()).max_element();
        let extent = pose.variety.form().extent.max(need as f64);
        (extent, low, high)
    }

    pub(super) fn shadow_area(&self, size: f32) -> PixelRect {
        // 模糊半径 8 个影子像素，两端再留出线性过滤和取整的余量。
        let pad = 10.0 * size / SHADOW as f32;
        let [l, t, r, b] = self.ink.0;
        PixelRect([l - pad, t - pad, r + pad, b + pad])
    }

    /// 画一帧。(cx, cy) 是鱼在虚拟桌面上的位置，length 是一个体长的像素数。
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pose: &Pose,
        at: (f64, f64, f64),
    ) -> Placement {
        let mut enc = device.create_command_encoder(&Default::default());
        let tile = self.encode(device, queue, &mut enc, pose, at);
        queue.submit([enc.finish()]);
        tile
    }

    pub(super) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        pose: &Pose,
        (cx, cy, length): (f64, f64, f64),
    ) -> Placement {
        let index = pose.variety as usize;
        let body = &self.bodies[index];
        let binds = self.binds[index].get_or_init(|| {
            let map = self.materials.get(device, pose.variety);
            [&self.opaque, &self.fins].map(|p| self.materials.bind(device, p, &self.scene, map))
        });
        let form = &body.form;
        let (extent, low, high) = Self::framing(pose);
        let size = ((length * extent).ceil() as u32).clamp(64, MAX_TILE);
        // 轮廓没有模拟着色器里尾鳍的飘动和胸鳍划水，按鳍的柔软度和划水幅度留边。
        let pad = 2.0 + 0.08 * (1.0 + form.soft.max(pose.row[1])) * length as f32;
        let low = low * length as f32 + (size as f32 * 0.5 - pad);
        let high = high * length as f32 + (size as f32 * 0.5 + pad);
        self.ink = PixelRect([low.x, low.y, high.x, high.y]);
        // 纹理只在不够大或过分大（例如换到低缩放屏幕）时重建，鱼远近移动时重复使用。
        let fit = Tile::capacity(size);
        let capacity = self.tile().size;
        // 为省一档边长而放弃借用，反而要为小图另分配整套附件。
        let shrink = fit < capacity && size * 5 < capacity * 2 && !self.tile().borrowed_small;
        if size > capacity || shrink {
            // 先交还旧图和绑定，让分配器有机会复用。预览仍持有的附件不受影响。
            self.tile = None;
            self.tile = Some(Tile::new(device, fit, None, self.software()));
        }
        let tile = self.tile();

        let model = turned(pose);
        let offset = model.transform_vector3(Vec3::X) * form.middle;
        let (right, down) = middle(pose, form);
        let (cx, cy) = (cx + right * length, cy + down * length);
        let (sin, cos) = form.camera(pose.tilt).sin_cos();
        let model = Mat4::from_translation(offset) * model;

        // 小图对齐到整像素，剩下的零头并入投影，这样既清晰又能平滑移动。
        let half = size as f64 / 2.0;
        let (x, y) = ((cx - half).round(), (cy - half).round());
        let shift = vec3(
            ((cx - half - x) / half) as f32,
            (-(cy - half - y) / half) as f32,
            0.0,
        );

        let eye = vec3(0.0, sin, cos) * CAMERA;
        let focal = CAMERA * (length / half) as f32;
        let proj = glam::camera::rh::proj::directx::perspective(
            2.0 * (1.0 / focal).atan(),
            1.0,
            CAMERA - 2.0,
            CAMERA + 2.0,
        );
        let view = Mat4::from_rotation_x(form.camera(pose.tilt));
        let view = Mat4::from_translation(vec3(0.0, 0.0, -CAMERA)) * view;
        // 灯光大致跟着镜头走，换了视角，光仍从画面上方来。
        let light = (pose.tilt - TILT) * LIGHT_FOLLOWS;
        let above = pose.tilt.sin().powi(2) - TILT.sin().powi(2);
        let separate = form.separate_pelvics();
        let spine = spine(pose);
        let scene = Scene {
            view_proj: (Mat4::from_translation(shift) * proj * view).to_cols_array_2d(),
            model: model.to_cols_array_2d(),
            eye: eye.extend(pose.bend).into(),
            params: [pose.phase, pose.pectoral, pose.sweep, pose.amplitude],
            pivot: form.pectoral.extend(SPINE_LENGTH).into(),
            view: [light.cos(), light.sin(), above, pose.variety as u32 as f32],
            head: form.head,
            form: [
                (!form.twin) as u8 as f32,
                separate as u8 as f32,
                0.0,
                form.soft,
            ],
            swim: [pose.row[0], pose.row[1], pose.furl, form.fan],
            act: [pose.mouth, pose.gill, pose.flare, pose.gleam],
            spine: spine.points,
            turns: spine.turns,
        };
        queue.write_buffer(&self.scene, 0, bytemuck::bytes_of(&scene));

        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fish"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tile.msaa,
                    depth_slice: None,
                    resolve_target: self.filters.resolve.is_none().then_some(&tile.resolved),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: if self.filters.resolve.is_some() {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &tile.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            let side = size as f32;
            pass.set_viewport(0.0, 0.0, side, side, 0.0, 1.0);
            pass.set_vertex_buffer(0, body.vertices.slice(..));
            pass.set_index_buffer(body.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_pipeline(&self.opaque);
            pass.set_bind_group(0, &binds[0], &[]);
            pass.draw_indexed(0..body.split, 0, 0..1);
            pass.set_pipeline(&self.fins);
            pass.set_bind_group(0, &binds[1], &[]);
            pass.draw_indexed(body.split..body.count, 0, 0..1);
        }
        let used = size as f32 / tile.size as f32;
        let area = self.shadow_area(size as f32);
        // 软件设备整张解析的开销随预留画布增大。保留四个样本，只处理可能有颜色的区域。
        if let Some(pipeline) = &self.filters.resolve {
            let bind = tile.resolve.get_or_init(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("resolve"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&tile.msaa),
                    }],
                })
            });
            filter(enc, pipeline, bind, &tile.resolved, area.clip(size, size));
        }
        let mask = PixelRect(area.0.map(|v| v * SHADOW as f32 / size as f32));
        self.filters.shadow(device, queue, enc, tile, used, mask);
        let at = Placement {
            x: x as i32,
            y: y as i32,
            size,
        };
        if let Some(picker) = &mut self.picker {
            picker.copy(device, enc, self.filters.views[0].texture(), at);
        }
        at
    }

    fn tile(&self) -> &Tile {
        self.tile.as_ref().expect("只在更换画布时短暂为空")
    }

    pub(super) fn composite_bind(
        &self,
        make: impl FnOnce() -> wgpu::BindGroup,
    ) -> &wgpu::BindGroup {
        self.tile().composite.get_or_init(make)
    }

    pub fn tile_view(&self) -> &wgpu::TextureView {
        &self.tile().resolved
    }

    pub fn shadow_view(&self) -> &wgpu::TextureView {
        &self.filters.views[1]
    }

    #[cfg(test)]
    pub fn tile_texture(&self) -> &wgpu::Texture {
        self.tile_view().texture()
    }
}

impl Filters {
    fn new(device: &wgpu::Device, software: bool) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("shadow.wgsl"));
        let pipeline = |entry, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self::with(
            device,
            software.then(|| pipeline("fs_resolve", TILE_FORMAT)),
            [
                pipeline("fs_h", MASK_FORMAT),
                pipeline("fs_v", SHADOW_FORMAT),
            ],
            linear_sampler(device),
        )
    }

    /// 着色器共用，画布另备。
    fn another(&self, device: &wgpu::Device) -> Self {
        Self::with(
            device,
            self.resolve.clone(),
            self.blur.clone(),
            self.sampler.clone(),
        )
    }

    fn with(
        device: &wgpu::Device,
        resolve: Option<wgpu::RenderPipeline>,
        blur: [wgpu::RenderPipeline; 2],
        sampler: wgpu::Sampler,
    ) -> Self {
        let view = |format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("shadow"),
                    size: wgpu::Extent3d {
                        width: SHADOW,
                        height: SHADOW,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    texture_binding_view_dimension: None,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        Self {
            resolve,
            blur,
            views: [view(MASK_FORMAT), view(SHADOW_FORMAT)],
            used: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("used"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler,
        }
    }

    fn shadow(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        tile: &Tile,
        used: f32,
        mask: PixelRect,
    ) {
        queue.write_buffer(&self.used, 0, bytemuck::cast_slice(&[used, 0.0, 0.0, 0.0]));
        for (i, source) in [&tile.resolved, &self.views[0]].into_iter().enumerate() {
            let bind = tile.blur[i].get_or_init(|| {
                let mut entries = vec![
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ];
                // 自动布局只包含着色器实际用到的绑定，第二遍不需要比例。
                if i == 0 {
                    entries.push(wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.used.as_entire_binding(),
                    });
                }
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow blur"),
                    layout: &self.blur[i].get_bind_group_layout(0),
                    entries: &entries,
                })
            });
            filter(
                enc,
                &self.blur[i],
                bind,
                &self.views[i],
                mask.clip(SHADOW, SHADOW),
            );
        }
    }
}

fn filter(
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bind: &wgpu::BindGroup,
    target: &wgpu::TextureView,
    rect: Option<wgpu::Rect<u32>>,
) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("fish filter"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind, &[]);
    if let Some(r) = rect {
        pass.set_scissor_rect(r.x, r.y, r.w, r.h);
    }
    pass.draw(0..3, 0..1);
}

impl Tile {
    fn capacity(size: u32) -> u32 {
        // 大鱼破水时会连续放大。减少大纹理的重建次数，小图仍按 64 像素分配。
        let step = if size > 1024 { 128 } else { 64 };
        size.max(256).next_multiple_of(step)
    }

    fn new(device: &wgpu::Device, size: u32, shared: Option<&Self>, software: bool) -> Self {
        let size = shared.map_or(size, |t| t.size);
        let texture = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                texture_binding_view_dimension: None,
                view_formats: &[],
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let color = if software {
            attach | wgpu::TextureUsages::TEXTURE_BINDING
        } else {
            attach
        };
        let read = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        // 同一队列上先解析、后复用，下一张会清空临时图。解析后的颜色各自保留。
        let (msaa, depth) = match shared {
            Some(t) => (t.msaa.clone(), t.depth.clone()),
            None => (
                texture("msaa", TILE_FORMAT, SAMPLES, color).create_view(&Default::default()),
                texture("depth", DEPTH_FORMAT, SAMPLES, attach).create_view(&Default::default()),
            ),
        };
        Self {
            size,
            borrowed_small: shared.is_some() && size <= SMALL_TILE,
            resolve: OnceLock::new(),
            blur: Default::default(),
            composite: OnceLock::new(),
            msaa,
            depth,
            resolved: texture("tile", TILE_FORMAT, 1, attach | read)
                .create_view(&Default::default()),
        }
    }
}

/// 当前姿态相对小图中心的左上角和右下角（体长）。鳍随身体波的摆动留给余量。
pub(super) fn bounds(pose: &Pose) -> (Vec2, Vec2) {
    projected_bounds(pose, 0.0)
}

fn projected_bounds(pose: &Pose, tilt_margin: f32) -> (Vec2, Vec2) {
    let shape = pose.variety;
    let form = shape.form();
    let spine = spine(pose);
    let turn = turned(pose);
    let (sin, cos) = form.camera(pose.tilt).sin_cos();
    let center = turn.transform_vector3(Vec3::X) * form.middle;
    let fan = Mat3::from_rotation_x((pose.tilt.sin().powi(2) - TILT.sin().powi(2)) * form.fan);
    // 尾鳍后段整片顺着尾柄摆。
    let above = pose.tilt.sin().powi(2) - TILT.sin().powi(2);
    // 观背时胸鳍向外划开，长鳍收起时向后伸。取景跟随同一组转角。
    let spread = if shape == Variety::Paradise {
        0.0
    } else {
        0.74 * above
    };
    let (ds, dc) = spread.sin_cos();
    // 脊柱朝向只算一遍，逐顶点只做插值。
    let axes: [Mat3A; SPINE_POINTS] = std::array::from_fn(|i| frame(spine.turns[i]).into());
    let along_spine = |s: f32| {
        let f = (s / SPINE_LENGTH).clamp(0.0, 1.0) * (SPINE_POINTS - 1) as f32;
        let i = (f as usize).min(SPINE_POINTS - 2);
        let t = f - i as f32;
        let point = Vec4::from(spine.points[i]).lerp(spine.points[i + 1].into(), t);
        (point.truncate(), axes[i] * (1.0 - t) + axes[i + 1] * t)
    };
    let root = 0.98 / SPINE_LENGTH * (SPINE_POINTS - 1) as f32;
    let [a, r, twist, w] = Vec4::from(spine.turns[root as usize])
        .lerp(spine.turns[root as usize + 1].into(), root.fract())
        .to_array();
    let rigid = frame([if form.twin { 0.70 * a } else { a }, r, twist, w]);
    let mut section = 0.98;
    let mut at = along_spine(section);
    let root = at.0;
    let (mut low, mut high) = (Vec2::MAX, Vec2::MIN);
    for vertex in outline(shape) {
        let tail = vertex.part == TAIL_PART;
        let mut p = flared(vertex, &form, pose.flare);
        if vertex.part == PECTORAL_PART && spread != 0.0 {
            let mut wing = p;
            wing.z = wing.z.abs();
            let delta = wing - form.pectoral;
            p.y = form.pectoral.y + delta.y * dc + delta.z * ds;
            p.z = (form.pectoral.z + delta.z * dc - delta.y * ds) * p.z.signum();
        } else if vertex.part == DORSAL_PART || vertex.part == ANAL_PART {
            let [u, across] = vertex.uv;
            // 长鳍的梢端会被水推到镜头前，尤其是神仙鱼展鳍时。取景按同一相位算出偏移。
            let flow = pose.amplitude.min(1.0);
            let flex = u * u * flow;
            let soft = form.soft;
            let phase = pose.phase;
            p.z += flex
                * ((0.010 + 0.016 * across) * (phase - p.x * 9.0).sin()
                    + 0.014 * pose.bend
                    + soft
                        * (0.030 + 0.16 * vertex.lift.abs())
                        * (phase - 1.8 * u - 3.0 * across).sin());
            let ripple = soft * vertex.lift.abs().min(0.22) * u * flow;
            let (sin, cos) = (phase - 8.0 * p.x).sin_cos();
            p.y += 0.15 * vertex.lift.signum() * ripple * sin;
            p.x += 0.12 * ripple * cos;
            if pose.furl > 0.0 {
                let fold = pose.furl * soft * 0.80 * (0.35 + 0.65 * u);
                let lift = vertex.lift * (1.0 + (0.30 + 0.34 * soft.min(1.2)) * pose.flare);
                p.x += lift.abs() * fold.sin();
                p.y -= lift * (1.0 - fold.cos());
            }
        }
        if tail && !form.twin {
            p = fan * p;
        }
        // 同一圈上的顶点通常共用一个脊柱截面。鳍展开后按实际位置判断。
        if p.x != section {
            section = p.x;
            at = along_spine(section);
        }
        let (point, axes) = at;
        let along = p.x.min(0.0) + (p.x - SPINE_LENGTH).max(0.0);
        let mut local = point + axes * vec3(along, p.y, p.z);
        if tail {
            let t = ((p.x - 0.95) / 0.15).clamp(0.0, 1.0);
            let stiff = if form.twin {
                1.0
            } else {
                0.85 * above.max(0.0) * t * t * (3.0 - 2.0 * t)
            };
            local = local.lerp(root + rigid * vec3(p.x - 0.98, p.y, p.z), stiff);
        }
        let q = turn.transform_vector3(local) + center;
        // 近处放大。
        let near = CAMERA / (CAMERA - (q.y * sin + q.z * cos));
        let projected = Vec2::new(q.x, q.z * sin - q.y * cos) * near;
        low = low.min(projected);
        high = high.max(projected);
    }
    // 离平常巡游多远，0..1。小图、预览和缩略图都要留出鳍的摆动范围。
    let big = [
        pose.bend.abs() - 1.0,
        pose.arch.abs(),
        pose.nod.abs() * 2.0,
        pose.twist.abs() * 2.0,
        pose.flare,
    ];
    let big = big.into_iter().fold(tilt_margin, f32::max).min(1.0);
    let margin = MARGIN.0 + (MARGIN.1 + MARGIN.2 * form.soft) * big;
    (low - margin * 0.5, high + margin * 0.5)
}

/// 鳍撑开之后顶点的静止位置，与 fish.wgsl 一致。
fn flared(v: &Vertex, form: &Form, flare: f32) -> Vec3 {
    let mut p = Vec3::from(v.pos);
    let [u, across] = v.uv;
    if v.part == DORSAL_PART || v.part == ANAL_PART {
        p.y += v.lift * (0.30 + 0.34 * form.soft.min(1.2)) * flare;
        p.x -= (0.18 + 0.36 * form.soft.min(1.2)) * v.lift.abs() * flare;
    } else if v.part == PELVIC_PART {
        p += vec3(-0.006, -0.030, p.z.signum() * 0.050) * u * flare;
    } else if v.part == TAIL_PART {
        let t = (u / 0.6).clamp(0.0, 1.0);
        let wide = flare * t * t * (3.0 - 2.0 * t);
        if form.twin {
            p.z *= 1.0 + 0.36 * wide;
            let root = 0.040 - 0.075 * across;
            p.y = root + (p.y - root) * (1.0 + 0.14 * wide);
        } else {
            p.y *= 1.0 + (0.26 + 0.24 * form.soft.min(1.2)) * wide;
        }
    }
    p
}

/// 脊柱上某处的朝向，与 fish.wgsl 的 frame 一致。
fn frame([a, r, twist, _]: [f32; 4]) -> Mat3 {
    let ((sa, ca), (sr, cr), (st, ct)) = (a.sin_cos(), r.sin_cos(), twist.sin_cos());
    let back = vec3(-cr * ca, sr, cr * sa);
    let up = vec3(sr * ca, cr, -sr * sa);
    let right = vec3(sa, 0.0, ca);
    Mat3::from_cols(back, up * ct + right * st, right * ct - up * st)
}

/// 上传时只留下取景用的稀疏轮廓。无显卡的几何测试也可以单独取轮廓。
static OUTLINES: [OnceLock<Vec<Vertex>>; COUNT] = [const { OnceLock::new() }; COUNT];

fn outline(shape: Variety) -> &'static [Vertex] {
    OUTLINES[shape as usize].get_or_init(|| sample_outline(&Mesh::new(shape).vertices))
}

fn sample_outline(vertices: &[Vertex]) -> Vec<Vertex> {
    // 红剑鱼的剑尖、胭脂鱼的帆尖都只占几根鳍条，外缘不能跳着取样。
    vertices
        .iter()
        .enumerate()
        .filter(|(i, v)| i % 5 == 0 || (v.part >= DORSAL_PART && v.uv.contains(&1.0)))
        .map(|(_, v)| *v)
        .collect()
}

/// 鱼自身的朝向。
fn turned(pose: &Pose) -> Mat4 {
    Mat4::from_rotation_y(pose.yaw)
        * Mat4::from_rotation_z(pose.pitch)
        * Mat4::from_rotation_x(pose.roll)
}

/// 鱼的中段在屏幕上相对重心的位置：向右、向下（体长）。behind 是中段在重心之后多远。
fn middle(pose: &Pose, form: &Form) -> (f64, f64) {
    let offset = turned(pose).transform_vector3(Vec3::X) * form.middle;
    let (sin, cos) = form.camera(pose.tilt).sin_cos();
    (-offset.x as f64, (offset.y * cos - offset.z * sin) as f64)
}

fn scene_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene"),
        size: size_of::<Scene>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    solid: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if solid { "body" } else { "fins" }),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32, 4 => Float32, 5 => Float32x2],
            })],
        },
        primitive: wgpu::PrimitiveState {
            // 身体只画外侧，否则个别抗锯齿采样会混入远侧体壁，形成细小暗线。鳍是单层的，两面都要画。
            // 静止坐标的 x 轴指向尾部，变换到世界坐标时发生镜像，正面因此变成顺时针。
            front_face: wgpu::FrontFace::Cw,
            cull_mode: solid.then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            // 鳍是半透明的，只被身体遮挡，互相之间不遮挡。
            depth_write_enabled: Some(solid),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("surface"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: TILE_FORMAT,
                // 身体完全不透明，只有鳍需要混合。重复混合会让交界处出现跳动的亮点。
                blend: (!solid).then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// 首次看到某个品种时才解码图集。桌面、预览和缩略图共用纹理与各级缩略图。
#[derive(Clone)]
struct Materials {
    maps: Arc<[OnceLock<wgpu::TextureView>; COUNT]>,
    sampler: wgpu::Sampler,
}

impl Materials {
    fn decode(variety: Variety) -> (wgpu::Extent3d, Vec<u8>) {
        let data = std::io::Cursor::new(variety.texture());
        let mut reader = png::Decoder::new(data).read_info().expect("内置鱼贴图");
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).expect("内置鱼贴图");
        let size = wgpu::Extent3d {
            width: info.width,
            height: info.height,
            depth_or_array_layers: 1,
        };
        (size, pixels)
    }

    fn get(&self, device: &wgpu::Device, variety: Variety) -> &wgpu::TextureView {
        self.maps[variety as usize].get_or_init(|| {
            let (size, pixels) = Self::decode(variety);
            Self::upload(device, size, pixels)
        })
    }

    fn upload(
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        mut pixels: Vec<u8>,
    ) -> wgpu::TextureView {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fish materials"),
            size,
            mip_level_count: 6,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let queue = device.queue();
        for level in 0..texture.mip_level_count() {
            let w = size.width >> level;
            let h = size.height >> level;
            if level > 0 {
                // 在原缓冲内逐级缩小。用平方近似转到线性光，避免把细小的亮鳞平均成灰色。
                let stride = 8 * w as usize;
                for i in 0..pixels.len() / 16 {
                    let a = 8 * i + i / w as usize * stride;
                    let block = [a, a + 4, a + stride, a + stride + 4];
                    for c in 0..3 {
                        let sum = block
                            .map(|p| (pixels[p + c] as f32).powi(2))
                            .iter()
                            .sum::<f32>();
                        pixels[4 * i + c] = (0.25 * sum).sqrt().round() as u8;
                    }
                    // 透明鳍膜的 RGB 已预乘，覆盖率单独做线性平均。
                    let alpha = block.map(|p| u16::from(pixels[p + 3])).iter().sum::<u16>();
                    pixels[4 * i + 3] = ((alpha + 2) / 4) as u8;
                }
                pixels.truncate(pixels.len() / 4);
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level,
                    ..texture.as_image_copy()
                },
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    ..size
                },
            );
        }
        texture.create_view(&Default::default())
    }

    fn new(device: &wgpu::Device) -> Self {
        Self {
            maps: Arc::new([const { OnceLock::new() }; COUNT]),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 4,
                ..Default::default()
            }),
        }
    }

    fn bind(
        &self,
        device: &wgpu::Device,
        pipe: &wgpu::RenderPipeline,
        buf: &wgpu::Buffer,
        texture: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fish::{Area, Fish, View};
    use std::f32::consts::PI;

    const LENGTH: f64 = 500.0;

    /// 从实际网格的对称位置取色，避免翻身后仍然看到镜像。
    #[test]
    fn koi_have_distinct_flanks() {
        use crate::fish::Variety::*;
        for (kind, ..) in Variety::ALL {
            if kind.shape() != crate::fish::Shape::Koi {
                continue;
            }
            let (size, rgba) = Materials::decode(kind);
            let pixel = |v: &Vertex| {
                let [u, v] = v.tex;
                let x = (u * size.width as f32) as u32;
                let y = (v * size.height as f32) as u32;
                let i = 4 * (y * size.width + x) as usize;
                &rgba[i..i + 3]
            };
            let mut total = 0;
            let mut changed = 0;
            let marked = matches!(kind, Kohaku | Sanke | Showa | Utsuri);
            let contrast = if marked { 80 } else { 12 };
            let mesh = Mesh::new(kind);
            for ring in mesh.vertices.chunk_by(|a, b| a.uv[0] == b.uv[0]) {
                for (a, b) in ring.iter().zip(ring.iter().rev()) {
                    if a.part == 0.0
                        && (0.1..0.94).contains(&a.uv[0])
                        && (0.7..2.3).contains(&a.uv[1])
                    {
                        total += 1;
                        if pixel(a)
                            .iter()
                            .zip(pixel(b))
                            .any(|(x, y)| x.abs_diff(*y) >= contrast)
                        {
                            changed += 1;
                        }
                    }
                }
            }
            assert!(changed * 10 > total, "{kind:?}: {changed}/{total}");
        }
    }

    #[test]
    fn skin_layers_match_the_meshes() {
        let mut seen = std::collections::HashSet::new();
        for (v, ..) in Variety::ALL {
            let (size, rgba) = Materials::decode(v);
            assert!(seen.insert(v.texture().as_ptr()), "{v:?}");
            assert_eq!(v.form().size, [size.width as f32, size.height as f32]);
            assert_eq!(rgba.len(), (size.width * size.height * 4) as usize);
            assert_eq!((size.width % 32, size.height % 32), (0, 0));
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn paradise_fins_match_the_side_reference() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        let pose = Pose {
            variety: crate::fish::Variety::Paradise,
            yaw: PI,
            ..Pose::STILL
        };
        // 和 1536×1024 侧视原图同机位、同体长，直接用原图坐标检查鳍条与空隙。
        let at = FishRenderer::centered(&pose, (741.5, 448.0, 954.0));
        let tile = fish.draw(&device, &queue, &pose, at);
        let rgba = read_back(&device, &queue, fish.tile_texture(), tile.size);
        let alpha = |x, y| {
            let i = (y - tile.y) * tile.size as i32 + (x - tile.x);
            rgba[4 * i as usize + 3]
        };
        assert!(alpha(970, 294) > 80 && alpha(969, 355) == 0, "背鳍后缘");
        assert!((10..200).contains(&alpha(351, 660)), "半透明胸鳍");
        assert!(alpha(284, 637) > 80 && alpha(260, 699) == 0, "腹鳍膜");
        assert!(alpha(279, 864) > 80 && alpha(327, 879) > 80, "双腹鳍丝");
        assert!(
            alpha(1201, 138) > 80 && alpha(1180, 803) > 80,
            "背鳍和臀鳍长梢"
        );
    }

    #[test]
    #[ignore = "需要显卡"]
    fn paradise_uses_each_texture_region() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        let texture = fish
            .materials
            .get(&device, Variety::Paradise)
            .texture()
            .clone();
        let pose = Pose {
            variety: crate::fish::Variety::Paradise,
            ..Pose::STILL
        };
        let mut capture = || {
            let at = fish.draw(&device, &queue, &pose, (0.0, 0.0, LENGTH));
            read_back(&device, &queue, fish.tile_texture(), at.size)
        };
        let mut before = capture();
        // 逐块涂绿贴图中心，避开分区边缘。若某片鳍只用程序花纹，画面不会跟着变。
        let green = [0, 255, 0, 255].repeat(32 * 32);
        for (name, x, y) in [
            ("鱼皮", 512, 448),
            ("虹膜", 260, 88),
            ("尾鳍", 1088, 448),
            ("胸鳍", 104, 176),
            ("左腹鳍", 60, 730),
            ("右腹鳍", 168, 730),
            ("背鳍", 720, 144),
            ("背鳍后缘", 936, 220),
            ("臀鳍", 768, 768),
        ] {
            for mip_level in 0..texture.mip_level_count() {
                let width = 32 >> mip_level;
                let origin = wgpu::Origin3d {
                    x: (x - 16) >> mip_level,
                    y: (y - 16) >> mip_level,
                    z: 0,
                };
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        mip_level,
                        origin,
                        ..texture.as_image_copy()
                    },
                    &green,
                    wgpu::TexelCopyBufferLayout {
                        bytes_per_row: Some(4 * width),
                        ..Default::default()
                    },
                    wgpu::Extent3d {
                        width,
                        height: width,
                        depth_or_array_layers: 1,
                    },
                );
            }
            let after = capture();
            let changed = before.iter().zip(&after).any(|(a, b)| a.abs_diff(*b) > 32);
            assert!(changed, "中国斗鱼的{name}没有使用贴图");
            before = after;
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn picking_follows_small_fish_in_both_views() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        for (variety, ..) in Variety::ALL {
            fish.pick(&device, Some(variety));
            for (tilt, x) in [(TILT, -320), (crate::fish::TILT_TOP, 140)] {
                let pose = Pose {
                    variety,
                    tilt,
                    ..Pose::STILL
                };
                let tile = fish.draw(&device, &queue, &pose, (f64::from(x), -80.0, 72.0));
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                let rows = fish.hit_rows();
                let hit = |x, y| {
                    rows.iter()
                        .any(|&[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y))
                };
                assert!(hit(x, -80), "{variety:?}, tilt {tilt}");
                assert!(!hit(tile.x, tile.y));
            }
        }
        fish.pick(&device, None);
        assert!(fish.hit_rows().is_empty());
    }

    #[test]
    #[ignore = "需要显卡"]
    fn previews_share_geometry_but_not_the_frame() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        let at = fish.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, 180.0));
        let before = read_back(&device, &queue, fish.tile_texture(), at.size);
        let mut preview = fish.another(&device, (500, 320));
        assert!(Arc::ptr_eq(&fish.bodies, &preview.bodies));
        assert!(Arc::ptr_eq(&fish.materials.maps, &preview.materials.maps));
        assert_eq!(
            fish.materials.get(&device, Variety::Paradise),
            preview.materials.get(&device, Variety::Paradise)
        );
        assert_eq!(fish.materials.sampler, preview.materials.sampler);
        for (i, (shape, ..)) in Variety::ALL.into_iter().enumerate() {
            assert_eq!(shape as usize, i);
            assert!(OUTLINES[i].get().is_some());
        }
        assert_ne!(fish.scene, preview.scene);
        assert_eq!(fish.tile().msaa, preview.tile().msaa);
        assert_eq!(fish.tile().depth, preview.tile().depth);
        assert_ne!(fish.tile_view(), preview.tile_view());
        let thumb = fish.another(&device, (100, 60));
        assert!(thumb.tile().size < fish.tile().size);
        preview.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, 160.0));
        assert!(read_back(&device, &queue, fish.tile_texture(), at.size) == before);
        fish.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, 450.0));
        assert_ne!(fish.tile().msaa, preview.tile().msaa);
        let again = preview.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, 180.0));
        assert_eq!(again.size, at.size);
        assert!(read_back(&device, &queue, preview.tile_texture(), again.size) == before);
        if device.adapter_info().device_type == wgpu::DeviceType::Cpu {
            // 软件设备缩小后复用画布，连同边缘空白一起和整图解析对照。
            let pos = (0.0, 0.0, 120.0);
            let side = preview.tile().size;
            preview.draw(&device, &queue, &Pose::STILL, pos);
            assert_eq!(preview.tile().size, side);
            let local = read_back(&device, &queue, preview.tile_texture(), side);
            assert!(preview.filters.resolve.take().is_some());
            preview.draw(&device, &queue, &Pose::STILL, pos);
            let full = read_back(&device, &queue, preview.tile_texture(), side);
            assert!(local.iter().zip(full).all(|(a, b)| a.abs_diff(b) <= 4));
        }
    }

    #[test]
    fn large_fish_grow_in_bounded_steps() {
        // 600 体长破水时，小图从1,437 长到 1,729 像素。
        let mut side = 0;
        let mut allocations = 0;
        for size in 1437..=1729 {
            if size > side {
                side = Tile::capacity(size);
                allocations += 1;
            }
            assert!((size..size + 128).contains(&side));
        }
        assert!(allocations <= 3, "分配 {allocations} 次");
    }

    #[test]
    #[ignore = "需要显卡"]
    fn thumbnails_can_reuse_a_small_preview_without_overwriting_it() {
        let (device, queue) = headless();
        let mut preview = FishRenderer::new(&device);
        let draw = |r: &mut FishRenderer, length| {
            r.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, length))
        };
        let main = draw(&mut preview, 180.0);
        let before = read_back(&device, &queue, preview.tile_texture(), main.size);
        let mut thumb = preview.for_thumbnails(&device);
        draw(&mut thumb, 60.0);
        assert_eq!(thumb.tile().msaa, preview.tile().msaa);
        assert_eq!(thumb.tile().depth, preview.tile().depth);
        assert_ne!(thumb.tile_view(), preview.tile_view());
        assert!(read_back(&device, &queue, preview.tile_texture(), main.size) == before);
        draw(&mut preview, 450.0);
        let small = preview.for_thumbnails(&device);
        assert!(small.tile().size < preview.tile().size);
    }

    #[test]
    #[ignore = "需要显卡"]
    fn default_fish_uses_a_compact_tile_without_resizing_each_frame() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        let at = fish.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, 180.0));
        assert!(
            fish.tile().size - at.size < 128,
            "小图边长 {}",
            fish.tile().size
        );
        let view = fish.tile_view().clone();
        for length in [177.0, 182.0, 180.0] {
            fish.draw(&device, &queue, &Pose::STILL, (0.0, 0.0, length));
            assert_eq!(fish.tile_view(), &view);
        }
    }

    /// 离屏渲染多个姿态，拼成一张图供人工查看，不打扰桌面。
    /// 设 FISH_VIEW=top 时看背面。用法：FISH_SNAPSHOT=out.ppm cargo test poses -- --ignored
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn poses() {
        let p = Pose {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            phase: 0.0,
            amplitude: 1.0,
            bend: 0.0,
            pectoral: 0.5,
            tilt: match view() {
                View::Side => TILT,
                View::Top => crate::fish::TILT_TOP,
            },
            variety: variety(),
            ..Pose::STILL
        };
        sheet(&[
            p,
            Pose {
                yaw: PI,
                phase: 1.6,
                ..p
            },
            Pose {
                yaw: 0.6,
                phase: 3.1,
                pectoral: 1.0,
                ..p
            },
            Pose {
                yaw: PI / 2.0,
                phase: 0.8,
                bend: 1.2,
                ..p
            },
            Pose {
                yaw: -PI / 2.0,
                phase: 0.8,
                pectoral: 1.0,
                ..p
            },
            Pose {
                yaw: 2.4,
                bend: 1.5,
                roll: -0.2,
                phase: 2.0,
                ..p
            },
        ]);
    }

    /// 动作通道从 0 到 1 的效果：每行一个通道，依次为张嘴、掀鳃、撑鳍、反光。
    /// FISH_CHANNELS=body 时改看垂鳍、弓身、抬头和扭转。FISH_BG=light 或 dark 选底色。
    /// 用法：FISH_SNAPSHOT=out.ppm FISH_VARIETY=panda cargo test channels -- --ignored
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn channels() {
        let base = Pose {
            phase: 1.0,
            amplitude: 0.6,
            tilt: match view() {
                View::Side => TILT,
                View::Top => crate::fish::TILT_TOP,
            },
            yaw: if view() == View::Side { 0.25 } else { 0.5 },
            variety: variety(),
            ..Pose::STILL
        };
        let body = std::env::var("FISH_CHANNELS").as_deref() == Ok("body");
        let rows: [fn(Pose, f32) -> Pose; 4] = if body {
            [
                |p, w| Pose {
                    flare: -0.5 * w,
                    ..p
                },
                |p, w| Pose {
                    arch: 1.2 * w,
                    bend: 2.0 * w,
                    ..p
                },
                |p, w| Pose { nod: 0.6 * w, ..p },
                |p, w| Pose {
                    twist: 0.6 * w,
                    ..p
                },
            ]
        } else {
            [
                |p, w| Pose { mouth: w, ..p },
                |p, w| Pose { gill: w, ..p },
                |p, w| Pose { flare: w, ..p },
                |p, w| Pose { gleam: w, ..p },
            ]
        };
        let poses = rows
            .iter()
            .flat_map(|row| [0.0, 0.5, 1.0].map(|w| row(base, w)));
        sheet(&poses.collect::<Vec<_>>());
    }

    /// 全部品种的张嘴、掀鳃、撑鳍和反光全开，左边是平常的样子。
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn acting() {
        let (tilt, yaw) = match view() {
            View::Side => (TILT, 0.25),
            View::Top => (crate::fish::TILT_TOP, 0.5),
        };
        let poses = crate::fish::Variety::ALL.iter().flat_map(|&(variety, ..)| {
            let usual = Pose {
                yaw,
                phase: 1.0,
                amplitude: 0.6,
                tilt,
                variety,
                ..Pose::STILL
            };
            let all = Pose {
                mouth: 1.0,
                gill: 1.0,
                flare: 1.0,
                gleam: 1.0,
                ..usual
            };
            [usual, all]
        });
        sheet(&poses.collect::<Vec<_>>());
    }

    /// 着色器写错时指出在第几行。
    #[test]
    fn shader_compiles() {
        let source = concat!(include_str!("fish.wgsl"), include_str!("species.wgsl"));
        if let Err(e) = wgpu::naga::front::wgsl::parse_str(source) {
            panic!("{}", e.emit_to_string(source));
        }
    }

    /// 模拟真实游动，截取一次掉头的分解动作，每格间隔 0.25 秒。
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn turning() {
        let area = Area {
            x: 0.0,
            y: 0.0,
            w: 3840.0,
            h: 2160.0,
            scale: 2.0,
        };
        let mut fish = Fish::new(area, crate::fish::LENGTH, view(), 5);
        fish.set_variety(variety());
        let facing = |f: &Fish| f.pose().yaw.cos();
        let mut history = Vec::new();
        for i in 0..60 * 120 {
            fish.step(&[area], None, None, 1.0 / 60.0);
            if i % 15 == 0 {
                history.push(fish.pose());
            }
            let n = history.len();
            if n > 12
                && history[n - 12].yaw.cos().signum() != facing(&fish).signum()
                && facing(&fish).abs() > 0.9
            {
                break;
            }
        }
        sheet(&history[history.len() - 12..]);
    }

    /// 全部品种、两种视角、多个朝向下的极端姿态，小图四边都不能有像素。
    #[test]
    #[ignore = "需要显卡"]
    fn extreme_poses_are_not_clipped() {
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        const L: f64 = 200.0;
        let (mut count, mut clipped, mut tightest) = (0, Vec::new(), usize::MAX);
        for_extremes(|pose| {
            let size = fish.draw(&device, &queue, &pose, (0.3, 0.7, L)).size as usize;
            let tile = read_back(&device, &queue, fish.tile_texture(), size as u32);
            let [l, t, r, b] = fish.ink.0;
            for (i, _) in tile.chunks(4).enumerate().filter(|(_, p)| p[3] > 0) {
                let (x, y) = (i % size, i / size);
                assert!(
                    (l.floor()..r.ceil()).contains(&(x as f32)),
                    "{pose:?} x={x}"
                );
                assert!(
                    (t.floor()..b.ceil()).contains(&(y as f32)),
                    "{pose:?} y={y}"
                );
                tightest = tightest.min(x.min(y).min(size - 1 - x).min(size - 1 - y));
            }
            if on_border(&tile, size) {
                clipped.push(pose);
            }
            count += 1;
        });
        println!(
            "{count} 个姿态，裁边 {}，离边最近 {tightest} 像素",
            clipped.len()
        );
        assert!(clipped.is_empty(), "{:?}", &clipped[..clipped.len().min(3)]);
    }

    /// 从背上看，鱼的轮廓占多大（平方体长），近处放大。
    ///
    /// 把全部顶点落到格子上数格子。鳍自己的飘动和胸鳍的开合不算，薄得透明的鳍当作实的。
    fn silhouette(f: &Fish) -> f32 {
        const CELL: f32 = 0.025;
        const ACROSS: usize = 96;
        static MESHES: [OnceLock<Vec<Vertex>>; COUNT] = [const { OnceLock::new() }; COUNT];
        let pose = f.pose();
        let shape = pose.variety;
        let (form, spine) = (shape.form(), spine(&pose));
        let axes = spine.turns.map(frame);
        let turn = Mat3::from_mat4(turned(&pose));
        let fan = Mat3::from_rotation_x(form.fan);
        let mut seen = [false; ACROSS * ACROSS];
        for v in MESHES[shape as usize].get_or_init(|| Mesh::new(shape).vertices) {
            let mut p = flared(v, &form, pose.flare);
            if v.part == TAIL_PART {
                p.y *= 1.0 - 0.22 * form.soft * pose.furl;
                if !form.twin {
                    p = fan * p;
                }
            }
            let along = (p.x / SPINE_LENGTH).clamp(0.0, 1.0) * (SPINE_POINTS - 1) as f32;
            let i = (along as usize).min(SPINE_POINTS - 2);
            let at = Vec4::from(spine.points[i]).lerp(spine.points[i + 1].into(), along.fract());
            let beyond = p.x.min(0.0) + (p.x - SPINE_LENGTH).max(0.0);
            let q = turn * (at.truncate() + axes[i] * vec3(beyond, p.y, p.z));
            let cell = |c: f32| ((c / CELL) + ACROSS as f32 / 2.0).clamp(0.0, 95.0) as usize;
            seen[cell(q.z) * ACROSS + cell(q.x)] = true;
        }
        let near = (f.on_screen().2 / f.length()) as f32;
        seen.iter().filter(|&&s| s).count() as f32 * (CELL * near).powi(2)
    }

    /// 从背上看，任何动作都要看得出来：与同一条鱼接着巡游相比，轮廓的大小、水效的面积或转向
    /// 至少有一项相差 15%。按像素的核对见 `actions_show_from_above`。
    #[test]
    fn actions_read_from_above() {
        use crate::fish::{Action, Variety};
        const DT: f32 = 1.0 / 60.0;
        const POND: Area = Area {
            x: 0.0,
            y: 0.0,
            w: 6000.0,
            h: 4000.0,
            scale: 1.0,
        };
        let start = |variety: Variety| {
            let mut f = Fish::new(POND, 180.0, View::Top, 6);
            f.set_variety(variety);
            (0..90).for_each(|_| f.step(&[POND], None, None, DT));
            f
        };
        // 涟漪只有几道环看得见，气泡只有边缘看得见。
        let water = |f: &Fish| {
            let ripple = f
                .ripples()
                .map(|r| 0.4 * r.radius.powi(2) * r.flat * r.alpha);
            let bubble = f.bubbles().map(|b| 0.6 * b.radius.powi(2) * b.alpha);
            PI * ripple.chain(bubble).sum::<f32>() / f.length().powi(2) as f32
        };
        let turn =
            |from: f32, to: f32| ((to - from + 3.0 * PI).rem_euclid(2.0 * PI) - PI) / (2.0 * PI);
        for (variety, _, kind) in &Variety::ALL {
            let mut plain = start(*variety);
            let near = (plain.on_screen().2 / plain.length()).powi(2) as f32;
            let (mut low, mut high, mut wander) = (f32::MAX, 0f32, 0f32);
            let yaw = plain.pose().yaw;
            for i in 0..60 * 5 {
                plain.step(&[POND], None, None, DT);
                if i % 12 == 0 {
                    // 巡游时忽远忽近，不算轮廓的变化。
                    let now = silhouette(&plain) * near
                        / (plain.on_screen().2 / plain.length()).powi(2) as f32;
                    (low, high) = (low.min(now), high.max(now));
                    wander = wander.max(turn(yaw, plain.pose().yaw).abs());
                }
            }
            for (action, _, name) in Action::ALL {
                let mut f = start(*variety);
                f.play(action, false);
                let (mut body, mut wet, mut turned) = (0f32, 0f32, 0f32);
                let mut heading = f.pose().yaw;
                for i in 0.. {
                    f.step(&[POND], None, None, DT);
                    if f.playing().is_none() {
                        break;
                    }
                    turned += turn(heading, f.pose().yaw);
                    heading = f.pose().yaw;
                    if i % 6 == 0 {
                        let now = silhouette(&f);
                        body = body.max(now / high - 1.0).max(1.0 - now / low);
                        wet = wet.max(water(&f) / high);
                    }
                }
                let turned = turned.abs() - wander;
                println!("{kind} {name}：轮廓 {body:.2} 水效 {wet:.2} 转向 {turned:.2}");
                assert!(body.max(wet).max(turned) >= 0.15, "{kind} {name} 看不出来");
            }
        }
    }

    /// 平常巡游时小图不比体形本身要求的大，大姿态时连续放大。
    #[test]
    fn tile_grows_only_for_big_poses_and_smoothly() {
        for &(variety, ..) in &crate::fish::Variety::ALL {
            let usual = variety.form().extent;
            for k in 0..64 {
                let t = k as f32 * 0.4;
                let cruising = Pose {
                    variety,
                    yaw: t,
                    phase: t * 3.0,
                    amplitude: 1.3,
                    bend: t.sin(),
                    pectoral: 1.0,
                    ..Pose::STILL
                };
                assert_eq!(FishRenderer::framing(&cruising).0, usual, "{variety:?}");
            }
            let mut last = usual;
            for k in 0..=200 {
                let w = k as f32 / 200.0;
                let big = Pose {
                    variety,
                    yaw: 0.7,
                    bend: 2.0 * w,
                    arch: -1.2 * w,
                    nod: -0.6 * w,
                    twist: 0.6 * w,
                    flare: w,
                    ..Pose::STILL
                };
                let now = FishRenderer::framing(&big).0;
                assert!(
                    (now - last).abs() < 0.02,
                    "{variety:?} {w}: {last} -> {now}"
                );
                last = now;
            }
        }
    }

    fn for_extremes(mut f: impl FnMut(Pose)) {
        for &(variety, ..) in &crate::fish::Variety::ALL {
            for tilt in [TILT, crate::fish::TILT_TOP] {
                for k in 0..8 {
                    let base = Pose {
                        yaw: k as f32 * PI / 4.0,
                        tilt,
                        variety,
                        amplitude: 1.0,
                        phase: k as f32 * 0.9,
                        pectoral: 1.0,
                        ..Pose::STILL
                    };
                    f(Pose { bend: 0.8, ..base });
                    f(Pose { bend: -0.8, ..base });
                    // 斜着掉头时，长尾会扫出平游时的轮廓。
                    for furl in [0.0, 0.9] {
                        f(Pose {
                            bend: -1.2,
                            pitch: -0.34,
                            roll: -0.32,
                            amplitude: 1.35,
                            row: [base.phase, 1.0],
                            furl,
                            ..base
                        });
                    }
                    f(Pose {
                        flare: 1.0,
                        mouth: 1.0,
                        gill: 1.0,
                        ..base
                    });
                    for bend in [-2.0f32, 2.0] {
                        f(Pose { bend, ..base });
                    }
                    for arch in [-1.2f32, 1.2] {
                        f(Pose { arch, ..base });
                    }
                    for nod in [-0.6f32, 0.6] {
                        f(Pose { nod, ..base });
                    }
                    for twist in [-0.6f32, 0.6] {
                        f(Pose { twist, ..base });
                    }
                    if variety.shape().manner().fan_tail {
                        for side in [-1.0, 1.0] {
                            f(Pose {
                                roll: 0.90 * side,
                                twist: -0.95 * side,
                                flare: 1.0,
                                gleam: 1.0,
                                ..base
                            });
                        }
                    }
                    for i in 0..16 {
                        let sign = |b: u32| if i & b == 0 { -1.0 } else { 1.0 };
                        f(Pose {
                            bend: 2.0 * sign(1),
                            arch: 1.2 * sign(2),
                            nod: 0.6 * sign(4),
                            twist: 0.6 * sign(8),
                            roll: 1.0 * sign(8),
                            pitch: 0.6 * sign(4),
                            amplitude: 1.6,
                            flare: 1.0,
                            mouth: 1.0,
                            gill: 1.0,
                            gleam: 1.0,
                            ..base
                        });
                    }
                }
            }
        }
    }

    /// 全部品种，每种先侧面后背面。
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn varieties() {
        // 设了 FISH_VARIETY 就只画那一种。
        let one = std::env::var("FISH_VARIETY").ok();
        let all = crate::fish::Variety::ALL;
        let chosen = all.iter().filter(|v| one.as_ref().is_none_or(|n| n == v.1));
        let poses = chosen.flat_map(|&(variety, ..)| {
            [(TILT, 0.0), (TILT, PI), (crate::fish::TILT_TOP, 0.5)].map(|(tilt, yaw)| Pose {
                yaw,
                phase: 1.0,
                amplitude: 0.8,
                tilt,
                variety,
                ..Pose::STILL
            })
        });
        sheet(&poses.collect::<Vec<_>>());
    }

    /// 让 FISH_VARIETY 指定的鱼游 20 秒，第 14 秒用光标吓它一次，逐帧写出画面和姿态，
    /// 供外部脚本拼图或做成视频。设 FISH_VIEW=top 时为观背，FISH_SEED 换一条路线。
    /// 每帧：时间、朝向、摆尾相位、体长、左、上、边长（f32），随后是边长×边长的 RGBA。
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn record() {
        use std::io::Write;
        let Ok(path) = std::env::var("FISH_SNAPSHOT") else {
            return;
        };
        let area = Area {
            x: 0.0,
            y: 0.0,
            w: 2560.0,
            h: 1440.0,
            scale: 1.4,
        };
        let (device, queue) = headless();
        let mut renderer = FishRenderer::new(&device);
        let seed = std::env::var("FISH_SEED").map_or(11, |s| s.parse().unwrap());
        let mut fish = Fish::new(area, crate::fish::LENGTH, view(), seed);
        fish.set_variety(variety());
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut cursor = (area.w, area.h);
        for i in 0..20 * 60 {
            let t = i as f32 / 60.0;
            if (14.0..14.4).contains(&t) {
                let (x, y) = fish.position();
                if cursor == (area.w, area.h) && seed != 11 {
                    // 从鱼的正前方来，看它怎么掉头。
                    let (sin, cos) = (fish.pose().yaw as f64).sin_cos();
                    let up = if view() == View::Top { sin } else { 0.0 };
                    cursor = (x + 700.0 * cos, y - 700.0 * up);
                }
                let left = ((14.4 - t) * 60.0).max(1.0) as f64;
                cursor.0 += (x - cursor.0) / left;
                cursor.1 += (y - cursor.1) / left;
            }
            fish.step(&[area], Some(cursor), None, 1.0 / 60.0);
            if i % 2 == 1 {
                continue;
            }
            let (pose, at) = (fish.pose(), fish.on_screen());
            let tile = renderer.draw(&device, &queue, &pose, at);
            let (x, y, size) = (tile.x as f32, tile.y as f32, tile.size as f32);
            let head = [t, pose.yaw, pose.phase, at.2 as f32, x, y, size];
            out.write_all(bytemuck::cast_slice(&head)).unwrap();
            let px = read_back(&device, &queue, renderer.tile_texture(), tile.size);
            out.write_all(&px).unwrap();
        }
    }

    /// 由 FISH_VARIETY 指定花色，写法与设置文件相同。
    pub fn variety() -> crate::fish::Variety {
        let name = std::env::var("FISH_VARIETY").unwrap_or_default();
        let found = crate::fish::Variety::ALL.iter().find(|v| v.1 == name);
        found.map_or(crate::fish::Variety::Kohaku, |v| v.0)
    }

    pub fn view() -> View {
        match std::env::var("FISH_VIEW").as_deref() {
            Ok("top") => View::Top,
            _ => View::Side,
        }
    }

    fn sheet(poses: &[Pose]) {
        let Ok(path) = std::env::var("FISH_SNAPSHOT") else {
            return;
        };
        let (device, queue) = headless();
        let mut fish = FishRenderer::new(&device);
        // 成对比较时用偶数列。
        let cols = if poses.len() > 12 && poses.len().is_multiple_of(2) {
            4
        } else {
            3
        };
        let mut sheet: Vec<u8> = Vec::new();
        // 每种鱼的小图大小不同，按最大的留格子，各自居中。
        let extent = |pose: &Pose| FishRenderer::framing(pose).0;
        let cell = poses.iter().map(extent).fold(0.0, f64::max) * LENGTH;
        let cell = cell.ceil() as usize;
        for (i, pose) in poses.iter().enumerate() {
            let size = fish.draw(&device, &queue, pose, (0.3, 0.7, LENGTH)).size as usize;
            let tile = read_back(&device, &queue, fish.tile_texture(), size as u32);
            let rows = poses.len().div_ceil(cols);
            sheet.resize(cell * cols * cell * rows * 3, 0);
            let inset = (cell - size) / 2;
            for y in 0..cell {
                for x in 0..cell {
                    let at = |v: usize| v.checked_sub(inset).filter(|&v| v < size);
                    let px: &[u8] = match (at(x), at(y)) {
                        (Some(x), Some(y)) => &tile[(y * size + x) * 4..][..4],
                        _ => &[0; 4],
                    };
                    let a = px[3] as f32 / 255.0;
                    let bg = match std::env::var("FISH_BG").as_deref() {
                        Ok("light") => [250.0, 250.0, 250.0],
                        Ok("dark") => [38.0, 42.0, 52.0],
                        _ if i % 2 == 0 => [70.0, 92.0, 110.0],
                        _ => [236.0, 238.0, 240.0],
                    };
                    let at = (((i / cols) * cell + y) * cell * cols + (i % cols) * cell + x) * 3;
                    for c in 0..3 {
                        // 与 composite.wgsl 相同的合成方式。
                        let lin = decode(px[c] as f32 / 255.0);
                        let v = if a > 0.0 {
                            encode((lin / a).min(1.0)) * a * 255.0
                        } else {
                            0.0
                        };
                        sheet[at + c] = (v + bg[c] * (1.0 - a)).round() as u8;
                    }
                }
            }
            let opaque = tile.chunks(4).filter(|p| p[3] > 128).count();
            assert!(opaque > 1000, "姿态 {i} 几乎没有画出东西");
            // 看到体腔内壁（剔除方向错误）时整体会明显发暗。
            let light: usize = tile
                .chunks(4)
                .filter(|p| p[3] == 255)
                .map(|p| p[0] as usize)
                .sum();
            let light = light / tile.chunks(4).filter(|p| p[3] == 255).count();
            let usual = pose.variety == crate::fish::Variety::Kohaku;
            assert!(light > 190 || !usual, "姿态 {i} 偏暗：{light}");
            assert!(!on_border(&tile, size), "姿态 {i} 超出小图");
        }
        let rows = poses.len().div_ceil(cols);
        let mut out = format!("P6\n{} {}\n255\n", cell * cols, cell * rows).into_bytes();
        out.extend(sheet);
        std::fs::write(path, out).unwrap();
    }

    /// 鱼碰到小图边缘就会被切掉。
    pub fn on_border(tile: &[u8], size: usize) -> bool {
        (0..size).any(|k| {
            [k, (size - 1) * size + k, k * size, k * size + size - 1]
                .iter()
                .any(|&j| tile[j * 4 + 3] > 0)
        })
    }

    /// 不带窗口的显卡设备。
    pub fn headless() -> (wgpu::Device, wgpu::Queue) {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12 | wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    fn decode(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn encode(c: f32) -> f32 {
        if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }

    pub fn read_back(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &wgpu::Texture,
        size: u32,
    ) -> Vec<u8> {
        let stride = (size * 4).next_multiple_of(256);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (stride * size) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap();
        data.chunks(stride as usize)
            .flat_map(|row| row[..size as usize * 4].to_vec())
            .collect()
    }
}
