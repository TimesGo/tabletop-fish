//! 水面的同心涟漪。坐标是虚拟桌面物理像素。

pub const MAX_RIPPLES: usize = 8;

/// 画一圈涟漪所需的数据。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RippleView {
    pub x: f64,
    pub y: f64,
    /// 最外一圈的半径（像素，横向）。所有像素都在这个范围里。
    pub radius: f32,
    /// 纵向压扁的程度：1 为正圆（从正上方看），越小越扁。
    pub flat: f32,
    pub alpha: f32,
    /// 从落水到消失的进度，0..1。
    pub age: f32,
}

/// 观侧时镜头几乎是平的，压扁到这个程度为止，仍看得出是水面上的椭圆。
const FLATTEST: f32 = 0.28;

struct Ripple {
    x: f64,
    y: f64,
    /// 扩散到最后的半径（像素）。
    reach: f32,
    alpha: f32,
    age: f32,
    life: f32,
}

#[derive(Default)]
pub struct Ripples(Vec<Ripple>);

impl Ripples {
    /// 在 (x, y) 处激起涟漪。length 是一个体长的像素数，strength 为 0..1，1 是抬头破水。
    pub fn drop(&mut self, (x, y): (f64, f64), length: f64, strength: f32) {
        let strength = strength.clamp(0.0, 1.0);
        self.spread(Ripple {
            x,
            y,
            reach: (0.24 + 0.32 * strength) * length as f32,
            alpha: 0.55 + 0.45 * strength,
            age: 0.0,
            life: 1.6 + 0.8 * strength,
        });
    }

    /// 一颗气泡在水面破开，荡出一小圈，又小又弱。radius 是气泡的半径（体长）。
    pub fn pop(&mut self, (x, y): (f64, f64), length: f64, radius: f32) {
        // 不挤掉别的涟漪。
        if self.0.len() < MAX_RIPPLES {
            self.spread(Ripple {
                x,
                y,
                reach: 5.5 * radius * length as f32,
                alpha: 0.55,
                age: 0.0,
                life: 0.9,
            });
        }
    }

    fn spread(&mut self, ripple: Ripple) {
        if self.0.len() >= MAX_RIPPLES {
            // 满了就换掉最老的那一个。
            let oldest = (0..self.0.len())
                .max_by(|&a, &b| self.0[a].age.total_cmp(&self.0[b].age))
                .unwrap_or(0);
            self.0.swap_remove(oldest);
        }
        self.0.push(ripple);
    }

    pub fn step(&mut self, dt: f32) {
        for r in &mut self.0 {
            r.age += dt.max(0.0);
        }
        self.0.retain(|r| r.age < r.life);
    }

    /// tilt 是镜头俯视的角度，决定涟漪有多扁。
    pub fn views(&self, tilt: f32) -> impl Iterator<Item = RippleView> + '_ {
        let flat = tilt.sin().clamp(FLATTEST, 1.0);
        self.0.iter().map(move |r| {
            let t = r.age / r.life;
            // 刚落水时扩得快，越往外越慢。
            let out = 1.0 - (1.0 - t).powi(2);
            let fade = (r.age / 0.12).min(1.0) * (1.0 - t).powf(1.2);
            RippleView {
                x: r.x,
                y: r.y,
                radius: r.reach * (0.20 + 0.80 * out),
                flat,
                alpha: r.alpha * fade,
                age: t,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(r: &mut Ripples, fps: u32, seconds: f32) {
        for _ in 0..(seconds * fps as f32).round() as u32 {
            r.step(1.0 / fps as f32);
        }
    }

    #[test]
    fn spreads_fast_then_slow_and_vanishes() {
        let mut r = Ripples::default();
        r.drop((100.0, 200.0), 360.0, 1.0);
        let mut radii = Vec::new();
        for _ in 0..4 {
            radii.push(r.views(1.2).next().unwrap().radius);
            run(&mut r, 60, 0.6);
        }
        let steps: Vec<_> = radii.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.iter().all(|s| *s > 0.0), "{radii:?}");
        assert!(steps.windows(2).all(|s| s[1] < s[0]), "先快后慢 {steps:?}");
        run(&mut r, 60, 0.05);
        assert_eq!(r.0.len(), 0, "2.4 秒后消失");
    }

    #[test]
    fn lives_between_1_6_and_2_4_seconds() {
        for strength in [0.0, 1.0] {
            let mut r = Ripples::default();
            r.drop((0.0, 0.0), 360.0, strength);
            run(&mut r, 60, 1.55);
            assert_eq!(r.0.len(), 1);
            run(&mut r, 60, 0.90);
            assert_eq!(r.0.len(), 0);
        }
    }

    #[test]
    fn independent_of_frame_rate_and_survives_huge_steps() {
        let view = |fps| {
            let mut r = Ripples::default();
            r.drop((0.0, 0.0), 360.0, 0.7);
            run(&mut r, fps, 1.0);
            r.views(0.3).next().unwrap()
        };
        let (a, b) = (view(30), view(144));
        assert!((a.radius - b.radius).abs() < 0.1 && (a.alpha - b.alpha).abs() < 1e-3);
        let mut r = Ripples::default();
        r.drop((0.0, 0.0), 360.0, 1.0);
        r.step(5.0);
        assert_eq!(r.views(0.3).count(), 0);
    }

    #[test]
    fn capped_and_replaces_the_oldest() {
        let mut r = Ripples::default();
        for i in 0..MAX_RIPPLES + 3 {
            r.drop((i as f64, 0.0), 360.0, 0.5);
            r.step(0.05);
        }
        assert_eq!(r.0.len(), MAX_RIPPLES);
        let oldest = r.views(0.3).map(|v| v.x as usize).min();
        assert_eq!(oldest, Some(3));
    }

    /// 气泡破开的一圈比落水的小、弱、短，而且不挤掉别的。
    #[test]
    fn pops_are_small_and_never_replace_others() {
        let mut r = Ripples::default();
        r.drop((0.0, 0.0), 360.0, 0.35);
        r.pop((9.0, 0.0), 360.0, 0.036);
        assert!(r.0[1].reach < 0.6 * r.0[0].reach && r.0[1].alpha < 0.8 * r.0[0].alpha);
        r.step(0.3);
        (0..20).for_each(|_| r.pop((9.0, 0.0), 360.0, 0.036));
        assert_eq!(r.0.len(), MAX_RIPPLES);
        assert_eq!(r.views(1.4).filter(|v| v.x == 0.0).count(), 1);
        r.step(0.95);
        assert_eq!(r.0.len(), 1);
    }

    #[test]
    fn flatter_from_the_side() {
        let mut r = Ripples::default();
        r.drop((0.0, 0.0), 360.0, 1.0);
        r.step(0.5);
        let flat = |tilt| r.views(tilt).next().unwrap().flat;
        assert_eq!(flat(0.0), FLATTEST);
        assert!(flat(1.2) > 0.9 && flat(0.6) > FLATTEST && flat(0.6) < flat(1.2));
        assert!(
            r.views(1.2)
                .all(|v| v.radius > 0.0 && (0.0..=1.0).contains(&v.alpha))
        );
    }
}
