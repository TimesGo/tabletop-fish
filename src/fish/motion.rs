use super::action::{Act, Action, Place, Routine};
use super::blend::{Demand, Layer, Overlay, Splash, Swim, Way};
use super::bubbles::{BubbleView, Bubbles};
use super::director::{Context, Director};
use super::form::{Gait, Manner};
use super::gesture::{Body, Gestures, Intent, Press, Reading, Touch};
use super::react::{Rapport, Sight};
use super::ripples::{RippleView, Ripples};
use super::spine::spine;
use super::{Pose, Variety, View};
use crate::textmap::TextMap;
use glam::{Mat3, Vec3};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// 一块可游动的屏幕区域（虚拟桌面物理像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub scale: f64,
}

impl Area {
    /// 点到这块屏幕的距离，在屏幕里为 0。
    fn distance(&self, x: f64, y: f64) -> f64 {
        (x - x.clamp(self.x, self.x + self.w)).hypot(y - y.clamp(self.y, self.y + self.h))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Roam {
    #[default]
    Free,
    Bottom,
    Top,
}

impl Roam {
    /// 与窗口合成共用同一条物理像素边界。
    pub fn area(self, full: Area) -> Area {
        let h = (full.h / 3.0).floor().max(1.0);
        let y = match self {
            Self::Free => return full,
            Self::Top => full.y,
            Self::Bottom => full.y + full.h - h,
        };
        Area { y, h, ..full }
    }
}

/// 默认体长（逻辑像素，不含尾鳍）。
pub const LENGTH: f64 = 180.0;
/// 观侧时的俯视角。鱼在画面里远近移动时也会上下偏移。
pub const TILT: f32 = 0.30;
/// 观背时的俯视角。比正上方略斜一点，能看出身体的厚度。
pub const TILT_TOP: f32 = 1.48;

impl Pose {
    /// 相机到鱼的距离（体长），与鱼体和水效的投影共用。
    pub const CAMERA: f32 = 5.0;

    /// 吻端相对重心的屏幕偏移（体长），包含弯身、抬头和近大远小。
    pub fn snout(&self) -> (f64, f64) {
        let form = self.variety.form();
        let [scale, level, lip, _] = form.head;
        let spine = spine(self);
        let [x, y, z, _] = spine.points[0];
        let [yaw, rise, ..] = spine.turns[0];
        let up = Vec3::new(rise.sin() * yaw.cos(), rise.cos(), -rise.sin() * yaw.sin());
        let mouth = Vec3::new(x, y, z) + up * (level - (lip + 0.012 * self.mouth) / scale);
        let turn = Mat3::from_rotation_x(form.camera(self.tilt))
            * Mat3::from_rotation_y(self.yaw)
            * Mat3::from_rotation_z(self.pitch)
            * Mat3::from_rotation_x(self.roll);
        let offset = turn * Vec3::X * form.middle;
        let at = turn * mouth + offset;
        let projected = at * (Self::CAMERA / (Self::CAMERA - at.z)) - offset;
        (projected.x as f64, -projected.y as f64)
    }
}

/// 切换视角时镜头转过去的时间（秒）。
const TURN_TIME: f32 = 1.3;
/// 透视强度：观察者到鱼所在平面的距离（体长）。
const VIEW_DISTANCE: f32 = 11.0;
const DEPTH: (f32, f32) = (-1.6, 1.0);
const MAX_PITCH: f32 = 0.38;
/// 观背时往前看多远来提防屏幕边缘（体长）。
const ROOM: f32 = 1.6;
/// 转身再急也不超过这个角速度（弧度/秒），否则看着像跳过去的。
const MAX_SPIN: f32 = 4.4;
/// 俯仰和侧倾最快的角速度（弧度/秒）。
const MAX_TIP: f32 = 5.2;
/// 画面上每秒最多移动几个体长：平时和受惊时。
const MAX_SPEED: (f32, f32) = (2.8, 4.6);
/// 身下的文字比这还密时，不停下来表演，也不停下来理人。
const BUSY_TEXT: f32 = 0.25;
/// 受惊之后多久才平复（秒）。
const WARY: f32 = 6.0;
/// 在这么密的文字上点播时，最多等鱼游开多久（秒），过时作罢。
const PATIENCE: f32 = 8.0;

#[derive(Clone, Copy, Debug)]
struct Target {
    x: f64,
    y: f64,
    z: f32,
    /// 超时就换目标，避免绕圈。
    left: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Playback {
    Once,
    Loop,
    Feed,
}

/// 点播的动作。
#[derive(Clone, Copy, Debug)]
struct Show {
    action: Action,
    mode: Playback,
    /// 还要等多久才开始下一遍（秒）。
    wait: f32,
    /// 第一遍不管在哪里都立刻开始。
    fresh: bool,
}

/// 这一帧打算怎么游。
#[derive(Clone, Copy, Debug, Default)]
struct Course {
    /// 没有目的地，在发呆。
    resting: bool,
    /// 目的地偏在左边多少（弧度），以及离得多远（体长）。
    error: f32,
    distance: f32,
    climb: f32,
    /// 前方就是屏幕边缘时收多少力，0..1。
    brake: f32,
    /// 被动作或互动接管时，按这个要求游。
    held: Option<Swim>,
    /// 一边做动作一边游，身子先放平，免得俯冲着做看不清。
    level: bool,
}

pub struct Fish {
    variety: Variety,
    view: View,
    roam: Roam,
    /// 镜头转到了哪里：0 为观侧，1 为观背。
    turned: f32,
    /// 屏幕上的位置用像素，深度用体长（正值靠近观察者）。
    x: f64,
    y: f64,
    z: f32,
    /// 体长设定值（逻辑像素）。
    base: f64,
    /// 当前一个体长对应的像素，跨越不同缩放的屏幕时平滑过渡。
    length: f64,
    yaw: f32,
    yaw_rate: f32,
    /// 侧倾所依据的角速度，比 `yaw_rate` 略迟，急转时身子才不会一下子歪过去。
    lean: f32,
    pitch: f32,
    /// 体长/秒。
    speed: f32,
    phase: f32,
    amplitude: f32,
    bend: f32,
    pectoral: f32,
    /// 是否在摆尾加速，以及该状态剩余时间。
    thrust: bool,
    thrust_left: f32,
    vigor: f32,
    target: Option<Target>,
    /// 发呆的剩余时间。
    rest_left: f32,
    /// 平静程度，发呆时趋近 1，用于轻微浮动。
    calm: f32,
    /// 受惊程度，被吓到时为 1，随后衰减。
    startle: f32,
    /// 多久之内不会再次受惊。
    numb: f32,
    /// 受惊之后还有多久才平复。
    wary: f32,
    /// 身体下方的文字密度，已平滑。
    over_text: f32,
    /// 多久之内不再因为文字而改主意。
    settled: f32,
    clock: f32,
    /// 蓄力的剩余时间和弯向哪一侧。
    coil: (f32, f32),
    row: [f32; 2],
    furl: f32,
    next_puff: f32,
    bubbles: Bubbles,
    ripples: Ripples,
    routine: Routine,
    director: Director,
    /// 正在做的动作，以及开始时离屏幕边缘多近，见 `astray`。
    act: Option<Act>,
    from: f32,
    show: Option<Show>,
    /// 动作和互动要求的姿态，以及实际叠加在游动上的，后者平滑地跟着前者。
    wish: Overlay,
    layer: Layer,
    /// 不靠摆尾的平移（体长/秒），屏幕上向右、向上。
    drift: [f32; 2],
    /// 侧倾的上限，换鱼时平滑过渡。
    upright: f32,
    touch: Touch,
    /// 按下时画面上的重心，拖动始终相对这一点，边缘限位不会累积误差。
    grip: Option<(f64, f64)>,
    gestures: Gestures,
    rapport: Rapport,
    /// 动作和互动一共要了几次涟漪、几颗气泡。
    #[cfg(test)]
    tally: [usize; 2],
    /// 测试时直接指定这一帧的判断，用过即清。
    #[cfg(test)]
    shown: Option<Reading>,
    rng: Rng,
}

impl Fish {
    pub fn new(area: Area, base: f64, view: View, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let yaw = if rng.unit() < 0.5 { 0.0 } else { PI };
        Self {
            variety: Variety::Kohaku,
            view,
            roam: Roam::Free,
            turned: (view == View::Top) as u8 as f32,
            x: area.x + area.w * 0.5,
            y: area.y + area.h * 0.5,
            z: 0.0,
            base,
            length: base * area.scale,
            yaw,
            yaw_rate: 0.0,
            lean: 0.0,
            pitch: 0.0,
            speed: 0.5,
            phase: 0.0,
            amplitude: 0.8,
            bend: 0.0,
            pectoral: 0.4,
            thrust: true,
            thrust_left: 2.0,
            vigor: 1.0,
            target: None,
            rest_left: 0.0,
            calm: 0.0,
            startle: 0.0,
            numb: 0.0,
            wary: 0.0,
            over_text: 0.0,
            settled: 0.0,
            clock: 0.0,
            coil: (0.0, 1.0),
            row: [0.0; 2],
            furl: 0.0,
            next_puff: 6.0,
            bubbles: Bubbles::default(),
            ripples: Ripples::default(),
            routine: Routine {
                on: false,
                ..Default::default()
            },
            director: Director::new(),
            act: None,
            from: 0.0,
            show: None,
            wish: Overlay::default(),
            layer: Layer::default(),
            drift: [0.0; 2],
            upright: Variety::Kohaku.shape().manner().upright,
            touch: Touch::default(),
            grip: None,
            gestures: Gestures::default(),
            rapport: Rapport::default(),
            #[cfg(test)]
            tally: [0; 2],
            #[cfg(test)]
            shown: None,
            rng,
        }
    }

    pub fn pose(&self) -> Pose {
        let (base, extra) = (self.sway(), &self.layer.at);
        Pose {
            yaw: self.heading(),
            pitch: self.pitch + extra.pitch,
            roll: limit(base.roll + extra.roll, self.upright),
            phase: self.phase,
            amplitude: self.stroke(),
            bend: base.bend + extra.bend,
            pectoral: (self.pectoral + extra.pectoral).clamp(0.0, 1.0),
            tilt: self.tilt(),
            variety: self.variety,
            row: [self.row[0], (self.row[1] + extra.row).clamp(0.0, 1.0)],
            furl: (self.furl + extra.furl).clamp(0.0, 1.0),
            arch: extra.arch,
            nod: extra.nod,
            twist: extra.twist,
            mouth: extra.mouth.clamp(0.0, 1.0),
            gill: extra.gill.clamp(0.0, 1.0),
            flare: extra.flare.clamp(-0.3, 1.0),
            gleam: extra.gleam.clamp(0.0, 1.0),
            sweep: extra.sweep,
        }
    }

    /// 摆尾的幅度，动作的要求已算在内。
    fn stroke(&self) -> f32 {
        (self.amplitude + self.layer.at.stroke).max(0.0)
    }

    /// 游动时身子自然的左右晃、侧倾和弯曲，因体形而异。
    fn sway(&self) -> Overlay {
        let gait = self.gait();
        // 转得特别急的小鱼也不能侧翻到露出肚皮。
        let lean = self.lean * 0.14;
        let lean = if gait.coil > 0.0 {
            gait.lean * (lean / gait.lean).tanh()
        } else {
            lean
        };
        let sway = gait.sway * self.stroke();
        Overlay {
            yaw: sway * self.phase.cos(),
            // 转弯时身体略向内侧倾。圆身的鱼摆尾时还会左右摇。
            roll: -lean + 0.7 * sway * (self.phase + 0.6).sin(),
            bend: self.bend * gait.supple,
            ..Default::default()
        }
    }

    /// 换一条鱼。位置不变，个头直接换成新的那条，姿态则慢慢变过去。
    pub fn set_variety(&mut self, variety: Variety) {
        if variety == self.variety {
            return;
        }
        self.cancel_feed();
        let (sway, old, high) = (self.sway(), self.gait(), self.raised());
        self.variety = variety;
        let new = self.gait();
        let grown = new.size / old.size;
        // 换成游得慢的，尾巴不必拼命追赶原来的速度。
        self.speed *= (new.pace / old.pace).min(1.0);
        self.length *= grown;
        let now = self.sway();
        self.layer.carry(&Overlay {
            yaw: sway.yaw - now.yaw,
            roll: sway.roll - now.roll,
            bend: sway.bend - now.bend,
            // 离中心的高低是按体长算的，体长变了也要留在原处。
            lift: high * (1.0 / grown as f32 - 1.0),
            ..Default::default()
        });
    }

    fn manner(&self) -> Manner {
        self.variety.shape().manner()
    }

    fn gait(&self) -> Gait {
        self.variety.shape().gait()
    }

    /// 在这块屏幕上一个体长应有的像素数。
    fn natural(&self, area: Area) -> f64 {
        let length = self.base * self.gait().size * area.scale;
        if self.roam == Roam::Free {
            length
        } else {
            // 只压缩上限附近的部分，使小屏上的各档大小仍可区分。
            let cap = self.room_for_turn(area);
            let over = (length - 0.75 * cap).max(0.0);
            length - over * over / (over + 0.25 * cap)
        }
    }

    /// 靠边时给长尾、透视放大和掉头留空间。只缩放当前体长，不改设定。
    fn room_for_turn(&self, area: Area) -> f64 {
        // 观侧时转身向纵深，观背时要留出竖着游的长度。
        let tall = 0.48 - 0.105 * self.turn() as f64;
        (0.375 * area.w).min(tall * area.h) * self.gait().size
    }

    pub fn set_roam(&mut self, roam: Roam) {
        if self.roam == roam {
            return;
        }
        self.roam = roam;
        self.target = None;
        self.rest_left = 0.0;
        self.look_away();
        self.bubbles = Bubbles::default();
        self.ripples = Ripples::default();
    }

    /// 限制的是投影后的身体。只限制游动目标挡不住受惊、浮沉和盘旋。
    fn keep_inside(&mut self, area: Area, fraction: f64) {
        let (x, y, length) = self.on_screen();
        let form = self.variety.form();
        // 小图以鱼的中段为中心，重心靠前，另留出尾鳍摆动的余量。
        let radius = form.extent * 0.5 + 0.14;
        let adjust = |at: f64, start: f64, span: f64, shift: f32| {
            let offset = at - (start + span * 0.5);
            let room = (span * 0.5 - (radius + shift as f64) * length).max(0.0);
            offset.clamp(-room, room) - offset
        };
        self.x += fraction * adjust(x, area.x, area.w, form.middle);
        self.y += fraction * adjust(y, area.y, area.h, form.middle * self.tilt().sin());
    }

    /// 切换视角，镜头会平滑地转过去。
    pub fn set_view(&mut self, view: View) {
        if view == self.view {
            return;
        }
        self.cancel_feed();
        self.view = view;
        if let Some(show) = &mut self.show {
            // 点播的换个角度马上重来，不等镜头转完。
            (show.wait, show.fresh) = (0.0, true);
            self.act = None;
        } else {
            self.halt(0.35);
        }
    }

    /// 镜头转动的进度，两头慢中间快。
    fn turn(&self) -> f32 {
        self.turned * self.turned * (3.0 - 2.0 * self.turned)
    }

    fn tilt(&self) -> f32 {
        TILT + (TILT_TOP - TILT) * self.turn()
    }

    /// 水平面在屏幕上的展开程度：(cos, sin)。
    ///
    /// 观侧为 (1, 0)，屏幕上下就是水里的高低；观背为 (0, 1)，屏幕上下是水平面的另一个方向。
    fn plane(&self) -> (f32, f32) {
        let (sin, cos) = (self.turn() * FRAC_PI_2).sin_cos();
        (cos, sin)
    }

    /// 从鱼到目标的位移，换算到鱼自己的坐标：向右、向上、靠近侧面观察者（体长）。
    fn way_to(&self, t: &Target) -> (f32, f32, f32) {
        let (cos, sin) = self.plane();
        let dx = ((t.x - self.x) / self.length) as f32;
        let up = ((self.y - t.y) / self.length) as f32;
        let near = t.z - self.z;
        (dx, up * cos + near * sin, near * cos - up * sin)
    }

    /// 观侧时画面上比 `y` 高出多少（体长）：远近、随水起伏和动作里的浮沉。
    fn raised(&self) -> f32 {
        // 发呆时随水轻轻起伏。
        let bob = self.calm * 0.018 * (self.clock * 1.5).sin();
        self.layer.at.lift - self.z * TILT.sin() - bob
    }

    /// 屏幕上的中心位置，以及一个体长对应的像素数。
    pub fn on_screen(&self) -> (f64, f64, f64) {
        let (cos, sin) = self.plane();
        let (ahead, up, near) = self.forward(self.layer.at.surge);
        let y = (self.raised() + up) * cos - near * sin;
        let z = self.height_now() + near * cos + up * sin;
        (
            self.x + ahead as f64 * self.length,
            self.y - y as f64 * self.length,
            self.length / (1.0 - z / VIEW_DISTANCE) as f64,
        )
    }

    /// 深度，从上往下看时动作里的上浮就是朝人靠近。
    fn height_now(&self) -> f32 {
        self.z + self.layer.at.lift * self.plane().1
    }

    /// 沿身体方向走 far 那么远，换算成向右、向上、靠近侧面观察者（体长）。
    fn forward(&self, far: f32) -> (f32, f32, f32) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        (far * cp * cy, far * sp, -far * cp * sy)
    }

    /// 不透明度。经过文字时变淡，不挡阅读。
    pub fn opacity(&self) -> f32 {
        let t = ((self.over_text - 0.15) / 0.40).clamp(0.0, 1.0);
        1.0 - 0.62 * t * t * (3.0 - 2.0 * t)
    }

    /// 离背后的窗口有多远，0 贴近，1 最远。影子据此偏移和变淡。
    pub fn height(&self) -> f32 {
        ((self.height_now() - DEPTH.0 + 0.3) / (DEPTH.1 - DEPTH.0 + 0.3)).clamp(0.0, 1.0)
    }

    pub fn bubbles(&self) -> impl Iterator<Item = BubbleView> + '_ {
        self.bubbles.views()
    }

    pub fn ripples(&self) -> impl Iterator<Item = RippleView> + '_ {
        self.ripples_at(self.tilt())
    }

    pub fn ripples_at(&self, tilt: f32) -> impl Iterator<Item = RippleView> + '_ {
        self.ripples.views(tilt)
    }

    /// 随机播放的设置。新建的鱼默认不随机播放。
    pub fn set_routine(&mut self, routine: Routine) {
        self.routine = routine;
    }

    /// 个体偏好与本地夜间程度都只影响自动动作。
    pub fn set_habits(&mut self, preferred: Option<Action>, night: f32) {
        self.director.set_habits(preferred, night);
    }

    /// 随机预览的第一下由用户触发，镜头跟着鱼，刚游入水域也能演示。
    pub fn preview_random(&mut self, here: Area) {
        self.stop();
        self.halt(0.0);
        let cue = self
            .director
            .preview(&self.routine, self.variety, &mut self.rng);
        self.begin(cue, false, here, 0.0);
    }

    /// 鼠标互动的开关。
    pub fn set_touch(&mut self, touch: Touch) {
        self.touch = touch;
        if !touch.can_grab() {
            self.grip = None;
        }
    }

    /// 立刻开始一个动作，正在做的动作平滑地让位。looped 为真时反复做，直到 `stop`。
    pub fn play(&mut self, action: Action, looped: bool) {
        let mode = if looped {
            Playback::Loop
        } else {
            Playback::Once
        };
        self.request(action, mode);
    }

    fn request(&mut self, action: Action, mode: Playback) {
        self.stop();
        self.halt(0.0);
        self.show = Some(Show {
            action,
            mode,
            wait: 0.0,
            fresh: true,
        });
    }

    fn has_food(&self) -> bool {
        self.show.is_some_and(|s| s.mode == Playback::Feed)
    }

    /// 用户主动投一粒。演完第一口和余下的啄食之前，连点也不排队。
    pub fn feed(&mut self) -> bool {
        if self.has_food() {
            return false;
        }
        self.startle = 0.0;
        self.coil.0 = 0.0;
        self.request(Action::Peck, Playback::Feed);
        true
    }

    /// 实际投影吻端（虚拟桌面物理像素）和第一口进度，达到 1 后不再画食粒。
    pub fn feeding(&self) -> Option<((f64, f64), f32)> {
        if !self.has_food() {
            return None;
        }
        let act = self.act.as_ref()?;
        Some((self.snout(), act.first_bite()))
    }

    pub fn cancel_feed(&mut self) {
        if self.has_food() {
            self.stop();
        }
    }

    /// 收起点播的动作，回到巡游；开着随机播放时继续随机播放。
    pub fn stop(&mut self) {
        if self.show.take().is_some() {
            self.act = None;
        }
    }

    /// 正在做的动作，点播和随机播放的都算。反复点播时，两遍之间的停顿也算。
    pub fn playing(&self) -> Option<Action> {
        let shown = self.show.map(|s| s.action);
        shown.or(self.act.map(|a| a.action))
    }

    /// 正在回应的光标意图。
    pub fn mood(&self) -> Option<Intent> {
        if self.startle > 0.0 {
            return Some(Intent::Rush);
        }
        self.rapport.mood()
    }

    pub fn held(&self) -> bool {
        self.grip.is_some()
    }

    /// 正在理会光标，包括只是留神、还没看出意图的时候。
    #[cfg(test)]
    pub(super) fn minding(&self) -> bool {
        self.mood().is_some() || self.rapport.heeding()
    }

    /// 身体中线上某点在屏幕上的位置，ahead 以重心为 0、向前为正（体长）。
    fn body_point(&self, ahead: f32) -> (f64, f64) {
        let (x, y, length) = self.on_screen();
        let (sy, cy) = (self.yaw + self.layer.at.yaw).sin_cos();
        let (sp, cp) = (self.pitch + self.layer.at.pitch).sin_cos();
        let (px, py, pz) = (cp * cy * ahead, sp * ahead, -cp * sy * ahead);
        let (sin, cos) = self.tilt().sin_cos();
        let up = py * cos - pz * sin;
        (x + px as f64 * length, y - up as f64 * length)
    }

    /// 吻端在屏幕上的位置，弯身和抬头都算在内。
    fn snout(&self) -> (f64, f64) {
        let (dx, dy) = self.pose().snout();
        let (cx, cy, length) = self.on_screen();
        (cx + dx * length, cy + dy * length)
    }

    /// 用户在屏幕上看到的鱼：身体中线五个点和吻端（物理像素），以及一个体长的像素数。
    #[cfg(test)]
    pub(super) fn probe(&self) -> ([(f64, f64); 5], (f64, f64), f64) {
        let points = [0.4, 0.1, -0.2, -0.5, -0.8].map(|s| self.body_point(s));
        (points, self.snout(), self.length)
    }

    /// 原地摆尾，供自动检查使用。
    pub fn hold(&mut self, area: Area, dt: f32) {
        let area = self.roam.area(area);
        self.turned = (self.view == View::Top) as u8 as f32;
        self.length = self.natural(area);
        (self.x, self.y, self.z) = (area.x + area.w * 0.5, area.y + area.h * 0.5, 0.0);
        self.phase = (self.phase + 1.4 * TAU * dt) % TAU;
        self.yaw = 0.0;
    }

    /// 改变体长设定，实际大小会平滑过渡。
    pub fn set_length(&mut self, base: f64) {
        if base > self.base {
            // 停在边上的鱼变大后要往里让。
            self.rest_left = 0.0;
        }
        self.base = base;
    }

    /// 不算远近，一个体长现在是多少像素。
    pub fn length(&self) -> f64 {
        self.length
    }

    pub fn position(&self) -> (f64, f64) {
        (self.x, self.y)
    }

    /// 从屏幕左侧或右侧的边缘外游进来。
    pub fn enter(&mut self, area: Area) {
        self.cancel_feed();
        self.grip = None;
        let area = self.roam.area(area);
        self.length = self.natural(area);
        let from_left = self.rng.unit() < 0.5;
        let outside = 1.3 * self.length;
        let (x0, x1, y0, y1) = self.bounds(area);
        self.x = if from_left {
            area.x - outside
        } else {
            area.x + area.w + outside
        };
        self.y = y0 + (y1 - y0) * self.rng.unit() as f64;
        self.z = 0.0;
        self.yaw = if from_left { 0.0 } else { PI };
        self.pitch = 0.0;
        self.yaw_rate = 0.0;
        self.lean = 0.0;
        self.bend = 0.0;
        self.speed = 0.9;
        self.startle = 0.0;
        self.rest_left = 0.0;
        self.halt(1.0);
        self.layer = Layer::default();
        self.drift = [0.0; 2];
        self.rapport.end();
        self.gestures = Gestures::default();
        self.bubbles = Bubbles::default();
        self.ripples = Ripples::default();
        if self.roam != Roam::Free {
            // 屏外可能紧挨另一块屏幕，靠边模式直接从所选屏幕内侧开始。
            self.keep_inside(area, 1.0);
        }
        let depth = self.rng.range(0.35, 0.8) as f64;
        self.target = Some(Target {
            x: if from_left {
                x0 + (x1 - x0) * depth
            } else {
                x1 - (x1 - x0) * depth
            },
            y: self.y,
            z: self.rng.range(DEPTH.0, DEPTH.1),
            left: 24.0,
        });
    }

    /// 推进一步。cursor 是光标在虚拟桌面上的位置，取不到时鱼就不理会鼠标。
    ///
    /// text 是鱼所在屏幕的文字分布，没有时就不避让文字。
    #[cfg(test)]
    pub fn step(
        &mut self,
        areas: &[Area],
        cursor: Option<(f64, f64)>,
        text: Option<&TextMap>,
        dt: f32,
    ) {
        self.step_at_zoom(areas, cursor, text, dt, 1.0, None);
    }

    /// 缩放镜头只改变手势在屏幕上的速度换算，不改变水域或鱼的实际体长。
    pub fn step_at_zoom(
        &mut self,
        areas: &[Area],
        cursor: Option<(f64, f64)>,
        text: Option<&TextMap>,
        dt: f32,
        zoom: f64,
        press: Option<Press>,
    ) {
        let passed = dt.max(0.0);
        // 睡眠或卡顿之后不瞬移。
        let dt = passed.min(0.1);
        let press = press.filter(|_| self.touch.can_grab());
        let held = self.grasp(press, areas);
        let (x, y) = held.unwrap_or((self.x, self.y));
        let Some(here) = nearest(areas, x, y) else {
            return;
        };
        // 错位或竖排的屏幕之间没有连续的边。在当前可用屏幕上沿边往返。
        let here = self.roam.area(here);
        let areas = if self.roam == Roam::Free {
            areas
        } else {
            self.length = self.length.min(self.room_for_turn(here));
            if held.is_none() {
                self.keep_inside(here, 1.0);
            }
            std::slice::from_ref(&here)
        };
        let (pose, from) = (self.pose(), self.on_screen());
        self.clock += dt;
        self.length += (self.natural(here) - self.length) * ease(dt, 0.6) as f64;
        let top = self.view == View::Top;
        let step = if top { dt } else { -dt } / TURN_TIME;
        self.turned = (self.turned + step).clamp(0.0, 1.0);
        let below = self.text_at(text, self.x, self.y, self.yaw).unwrap_or(0.0);
        self.over_text += (below - self.over_text) * ease(dt, 0.4);

        if let Some(at) = held
            && let Some(press) = press
        {
            self.struggle(at, from, dt);
            self.restrain(&pose, from, dt, areas);
            self.drag_to(at, press, here, areas);
            self.water(dt);
            return;
        }
        let reading = self.sense(here, cursor, passed, zoom);
        let reply = self.reply(&reading, cursor, dt);
        // 只是留神，还不值得打断正在做的动作，边做边张一下鳍就好。
        let busy = self.act.is_some() && self.rapport.mood().is_none();
        let (reply, aside) = if busy { (None, reply) } else { (reply, None) };
        let act = self.perform(reply.is_some(), here, dt);
        let mut demand = reply.or(act).unwrap_or_default();
        if let Some(Demand { pose, .. }) = aside {
            demand.pose.flare += pose.flare;
            demand.pose.gill += pose.gill;
            demand.pose.nod += pose.nod;
        }
        self.wish = demand.pose;
        self.layer.follow(&self.wish, dt);
        self.upright += (self.manner().upright - self.upright) * ease(dt, 0.12);
        let course = match demand.swim {
            Some(swim) => Course {
                held: Some(swim),
                ..Default::default()
            },
            None => {
                let dodge = self.dodge(&reading, cursor);
                Course {
                    level: self.act.is_some(),
                    ..self.navigate(areas, here, text, dodge, dt)
                }
            }
        };
        self.drive(&course, dt);
        self.travel(&course, areas, here, dt);
        // 自由游时吻端可能已经探出屏外。投喂时慢慢让回屏内，给第一口留出空间。
        if self.roam == Roam::Free && self.has_food() {
            self.keep_inside(here, ease(dt, 0.25) as f64);
        }
        self.restrain(&pose, from, dt, areas);
        if self.roam != Roam::Free {
            self.keep_inside(here, 1.0);
        }
        self.splash(&demand.splash);
        self.breathe(&course, dt);
        self.water(dt);
    }

    fn water(&mut self, dt: f32) {
        for (at, length, radius) in self.bubbles.step(dt, self.plane().0) {
            self.ripples.pop(at, length, radius);
        }
        self.ripples.step(dt);
    }

    /// 按住先停在手里，松开时才确定是点击还是拖动。
    fn grasp(&mut self, press: Option<Press>, areas: &[Area]) -> Option<(f64, f64)> {
        let Some(p) = press else {
            self.grip = None;
            return None;
        };
        if p.fresh {
            self.look_away();
            self.halt(0.0);
            let (x, y, _) = self.on_screen();
            self.grip = Some((x, y));
            self.target = None;
            self.rest_left = 0.0;
            self.startle = 0.0;
            self.coil.0 = 0.0;
            self.drift = [0.0; 2];
        }
        let (x, y) = self.grip?;
        if p.dragged {
            return Some((x + p.at.0 - p.from.0, y + p.at.1 - p.from.1));
        }
        if p.released {
            self.grip = None;
            let here = nearest(areas, x, y)?;
            // 点击按可见的鱼身判断逃跑方向，不受快扫的冷却或开关影响。
            self.flee(
                self.roam.area(here),
                self.x + p.from.0 - x,
                self.y + p.from.1 - y,
            );
            self.coil.0 = self.coil.0.max(0.12);
            self.ripples.drop(p.from, self.length, 0.5);
            return None;
        }
        Some((x, y))
    }

    /// 补偿纵深和动作带来的投影偏移，不把鼠标位移算成鱼的游速。
    fn drag_to(&mut self, mut at: (f64, f64), press: Press, here: Area, areas: &[Area]) {
        let (x, y, length) = self.on_screen();
        if self.roam == Roam::Free && press.dragged {
            // 只在水域外缘留出半个身位。两块可用屏幕的接缝可直接拖过。
            let (l, r, t, b) = (here.x, here.x + here.w, here.y, here.y + here.h);
            // 可能才从屏幕外探出头就被抓住。这时保留起点，不能突然跳进来。
            let (gx, gy) = self
                .grip
                .filter(|&(x, y)| nearest(areas, x, y) == Some(here))
                .unwrap_or(((l + r) * 0.5, (t + b) * 0.5));
            let pad = (0.5 * length).min(here.w.min(here.h) * 0.5);
            let edge = |x, y, room| {
                if areas.iter().any(|a| contains(a, x, y)) {
                    0.0
                } else {
                    pad.min(room)
                }
            };
            at = (
                at.0.clamp(
                    l + edge(l - 1.0, at.1, gx - l),
                    r - edge(r + 1.0, at.1, r - gx),
                ),
                at.1.clamp(
                    t + edge(at.0, t - 1.0, gy - t),
                    b - edge(at.0, b + 1.0, b - gy),
                ),
            );
        }
        self.x += at.0 - x;
        self.y += at.1 - y;
        if self.roam != Roam::Free {
            self.keep_inside(here, 1.0);
        }
        if press.released {
            self.grip = None;
            let (x, y, _) = self.on_screen();
            self.ripples.drop((x, y), length, 0.7);
            self.thrust = true;
            self.thrust_left = 0.8;
            self.vigor = 1.0;
        }
    }

    /// 提起时尾巴下垂，拖动时身子逆着拉力弯，间歇甩尾、撑鳍。松开沿用同一层弹簧收势。
    fn struggle(&mut self, at: (f64, f64), from: (f64, f64, f64), dt: f32) {
        let gait = self.gait();
        let pull = |d: f64| (d / (from.2 * f64::from(dt.max(0.001)) * 4.0)).clamp(-1.0, 1.0) as f32;
        let (right, up) = (pull(at.0 - from.0), pull(from.1 - at.1));
        let (sin, cos) = self.yaw.sin_cos();
        let across = up * cos - right * sin;
        let effort = 0.8 + 0.2 * (self.clock * 7.0).sin();
        let wriggle = effort * self.phase.sin();
        self.wish = Overlay {
            pitch: (0.24 * up + 0.15 * wriggle) * (1.0 - self.turn()),
            roll: 0.28 * wriggle,
            arch: (-0.65 - 0.45 * up + 0.30 * wriggle) * self.manner().reach,
            bend: (0.95 * wriggle - 0.72 * across * self.turn()) * gait.supple,
            stroke: 1.15 * effort,
            beat: (2.5 + 2.6 / gait.beat) * effort,
            twist: -0.42 * wriggle,
            nod: 0.20 * effort,
            flare: 0.65 * effort,
            row: 0.7,
            gill: 0.65,
            mouth: 0.25 + 0.20 * wriggle,
            ..Default::default()
        };
        self.layer.follow(&self.wish, dt);
        self.speed = 0.0;
        // 观侧时慢慢侧过身，正对镜头被抓住也能看见甩尾。观背时保留原朝向。
        let way = match self.view {
            View::Side => Way::Face(if cos < 0.0 { PI } else { 0.0 }),
            View::Top => Way::Keep,
        };
        let course = Course {
            held: Some(Swim::hover(way)),
            ..Default::default()
        };
        self.drive(&course, dt);
    }

    /// 平常往哪里去。dodge 是绕开光标所需的额外角度。
    fn navigate(
        &mut self,
        areas: &[Area],
        here: Area,
        text: Option<&TextMap>,
        dodge: f32,
        dt: f32,
    ) -> Course {
        let top = self.view == View::Top;
        // 观侧时从上下绕开，观背时从左右绕开。
        let (veer, dodge) = if top { (dodge, 0.0) } else { (0.0, dodge) };
        // 观背时正对着屏幕边缘，离得越近越要收力、转得越急。
        let brake = |fish: &Self| {
            if top {
                1.0 - fish.room(areas) / ROOM
            } else {
                0.0
            }
        };
        // 没有目标就是在发呆。
        let Some(t) = self.steer(areas, here, text, dt) else {
            let nose = if top { 0.0 } else { self.gait().nose };
            return Course {
                resting: true,
                climb: dodge + nose,
                brake: brake(self),
                ..Default::default()
            };
        };
        let (dx, dy, dz) = self.way_to(&t);
        let flat = dx.hypot(dz);
        let mut heading = (-dz).atan2(dx);
        if top {
            // 从上往下看，笔直的路线很呆板，巡游时略带蜿蜒。
            let clear = self.detour(text, heading);
            let calm = if text.is_some() && clear != heading {
                0.0
            } else {
                1.0 - self.startle
            };
            heading = clear + 0.24 * (self.clock * 0.9).sin() * calm + veer;
        }
        let mut error = wrap(heading - self.yaw);
        // 贴着屏幕边或文字掉头时朝空的一侧转，哪怕绕的角度大一些。
        if top && error.abs() > 0.9 {
            let other = error - TAU * error.signum();
            if self.beyond(areas, text, other) + 0.15 < self.beyond(areas, text, error) {
                error = other;
            }
        }
        let climb = dy.atan2(flat.max(0.5));
        let climb = if top { climb } else { self.skirt(text, climb) };
        Course {
            error,
            distance: flat,
            climb: climb + dodge,
            brake: brake(self),
            ..Default::default()
        }
    }

    /// 按打算转身、摆尾、发力。
    fn drive(&mut self, course: &Course, dt: f32) {
        let &Course {
            resting,
            error,
            distance,
            brake,
            held,
            ..
        } = course;
        let still = resting || held.is_some();
        self.calm += (still as u8 as f32 - self.calm) * ease(dt, 0.8);
        // 转向：角速度本身也要渐变，否则转身像被拨动的指针。受惊时可以急转。
        let gait = self.gait();
        let most = (1.5 + 0.5 * self.vigor) * gait.turn
            + 1.2 * brake
            + 4.0 * self.startle * gait.turn.clamp(0.9, 1.6);
        let most = if self.coil.0 > 0.0 {
            most * Gait::KOI.whip / gait.whip
        } else {
            most
        };
        let (want, delay) = if let Some(swim) = held {
            (self.turning(swim.way), 0.13 * gait.lag.max(0.7))
        } else {
            let want = if resting {
                0.10 * (self.clock * 0.7).sin()
            } else {
                (error * (1.6 * gait.turn.max(1.0) + 3.0 * self.startle)).clamp(-most, most)
            };
            (want, (0.32 - 0.22 * self.startle) * gait.lag)
        };
        let want = want.clamp(-MAX_SPIN, MAX_SPIN);
        self.yaw_rate += (want - self.yaw_rate) * ease(dt, delay);
        self.yaw = wrap(self.yaw + self.yaw_rate * dt);
        self.lean += (self.yaw_rate - self.lean) * ease(dt, 0.14);
        let steepest = MAX_PITCH + 0.22 * self.startle;
        let want = course.climb.clamp(-steepest, steepest);
        let (want, delay) = if course.level {
            (0.15 * want, 0.12)
        } else {
            (want, 0.7 - 0.45 * self.startle)
        };
        self.pitch += (want - self.pitch) * ease(dt, delay);

        // 摆尾加速与滑行交替；急转弯时必须用力。
        let turning = (self.yaw_rate.abs() / (1.5 * gait.turn)).min(1.0);
        let effort = match (held, resting, self.thrust) {
            // 维持这个速度需要的力气，由阻力反推。
            (Some(swim), ..) => (0.73 * swim.speed.abs() * gait.drag / gait.pace).min(1.0),
            (_, true, _) => 0.0,
            // 不得不穿过文字时，一口气游过去。
            _ if self.over_text > 0.3 => 1.0,
            (_, _, true) => self.vigor,
            (_, _, false) => 0.12,
        };
        let effort = effort.max(turning * 0.7);
        // 受惊时先转身再冲刺，快到目的地就收力。
        let burst = self.startle * error.cos().max(0.0) * (distance * 0.5).min(1.0);
        // 先弯身蓄力，再一下子弹出去。
        self.coil.0 = (self.coil.0 - dt).max(0.0);
        let coiled = self.coil.0 > 0.0;
        if self.coil.0 > 0.0 && error.abs() > 0.2 {
            self.coil.1 = error.signum();
        }
        let burst = if coiled { 0.0 } else { burst };
        if let Some(swim) = held {
            self.speed += (swim.speed - self.speed) * ease(dt, 0.28);
        } else {
            let slow = match resting {
                // 原先在倒退的，慢慢提起来。
                _ if self.speed < 0.0 => self.speed + 3.0 * dt,
                true => 0.02,
                false => 0.12,
            };
            self.speed += ((1.30 * effort + 5.5 * gait.dash * burst) * gait.pace
                - (0.95 * gait.drag + 2.6 * brake) * self.speed)
                * dt;
            self.speed = self.speed.max(slow);
        }
        let speed = self.speed.abs();
        let want = (0.14 + 0.86 * effort + 0.35 * gait.dash * burst).max(gait.idle);
        let delay = (0.35 - 0.2 * self.startle) * gait.lag.min(1.0);
        self.amplitude += (want - self.amplitude) * ease(dt, delay);
        let beat = (0.45 + 1.0 * speed * gait.drag / gait.pace + 0.35 * effort) * gait.beat;
        // 受惊时尾巴一阵急甩。
        let beat = beat + if gait.coil > 0.0 { 1.6 * burst } else { 0.0 };
        let beat = beat * (1.0 + self.layer.at.beat).max(0.0);
        self.phase = (self.phase + beat * TAU * dt) % TAU;

        // 身体沿着游过的弧线弯曲。
        let want = (self.yaw_rate / speed.max(0.7) * 0.95).clamp(-1.9, 1.9);
        let (want, delay) = if coiled {
            (self.coil.1 * gait.whip, 0.05)
        } else {
            (want, 0.16 - 0.08 * self.startle)
        };
        self.bend += (want - self.bend) * ease(dt, delay);
        // 滑行、转弯和发呆时张开胸鳍，用力游时收起。
        let want = (1.0 - 0.75 * effort - burst + 0.5 * turning).clamp(0.05, 1.0);
        // 小鱼往前游时把胸鳍贴在身上，转弯和停下来才张开。
        let open = if still { 0.7 } else { 0.9 * turning };
        let want = want + (want.min(open) - want) * gait.tuck;
        self.pectoral += (want - self.pectoral) * ease(dt, 0.4 - 0.25 * self.startle);
        self.startle = (self.startle - dt / 1.3).max(0.0);
        self.trail(gait, still, effort, burst, dt);
    }

    /// 画面上的姿态和位置每帧不能变太多，再急也不超过上限。before 和 (x, y) 是上一帧的。
    ///
    /// 转身、摆尾时头的晃动、动作里的前冲、改大小，各自都不过分，凑到一起就可能太快。
    fn restrain(&mut self, before: &Pose, (x, y, _): (f64, f64, f64), dt: f32, areas: &[Area]) {
        let now = self.pose();
        let over = |change: f32, most: f32| change - change.clamp(-most * dt, most * dt);
        self.yaw = wrap(self.yaw - over(wrap(now.yaw - before.yaw), MAX_SPIN));
        self.layer.carry(&Overlay {
            pitch: -over(now.pitch - before.pitch, MAX_TIP),
            roll: -over(now.roll - before.roll, MAX_TIP),
            ..Default::default()
        });

        let (nx, ny, length) = self.on_screen();
        let (dx, dy) = (nx - x, ny - y);
        let fastest = MAX_SPEED.0 + (MAX_SPEED.1 - MAX_SPEED.0) * (6.0 * self.startle).min(1.0);
        let most = (fastest * dt) as f64 * length;
        let speed = (most / dx.hypot(dy).max(1e-9)).min(1.0);
        // 观侧时远近也会改变画面上的高度。单屏贴边只减缓向外的分量，
        // 从屏外游进来或前往另一块屏幕都不受阻。
        let (sx, sy) = if let [area] = areas
            && self.view == View::Side
        {
            let edge = |delta: f64, from: f64, span: f64| {
                let room = if delta < 0.0 { from } else { span - from };
                speed.min(fence(0.25 + (room / length) as f32) as f64)
            };
            (edge(dx, x - area.x, area.w), edge(dy, y - area.y, area.h))
        } else {
            (speed, speed)
        };
        self.x -= dx * (1.0 - sx);
        self.y -= dy * (1.0 - sy);
    }

    /// 画面上的朝向，摆尾的晃动和动作的要求都算在内。
    fn heading(&self) -> f32 {
        self.yaw + self.sway().yaw + self.layer.at.yaw
    }

    /// 动作和互动时转多快。
    fn turning(&self, way: Way) -> f32 {
        let most = 2.3 * self.gait().turn.clamp(0.75, 1.7);
        match way {
            Way::Keep => 0.0,
            Way::Rate(rate) => rate,
            Way::Face(yaw) => (wrap(yaw - self.yaw) * 3.2).clamp(-most, most),
        }
    }

    /// 往前移动，连同不靠摆尾的平移。
    fn travel(&mut self, course: &Course, areas: &[Area], here: Area, dt: f32) {
        let want = course.held.map_or([0.0; 2], |swim| swim.drift);
        for (drift, want) in self.drift.iter_mut().zip(want) {
            *drift += (want - *drift) * ease(dt, 0.18);
        }
        let (ahead, rise, near) = self.forward(self.speed);
        let (cos, sin) = self.plane();
        let mut across = ahead + self.drift[0];
        let mut up = rise * cos - near * sin + self.drift[1];
        let mut deep = near * cos + rise * sin;
        if course.held.is_some() {
            // 停下来表演或陪人玩时没有目的地管着，自己别漂出屏幕，也别漂得太远或太近。
            let [left, right, above, below] = self.margins(here);
            across *= fence(if across < 0.0 { left } else { right });
            up *= fence(if up > 0.0 { above } else { below });
            let depth = if deep < 0.0 {
                self.z - DEPTH.0
            } else {
                DEPTH.1 - self.z
            };
            deep *= fence(depth + 0.6);
        } else if self.view == View::Top {
            // 大鱼在小屏幕上来不及掉头时，贴着边滑过去，不冲出去。往别的屏幕去则不拦。
            let far = 0.3 * self.length;
            let ahead = |v: f32| v.signum() as f64 * far;
            let blocked = |x, y| !areas.iter().any(|a| contains(a, x, y));
            let [left, right, above, below] = self.margins(here);
            if blocked(self.x + ahead(across), self.y) {
                across *= fence(0.25 + if across < 0.0 { left } else { right });
            }
            if blocked(self.x, self.y - ahead(up)) {
                up *= fence(0.25 + if up > 0.0 { above } else { below });
            }
        }
        self.x += (across * dt) as f64 * self.length;
        self.y -= (up * dt) as f64 * self.length;
        self.z += deep * dt;
    }

    /// 重心到屏幕左、右、上、下边缘还有多远（体长），在外面时为负。
    fn margins(&self, area: Area) -> [f32; 4] {
        [
            self.x - area.x,
            area.x + area.w - self.x,
            self.y - area.y,
            area.y + area.h - self.y,
        ]
        .map(|d| (d / self.length) as f32)
    }

    /// 平时偶尔吐个泡，发呆时勤一些。
    fn breathe(&mut self, course: &Course, dt: f32) {
        self.next_puff -= dt;
        if self.next_puff > 0.0 || course.held.is_some() {
            return;
        }
        let count = 1 + (self.rng.unit() * 2.0) as usize;
        self.puff(count);
        self.next_puff = if course.resting {
            self.rng.range(0.9, 2.4)
        } else {
            self.rng.range(9.0, 20.0)
        };
    }

    fn splash(&mut self, splash: &Splash) {
        if *splash == Splash::default() {
            return;
        }
        #[cfg(test)]
        {
            self.tally[0] += (splash.ripple > 0.0) as usize;
            self.tally[1] += splash.puff + splash.cluster;
        }
        let at = self.snout();
        if splash.ripple > 0.0 {
            self.ripples.drop(at, self.length, splash.ripple);
        }
        if splash.puff > 0 {
            self.bubbles
                .puff(&mut self.rng, at, self.length, splash.puff);
        }
        if splash.cluster > 0 {
            let heading = self.yaw + self.layer.at.yaw;
            self.bubbles
                .cluster(&mut self.rng, at, self.length, heading, splash.cluster);
        }
    }

    /// 动作离屏幕边缘太近，或者整块屏幕都不够施展。
    fn cramped(&self, here: Area) -> bool {
        let tall = if self.view == View::Top { 0.95 } else { 0.70 };
        let [left, right, above, below] = self.margins(here);
        left.min(right) < 0.95
            || above.min(below) < tall
            || left + right < 2.6
            || above + below < 2.0
    }

    /// 重心越过了边上的留白多少（体长），在里面时为 0。
    fn astray(&self, here: Area) -> f32 {
        let nearest = self.margins(here).into_iter().fold(f32::MAX, f32::min);
        (0.30 - nearest).max(0.0)
    }

    /// 收起正在做的动作。反复点播的过 wait 秒再来，只点播一次的就此结束。
    fn halt(&mut self, wait: f32) {
        if self.act.take().is_none() {
            return;
        }
        match &mut self.show {
            Some(show) if show.mode == Playback::Loop => show.wait = wait,
            Some(_) => self.show = None,
            None => self.director.finished(),
        }
    }

    /// 有更要紧的事，动作做不下去了。
    fn disturbed(&self, act: &Act, engaged: bool, here: Area) -> bool {
        let unwanted = !self.routine.on || !self.routine.pool[act.action as usize];
        self.startle > 0.0
            || !self.has_food()
                && (self.over_text > BUSY_TEXT || self.astray(here) > self.from + 0.1)
            || self.show.is_none() && (engaged || unwanted)
    }

    /// 做点播或随机播放的动作，返回这一帧的要求。engaged 表示正在理会光标。
    fn perform(&mut self, engaged: bool, here: Area, dt: f32) -> Option<Demand> {
        self.wary = (self.wary - dt).max(0.0);
        let turning = self.turned != (self.view == View::Top) as u8 as f32;
        let away = |x, y| !contains(&here, x, y);
        let leaving = away(self.x, self.y) || self.target.is_some_and(|t| away(t.x, t.y));
        let now = Context {
            edge: self.cramped(here),
            wary: self.wary > 0.0,
            text: self.over_text,
            busy: engaged || turning || leaving || self.act.is_some() || self.show.is_some(),
        };
        let cue = self
            .director
            .tick(dt, &now, &self.routine, self.variety, &mut self.rng);
        if let Some(act) = &self.act
            && self.disturbed(act, engaged, here)
        {
            self.halt(0.3);
        }
        if self.act.is_none() {
            self.begin(cue, engaged, here, dt);
        }
        let (manner, turned) = (self.manner(), self.yaw_rate * dt);
        let act = self.act.as_mut()?;
        let mut demand = act.step(&manner, turned, dt);
        if self.view == View::Top
            && let Some(demand) = &mut demand
        {
            // 从上方看，宽尾和长鳍会遮住身体的俯仰。潜水或上浮时多走一段。
            use Variety::*;
            demand.pose.lift *= match (self.variety, act.action) {
                (Panda | Goosehead, Action::Peck) => 1.52,
                (Panda | Goosehead, Action::Flash) => 1.32,
                (Betta | Swordtail, Action::Doze) => 1.52,
                (Angelfish, Action::Bubble) => 1.55,
                _ => 1.0,
            };
        }
        if demand.is_none() {
            let wait = self.rng.range(0.8, 1.5);
            self.halt(wait);
        }
        if let Some(demand) = &mut demand
            && self.view == View::Side
        {
            // 靠近屏幕上下沿时，浮沉不能把身子带出去。
            let [.., above, below] = self.margins(here).map(|m| (m - 0.40).max(0.0));
            demand.pose.lift = demand.pose.lift.clamp(-below, above);
        }
        if let Some(swim) = demand.as_mut().and_then(|d| d.swim.as_mut()) {
            // 在屏幕边上被点播时，一边演一边慢慢让回里面。
            let [left, right, above, below] =
                self.margins(here).map(|m| (0.45 - m).clamp(0.0, 0.3));
            swim.drift[0] += 0.8 * (left - right);
            swim.drift[1] += 0.8 * (below - above);
        }
        demand
    }

    /// 到时候了就开始下一个动作。点播的优先，cue 是随机播放选中的。
    fn begin(&mut self, cue: Option<Action>, engaged: bool, here: Area, dt: f32) {
        let clear = self.startle <= 0.0 && (self.over_text <= BUSY_TEXT || self.has_food());
        let astray = self.astray(here);
        let action = match (&mut self.show, cue) {
            (Some(show), _) => {
                show.wait -= dt;
                if show.wait > 0.0 || !clear || !(show.fresh || astray <= 0.0) {
                    if show.mode != Playback::Loop && show.wait < -PATIENCE {
                        self.show = None;
                    }
                    return;
                }
                show.fresh = false;
                show.action
            }
            (None, Some(action)) if clear && !engaged => action,
            (None, Some(_)) => {
                self.director.finished();
                return;
            }
            (None, None) => return,
        };
        let place = Place {
            view: self.view,
            yaw: self.yaw,
            open: self.open_side(here),
            brief: self.show.is_some(),
        };
        self.from = astray;
        self.act = Some(Act::new(action, place, &self.manner(), &mut self.rng));
    }

    /// 盘旋时往哪边转更宽敞：1 为左，-1 为右。
    fn open_side(&mut self, here: Area) -> f32 {
        let radius = self.manner().orbit;
        let (sin, cos) = self.yaw.sin_cos();
        let coin = if self.rng.unit() < 0.5 { 1.0 } else { -1.0 };
        if self.view == View::Side {
            // 圈子落在深度方向上，往离中间近的那边绕。
            let off = self.z - (DEPTH.0 + DEPTH.1) / 2.0;
            return if off.abs() < 0.35 {
                coin
            } else {
                (off * cos).signum()
            };
        }
        let room = |side: f32| {
            let [left, right, above, below] = self.margins(here);
            let (x, up) = (-side * sin * radius, side * cos * radius);
            (left + x).min(right - x).min((above - up).min(below + up))
        };
        // 两边都绕得开就随意。
        if room(coin).min(room(-coin)) > radius + 0.4 || room(coin) >= room(-coin) {
            coin
        } else {
            -coin
        }
    }

    /// 忘掉光标的轨迹。鱼收起来之后不再 `step`，旧坐标不能留在内存里。
    pub fn look_away(&mut self) {
        self.cancel_feed();
        self.grip = None;
        self.gestures = Gestures::default();
        self.rapport.end();
    }

    /// 看一眼光标，快速逼近时受惊逃开。
    fn sense(&mut self, here: Area, cursor: Option<(f64, f64)>, dt: f32, zoom: f64) -> Reading {
        self.numb -= dt;
        let cursor = cursor.filter(|_| self.touch.reads());
        let body = Body {
            points: [0.4, 0.1, -0.2, -0.5, -0.8].map(|s| self.body_point(s)),
            length: self.length,
            scale: here.scale / zoom,
        };
        let reading = self.gestures.watch(&body, cursor, &self.touch, dt);
        #[cfg(test)]
        let reading = self.shown.take().unwrap_or(reading);
        self.shy(&reading, here, cursor);
        reading
    }

    /// 该不该逃。
    fn shy(&mut self, reading: &Reading, here: Area, cursor: Option<(f64, f64)>) {
        if let Some((cx, cy)) = cursor
            && reading.intent == Some(Intent::Rush)
            && self.touch.allows(Intent::Rush)
            && self.numb <= 0.0
        {
            self.flee(here, cx, cy);
        }
    }

    /// 回应光标的意图。点播时专心做动作，身下有文字时也不停下来。
    fn reply(&mut self, reading: &Reading, cursor: Option<(f64, f64)>, dt: f32) -> Option<Demand> {
        let stays = reading.intent != Some(Intent::Stroke);
        let (cx, cy) = match cursor.filter(|_| self.touch.on) {
            Some(at)
                if self.startle <= 0.0
                    && self.show.is_none()
                    && !(stays && self.over_text > BUSY_TEXT) =>
            {
                at
            }
            _ => {
                self.rapport.end();
                return None;
            }
        };
        let (x, y, _) = self.on_screen();
        let sight = Sight {
            view: self.view,
            yaw: self.yaw,
            at: (
                ((cx - x) / self.length) as f32,
                ((y - cy) / self.length) as f32,
            ),
            speed: self.speed,
        };
        let manner = self.manner();
        self.rapport
            .respond(reading, &sight, &manner, &mut self.rng, dt)
    }

    /// 胸鳍划水和长鳍收放。
    fn trail(&mut self, gait: Gait, resting: bool, effort: f32, burst: f32, dt: f32) {
        // 停下来和慢游时划得最起劲，用力摆尾时收起。
        let want = if resting { 1.0 } else { 1.0 - effort };
        let want = gait.row.0 * (want * (1.0 - self.startle)).clamp(0.0, 1.0);
        self.row[1] += (want - self.row[1]) * ease(dt, 0.35);
        self.row[0] = (self.row[0] + gait.row.1 * TAU * dt) % TAU;
        // 停下来把鳍全部张开，游得越快收得越紧。
        let fast = (self.speed * gait.drag / gait.pace * 0.35).min(0.45);
        let want = if resting {
            0.0
        } else {
            fast + burst.max(0.7 * self.startle)
        };
        self.furl += (want.min(1.0) - self.furl) * ease(dt, 0.22);
    }

    fn puff(&mut self, count: usize) {
        let mouth = self.snout();
        self.bubbles.puff(&mut self.rng, mouth, self.length, count);
    }

    /// 光标停着不动时从上方或下方绕过去。
    /// 返回绕行所需的额外角度：观侧时是俯仰，观背时是朝向。
    fn dodge(&self, reading: &Reading, cursor: Option<(f64, f64)>) -> f32 {
        let distance = reading.distance;
        let Some((cx, cy)) = cursor else {
            return 0.0;
        };
        if !self.touch.allows(Intent::Rush) || self.startle > 0.0 || distance > 0.9 {
            return 0.0;
        }
        if self.view == View::Top {
            // 光标在行进方向的左边就往右偏，已经游过去了就不必理会。
            let (dx, up) = (cx - self.x, self.y - cy);
            let (sin, cos) = (self.yaw.sin() as f64, self.yaw.cos() as f64);
            if dx * cos + up * sin < -0.2 * self.length {
                return 0.0;
            }
            let side = if up * cos - dx * sin >= 0.0 {
                -1.0
            } else {
                1.0
            };
            return side * (0.9 - distance) * 1.2;
        }
        // y 轴向下：鱼在光标上方就继续往上。
        let side = if self.y <= cy { 1.0 } else { -1.0 };
        side * (0.9 - distance) * 0.7
    }

    /// 鱼的身体在 (x, y) 处、朝着 heading 时盖住的文字密度。观侧时鱼总是横着的。
    fn text_at(&self, text: Option<&TextMap>, x: f64, y: f64, heading: f32) -> Option<f32> {
        // 比鱼略宽，留出一点余地。
        let (long, wide) = (0.75 * self.length, 0.32 * self.length);
        let (w, h) = if self.view == View::Top {
            let (s, c) = (heading.sin().abs() as f64, heading.cos().abs() as f64);
            ((long * c).hypot(wide * s), (long * s).hypot(wide * c))
        } else {
            (long, wide)
        };
        text?.density([x - w, y - h, x + w, y + h])
    }

    /// 前方有文字时，从上方或下方较空的地方绕过去。返回调整后的俯仰角。
    fn skirt(&self, text: Option<&TextMap>, climb: f32) -> f32 {
        let cost = |rise: f64| {
            let ahead = |far: f64| {
                let x = self.x + self.yaw.cos() as f64 * far * self.length;
                // 离得越远，高度差越能展开。
                let y = self.y - rise * (far / 1.8).min(1.0) * self.length;
                self.text_at(text, x, y, 0.0)
            };
            // 屏幕外按最密的文字算，避免把越界当成绕行。
            [0.9, 1.8]
                .map(|far| ahead(far).unwrap_or(1.0))
                .iter()
                .sum::<f32>()
                / 2.0
        };
        if text.is_none() {
            return climb;
        }
        let straight = cost(climb.tan() as f64 * 1.8);
        if straight < 0.08 {
            return climb;
        }
        let best = [-1.2, -0.8, -0.4, 0.0, 0.4, 0.8, 1.2]
            .map(|rise| (cost(rise) + 0.06 * (rise as f32).abs(), rise))
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((c, rise)) if c < straight - 0.05 => (rise as f32 / 1.8).atan() * 1.4,
            _ => climb,
        }
    }

    /// 观背时前方有文字，就从左边或右边较空的地方绕过去。返回调整后的朝向。
    fn detour(&self, text: Option<&TextMap>, heading: f32) -> f32 {
        if text.is_none() {
            return heading;
        }
        let cost = |turn: f32| {
            let way = heading + turn;
            let (sin, cos) = (way.sin() as f64, way.cos() as f64);
            [0.9, 1.8]
                .map(|far: f64| {
                    let far = far * self.length;
                    let (x, y) = (self.x + cos * far, self.y - sin * far);
                    self.text_at(text, x, y, way).unwrap_or(1.0)
                })
                .iter()
                .sum::<f32>()
                / 2.0
        };
        let straight = cost(0.0);
        if straight < 0.08 {
            return heading;
        }
        let best = [-1.2, -0.8, -0.4, 0.4, 0.8, 1.2f32]
            .map(|turn| (cost(turn) + 0.06 * turn.abs(), turn))
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((c, turn)) if c < straight - 0.05 => heading + turn,
            _ => heading,
        }
    }

    /// 观背时的逃跑去处：背对光标，前面没有余地就往两边偏。
    fn escape(&mut self, here: Area, cx: f64, cy: f64) -> (f64, f64) {
        let (x0, x1, y0, y1) = self.bounds(here);
        let away = (self.y - cy).atan2(self.x - cx) + self.rng.range(-0.4, 0.4) as f64;
        let far = self.rng.range(3.0, 4.5) as f64 * self.length;
        let first = if self.rng.unit() < 0.5 { 1.0 } else { -1.0 };
        let mut best = (0.0, self.x, self.y);
        for turn in [0.0, 0.6, -0.6, 1.2, -1.2, 1.8, -1.8] {
            let (sin, cos) = (away + turn * first).sin_cos();
            let x = (self.x + cos * far).clamp(x0, x1);
            let y = (self.y + sin * far).clamp(y0, y1);
            let room = (x - self.x).hypot(y - self.y) / self.length;
            if room > best.0 {
                best = (room, x, y);
            }
            if room > 2.2 {
                break;
            }
        }
        (best.1, best.2)
    }

    fn flee(&mut self, here: Area, cx: f64, cy: f64) {
        self.cancel_feed();
        let (x0, x1, y0, y1) = self.bounds(here);
        let mut away = if self.x >= cx { 1.0 } else { -1.0 };
        let room = if away > 0.0 { x1 - self.x } else { self.x - x0 };
        // 被逼到屏幕边上时，掉头从旁边钻过去。
        if room < 1.5 * self.length {
            away = -away;
        }
        let up = if self.y <= cy { -1.0 } else { 1.0 };
        let (dx, dy) = (self.rng.range(3.0, 5.0), self.rng.range(0.5, 1.6));
        let (x, y) = if self.view == View::Top {
            self.escape(here, cx, cy)
        } else {
            (
                (self.x + away * dx as f64 * self.length).clamp(x0, x1),
                (self.y + up * dy as f64 * self.length).clamp(y0, y1),
            )
        };
        self.target = Some(Target {
            x,
            y,
            z: (self.z + self.rng.range(-1.0, 0.6)).clamp(DEPTH.0, DEPTH.1),
            left: 4.0,
        });
        self.rest_left = 0.0;
        self.startle = 1.0;
        self.coil = (self.gait().coil, if self.x >= cx { 1.0 } else { -1.0 });
        self.numb = 0.9;
        self.wary = WARY;
        self.rapport.end();
        self.puff(4);
    }

    /// 沿着朝向往前，多远会离开屏幕（体长），最多看 `ROOM` 远。
    fn room(&self, areas: &[Area]) -> f32 {
        let (sin, cos) = (self.yaw.sin() as f64, self.yaw.cos() as f64);
        // 在窄带内提早一个身位收力转向，避免顶着边界横着滑。
        let lead = if self.roam == Roam::Free { 0.0 } else { 1.0 };
        let outside = |far: f32| {
            let far = (far as f64 + lead) * self.length;
            let (x, y) = (self.x + cos * far, self.y - sin * far);
            !areas.iter().any(|a| contains(a, x, y))
        };
        let step = ROOM / 16.0;
        (0..16)
            .map(|i| i as f32 * step)
            .find(|&far| outside(far))
            .unwrap_or(ROOM)
    }

    /// 向 turn 的方向掉头，途中会探出屏幕多远（体长），压到文字也折算在内。
    fn beyond(&self, areas: &[Area], text: Option<&TextMap>, turn: f32) -> f32 {
        let (sin, cos) = (self.yaw.sin() as f64, self.yaw.cos() as f64);
        let side = turn.signum() as f64;
        // 掉头四分之一圈和半圈时吻端的大致位置：(向前, 向转弯一侧)。
        [(0.7, 1.1), (0.0, 1.5)]
            .map(|(ahead, aside)| {
                let aside = aside * side;
                let x = self.x + (cos * ahead - sin * aside) * self.length;
                let y = self.y - (sin * ahead + cos * aside) * self.length;
                let out = nearest(areas, x, y).map_or(0.0, |a| a.distance(x, y) / self.length);
                out as f32 + self.text_at(text, x, y, self.yaw).unwrap_or(0.0)
            })
            .into_iter()
            .fold(0.0, f32::max)
    }

    /// 从鱼看向屏幕上某点的方向。
    fn toward(&self, x: f64, y: f64) -> f32 {
        (self.y - y).atan2(x - self.x) as f32
    }

    /// 目标点的允许范围：左、右、上、下，离屏幕边缘留出身位。
    fn bounds(&self, area: Area) -> (f64, f64, f64, f64) {
        let len = self.natural(area);
        let mx = (len * 1.1).min(area.w * 0.4);
        // 观背时鱼会竖着游，上下也要留出整个身长。
        let my = if self.view == View::Top { 1.1 } else { 0.75 };
        let my = (len * my).min(area.h * 0.4);
        (
            area.x + mx,
            area.x + area.w - mx,
            area.y + my,
            area.y + area.h - my,
        )
    }

    fn steer(
        &mut self,
        areas: &[Area],
        here: Area,
        text: Option<&TextMap>,
        dt: f32,
    ) -> Option<Target> {
        self.settled -= dt;
        let gait = self.gait();
        // 停留的地方出现了文字，就起身离开。
        if self.over_text > 0.3 {
            self.rest_left = 0.0;
        }
        if self.rest_left > 0.0 {
            self.rest_left -= dt;
            return None;
        }
        self.thrust_left -= dt;
        if self.thrust_left <= 0.0 {
            self.thrust = !self.thrust;
            let (min, max) = if self.thrust { gait.thrust } else { gait.glide };
            self.thrust_left = self.rng.range(min, max);
            self.vigor = self.rng.range(0.55, 1.0);
        }
        // 目的地后来有了文字（翻页、切换窗口），重新选一个。
        if self.settled <= 0.0
            && self.startle <= 0.0
            && let Some(t) = self.target
            && self
                .text_at(text, t.x, t.y, self.toward(t.x, t.y))
                .unwrap_or(0.0)
                > 0.3
        {
            self.target = None;
            self.settled = 3.0;
        }
        // 鱼变大后，原来的目的地可能太靠边。
        let area = |t: Target| areas.iter().find(|a| contains(a, t.x, t.y));
        if let Some((x0, x1, y0, y1)) = self.target.and_then(area).map(|a| self.bounds(*a))
            && let Some(t) = &mut self.target
        {
            (t.x, t.y) = (t.x.clamp(x0, x1), t.y.clamp(y0, y1));
        }
        if let Some(mut t) = self.target {
            t.left -= dt;
            self.target = Some(t);
            let (dx, _, dz) = self.way_to(&t);
            let flat = dx.hypot(dz);
            // 判定半径要大于转弯半径。
            // 观背时目的地靠边，不必游到跟前，免得冲出去。
            let edge = self.view == View::Top && flat < 1.7 && self.room(areas) < 1.2;
            let reached = flat <= 0.85 || edge;
            if t.left > 0.0 && !reached && areas.iter().any(|a| contains(a, t.x, t.y)) {
                return Some(t);
            }
            self.target = None;
            if reached
                && self.startle <= 0.0
                && self.over_text < 0.12
                // 半个身子还在屏幕外时不停下来。
                && self.astray(here) <= 0.0
                && self.rng.unit() < gait.rest.0
            {
                self.rest_left = self.rng.range(gait.rest.1, gait.rest.2);
                self.next_puff = self.rng.range(0.6, 1.4);
                return None;
            }
        }

        // 多屏时偶尔去别的屏幕逛逛。
        let area = if areas.len() > 1 && self.rng.unit() < 0.3 {
            areas[(self.rng.unit() * areas.len() as f32) as usize % areas.len()]
        } else {
            here
        };
        let (x0, x1, y0, y1) = self.bounds(area);
        // 有文字分布时多想几个去处，挑一路上文字最少的。
        let top = self.view == View::Top;
        let tries = match (text, top) {
            (Some(_), _) => 40,
            // 观背时哪个方向都行，只要不太近。
            (None, true) => 4,
            (None, false) => 1,
        };
        let mut best: Option<(f32, f64, f64)> = None;
        for i in 0..tries {
            // 大多数时候游向另一侧，形成来回巡游；另有一半候选不受此限，以便找到小块空白。
            let fx = if i % 2 == 0 && !top {
                let left_half = self.x < area.x + area.w * 0.5;
                let cross = self.rng.unit() < 0.8;
                let fx = self.rng.range(0.0, 0.3);
                if left_half == cross { 1.0 - fx } else { fx }
            } else {
                self.rng.unit()
            };
            let x = x0 + (x1 - x0) * fx as f64;
            // 观侧时各种鱼喜欢的水层不同。
            let level = if top { 1.0 } else { gait.level };
            let y = y0 + (y1 - y0) * self.rng.unit().powf(level) as f64;
            let heading = self.toward(x, y);
            let way = |k: f64| {
                let (x, y) = (self.x + (x - self.x) * k, self.y + (y - self.y) * k);
                self.text_at(text, x, y, heading).unwrap_or(0.3)
            };
            let path = [0.2, 0.35, 0.5, 0.65, 0.8].map(way).iter().sum::<f32>() / 5.0;
            // 太近的去处会让鱼原地打转。
            let across = if top { y - self.y } else { 0.0 };
            let far = ((x - self.x).hypot(across) / self.length) as f32;
            let short = (2.5 - far).max(0.0) * 0.12;
            let cost = 2.2 * way(1.0) + 1.6 * path + short + self.rng.range(0.0, 0.3);
            if best.is_none_or(|b| cost < b.0) {
                best = Some((cost, x, y));
            }
        }
        let (_, x, y) = best?;
        let target = Target {
            x,
            y,
            z: self.rng.range(DEPTH.0, DEPTH.1),
            left: self.rng.range(14.0, 24.0),
        };
        self.target = Some(target);
        self.target
    }
}

/// 时间常数为 tau 的指数趋近比例，与帧率无关。
fn ease(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt / tau).exp()
}

/// 把 x 压在 ±most 以内，离上限还远时原样不动。
fn limit(x: f32, most: f32) -> f32 {
    let free = 0.65 * most;
    let over = x.abs() - free;
    if over <= 0.0 {
        return x;
    }
    let rest = most - free;
    (free + rest * (over / rest).tanh()).copysign(x)
}

/// 离边缘 room 个体长时还能往外走多快，1 为不受限制。
fn fence(room: f32) -> f32 {
    ((room - 0.30) / 0.35).clamp(0.0, 1.0)
}

fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

fn contains(a: &Area, x: f64, y: f64) -> bool {
    x >= a.x && x <= a.x + a.w && y >= a.y && y <= a.y + a.h
}

/// 点所在的屏幕；落在屏幕之间的空隙时取最近的一块。
pub fn nearest(areas: &[Area], x: f64, y: f64) -> Option<Area> {
    areas
        .iter()
        .copied()
        .min_by(|a, b| a.distance(x, y).total_cmp(&b.distance(x, y)))
}

/// xorshift64*，行为随机不需要引入依赖。
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fish::Shape;
    use crate::fish::blend::CHANNELS;

    const UHD: Area = Area {
        x: 0.0,
        y: 0.0,
        w: 3840.0,
        h: 2160.0,
        scale: 2.0,
    };

    /// 模拟 10 分钟，逐步检查。
    fn run(areas: &[Area], seed: u64, mut check: impl FnMut(&Fish)) {
        let mut f = Fish::new(areas[0], LENGTH, View::Side, seed);
        for _ in 0..10 * 60 * 60 {
            f.step(areas, None, None, 1.0 / 60.0);
            check(&f);
        }
    }

    #[test]
    fn stays_on_screen_and_moves_smoothly() {
        for seed in 1..=8 {
            let mut last: Option<(f64, f64, f32)> = None;
            run(&[UHD], seed, |f| {
                let (x, y, len) = f.on_screen();
                assert!(x > len * 0.2 && x < UHD.w - len * 0.2, "x={x} 种子 {seed}");
                assert!(y > 0.0 && y < UHD.h, "y={y} 种子 {seed}");
                assert!(f.z > DEPTH.0 - 1.2 && f.z < DEPTH.1 + 1.2, "z={}", f.z);
                if let Some((lx, ly, yaw)) = last {
                    assert!((x - lx).hypot(y - ly) < len * 0.03, "位置跳变");
                    assert!(wrap(f.yaw - yaw).abs() < 0.05, "朝向跳变");
                }
                last = Some((x, y, f.yaw));
            });
        }
    }

    /// 滑块的两端和来回调节，各自平常地游一遍，再一边做动作一边游一遍。
    const SIZES: [([f64; 2], bool); 6] = [
        ([72.0, 72.0], false),
        ([450.0, 450.0], false),
        ([72.0, 450.0], false),
        ([72.0, 72.0], true),
        ([450.0, 450.0], true),
        ([72.0, 450.0], true),
    ];

    /// 开着随机播放，另外每 7 秒不管在哪里都点播一个动作。
    fn perform_now_and_then(f: &mut Fish, acting: bool, frame: usize) {
        if acting && frame.is_multiple_of(420) {
            f.set_routine(Routine::default());
            f.play(Action::ALL[frame / 420 % Action::COUNT].0, false);
        }
    }

    /// 滑块的两端，加上边游边来回调节。大鱼在小屏幕上转身时可以短暂探出去一点。
    #[test]
    fn any_size_stays_on_screen() {
        let small = Area {
            w: 1366.0,
            h: 768.0,
            scale: 1.0,
            ..UHD
        };
        for area in [UHD, small] {
            for (sizes, acting) in SIZES {
                let mut f = Fish::new(area, sizes[0], View::Side, 5);
                let (frames, mut outside) = (60 * 300, 0usize);
                for i in 0..frames {
                    f.set_length(sizes[i / 90 % 2]);
                    perform_now_and_then(&mut f, acting, i);
                    f.step(&[area], None, None, 1.0 / 60.0);
                    let (x, y, len) = f.on_screen();
                    assert!(len > 50.0 * area.scale && len < 600.0 * area.scale);
                    let out = (-x).max(x - area.w).max(-y).max(y - area.h) / len;
                    assert!(out < 0.5, "探出 {out} {sizes:?} {area:?} {acting}");
                    outside += (out > 0.0) as usize;
                }
                assert!(outside < frames / 100, "{outside} {sizes:?} {area:?}");
            }
        }
    }

    /// 小鱼停在屏幕下沿时突然调到最大，应当往里让，而不是一直切在外面。
    #[test]
    fn moves_inward_after_growing() {
        let area = Area {
            w: 1920.0,
            h: 1080.0,
            scale: 1.0,
            ..UHD
        };
        for seed in 1..=8 {
            let mut f = Fish::new(area, 72.0, View::Side, seed);
            (f.y, f.rest_left) = (1020.0, 8.0);
            f.set_length(450.0);
            for _ in 0..60 * 12 {
                f.step(&[area], None, None, 1.0 / 60.0);
            }
            assert!(f.y < 1080.0 - 0.45 * f.length, "种子 {seed} y={}", f.y);
        }
    }

    #[test]
    fn swims_back_and_forth() {
        for seed in 1..=8 {
            let (mut side, mut crossings) = (0, 0);
            run(&[UHD], seed, |f| {
                let now = if f.x < UHD.w * 0.3 {
                    -1
                } else if f.x > UHD.w * 0.7 {
                    1
                } else {
                    return;
                };
                crossings += (now != side) as i32;
                side = now;
            });
            assert!(
                (15..90).contains(&crossings),
                "10 分钟内往返 {crossings} 次"
            );
        }
    }

    #[test]
    fn visits_other_screens_and_survives_unplugging() {
        let right = Area {
            x: 3840.0,
            y: 300.0,
            w: 1920.0,
            h: 1080.0,
            scale: 1.0,
        };
        let mut visited = false;
        run(&[UHD, right], 3, |f| visited |= f.x > right.x + 300.0);
        assert!(visited);

        let mut f = Fish::new(right, LENGTH, View::Side, 1);
        for _ in 0..60 * 60 {
            f.step(&[UHD], None, None, 1.0 / 60.0);
        }
        assert!(contains(&UHD, f.x, f.y), "屏幕拔掉后应游回来");
        f.step(&[], None, None, 1.0 / 60.0);
    }

    #[test]
    fn roam_uses_whole_rows_and_keeps_the_size_preference() {
        let screen = Area {
            x: -1920.0,
            y: -701.0,
            w: 1920.0,
            h: 1082.0,
            scale: 1.5,
        };
        assert_eq!(Roam::Free.area(screen), screen);
        for (roam, y) in [(Roam::Top, -701.0), (Roam::Bottom, 21.0)] {
            let band = roam.area(screen);
            assert_eq!(
                band,
                Area {
                    y,
                    h: 360.0,
                    ..screen
                }
            );
            let mut f = Fish::new(screen, LENGTH, View::Top, 21);
            f.set_roam(roam);
            let mut last = 0.0;
            for base in [72.0, 110.0, 145.0, LENGTH, 250.0, 450.0] {
                f.set_length(base);
                f.hold(screen, DT);
                assert!(last < f.length() && f.length() < band.h * 0.5);
                assert_eq!(f.position(), (-960.0, y + 180.0));
                last = f.length();
            }
            f.enter(screen);
            assert!(contains(&band, f.x, f.y));
            f.puff(3);
            f.bubbles.step(0.5, 1.0);
            assert!(f.bubbles().next().is_some());
            f.set_roam(Roam::Free);
            assert!(f.bubbles().next().is_none());
            for _ in 0..600 {
                f.step(&[screen], None, None, DT);
            }
            assert!((f.length() - 450.0 * screen.scale).abs() < 0.01);
        }
    }

    /// 上下错位、不同缩放的竖屏和横屏。检查真实运动输出，不依赖合成器裁剪。
    #[test]
    fn roam_stays_on_one_screen_during_actions_and_escape() {
        let portrait = Area {
            x: -1080.0,
            y: -720.0,
            w: 1080.0,
            h: 1920.0,
            scale: 1.5,
        };
        let laptop = Area {
            w: 1366.0,
            h: 768.0,
            scale: 1.0,
            ..UHD
        };
        let screens = [portrait, laptop];
        for variety in bodies() {
            for screen in screens {
                let mut f = Fish::new(screen, 600.0, View::Side, 17);
                f.set_variety(variety);
                f.set_routine(Routine::default());
                for (roam, view) in [(Roam::Bottom, View::Side), (Roam::Top, View::Top)] {
                    f.set_roam(roam);
                    f.set_view(view);
                    let band = roam.area(screen);
                    let mut jumps = Jumps::new(format!("{roam:?} {view:?} {variety:?}"));
                    for i in 0..Action::COUNT * 420 {
                        perform_now_and_then(&mut f, true, i);
                        if i % 420 == 300 {
                            f.flee(band, f.x + f.length, f.y);
                        }
                        f.step(&screens, None, None, DT);
                        jumps.check(&f);
                        let (x, y, len) = f.on_screen();
                        assert!(contains(&band, x, y));
                        assert_eq!(nearest(&screens, f.x, f.y), Some(screen));
                        assert!(len > 0.0 && len < band.h);
                        if i % 10 == 0 {
                            let (points, nose, _) = f.probe();
                            for (x, y) in points.into_iter().chain([nose]) {
                                assert!(contains(&band, x, y), "{variety:?} {roam:?} {i}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rests_and_blows_bubbles() {
        let (mut resting, mut frames, mut bubbles) = (0, 0, 0);
        for seed in 1..=4 {
            run(&[UHD], seed, |f| {
                frames += 1;
                resting += (f.rest_left > 0.0) as i32;
                bubbles += (f.bubbles().count() > 0) as i32;
            });
        }
        let share = resting as f32 / frames as f32;
        assert!((0.02..0.25).contains(&share), "发呆时间占比 {share}");
        assert!(
            bubbles > frames / 20 && bubbles < frames * 3 / 4,
            "{bubbles}/{frames}"
        );
    }

    /// 光标从不同方向快速扫向鱼，鱼应当逃开，而且不跑出屏幕。
    #[test]
    fn flees_from_fast_cursor() {
        let dt = 1.0 / 60.0;
        for seed in 1..=24u64 {
            let mut f = Fish::new(UHD, LENGTH, View::Side, seed);
            for _ in 0..60 * (3 + seed * 2) {
                f.step(&[UHD], None, None, dt);
            }
            let angle = seed as f64 * 0.9;
            let (mut startled, mut fastest, mut farthest) = (false, 0f32, 0f64);
            let mut held = None;
            for i in 0..240 {
                // 半秒内从 900 像素外扫到鱼的位置，然后停住。
                let (x, y, _) = f.on_screen();
                let left = 900.0 * (1.0 - i as f64 / 30.0);
                let cursor = if i < 30 {
                    Some((x + angle.cos() * left, y + angle.sin() * left))
                } else {
                    held
                };
                held = cursor;
                f.step(&[UHD], cursor, None, dt);
                startled |= f.startle > 0.5;
                fastest = fastest.max(f.speed);
                if let (true, Some((cx, cy))) = (i >= 30, cursor) {
                    farthest = farthest.max((f.x - cx).hypot(f.y - cy) / f.length);
                }
                let (x, y, len) = f.on_screen();
                assert!(x > -len * 0.3 && x < UHD.w + len * 0.3, "种子 {seed} x={x}");
                assert!(y > -len * 0.3 && y < UHD.h + len * 0.3, "种子 {seed} y={y}");
            }
            assert!(startled && fastest > 1.4, "种子 {seed} 最快 {fastest}");
            assert!(farthest > 1.5, "种子 {seed} 最远只逃开 {farthest}");
        }
    }

    #[test]
    fn click_scares_even_during_feeding_and_does_not_need_a_fast_pass() {
        for view in [View::Side, View::Top] {
            let mut f = Fish::new(UHD, LENGTH, view, 9);
            f.set_touch(Touch {
                parts: [false; Intent::COUNT],
                ..Touch::default()
            });
            assert!(f.feed());
            let (x, y, _) = f.on_screen();
            let mut p = Press::new((x - 65.0, y), UHD.scale);
            p.update((x - 61.0, y + 1.0), true);
            assert!(!p.dragged);
            f.step_at_zoom(&[UHD], None, None, DT, 1.0, Some(p));
            assert_eq!(f.mood(), Some(Intent::Rush));
            assert!(f.target.unwrap().x > x);
            assert!(f.playing().is_none() && f.grip.is_none());
            assert!(f.ripples().next().is_some());
            let mut fastest = 0.0_f32;
            for _ in 0..120 {
                f.step(&[UHD], None, None, DT);
                fastest = fastest.max(f.speed);
            }
            assert!(fastest > 1.4, "{view:?} {fastest}");
            assert!(f.mood().is_none());
        }
    }

    #[test]
    fn drag_keeps_the_offset_wriggles_and_releases_without_a_second_scare() {
        for (variety, _, name) in Variety::ALL {
            for view in [View::Side, View::Top] {
                let mut f = Fish::new(UHD, LENGTH, view, 1);
                f.set_variety(variety);
                f.play(Action::Flash, false);
                for _ in 0..24 {
                    f.step(&[UHD], None, None, DT);
                }
                let (x, y, _) = f.on_screen();
                let mut pending = Some(Press::new((x + 30.0, y - 4.0), UHD.scale));
                let mut arch = 0.0_f32;
                let mut tail = (f32::MAX, f32::MIN);
                for i in 0..=90 {
                    let dx = f64::from(i.min(45)) * 12.0;
                    let at = (x + 30.0 + dx, y - 4.0 - 0.5 * dx);
                    pending.as_mut().unwrap().update(at, i == 90);
                    f.step_at_zoom(&[UHD], Some(at), None, DT, 1.0, Press::sample(&mut pending));
                    let (u, v, _) = f.on_screen();
                    assert!(
                        (u - x - dx).hypot(v - y + 0.5 * dx) < 1e-5,
                        "{name} {view:?} {i}"
                    );
                    assert!(f.mood().is_none() && f.playing().is_none());
                    if i > 45 {
                        let pose = f.pose();
                        arch = arch.max(pose.arch.abs());
                        let z = spine(&pose).points[27][2];
                        tail = (tail.0.min(z), tail.1.max(z));
                    }
                }
                assert!(
                    arch > 0.15 && tail.1 - tail.0 > 0.03,
                    "{name} {view:?} {arch} {tail:?}"
                );
                assert!(pending.is_none() && f.grip.is_none());
                assert!(f.ripples().next().is_some());
                let mut jumps = Jumps::new(format!("{view:?} {name}"));
                jumps.check(&f);
                for _ in 0..90 {
                    f.step(&[UHD], None, None, DT);
                    jumps.check(&f);
                }
                assert!(f.pose().arch.abs() < 0.01 && f.speed > 0.1);
            }
        }
    }

    #[test]
    fn a_held_fish_turns_its_flank_into_view_only_from_the_side() {
        for view in [View::Side, View::Top] {
            let mut f = Fish::new(UHD, LENGTH, view, 1);
            f.yaw = 1.45;
            let mut pending = Some(Press::new(f.position(), UHD.scale));
            for _ in 0..60 {
                f.step_at_zoom(&[UHD], None, None, DT, 1.0, Press::sample(&mut pending));
            }
            match view {
                View::Side => assert!(f.pose().yaw.cos() > 0.9),
                View::Top => assert!((f.pose().yaw - 1.45).abs() < 0.01),
            }
        }
    }

    #[test]
    fn grabbing_a_fish_as_it_enters_keeps_the_grab_point() {
        let mut f = Fish::new(UHD, LENGTH, View::Side, 3);
        f.x = -20.0;
        f.yaw = 0.0;
        let (x, y, _) = f.on_screen();
        let mut p = Press::new((35.0, y), UHD.scale);
        p.update((55.0, y), false);
        f.step_at_zoom(&[UHD], None, None, DT, 1.0, Some(p));
        assert!((f.on_screen().0 - x - 20.0).abs() < 0.01);
    }

    #[test]
    fn dragging_across_a_seam_or_onto_the_outer_edge_does_not_jump() {
        let left = Area { x: -UHD.w, ..UHD };
        let mut f = Fish::new(UHD, LENGTH, View::Side, 3);
        let mut pending = Some(Press::new(f.position(), UHD.scale));
        for x in [
            55.0,
            1.0,
            -1.0,
            -40.0,
            UHD.w - 1.0,
            UHD.w + 1.0,
            UHD.w + 1500.0,
            900.0,
        ] {
            pending.as_mut().unwrap().update((x, 800.0), false);
            f.step_at_zoom(
                &[UHD, left],
                None,
                None,
                DT,
                1.0,
                Press::sample(&mut pending),
            );
            let (u, v, length) = f.on_screen();
            assert!((u - x.min(UHD.w - length * 0.5)).abs() < 0.01 && (v - 800.0).abs() < 0.01);
        }
        f.step(&[UHD, left], None, None, DT);
        assert!(!f.held() && f.mood().is_none());
    }

    #[test]
    fn drag_respects_screens_bands_and_cancellation() {
        let left = Area {
            x: -1080.0,
            y: -700.0,
            w: 1080.0,
            h: 1920.0,
            scale: 1.5,
        };
        for roam in [Roam::Free, Roam::Top, Roam::Bottom] {
            let mut f = Fish::new(UHD, LENGTH, View::Top, 11);
            f.set_roam(roam);
            f.step(&[UHD], None, None, DT);
            let (x, y, _) = f.on_screen();
            let mut p = Press::new((x, y), UHD.scale);
            p.update((-540.0, 210.0), false);
            f.step_at_zoom(&[UHD, left], None, None, DT, 1.0, Some(p));
            let (u, v, _) = f.on_screen();
            assert!(contains(&roam.area(left), u, v));
            f.set_touch(Touch {
                on: false,
                ..Default::default()
            });
            p.update((x, y), true);
            f.step_at_zoom(&[UHD, left], None, None, DT, 1.0, Some(p));
            assert!(f.grip.is_none() && f.mood().is_none());
            assert!(f.on_screen().0 < 0.0);
        }
    }

    #[test]
    fn ignores_still_cursor() {
        let mut f = Fish::new(UHD, LENGTH, View::Side, 2);
        for _ in 0..60 * 120 {
            f.step(&[UHD], Some((1920.0, 1080.0)), None, 1.0 / 60.0);
            assert_eq!(f.startle, 0.0, "光标不动时不应受惊");
        }
    }

    #[test]
    fn enters_from_outside() {
        for seed in 1..=8 {
            let mut f = Fish::new(UHD, LENGTH, View::Side, seed);
            f.enter(UHD);
            let (x, _, len) = f.on_screen();
            assert!(x < -len || x > UHD.w + len, "应从屏幕外开始");
            for _ in 0..60 * 6 {
                f.step(&[UHD], None, None, 1.0 / 60.0);
            }
            assert!(f.x > 0.0 && f.x < UHD.w, "种子 {seed}：6 秒后仍在屏幕外");
        }
    }

    /// 观背时各个方向都要游到，而且走得平滑、不出屏幕，也不会一直贴着某一角。
    #[test]
    fn top_view_swims_in_every_direction() {
        let mut headings = [0; 8];
        for seed in 1..=8 {
            let mut f = Fish::new(UHD, LENGTH, View::Top, seed);
            let mut last = f.on_screen();
            let mut quarters = [0; 4];
            for _ in 0..60 * 300 {
                let yaw = f.yaw;
                f.step(&[UHD], None, None, 1.0 / 60.0);
                let (x, y, len) = f.on_screen();
                assert!(x > 0.3 * len && x < UHD.w - 0.3 * len, "x={x} 种子 {seed}");
                assert!(y > 0.3 * len && y < UHD.h - 0.3 * len, "y={y} 种子 {seed}");
                assert!(f.z > DEPTH.0 - 0.5 && f.z < DEPTH.1 + 0.5, "z={}", f.z);
                let moved = (x - last.0, y - last.1);
                assert!(moved.0.hypot(moved.1) < len * 0.03, "位置跳变");
                assert!(wrap(f.yaw - yaw).abs() < 0.05, "朝向跳变");
                // 头朝哪边就往哪边走，不能横着漂。
                if f.speed > 0.4 {
                    let along = moved.0 * f.yaw.cos() as f64 - moved.1 * f.yaw.sin() as f64;
                    assert!(along > 0.95 * moved.0.hypot(moved.1), "横着漂");
                }
                last = (x, y, len);
                headings[(f.yaw.rem_euclid(TAU) / TAU * 8.0) as usize % 8] += 1;
                let side = |v: f64, size: f64| (v > size / 2.0) as usize;
                quarters[side(x, UHD.w) + 2 * side(y, UHD.h)] += 1;
            }
            assert!(quarters.iter().all(|&n| n > 60 * 300 / 20), "{quarters:?}");
        }
        assert!(headings.iter().all(|&n| n > 60 * 2400 / 30), "{headings:?}");
    }

    #[test]
    fn top_view_any_size_stays_on_screen() {
        let small = Area {
            w: 1366.0,
            h: 768.0,
            scale: 1.0,
            ..UHD
        };
        for area in [UHD, small] {
            for (sizes, acting) in SIZES {
                let mut f = Fish::new(area, sizes[0], View::Top, 5);
                let (frames, mut outside, mut worst) = (60 * 300, 0usize, 0f64);
                for i in 0..frames {
                    f.set_length(sizes[i / 90 % 2]);
                    perform_now_and_then(&mut f, acting, i);
                    f.step(&[area], None, None, 1.0 / 60.0);
                    let (x, y, len) = f.on_screen();
                    let out = (-x).max(x - area.w).max(-y).max(y - area.h) / len;
                    worst = worst.max(out);
                    outside += (out > 0.0) as usize;
                }
                println!(
                    "{sizes:?} 动作 {acting} {}x{} 越界 {outside}/{frames} 最多 {worst:.2}",
                    area.w, area.h
                );
                // 最大的鱼在小屏幕上占了六成高，掉头时难免探出去一点。
                assert!(worst < 0.2 && outside < frames / 40);
            }
        }
    }

    /// 每种鱼的游法和个头不同，都要待在屏幕里；中途换鱼时位置不动。
    #[test]
    fn every_kind_stays_on_screen() {
        for (view, seed) in [(View::Side, 4), (View::Top, 9)] {
            let mut f = Fish::new(UHD, LENGTH, view, seed);
            for (variety, _, name) in Variety::ALL {
                let before = f.position();
                f.set_variety(variety);
                assert_eq!(f.position(), before);
                let want = LENGTH * UHD.scale * variety.shape().gait().size;
                let (mut outside, mut path) = (0, 0.0);
                for _ in 0..60 * 90 {
                    let (lx, ly) = f.position();
                    f.step(&[UHD], None, None, 1.0 / 60.0);
                    let (x, y) = f.position();
                    path += (x - lx).hypot(y - ly) / want;
                    outside += (!contains(&UHD, x, y)) as usize;
                    assert!((f.length / want - 1.0).abs() < 0.02, "{name} {}", f.length);
                }
                println!("{name} {view:?}：越界 {outside} 帧，游了 {path:.0} 个身长");
                assert!(
                    outside < 60 && path > 15.0,
                    "{name} {view:?} {outside} {path}"
                );
            }
        }
    }

    /// 各种鱼的动作要有区别，而且都不能过分：转身的快慢和侧倾。
    #[test]
    fn kinds_move_in_their_own_way() {
        // 平静时的转身速度，取第 98 百分位，不受个别瞬间影响。
        let turning = |variety: Variety| {
            let mut f = Fish::new(UHD, LENGTH, View::Top, 3);
            f.set_variety(variety);
            let mut rates = Vec::new();
            for _ in 0..60 * 180 {
                f.step(&[UHD], None, None, 1.0 / 60.0);
                rates.push(f.yaw_rate.abs());
            }
            rates.sort_by(f32::total_cmp);
            rates[rates.len() * 98 / 100]
        };
        let [pearl, koi, betta, minnow] = [
            Variety::Pearl,
            Variety::Kohaku,
            Variety::Paradise,
            Variety::Minnow,
        ]
        .map(turning);
        println!("转身 珍珠 {pearl:.2} 锦鲤 {koi:.2} 斗鱼 {betta:.2} 白云金丝 {minnow:.2}");
        assert!(pearl < koi * 0.8 && koi * 1.15 < betta && betta * 1.15 < minnow);

        for (variety, _, name) in Variety::ALL {
            for view in [View::Side, View::Top] {
                let mut f = Fish::new(UHD, LENGTH, view, 8);
                f.set_variety(variety);
                let mut startled = false;
                for i in 0..60 * 40 {
                    // 每 5 秒吓它一次。
                    let (x, y, len) = f.on_screen();
                    let left = (30 - i % 300).max(0) as f64 / 30.0;
                    let cursor = (x + (left * 3.0 - 0.1) * len, y);
                    f.step(&[UHD], (i % 300 < 60).then_some(cursor), None, 1.0 / 60.0);
                    startled |= f.startle > 0.5;
                    let p = f.pose();
                    assert!(
                        p.yaw.is_finite() && p.row[1] <= 1.0 && p.furl <= 1.0,
                        "{name}"
                    );
                    assert!(
                        variety.shape() == Shape::Koi || p.roll.abs() < 0.7,
                        "{name}"
                    );
                }
                assert!(startled, "{name} 没有受惊");
            }
        }
    }

    /// 来回切换视角时画面不能跳，切完要回到各自的游法。
    #[test]
    fn switching_view_is_smooth() {
        for seed in 1..=8 {
            let mut f = Fish::new(UHD, LENGTH, View::Side, seed);
            let mut last = (f.on_screen(), f.tilt());
            for i in 0..60 * 120 {
                // 有时还没转完就又切回来。
                let every = if i < 60 * 60 { 420 } else { 50 };
                f.set_view(if i / every % 2 == 0 {
                    View::Side
                } else {
                    View::Top
                });
                f.step(&[UHD], None, None, 1.0 / 60.0);
                let ((x, y, len), tilt) = (f.on_screen(), f.tilt());
                let (lx, ly, _) = last.0;
                assert!((x - lx).hypot(y - ly) < len * 0.05, "位置跳变 种子 {seed}");
                assert!((tilt - last.1).abs() < 0.03, "镜头跳变");
                assert!(
                    x > 0.0 && x < UHD.w && y > 0.0 && y < UHD.h,
                    "{x},{y} 种子 {seed}"
                );
                assert!(f.z > DEPTH.0 - 1.5 && f.z < DEPTH.1 + 1.5, "z={}", f.z);
                last = ((x, y, len), tilt);
            }
            f.set_view(View::Side);
            for _ in 0..60 * 3 {
                f.step(&[UHD], None, None, 1.0 / 60.0);
            }
            assert_eq!(f.tilt(), TILT);
        }
    }

    /// 观背时光标从各个方向扫来，鱼都要逃开；光标停着时只是绕过去。
    #[test]
    fn top_view_minds_the_cursor() {
        let dt = 1.0 / 60.0;
        for seed in 1..=24u64 {
            let mut f = Fish::new(UHD, LENGTH, View::Top, seed);
            for _ in 0..60 * (3 + seed * 2) {
                f.step(&[UHD], None, None, dt);
            }
            let angle = seed as f64 * 0.9;
            let (mut startled, mut farthest) = (false, 0f64);
            let mut held = None;
            for i in 0..240 {
                let (x, y, len) = f.on_screen();
                let left = 900.0 * (1.0 - i as f64 / 30.0);
                let cursor = if i < 30 {
                    Some((x + angle.cos() * left, y + angle.sin() * left))
                } else {
                    held
                };
                held = cursor;
                f.step(&[UHD], cursor, None, dt);
                startled |= f.startle > 0.5;
                if let (true, Some((cx, cy))) = (i >= 30, cursor) {
                    farthest = farthest.max((f.x - cx).hypot(f.y - cy) / f.length);
                }
                assert!(x > -len * 0.3 && x < UHD.w + len * 0.3, "种子 {seed} x={x}");
                assert!(y > -len * 0.3 && y < UHD.h + len * 0.3, "种子 {seed} y={y}");
            }
            assert!(startled && farthest > 1.5, "种子 {seed} 只逃开 {farthest}");
        }

        // 停在屏幕中央的光标，被鱼身压住的时间应当明显变少。
        let covered = |shy: bool| {
            let mut frames = 0;
            for seed in 1..=6 {
                let mut f = Fish::new(UHD, LENGTH, View::Top, seed);
                for i in 0..60 * 300 {
                    let cursor = (UHD.w / 2.0, UHD.h / 2.0);
                    f.step(&[UHD], shy.then_some(cursor), None, dt);
                    assert_eq!(f.startle, 0.0, "光标不动时不应受惊");
                    let near = |s: f32| {
                        let (x, y) = f.body_point(s);
                        (x - cursor.0).hypot(y - cursor.1) < 0.15 * f.length
                    };
                    frames += (i > 600 && [0.4, 0.1, -0.2, -0.5].map(near).contains(&true)) as i32;
                }
            }
            frames
        };
        let (before, after) = (covered(false), covered(true));
        println!("压住光标的帧数 {before} -> {after}");
        assert!(after < before / 2, "{before} -> {after}");
    }

    /// 统计鱼身盖住文字的时间占比，以及经过时的最低不透明度。
    fn time_over(map: &TextMap, view: View, avoid: bool) -> (f32, f32) {
        let (mut over, mut frames, mut faintest) = (0, 0, 1f32);
        for seed in 1..=6 {
            let mut f = Fish::new(UHD, LENGTH, view, seed);
            for _ in 0..60 * 300 {
                f.step(&[UHD], None, avoid.then_some(map), 1.0 / 60.0);
                frames += 1;
                over += (f.text_at(Some(map), f.x, f.y, f.yaw).unwrap_or(0.0) > 0.25) as i32;
                faintest = faintest.min(f.opacity());
                assert!(f.x > -100.0 && f.x < UHD.w + 100.0 && f.y > 0.0 && f.y < UHD.h);
            }
        }
        (over as f32 / frames as f32, faintest)
    }

    const SCREEN: [i32; 4] = [0, 0, 3840, 2160];

    #[test]
    fn avoids_text_when_there_is_room() {
        // 左侧列表加中间正文，右侧三成空白。
        let page = TextMap::from_fn(SCREEN, 32, |x, _| x < 500 || (900..2700).contains(&x));
        // 上下两段文字，中间留一条通道。
        let bands = TextMap::from_fn(SCREEN, 32, |_, y| !(800..1500).contains(&y));
        for (name, map, view, limit) in [
            ("页面", &page, View::Side, 0.15),
            ("通道", &bands, View::Side, 0.12),
            ("观背页面", &page, View::Top, 0.15),
            ("观背通道", &bands, View::Top, 0.15),
        ] {
            let (before, _) = time_over(map, view, false);
            let (after, _) = time_over(map, view, true);
            println!("{name}：盖住文字的时间 {before:.2} -> {after:.2}");
            assert!(
                after < limit && after < before * 0.3,
                "{name} {before} -> {after}"
            );
        }
    }

    #[test]
    fn fades_and_keeps_moving_when_text_is_everywhere() {
        let full = TextMap::from_fn(SCREEN, 32, |_, _| true);
        let mut f = Fish::new(UHD, LENGTH, View::Side, 3);
        let (mut left, mut right) = (f64::MAX, f64::MIN);
        for i in 0..60 * 120 {
            f.step(&[UHD], None, Some(&full), 1.0 / 60.0);
            (left, right) = (left.min(f.x), right.max(f.x));
            assert!(i < 120 || f.opacity() < 0.45);
        }
        assert!(right - left > 1500.0, "应当继续巡游，而不是困在原地");
    }

    #[test]
    fn top_view_does_not_steer_into_the_edge_on_a_full_page() {
        let full = TextMap::from_fn(SCREEN, 32, |_, _| true);
        let mut f = Fish::new(UHD, LENGTH, View::Top, 11);
        f.x = UHD.w * 0.5;
        f.y = 0.5 * f.length;
        assert_eq!(f.detour(Some(&full), 0.0), 0.0);
    }

    #[test]
    fn dense_text_does_not_drive_the_fish_off_screen() {
        let area = Area {
            w: 1920.0,
            h: 1080.0,
            scale: 1.5,
            ..UHD
        };
        let full = TextMap::from_fn([0, 0, 1920, 1080], 24, |_, _| true);
        for length in [LENGTH, 450.0, 600.0] {
            let mut f = Fish::new(area, length, View::Side, 11);
            // 贴近底边、目标在上方。屏幕外看不到文字，不能被当作空白通道。
            f.y = area.h - 0.4 * f.length;
            assert!(f.skirt(Some(&full), 0.1) > 0.0);
            for _ in 0..60 * 120 {
                f.step(&[area], None, Some(&full), DT);
                let (x, y, _) = f.on_screen();
                assert!(contains(&area, x, y), "体长 {length} 游出屏幕 ({x}, {y})");
            }
        }
    }

    const DT: f32 = 1.0 / 60.0;
    /// 首发的三种代表鱼，加上最灵活的白云金丝。
    const MODELS: [Variety; 4] = [
        Variety::Kohaku,
        Variety::Panda,
        Variety::Paradise,
        Variety::Minnow,
    ];

    /// 一条已经在屏幕中间平稳游着的鱼。
    fn cruising(variety: Variety, view: View, seed: u64) -> Fish {
        cruising_at(LENGTH, variety, view, seed)
    }

    fn cruising_at(length: f64, variety: Variety, view: View, seed: u64) -> Fish {
        let mut f = Fish::new(UHD, length, view, seed);
        f.set_variety(variety);
        for _ in 0..60 * 3 {
            f.step(&[UHD], None, None, DT);
        }
        (f.x, f.y, f.z) = (UHD.w / 2.0, UHD.h / 2.0, -0.3);
        f
    }

    /// 脊柱中段到尾柄的方向变化（弧度）：[水平, 竖直]，即身体弯了多少。
    fn curl(pose: &Pose) -> [f32; 2] {
        let turns = spine(&Pose {
            amplitude: 0.0,
            ..*pose
        })
        .turns;
        [0, 1].map(|axis| turns[21][axis] - turns[9][axis])
    }

    /// 单独做一遍动作，取各项特征的峰值。
    fn features(action: Action, variety: Variety, view: View, seed: u64) -> [f32; 13] {
        let mut f = cruising(variety, view, seed);
        f.tally = [0; 2];
        f.play(action, false);
        let mut top = [0f32; 13];
        let (mut last, mut time) = (f.yaw, 0);
        let mut turned = 0.0;
        loop {
            f.step(&[UHD], None, None, DT);
            if f.playing().is_none() {
                break;
            }
            time += 1;
            turned += wrap(f.yaw - last);
            last = f.yaw;
            let (p, o) = (f.pose(), &f.layer.at);
            let [bend, arch] = curl(&p);
            // 前半秒还带着原来的游速和转弯。
            let settled = (time > 30) as u8 as f32;
            let now = [
                p.pitch,
                -p.pitch,
                p.roll.abs(),
                arch.max(0.0),
                (-arch).max(0.0),
                bend.abs() * settled,
                p.flare.max(0.0),
                p.mouth,
                p.gleam,
                f.speed.abs() * settled,
                o.lift.abs(),
            ];
            for (top, now) in top.iter_mut().zip(now) {
                *top = top.max(now);
            }
        }
        top[11] = f.tally[0] as f32;
        top[12] = f.tally[1] as f32;
        // 累计转向按整圈计。
        top[9] = top[9].max(turned.abs() / TAU);
        top
    }

    /// 各项特征小于这个值就算没有，相差的比例按它打底，免得拿噪声比噪声。
    const NOISE: [f32; 13] = [
        0.12, 0.12, 0.15, 0.12, 0.12, 0.30, 0.15, 0.15, 0.15, 0.25, 0.10, 0.5, 2.0,
    ];

    /// 任意两个动作都要在至少两个方面明显不同，不能只是摆尾快慢的差别。
    #[test]
    fn actions_are_distinct() {
        for view in [View::Side, View::Top] {
            for variety in &MODELS[..3] {
                let all = Action::ALL.map(|(action, ..)| features(action, *variety, view, 7));
                for (i, a) in all.iter().enumerate() {
                    println!("{variety:?} {view:?} {} {a:.2?}", Action::ALL[i].2);
                    for (j, b) in all.iter().enumerate().skip(i + 1) {
                        let differ = (0..a.len())
                            .filter(|&k| {
                                let most = a[k].max(b[k]);
                                most > NOISE[k] && (a[k] - b[k]).abs() / most >= 0.35
                            })
                            .count();
                        let (a, b) = (Action::ALL[i].2, Action::ALL[j].2);
                        assert!(
                            differ >= 2,
                            "{variety:?} {view:?} {a} 与 {b} 只差 {differ} 项"
                        );
                    }
                }
            }
        }
    }

    /// 同一个动作每次都不完全一样。
    #[test]
    fn actions_vary_between_performances() {
        for (action, _, name) in Action::ALL {
            let mut lengths = Vec::new();
            for seed in 1..=6 {
                let mut f = cruising(Variety::Kohaku, View::Side, seed);
                f.play(action, false);
                let mut frames = 0;
                while f.playing().is_some() {
                    f.step(&[UHD], None, None, DT);
                    frames += 1;
                }
                lengths.push(frames);
            }
            lengths.sort();
            println!("{name} {lengths:?}");
            assert!(lengths[5] as f32 > lengths[0] as f32 * 1.03, "{name}");
        }
    }

    /// 动作 250 毫秒内就看得出来，盘旋确实走满一圈，吐泡至少三簇。
    #[test]
    fn actions_start_at_once_and_do_what_they_say() {
        for view in [View::Side, View::Top] {
            for (variety, _, kind) in Variety::ALL {
                for (action, _, name) in Action::ALL {
                    let mut f = cruising(variety, view, 4);
                    let mut plain = cruising(variety, view, 4);
                    f.play(action, false);
                    assert_eq!(f.playing(), Some(action));
                    let mut seen = 0f32;
                    for _ in 0..15 {
                        f.step(&[UHD], None, None, DT);
                        plain.step(&[UHD], None, None, DT);
                        seen = seen.max(difference(&f, &plain));
                    }
                    assert!(seen > 0.10, "{kind} {view:?} {name} 起势太慢 {seen}");
                }
                let turns = features(Action::Spiral, variety, view, 4)[9];
                assert!(turns > 0.95, "{kind} {view:?} 只转了 {turns} 圈");
                let bubbles = features(Action::Bubble, variety, view, 4)[12];
                assert!(bubbles >= 12.0, "{kind} 只吐了 {bubbles} 颗泡");
                assert_eq!(features(Action::Surface, variety, view, 4)[11], 2.0);
            }
        }
    }

    /// 两条鱼看上去差多少：角度按弧度计，鳍按张开的程度打折。
    fn difference(a: &Fish, b: &Fish) -> f32 {
        let (p, q) = (a.pose(), b.pose());
        [
            wrap(p.yaw - q.yaw),
            p.pitch - q.pitch,
            p.roll - q.roll,
            (p.bend - q.bend) * 0.5,
            (p.arch - q.arch) * 0.5,
            p.nod - q.nod,
            (p.flare - q.flare) * 0.4,
            (p.pectoral - q.pectoral) * 0.4,
            (p.mouth - q.mouth) * 0.4,
            (p.amplitude - q.amplitude) * 0.4,
        ]
        .into_iter()
        .fold(0.0, |m, d| m.max(d.abs()))
    }

    /// 画面上单帧的变化。
    struct Jumps {
        last: Option<(Pose, (f64, f64, f64))>,
        name: String,
        worst: [f32; 3],
        count: usize,
    }

    impl Jumps {
        fn new(name: String) -> Self {
            Self {
                last: None,
                name,
                worst: [0.0; 3],
                count: 0,
            }
        }

        fn check(&mut self, f: &Fish) {
            let (p, at) = (f.pose(), f.on_screen());
            let name = &self.name;
            let finite = [p.yaw, p.pitch, p.roll, p.bend, p.arch, p.nod, p.twist];
            assert!(finite.iter().all(|v| v.is_finite()), "{name} NaN");
            assert!(at.0.is_finite() && at.1.is_finite() && at.2 > 0.0);
            if let Some((q, last)) = self.last {
                let moved = ((at.0 - last.0).hypot(at.1 - last.1) / at.2) as f32;
                let most = if f.startle > 0.0 { 0.08 } else { 0.05 };
                assert!(moved < most, "{name} 位置跳变 {moved}");
                let turned = wrap(p.yaw - q.yaw).abs();
                assert!(turned < 0.08, "{name} 朝向跳变 {turned}");
                let bent = [
                    p.pitch - q.pitch,
                    p.roll - q.roll,
                    p.arch - q.arch,
                    p.nod - q.nod,
                    p.twist - q.twist,
                ];
                for (d, what) in bent.iter().zip(["俯仰", "侧倾", "弓身", "抬头", "扭转"])
                {
                    assert!(d.abs() < 0.10, "{name} {what}跳变 {d}");
                    self.worst[2] = self.worst[2].max(d.abs());
                }
                self.worst[0] = self.worst[0].max(moved);
                self.worst[1] = self.worst[1].max(turned);
            }
            self.count += 1;
            if self.count.is_multiple_of(10) {
                let points = spine(&p).points.map(flat);
                let length: f32 = points.windows(2).map(|w| w[1].distance(w[0])).sum();
                assert!((length - 1.4).abs() < 1e-3, "{name} 脊柱长 {length}");
            }
            self.last = Some((p, at));
        }
    }

    fn flat([x, y, z, _]: [f32; 4]) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// 直接让鱼看到一个判断，不经过分类器。
    fn feel(f: &mut Fish, intent: Option<Intent>, spin: f32, cursor: (f64, f64)) {
        let length = f.length;
        let distance = [0.4, 0.1, -0.2, -0.5, -0.8]
            .map(|s| f.body_point(s))
            .map(|(x, y)| ((x - cursor.0).hypot(y - cursor.1) / length) as f32)
            .into_iter()
            .fold(f32::MAX, f32::min);
        let reading = Reading {
            intent,
            distance,
            speed: 0.0,
            spin,
            heed: false,
        };
        f.shown = Some(reading);
        f.step(&[UHD], Some(cursor), None, DT);
    }

    #[test]
    fn feeding_follows_the_mouth_and_never_queues() {
        let page = TextMap::from_fn(SCREEN, 32, |_, _| true);
        for variety in bodies() {
            for view in [View::Side, View::Top] {
                for roam in [Roam::Free, Roam::Bottom, Roam::Top] {
                    let mut f = Fish::new(UHD, LENGTH, view, 42);
                    f.set_variety(variety);
                    f.set_roam(roam);
                    f.set_touch(Touch {
                        on: false,
                        ..Touch::default()
                    });
                    f.set_routine(Routine {
                        on: false,
                        pool: [false; Action::COUNT],
                        ..Routine::default()
                    });
                    f.set_habits(Some(Action::Doze), 1.0);
                    let step = |f: &mut Fish| f.step(&[UHD], None, Some(&page), DT);
                    for _ in 0..60 {
                        step(&mut f);
                    }
                    assert!(f.over_text > BUSY_TEXT);
                    assert!(f.feed());
                    assert!(!f.feed());
                    let mut previous = 0.0;
                    for _ in 0..420 {
                        // 设置窗口重发当前选项，不应把正在吃的食粒清掉。
                        f.set_roam(roam);
                        f.set_view(view);
                        f.set_variety(variety);
                        step(&mut f);
                        let Some(((x, y), progress)) = f.feeding() else {
                            break;
                        };
                        assert_eq!(f.playing(), Some(Action::Peck));
                        assert!(!f.feed());
                        assert!(contains(&roam.area(UHD), x, y));
                        let (cx, cy, length) = f.on_screen();
                        let (dx, dy) = f.pose().snout();
                        assert!((x - cx - dx * length).hypot(y - cy - dy * length) < 1e-6);
                        assert!((previous..=1.0).contains(&progress));
                        if previous < 1.0 && progress == 1.0 {
                            assert!(f.pose().mouth > 0.5, "{variety:?} {view:?}");
                        }
                        previous = progress;
                    }
                    assert_eq!(previous, 1.0);
                    assert_eq!(f.playing(), None);
                    assert_eq!(f.feeding(), None);
                }
            }
        }
    }

    #[test]
    fn feeding_cancels_even_before_the_first_frame() {
        for elapsed in [0, 20, 110] {
            for event in 0..7 {
                let mut f = Fish::new(UHD, LENGTH, View::Side, 73);
                assert!(f.feed());
                for _ in 0..elapsed {
                    f.step(&[UHD], None, None, DT);
                }
                match event {
                    0 => f.cancel_feed(),
                    1 => f.look_away(),
                    2 => f.set_variety(Variety::Panda),
                    3 => f.set_view(View::Top),
                    4 => f.set_roam(Roam::Top),
                    5 => f.enter(UHD),
                    _ => f.flee(UHD, f.x + f.length, f.y),
                }
                for _ in 0..180 {
                    f.step(&[UHD], None, None, DT);
                    assert!(f.feeding().is_none() && f.playing().is_none());
                }
                assert!(f.feed());
            }
        }
    }

    #[test]
    fn only_manual_feeding_supplies_food() {
        let mut f = Fish::new(UHD, LENGTH, View::Top, 4);
        f.play(Action::Peck, false);
        f.cancel_feed();
        f.step(&[UHD], None, None, DT);
        assert_eq!(f.playing(), Some(Action::Peck));
        assert!(f.feeding().is_none());
        f.stop();
        let mut routine = Routine::default();
        routine.pool.fill(false);
        routine.pool[Action::Peck as usize] = true;
        f.set_routine(routine);
        let mut pecked = false;
        for _ in 0..60 * 30 {
            f.step(&[UHD], None, None, DT);
            pecked |= f.playing() == Some(Action::Peck);
            assert!(f.feeding().is_none());
        }
        assert!(pecked);
    }

    /// 每种体形各测一种，锦鲤用红白代表。
    fn bodies() -> impl Iterator<Item = Variety> {
        Variety::ALL
            .into_iter()
            .map(|v| v.0)
            .filter(|&v| v == Variety::Kohaku || v.shape() != Shape::Koi)
    }

    const INTERRUPTIONS: [&str; 7] = ["受惊", "视角", "缩屏", "动作", "品种", "大小", "连环"];

    /// 动作做到一半时受惊、切视角、缩屏、换动作、换品种、改大小，或者边逃边改，都不能跳，而且很快收住。
    #[test]
    fn interruptions_are_smooth() {
        std::thread::scope(|scope| {
            for variety in bodies() {
                scope.spawn(move || interrupt_everything(variety, 1..=3));
            }
        });
    }

    #[test]
    #[ignore = "约 1 分钟，换很多种子"]
    fn interruptions_are_smooth_for_many_seeds() {
        std::thread::scope(|scope| {
            for variety in bodies() {
                scope.spawn(move || interrupt_everything(variety, 100..=139));
            }
        });
    }

    fn interrupt_everything(variety: Variety, seeds: std::ops::RangeInclusive<u64>) {
        let mut worst = [[0f32; 3]; INTERRUPTIONS.len()];
        for view in [View::Side, View::Top] {
            for (i, (action, _, name)) in Action::ALL.into_iter().enumerate() {
                for seed in seeds.clone() {
                    let seed = seed * 7 + i as u64;
                    let mut probe = cruising(variety, view, seed);
                    probe.play(action, false);
                    let mut span = 0;
                    while probe.playing().is_some() {
                        probe.step(&[UHD], None, None, DT);
                        span += 1;
                    }
                    for part in [0.2, 0.5, 0.8] {
                        for (kind, worst) in INTERRUPTIONS.into_iter().zip(&mut worst) {
                            let small = kind == "大小" && seed.is_multiple_of(2);
                            let length = if small { 72.0 } else { LENGTH };
                            let mut f = cruising_at(length, variety, view, seed);
                            let label = format!("{variety:?} {view:?} {name} {part} {kind} {seed}");
                            let mut jumps = Jumps::new(label.clone());
                            f.play(action, false);
                            for _ in 0..(span as f32 * part) as usize {
                                f.step(&[UHD], None, None, DT);
                                jumps.check(&f);
                            }
                            interrupt(&mut f, kind, action, seed, &label, &mut jumps);
                            for (w, j) in worst.iter_mut().zip(jumps.worst) {
                                *w = w.max(j);
                            }
                        }
                    }
                }
            }
        }
        for (kind, [moved, turned, bent]) in INTERRUPTIONS.iter().zip(worst) {
            println!(
                "{variety:?} {kind} 单帧最大：位移 {moved:.3} 朝向 {turned:.3} 姿态 {bent:.3}"
            );
        }
    }

    fn interrupt(
        f: &mut Fish,
        kind: &str,
        action: Action,
        seed: u64,
        label: &str,
        jumps: &mut Jumps,
    ) {
        let mut area = UHD;
        let other = match f.view {
            View::Side => View::Top,
            View::Top => View::Side,
        };
        let next = Action::ALL[(action as usize + 3) % Action::COUNT].0;
        match kind {
            "视角" => f.set_view(other),
            // 鱼一下子到了新屏幕的外面。
            "缩屏" => area.w = f.x - 0.1 * f.length,
            "动作" => f.play(next, false),
            "品种" => f.set_variety(match f.variety {
                Variety::Kohaku => Variety::Pearl,
                Variety::Panda => Variety::Paradise,
                Variety::Paradise => Variety::Kohaku,
                Variety::Pearl => Variety::Minnow,
                Variety::Minnow => Variety::Goosehead,
                _ => Variety::Sail,
            }),
            "大小" => f.set_length(if f.base < LENGTH { 450.0 } else { 72.0 }),
            _ => {}
        }
        // 从零开始跟同样的目标，与它的差就是上一个动作残留的部分。
        let mut fresh = Layer::default();
        for i in 0..90 {
            if ["受惊", "连环"].contains(&kind) && i == 0 {
                // 从身边随便哪个方向来。
                let cursor = around(f, 0.5, seed as f64 * 1.3);
                feel(f, Some(Intent::Rush), 0.0, cursor);
                assert!(f.startle > 0.0, "{label} 没有受惊");
            } else {
                f.step(&[area], None, None, DT);
            }
            // 正逃着，别的事也来了。
            match i + seed as usize % 5 {
                8 if kind == "连环" => f.set_length(450.0),
                14 if kind == "连环" => f.set_view(other),
                20 if kind == "连环" => f.play(next, false),
                _ => {}
            }
            jumps.check(f);
            fresh.follow(&f.wish, DT);
        }
        // 要逃命或者屏幕没了才作罢，其他情况都接着演。
        let ended = ["受惊", "缩屏"].contains(&kind);
        if ended {
            assert!(f.act.is_none(), "{label} 没有停下");
        }
        let left: [f32; CHANNELS] = bytemuck::cast(f.layer.at);
        let goal: [f32; CHANNELS] = bytemuck::cast(fresh.at);
        let still: [f32; CHANNELS] = bytemuck::cast(f.wish);
        for k in 0..CHANNELS {
            let gap = (left[k] - goal[k]).abs();
            assert!(gap < 0.02, "{label} 通道 {k} 残留 {gap}");
            assert!(!ended || still[k] == 0.0, "{label} 通道 {k} 还有要求");
            assert!(
                !ended || left[k].abs() < 0.02,
                "{label} 通道 {k} 没收住 {}",
                left[k]
            );
        }
    }

    /// 点播到一半换个角度看，单次的和循环的都接着演，镜头还在转就开始，直到演完。
    #[test]
    fn shows_go_on_after_switching_view() {
        for (from, to) in [(View::Side, View::Top), (View::Top, View::Side)] {
            for (action, _, name) in Action::ALL {
                for looped in [false, true] {
                    let mut f = cruising(Variety::Kohaku, from, 3);
                    f.play(action, looped);
                    for _ in 0..30 {
                        f.step(&[UHD], None, None, DT);
                    }
                    f.set_view(to);
                    assert_eq!(f.playing(), Some(action), "{name} {looped}");
                    f.step(&[UHD], None, None, DT);
                    let act = f.act.as_ref().expect(name);
                    assert!(act.action == action && f.turned > 0.0 && f.turned < 1.0);
                    let mut frames = 0;
                    while f.act.is_some() {
                        f.step(&[UHD], None, None, DT);
                        frames += 1;
                    }
                    assert!(frames > 50, "{name} 只演了 {frames} 帧");
                    assert_eq!(f.playing(), looped.then_some(action), "{name}");
                }
            }
        }
        // 随机播放选中的不勉强，转镜头时先收起来。
        let mut f = cruising(Variety::Kohaku, View::Side, 3);
        f.set_routine(Routine::default());
        f.begin(Some(Action::Display), false, UHD, DT);
        f.step(&[UHD], None, None, DT);
        assert_eq!(f.playing(), Some(Action::Display));
        f.set_view(View::Top);
        assert_eq!(f.playing(), None);
    }

    /// 正往下冲或往上爬时闪鳞，身子也要先放平，看得出是闪身。
    #[test]
    fn flashes_level_even_while_diving() {
        for (variety, _, kind) in Variety::ALL {
            for climb in [-0.38, 0.38f32] {
                let mut f = cruising(variety, View::Side, 5);
                f.pitch = climb;
                let y = f.y - 900.0 * climb.signum() as f64;
                f.target = Some(Target {
                    x: f.x + 1500.0 * f.yaw.cos().signum() as f64,
                    y,
                    z: f.z,
                    left: 20.0,
                });
                f.play(Action::Flash, false);
                let (mut peak, mut tilted) = (0f32, 0f32);
                while f.playing().is_some() {
                    f.step(&[UHD], None, None, DT);
                    let p = f.pose();
                    if p.roll.abs() > peak {
                        (peak, tilted) = (p.roll.abs(), p.pitch.abs());
                    }
                }
                println!("{kind} {climb}：侧倾 {peak:.2} 时俯仰 {tilted:.2}");
                assert!(
                    tilted < 0.15 && peak > 2.0 * tilted,
                    "{kind} {peak} {tilted}"
                );
            }
        }
    }

    /// 圆身的金鱼不能翻得太过，任何鱼都不能露出肚皮。
    #[test]
    fn nobody_rolls_over() {
        for (variety, _, kind) in Variety::ALL {
            let round = matches!(
                variety,
                Variety::Panda | Variety::Goosehead | Variety::Pearl
            );
            let mut most = [0f32; 2];
            for view in [View::Side, View::Top] {
                for (action, _, name) in Action::ALL {
                    for seed in 1..=4 {
                        let mut f = cruising(variety, view, seed);
                        f.play(action, false);
                        while f.playing().is_some() {
                            f.step(&[UHD], None, None, DT);
                            let roll = f.pose().roll.abs();
                            assert!(roll < 1.05, "{kind} {view:?} {name} {roll}");
                            let flash = action == Action::Flash;
                            assert!(!round || flash || roll < 0.55, "{kind} {name} {roll}");
                            most[flash as usize] = most[flash as usize].max(roll);
                        }
                    }
                }
            }
            println!("{kind}：侧倾平时最多 {:.2}，闪鳞 {:.2}", most[0], most[1]);
            assert!(!round || most[1] < 0.60, "{kind} 闪鳞过头 {}", most[1]);
        }
    }

    /// 文字正密的地方不演，等游开了再说；演到一半冒出文字就收场。
    #[test]
    fn does_not_perform_over_text() {
        // 左边三分之二是文字。
        let page = TextMap::from_fn(SCREEN, 32, |x, _| x < 2500);
        let full = TextMap::from_fn(SCREEN, 32, |_, _| true);
        for view in [View::Side, View::Top] {
            for (action, _, name) in Action::ALL {
                for seed in 1..=4 {
                    let mut f = cruising(Variety::Kohaku, view, seed);
                    (f.x, f.over_text) = (1200.0, 0.9);
                    f.play(action, true);
                    let mut shows = 0;
                    for _ in 0..60 * 60 {
                        let was = f.act.is_some();
                        f.step(&[UHD], None, Some(&page), DT);
                        let text = f.over_text;
                        if !was && f.act.is_some() {
                            shows += 1;
                            assert!(text <= 0.25, "{name} 在文字上开演 {text}");
                        }
                        assert!(f.act.is_none() || f.over_text <= 0.25, "{name} 没有收场");
                    }
                    assert!(shows > 0, "{name} {view:?} 种子 {seed} 一直没演");

                    let mut f = cruising(Variety::Kohaku, view, seed);
                    f.play(action, false);
                    f.step(&[UHD], None, None, DT);
                    let mut left = 0;
                    while f.playing().is_some() {
                        f.step(&[UHD], None, Some(&full), DT);
                        left += 1;
                    }
                    assert!(left < 20, "{name} 冒出文字后还演了 {left} 帧");
                    // 只点播一次，一直没有空地就作罢。
                    f.play(action, false);
                    for _ in 0..60 * 9 {
                        f.step(&[UHD], None, Some(&full), DT);
                        assert!(f.act.is_none());
                    }
                    assert_eq!(f.playing(), None);
                }
            }
        }
    }

    const GENTLE: [Intent; 4] = [
        Intent::Approach,
        Intent::Nose,
        Intent::Circle,
        Intent::Stroke,
    ];

    /// 离重心 far 个体长、相对鱼头方向偏 angle 的屏幕位置。
    fn around(f: &Fish, far: f64, angle: f64) -> (f64, f64) {
        let (x, y, _) = f.on_screen();
        let way = match f.view {
            View::Side => (1.0 - f.yaw.cos().signum() as f64) * FRAC_PI_2 as f64,
            View::Top => f.yaw as f64,
        } + angle;
        let far = far * f.length;
        (x + way.cos() * far, y - way.sin() * far)
    }

    /// 光标到吻端，以及到整条身体的距离（体长）。
    fn gaps(f: &Fish, cursor: (f64, f64)) -> (f32, f32) {
        let far = |(x, y): (f64, f64)| ((x - cursor.0).hypot(y - cursor.1) / f.length) as f32;
        let body = (0..25)
            .map(|i| far(f.body_point(0.4 - i as f32 * 0.05)))
            .fold(f32::MAX, f32::min);
        (far(f.body_point(0.4)), body)
    }

    /// 意图出现后 150 毫秒（9 帧）内要看得出反应。
    #[test]
    fn answers_within_150_ms() {
        // 每种体形都要够快，圆滚滚的珍珠最容易慢。
        let others = [Variety::Goosehead, Variety::Pearl, Variety::Sail];
        for variety in MODELS.into_iter().chain(others) {
            for view in [View::Side, View::Top] {
                for intent in GENTLE {
                    let mut slowest = 0;
                    for seed in 1..=8 {
                        let mut f = cruising(variety, view, seed);
                        let mut plain = cruising(variety, view, seed);
                        let cursor = around(&f, 1.0, seed as f64 * 0.8);
                        let frames = (1..=60).find(|_| {
                            feel(&mut f, Some(intent), 1.0, cursor);
                            plain.step(&[UHD], None, None, DT);
                            assert_eq!(f.mood(), Some(intent));
                            difference(&f, &plain) > 0.06
                        });
                        slowest = slowest.max(frames.unwrap());
                    }
                    println!("{variety:?} {view:?} {intent:?} 最慢 {slowest} 帧");
                    assert!(slowest <= 9, "{variety:?} {view:?} {intent:?} {slowest} 帧");
                }
            }
        }
    }

    /// 留神时慢下来等着，过程平滑，不算在互动；正在做的动作不因此中断。
    #[test]
    fn heeding_slows_down_quietly() {
        for variety in MODELS {
            for view in [View::Side, View::Top] {
                let mut f = cruising(variety, view, 3);
                let mut jumps = Jumps::new(format!("{variety:?} {view:?} 留神"));
                let mut path = 0.0;
                for i in 0..90 {
                    let cursor = around(&f, 1.0, 0.8);
                    let (x, y) = f.position();
                    f.shown = Some(Reading {
                        distance: 0.6,
                        heed: true,
                        ..Default::default()
                    });
                    f.step(&[UHD], Some(cursor), None, DT);
                    jumps.check(&f);
                    assert!(f.mood().is_none() && f.minding());
                    if i >= 45 {
                        path += (f.x - x).hypot(f.y - y) / f.length;
                    }
                }
                assert!(path < 0.12, "{variety:?} {view:?} 还在游，{path}");
            }
        }
        let mut f = cruising(Variety::Kohaku, View::Side, 3);
        f.set_routine(Routine::default());
        f.begin(Some(Action::Display), false, UHD, DT);
        let cursor = around(&f, 1.0, 0.0);
        f.shown = Some(Reading {
            distance: 0.6,
            heed: true,
            ..Default::default()
        });
        f.step(&[UHD], Some(cursor), None, DT);
        assert_eq!(f.playing(), Some(Action::Display));
    }

    /// 打量和亲近时停在礼貌的距离外，全程不盖住光标，过程平滑。
    #[test]
    fn keeps_a_polite_distance() {
        for (variety, _, kind) in Variety::ALL {
            for view in [View::Side, View::Top] {
                for intent in [Intent::Approach, Intent::Nose] {
                    let (mut covered, mut frames, mut polite, mut late) = (0, 0, 0, 0);
                    for seed in 1..=12 {
                        let mut f = cruising(variety, view, seed);
                        let angle = if intent == Intent::Nose {
                            0.0
                        } else {
                            seed as f64 * TAU as f64 / 12.0
                        };
                        let mut cursor = around(&f, 1.15, angle);
                        let mut jumps = Jumps::new(format!("{kind} {view:?} {intent:?} {seed}"));
                        for i in 0..60 * 9 {
                            // 先停着，第 5 秒起再往鱼身上凑一秒多。
                            if (300..380).contains(&i) {
                                let (x, y, _) = f.on_screen();
                                let far = (x - cursor.0).hypot(y - cursor.1);
                                let step = 0.35 * f.length / 60.0 / far;
                                cursor.0 += (x - cursor.0) * step;
                                cursor.1 += (y - cursor.1) * step;
                            }
                            feel(&mut f, Some(intent), 0.0, cursor);
                            jumps.check(&f);
                            let (nose, body) = gaps(&f, cursor);
                            frames += 1;
                            covered += (body < 0.12) as usize;
                            if (180..300).contains(&i) || i > 460 {
                                late += 1;
                                polite += (0.25..=0.55).contains(&nose) as usize;
                            }
                        }
                    }
                    let covered = covered as f32 / frames as f32;
                    let polite = polite as f32 / late as f32;
                    println!("{kind} {view:?} {intent:?}：压住 {covered:.3}，距离合适 {polite:.2}");
                    assert!(covered < 0.05, "{kind} {view:?} {intent:?} 压住 {covered}");
                    assert!(polite > 0.90, "{kind} {view:?} {intent:?} 距离 {polite}");
                }
            }
        }
    }

    /// 光标绕着鱼画圈时，鱼朝同一个方向转，不追上去压住它。
    #[test]
    fn circles_along_without_chasing() {
        for (variety, _, kind) in Variety::ALL {
            for view in [View::Side, View::Top] {
                for spin in [1.0, -1.0f32] {
                    let (mut covered, mut frames) = (0, 0);
                    for seed in 1..=6 {
                        let mut f = cruising(variety, view, seed);
                        let (mut x, mut y, _) = f.on_screen();
                        let mut turned = 0.0;
                        let mut jumps = Jumps::new(format!("{kind} {view:?} {seed}"));
                        for i in 0..60 * 6 {
                            // 一半的手跟着鱼走，略微滞后，另一半在原地画圈。
                            let (fx, fy, _) = f.on_screen();
                            let keep = if seed % 2 == 0 { 0.04 } else { 0.0 };
                            x += (fx - x) * keep;
                            y += (fy - y) * keep;
                            let way = seed as f64 + (spin * i as f32 * DT * 3.2) as f64;
                            let far = 1.2 * f.length;
                            let cursor = (x + way.cos() * far, y - way.sin() * far);
                            let last = f.yaw;
                            feel(&mut f, Some(Intent::Circle), spin, cursor);
                            turned += wrap(f.yaw - last);
                            jumps.check(&f);
                            frames += 1;
                            covered += (gaps(&f, cursor).1 < 0.12) as usize;
                        }
                        assert!(turned * spin > TAU, "{kind} {view:?} 只转了 {turned}");
                    }
                    let covered = covered as f32 / frames as f32;
                    println!("{kind} {view:?} {spin}：压住 {covered:.3}");
                    assert!(covered < 0.05, "{kind} {view:?} 压住 {covered}");
                }
            }
        }
    }

    /// 轻拂只会侧一侧身，不逃，幅度比闪鳞小；光标走了就回去接着游。
    #[test]
    fn goes_back_to_cruising_afterwards() {
        for variety in MODELS {
            for view in [View::Side, View::Top] {
                for intent in GENTLE {
                    let mut f = cruising(variety, view, 3);
                    let mut jumps = Jumps::new(format!("{variety:?} {view:?} {intent:?}"));
                    let mut roll = 0f32;
                    for _ in 0..60 * 3 {
                        let cursor = around(&f, 0.6, 1.4);
                        feel(&mut f, Some(intent), 1.0, cursor);
                        jumps.check(&f);
                        roll = roll.max(f.layer.at.roll.abs());
                        assert_eq!(f.startle, 0.0);
                    }
                    if intent == Intent::Stroke {
                        let flash = variety.shape().manner().tilt;
                        assert!(roll > 0.10 && roll < 0.7 * flash, "{variety:?} 侧倾 {roll}");
                    }
                    let mut path = 0.0;
                    for i in 0..60 * 12 {
                        let (x, y) = f.position();
                        f.step(&[UHD], None, None, DT);
                        jumps.check(&f);
                        path += (f.x - x).hypot(f.y - y) / f.length;
                        if i == 90 {
                            let left: [f32; CHANNELS] = bytemuck::cast(f.layer.at);
                            assert!(left.iter().all(|v| v.abs() < 0.02), "{intent:?} {left:?}");
                        }
                    }
                    assert_eq!(f.mood(), None);
                    assert!(path > 1.5, "{variety:?} {view:?} {intent:?} 只游了 {path}");
                }
            }
        }
    }

    /// 关掉的开关说到做到。
    #[test]
    fn touch_switches_are_obeyed() {
        let quiet = |parts: [bool; Intent::COUNT], on: bool, intent: Intent| {
            let mut f = cruising(Variety::Kohaku, View::Top, 2);
            let mut plain = cruising(Variety::Kohaku, View::Top, 2);
            f.set_touch(Touch {
                on,
                grab: false,
                parts,
            });
            for _ in 0..120 {
                let cursor = around(&f, 0.6, 0.3);
                feel(&mut f, Some(intent), 1.0, cursor);
                plain.step(&[UHD], None, None, DT);
            }
            assert_eq!(f.startle, 0.0);
            assert_eq!(f.position(), plain.position(), "{intent:?} {on}");
        };
        let mut parts = [true; Intent::COUNT];
        for (intent, ..) in Intent::ALL {
            quiet(parts, false, intent);
        }
        parts[Intent::Rush as usize] = false;
        quiet(parts, true, Intent::Rush);
    }

    /// 休眠恢复时一下子过了很久，也不瞬移、不出错。
    #[test]
    fn survives_waking_from_sleep() {
        for variety in MODELS {
            for view in [View::Side, View::Top] {
                for (action, ..) in Action::ALL {
                    let mut f = cruising(variety, view, 5);
                    f.play(action, true);
                    for i in 0..600 {
                        let before = f.on_screen();
                        let dt = if i % 97 == 40 { 5.0 } else { DT };
                        f.step(&[UHD], None, None, dt);
                        let (x, y, len) = f.on_screen();
                        assert!((x - before.0).hypot(y - before.1) < 0.35 * len);
                        assert!(contains(&UHD, x, y) && f.pose().yaw.is_finite());
                    }
                }
                for intent in GENTLE {
                    let mut f = cruising(variety, view, 5);
                    for i in 0..300 {
                        let cursor = around(&f, 0.9, 0.5);
                        feel(&mut f, Some(intent), 1.0, cursor);
                        if i % 97 == 40 {
                            f.step(&[UHD], Some(cursor), None, 5.0);
                        }
                        assert!(contains(&UHD, f.x, f.y) && f.pose().roll.is_finite());
                    }
                }
            }
        }
    }

    /// 反复点播的动作逃跑之后接着来，停下后回到巡游。
    #[test]
    fn looped_shows_resume_until_stopped() {
        let mut f = cruising(Variety::Kohaku, View::Side, 3);
        f.play(Action::Bubble, true);
        let mut rounds = 0;
        for i in 0..60 * 30 {
            let was = f.act.is_some();
            if i == 100 {
                let cursor = f.body_point(0.7);
                feel(&mut f, Some(Intent::Rush), 0.0, cursor);
                assert_eq!(f.mood(), Some(Intent::Rush));
            } else {
                f.step(&[UHD], None, None, DT);
            }
            assert!(f.startle <= 0.0 || f.act.is_none(), "逃跑时还在演");
            rounds += (!was && f.act.is_some()) as i32;
            assert_eq!(f.playing(), Some(Action::Bubble));
        }
        assert!(rounds >= 4, "只演了 {rounds} 遍");
        f.stop();
        assert_eq!(f.playing(), None);
        for _ in 0..90 {
            f.step(&[UHD], None, None, DT);
        }
        let left: [f32; CHANNELS] = bytemuck::cast(f.layer.at);
        assert!(left.iter().all(|v| v.abs() < 0.02));
    }

    /// 随机播放选中的动作：文字上不开演，关掉随机播放或来了光标就让位。
    #[test]
    fn random_cues_yield() {
        let start = |f: &mut Fish, engaged: bool| f.begin(Some(Action::Display), engaged, UHD, DT);
        let mut f = cruising(Variety::Panda, View::Side, 2);
        f.set_routine(Routine::default());
        f.over_text = 0.3;
        start(&mut f, false);
        assert_eq!(f.playing(), None, "文字上不该开演");
        f.over_text = 0.0;
        start(&mut f, true);
        assert_eq!(f.playing(), None, "正在理会光标");
        start(&mut f, false);
        f.step(&[UHD], None, None, DT);
        assert_eq!(f.playing(), Some(Action::Display));
        let cursor = around(&f, 1.0, 0.0);
        feel(&mut f, Some(Intent::Approach), 0.0, cursor);
        assert_eq!((f.playing(), f.mood()), (None, Some(Intent::Approach)));

        let mut f = cruising(Variety::Panda, View::Side, 2);
        f.set_routine(Routine::default());
        start(&mut f, false);
        let mut routine = Routine::default();
        routine.pool[Action::Display as usize] = false;
        f.set_routine(routine);
        f.step(&[UHD], None, None, DT);
        assert_eq!(f.playing(), None, "不想看的动作应当马上收起");
    }
}
