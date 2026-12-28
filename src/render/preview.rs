//! 设置窗口里的预览：一条真的在游的鱼，和桌面上同一套仿真和渲染；另有品种和动作的缩略图。
//!
//! “转着看”时镜头跟着鱼；“逗一逗”时镜头固定在一个和预览区一样大的小水池上。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use super::composite::{Compositor, Layers, Slot};
use super::fish::{FishRenderer, bounds};
use super::{Frame, Gpu, SURFACE_FORMAT};
use crate::fish::{
    Action, Area, BubbleView, Fish, Pose, RippleView, Routine, TILT, TILT_TOP, Touch, Variety, View,
};
use crate::settings::Settings;
use crate::stage::{ACTION_THUMBS, Mode, Picture, Show, Sizes, Stage, Status, THUMBS, Wanted};

/// 供鱼游动的虚拟水域（逻辑像素），够宽，不会总在掉头。
const POND: (f64, f64) = (3600.0, 1800.0);
/// “逗一逗”时预览区宽约合几个体长。
const TEASE_WIDTH: f64 = 5.5;
/// 两种模式之间镜头过渡的时间（秒）。
const BLEND_TIME: f32 = 0.6;

/// 镜头：`focus` 这一点画在预览区正中。
#[derive(Clone, Copy)]
struct Camera {
    focus: (f64, f64),
    zoom: f64,
    /// 预览区中心。
    middle: (f64, f64),
}

impl Camera {
    fn screen(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.middle.0 + (x - self.focus.0) * self.zoom,
            self.middle.1 + (y - self.focus.1) * self.zoom,
        )
    }

    fn world(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.focus.0 + (x - self.middle.0) / self.zoom,
            self.focus.1 + (y - self.middle.1) / self.zoom,
        )
    }
}

pub struct Preview {
    stage: Weak<Stage>,
    fish: Fish,
    renderer: FishRenderer,
    /// 缩略图画完就释放。
    thumbs: Option<FishRenderer>,
    sizes: Sizes,
    view: View,
    variety: Variety,
    /// 处理过的最后一次点播。
    serial: u32,
    mode: Mode,
    /// 镜头从“逗一逗”到“转着看”过渡到哪了，0..1。
    blend: f32,
    /// “逗一逗”小水池的中心，换到这个模式时定在鱼身上，鱼因此不会跳。
    anchor: (f64, f64),
    /// “转着看”大水域的中心。
    sea: (f64, f64),
    /// 已经告诉鱼的开关。
    rules: Option<(Routine, Touch)>,
    main: Shot,
    thumb: Shot,
    /// 还要画的缩略图，每帧画一张，免得桌面上的鱼卡顿。
    queue: Vec<usize>,
    drawing: usize,
    thumb_next: bool,
}

impl Preview {
    pub fn new(gpu: &Gpu, stage: Weak<Stage>, settings: &Settings) -> Self {
        let sizes = stage.upgrade().map(|s| s.sizes()).unwrap_or_default();
        let scale = sizes.scale.max(0.5);
        let sea = (POND.0 * scale / 2.0, POND.1 * scale / 2.0);
        let area = pond(sizes, sea);
        let mut fish = Fish::new(area, settings.length, settings.view, 11);
        fish.set_variety(settings.variety);
        // 从水域的一头游进来，刚打开时总是稳稳地往前游。
        fish.enter(area);
        Self {
            stage,
            fish,
            renderer: gpu.fish.another(&gpu.device, sizes.main),
            thumbs: None,
            sizes,
            view: settings.view,
            variety: settings.variety,
            serial: 0,
            mode: Mode::Look,
            blend: 1.0,
            anchor: sea,
            sea,
            rules: None,
            main: Shot::new(gpu, sizes.main),
            thumb: Shot::new(gpu, sizes.portrait),
            queue: all(),
            drawing: 0,
            thumb_next: false,
        }
    }

    pub fn set_habits(&mut self, preferred: Option<Action>, night: f32) {
        self.fish.set_habits(preferred, night);
    }

    /// 画下一帧。窗口已经关闭时返回 false。
    pub fn draw(&mut self, gpu: &Gpu, settings: &Settings, dt: f32) -> bool {
        let Some(stage) = self.stage.upgrade() else {
            return false;
        };
        let sizes = stage.sizes();
        if sizes != self.sizes {
            self.sizes = sizes;
            self.main = Shot::new(gpu, sizes.main);
            self.thumb = Shot::new(gpu, sizes.portrait);
            self.queue = all();
        }
        if settings.view != self.view {
            self.view = settings.view;
            self.queue = all();
        }
        if settings.variety != self.variety {
            self.variety = settings.variety;
            // 动作缩略图画的是当前这种鱼。
            self.queue.retain(|&i| i < ACTION_THUMBS);
            self.queue.splice(0..0, (ACTION_THUMBS..THUMBS).rev());
        }
        if let Err(e) = gpu.device.poll(wgpu::PollType::Poll) {
            log::warn!("预览画面取不回来：{e}");
        }
        self.swim(&stage, settings, dt);
        let turn = stage.turn(dt);
        if let Some(picture) = self.main.finish(Some(&stage)) {
            stage.show(picture);
        }
        if let Some(picture) = self.thumb.finish(None) {
            stage.show_thumb(self.drawing, picture);
        }
        // 两张图的绘制、合成和读回只提交一次，读回仍各自异步完成。
        if self.main.busy && (self.thumb.busy || self.queue.is_empty()) {
            return true;
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        // 软件设备交替画主图和缩略图。若一张还在读回，另一张不用等它。
        let thumb_ready = !self.thumb.busy && !self.queue.is_empty();
        let main = !(self.main.busy || self.thumb_next && thumb_ready);
        self.thumb_next = main && !self.queue.is_empty() && self.renderer.software();
        if main {
            let (mut frame, zoom) = self.picture(turn);
            frame.opacity = settings.alpha();
            let grab =
                self.mode == Mode::Tease && self.rules.is_some_and(|(_, touch)| touch.can_grab());
            self.renderer
                .pick(&gpu.device, grab.then_some(self.variety));
            self.main
                .encode(gpu, &mut enc, &mut self.renderer, &frame, zoom);
        }
        if !self.thumb.busy && !self.thumb_next {
            if let Some(index) = self.queue.pop() {
                self.drawing = index;
                let size = if index < ACTION_THUMBS {
                    sizes.portrait
                } else {
                    sizes.thumb
                };
                if self.thumb.size != size {
                    self.thumb = Shot::new(gpu, size);
                }
                let frame = thumbnail(index, self.variety, self.view, size);
                let renderer = self
                    .thumbs
                    .get_or_insert_with(|| self.renderer.for_thumbnails(&gpu.device));
                self.thumb.encode(gpu, &mut enc, renderer, &frame, 1.0);
            } else {
                self.thumbs = None;
            }
        }
        gpu.queue.submit([enc.finish()]);
        true
    }

    /// 按窗口里的要求让鱼游一步。
    fn swim(&mut self, stage: &Stage, settings: &Settings, dt: f32) {
        let wanted = stage.wanted();
        self.fish.set_length(settings.length);
        self.fish.set_view(settings.view);
        self.fish.set_variety(settings.variety);
        if wanted.mode != self.mode {
            self.mode = wanted.mode;
            match self.mode {
                Mode::Tease => {
                    self.anchor = self.fish.position();
                    // 点播时鱼专心做动作，不理光标。
                    self.fish.stop();
                }
                Mode::Look => {
                    self.sea = self.fish.position();
                    // 逗着玩之前在循环演示的，回来接着演。
                    if let Show::Act(action, true) = wanted.show
                        && wanted.serial == self.serial
                    {
                        self.fish.play(action, true);
                    }
                }
            }
        }
        self.obey(wanted, settings);
        let to = (self.mode == Mode::Look) as u8 as f32;
        let step = dt / BLEND_TIME;
        self.blend += (to - self.blend).clamp(-step, step);
        // 按下时只认预览画面里的鱼。空白处起拖，即使随后扫过鱼身也不会抓住它。
        let mut press = stage.sample_press().filter(|p| {
            let (x, y) = (p.from.0 as i32, p.from.1 as i32);
            !p.fresh
                || self
                    .renderer
                    .hit_rows()
                    .iter()
                    .any(|&[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y))
        });
        let (cursor, zoom) = if wanted.cursor.is_some() || press.is_some() {
            let pose = self.fish.pose();
            let camera = self.camera(&pose);
            if let Some(p) = &mut press {
                p.from = camera.world(p.from);
                p.at = camera.world(p.at);
            }
            (wanted.cursor.map(|at| camera.world(at)), camera.zoom)
        } else {
            (None, 1.0)
        };
        self.fish
            .step_at_zoom(&[self.water()], cursor, None, dt, zoom, press);
        stage.report(Status {
            playing: self.fish.playing(),
            mood: self.fish.mood(),
            held: self.fish.held(),
        });
    }

    /// 预览默认跟随互动开关，只有用户主动试玩时才在预览区单独开启。
    fn obey(&mut self, wanted: Wanted, settings: &Settings) {
        let routine = Routine {
            on: wanted.show == Show::Random && settings.routine.pool.contains(&true),
            ..settings.routine
        };
        let touch = Touch {
            on: settings.touch.on || wanted.trial,
            ..settings.touch
        };
        if self.rules != Some((routine, touch)) {
            self.rules = Some((routine, touch));
            self.fish.set_routine(routine);
            self.fish.set_touch(touch);
        }
        if wanted.serial != self.serial {
            self.serial = wanted.serial;
            match wanted.show {
                // 逗着玩时只做一遍，做完接着理人。
                Show::Act(action, looped) => {
                    self.fish.play(action, looped && self.mode == Mode::Look);
                }
                Show::Random if routine.on => self.fish.preview_random(self.water()),
                Show::Swim | Show::Random => self.fish.stop(),
            }
        }
    }

    fn water(&self) -> Area {
        match self.mode {
            Mode::Look => pond(self.sizes, self.sea),
            Mode::Tease => {
                let zoom = tease_zoom(self.sizes.main.0, self.fish.length());
                let (w, h) = (self.sizes.main.0 as f64, self.sizes.main.1 as f64);
                around(self.anchor, (w / zoom, h / zoom), self.sizes.scale.max(0.5))
            }
        }
    }

    /// 镜头跟鱼的程度，两头慢中间快。
    fn following(&self) -> f64 {
        let t = self.blend as f64;
        t * t * (3.0 - 2.0 * t)
    }

    fn camera(&self, pose: &Pose) -> Camera {
        let (w, h) = (
            self.sizes.main.0.max(1) as f64,
            self.sizes.main.1.max(1) as f64,
        );
        let tease = tease_zoom(self.sizes.main.0, self.fish.length());
        let middle = (w / 2.0, h / 2.0);
        if self.blend == 0.0 {
            return Camera {
                focus: self.anchor,
                zoom: tease,
                middle,
            };
        }
        let (x, y, length) = self.fish.on_screen();
        let form = pose.variety.form();
        // 随实际视角转向窄边。通常保持原大，展鳍、抬头和拖转放不下时再退远。
        let top = ((pose.tilt - TILT) / (TILT_TOP - TILT)).clamp(0.0, 1.0) as f64;
        let room = w + (w.min(h) - w) * top;
        let (low, high) = bounds(pose);
        // 稀疏轮廓不含胸鳍划水和尾尖摆动，短鳍也要留出划水的余量。
        let half = ((high - low) * 0.5 + (0.05 * form.soft).max(0.03)).as_dvec2();
        // 两侧各留 4%，上下各留 10% 给动作名和拖动提示。
        let room_at_scale = glam::dvec2(w * 0.46, h * 0.40) / length;
        let usual = room / (self.fish.length() * form.extent * 0.98);
        let fit = (room_at_scale / half).min_element();
        // 快速转身时，轮廓快要撑满画面就逐渐退远，免得长尾扫过时镜头突然一缩。
        let limit = usual.min(fit);
        let soften = (0.25 - (usual - fit).abs() / limit).max(0.0);
        let look = (limit * (1.0 - soften * soften)).min(1.0);
        let s = self.following();
        let between = |a: f64, b: f64| a + (b - a) * s;
        // 尾巴甩向一侧时先借用另一侧的空位，不随每次摆尾拉近拉远。
        let spare = (room_at_scale / look - half).max(glam::DVec2::ZERO);
        let center = (low + high).as_dvec2() * 0.5;
        let shift = center - center.clamp(-spare, spare);
        // 移动整个镜头，鱼和水效才不会错开。
        let (dx, dy, _) = FishRenderer::centered(pose, (0.0, 0.0, length));
        Camera {
            focus: (
                between(self.anchor.0, x - dx + shift.x * length),
                between(self.anchor.1, y - dy + shift.y * length),
            ),
            zoom: between(tease, look),
            middle,
        }
    }

    /// 当前的画面和缩放比例。
    fn picture(&self, [across, up]: [f32; 2]) -> (Frame, f32) {
        let natural = self.fish.pose();
        let mut pose = natural;
        pose.yaw += across;
        if up != 0.0 {
            pose.tilt = (pose.tilt + up).clamp(-0.35, 1.55);
        }
        let mut camera = self.camera(&pose);
        let zoom = camera.zoom;
        let (x, y, length) = self.fish.on_screen();
        let at = camera.screen((x, y));
        // 拖转只改变画面里的姿态。以吻端为参照，保留水效离开嘴以后的漂移。
        if across != 0.0 || up != 0.0 {
            let (a, b) = natural.snout();
            let (u, v) = pose.snout();
            camera.middle.0 += (u - a) * length * zoom;
            camera.middle.1 += (v - b) * length * zoom;
        }
        let bubbles = self.fish.bubbles().map(|b| {
            let (x, y) = camera.screen((b.x, b.y));
            BubbleView {
                x,
                y,
                radius: b.radius * zoom as f32,
                ..b
            }
        });
        let ripples = self.fish.ripples_at(pose.tilt).map(|r| {
            let (x, y) = camera.screen((r.x, r.y));
            RippleView {
                x,
                y,
                radius: r.radius * zoom as f32,
                ..r
            }
        });
        let frame = Frame {
            food: None,
            on_screen: (at.0, at.1, length * zoom),
            pose,
            height: self.fish.height(),
            opacity: 1.0,
            bubbles: bubbles.collect(),
            ripples: ripples.collect(),
        };
        (frame, zoom as f32)
    }
}

#[cfg(test)]
impl Preview {
    /// 不要窗口的显卡环境，给需要真实画面的测试用。
    pub(crate) fn headless() -> Gpu {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12 | wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(desc);
        let adapter =
            pollster::block_on(instance.request_adapter(&Default::default())).expect("需要显卡");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).expect("需要显卡");
        Gpu {
            fish: FishRenderer::new(&device),
            compositor: Compositor::new(&device),
            instance,
            adapter,
            device,
            queue,
        }
    }
}

/// 让预览区宽约合 `TEASE_WIDTH` 个体长的缩放，最多原大。
fn tease_zoom(width: u32, length: f64) -> f64 {
    (width as f64 / (TEASE_WIDTH * length)).min(1.0)
}

fn around((x, y): (f64, f64), (w, h): (f64, f64), scale: f64) -> Area {
    Area {
        x: x - w / 2.0,
        y: y - h / 2.0,
        w,
        h,
        scale,
    }
}

fn pond(sizes: Sizes, centre: (f64, f64)) -> Area {
    let scale = sizes.scale.max(0.5);
    around(centre, (POND.0 * scale, POND.1 * scale), scale)
}

/// 从后往前取，所以倒着排。
fn all() -> Vec<usize> {
    (0..THUMBS).rev().collect()
}

fn thumbnail(index: usize, current: Variety, view: View, size: (u32, u32)) -> Frame {
    match index.checked_sub(ACTION_THUMBS) {
        Some(action) => act_portrait(Action::ALL[action].0, current, view, size),
        None => portrait(Variety::ALL[index].0, view, size),
    }
}

/// 缩略图的姿势：静止，尾巴略弯。
fn portrait(variety: Variety, view: View, size: (u32, u32)) -> Frame {
    posed(still(variety, view), size, false)
}

fn still(variety: Variety, view: View) -> Pose {
    Pose {
        variety,
        phase: 2.2,
        amplitude: 0.55,
        yaw: if view == View::Side { 0.18 } else { 0.0 },
        tilt: if view == View::Side { TILT } else { TILT_TOP },
        pectoral: 0.6,
        ..Pose::STILL
    }
}

/// 每个动作最有代表性的一瞬间。
fn act_pose(action: Action, variety: Variety, view: View) -> Pose {
    let base = still(variety, view);
    match action {
        Action::Surface => Pose {
            pitch: 0.55,
            nod: 0.25,
            mouth: 0.6,
            ..base
        },
        Action::Peck => Pose {
            pitch: -0.55,
            nod: -0.2,
            mouth: 0.4,
            arch: 0.3,
            ..base
        },
        Action::Display => Pose {
            yaw: 0.0,
            arch: 0.45,
            flare: 1.0,
            gill: 0.8,
            pectoral: 1.0,
            amplitude: 0.2,
            ..base
        },
        Action::Flash => Pose {
            roll: 0.75,
            gleam: 1.0,
            bend: 0.5,
            ..base
        },
        Action::Spiral => Pose {
            yaw: 0.7,
            bend: 1.7,
            // 盘旋要从高一点的地方看才看得出弯。
            tilt: base.tilt.max(0.85),
            ..base
        },
        Action::Bubble => Pose {
            mouth: 1.0,
            nod: 0.12,
            ..base
        },
        Action::Doze => Pose {
            pitch: -0.08,
            arch: -0.35,
            furl: 0.85,
            pectoral: 0.15,
            amplitude: 0.1,
            ..base
        },
    }
}

fn act_portrait(action: Action, variety: Variety, view: View, size: (u32, u32)) -> Frame {
    let pose = act_pose(action, variety, view);
    posed(pose, size, action == Action::Bubble)
}

/// 按当前姿态的投影取景，俯仰、转身和展鳍都算在内。
fn posed(pose: Pose, (w, h): (u32, u32), bubbles: bool) -> Frame {
    let (mut low, mut high) = bounds(&pose);
    let (x, y, _) = FishRenderer::centered(&pose, (0.0, 0.0, 1.0));
    let (dx, dy) = pose.snout();
    let mouth = glam::vec2((x + dx) as f32, (y + dy) as f32);
    if bubbles {
        high.x = high.x.max(mouth.x + 0.14);
        low.y = low.y.min(mouth.y - 0.24);
    }
    let (w, h) = (w as f64, h as f64);
    let span = high - low;
    let center = (low + high) * 0.5;
    // 小缩略图也给抗锯齿和取整留出至少两像素。
    let pad = (0.2 * w.min(h)).min(5.0);
    let length =
        ((w * 0.93).min(w - pad) / span.x as f64).min((h * 0.90).min(h - pad) / span.y as f64);
    let middle = (
        w / 2.0 - center.x as f64 * length,
        h / 2.0 - center.y as f64 * length,
        length,
    );
    let on_screen = FishRenderer::centered(&pose, middle);
    let (x, y, length) = on_screen;
    let bubble = |ahead: f64, up: f64, radius: f64| BubbleView {
        x: x + (dx + ahead) * length,
        y: y + (dy - up) * length,
        radius: (radius * length) as f32,
        alpha: 0.9,
    };
    Frame {
        food: None,
        on_screen,
        pose,
        height: 0.3,
        opacity: 1.0,
        bubbles: if bubbles {
            vec![
                bubble(0.05, 0.04, 0.028),
                bubble(0.09, 0.12, 0.040),
                bubble(0.03, 0.20, 0.032),
            ]
        } else {
            Vec::new()
        },
        ripples: Vec::new(),
    }
}

/// 画到一张离屏图上，再取回内存。
struct Shot {
    size: (u32, u32),
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    stride: u32,
    slot: Slot,
    /// 已经提交，还没取回。
    busy: bool,
    ready: Arc<AtomicBool>,
    zoom: f32,
}

impl Shot {
    fn new(gpu: &Gpu, (w, h): (u32, u32)) -> Self {
        let size = (w.max(1), h.max(1));
        let stride = (size.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Self {
            size,
            view: gpu
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("preview"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SURFACE_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    texture_binding_view_dimension: None,
                    view_formats: &[],
                })
                .create_view(&Default::default()),
            buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("preview"),
                size: (stride * size.1) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            stride,
            slot: gpu.compositor.slot(&gpu.device),
            busy: false,
            ready: Arc::default(),
            zoom: 1.0,
        }
    }

    fn encode(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        renderer: &mut FishRenderer,
        frame: &Frame,
        zoom: f32,
    ) {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let at = renderer.encode(device, queue, enc, &frame.pose, frame.on_screen);
        let scene = frame.layout(self.size, (0, 0), at);
        let compositor: &Compositor = &gpu.compositor;
        compositor.encode(
            device,
            queue,
            enc,
            (&self.view, &self.slot),
            &scene.place,
            Layers {
                fish: scene.has_fish.then_some(&*renderer),
                water: &scene.water,
                rows: None,
            },
        );
        enc.copy_texture_to_buffer(
            self.view.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride),
                    rows_per_image: None,
                },
            },
            self.view.texture().size(),
        );
        let ready = self.ready.clone();
        enc.map_buffer_on_submit(&self.buffer, wgpu::MapMode::Read, .., move |r| {
            // 失败时窗口停在上一帧。
            ready.store(r.is_ok(), Ordering::Release);
        });
        (self.busy, self.zoom) = (true, zoom);
    }

    /// 显卡画完了就取回来，没画完返回 None。
    fn finish(&mut self, stage: Option<&Stage>) -> Option<Picture> {
        if !self.busy || !self.ready.swap(false, Ordering::Acquire) {
            return None;
        }
        self.busy = false;
        let (width, height) = self.size;
        let row = width as usize * 4;
        let bytes = row * height as usize;
        let mut bgra = match stage {
            Some(stage) => stage.main_buffer(bytes),
            None => Vec::with_capacity(bytes),
        };
        if let Ok(data) = self.buffer.get_mapped_range(..) {
            for line in data.chunks(self.stride as usize) {
                bgra.extend_from_slice(&line[..row]);
            }
        }
        self.buffer.unmap();
        (bgra.len() == bytes).then_some(Picture {
            width,
            height,
            bgra,
            zoom: self.zoom,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_maps_both_ways() {
        let camera = Camera {
            focus: (900.0, -40.0),
            zoom: 0.5,
            middle: (250.0, 150.0),
        };
        assert_eq!(camera.screen(camera.focus), camera.middle);
        let (x, y) = camera.world(camera.screen((123.0, 456.0)));
        assert!((x - 123.0).abs() < 1e-9 && (y - 456.0).abs() < 1e-9);
    }

    #[test]
    fn teasing_water_fills_the_preview() {
        // 150% 缩放下默认大小的鱼。
        let zoom = tease_zoom(750, 270.0);
        assert!((750.0 / zoom / 270.0 - TEASE_WIDTH).abs() < 1e-9);
        assert_eq!(tease_zoom(750, 60.0), 1.0);
        let area = around((100.0, 50.0), (750.0 / zoom, 450.0 / zoom), 1.5);
        assert!((area.x + area.w / 2.0 - 100.0).abs() < 1e-9);
        assert!((area.y + area.h / 2.0 - 50.0).abs() < 1e-9);
    }

    #[test]
    #[ignore = "需要显卡"]
    fn teasing_distinguishes_gentle_and_fast_passes_at_each_size() {
        let gpu = Preview::headless();
        for scale in [1.0, 1.5, 2.0] {
            for length in [180.0, 450.0] {
                for (speed, on, trial, rush) in [
                    (220.0, true, false, false),
                    (260.0, true, false, false),
                    (300.0, true, false, false),
                    (2400.0, true, false, true),
                    (2400.0, false, false, false),
                    (2400.0, false, true, true),
                ] {
                    let stage = Arc::new(Stage::new(|| {}));
                    stage.resize(Sizes {
                        main: ((500.0 * scale) as u32, (304.0 * scale) as u32),
                        portrait: (70, 36),
                        thumb: (109, 46),
                        scale,
                    });
                    let settings = Settings {
                        length,
                        touch: Touch {
                            on,
                            ..Touch::default()
                        },
                        ..Default::default()
                    };
                    let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
                    let dt = 1.0 / 60.0;
                    stage.set_mode(Mode::Tease);
                    stage.set_trial(trial);
                    for _ in 0..60 {
                        preview.swim(&stage, &settings, dt);
                    }
                    let (x, y, _) = preview.picture([0.0; 2]).0.on_screen;
                    let mut startled = false;
                    // 每秒走相同的逻辑像素，从水池较宽的一侧朝鱼身平移。
                    let sign = if x > 250.0 * scale { -1.0 } else { 1.0 };
                    for frame in 0..=(230.0_f64 * 60.0 / speed).ceil() as usize {
                        let dx = (150.0 - frame as f64 * speed / 60.0) * scale;
                        stage.point(Some((x + sign * dx, y)));
                        preview.swim(&stage, &settings, dt);
                        if !on && !trial {
                            assert_eq!(preview.fish.mood(), None);
                        }
                        startled |= preview.fish.mood() == Some(crate::fish::Intent::Rush);
                    }
                    assert_eq!(startled, rush, "{scale}x 体长 {length} 速度 {speed}");
                }
            }
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn preview_picks_only_the_fish_and_drags_at_the_displayed_zoom() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        stage.resize(Sizes {
            main: (750, 456),
            scale: 1.5,
            ..Default::default()
        });
        let mut settings = Settings::default();
        settings.touch.on = false;
        settings.touch.parts.fill(false);
        settings.length = 450.0;
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        let step = |p: &mut Preview| {
            assert!(p.draw(&gpu, &settings, 1.0 / 60.0));
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        };
        stage.set_mode(Mode::Tease);
        for _ in 0..60 {
            step(&mut preview);
        }
        let position = |p: &Preview| p.picture([0.0; 2]).0.on_screen;
        let (x, y, _) = position(&preview);
        stage.press((x, y));
        step(&mut preview);
        assert!(!preview.fish.held());
        stage.set_trial(true);
        stage.press((0.0, 0.0));
        stage.pull((x, y), false);
        step(&mut preview);
        assert!(!preview.fish.held());
        stage.pull((x, y), true);
        step(&mut preview);
        assert_eq!(preview.fish.mood(), None);
        let (x, y, _) = position(&preview);
        let target = (375.0, 170.0);
        stage.press((x, y));
        stage.pull(target, false);
        step(&mut preview);
        assert!(stage.take().status.held);
        let (x, y, _) = position(&preview);
        assert!((x - target.0).hypot(y - target.1) < 1.0);
        stage.pull(target, true);
        stage.lost_capture();
        step(&mut preview);
        assert!(!preview.fish.held() && preview.fish.mood().is_none());
        stage.press(target);
        stage.pull(target, true);
        step(&mut preview);
        assert_eq!(preview.fish.mood(), Some(crate::fish::Intent::Rush));
        assert!(!settings.touch.on);
    }

    #[test]
    #[ignore = "需要显卡"]
    fn calm_preview_starts_immediately_and_can_be_stopped() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        stage.resize(Sizes {
            main: (500, 304),
            portrait: (70, 36),
            thumb: (109, 46),
            scale: 1.0,
        });
        let mut settings = Settings::default();
        settings.routine.on = false;
        settings.routine.pace = crate::fish::Pace::Calm;
        settings.routine.pool.fill(false);
        settings.routine.pool[Action::Surface as usize] = true;
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        for _ in 0..2 {
            stage.ask(Show::Random);
            preview.swim(&stage, &settings, 1.0 / 60.0);
            assert_eq!(stage.take().status.playing, Some(Action::Surface));
            stage.ask(Show::Swim);
            preview.swim(&stage, &settings, 1.0 / 60.0);
            assert_eq!(stage.take().status.playing, None);
        }
    }

    /// 来回切换模式，鱼在预览区里的位置和大小都不能跳。
    #[test]
    #[ignore = "需要显卡"]
    fn switching_modes_never_jumps() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        let sizes = Sizes {
            main: (750, 456),
            portrait: (105, 55),
            thumb: (163, 69),
            scale: 1.5,
        };
        stage.resize(sizes);
        let settings = Settings::default();
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        let mut last: Option<(f64, f64, f64)> = None;
        for i in 0..1200 {
            // 每隔两秒换一次模式，也有换到一半又换回来的。
            if i % 120 == 0 || i % 500 == 20 {
                let tease = preview.mode == Mode::Look;
                stage.set_mode(if tease { Mode::Tease } else { Mode::Look });
            }
            preview.swim(&stage, &settings, 1.0 / 60.0);
            let now = preview.picture([0.0; 2]).0.on_screen;
            // 开头鱼还在从水域边上游进来。
            if let Some(last) = last.filter(|_| i > 300) {
                let moved = (now.0 - last.0).hypot(now.1 - last.1);
                assert!(moved < 0.08 * now.2, "第 {i} 帧移动了 {moved:.0} 像素");
                assert!((now.2 / last.2 - 1.0).abs() < 0.05, "第 {i} 帧大小跳了");
            }
            last = Some(now);
        }
    }

    /// 预览和桌面同源：同样的种子、同样的点播，姿态一模一样；点播 250 毫秒内有反应。
    #[test]
    #[ignore = "需要显卡"]
    fn preview_matches_the_desktop_fish() {
        const DT: f32 = 1.0 / 60.0;
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        stage.resize(Sizes {
            main: (750, 456),
            portrait: (105, 55),
            thumb: (163, 69),
            scale: 1.5,
        });
        let mut settings = Settings::default();
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        let area = pond(stage.sizes(), preview.sea);
        let mut desktop = Fish::new(area, settings.length, settings.view, 11);
        desktop.enter(area);
        for (i, (action, _, name)) in Action::ALL.into_iter().enumerate() {
            settings.variety = Variety::ALL[i * 2].0;
            settings.view = if i % 3 == 2 { View::Top } else { View::Side };
            desktop.set_view(settings.view);
            desktop.set_variety(settings.variety);
            stage.ask(Show::Act(action, false));
            desktop.play(action, false);
            for frame in 0..240 {
                preview.swim(&stage, &settings, DT);
                desktop.step(&[area], None, None, DT);
                let (a, b) = (preview.fish.pose(), desktop.pose());
                assert_eq!(format!("{a:?}"), format!("{b:?}"), "{name} 第 {frame} 帧");
                if frame == 15 {
                    assert_eq!(stage.take().status.playing, Some(action), "{name}");
                }
            }
        }
    }

    /// 循环演示时去逗一逗，鱼要理人；回来接着演。
    #[test]
    #[ignore = "需要显卡"]
    fn a_looped_show_pauses_for_teasing() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        let settings = Settings::default();
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        let mut after = |mode| {
            stage.set_mode(mode);
            (0..30).for_each(|_| preview.swim(&stage, &settings, 1.0 / 60.0));
            preview.fish.playing()
        };
        stage.ask(Show::Act(Action::Doze, true));
        assert_eq!(after(Mode::Look), Some(Action::Doze));
        assert_eq!(after(Mode::Tease), None);
        assert_eq!(after(Mode::Look), Some(Action::Doze));
    }

    #[test]
    #[ignore = "需要显卡"]
    fn previews_keep_water_at_the_same_offset_as_the_desktop() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        stage.resize(Sizes {
            main: (500, 304),
            portrait: (70, 36),
            thumb: (109, 46),
            scale: 1.0,
        });
        for view in [View::Side, View::Top] {
            let settings = Settings {
                view,
                variety: Variety::Paradise,
                ..Settings::default()
            };
            let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
            stage.ask(Show::Act(Action::Surface, false));
            let mut seen = false;
            for _ in 0..300 {
                preview.swim(&stage, &settings, 1.0 / 60.0);
                let (x, y, length) = preview.fish.on_screen();
                let (a, b) = preview.fish.pose().snout();
                for turn in [[0.0; 2], [1.5, 1.3]] {
                    let (f, zoom) = preview.picture(turn);
                    let (u, v) = f.pose.snout();
                    let check = |wx: f64, wy: f64, px: f64, py: f64| {
                        let dx = wx - x - a * length;
                        let dy = wy - y - b * length;
                        assert!(
                            (px - f.on_screen.0 - u * f.on_screen.2 - dx * zoom as f64).abs() < 1.0
                        );
                        assert!(
                            (py - f.on_screen.1 - v * f.on_screen.2 - dy * zoom as f64).abs() < 1.0
                        );
                    };
                    for (a, b) in preview.fish.bubbles().zip(&f.bubbles) {
                        check(a.x, a.y, b.x, b.y);
                    }
                    for (a, b) in preview.fish.ripples().zip(&f.ripples) {
                        check(a.x, a.y, b.x, b.y);
                    }
                    seen |= !f.ripples.is_empty() && !f.bubbles.is_empty();
                }
            }
            assert!(seen);
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn highlights_keep_the_scale_detail() {
        let mut gpu = Preview::headless();
        for (variety, ..) in Variety::ALL {
            for view in [View::Side, View::Top] {
                let pose = Pose {
                    phase: 1.0,
                    amplitude: 0.8,
                    yaw: if view == View::Side { 0.0 } else { 0.5 },
                    ..still(variety, view)
                };
                for length in [110.0, 180.0, 360.0, 500.0] {
                    let at = FishRenderer::centered(&pose, (0.0, 0.0, length));
                    let tile = gpu.fish.draw(&gpu.device, &gpu.queue, &pose, at);
                    let pixels = crate::render::fish::tests::read_back(
                        &gpu.device,
                        &gpu.queue,
                        gpu.fish.tile_texture(),
                        tile.size,
                    );
                    let opaque = pixels.chunks(4).filter(|p| p[3] == 255);
                    let white = opaque.clone().filter(|p| p[..3] == [255; 3]).count();
                    assert!(
                        white * 200 < opaque.count(),
                        "{variety:?} {view:?} {length}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn flash_crosses_the_flank_without_whitening_it() {
        let mut gpu = Preview::headless();
        for length in [60.0, 300.0] {
            let mut render = |gleam, sweep| {
                let pose = Pose {
                    variety: Variety::Goosehead,
                    gleam,
                    sweep,
                    ..Pose::STILL
                };
                let fish = &mut gpu.fish;
                let tile = fish.draw(&gpu.device, &gpu.queue, &pose, (0.0, 0.0, length));
                let pixels = crate::render::fish::tests::read_back(
                    &gpu.device,
                    &gpu.queue,
                    fish.tile_texture(),
                    tile.size,
                );
                (pixels, tile.size as usize)
            };
            let (plain, width) = render(0.0, 0.0);
            let luma = |p: &[u8]| (54 * p[0] as i32 + 183 * p[1] as i32 + 19 * p[2] as i32) / 256;
            let centers = [-0.5, 0.0, 0.5].map(|sweep| {
                let (lit, _) = render(1.0, sweep);
                let (mut body, mut bright, mut count, mut x) = (0, 0, 0, 0);
                for (i, (a, b)) in plain.chunks_exact(4).zip(lit.chunks_exact(4)).enumerate() {
                    if a[3] == 255 {
                        body += 1;
                        bright += usize::from(luma(b) >= 220);
                        if luma(b) - luma(a) >= 40 {
                            count += 1;
                            x += i % width;
                        }
                    }
                }
                assert!(bright * 10 < body, "{length} {sweep} 亮部 {bright}/{body}");
                assert!(count >= 3, "{length} {sweep} 亮点不足 {count}");
                x as f64 / count as f64
            });
            // 鱼头朝右，反光从右往左移动。
            assert!(
                centers[0] > centers[1] && centers[1] > centers[2],
                "{centers:?}"
            );
        }
    }

    // 直接看合成前的鱼层，已经裁进窗口的结果看不出缺了哪一块。
    fn fits(gpu: &mut Gpu, frame: &Frame, (w, h): (u32, u32)) {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let tile = gpu.fish.draw(device, queue, &frame.pose, frame.on_screen);
        let rgba = crate::render::fish::tests::read_back(
            device,
            queue,
            gpu.fish.tile_texture(),
            tile.size,
        );
        assert!(rgba.chunks(4).any(|p| p[3] == 255));
        for (i, p) in rgba.chunks(4).enumerate() {
            if p[3] > 0 {
                let x = tile.x + (i as u32 % tile.size) as i32;
                let y = tile.y + (i as u32 / tile.size) as i32;
                assert!(
                    x > 0 && y > 0 && x < w as i32 - 1 && y < h as i32 - 1,
                    "{w}×{h} 中 ({x},{y}) 贴边或越界 {:?}",
                    frame.pose
                );
                if (w, h) == (500, 304) {
                    // 主预览左上角的动作名和左下角的拖动提示。
                    let label = (10..139).contains(&x) && (10..34).contains(&y);
                    let hint = (14..122).contains(&x) && (276..290).contains(&y);
                    assert!(!label && !hint, "文字遮住 ({x},{y}) {:?}", frame.pose);
                }
            }
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn thumbnails_fit_their_cells() {
        let mut gpu = Preview::headless();
        for size in [(55, 28), (70, 36), (105, 54), (140, 73)] {
            for view in [View::Side, View::Top] {
                for (variety, ..) in Variety::ALL {
                    fits(&mut gpu, &portrait(variety, view, size), size);
                }
            }
        }
        for size in [(109, 46), (163, 69), (218, 92)] {
            for view in [View::Side, View::Top] {
                for (variety, ..) in Variety::ALL {
                    fits(&mut gpu, &portrait(variety, view, size), size);
                    for (action, ..) in Action::ALL {
                        fits(&mut gpu, &act_portrait(action, variety, view, size), size);
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn large_fish_fit_the_stage_while_displaying_and_turning() {
        let mut gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        let size = (500, 304);
        stage.resize(Sizes {
            main: size,
            portrait: (70, 36),
            thumb: (109, 46),
            scale: 1.0,
        });
        for (variety, action) in [
            (Variety::Kohaku, Action::Peck),
            (Variety::Kohaku, Action::Display),
            (Variety::Panda, Action::Bubble),
            (Variety::Panda, Action::Display),
            (Variety::Sail, Action::Display),
            (Variety::Paradise, Action::Display),
            (Variety::Goosehead, Action::Flash),
            (Variety::Minnow, Action::Spiral),
            (Variety::Guppy, Action::Spiral),
            (Variety::Guppy, Action::Flash),
            (Variety::Betta, Action::Display),
            (Variety::Betta, Action::Flash),
            (Variety::Swordtail, Action::Flash),
            (Variety::Swordtail, Action::Display),
            (Variety::Neon, Action::Spiral),
            (Variety::Danio, Action::Spiral),
            (Variety::Rasbora, Action::Display),
            (Variety::TigerBarb, Action::Spiral),
            (Variety::Angelfish, Action::Display),
            (Variety::Discus, Action::Flash),
            (Variety::Cory, Action::Peck),
        ] {
            stage.ask(Show::Swim);
            let mut settings = Settings {
                length: 450.0,
                variety,
                ..Settings::default()
            };
            let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
            for _ in 0..160 {
                preview.swim(&stage, &settings, 1.0 / 60.0);
            }
            stage.ask(Show::Act(action, true));
            let mut last: Option<f64> = None;
            for i in 0..700 {
                if i == 235 {
                    settings.view = View::Top;
                } else if i == 540 {
                    settings.view = View::Side;
                }
                preview.swim(&stage, &settings, 1.0 / 60.0);
                let (f, _) = preview.picture([0.0; 2]);
                if let Some(old) = last {
                    assert!(
                        (f.on_screen.2 / old - 1.0).abs() < 0.05,
                        "{variety:?} 帧 {i}"
                    );
                }
                last = Some(f.on_screen.2);
                if i % 24 == 0 {
                    fits(&mut gpu, &f, size);
                    fits(&mut gpu, &preview.picture([1.5, 1.3]).0, size);
                    // 低头时靠近镜头的胸鳍划到最下方。
                    fits(&mut gpu, &preview.picture([-0.21, 0.042]).0, size);
                    fits(&mut gpu, &preview.picture([-2.30, -0.95]).0, size);
                }
            }
        }
    }

    #[test]
    #[ignore = "需要显卡"]
    fn main_and_all_thumbnails_arrive_independently() {
        let gpu = Preview::headless();
        let stage = Arc::new(Stage::new(|| {}));
        stage.resize(Sizes {
            main: (500, 304),
            portrait: (70, 36),
            thumb: (109, 46),
            scale: 1.0,
        });
        let settings = Settings::default();
        let mut preview = Preview::new(&gpu, Arc::downgrade(&stage), &settings);
        preview.draw(&gpu, &settings, 1.0 / 60.0);
        let software = gpu.device.adapter_info().device_type == wgpu::DeviceType::Cpu;
        let mut next = || {
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            preview.draw(&gpu, &settings, 1.0 / 60.0);
            stage.take()
        };
        for i in 0..THUMBS {
            let mut pictures = next();
            assert_eq!(pictures.main.unwrap().bgra.len(), 500 * 304 * 4);
            if software {
                assert!(pictures.thumbs.is_empty());
                pictures = next();
                assert!(pictures.main.is_none());
            }
            let [(index, thumb)] = &pictures.thumbs[..] else {
                panic!("第 {i} 帧应收到一张缩略图");
            };
            assert_eq!(*index, i);
            let size = if i < ACTION_THUMBS {
                (70, 36)
            } else {
                (109, 46)
            };
            assert_eq!((thumb.width, thumb.height), size);
            assert_eq!(thumb.bgra.len(), (size.0 * size.1 * 4) as usize);
            assert!(thumb.bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
        }
        assert!(preview.thumbs.is_none());
    }

    #[test]
    #[ignore = "需要显卡"]
    fn still_fins_do_not_flicker_over_the_body() {
        let gpu = Preview::headless();
        let size = (218, 92);
        let mut fish = gpu.fish.another(&gpu.device, size);
        let mut shot = Shot::new(&gpu, size);
        for (variety, ..) in Variety::ALL {
            for frame in [
                portrait(variety, View::Side, size),
                act_portrait(Action::Display, variety, View::Top, size),
            ] {
                let mut draw = || {
                    let mut enc = gpu.device.create_command_encoder(&Default::default());
                    shot.encode(&gpu, &mut enc, &mut fish, &frame, 1.0);
                    gpu.queue.submit([enc.finish()]);
                    gpu.device
                        .poll(wgpu::PollType::wait_indefinitely())
                        .unwrap();
                    shot.finish(None).unwrap().bgra
                };
                let first = draw();
                for _ in 0..12 {
                    // 允许颜色空间转换的舍入误差。
                    let diff = first.iter().zip(draw()).map(|(a, b)| a.abs_diff(b));
                    assert!(diff.max().unwrap() <= 4, "{variety:?}");
                }
            }
        }
    }

    #[test]
    fn every_action_has_its_own_still_pose() {
        for view in [View::Side, View::Top] {
            let poses = Action::ALL.map(|a| {
                let p = act_pose(a.0, Variety::Kohaku, view);
                [
                    p.yaw, p.pitch, p.roll, p.bend, p.arch, p.nod, p.mouth, p.gill, p.flare,
                    p.gleam, p.furl,
                ]
            });
            for (i, a) in poses.iter().enumerate() {
                assert!(!poses[i + 1..].contains(a), "{}", Action::ALL[i].2);
            }
        }
    }
}
