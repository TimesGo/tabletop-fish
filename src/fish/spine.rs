use super::Pose;
use glam::{Vec3, Vec4, vec3};
use std::f32::consts::TAU;

pub const SPINE_POINTS: usize = 33;
/// 脊柱采样覆盖的长度：0 是吻端，1 是尾柄末端，其余是尾鳍。
pub const SPINE_LENGTH: f32 = 1.4;
/// 位于局部原点的位置，约为重心。
const ANCHOR: f32 = 0.4;
/// 转弯时弯到哪里为止。再往后是尾鳍，顺着尾柄甩，自己不再继续卷。
const FLEXIBLE: f32 = 0.92;
const WAVELENGTH: f32 = 1.0;

/// 抬头和低头只动到这里为止（体长）。
const NECK: f32 = 0.36;

/// 沿脊柱均匀取样，从吻端到尾鳍。局部坐标中鱼头朝 +x，上方为 +y，右侧为 +z。
#[derive(Clone, Copy, Debug)]
pub struct Spine {
    /// [x, y, z, 0]
    pub points: [[f32; 4]; SPINE_POINTS],
    /// 指向尾部的切线：[水平偏转角 a, 上扬角 r, 绕切线扭转的角度, 0]。
    ///
    /// 切线为 (-cos r·cos a, sin r, cos r·sin a)。
    pub turns: [[f32; 4]; SPINE_POINTS],
}

/// 只积分方向角，因此无论怎么弯，身体长度都不变。
pub fn spine(pose: &Pose) -> Spine {
    let step = SPINE_LENGTH / (SPINE_POINTS - 1) as f32;
    let gait = pose.variety.shape().gait();
    let k = TAU / WAVELENGTH;
    // 前半身几乎不动，摆动和弯曲都集中在 stiff 之后。
    let rear = |from: f32, to: f32, s: f32| {
        let t = ((s - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let sweep = |s: f32| {
        let a = 0.006 + 0.085 * s * s * rear(gait.stiff - 0.20, 0.95, s);
        pose.amplitude * gait.wave * a * (k * s - pose.phase).sin()
    };
    let angle = |s: f32| {
        if gait.stiff > 0.0 {
            let slope = (sweep(s + 0.01) - sweep(s - 0.01)) / 0.02;
            let even = s.min(FLEXIBLE) - ANCHOR;
            // 越硬的身子，弯曲越集中到尾柄。
            let late = (FLEXIBLE - ANCHOR) * rear(gait.stiff - 0.10, FLEXIBLE + 0.04, s);
            return slope.atan()
                - pose.bend * (even + (late - even) * (gait.stiff * 1.25).min(1.0));
        }
        // 摆幅由头到尾递增：h(s) = A(s)·sin(k·s - 相位)，偏转角取其斜率。
        let a = pose.amplitude * (0.010 + 0.075 * s * s);
        let da = pose.amplitude * 0.150 * s;
        let (sin, cos) = (k * s - pose.phase).sin_cos();
        (da * sin + a * k * cos).atan() - pose.bend * (s.min(FLEXIBLE) - ANCHOR)
    };

    // 竖直方向：整体弓起，加上抬头或低头。
    let rise = |s: f32| {
        let even = s.min(FLEXIBLE) - ANCHOR;
        let late = (FLEXIBLE - ANCHOR) * rear(gait.stiff - 0.10, FLEXIBLE + 0.04, s);
        let along = if gait.stiff > 0.0 {
            even + (late - even) * (gait.stiff * 1.25).min(1.0)
        } else {
            even
        };
        pose.arch * along - pose.nod * (1.0 - rear(0.0, NECK, s))
    };

    let mut points = [[0.0; 4]; SPINE_POINTS];
    let mut turns = [[0.0; 4]; SPINE_POINTS];
    let mut at = Vec3::ZERO;
    for (i, (point, turn)) in points.iter_mut().zip(&mut turns).enumerate() {
        let s = i as f32 * step;
        if i > 0 {
            let mid = s - step * 0.5;
            let ((sa, ca), (sr, cr)) = (angle(mid).sin_cos(), rise(mid).sin_cos());
            at += vec3(-cr * ca, sr, cr * sa) * step;
        }
        *point = at.extend(0.0).into();
        *turn = [angle(s), rise(s), pose.twist * rear(0.25, 1.0, s), 0.0];
    }
    // 平移到以重心为原点。
    let f = ANCHOR / step;
    let (i, t) = (f as usize, f.fract());
    let origin = Vec4::from(points[i]).lerp(points[i + 1].into(), t);
    for p in &mut points {
        *p = (Vec4::from(*p) - origin).into();
    }
    Spine { points, turns }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(phase: f32, bend: f32) -> Pose {
        Pose {
            phase,
            amplitude: 1.0,
            bend,
            ..Pose::STILL
        }
    }

    #[test]
    fn length_is_preserved() {
        for i in 0..20 {
            let bent = Pose {
                arch: i as f32 * 0.12 - 1.2,
                nod: 0.6 - i as f32 * 0.06,
                ..pose(i as f32 * 0.4, i as f32 * 0.15 - 1.5)
            };
            let p = spine(&bent).points;
            let len: f32 = p
                .windows(2)
                .map(|w| Vec4::from(w[1]).distance(w[0].into()))
                .sum();
            assert!((len - SPINE_LENGTH).abs() < 1e-3, "{len}");
        }
    }

    #[test]
    fn left_turn_bends_both_ends_left() {
        let still = Pose {
            amplitude: 0.0,
            ..pose(0.0, 1.0)
        };
        let p = spine(&still).points;
        assert!(p[0][0] > 0.0 && p[SPINE_POINTS - 1][0] < 0.0, "头应在前");
        assert!(
            p[0][2] < 0.0 && p[SPINE_POINTS - 1][2] < 0.0,
            "首尾应弯向左侧（-z）"
        );
    }

    #[test]
    fn arch_and_nod_lift_the_right_ends() {
        let ends = |arch: f32, nod: f32| {
            let still = Pose {
                arch,
                nod,
                ..Pose::STILL
            };
            let p = spine(&still).points;
            (p[0][1], p[SPINE_POINTS - 1][1])
        };
        let (head, tail) = ends(1.0, 0.0);
        assert!(head > 0.03 && tail > 0.03, "弓起时首尾上翘 {head} {tail}");
        let (head, tail) = ends(0.0, 0.5);
        assert!(head > 0.05 && tail.abs() < 1e-4, "抬头只动头 {head} {tail}");
    }

    #[test]
    fn tail_swings_more_than_head() {
        let range = |i: usize| {
            let z = (0..64).map(|k| spine(&pose(k as f32 * TAU / 64.0, 0.0)).points[i][2]);
            z.clone().fold(f32::MIN, f32::max) - z.fold(f32::MAX, f32::min)
        };
        assert!(
            range(28) > 3.0 * range(0),
            "尾 {} 头 {}",
            range(28),
            range(0)
        );
    }
}
