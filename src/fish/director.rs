//! 随机播放的导演：决定什么时候做哪个动作。只管调度，不管动作怎么做。

use super::Variety;
use super::action::{Action, Pace, Routine};
use super::motion::Rng;
use std::f32::consts::TAU;

/// 此刻的处境，由 `Fish` 每帧填写。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    /// 靠近屏幕边缘，或者四周不够大动作施展。
    pub edge: bool,
    /// 刚受过惊，还没平复。
    pub wary: bool,
    /// 身下的文字密度，已平滑。
    pub text: f32,
    /// 正在跨屏、切换视角、理会光标或已经在做动作。
    pub busy: bool,
}

/// 三档的平均间隔（秒），从上一个动作结束算起。
fn mean(pace: Pace) -> f32 {
    match pace {
        Pace::Calm => 75.0,
        Pace::Medium => 28.0,
        Pace::Lively => 12.0,
    }
}

/// 间隔取对数正态分布的离散程度，以及两头截到平均值的几倍。
const SPREAD: f32 = 0.5;
const SHORTEST: f32 = 0.35;
const LONGEST: f32 = 2.5;
/// 文字超过这个密度就不表演。
const TEXT: f32 = 0.20;
/// 条件恢复后再等多久（秒）。
const GRACE: (f32, f32) = (1.5, 4.0);
/// 欠账的上下限，免得久不能做的动作事后扎堆。
const DEBT: f32 = 2.0;
/// 挑动作时的随机程度，和欠账相比。
const NOISE: f32 = 0.35;

/// 各品种的偏好，顺序与 `Action` 的编号相同：
/// 破水、啄食、展鳍、闪鳞、盘旋、吐泡、打盹。
fn taste(variety: Variety) -> [f32; Action::COUNT] {
    match variety {
        // 锦鲤爱破水和大弧度盘旋，各花色略有脾气。
        Variety::Kohaku => [1.8, 1.0, 1.0, 0.9, 1.6, 0.8, 0.7],
        // 丹顶素净，常舒展着亮相。
        Variety::Tancho => [1.6, 0.9, 1.4, 0.8, 1.5, 0.8, 0.8],
        Variety::Sanke => [1.8, 1.1, 1.0, 1.0, 1.5, 0.8, 0.6],
        Variety::Showa => [1.7, 1.0, 1.0, 0.9, 1.8, 0.8, 0.6],
        Variety::Utsuri => [1.6, 1.3, 0.9, 1.0, 1.6, 0.8, 0.7],
        // 通体金鳞，闪一下最好看；性子也亲人，常浮上来。
        Variety::Ogon => [2.0, 0.9, 0.9, 1.6, 1.2, 0.8, 0.6],
        // 浅黄的网纹鲤常在底下翻找。
        Variety::Asagi => [1.4, 1.8, 0.9, 1.0, 1.4, 0.8, 0.8],
        // 圆身金鱼游得慢，爱停着打盹、吐泡，很少猛地侧身或兜圈。
        Variety::Panda => [0.5, 1.0, 1.0, 0.35, 0.35, 1.8, 1.7],
        Variety::Goosehead => [0.6, 1.6, 0.9, 0.4, 0.4, 1.7, 1.4],
        Variety::Pearl => [0.6, 1.2, 0.8, 0.35, 0.3, 1.8, 1.7],
        // 胭脂鱼在底层，多低头啄食。
        Variety::Sail => [0.5, 2.4, 0.9, 0.7, 0.8, 0.7, 1.2],
        // 斗鱼好展鳍示威；有迷鳃要到水面换气，还吐泡筑巢。
        Variety::Paradise => [1.3, 0.8, 2.4, 1.0, 0.7, 1.3, 0.6],
        // 白云金丝是停不下来的小群游鱼。
        Variety::Minnow => [1.0, 1.1, 1.0, 2.2, 1.3, 0.7, 0.35],
        Variety::Guppy => [1.7, 0.8, 1.9, 1.3, 1.1, 0.7, 0.5],
        Variety::Betta => [1.4, 0.7, 2.6, 0.9, 0.6, 1.7, 1.0],
        Variety::Swordtail => [1.4, 0.9, 1.2, 1.1, 1.9, 0.6, 0.5],
        Variety::Neon => [0.9, 1.1, 0.8, 2.4, 1.5, 0.8, 0.5],
        Variety::Danio => [1.6, 0.9, 0.7, 1.4, 2.2, 0.6, 0.3],
        Variety::Rasbora => [1.1, 1.3, 0.9, 1.9, 1.2, 0.7, 0.7],
        Variety::TigerBarb => [0.9, 1.6, 1.4, 1.1, 2.0, 0.6, 0.4],
        Variety::Angelfish => [0.9, 1.5, 2.1, 1.0, 0.7, 0.8, 1.2],
        Variety::Discus => [0.7, 1.0, 1.2, 1.8, 0.6, 0.9, 1.7],
        Variety::Cory => [0.9, 2.6, 0.8, 0.6, 0.8, 0.7, 1.5],
    }
}

impl Variety {
    /// 选鱼时展示权重最高的两种动作。等权时沿用动作页的顺序。
    pub(crate) fn favorites(self) -> [Action; 2] {
        let weights = taste(self);
        let mut actions = Action::ALL.map(|a| a.0);
        actions.sort_by(|&a, &b| weights[b as usize].total_cmp(&weights[a as usize]));
        [actions[0], actions[1]]
    }
}

/// 贴边时只做原地的小动作：吐泡和啄食不挪地方，闪鳞只是侧一下身。
/// 破水要上浮，盘旋要绕圈，展鳍会撑大轮廓，打盹会漂着不管边界。
fn in_place(action: Action) -> bool {
    matches!(action, Action::Peck | Action::Flash | Action::Bubble)
}

pub struct Director {
    preferred: Option<Action>,
    night: f32,
    /// 离下一个动作还有多久。
    wait: f32,
    /// 正按哪一档计时；还没开始时为 None。
    pace: Option<Pace>,
    playing: bool,
    last: Option<Action>,
    /// 按权重该轮到而还没轮到的份额。
    debt: [f32; Action::COUNT],
    /// 条件不允许时抽好的缓冲时间。
    grace: Option<f32>,
}

impl Director {
    pub fn new() -> Self {
        Self {
            preferred: None,
            night: 0.0,
            wait: 0.0,
            pace: None,
            playing: false,
            last: None,
            debt: [0.0; Action::COUNT],
            grace: None,
        }
    }

    pub fn set_habits(&mut self, preferred: Option<Action>, night: f32) {
        self.preferred = preferred;
        self.night = night.clamp(0.0, 1.0);
    }

    /// 每帧调用一次，返回现在应当开始的动作。返回之后视为已经开始。
    pub fn tick(
        &mut self,
        dt: f32,
        now: &Context,
        routine: &Routine,
        variety: Variety,
        rng: &mut Rng,
    ) -> Option<Action> {
        if !routine.on {
            // 关掉期间不计时，重新打开时从头排。
            self.pace = None;
            return None;
        }
        self.schedule(routine.pace, rng);
        if self.playing {
            return None;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        // 只改变等待时钟的走速。入夜和天亮都不重新排期，也不影响游动或互动。
        self.wait = (self.wait - dt * (1.0 - 0.4 * self.night)).max(0.0);
        if now.wary || now.busy || now.text > TEXT {
            self.hold(rng);
            return None;
        }
        self.grace = None;
        if self.wait > 0.0 {
            return None;
        }
        let chosen = self.start(&routine.pool, now.edge, variety, rng);
        if chosen.is_none() && now.edge {
            // 眼下没有能做的，离开边上后也缓一缓再开始。
            self.wait = rng.range(GRACE.0, GRACE.1);
        }
        chosen
    }

    /// 用户点了随机预览，马上从已选动作中挑一个。之后从动作结束起按原档位计时。
    pub fn preview(
        &mut self,
        routine: &Routine,
        variety: Variety,
        rng: &mut Rng,
    ) -> Option<Action> {
        self.pace = Some(routine.pace);
        self.grace = None;
        self.start(&routine.pool, false, variety, rng)
    }

    /// 刚才返回的动作结束了（做完或被打断）。从这时开始计下一次的间隔。
    pub fn finished(&mut self) {
        if self.playing {
            self.playing = false;
            // 间隔要用随机数，留到下一帧排。
            self.wait = f32::NAN;
        }
    }

    /// 第一次、换了档位或上一个动作刚结束时，排下一次。
    fn schedule(&mut self, pace: Pace, rng: &mut Rng) {
        let changed = self.pace != Some(pace);
        if self.pace.is_none() {
            // 刚开始时早一些露一手。
            self.wait = (mean(pace) * rng.range(0.25, 0.5)).max(4.0);
        } else if changed || (self.wait.is_nan() && !self.playing) {
            self.wait = interval(pace, rng);
        }
        self.pace = Some(pace);
    }

    /// 处境不允许：计时照走，但至少留出一段缓冲，恢复后不会立刻开演。
    fn hold(&mut self, rng: &mut Rng) {
        let grace = *self
            .grace
            .get_or_insert_with(|| rng.range(GRACE.0, GRACE.1));
        self.wait = self.wait.max(grace);
    }

    /// 在能做的动作里挑欠账最多的，掺一点随机，记下本次开始的动作。
    fn start(
        &mut self,
        pool: &[bool; Action::COUNT],
        edge: bool,
        variety: Variety,
        rng: &mut Rng,
    ) -> Option<Action> {
        let enabled = pool.iter().filter(|&&on| on).count();
        let fits = |a: Action| pool[a as usize] && (!edge || in_place(a));
        // 候选够三个时不连着做同一个。
        let last = self.last.filter(|_| enabled >= 3);
        let repeat = |a: Action| last == Some(a);
        if !Action::ALL.iter().any(|&(a, ..)| fits(a) && !repeat(a)) {
            return None;
        }
        let mut weights = taste(variety);
        weights[Action::Doze as usize] += 2.0 * self.night;
        weights[Action::Bubble as usize] += self.night;
        if let Some(a) = self.preferred {
            weights[a as usize] += 3.0;
        }
        self.accrue(pool, &weights, rng);
        let mut best: Option<(f32, Action)> = None;
        for (action, ..) in Action::ALL {
            if !fits(action) || repeat(action) {
                continue;
            }
            let score = self.debt[action as usize] + NOISE * rng.unit();
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, action));
            }
        }
        let (_, chosen) = best?;
        self.debt[chosen as usize] -= 1.0;
        self.playing = true;
        self.last = Some(chosen);
        Some(chosen)
    }

    /// 每挑一次，参加的动作按权重分走这一份。
    fn accrue(
        &mut self,
        pool: &[bool; Action::COUNT],
        taste: &[f32; Action::COUNT],
        rng: &mut Rng,
    ) {
        // 头一次随机垫个底，免得权重小的动作总排在很后面才第一次出场。
        if self.last.is_none() {
            self.debt = std::array::from_fn(|_| rng.range(-0.5, 0.5));
        }
        let total: f32 = (0..Action::COUNT)
            .filter(|&i| pool[i])
            .map(|i| taste[i])
            .sum();
        for (i, debt) in self.debt.iter_mut().enumerate() {
            if pool[i] {
                *debt = (*debt + taste[i] / total).clamp(-DEBT, DEBT);
            }
        }
    }
}

/// 一次间隔：偏向短的一侧，偶尔很长。
fn interval(pace: Pace, rng: &mut Rng) -> f32 {
    // Box–Muller 取标准正态。
    let normal = (-2.0 * (1.0 - rng.unit()).ln()).sqrt() * (TAU * rng.unit()).cos();
    let middle = mean(pace).ln() - 0.5 * SPREAD * SPREAD;
    (middle + SPREAD * normal)
        .exp()
        .clamp(SHORTEST * mean(pace), LONGEST * mean(pace))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_follow_the_director() {
        assert_eq!(Variety::Panda.favorites(), [Action::Bubble, Action::Doze]);
        // 山吹黄金的闪鳞和盘旋等权，闪鳞在前。
        assert_eq!(Variety::Ogon.favorites(), [Action::Surface, Action::Flash]);
    }

    #[test]
    fn habits_change_the_mix_without_overriding_the_pool() {
        for variety in [Variety::Kohaku, Variety::Panda] {
            // 同种子模拟一小时。动作耗时置零，单独比较调度间隔和挑选结果。
            let run = |preferred, night, routine: Routine| {
                let mut d = Director::new();
                let mut rng = Rng::new(14);
                let mut count = [0; Action::COUNT];
                d.set_habits(preferred, night);
                for _ in 0..(3600.0 / DT) as usize {
                    if let Some(a) = d.tick(DT, &Context::default(), &routine, variety, &mut rng) {
                        count[a as usize] += 1;
                        d.finished();
                    }
                }
                count
            };
            let all = routine(Pace::Lively);
            let [day, dusk, night] = [0.0, 0.5, 1.0].map(|n| run(None, n, all));
            let stats = [day, dusk, night].map(|c| {
                let total: usize = c.iter().sum();
                let calm = c[Action::Doze as usize] + c[Action::Bubble as usize];
                (total, calm as f32 / total as f32)
            });
            println!("{variety:?} 日间、过渡、夜间次数和安静动作占比 {stats:?}");
            assert!(stats.windows(2).all(|w| w[0].0 > w[1].0 && w[0].1 < w[1].1));
            for (action, ..) in Action::ALL {
                let i = action as usize;
                let more = run(Some(action), 0.0, all);
                assert!(more[i] > day[i], "{action:?} {more:?} {day:?}");
                let mut skip = all;
                skip.pool[i] = false;
                let filtered = run(Some(action), 1.0, skip);
                assert_eq!(filtered[i], 0);
                assert_eq!(filtered, run(None, 1.0, skip));
            }
        }
    }

    #[test]
    fn changing_habits_does_not_reschedule_or_wake_a_disabled_director() {
        let mut d = Director::new();
        let mut rng = Rng::new(9);
        let now = Context::default();
        let mut r = routine(Pace::Lively);
        assert!(d.tick(DT, &now, &r, Variety::Kohaku, &mut rng).is_none());
        let before = d.wait;
        for night in [1.0, 0.5, 0.0] {
            d.set_habits(Some(Action::Doze), night);
            assert!(d.tick(DT, &now, &r, Variety::Kohaku, &mut rng).is_none());
        }
        assert!((before - d.wait - DT * (0.6 + 0.8 + 1.0)).abs() < 1e-5);
        r.on = false;
        for _ in 0..100 {
            assert!(d.tick(1.0, &now, &r, Variety::Kohaku, &mut rng).is_none());
        }
    }

    const DT: f32 = 0.05;
    const TRIO: [Variety; 3] = [Variety::Kohaku, Variety::Panda, Variety::Paradise];
    const PACES: [Pace; 3] = [Pace::Calm, Pace::Medium, Pace::Lively];

    fn routine(pace: Pace) -> Routine {
        Routine {
            pace,
            ..Default::default()
        }
    }

    #[test]
    fn preview_opens_with_an_enabled_action_then_keeps_the_actual_interval() {
        for pace in PACES {
            let mut rng = Rng::new(11);
            let mut director = Director::new();
            let mut routine = routine(pace);
            routine.pool.fill(false);
            assert_eq!(director.preview(&routine, TRIO[0], &mut rng), None);
            routine.pool[Action::Doze as usize] = true;
            assert_eq!(
                director.preview(&routine, TRIO[0], &mut rng),
                Some(Action::Doze)
            );
            director.finished();
            let mut time = 0.0;
            while director
                .tick(DT, &Context::default(), &routine, TRIO[0], &mut rng)
                .is_none()
            {
                time += DT;
                assert!(time <= LONGEST * mean(pace) + DT);
            }
            assert!(time + DT >= SHORTEST * mean(pace));
        }
    }

    /// 一次动作：开始时刻、动作、离上一个结束多久。
    struct Event {
        at: f32,
        action: Action,
        gap: f32,
        context: Context,
    }

    /// 无头仿真。surroundings 给出每一刻的处境。
    fn simulate(
        seed: u64,
        variety: Variety,
        routine: Routine,
        seconds: f32,
        mut surroundings: impl FnMut(&mut Rng, f32) -> Context,
    ) -> Vec<Event> {
        let mut director = Director::new();
        let (mut rng, mut world) = (Rng::new(seed), Rng::new(seed + 1000));
        let mut events = Vec::new();
        let (mut busy_left, mut ended) = (0.0f32, 0.0);
        for i in 0..(seconds / DT) as usize {
            let t = i as f32 * DT;
            let context = surroundings(&mut world, t);
            if busy_left > 0.0 {
                busy_left -= DT;
                if busy_left <= 0.0 {
                    director.finished();
                    ended = t;
                }
            }
            if let Some(action) = director.tick(DT, &context, &routine, variety, &mut rng) {
                assert!(busy_left <= 0.0, "动作没做完又开始了");
                busy_left = world.range(1.5, 12.0);
                events.push(Event {
                    at: t,
                    action,
                    gap: t - ended,
                    context,
                });
            }
        }
        events
    }

    fn open(_: &mut Rng, _: f32) -> Context {
        Context::default()
    }

    fn cv(gaps: &[f32]) -> (f32, f32) {
        let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
        let var = gaps.iter().map(|g| (g - mean).powi(2)).sum::<f32>() / gaps.len() as f32;
        (mean, var.sqrt() / mean)
    }

    fn histogram(gaps: &[f32], mean: f32) {
        let mut bins = [0usize; 8];
        for g in gaps {
            bins[((g / mean / 0.35) as usize).min(7)] += 1;
        }
        println!("间隔直方图（每格 {:.0} 秒）{bins:?}", mean * 0.35);
    }

    fn matrix(runs: &[Vec<Event>]) {
        let mut next = [[0usize; Action::COUNT]; Action::COUNT];
        for run in runs {
            for pair in run.windows(2) {
                next[pair[0].action as usize][pair[1].action as usize] += 1;
            }
        }
        println!("相邻转移（行为前一个）");
        for (action, ..) in Action::ALL {
            println!("  {}\t{:?}", action.name(), next[action as usize]);
        }
    }

    #[test]
    fn ten_minutes_of_random_play() {
        for variety in TRIO {
            for pace in PACES {
                let runs: Vec<_> = (1..=8)
                    .map(|seed| simulate(seed, variety, routine(pace), 600.0, open))
                    .collect();
                let mut counts = [0usize; Action::COUNT];
                let mut gaps = Vec::new();
                let mut repeats = 0;
                for run in &runs {
                    run.iter().for_each(|e| counts[e.action as usize] += 1);
                    // 第一个的间隔是开场，不算在节律里。
                    gaps.extend(run.iter().skip(1).map(|e| e.gap));
                    repeats += run
                        .windows(2)
                        .filter(|w| w[0].action == w[1].action)
                        .count();
                    let seen = Action::ALL.map(|(a, ..)| run.iter().any(|e| e.action == a));
                    assert!(
                        pace == Pace::Calm || seen.iter().all(|&s| s),
                        "{variety:?} {pace:?} 漏掉动作 {seen:?}"
                    );
                }
                let total: usize = counts.iter().sum();
                let want = taste(variety);
                let sum: f32 = want.iter().sum();
                let off: Vec<f32> = (0..Action::COUNT)
                    .map(|i| counts[i] as f32 / total as f32 / (want[i] / sum) - 1.0)
                    .collect();
                let worst = off.iter().fold(0.0f32, |w, o| w.max(o.abs()));
                let (average, spread) = cv(&gaps);
                let line: Vec<_> = runs[0]
                    .iter()
                    .take(8)
                    .map(|e| format!("{:.0}s {}", e.at, e.action.name()))
                    .collect();
                println!(
                    "{variety:?} {pace:?}：{total} 次 {counts:?}，平均间隔 {average:.1} 秒，CV {spread:.2}，连续重复 {repeats}，占比最大偏差 {:.0}%",
                    worst * 100.0
                );
                println!("  种子 1 开头：{}", line.join("，"));
                histogram(&gaps, mean(pace));
                if pace == Pace::Medium {
                    matrix(&runs);
                }
                assert_eq!(repeats, 0);
                assert!(spread >= 0.30, "{spread}");
                assert!((average / mean(pace) - 1.0).abs() < 0.2, "{average}");
                assert!(worst <= 0.35, "{variety:?} {pace:?} {off:?}");
            }
        }
    }

    /// 处境隔几秒变一次：文字、贴边、受惊、忙。
    fn rough() -> impl FnMut(&mut Rng, f32) -> Context {
        let (mut now, mut until) = (Context::default(), 0.0);
        move |rng, t| {
            if t >= until {
                until = t + rng.range(3.0, 20.0);
                now = Context {
                    edge: rng.unit() < 0.3,
                    wary: rng.unit() < 0.1,
                    text: if rng.unit() < 0.3 {
                        rng.range(0.21, 0.9)
                    } else {
                        rng.range(0.0, 0.2)
                    },
                    busy: rng.unit() < 0.1,
                };
            }
            now
        }
    }

    #[test]
    fn respects_the_surroundings_and_the_pool() {
        let mut pool = [true; Action::COUNT];
        pool[Action::Spiral as usize] = false;
        pool[Action::Doze as usize] = false;
        let routine = Routine {
            pool,
            ..routine(Pace::Lively)
        };
        for variety in TRIO {
            let (mut total, mut edges) = (0, 0);
            for seed in 1..=8 {
                let mut clear_since = 0.0;
                let mut world = rough();
                let mut calm = Vec::new();
                let events = simulate(seed, variety, routine, 600.0, |rng, t| {
                    let c = world(rng, t);
                    if c.wary || c.busy || c.text > TEXT {
                        clear_since = f32::NAN;
                    } else if clear_since.is_nan() {
                        clear_since = t;
                    }
                    calm.push(t - clear_since);
                    c
                });
                for e in &events {
                    let c = e.context;
                    assert!(!c.wary && !c.busy && c.text <= TEXT, "门控失效 {c:?}");
                    assert!(!c.edge || in_place(e.action), "贴边做了 {:?}", e.action);
                    assert!(pool[e.action as usize], "关掉的 {:?} 出现了", e.action);
                    let waited = calm[(e.at / DT).round() as usize];
                    assert!(waited >= GRACE.0 - 2.0 * DT, "刚恢复 {waited} 秒就开演");
                    edges += c.edge as usize;
                }
                total += events.len();
            }
            println!("{variety:?} 复杂处境：{total} 次，其中贴边 {edges} 次，0 违规");
            assert!(total > 100);
        }
    }

    #[test]
    fn works_with_one_or_two_actions_or_none() {
        for enabled in 0..=2 {
            let mut pool = [false; Action::COUNT];
            pool[..enabled].fill(true);
            let routine = Routine {
                pool,
                ..routine(Pace::Lively)
            };
            let events = simulate(3, Variety::Kohaku, routine, 600.0, open);
            assert!(events.iter().all(|e| pool[e.action as usize]));
            let counts: Vec<_> = (0..enabled)
                .map(|i| events.iter().filter(|e| e.action as usize == i).count())
                .collect();
            println!("只开 {enabled} 个：{counts:?}");
            assert_eq!(events.is_empty(), enabled == 0);
            assert!(counts.iter().all(|&c| c > 5));
        }
        // 只剩要地方的动作时，贴边什么也不做。
        let mut pool = [false; Action::COUNT];
        pool[Action::Spiral as usize] = true;
        let only = Routine {
            pool,
            ..routine(Pace::Lively)
        };
        let edge = |_: &mut Rng, _| Context {
            edge: true,
            ..Default::default()
        };
        assert!(simulate(1, Variety::Kohaku, only, 600.0, edge).is_empty());
    }

    #[test]
    fn a_new_pace_takes_effect_at_once() {
        let mut director = Director::new();
        let mut rng = Rng::new(9);
        let now = Context::default();
        let mut run = |d: &mut Director, routine: Routine, seconds: f32| {
            (0..(seconds / DT) as usize)
                .find(|_| {
                    d.tick(DT, &now, &routine, Variety::Kohaku, &mut rng)
                        .is_some()
                })
                .map(|i| i as f32 * DT)
        };
        // 安静档开场至少等十几秒。
        assert_eq!(run(&mut director, routine(Pace::Calm), 5.0), None);
        let soon = run(&mut director, routine(Pace::Lively), 40.0);
        assert!(soon.is_some_and(|s| s <= LONGEST * 12.0), "{soon:?}");
        // 没说做完就一直不给下一个。
        assert_eq!(run(&mut director, routine(Pace::Lively), 200.0), None);
        director.finished();
        let next = run(&mut director, routine(Pace::Lively), 40.0);
        assert!(next.is_some_and(|s| s >= SHORTEST * 12.0 - DT), "{next:?}");
        // 关掉后不出动作。
        director.finished();
        let off = Routine {
            on: false,
            ..routine(Pace::Lively)
        };
        assert_eq!(run(&mut director, off, 200.0), None);
    }
}
