//! 各种鱼的体形。每个品种各有一副网格；同类鱼共享泳姿。

use super::Variety;
use glam::Vec3;

/// 体形。长度单位是体长，坐标与 mesh.rs 相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Koi,
    /// 蝶尾：眼睛向两侧凸出，双尾展开像蝴蝶。
    Butterfly,
    /// 鹅头红：没有背鳍，头顶长着肉瘤。
    Goosehead,
    /// 珍珠：身子滚圆，鳞片像嵌着半颗珍珠。
    Pearl,
    /// 胭脂鱼：背高腹平，背鳍像帆。
    Sail,
    /// 中国斗鱼：背鳍、臀鳍和尾鳍都拖着长梢。
    Paradise,
    /// 白云金丝：身子细长，眼睛大。
    Minnow,
    Guppy,
    Betta,
    Swordtail,
    Neon,
    Danio,
    Rasbora,
    TigerBarb,
    Angelfish,
    Discus,
    Cory,
}

/// 游动的性子。
#[derive(Clone, Copy, Debug)]
pub struct Gait {
    /// 个头，1 为锦鲤。
    pub size: f64,
    /// 游得多快、摆尾多勤、摆幅多大，1 为锦鲤。
    pub pace: f32,
    /// 停止发力后慢下来得多快。
    pub drag: f32,
    pub beat: f32,
    pub wave: f32,
    /// 身子从哪里往后才会弯。0 表示像锦鲤那样整条都软，圆身的鱼只有尾柄能弯。
    pub stiff: f32,
    /// 转弯时弯多少。
    pub supple: f32,
    /// 转身多快，以及转身和发力来得多迟。
    pub turn: f32,
    pub lag: f32,
    /// 摆尾时整个身子跟着左右晃多少（弧度）。
    pub sway: f32,
    /// 急转时身子最多侧倾多少（弧度）。锦鲤不限。
    pub lean: f32,
    /// 胸鳍划水的力度和每秒次数。0 表示像锦鲤那样只随身体轻摆。
    pub row: (f32, f32),
    /// 游动时把胸鳍收起来的程度。
    pub tuck: f32,
    /// 每次发力和滑行各持续多久（秒）。
    pub thrust: (f32, f32),
    pub glide: (f32, f32),
    /// 到了目的地停下来的概率，以及停多久（秒）。
    pub rest: (f32, f32, f32),
    /// 停下来时尾巴还摆多少，以及低头的角度。
    pub idle: f32,
    pub nose: f32,
    /// 喜欢待在哪一层：1 不挑，小于 1 偏底层，大于 1 偏上层。只影响观侧。
    pub level: f32,
    /// 受惊时先弯身蓄力多久（秒），再以几倍的力气冲出去。
    pub coil: f32,
    pub dash: f32,
    /// 蓄力时弯得多深。越深，头转得越晚，先弯身再转过去。
    pub whip: f32,
}

impl Gait {
    pub const KOI: Self = Self {
        size: 1.0,
        pace: 1.0,
        drag: 1.0,
        beat: 1.0,
        wave: 1.0,
        stiff: 0.0,
        supple: 1.0,
        turn: 1.0,
        lag: 1.0,
        sway: 0.0,
        lean: 0.45,
        row: (0.0, 1.0),
        tuck: 0.0,
        thrust: (1.6, 4.0),
        glide: (0.7, 2.0),
        rest: (0.25, 3.0, 8.0),
        idle: 0.0,
        nose: 0.0,
        level: 1.0,
        coil: 0.0,
        dash: 1.0,
        whip: 2.6,
    };
    /// 金鱼：身子圆、尾巴大，靠尾柄左右扭，整个身子跟着晃。
    const GOLDFISH: Self = Self {
        size: 0.84,
        pace: 0.66,
        beat: 1.15,
        wave: 0.95,
        stiff: 0.55,
        supple: 0.62,
        turn: 0.72,
        lag: 1.1,
        sway: 0.10,
        row: (0.75, 1.3),
        thrust: (1.1, 2.4),
        glide: (0.6, 1.3),
        rest: (0.42, 1.8, 4.2),
        idle: 0.30,
        coil: 0.17,
        dash: 1.6,
        ..Self::KOI
    };
}

/// 做动作的性子：幅度和节奏，与平常游得多快无关。
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    /// 抬头、低头和弓身的幅度，1 为锦鲤。圆身的鱼弯不了那么多。
    pub reach: f32,
    /// 动作的快慢，1 为锦鲤。
    pub tempo: f32,
    /// 上浮和下沉的幅度，1 为锦鲤。
    pub rise: f32,
    /// 闪鳞时侧倾多少，以及任何时候侧倾的上限（弧度）。
    pub tilt: f32,
    pub upright: f32,
    /// 展鳍时撑开多少，0..1。
    pub flare: f32,
    /// 展鳍时一顿一顿的程度，0 为一直绷着。
    pub snap: f32,
    /// 大扇形单尾，侧身时张开，打盹时收紧。
    pub fan_tail: bool,
    /// 盘旋的半径（体长）。
    pub orbit: f32,
}

/// 渲染需要的体形数据。
#[derive(Clone, Copy, Debug)]
pub struct Form {
    /// 身体轮廓：位置、背缘高度、腹缘高度、半宽。
    pub profile: &'static [[f32; 4]],
    /// 头部活动范围（口、鳃盖）和眼位的换算：
    /// 缩放（越小头越大）、高低，以及口裂的高度和倾斜。
    pub head: [f32; 4],
    /// 胸鳍根部（右侧）。着色器绕这里转动胸鳍。
    pub pectoral: Vec3,
    /// 尾鳍分成左右两片。
    pub twin: bool,
    /// 鳍有多软，长鳍会随水飘动。
    pub soft: f32,
    /// 从背上看时单片尾鳍侧转多少（弧度），免得只剩一条线。
    pub fan: f32,
    /// 头顶肉瘤的厚度。
    pub crown: f32,
    /// 小图边长，要容得下完全伸直的鱼和尾鳍。
    pub extent: f64,
    /// 鱼的中段在重心之后多远。小图以中段为中心，四周留白最少。
    pub middle: f32,
    /// 原图的吻端横坐标、游动中线和体长，单位为像素。
    pub source: [f32; 3],
    /// 标定侧面时的相机俯角。
    pub angle: f32,
    /// 图集尺寸和背中线起点（像素）。
    pub size: [f32; 2],
    pub skin: [i16; 2],
    /// 从背中线到腹中线的半圈展开高度，单位为像素。
    pub arc: f32,
    /// 正视和俯视标定的单侧胸鳍、双尾展开宽度。
    pub span: f32,
    pub split: f32,
    pub iris: [i16; 2],
    pub radius: f32,
    /// 唇部相对原图轮廓的起伏。
    pub lip: f32,
    pub(super) fins: &'static [Fin],
    /// 胡须的四个贝塞尔控制点和须身取色起点（像素）。
    pub(super) whiskers: &'static [[i16; 10]],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Membrane {
    Tail,
    Dorsal,
    Anal,
    Chest,
    Pelvic,
    // 两片腹鳍在原图中各有自己的轮廓。
    Front,
    Rear,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Fin {
    pub part: Membrane,
    pub offset: [i16; 2],
    /// 按横坐标取截面 [x, 上边界, 下边界]，垂下的鳍按纵坐标取截面。
    pub vertical: bool,
    pub sections: &'static [[i16; 3]],
}

impl Form {
    /// 凸眼金鱼从接近水平的角度看，两只眼睛不会错开。观背仍用同一机位。
    pub fn camera(&self, tilt: f32) -> f32 {
        let side = ((super::TILT_TOP - tilt) / (super::TILT_TOP - super::TILT)).clamp(0.0, 1.0);
        tilt + side * (self.angle - super::TILT)
    }

    pub fn separate_pelvics(&self) -> bool {
        self.fins.is_empty() || self.fins.iter().any(|fin| fin.part == Membrane::Rear)
    }
}

impl Variety {
    pub fn shape(self) -> Shape {
        match self {
            Self::Panda => Shape::Butterfly,
            Self::Goosehead => Shape::Goosehead,
            Self::Pearl => Shape::Pearl,
            Self::Sail => Shape::Sail,
            Self::Paradise => Shape::Paradise,
            Self::Minnow => Shape::Minnow,
            Self::Guppy => Shape::Guppy,
            Self::Betta => Shape::Betta,
            Self::Swordtail => Shape::Swordtail,
            Self::Neon => Shape::Neon,
            Self::Danio => Shape::Danio,
            Self::Rasbora => Shape::Rasbora,
            Self::TigerBarb => Shape::TigerBarb,
            Self::Angelfish => Shape::Angelfish,
            Self::Discus => Shape::Discus,
            Self::Cory => Shape::Cory,
            Self::Kohaku
            | Self::Tancho
            | Self::Sanke
            | Self::Showa
            | Self::Utsuri
            | Self::Ogon
            | Self::Asagi => Shape::Koi,
        }
    }
}

impl Shape {
    pub fn gait(self) -> Gait {
        let goldfish = Gait::GOLDFISH;
        // 小型群游鱼：短促发力，滑行间歇仍轻轻摆尾。
        let small = Gait {
            size: 0.74,
            pace: 2.60,
            drag: 2.2,
            beat: 2.10,
            wave: 0.58,
            stiff: 0.40,
            supple: 0.85,
            turn: 2.4,
            lag: 0.35,
            row: (0.80, 3.2),
            tuck: 1.0,
            thrust: (0.30, 0.60),
            glide: (0.45, 1.0),
            rest: (0.22, 0.5, 1.5),
            idle: 0.40,
            level: 1.5,
            coil: 0.06,
            dash: 0.95,
            ..Gait::KOI
        };
        match self {
            Self::Koi => Gait::KOI,
            // 大尾巴兜水，身子先转过去，尾巴慢慢跟上。
            Self::Butterfly => Gait {
                size: 0.80,
                pace: 0.62,
                beat: 0.95,
                wave: 0.80,
                turn: 0.62,
                sway: 0.08,
                dash: 1.9,
                glide: (0.8, 1.7),
                ..goldfish
            },
            Self::Goosehead => Gait {
                pace: 0.70,
                beat: 1.20,
                // 头和前半身是直的，只有后半截弯。
                stiff: 0.68,
                supple: 0.58,
                turn: 0.72,
                sway: 0.085,
                lean: 0.26,
                coil: 0.21,
                whip: 4.4,
                dash: 2.4,
                ..goldfish
            },
            // 尾巴忙个不停，身子挪得慢。
            Self::Pearl => Gait {
                size: 0.72,
                pace: 0.58,
                beat: 1.55,
                wave: 0.90,
                stiff: 0.82,
                supple: 0.50,
                turn: 0.50,
                lag: 1.3,
                sway: 0.09,
                row: (1.0, 2.4),
                dash: 1.5,
                ..goldfish
            },
            // 沉稳，贴着底层巡游，停下来就低头探一探。
            Self::Sail => Gait {
                size: 0.88,
                pace: 0.80,
                beat: 0.90,
                wave: 0.90,
                stiff: 0.30,
                supple: 0.80,
                turn: 0.70,
                lag: 1.0,
                row: (0.55, 0.9),
                thrust: (1.4, 3.0),
                glide: (1.4, 3.0),
                rest: (0.45, 2.0, 5.0),
                idle: 0.22,
                nose: -0.20,
                level: 0.45,
                coil: 0.14,
                dash: 2.0,
                ..Gait::KOI
            },
            // 平时身子挺直，靠一对胸鳍划着走，动不动停下来打量，再突然一窜。
            Self::Paradise => Gait {
                size: 0.84,
                pace: 1.05,
                drag: 1.5,
                beat: 1.25,
                wave: 0.62,
                stiff: 0.45,
                supple: 0.72,
                turn: 1.55,
                lag: 0.55,
                row: (1.0, 2.6),
                thrust: (0.5, 1.1),
                glide: (1.3, 2.8),
                rest: (0.60, 1.2, 3.2),
                idle: 0.24,
                coil: 0.10,
                dash: 1.25,
                ..Gait::KOI
            },
            Self::Minnow => small,
            // 大扇尾阻力大，在上层碎步游，停下也在摆尾。
            Self::Guppy => Gait {
                size: 0.68,
                pace: 1.55,
                beat: 1.6,
                wave: 0.70,
                turn: 1.7,
                lag: 0.55,
                thrust: (0.5, 1.1),
                rest: (0.38, 0.8, 2.2),
                level: 1.85,
                ..small
            },
            // 半月斗鱼靠胸鳍悬停，受惊时收住长鳍再冲出去。
            Self::Betta => Gait {
                size: 0.75,
                pace: 0.85,
                drag: 1.6,
                wave: 0.57,
                stiff: 0.48,
                supple: 0.75,
                turn: 1.15,
                lag: 0.8,
                row: (1.0, 2.3),
                thrust: (0.8, 1.5),
                glide: (0.8, 1.6),
                rest: (0.62, 1.8, 4.5),
                idle: 0.25,
                level: 1.55,
                coil: 0.13,
                dash: 1.5,
                ..Gait::KOI
            },
            Self::Swordtail => Gait {
                size: 0.82,
                pace: 1.35,
                beat: 1.32,
                wave: 0.72,
                stiff: 0.28,
                turn: 1.25,
                row: (0.60, 1.9),
                thrust: (1.1, 2.5),
                level: 1.25,
                idle: 0.23,
                ..Gait::KOI
            },
            Self::Neon => Gait {
                size: 0.66,
                pace: 2.0,
                beat: 1.9,
                turn: 2.15,
                level: 0.88,
                rest: (0.34, 0.7, 2.0),
                ..small
            },
            Self::Danio => Gait {
                size: 0.72,
                pace: 2.48,
                beat: 2.25,
                stiff: 0.30,
                thrust: (0.45, 0.95),
                rest: (0.12, 0.5, 1.0),
                level: 1.8,
                ..small
            },
            Self::Rasbora => Gait {
                size: 0.71,
                pace: 1.85,
                beat: 1.72,
                turn: 1.75,
                glide: (0.7, 1.4),
                level: 1.05,
                ..small
            },
            Self::TigerBarb => Gait {
                size: 0.76,
                pace: 1.95,
                beat: 1.62,
                wave: 0.78,
                turn: 2.0,
                thrust: (0.55, 1.2),
                nose: -0.13,
                level: 0.9,
                ..small
            },
            // 高而侧扁的身子保持直立，胸鳍划水，尾柄小幅修正方向。
            Self::Angelfish | Self::Discus => Gait {
                size: 0.80,
                pace: if self == Self::Angelfish { 0.78 } else { 0.65 },
                beat: 0.87,
                wave: 0.50,
                stiff: 0.70,
                supple: 0.52,
                turn: if self == Self::Angelfish { 0.82 } else { 0.64 },
                lag: 1.1,
                lean: 0.24,
                row: (0.95, 1.8),
                thrust: (1.3, 2.7),
                glide: (1.1, 2.1),
                rest: (0.46, 1.6, 4.0),
                idle: 0.18,
                coil: 0.14,
                dash: 1.65,
                ..Gait::KOI
            },
            // 鼠鱼在底层短游，停下来低头翻找。
            Self::Cory => Gait {
                size: 0.74,
                pace: 1.25,
                drag: 1.85,
                beat: 1.45,
                stiff: 0.46,
                turn: 1.3,
                row: (0.7, 1.5),
                thrust: (0.65, 1.5),
                glide: (0.55, 1.3),
                rest: (0.55, 1.1, 3.0),
                idle: 0.16,
                nose: -0.22,
                level: 0.34,
                coil: 0.10,
                dash: 1.8,
                ..Gait::KOI
            },
        }
    }

    pub fn manner(self) -> Manner {
        // 弧度大而柔，破水有气势。
        let koi = Manner {
            reach: 1.0,
            tempo: 1.0,
            rise: 1.0,
            tilt: 0.86,
            upright: 1.0,
            flare: 0.80,
            snap: 0.0,
            fan_tail: false,
            orbit: 0.75,
        };
        // 滚圆的身子稳稳当当，倾过头就翻肚了。
        let goldfish = Manner {
            reach: 0.70,
            tempo: 0.82,
            rise: 0.70,
            tilt: 0.44,
            upright: 0.54,
            flare: 0.70,
            orbit: 0.58,
            ..koi
        };
        match self {
            Self::Koi => koi,
            Self::Butterfly => Manner {
                tempo: 0.76,
                tilt: 0.46,
                flare: 0.88,
                ..goldfish
            },
            Self::Goosehead => goldfish,
            Self::Pearl => Manner {
                reach: 0.58,
                tempo: 0.88,
                rise: 0.60,
                tilt: 0.36,
                flare: 0.62,
                orbit: 0.48,
                ..goldfish
            },
            Self::Sail => Manner {
                reach: 0.80,
                tempo: 0.80,
                rise: 0.80,
                tilt: 0.68,
                flare: 0.92,
                snap: 0.1,
                orbit: 0.85,
                ..koi
            },
            // 鳍绷满了再一抖一抖地示威。
            Self::Paradise => Manner {
                reach: 0.85,
                tempo: 1.10,
                rise: 0.85,
                tilt: 0.68,
                flare: 1.0,
                snap: 1.0,
                orbit: 0.52,
                ..koi
            },
            Self::Minnow | Self::Neon | Self::Danio | Self::Rasbora | Self::TigerBarb => Manner {
                reach: 0.62,
                tempo: match self {
                    Self::Neon => 1.40,
                    Self::Rasbora => 1.24,
                    Self::TigerBarb => 1.32,
                    _ => 1.55,
                },
                rise: 0.65,
                tilt: 0.66,
                flare: 0.66,
                snap: 0.3,
                orbit: 0.50,
                ..koi
            },
            Self::Guppy => Manner {
                reach: 0.75,
                tempo: 1.22,
                rise: 0.78,
                tilt: 0.65,
                flare: 0.92,
                snap: 0.5,
                fan_tail: true,
                orbit: 0.56,
                ..koi
            },
            Self::Betta => Manner {
                reach: 0.84,
                tempo: 0.94,
                tilt: 0.68,
                flare: 1.0,
                snap: 0.85,
                fan_tail: true,
                orbit: 0.60,
                ..koi
            },
            Self::Swordtail => Manner {
                tempo: 1.18,
                tilt: 0.75,
                snap: 0.75,
                orbit: 0.87,
                ..koi
            },
            Self::Angelfish | Self::Discus => Manner {
                reach: 0.64,
                tempo: if self == Self::Angelfish { 0.88 } else { 0.80 },
                tilt: 0.55,
                upright: 0.63,
                flare: 0.78,
                orbit: 0.70,
                ..goldfish
            },
            Self::Cory => Manner {
                tempo: 1.08,
                rise: 0.76,
                tilt: 0.58,
                orbit: 0.59,
                ..koi
            },
        }
    }
}
