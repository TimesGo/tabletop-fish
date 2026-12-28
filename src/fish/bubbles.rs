//! 从鱼嘴冒出的气泡。坐标是虚拟桌面物理像素。

use super::motion::Rng;
use std::f32::consts::TAU;

pub const MAX_BUBBLES: usize = 48;

/// 从嘴边到水面有多深（体长），从上方看时用。
const DEEP: f32 = 0.55;
/// 往前冲多久就被水拖住（秒）。
const PUSH_TIME: f32 = 0.45;
/// 破开的过程（秒）。
const POP: f32 = 0.22;

struct Bubble {
    x: f64,
    y: f64,
    /// 最终半径（像素）。
    radius: f32,
    age: f32,
    life: f32,
    phase: f32,
    /// 上升时横向散开的速度（体长每秒）。
    drift: f32,
    /// 从嘴里出来时往前冲的速度（体长每秒，屏幕上向右、向下），很快被水拖慢。
    push: [f32; 2],
    /// 从上方看时升到了哪里：0 在嘴边，1 到了水面。
    risen: f32,
    /// 体长像素数，决定上升速度。
    length: f64,
}

/// 画一个气泡所需的数据。
#[derive(Clone, Copy, Debug)]
pub struct BubbleView {
    pub x: f64,
    pub y: f64,
    pub radius: f32,
    pub alpha: f32,
}

#[derive(Default)]
pub struct Bubbles(Vec<Bubble>);

impl Bubbles {
    pub fn puff(&mut self, rng: &mut Rng, (x, y): (f64, f64), length: f64, count: usize) {
        let count = count.min(MAX_BUBBLES - self.0.len());
        for _ in 0..count {
            self.0.push(Bubble {
                x: x + rng.range(-0.03, 0.03) as f64 * length,
                y: y + rng.range(-0.05, 0.02) as f64 * length,
                // 小的多、大的少。
                radius: (0.012 + 0.024 * rng.unit().powi(2)) * length as f32,
                // 一串气泡先后冒出，而不是同时出现。
                age: -rng.range(0.0, (0.12 * count as f32).min(0.5)),
                life: rng.range(2.2, 4.2),
                phase: rng.range(0.0, TAU),
                drift: 0.0,
                push: [0.0; 2],
                risen: 0.0,
                length,
            });
        }
    }

    /// 吐泡时一次冒出的一小簇：几颗大的，周围跟着细泡。heading 是嘴朝向屏幕的哪边。
    pub fn cluster(
        &mut self,
        rng: &mut Rng,
        (x, y): (f64, f64),
        length: f64,
        heading: f32,
        count: usize,
    ) {
        let count = count.min(MAX_BUBBLES - self.0.len());
        let big = count.div_ceil(4);
        for i in 0..count {
            // 大泡间隔地先冒出来，细泡跟在前后。
            let turn = i as f32 / count.max(1) as f32;
            let (radius, spread, age) = if i < big {
                let order = i as f32 / big as f32;
                (rng.range(0.028, 0.040), 0.025, -0.55 * order)
            } else {
                let radius = 0.008 + 0.012 * rng.unit().powi(2);
                (radius, 0.060, -0.85 * turn - rng.range(0.0, 0.10))
            };
            let (sin, cos) = (heading + rng.range(-0.75, 0.75)).sin_cos();
            let push = rng.range(0.35, 1.0);
            self.0.push(Bubble {
                x: x + (rng.range(-spread, spread) as f64) * length,
                y: y + (rng.range(-spread, spread) as f64) * length,
                radius: radius * length as f32,
                age,
                life: rng.range(2.0, 3.8),
                phase: rng.range(0.0, TAU),
                drift: rng.range(-0.045, 0.045),
                push: [cos * push, -sin * push],
                risen: 0.0,
                length,
            });
        }
    }

    /// rise 是上升方向与屏幕向上的一致程度：侧看为 1，从正上方看为 0。
    ///
    /// 返回刚在水面破开的大泡：位置、体长像素数和半径（体长）。
    pub fn step(&mut self, dt: f32, rise: f32) -> Vec<((f64, f64), f64, f32)> {
        let mut burst = Vec::new();
        for b in &mut self.0 {
            b.age += dt;
            if b.age > 0.0 {
                // 大气泡升得快，刚冒出时较慢。
                let size = b.radius / (0.024 * b.length as f32);
                let speed = (0.16 + 0.26 * size) * (0.3 + 0.7 * b.age.min(1.0));
                b.y -= (speed * rise * dt) as f64 * b.length;
                b.x += (b.drift * rise * dt) as f64 * b.length;
                // 从上方看，气泡是朝着人升上来的：先从嘴边冲出去，再慢慢散开。
                let (sin, cos) = b.phase.sin_cos();
                let slow = (-b.age / PUSH_TIME).exp();
                let flat = (1.0 - rise) as f64 * dt as f64 * b.length;
                b.x += (0.045 * cos + b.push[0] * slow) as f64 * flat;
                b.y += (0.045 * sin + b.push[1] * slow) as f64 * flat;
                let below = b.risen < 1.0;
                b.risen += speed * (1.0 - rise) * dt / DEEP;
                if below && b.risen >= 1.0 {
                    b.life = b.life.min(b.age + POP);
                    let radius = b.radius / b.length as f32;
                    if radius > 0.025 {
                        burst.push(((b.x, b.y), b.length, radius));
                    }
                }
            }
        }
        self.0.retain(|b| b.age < b.life);
        burst
    }

    pub fn views(&self) -> impl Iterator<Item = BubbleView> + '_ {
        self.0.iter().filter(|b| b.age > 0.0).map(|b| {
            let grow = (b.age / 0.18).min(1.0);
            // 临近消失时略微胀大并变淡。
            let end = ((b.life - b.age) / POP).clamp(0.0, 1.0);
            // 从上方看，越升越近，也越大。
            let near = 1.0 + 0.75 * b.risen.min(1.0);
            let sway = (b.age * 4.2 + b.phase).sin() * 0.014 * b.age.min(1.0);
            BubbleView {
                x: b.x + sway as f64 * b.length,
                y: b.y,
                radius: b.radius
                    * near
                    * (0.4 + 0.6 * grow)
                    * (1.0 + 0.04 * b.age)
                    * (1.25 - 0.25 * end),
                alpha: grow * end,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_mixes_sizes_comes_out_in_turn_and_spreads() {
        let mut rng = Rng::new(3);
        let mut b = Bubbles::default();
        b.cluster(&mut rng, (500.0, 800.0), 360.0, 0.0, 12);
        let radii: Vec<_> = b.0.iter().map(|b| b.radius / 360.0).collect();
        let big = radii.iter().filter(|r| **r >= 0.028).count();
        let fine = radii.iter().filter(|r| **r <= 0.020).count();
        assert_eq!((big, fine), (3, 9), "{radii:?}");
        let mut seen = Vec::new();
        for _ in 0..60 {
            b.step(1.0 / 60.0, 1.0);
            seen.push(b.views().count());
        }
        assert!(
            seen[0] < 4 && seen[20] < seen[59] && seen[59] == 12,
            "{seen:?}"
        );
        let width = |b: &Bubbles| {
            let x: Vec<_> = b.views().map(|v| v.x).collect();
            x.iter().copied().fold(f64::MIN, f64::max) - x.iter().copied().fold(f64::MAX, f64::min)
        };
        let early = width(&b);
        for _ in 0..50 {
            b.step(1.0 / 60.0, 1.0);
        }
        assert!(width(&b) > early, "上升时略散 {early} {}", width(&b));
        b.cluster(&mut rng, (500.0, 800.0), 360.0, 0.0, 100);
        assert_eq!(b.0.len(), MAX_BUBBLES);
        b.step(10.0, 1.0);
        assert_eq!(b.0.len(), 0);
    }

    /// 从上方看：往嘴前冲开，越升越大，大泡在水面破开时各报一次。
    #[test]
    fn from_above_they_spread_ahead_grow_and_burst() {
        let mut rng = Rng::new(5);
        let mut b = Bubbles::default();
        b.cluster(&mut rng, (500.0, 800.0), 360.0, 0.0, 12);
        let (mut burst, mut far, mut largest) = (0, 0f64, 0f32);
        for _ in 0..60 * 4 {
            burst += b.step(1.0 / 60.0, 0.0).len();
            for v in b.views() {
                far = far.max((v.x - 500.0) / 360.0);
                largest = largest.max(v.radius / 360.0);
                assert!(v.x > 500.0 - 0.1 * 360.0, "不往回飘到鱼身上");
            }
        }
        assert_eq!(burst, 3);
        assert!(far > 0.25 && largest > 0.045, "{far} {largest}");
        assert_eq!(b.0.len(), 0);
    }

    #[test]
    fn bubbles_rise_and_vanish() {
        let mut rng = Rng::new(7);
        let mut b = Bubbles::default();
        b.puff(&mut rng, (500.0, 800.0), 360.0, 100);
        assert_eq!(b.0.len(), MAX_BUBBLES, "数量有上限");
        for _ in 0..180 {
            b.step(1.0 / 60.0, 1.0);
        }
        assert!(b.views().count() > 0);
        assert!(
            b.views()
                .all(|v| v.y < 780.0 && v.radius > 0.0 && (0.0..=1.0).contains(&v.alpha))
        );
        for _ in 0..600 {
            b.step(1.0 / 60.0, 1.0);
        }
        assert_eq!(b.0.len(), 0);
    }
}
