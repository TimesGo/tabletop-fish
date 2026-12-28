//! 区分点按和拖动。其余五种互动只从光标轨迹判断。

use std::f32::consts::TAU;

/// 光标的意图。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Intent {
    /// 快扫：高速直冲鱼身，鱼会受惊逃开。
    Rush,
    /// 慢近：中慢速靠近并放缓，鱼转过来打量。
    Approach,
    /// 悬停：停在鱼头前方，鱼凑近回应。
    Nose,
    /// 绕圈：在鱼周围连续画弧，鱼跟着盘旋。
    Circle,
    /// 轻拂：低速划过鱼背或体侧，鱼侧身闪鳞。
    Stroke,
}

impl Intent {
    pub const COUNT: usize = 5;
    /// 全部意图：设置里的写法和界面上的名字。顺序就是编号。
    pub const ALL: [(Self, &str, &str); Self::COUNT] = [
        (Self::Rush, "shy", "迎面快扫"),
        (Self::Approach, "approach", "慢慢靠近"),
        (Self::Nose, "nose", "停在嘴前"),
        (Self::Circle, "circle", "绕鱼画圈"),
        (Self::Stroke, "stroke", "轻拂鱼背"),
    ];
}

/// 温和的意图，先看优先级高的。
const GENTLES: [Intent; 4] = [
    Intent::Circle,
    Intent::Stroke,
    Intent::Nose,
    Intent::Approach,
];

/// 鼠标互动的开关：总开关，以及每种意图各自的开关（按 `Intent` 的编号）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch {
    pub on: bool,
    /// 允许在鱼身上点按和拖动。与快扫独立。
    pub grab: bool,
    pub parts: [bool; Intent::COUNT],
}

impl Default for Touch {
    fn default() -> Self {
        Self {
            on: true,
            grab: true,
            parts: [true; Intent::COUNT],
        }
    }
}

impl Touch {
    pub fn any(&self) -> bool {
        self.grab || self.parts.contains(&true)
    }

    /// 只有轨迹手势需要持续读取光标。
    pub fn reads(&self) -> bool {
        self.on && self.parts.contains(&true)
    }

    pub fn can_grab(&self) -> bool {
        self.on && self.grab
    }

    pub fn allows(&self, intent: Intent) -> bool {
        self.on && self.parts[intent as usize]
    }
}

/// 从左键按下到松开。两帧之间就已松开的短按也交给鱼一次。
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub from: Point,
    pub at: Point,
    threshold: f64,
    pub dragged: bool,
    pub released: bool,
    pub fresh: bool,
}

impl Press {
    pub fn new(at: Point, scale: f64) -> Self {
        Self {
            from: at,
            at,
            threshold: 4.0 * scale,
            dragged: false,
            released: false,
            fresh: true,
        }
    }

    pub fn update(&mut self, at: Point, released: bool) {
        self.at = at;
        // 一旦拖过，回到起点松开也不算点击。
        self.dragged |= (at.0 - self.from.0).hypot(at.1 - self.from.1) >= self.threshold;
        self.released = released;
    }

    pub fn sample(pending: &mut Option<Self>) -> Option<Self> {
        let press = (*pending)?;
        *pending = (!press.released).then_some(Self {
            fresh: false,
            ..press
        });
        Some(press)
    }
}

/// 鱼此刻在屏幕上的样子（虚拟桌面物理像素，y 轴向下）。
#[derive(Clone, Copy, Debug)]
pub struct Body {
    /// 身体中线上的点，从吻端（0）到尾鳍（4），见 `Fish::sense`。
    pub points: [(f64, f64); 5],
    /// 一个体长的像素数。所有距离和速度都要除以它，结果才与缩放和大小无关。
    pub length: f64,
    /// 屏幕缩放。手的快慢要按逻辑像素看，不随鱼的大小变。
    pub scale: f64,
}

/// 对光标的判断，每帧一次。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// 正在进行的意图。没在逗鱼、兴致已过或对应开关关着时为 None。
    pub intent: Option<Intent>,
    /// 光标到鱼身最近处的距离（体长）。没有光标时为无穷大。
    pub distance: f32,
    /// 光标速度（体长/秒），已平滑。
    pub speed: f32,
    /// 绕圈的方向，在屏幕上看：1 逆时针，-1 顺时针，其他意图为 0。
    pub spin: f32,
    /// 光标正冲着鱼慢下来，或者刚在近旁停住，但还看不出想做什么。鱼该留神了。
    pub heed: bool,
}

/// 轨迹至少隔这么久记一个点（秒），帧率再高也不会更密。
const SPACING: f64 = 0.012;
/// 轨迹只留这么久（秒），更早的坐标从内存里抹掉。
const MEMORY: f64 = 2.0;
/// 容量够存 `MEMORY` 秒。
const CAPACITY: usize = 192;
/// 帧间隔超过它就当作中断过，之前的轨迹作废。
const GAP: f32 = 0.25;
/// 快过它只能是光标被程序或跨屏挪走了（体长/秒）。小鱼只有几十像素，甩一下就有八九十。
const TELEPORT: f32 = 150.0;
/// 测速用的时间跨度（秒）。
const SPEED_SPAN: f64 = 0.05;
/// 快扫的速度下限（体长/秒）。下面几个都按默认大小的鱼计，见 `Body::nerve`。
///
/// 真人伸手够东西也很快，每秒上千像素，只是还没到就开始减速。快得多的才是甩过来吓它。
const FLING: f32 = 11.0;
/// 已经在刹车的，刚才更快，门槛放低一些。
const BRAKING: f32 = 9.0;
/// 一直这么快地冲过来、没有要停的意思，不必那么快也吓人。
const STEADY: f32 = 3.6;
/// 慢慢送过来的手，最快也不超过它。
const GENTLE: f32 = 6.5;
/// 至少走过这么远才算快扫（体长）。嘴边快快地挪一小下不该把鱼吓跑。
const RUSH_TRAVEL: f32 = 1.0;
/// 撞上之前留给鱼的反应时间（秒）。
const RUSH_AHEAD: f32 = 0.2;
/// 超过这个距离，温和的意图一概不成立（体长）。
const NEAR: f32 = 1.5;
/// 手在忙别的事时，每忙一下往后这么久都不轻易理会，累计不超过后者（秒）。
const BUSY: f32 = 6.0;
const BUSIEST: f32 = 9.0;
/// 光标停够久，兴致就过了（秒）。
const BORED: f32 = 8.0;
/// 持续晃动也不能无限逗下去。
const LONGEST: f32 = 14.0;
/// 绕过这么多弧度才算绕圈，绕到这么多就腻了。
const LOOPED: f32 = 4.19;
const DIZZY: f32 = 2.5 * TAU;

type Point = (f64, f64);

impl Body {
    /// 默认大小的鱼为 1。大鱼占的地方大，按体长算的速度显得慢，因此门槛要低一些，小鱼反之。
    fn nerve(&self) -> f32 {
        ((self.length / self.scale / 180.0) as f32).powf(-0.8)
    }

    /// 比这还慢就是手停着，只是在抖（体长/秒）。
    fn resting(&self) -> f32 {
        (45.0 * self.scale / self.length).max(0.25) as f32
    }
}

#[derive(Clone, Copy, Default)]
struct Sample {
    t: f64,
    at: Point,
    /// 这一刻的速度大小（体长/秒）。
    speed: f32,
    /// 这一刻鱼身中段在哪，用来算光标相对鱼走了多远。
    fish: Point,
}

/// 固定容量的轨迹环。
struct Trail {
    ring: [Sample; CAPACITY],
    next: usize,
    len: usize,
}

impl Default for Trail {
    fn default() -> Self {
        Self {
            ring: [Sample::default(); CAPACITY],
            next: 0,
            len: 0,
        }
    }
}

impl Trail {
    /// 记下一个点，抹掉过了 `MEMORY` 的。
    fn push(&mut self, s: Sample) {
        self.ring[self.next] = s;
        self.next = (self.next + 1) % CAPACITY;
        self.len = (self.len + 1).min(CAPACITY);
        while self.len > 0 {
            let oldest = (self.next + CAPACITY - self.len) % CAPACITY;
            if s.t - self.ring[oldest].t <= MEMORY {
                break;
            }
            self.ring[oldest] = Sample::default();
            self.len -= 1;
        }
    }

    /// 从新到旧。
    fn back(&self) -> impl Iterator<Item = &Sample> {
        (1..=self.len).map(|i| &self.ring[(self.next + CAPACITY - i) % CAPACITY])
    }

    /// 至少早于 t 的最近一个点，没有那么早的就取最老的。
    fn before(&self, t: f64) -> Option<Sample> {
        self.back()
            .find(|s| s.t <= t + 1e-9)
            .or_else(|| self.back().last())
            .copied()
    }
}

/// 绕圈的累计。
#[derive(Default)]
struct Orbit {
    /// 相对鱼身绕过的角度，屏幕上逆时针为正。
    wound: f32,
    /// 光标自己的行进方向转过的角度。
    bent: f32,
    /// 反向绕的角度，攒多了就重来。
    against: f32,
    last: Option<(f32, f32)>,
    idle: f32,
}

/// 沿身划过的累计。
#[derive(Default)]
struct Sweep {
    travel: f32,
    heading: (f32, f32),
    /// 贴上鱼身之后慢下来过。还在刹车的多半是路过或正要落下。
    landed: bool,
}

/// 光标从歇着到再次歇下的一段移动。
#[derive(Default)]
struct Stride {
    from: Point,
    /// 动身时离鱼身多远（体长）。
    off: f32,
    /// 走了多久，又歇了多久（秒）。
    time: f32,
    rested: f32,
    /// 最快有多快（体长/秒）。
    peak: f32,
    /// 停下时算不算凑到了鱼近旁，见 `closing`。之后鱼怎么动都不改。
    near: bool,
    /// 是把鱼吓跑的那一下。停下来以后也不算凑过来。
    wild: bool,
}

/// 一个记录点上的观察结果。
#[derive(Clone, Copy)]
struct Look {
    at: Point,
    /// 速度向量（体长/秒）和大小。
    velocity: (f32, f32),
    speed: f32,
    distance: f32,
    /// 照现在减速的势头，还会滑出多远（体长）。没在减速时很大。
    glide: f32,
    /// 停下来的地方离鱼身多远（体长）。
    landing: f32,
}

impl Look {
    /// 再走 far 个体长，途中离鱼身最近有多近（体长）。
    fn sweeps(&self, body: &Body, far: f32) -> f32 {
        (0..=8)
            .map(|i| ahead(body, self.at, self.velocity, far * i as f32 / 8.0))
            .map(|at| gap(body, at))
            .fold(f32::MAX, f32::min)
    }
}

#[derive(Default)]
pub struct Gestures {
    trail: Trail,
    clock: f64,
    current: Option<Intent>,
    age: f32,
    cooldown: [f32; Intent::COUNT],
    /// 刚被快扫过，这段时间不理温和的手势。
    shaken: f32,
    orbit: Orbit,
    sweep: Sweep,
    /// 光标停在原地附近多久了。
    anchor: Point,
    still: f32,
    stride: Stride,
    /// 鱼正留神光标，以及这回留神了多久。
    heed: bool,
    heeded: f32,
    /// 手刚在忙别的，还要过多久才不当它在忙（秒）。
    busy: f32,
    /// 在鱼跟前待了多久。
    near: f32,
    /// 打量和亲近一共持续了多久。
    fond: f32,
    /// 当前意图的条件不成立了多久。
    lapse: f32,
}

impl Gestures {
    /// 每帧调用一次。cursor 为 None 表示没有光标，历史随之清空。
    pub fn watch(&mut self, body: &Body, cursor: Option<Point>, touch: &Touch, dt: f32) -> Reading {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let usable = body.length.is_finite() && body.length > 0.0 && body.scale > 0.0;
        let Some(at) = cursor.filter(|c| usable && c.0.is_finite() && c.1.is_finite()) else {
            self.forget();
            return Reading {
                distance: f32::INFINITY,
                ..Default::default()
            };
        };
        self.clock += dt as f64;
        self.cool(dt);
        let distance = gap(body, at);
        let last = self.trail.back().next().copied();
        match last {
            Some(last) if dt <= GAP => self.record(body, last, at, distance, touch),
            _ => self.restart(body, at),
        }
        self.reading(distance, touch)
    }

    fn reading(&self, distance: f32, touch: &Touch) -> Reading {
        let intent = self.current.filter(|&i| touch.allows(i));
        let spin = match intent {
            Some(Intent::Circle) => self.orbit.wound.signum(),
            _ => 0.0,
        };
        Reading {
            intent,
            distance,
            speed: self.trail.back().next().map_or(0.0, |s| s.speed),
            spin,
            heed: self.heed && GENTLES.iter().any(|&i| touch.allows(i)),
        }
    }

    /// 忘掉轨迹，坐标都从内存里抹掉。兴致过没过还记着。
    fn forget(&mut self) {
        if self.trail.len == 0 {
            return;
        }
        *self = Self {
            clock: self.clock,
            cooldown: self.cooldown,
            shaken: self.shaken,
            busy: self.busy,
            ..Default::default()
        };
    }

    /// 从 at 重新记起。此前的停留不算数，免得一出现就当作有意靠近。
    fn restart(&mut self, body: &Body, at: Point) {
        self.forget();
        self.anchor = at;
        self.stride.from = at;
        self.stride.off = gap(body, at);
        self.trail.push(Sample {
            t: self.clock,
            at,
            speed: 0.0,
            fish: body.points[2],
        });
    }

    fn cool(&mut self, dt: f32) {
        self.cooldown
            .iter_mut()
            .for_each(|c| *c = (*c - dt).max(0.0));
        self.shaken = (self.shaken - dt).max(0.0);
        self.busy = (self.busy - dt).max(0.0);
    }

    fn record(&mut self, body: &Body, last: Sample, at: Point, distance: f32, touch: &Touch) {
        let step = (self.clock - last.t) as f32;
        if (step as f64) < SPACING {
            return;
        }
        if length(span(body, last.at, at)) / step > TELEPORT {
            self.restart(body, at);
            return;
        }
        let Some(then) = self.trail.before(self.clock - SPEED_SPAN) else {
            return;
        };
        let velocity = scale(span(body, then.at, at), 1.0 / (self.clock - then.t) as f32);
        let speed = length(velocity);
        self.trail.push(Sample {
            t: self.clock,
            at,
            speed,
            fish: body.points[2],
        });
        if length(span(body, self.anchor, at)) > 0.14 {
            self.anchor = at;
            self.still = 0.0;
        } else {
            self.still += step;
        }
        self.pace(body, at, speed, step);
        let glide = self.glide(speed);
        let look = Look {
            at,
            velocity,
            speed,
            distance,
            glide,
            landing: gap(body, ahead(body, at, velocity, glide.min(0.5 * speed))),
        };
        if self.still < 0.35 && speed < 0.7 * self.stride.peak {
            self.stride.near = look.distance < 1.15 && self.closing(body, &look);
        }
        if self.rushing(body, &look) {
            self.startle(touch);
        } else {
            self.age += step;
            self.judge(body, &look, touch, step);
        }
        self.notice(body, &look, step);
    }

    /// 伸手去够东西时越近越慢，由此估计还会滑多远。
    fn glide(&self, speed: f32) -> f32 {
        let Some(then) = self.trail.before(self.clock - 0.06) else {
            return f32::MAX;
        };
        let brake = (then.speed - speed) / (self.clock - then.t).max(1e-3) as f32;
        if brake > 0.5 * speed {
            speed * speed / (1.8 * brake)
        } else {
            f32::MAX
        }
    }

    /// 记下这一段移动。歇过一阵再动，算新的一段。
    fn pace(&mut self, body: &Body, at: Point, speed: f32, step: f32) {
        let s = &mut self.stride;
        if speed <= body.resting() || self.still > 0.3 {
            s.rested += step;
            // 跟着鱼往嘴前挪了一小步，是专门冲它来的。
            if s.off < 0.8 && s.time > 0.1 && in_front(body, at) {
                self.busy = 0.0;
            }
            return;
        }
        if s.rested > 0.25 {
            // 上一段走了一截、停在离鱼远的地方，是在忙别的。
            let far = length(span(body, s.from, self.anchor)) > 0.4;
            if far && s.peak > 1.0 && gap(body, self.anchor) > 0.7 {
                self.busy = (self.busy + BUSY).min(BUSIEST);
            }
            *s = Stride {
                from: at,
                off: gap(body, at),
                ..Default::default()
            };
        }
        s.rested = 0.0;
        s.time += step;
        s.peak = s.peak.max(speed);
    }

    /// 高速、走得直、眼看要撞上鱼身。
    fn rushing(&self, body: &Body, look: &Look) -> bool {
        let reach = 0.18 + (look.speed * 0.06).min(0.7);
        let before = self
            .trail
            .before(self.clock - 0.06)
            .map_or(0.0, |s| s.speed);
        // 走了一阵的是路过；正在绕圈时，圈里切过尾巴也不算扑过来。
        let least = if self.stride.time > 0.5 || self.orbit.wound.abs() > 1.5 {
            FLING
        } else if look.speed < 0.92 * before {
            BRAKING
        } else if self.steady(look) {
            STEADY
        } else {
            FLING
        };
        let ahead = look.glide.min(look.speed * RUSH_AHEAD);
        look.speed >= least * body.nerve()
            && look.distance <= reach
            && self.travelled(body, look) >= RUSH_TRAVEL
            && self.straight(body)
            // 半路就会停住的，到不了鱼身上。
            && look.sweeps(body, ahead) < 0.18
    }

    /// 速度一直没变过。伸手够东西总是先加速，到半路就开始减速。
    fn steady(&self, look: &Look) -> bool {
        const LONG: f32 = 0.2;
        self.stride.time > LONG
            && self
                .since(LONG as f64)
                .all(|s| (s.speed / look.speed - 1.0).abs() < 0.08)
    }

    /// 这一下（往回到光标还几乎没动的时候，最多一秒）走了多远（体长）。
    fn travelled(&self, body: &Body, look: &Look) -> f32 {
        let (mut far, mut to) = (0.0, look.at);
        for s in self.since(1.0) {
            far += length(span(body, s.at, to));
            to = s.at;
            if s.speed < 0.6 {
                break;
            }
        }
        far
    }

    /// 连着两步都快，且方向没怎么变。单独一下跳变和画圈都不算。
    fn straight(&self, body: &Body) -> bool {
        let mut recent = self.trail.back();
        let (Some(now), Some(mid)) = (recent.next(), recent.next()) else {
            return false;
        };
        let Some(old) = self.trail.before(mid.t - 0.03) else {
            return false;
        };
        let Some(older) = recent.next() else {
            return false;
        };
        let pace = |a: &Sample, b: &Sample| length(span(body, a.at, b.at)) / (b.t - a.t) as f32;
        if pace(mid, now) < 0.6 * STEADY || pace(older, mid) < 0.6 * STEADY {
            return false;
        }
        let (a, b) = (span(body, old.at, mid.at), span(body, mid.at, now.at));
        // 起步之前几乎没动时谈不上转弯。
        let limit = if self.orbit.wound.abs() > 2.0 {
            0.10
        } else {
            0.20
        };
        length(a) < 0.06 || angle(a, b).abs() < limit
    }

    fn startle(&mut self, touch: &Touch) {
        self.shaken = 0.8;
        self.orbit = Orbit::default();
        self.sweep = Sweep::default();
        self.fond = 0.0;
        self.stride.wild = true;
        self.current = touch.allows(Intent::Rush).then_some(Intent::Rush);
        self.age = 0.0;
    }

    fn judge(&mut self, body: &Body, look: &Look, touch: &Touch, step: f32) {
        if self.current == Some(Intent::Rush) && self.age < 0.35 {
            return;
        }
        if self.shaken > 0.0 {
            self.current = None;
            return;
        }
        self.wind(body, look, step);
        self.brush(body, look, step);
        self.sustain(body, look, touch, step);
        self.begin(body, look, touch);
    }

    /// 累计绕鱼身的角度。
    fn wind(&mut self, body: &Body, look: &Look, step: f32) {
        let o = &mut self.orbit;
        o.idle = if look.speed < 0.35 {
            o.idle + step
        } else {
            0.0
        };
        let around = span(body, body.points[2], look.at);
        let radius = length(around);
        if o.idle > 0.4 || !(0.2..=2.4).contains(&radius) || look.distance > NEAR {
            *o = Orbit::default();
            return;
        }
        if o.idle > 0.0 {
            return;
        }
        let Some(then) = self.trail.back().nth(1) else {
            return;
        };
        let before = span(body, body.points[2], then.at);
        // y 轴向下，取负号后逆时针为正。
        let turned = -angle(before, around);
        if o.wound * turned < 0.0 {
            o.against += turned.abs();
            if o.against > 0.7 {
                *o = Orbit::default();
                return;
            }
        } else {
            o.against = (o.against - turned.abs()).max(0.0);
        }
        o.wound += turned;
        if let Some(last) = o.last {
            let bent = -angle(last, look.velocity);
            // 急折返不是画弧。
            o.bent = if bent.abs() > 1.7 { 0.0 } else { o.bent + bent };
        }
        o.last = Some(look.velocity);
    }

    /// 累计贴着鱼身、顺着身体轴线的行程。
    fn brush(&mut self, body: &Body, look: &Look, step: f32) {
        // 划得慢时手抖占的比重大，方向要看长一点。
        let Some(then) = self.trail.before(self.clock - 0.15) else {
            return;
        };
        // 鱼在游，手是跟着鱼划的：行程按相对鱼身的位移算。
        let mut way = span(body, then.at, look.at);
        if then.fish != (0.0, 0.0) {
            let swum = span(body, then.fish, body.points[2]);
            way = (way.0 - swum.0, way.1 - swum.1);
        }
        let speed = length(way) / (self.clock - then.t).max(1e-3) as f32;
        if look.distance > 0.3 || speed > 2.8 || alongside(body, look.at) < -0.05 {
            self.sweep = Sweep::default();
            return;
        }
        // 手自己走得多快，看长一点，抖动就抵消了。
        let own = self.trail.before(self.clock - 0.4).map_or(0.0, |s| {
            length(span(body, s.at, look.at)) / (self.clock - s.t).max(1e-3) as f32
        });
        let s = &mut self.sweep;
        if !s.landed && look.speed < 0.3 * self.stride.peak {
            (s.landed, s.travel) = (true, 0.0);
        }
        // 手停着、鱼自己从光标边游过，不算拂。
        if !(0.1..=2.4).contains(&speed) || own < (0.4 * body.resting()).max(0.15) {
            return;
        }
        let heading = scale(way, 1.0 / length(way).max(1e-6));
        let axis = span(body, body.points[4], body.points[0]);
        if dot(heading, axis).abs() < 0.75 * length(axis) {
            s.travel = 0.0;
            return;
        }
        // 弧线和来回蹭要从头算。
        if s.travel == 0.0 || dot(heading, s.heading) < 0.75 {
            *s = Sweep {
                travel: 0.0,
                heading,
                landed: s.landed,
            };
        }
        // 只算手自己划过的那部分。
        s.travel += speed.min(1.5 * own.min(look.speed)) * step;
    }

    /// 正在进行的意图是否还成立。
    fn sustain(&mut self, body: &Body, look: &Look, touch: &Touch, step: f32) {
        let Some(intent) = self.current else {
            return;
        };
        let holds = match intent {
            Intent::Rush => false,
            Intent::Circle => self.orbit.wound.abs() > 1.0,
            Intent::Stroke => self.still < 0.35 && look.distance < 0.35,
            Intent::Approach => look.distance < NEAR && !leaving(body, look),
            Intent::Nose => {
                look.distance < 1.2
                    && !leaving(body, look)
                    && (self.still > 0.3 || in_front(body, look.at))
            }
        };
        self.lapse = if holds { 0.0 } else { self.lapse + step };
        if matches!(intent, Intent::Approach | Intent::Nose) {
            self.fond += step;
            if self.still >= BORED || self.fond >= LONGEST {
                self.tire(&[Intent::Approach, Intent::Nose], 6.0);
                return;
            }
        }
        if intent == Intent::Circle && self.orbit.wound.abs() >= DIZZY {
            self.tire(&[Intent::Circle], 5.0);
            self.orbit = Orbit::default();
            return;
        }
        let gone = look.distance > NEAR || !touch.allows(intent) || intent == Intent::Rush;
        if gone || (self.lapse > 0.25 && self.age > 0.4) {
            self.current = None;
            if intent == Intent::Stroke {
                self.cooldown[intent as usize] = 0.8;
            }
        }
    }

    fn tire(&mut self, intents: &[Intent], rest: f32) {
        intents
            .iter()
            .for_each(|&i| self.cooldown[i as usize] = rest);
        self.current = None;
        self.fond = 0.0;
    }

    /// 按优先级开始新的意图，只能打断比自己低的。
    fn begin(&mut self, body: &Body, look: &Look, touch: &Touch) {
        let rank = |i: Intent| match i {
            Intent::Rush => 4,
            Intent::Circle => 3,
            Intent::Stroke => 2,
            Intent::Nose => 1,
            Intent::Approach => 0,
        };
        let floor = self.current.map_or(-1, rank);
        let found = GENTLES
            .into_iter()
            .filter(|&i| rank(i) > floor && touch.allows(i) && self.cooldown[i as usize] <= 0.0)
            .find(|&i| match i {
                Intent::Rush => false,
                Intent::Circle => self.circled(look),
                // 还没落稳的，多划一段才看得出不是路过。
                Intent::Stroke => self.sweep.travel >= if self.sweep.landed { 0.22 } else { 0.6 },
                Intent::Nose => self.nosing(body, look),
                Intent::Approach => self.approaching(body, look, touch),
            });
        if let Some(intent) = found {
            self.current = Some(intent);
            self.age = 0.0;
            self.lapse = 0.0;
        }
    }

    fn circled(&self, look: &Look) -> bool {
        let o = &self.orbit;
        o.wound.abs() >= LOOPED && o.bent * o.wound.signum() > 2.4 && look.distance < NEAR
    }

    /// 最近 span 秒里的点。
    fn since(&self, span: f64) -> impl Iterator<Item = &Sample> {
        let from = self.clock - span;
        self.trail.back().take_while(move |s| s.t >= from)
    }

    /// 这一下是慢慢送过来的。点按钮的移动又短又急。
    fn gentle(&self, body: &Body) -> bool {
        self.stride.time >= 0.7 && self.stride.peak <= GENTLE * body.nerve()
    }

    /// 光标自己朝鱼这边走近了，不是鱼游到它跟前。
    fn closing(&self, body: &Body, look: &Look) -> bool {
        let s = &self.stride;
        let moved = length(span(body, s.from, look.at));
        // 只看手自己走的：离现在的鱼身近了多少。鱼也在往这边游时，改和动身那一刻比。
        let closer = gap(body, s.from) - look.distance;
        let met = s.off - look.distance > 0.35 && moved > 0.6;
        !s.wild && (met || closer > (0.25 * moved).max(0.22))
    }

    /// 要不要留神：光标自己凑过来，眼看就停在近旁；或者在跟前待了一会儿。停久了还没下文就作罢。
    fn notice(&mut self, body: &Body, look: &Look, step: f32) {
        let s = &self.stride;
        let near = if self.still < 0.35 {
            self.closing(body, look)
        } else {
            s.near
        };
        let coming = near
            && look.distance < NEAR
            && look.landing < 1.0
            && s.peak > 0.3
            && look.speed < 0.9 * s.peak
            // 手刚在忙别的，要慢慢过来才算。
            && (self.busy <= 0.0 || self.gentle(body));
        // 一直没慢下来的是路过，不算待着。
        if look.distance > 0.8 || self.still > 1.0 {
            self.near = 0.0;
        } else if look.speed < 0.7 * s.peak {
            self.near += step;
        }
        let lingers = self.near > 0.3 && self.busy <= 0.0;
        let stays = self.heed && look.landing < 1.2;
        self.heed = self.shaken <= 0.0
            && self.cooldown[Intent::Nose as usize] <= 0.0
            && self.still < 1.2
            && self.heeded < 4.0
            && !leaving(body, look)
            && (coming || lingers || stays);
        self.heeded = if self.heed {
            self.heeded + step
        } else {
            (self.heeded - 0.5 * step).max(0.0)
        };
    }

    /// 停稳在嘴前。慢慢送过来的、一直跟着鱼头挪的很快回应；其他的要多等一会，多半只是在点东西。
    fn nosing(&self, body: &Body, look: &Look) -> bool {
        if !in_front(body, look.at) || look.distance > 0.65 {
            return false;
        }
        let courted = self.busy <= 0.0 && self.heeded > 0.6;
        let wait = if courted || self.gentle(body) {
            0.3
        } else {
            1.5
        };
        // 光标得是自己过来的，不是鱼游到它跟前。
        let walked = self
            .trail
            .back()
            .any(|s| length(span(body, s.at, look.at)) > 0.35);
        // 停下时鱼头就在跟前才算；过了一阵鱼自己游过来的不算，已经在打量的除外。
        let fresh = self.still < wait + 1.0 || self.current == Some(Intent::Approach);
        walked && self.still >= wait && fresh
    }

    /// 朝鱼身过来，正在放缓，会停在近旁。慢慢送过来的马上理会，看不准的等它停稳。
    fn approaching(&self, body: &Body, look: &Look, touch: &Touch) -> bool {
        let circling = self.orbit.wound.abs() > 1.6 && self.orbit.bent.abs() > 1.0;
        if !self.stride.near
            || self.stride.peak < 0.3
            || look.distance > 1.15
            || circling
            || (touch.allows(Intent::Nose) && in_front(body, look.at))
        {
            return false;
        }
        let gentle = self.gentle(body);
        // 落在头边的，多半还要往嘴前挪。
        let beside = look.distance < 0.4 && alongside(body, look.at) < 0.45;
        let slow = look.speed < (0.4 * self.stride.peak).min(1.2);
        if gentle && slow && self.still < 0.8 && !beside && look.distance > 0.2 {
            return look.landing < 1.0;
        }
        // 手落在身上的，多半接着就要抚摸，再等久一点。
        let wait = if gentle && look.distance > 0.2 {
            0.5
        } else {
            0.8
        };
        (wait..1.6).contains(&self.still)
            && look.speed < 0.6 * body.resting()
            && (gentle || self.busy <= 0.0)
    }
}

/// 在吻端后面多远（体长），在嘴前为负。
fn alongside(body: &Body, at: Point) -> f32 {
    let back = span(body, body.points[0], body.points[1]);
    dot(span(body, body.points[0], at), back) / length(back).max(1e-6)
}

/// 沿眼下的方向再走 far 个体长，会到哪里。
fn ahead(body: &Body, at: Point, velocity: (f32, f32), far: f32) -> Point {
    let far = far as f64 * body.length / length(velocity).max(1e-6) as f64;
    (
        at.0 + velocity.0 as f64 * far,
        at.1 + velocity.1 as f64 * far,
    )
}

/// 光标正快步走开。
fn leaving(body: &Body, look: &Look) -> bool {
    let from = span(body, body.points[2], look.at);
    look.speed > 1.5 && dot(look.velocity, from) > 0.5 * look.speed * length(from)
}

/// 嘴前的礼貌区。
fn in_front(body: &Body, at: Point) -> bool {
    let ahead = span(body, body.points[1], body.points[0]);
    let long = length(ahead);
    if long <= 0.0 {
        return false;
    }
    let ahead = scale(ahead, 1.0 / long);
    let to = span(body, body.points[0], at);
    let along = dot(to, ahead);
    let aside = (to.0 * ahead.1 - to.1 * ahead.0).abs();
    (0.02..0.85).contains(&along) && aside < 0.2 + 0.4 * along
}

/// a 到 b 的位移（体长）。
fn span(body: &Body, a: Point, b: Point) -> (f32, f32) {
    (
        ((b.0 - a.0) / body.length) as f32,
        ((b.1 - a.1) / body.length) as f32,
    )
}

/// 点到鱼身中线的距离（体长）。
fn gap(body: &Body, at: Point) -> f32 {
    body.points
        .windows(2)
        .map(|w| {
            let (seg, to) = (span(body, w[0], w[1]), span(body, w[0], at));
            let t = (dot(to, seg) / dot(seg, seg).max(1e-9)).clamp(0.0, 1.0);
            length((to.0 - seg.0 * t, to.1 - seg.1 * t))
        })
        .fold(f32::MAX, f32::min)
}

fn dot(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

fn length(a: (f32, f32)) -> f32 {
    a.0.hypot(a.1)
}

fn scale(a: (f32, f32), k: f32) -> (f32, f32) {
    (a.0 * k, a.1 * k)
}

/// 从 a 转到 b 的角度，范围 ±π。
fn angle(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 * b.1 - a.1 * b.0).atan2(dot(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fish::View;
    use crate::fish::motion::Rng;
    use std::f64::consts::{PI, TAU};

    const CLASSES: [Intent; 5] = [
        Intent::Rush,
        Intent::Approach,
        Intent::Nose,
        Intent::Circle,
        Intent::Stroke,
    ];

    fn pick(rng: &mut Rng, a: f64, b: f64) -> f64 {
        a + (b - a) * rng.unit() as f64
    }

    fn sign(rng: &mut Rng) -> f64 {
        if rng.unit() < 0.5 { -1.0 } else { 1.0 }
    }

    /// 标准正态。
    fn normal(rng: &mut Rng) -> f64 {
        let r = (-2.0 * (1.0 - rng.unit() as f64).ln()).sqrt();
        r * (TAU * rng.unit() as f64).cos()
    }

    fn polar(angle: f64, r: f64) -> Point {
        (angle.cos() * r, angle.sin() * r)
    }

    fn add(a: Point, b: Point) -> Point {
        (a.0 + b.0, a.1 + b.1)
    }

    fn sub(a: Point, b: Point) -> Point {
        (a.0 - b.0, a.1 - b.1)
    }

    fn mul(a: Point, k: f64) -> Point {
        (a.0 * k, a.1 * k)
    }

    fn lerp(a: Point, b: Point, k: f64) -> Point {
        add(a, mul(sub(b, a), k))
    }

    /// 人手点到点移动的位置进度。
    fn jerk(u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        u * u * u * (10.0 - 15.0 * u + 6.0 * u * u)
    }

    /// 一条游动的鱼：匀速直游，单位是逻辑像素。
    #[derive(Clone, Copy)]
    struct Swimmer {
        start: Point,
        heading: f64,
        speed: f64,
        length: f64,
        scale: f64,
    }

    impl Swimmer {
        fn random(rng: &mut Rng, i: usize) -> Self {
            let view = if i % 2 == 0 { View::Side } else { View::Top };
            let heading = match view {
                View::Side => pick(rng, -0.2, 0.2) + if rng.unit() < 0.5 { PI } else { 0.0 },
                View::Top => pick(rng, -PI, PI),
            };
            // 品种个头不同；一半静止，一半缓慢游动。
            let length = 180.0 * pick(rng, 0.72, 1.3);
            let speed = if i / 2 % 2 == 0 {
                0.0
            } else {
                length * pick(rng, 0.1, 0.4)
            };
            Self {
                start: (900.0, 600.0),
                heading,
                speed,
                length,
                scale: [1.0, 1.25, 1.5, 2.0][i % 4],
            }
        }

        fn drift(&self, t: f64) -> Point {
            polar(self.heading, self.speed * t)
        }

        /// 身体上某点（体长，重心为 0、向前为正），再往侧面偏 aside。
        fn spot(&self, t: f64, ahead: f64, aside: f64) -> Point {
            let along = polar(self.heading, ahead * self.length);
            let side = polar(self.heading + PI / 2.0, aside * self.length);
            add(add(self.start, self.drift(t)), add(along, side))
        }

        fn body(&self, t: f64) -> Body {
            let points =
                [0.4, 0.1, -0.2, -0.5, -0.8].map(|s| mul(self.spot(t, s, 0.0), self.scale));
            Body {
                points,
                length: self.length * self.scale,
                scale: self.scale,
            }
        }
    }

    /// 一条合成轨迹：给定时间返回光标位置（逻辑像素）。
    struct Path {
        duration: f64,
        at: Box<dyn Fn(f64) -> Point>,
        /// 按轨迹本身算，手势在什么时刻已经做到位。
        ready: f64,
    }

    /// 冲着鱼身上某处一甩，停住或穿过去。
    fn rush(rng: &mut Rng, fish: Swimmer) -> Path {
        let lead = pick(rng, 0.3, 0.8);
        // 鼠标一甩：每秒 900 到 6000 逻辑像素。
        let speed = pick(rng, 900.0, 6000.0);
        let from = pick(rng, 1.8, 5.0) * fish.length;
        let angle = pick(rng, -PI, PI);
        let through = if rng.unit() < 0.5 {
            0.0
        } else {
            pick(rng, 0.3, 2.0)
        };
        let ahead = pick(rng, -0.55, 0.35);
        let travel = from * (1.0 + through * 0.5);
        // 一半匀速甩过去，一半是起步加速、末尾收住的手臂动作。
        let smooth = rng.unit() < 0.5;
        let time = travel / speed;
        let aim = fish.spot(lead + from / speed, ahead, pick(rng, -0.08, 0.08));
        let start = add(aim, polar(angle, from));
        let ready = lead + (from - 0.5 * fish.length).max(0.0) / speed;
        Path {
            duration: lead + time + 1.0,
            at: Box::new(move |t| {
                let u = ((t - lead) / time).clamp(0.0, 1.0);
                let gone = travel * if smooth { jerk(u) } else { u };
                add(start, polar(angle, -gone))
            }),
            ready,
        }
    }

    /// 从远处过来，停在体侧或身后。
    fn approach(rng: &mut Rng, fish: Swimmer) -> Path {
        let lead = pick(rng, 0.3, 0.8);
        let time = pick(rng, 0.7, 2.0);
        // 与鱼头方向成 70 度以上，即体侧和身后。
        let side = sign(rng);
        let angle = fish.heading + side * pick(rng, 70f64.to_radians(), PI);
        let away = pick(rng, 0.45, 1.0) * fish.length;
        let travel = pick(rng, 150.0, 400.0);
        // 离鱼身最近处大约是 away。
        let ahead = if (angle - fish.heading).cos() < -0.7 {
            -0.8
        } else {
            pick(rng, -0.6, 0.0)
        };
        let end = add(fish.spot(lead + time, ahead, 0.0), polar(angle, away));
        let start = add(end, polar(angle + pick(rng, -0.4, 0.4), travel));
        Path {
            duration: lead + time + 2.5,
            at: Box::new(move |t| lerp(start, end, jerk((t - lead) / time))),
            // 过了行程中点开始减速。
            ready: lead + time * 0.6,
        }
    }

    /// 送到嘴前，停住或轻轻晃。
    fn nose(rng: &mut Rng, fish: Swimmer) -> Path {
        let lead = pick(rng, 0.3, 0.8);
        let time = pick(rng, 0.5, 1.6);
        let ahead = 0.4 + pick(rng, 0.2, 0.55);
        let end = fish.spot(lead + time + 0.4, ahead, pick(rng, -0.15, 0.15));
        let angle = fish.heading + pick(rng, -1.3, 1.3);
        let start = add(end, polar(angle, pick(rng, 0.8, 3.0) * fish.length));
        let wiggle = if rng.unit() < 0.5 {
            0.0
        } else {
            pick(rng, 0.01, 0.06) * fish.length
        };
        let rate = pick(rng, 1.0, 3.0);
        Path {
            duration: lead + time + 3.0,
            at: Box::new(move |t| {
                let held = (t - lead - time).max(0.0);
                let shake = (0.0, wiggle * (TAU * rate * held).sin());
                add(lerp(start, end, jerk((t - lead) / time)), shake)
            }),
            ready: lead + time + 0.35,
        }
    }

    /// 绕着鱼画圈或椭圆。
    fn circle(rng: &mut Rng, fish: Swimmer) -> Path {
        let lead = pick(rng, 0.3, 0.8);
        let period = pick(rng, 0.8, 2.6);
        let turns = pick(rng, 1.5, 3.0);
        let radius = pick(rng, 0.65, 1.3) * fish.length;
        let squash = pick(rng, 0.7, 1.0);
        let (from, way) = (pick(rng, -PI, PI), sign(rng));
        let middle = -0.2 + pick(rng, -0.15, 0.15);
        let time = period * turns;
        let at = move |t: f64| {
            let u = (t - lead).clamp(0.0, time);
            // 起手加速的一小段。
            let u = if u < 0.3 { u * u / 0.6 } else { u - 0.15 };
            let a = from + way * TAU * u / period;
            add(
                fish.spot(t.min(lead + time), middle, 0.0),
                (a.cos() * radius, a.sin() * radius * squash),
            )
        };
        Path {
            duration: lead + time + 0.8,
            at: Box::new(at),
            ready: lead + 0.15 + period * 240.0 / 360.0,
        }
    }

    /// 贴着鱼身顺着轴线慢慢划过。
    fn stroke(rng: &mut Rng, fish: Swimmer) -> Path {
        let come = pick(rng, 0.7, 1.6);
        stroke_from(rng, fish, come, (80.0, 300.0))
    }

    /// come 秒内从 reach 逻辑像素外凑过来，再开始轻抚。
    fn stroke_from(rng: &mut Rng, fish: Swimmer, come: f64, reach: (f64, f64)) -> Path {
        let lead = pick(rng, 0.3, 0.8);
        // 轻抚：每秒 45 到 300 逻辑像素。
        let speed = pick(rng, 45.0, 300.0);
        let long = pick(rng, 0.6, 1.1);
        let way = sign(rng);
        let middle = pick(rng, -0.3, 0.0);
        let aside = pick(rng, -0.13, 0.13);
        let tilt = pick(rng, -0.2, 0.2);
        let time = long * fish.length / speed;
        let from = middle - way * long * 0.5;
        let outside = polar(pick(rng, -PI, PI), pick(rng, reach.0, reach.1));
        Path {
            duration: lead + come + time + 0.8,
            at: Box::new(move |t| {
                if t < lead + come {
                    let start = fish.spot(lead + come, from, aside - tilt * long * 0.5);
                    return lerp(add(start, outside), start, jerk((t - lead) / come));
                }
                let u = ((t - lead - come) / time).min(1.0);
                let along = from + way * long * u;
                let across = aside + tilt * long * (u - 0.5);
                fish.spot(t.min(lead + come + time), along, across)
            }),
            ready: lead + come + 0.32 * fish.length / speed,
        }
    }

    struct Run {
        /// 依次出现过的意图和出现时刻。
        seen: Vec<(Intent, f64)>,
    }

    impl Run {
        fn first(&self) -> Option<Intent> {
            self.seen.first().map(|s| s.0)
        }

        fn has(&self, intent: Intent) -> bool {
            self.seen.iter().any(|s| s.0 == intent)
        }
    }

    /// 按帧率回放，带手抖和整数像素。
    fn play(rng: &mut Rng, fish: Swimmer, path: &Path, fps: f64, touch: Touch) -> Run {
        let mut g = Gestures::default();
        let mut seen: Vec<(Intent, f64)> = Vec::new();
        let mut now = None;
        let mut tremor = (0.0, 0.0);
        for i in 0..(path.duration * fps) as usize {
            let t = i as f64 / fps;
            tremor = add(mul(tremor, 0.6), (normal(rng) * 0.5, normal(rng) * 0.5));
            let p = mul(add((path.at)(t), tremor), fish.scale);
            let cursor = Some((p.0.round(), p.1.round()));
            let r = g.watch(&fish.body(t), cursor, &touch, (1.0 / fps) as f32);
            assert!(r.distance.is_finite() && r.speed.is_finite() && r.spin.is_finite());
            if r.intent != now {
                now = r.intent;
                seen.extend(now.map(|n| (n, t)));
            }
        }
        Run { seen }
    }

    type Make = fn(&mut Rng, Swimmer) -> Path;
    const MAKERS: [Make; 5] = [rush, approach, nose, circle, stroke];

    fn percentile(sorted: &[f64], p: f64) -> f64 {
        sorted[((sorted.len() - 1) as f64 * p).round() as usize]
    }

    /// 几个种子合并统计，免得阈值只合某一组轨迹。
    const SEEDS: [u64; 4] = [20261226, 1, 2, 3];

    #[test]
    fn recognises_the_five_gestures() {
        const EACH: usize = 160 * SEEDS.len();
        let mut rngs = SEEDS.map(Rng::new);
        let mut matrix = [[0usize; 6]; 5];
        let mut delays: [Vec<f64>; 5] = Default::default();
        let mut scared = 0;
        for (row, make) in MAKERS.iter().enumerate() {
            for i in 0..EACH {
                let rng = &mut rngs[i / 160];
                let fish = Swimmer::random(rng, i);
                let path = make(rng, fish);
                let fps = if i / 4 % 2 == 0 { 60.0 } else { 144.0 };
                let run = play(rng, fish, &path, fps, Touch::default());
                let got = run.first();
                matrix[row][got.map_or(5, |g| g as usize)] += 1;
                if let Some(&(g, t)) = run.seen.first()
                    && g == CLASSES[row]
                {
                    delays[row].push((t - path.ready) * 1000.0);
                }
                scared += (CLASSES[row] == Intent::Stroke && run.has(Intent::Rush)) as usize;
            }
        }
        println!("混淆矩阵（行为实际，列为判断）：快扫 慢近 嘴前 绕圈 轻拂 无");
        for (row, m) in matrix.iter().enumerate() {
            println!("{:?}\t{m:?}", CLASSES[row]);
        }
        for (row, d) in delays.iter_mut().enumerate() {
            d.sort_by(f64::total_cmp);
            println!(
                "{:?} 延迟 ms：P50 {:.0}，P95 {:.0}",
                CLASSES[row],
                percentile(d, 0.5),
                percentile(d, 0.95)
            );
        }
        println!("轻拂误判为快扫 {scared}/{EACH}");
        for (row, m) in matrix.iter().enumerate() {
            let recall = m[row] as f64 / EACH as f64;
            assert!(recall >= 0.9, "{:?} 召回 {recall}", CLASSES[row]);
            let mixed = EACH - m[row] - m[5];
            assert!(mixed * 10 < EACH, "{:?} 混淆 {mixed}", CLASSES[row]);
        }
        assert!(scared * 50 < EACH, "轻拂误判 {scared}");
    }

    /// 办公时的鼠标：一段段移动和停顿。
    fn office(rng: &mut Rng, kind: usize, seconds: f64) -> Vec<(f64, f64, Point, Point)> {
        const W: f64 = 1920.0;
        const H: f64 = 1080.0;
        let anywhere = |rng: &mut Rng| (pick(rng, 0.0, W), pick(rng, 0.0, H));
        let mut at = anywhere(rng);
        let mut t = 0.0;
        let mut moves = Vec::new();
        while t < seconds {
            let near = |rng: &mut Rng, p: Point, x: f64, y: f64| {
                (
                    (p.0 + pick(rng, -x, x)).clamp(0.0, W),
                    (p.1 + pick(rng, -y, y)).clamp(0.0, H),
                )
            };
            let (to, pause) = match kind {
                // 浏览：跨屏移动，停下来读。
                0 => (anywhere(rng), pick(rng, 0.3, 6.0)),
                // 在按钮网格里点来点去。
                1 => {
                    let cell = near(rng, at, 500.0, 250.0);
                    let cell = (
                        (cell.0 / 96.0).round() * 96.0,
                        (cell.1 / 40.0).round() * 40.0,
                    );
                    (cell, pick(rng, 0.2, 1.6))
                }
                // 编辑：小幅抖动、长时间不动，偶尔挪远。
                _ => match rng.unit() {
                    u if u < 0.6 => (near(rng, at, 40.0, 20.0), pick(rng, 0.1, 1.5)),
                    u if u < 0.8 => (at, pick(rng, 8.0, 40.0)),
                    _ => (anywhere(rng), pick(rng, 0.5, 3.0)),
                },
            };
            let far = (to.0 - at.0).hypot(to.1 - at.1);
            // Fitts 定律：越远越久。
            let time = (0.12 + 0.13 * (1.0 + far / 30.0).log2()) * pick(rng, 0.8, 1.3);
            moves.push((t, time, at, to));
            t += time + pause;
            at = to;
        }
        moves
    }

    /// 鱼在屏幕上找地方缓慢游过去。
    struct Wander {
        fish: Swimmer,
        target: Point,
    }

    impl Wander {
        fn step(&mut self, rng: &mut Rng, dt: f64) {
            let f = &mut self.fish;
            let to = sub(self.target, f.start);
            if to.0.hypot(to.1) < f.length {
                self.target = (pick(rng, 250.0, 1650.0), pick(rng, 200.0, 880.0));
                f.speed = f.length * pick(rng, 0.25, 0.7);
            }
            let want = to.1.atan2(to.0) - f.heading;
            let want = (want + PI).rem_euclid(TAU) - PI;
            f.heading += want.clamp(-1.2 * dt, 1.2 * dt);
            f.start = add(f.start, polar(f.heading, f.speed * dt));
        }
    }

    #[derive(Default, Debug)]
    struct Office {
        far: usize,
        /// 经过鱼附近的移动次数，以及其中招来打量、亲近或绕圈的次数。
        passes: usize,
        drawn: [usize; 3],
        flagged: usize,
        rush: usize,
        stroke: usize,
    }

    fn work(rng: &mut Rng, kind: usize, tally: &mut Office) {
        let fps = 60.0;
        let moves = office(rng, kind, 300.0);
        let mut wander = Wander {
            fish: Swimmer {
                start: (960.0, 540.0),
                heading: 0.0,
                speed: 90.0,
                length: 180.0,
                scale: 1.0,
            },
            target: (400.0, 400.0),
        };
        let mut g = Gestures::default();
        let (mut next, mut now) = (0, None);
        let (mut near, mut flagged) = (false, false);
        for i in 0..300 * 60 {
            let t = i as f64 / fps;
            wander.step(rng, 1.0 / fps);
            if next < moves.len() && t >= moves[next].0 {
                tally.passes += near as usize;
                tally.flagged += (near && flagged) as usize;
                (near, flagged) = (false, false);
                next += 1;
            }
            let (from, time, a, b) = moves[next - 1];
            let u = (t - from) / time;
            let p = add(lerp(a, b, jerk(u)), (normal(rng) * 0.4, normal(rng) * 0.4));
            let body = wander.fish.body(0.0);
            let cursor = Some((p.0.round(), p.1.round()));
            let r = g.watch(&body, cursor, &Touch::default(), (1.0 / fps) as f32);
            near |= u < 1.0 && r.distance < 1.5;
            if let Some(intent) = r.intent {
                // 快扫是一下子的事，看它开始时离得多远；其余的全程都要看。
                tally.far +=
                    (r.distance > 1.5 && (intent != Intent::Rush || r.intent != now)) as usize;
                let soft = match intent {
                    Intent::Approach => Some(0),
                    Intent::Nose => Some(1),
                    Intent::Circle => Some(2),
                    _ => None,
                };
                if r.intent != now {
                    // 之前逗着的鱼，光标走开时还没收起，不算这次经过招来的。
                    flagged |= soft.is_some();
                    match soft {
                        Some(k) => tally.drawn[k] += 1,
                        None if intent == Intent::Rush => tally.rush += 1,
                        None => tally.stroke += 1,
                    }
                }
            }
            now = r.intent;
        }
    }

    #[test]
    fn leaves_office_work_alone() {
        let mut rngs = [77, 1, 2, 3].map(Rng::new);
        let mut all = Office::default();
        for kind in 0..3 {
            let mut tally = Office::default();
            // 同一类多回放几组，比例才稳。
            for rng in &mut rngs {
                work(rng, kind, &mut tally);
            }
            println!("办公轨迹 {kind}（4 组 × 5 分钟）：{tally:?}");
            all.far += tally.far;
            all.passes += tally.passes;
            all.flagged += tally.flagged;
            all.rush += tally.rush;
        }
        let rate = all.flagged as f64 / all.passes.max(1) as f64;
        println!(
            "远处误触帧 {}；近处经过 {} 次，误招 {}（{:.2}%）；快扫 {} 次",
            all.far,
            all.passes,
            all.flagged,
            rate * 100.0,
            all.rush
        );
        assert_eq!(all.far, 0);
        assert!(rate < 0.02, "{rate}");
    }

    /// 光标不动，鱼自己游到跟前。
    #[test]
    fn a_resting_cursor_is_not_teasing() {
        let mut rng = Rng::new(5);
        for i in 0..200 {
            let mut fish = Swimmer::random(&mut rng, i);
            fish.speed = fish.length * pick(&mut rng, 0.2, 0.7);
            // 让鱼从远处直游过光标。
            let spot = fish.spot(6.0, pick(&mut rng, 0.0, 1.0), pick(&mut rng, -0.3, 0.3));
            let path = Path {
                duration: 12.0,
                at: Box::new(move |_| spot),
                ready: 0.0,
            };
            let run = play(&mut rng, fish, &path, 60.0, Touch::default());
            assert!(run.seen.is_empty(), "{i}: {:?}", run.seen);
        }
    }

    fn sample(i: usize, seed: u64, class: usize, touch: Touch) -> Run {
        let mut rng = Rng::new(seed);
        let fish = Swimmer::random(&mut rng, i);
        let path = MAKERS[class](&mut rng, fish);
        play(&mut rng, fish, &path, 60.0, touch)
    }

    /// 一下子扑到鱼身上再轻抚：扑过来那一下本就像快扫，只记录，不设门槛。
    #[test]
    fn pouncing_before_stroking() {
        let mut rng = Rng::new(41);
        let scared = (0..160)
            .filter(|&i| {
                let fish = Swimmer::random(&mut rng, i);
                let come = pick(&mut rng, 0.3, 0.6);
                let path = stroke_from(&mut rng, fish, come, (150.0, 400.0));
                play(&mut rng, fish, &path, 60.0, Touch::default()).has(Intent::Rush)
            })
            .count();
        println!("猛扑过来再轻抚，被当成快扫 {scared}/160");
    }

    /// 与 motion 里受惊测试同样的扫法：半秒从 900 像素外扫向游着的鱼。
    #[test]
    fn a_sweep_after_a_swimming_fish_is_a_rush() {
        for seed in 0..48u32 {
            let mut g = Gestures::default();
            let (heading, angle) = (seed as f64 * 0.37, seed as f64 * 0.9);
            let mut rushed = false;
            for i in 0..30 {
                let t = i as f64 / 60.0;
                // 体长 360 像素，鱼每秒游一个体长。
                let centre = add((1900.0, 1000.0), polar(heading, 360.0 * t));
                let points =
                    [0.4, 0.1, -0.2, -0.5, -0.8].map(|s| add(centre, polar(heading, s * 360.0)));
                let body = Body {
                    points,
                    length: 360.0,
                    scale: 2.0,
                };
                let at = add(centre, polar(angle, 900.0 * (1.0 - i as f64 / 30.0)));
                let r = g.watch(&body, Some(at), &Touch::default(), 1.0 / 60.0);
                rushed |= r.intent == Some(Intent::Rush);
            }
            assert!(rushed, "{seed}");
        }
    }

    #[test]
    fn switches_silence_their_own_intent_only() {
        for class in 0..5 {
            let off = CLASSES[class];
            let mut others = 0;
            for i in 0..40 {
                let mut touch = Touch::default();
                touch.parts[off as usize] = false;
                let run = sample(i, 300 + i as u64, class, touch);
                assert!(!run.has(off), "{off:?} 已关掉");
                others += run.first().is_some() as usize;
                if off == Intent::Rush {
                    assert!(run.seen.is_empty(), "快扫变成了 {:?}", run.seen);
                }
                // 只留自己这一项也照样认得。
                let mut only = Touch {
                    on: true,
                    grab: false,
                    parts: [false; 5],
                };
                only.parts[off as usize] = true;
                let run = sample(i, 300 + i as u64, class, only);
                assert!(run.seen.iter().all(|s| s.0 == off));
            }
            println!("关掉 {off:?} 后，40 条里仍有别的反应 {others} 条");
        }
        let touch = Touch {
            on: false,
            ..Default::default()
        };
        assert!(sample(0, 1, 0, touch).seen.is_empty());
    }

    /// 静止的鱼，朝右，体长 200 像素。
    fn still() -> Body {
        Body {
            points: [0.4, 0.1, -0.2, -0.5, -0.8].map(|s| (1000.0 + s * 200.0, 500.0)),
            length: 200.0,
            scale: 1.0,
        }
    }

    /// 喂一段轨迹，记下每一帧的判断。
    fn feed(g: &mut Gestures, seconds: f64, at: impl Fn(f64) -> Point) -> Vec<Reading> {
        (0..(seconds * 60.0) as usize)
            .map(|i| {
                let t = i as f64 / 60.0;
                g.watch(&still(), Some(at(t)), &Touch::default(), 1.0 / 60.0)
            })
            .collect()
    }

    fn to_nose(t: f64) -> Point {
        lerp((1500.0, 620.0), (1170.0, 500.0), jerk(t / 1.2))
    }

    fn active(seen: &[Reading], intent: Intent) -> usize {
        seen.iter().filter(|r| r.intent == Some(intent)).count()
    }

    #[test]
    fn a_parked_cursor_stops_being_interesting() {
        let mut g = Gestures::default();
        let seen = feed(&mut g, 30.0, to_nose);
        let held = active(&seen, Intent::Nose) as f64 / 60.0;
        println!("嘴前停住后亲近持续 {held:.1} 秒");
        assert!((5.0..=10.0).contains(&held), "{held}");
        assert_eq!(seen.last().unwrap().intent, None);
    }

    #[test]
    fn circling_tires_and_rests() {
        let around = |t: f64| {
            let a = TAU * t / 1.4;
            (960.0 + 200.0 * a.cos(), 500.0 + 200.0 * a.sin())
        };
        let mut g = Gestures::default();
        let seen = feed(&mut g, 20.0, around);
        let start = seen.iter().position(|r| r.intent == Some(Intent::Circle));
        let start = start.expect("认出绕圈");
        let held = seen[start..]
            .iter()
            .take_while(|r| r.intent == Some(Intent::Circle))
            .count();
        let after = &seen[start + held..];
        let back = after.iter().position(|r| r.intent == Some(Intent::Circle));
        println!("绕圈持续 {held} 帧，隔 {back:?} 帧再来");
        // 两三圈后腻了，歇几秒。
        assert!((60..=240).contains(&held), "{held}");
        assert!(back.is_none_or(|b| b >= 60 * 5), "{back:?}");
        // 屏幕 y 轴向下，角度增加是顺时针。
        assert_eq!(seen[start].spin, -1.0);
        let mut g = Gestures::default();
        let seen = feed(&mut g, 3.0, |t| around(-t));
        assert!(seen.iter().any(|r| r.spin == 1.0));
    }

    #[test]
    fn odd_frames_and_lost_cursor_are_harmless() {
        let mut g = Gestures::default();
        let touch = Touch::default();
        let finite = |r: Reading| {
            assert!(!r.speed.is_nan() && !r.distance.is_nan() && !r.spin.is_nan());
            r
        };
        for dt in [0.0, f32::NAN, f32::INFINITY, -1.0, 5.0, 1e-9, 3600.0] {
            for x in [100.0, 3000.0, f64::NAN, 1000.0] {
                let r = finite(g.watch(&still(), Some((x, 500.0)), &touch, dt));
                assert_eq!(r.intent, None, "dt={dt} x={x}");
            }
        }
        // 跨屏瞬移和休眠恢复都不是快扫。
        for dt in [1.0 / 144.0, 1.0 / 60.0, 0.1, 5.0] {
            let mut g = Gestures::default();
            feed(&mut g, 1.0, |_| (3500.0, 500.0));
            for _ in 0..30 {
                let r = finite(g.watch(&still(), Some((1000.0, 500.0)), &touch, dt));
                assert_eq!(r.intent, None, "瞬移 dt={dt}");
            }
        }
        let empty = Body {
            length: 0.0,
            ..still()
        };
        finite(g.watch(&empty, Some((0.0, 0.0)), &touch, 0.016));
        // 光标消失后历史清空：原地重新出现，不接着先前的意图。
        let mut g = Gestures::default();
        let seen = feed(&mut g, 2.5, to_nose);
        assert_eq!(seen.last().unwrap().intent, Some(Intent::Nose));
        let gone = g.watch(&still(), None, &touch, 0.016);
        assert_eq!((gone.intent, gone.distance), (None, f32::INFINITY));
        let seen = feed(&mut g, 3.0, |_| (1170.0, 500.0));
        assert!(seen.iter().all(|r| r.intent.is_none()));
    }

    /// 轨迹只留两秒，与帧率无关；光标没了或互动关掉时，内存里不剩坐标。
    #[test]
    fn old_positions_are_wiped() {
        let wander = |t: f64| (700.0 + 60.0 * t, 400.0 + 30.0 * (3.0 * t).sin());
        for fps in [30.0, 60.0, 144.0, 240.0] {
            let mut g = Gestures::default();
            for i in 0..(5.0 * fps) as usize {
                let at = wander(i as f64 / fps);
                g.watch(&still(), Some(at), &Touch::default(), (1.0 / fps) as f32);
            }
            let oldest = g.trail.back().last().unwrap().t;
            let kept = g.clock - oldest;
            assert!(
                (1.9..=2.0 + 1e-6).contains(&kept),
                "{fps} 帧时留了 {kept} 秒"
            );
            let left = g.trail.ring.iter().filter(|s| s.at != (0.0, 0.0)).count();
            assert_eq!(left, g.trail.len, "{fps} 帧时还有过期的坐标");
            g.watch(&still(), None, &Touch::default(), 0.016);
            let blank = |p: Point| p == (0.0, 0.0);
            assert!(g.trail.ring.iter().all(|s| blank(s.at) && blank(s.fish)));
            assert!(blank(g.anchor) && blank(g.stride.from));
        }
    }

    /// 凑过来时先留神；路过、停着不动的都不理。
    #[test]
    fn heeds_only_a_cursor_that_comes_close() {
        let mut g = Gestures::default();
        let seen = feed(&mut g, 2.0, to_nose);
        let heed = seen.iter().position(|r| r.heed).expect("该留神了");
        let nose = seen.iter().position(|r| r.intent == Some(Intent::Nose));
        println!("第 {heed} 帧留神，{nose:?} 帧认出悬停");
        assert!(nose.is_some_and(|n| heed + 12 < n) && seen[heed].intent.is_none());

        for (speed, off) in [(400.0, 0.5), (800.0, 0.4), (1500.0, 0.7), (2500.0, 0.9)] {
            let pass = |t: f64| (400.0 + speed * t, 500.0 - off * 200.0);
            let seen = feed(&mut Gestures::default(), 1200.0 / speed, pass);
            let heeded = seen.iter().filter(|r| r.heed).count();
            assert_eq!(heeded, 0, "直线路过，每秒 {speed} 像素");
        }

        // 光标不动，鱼从它旁边游过。
        let mut g = Gestures::default();
        for i in 0..600 {
            let mut body = still();
            body.points = body.points.map(|p| (p.0 - 900.0 + 3.0 * i as f64, p.1));
            let r = g.watch(&body, Some((1000.0, 470.0)), &Touch::default(), 1.0 / 60.0);
            assert!(!r.heed && r.intent.is_none(), "第 {i} 帧");
        }

        // 温和的互动全关掉，就不必留神。
        let mut touch = Touch {
            on: true,
            grab: false,
            parts: [false; Intent::COUNT],
        };
        touch.parts[Intent::Rush as usize] = true;
        let mut g = Gestures::default();
        for i in 0..120 {
            let r = g.watch(&still(), Some(to_nose(i as f64 / 60.0)), &touch, 1.0 / 60.0);
            assert!(!r.heed);
        }
    }

    /// 手在别处忙着，偶然停到鱼嘴前，要停久得多才理。
    #[test]
    fn a_busy_hand_waits_longer() {
        let hop = |t: f64| lerp((1400.0, 700.0), (1170.0, 500.0), jerk(t / 0.45));
        let wait = |g: &mut Gestures| {
            let seen = feed(g, 4.0, hop);
            let at = seen.iter().position(|r| r.intent == Some(Intent::Nose));
            at.expect("停久了还是要理") as f64 / 60.0
        };
        let idle = wait(&mut Gestures::default());
        let mut g = Gestures::default();
        feed(&mut g, 3.0, |t| {
            let (from, to) = ((300.0, 900.0), (1400.0, 700.0));
            // 先挪到一处歇着，再换个地方。
            if t < 1.5 {
                lerp((300.0, 200.0), from, jerk(t / 0.6))
            } else {
                lerp(from, to, jerk((t - 1.5) / 0.7))
            }
        });
        let busy = wait(&mut g);
        println!("闲着时 {idle:.2} 秒，忙着时 {busy:.2} 秒");
        assert!(idle < 1.4 && busy > idle + 0.5);
    }
}
