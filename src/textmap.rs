//! 估计屏幕上哪些地方有文字。
//!
//! 只统计明暗跳变的疏密，不识别内容：输入一小条像素，输出每格“像不像文字”，像素随即丢弃。

/// 左、上、右、下（虚拟桌面物理像素）。
pub type Bounds = [i32; 4];

/// 每格边长（逻辑像素），大约容得下两三个字母或一个汉字。
const CELL: f64 = 16.0;
/// 每格内隔几行取一行（物理像素）。
const ROW_STEP: usize = 3;

/// 屏幕像素来源。
pub trait Rows {
    /// 从第 y 行起 height 行的 BGRA 像素；读不到（例如锁屏）时返回 None。
    fn rows(&mut self, y: i32, height: i32) -> Option<&[u8]>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextMap {
    bounds: Bounds,
    cell: i32,
    cols: usize,
    rows: usize,
    text: Vec<bool>,
    /// 二维前缀和，任意矩形内的文字格数可以立即得到。
    sums: Vec<u32>,
}

impl TextMap {
    /// 逐行读取屏幕并分析。
    ///
    /// skip 是鱼自己所在的区域，那里看不到底下的内容，沿用上一次的结果。
    pub fn scan(
        bounds: Bounds,
        scale: f64,
        skip: Bounds,
        previous: Option<&TextMap>,
        source: &mut impl Rows,
    ) -> Option<Self> {
        let cell = ((CELL * scale).round() as i32).max(8);
        let (w, h) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
        let (cols, rows) = ((w / cell).max(0) as usize, (h / cell).max(0) as usize);
        if cols == 0 || rows == 0 {
            return None;
        }
        let previous = previous.filter(|p| p.bounds == bounds && p.cell == cell);
        let mut raw = vec![false; cols * rows];
        for row in 0..rows {
            let y = row as i32 * cell;
            let strip = source.rows(y, cell)?;
            for col in 0..cols {
                let x = col as i32 * cell;
                let at = [bounds[0] + x, bounds[1] + y];
                let hidden = at[0] < skip[2]
                    && at[0] + cell > skip[0]
                    && at[1] < skip[3]
                    && at[1] + cell > skip[1];
                raw[row * cols + col] = if hidden {
                    previous.is_some_and(|p| p.text[row * cols + col])
                } else {
                    looks_like_text(strip, w as usize, x as usize, cell as usize)
                };
            }
        }
        Some(Self::new(bounds, cell, cols, rows, raw))
    }

    fn new(bounds: Bounds, cell: i32, cols: usize, rows: usize, raw: Vec<bool>) -> Self {
        // 文字总是连成片的，去掉孤立的格子（图标、边框拐角等）。
        let near = |c: usize, r: usize| {
            let (c0, c1) = (c.saturating_sub(1), (c + 1).min(cols - 1));
            let (r0, r1) = (r.saturating_sub(1), (r + 1).min(rows - 1));
            (r0..=r1)
                .flat_map(|y| (c0..=c1).map(move |x| (x, y)))
                .filter(|&(x, y)| raw[y * cols + x])
                .count()
        };
        let mut text = vec![false; cols * rows];
        let mut sums = vec![0; (cols + 1) * (rows + 1)];
        for r in 0..rows {
            let mut line = 0;
            for c in 0..cols {
                // 计数包含自身，所以是至少两个邻居。
                text[r * cols + c] = raw[r * cols + c] && near(c, r) >= 3;
                line += text[r * cols + c] as u32;
                sums[(r + 1) * (cols + 1) + c + 1] = sums[r * (cols + 1) + c + 1] + line;
            }
        }
        Self {
            bounds,
            cell,
            cols,
            rows,
            text,
            sums,
        }
    }

    /// 矩形内的文字密度，0 为没有，1 为排满。超出屏幕的部分不计；完全在屏幕外返回 None。
    pub fn density(&self, [l, t, r, b]: [f64; 4]) -> Option<f32> {
        let cell = self.cell as f64;
        let to = |v: f64, origin: i32, max: usize, up: bool| {
            let v = (v - origin as f64) / cell;
            (if up { v.ceil() } else { v.floor() }).clamp(0.0, max as f64) as usize
        };
        let (c0, c1) = (
            to(l, self.bounds[0], self.cols, false),
            to(r, self.bounds[0], self.cols, true),
        );
        let (r0, r1) = (
            to(t, self.bounds[1], self.rows, false),
            to(b, self.bounds[1], self.rows, true),
        );
        if c0 >= c1 || r0 >= r1 {
            return None;
        }
        let s = |c: usize, r: usize| self.sums[r * (self.cols + 1) + c];
        let count = s(c1, r1) + s(c0, r0) - s(c0, r1) - s(c1, r0);
        let share = count as f32 / ((c1 - c0) * (r1 - r0)) as f32;
        // 行距和段落间隙也占面积，正文实际能到六七成。
        Some((share * 1.5).min(1.0))
    }

    #[cfg(test)]
    pub fn from_fn(bounds: Bounds, cell: i32, f: impl Fn(i32, i32) -> bool) -> Self {
        let cols = ((bounds[2] - bounds[0]) / cell) as usize;
        let rows = ((bounds[3] - bounds[1]) / cell) as usize;
        let raw = (0..cols * rows)
            .map(|i| {
                f(
                    bounds[0] + (i % cols) as i32 * cell,
                    bounds[1] + (i / cols) as i32 * cell,
                )
            })
            .collect();
        Self::new(bounds, cell, cols, rows, raw)
    }

    #[cfg(test)]
    pub fn picture(&self) -> String {
        self.text
            .chunks(self.cols)
            .map(|r| {
                r.iter()
                    .map(|&t| if t { '#' } else { '.' })
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }
}

/// 文字的特征：底色平整，同时一行里有多次明暗跳变。
/// 单条边框每行只有一两次跳变；照片跳变虽多，但底色不平整。
fn looks_like_text(strip: &[u8], width: usize, x: usize, cell: usize) -> bool {
    let (mut lines, mut busy, mut flat, mut total) = (0, 0, 0, 0);
    for y in (1..cell).step_by(ROW_STEP) {
        let row = &strip[(y * width + x) * 4..(y * width + x + cell) * 4];
        let luma = |i: usize| {
            let p = &row[i * 4..];
            (p[0] as i32 * 29 + p[1] as i32 * 150 + p[2] as i32 * 77) >> 8
        };
        let (mut strokes, mut last) = (0, 0);
        for i in 0..cell - 2 {
            // 隔一个像素比较，高分屏上笔画边缘会有过渡色。
            let d = luma(i + 2) - luma(i);
            let sign = if d.abs() < 42 { 0 } else { d.signum() };
            strokes += (sign != 0 && sign != last) as i32;
            last = sign;
            flat += (d.abs() < 6) as i32;
            total += 1;
        }
        lines += 1;
        busy += (strokes >= 3) as i32;
    }
    busy * 5 >= lines && flat * 10 >= total * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 960;
    const H: usize = 480;

    struct Image(Vec<u8>);

    impl Rows for Image {
        fn rows(&mut self, y: i32, height: i32) -> Option<&[u8]> {
            let (y, h) = (y as usize, height as usize);
            self.0.get(y * W * 4..(y + h) * W * 4)
        }
    }

    /// 用函数画一张灰度图再分析。
    fn scan(f: impl Fn(usize, usize) -> u8, skip: Bounds, previous: Option<&TextMap>) -> TextMap {
        let px: Vec<u8> = (0..W * H)
            .flat_map(|i| {
                let v = f(i % W, i / W);
                [v, v, v, 255]
            })
            .collect();
        TextMap::scan(
            [0, 0, W as i32, H as i32],
            1.0,
            skip,
            previous,
            &mut Image(px),
        )
        .unwrap()
    }

    /// 类似正文：每行 20 像素，其中 12 像素高的笔画。
    fn glyphs(x: usize, y: usize) -> bool {
        y % 20 < 12 && (x * 7 + (y / 4) * 13) % 11 < 4
    }

    const NOWHERE: Bounds = [0, 0, 0, 0];

    #[test]
    fn finds_text_and_ignores_blank() {
        for (paper, ink) in [(250, 40), (30, 190)] {
            let left = |x, y| {
                if x < W / 2 && glyphs(x, y) {
                    ink
                } else {
                    paper
                }
            };
            let m = scan(left, NOWHERE, None);
            let half = W as f64 / 2.0;
            assert!(m.density([0.0, 0.0, half, H as f64]).unwrap() > 0.7);
            assert!(m.density([half + 16.0, 0.0, W as f64, H as f64]).unwrap() < 0.02);
            assert_eq!(m.density([2000.0, 0.0, 2100.0, 50.0]), None);
        }
    }

    #[test]
    fn ignores_borders_gradients_and_noise() {
        let whole = [0.0, 0.0, W as f64, H as f64];
        let border = |x: usize, y: usize| if x % 200 < 2 || y % 150 < 2 { 0 } else { 255 };
        assert!(scan(border, NOWHERE, None).density(whole).unwrap() < 0.02);
        let gradient = |x: usize, y: usize| ((x + y) / 6) as u8;
        assert!(scan(gradient, NOWHERE, None).density(whole).unwrap() < 0.02);
        // 噪点密布的照片：没有平整的底色。
        let noise = |x: usize, y: usize| (x * 7919 + y * 104_729 + x * y * 31) as u8;
        assert!(scan(noise, NOWHERE, None).density(whole).unwrap() < 0.05);
    }

    #[test]
    fn keeps_previous_result_under_the_fish() {
        let text = |x, y| if glyphs(x, y) { 30 } else { 250 };
        let before = scan(text, NOWHERE, None);
        // 鱼挡住了中间一块，截到的是一片空白。
        let skip = [320, 160, 640, 320];
        let hidden = |x: usize, y: usize| {
            if (320..640).contains(&x) && (160..320).contains(&y) {
                128
            } else {
                text(x, y)
            }
        };
        let covered = [340.0, 180.0, 620.0, 300.0];
        let after = scan(hidden, skip, Some(&before));
        assert!(after.density(covered).unwrap() > 0.7);
        assert!(scan(hidden, skip, None).density(covered).unwrap() < 0.02);
    }
}
