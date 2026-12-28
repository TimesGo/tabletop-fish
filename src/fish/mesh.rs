//! 程序化生成的鱼的网格。体形数据在 form.rs。
//!
//! 静止坐标：x 从吻端 (0) 到尾柄 (1)，y 向上，z 为鱼的右侧。弯曲在着色器里完成。

use super::Variety;
use super::form::{Fin, Form, Membrane};
use glam::{Vec3, vec3};
use std::f32::consts::{PI, TAU};

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    /// 身体：(沿身体位置, 从背中线起算的角度)；鳍：(根到梢, 前到后)；眼：虹膜平面上的坐标。
    pub uv: [f32; 2],
    pub part: f32,
    /// 背鳍和臀鳍上这一点离鳍根多高，朝上为正；须上是须根随下颌走的程度；其他部位为 0。
    pub lift: f32,
    /// 绑定在静止网格上的图集坐标，独立于鳍条的运动参数。
    pub tex: [f32; 2],
}

// 部位编号，与 fish.wgsl 保持一致。
const BODY: f32 = 0.0;
const EYE: f32 = 1.0;
const BARBEL: f32 = 2.0;
const DORSAL: f32 = 3.0;
const TAIL: f32 = 4.0;
const PECTORAL: f32 = 5.0;
const PELVIC: f32 = 6.0;
const ANAL: f32 = 7.0;

/// 龙睛凸出的眼柄。
const STALK: f32 = 8.0;

#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// 此前的索引是不透明部分，之后是半透明的鳍。
    pub opaque: u32,
}

impl Form {
    /// 单调三次插值（Fritsch–Carlson），轮廓不会过冲出鼓包。
    fn profile(&self, s: f32) -> [f32; 3] {
        let p = self.profile;
        let s = s.clamp(p[0][0], p[p.len() - 1][0]);
        let i = (1..p.len() - 1)
            .find(|&i| s < p[i][0])
            .unwrap_or(p.len() - 1)
            - 1;
        std::array::from_fn(|c| {
            let slope = |i: usize| (p[i + 1][c + 1] - p[i][c + 1]) / (p[i + 1][0] - p[i][0]);
            let tangent = |i: usize| {
                if i == 0 {
                    return slope(0);
                }
                if i == p.len() - 1 {
                    return slope(i - 1);
                }
                let (a, b) = (slope(i - 1), slope(i));
                if a * b <= 0.0 {
                    0.0
                } else {
                    2.0 * a * b / (a + b)
                }
            };
            let h = p[i + 1][0] - p[i][0];
            let t = (s - p[i][0]) / h;
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * p[i][c + 1]
                + (t3 - 2.0 * t2 + t) * h * tangent(i)
                + (3.0 * t2 - 2.0 * t3) * p[i + 1][c + 1]
                + (t3 - t2) * h * tangent(i + 1)
        })
    }

    /// 身体表面。a 从背中线起算，正值为右侧。
    fn body(&self, s: f32, a: f32) -> Vec3 {
        let [top, bottom, width] = self.profile(s);
        // 最宽处的高度：头部略低，往后回到中线。
        let mid = (top + bottom) * 0.5 * (1.0 - smooth(0.0, 0.25, s));
        let (sin, cos) = a.sin_cos();
        let y = if cos >= 0.0 {
            mid + (top - mid) * cos
        } else {
            mid + (mid - bottom) * cos
        };
        let p = vec3(s, y, width * sin);
        // 从口腔内部向外的方向，嘴唇沿它鼓起。
        let [k, level, ..] = self.head;
        let inner = vec3(0.050 / k, level - 0.022 / k, 0.0);
        let out = (p - inner).normalize_or(Vec3::NEG_X);
        let lips = self.lips(s * k, (y - level) * k) / k;
        // 肉瘤主要往上长，略微向前和两侧鼓出来，像扣着一顶帽子。
        let up = vec3(-0.16, 1.0, 0.50 * sin);
        p + out * lips + up * self.crown(s, a)
    }

    /// 嘴唇的起伏：口裂上下各一道肉唇，中间凹下。口裂的位置与 fish.wgsl 一致。
    fn lips(&self, s: f32, y: f32) -> f32 {
        let from = y + self.head[2] + self.head[3] * s;
        let ridge = |at: f32, width: f32| (-((from - at) / width).powi(2)).exp();
        let near = self.lip * (1.0 - smooth(0.018, 0.044, s / self.lip.sqrt()));
        near * (0.0060 * ridge(0.0085, 0.0060) + 0.0065 * ridge(-0.0085, 0.0058)
            - 0.0045 * ridge(0.0, 0.0032))
    }

    /// 头顶肉瘤的起伏：一整块近方形的绒面，边缘分成几瓣。
    fn crown(&self, s: f32, a: f32) -> f32 {
        if self.crown == 0.0 {
            return 0.0;
        }
        let (x, y) = ((s - 0.162) / 0.158, a / 1.42);
        let turn = y.atan2(x);
        // 从上面看是圆角的方形。形状左右对称，颜色的边缘才不规则。
        let far = (x.abs().powi(3) + y.abs().powi(3)).cbrt()
            * (1.0 + 0.045 * (4.0 * turn).cos() + 0.030 * (7.0 * turn).cos());
        let on = 1.0 - smooth(0.22, 1.04, far);
        // 几处平缓的大起伏。
        let bump = (s * 23.0 + 1.1 * (a * 1.7).cos()).sin() * (a * 2.3).cos();
        self.crown * on * (0.96 + 0.10 * bump)
    }

    /// 体表上一点随下颌走的程度，算法与 fish.wgsl 的 jaw 一致。
    fn jawed(&self, p: Vec3) -> f32 {
        let [k, level, high, slope] = self.head;
        let hs = p.x * k;
        let lower = 1.0 - smooth(-0.0035, 0.0035, (p.y - level) * k + high + hs * slope);
        lower * (1.0 - smooth(0.012, 0.085, hs))
    }

    /// 右侧体表上高度为 y 的位置，返回从背中线起算的角度。
    fn level(&self, s: f32, y: f32) -> f32 {
        let (mut a, mut b) = (0.0, PI);
        for _ in 0..24 {
            let mid = (a + b) * 0.5;
            if self.body(s, mid).y > y {
                a = mid;
            } else {
                b = mid;
            }
        }
        a
    }

    /// 眼睛处的体表（右侧）。
    fn eye(&self) -> Vec3 {
        let [k, level, ..] = self.head;
        let s = 0.088 / k;
        self.body(s, self.level(s, level + 0.026 / k))
    }
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Form {
    // 和侧视镜头互逆。先定鳍片的前后距离，再把原图坐标放回鱼的局部空间。
    fn point(&self, x: f32, y: f32, depth: f32) -> Vec3 {
        let [nose, level, length] = self.source;
        let (sin, cos) = self.angle.sin_cos();
        let d = super::Pose::CAMERA;
        let m = 0.4 + self.middle;
        let h = (level - y) / length;
        let y = (h * (d - depth * cos) + d * depth * sin) / (d * cos + h * sin);
        let x = m + ((x - nose) / length - m) * (1.0 - (y * sin + depth * cos) / d);
        vec3(x, y, depth)
    }

    /// 在静止网格上展开纹理，之后只移动顶点。两侧皮肤在背脊和腹中线汇合。
    fn texel(&self, p: [f32; 3], offset: [i16; 2]) -> [f32; 2] {
        let [x, y, z] = p;
        let [nose, level, length] = self.source;
        let [dx, dy] = offset.map(f32::from);
        let m = 0.4 + self.middle;
        let (sin, cos) = self.angle.sin_cos();
        let d = super::Pose::CAMERA;
        let k = d / (d - y * sin - z * cos);
        [
            (nose + length * (m + (x - m) * k) + dx) / self.size[0],
            (level - length * (y * cos - z * sin) * k + dy) / self.size[1],
        ]
    }
}

fn strip(sections: &[[i16; 3]], u: f32, v: f32) -> (f32, f32) {
    let t = u * (sections.len() - 1) as f32;
    let i = (t as usize).min(sections.len() - 2);
    let a = Vec3::from(sections[i].map(f32::from));
    let b = Vec3::from(sections[i + 1].map(f32::from));
    let p = a.lerp(b, t - i as f32);
    (p.x, p.y + v * (p.z - p.y))
}

impl Mesh {
    pub fn new(variety: Variety) -> Self {
        let form = &variety.form();
        let mut m = Self::default();
        m.add_body(form);
        for side in [1.0, -1.0] {
            m.add_head(variety, form, side);
        }
        m.opaque = m.indices.len() as u32;
        if variety == Variety::Paradise {
            m.paradise_fins(form);
        }
        for v in &mut m.vertices {
            // 锦鲤从一侧腹线经背脊展开到另一侧。其余鱼共用左右鳞片。
            if v.part == BODY && variety != Variety::Paradise {
                let [s, angle] = v.uv;
                let arc = if variety.shape() == super::Shape::Koi {
                    angle
                } else {
                    angle.abs()
                };
                let [x, y] = form.skin.map(f32::from);
                v.tex = [
                    (x + s * form.source[2]) / form.size[0],
                    (y + arc * form.arc / PI) / form.size[1],
                ];
                continue;
            }
            // 龙睛朝斜前方。按眼球的局部坐标铺虹膜，转到正面也能看见瞳孔。
            if variety == Variety::Panda && matches!(v.part, EYE | STALK) {
                let center = form.texel(form.eye().into(), form.iris);
                let radius = form.radius * form.source[2];
                v.tex = std::array::from_fn(|i| center[i] + radius * v.uv[i] / form.size[i]);
                continue;
            }
            let mut p = v.pos;
            p[2] = p[2].abs();
            // 眼睛和中国斗鱼沿用侧面投影。
            let offset = match v.part {
                BARBEL => continue,
                EYE => form.iris,
                DORSAL => [0, -104],
                ANAL => [0, 120],
                PECTORAL => [-248, -476],
                PELVIC => {
                    p[2] = -v.pos[2];
                    [if v.pos[2] > 0.0 { -106 } else { -190 }, 72]
                }
                _ => form.skin,
            };
            v.tex = form.texel(p, offset);
        }
        for fin in form.fins {
            let start = m.indices.len();
            m.add_fin(variety, form, fin);
            if variety == Variety::Panda && fin.part == Membrane::Anal {
                // 蝶尾盖在臀鳍外面，半透明的臀鳍要先画。
                let count = m.indices.len() - start;
                m.indices[m.opaque as usize..].rotate_right(count);
            }
        }
        m
    }

    fn add_head(&mut self, variety: Variety, form: &Form, side: f32) {
        let surface = form.eye() * vec3(1.0, 1.0, side);
        let forward = match variety {
            Variety::Panda => 0.72,
            Variety::Paradise => 0.12,
            _ => 0.25,
        };
        let up = if variety == Variety::Panda {
            0.21
        } else {
            form.angle
        };
        let out = vec3(-forward, up, side).normalize();
        if variety == Variety::Panda {
            // 蝶尾的眼球长在突出的眼柄上。
            let r = form.radius;
            self.lathe(STALK, surface - out * (r * 0.85), out, |i| {
                let width = 1.08 + 0.06 * (PI * i).sin() - 0.36 * smooth(0.58, 1.0, i);
                (r * 1.28 * i, width * r)
            });
            self.add_eye(surface + out * (0.075 * r), out, r);
        } else {
            let r = if variety == Variety::Paradise {
                form.radius
            } else {
                form.radius * 1.035
            };
            self.add_eye(surface - out * r * 0.61, out, r);
        }
        for points in form.whiskers {
            self.add_barbel(form, side, points.map(f32::from));
        }
    }

    fn add_fin(&mut self, variety: Variety, form: &Form, fin: &Fin) {
        use Membrane::*;
        let part = match fin.part {
            Tail => TAIL,
            Dorsal => DORSAL,
            Anal => ANAL,
            Chest => PECTORAL,
            Pelvic | Front | Rear => PELVIC,
        };
        let paired = matches!(fin.part, Chest | Pelvic) || (fin.part == Tail && form.twin);
        let steps = if matches!(fin.part, Front | Rear) {
            20
        } else {
            (fin.sections.len() - 1) as u32
        };
        let length = form.source[2];
        let height = fin.sections.iter().map(|p| p[2] - p[1]).max().unwrap() as f32 / length;
        let lower = fin.sections.iter().map(|p| p[2]).max().unwrap() as f32;
        let upper = fin.sections.iter().map(|p| p[1]).min().unwrap() as f32;
        for &side in if paired { &[1.0, -1.0][..] } else { &[-1.0] } {
            let start = self.vertices.len();
            self.sheet(
                part,
                steps * 2,
                if part == TAIL { 30 } else { 14 },
                |u, v| {
                    let (x, y) = strip(fin.sections, u, if fin.vertical { v } else { 1.0 - v });
                    let (x, y) = if fin.vertical { (y, x) } else { (x, y) };
                    let depth = match fin.part {
                        Chest => {
                            // 胸鳍做成浅勺形，越过鳃盖后向外打开。
                            let cup = (PI * v).sin() * (PI * u).sin();
                            let turn = if fin.vertical {
                                0.19 * (v - 0.5) * u
                            } else {
                                0.0
                            };
                            form.pectoral.z - 0.012
                                + (form.span - form.pectoral.z) * 0.81 * u
                                + 0.014 * cup
                                + turn
                        }
                        Pelvic => 0.018 + 0.052 * u,
                        Front | Rear => {
                            (0.010 + 0.018 * u) * if fin.part == Front { 1.0 } else { -1.0 }
                        }
                        Tail if form.twin => {
                            // 侧视贴图的上叶沿中缝向后，下叶向两侧展开。蝶尾的外缘最靠前。
                            let (long, tall, span, sweep, drop) = match variety {
                                Variety::Panda => (0.97, 0.62, 1.26, 0.40, 0.11),
                                Variety::Goosehead => (0.86, 0.54, 1.10, 0.16, 0.105),
                                Variety::Pearl => (0.89, 0.70, 0.89, 0.11, 0.025),
                                _ => unreachable!(),
                            };
                            let [nose, level, length] = form.source;
                            let root = f32::from(fin.sections[0][0]);
                            let open = smooth(0.025, 0.27, u);
                            let seam = upper + (level - upper) * (1.0 - u).powi(3);
                            let across = ((y - seam) / (lower - upper)).max(0.0);
                            let wing = open * (across + 0.07 * u.powi(4));
                            let z = 0.0006 + form.split * span * wing;
                            let x = (root - nose + (x - root) * long) / length
                                - sweep * wing * (0.35 + 0.65 * u);
                            // 尾柄处保持原高度，鳍面外侧逐渐下垂，鳍梢稍微翘起。
                            let arch =
                                height * wing * (0.50 - 0.36 * wing - 0.075 * (PI * u).sin());
                            let scale = tall + (1.0 - tall) * (1.0 - u).powi(4);
                            let y = (level - y) / length * scale + arch * smooth(0.0, 0.55, u)
                                - drop * u * u;
                            return vec3(x, y, z * side);
                        }
                        _ => 0.0,
                    };
                    form.point(x, y, depth) * vec3(1.0, 1.0, side)
                },
            );
            for v in &mut self.vertices[start..] {
                if part == TAIL && form.twin {
                    // 展开后的两翼仍沿原图的鳍条取色。
                    let (x, y) = strip(fin.sections, v.uv[0], 1.0 - v.uv[1]);
                    let [dx, dy] = fin.offset.map(f32::from);
                    v.tex = [(x + dx) / form.size[0], (y + dy) / form.size[1]];
                    v.uv[1] = (y - upper) / (lower - upper);
                    continue;
                }
                let [x, y, z] = v.pos;
                v.tex = form.texel([x, y, z * side], fin.offset);
                if part == DORSAL || part == ANAL {
                    let [top, bottom, _] = form.profile(x);
                    v.lift = if part == DORSAL {
                        (y - top).max(0.0)
                    } else if variety == Variety::Panda {
                        // 臀鳍贴在尾根下方，从腹下收拢，避免收鳍时穿过蝶尾。
                        let [x, y, _] = fin.sections[0].map(f32::from);
                        let root = form.point(x, y, 0.0);
                        let p = root.lerp(v.pos.into(), 0.80 - 0.39 * v.uv[0]);
                        v.pos = p.into();
                        (p.y - root.y).min(0.0)
                    } else {
                        (y - bottom).min(0.0)
                    };
                    v.uv = [(v.lift.abs() / height.max(0.04) * 1.16).min(1.0), v.uv[0]];
                }
            }
        }
    }

    fn paradise_fins(&mut self, form: &Form) {
        let point = |x, y, depth| form.point(x, y, depth);

        // 叉尾两叶沿中线共边，过了分叉再分别拖出弧形细梢。
        #[rustfmt::skip]
        let upper = [
            [950, 386, 448], [975, 363, 448], [1005, 346, 448], [1055, 308, 448],
            [1110, 287, 448], [1165, 276, 448], [1222, 269, 448], [1227, 269, 428],
            [1244, 268, 382], [1273, 267, 339], [1314, 267, 310], [1365, 267, 294],
            [1415, 259, 282], [1460, 246, 266], [1495, 232, 251], [1518, 222, 238],
        ];
        #[rustfmt::skip]
        let lower = [
            [950, 448, 527], [975, 448, 552], [1005, 448, 574], [1055, 448, 610],
            [1110, 448, 637], [1165, 448, 650], [1222, 448, 656], [1227, 475, 657],
            [1244, 528, 657], [1273, 574, 659], [1314, 615, 665], [1365, 643, 673],
            [1415, 663, 689], [1460, 682, 708], [1495, 707, 734], [1519, 736, 765],
        ];
        let start = self.vertices.len();
        for lobe in [upper, lower] {
            self.sheet(TAIL, 45, 16, |u, v| {
                let (x, y) = strip(&lobe, u, v);
                point(x, y, 0.0)
            });
        }
        for v in &mut self.vertices[start..] {
            // 两叶从尾柄接收同一道摆动，交界处的顶点不能分开。
            v.uv = [
                ((v.pos[0] - 0.96) / 0.60).clamp(0.0, 1.0),
                (0.5 + 1.6 * v.pos[1]).clamp(0.0, 1.0),
            ];
        }

        // 背鳍与臀鳍的后缘先向尾柄铺开，再反曲收成银线。
        #[rustfmt::skip]
        let dorsal = [
            [368, 298, 280], [390, 299, 240], [422, 297, 220], [475, 295, 203],
            [555, 299, 188], [670, 319, 182], [744, 339, 183], [812, 363, 162],
            [862, 380, 147], [923, 375, 139], [952, 361, 134], [980, 333, 133],
            [994, 301, 133], [1009, 248, 131], [1023, 214, 131], [1050, 189, 129],
            [1080, 166, 129], [1130, 153, 128], [1190, 148, 127], [1240, 154, 134],
            [1270, 165, 145], [1292, 175, 155],
        ];
        #[rustfmt::skip]
        let anal = [
            [390, 599, 633], [416, 598, 675], [475, 599, 702], [548, 592, 719],
            [663, 579, 727], [747, 551, 738], [831, 528, 756], [894, 521, 764],
            [932, 535, 770], [954, 554, 774], [973, 590, 777], [992, 638, 780],
            [1018, 692, 784], [1046, 731, 788], [1082, 757, 795], [1140, 781, 807],
            [1200, 795, 816], [1240, 797, 818], [1285, 797, 816],
        ];
        for (part, sections) in [(DORSAL, &dorsal[..]), (ANAL, &anal[..])] {
            let start = self.vertices.len();
            self.sheet(part, 14, 3 * (sections.len() - 1) as u32, |u, v| {
                let (x, y) = strip(sections, v, u);
                point(x, y, 0.0)
            });
            // 悬空的细梢跟着最后一段鳍根，不能把后缘当成新的固定点。
            for v in &mut self.vertices[start..] {
                let [x, y, _] = v.pos;
                let [top, bottom, _] = form.profile(x.min(0.90));
                v.lift = if part == DORSAL {
                    (y - top).max(0.0)
                } else {
                    (y - bottom).min(0.0)
                };
                v.uv[0] = (v.lift.abs() / (0.076 + 0.17 * smooth(0.42, 0.93, x))).min(1.0);
            }
        }

        // 胸鳍有弧面，鳃下贴身，越过腹线后向两侧打开。
        #[rustfmt::skip]
        let fan = [
            [502, 294, 318], [519, 286, 342], [536, 281, 376], [565, 288, 398],
            [592, 294, 407], [629, 284, 412], [661, 287, 412], [689, 301, 403],
            [708, 323, 390], [718, 340, 371],
        ];
        // 两根腹鳍各有独立的红色鳍膜，后面一片的根部更宽。
        #[rustfmt::skip]
        let front = [
            [588, 243, 273], [620, 240, 268], [660, 235, 268], [710, 235, 264],
            [750, 237, 261], [790, 242, 266], [830, 255, 277], [866, 269, 290],
            [892, 276, 296], [914, 280, 298],
        ];
        #[rustfmt::skip]
        let rear = [
            [588, 249, 281], [620, 250, 299], [660, 250, 303], [710, 254, 287],
            [750, 263, 289], [790, 275, 300], [830, 293, 317], [866, 311, 334],
            [892, 320, 342], [914, 324, 344],
        ];
        for (side, fin) in [(1.0, rear), (-1.0, front)] {
            self.sheet(PECTORAL, 27, 12, |u, v| {
                let (y, x) = strip(&fan, u, v);
                let cup = 0.013 * (PI * v).sin() * (PI * u).sin();
                point(x, y, 0.062 + 0.058 * u + cup) * vec3(1.0, 1.0, side)
            });
            self.sheet(PELVIC, 36, 5, |u, v| {
                let (y, x) = strip(&fin, u, v);
                // 原图朝左，后面一片位于远侧，投影时保留两片实际的前后距离。
                point(x, y, -side * (0.010 + 0.014 * u)) * vec3(1.0, 1.0, -1.0)
            });
        }
    }

    fn add_body(&mut self, form: &Form) {
        const RINGS: u32 = 112;
        const SEGMENTS: u32 = 72;
        let end = form.profile[form.profile.len() - 1][0];
        self.grid(RINGS, SEGMENTS, |i, j| {
            // 吻端曲率大，取样更密。
            let s = end * i.powf(1.7);
            let a = (j * 2.0 - 1.0) * PI;
            // 吻端截面很小，取样范围放宽一些，免得法线抖动、高光碎裂。
            let e = 1e-3 + 3e-3 * (1.0 - smooth(0.0, 0.03, s));
            let (s0, s1) = ((s - e).max(0.0), (s + e).min(end));
            let ring = s.max(5e-3);
            let around = form.body(ring, a + 0.03) - form.body(ring, a - 0.03);
            let n = around
                .cross(form.body(s1, a) - form.body(s0, a))
                .normalize_or(Vec3::NEG_X);
            // 截面退化成一点的吻端直接朝前。
            let n = if s < 1e-4 { Vec3::NEG_X } else { n };
            Vertex {
                tex: [0.0; 2],
                pos: form.body(s, a).into(),
                normal: n.into(),
                uv: [s, a],
                part: BODY,
                lift: 0.0,
            }
        });
    }

    /// 半个眼球，露在外面的一面朝 out。
    fn add_eye(&mut self, center: Vec3, out: Vec3, radius: f32) {
        let out = out.normalize();
        let (t1, t2) = out.any_orthonormal_pair();
        // 从鱼的两侧看，虹膜纹理的上边都朝向头顶。
        let back = Vec3::Y.cross(out).normalize() * out.z.signum();
        let down = back.cross(out) * out.z.signum();
        self.grid(12, 20, |i, j| {
            let (sin, cos) = (i * PI * 0.62).sin_cos();
            let (sj, cj) = (j * TAU).sin_cos();
            let n = out * cos + (t1 * cj + t2 * sj) * sin;
            Vertex {
                tex: [0.0; 2],
                pos: (center + n * radius).into(),
                normal: n.into(),
                uv: [n.dot(back), n.dot(down)],
                part: EYE,
                lift: 0.0,
            }
        });
    }

    /// 绕 axis 旋转而成的凸起：at 给出 (沿轴多远, 半径)。
    fn lathe(&mut self, part: f32, root: Vec3, axis: Vec3, at: impl Fn(f32) -> (f32, f32)) {
        let axis = axis.normalize();
        let (t1, t2) = axis.any_orthonormal_pair();
        self.grid(16, 28, |i, j| {
            let (sin, cos) = (j * TAU).sin_cos();
            let ring = t1 * cos + t2 * sin;
            let (d, r) = at(i);
            let ((d0, r0), (d1, r1)) = (at((i - 0.01).max(0.0)), at((i + 0.01).min(1.0)));
            let n = ring * (d1 - d0) - axis * (r1 - r0);
            Vertex {
                tex: [0.0; 2],
                pos: (root + axis * d + ring * r).into(),
                normal: n.normalize_or(axis).into(),
                uv: [cos * (1.48 - 0.36 * i), sin * (1.48 - 0.36 * i)],
                part,
                lift: 0.0,
            }
        });
    }

    /// 嘴角的立体须。根部随下颌走，末端沿参考曲线伸向两侧。
    fn add_barbel(&mut self, form: &Form, side: f32, p: [f32; 10]) {
        let mut root = form.point(p[0], p[1], 0.0);
        for _ in 0..5 {
            let z = form.body(root.x, form.level(root.x, root.y)).z;
            root = form.point(p[0], p[1], z);
        }
        let [_, bottom, _] = form.profile(root.x);
        let attach = (bottom + 0.006 - root.y).max(0.0);
        let lift = form.jawed(root);
        let reach = ((p[6] - p[0]).hypot(p[7] - p[1]) / form.source[2]).min(0.16);
        let curve = |t: f32| {
            let u = 1.0 - t;
            let sample = |i| {
                p[i] * u * u * u
                    + 3.0 * p[i + 2] * u * u * t
                    + 3.0 * p[i + 4] * u * t * t
                    + p[i + 6] * t * t * t
            };
            let depth = root.z * (0.72 + 0.28 * smooth(0.0, 0.32, t)) + 0.48 * reach * t;
            form.point(sample(0), sample(1), depth) * vec3(1.0, 1.0, side)
                + Vec3::Y * attach * (1.0 - smooth(0.0, 0.38, t))
        };
        self.grid(24, 10, |i, j| {
            let tangent = (curve(i + 0.01) - curve(i - 0.01)).normalize();
            let a = tangent.cross(Vec3::Z).normalize();
            let b = tangent.cross(a);
            let (sin, cos) = (j * TAU).sin_cos();
            let n = a * cos + b * sin;
            let r = 0.0038 * (1.0 - 0.86 * i) + 0.0016 * (-9.0 * i).exp();
            Vertex {
                tex: [(p[8] + 128.0 * i) / form.size[0], p[9] / form.size[1]],
                pos: (curve(i) + n * r).into(),
                normal: n.into(),
                uv: [i, j],
                part: BARBEL,
                lift,
            }
        });
    }
    fn sheet(&mut self, part: f32, rows: u32, cols: u32, f: impl Fn(f32, f32) -> Vec3) {
        self.grid(rows, cols, |u, v| {
            let e = 1e-2;
            let du = f((u + e).min(1.0), v) - f((u - e).max(0.0), v);
            let dv = f(u, (v + e).min(1.0)) - f(u, (v - e).max(0.0));
            let n = du.cross(dv).normalize_or(Vec3::Z);
            Vertex {
                tex: [0.0; 2],
                pos: f(u, v).into(),
                normal: n.into(),
                uv: [u, v],
                part,
                lift: match part {
                    DORSAL | ANAL => (f(u, v) - f(0.0, v)).y,
                    _ => 0.0,
                },
            }
        });
    }

    fn grid(&mut self, rows: u32, cols: u32, f: impl Fn(f32, f32) -> Vertex) {
        let base = self.vertices.len() as u32;
        for i in 0..=rows {
            for j in 0..=cols {
                self.vertices
                    .push(f(i as f32 / rows as f32, j as f32 / cols as f32));
            }
        }
        for i in 0..rows {
            for j in 0..cols {
                let a = base + i * (cols + 1) + j;
                let b = a + cols + 1;
                for mut t in [[a, a + 1, b], [a + 1, b + 1, b]] {
                    let v = t.map(|i| self.vertices[i as usize]);
                    let p = v.map(|v| Vec3::from(v.pos));
                    let face = (p[1] - p[0]).cross(p[2] - p[0]);
                    let normal: Vec3 = v.iter().map(|v| Vec3::from(v.normal)).sum();
                    // 网格两端收成一点，那里的三角形没有面积。
                    if face.length() < 1e-9 {
                        continue;
                    }
                    // 统一让正面朝外，渲染时才能剔除背面。
                    if face.dot(normal) < 0.0 {
                        t.swap(1, 2);
                    }
                    self.indices.extend(t);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_is_well_formed() {
        for (shape, ..) in Variety::ALL {
            let m = Mesh::new(shape);
            assert!(m.opaque > 0 && (m.opaque as usize) < m.indices.len());
            assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
            for v in &m.vertices {
                let n = Vec3::from(v.normal);
                assert!(
                    Vec3::from(v.pos).is_finite() && (n.length() - 1.0).abs() < 1e-3,
                    "{shape:?} {v:?}"
                );
                assert!(
                    v.tex.iter().all(|u| (0.0..=1.0).contains(u)),
                    "{shape:?} {v:?}"
                );
                assert!((-0.05..1.65).contains(&v.pos[0]), "{shape:?} {v:?}");
            }
        }
    }

    #[test]
    fn body_normals_point_outward() {
        for (shape, ..) in Variety::ALL {
            let form = shape.form();
            for v in Mesh::new(shape)
                .vertices
                .iter()
                .filter(|v| v.part == BODY && (0.02..1.0).contains(&v.uv[0]))
            {
                let [top, bottom, _] = form.profile(v.uv[0]);
                let radial = vec3(0.0, v.pos[1] - (top + bottom) * 0.5, v.pos[2]);
                let facing = radial.normalize().dot(Vec3::from(v.normal));
                assert!(facing > 0.0, "{shape:?} {v:?}");
            }
        }
    }

    #[test]
    fn faces_agree_with_normals() {
        for (shape, ..) in Variety::ALL {
            let m = Mesh::new(shape);
            for t in m.indices.chunks(3) {
                let v = [0, 1, 2].map(|i| m.vertices[t[i] as usize]);
                let p = v.map(|v| Vec3::from(v.pos));
                let normal: Vec3 = v.iter().map(|v| Vec3::from(v.normal)).sum();
                let face = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(face.dot(normal) >= 0.0, "{shape:?} {v:?}");
            }
        }
    }

    #[test]
    fn mesh_is_symmetric() {
        for (shape, ..) in Variety::ALL {
            let z: f32 = Mesh::new(shape).vertices.iter().map(|v| v.pos[2]).sum();
            assert!(z.abs() < 2e-2, "{shape:?} {z}");
        }
    }

    /// 单片的鳍摊在一个平面里，不会自己折叠起来。
    #[test]
    fn fins_do_not_fold() {
        for (shape, ..) in Variety::ALL {
            let m = Mesh::new(shape);
            for part in [DORSAL, ANAL, TAIL] {
                if part == TAIL && shape.form().twin {
                    continue;
                }
                let fin = m.vertices.iter().filter(|v| v.part == part);
                // 根部埋在身体里，梢端可能收成一点。
                let fin = fin.filter(|v| v.uv[0] > 0.1 && v.uv[0] < 0.95);
                let z: Vec<_> = fin.map(|v| v.normal[2]).collect();
                let turned = z.iter().filter(|n| **n < 0.0).count();
                let folded = turned.min(z.len() - turned);
                // 圆角收尾的最后一根鳍条可以略微回卷。
                assert!(
                    folded * 15 <= z.len(),
                    "{shape:?} {part}: {folded}/{}",
                    z.len()
                );
            }
        }
    }

    /// 双尾从中缝向两侧铺开，外缘不能再卷回尾柄的中线。
    #[test]
    fn twin_tails_open_outwards() {
        for shape in [Variety::Panda, Variety::Goosehead, Variety::Pearl] {
            let mesh = Mesh::new(shape);
            for side in [-1.0, 1.0] {
                let tail: Vec<_> = mesh
                    .vertices
                    .iter()
                    .filter(|v| v.part == TAIL && v.pos[2] * side > 0.0)
                    .collect();
                assert!(
                    tail.iter()
                        .any(|v| v.pos[2].abs() > 0.75 * shape.form().split),
                    "{shape:?} {side}"
                );
                for pair in tail.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if a.uv[0] == b.uv[0] {
                        let outward = (b.uv[1] - a.uv[1]) * (b.pos[2] - a.pos[2]) * side;
                        assert!(outward >= -1e-6, "{shape:?} at {:?}", a.uv);
                    }
                }
            }
        }
    }

    /// 眼睛和嘴的位置换算之后仍在头上。
    #[test]
    fn eyes_sit_on_the_head() {
        for (shape, ..) in Variety::ALL {
            let form = shape.form();
            let eye = form.eye();
            let [k, level, ..] = form.head;
            assert!((eye.y - level - 0.026 / k).abs() < 3e-3, "{shape:?} {eye}");
            assert!(eye.z > 0.02, "{shape:?} {eye}");
        }
    }
}
