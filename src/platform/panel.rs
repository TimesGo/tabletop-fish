//! 自绘的小窗口：设置小鱼、关于、清理确认都用它。
//!
//! 外观自己画，控件仍是系统的按钮、滑块和文字，因此键盘操作和读屏软件照常可用。
//! 带预览的窗口分成几页：切换标签、点播动作、换预览模式在这里处理，改设置的按钮交给托盘。
//! 只能在创建它的线程（托盘线程）里使用。

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETSEL, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    ODS_DISABLED, ODS_FLAGS, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED, ODT_LISTBOX, SetWindowTheme,
    TBS_NOTICKS, TRACKBAR_CLASSW, WM_MOUSELEAVE,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture,
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_LBUTTON,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::fish::{Action, Intent, Routine, Touch, Variety};
use crate::settings::Favorite;
use crate::stage::{ACTION_THUMBS, Mode, Picture, Pictures, Show, Sizes, Stage, Status};

/// 滑块移动时发给本线程，wParam 是新的数值。
pub const WM_VALUE: u32 = WM_APP + 2;
/// 按钮被点击时发给本线程，wParam 是按钮编号。
pub const WM_BUTTON: u32 = WM_APP + 3;
/// 右上角的关闭按钮，按 Esc 效果相同。
pub const CLOSE: i32 = IDCANCEL.0;

/// 预览有了新画面，发给窗口自己。
const WM_PICTURE: u32 = WM_APP + 4;
/// 带缩略图的格子从这个编号开始，减去它就是缩略图的编号。
pub const CELL: i32 = 300;

const VALUE: i32 = 101;
const TRACK: i32 = 102;
const INPUT: i32 = 103;
pub const BOOK: i32 = 104;
pub const ACCEPT: i32 = IDOK.0;

/// 以下长度均为逻辑像素。
const PAD: i32 = 24;
/// 没有标签页的小窗口的标题栏。
const HEADER: i32 = 68;
const ICON: i32 = 36;
const BUTTON: i32 = 34;
/// 预览区的宽度，以及它与右侧内容的间距。各页相同。
const STAGE: i32 = 500;
const STAGE_GAP: i32 = 28;
/// 动作格子每行几个、间距。
const COLUMNS: i32 = 7;
const GAP: i32 = 8;
/// 下方区域小标题占的高度，含它与内容的间隔。
const SECTION: i32 = 28;
/// 开关、勾选框的尺寸。开关行向两侧各多出 `BLEED`，悬停底色有余地，内容仍与同栏对齐。
const SWITCH: (i32, i32) = (40, 20);
const CHECK_BOX: i32 = 16;
const BLEED: i32 = 8;
/// 分段控件的外框到按钮、按钮之间的距离。再近圆角会被按钮的方角盖住。
const SEGMENT: (i32, i32) = (3, 2);
/// 收藏列表的行高，以及外框到列表的距离。
const ROW: i32 = 34;
const FRAME: i32 = 4;
/// 下拉箭头和它右侧留白占的宽度。
const ARROW: i32 = 30;
/// 可用高度低于这个值才缩小字号，否则保持系统字号并滚动。
const LEAST: i32 = 320;
/// 开关圆点滑过去的时间。
const SLIDE: Duration = Duration::from_millis(120);
const SLIDE_TIMER: usize = 2;

/// 带标签页的窗口里随高度变化的尺寸。
struct Metrics {
    header: i32,
    tab: i32,
    /// 标签行到预览区，预览区到下方区域。
    gap: i32,
    stage: i32,
    /// 下方区域的高度和窗口底边。
    bottom: i32,
    end: i32,
    /// 鱼格子的高度、行距，以及格子里图下方占的高度（间隔、文字和下边距）。
    fish: i32,
    fish_gap: i32,
    fish_text: i32,
    /// 动作格子的高度和缩略图的高度。
    act: i32,
    thumb: i32,
    check: i32,
    card: i32,
    /// 收藏列表显示几行。
    rows: i32,
    /// 右栏里：两组之间、标题之下、普通两项之间、说明之前。
    block: i32,
    under: i32,
    near: i32,
    note: i32,
    switch: i32,
    /// 说明文字的字号。
    small: i32,
}

/// 总高 642，放得进 1080p@150% 的工作区。
const ROOMY: Metrics = Metrics {
    header: 56,
    tab: 34,
    gap: 10,
    stage: 304,
    bottom: 210,
    end: 18,
    fish: 66,
    fish_gap: 6,
    fish_text: 25,
    act: 78,
    thumb: 46,
    check: 32,
    card: 82,
    rows: 4,
    block: 12,
    under: 4,
    near: 6,
    note: 4,
    switch: 32,
    small: 13,
};

/// 总高 538，放得进 1366×768@125%。再矮就滚动。
const DENSE: Metrics = Metrics {
    header: 46,
    tab: 30,
    gap: 6,
    stage: 250,
    bottom: 188,
    end: 12,
    fish: 60,
    fish_gap: 4,
    fish_text: 23,
    act: 72,
    thumb: 40,
    check: 32,
    card: 72,
    rows: 3,
    block: 5,
    under: 1,
    near: 2,
    note: 1,
    switch: 30,
    small: 12,
};

/// 测试消息里离开预览区收不到通知时，过这么久收走光标（毫秒）。
const LINGER: u32 = 1000;
const ACTION_PAGE: usize = 1;
const INTERACT_PAGE: usize = 2;
const MINE_PAGE: usize = 4;
/// 滑块两端留给拇指的空间。
const END: f32 = 18.0;

// 滑块消息没有收进 windows 库。
const TBM_GETPOS: u32 = WM_USER;
const TBM_GETRANGEMIN: u32 = WM_USER + 1;
const TBM_GETRANGEMAX: u32 = WM_USER + 2;
const TBM_SETPOS: u32 = WM_USER + 5;
const TBM_SETRANGEMIN: u32 = WM_USER + 7;
const TBM_SETRANGEMAX: u32 = WM_USER + 8;
const TBM_SETPAGESIZE: u32 = WM_USER + 21;

/// 从上到下排列的内容。
pub enum Item<'a> {
    Text(&'a str),
    /// 小标题，与上文隔开。
    Heading(&'a str),
    /// 次要文字。
    Note(&'a str),
    /// 与上一个小标题同一行的百分比，右侧是一个按钮（编号，文字）。
    Value(i32, &'a str),
    /// 滑块：最小、最大和默认值。默认值处有标记，靠近时会吸附。
    Slider(i32, i32, i32),
    /// 一排按钮，最后一个是主要操作。
    Buttons(&'a [(i32, &'a str)]),
    /// 同上，但最后一个会删掉东西，不用醒目的主按钮样式。
    Danger(&'a [(i32, &'a str)]),
    /// 一排标签，每个对应下面的一个 `Page`。
    Tabs(&'a [(i32, &'a str)]),
    /// 标题栏右侧的菜单入口，或页内的下拉框。
    Menu(i32, &'a str),
    /// 预览下方区域的小标题。“桌面”页的第二个在右侧。
    Section(&'a str),
    /// 预览下方随状态更新的文字，以及它的补充说明。
    Summary(i32, &'a str),
    Foot(&'a str),
    /// 右栏里的名字，和随选择更新的次要文字。
    Lead(i32, &'a str),
    Detail(i32, &'a str),
    /// 右栏里并排的两个操作。
    Pair(&'a [(i32, &'a str)]),
    /// 预览下方的操作。
    Commands(&'a [(i32, &'a str)]),
    /// 接在上面后面的一个会删掉东西的操作。
    Risky(i32, &'a str),
    /// 收藏列表与下方的操作反馈。
    Favorites(i32, &'a str),
    /// 昵称编辑框与下方的校验提示。
    Name(&'a str, i32, &'a str),
    /// 左侧的预览区，各页共用。
    Stage,
    /// 从这里起是下一页。右栏排在预览右边，格子排在下方。
    Page,
    /// 几选一，平分一行。
    Choices(&'a [(i32, &'a str)]),
    /// 开关。
    Switch(i32, &'a str),
    /// 预览下方右侧的开关。
    Option(i32, &'a str),
    /// 预览下方的互动卡片：名字、说明和开关，整张都能点。
    Card(i32, &'a str, &'a str),
    /// 一组带品种缩略图的格子。
    Cells(&'a str, &'a [(i32, &'a str)]),
    /// 点播动作的格子，顺序同 `Action::ALL`。
    Actions(&'a str, &'a [(i32, &'a str)]),
    /// 各动作下方的勾选格。
    Checks(&'a [(i32, &'a str)]),
    /// “循环演示”开关。
    Loop(i32, &'a str),
    /// “随机播放预览”按钮。
    Random(i32, &'a str),
    Stop(i32, &'a str),
    /// 预览模式，固定在右栏底部，依次是“转着看”和“逗一逗”。
    Modes(&'a [(i32, &'a str)]),
}

/// 列表里正在用的那条的结尾，画的时候换成右侧的标记。
const CURRENT: &str = " · 当前";

type Color = [u8; 3];

#[derive(Clone, Copy, PartialEq)]
struct Theme {
    back: Color,
    text: Color,
    muted: Color,
    /// 不能用的控件。
    faint: Color,
    /// 次要按钮和卡片的底色。
    soft: Color,
    accent: Color,
    on_accent: Color,
    /// 按钮、列表和输入框的描边，较弱的卡片描边，预览区的描边，分割线。
    stroke: Color,
    card: Color,
    shore: Color,
    line: Color,
    /// 滑轨没走到的部分，关着的开关。
    track: Color,
    off: Color,
    warning: Color,
    danger: Color,
    /// 预览区水面到水底的颜色。
    water: [Color; 2],
    dark: bool,
    contrast: bool,
}

impl Theme {
    const LIGHT: Self = Self {
        back: [252, 251, 249],
        text: [32, 36, 42],
        muted: [82, 92, 103],
        faint: [128, 133, 142],
        soft: [238, 237, 233],
        accent: [208, 58, 26],
        on_accent: [255, 255, 255],
        stroke: [214, 212, 206],
        card: [223, 221, 216],
        shore: [194, 212, 216],
        line: [230, 227, 220],
        track: [121, 125, 132],
        off: [107, 114, 128],
        warning: [180, 83, 9],
        danger: [180, 35, 24],
        water: [[226, 238, 240], [196, 217, 222]],
        dark: false,
        contrast: false,
    };
    const DARK: Self = Self {
        back: [34, 37, 43],
        text: [243, 241, 238],
        muted: [166, 172, 180],
        faint: [133, 139, 151],
        soft: [58, 62, 70],
        accent: [240, 104, 72],
        on_accent: [28, 14, 10],
        stroke: [78, 83, 93],
        card: [72, 78, 88],
        shore: [69, 88, 100],
        line: [52, 56, 65],
        track: [146, 153, 163],
        off: [154, 161, 172],
        warning: [251, 191, 36],
        danger: [255, 138, 128],
        water: [[42, 62, 72], [24, 38, 46]],
        dark: true,
        contrast: false,
    };

    /// 跟随系统：高对比度优先，其次是应用的浅色或深色。
    fn system() -> Self {
        // 检查外观时用环境变量指定。
        match std::env::var("FISH_THEME").as_deref() {
            Ok("light") => return Self::LIGHT,
            Ok("dark") => return Self::DARK,
            _ => {}
        }
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let mut light = 1u32;
        let mut size = 4;
        unsafe {
            let known = SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                Default::default(),
            );
            if known.is_ok() && contrast.dwFlags.contains(HCF_HIGHCONTRASTON) {
                let color = |i| {
                    let c = GetSysColor(i);
                    [c as u8, (c >> 8) as u8, (c >> 16) as u8]
                };
                let (back, text) = (color(COLOR_WINDOW), color(COLOR_WINDOWTEXT));
                return Self {
                    back,
                    text,
                    muted: text,
                    faint: color(COLOR_GRAYTEXT),
                    soft: back,
                    accent: color(COLOR_HIGHLIGHT),
                    on_accent: color(COLOR_HIGHLIGHTTEXT),
                    stroke: text,
                    card: text,
                    shore: text,
                    line: text,
                    track: text,
                    off: text,
                    warning: text,
                    danger: text,
                    water: [back; 2],
                    dark: false,
                    contrast: true,
                };
            }
            // 读不到时按浅色处理。
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut light).cast()),
                Some(&mut size),
            );
        }
        if light == 0 { Self::DARK } else { Self::LIGHT }
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

fn colorref([r, g, b]: Color) -> COLORREF {
    COLORREF(u32::from_le_bytes([r, g, b, 0]))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Title,
    Text,
    Heading,
    Note,
    Value,
    Track,
    /// 标题栏里的菜单入口，或与上一项同一行、靠右的按钮。
    Beside,
    Drop,
    Summary,
    Foot,
    Lead,
    Detail,
    Pair,
    Command,
    List,
    Feedback,
    Input,
    Button,
    Close,
    Tab,
    Stage,
    Mode,
    Choice,
    Switch,
    Option,
    Card,
    Loop,
    Random,
    Stop,
    Group,
    Cell,
    Act,
    Check,
}

impl Kind {
    /// 是不是自绘的按钮。
    fn pressable(self) -> bool {
        use Kind::*;
        self.toggles()
            || matches!(
                self,
                Beside
                    | Drop
                    | Pair
                    | Command
                    | Button
                    | Close
                    | Tab
                    | Mode
                    | Choice
                    | Random
                    | Stop
                    | Cell
                    | Act
                    | Check
            )
    }

    /// 右侧画着开关。
    fn toggles(self) -> bool {
        matches!(self, Self::Switch | Self::Option | Self::Card | Self::Loop)
    }

    /// 几选一，画在同一个外框里。
    fn segment(self) -> bool {
        matches!(self, Self::Choice | Self::Mode)
    }
}

struct Control {
    hwnd: HWND,
    kind: Kind,
    /// 属于哪一页，None 表示各页都有。
    page: Option<usize>,
    /// 同一页同一类里的第几个。
    index: usize,
    /// 画在控件上的字。按钮给读屏软件的名字还要带上状态。
    caption: String,
    /// 卡片里的说明。
    detail: String,
    /// 会删掉东西的操作。
    danger: bool,
    /// 开关上次画成的状态，变了才播放滑动。
    was: Cell<bool>,
}

/// 控件之外由窗口自己画的线和框，位置随内容滚动。
struct Decor {
    page: Option<usize>,
    /// 左、上、宽、高。
    at: [i32; 4],
    shape: Shape,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Line,
    /// 分段控件的底槽。
    Segment,
    /// 列表或输入框的外框。
    Field,
}

struct Fonts {
    text: HFONT,
    note: HFONT,
    tiny: HFONT,
    heading: HFONT,
    lead: HFONT,
    title: HFONT,
    value: HFONT,
}

impl Fonts {
    /// small 是说明文字的字号。
    fn new(dpi: u32, small: i32) -> Self {
        let font = |face: &str, size: i32, weight: u32| {
            let mut f = LOGFONTW {
                lfHeight: -(size * dpi as i32) / 96,
                lfWeight: weight as i32,
                lfQuality: CLEARTYPE_QUALITY,
                lfCharSet: DEFAULT_CHARSET,
                ..Default::default()
            };
            for (to, c) in f.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                *to = c;
            }
            unsafe { CreateFontIndirectW(&f) }
        };
        Self {
            text: font("Microsoft YaHei UI", 14, FW_NORMAL.0),
            note: font("Microsoft YaHei UI", small, FW_NORMAL.0),
            tiny: font("Microsoft YaHei UI", 12, FW_NORMAL.0),
            heading: font("Microsoft YaHei UI", 14, FW_BOLD.0),
            lead: font("Microsoft YaHei UI", 16, FW_BOLD.0),
            title: font("Microsoft YaHei UI", 17, FW_BOLD.0),
            value: font("Segoe UI Semibold", 24, FW_NORMAL.0),
        }
    }

    fn of(&self, kind: Kind) -> HFONT {
        match kind {
            Kind::Title => self.title,
            Kind::Note | Kind::Foot | Kind::Detail | Kind::Check | Kind::Feedback | Kind::Cell => {
                self.note
            }
            // 标签按加粗时的宽度排，选中后不会挤动旁边的。
            Kind::Group | Kind::Heading | Kind::Tab | Kind::Card => self.heading,
            Kind::Lead => self.lead,
            Kind::Value => self.value,
            _ => self.text,
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [
            self.text,
            self.note,
            self.tiny,
            self.heading,
            self.lead,
            self.title,
            self.value,
        ] {
            let _ = unsafe { DeleteObject(f.into()) };
        }
    }
}

/// 窗口自己的数据，随窗口一起释放。
struct State {
    width: i32,
    /// 排版用的缩放比例。工作区太小时比系统的小。
    dpi: Cell<u32>,
    /// 放不下标准布局，改用紧凑的。
    dense: Cell<bool>,
    /// 窗口最多多高，内容更高时滚动。
    limit: Cell<i32>,
    /// 内容全高、窗口高、已经滚过的距离，以及不滚动的标题栏有多高。
    full: Cell<i32>,
    view: Cell<i32>,
    scroll: Cell<i32>,
    edge: Cell<i32>,
    /// 拖动滚动条时，光标与滑块上端的距离。
    pull: Cell<Option<i32>>,
    /// 没有滚动时各控件的位置，以及是否固定在标题栏里。
    places: RefCell<Vec<Place>>,
    decor: RefCell<Vec<Decor>>,
    theme: Cell<Theme>,
    back: Cell<HBRUSH>,
    /// 正在滑动的开关。
    slides: RefCell<Vec<(HWND, Instant)>>,
    /// 设置没能写入。
    unsaved: Cell<bool>,
    /// 反馈文字是不是在报错。
    alarm: Cell<bool>,
    fonts: RefCell<Fonts>,
    controls: RefCell<Vec<Control>>,
    /// 当前页。
    page: Cell<usize>,
    /// 用户亲自选过预览模式，此后换页不再替他切换。
    manual: Cell<bool>,
    looped: Cell<bool>,
    touch: Cell<Touch>,
    empty_pool: Cell<bool>,
    /// 输入法候选窗打开时先让它处理回车和 Esc。
    composing: Cell<bool>,
    /// 预览里的鱼在做什么。
    status: Cell<Status>,
    /// 滑块的默认值。
    mark: Cell<i32>,
    hover: Cell<HWND>,
    /// 选中的选项和打开的开关。
    chosen: RefCell<Vec<i32>>,
    /// 有预览区时才有。
    stage: Option<Arc<Stage>>,
    pictures: RefCell<Pictures>,
    /// 拖动预览时光标上次的位置。
    grab: Cell<(i32, i32)>,
}

/// 控件、位置（左、上、宽、高）、是否固定在标题栏里。
type Place = (HWND, [i32; 4], bool);

impl State {
    unsafe fn of<'a>(hwnd: HWND) -> Option<&'a Self> {
        unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Self).as_ref() }
    }

    fn metrics(&self) -> &'static Metrics {
        if self.dense.get() { &DENSE } else { &ROOMY }
    }

    fn header(&self) -> i32 {
        if self.stage.is_some() {
            self.metrics().header
        } else {
            HEADER
        }
    }

    /// 换上系统此刻的配色，返回有没有变。
    fn recolor(&self) -> bool {
        let theme = Theme::system();
        if self.theme.replace(theme) == theme {
            return false;
        }
        let old = self
            .back
            .replace(unsafe { CreateSolidBrush(colorref(theme.back)) });
        let _ = unsafe { DeleteObject(old.into()) };
        self.dress();
        true
    }

    /// 列表的滚动条由系统画，告诉它用深色还是浅色。
    fn dress(&self) {
        let name = if self.theme.get().dark {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        for c in self.controls.borrow().iter() {
            if c.kind == Kind::List {
                let _ = unsafe { SetWindowTheme(c.hwnd, name, PCWSTR::null()) };
            }
        }
    }

    /// 开关圆点走到哪里：0 是关，1 是开。
    fn slide(&self, hwnd: HWND, on: bool) -> f32 {
        let t = self
            .slides
            .borrow()
            .iter()
            .find(|s| s.0 == hwnd)
            .map_or(1.0, |s| {
                (s.1.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0)
            });
        let t = 1.0 - (1.0 - t) * (1.0 - t);
        if on { t } else { 1.0 - t }
    }

    /// 最多能滚多远。
    fn reach(&self) -> i32 {
        (self.full.get() - self.view.get()).max(0)
    }

    /// 滚动条滑块的上端和长度，放得下时没有。
    fn thumb(&self) -> Option<(i32, i32)> {
        let reach = self.reach();
        if reach == 0 {
            return None;
        }
        let (top, bottom) = self.rail();
        let room = self.view.get() - self.edge.get();
        let long = ((bottom - top) * room / (room + reach)).max(24);
        Some((
            top + (bottom - top - long) * self.scroll.get() / reach,
            long,
        ))
    }

    fn rail(&self) -> (i32, i32) {
        let px = |v: i32| v * self.dpi.get() as i32 / 96;
        (self.edge.get() + px(4), self.view.get() - px(12))
    }

    fn caption<'a>(&self, c: &'a Control) -> &'a str {
        match c.kind {
            Kind::Random if self.empty_pool.get() => "未选动作",
            Kind::Random if self.on(c) => "停止随机",
            Kind::Mode if c.index == 1 && !self.touch.get().any() => "未选互动",
            Kind::Mode if c.index == 1 && !self.touch.get().on => {
                if self.stage.as_ref().is_some_and(|s| s.wanted().trial) {
                    "停止试玩"
                } else {
                    "仅在这里试玩"
                }
            }
            _ => &c.caption,
        }
    }

    /// 控件此刻是否处于选中或打开的状态。
    fn on(&self, c: &Control) -> bool {
        let wanted = || self.stage.as_ref().map(|s| s.wanted()).unwrap_or_default();
        match c.kind {
            Kind::Tab => c.index == self.page.get(),
            Kind::Mode if c.index == 1 && !self.touch.get().any() => false,
            Kind::Mode if c.index == 1 && !self.touch.get().on => wanted().trial,
            Kind::Mode => (wanted().mode == Mode::Tease) == (c.index == 1),
            Kind::Loop => self.looped.get(),
            Kind::Random => wanted().show == Show::Random,
            Kind::Act => self.status.get().playing == Some(Action::ALL[c.index].0),
            _ => self
                .chosen
                .borrow()
                .contains(&unsafe { GetDlgCtrlID(c.hwnd) }),
        }
    }

    /// 让按钮给读屏软件的名字与状态一致，变了的重画。
    fn sync(&self) {
        for c in self.controls.borrow().iter() {
            if !c.kind.pressable() {
                continue;
            }
            if let Some(stage) = &self.stage {
                let enabled = match c.kind {
                    Kind::Loop => Some(stage.wanted().mode == Mode::Look),
                    Kind::Mode if c.index == 1 => Some(self.touch.get().any()),
                    Kind::Random => Some(!self.empty_pool.get()),
                    // 随机播放自己能停，两个“停止”不同时可用。
                    Kind::Stop => Some(match stage.wanted().show {
                        Show::Random => false,
                        Show::Act(_, true) => true,
                        _ => self.status.get().playing.is_some(),
                    }),
                    _ => None,
                };
                if let Some(enabled) = enabled {
                    let _ = unsafe { EnableWindow(c.hwnd, enabled) };
                }
            }
            let on = self.on(c);
            if c.was.replace(on) != on && c.kind.toggles() {
                self.start(c.hwnd);
            }
            let name = spoken(c.kind, self.caption(c), &c.detail, on);
            if name.encode_utf16().ne(text_of(c.hwnd)) {
                unsafe {
                    let _ = SetWindowTextW(c.hwnd, &HSTRING::from(name));
                    let _ = InvalidateRect(Some(c.hwnd), None, false);
                }
            }
        }
    }
}

impl State {
    /// 看得见而且系统没有关闭动画时，让开关的圆点滑过去。
    fn start(&self, hwnd: HWND) {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || !animated() {
                return;
            }
            let mut slides = self.slides.borrow_mut();
            slides.retain(|s| s.0 != hwnd);
            slides.push((hwnd, Instant::now()));
            if let Ok(parent) = GetParent(hwnd) {
                SetTimer(Some(parent), SLIDE_TIMER, 15, None);
            }
        }
    }
}

/// 系统设置里没有关掉窗口动画。
fn animated() -> bool {
    let mut on = windows::core::BOOL(1);
    let known = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            Default::default(),
        )
    };
    known.is_err() || on.as_bool()
}

/// 读屏软件读到的名字。
fn spoken(kind: Kind, caption: &str, detail: &str, on: bool) -> String {
    let state = |yes: &'static str, no: &'static str| if on { yes } else { no };
    let suffix = match kind {
        _ if kind.toggles() => state("，开", "，关"),
        Kind::Check => state("参加随机播放，是", "参加随机播放，否"),
        Kind::Act => state("，正在演示", ""),
        Kind::Tab | Kind::Mode | Kind::Choice | Kind::Cell => state("，已选", ""),
        _ => "",
    };
    let link = if kind == Kind::Check || !detail.is_empty() {
        "："
    } else {
        ""
    };
    // 说明末尾的句号后面还要接开关状态。
    format!("{caption}{link}{}{suffix}", detail.trim_end_matches('。'))
}

/// 预览区左上角的状态。
fn status_text(show: Show, status: Status) -> Option<String> {
    if status.held {
        return Some("正在挣扎摆尾".into());
    }
    if let Some(intent) = status.mood {
        let text = match intent {
            Intent::Rush => "被吓了一跳",
            Intent::Approach => "在打量你的光标",
            Intent::Nose => "凑过来亲近",
            Intent::Circle => "跟着你绕圈",
            Intent::Stroke => "被轻轻拂过",
        };
        return Some(text.into());
    }
    match (status.playing, show) {
        (Some(a), Show::Random) => Some(format!("随机播放：{}", a.name())),
        (Some(a), _) => Some(format!("正在演示：{}", a.name())),
        (None, Show::Random) => Some("随机播放中，等待下一个动作".into()),
        (None, _) => None,
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.back.get().into()) };
    }
}

pub struct Panel(HWND);

impl Drop for Panel {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

impl Panel {
    pub fn open(title: &str, width: i32, items: &[Item]) -> windows::core::Result<Self> {
        let panel = Self::build(title, width, items)?;
        unsafe {
            panel.place();
            let _ = ShowWindow(panel.0, SW_SHOWNORMAL);
        }
        panel.raise();
        Ok(panel)
    }

    /// 建好窗口和控件，但不显示。
    fn build(title: &str, width: i32, items: &[Item]) -> windows::core::Result<Self> {
        unsafe {
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            });
            let module = GetModuleHandleW(None)?.into();
            let class = w!("TabletopFishPanel");
            // 重复注册会失败，不影响使用。
            RegisterClassW(&WNDCLASSW {
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(on_message),
                hInstance: module,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: class,
                ..Default::default()
            });
            let theme = Theme::system();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
                class,
                &HSTRING::from(title),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module),
                None,
            )?;
            let stage = items.iter().any(|i| matches!(i, Item::Stage)).then(|| {
                // 句柄不能跨线程传递，换成整数。窗口已经关闭时发送失败，没有影响。
                let to = hwnd.0 as isize;
                Arc::new(Stage::new(move || {
                    let to = Some(HWND(to as *mut _));
                    let _ = PostMessageW(to, WM_PICTURE, WPARAM(0), LPARAM(0));
                }))
            });
            let state = Box::new(State {
                width,
                dpi: Cell::new(96),
                dense: Cell::default(),
                limit: Cell::new(i32::MAX),
                full: Cell::default(),
                view: Cell::default(),
                scroll: Cell::default(),
                edge: Cell::default(),
                pull: Cell::default(),
                places: RefCell::default(),
                decor: RefCell::default(),
                theme: Cell::new(theme),
                back: Cell::new(CreateSolidBrush(colorref(theme.back))),
                slides: RefCell::default(),
                unsaved: Cell::default(),
                alarm: Cell::default(),
                fonts: RefCell::new(Fonts::new(96, ROOMY.small)),
                controls: RefCell::default(),
                page: Cell::new(0),
                manual: Cell::default(),
                looped: Cell::default(),
                touch: Cell::default(),
                empty_pool: Cell::default(),
                composing: Cell::default(),
                status: Cell::default(),
                mark: Cell::new(0),
                hover: Cell::default(),
                chosen: RefCell::default(),
                stage,
                pictures: RefCell::default(),
                grab: Cell::default(),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            let panel = Self(hwnd);
            panel.fill(title, items)?;
            if let Some(state) = State::of(hwnd) {
                state.sync();
                state.dress();
            }
            // Windows 11 由系统裁出圆角；更早的系统保持直角。
            let round = 2i32; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                4,
            );
            Ok(panel)
        }
    }

    unsafe fn fill(&self, title: &str, items: &[Item]) -> windows::core::Result<()> {
        let page = Cell::new(None::<usize>);
        let add = |kind: Kind, class: PCWSTR, text: &str, style: u32, id: i32| unsafe {
            // 初次只显示公共控件和第一页，避免逐个隐藏其余页面再同步一遍。
            let mut style = WS_CHILD | WINDOW_STYLE(style);
            if page.get().is_none_or(|p| p == 0) {
                style |= WS_VISIBLE;
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                style,
                0,
                0,
                0,
                0,
                Some(self.0),
                Some(HMENU(id as usize as *mut _)),
                None,
                None,
            )?;
            // 系统控件默认借用父窗口的画布，不理会自己的裁切区域，滚动时会画到标题栏上。
            // 改的是本进程里的窗口类，不影响别的程序。
            let shared = GetClassLongPtrW(hwnd, GCL_STYLE);
            let own = shared & !(CS_PARENTDC.0 as usize);
            if own != shared {
                SetClassLongPtrW(hwnd, GCL_STYLE, own as isize);
            }
            if let Some(state) = State::of(self.0) {
                let mut controls = state.controls.borrow_mut();
                let index = controls
                    .iter()
                    .filter(|c| c.kind == kind && c.page == page.get())
                    .count();
                controls.push(Control {
                    hwnd,
                    kind,
                    page: page.get(),
                    index,
                    caption: text.into(),
                    detail: String::new(),
                    danger: false,
                    was: Cell::default(),
                });
            }
            if kind.pressable() {
                let _ = SetWindowSubclass(hwnd, Some(on_button), 0, 0);
            }
            Ok::<_, windows::core::Error>(hwnd)
        };
        const NO_PREFIX: u32 = 0x80; // SS_NOPREFIX
        let label = |kind, text: &str| add(kind, w!("STATIC"), text, NO_PREFIX | WS_GROUP.0, 0);
        let button = |kind, text: &str, id| {
            let style = WS_TABSTOP.0 | WS_GROUP.0 | BS_OWNERDRAW as u32;
            add(kind, w!("BUTTON"), text, style, id)
        };
        // 补上刚建好的那个控件的说明或性质。
        let amend = |change: &dyn Fn(&mut Control)| {
            if let Some(state) = unsafe { State::of(self.0) } {
                state.controls.borrow_mut().last_mut().map(change);
            }
        };
        // 一组选项只在第一个上停留 Tab，组内用方向键移动。
        let group = |kind, options: &[(i32, &str)]| {
            for (i, &(id, text)) in options.iter().enumerate() {
                let first = if i == 0 { WS_TABSTOP.0 | WS_GROUP.0 } else { 0 };
                add(kind, w!("BUTTON"), text, first | BS_OWNERDRAW as u32, id)?;
            }
            Ok::<_, windows::core::Error>(())
        };
        let cells = |kind, name: &str, options: &[(i32, &str)]| {
            label(Kind::Group, name)?;
            group(kind, options)
        };
        let mut pages = 0;
        label(Kind::Title, title)?;
        for item in items {
            match *item {
                Item::Text(text) => _ = label(Kind::Text, text)?,
                Item::Heading(text) => _ = label(Kind::Heading, text)?,
                Item::Note(text) => _ = label(Kind::Note, text)?,
                Item::Section(text) => _ = label(Kind::Group, text)?,
                Item::Foot(text) => _ = label(Kind::Foot, text)?,
                Item::Value(id, text) => {
                    add(Kind::Value, w!("STATIC"), "", NO_PREFIX, VALUE)?;
                    button(Kind::Beside, text, id)?;
                }
                Item::Slider(low, high, mark) => unsafe {
                    let style = WS_TABSTOP.0 | WS_GROUP.0 | TBS_NOTICKS;
                    let track = add(Kind::Track, TRACKBAR_CLASSW, title, style, TRACK)?;
                    for (message, value) in [
                        (TBM_SETRANGEMIN, low),
                        (TBM_SETRANGEMAX, high),
                        (TBM_SETPAGESIZE, 10),
                    ] {
                        SendMessageW(track, message, None, Some(LPARAM(value as isize)));
                    }
                    if let Some(state) = State::of(self.0) {
                        state.mark.set(mark);
                    }
                    let _ = SetWindowSubclass(track, Some(on_track), 0, 0);
                },
                Item::Buttons(buttons) | Item::Danger(buttons) => {
                    page.set(None);
                    for &(id, text) in buttons {
                        button(Kind::Button, text, id)?;
                    }
                    let danger = matches!(item, Item::Danger(_));
                    amend(&|c| c.danger = danger);
                }
                Item::Tabs(tabs) => group(Kind::Tab, tabs)?,
                Item::Menu(id, text) => {
                    let kind = if page.get().is_some() {
                        Kind::Drop
                    } else {
                        Kind::Beside
                    };
                    button(kind, text, id)?;
                }
                Item::Summary(id, text) | Item::Lead(id, text) | Item::Detail(id, text) => {
                    const ELLIPSIS: u32 = 0x4000; // SS_ENDELLIPSIS
                    let kind = match item {
                        Item::Summary(..) => Kind::Summary,
                        Item::Lead(..) => Kind::Lead,
                        _ => Kind::Detail,
                    };
                    let style = NO_PREFIX | WS_GROUP.0 | ELLIPSIS;
                    add(kind, w!("STATIC"), text, style, id)?;
                }
                Item::Pair(commands) => {
                    for &(id, text) in commands {
                        button(Kind::Pair, text, id)?;
                    }
                }
                Item::Risky(id, text) => {
                    button(Kind::Command, text, id)?;
                    amend(&|c| c.danger = true);
                }
                Item::Commands(commands) => {
                    for &(id, text) in commands {
                        button(Kind::Command, text, id)?;
                    }
                }
                Item::Favorites(feedback, hint) => {
                    label(Kind::Group, "本机收藏")?;
                    // 行由窗口来画，选择、滚动和读屏仍由系统列表负责。
                    let list =
                        (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                            as u32;
                    let style = WS_TABSTOP | WS_GROUP | WS_VSCROLL;
                    add(Kind::List, w!("LISTBOX"), "", style.0 | list, BOOK)?;
                    add(Kind::Feedback, w!("STATIC"), hint, NO_PREFIX, feedback)?;
                }
                Item::Name(name, feedback, hint) => {
                    let style = WS_TABSTOP | WS_GROUP;
                    let input = add(
                        Kind::Input,
                        w!("EDIT"),
                        name,
                        style.0 | ES_AUTOHSCROLL as u32,
                        INPUT,
                    )?;
                    unsafe {
                        let _ = SetWindowSubclass(input, Some(on_input), 0, 0);
                        SendMessageW(input, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                    }
                    add(Kind::Feedback, w!("STATIC"), hint, NO_PREFIX, feedback)?;
                }
                Item::Stage => {
                    let stage = label(Kind::Stage, "预览")?;
                    let _ = unsafe { SetWindowSubclass(stage, Some(on_stage), 0, 0) };
                }
                Item::Page => {
                    page.set(Some(pages));
                    pages += 1;
                }
                Item::Choices(options) => group(Kind::Choice, options)?,
                Item::Switch(id, text) => _ = button(Kind::Switch, text, id)?,
                Item::Option(id, text) => _ = button(Kind::Option, text, id)?,
                Item::Card(id, text, detail) => {
                    button(Kind::Card, text, id)?;
                    amend(&|c| c.detail = detail.into());
                }
                Item::Loop(id, text) => _ = button(Kind::Loop, text, id)?,
                Item::Random(id, text) => _ = button(Kind::Random, text, id)?,
                Item::Stop(id, text) => _ = button(Kind::Stop, text, id)?,
                Item::Cells(name, options) => cells(Kind::Cell, name, options)?,
                Item::Actions(name, options) => cells(Kind::Act, name, options)?,
                Item::Checks(options) => group(Kind::Check, options)?,
                Item::Modes(options) => {
                    page.set(None);
                    label(Kind::Heading, "预览方式")?;
                    group(Kind::Mode, options)?;
                }
            }
        }
        page.set(None);
        button(Kind::Close, "关闭", CLOSE)?;
        Ok(())
    }

    /// 是不是这个窗口发来的消息。
    pub fn is(&self, window: isize) -> bool {
        self.0.0 as isize == window
    }

    /// 提到最前并取得键盘焦点。
    pub fn raise(&self) {
        let _ = unsafe { SetForegroundWindow(self.0) };
    }

    /// 只在确认时读取，编辑过程和输入法候选词不写入设置。
    pub fn nickname(&self) -> Option<String> {
        unsafe {
            let input = GetDlgItem(Some(self.0), INPUT).ok()?;
            // 完整读出粘贴的内容，不能让固定缓冲区把过长的昵称截成合法名字。
            let mut text = vec![0; GetWindowTextLengthW(input) as usize + 1];
            let n = GetWindowTextW(input, &mut text) as usize;
            String::from_utf16(&text[..n]).ok()
        }
    }

    /// 更新收藏时才重建列表，切换标签、自动更新提示都保留手动选择。
    pub fn favorites(&self, saved: &[Favorite], active: Option<u64>) {
        unsafe {
            let Ok(list) = GetDlgItem(Some(self.0), BOOK) else {
                return;
            };
            let push = |label: &str| {
                let text = HSTRING::from(label);
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(text.as_ptr() as isize)),
                )
            };
            SendMessageW(list, LB_RESETCONTENT, None, None);
            let _ = EnableWindow(list, !saved.is_empty());
            if saved.is_empty() {
                push("还没有收藏。点右侧的“收藏当前鱼”保存这一条。");
                return;
            }
            for fish in saved {
                let breed = crate::fish::Variety::ALL[fish.variety as usize].2;
                let mark = if Some(fish.id) == active { CURRENT } else { "" };
                push(&format!("{} · {breed}{mark}", fish.nickname));
            }
            let index = saved.iter().position(|f| Some(f.id) == active).unwrap_or(0);
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(index)), None);
        }
    }

    pub fn selected(&self) -> Option<usize> {
        let list = unsafe { GetDlgItem(Some(self.0), BOOK) }.ok()?;
        let index = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
        usize::try_from(index).ok()
    }

    pub fn allow_input(&self, enabled: bool) {
        let _ = unsafe { EnableWindow(self.0, enabled) };
    }

    /// 从按钮下方展开同一份菜单。用键盘操作时也不依赖光标或托盘图标的位置。
    pub fn show_menu(&self, id: i32, menu: &impl tray_icon::menu::ContextMenu) {
        unsafe {
            let Ok(button) = GetDlgItem(Some(self.0), id) else {
                return;
            };
            let mut rect = RECT::default();
            let _ = GetWindowRect(button, &mut rect);
            let mut at = POINT {
                x: rect.left,
                y: rect.bottom,
            };
            let _ = ScreenToClient(self.0, &mut at);
            let position = winit::dpi::PhysicalPosition::new(at.x, at.y);
            menu.show_context_menu_for_hwnd(self.0.0 as isize, Some(position.into()));
        }
    }

    /// 只在点开时构造动作菜单，不占用托盘的固定命令编号。
    pub fn pick_action(&self, id: i32, preferred: Option<Action>) -> Option<Option<Action>> {
        unsafe {
            let button = GetDlgItem(Some(self.0), id).ok()?;
            let mut rect = RECT::default();
            GetWindowRect(button, &mut rect).ok()?;
            let menu = CreatePopupMenu().ok()?;
            let mut options =
                std::iter::once((None, "随品种")).chain(Action::ALL.map(|a| (Some(a.0), a.2)));
            for (index, (action, label)) in options.clone().enumerate() {
                let flags = if action == preferred {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(menu, flags, index + 1, &HSTRING::from(label));
            }
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                rect.left,
                rect.bottom,
                None,
                self.0,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            options.nth(usize::try_from(choice - 1).ok()?).map(|o| o.0)
        }
    }

    /// 动态文案同时更新系统控件的名字和自绘按钮上的字。
    pub fn caption(&self, id: i32, text: &str) {
        let (Some(state), Ok(hwnd)) =
            (unsafe { (State::of(self.0), GetDlgItem(Some(self.0), id)) })
        else {
            return;
        };
        {
            let mut controls = state.controls.borrow_mut();
            let Some(c) = controls.iter_mut().find(|c| c.hwnd == hwnd) else {
                return;
            };
            if c.caption == text {
                return;
            }
            text.clone_into(&mut c.caption);
        }
        unsafe {
            let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    /// 放在光标附近，也就是刚点过的托盘菜单旁边。
    unsafe fn place(&self) {
        unsafe {
            let mut at = POINT::default();
            // 取不到时用 (0, 0)，它总在主屏上。
            let _ = GetCursorPos(&mut at);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
            let work = info.rcWork;
            // 先移到那块屏幕上，才能取到它的缩放比例。
            move_to(self.0, work.left, work.top);
            fit(self.0, work, GetDpiForWindow(self.0), |w, h, gap| {
                (at.x - w / 2, at.y - h - gap)
            });
        }
    }

    /// 关闭互动时立即收走光标。清空动作池时结束随机预览，点播仍然可用。
    pub fn choose(&self, chosen: Vec<i32>, touch: Touch, routine: Routine) {
        let Some(state) = (unsafe { State::of(self.0) }) else {
            return;
        };
        let Some(stage) = &state.stage else { return };
        if state.touch.replace(touch) != touch {
            stage.set_trial(false);
        }
        let empty = !routine.pool.contains(&true);
        state.empty_pool.set(empty);
        if empty && stage.wanted().show == Show::Random {
            stage.ask(Show::Swim);
        }
        state.chosen.replace(chosen);
        state.sync();
    }

    /// 校验没通过或操作失败时用警告色，平时的说明用次要文字的颜色。
    pub fn feedback(&self, id: i32, text: &str, alarm: bool) {
        if let Some(state) = unsafe { State::of(self.0) }
            && state.alarm.replace(alarm) != alarm
            && let Ok(item) = unsafe { GetDlgItem(Some(self.0), id) }
        {
            let _ = unsafe { InvalidateRect(Some(item), None, true) };
        }
        self.caption(id, text);
    }

    /// 通知被系统静音时，在设置窗口里也能看见写入失败。
    pub fn save_failed(&self, failed: bool) {
        let Some(state) = (unsafe { State::of(self.0) }) else {
            return;
        };
        state.unsaved.set(failed);
        for c in state
            .controls
            .borrow()
            .iter()
            .filter(|c| c.kind == Kind::Note && c.page.is_none())
        {
            let text = if failed {
                "改动尚未保存。正在重试，请检查磁盘空间和写入权限。"
            } else {
                &c.caption
            };
            let _ = unsafe { SetWindowTextW(c.hwnd, &HSTRING::from(text)) };
        }
    }

    /// 能不能用。不能用的控件保留原来的选择，只是变灰。
    pub fn enable(&self, ids: &[i32], on: bool) {
        for &id in ids {
            unsafe {
                if let Ok(item) = GetDlgItem(Some(self.0), id) {
                    let _ = EnableWindow(item, on);
                }
            }
        }
    }

    /// 预览画面的去处。窗口关闭后失效。
    pub fn stage(&self) -> Option<Weak<Stage>> {
        let state = unsafe { State::of(self.0) }?;
        state.stage.as_ref().map(Arc::downgrade)
    }

    /// 更新大号百分比和滑块。
    pub fn set_value(&self, percent: i32) {
        unsafe {
            let _ = SetDlgItemTextW(self.0, VALUE, &HSTRING::from(format!("{percent}%")));
            // 正在拖动时位置本来就一致，不要重设。
            if position(self.0) != percent {
                let to = LPARAM(percent as isize);
                SendDlgItemMessageW(self.0, TRACK, TBM_SETPOS, WPARAM(1), to);
            }
        }
    }

    /// 处理 Tab、方向键、Esc 等按键。返回 true 表示消息已经处理完。
    pub fn handles(&self, msg: &MSG) -> bool {
        unsafe { IsDialogMessageW(self.0, msg) }.as_bool()
    }
}

unsafe fn position(hwnd: HWND) -> i32 {
    unsafe { SendDlgItemMessageW(hwnd, TRACK, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as i32 }
}

unsafe fn move_to(hwnd: HWND, x: i32, y: i32) {
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, flags) };
}

fn text_of(hwnd: HWND) -> Vec<u16> {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    buf[..len.max(0) as usize].to_vec()
}

/// 窗口或其中控件的排版缩放比例。
unsafe fn dpi_of(hwnd: HWND) -> u32 {
    unsafe {
        let state = State::of(hwnd).or_else(|| State::of(GetParent(hwnd).ok()?));
        state.map_or(96, |s| s.dpi.get())
    }
}

/// 高度不够时先换紧凑布局，再让内容滚动，字号始终是系统的。
/// 只有宽度放不下，或屏幕矮得滚动也看不了多少时才缩小。最后把窗口移回工作区内。
unsafe fn fit(hwnd: HWND, work: RECT, dpi: u32, origin: impl FnOnce(i32, i32, i32) -> (i32, i32)) {
    unsafe {
        let Some(state) = State::of(hwnd) else { return };
        let gap = 12 * dpi as i32 / 96;
        let room_w = work.right - work.left - 2 * gap;
        let room_h = work.bottom - work.top - 2 * gap;
        if room_w <= 0 || room_h <= 0 {
            layout(hwnd, dpi);
            return;
        }
        let scale = (dpi as i32)
            .min(room_w * 96 / state.width)
            .min(room_h * 96 / LEAST)
            .max(1);
        state.limit.set(room_h);
        state.dense.set(false);
        layout(hwnd, scale as u32);
        if state.full.get() > room_h && state.stage.is_some() {
            state.dense.set(true);
            layout(hwnd, scale as u32);
        }
        let (width, height) = ((state.width * scale + 48) / 96, state.view.get());
        let (x, y) = origin(width, height, gap);
        move_to(
            hwnd,
            x.min(work.right - gap - width).max(work.left + gap),
            y.min(work.bottom - gap - height).max(work.top + gap),
        );
    }
}

/// 按缩放比例排列所有内容。返回窗口高度。
unsafe fn layout(hwnd: HWND, dpi: u32) -> i32 {
    unsafe {
        let Some(state) = State::of(hwnd) else {
            return 0;
        };
        let metrics = state.metrics();
        state.dpi.set(dpi);
        let old = state.fonts.replace(Fonts::new(dpi, metrics.small));
        let fonts = state.fonts.borrow();
        let controls = state.controls.borrow();
        let ruler = Ruler {
            dc: GetDC(Some(hwnd)),
            fonts: &fonts,
            dpi,
            places: RefCell::new(Vec::with_capacity(controls.len())),
            decor: RefCell::default(),
        };
        let redraw = LPARAM(IsWindowVisible(hwnd).as_bool() as isize);
        for c in controls.iter() {
            let font = Some(WPARAM(fonts.of(c.kind).0 as usize));
            SendMessageW(c.hwnd, WM_SETFONT, font, Some(redraw));
            if c.kind == Kind::List {
                let row = LPARAM(ruler.px(ROW) as isize);
                SendMessageW(c.hwnd, LB_SETITEMHEIGHT, None, Some(row));
            }
        }
        let width = ruler.px(state.width);
        let (full, edge) = if let Some(stage) = &state.stage {
            let system = GetDpiForWindow(hwnd) as f64 / 96.0;
            let full = arrange_pages(&ruler, metrics, width, &controls, stage, system);
            // 分割线也不滚动。
            (
                full,
                ruler.px(metrics.header) + ruler.px(metrics.tab) + ruler.px(1),
            )
        } else {
            (arrange(&ruler, width, &controls), ruler.px(HEADER))
        };
        ReleaseDC(Some(hwnd), ruler.dc);
        state.places.replace(ruler.places.take());
        state.decor.replace(ruler.decor.take());
        let height = full.min(state.limit.get());
        state.full.set(full);
        state.view.set(height);
        state.edge.set(edge);
        state.scroll.set(state.scroll.get().min(state.reach()));
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, 0, 0, width, height, flags);
        arrange_controls(state);
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        // 控件都换上新字体之后才能释放旧的。
        drop(old);
        height
    }
}

/// 把控件放到滚动后的位置，滚到标题栏下面的部分裁掉，整个滚上去的挪到窗口外面。
///
/// 同一面板的控件一起移动，避免每放一个就让系统重排一次。
unsafe fn arrange_controls(state: &State) {
    let (scroll, edge) = (state.scroll.get(), state.edge.get());
    let places = state.places.borrow();
    let top = |&(_, [_, y, _, h], fixed): &Place| match y - scroll {
        _ if fixed => y,
        // 藏起来会让 Tab 键跳过它，所以只挪走。
        up if up + h <= edge => -h,
        down => down,
    };
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS;
    unsafe {
        // 在移动之前裁好，移动途中也不会画到标题栏上。
        for place in places.iter().filter(|p| !p.2) {
            let (hwnd, [_, _, w, h], _) = *place;
            let at = top(place);
            let hidden = if at < 0 { 0 } else { (edge - at).max(0) };
            // 区域交给系统后由系统释放。
            let region = (hidden > 0).then(|| CreateRectRgn(0, hidden, w, h));
            SetWindowRgn(hwnd, region, false);
        }
        let mut batch = BeginDeferWindowPos(places.len() as i32);
        for place in places.iter() {
            let (hwnd, [x, _, w, h], _) = *place;
            batch = batch.and_then(|b| DeferWindowPos(b, hwnd, None, x, top(place), w, h, flags));
        }
        // 中途失败时整批都可能没有生效，逐个重放全部位置。
        if batch.and_then(|b| EndDeferWindowPos(b)).is_err() {
            for place in places.iter() {
                let (hwnd, [x, _, w, h], _) = *place;
                let _ = SetWindowPos(hwnd, None, x, top(place), w, h, flags);
            }
        }
    }
}

/// 滚到某处。
unsafe fn scroll_to(hwnd: HWND, state: &State, to: i32) {
    let to = to.clamp(0, state.reach());
    if state.scroll.replace(to) == to {
        return;
    }
    unsafe {
        arrange_controls(state);
        let all = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
        let _ = RedrawWindow(Some(hwnd), None, None, all);
    }
}

/// 用键盘移到看不全的控件时把它滚进来。用鼠标点的不动，否则按下后按钮会从光标下移走。
unsafe fn reveal(hwnd: HWND, state: &State, item: HWND) {
    unsafe {
        if state.reach() == 0 || GetKeyState(VK_LBUTTON.0 as i32) < 0 {
            return;
        }
        let place = state.places.borrow().iter().find(|p| p.0 == item).copied();
        let Some((_, [_, y, _, h], false)) = place else {
            return;
        };
        let spare = 10 * state.dpi.get() as i32 / 96;
        let highest = y - state.edge.get() - spare;
        let lowest = y + h + spare - state.view.get();
        let now = state.scroll.get();
        scroll_to(hwnd, state, now.max(lowest).min(highest));
    }
}

/// 排版时量文字、摆控件用的东西。
struct Ruler<'a> {
    dc: HDC,
    fonts: &'a Fonts,
    dpi: u32,
    places: RefCell<Vec<Place>>,
    decor: RefCell<Vec<Decor>>,
}

impl Ruler<'_> {
    fn px(&self, v: i32) -> i32 {
        (v * self.dpi as i32 + 48) / 96
    }

    /// 文字在不超过 limit 宽时占多大。
    fn measure(&self, c: &Control, limit: i32) -> (i32, i32) {
        // 百分比此时还没有内容。
        let text = if c.caption.is_empty() {
            "0%"
        } else {
            &c.caption
        };
        let mut text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let before = SelectObject(self.dc, self.fonts.of(c.kind).into());
            let mut r = RECT {
                right: limit,
                ..Default::default()
            };
            let flags = DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX;
            DrawTextW(self.dc, &mut text, &mut r, flags);
            SelectObject(self.dc, before);
            (r.right, r.bottom)
        }
    }

    fn put(&self, c: &Control, x: i32, y: i32, w: i32, h: i32) {
        self.places.borrow_mut().push((c.hwnd, [x, y, w, h], false));
    }

    /// 放在标题栏里，不随内容滚动。
    fn pin(&self, c: &Control, x: i32, y: i32, w: i32, h: i32) {
        self.places.borrow_mut().push((c.hwnd, [x, y, w, h], true));
    }

    fn draw(&self, page: Option<usize>, shape: Shape, at: [i32; 4]) {
        self.decor.borrow_mut().push(Decor { page, at, shape });
    }

    /// 返回标题右边的位置。
    fn title(&self, c: &Control, limit: i32, header: i32) -> i32 {
        let x = self.px(PAD + ICON + 12);
        let (w, h) = self.measure(c, limit - x);
        self.pin(c, x, (self.px(header) - h) / 2, w, h);
        x + w
    }

    fn close(&self, c: &Control, width: i32, header: i32) {
        let size = self.px(32);
        let y = (self.px(header) - size) / 2;
        self.pin(c, width - size - self.px(16), y, size, size);
    }

    /// 从上到下的一栏里放一项，返回它下面的位置。
    fn stack(&self, c: &Control, left: i32, inner: i32, mut y: i32, first: i32) -> i32 {
        match c.kind {
            Kind::Input => {
                // 外框由窗口画，系统的编辑框放在里面，文字才会上下居中。
                let high = self.px(BUTTON);
                self.draw(None, Shape::Field, [left, y, inner, high]);
                let h = self.measure(c, inner).1.min(high);
                let side = self.px(10);
                self.put(c, left + side, y + (high - h) / 2, inner - 2 * side, h);
                y + high + self.px(8)
            }
            Kind::Feedback => {
                let h = self.px(42);
                self.put(c, left, y, inner, h);
                y + h + self.px(8)
            }
            Kind::Text | Kind::Note | Kind::Heading => {
                if c.kind == Kind::Heading && y > first {
                    y += self.px(8);
                }
                let (_, h) = self.measure(c, inner);
                self.put(c, left, y, inner, h);
                y + h + self.px(if first == self.px(HEADER) { 10 } else { 6 })
            }
            _ => y,
        }
    }
}

/// 只有一栏的小窗口。
fn arrange(ruler: &Ruler, width: i32, controls: &[Control]) -> i32 {
    let px = |v| ruler.px(v);
    let (pad, inner) = (px(PAD), width - 2 * px(PAD));
    let mut y = px(HEADER);
    for c in controls {
        match c.kind {
            Kind::Title => _ = ruler.title(c, width - px(48), HEADER),
            Kind::Close => ruler.close(c, width, HEADER),
            _ => y = ruler.stack(c, pad, inner, y, px(HEADER)),
        }
    }
    let row: Vec<_> = controls.iter().filter(|c| c.kind == Kind::Button).collect();
    if !row.is_empty() {
        y += px(8);
        let mut x = width - pad;
        // 同一排的按钮从右往左放。
        for c in row.iter().rev() {
            let w = (ruler.measure(c, inner).0 + px(36)).max(px(88));
            x -= w;
            ruler.put(c, x, y, w, px(BUTTON));
            x -= px(10);
        }
        y += px(BUTTON);
    }
    y + pad
}

/// 一页的排版进度。
#[derive(Clone, Copy)]
struct Flow {
    /// 右栏下一项的位置。
    y: i32,
    /// 下方区域里这一行格子的上边，和下一个格子的左边。
    cells: i32,
    x: i32,
}

/// 带预览和标签页的窗口。各页同样高。
fn arrange_pages(
    ruler: &Ruler,
    m: &Metrics,
    width: i32,
    controls: &[Control],
    stage: &Stage,
    system: f64,
) -> i32 {
    let px = |v| ruler.px(v);
    let (pad, full) = (px(PAD), width - 2 * px(PAD));
    let body = px(m.header) + px(m.tab) + px(m.gap);
    let below = body + px(m.stage) + px(m.gap);
    let height = below + px(m.bottom) + px(m.end);
    // 下方区域里小标题之后的内容。
    let list = below + px(SECTION);
    let cell = (full - (COLUMNS - 1) * px(GAP)) / COLUMNS;
    // 三行鱼，标题放到行首。
    let tropical = Variety::GROUPS[3].1;
    let fish_left = pad + px(54);
    let fish_step = (width - pad - fish_left + px(6)) / tropical as i32;
    let fish_width = fish_step - px(6);
    let fish_height = px(m.fish);
    let left = pad + px(STAGE + STAGE_GAP);
    let inner = width - pad - left;
    let mode_y = body + px(m.stage) - px(BUTTON);
    let mode_label = px(68);
    let bleed = px(BLEED);
    let pages = controls.iter().filter_map(|c| c.page).max();
    let start = Flow {
        y: body,
        cells: below,
        x: fish_left,
    };
    let mut flows = vec![start; pages.map_or(0, |p| p + 1)];
    // 首个标签的字与下面的内容左对齐，悬停底色向外多出 16。
    let mut tab = pad - px(16);
    let close = width - px(16 + 32);
    let mut title = pad;
    stage.resize(Sizes {
        main: (px(STAGE) as u32, px(m.stage) as u32),
        // 上边留 5，正好让开焦点和选中两道框。
        portrait: (
            fish_width as u32,
            (fish_height - px(m.fish_text) - px(5)) as u32,
        ),
        thumb: (cell as u32, px(m.thumb) as u32),
        // 鱼的大小按系统的比例，这样才和桌面上一样。
        scale: system,
    });
    ruler.draw(
        None,
        Shape::Line,
        [left, mode_y - px(m.block), inner, px(1)],
    );
    // 一行里平分几个按钮，返回第 i 个的位置和宽度。
    let split = |i: i32, count: i32, gap: i32, x: i32, w: i32| {
        let each = (w - (count - 1) * gap) / count;
        (x + i * (each + gap), each)
    };
    // 分段控件：外框一道，按钮排在里面。
    let segment = |c: &Control, i: usize, count: usize, x: i32, y: i32, w: i32| {
        let (edge, gap) = (px(SEGMENT.0), px(SEGMENT.1));
        if i == 0 {
            ruler.draw(c.page, Shape::Segment, [x, y, w, px(BUTTON)]);
        }
        let (at, each) = split(i as i32, count as i32, gap, x + edge, w - 2 * edge);
        ruler.put(c, at, y + edge, each, px(BUTTON) - 2 * edge);
    };
    for (nth, c) in controls.iter().enumerate() {
        let flow = c.page.map(|p| &mut flows[p]);
        let after = nth.checked_sub(1).map(|i| controls[i].kind);
        let i = c.index as i32;
        match (c.kind, flow) {
            (Kind::Title, _) => title = ruler.title(c, close, m.header),
            (Kind::Close, _) => ruler.close(c, width, m.header),
            (Kind::Tab, _) => {
                let w = ruler.measure(c, full).0 + px(32);
                ruler.pin(c, tab, px(m.header), w, px(m.tab));
                tab += w;
            }
            (Kind::Beside, None) => {
                let (w, h) = (ruler.measure(c, full).0 + px(12 + ARROW), px(30));
                ruler.pin(c, close - px(8) - w, (px(m.header) - h) / 2, w, h);
            }
            (Kind::Note, None) => {
                // 平时只有几个字，保存失败时要放得下整句。
                let x = title + px(14);
                let h = ruler.measure(c, full).1;
                // 与标题的字靠下对齐，看起来才在一行上。
                let y = (px(m.header) - h) / 2 + px(1);
                ruler.pin(c, x, y, close - px(96) - x, h);
            }
            (Kind::Stage, _) => ruler.put(c, pad, body, px(STAGE), px(m.stage)),
            (Kind::Heading, None) => {
                let h = ruler.measure(c, mode_label).1;
                ruler.put(c, left, mode_y + (px(BUTTON) - h) / 2, mode_label, h);
            }
            (Kind::Mode, _) => {
                let count = controls.iter().filter(|o| o.kind == Kind::Mode).count();
                let x = left + mode_label;
                segment(c, c.index, count, x, mode_y, inner - mode_label);
            }

            // 右栏，从上到下。
            (Kind::Heading, Some(flow)) => {
                if flow.y > body {
                    flow.y += px(m.block);
                }
                let (w, h) = ruler.measure(c, inner);
                // 后面跟着百分比时同在一行。
                let row = controls.get(nth + 1).is_some_and(|n| n.kind == Kind::Value);
                if row {
                    ruler.put(c, left, flow.y + (px(BUTTON) - h) / 2, w, h);
                    flow.x = left + w;
                } else {
                    ruler.put(c, left, flow.y, w, h);
                    flow.y += h + px(m.under);
                }
            }
            (Kind::Value, Some(flow)) => {
                let (w, h) = ruler.measure(c, inner);
                // “250%”比“0%”宽。
                let x = flow.x + px(12);
                ruler.put(c, x, flow.y + (px(BUTTON) - h) / 2, 2 * w, h);
            }
            (Kind::Beside, Some(flow)) => {
                let w = ruler.measure(c, inner).0 + px(28);
                ruler.put(c, left + inner - w, flow.y, w, px(BUTTON));
                flow.y += px(BUTTON);
            }
            (Kind::Track, Some(flow)) => {
                // 左右各伸出一点，让滑轨两端与文字对齐。
                let over = px(END as i32) - px(2);
                ruler.put(c, left - over, flow.y, inner + 2 * over, px(62));
                flow.y += px(62);
            }
            (Kind::Drop, Some(flow)) => {
                ruler.put(c, left, flow.y, inner, px(BUTTON));
                flow.y += px(BUTTON);
            }
            (Kind::Choice, Some(flow)) => {
                // 同一页可以有多组选项，以各行之间的标题为界。
                let (i, count) = controls
                    .split(|o| o.kind != Kind::Choice)
                    .find_map(|row| {
                        let at = row.iter().position(|o| o.hwnd == c.hwnd)?;
                        Some((at, row.len()))
                    })
                    .unwrap();
                segment(c, i, count, left, flow.y, inner);
                if i == count - 1 {
                    flow.y += px(BUTTON);
                }
            }
            (Kind::Pair | Kind::Random | Kind::Stop, Some(flow)) => {
                let second = c.kind == Kind::Stop || c.kind == Kind::Pair && i == 1;
                if !second {
                    flow.y += px(m.near);
                }
                let (x, w) = split(second as i32, 2, px(GAP), left, inner);
                ruler.put(c, x, flow.y, w, px(BUTTON));
                if second {
                    flow.y += px(BUTTON);
                }
            }
            (Kind::Switch | Kind::Loop, Some(flow)) => {
                if flow.y > body && after != Some(Kind::Heading) {
                    flow.y += px(m.near);
                }
                let h = px(m.switch);
                ruler.put(c, left - bleed, flow.y, inner + 2 * bleed, h);
                flow.y += h;
                // 互动页的总开关管着下面所有卡片，用线隔开。
                if c.page == Some(INTERACT_PAGE) {
                    flow.y += px(m.near);
                    ruler.draw(c.page, Shape::Line, [left, flow.y, inner, px(1)]);
                    flow.y += px(m.near);
                }
            }
            (Kind::Lead | Kind::Detail | Kind::Note, Some(flow)) => {
                if after == Some(Kind::Track) {
                    flow.y += px(m.near);
                } else if c.kind != Kind::Lead {
                    flow.y += px(m.note);
                }
                // 名字和它下面一行放不下时用省略号，不换行。
                let one = matches!(c.kind, Kind::Lead | Kind::Detail);
                let h = ruler.measure(c, if one { i32::MAX } else { inner }).1;
                ruler.put(c, left, flow.y, inner, h);
                flow.y += h;
            }

            // 预览下方。
            (Kind::Group, Some(flow)) if c.page == Some(0) => {
                let w = ruler.measure(c, full).0;
                let y = |top: i32| top + (fish_height - px(21)) / 2;
                if c.index < 3 {
                    flow.cells = below + i * (fish_height + px(m.fish_gap));
                    flow.x = fish_left;
                    ruler.put(c, pad, y(flow.cells), w, px(21));
                } else {
                    // 原生鱼接在金鱼后面，用竖线隔开，不占鱼的格子。
                    let x = flow.x - px(6) + px(16);
                    let inset = px(10);
                    let tall = fish_height - 2 * inset;
                    ruler.draw(c.page, Shape::Line, [x, flow.cells + inset, px(1), tall]);
                    ruler.put(c, x + px(17), y(flow.cells), w, px(21));
                    flow.x = x + px(17) + w + px(12);
                }
            }
            (Kind::Cell, Some(flow)) => {
                ruler.put(c, flow.x, flow.cells, fish_width, fish_height);
                flow.x += fish_step;
            }
            (Kind::Group, _) => {
                // “桌面”页的第二组在右侧。
                let x = if i == 0 { pad } else { left };
                ruler.put(c, x, below, ruler.measure(c, full).0, px(21));
            }
            (Kind::Act, _) => {
                let x = pad + i * (cell + px(GAP));
                ruler.put(c, x, list, cell, px(m.act));
            }
            (Kind::Check, _) => {
                let x = pad + i * (cell + px(GAP));
                ruler.put(c, x, list + px(m.act) + px(4), cell, px(m.check));
            }
            (Kind::Card, _) => {
                let (x, w) = split(i % 3, 3, px(12), pad, full);
                let gap = px(m.fish_gap) * 2;
                let y = list + i / 3 * (px(m.card) + gap);
                ruler.put(c, x, y, w, px(m.card));
            }
            (Kind::Option, _) => {
                let h = px(32);
                ruler.put(c, left - bleed, list + i * h, inner + 2 * bleed, h);
            }
            (Kind::Summary, _) => ruler.put(c, pad, list, px(STAGE), px(24)),
            (Kind::Command, _) if c.page == Some(MINE_PAGE) => {
                let (x, w) = split(i % 2, 2, px(GAP), left, inner);
                ruler.put(c, x, list + i / 2 * px(BUTTON + 8), w, px(BUTTON));
            }
            (Kind::Command, _) => {
                let (x, w) = split(i, 2, px(GAP), pad, px(308));
                ruler.put(c, x, list + px(34), w, px(BUTTON));
            }
            (Kind::Foot, _) => {
                let h = ruler.measure(c, px(STAGE)).1;
                ruler.put(c, pad, list + px(34 + BUTTON + 10), px(STAGE), h);
            }
            (Kind::List, _) => {
                let (edge, rows) = (px(FRAME), m.rows * px(ROW));
                let high = rows + 2 * edge;
                ruler.draw(c.page, Shape::Field, [pad, list, px(STAGE), high]);
                ruler.put(c, pad + edge, list + edge, px(STAGE) - 2 * edge, rows);
            }
            (Kind::Feedback, _) => {
                let y = list + m.rows * px(ROW) + 2 * px(FRAME) + px(6);
                ruler.put(c, pad, y, full, px(22));
            }
            _ => {}
        }
    }
    height
}

/// 换到某一页。各页控件一直都在，只是藏起来，脚本照样能按。
fn show_page(hwnd: HWND, state: &State, page: usize) {
    if state.page.replace(page) != page {
        unsafe { scroll_to(hwnd, state, 0) };
    }
    for c in state.controls.borrow().iter() {
        unsafe {
            if let Some(on) = c.page {
                let _ = ShowWindow(c.hwnd, if on == page { SW_SHOWNA } else { SW_HIDE });
            }
            if c.kind == Kind::Tab {
                // Tab 键停在当前标签上。
                let style = GetWindowLongPtrW(c.hwnd, GWL_STYLE);
                let stop = WS_TABSTOP.0 as isize;
                let style = if c.index == page {
                    style | stop
                } else {
                    style & !stop
                };
                SetWindowLongPtrW(c.hwnd, GWL_STYLE, style);
            }
        }
    }
    if let Some(stage) = &state.stage {
        let show = stage.wanted().show;
        if page == INTERACT_PAGE && show != Show::Swim {
            state.looped.set(false);
            stage.ask(Show::Swim);
        } else if page != ACTION_PAGE && show == Show::Random {
            stage.ask(Show::Swim);
        }
        if !state.manual.get() {
            stage.set_mode(if page == INTERACT_PAGE {
                Mode::Tease
            } else {
                Mode::Look
            });
        }
    }
    state.sync();
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
}

/// 只影响预览的按钮就地处理，返回 false 表示要交给托盘。
fn preview_button(hwnd: HWND, state: &State, item: HWND) -> bool {
    let found = state
        .controls
        .borrow()
        .iter()
        .find(|c| c.hwnd == item)
        .map(|c| (c.kind, c.index));
    let (Some((kind, index)), Some(stage)) = (found, &state.stage) else {
        return false;
    };
    match kind {
        Kind::Tab => show_page(hwnd, state, index),
        Kind::Mode => {
            state.manual.set(true);
            let trial = index == 1 && !state.touch.get().on && !stage.wanted().trial;
            stage.set_mode(if index == 1 { Mode::Tease } else { Mode::Look });
            stage.set_trial(trial);
        }
        Kind::Act => {
            if stage.wanted().mode == Mode::Tease {
                state.manual.set(false);
                stage.set_mode(Mode::Look);
            }
            stage.ask(Show::Act(Action::ALL[index].0, state.looped.get()));
        }
        Kind::Random if stage.wanted().show != Show::Random => {
            state.looped.set(false);
            if stage.wanted().mode == Mode::Tease {
                state.manual.set(false);
            }
            stage.set_mode(Mode::Look);
            stage.ask(Show::Random);
        }
        Kind::Stop | Kind::Random => {
            state.looped.set(false);
            stage.ask(Show::Swim);
        }
        Kind::Loop => {
            let looped = !state.looped.get();
            state.looped.set(looped);
            match stage.wanted().show {
                Show::Act(action, _) if looped => stage.ask(Show::Act(action, true)),
                Show::Act(_, true) => stage.ask(Show::Swim),
                Show::Random if looped => stage.ask(Show::Swim),
                _ => {}
            }
        }
        _ => return false,
    }
    state.sync();
    true
}

/// 点到圆角矩形边缘的距离，里面为负。
fn edge([l, t, r, b]: [f32; 4], radius: f32) -> impl Fn(f32, f32) -> f32 {
    let radius = radius.min((r - l) / 2.0).min((b - t) / 2.0);
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let (hx, hy) = ((r - l) / 2.0 - radius, (b - t) / 2.0 - radius);
    move |x, y| {
        let (dx, dy) = ((x - cx).abs() - hx, (y - cy).abs() - hy);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
    }
}

/// 内存画布：形状逐像素计算抗锯齿，文字交给系统，画完一次贴上去，不会闪烁。
struct Canvas {
    to: HDC,
    at: (i32, i32),
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
    w: i32,
    h: i32,
}

impl Canvas {
    unsafe fn new(to: HDC, r: RECT, back: Color) -> Option<Self> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(to), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(Some(to));
            let old = SelectObject(dc, bitmap.into());
            let mut canvas = Self {
                to,
                at: (r.left, r.top),
                dc,
                bitmap,
                old,
                pixels: bits.cast(),
                w,
                h,
            };
            canvas.pixels().fill(pack(back));
            Some(canvas)
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // 位图由本结构独占，大小就是 w×h。
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.w * self.h) as usize) }
    }

    fn blend(&mut self, x: i32, y: i32, color: Color, alpha: f32) {
        if alpha <= 0.0 || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = (y * self.w + x) as usize;
        let p = &mut self.pixels()[i];
        let [b, g, r, _] = p.to_le_bytes();
        *p = pack(mix([r, g, b], color, alpha.min(1.0)));
    }

    /// 逐像素上色，near 给出某点到形状边缘的距离，里面为负。
    fn fill(&mut self, [l, t, r, b]: [f32; 4], color: Color, near: impl Fn(f32, f32) -> f32) {
        let (w, h) = (self.w, self.h);
        for y in (t.floor() as i32).max(0)..(b.ceil() as i32).min(h) {
            for x in (l.floor() as i32).max(0)..(r.ceil() as i32).min(w) {
                self.blend(x, y, color, 0.5 - near(x as f32 + 0.5, y as f32 + 0.5));
            }
        }
    }

    /// 圆角矩形：左、上、右、下。
    fn round(&mut self, area: [f32; 4], radius: f32, color: Color) {
        self.fill(area, color, edge(area, radius));
    }

    /// 圆角矩形的描边，画在边缘以内。
    fn ring(&mut self, area: [f32; 4], radius: f32, line: f32, color: Color) {
        let near = edge(area, radius);
        self.fill(area, color, |x, y| {
            let d = near(x, y);
            d.max(-line - d)
        });
    }

    /// 两端圆头的线段。
    fn stroke(&mut self, a: (f32, f32), b: (f32, f32), line: f32, color: Color) {
        let half = line / 2.0;
        let area = [
            a.0.min(b.0) - half - 1.0,
            a.1.min(b.1) - half - 1.0,
            a.0.max(b.0) + half + 1.0,
            a.1.max(b.1) + half + 1.0,
        ];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = (dx * dx + dy * dy).max(1e-6);
        self.fill(area, color, |x, y| {
            let t = (((x - a.0) * dx + (y - a.1) * dy) / long).clamp(0.0, 1.0);
            (x - a.0 - t * dx).hypot(y - a.1 - t * dy) - half
        });
    }

    /// 向下的箭头，(x, y) 是中心。
    fn chevron(&mut self, x: f32, y: f32, scale: f32, color: Color) {
        let (w, h, line) = (4.0 * scale, 2.0 * scale, 1.5 * scale);
        self.stroke((x - w, y - h), (x, y + h), line, color);
        self.stroke((x, y + h), (x + w, y - h), line, color);
    }

    /// 播放用的三角，或停止用的方块。
    fn media(&mut self, x: f32, y: f32, size: f32, playing: bool, color: Color) {
        let half = size / 2.0;
        let area = [x - half, y - half, x + half, y + half];
        if playing {
            return self.round(area, size * 0.15, color);
        }
        // 右边两条斜边到中线的距离相等。
        let (cos, sin) = (0.5f32.atan().cos(), 0.5f32.atan().sin());
        self.fill(area, color, |px, py| {
            let slant = (py - y).abs() * cos + (px - (x + half)) * sin;
            slant.max(x - half - px)
        });
    }

    /// 把颜色已预乘的图叠上去。
    fn picture(&mut self, picture: &Picture, left: i32, top: i32) {
        let (w, h) = (self.w, self.h);
        let pixels = self.pixels();
        let lines = picture.bgra.chunks(picture.width as usize * 4);
        for (y, line) in (top..).zip(lines).filter(|(y, _)| (0..h).contains(y)) {
            for (x, p) in (left..).zip(line.chunks(4)) {
                if p[3] == 0 || !(0..w).contains(&x) {
                    continue;
                }
                let at = &mut pixels[(y * w + x) as usize];
                let under = at.to_le_bytes();
                let rest = 255 - p[3] as u32;
                *at = u32::from_le_bytes(std::array::from_fn(|i| {
                    (p[i] as u32 + (under[i] as u32 * rest + 127) / 255).min(255) as u8
                }));
            }
        }
    }

    /// 四角按圆角裁掉，露出 back。
    fn trim(&mut self, radius: f32, back: Color) {
        let (w, h, size) = (self.w, self.h, radius.ceil() as i32);
        for y in 0..size {
            for x in 0..size {
                let d = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5) - radius;
                for (x, y) in [
                    (x, y),
                    (w - 1 - x, y),
                    (x, h - 1 - y),
                    (w - 1 - x, h - 1 - y),
                ] {
                    self.blend(x, y, back, d + 0.5);
                }
            }
        }
    }

    /// 锦鲤图标，(cx, cy) 为中心。
    fn fish(&mut self, cx: f32, cy: f32, size: i32) {
        let (left, top) = (
            (cx - size as f32 / 2.0).round() as i32,
            (cy - size as f32 / 2.0).round() as i32,
        );
        for (i, p) in crate::icon::rgba(size as u32).chunks(4).enumerate() {
            let (x, y) = (i as i32 % size, i as i32 / size);
            self.blend(left + x, top + y, [p[0], p[1], p[2]], p[3] as f32 / 255.0);
        }
    }

    /// 一行字有多宽。
    unsafe fn wide(&self, font: HFONT, text: &mut [u16]) -> i32 {
        let mut size = RECT::default();
        unsafe {
            let old = SelectObject(self.dc, font.into());
            let flags = DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX;
            DrawTextW(self.dc, text, &mut size, flags);
            SelectObject(self.dc, old);
        }
        size.right
    }

    unsafe fn text(
        &self,
        font: HFONT,
        color: Color,
        text: &mut [u16],
        mut r: RECT,
        align: DRAW_TEXT_FORMAT,
    ) {
        unsafe {
            let old = SelectObject(self.dc, font.into());
            SetBkMode(self.dc, TRANSPARENT);
            SetTextColor(self.dc, colorref(color));
            let flags = align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            DrawTextW(self.dc, text, &mut r, flags);
            SelectObject(self.dc, old);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let (x, y) = self.at;
            let _ = BitBlt(self.to, x, y, self.w, self.h, Some(self.dc), 0, 0, SRCCOPY);
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

fn pack([r, g, b]: Color) -> u32 {
    u32::from_le_bytes([b, g, r, 255])
}

unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let Some(state) = State::of(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let post = |message, value: usize| {
            let _ = PostMessageW(None, message, WPARAM(value), LPARAM(hwnd.0 as isize));
        };
        match msg {
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state as *const State as *mut State));
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            // 滚轮在哪个控件上滚都会传到这里。
            WM_MOUSEWHEEL => {
                let turned = (wp.0 >> 16) as i16 as i32;
                let step = 60 * state.dpi.get() as i32 / 96;
                scroll_to(hwnd, state, state.scroll.get() - turned * step / 120);
            }
            // 右边空白处的滚动条。
            WM_LBUTTONDOWN => {
                let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                if let Some((top, long)) = state.thumb()
                    && x >= r.right - 14 * state.dpi.get() as i32 / 96
                {
                    // 点在滑块外时，先把滑块中间移过来。
                    let at = if (top..top + long).contains(&y) {
                        y - top
                    } else {
                        long / 2
                    };
                    state.pull.set(Some(at));
                    SetCapture(hwnd);
                    drag_bar(hwnd, state, y);
                }
            }
            WM_MOUSEMOVE if state.pull.get().is_some() => {
                drag_bar(hwnd, state, (lp.0 >> 16) as i16 as i32);
            }
            WM_LBUTTONUP if state.pull.get().is_some() => {
                let _ = ReleaseCapture();
            }
            WM_CAPTURECHANGED => state.pull.set(None),
            WM_TIMER if wp.0 == SLIDE_TIMER => {
                let mut slides = state.slides.borrow_mut();
                for (item, _) in slides.iter() {
                    let _ = InvalidateRect(Some(*item), None, false);
                }
                // 走完的再画最后一次就不管了，都走完时停下定时器。
                slides.retain(|s| s.1.elapsed() < SLIDE);
                if slides.is_empty() {
                    let _ = KillTimer(Some(hwnd), SLIDE_TIMER);
                }
            }
            // 开着窗口时切换了系统的深浅色或高对比度。
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
                if state.recolor() {
                    let all = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN;
                    let _ = RedrawWindow(Some(hwnd), None, None, all);
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_HSCROLL => post(WM_VALUE, position(hwnd) as usize),
            WM_COMMAND => {
                let (id, event) = (wp.0 as i32 & 0xFFFF, (wp.0 >> 16) as u32);
                if id == BOOK && event == LBN_SELCHANGE {
                    post(WM_BUTTON, BOOK as usize);
                    return LRESULT(0);
                }
                // 列表和编辑框的外框由窗口画，得到或失去焦点时跟着变。
                if id == BOOK && (event == LBN_SETFOCUS || event == LBN_KILLFOCUS)
                    || id == INPUT && (event == EN_SETFOCUS || event == EN_KILLFOCUS)
                {
                    if event == LBN_SETFOCUS {
                        reveal(hwnd, state, HWND(lp.0 as *mut _));
                    }
                    redraw_fields(hwnd, state);
                }
                if lp.0 != 0 && event != BN_CLICKED && event != BN_DOUBLECLICKED {
                    return LRESULT(0);
                }
                // 按回车时系统送来的是 IDOK，换成当前按钮。
                let focus = GetFocus();
                let item = if id != IDOK.0 || lp.0 != 0 || GetDlgCtrlID(focus) == INPUT {
                    GetDlgItem(Some(hwnd), id).ok()
                } else if GetDlgCtrlID(focus) != TRACK && IsChild(hwnd, focus).as_bool() {
                    Some(focus)
                } else {
                    None
                };
                match item {
                    Some(item) if !IsWindowEnabled(item).as_bool() => {}
                    Some(item) if !preview_button(hwnd, state, item) => {
                        post(WM_BUTTON, GetDlgCtrlID(item) as usize);
                    }
                    // Esc 没有对应的控件时也要能关闭。
                    None if id == CLOSE => post(WM_BUTTON, id as usize),
                    _ => {}
                }
            }
            WM_CLOSE => post(WM_BUTTON, CLOSE as usize),
            WM_ACTIVATE if state.stage.is_some() => {
                // 调整后可以切回文档观察桌面鱼，再激活设置时仍在透明覆盖层上方。
                let z = if wp.0 as u16 == WA_INACTIVE as u16 {
                    HWND_NOTOPMOST
                } else {
                    HWND_TOPMOST
                };
                let _ = SetWindowPos(
                    hwnd,
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_SETFOCUS => {
                let first = GetNextDlgTabItem(hwnd, None, false);
                if let Ok(first) = first {
                    let _ = SetFocus(Some(first));
                }
            }
            WM_PICTURE => {
                let Some(stage) = &state.stage else {
                    return LRESULT(0);
                };
                let new = stage.take();
                let redraw = |want: &dyn Fn(&Control) -> bool| {
                    for c in state.controls.borrow().iter().filter(|c| want(c)) {
                        let _ = InvalidateRect(Some(c.hwnd), None, false);
                    }
                };
                let mut pictures = state.pictures.borrow_mut();
                if let Some(next) = new.main {
                    if let Some(old) = pictures.main.replace(next) {
                        stage.recycle(old);
                    }
                    redraw(&|c| c.kind == Kind::Stage);
                }
                for (index, picture) in new.thumbs {
                    pictures.thumbs.retain(|t| t.0 != index);
                    pictures.thumbs.push((index, picture));
                    redraw(&|c| thumb_of(c) == Some(index));
                }
                // 重画格子时要读缩略图。
                drop(pictures);
                if state.status.replace(new.status) != new.status {
                    state.sync();
                }
            }
            // 按住标题那一栏可以拖动窗口。
            WM_NCHITTEST => {
                let mut at = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut at);
                let header = (state.header() * dpi_of(hwnd) as i32 + 48) / 96;
                let hit = if at.y < header { HTCAPTION } else { HTCLIENT };
                return LRESULT(hit as isize);
            }
            WM_DPICHANGED | WM_EXITSIZEMOVE | WM_DISPLAYCHANGE => {
                let mut to = RECT::default();
                let dpi = if msg == WM_DPICHANGED {
                    to = *(lp.0 as *const RECT);
                    wp.0 as u16 as u32
                } else {
                    let _ = GetWindowRect(hwnd, &mut to);
                    GetDpiForWindow(hwnd)
                };
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = GetMonitorInfoW(MonitorFromRect(&to, MONITOR_DEFAULTTONEAREST), &mut info);
                fit(hwnd, info.rcWork, dpi, |_, _, _| (to.left, to.top));
            }
            // 底色和线框在 WM_PAINT 里一次画好，不会闪。
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if let Some(canvas) = Canvas::new(dc, ps.rcPaint, state.theme.get().back) {
                    let mut all = RECT::default();
                    let _ = GetClientRect(hwnd, &mut all);
                    draw_back(canvas, state, all.right);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let item = HWND(lp.0 as *mut _);
                let found = state.controls.try_borrow().ok().and_then(|c| {
                    let c = c.iter().find(|c| c.hwnd == item)?;
                    Some((c.kind, c.page.is_none() && state.stage.is_some()))
                });
                let (kind, pinned) = (found.map(|f| f.0), found.is_some_and(|f| f.1));
                let theme = state.theme.get();
                let color = match kind {
                    // 顶栏的说明平时是“更改即时生效”，保存失败时换成警告。
                    Some(Kind::Note) if state.unsaved.get() && pinned => theme.warning,
                    Some(Kind::Feedback) if state.alarm.get() => theme.danger,
                    Some(Kind::Note | Kind::Foot | Kind::Detail | Kind::Feedback) => theme.muted,
                    _ => theme.text,
                };
                let dc = HDC(wp.0 as *mut _);
                SetTextColor(dc, colorref(color));
                SetBkColor(dc, colorref(theme.back));
                return LRESULT(state.back.get().0 as isize);
            }
            WM_DRAWITEM => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                if item.CtlType == ODT_LISTBOX {
                    draw_row(state, item);
                } else {
                    draw_button(state, item);
                }
                return LRESULT(1);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

/// 格子用哪张缩略图。
fn thumb_of(c: &Control) -> Option<usize> {
    match c.kind {
        Kind::Cell => usize::try_from(unsafe { GetDlgCtrlID(c.hwnd) } - CELL).ok(),
        Kind::Act => Some(ACTION_THUMBS + c.index),
        _ => None,
    }
}

/// 拖动滚动条，y 是光标的位置。
unsafe fn drag_bar(hwnd: HWND, state: &State, y: i32) {
    if let (Some(at), Some((_, long))) = (state.pull.get(), state.thumb()) {
        let (top, bottom) = state.rail();
        let to = (y - at - top) * state.reach() / (bottom - top - long).max(1);
        unsafe { scroll_to(hwnd, state, to) };
    }
}

/// 重画列表和编辑框的外框。
unsafe fn redraw_fields(hwnd: HWND, state: &State) {
    for d in state.decor.borrow().iter() {
        if d.shape == Shape::Field {
            let [x, y, w, h] = d.at;
            let y = y - state.scroll.get();
            let area = RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            let _ = unsafe { InvalidateRect(Some(hwnd), Some(&area), false) };
        }
    }
}

/// 窗口自己的部分：线和框、标题栏、滚动条。画布只盖住要重画的一块，坐标都要减去它的左上角。
unsafe fn draw_back(mut canvas: Canvas, state: &State, width: i32) {
    let theme = &state.theme.get();
    let scale = state.dpi.get() as f32 / 96.0;
    let (ox, oy) = (canvas.at.0 as f32, canvas.at.1 as f32);
    let place = |[x, y, w, h]: [i32; 4], up: i32| {
        let (l, t) = (x as f32 - ox, (y - up) as f32 - oy);
        [l, t, l + w as f32, t + h as f32]
    };
    let line = scale.round().max(1.0);
    let focus = unsafe { GetDlgCtrlID(GetFocus()) };
    for d in state.decor.borrow().iter() {
        if d.page.is_some_and(|p| p != state.page.get()) {
            continue;
        }
        let area = place(d.at, state.scroll.get());
        let radius = 8.0 * scale;
        match d.shape {
            Shape::Line => canvas.round(area, 0.0, theme.line),
            Shape::Segment => {
                canvas.round(area, radius, theme.soft);
                canvas.ring(area, radius, line, theme.stroke);
            }
            Shape::Field if focus == INPUT || focus == BOOK => {
                canvas.ring(area, radius, 1.5 * scale, theme.text);
            }
            Shape::Field => canvas.ring(area, radius, line, theme.stroke),
        }
    }
    // 标题栏盖住滚上来的线框。
    let edge = state.edge.get();
    if state.scroll.get() > 0 {
        canvas.round(place([0, 0, width, edge], 0), 0.0, theme.back);
    }
    let px = |v: i32| (v * state.dpi.get() as i32 + 48) / 96;
    if state.stage.is_some() {
        let rule = [px(PAD), edge - px(1), width - 2 * px(PAD), px(1)];
        canvas.round(place(rule, 0), 0.0, theme.line);
    }
    let size = px(ICON.min(state.header() - 12));
    // 标题的位置按 `ICON` 留的，图标矮一些时居中。
    let (x, y) = (px(PAD) + px(ICON) / 2, px(state.header()) / 2);
    if canvas.at.0 < x + size && canvas.at.1 < y + size {
        canvas.fish(x as f32 - ox, y as f32 - oy, size);
    }
    if let Some((top, long)) = state.thumb() {
        // 让开伸到右边距里的滑杆。
        let bar = [width - px(7), top, px(4), long];
        canvas.round(place(bar, 0), 2.0 * scale, theme.track);
    }
}

/// 收藏列表的一行：名字和品种在左，正在用的那条右侧有标记。
unsafe fn draw_row(state: &State, item: &DRAWITEMSTRUCT) {
    unsafe {
        let theme = &state.theme.get();
        let has = |flag: ODS_FLAGS| item.itemState.0 & flag.0 != 0;
        let Some(mut canvas) = Canvas::new(item.hDC, item.rcItem, theme.back) else {
            return;
        };
        // 空列表得到焦点时没有行。
        if item.itemID == u32::MAX {
            return;
        }
        let ask = |message, to: isize| {
            let index = Some(WPARAM(item.itemID as usize));
            SendMessageW(item.hwndItem, message, index, Some(LPARAM(to))).0
        };
        let mut text = vec![0u16; ask(LB_GETTEXTLEN, 0).max(0) as usize + 1];
        let len = ask(LB_GETTEXT, text.as_mut_ptr() as isize).max(0) as usize;
        text.truncate(len);

        let scale = dpi_of(item.hwndItem) as f32 / 96.0;
        let (w, h) = (canvas.w as f32, canvas.h as f32);
        let px = |v: f32| (v * scale).round();
        let disabled = has(ODS_DISABLED);
        let chosen = has(ODS_SELECTED) && !disabled;
        let area = [0.0, px(1.0), w, h - px(1.0)];
        let radius = 6.0 * scale;
        let mut color = if disabled { theme.muted } else { theme.text };
        if chosen && theme.contrast {
            canvas.round(area, radius, theme.accent);
            color = theme.on_accent;
        } else if chosen {
            canvas.round(area, radius, mix(theme.back, theme.accent, 0.12));
            let bar = [0.0, (h - px(18.0)) / 2.0, px(3.0), (h + px(18.0)) / 2.0];
            canvas.round(bar, 1.5 * scale, theme.accent);
        }
        let fonts = state.fonts.borrow();
        let mut right = canvas.w - px(12.0) as i32;
        let mark: Vec<u16> = CURRENT.encode_utf16().collect();
        if text.ends_with(&mark) {
            text.truncate(text.len() - mark.len());
            let mut label: Vec<u16> = CURRENT.trim_start_matches(" · ").encode_utf16().collect();
            let wide = canvas.wide(fonts.tiny, &mut label) + px(16.0) as i32;
            let pill = [(right - wide) as f32, px(7.0), right as f32, h - px(7.0)];
            canvas.ring(
                pill,
                h,
                1.0 * scale,
                if chosen { color } else { theme.muted },
            );
            let at = RECT {
                left: right - wide,
                top: 0,
                right,
                bottom: canvas.h,
            };
            canvas.text(fonts.tiny, color, &mut label, at, DT_CENTER);
            right -= wide + px(8.0) as i32;
        }
        let at = RECT {
            left: px(12.0) as i32,
            top: 0,
            right,
            bottom: canvas.h,
        };
        canvas.text(fonts.text, color, &mut text, at, DT_LEFT);
    }
}

unsafe fn draw_button(state: &State, item: &DRAWITEMSTRUCT) {
    unsafe {
        let theme = &state.theme.get();
        let has = |flag: ODS_FLAGS| item.itemState.0 & flag.0 != 0;
        let controls = state.controls.borrow();
        let Some(control) = controls.iter().find(|c| c.hwnd == item.hwndItem) else {
            return;
        };
        // “取消”之类的按钮也用关闭的编号，只有右上角那个画成叉号。
        let kind = control.kind;
        // 分段控件里的按钮下面是底槽。
        let under = if kind.segment() {
            theme.soft
        } else {
            theme.back
        };
        let Some(mut canvas) = Canvas::new(item.hDC, item.rcItem, under) else {
            return;
        };
        let scale = dpi_of(item.hwndItem) as f32 / 96.0;
        let (w, h) = (canvas.w as f32, canvas.h as f32);
        let last = controls.iter().rev().find(|c| c.kind == Kind::Button);
        let decisive = last.is_some_and(|c| c.hwnd == item.hwndItem);
        let danger = control.danger;
        let primary = decisive && !danger;
        let close = kind == Kind::Close;
        let flat = kind.segment()
            || matches!(
                kind,
                Kind::Switch | Kind::Option | Kind::Loop | Kind::Tab | Kind::Check | Kind::Close
            );
        let disabled = has(ODS_DISABLED);
        let chosen = state.on(control);
        let picked = chosen && (kind.segment() || kind == Kind::Cell);
        // 正在播放的动作和随机播放是临时的，与选中的设置区分开。
        let live = chosen && matches!(kind, Kind::Act | Kind::Random);
        let tint = mix(theme.back, theme.accent, 0.12);
        let line = scale.round().max(1.0);

        let mut text = match kind {
            _ if disabled => theme.faint,
            _ if primary => theme.on_accent,
            _ if danger => theme.danger,
            Kind::Close => theme.muted,
            Kind::Tab | Kind::Check if !chosen => theme.muted,
            _ => theme.text,
        };
        let mut fill = match kind {
            _ if disabled && flat => under,
            _ if disabled => mix(theme.back, theme.soft, 0.5),
            _ if primary => theme.accent,
            _ if decisive => mix(theme.back, theme.danger, 0.08),
            _ if picked => tint,
            _ if flat => under,
            _ => theme.soft,
        };
        // 描边的颜色和粗细。
        let border = match kind {
            _ if disabled && picked => Some((theme.faint, line)),
            _ if disabled && !flat => Some((theme.line, line)),
            _ if primary => None,
            _ if decisive => Some((theme.danger, 1.5 * scale)),
            Kind::Cell if picked => Some((theme.accent, 2.0 * scale)),
            _ if picked => Some((theme.accent, 1.5 * scale)),
            Kind::Act if live => Some((theme.accent, 1.5 * scale)),
            _ if flat => None,
            Kind::Cell | Kind::Act | Kind::Card => Some((theme.card, line)),
            _ => Some((theme.stroke, line)),
        };
        if !disabled {
            if has(ODS_SELECTED) {
                fill = mix(fill, theme.text, if flat { 0.12 } else { 0.18 });
            } else if state.hover.get() == item.hwndItem {
                fill = mix(fill, theme.text, if flat { 0.05 } else { 0.08 });
            }
        }
        if theme.contrast && picked && !disabled {
            (fill, text) = (theme.accent, theme.on_accent);
        }

        let mut radius = if kind.segment() { 6.0 } else { 8.0 } * scale;
        // 键盘操作时才显示焦点框。焦点框在外，选中框在内，键盘移到当前选择上时两个状态都看得见。
        let mut area = [0.0, 0.0, w, h];
        if has(ODS_FOCUS) && !has(ODS_NOFOCUSRECT) {
            canvas.ring(area, radius, 2.0 * scale, theme.text);
            let inset = 3.0 * scale;
            area = [inset, inset, w - inset, h - inset];
            radius -= inset;
        }
        if fill != under {
            canvas.round(area, radius, fill);
        }
        if let Some((color, thick)) = border {
            canvas.ring(area, radius, thick, color);
        }
        if close {
            let (cx, cy, r) = (w / 2.0, h / 2.0, 5.0 * scale);
            let thick = 1.3 * scale;
            canvas.stroke((cx - r, cy - r), (cx + r, cy + r), thick, text);
            canvas.stroke((cx - r, cy + r), (cx + r, cy - r), thick, text);
            return;
        }

        let fonts = state.fonts.borrow();
        let mut font = fonts.of(kind);
        let px = |v: f32| (v * scale).round() as i32;
        let mut at = RECT {
            right: canvas.w,
            bottom: canvas.h,
            ..Default::default()
        };
        let mut align = DT_CENTER;
        let mut caption = state.caption(control);
        let accent = if disabled { theme.faint } else { theme.accent };
        match kind {
            Kind::Tab if chosen => {
                // 选中的标签加粗，下划线与字同宽。
                let side = 16.0 * scale;
                let bar = [side, h - 3.0 * scale, w - side, h];
                canvas.round(bar, 1.5 * scale, theme.accent);
            }
            Kind::Tab => font = fonts.text,
            Kind::Switch | Kind::Option | Kind::Loop => {
                let t = state.slide(control.hwnd, chosen);
                let left = w - (SWITCH.0 + BLEED) as f32 * scale;
                let top = (h - SWITCH.1 as f32 * scale) / 2.0;
                draw_switch(&mut canvas, theme, scale, (left, top), t, disabled);
                at.left = px(BLEED as f32);
                at.right = left as i32 - px(4.0);
                align = DT_LEFT;
            }
            Kind::Card => {
                let side = 12.0 * scale;
                let t = state.slide(control.hwnd, chosen);
                let left = w - side - SWITCH.0 as f32 * scale;
                // 名字和说明作为一组上下居中，开关对着名字。
                let (first, second) = (22.0 * scale, 20.0 * scale);
                let top = (h - first - second - 4.0 * scale) / 2.0;
                let drop = (first - SWITCH.1 as f32 * scale) / 2.0;
                draw_switch(&mut canvas, theme, scale, (left, top + drop), t, disabled);
                let mut detail: Vec<u16> = control.detail.encode_utf16().collect();
                let below = RECT {
                    left: side as i32,
                    top: (top + first + 4.0 * scale) as i32,
                    right: canvas.w - px(6.0),
                    bottom: (top + first + 4.0 * scale + second) as i32,
                };
                let quiet = if disabled { theme.faint } else { theme.muted };
                canvas.text(fonts.note, quiet, &mut detail, below, DT_LEFT);
                at = RECT {
                    left: side as i32,
                    top: top as i32,
                    right: left as i32,
                    bottom: (top + first) as i32,
                };
                align = DT_LEFT;
            }
            Kind::Check => {
                caption = if chosen { "已加入" } else { "未加入" };
                let mut label: Vec<u16> = caption.encode_utf16().collect();
                let gap = px(6.0);
                let wide = px(CHECK_BOX as f32) + gap + canvas.wide(font, &mut label);
                let left = (canvas.w - wide) / 2;
                draw_check(&mut canvas, theme, scale, left as f32, chosen, disabled);
                at.left = left + px(CHECK_BOX as f32) + gap;
                align = DT_LEFT;
            }
            Kind::Cell | Kind::Act => {
                let pictures = state.pictures.borrow();
                let index = thumb_of(control);
                if let Some((_, p)) = pictures.thumbs.iter().find(|t| Some(t.0) == index) {
                    // 上边让开焦点和选中两道框。
                    let left = (canvas.w - p.width as i32) / 2;
                    canvas.picture(p, left, px(5.0));
                }
                let high = if kind == Kind::Act {
                    21
                } else {
                    state.metrics().fish_text - 6
                };
                at.bottom = canvas.h - px(5.0);
                at.top = at.bottom - px(high as f32);
                if live {
                    let (x, y) = (15.0 * scale, 15.0 * scale);
                    let r = 8.0 * scale;
                    canvas.round([x - r, y - r, x + r, y + r], r, accent);
                    canvas.media(x + 0.7 * scale, y, 7.0 * scale, false, theme.on_accent);
                }
            }
            Kind::Random => {
                let mut label: Vec<u16> = caption.encode_utf16().collect();
                let (icon, gap) = (10.0 * scale, px(8.0));
                let wide = icon as i32 + gap + canvas.wide(font, &mut label);
                let left = (canvas.w - wide) / 2;
                let x = left as f32 + icon / 2.0;
                canvas.media(x, h / 2.0, icon, chosen, accent);
                at.left = left + icon as i32 + gap;
                align = DT_LEFT;
            }
            Kind::Drop => {
                canvas.chevron(w - 17.0 * scale, h / 2.0, scale, text);
                at.left = px(12.0);
                at.right -= px(ARROW as f32);
                align = DT_LEFT;
            }
            Kind::Beside if control.page.is_none() => {
                canvas.chevron(w - 17.0 * scale, h / 2.0, scale, text);
                at.left = px(12.0);
                align = DT_LEFT;
            }
            _ => {}
        }
        let mut caption: Vec<u16> = caption.encode_utf16().collect();
        canvas.text(font, text, &mut caption, at, align);
    }
}

/// 开关，(l, t) 是左上角。关着时只有轮廓，开着时是实心，t 是滑到哪里：0 是关，1 是开。
fn draw_switch(
    canvas: &mut Canvas,
    theme: &Theme,
    scale: f32,
    (l, top): (f32, f32),
    t: f32,
    disabled: bool,
) {
    let (long, high) = (SWITCH.0 as f32 * scale, SWITCH.1 as f32 * scale);
    let area = [l, top, l + long, top + high];
    let (on, off, dot) = if disabled {
        (theme.faint, theme.faint, theme.back)
    } else {
        (theme.accent, theme.off, theme.on_accent)
    };
    if t < 1.0 {
        canvas.ring(area, high / 2.0, 1.5 * scale, off);
    }
    if t > 0.0 {
        // 滑动时颜色从圆点那头铺开，不逐像素调整个画布的透明度。
        let reach = l + high + (long - high) * t;
        canvas.round([l, top, reach, top + high], high / 2.0, on);
    }
    let r = (6.0 + t) * scale;
    let x = l + high / 2.0 + (long - high) * t;
    let y = top + high / 2.0;
    canvas.round([x - r, y - r, x + r, y + r], r, mix(off, dot, t));
}

/// 左侧的勾选框：勾上是实心带对勾，没勾是空框。
fn draw_check(canvas: &mut Canvas, theme: &Theme, scale: f32, l: f32, on: bool, disabled: bool) {
    let size = CHECK_BOX as f32 * scale;
    let t = ((canvas.h as f32 - size) / 2.0).round();
    let area = [l, t, l + size, t + size];
    let (full, empty, mark) = if disabled {
        (theme.faint, theme.faint, theme.back)
    } else {
        (theme.accent, theme.off, theme.on_accent)
    };
    if !on {
        return canvas.ring(area, 4.0 * scale, 1.5 * scale, empty);
    }
    canvas.round(area, 4.0 * scale, full);
    // 对勾是两段短线。
    let points =
        [(0.24, 0.52), (0.43, 0.71), (0.77, 0.32)].map(|(x, y)| (l + size * x, t + size * y));
    canvas.stroke(points[0], points[1], 1.8 * scale, mark);
    canvas.stroke(points[1], points[2], 1.8 * scale, mark);
}

/// 选字期间，回车和 Esc 属于输入法，不能先递交或关闭小窗口。
unsafe extern "system" fn on_input(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if let Some(state) = GetParent(hwnd).ok().and_then(|p| State::of(p)) {
            match msg {
                WM_IME_STARTCOMPOSITION => state.composing.set(true),
                WM_IME_ENDCOMPOSITION | WM_KILLFOCUS => state.composing.set(false),
                WM_GETDLGCODE if state.composing.get() => {
                    return LRESULT(
                        DefSubclassProc(hwnd, msg, wp, lp).0 | DLGC_WANTALLKEYS as isize,
                    );
                }
                _ => {}
            }
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// 按钮：鼠标移上去时变色。
unsafe extern "system" fn on_button(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if !matches!(
            msg,
            WM_SETFOCUS | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_ERASEBKGND
        ) {
            return DefSubclassProc(hwnd, msg, wp, lp);
        }
        if let Some((parent, state)) = GetParent(hwnd).ok().and_then(|p| Some((p, State::of(p)?))) {
            match msg {
                // 方向键移到哪个标签就换到哪一页。
                WM_SETFOCUS => {
                    let tab = state
                        .controls
                        .borrow()
                        .iter()
                        .find(|c| c.hwnd == hwnd && c.kind == Kind::Tab)
                        .map(|c| c.index);
                    if let Some(page) = tab.filter(|&p| p != state.page.get()) {
                        show_page(parent, state, page);
                    }
                    reveal(parent, state, hwnd);
                }
                WM_MOUSEMOVE if state.hover.get() != hwnd => hover(state, hwnd),
                WM_MOUSELEAVE => {
                    state.hover.set(HWND::default());
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                WM_ERASEBKGND => return LRESULT(1),
                _ => {}
            }
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// 光标刚移到这个控件上：变色，并在离开时收到通知。
unsafe fn hover(state: &State, hwnd: HWND) {
    state.hover.set(hwnd);
    unsafe {
        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        });
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// 预览区：显示主线程画好的鱼。转着看时按住拖动旋转，逗一逗时光标交给鱼。
unsafe extern "system" fn on_stage(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        let state = GetParent(hwnd).ok().and_then(|p| State::of(p));
        let Some((state, stage)) = state.and_then(|s| Some((s, s.stage.as_ref()?))) else {
            return DefSubclassProc(hwnd, msg, wp, lp);
        };
        let at = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        let wanted = stage.wanted();
        let teasing = wanted.mode == Mode::Tease;
        let point = (at.0 as f64, at.1 as f64);
        let touch = state.touch.get();
        match msg {
            // 静态文字默认让鼠标穿过去。
            WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SETCURSOR => {
                let shape = if teasing && !state.status.get().held {
                    IDC_ARROW
                } else {
                    IDC_SIZEALL
                };
                SetCursor(LoadCursorW(None, shape).ok());
                return LRESULT(1);
            }
            WM_LBUTTONDOWN if !teasing => {
                SetCapture(hwnd);
                state.grab.set(at);
                stage.hold(true);
            }
            WM_LBUTTONDOWN if touch.grab && (touch.on || wanted.trial) => {
                SetCapture(hwnd);
                stage.press(point);
            }
            WM_MOUSEMOVE if teasing => {
                if GetCapture() == hwnd {
                    stage.pull(point, false);
                }
                if touch.reads() || wanted.trial && touch.parts.contains(&true) {
                    stage.point(Some(point));
                    watch_leave(hwnd);
                }
            }
            WM_MOUSEMOVE if GetCapture() == hwnd => {
                let (x, y) = state.grab.replace(at);
                let scale = 0.012 * 96.0 / dpi_of(hwnd) as f32;
                stage.drag((at.0 - x) as f32 * scale, (at.1 - y) as f32 * scale);
            }
            WM_MOUSELEAVE => stage.point(None),
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), 1);
                stage.point(None);
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                if teasing {
                    stage.pull(point, true);
                }
                let _ = ReleaseCapture();
            }
            WM_CAPTURECHANGED => stage.lost_capture(),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                if let Some(canvas) = Canvas::new(dc, r, state.theme.get().back) {
                    draw_stage(canvas, state, dpi_of(hwnd) as f32 / 96.0);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            _ => return DefSubclassProc(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

/// 光标离开预览区时收到 `WM_MOUSELEAVE`。
///
/// 光标本来就不在上面（脚本直接发来的消息）时，系统会立刻说它离开了，改用定时器收走。
unsafe fn watch_leave(hwnd: HWND) {
    unsafe {
        let at = GetMessagePos();
        let at = POINT {
            x: at as i16 as i32,
            y: (at >> 16) as i16 as i32,
        };
        if WindowFromPoint(at) == hwnd {
            let _ = KillTimer(Some(hwnd), 1);
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            });
        } else {
            SetTimer(Some(hwnd), 1, LINGER, None);
        }
    }
}

/// 预览区左下角的提示。
fn hint_text(mode: Mode, zoom: f32, grab: bool) -> String {
    let percent = (zoom * 100.0).round() as i32;
    // 转着看时镜头跟随姿态，逐帧更新百分比会让数字不停跳动。
    match mode {
        Mode::Look if percent >= 99 => "实际大小 · 拖动旋转".into(),
        Mode::Look => "自动缩放 · 拖动旋转".into(),
        Mode::Tease => {
            let tip = if grab {
                "轻点鱼身，按住拖动"
            } else {
                "移动鼠标逗逗它"
            };
            if percent >= 99 {
                format!("{tip} · 和桌面上一样大")
            } else {
                format!("{tip} · 缩放 {percent}%")
            }
        }
    }
}

unsafe fn draw_stage(mut canvas: Canvas, state: &State, scale: f32) {
    let theme = &state.theme.get();
    let (w, h) = (canvas.w, canvas.h);
    let [top, bottom] = theme.water;
    for (y, row) in canvas.pixels().chunks_mut(w as usize).enumerate() {
        row.fill(pack(mix(top, bottom, y as f32 / h as f32)));
    }
    let wanted = state.stage.as_ref().map(|s| s.wanted()).unwrap_or_default();
    let pictures = state.pictures.borrow();
    let mut hint = "预览马上就好".to_string();
    if let Some(p) = &pictures.main {
        // 缩放比例刚变时，图的大小可能还没跟上。
        canvas.picture(p, (w - p.width as i32) / 2, (h - p.height as i32) / 2);
        hint = match wanted.mode {
            Mode::Tease if !state.touch.get().any() => "请先在“互动”页打开至少一种反应".into(),
            Mode::Tease if wanted.trial => "仅在预览区试玩，桌面鼠标互动已关闭".into(),
            Mode::Tease if !state.touch.get().on => {
                "鼠标互动已关闭。点“仅在这里试玩”可单独体验".into()
            }
            _ => hint_text(wanted.mode, p.zoom, state.touch.get().grab),
        };
    }
    canvas.trim(12.0 * scale, theme.back);
    let line = scale.round().max(1.0);
    let rim = [0.0, 0.0, w as f32, h as f32];
    canvas.ring(rim, 12.0 * scale, line, theme.shore);
    let font = state.fonts.borrow().tiny;
    if let Some(status) = status_text(wanted.show, state.status.get()) {
        let mut status: Vec<u16> = status.encode_utf16().collect();
        let wide = unsafe { canvas.wide(font, &mut status) };
        let (left, top) = ((10.0 * scale) as i32, (10.0 * scale) as i32);
        let area = RECT {
            left,
            top,
            right: left + wide + (20.0 * scale) as i32,
            bottom: top + (24.0 * scale) as i32,
        };
        let pill = [area.left, area.top, area.right, area.bottom].map(|v| v as f32);
        canvas.round(pill, 12.0 * scale, theme.back);
        canvas.ring(pill, 12.0 * scale, line, theme.shore);
        unsafe { canvas.text(font, theme.text, &mut status, area, DT_CENTER) };
    }
    let area = RECT {
        left: (14.0 * scale) as i32,
        top: h - (32.0 * scale) as i32,
        right: w,
        bottom: h - (10.0 * scale) as i32,
    };
    let mut hint: Vec<u16> = hint.encode_utf16().collect();
    unsafe {
        canvas.text(
            font,
            mix(theme.muted, theme.text, 0.35),
            &mut hint,
            area,
            DT_LEFT,
        )
    };
}

/// 滑块：外观和鼠标操作自己处理，键盘和数值沿用系统滑块。
unsafe extern "system" fn on_track(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        let Some((parent, state)) = GetParent(hwnd).ok().and_then(|p| Some((p, State::of(p)?)))
        else {
            return DefSubclassProc(hwnd, msg, wp, lp);
        };
        let ask = |message| SendMessageW(hwnd, message, None, None).0 as i32;
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_LBUTTONDOWN | WM_MOUSEMOVE
                if msg == WM_LBUTTONDOWN || GetCapture() == hwnd && wp.0 & 1 != 0 =>
            {
                if msg == WM_LBUTTONDOWN {
                    let _ = SetFocus(Some(hwnd));
                    SetCapture(hwnd);
                }
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let end = END * dpi_of(hwnd) as f32 / 96.0;
                let (low, high) = (ask(TBM_GETRANGEMIN), ask(TBM_GETRANGEMAX));
                let t = (lp.0 as i16 as f32 - end) / (r.right as f32 - 2.0 * end);
                let mut to = low + ((high - low) as f32 * t.clamp(0.0, 1.0)).round() as i32;
                // 默认大小附近稍稍吸住，容易对准。
                if (to - state.mark.get()).abs() <= 2 {
                    to = state.mark.get();
                }
                if to != ask(TBM_GETPOS) {
                    SendMessageW(hwnd, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(to as isize)));
                    SendMessageW(parent, WM_HSCROLL, None, Some(LPARAM(hwnd.0 as isize)));
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE if state.hover.get() != hwnd => {
                hover(state, hwnd);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                state.hover.set(HWND::default());
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            // 内容能滚动时，滚轮经过这里不该改掉大小。
            WM_MOUSEWHEEL if state.reach() > 0 => SendMessageW(parent, msg, Some(wp), Some(lp)),
            WM_PAINT => {
                // 系统只要求重画它自己的拇指，比这里画的小鱼矮，会留下残影。
                let _ = InvalidateRect(Some(hwnd), None, false);
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                if let Some(canvas) = Canvas::new(dc, r, state.theme.get().back) {
                    let (low, high) = (ask(TBM_GETRANGEMIN), ask(TBM_GETRANGEMAX));
                    // 系统记录着是否该显示键盘焦点。
                    let hidden = ask(WM_QUERYUISTATE) as u32 & UISF_HIDEFOCUS != 0;
                    let focused = GetFocus() == hwnd && !hidden;
                    draw_track(canvas, state, hwnd, (low, high, ask(TBM_GETPOS)), focused);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
                let result = DefSubclassProc(hwnd, msg, wp, lp);
                if msg == WM_SETFOCUS {
                    reveal(parent, state, hwnd);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                result
            }
            _ => DefSubclassProc(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn draw_track(
    mut canvas: Canvas,
    state: &State,
    hwnd: HWND,
    (low, high, now): (i32, i32, i32),
    focused: bool,
) {
    let theme = &state.theme.get();
    let scale = unsafe { dpi_of(hwnd) } as f32 / 96.0;
    let (left, right) = (END * scale, canvas.w as f32 - END * scale);
    let part = |v: i32| (v - low) as f32 / (high - low).max(1) as f32;
    let at = |v: i32| left + (right - left) * part(v);
    let (y, half) = (22.0 * scale, 2.0 * scale);
    canvas.round(
        [left - half, y - half, right + half, y + half],
        half,
        theme.track,
    );
    // 默认大小处的刻度。
    let mark = state.mark.get();
    let (x, thick, tall) = (at(mark), scale, 5.0 * scale);
    canvas.round(
        [x - thick, y - tall, x + thick, y + tall],
        thick,
        theme.track,
    );
    canvas.round(
        [left - half, y - half, at(now) + half, y + half],
        half,
        theme.accent,
    );
    // 拇指就是那条鱼，跟着变大变小。
    let size = (20.0 + 16.0 * part(now)) * scale;
    let ring = |canvas: &mut Canvas, r: f32, color| {
        let x = at(now);
        canvas.round([x - r, y - r, x + r, y + r], r, color);
    };
    let held = unsafe { GetCapture() } == hwnd;
    if focused {
        ring(&mut canvas, size / 2.0 + 4.0 * scale, theme.text);
    } else if held || state.hover.get() == hwnd {
        let strength = if held { 1.0 } else { 0.45 };
        let color = mix(theme.back, theme.accent, strength);
        ring(&mut canvas, size / 2.0 + 4.0 * scale, color);
    }
    ring(&mut canvas, size / 2.0 + 2.0 * scale, theme.back);
    canvas.fish(at(now), y, size.round() as i32);

    let fonts = state.fonts.borrow();
    let wide = 40.0 * scale;
    for (v, align) in [(low, DT_LEFT), (mark, DT_CENTER), (high, DT_RIGHT)] {
        // 两端的数字与滑轨对齐，不超出窗口。
        let x = at(v).clamp(left - half + wide / 2.0, right + half - wide / 2.0);
        let area = RECT {
            left: (x - wide / 2.0) as i32,
            top: (44.0 * scale) as i32,
            right: (x + wide / 2.0) as i32,
            bottom: (62.0 * scale) as i32,
        };
        let mut text: Vec<u16> = format!("{v}%").encode_utf16().collect();
        unsafe { canvas.text(fonts.tiny, theme.muted, &mut text, area, align) };
    }
}

#[cfg(test)]
mod tests {
    use super::super::tray::fish_panel;
    use super::*;
    use crate::render::Preview;
    use crate::settings::{Edit, NAME_UNITS, Settings};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };

    const DESKTOP_PAGE: usize = 3;

    fn build() -> Panel {
        fish_panel(Panel::build).unwrap()
    }

    fn state(panel: &Panel) -> &State {
        unsafe { State::of(panel.0) }.unwrap()
    }

    fn rect(hwnd: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
        r
    }

    /// 一行文字在这种字体下有多宽。
    fn wide(panel: &Panel, kind: Kind, text: &str) -> i32 {
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT::default();
        unsafe {
            let dc = GetDC(Some(panel.0));
            let old = SelectObject(dc, state(panel).fonts.borrow().of(kind).into());
            let flags = DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX;
            DrawTextW(dc, &mut text, &mut r, flags);
            SelectObject(dc, old);
            ReleaseDC(Some(panel.0), dc);
        }
        r.right
    }

    /// 控件里的字加上画的图形是否放得下。
    fn check_text(panel: &Panel, c: &Control, w: i32, h: i32, dpi: u32) {
        let px = |v: i32| v * dpi as i32 / 96;
        let fits = |text: &str, spare: i32| {
            let need = wide(panel, c.kind, text) + px(spare);
            assert!(need <= w, "{dpi} DPI：“{text}”要 {need}，只有 {w}");
        };
        match c.kind {
            Kind::Switch | Kind::Option | Kind::Loop => {
                fits(&c.caption, 2 * BLEED + SWITCH.0 + 4);
            }
            Kind::Card => {
                fits(&c.caption, 2 * 12 + SWITCH.0);
                let need = wide(panel, Kind::Note, &c.detail) + px(12 + 6);
                assert!(need <= w, "{dpi} DPI：“{}”要 {need}，只有 {w}", c.detail);
            }
            Kind::Check => {
                for label in ["已加入", "未加入"] {
                    fits(label, CHECK_BOX + 6 + 2 * 5);
                }
            }
            Kind::Cell | Kind::Act => fits(&c.caption, 2 * 5),
            Kind::Mode if c.index == 1 => {
                for label in [&*c.caption, "仅在这里试玩", "停止试玩", "未选互动"] {
                    fits(label, 8);
                }
            }
            Kind::Drop => fits(&c.caption, 12 + ARROW),
            Kind::Random => {
                for label in ["随机播放", "停止随机", "未选动作"] {
                    fits(label, 10 + 8 + 8);
                }
            }
            Kind::Command
            | Kind::Pair
            | Kind::Beside
            | Kind::Button
            | Kind::Choice
            | Kind::Mode
            | Kind::Stop => fits(&c.caption, 8),
            Kind::Tab => fits(&c.caption, 16),
            Kind::Title
            | Kind::Heading
            | Kind::Note
            | Kind::Foot
            | Kind::Detail
            | Kind::Group
            | Kind::Summary
            | Kind::Feedback => {
                let ruler = Ruler {
                    dc: unsafe { GetDC(Some(panel.0)) },
                    fonts: &state(panel).fonts.borrow(),
                    dpi,
                    places: RefCell::default(),
                    decor: RefCell::default(),
                };
                let (need_w, need_h) = ruler.measure(c, w);
                unsafe { ReleaseDC(Some(panel.0), ruler.dc) };
                assert!(need_w <= w && need_h <= h, "{dpi} DPI：{}", c.caption);
            }
            _ => {}
        }
    }

    #[test]
    fn fits_portrait_short_and_mixed_dpi_work_areas() {
        let panel = build();
        for (x, y, w, h, dpi) in [
            (-1080, 0, 1080, 1848, 144),
            (0, -1280, 720, 1232, 192),
            (0, 0, 1280, 648, 144),
            (0, 0, 1366, 720, 96),
            (1920, 0, 1920, 1008, 144),
            (0, 0, 3840, 2064, 192),
        ] {
            let work = RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            for origin in [(x - 500, y - 100), (x + w - 10, y + h - 10)] {
                unsafe { fit(panel.0, work, dpi, |_, _, _| origin) };
                let r = rect(panel.0);
                let gap = 12 * dpi as i32 / 96;
                assert!(r.left >= x + gap && r.top >= y + gap);
                assert!(r.right <= work.right - gap && r.bottom <= work.bottom - gap);
                if w >= 1366 {
                    assert_eq!(state(&panel).dpi.get(), dpi);
                }
                assert_eq!(
                    r.right - r.left,
                    (state(&panel).width * state(&panel).dpi.get() as i32 + 48) / 96
                );
            }
        }
    }

    /// 缩放比例不变，依次用标准布局、紧凑布局和滚动。
    #[test]
    fn small_screens_keep_the_system_text_size() {
        let panel = build();
        let state = state(&panel);
        for (w, h, dpi, dense, scrolls) in [
            (1920, 1080, 144, false, false),
            (1366, 768, 120, true, false),
            (1920, 1080, 192, true, true),
        ] {
            let work = RECT {
                right: w,
                bottom: h - 48 * dpi as i32 / 96,
                ..Default::default()
            };
            unsafe { fit(panel.0, work, dpi, |_, _, gap| (gap, gap)) };
            assert_eq!(state.dpi.get(), dpi, "{w}×{h}");
            assert_eq!(state.dense.get(), dense, "{w}×{h}");
            assert_eq!(state.reach() > 0, scrolls, "{w}×{h}");
        }
        // 滚到底时最后一行整个露出来，标题栏不动，滚上去的部分被裁掉。
        let top = |id| unsafe { rect(GetDlgItem(Some(panel.0), id).unwrap()).top };
        let window = rect(panel.0);
        let (tab, view) = (top(400), top(204));
        unsafe { scroll_to(panel.0, state, i32::MAX) };
        assert_eq!(top(400), tab);
        assert!(view > window.top && top(204) < window.top);
        let last = unsafe { GetDlgItem(Some(panel.0), CELL + 12).unwrap() };
        assert!(rect(last).bottom < window.bottom);
        let edge = window.top + state.edge.get();
        let (mut whole, mut part) = (0, 0);
        for &(item, ..) in state.places.borrow().iter().filter(|p| !p.2) {
            let (place, mut shown) = (rect(item), RECT::default());
            match unsafe { GetWindowRgnBox(item, &mut shown) } {
                // 没有区域，整个可见。
                GDI_REGION_TYPE(0) if place.bottom <= window.top => whole += 1,
                GDI_REGION_TYPE(0) => assert!(place.top >= edge),
                _ => {
                    assert_eq!(place.top + shown.top, edge);
                    part += 1;
                }
            }
        }
        assert!(whole > 0 && part > 0);
        // 借用父窗口画布的控件不受区域约束。
        for c in state.controls.borrow().iter() {
            let style = unsafe { GetClassLongPtrW(c.hwnd, GCL_STYLE) } as u32;
            assert_eq!(style & CS_PARENTDC.0, 0, "{}", c.caption);
        }
        // 键盘移到看不见的控件时滚回来。
        let first = unsafe { GetDlgItem(Some(panel.0), 204).unwrap() };
        unsafe { reveal(panel.0, state, first) };
        assert!(top(204) >= window.top + state.edge.get());
        unsafe { reveal(panel.0, state, last) };
        assert!(rect(last).bottom <= window.bottom);
        // 换页从头看起。
        click(&panel, 403);
        assert_eq!(state.scroll.get(), 0);
    }

    #[test]
    fn every_command_is_a_tab_stop_of_its_own() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        click(&panel, 404);
        let item = |id| unsafe { GetDlgItem(Some(panel.0), id).unwrap() };
        // 看得见的窗口才会停留，这里只看样式。
        for id in (500..=507).chain([460]) {
            let style = unsafe { GetWindowLongPtrW(item(id), GWL_STYLE) } as u32;
            assert_ne!(style & WS_TABSTOP.0, 0, "{id} 不能用 Tab 键到达");
        }
    }

    #[test]
    fn deleting_starts_on_cancel_and_never_looks_like_the_main_action() {
        let buttons = [(CLOSE, "取消"), (203, "清除并退出")];
        let panel = Panel::build("清除？", 400, &[Item::Danger(&buttons)]).unwrap();
        unsafe { layout(panel.0, 96) };
        let first = unsafe { GetNextDlgTabItem(panel.0, None, false) }.unwrap();
        assert_eq!(unsafe { GetDlgCtrlID(first) }, CLOSE);
        let controls = state(&panel).controls.borrow();
        let risky: Vec<_> = controls.iter().filter(|c| c.danger).collect();
        assert!(risky.len() == 1 && risky[0].caption == "清除并退出");
    }

    #[test]
    fn nothing_overlaps_or_gets_cut_off() {
        let panel = build();
        panel.caption(461, "显示器一二三四五六七八九十十一二…");
        panel.caption(464, "小鱼已收起，计时还剩 30 分钟，指定屏幕未连接");
        panel.caption(465, "大正三色偏爱抬头破水和盘旋");
        panel.caption(467, "截图隐藏未完全生效（点此取消）");
        panel.caption(468, "快捷键 Ctrl+Alt+H（不可用）");
        panel.caption(469, "开机启动（修改失败）");
        panel.caption(502, "侧身闪鳞（自动动作已关）");
        panel.caption(508, &"鱼".repeat(NAME_UNITS));
        panel.caption(510, "桌面上的小鱼暂时不可见，显示后才能投食");
        for (dense, dpi) in [false, true]
            .into_iter()
            .flat_map(|d| [75, 92, 96, 116, 120, 144, 168, 192].map(|dpi| (d, dpi)))
        {
            state(&panel).dense.set(dense);
            let height = unsafe { layout(panel.0, dpi) };
            // 每段各自取整，合起来会差几个像素。
            let most = if dense { 538 } else { 642 } * dpi as i32 / 96 + 3;
            assert!(height <= most, "{dpi} DPI 高 {height}");
            let window = rect(panel.0);
            assert_eq!(window.bottom - window.top, height);
            let controls = state(&panel).controls.borrow();
            for page in 0..=MINE_PAGE {
                let shown: Vec<_> = controls
                    .iter()
                    .filter(|c| c.page.is_none_or(|p| p == page))
                    .collect();
                for (i, c) in shown.iter().enumerate() {
                    let a = rect(c.hwnd);
                    assert!(
                        a.left >= window.left
                            && a.top >= window.top
                            && a.right <= window.right
                            && a.bottom <= window.bottom,
                        "{dpi} DPI 第 {page} 页“{}”出了窗口",
                        c.caption
                    );
                    check_text(&panel, c, a.right - a.left, a.bottom - a.top, dpi);
                    for d in &shown[i + 1..] {
                        let b = rect(d.hwnd);
                        assert!(
                            a.right <= b.left
                                || b.right <= a.left
                                || a.bottom <= b.top
                                || b.bottom <= a.top,
                            "{dpi} DPI 第 {page} 页“{}”与“{}”重叠",
                            c.caption,
                            d.caption
                        );
                    }
                }
            }
            // 右栏的内容不能碰到“预览方式”上面的线。
            let line = state(&panel).decor.borrow()[0].at[1] + window.top;
            for c in controls.iter() {
                let r = rect(c.hwnd);
                let side = r.left > window.left + (STAGE - 8) * dpi as i32 / 96;
                let above = r.top < line && r.top > window.top + state(&panel).edge.get();
                assert!(
                    !(side && above) || r.bottom <= line,
                    "{dpi} DPI “{}”碰到了线",
                    c.caption
                );
            }
            // 预览区里的文字。
            let room = (STAGE - 28) * dpi as i32 / 96;
            for mode in [Mode::Look, Mode::Tease] {
                for zoom in [1.0, 0.33] {
                    let hint = hint_text(mode, zoom, true);
                    assert!(wide(&panel, Kind::Note, &hint) <= room, "{hint}");
                }
            }
        }
    }

    #[test]
    fn fitting_a_pose_does_not_flicker_the_hint() {
        let fitted = hint_text(Mode::Look, 0.46, true);
        assert_eq!(fitted, hint_text(Mode::Look, 0.82, false));
        assert_ne!(fitted, hint_text(Mode::Look, 1.0, true));
        assert!(hint_text(Mode::Tease, 0.51, true).contains("51%"));
        assert!(!hint_text(Mode::Tease, 1.0, false).contains("拖动"));
    }

    fn click(panel: &Panel, id: i32) {
        unsafe {
            let item = GetDlgItem(Some(panel.0), id).unwrap();
            SendMessageW(item, BM_CLICK, None, None);
        }
    }

    /// 取走窗口发给托盘的按钮消息。
    fn posted() -> Vec<usize> {
        let mut msg = MSG::default();
        let mut got = Vec::new();
        while unsafe { PeekMessageW(&mut msg, None, WM_BUTTON, WM_BUTTON, PM_REMOVE) }.as_bool() {
            got.push(msg.wParam.0);
        }
        got
    }

    #[test]
    fn fish_cells_keep_their_variety_when_groups_are_reordered() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        let controls = state(&panel).controls.borrow();
        let cells: Vec<_> = controls.iter().filter(|c| c.kind == Kind::Cell).collect();
        assert_eq!(cells.len(), ACTION_THUMBS);
        for (index, (variety, _, name)) in Variety::ALL.into_iter().enumerate() {
            let cell = cells.iter().find(|c| c.caption == name).unwrap();
            assert_eq!(thumb_of(cell), Some(index), "{name}");
            let id = CELL + variety as i32;
            click(&panel, id);
            assert_eq!(posted(), [id as usize], "{name}");
        }
    }

    #[test]
    fn hidden_pages_still_take_clicks() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        let stage = state(&panel).stage.clone().unwrap();
        // 外观页上按互动页的总开关和动作页的格子。
        click(&panel, 450);
        click(&panel, 206);
        assert_eq!(posted(), [450, 206]);
        click(&panel, 431);
        assert_eq!(stage.wanted().show, Show::Act(Action::Peck, false));
        click(&panel, 424);
        assert_eq!(stage.wanted().show, Show::Act(Action::Peck, true));
        click(&panel, 424);
        assert_eq!(stage.wanted().show, Show::Swim);
        click(&panel, 425);
        assert_eq!(stage.wanted().show, Show::Random);
        click(&panel, 425);
        assert_eq!(stage.wanted().show, Show::Swim);
        assert!(posted().is_empty(), "只影响预览的按钮不交给托盘");
    }

    #[test]
    fn tabs_pick_the_mode_until_the_user_does() {
        let panel = build();
        // 没有大小的按钮点不动。
        unsafe { layout(panel.0, 96) };
        let stage = state(&panel).stage.clone().unwrap();
        let shown = |id| unsafe {
            let item = GetDlgItem(Some(panel.0), id).unwrap();
            GetWindowLongPtrW(item, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0
        };
        assert!(shown(204) && !shown(450));
        click(&panel, 402);
        assert!(shown(450) && !shown(204));
        assert_eq!(stage.wanted().mode, Mode::Tease);
        click(&panel, 401);
        assert_eq!(stage.wanted().mode, Mode::Look);
        click(&panel, 411);
        click(&panel, 400);
        assert_eq!(stage.wanted().mode, Mode::Tease);
    }

    #[test]
    fn random_preview_stops_when_leaving_actions_or_starting_to_tease() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        let stage = state(&panel).stage.clone().unwrap();
        for next in [402, 400, 411] {
            click(&panel, 401);
            click(&panel, 425);
            assert_eq!(stage.wanted().show, Show::Random);
            click(&panel, next);
            assert_eq!(stage.wanted().show, Show::Swim);
        }
    }

    #[test]
    fn empty_pool_cancels_random_but_does_not_block_manual_previews() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        let stage = state(&panel).stage.clone().unwrap();
        let enabled =
            |id| unsafe { IsWindowEnabled(GetDlgItem(Some(panel.0), id).unwrap()).as_bool() };
        click(&panel, 401);
        click(&panel, 425);
        // 随机播放由它自己停，旁边的“停止演示”只管点播。
        assert!(!enabled(426));
        click(&panel, 425);
        assert_eq!(stage.wanted().show, Show::Swim);
        click(&panel, 424);
        click(&panel, 431);
        assert!(enabled(426));
        click(&panel, 426);
        assert_eq!(stage.wanted().show, Show::Swim);
        click(&panel, 425);
        let mut routine = Routine::default();
        routine.pool.fill(false);
        panel.choose(Vec::new(), Touch::default(), routine);
        assert!(!enabled(425) && !enabled(426));
        assert_eq!(stage.wanted().show, Show::Swim);
        click(&panel, 411);
        assert!(!enabled(424));
        click(&panel, 431);
        assert!(enabled(424));
        assert_eq!(stage.wanted().mode, Mode::Look);
        assert_eq!(stage.wanted().show, Show::Act(Action::Peck, false));
    }

    #[test]
    fn an_explicit_trial_only_reads_the_stage_and_ends_on_switching_modes() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        let state = state(&panel);
        let stage = state.stage.clone().unwrap();
        let area = state
            .controls
            .borrow()
            .iter()
            .find(|c| c.kind == Kind::Stage)
            .unwrap()
            .hwnd;
        let point = || unsafe { SendMessageW(area, WM_MOUSEMOVE, None, Some(LPARAM(0x00200040))) };
        let tap = || unsafe {
            SendMessageW(area, WM_LBUTTONDOWN, None, Some(LPARAM(0x00200040)));
            SendMessageW(area, WM_LBUTTONUP, None, Some(LPARAM(0x00200040)));
            stage.sample_press()
        };
        click(&panel, 402);
        point();
        assert!(stage.wanted().cursor.is_some());
        let off = Touch {
            on: false,
            ..Default::default()
        };
        panel.choose(Vec::new(), off, Routine::default());
        point();
        assert_eq!(stage.wanted().cursor, None);
        assert!(tap().is_none());
        click(&panel, 411);
        point();
        assert!(stage.wanted().trial && stage.wanted().cursor.is_some());
        assert!(tap().is_some_and(|p| p.released && !p.dragged));
        assert!(!state.touch.get().on);
        assert!(posted().is_empty());
        click(&panel, 410);
        assert!(!stage.wanted().trial && stage.wanted().cursor.is_none());
        assert!(tap().is_none(), "转着看时不惊吓小鱼");
        let empty = Touch {
            on: true,
            grab: false,
            parts: [false; Intent::COUNT],
        };
        panel.choose(vec![450], empty, Routine::default());
        let tease = unsafe { GetDlgItem(Some(panel.0), 411) }.unwrap();
        assert!(!unsafe { IsWindowEnabled(tease) }.as_bool());
    }
    #[test]
    fn keyboard_reaches_the_tabs() {
        let panel = build();
        let id = |item: windows::core::Result<HWND>| unsafe { GetDlgCtrlID(item.unwrap()) };
        let item = |id| unsafe { GetDlgItem(Some(panel.0), id).unwrap() };
        // 方向键在五个标签之间走。“桌面”页的两组选项互不串行。
        let next = |from| id(unsafe { GetNextDlgGroupItem(panel.0, Some(item(from)), false) });
        assert_eq!(
            [next(400), next(401), next(402), next(403), next(404)],
            [401, 402, 403, 404, 400]
        );
        show_page(panel.0, state(&panel), DESKTOP_PAGE);
        assert_eq!([next(470), next(471), next(472)], [471, 472, 470]);
        assert_eq!(
            [next(480), next(481), next(482), next(483)],
            [481, 482, 483, 480]
        );
        // Tab 键停在当前标签上。
        for page in [0, 2, 1, DESKTOP_PAGE, MINE_PAGE] {
            show_page(panel.0, state(&panel), page);
            let first = id(unsafe { GetNextDlgTabItem(panel.0, None, false) });
            assert_eq!(first, 400 + page as i32);
        }
    }

    #[test]
    fn desktop_controls_send_commands_and_read_back_changes() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        click(&panel, 403);
        let get = |id| unsafe { GetDlgItem(Some(panel.0), id).unwrap() };
        let name = |id| String::from_utf16_lossy(&text_of(get(id)));
        let actions = [
            461, 470, 471, 472, 480, 481, 482, 483, 462, 463, 207, 466, 467, 468, 469,
        ];
        for id in actions {
            assert_ne!(
                unsafe { GetWindowLongPtrW(get(id), GWL_STYLE) } as u32 & WS_VISIBLE.0,
                0
            );
            click(&panel, id);
        }
        assert_eq!(posted(), actions.map(|n| n as usize));
        panel.caption(461, "指定屏幕未连接");
        panel.caption(462, "保持收起");
        panel.caption(463, "提前叫回");
        panel.caption(464, "小鱼已收起，计时还剩 17 分钟");
        panel.choose(vec![471, 481], Touch::default(), Routine::default());
        assert_eq!(name(471), "屏幕下沿，已选");
        assert_eq!(name(481), "75%，已选");
        assert_eq!(name(480), "100%");
        assert!(name(461).contains("未连接"));
        assert!(name(464).contains("17 分钟"));
        assert_eq!(name(462), "保持收起");
        assert_eq!(name(463), "提前叫回");
        panel.enable(&[462], false);
        click(&panel, 462);
        assert!(posted().is_empty());
    }

    #[test]
    fn nickname_keeps_unicode_and_selection_until_confirmation() {
        let panel = Panel::build(
            "给小鱼取名",
            440,
            &[
                Item::Text("给桌面上的小鱼起个昵称。"),
                Item::Name("小满", 509, "最多 24 个汉字，部分表情占两格。"),
                Item::Buttons(&[(CLOSE, "取消"), (ACCEPT, "确定")]),
            ],
        )
        .unwrap();
        let input = unsafe { GetDlgItem(Some(panel.0), INPUT).unwrap() };
        assert_eq!(panel.nickname().as_deref(), Some("小满"));
        for dpi in [75, 96, 144, 192] {
            unsafe { layout(panel.0, dpi) };
            assert_eq!(
                unsafe { GetNextDlgTabItem(panel.0, None, false).unwrap() },
                input
            );
            let r = rect(input);
            assert!(
                wide(&panel, Kind::Input, &"鱼".repeat(NAME_UNITS)) + (8 * dpi / 96) as i32
                    <= r.right - r.left
            );
        }
        // 不在编辑框自动截断。过长或错误的输入由确认时的统一校验拒绝。
        for value in [
            "团团🐟|= & ",
            &"鱼".repeat(NAME_UNITS + 1),
            &"鱼".repeat(600),
        ] {
            unsafe { SetWindowTextW(input, &HSTRING::from(value)).unwrap() };
            assert_eq!(panel.nickname().as_deref(), Some(value));
            assert!(posted().is_empty());
        }
        state(&panel).composing.set(true);
        let code = unsafe { SendMessageW(input, WM_GETDLGCODE, None, None) }.0 as u32;
        assert_ne!(code & DLGC_WANTALLKEYS, 0);
        state(&panel).composing.set(false);
        click(&panel, ACCEPT);
        assert_eq!(posted(), [ACCEPT as usize]);
        click(&panel, CLOSE);
        assert_eq!(posted(), [CLOSE as usize]);
    }

    #[test]
    fn saved_fish_list_uses_the_current_identity_and_keeps_keyboard_selection() {
        let panel = build();
        unsafe { layout(panel.0, 96) };
        click(&panel, 404);
        let list = unsafe { GetDlgItem(Some(panel.0), BOOK).unwrap() };
        panel.favorites(&[], None);
        assert!(!unsafe { IsWindowEnabled(list) }.as_bool());
        assert_eq!(panel.selected(), None);
        let mut s = Settings::default();
        for name in ["春水🐟", "秋月 | &"] {
            s.edit(Edit::SaveAs(name.into())).unwrap();
        }
        panel.favorites(&s.favorites, s.favorite_id);
        assert!(unsafe { IsWindowEnabled(list) }.as_bool());
        assert_eq!(panel.selected(), Some(1));
        unsafe {
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(0)), None);
            SendMessageW(
                panel.0,
                WM_COMMAND,
                Some(WPARAM(BOOK as usize | ((LBN_SELCHANGE as usize) << 16))),
                Some(LPARAM(list.0 as isize)),
            );
        }
        assert_eq!(posted(), [BOOK as usize]);
        click(&panel, 400);
        click(&panel, 404);
        assert_eq!(panel.selected(), Some(0));
        panel.enable(&[501], false);
        click(&panel, 501);
        assert!(posted().is_empty());
        panel.enable(&[501], true);
        for button in 500..=507 {
            click(&panel, button);
        }
        assert_eq!(posted(), (500..=507).collect::<Vec<_>>());
    }

    #[test]
    fn save_warning_replaces_the_hint_until_recovery() {
        let panel = build();
        let controls = state(&panel).controls.borrow();
        let hint = controls
            .iter()
            .find(|c| c.kind == Kind::Note && c.page.is_none())
            .unwrap();
        let text = || String::from_utf16_lossy(&text_of(hint.hwnd));
        panel.save_failed(true);
        assert!(text().contains("尚未保存"));
        for dpi in [75, 96, 144, 192] {
            unsafe { layout(panel.0, dpi) };
            let r = rect(hint.hwnd);
            assert!(wide(&panel, Kind::Note, &text()) <= r.right - r.left);
        }
        assert!(state(&panel).unsaved.get());
        panel.save_failed(false);
        assert!(!state(&panel).unsaved.get());
        assert_eq!(text(), hint.caption);
    }

    #[test]
    fn names_tell_screen_readers_the_state() {
        let panel = build();
        let name = |id| unsafe {
            let item = GetDlgItem(Some(panel.0), id).unwrap();
            String::from_utf16_lossy(&text_of(item))
        };
        assert_eq!(name(450), "鼠标互动，关");
        panel.choose(vec![450, 455, 440], Touch::default(), Routine::default());
        assert_eq!(name(450), "鼠标互动，开");
        assert_eq!(name(455), "点击与拖动：轻点吓跑小鱼，按住可以拖动，开");
        assert_eq!(name(451), "慢慢靠近：慢慢移近，小鱼会转身打量你，关");
        assert_eq!(name(440), "抬头破水：参加随机播放，是");
        assert_eq!(name(441), "低头啄食：参加随机播放，否");
    }

    #[test]
    fn says_what_the_preview_fish_is_doing() {
        let act = Status {
            playing: Some(Action::Surface),
            mood: None,
            held: false,
        };
        let text = |show, status| status_text(show, status).unwrap_or_default();
        assert_eq!(
            text(Show::Swim, Status { held: true, ..act }),
            "正在挣扎摆尾"
        );
        assert_eq!(text(Show::Swim, act), "正在演示：抬头破水");
        assert_eq!(
            text(Show::Random, Status::default()),
            "随机播放中，等待下一个动作"
        );
        let watching = Status {
            mood: Some(Intent::Approach),
            ..act
        };
        assert_eq!(text(Show::Swim, watching), "在打量你的光标");
        assert_eq!(status_text(Show::Swim, Status::default()), None);
    }

    /// 放在屏幕里但不让人看见。屏幕外的窗口取不到画面。
    unsafe fn cloak(panel: &Panel) {
        use windows::Win32::Graphics::Dwm::DWMWA_CLOAK;
        let on = 1i32;
        unsafe {
            DwmSetWindowAttribute(panel.0, DWMWA_CLOAK, &raw const on as _, 4).unwrap();
            move_to(panel.0, 0, 0);
        }
    }

    /// 把整个窗口存成 BMP。
    fn save(panel: &Panel, path: &std::path::Path) {
        let r = rect(panel.0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            let screen = GetDC(None);
            let mut canvas = Canvas::new(screen, r, [0; 3]).unwrap();
            // 屏幕外的控件可能还没画过。
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
            let _ = RedrawWindow(Some(panel.0), None, None, all);
            pump();
            // 直接取窗口画面，连控件一起。
            let from = GetDCEx(Some(panel.0), None, DCX_CACHE);
            let _ = BitBlt(canvas.dc, 0, 0, w, h, Some(from), 0, 0, SRCCOPY);
            ReleaseDC(Some(panel.0), from);
            let _ = GdiFlush();
            let mut file = Vec::new();
            let size = 54 + (w * h * 4) as u32;
            file.extend_from_slice(b"BM");
            for v in [
                size,
                0,
                54,
                40,
                w as u32,
                (-h) as u32,
                0x0020_0001,
                0,
                0,
                0,
                0,
                0,
                0,
            ] {
                file.extend_from_slice(&v.to_le_bytes());
            }
            for p in canvas.pixels() {
                file.extend_from_slice(&p.to_le_bytes());
            }
            std::fs::write(path, file).unwrap();
            // 不要贴回屏幕。
            canvas.at = (-30000, -30000);
            drop(canvas);
            ReleaseDC(None, screen);
        }
    }

    fn pump() {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
    }

    fn frames(preview: &mut Preview, gpu: &crate::render::Gpu, settings: &Settings, n: usize) {
        for _ in 0..n {
            preview.draw(gpu, settings, 1.0 / 60.0);
            std::thread::sleep(std::time::Duration::from_millis(4));
            pump();
        }
    }

    /// 五个标签在标准布局、紧凑布局和不能用的状态下，以及各个小窗口，画在隐去的窗口里，
    /// 存到 target/panel-shots。FISH_THEME、SHOT_DPI、SHOT_PART（full 或 dense）各取一部分，
    /// 可以同时跑。
    ///
    /// 默认浅色、深色各三档缩放。设了 FISH_THEME 或 SHOT_DPI 时只画那一种，可以同时跑几个。
    #[test]
    #[ignore = "需要显卡，用于人工查看"]
    fn shots() {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/panel-shots");
        std::fs::create_dir_all(&out).unwrap();
        let gpu = Preview::headless();
        let mut settings = Settings::default();
        settings.touch.parts = [true, true, false, true, false];
        settings.routine.pool = [true, true, true, false, true, false, true];
        settings.change_variety(crate::fish::Variety::Panda);
        settings.edit(Edit::SaveAs("团团".into())).unwrap();
        settings.change_variety(crate::fish::Variety::Kohaku);
        settings.edit(Edit::SaveAs("小满".into())).unwrap();
        let only = |name: &str| std::env::var(name).ok();
        let (theme_only, dpi_only) = (only("FISH_THEME"), only("SHOT_DPI"));
        let part = only("SHOT_PART");
        let pages = ["look", "actions", "touch", "desktop", "mine"];
        for theme in ["light", "dark"] {
            if theme_only.as_deref().is_some_and(|t| t != theme) {
                continue;
            }
            // 只有这一个测试在跑。
            unsafe { std::env::set_var("FISH_THEME", theme) };
            for dpi in [96, 144, 192] {
                if dpi_only.as_deref().is_some_and(|d| d != dpi.to_string()) {
                    continue;
                }
                let panel = build();
                let show = || unsafe {
                    cloak(&panel);
                    // 和真正打开时一样，先排好再显示。
                    layout(panel.0, dpi);
                    let _ = ShowWindow(panel.0, SW_SHOWNOACTIVATE);
                };
                show();
                let chosen = vec![
                    204, 207, 300, 420, 422, 440, 441, 442, 444, 446, 450, 206, 451, 453, 455, 466,
                    467, 470, 480,
                ];
                panel.choose(chosen.clone(), settings.touch, settings.routine);
                panel.set_value(100);
                panel.enable(&[200], false);
                panel.caption(465, &super::super::tray::habit(settings.variety));
                panel.favorites(&settings.favorites, settings.favorite_id);
                panel.caption(508, "小满");
                panel.caption(510, &super::super::tray::breed(settings.variety));
                panel.caption(500, "改名…");
                panel.caption(504, "另存收藏…");
                panel.caption(506, "恢复收藏设置");
                let stage = state(&panel).stage.clone().unwrap();
                let fresh = || {
                    stage.resize(Sizes {
                        scale: dpi as f64 / 96.0,
                        ..stage.sizes()
                    });
                    Preview::new(&gpu, Arc::downgrade(&stage), &settings)
                };
                let name = |what: &str| out.join(format!("{theme}-{dpi}-{what}.bmp"));
                if part.as_deref() != Some("dense") {
                    let mut preview = fresh();
                    frames(&mut preview, &gpu, &settings, 150);
                    for (page, what) in pages.into_iter().enumerate() {
                        show_page(panel.0, state(&panel), page);
                        if page == 1 {
                            click(&panel, 425);
                        }
                        frames(&mut preview, &gpu, &settings, 60);
                        save(&panel, &name(what));
                    }
                    if dpi == 144 {
                        continue;
                    }
                    // 总开关都关着，保存也失败了。
                    let mut off = (settings.touch, settings.routine);
                    (off.0.on, off.1.on) = (false, false);
                    let rest = chosen.iter().copied().filter(|id| ![420, 450].contains(id));
                    panel.choose(rest.collect(), off.0, off.1);
                    panel.enable(&[206, 451, 452, 453, 454, 455, 421, 422, 423], false);
                    panel.enable(&(440..447).collect::<Vec<_>>(), false);
                    panel.save_failed(true);
                    for page in [1, 2] {
                        show_page(panel.0, state(&panel), page);
                        frames(&mut preview, &gpu, &settings, 30);
                        save(&panel, &name(&format!("off-{}", pages[page])));
                    }
                    panel.save_failed(false);
                    panel.choose(chosen, settings.touch, settings.routine);
                    panel.enable(&[206, 451, 452, 453, 454, 455, 421, 422, 423], true);
                    panel.enable(&(440..447).collect::<Vec<_>>(), true);
                }
                if part.as_deref() == Some("full") {
                    continue;
                }
                // 紧凑布局。192 时再限制高度，看滚动到一半的样子。
                state(&panel).dense.set(true);
                if dpi == 192 {
                    state(&panel).limit.set(936);
                }
                show();
                let mut preview = fresh();
                frames(&mut preview, &gpu, &settings, 150);
                for (page, what) in pages.into_iter().enumerate() {
                    show_page(panel.0, state(&panel), page);
                    unsafe { scroll_to(panel.0, state(&panel), i32::MAX) };
                    frames(&mut preview, &gpu, &settings, 30);
                    save(&panel, &name(&format!("dense-{what}")));
                }
                // 小窗口。
                let tip = "名字太长，请缩短到 24 个汉字以内，表情可能占两格";
                super::super::tray::dialogs(|what, title, width, items| {
                    let panel = Panel::build(title, width, items).unwrap();
                    unsafe {
                        cloak(&panel);
                        layout(panel.0, dpi);
                        let _ = ShowWindow(panel.0, SW_SHOWNOACTIVATE);
                    }
                    if what == "name" {
                        panel.feedback(509, tip, true);
                    }
                    save(&panel, &name(what));
                });
            }
        }
    }
}
