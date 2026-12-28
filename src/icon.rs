//! 托盘图标：青蓝圆底上的一条红白锦鲤。用代码画，任意尺寸都清晰。

/// 返回 size×size 的 RGBA 像素（非预乘）。
pub fn rgba(size: u32) -> Vec<u8> {
    const SUB: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for k in 0..SUB * SUB {
                let at = |p: u32, k: u32| {
                    (p as f32 + (k as f32 + 0.5) / SUB as f32) / size as f32 * 2.0 - 1.0
                };
                if let Some(c) = color(at(x, k % SUB), at(y, k / SUB)) {
                    for (s, c) in sum.iter_mut().zip([c[0], c[1], c[2], 1.0]) {
                        *s += c;
                    }
                }
            }
            let n = sum[3].max(1.0);
            out.extend([sum[0] / n, sum[1] / n, sum[2] / n].map(|c| c.round() as u8));
            out.push((sum[3] / (SUB * SUB) as f32 * 255.0).round() as u8);
        }
    }
    out
}

/// 坐标范围 -1..1，y 向下。圆外为 None。
fn color(x: f32, y: f32) -> Option<[f32; 3]> {
    if x.hypot(y) > 0.98 {
        return None;
    }
    let ellipse = |cx: f32, cy: f32, rx: f32, ry: f32| ((x - cx) / rx).hypot((y - cy) / ry) < 1.0;
    let body = ellipse(0.16, 0.0, 0.60, 0.33);
    // 尾鳍：向左张开的叉形。
    let t = (-0.28 - x) / 0.50;
    let tail =
        (0.0..1.0).contains(&t) && y.abs() < 0.10 + 0.38 * t && y.abs() > (t - 0.55).max(0.0) * 0.6;
    let dorsal = ellipse(0.12, -0.28, 0.26, 0.20) && x < 0.30;
    Some(if ellipse(0.52, -0.07, 0.075, 0.075) {
        [30.0, 26.0, 30.0]
    } else if body && (ellipse(0.20, -0.22, 0.20, 0.28) || ellipse(-0.24, -0.12, 0.14, 0.20)) {
        [232.0, 70.0, 32.0]
    } else if body {
        [252.0, 248.0, 242.0]
    } else if tail || dorsal {
        [214.0, 226.0, 234.0]
    } else {
        let t = (y + 1.0) * 0.5;
        [44.0 - 18.0 * t, 132.0 - 44.0 * t, 158.0 - 36.0 * t]
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_expected_shape() {
        let px = super::rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "角落透明");
        assert_eq!(px[(16 * 32 + 16) * 4 + 3], 255, "中心不透明");
    }
}
