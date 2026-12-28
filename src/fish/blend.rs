//! 把动作和互动的要求平滑地叠加到游动的姿态上。

use bytemuck::{Pod, Zeroable};

/// 叠加在游动姿态上的各个通道，全为 0 就是平常的游姿。角度是弧度，长度是体长。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Overlay {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub arch: f32,
    pub nod: f32,
    pub twist: f32,
    pub bend: f32,
    /// 摆尾的幅度，加在原有的幅度上。
    pub stroke: f32,
    /// 摆尾快慢的倍率比 1 多多少。
    pub beat: f32,
    pub pectoral: f32,
    /// 胸鳍划水的力度。
    pub row: f32,
    pub furl: f32,
    pub flare: f32,
    pub mouth: f32,
    pub gill: f32,
    pub gleam: f32,
    pub sweep: f32,
    /// 身体上浮和前移多少。
    pub lift: f32,
    pub surge: f32,
}

pub(super) const CHANNELS: usize = size_of::<Overlay>() / size_of::<f32>();

/// 各通道跟得多紧（弧度/秒，临界阻尼的固有频率）。嘴和反光最快，身体的移动最慢。
const PACE: Overlay = Overlay {
    yaw: 8.0,
    pitch: 8.0,
    roll: 10.5,
    arch: 9.0,
    nod: 15.0,
    twist: 13.0,
    bend: 11.0,
    stroke: 9.0,
    beat: 9.0,
    pectoral: 11.0,
    row: 9.0,
    furl: 9.0,
    flare: 13.0,
    mouth: 24.0,
    gill: 16.0,
    gleam: 20.0,
    sweep: 20.0,
    lift: 6.5,
    surge: 13.0,
};

/// 叠加层此刻的位置和速度。只能换目标，当前值自己慢慢跟过去，因此怎么打断都不会跳。
#[derive(Clone, Copy, Debug, Default)]
pub struct Layer {
    pub at: Overlay,
    rate: Overlay,
}

impl Layer {
    /// 临界阻尼弹簧的精确解，步长再大也稳定。
    pub fn follow(&mut self, goal: &Overlay, dt: f32) {
        let goal: &[f32; CHANNELS] = bytemuck::cast_ref(goal);
        let pace: &[f32; CHANNELS] = bytemuck::cast_ref(&PACE);
        let at: &mut [f32; CHANNELS] = bytemuck::cast_mut(&mut self.at);
        let rate: &mut [f32; CHANNELS] = bytemuck::cast_mut(&mut self.rate);
        for i in 0..CHANNELS {
            let w = pace[i];
            let off = at[i] - goal[i];
            let push = rate[i] + w * off;
            let fade = (-w * dt).exp();
            at[i] = goal[i] + (off + push * dt) * fade;
            rate[i] = (rate[i] - w * push * dt) * fade;
        }
    }

    /// 游动本身的姿态突然变了，由叠加层先补上差额，再慢慢放掉。
    pub fn carry(&mut self, gap: &Overlay) {
        let gap: &[f32; CHANNELS] = bytemuck::cast_ref(gap);
        let at: &mut [f32; CHANNELS] = bytemuck::cast_mut(&mut self.at);
        for i in 0..CHANNELS {
            at[i] += gap[i];
        }
    }
}

/// 往哪里转。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Keep,
    /// 按这个角速度转。
    Rate(f32),
    /// 转到这个朝向。
    Face(f32),
}

/// 接管游动：不再往目的地去，改为按要求转身和移动。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swim {
    /// 体长/秒，负值是倒退。
    pub speed: f32,
    pub way: Way,
    /// 不靠摆尾的缓慢平移，屏幕上向右、向上（体长/秒）。
    pub drift: [f32; 2],
}

impl Swim {
    /// 原地停留。
    pub const fn hover(way: Way) -> Self {
        Self {
            speed: 0.0,
            way,
            drift: [0.0; 2],
        }
    }
}

/// 在吻端激起的水效。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Splash {
    /// 涟漪的强弱，0 为没有。
    pub ripple: f32,
    /// 零散的细泡和成簇的气泡各几颗。
    pub puff: usize,
    pub cluster: usize,
}

/// 动作或互动在这一帧的全部要求。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Demand {
    pub pose: Overlay,
    /// 为 None 时照常巡游。
    pub swim: Option<Swim>,
    pub splash: Splash,
}

/// 从 a 到 b 由 0 平缓地升到 1。
pub fn rise(t: f32, a: f32, b: f32) -> f32 {
    let t = ((t - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 从 a 到 b 升起，保持，再从 c 到 d 落下。
pub fn hold(t: f32, [a, b, c, d]: [f32; 4]) -> f32 {
    rise(t, a, b) * (1.0 - rise(t, c, d))
}

/// 以 at 为中心、两侧各宽 half 的一下。
pub fn pulse(t: f32, at: f32, half: f32) -> f32 {
    1.0 - rise((t - at).abs(), 0.0, half)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 目标怎么跳，当前值和速度都连续，而且步长不影响结果。
    #[test]
    fn layer_is_smooth_and_frame_rate_free() {
        let goal = |on: bool| Overlay {
            roll: on as u8 as f32,
            ..Default::default()
        };
        let run = |steps: usize| {
            let mut layer = Layer::default();
            let dt = 0.6 / steps as f32;
            for i in 0..2 * steps {
                let last = layer.at.roll;
                layer.follow(&goal(i < steps), dt);
                assert!((layer.at.roll - last).abs() < 13.0 * dt / 2.0);
            }
            layer.at.roll
        };
        assert!((run(6) - run(600)).abs() < 1e-3);
        let mut layer = Layer::default();
        layer.follow(&goal(true), 0.2);
        for _ in 0..90 {
            layer.follow(&goal(false), 1.0 / 60.0);
        }
        assert!(layer.at.roll.abs() < 1e-3, "没有收敛 {}", layer.at.roll);
    }
}
