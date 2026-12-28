mod composite;
mod fish;
mod pick;
mod preview;

use std::sync::Arc;

use winit::window::Window;

use crate::fish::{BubbleView, Pose, RippleView};
use crate::food::Pellet;
use composite::{Compositor, Layers, OVERHEAD, Place, Slot, Water};
use fish::{FishRenderer, Placement};
pub use preview::Preview;

const SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub type Error = Box<dyn std::error::Error>;

/// 窗口内的像素矩形：左、上、右、下。允许超出窗口范围。
#[derive(Clone, Copy, Debug, PartialEq)]
struct PixelRect([f32; 4]);

impl PixelRect {
    /// 裁剪到窗口内并向外取整；完全在窗口外时返回 None。
    fn clip(self, w: u32, h: u32) -> Option<wgpu::Rect<u32>> {
        let [l, t, r, b] = self.0;
        let left = l.floor().clamp(0.0, w as f32) as u32;
        let top = t.floor().clamp(0.0, h as f32) as u32;
        let right = r.ceil().clamp(0.0, w as f32) as u32;
        let bottom = b.ceil().clamp(0.0, h as f32) as u32;
        (left < right && top < bottom).then_some(wgpu::Rect {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        })
    }
}

pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    fish: FishRenderer,
    compositor: Compositor,
}

/// 一个覆盖窗口的绘制目标。
pub struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    slot: Slot,
    /// 上一帧画过的区域，下一帧要通知系统一并刷新。
    last: Vec<wgpu::Rect<u32>>,
}

impl Gpu {
    pub fn new(window: Arc<Window>) -> Result<(Self, Target), Error> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12 | wgpu::Backends::METAL;
        // 默认的 HWND 交换链不支持透明。
        desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(desc);
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        log::info!(
            "显卡：{}（{:?}，{:?}）",
            info.name,
            info.backend,
            info.device_type
        );
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                // 鱼图变大时按小块扩容，避免为几 MiB 的临时图追加整块 64 MiB。
                memory_hints: wgpu::MemoryHints::Manual {
                    suballocated_device_memory_block_size: (4 << 20)..(16 << 20),
                },
                ..Default::default()
            }))?;

        let fish = FishRenderer::new(&device);
        let compositor = Compositor::new(&device);

        let gpu = Self {
            instance,
            adapter,
            device,
            queue,
            fish,
            compositor,
        };
        let target = gpu.make_target(surface, &window)?;
        Ok((gpu, target))
    }

    pub fn target(&self, window: Arc<Window>) -> Result<Target, Error> {
        let surface = self.instance.create_surface(window.clone())?;
        self.make_target(surface, &window)
    }

    fn make_target(
        &self,
        surface: wgpu::Surface<'static>,
        window: &Window,
    ) -> Result<Target, Error> {
        let caps = surface.get_capabilities(&self.adapter);
        // Metal 后端把系统实际按预乘处理的模式标为 PostMultiplied。
        let alpha_mode = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
        ]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))
        .ok_or_else(|| format!("显卡不支持透明窗口：{:?}", caps.alpha_modes))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&self.adapter, size.width.max(1), size.height.max(1))
            .ok_or("显卡不支持该窗口")?;
        config.format = SURFACE_FORMAT;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.alpha_mode = alpha_mode;
        surface.configure(&self.device, &config);

        Ok(Target {
            surface,
            config,
            slot: self.compositor.slot(&self.device),
            last: Vec::new(),
        })
    }

    /// 画出鱼和影子图。每帧一次，与显示器数量无关。
    pub fn draw_fish(&mut self, frame: &Frame, grab: bool) -> Placement {
        self.fish
            .pick(&self.device, grab.then_some(frame.pose.variety));
        self.fish
            .draw(&self.device, &self.queue, &frame.pose, frame.on_screen)
    }

    pub fn hit_rows(&mut self) -> &[crate::textmap::Bounds] {
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.fish.hit_rows()
    }

    /// 擦掉窗口上的内容。隐藏窗口前调用，免得再次显示时闪出旧画面。
    pub fn clear(&self, target: &mut Target) {
        let nowhere = Placement {
            x: i32::MIN / 2,
            y: 0,
            size: 1,
        };
        let empty = Frame {
            food: None,
            pose: Pose::STILL,
            on_screen: (0.0, 0.0, 1.0),
            height: 0.0,
            opacity: 0.0,
            bubbles: Vec::new(),
            ripples: Vec::new(),
        };
        self.present(target, (0, 0), &empty, nowhere, None);
    }

    /// 把画面贴到窗口上，origin 是窗口在虚拟桌面上的位置。返回是否真的提交了画面。
    pub fn present(
        &self,
        target: &mut Target,
        origin: (i32, i32),
        frame: &Frame,
        at: Placement,
        rows: Option<(u32, u32)>,
    ) -> bool {
        let size = (target.config.width, target.config.height);
        let scene = frame.layout(size, origin, at);
        if idle(&scene.damage, &target.last) {
            return false;
        }
        use wgpu::CurrentSurfaceTexture as Cst;
        let texture = match target.surface.get_current_texture() {
            Cst::Success(f) | Cst::Suboptimal(f) => f,
            Cst::Timeout | Cst::Occluded => return false,
            other => {
                log::warn!("重建交换链：{other:?}");
                target.surface.configure(&self.device, &target.config);
                return false;
            }
        };
        self.compositor.draw(
            &self.device,
            &self.queue,
            &texture.texture.create_view(&Default::default()),
            &target.slot,
            &scene.place,
            Layers {
                fish: scene.has_fish.then_some(&self.fish),
                water: &scene.water,
                rows,
            },
        );
        let damage = refresh(&mut target.last, scene.damage);
        self.queue.present_with_damage(texture, &damage);
        true
    }
}

/// 这块屏幕上什么都没有，且上一帧也没有残留，就完全不提交。
fn idle(now: &[wgpu::Rect<u32>], last: &[wgpu::Rect<u32>]) -> bool {
    now.is_empty() && last.is_empty()
}

/// 要通知系统刷新的区域：上一帧画过的和这一帧画的。记下这一帧，下一帧用。
fn refresh(last: &mut Vec<wgpu::Rect<u32>>, now: Vec<wgpu::Rect<u32>>) -> Vec<wgpu::Rect<u32>> {
    let before = std::mem::replace(last, now);
    before.into_iter().chain(last.iter().copied()).collect()
}

/// 气泡的区域超过这么多块才合并。
const MANY: usize = 12;

/// 把挨得近的小区域并成一块。合并后多出来的面积有限，不会连成一大片。
fn gather(rects: Vec<wgpu::Rect<u32>>) -> Vec<wgpu::Rect<u32>> {
    if rects.len() <= MANY {
        return rects;
    }
    let area = |r: &wgpu::Rect<u32>| r.w as u64 * r.h as u64;
    let union = |a: &wgpu::Rect<u32>, b: &wgpu::Rect<u32>| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        wgpu::Rect {
            x,
            y,
            w: (a.x + a.w).max(b.x + b.w) - x,
            h: (a.y + a.h).max(b.y + b.h) - y,
        }
    };
    let mut merged: Vec<wgpu::Rect<u32>> = Vec::new();
    for mut rect in rects {
        // 并进一块之后可能又挨上别的，接着并。
        while let Some(i) = merged
            .iter()
            .position(|m| area(&union(m, &rect)) <= (area(m) + area(&rect)) * 3 / 2 + 256)
        {
            rect = union(&merged.swap_remove(i), &rect);
        }
        merged.push(rect);
    }
    merged
}

/// 一帧要画的全部内容，坐标为虚拟桌面物理像素。
pub struct Frame {
    pub pose: Pose,
    /// 中心位置和一个体长的像素数。
    pub on_screen: (f64, f64, f64),
    /// 离背后窗口的远近，0 贴近，1 最远。
    pub height: f32,
    pub opacity: f32,
    pub food: Option<Pellet>,
    pub bubbles: Vec<BubbleView>,
    pub ripples: Vec<RippleView>,
}

/// 换算到某个窗口之后的内容。
struct Scene {
    place: Place,
    has_fish: bool,
    water: Water,
    damage: Vec<wgpu::Rect<u32>>,
}

impl Frame {
    fn layout(&self, (w, h): (u32, u32), origin: (i32, i32), at: Placement) -> Scene {
        let (left, top) = ((at.x - origin.0) as f32, (at.y - origin.1) as f32);
        let size = at.size as f32;
        let length = self.on_screen.2 as f32;
        // 光从左上方来。鱼离窗口越远，影子偏得越开、越淡。
        let (dx, dy) = (0.03 + 0.05 * self.height, 0.06 + 0.09 * self.height);
        let (dx, dy) = ((dx * length).round(), (dy * length).round());
        // 鱼与影子的区域合并成一块。
        let fish = PixelRect([left, top, left + size + dx, top + size + dy]).clip(w, h);

        let mut damage: Vec<_> = fish.into_iter().collect();
        let mut food_xy = [0.0; 2];
        let mut food_radius = 0.0;
        if let Some(p) = self.food {
            let x = (p.x - f64::from(origin.0)) as f32;
            let y = (p.y - f64::from(origin.1)) as f32;
            let r = p.radius + 1.0;
            if let Some(rect) = PixelRect([x - r, y - r, x + r, y + r]).clip(w, h) {
                food_xy = [x, y];
                food_radius = p.radius;
                damage.push(rect);
            }
        }
        let mut water = Water::default();
        let mut popped = Vec::new();
        for b in &self.bubbles {
            let (x, y) = (
                (b.x - origin.0 as f64) as f32,
                (b.y - origin.1 as f64) as f32,
            );
            let r = b.radius + 1.0;
            let alpha = b.alpha * self.opacity;
            if let Some(rect) = PixelRect([x - r, y - r, x + r, y + r]).clip(w, h)
                && alpha > 1.0 / 255.0
            {
                water.bubbles.push([x, y, b.radius, alpha]);
                popped.push(rect);
            }
        }
        damage.extend(gather(popped));
        for r in &self.ripples {
            let (x, y) = (
                (r.x - origin.0 as f64) as f32,
                (r.y - origin.1 as f64) as f32,
            );
            // 从上方看时水面盖在鱼上，要更透，不挡鱼。
            let over = ((r.flat - 0.5) / (OVERHEAD - 0.5)).clamp(0.0, 1.0);
            let alpha = r.alpha * self.opacity * (1.0 - 0.3 * over);
            let (rx, ry) = (r.radius + 1.0, r.radius * r.flat + 1.0);
            let rect = PixelRect([x - rx, y - ry, x + rx, y + ry]).clip(w, h);
            if let Some(rect) = rect.filter(|_| alpha > 1.0 / 255.0) {
                water
                    .ripples
                    .push([x, y, r.radius, r.flat, alpha, r.age, 0.0, 0.0]);
                damage.push(rect);
            }
        }
        Scene {
            place: Place {
                view: [w as f32, h as f32],
                tile: [left, top],
                shadow_offset: [dx, dy],
                shadow_alpha: 0.13 - 0.05 * self.height,
                size,
                opacity: self.opacity,
                food_xy,
                food_radius,
            },
            has_fish: fish.is_some(),
            water,
            damage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn clip_inside_outside_and_partial() {
        let r = |a| PixelRect(a).clip(100, 50);
        assert_eq!(
            r([10.2, 5.0, 20.1, 9.5]),
            Some(wgpu::Rect {
                x: 10,
                y: 5,
                w: 11,
                h: 5
            })
        );
        assert_eq!(
            r([-30.0, -5.0, 8.0, 80.0]),
            Some(wgpu::Rect {
                x: 0,
                y: 0,
                w: 8,
                h: 50
            })
        );
        assert_eq!(r([100.0, 0.0, 120.0, 10.0]), None);
        assert_eq!(r([-20.0, 0.0, 0.0, 10.0]), None);
    }

    #[test]
    fn layout_skips_other_screens() {
        let frame = frame(500.0, 400.0, 360.0);
        let at = Placement {
            x: 212,
            y: 112,
            size: 576,
        };
        let here = frame.layout((1920, 1080), (0, 0), at);
        assert!(here.has_fish && here.water.bubbles.len() == 3 && here.damage.len() == 4);
        let other = frame.layout((1920, 1080), (1920, 0), at);
        assert!(!other.has_fish && other.damage.is_empty());
    }

    fn ripple(x: f64, y: f64, radius: f32, flat: f32) -> RippleView {
        RippleView {
            x,
            y,
            radius,
            flat,
            alpha: 0.8,
            age: 0.3,
        }
    }

    /// 只有水效的一帧，鱼放在屏幕外很远处。
    fn water_only(bubbles: Vec<BubbleView>, ripples: Vec<RippleView>) -> (Frame, Placement) {
        let mut frame = frame(500.0, 400.0, 360.0);
        (frame.bubbles, frame.ripples) = (bubbles, ripples);
        let at = Placement {
            x: -10_000,
            y: 0,
            size: 1,
        };
        (frame, at)
    }

    /// 每个水效的像素范围都落在某一块脏矩形里。
    fn covered(damage: &[wgpu::Rect<u32>], [l, t, r, b]: [f32; 4], (w, h): (u32, u32)) -> bool {
        let Some(want) = PixelRect([l, t, r, b]).clip(w, h) else {
            return true;
        };
        damage.iter().any(|d| {
            d.x <= want.x
                && d.y <= want.y
                && d.x + d.w >= want.x + want.w
                && d.y + d.h >= want.y + want.h
        })
    }

    #[test]
    fn ripples_are_damaged_and_clipped_per_screen() {
        // 横跨两块屏幕的接缝。
        let (frame, at) = water_only(Vec::new(), vec![ripple(1910.0, 500.0, 100.0, 0.3)]);
        for origin in [(0, 0), (1920, 0)] {
            let scene = frame.layout((1920, 1080), origin, at);
            assert_eq!((scene.water.ripples.len(), scene.damage.len()), (1, 1));
            let [x, y, r, flat, ..] = scene.water.ripples[0];
            let pixels = [x - r, y - r * flat, x + r, y + r * flat];
            assert!(covered(&scene.damage, pixels, (1920, 1080)), "{origin:?}");
            assert!(scene.damage[0].w < 120 && scene.damage[0].h < 70);
        }
        let far = frame.layout((1920, 1080), (3840, 0), at);
        assert!(far.water.ripples.is_empty() && far.damage.is_empty());
    }

    #[test]
    fn bubbles_fade_with_the_fish() {
        let bubble = BubbleView {
            x: 500.0,
            y: 500.0,
            radius: 8.0,
            alpha: 0.8,
        };
        let (mut frame, at) = water_only(vec![bubble], Vec::new());
        frame.opacity = 0.25;
        let scene = frame.layout((1920, 1080), (0, 0), at);
        assert_eq!(scene.water.bubbles[0][3], 0.2);
        frame.opacity = 0.0;
        assert!(frame.layout((1920, 1080), (0, 0), at).damage.is_empty());
    }

    #[test]
    fn ripples_fade_with_the_fish_and_cost_nothing_when_absent() {
        let (mut frame, at) = water_only(Vec::new(), vec![ripple(500.0, 500.0, 100.0, 0.3)]);
        let full = frame.layout((1920, 1080), (0, 0), at).water.ripples[0][4];
        frame.opacity = 0.25;
        let faint = frame.layout((1920, 1080), (0, 0), at).water.ripples[0][4];
        assert!((faint - full * 0.25).abs() < 1e-6, "{full} {faint}");
        frame.ripples.clear();
        let none = frame.layout((1920, 1080), (0, 0), at);
        assert!(none.water.ripples.is_empty() && idle(&none.damage, &[]));
        // 从上方看时更透。
        frame.opacity = 1.0;
        frame.ripples = vec![ripple(500.0, 500.0, 100.0, 1.0)];
        let above = frame.layout((1920, 1080), (0, 0), at).water.ripples[0][4];
        assert!(above < full * 0.8, "{above} {full}");
    }

    /// 涟漪播到一半被隐藏：清屏帧要刷新到原来画过的地方，之后不再提交。
    #[test]
    fn hiding_mid_ripple_leaves_nothing_behind() {
        let (frame, at) = water_only(Vec::new(), vec![ripple(500.0, 500.0, 100.0, 0.3)]);
        let shown = frame.layout((1920, 1080), (0, 0), at).damage;
        let mut last = Vec::new();
        refresh(&mut last, shown.clone());
        let (empty, nowhere) = water_only(Vec::new(), Vec::new());
        let cleared = empty.layout((1920, 1080), (0, 0), nowhere).damage;
        assert!(cleared.is_empty() && !idle(&cleared, &last));
        assert_eq!(refresh(&mut last, cleared), shown);
        assert!(idle(&[], &last));
    }

    /// 气泡多时合并脏矩形：一个像素不漏，也不连成一大片。
    #[test]
    fn many_bubbles_share_damage_without_one_huge_rect() {
        let bubbles: Vec<_> = (0..48)
            .map(|i| BubbleView {
                // 两簇相隔很远。
                x: (i % 2) as f64 * 1200.0 + 200.0 + (i % 7) as f64 * 9.0,
                y: 300.0 + (i % 5) as f64 * 14.0,
                radius: 3.0 + (i % 4) as f32 * 2.0,
                alpha: 1.0,
            })
            .collect();
        let (frame, at) = water_only(bubbles, Vec::new());
        let scene = frame.layout((1920, 1080), (0, 0), at);
        assert_eq!(scene.water.bubbles.len(), 48);
        assert!(scene.damage.len() <= 8, "{}", scene.damage.len());
        for [x, y, r, _] in &scene.water.bubbles {
            let pixels = [x - r - 1.0, y - r - 1.0, x + r + 1.0, y + r + 1.0];
            assert!(covered(&scene.damage, pixels, (1920, 1080)));
        }
        assert!(scene.damage.iter().all(|d| d.w < 200 && d.h < 200));
    }

    fn frame(x: f64, y: f64, length: f64) -> Frame {
        let bubble = |dx: f64, dy: f64, r: f64, alpha| BubbleView {
            x: x + dx * length,
            y: y - dy * length,
            radius: (r * length) as f32,
            alpha,
        };
        Frame {
            food: None,
            pose: Pose {
                yaw: 0.25,
                pitch: 0.05,
                roll: 0.0,
                phase: 1.0,
                amplitude: 0.8,
                bend: 0.0,
                pectoral: 0.8,
                tilt: crate::fish::TILT,
                variety: crate::fish::Variety::Kohaku,
                ..Pose::STILL
            },
            on_screen: (x, y, length),
            height: 0.6,
            opacity: 1.0,
            bubbles: vec![
                bubble(0.46, 0.10, 0.018, 1.0),
                bubble(0.44, 0.24, 0.034, 1.0),
                bubble(0.49, 0.36, 0.014, 0.8),
            ],
            ripples: Vec::new(),
        }
    }

    /// 完整画面（影子、鱼、气泡）叠在深浅两种背景上。
    /// 设 FISH_VIEW=top 时看背面。用法：FISH_SNAPSHOT=out.ppm cargo test composed -- --ignored
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn composed() {
        let Ok(path) = std::env::var("FISH_SNAPSHOT") else {
            return;
        };
        let (device, queue) = fish::tests::headless();
        let mut fish = FishRenderer::new(&device);
        let compositor = Compositor::new(&device);
        const N: u32 = 768;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: N,
                height: N,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SURFACE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let mut frame = frame(420.0, 400.0, 360.0);
        frame.pose.variety = fish::tests::variety();
        if fish::tests::view() == crate::fish::View::Top {
            frame.pose.tilt = crate::fish::TILT_TOP;
        }
        let at = fish.draw(&device, &queue, &frame.pose, frame.on_screen);
        let scene = frame.layout((N, N), (0, 0), at);
        compositor.draw(
            &device,
            &queue,
            &texture.create_view(&Default::default()),
            &compositor.slot(&device),
            &scene.place,
            Layers {
                fish: Some(&fish),
                water: &scene.water,
                rows: None,
            },
        );
        let px = fish::tests::read_back(&device, &queue, &texture, N);
        let mut out = format!("P6\n{} {N}\n255\n", N * 2).into_bytes();
        for row in px.chunks(N as usize * 4) {
            for bg in [[250.0, 250.0, 250.0], [38.0, 42.0, 52.0f32]] {
                for p in row.chunks(4) {
                    let a = p[3] as f32 / 255.0;
                    // 纹理通道顺序是 BGRA，颜色已预乘。
                    out.extend(
                        [0, 1, 2].map(|c| (p[2 - c] as f32 + bg[c] * (1.0 - a)).round() as u8),
                    );
                }
            }
        }
        std::fs::write(path, out).unwrap();
    }

    const WATER: u32 = 768;

    /// 只画水效，返回预乘的 BGRA。
    fn paint(
        frame: &Frame,
        at: Placement,
        fish: Option<&FishRenderer>,
        gpu: &Offscreen,
    ) -> Vec<u8> {
        paint_rows(frame, at, fish, gpu, None)
    }

    fn paint_rows(
        frame: &Frame,
        at: Placement,
        fish: Option<&FishRenderer>,
        gpu: &Offscreen,
        rows: Option<(u32, u32)>,
    ) -> Vec<u8> {
        let scene = frame.layout((WATER, WATER), (0, 0), at);
        gpu.compositor.draw(
            &gpu.device,
            &gpu.queue,
            &gpu.texture.create_view(&Default::default()),
            &gpu.compositor.slot(&gpu.device),
            &scene.place,
            Layers {
                fish,
                water: &scene.water,
                rows,
            },
        );
        fish::tests::read_back(&gpu.device, &gpu.queue, &gpu.texture, WATER)
    }

    struct Offscreen {
        device: wgpu::Device,
        queue: wgpu::Queue,
        compositor: Compositor,
        texture: wgpu::Texture,
    }

    impl Offscreen {
        fn new() -> Self {
            let (device, queue) = fish::tests::headless();
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: WATER,
                    height: WATER,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SURFACE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            Self {
                compositor: Compositor::new(&device),
                device,
                queue,
                texture,
            }
        }
    }

    const BACKGROUNDS: [[f32; 3]; 2] = [[250.0, 250.0, 250.0], [38.0, 42.0, 52.0]];

    #[test]
    fn swallowed_food_leaves_one_last_damage_rect() {
        let (mut f, at) = water_only(vec![], vec![]);
        f.food = Some(Pellet {
            x: -64.0,
            y: 18.0,
            radius: 4.0,
        });
        let layout = |f: &Frame| f.layout((1920, 1080), (-1920, 0), at);
        assert!(f.layout((1920, 1080), (0, 0), at).damage.is_empty());
        let scene = layout(&f);
        assert_eq!(scene.place.food_xy, [1856.0, 18.0]);
        assert_eq!(scene.place.food_radius, 4.0);
        assert_eq!(scene.damage.len(), 1);
        let mut last = scene.damage.clone();
        f.food = None;
        let gone = layout(&f);
        assert_eq!(gone.place.food_radius, 0.0);
        assert_eq!(refresh(&mut last, gone.damage), scene.damage);
        assert!(idle(&last, &layout(&f).damage));
    }

    #[test]
    #[ignore = "需要显卡"]
    fn food_and_water_follow_desktop_opacity() {
        let gpu = Offscreen::new();
        let (mut f, at) = water_only(
            vec![BubbleView {
                x: 260.0,
                y: 130.0,
                alpha: 1.0,
                radius: 15.0,
            }],
            vec![ripple(450.0, 130.0, 60.0, 1.0)],
        );
        f.food = Some(Pellet {
            x: 100.0,
            y: 130.0,
            radius: 7.0,
        });
        let original = paint(&f, at, None, &gpu);
        let pixels = original.as_chunks::<4>().0;
        let center = pixels[130 * WATER as usize + 100];
        assert!(center[2] > center[1] && center[1] > center[0] && center[3] == 255);
        for opacity in crate::settings::Settings::OPACITIES {
            f.opacity = f32::from(opacity) / 100.0;
            let current = paint(&f, at, None, &gpu);
            for (before, after) in pixels.iter().zip(current.as_chunks::<4>().0) {
                let expected = (f32::from(before[3]) * f.opacity).round() as u8;
                assert!(after[3].abs_diff(expected) <= 1);
            }
        }
        f.food = None;
        let eaten = paint(&f, at, None, &gpu);
        assert_eq!(eaten.as_chunks::<4>().0[130 * WATER as usize + 100], [0; 4]);
    }

    /// 让鱼、影子和水效都跨过边线，再与未裁剪的同一帧逐像素比较。
    #[test]
    #[ignore = "需要显卡"]
    fn desktop_band_clips_all_layers_and_opacity_reaches_the_water() {
        let gpu = Offscreen::new();
        let mut renderer = FishRenderer::new(&gpu.device);
        for (y, flat, rows) in [(256.0, 0.3, (0, 256)), (512.0, 1.0, (512, WATER))] {
            let mut f = frame(384.0, y, 220.0);
            f.bubbles[0].y = y;
            f.ripples.push(ripple(190.0, y, 90.0, flat));
            let at = renderer.draw(&gpu.device, &gpu.queue, &f.pose, f.on_screen);
            for opacity in crate::settings::Settings::OPACITIES {
                let s = crate::settings::Settings {
                    opacity,
                    ..Default::default()
                };
                f.opacity = s.alpha();
                let all = paint(&f, at, Some(&renderer), &gpu);
                let part = paint_rows(&f, at, Some(&renderer), &gpu, Some(rows));
                let mut kept = 0;
                let mut clipped = 0;
                let (all, part) = (all.as_chunks::<4>().0, part.as_chunks::<4>().0);
                for (i, (before, after)) in all.iter().zip(part).enumerate() {
                    if (rows.0..rows.1).contains(&(i as u32 / WATER)) {
                        assert_eq!(before, after);
                        kept += usize::from(after[3] > 0);
                    } else {
                        assert_eq!(after, &[0; 4]);
                        clipped += usize::from(before[3] > 0);
                    }
                }
                assert!(kept > 0 && clipped > 0);
                let alpha = all.iter().map(|p| p[3]).max().unwrap();
                println!(
                    "rows={rows:?}, opacity={opacity}, max={alpha}, kept={kept}, clipped={clipped}"
                );
                let scene = f.layout((WATER, WATER), (0, 0), at);
                assert_eq!(scene.place.opacity, s.alpha());
                assert_eq!(scene.water.bubbles[0][3], f.bubbles[0].alpha * s.alpha());
                assert_eq!(
                    scene.water.ripples[0][4],
                    0.8 * s.alpha() * if flat == 1.0 { 0.7 } else { 1.0 }
                );
            }
        }
    }

    /// 叠到底色上，返回 RGB。
    fn over(bgra: &[u8], bg: [f32; 3]) -> Vec<[u8; 3]> {
        bgra.chunks(4)
            .map(|p| {
                let a = p[3] as f32 / 255.0;
                [0, 1, 2].map(|c| (p[2 - c] as f32 + bg[c] * (1.0 - a)).round().min(255.0) as u8)
            })
            .collect()
    }

    /// 水效在深浅两种底色上都看得见、不刺眼、不溢成纯白。
    /// 指标：与底色相差（三个通道里最大的）至少 12 级的像素不少于半径的两倍，最大相差不低于 30 级；
    /// 涟漪的最大相差另外不超过 150 级。气泡上有一个很小的高光点，不设上限。
    #[test]
    #[ignore = "需要显卡"]
    fn water_is_visible_but_restrained() {
        let gpu = Offscreen::new();
        let measure = |what: &str, frame: (Frame, Placement), size: f32, limit: f32| {
            let px = paint(&frame.0, frame.1, None, &gpu);
            for bg in BACKGROUNDS {
                let out = over(&px, bg);
                let diff = |p: &[u8; 3]| {
                    (0..3)
                        .map(|c| (p[c] as f32 - bg[c]).abs())
                        .fold(0.0, f32::max)
                };
                let seen = out.iter().filter(|p| diff(p) >= 12.0).count();
                let peak = out.iter().map(diff).fold(0.0, f32::max);
                let painted = px.chunks(4).filter(|p| p[3] > 0).count();
                let white = out.iter().filter(|p| **p == [255; 3]).count();
                let white = white as f32 / painted.max(1) as f32;
                println!(
                    "{what} 底色 {}: 可见 {seen} 峰值 {peak} 纯白 {:.3}%",
                    bg[0],
                    white * 100.0
                );
                assert!(seen as f32 >= 2.0 * size, "{what} {seen}");
                assert!((30.0..=limit).contains(&peak), "{what} {peak}");
                assert!(white < 0.005, "{what} {white}");
            }
        };
        for flat in [0.28, 0.95] {
            for (age, radius, alpha) in [(0.15, 110.0, 0.80), (0.45, 210.0, 0.45)] {
                let mut r = ripple(384.0, 384.0, radius, flat);
                (r.age, r.alpha) = (age, alpha);
                measure(
                    &format!("涟漪 扁度 {flat} 进度 {age}"),
                    water_only(Vec::new(), vec![r]),
                    radius,
                    150.0,
                );
            }
        }
        let bubbles = [(0.0, 0.0, 12.0), (40.0, -30.0, 7.0), (-25.0, -50.0, 4.0)]
            .map(|(x, y, radius)| BubbleView {
                x: 384.0 + x,
                y: 384.0 + y,
                radius,
                alpha: 1.0,
            })
            .to_vec();
        measure("气泡", water_only(bubbles, Vec::new()), 23.0, 255.0);
    }

    /// 鱼、气泡和几个不同时刻的涟漪，观侧观背各一行，左浅右深。
    /// 用法：FISH_SNAPSHOT=out.ppm cargo test water_sheet -- --ignored
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn water_sheet() {
        let Ok(path) = std::env::var("FISH_SNAPSHOT") else {
            return;
        };
        let gpu = Offscreen::new();
        let mut renderer = FishRenderer::new(&gpu.device);
        let mut rows = Vec::new();
        for (tilt, flat) in [(crate::fish::TILT, 0.30), (crate::fish::TILT_TOP, 0.94)] {
            let mut frame = frame(330.0, 420.0, 300.0);
            frame.pose.tilt = tilt;
            frame.pose.variety = fish::tests::variety();
            let at = renderer.draw(&gpu.device, &gpu.queue, &frame.pose, frame.on_screen);
            frame.ripples = [
                (500.0, 370.0, 120.0, 0.15, 0.80),
                (200.0, 620.0, 130.0, 0.40, 0.50),
                (560.0, 640.0, 160.0, 0.65, 0.25),
                (170.0, 150.0, 60.0, 0.05, 0.55),
            ]
            .map(|(x, y, radius, age, alpha)| RippleView {
                age,
                alpha,
                ..ripple(x, y, radius, flat)
            })
            .to_vec();
            let px = paint(&frame, at, Some(&renderer), &gpu);
            rows.push(BACKGROUNDS.map(|bg| over(&px, bg)));
        }
        let n = WATER as usize;
        let mut out = format!("P6\n{} {}\n255\n", n * 2, n * 2).into_bytes();
        for row in &rows {
            for y in 0..n {
                for side in row {
                    out.extend(side[y * n..(y + 1) * n].iter().flatten());
                }
            }
        }
        std::fs::write(path, out).unwrap();
    }

    /// 一大片空水面，鱼怎么演都碰不到边。
    const POND: crate::fish::Area = crate::fish::Area {
        x: 0.0,
        y: 0.0,
        w: 6000.0,
        h: 4000.0,
        scale: 1.0,
    };

    /// 镜头不动，对着 home 附近，画面边长合三个体长。
    fn close_up(f: &crate::fish::Fish, (home_x, home_y): (f64, f64)) -> Frame {
        let zoom = WATER as f64 / (3.0 * f.length());
        let place = |x: f64, y: f64| {
            let half = WATER as f64 / 2.0;
            (half + (x - home_x) * zoom, half + (y - home_y) * zoom)
        };
        let (x, y, length) = f.on_screen();
        let (x, y) = place(x, y);
        let bubble = |b: BubbleView| {
            let (x, y) = place(b.x, b.y);
            let radius = b.radius * zoom as f32;
            BubbleView { x, y, radius, ..b }
        };
        let ripple = |r: RippleView| {
            let (x, y) = place(r.x, r.y);
            let radius = r.radius * zoom as f32;
            RippleView { x, y, radius, ..r }
        };
        Frame {
            food: None,
            pose: f.pose(),
            on_screen: (x, y, length * zoom),
            height: f.height(),
            opacity: 1.0,
            bubbles: f.bubbles().map(bubble).collect(),
            ripples: f.ripples().map(ripple).collect(),
        }
    }

    /// 七个动作各一行，一次真实表演里的六个时刻，镜头不动。单数列浅底，双数列深底。
    /// 用 FISH_VARIETY 和 FISH_VIEW 选鱼和视角。
    /// 用法：FISH_SNAPSHOT=out.ppm cargo test performances -- --ignored
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn performances() {
        use crate::fish::{Action, Fish};
        let Ok(path) = std::env::var("FISH_SNAPSHOT") else {
            return;
        };
        const DT: f32 = 1.0 / 60.0;
        const MOMENTS: [f32; 6] = [0.12, 0.30, 0.46, 0.60, 0.78, 0.93];
        let gpu = Offscreen::new();
        let mut renderer = FishRenderer::new(&gpu.device);
        let n = WATER as usize / 2;
        let mut out = format!("P6\n{} {}\n255\n", n * 6, n * Action::COUNT).into_bytes();
        let area = POND;
        for (action, _, name) in Action::ALL {
            let start = || {
                let mut f = Fish::new(area, crate::fish::LENGTH, fish::tests::view(), 21);
                f.set_variety(fish::tests::variety());
                (0..90).for_each(|_| f.step(&[area], None, None, DT));
                f.play(action, false);
                f.step(&[area], None, None, DT);
                f
            };
            let mut f = start();
            let mut frames = 0;
            while f.playing().is_some() {
                f.step(&[area], None, None, DT);
                frames += 1;
            }
            println!("{name} {:.1} 秒", frames as f32 * DT);
            let mut f = start();
            let home = f.position();
            let mut row = Vec::new();
            for i in 0..frames {
                f.step(&[area], None, None, DT);
                let Some(k) = MOMENTS
                    .iter()
                    .position(|m| (m * frames as f32) as usize == i)
                else {
                    continue;
                };
                let frame = close_up(&f, home);
                let at = renderer.draw(&gpu.device, &gpu.queue, &frame.pose, frame.on_screen);
                let px = paint(&frame, at, Some(&renderer), &gpu);
                row.push(over(&px, BACKGROUNDS[k % 2]));
            }
            assert_eq!(row.len(), MOMENTS.len(), "{name}");
            for y in 0..n {
                for tile in &row {
                    let at = |x: usize| tile[y * 2 * WATER as usize + x * 2];
                    out.extend((0..n).flat_map(at));
                }
            }
        }
        std::fs::write(path, out).unwrap();
    }

    /// 从背上看，一帧画面里量得到的几项。
    struct Glance {
        /// 鱼身盖住的像素各有多亮（0..1），从亮到暗。
        body: Vec<f32>,
        /// 离得远近不同，轮廓按这个倍数换算到同样的距离。
        near: f32,
        /// 水效改变了多少像素：在浅底和深底上都要看得见，取少的那个。
        water: f32,
    }

    fn glance(
        f: &crate::fish::Fish,
        home: (f64, f64),
        gpu: &Offscreen,
        draw: &mut FishRenderer,
    ) -> Glance {
        let frame = close_up(f, home);
        let at = draw.draw(&gpu.device, &gpu.queue, &frame.pose, frame.on_screen);
        let tile = fish::tests::read_back(&gpu.device, &gpu.queue, draw.tile_texture(), at.size);
        assert!(!fish::tests::on_border(&tile, at.size as usize), "裁边");
        let mut light: Vec<f32> = tile
            .chunks(4)
            .filter(|p| p[3] >= 128)
            .map(|p| p[..3].iter().map(|&c| c as f32 / 765.0).sum())
            .collect();
        light.sort_by(|a, b| b.total_cmp(a));
        let wet = frame.bubbles.len() + frame.ripples.len() > 0;
        let water = if wet {
            let full = paint(&frame, at, Some(draw), gpu);
            let dry = Frame {
                bubbles: Vec::new(),
                ripples: Vec::new(),
                ..frame
            };
            let dry = paint(&dry, at, Some(draw), gpu);
            let changed = |bg| {
                let pairs = over(&full, bg).into_iter().zip(over(&dry, bg));
                let seen = |(a, b): &([u8; 3], [u8; 3])| (0..3).any(|c| a[c].abs_diff(b[c]) >= 12);
                pairs.filter(seen).count()
            };
            BACKGROUNDS.map(changed).into_iter().min().unwrap_or(0)
        } else {
            0
        };
        Glance {
            body: light,
            near: 1.0,
            water: water as f32,
        }
    }

    /// 从背上看，每个动作的轮廓、高光、水效或转向至少有一项与巡游相差 15% 以上。
    /// 都从渲染出来的像素里量，对照是同一条鱼不做动作、接着巡游。
    #[test]
    #[ignore = "需要显卡；加 --release 约 3 分钟，否则要 20 分钟"]
    fn actions_show_from_above() {
        use crate::fish::{Action, Fish, LENGTH, Variety, View};
        const DT: f32 = 1.0 / 60.0;
        // 每隔几帧看一眼，持续几眼（0.2 秒）才算看见。
        const EVERY: usize = 5;
        const LASTING: usize = 3;
        let gpu = Offscreen::new();
        let mut draw = FishRenderer::new(&gpu.device);
        let mut failed = Vec::new();
        for (variety, _, kind) in Variety::ALL {
            for (action, _, name) in Action::ALL {
                let mut worst = [f32::MAX; 5];
                for seed in [6, 21] {
                    let start = || {
                        let mut f = Fish::new(POND, LENGTH, View::Top, seed);
                        f.set_variety(variety);
                        (0..90).for_each(|_| f.step(&[POND], None, None, DT));
                        f
                    };
                    let mut watch = |f: &mut Fish, frames: usize, playing: bool| {
                        let home = f.position();
                        let mut seen = Vec::new();
                        let (mut heading, mut turns) = (f.pose().yaw, vec![0f32]);
                        for i in 0..frames {
                            f.step(&[POND], None, None, DT);
                            if playing && f.playing().is_none() {
                                break;
                            }
                            let yaw = f.pose().yaw;
                            let turned = (yaw - heading + 3.0 * PI).rem_euclid(2.0 * PI) - PI;
                            turns.push(turns[turns.len() - 1] + turned);
                            heading = yaw;
                            if i % EVERY == 0 {
                                let mut now = glance(f, home, &gpu, &mut draw);
                                if !playing {
                                    // 巡游时忽远忽近，不算轮廓的变化。
                                    now.near = (f.length() / f.on_screen().2).powi(2) as f32;
                                }
                                seen.push(now);
                            }
                        }
                        let most = turns.iter().fold(f32::MIN, |a, &b| a.max(b));
                        let least = turns.iter().fold(f32::MAX, |a, &b| a.min(b));
                        (seen, (most - least) / (2.0 * PI))
                    };
                    let mut f = start();
                    let near = (f.on_screen().2 / f.length()).powi(2) as f32;
                    let (plain, wander) = watch(&mut f, 60 * 5, false);
                    let mut f = start();
                    f.play(action, false);
                    let (acted, turned) = watch(&mut f, 60 * 20, true);
                    let range = |key: fn(&Glance) -> f32| {
                        let all = plain.iter().map(key);
                        (
                            all.clone().fold(f32::MAX, f32::min),
                            all.fold(0.0, f32::max),
                        )
                    };
                    // 超出巡游时的上下限多少才算数。
                    let lasting = |mut change: Vec<f32>| {
                        change.sort_by(|a, b| b.total_cmp(a));
                        change[LASTING - 1]
                    };
                    let beyond =
                        |(low, high): (f32, f32), now: f32| (now / high - 1.0).max(1.0 - now / low);
                    let body = range(|g| g.body.len() as f32 * g.near);
                    // 巡游时难得这么亮。
                    let bright = range(|g| g.body[g.body.len() / 50]).1;
                    let shine = move |g: &Glance| g.body.partition_point(|&c| c > bright) as f32;
                    let gloss = plain.iter().map(shine).fold(0.0, f32::max);
                    let wet = range(|g| g.water).1;
                    let usual = (body.0 + body.1) / 2.0 * near;
                    let change = [
                        lasting(
                            acted
                                .iter()
                                .map(|g| beyond(body, g.body.len() as f32 / near))
                                .collect(),
                        ),
                        lasting(acted.iter().map(|g| (shine(g) - gloss) / usual).collect()),
                        lasting(acted.iter().map(|g| (g.water - wet) / usual).collect()),
                        (turned - wander).max(0.0),
                    ];
                    let best = change.into_iter().fold(0.0, f32::max);
                    for (w, v) in worst.iter_mut().zip(change.into_iter().chain([best])) {
                        *w = w.min(v);
                    }
                }
                let [body, shine, water, turned, best] = worst;
                println!(
                    "{kind} {name}：轮廓 {body:.2} 高光 {shine:.2} 水效 {water:.2} 转向 {turned:.2} 最明显 {best:.2}"
                );
                if best < 0.15 {
                    failed.push(format!("{kind} {name} {best:.2}"));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    struct Picture<'a> {
        width: usize,
        bgra: &'a [u8],
    }

    impl crate::textmap::Rows for Picture<'_> {
        fn rows(&mut self, y: i32, height: i32) -> Option<&[u8]> {
            let row = self.width * 4;
            self.bgra.get(y as usize * row..(y + height) as usize * row)
        }
    }

    /// 在一张静止的桌面图片上演示 48 秒：游入、绕开文字、受惊逃开、变大、变小。
    /// 游动、读屏分析和绘制都是正式代码，只有桌面和光标是假的。需要 ffmpeg。
    /// 设 FISH_VIEW=top 时演示观背，否则为观侧。
    /// 用法：FISH_BACKDROP=桌面.ppm FISH_SNAPSHOT=out.mp4 cargo test --release demo -- --ignored
    #[test]
    #[ignore = "需要显卡和 ffmpeg，用于人工查看"]
    fn demo() {
        use crate::fish::{Area, Fish};
        use crate::textmap::TextMap;
        use std::io::Write;
        let (Ok(back), Ok(path)) = (
            std::env::var("FISH_BACKDROP"),
            std::env::var("FISH_SNAPSHOT"),
        ) else {
            return;
        };
        let view = fish::tests::view();
        const W: usize = 1920;
        const H: usize = 1080;
        let file = std::fs::read(back).unwrap();
        let desk = &file[file.len() - W * H * 3..];
        let bgra: Vec<u8> = desk
            .chunks(3)
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect();
        let bounds = [0, 0, W as i32, H as i32];
        let map = TextMap::scan(
            bounds,
            1.0,
            [0; 4],
            None,
            &mut Picture {
                width: W,
                bgra: &bgra,
            },
        );
        assert!(map.is_some());

        let (device, queue) = fish::tests::headless();
        let mut renderer = FishRenderer::new(&device);
        let compositor = Compositor::new(&device);
        let slot = compositor.slot(&device);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: W as u32,
                height: W as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SURFACE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let mut ffmpeg = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
            ])
            .args(["-s", "1920x1080", "-r", "30", "-i", "-"])
            .args([
                "-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p", &path,
            ])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();

        let area = Area {
            x: 0.0,
            y: 0.0,
            w: W as f64,
            h: H as f64,
            scale: 1.0,
        };
        let mut f = Fish::new(area, crate::fish::LENGTH, view, 11);
        f.enter(area);
        let mut cursor = (1500.0, 900.0);
        for i in 0..48 * 60 {
            let t = i as f64 / 60.0;
            if (14.0..14.4).contains(&t) {
                // 光标快速扫向鱼。
                let (x, y) = f.position();
                let left = (14.4 - t) * 60.0;
                cursor.0 += (x - cursor.0) / left.max(1.0);
                cursor.1 += (y - cursor.1) / left.max(1.0);
            }
            match i {
                1680 => f.set_length(450.0),
                2280 => f.set_length(72.0),
                _ => {}
            }
            f.step(&[area], Some(cursor), map.as_ref(), 1.0 / 60.0);
            if i % 2 == 1 {
                continue;
            }
            let frame = Frame {
                food: None,
                pose: f.pose(),
                on_screen: f.on_screen(),
                height: f.height(),
                opacity: f.opacity(),
                bubbles: f.bubbles().collect(),
                ripples: f.ripples().collect(),
            };
            let at = renderer.draw(&device, &queue, &frame.pose, frame.on_screen);
            let scene = frame.layout((W as u32, W as u32), (0, 0), at);
            compositor.draw(
                &device,
                &queue,
                &texture.create_view(&Default::default()),
                &slot,
                &scene.place,
                Layers {
                    fish: scene.has_fish.then_some(&renderer),
                    water: &scene.water,
                    rows: None,
                },
            );
            let px = fish::tests::read_back(&device, &queue, &texture, W as u32);
            let mut out = desk.to_vec();
            for (o, p) in out
                .chunks_mut(3)
                .zip(px.chunks(4))
                .filter(|(_, p)| p[3] > 0)
            {
                for c in 0..3 {
                    let v = p[2 - c] as u32 + o[c] as u32 * (255 - p[3] as u32) / 255;
                    o[c] = v.min(255) as u8;
                }
            }
            // 简单的箭头光标。
            for y in 0..18usize {
                for x in 0..=y * 2 / 3 {
                    let edge = x == 0 || x == y * 2 / 3 || y == 17;
                    let (px, py) = (cursor.0 as usize + x, cursor.1 as usize + y);
                    if px < W && py < H {
                        out[(py * W + px) * 3..][..3].fill(if edge { 0 } else { 255 });
                    }
                }
            }
            ffmpeg.stdin.as_mut().unwrap().write_all(&out).unwrap();
        }
        drop(ffmpeg.stdin.take());
        assert!(ffmpeg.wait().unwrap().success());
    }
}
