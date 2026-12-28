//! 一次投喂只产生一粒食。大部分时间随水下沉，临近第一口时被鱼嘴吸过去。
use crate::fish::{Area, Fish, TILT, TILT_TOP};

#[derive(Clone, Copy, Debug)]
pub struct Pellet {
    pub x: f64,
    pub y: f64,
    pub radius: f32,
}

impl Pellet {
    fn inside(mut self, area: Area) -> Self {
        let fit = |p: f64, min: f64, size: f64| {
            let margin = (self.radius as f64 + 1.0).min(size * 0.5);
            min + (p - min).clamp(margin, size - margin)
        };
        self.x = fit(self.x, area.x, area.w);
        self.y = fit(self.y, area.y, area.h);
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Feeding {
    start: Pellet,
    area: Area,
}

impl Feeding {
    pub fn drop_near(fish: &Fish, area: Area) -> Self {
        let pose = fish.pose();
        let (u, v) = pose.snout();
        let (x, y, length) = fish.on_screen();
        let above = ((pose.tilt - TILT) / (TILT_TOP - TILT)).clamp(0.0, 1.0) as f64;
        // 侧看从嘴前上方落下。正脸低头时改到嘴下方，避开眼睛和鼻尖。
        let lift = if u.abs() < 0.20 && v > 0.0 {
            -0.20
        } else {
            0.34
        };
        let radius = (length * 0.027).clamp(3.0 * area.scale, 9.0 * area.scale);
        let mut start = Pellet {
            x: x + 1.55 * u * length,
            y: y + (1.55 * v - lift * (1.0 - above)) * length,
            radius: radius as f32,
        };
        // 嘴已经伸到屏外时，从同一侧较宽的地方投下，等鱼游回来。
        let room = |center: f64, min: f64, span: f64| {
            if center < min + 0.5 * span {
                0.38 * length
            } else {
                -0.38 * length
            }
        };
        let clear = |p: f64, min: f64, span: f64| {
            (min + radius + 1.0..min + span - radius - 1.0).contains(&p)
        };
        if !clear(x + u * length, area.x, area.w) {
            start.y = y + room(y, area.y, area.h);
        } else if !clear(y + v * length, area.y, area.h) {
            start.x = x + room(x, area.x, area.w);
        }
        Self {
            start: start.inside(area),
            area,
        }
    }

    pub fn approach(
        self,
        (x, y): (f64, f64),
        progress: f32,
        (cx, cy, length): (f64, f64, f64),
    ) -> Option<Pellet> {
        if progress >= 1.0 {
            return None;
        }
        let t = progress as f64;
        // 先下沉、后吸入。靠近嘴时两个方向的相对速度都平滑降到零。
        let pull = t * t * t * (4.0 - 3.0 * t);
        let dx = (self.start.x - x) * (1.0 - pull);
        let dy = (self.start.y - y) * (1.0 - t).powi(2) * (1.0 + 1.4 * t);
        // 转身或低头时，水流把落到嘴后的食粒往前推。鱼正冲镜头时弱化方向分量。
        let (u, v) = (x - cx, y - cy);
        let distance = (u * u + v * v + (0.11 * length).powi(2)).sqrt();
        let (u, v) = (u / distance, v / distance);
        let free = ((1.0 - t) / 0.3).min(1.0);
        let gap = (self.start.radius as f64 + 0.03 * length) * free * free * (3.0 - 2.0 * free);
        let push = (gap - (dx * u + dy * v)).max(0.0);
        Some(
            Pellet {
                x: x + dx + u * push,
                y: y + dy + v * push,
                radius: self.start.radius * ((1.0 - progress) / 0.15).clamp(0.0, 1.0),
            }
            .inside(self.area),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fish::{Roam, Variety, View};

    #[test]
    fn one_pellet_reaches_the_first_bite_in_both_views() {
        let screen = Area {
            x: -1920.0,
            y: -100.0,
            w: 1920.0,
            h: 1080.0,
            scale: 1.5,
        };
        for view in [View::Side, View::Top] {
            for roam in [Roam::Free, Roam::Top, Roam::Bottom] {
                for (variety, ..) in Variety::ALL {
                    let mut fish = Fish::new(screen, 180.0, view, 54);
                    fish.set_variety(variety);
                    fish.set_roam(roam);
                    let area = roam.area(screen);
                    let step = |fish: &mut Fish| fish.step(&[screen], None, None, 1.0 / 60.0);
                    for _ in 0..120 {
                        step(&mut fish);
                    }
                    assert!(fish.feed());
                    let grain = Feeding::drop_near(&fish, area);
                    let mut frames = 0;
                    let mut swallowed = false;
                    for _ in 0..360 {
                        step(&mut fish);
                        let Some((mouth, progress)) = fish.feeding() else {
                            break;
                        };
                        if let Some(p) = grain.approach(mouth, progress, fish.on_screen()) {
                            assert!(!swallowed && p.radius > 0.0);
                            let r = p.radius as f64;
                            assert!((area.x + r..=area.x + area.w - r).contains(&p.x));
                            assert!((area.y + r..=area.y + area.h - r).contains(&p.y));
                            frames += 1;
                        } else {
                            swallowed = true;
                        }
                    }
                    assert!(frames > 0 && swallowed, "{variety:?} {roam:?} {view:?}");
                    assert!(fish.feeding().is_none());
                }
            }
        }
    }

    #[test]
    fn facing_the_camera_keeps_the_pellet_below_the_face() {
        let screen = Area {
            x: 0.,
            y: 0.,
            w: 1920.,
            h: 1080.,
            scale: 1.0,
        };
        // 离屏合成中，红白第 4 帧盖住鼻头，白云金丝第 9 帧盖住眼睛。
        for (variety, seed, warm) in [(Variety::Kohaku, 66, 736), (Variety::Minnow, 87, 1408)] {
            let mut fish = Fish::new(screen, 450.0, View::Side, seed);
            fish.set_variety(variety);
            let step = |fish: &mut Fish| fish.step(&[screen], None, None, 1.0 / 60.0);
            for _ in 0..warm {
                step(&mut fish);
            }
            assert!(fish.feed());
            let food = Feeding::drop_near(&fish, screen);
            for _ in 0..9 {
                step(&mut fish);
                let (mouth, progress) = fish.feeding().unwrap();
                let p = food.approach(mouth, progress, fish.on_screen()).unwrap();
                assert!(p.y - p.radius as f64 > mouth.1 + 0.1 * fish.on_screen().2);
            }
        }
    }

    #[test]
    fn turning_or_reaching_past_the_edge_does_not_pull_food_through_the_body() {
        // 旧轨迹的复现点：急转身、竖屏吻端越界和小屏大鱼啄食中断。
        for (variety, view, w, h, scale, seed, warm) in [
            (Variety::Kohaku, View::Side, 1920., 1080., 1., 45, 64),
            (Variety::Kohaku, View::Top, 1080., 1920., 1.5, 69, 832),
            (Variety::Sail, View::Side, 1080., 1920., 2., 54, 253),
            (Variety::Kohaku, View::Side, 1280., 720., 1.5, 48, 115),
        ] {
            let area = Area {
                x: 0.,
                y: 0.,
                w,
                h,
                scale,
            };
            let mut fish = Fish::new(area, 450.0, view, seed);
            fish.set_variety(variety);
            fish.set_routine(crate::fish::Routine {
                on: false,
                ..Default::default()
            });
            let step = |fish: &mut Fish| fish.step(&[area], None, None, 1.0 / 60.0);
            for _ in 0..warm {
                step(&mut fish);
            }
            assert!(fish.feed());
            let food = Feeding::drop_near(&fish, area);
            let mut last: Option<Pellet> = None;
            for _ in 0..180 {
                step(&mut fish);
                let (mouth, progress) = fish.feeding().expect("第一口前意外中断");
                let (x, y, length) = fish.on_screen();
                let Some(p) = food.approach(mouth, progress, (x, y, length)) else {
                    let p = last.take().unwrap();
                    assert!((p.x - mouth.0).hypot(p.y - mouth.1) < 0.03 * length);
                    break;
                };
                if let Some(prev) = last {
                    assert!((p.x - prev.x).hypot(p.y - prev.y) < 4.6 * length / 60.0);
                }
                last = Some(p);
                // 侧向可辨时，食粒不能经过从鱼嘴到重心的中段。
                let (dx, dy) = (mouth.0 - x, mouth.1 - y);
                let d = dx.hypot(dy);
                if d > 0.25 * length {
                    let (u, v) = (p.x - x, p.y - y);
                    let along = (u * dx + v * dy) / d;
                    let across = (u * dy - v * dx).abs() / d;
                    assert!(along >= d - 0.10 * length || across >= 0.075 * length);
                }
            }
            assert!(last.is_none(), "第一口没有吃掉食粒");
        }
    }
}
