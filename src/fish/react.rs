//! 鱼怎么回应光标。意图由 gesture.rs 判断，这里只管反应；受惊逃跑在 motion.rs。

use super::View;
use super::action::spin;
use super::blend::{Demand, Overlay, Splash, Swim, Way, pulse, rise};
use super::form::Manner;
use super::gesture::{Intent, Reading};
use super::motion::Rng;
use std::f32::consts::PI;

/// 打量光标时，光标离重心多远最合适（体长）。吻端在重心前 0.4，因此嘴离光标约 0.4。
const POLITE: f32 = 0.80;
/// 意图断了这么久才算真的走了，免得判断一抖鱼也跟着抖（秒）。
const LAPSE: f32 = 0.25;
/// 被轻拂一下，闪鳞持续多久（秒）。
const STROKED: f32 = 1.0;

/// 从鱼看过去的光标。
#[derive(Clone, Copy, Debug)]
pub struct Sight {
    pub view: View,
    pub yaw: f32,
    /// 光标在重心的右方、上方多远（体长）。
    pub at: (f32, f32),
    /// 鱼正游多快（体长/秒）。
    pub speed: f32,
}

/// 与光标的一次来往。
#[derive(Default)]
pub struct Rapport {
    mood: Option<Intent>,
    /// 只是留神着光标，还没看出意图，这样多久了（秒）。
    heeding: Option<f32>,
    /// 这次来往多久了，以及意图断了多久（秒）。
    age: f32,
    lapse: f32,
    /// 侧看时头朝哪边，1 为右。
    ahead: f32,
    /// 上一次吐泡或舒展鳍的时刻、是哪一种，以及下一次的时刻（按 `age` 计）。
    last: f32,
    puffed: bool,
    next: f32,
}

impl Rapport {
    pub fn mood(&self) -> Option<Intent> {
        self.mood
    }

    #[cfg(test)]
    pub fn heeding(&self) -> bool {
        self.heeding.is_some()
    }

    pub fn end(&mut self) {
        self.mood = None;
        self.heeding = None;
    }

    /// 根据这一帧的判断作出反应，没在来往时返回 None。
    pub fn respond(
        &mut self,
        reading: &Reading,
        sight: &Sight,
        manner: &Manner,
        rng: &mut Rng,
        dt: f32,
    ) -> Option<Demand> {
        self.age += dt;
        // 闪鳞一旦开始就做完。
        let busy = self.mood == Some(Intent::Stroke) && self.age < STROKED;
        match reading.intent {
            _ if busy => self.lapse = 0.0,
            Some(intent) => {
                self.lapse = 0.0;
                if self.mood != Some(intent) {
                    self.meet(intent, sight, rng);
                }
            }
            None => self.lapse += dt,
        }
        if self.lapse > LAPSE {
            self.mood = None;
        }
        if self.mood.is_some() || !reading.heed {
            self.heeding = None;
        } else {
            self.heeding = Some(self.heeding.unwrap_or(0.0) + dt);
        }
        let Some(mood) = self.mood else {
            let age = self.heeding?;
            return Some(notice(age, reading, sight, manner));
        };
        let mut demand = match mood {
            Intent::Rush => return None,
            Intent::Approach => self.look(sight, manner),
            Intent::Nose => self.greet(sight, manner, rng),
            Intent::Circle => self.follow(reading.spin, sight, manner),
            Intent::Stroke => self.shimmer(sight, manner, rng, dt),
        };
        if let Some(swim) = &mut demand.swim
            && self.mood != Some(Intent::Stroke)
        {
            give_way(swim, reading, sight);
        }
        Some(demand)
    }

    fn meet(&mut self, intent: Intent, sight: &Sight, rng: &mut Rng) {
        self.mood = Some(intent);
        self.age = 0.0;
        self.last = f32::NEG_INFINITY;
        self.next = rng.range(0.5, 1.0);
        self.ahead = if sight.at.0 >= 0.0 { 1.0 } else { -1.0 };
    }

    /// 转过来面向光标，停在礼貌的距离外打量。
    fn look(&mut self, sight: &Sight, manner: &Manner) -> Demand {
        let (right, up) = sight.at;
        // 刚注意到时一激灵，之后微微张着鳍。
        let perk = pulse(self.age, 0.18, 0.40);
        let mut pose = Overlay {
            flare: manner.flare * (0.30 + 0.45 * perk),
            gill: 0.15 + 0.25 * perk,
            pectoral: 0.45 + 0.3 * perk,
            row: 0.6,
            nod: 0.22 * manner.reach * perk,
            stroke: 0.25 * perk,
            ..Default::default()
        };
        if sight.view == View::Top {
            let way = up.atan2(right);
            let swim = Swim {
                speed: approach(right.hypot(up), (way - sight.yaw).cos()),
                way: Way::Face(way),
                drift: [0.0; 2],
            };
            return Demand {
                pose,
                swim: Some(swim),
                splash: Splash::default(),
            };
        }
        // 光标在正上方晃动时不要来回掉头。
        if right * self.ahead < -0.35 {
            self.ahead = -self.ahead;
        }
        let right = right * self.ahead;
        let aim = up.atan2(right.max(0.6)).clamp(-0.6, 0.6) * manner.reach;
        pose.pitch = 0.55 * aim;
        pose.nod += 0.40 * aim;
        // 略微侧过来一点，两只眼睛都看得见。
        let way = (1.0 - self.ahead) * PI / 2.0 - 0.22 * self.ahead;
        // 高低差靠胸鳍慢慢调，留一点，免得像钉在光标的水平线上。
        let off = up - up.clamp(-0.12, 0.12);
        Demand {
            pose,
            swim: Some(Swim {
                speed: approach(right, (way - sight.yaw).cos()),
                way: Way::Face(way),
                drift: [0.0, (off * 0.9).clamp(-0.30, 0.30)],
            }),
            splash: Splash::default(),
        }
    }

    /// 嘴前的光标：凑在礼貌的距离上轻轻晃，隔一会儿吐个泡或舒展一下鳍。
    fn greet(&mut self, sight: &Sight, manner: &Manner, rng: &mut Rng) -> Demand {
        let mut demand = self.look(sight, manner);
        let due = self.age >= self.next;
        if due {
            self.last = self.age;
            self.puffed = !self.puffed;
            self.next = self.age + rng.range(1.5, 2.8);
        }
        let t = self.age;
        let ready = rise(t, 0.0, 0.3);
        let treat = pulse(t, self.last + 0.35, 0.55);
        let (puff, stretch) = if self.puffed {
            (treat, 0.0)
        } else {
            (0.0, treat)
        };
        let pose = &mut demand.pose;
        pose.yaw += 0.10 * (t * 2.3).sin() * ready;
        pose.nod += 0.13 * manner.reach * (t * 3.7 * manner.tempo).sin() * ready;
        pose.roll += 0.06 * (t * 1.7).sin() * ready;
        pose.surge += 0.03 * (t * 1.9).sin() * ready;
        pose.mouth += (0.30 + 0.30 * (t * 7.0).sin()) * ready + 0.6 * puff;
        pose.flare += 0.7 * manner.flare * stretch;
        pose.pectoral += 0.3 * stretch;
        demand.splash.cluster = 3 * (due && self.puffed) as usize;
        demand
    }

    /// 朝光标绕圈的方向兜自己的小圈，不追着光标跑。
    fn follow(&self, way: f32, sight: &Sight, manner: &Manner) -> Demand {
        // 贴得近，圈子也要收小，才不会撞上绕着自己转的光标。
        let tight = if sight.view == View::Top { 0.45 } else { 0.6 };
        let rate = spin(manner).min(2.4) * rise(self.age, -0.30, 0.40);
        let on = rise(self.age, -0.25, 0.35);
        // 圆身的鱼转得慢，先张鳍抬头，让人立刻看出它跟上来了。
        let perk = pulse(self.age, 0.16, 0.36);
        Demand {
            pose: Overlay {
                roll: -way * 0.30 * manner.tilt * on,
                bend: way * 0.7 * manner.reach * on,
                pectoral: 0.35 * on,
                flare: (0.35 * on + 0.45 * perk) * manner.flare,
                nod: 0.22 * manner.reach * perk,
                stroke: 0.25 * on,
                ..Default::default()
            },
            swim: Some(Swim {
                speed: rate * manner.orbit * tight,
                way: Way::Rate(way * rate),
                drift: [0.0; 2],
            }),
            splash: Splash::default(),
        }
    }

    /// 被轻拂：温和地侧一侧身，胸鳍拍两下，吐几颗细泡。
    fn shimmer(&mut self, sight: &Sight, manner: &Manner, rng: &mut Rng, dt: f32) -> Demand {
        // 一直轻拂，就隔一会儿再闪一次。
        if self.age > STROKED + self.next {
            self.age = 0.0;
            self.next = rng.range(0.5, 1.0);
        }
        let t = self.age;
        let lean = pulse(t, 0.25, 0.52);
        let pats = pulse(t, 0.12, 0.22) + pulse(t, 0.58, 0.20);
        let side = match sight.view {
            View::Side => sight.yaw.cos().signum(),
            // 朝着手的一侧靠过去。
            View::Top => {
                let left = sight.at.1 * sight.yaw.cos() - sight.at.0 * sight.yaw.sin();
                if left >= 0.0 { -1.0 } else { 1.0 }
            }
        };
        let puffed = t - dt < 0.45 && t >= 0.45;
        Demand {
            pose: Overlay {
                roll: side * 0.62 * manner.tilt * lean,
                twist: -side * 0.18 * manner.reach * lean,
                gleam: 0.75 * lean,
                pectoral: 0.85 * pats,
                row: 0.4 * lean,
                stroke: 0.25 * pats,
                flare: (0.35 * lean + 0.25 * pats) * manner.flare,
                nod: 0.12 * manner.reach * lean,
                ..Default::default()
            },
            swim: Some(Swim {
                speed: 0.22,
                way: Way::Keep,
                drift: [0.0; 2],
            }),
            splash: Splash {
                puff: 3 * puffed as usize,
                ..Default::default()
            },
        }
    }
}

/// 留神：慢下来，张着胸鳍，头朝光标偏一点。还不转身，也不凑过去。
fn notice(age: f32, reading: &Reading, sight: &Sight, manner: &Manner) -> Demand {
    let (right, up) = sight.at;
    // 刚察觉时鳍微微一张。
    let perk = pulse(age, 0.18, 0.40);
    let mut pose = Overlay {
        pectoral: 0.4,
        row: 0.4,
        flare: (0.15 + 0.40 * perk) * manner.flare,
        gill: 0.10 + 0.15 * perk,
        nod: 0.12 * manner.reach * perk,
        ..Default::default()
    };
    // 手已经落在身上时，头不跟着转。
    let near = rise(reading.distance, 0.15, 0.35);
    let way = if sight.view == View::Top {
        let off = turn(up.atan2(right) - sight.yaw);
        // 已经差不多对着了就别再动，手正往嘴前凑，头一转又得重新找。
        let off = off - off.clamp(-0.35, 0.35);
        Way::Rate((1.3 * off).clamp(-0.9, 0.9) * near)
    } else {
        // 侧看时把正在转的身子转完，只抬头低头，不掉头。
        let side = if sight.yaw.cos() >= 0.0 { 1.0 } else { -1.0 };
        let aim = up.atan2((right * side).max(0.6)).clamp(-0.6, 0.6);
        pose.pitch = 0.3 * aim * near * manner.reach;
        pose.nod += 0.35 * aim * near * manner.reach;
        Way::Face((1.0 - side) * PI / 2.0)
    };
    let mut swim = Swim {
        // 还冲着的时候用胸鳍倒划，停得快些。
        speed: if sight.speed > 0.25 { -0.3 } else { 0.05 },
        way,
        drift: [0.0; 2],
    };
    if reading.distance > 0.2 {
        give_way(&mut swim, reading, sight);
    }
    Demand {
        pose,
        swim: Some(swim),
        splash: Splash::default(),
    }
}

fn turn(a: f32) -> f32 {
    (a + PI).rem_euclid(2.0 * PI) - PI
}

/// 朝光标前进或后退的速度。ahead 是光标在正前方多远，facing 是朝向对得有多正（余弦）。
fn approach(ahead: f32, facing: f32) -> f32 {
    let speed = ((ahead - POLITE) * 1.8).clamp(-0.55, 0.55);
    // 还没转过来时，往前才是远离光标。
    let away = 0.12;
    away + (speed - away) * rise(facing, -0.1, 0.8)
}

/// 光标挨得太近就让开一点，不挡住它。光标来得越快，越早让。
fn give_way(swim: &mut Swim, reading: &Reading, sight: &Sight) {
    let near = 0.34 + 0.05 * reading.speed.min(2.0);
    let push = ((near - reading.distance) * 2.6).clamp(0.0, 0.5);
    let (right, up) = sight.at;
    let far = right.hypot(up).max(0.05);
    swim.drift[0] -= push * right / far;
    swim.drift[1] -= push * up / far;
}
