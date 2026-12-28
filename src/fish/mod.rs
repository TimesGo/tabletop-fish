//! 鱼本身：形体、姿态和游动。这里不涉及窗口和显卡。

mod action;
mod blend;
mod bubbles;
mod director;
mod form;
mod gesture;
pub mod mesh;
mod motion;
mod plates;
#[cfg(test)]
mod qa;
mod react;
mod ripples;
mod spine;

pub use action::{Action, Pace, Routine};
pub use bubbles::{BubbleView, MAX_BUBBLES};
pub use form::{Form, Shape};
pub use gesture::{Intent, Press, Touch};
pub use motion::{Area, Fish, LENGTH, Roam, TILT, TILT_TOP, nearest};
pub use ripples::{MAX_RIPPLES, RippleView};
pub use spine::{SPINE_LENGTH, SPINE_POINTS, spine};

/// 从哪个角度看鱼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// 观侧：像看鱼缸，鱼左右来回游。
    Side,
    /// 观背：像从池边往下看，鱼可以朝任何方向游。
    Top,
}

/// 鱼的品种。编号与 fish.wgsl 一致，`Asagi` 及以前是锦鲤的花色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variety {
    Kohaku,
    Tancho,
    Sanke,
    Showa,
    Utsuri,
    Ogon,
    Asagi,
    Panda,
    Goosehead,
    Pearl,
    Sail,
    Paradise,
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

impl Variety {
    /// 全部品种：设置里的写法和菜单上的名字。
    pub const ALL: [(Self, &str, &str); 23] = [
        (Self::Kohaku, "kohaku", "红白"),
        (Self::Tancho, "tancho", "丹顶"),
        (Self::Sanke, "sanke", "大正三色"),
        (Self::Showa, "showa", "昭和三色"),
        (Self::Utsuri, "utsuri", "白写"),
        (Self::Ogon, "ogon", "山吹黄金"),
        (Self::Asagi, "asagi", "浅黄"),
        (Self::Panda, "panda", "熊猫蝶尾"),
        (Self::Goosehead, "goosehead", "鹅头红"),
        (Self::Pearl, "pearl", "五花珍珠"),
        (Self::Sail, "sail", "胭脂鱼"),
        (Self::Paradise, "paradise", "中国斗鱼"),
        (Self::Minnow, "minnow", "白云金丝"),
        (Self::Guppy, "guppy", "孔雀鱼"),
        (Self::Betta, "betta", "泰国斗鱼"),
        (Self::Swordtail, "swordtail", "红剑鱼"),
        (Self::Neon, "neon", "红绿灯"),
        (Self::Danio, "danio", "斑马鱼"),
        (Self::Rasbora, "rasbora", "三角灯"),
        (Self::TigerBarb, "tiger_barb", "虎皮鱼"),
        (Self::Angelfish, "angelfish", "神仙鱼"),
        (Self::Discus, "discus", "七彩神仙"),
        (Self::Cory, "cory", "熊猫鼠"),
    ];

    /// 菜单上的分组：组名和这一组有几种，顺序与 `ALL` 相同。
    pub const GROUPS: [(&str, usize); 4] =
        [("锦鲤", 7), ("金鱼", 3), ("原生鱼", 3), ("热带鱼", 10)];
}

/// 某一刻的姿态，渲染只需要这些。长度单位是体长（吻端到尾柄）。
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    /// 朝向。0 表示朝屏幕右侧，正值向屏幕深处转。
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    /// 身体波相位。
    pub phase: f32,
    /// 身体波幅度，1 为正常巡游。
    pub amplitude: f32,
    /// 转弯时整个身体的弯曲度（弧度/体长），正值向左弯。
    pub bend: f32,
    /// 胸鳍张开程度，0 贴身，1 完全张开。
    pub pectoral: f32,
    /// 镜头俯视的角度（弧度），0 为平视，π/2 为正上方。
    pub tilt: f32,
    pub variety: Variety,
    /// 胸鳍划水的相位和力度，两侧交替。
    pub row: [f32; 2],
    /// 长鳍收拢的程度，0 完全张开。
    pub furl: f32,
    /// 身体在竖直方向的弯曲度（弧度/体长），正值首尾上翘，负值首尾下垂。
    pub arch: f32,
    /// 头相对身体抬起的角度（弧度），正值抬头。只动前三分之一，身体不跟着转。
    pub nod: f32,
    /// 尾部相对头部扭转的角度（弧度），正方向与 `roll` 相同，由头到尾渐增。
    pub twist: f32,
    /// 嘴张开的程度，0 闭合，1 完全张开。
    pub mouth: f32,
    /// 鳃盖张开的程度，0..1。
    pub gill: f32,
    /// 背鳍、臀鳍、腹鳍和尾鳍额外撑开的程度，0 为平常的样子，1 为完全撑开。
    pub flare: f32,
    /// 鳞片反光增强的程度，0..1。
    pub gleam: f32,
    /// 光带相对体侧中央的位置，-1 靠近鳃盖，1 靠近尾柄。
    pub sweep: f32,
}

impl Pose {
    pub const STILL: Self = Self {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        phase: 0.0,
        amplitude: 0.0,
        bend: 0.0,
        pectoral: 0.5,
        tilt: TILT,
        variety: Variety::Kohaku,
        row: [0.0; 2],
        furl: 0.0,
        arch: 0.0,
        nod: 0.0,
        twist: 0.0,
        mouth: 0.0,
        gill: 0.0,
        flare: 0.0,
        gleam: 0.0,
        sweep: 0.0,
    };
}
