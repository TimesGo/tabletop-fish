//! 鱼会做的动作，以及随机播放的设置。动作怎么做在这里，什么时候做见 director.rs。

use super::View;
use super::blend::{Demand, Overlay, Splash, Swim, Way, hold, pulse, rise};
use super::form::Manner;
use super::motion::Rng;
use std::f32::consts::{FRAC_PI_2, TAU};

/// 一次完整的动作。常规巡游和受惊逃跑不算在内。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// 抬头破水：仰头轻触水面，激起同心涟漪和细泡。
    Surface,
    /// 低头啄食：压低吻端，停顿轻啄，尾柄微扬。
    Peck,
    /// 展鳍：各鳍充分张开，身体微弓，悬停展示。
    Display,
    /// 侧身闪鳞：迅速侧倾，鳞片一闪，马上回正。
    Flash,
    /// 盘旋：小半径大弧度绕一圈。
    Spiral,
    /// 吐泡：嘴一张一合，吐出一串气泡。
    Bubble,
    /// 打盹：几乎不动，轻微浮沉，长鳍垂落。
    Doze,
}

impl Action {
    pub const COUNT: usize = 7;
    /// 全部动作：设置里的写法和界面上的名字。顺序就是编号。
    pub const ALL: [(Self, &str, &str); Self::COUNT] = [
        (Self::Surface, "surface", "抬头破水"),
        (Self::Peck, "peck", "低头啄食"),
        (Self::Display, "display", "展鳍"),
        (Self::Flash, "flash", "侧身闪鳞"),
        (Self::Spiral, "spiral", "盘旋"),
        (Self::Bubble, "bubble", "吐泡"),
        (Self::Doze, "doze", "打盹"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL[self as usize].2
    }
}

/// 随机播放的活跃度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Calm,
    Medium,
    Lively,
}

impl Pace {
    /// 设置里的写法和界面上的名字。
    pub const ALL: [(Self, &str, &str); 3] = [
        (Self::Calm, "calm", "安静"),
        (Self::Medium, "medium", "适中"),
        (Self::Lively, "lively", "活跃"),
    ];
}

/// 随机播放：是否开启、多活跃、哪些动作参加（按 `Action` 的编号）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Routine {
    pub on: bool,
    pub pace: Pace,
    pub pool: [bool; Action::COUNT],
}

impl Default for Routine {
    fn default() -> Self {
        Self {
            on: true,
            pace: Pace::Medium,
            pool: [true; Action::COUNT],
        }
    }
}

/// 开始动作时鱼的处境。
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub view: View,
    pub yaw: f32,
    /// 往哪边转更宽敞：1 为左（逆时针），-1 为右。
    pub open: f32,
    /// 点播时打盹短一些，免得等太久。
    pub brief: bool,
}

/// 一次动作里最多有几个轻重不一的节拍。
const BEATS: usize = 5;

/// 正在做的一次动作。每次的长短、幅度、节拍和方向都不一样。
#[derive(Clone, Copy, Debug)]
pub struct Act {
    pub action: Action,
    view: View,
    age: f32,
    /// 总时长（秒）。盘旋以转满一圈为准，这里只是上限。
    span: f32,
    size: f32,
    /// 朝哪一侧，±1。
    side: f32,
    /// 做动作时朝向哪里，以及侧看时哪一面对着人（±1）。
    facing: f32,
    flank: f32,
    /// 各节拍的时刻（秒），没用到的是无穷大。
    beats: [f32; BEATS],
    /// 已经转过的角度，向 `side` 为正。
    turned: f32,
}

impl Act {
    pub fn new(action: Action, place: Place, manner: &Manner, rng: &mut Rng) -> Self {
        let mut pick = |from: usize, to: usize| {
            from + (rng.unit() * (to - from + 1) as f32) as usize % (to - from + 1)
        };
        let count = match action {
            Action::Peck => pick(2, 3),
            Action::Display => pick(3, 4),
            Action::Bubble => pick(3, 5),
            _ => 0,
        };
        let span = match action {
            Action::Surface => 3.3,
            Action::Peck => 1.9 + 0.65 * count as f32,
            Action::Display => 5.0,
            Action::Flash => 1.15,
            Action::Spiral => 9.0,
            Action::Bubble => 1.0 + 0.95 * count as f32,
            Action::Doze if place.brief => 6.0,
            Action::Doze => 13.0,
        };
        let pace = match action {
            // 闪鳞再慢也得是一闪，打盹则都一样慢。
            Action::Flash => manner.tempo.sqrt(),
            Action::Doze | Action::Spiral => 1.0,
            _ => manner.tempo,
        };
        let span = span * rng.range(0.90, 1.14) / pace;
        let (from, to) = match action {
            Action::Peck => (0.34, 0.76),
            Action::Display => (0.26, 0.76),
            _ => (0.14, 0.82),
        };
        let coin = if rng.unit() < 0.5 { 1.0 } else { -1.0 };
        let flank = if place.yaw.cos() >= 0.0 { 1.0 } else { -1.0 };
        Self {
            action,
            view: place.view,
            age: 0.0,
            span,
            size: rng.range(0.90, 1.10),
            side: match action {
                Action::Spiral => place.open,
                // 侧看时总是把背转向人，不露肚皮。
                Action::Flash if place.view == View::Side => flank,
                _ => coin,
            },
            facing: match place.view {
                // 侧看时横过来做，正对着镜头看不清。
                View::Side => (1.0 - flank) * FRAC_PI_2,
                View::Top => place.yaw,
            },
            flank,
            beats: beats(count, from * span, to * span, rng),
            turned: 0.0,
        }
    }

    /// 推进一步，返回此刻的要求；做完了返回 None。turned 是这一帧身体转过的角度。
    pub fn step(&mut self, manner: &Manner, turned: f32, dt: f32) -> Option<Demand> {
        let before = self.age;
        self.age += dt;
        self.turned += turned * self.side;
        let full = self.action == Action::Spiral && self.turned > TAU - 0.12;
        if self.age >= self.span || full {
            return None;
        }
        let now = Now {
            t: self.age,
            u: self.age / self.span,
            reach: self.size * manner.reach,
            m: manner,
            before,
        };
        Some(match self.action {
            Action::Surface => self.surface(&now),
            Action::Peck => self.peck(&now),
            Action::Display => self.display(&now),
            Action::Flash => self.flash(&now),
            Action::Spiral => self.spiral(&now),
            Action::Bubble => self.bubble(&now),
            Action::Doze => self.doze(&now),
        })
    }

    fn top(&self) -> bool {
        self.view == View::Top
    }

    /// 到第一口的进度。每次啄食的时长不同，不能给食粒另设固定倒计时。
    pub(super) fn first_bite(&self) -> f32 {
        debug_assert_eq!(self.action, Action::Peck);
        (self.age / self.beats[0]).min(1.0)
    }

    /// 此刻落在哪个节拍上：力度（0..1），以及是第几拍，单双数为 ±1。half 是一拍的半宽（秒）。
    fn beat(&self, now: &Now, half: f32) -> (f32, f32) {
        let hits = self.beats.map(|at| pulse(now.t, at, half));
        let (i, hit) = hits
            .into_iter()
            .enumerate()
            .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        (hit, if i % 2 == 0 { 1.0 } else { -1.0 })
    }

    /// 仰头升到水面，吻端一碰，再沉回来。从背上看是朝人浮上来。
    fn surface(&self, now: &Now) -> Demand {
        let k = now.reach;
        let up = hold(now.u, [-0.20, 0.32, 0.56, 0.88]);
        let sip = pulse(now.u, 0.45, 0.10) + 0.7 * pulse(now.u, 0.60, 0.07);
        let climb = now.m.rise * self.size * hold(now.u, [0.02, 0.44, 0.56, 0.97]);
        let sink = pulse(now.u, 0.82, 0.16);
        let mut pose = Overlay {
            pitch: k * (0.62 * up - 0.14 * sink),
            nod: k * 0.32 * hold(now.u, [-0.26, 0.30, 0.58, 0.76]),
            arch: k * 0.55 * up,
            lift: 0.48 * climb,
            stroke: 0.55 * pulse(now.u, 0.22, 0.22),
            beat: 0.7 * pulse(now.u, 0.22, 0.24),
            pectoral: 0.4 * up,
            row: 0.5 * up,
            mouth: 0.95 * sip.min(1.0),
            gill: 0.35 * pulse(now.u, 0.53, 0.08),
            flare: 0.25 * up,
            ..Default::default()
        };
        if self.top() {
            pose.pitch *= 0.75;
            pose.lift = 1.9 * climb;
            pose.pectoral = 0.9 * up;
            pose.flare = 0.55 * up;
            pose.bend = 0.45 * self.side * k * up;
        }
        let touched = now.passed(0.45 * self.span);
        let again = now.passed(0.60 * self.span);
        let second = if self.top() { 0.6 } else { 0.35 };
        Demand {
            pose,
            swim: Some(Swim {
                speed: 0.16 * (1.0 - rise(now.u, 0.2, 0.4)),
                way: Way::Face(self.facing),
                drift: [0.0; 2],
            }),
            splash: Splash {
                ripple: touched as u8 as f32 + second * again as u8 as f32,
                puff: 4 * touched as usize + again as usize,
                cluster: 0,
            },
        }
    }

    /// 倒栽着停住，一下一下地啄。从背上看是沉到底，一顿一顿往前探，每啄一口换一边甩尾。
    fn peck(&self, now: &Now) -> Demand {
        let k = now.reach;
        let down = hold(now.u, [-0.08, 0.26, 0.80, 1.0]);
        let half = 0.19 / now.m.tempo.sqrt();
        let (hit, turn) = self.beat(now, half);
        // 张嘴比低头略早。
        let (open, _) = self.beat(&now.ahead(0.05), half * 1.1);
        let mut facing = self.facing;
        let mut pose = Overlay {
            pitch: -k * (0.66 * down + 0.07 * hit),
            nod: -k * (0.16 * down + 0.40 * hit),
            arch: k * 0.60 * down,
            bend: 0.18 * k * self.side * down,
            lift: -0.20 * now.m.rise * down - 0.05 * hit,
            surge: 0.05 * hit,
            mouth: 0.9 * open,
            gill: 0.3 * hit,
            pectoral: 0.35 * down,
            row: 0.85 * down,
            stroke: 0.10 * hit,
            furl: 0.10 * down,
            ..Default::default()
        };
        if self.top() {
            // 栽得太陡，从上面看就缩成一团了。
            pose.pitch *= 0.8;
            pose.arch *= 0.5;
            pose.lift = -1.25 * down;
            pose.surge = 0.22 * hit - 0.08 * down;
            pose.bend = 0.4 * k * self.side * turn * hit;
            pose.twist = 0.45 * k * self.side * turn * hit;
            pose.flare = 0.5 * hit;
            pose.stroke = 0.3 * hit;
            // 绕着吃食的地方换着边啄。
            let pecked = self.beats.iter().filter(|&&at| now.t > at - half);
            let other = if pecked.count() % 2 == 0 { -1.0 } else { 1.0 };
            facing += 0.45 * self.side * other * down;
        }
        Demand {
            pose,
            swim: Some(Swim::hover(Way::Face(facing))),
            splash: Splash::default(),
        }
    }

    /// 停住，把鳍全部撑开，弓着身子慢慢侧转给人看。
    fn display(&self, now: &Now) -> Demand {
        let k = now.reach;
        let m = now.m;
        let on = hold(now.u, [-0.12, 0.16, 0.84, 1.0]);
        let (jolt, _) = self.beat(now, 0.17);
        let jolt = m.snap * jolt;
        // 绷紧的鳍微微发颤。
        let shiver = (now.t * 4.3 * TAU).sin() * (0.6 + 0.4 * (now.t * 1.7).sin());
        let mut pose = Overlay {
            roll: self.side_roll(0.17 * k * on) + 0.02 * shiver * on,
            pitch: 0.10 * k * on,
            arch: -0.40 * k * on,
            bend: self.side * k * (0.55 * on + 0.5 * jolt),
            twist: self.side * (0.16 * k * on + 0.22 * jolt),
            flare: m.flare * on * (1.0 - 0.38 * jolt) + 0.05 * shiver * on,
            gill: on * (0.92 - 0.45 * jolt),
            pectoral: 0.6 * on,
            row: 0.25 * on,
            furl: -on,
            stroke: 0.10 * on + 0.45 * jolt,
            beat: -0.15 * on + 0.8 * jolt,
            mouth: 0.12 * on,
            ..Default::default()
        };
        let way = if self.top() {
            // 浮上来些，显得更大。
            pose.lift = 1.3 * on;
            pose.bend *= 1.5;
            Way::Rate(self.side * (0.40 + 0.9 * jolt) * on)
        } else {
            let swept = 0.42 - 0.84 * rise(now.u, 0.12, 0.90);
            Way::Face(self.facing + self.side * swept)
        };
        Demand {
            pose,
            swim: Some(Swim::hover(way)),
            splash: Splash::default(),
        }
    }

    /// 侧倾的方向：侧看时把背倒向人，从背上看哪边都行。
    fn side_roll(&self, angle: f32) -> f32 {
        angle * if self.top() { self.side } else { self.flank }
    }

    /// 猛地一侧身，鳞片一闪，甩一下尾巴正过来。
    fn flash(&self, now: &Now) -> Demand {
        let k = now.reach;
        let lean = hold(now.u, [0.0, 0.26, 0.40, 0.72]);
        let kick = pulse(now.u, 0.52, 0.26);
        let peak = now.passed(0.36 * self.span);
        // 从背上看是往水面一窜，擦着水面侧过去。
        let (ripple, lift) = match self.view {
            View::Top => (0.6, 1.4 * hold(now.u, [-0.1, 0.25, 0.5, 0.9])),
            View::Side if self.size > 1.0 => (0.35, 0.0),
            View::Side => (0.0, 0.0),
        };
        // 大扇尾在身子侧倾时反向扭转，撑在水面下，观背时仍能看见整片尾鳍。
        let (twist, flare) = if self.top() && now.m.fan_tail {
            (1.0, 1.0)
        } else {
            (0.7, 0.3)
        };
        Demand {
            pose: Overlay {
                roll: self.side * 1.18 * now.m.tilt * self.size * lean,
                pitch: -0.10 * k * lean,
                twist: -self.side * twist * k * lean,
                bend: -self.side * k * (1.1 * kick - 0.5 * lean),
                stroke: 0.7 * kick,
                beat: 0.9 * kick,
                pectoral: 0.4 * lean,
                flare: flare * lean,
                gleam: 1.15 * pulse(now.u, 0.36, 0.31),
                // 光带和亮度一起缓入缓出，最亮时经过体侧中央。
                sweep: ((now.u - 0.36) / 0.22).clamp(-1.0, 1.0),
                surge: 0.05 * kick,
                lift,
                ..Default::default()
            },
            swim: None,
            splash: Splash {
                ripple: ripple * peak as u8 as f32,
                ..Default::default()
            },
        }
    }

    /// 绕着小圈走满一周，身体顺着弧线弯。
    fn spiral(&self, now: &Now) -> Demand {
        let left = TAU - self.turned;
        let fast = spin(now.m) * self.size;
        let rate = fast * rise(now.t, -0.30, 0.40) * (0.25 + 1.6 * left / fast).min(1.0);
        let on = rise(now.t, -0.20, 0.40) * (left * 0.8).clamp(0.0, 1.0);
        Demand {
            pose: Overlay {
                roll: -self.side * 0.30 * now.m.tilt * on,
                bend: self.side * 0.35 * now.reach * on,
                pitch: 0.12 * now.reach * self.turned.sin() * on,
                stroke: 0.22 * on,
                pectoral: 0.2 * on,
                flare: 0.20 * on,
                ..Default::default()
            },
            swim: Some(Swim {
                speed: rate.max(0.3 * fast) * now.m.orbit,
                way: Way::Rate(self.side * rate),
                drift: [0.0; 2],
            }),
            splash: Splash::default(),
        }
    }

    /// 停住，嘴一张一合，一张就是一簇泡。
    fn bubble(&self, now: &Now) -> Demand {
        let k = now.reach;
        let on = hold(now.u, [-0.06, 0.14, 0.86, 1.0]);
        let (open, turn) = self.beat(now, 0.30);
        let (shut, _) = self.beat(&now.ahead(-0.32), 0.24);
        // 先鼓一鼓腮，含上一口。
        let gulp = pulse(now.t, 0.20, 0.30);
        // 从背上看是浮到水面附近吐，每吐一口退一退，换边扭一下身子。
        let (far, turn, lift) = if self.top() {
            (0.10, 1.8 * turn, 1.2 * on)
        } else {
            (0.04, turn, 0.03 * open)
        };
        let popped = self.beats.iter().filter(|&&at| now.passed(at)).count();
        Demand {
            pose: Overlay {
                pitch: k * (0.13 * on + 0.06 * open + 0.06 * gulp),
                nod: k * (0.16 * open - 0.05 * shut),
                mouth: open + 0.45 * gulp,
                gill: 0.55 * shut + 0.6 * gulp,
                surge: -far * open,
                lift,
                pectoral: 0.25 * on + 0.25 * open,
                row: 0.6 * on,
                bend: 0.22 * self.side * turn * open,
                ..Default::default()
            },
            swim: Some(Swim::hover(Way::Face(self.facing))),
            splash: Splash {
                cluster: popped * (4 + 3 * (self.size > 1.0) as usize),
                ..Default::default()
            },
        }
    }

    /// 几乎不动，随水浮沉，长鳍垂下来。从背上看是收着鳍往下沉，被水慢慢带着转。
    fn doze(&self, now: &Now) -> Demand {
        let k = now.reach;
        let on = hold(now.t, [-0.9, 0.9, self.span - 1.2, self.span]);
        let wave = |every: f32, shift: f32| (now.t * TAU / every + shift).sin() * on;
        let mut pose = Overlay {
            pitch: -0.17 * k * on + 0.03 * wave(5.3, 0.0),
            roll: 0.07 * wave(4.1, 1.0),
            yaw: 0.05 * wave(6.7, 0.0),
            arch: -0.35 * k * on,
            nod: -0.25 * k * on,
            stroke: -0.45 * on,
            beat: -0.62 * on,
            pectoral: -0.45 * on,
            row: -0.6 * on,
            furl: -on,
            flare: -0.20 * on,
            mouth: 0.10 * on + 0.08 * wave(2.3, 0.0),
            lift: -0.22 * now.m.rise * on + 0.05 * wave(4.6, 0.0),
            surge: 0.05 * wave(7.3, 0.6),
            ..Default::default()
        };
        let mut swim = Swim::hover(Way::Face(self.facing));
        if self.top() {
            pose.bend = 0.45 * k * self.side * on;
            pose.surge = 0.09 * wave(7.3, 0.6);
            pose.lift = -1.35 * on + 0.10 * wave(4.6, 0.0);
            pose.furl = if now.m.fan_tail { on } else { 0.5 * on };
            swim.way = Way::Rate(0.17 * self.side * on);
            // 水往身子的斜后方带。
            let (sin, cos) = (self.facing + 2.2 * self.side).sin_cos();
            swim.drift = [0.05 * cos * on, 0.05 * sin * on];
        }
        Demand {
            pose,
            swim: Some(swim),
            splash: Splash::default(),
        }
    }
}

/// 盘旋时转得多快（弧度/秒）。
pub fn spin(manner: &Manner) -> f32 {
    1.75 * manner.tempo
}

/// 动作此刻的进度。
#[derive(Clone, Copy)]
struct Now<'a> {
    /// 开始后多少秒，以及占总时长的比例。
    t: f32,
    u: f32,
    /// 上一帧的 `t`。
    before: f32,
    /// 抬头、低头和弓身的幅度。
    reach: f32,
    m: &'a Manner,
}

impl Now<'_> {
    /// 这一帧是否正好经过 at 秒。
    fn passed(&self, at: f32) -> bool {
        self.before < at && at <= self.t
    }

    fn ahead(self, by: f32) -> Self {
        Self {
            t: self.t + by,
            ..self
        }
    }
}

/// 在 from 到 to 秒之间排 count 拍，间隔有长有短。
fn beats(count: usize, from: f32, to: f32, rng: &mut Rng) -> [f32; BEATS] {
    let gaps: [f32; BEATS] = std::array::from_fn(|_| rng.range(0.6, 1.5));
    let whole: f32 = gaps.iter().take(count).skip(1).sum();
    let mut at = from;
    std::array::from_fn(|i| {
        if i >= count {
            return f32::INFINITY;
        }
        if i > 0 {
            at += (to - from) * gaps[i] / whole;
        }
        at
    })
}
