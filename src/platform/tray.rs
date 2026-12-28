//! 系统托盘。菜单弹出时会阻塞所在线程，因此放在单独的线程里，鱼不会因此停住。

use std::os::windows::io::AsRawHandle;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThreadId, WaitForSingleObject};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_INFO, NIIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_WARNING, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_HOTKEY, WM_NULL,
    WM_QUIT,
};

use super::panel::{ACCEPT, BOOK, CELL, CLOSE, Item, Panel, WM_BUTTON, WM_VALUE};
use super::{TrayUpdate, autostart};
use crate::Command;
use crate::fish::{Action, Intent, Pace, Roam, Routine, Touch, Variety, View};
use crate::settings::{Display, Edit, Favorite, NAME_UNITS, Settings};

const ICON_SIZE: u32 = 64;
const SIZES: [(&str, f64); 4] = [
    ("迷你", 110.0),
    ("小", 145.0),
    ("中", crate::fish::LENGTH),
    ("大", 250.0),
];
const CAPTURE: &str = "共享屏幕和截图时隐藏";
const TOOLTIP: &str = "桌面鱼宠 · 左键设置，右键打开菜单";

/// 滑块的范围，100 对应默认大小。
const PERCENT: (i32, i32) = (40, 250);
const HOTKEY: &str = "Ctrl+Alt+H";
const HOTKEY_ID: i32 = 1;

// 小窗口里的按钮编号。
const DEFAULT_SIZE: i32 = 200;
const CLEAN: i32 = 203;
const SIDE: i32 = 204;
const TOP: i32 = 205;
/// “迎面快扫”，即第一种意图。
const SHY: i32 = 206;
const AVOID_TEXT: i32 = 207;
const TABS: [(i32, &str); 5] = [
    (400, "外观"),
    (401, "动作"),
    (402, "互动"),
    (403, "桌面"),
    (404, "我的鱼"),
];
const MODES: [(i32, &str); 2] = [(410, "转着看"), (411, "逗一逗")];
const ROUTINE: i32 = 420;
/// 活跃度，顺序同 `Pace::ALL`。
const PACE: i32 = 421;
const LOOP: i32 = 424;
const RANDOM: i32 = 425;
const STOP: i32 = 426;
/// 点播动作的格子，顺序同 `Action::ALL`。
const ACTION: i32 = 430;
/// 各动作是否参加随机播放。
const POOL: i32 = 440;
/// 鼠标互动总开关。其余分项是这个编号加上意图的序号，“快扫”除外。
const TOUCH: i32 = 450;
const GRAB: i32 = 455;
const MORE: i32 = 460;
const DISPLAY: i32 = 461;
const SNOOZE: i32 = 462;
const TOGGLE: i32 = 463;
const STATUS: i32 = 464;
const HABIT: i32 = 465;
const FULLSCREEN: i32 = 466;
const HIDE_CAPTURE: i32 = 467;
const SHORTCUT: i32 = 468;
const AUTOSTART: i32 = 469;
const ROAM: i32 = 470;
const OPACITY: i32 = 480;
const PATHS: [(Roam, &str); 3] = [
    (Roam::Free, "自由游"),
    (Roam::Bottom, "屏幕下沿"),
    (Roam::Top, "屏幕上沿"),
];
const PAUSE: &str = "收起 30 分钟";
const SHOWING: &str = "小鱼正在桌面上游动";
const NAME: i32 = 500;
const FEED: i32 = 501;
const PREFERRED: i32 = 502;
const DAY_CYCLE: i32 = 503;
const SAVE_AS: i32 = 504;
const UPDATE: i32 = 505;
const RECALL: i32 = 506;
const REMOVE: i32 = 507;
const CURRENT: i32 = 508;
const FEEDBACK: i32 = 509;
/// 名字下面的一行：平时写品种，投食后写结果。
const BREED: i32 = 510;
const COLLECTION_HINT: &str = "收藏保留鱼种、大小、视角和动作。切换收藏不会改变桌面或隐私设置。";

/// 各种光标移动引出的反应，顺序同 `Intent::ALL`。
const REPLIES: [&str; Intent::COUNT] = [
    "朝小鱼快速扫过，它会甩尾逃开。",
    "慢慢移近，小鱼会转身打量你。",
    "在鱼嘴前停一会儿，它会凑过来。",
    "画一道连贯的弧线，它会跟着转。",
    "沿鱼背缓缓划过，鱼鳞会闪一下。",
];

/// 意图对应的开关编号。
fn part(intent: usize) -> i32 {
    if intent == 0 {
        SHY
    } else {
        TOUCH + intent as i32
    }
}

/// 设置窗口里从上到下、从第一页到第五页的内容。
pub(super) fn fish_panel<T>(open: impl FnOnce(&str, i32, &[Item]) -> T) -> T {
    let mut varieties = (CELL..).zip(Variety::ALL).map(|(id, v)| (id, v.2));
    let mut groups =
        Variety::GROUPS.map(|(name, n)| (name, varieties.by_ref().take(n).collect::<Vec<_>>()));
    // 最长的热带鱼组独占第一行，金鱼和原生鱼共用末行。
    groups.rotate_right(1);
    let paces: Vec<_> = (PACE..).zip(Pace::ALL).map(|(id, p)| (id, p.2)).collect();
    let actions: Vec<_> = (ACTION..)
        .zip(Action::ALL)
        .map(|(id, a)| (id, a.2))
        .collect();
    let pool: Vec<_> = (POOL..).zip(Action::ALL).map(|(id, a)| (id, a.2)).collect();
    let paths: Vec<_> = (ROAM..).zip(PATHS.map(|p| p.1)).collect();
    let percents = Settings::OPACITIES.map(|n| format!("{n}%"));
    let levels: Vec<_> = (OPACITY..)
        .zip(percents.iter().map(String::as_str))
        .collect();
    let mut items = vec![
        Item::Tabs(&TABS),
        Item::Menu(MORE, "更多"),
        Item::Note("更改即时生效"),
        Item::Stage,
        Item::Page,
        Item::Heading("视角"),
        Item::Choices(&[(SIDE, "侧面"), (TOP, "俯视")]),
        Item::Heading("大小"),
        Item::Value(DEFAULT_SIZE, "恢复 100%"),
        Item::Slider(PERCENT.0, PERCENT.1, 100),
        Item::Detail(HABIT, ""),
    ];
    items.extend(groups.iter().map(|(name, cells)| Item::Cells(name, cells)));
    items.extend([
        Item::Page,
        Item::Switch(ROUTINE, "自动做小动作"),
        Item::Heading("活跃度"),
        Item::Choices(&paces),
        Item::Heading("动作预览"),
        Item::Loop(LOOP, "循环演示所选动作"),
        Item::Random(RANDOM, "随机播放"),
        Item::Stop(STOP, "停止演示"),
        Item::Actions("点击图片演示，勾选后加入随机播放", &actions),
        Item::Checks(&pool),
        Item::Page,
        Item::Switch(TOUCH, "鼠标互动"),
        Item::Note("关闭“点击与拖动”后，鼠标可以穿过鱼身。"),
        Item::Section("互动方式，可以在上面的预览里先试试"),
        Item::Card(GRAB, "点击与拖动", "轻点吓跑小鱼，按住可以拖动。"),
    ]);
    items.extend(
        Intent::ALL
            .iter()
            .zip(REPLIES)
            .enumerate()
            .map(|(i, (intent, reply))| Item::Card(part(i), intent.2, reply)),
    );
    items.extend([
        Item::Page,
        Item::Heading("活动屏幕"),
        Item::Menu(DISPLAY, "所有屏幕"),
        Item::Heading("游动范围"),
        Item::Choices(&paths),
        Item::Note("靠边时活动区占屏高的 1/3，大鱼会缩小。"),
        Item::Heading("不透明度"),
        Item::Choices(&levels),
        Item::Section("显示状态"),
        Item::Summary(STATUS, SHOWING),
        Item::Commands(&[(SNOOZE, PAUSE), (TOGGLE, "一直收起")]),
        Item::Foot("定时结束后自动回来。全屏避让期间或指定屏幕断开时，小鱼会继续等待。"),
        Item::Section("桌面与隐私"),
        Item::Option(AVOID_TEXT, "避开文字（需读取屏幕）"),
        Item::Option(FULLSCREEN, "全屏时自动隐藏"),
        Item::Option(HIDE_CAPTURE, CAPTURE),
        Item::Option(SHORTCUT, "快捷键 Ctrl+Alt+H"),
        Item::Option(AUTOSTART, "开机启动"),
        Item::Page,
        Item::Lead(CURRENT, "还没取名"),
        Item::Detail(BREED, "桌面上的小鱼"),
        Item::Pair(&[(NAME, "取名…"), (FEED, "投一粒食")]),
        Item::Heading("偏爱动作"),
        Item::Menu(PREFERRED, "随品种"),
        Item::Note("只影响“动作”页勾选的自动动作。"),
        Item::Switch(DAY_CYCLE, "跟随本地昼夜"),
        Item::Note("夜间更安静，仍能互动和投喂。"),
        Item::Favorites(FEEDBACK, COLLECTION_HINT),
        Item::Commands(&[
            (SAVE_AS, "收藏当前鱼…"),
            (UPDATE, "更新当前收藏"),
            (RECALL, "换上选中的鱼"),
        ]),
        Item::Risky(REMOVE, "移出收藏…"),
        Item::Modes(&MODES),
    ]);
    open("设置小鱼", 860, &items)
}

fn about_panel<T>(open: impl FnOnce(&str, i32, &[Item]) -> T) -> T {
    let items = [
        Item::Note(concat!("Tabletop Fish ", env!("CARGO_PKG_VERSION"))),
        Item::Text("程序不联网，没有账号，也不统计使用情况。"),
        Item::Heading("屏幕画面"),
        Item::Text(
            "只有打开“避开文字”才会读取。约每 1.5 秒看一次小鱼所在的屏幕，只在内存里\
             判断哪里有文字，不识别内容，也不保存。小鱼隐藏后不读取。",
        ),
        Item::Heading("鼠标操作"),
        Item::Text(
            "鼠标互动只处理从鱼身开始的点按和拖动，不保存点击。移动轨迹只在内存里\
             保留两秒左右。关闭总开关后不再跟踪桌面光标。",
        ),
        Item::Text(
            "单独试玩只用预览区的鼠标操作。打开小窗口时会查看一次光标位置，把窗口\
             放在旁边。",
        ),
        Item::Heading("本机数据"),
        Item::Text("设置、昵称和收藏只保存在本机的 %APPDATA%\\TabletopFish 文件夹。"),
        Item::Buttons(&[(CLOSE, "知道了")]),
    ];
    open("桌面鱼宠", 450, &items)
}

fn clean_panel<T>(open: impl FnOnce(&str, i32, &[Item]) -> T) -> T {
    let items = [
        Item::Text("会取消开机启动，删除保存的设置、昵称和全部收藏，然后退出。"),
        Item::Text("程序文件会留着，不想要了可以直接删除。"),
        Item::Danger(&[(CLOSE, "取消"), (CLEAN, "清除并退出")]),
    ];
    open("清除全部设置和收藏？", 400, &items)
}

/// 截图时逐个打开小窗口。
#[cfg(test)]
pub(super) fn dialogs(open: impl Fn(&str, &str, i32, &[Item])) {
    about_panel(|title, width, items| open("about", title, width, items));
    clean_panel(|title, width, items| open("clean", title, width, items));
    let buttons = [(CLOSE, "取消"), (ACCEPT, "确定")];
    let items = [
        Item::Text("给桌面上的小鱼起个昵称。"),
        Item::Name("小满", FEEDBACK, "最多 24 个汉字，部分表情占两格。"),
        Item::Buttons(&buttons),
    ];
    open("name", "给小鱼取名", 440, &items);
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fish,
    About,
    Clean,
    Name,
    SaveAs,
    Remove(u64),
}

impl Kind {
    fn editing(self) -> bool {
        matches!(self, Self::Name | Self::SaveAs | Self::Remove(_))
    }
}

/// 体长换算成滑块上的百分比，默认大小是 100。
fn percent(length: f64) -> i32 {
    (length / crate::fish::LENGTH * 100.0).round() as i32
}

fn slider_length(value: i32) -> f64 {
    SIZES
        .iter()
        .find(|(_, length)| percent(*length) == value)
        .map_or(
            value as f64 * crate::fish::LENGTH / 100.0,
            |&(_, length)| length,
        )
}

type Error = Box<dyn std::error::Error>;

/// 释放时移除图标并等待线程结束，避免托盘里留下残影。
pub struct Tray {
    thread_id: u32,
    thread: JoinHandle<()>,
    updates: mpsc::Sender<TrayUpdate>,
}

impl Tray {
    pub fn new(
        settings: Settings,
        isolated: bool,
        on_command: impl Fn(Command) + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (updates, pending) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                let ui = match Ui::new(&settings, isolated) {
                    Ok(ui) => ui,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let _ = tx.send(Ok(unsafe { GetCurrentThreadId() }));
                ui.run(on_command, pending);
            })
            .map_err(|e| e.to_string())?;
        let thread_id = rx.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            thread_id,
            thread,
            updates,
        })
    }

    /// 菜单弹出时系统可能取走唤醒消息，内容留在队列里，回到外层循环后再处理。
    pub fn update(&self, update: TrayUpdate) {
        let _ = self.updates.send(update);
        let _ = self.post(WM_NULL, 0);
    }

    fn post(&self, message: u32, value: usize) -> windows::core::Result<()> {
        unsafe { PostThreadMessageW(self.thread_id, message, WPARAM(value), LPARAM(0)) }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // 嵌套消息循环可能取走退出消息。正常清理完成就返回，托盘卡住时
        // 最多等四次，每次 50 ms，避免主线程把最后一帧一直留在桌面上。
        let handle = HANDLE(self.thread.as_raw_handle());
        for _ in 0..4 {
            if self.thread.is_finished() || self.post(WM_QUIT, 0).is_err() {
                break;
            }
            if unsafe { WaitForSingleObject(handle, 50) } != WAIT_TIMEOUT {
                break;
            }
        }
    }
}

/// 点了几选一菜单里的某一项：只勾选这一项，再点已经选中的也保持勾选。
fn choose<T: Copy + PartialEq>(items: &[(CheckMenuItem, T)], id: &MenuId) -> Option<T> {
    let (_, chosen) = items.iter().find(|(item, _)| item.id() == id)?;
    for (item, value) in items {
        item.set_checked(value == chosen);
    }
    Some(*chosen)
}

/// 菜单会先翻转勾选。编辑时即使收到排队中的点击，也要保留原鱼和输入草稿。
fn choose_variety(
    items: &[(CheckMenuItem, Variety)],
    id: &MenuId,
    current: Variety,
    enabled: bool,
) -> Option<Variety> {
    let (_, value) = items.iter().find(|(item, _)| item.id() == id)?;
    let selected = if enabled { *value } else { current };
    for (item, variety) in items {
        item.set_checked(*variety == selected);
    }
    (selected != current).then_some(selected)
}

/// 右键菜单和“桌面”页共用同一份屏幕列表。
struct Displays {
    menu: Submenu,
    items: Vec<(CheckMenuItem, Display)>,
    selected: Display,
}

impl Displays {
    fn new(selected: Display) -> Result<Self, Error> {
        let menu = Submenu::new("活动屏幕", true);
        let mut items = Vec::new();
        for (value, label) in [(Display::All, "所有屏幕"), (Display::Primary, "跟随主屏")] {
            let item = CheckMenuItem::new(label, true, selected == value, None);
            menu.append(&item)?;
            items.push((item, value));
        }
        Ok(Self {
            menu,
            items,
            selected,
        })
    }

    fn update(&mut self, screens: Vec<(u64, String)>) -> Result<(), Error> {
        // 保留前两项和原有的命令号，只重建物理显示器列表。
        for (item, _) in self.items.drain(2..) {
            self.menu.remove(&item)?;
        }
        for (key, label) in screens {
            let value = Display::One(key);
            let item =
                CheckMenuItem::new(label.replace('&', "&&"), true, self.selected == value, None);
            self.menu.append(&item)?;
            self.items.push((item, value));
        }
        Ok(())
    }

    fn caption(&self) -> String {
        let label = self
            .items
            .iter()
            .find(|(_, value)| *value == self.selected)
            .map(|(item, _)| item.text().replace("&&", "&"))
            .unwrap_or_else(|| "指定屏幕未连接".into());
        let mut letters = label.chars();
        let mut short = letters.by_ref().take(15).collect::<String>();
        if letters.next().is_some() {
            short.push('…');
        }
        short
    }
}

fn status(shown: bool, visible: bool, missing: bool, remaining: Option<u32>) -> String {
    if let Some(n) = remaining {
        let wait = if missing {
            "，指定屏幕未连接"
        } else {
            ""
        };
        format!("小鱼已收起，计时还剩 {n} 分钟{wait}")
    } else if !shown {
        "小鱼已收起，等待你叫回".into()
    } else if missing {
        "指定屏幕未连接。可以切换活动屏幕，或等待重新连接".into()
    } else if !visible {
        "小鱼正在避让全屏应用，退出全屏后自动回来".into()
    } else {
        SHOWING.into()
    }
}

/// 品种和它所属的类别，例如“红白 · 锦鲤”。
pub(super) fn breed(variety: Variety) -> String {
    let index = variety as usize;
    let mut end = 0;
    let group = Variety::GROUPS.iter().find(|(_, count)| {
        end += count;
        index < end
    });
    let name = Variety::ALL[index].2;
    group.map_or(name.into(), |(group, _)| format!("{name} · {group}"))
}

/// 菜单里写着原因，设置窗口的一行放不下，只说结果。原因另有通知。
fn shortcut_label(menu: &str) -> String {
    menu.replace("已被占用或无法注册", "不可用")
}

pub(super) fn habit(variety: Variety) -> String {
    let name = Variety::ALL[variety as usize].2;
    let [a, b] = variety.favorites();
    format!("{name}偏爱{}和{}", a.name(), b.name())
}

/// 菜单和图标，只能在托盘线程里使用。
struct Ui {
    show: CheckMenuItem,
    snooze: MenuItem,
    timed: bool,
    status: String,
    displays: Displays,
    roam: Roam,
    opacity: u8,
    feed: MenuItem,
    visible: bool,
    day_cycle: bool,
    nickname: String,
    preferred: Option<Action>,
    favorite_id: Option<u64>,
    favorites: Vec<Favorite>,
    feedback: &'static str,
    /// 投食的结果，写在投食按钮旁边。
    fed: &'static str,
    /// 在等的回执是投食的。
    feeding: bool,
    /// 上一次收藏操作没成功。
    failed: bool,
    /// 投食与收藏编辑都等主线程回执，避免把一次的反馈套在下一次上。
    pending: bool,
    /// 当前体长（逻辑像素）。
    length: f64,
    sizes: Vec<(CheckMenuItem, f64)>,
    /// 大小不是固定档位时勾选，点击打开设置窗口。
    custom: CheckMenuItem,
    views: [(CheckMenuItem, View); 2],
    variety: Variety,
    variety_menu: Submenu,
    varieties: [(CheckMenuItem, Variety); Variety::ALL.len()],
    /// 打开设置窗口。
    adjust: MenuItem,
    fullscreen: CheckMenuItem,
    /// 鼠标互动总开关。
    touching: CheckMenuItem,
    /// 自动做小动作。
    playing: CheckMenuItem,
    /// 互动的分项和随机播放的细节只在设置窗口里改。
    touch: Touch,
    routine: Routine,
    avoid_text: CheckMenuItem,
    autostart: CheckMenuItem,
    isolated: bool,
    capture: CheckMenuItem,
    /// 部分屏幕应用失败时仍允许用户取消原先的隐藏请求。
    capture_requested: bool,
    hotkey: CheckMenuItem,
    save_failed: bool,
    about: MenuItem,
    clean: MenuItem,
    quit: MenuItem,
    /// 开着的小窗口，每种最多一个。
    panels: Vec<(Kind, Panel)>,
    clicks: mpsc::Receiver<MenuId>,
    /// 设置窗口里“更多”的菜单，只有窗口里没有的几项。
    more: Menu,
    icon: TrayIcon,
}

impl Ui {
    fn new(settings: &Settings, isolated: bool) -> Result<Self, Error> {
        let check = |text: &str, on: bool| CheckMenuItem::new(text, true, on, None);
        // “退出”最先创建，菜单命令编号固定，便于自动检查。
        let quit = MenuItem::new("退出", true, None);
        let show = check("显示小鱼", true);
        let fullscreen = check("全屏时自动隐藏", settings.hide_in_fullscreen);
        let touching = check("鼠标互动", settings.touch.on);
        let autostart = CheckMenuItem::new(
            "开机启动",
            !isolated,
            !isolated && autostart::enabled(),
            None,
        );
        let sizes: Vec<_> = SIZES
            .map(|(name, length)| (check(name, false), length))
            .into();
        let avoid_text = check("避开文字（需读取屏幕）", settings.may_read_screen());
        let custom = check("自定义…", false);
        let capture = CheckMenuItem::new(CAPTURE, false, false, None);
        let hotkey = check(&format!("快捷键 {HOTKEY}"), false);
        let about = MenuItem::new("关于与隐私", true, None);
        let clean = MenuItem::new("清除设置并退出…", true, None);
        let views = [
            ("侧面（像看鱼缸）", View::Side),
            ("俯视（像看池塘）", View::Top),
        ]
        .map(|(name, view)| (check(name, settings.view == view), view));
        let varieties = Variety::ALL
            .map(|(variety, _, name)| (check(name, settings.variety == variety), variety));
        let adjust = MenuItem::new("设置小鱼…", true, None);
        let variety_menu = Submenu::new("鱼种", true);
        let mut rest = varieties.iter();
        for (i, (group, count)) in Variety::GROUPS.into_iter().enumerate() {
            if i > 0 {
                variety_menu.append(&PredefinedMenuItem::separator())?;
            }
            variety_menu.append(&MenuItem::new(group, false, None))?;
            for (item, _) in rest.by_ref().take(count) {
                variety_menu.append(item)?;
            }
        }
        let view_menu = Submenu::new("视角", true);
        for (item, _) in &views {
            view_menu.append(item)?;
        }
        let size_menu = Submenu::new("大小", true);
        for (item, _) in &sizes {
            size_menu.append(item)?;
        }
        size_menu.append_items(&[&PredefinedMenuItem::separator(), &custom])?;
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &adjust,
            &PredefinedMenuItem::separator(),
            &variety_menu,
            &view_menu,
            &size_menu,
            &PredefinedMenuItem::separator(),
            &avoid_text,
            &touching,
            &PredefinedMenuItem::separator(),
            &fullscreen,
            &capture,
            &hotkey,
            &autostart,
            &PredefinedMenuItem::separator(),
            &about,
            &clean,
            &quit,
        ])?;
        // 编号按创建顺序分配，新项最后创建，已有的编号就不变。位置在“鼠标互动”之后。
        let playing = check("自动做小动作", settings.routine.on);
        menu.insert(&playing, 9)?;
        let snooze = MenuItem::new(PAUSE, true, None);
        let displays = Displays::new(settings.display)?;
        menu.insert(&displays.menu, 6)?;
        menu.insert(&snooze, 1)?;
        let feed = MenuItem::new("投一粒食", false, None);
        menu.insert(&feed, 3)?;

        // 同一个菜单项可以放进两份菜单。
        let more = Menu::new();
        more.append_items(&[&about, &PredefinedMenuItem::separator(), &clean, &quit])?;

        // 回调发生在菜单库内部，那里不宜再改菜单项，先记下来，回到消息循环再处理。
        let (tx, clicks) = mpsc::channel();
        let (left, open) = (tx.clone(), adjust.id().clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let _ = tx.send(e.id);
        })));
        // 左键单击图标等于点菜单里的“设置小鱼…”，右键才弹出菜单。
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = left.send(open.clone());
            }
        }));
        let icon = Icon::from_rgba(crate::icon::rgba(ICON_SIZE), ICON_SIZE, ICON_SIZE)?;
        let icon = TrayIconBuilder::new()
            .with_tooltip(TOOLTIP)
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        let ui = Self {
            show,
            snooze,
            timed: false,
            status: SHOWING.into(),
            displays,
            roam: settings.roam,
            opacity: settings.opacity,
            feed,
            visible: false,
            day_cycle: settings.day_cycle,
            nickname: settings.nickname.clone(),
            preferred: settings.preferred,
            favorite_id: settings.favorite_id,
            favorites: settings.favorites.clone(),
            feedback: "",
            fed: "",
            feeding: false,
            failed: false,
            pending: false,
            length: settings.length,
            sizes,
            custom,
            views,
            variety: settings.variety,
            variety_menu,
            varieties,
            adjust,
            fullscreen,
            touching,
            playing,
            touch: settings.touch,
            routine: settings.routine,
            avoid_text,
            autostart,
            isolated,
            capture,
            capture_requested: settings.hide_in_capture,
            hotkey,
            save_failed: false,
            about,
            clean,
            quit,
            panels: Vec::new(),
            clicks,
            more,
            icon,
        };
        ui.refresh();
        if settings.hotkey {
            ui.set_hotkey(true);
        }
        Ok(ui)
    }

    fn run(mut self, on_command: impl Fn(Command), pending: mpsc::Receiver<TrayUpdate>) {
        let mut msg = MSG::default();
        // 返回 0 表示收到 WM_QUIT，-1 表示出错，两种情况都结束。
        loop {
            // 托盘右键和设置窗口里的菜单都会在内部消息循环结束时产生点击。
            while let Ok(id) = self.clicks.try_recv() {
                if let Some(command) = self.clicked(&id) {
                    on_command(command);
                }
                self.refresh();
            }
            for update in pending.try_iter() {
                if let Some(command) = self.update(update) {
                    on_command(command);
                    self.refresh();
                }
            }
            if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
                break;
            }
            if msg.hwnd.0.is_null() {
                let value = msg.wParam.0 as i32;
                let command = match msg.message {
                    WM_HOTKEY => Some(Command::Toggle),
                    WM_VALUE => self.dragged(value),
                    WM_BUTTON => self.pressed(value, msg.lParam.0),
                    _ => None,
                };
                if let Some(command) = command {
                    on_command(command);
                }
                continue;
            }
            if self.panels.iter().any(|(_, p)| p.handles(&msg)) {
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn update(&mut self, update: TrayUpdate) -> Option<Command> {
        match update {
            TrayUpdate::Welcome => self.balloon(
                "小鱼已来到桌面",
                "在任务栏右下角找锦鲤图标，左键设置，右键收起或退出。图标也可能在隐藏图标里。再次打开程序也能进入设置。",
                false,
            ),
            TrayUpdate::OpenSettings => {
                return self.clicked(&self.adjust.id().clone());
            }
            TrayUpdate::Collection(settings, message) => {
                // 只有对话框里的改名、另存和移除需要确认身份。切换后用户可能已继续调整鱼。
                if self.panels.iter().any(|(k, _)| k.editing()) {
                    self.nickname = settings.nickname;
                    self.favorite_id = settings.favorite_id;
                    self.close_editor();
                }
                self.favorites = settings.favorites;
                self.feedback = message;
                self.failed = false;
                self.feeding = false;
                self.pending = false;
                if let Some((_, panel)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish) {
                    panel.favorites(&self.favorites, self.favorite_id);
                }
                self.refresh();
            }
            TrayUpdate::Feedback(message) => {
                self.pending = false;
                if let Some((_, dialog)) = self.panels.iter().find(|(k, _)| k.editing()) {
                    dialog.feedback(FEEDBACK, message, true);
                    dialog.enable(&[ACCEPT], true);
                } else if std::mem::take(&mut self.feeding) {
                    self.fed = message;
                } else {
                    self.feedback = message;
                    self.failed = true;
                }
                self.refresh();
            }
            TrayUpdate::Displays(screens) => {
                if let Err(e) = self.displays.update(screens) {
                    log::warn!("更新屏幕列表失败：{e}");
                }
                self.refresh();
            }
            TrayUpdate::Visibility { shown, visible, missing, remaining } => {
                if self.visible != visible {
                    self.fed = "";
                }
                self.visible = visible;
                self.timed = remaining.is_some();
                self.status = status(shown, visible, missing, remaining);
                self.show.set_checked(shown);
                self.show.set_text(if self.timed { "提前叫回小鱼" } else { "显示小鱼" });
                self.snooze.set_enabled(shown || self.timed);
                if let Some(n) = remaining {
                    self.snooze.set_text(format!("保持收起（倒计时剩 {n} 分钟）"));
                } else {
                    self.snooze.set_text(PAUSE);
                }
                let tip = if visible {
                    TOOLTIP
                } else if !shown && !self.timed {
                    "桌面鱼宠已收起 · 右键选择“显示小鱼”，或再次打开程序"
                } else {
                    &self.status
                };
                let _ = self.icon.set_tooltip(Some(tip));
                self.refresh();
            }
            TrayUpdate::Capture { on, applied } => {
                self.capture_requested = on;
                set_capture_state(&self.capture, on, applied);
                self.refresh();
                if !applied && on {
                    self.notice("小鱼可能出现在共享画面中", "部分屏幕未能隐藏小鱼。共享或截图前，请先在托盘菜单取消“显示小鱼”。");
                } else if !applied {
                    self.notice("未能完全关闭截图隐藏", "部分屏幕上的小鱼可能仍不会出现在截图或共享画面中。");
                }
            }
            TrayUpdate::SaveFailed(failed) => {
                self.save_failed = failed;
                self.adjust.set_text(if failed { "设置小鱼…（未保存，正在重试）" } else { "设置小鱼…" });
                if let Some((_, panel)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish) {
                    panel.save_failed(failed);
                }
                if failed {
                    self.notice("设置暂未保存", "改动已在本次运行中生效。程序会自动重试，请检查磁盘空间和设置目录的写入权限。");
                }
            }
        }
        None
    }

    fn notice(&self, title: &str, text: &str) {
        self.balloon(title, text, true);
    }

    /// 用已有的托盘图标发无声通知，不弹模态框或抢走当前窗口的焦点。
    fn balloon(&self, title: &str, text: &str, warning: bool) {
        let kind = if warning {
            NIIF_WARNING
        } else {
            NIIF_INFO | NIIF_RESPECT_QUIET_TIME
        };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(self.icon.window_handle()),
            uFlags: NIF_INFO,
            dwInfoFlags: kind | NIIF_NOSOUND,
            ..Default::default()
        };
        for (slot, ch) in data.szInfoTitle.iter_mut().zip(title.encode_utf16()) {
            *slot = ch;
        }
        for (slot, ch) in data.szInfo.iter_mut().zip(text.encode_utf16()) {
            *slot = ch;
        }
        // tray-icon 不公开 Windows 内部编号。与托盘实机检查一样，只查本图标窗口的小编号。
        for id in 0..16 {
            data.uID = id;
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
                return;
            }
        }
        log::warn!("无法发送托盘通知：{title}");
    }

    /// 勾选状态已由系统翻转，这里只需读取。
    fn clicked(&mut self, id: &MenuId) -> Option<Command> {
        if id == self.quit.id() {
            return Some(Command::Quit);
        }
        if id == self.show.id() {
            return Some(Command::Toggle);
        }
        if id == self.feed.id() {
            if !self.feed.is_enabled() {
                return None;
            }
            self.pending = true;
            self.feeding = true;
            self.fed = "";
            return Some(Command::Feed);
        }
        if id == self.snooze.id() {
            return if self.timed {
                Some(Command::Hide)
            } else {
                self.show.is_checked().then_some(Command::Snooze)
            };
        }
        if let Some(display) = choose(&self.displays.items, id) {
            self.displays.selected = display;
            return Some(Command::Display(display));
        }
        if id == self.fullscreen.id() {
            return Some(Command::HideInFullscreen(self.fullscreen.is_checked()));
        }
        if id == self.touching.id() {
            self.touch.on = self.touching.is_checked();
            return Some(Command::Touch(self.touch));
        }
        if id == self.playing.id() {
            self.routine.on = self.playing.is_checked();
            return Some(Command::Routine(self.routine));
        }
        if id == self.avoid_text.id() {
            // 菜单里写明了需要读屏，点它就算已经做出决定。
            return Some(Command::AvoidText(self.avoid_text.is_checked()));
        }
        if id == self.capture.id() {
            // 等每块屏幕都确认成功后再勾选。
            self.capture.set_checked(false);
            self.capture.set_enabled(false);
            return Some(Command::HideInCapture(!self.capture_requested));
        }
        if id == self.hotkey.id() {
            let on = self.set_hotkey(self.hotkey.is_checked());
            return Some(Command::Hotkey(on));
        }
        if id == self.about.id() {
            self.open(Kind::About);
            return None;
        }
        if id == self.clean.id() {
            self.open(Kind::Clean);
            return None;
        }
        if id == self.autostart.id() {
            if self.isolated {
                self.autostart.set_checked(false);
                return None;
            }
            let on = self.autostart.is_checked();
            if let Err(e) = autostart::set(on) {
                log::warn!("设置开机启动失败：{e}");
                self.autostart.set_checked(autostart::enabled());
                self.autostart.set_text("开机启动（修改失败）");
                self.notice(
                    "开机启动设置失败",
                    "请检查 Windows 启动应用设置及当前账户的写入权限。",
                );
            } else {
                self.autostart.set_text("开机启动");
            }
            return None;
        }
        if id == self.adjust.id() || id == self.custom.id() {
            let new = !self.panels.iter().any(|(k, _)| *k == Kind::Fish);
            self.open(Kind::Fish);
            let (_, panel) = self.panels.iter().find(|(k, _)| *k == Kind::Fish)?;
            if self.save_failed {
                panel.save_failed(true);
            }
            return panel.stage().filter(|_| new).map(Command::Preview);
        }
        if let Some(view) = choose(&self.views, id) {
            return Some(Command::View(view));
        }
        if let Some(variety) = choose_variety(
            &self.varieties,
            id,
            self.variety,
            self.variety_menu.is_enabled(),
        ) {
            // 同步切换，避免稍后返回的旧状态关闭刚打开的取名窗口。
            self.variety = variety;
            self.nickname.clear();
            self.preferred = None;
            self.feedback = "";
            self.fed = "";
            if self.favorite_id.take().is_some()
                && let Some((_, panel)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish)
            {
                panel.favorites(&self.favorites, None);
            }
            return Some(Command::Variety(variety));
        }
        let (_, length) = self.sizes.iter().find(|(item, _)| item.id() == id)?;
        self.length = *length;
        Some(Command::Length(self.length))
    }

    /// 滑块移动到了新的位置。
    fn dragged(&mut self, to: i32) -> Option<Command> {
        // 松开鼠标时会重复通知一次。
        if to == percent(self.length) {
            return None;
        }
        self.length = slider_length(to);
        self.refresh();
        Some(Command::Length(self.length))
    }

    /// 让大小的勾选和设置窗口都与当前设置一致。
    fn refresh(&self) {
        self.feed.set_enabled(
            self.visible && !self.pending && !self.panels.iter().any(|(k, _)| k.editing()),
        );
        let mut fixed = false;
        for (item, length) in &self.sizes {
            let selected = percent(*length) == percent(self.length);
            item.set_checked(selected);
            fixed |= selected;
        }
        self.custom.set_checked(!fixed);
        let Some((_, panel)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish) else {
            return;
        };
        panel.caption(DISPLAY, &self.displays.caption());
        panel.caption(STATUS, &self.status);
        let (timer, toggle) = if self.timed {
            ("保持收起", "提前叫回")
        } else if self.show.is_checked() {
            (PAUSE, "一直收起")
        } else {
            (PAUSE, "现在叫回")
        };
        panel.caption(SNOOZE, timer);
        panel.caption(TOGGLE, toggle);
        panel.enable(&[SNOOZE], self.timed || self.show.is_checked());
        panel.caption(HABIT, &habit(self.variety));
        let name = if self.nickname.is_empty() {
            "还没取名"
        } else {
            &self.nickname
        };
        panel.caption(CURRENT, name);
        let breed = if !self.fed.is_empty() {
            self.fed.into()
        } else if !self.visible {
            "桌面上的小鱼暂时不可见，显示后才能投食".into()
        } else {
            breed(self.variety)
        };
        panel.caption(BREED, &breed);
        let own = |item: &CheckMenuItem| item.text().replace("&&", "&");
        panel.caption(HIDE_CAPTURE, &own(&self.capture));
        panel.caption(SHORTCUT, &shortcut_label(&own(&self.hotkey)));
        panel.caption(AUTOSTART, &own(&self.autostart));
        panel.enable(&[AUTOSTART], !self.isolated);
        // 各屏幕还没确认时先不能再点。
        panel.enable(&[HIDE_CAPTURE], self.capture.is_enabled());
        panel.enable(&[DEFAULT_SIZE], percent(self.length) != 100);
        self.show_collection(panel);
        panel.set_value(percent(self.length));
        let cells = self.varieties.iter().zip(CELL..).map(|(v, id)| (&v.0, id));
        let views = self.views.iter().map(|(item, view)| match view {
            View::Side => (item, SIDE),
            View::Top => (item, TOP),
        });
        let switches = [
            (&self.touching, TOUCH),
            (&self.playing, ROUTINE),
            (&self.avoid_text, AVOID_TEXT),
            (&self.fullscreen, FULLSCREEN),
            (&self.capture, HIDE_CAPTURE),
            (&self.hotkey, SHORTCUT),
            (&self.autostart, AUTOSTART),
        ];
        let checked = cells.chain(views).chain(switches);
        let mut chosen: Vec<i32> = checked.filter(|c| c.0.is_checked()).map(|c| c.1).collect();
        if self.day_cycle {
            chosen.push(DAY_CYCLE);
        }
        if self.touch.grab {
            chosen.push(GRAB);
        }
        chosen.extend(
            (ROAM..)
                .zip(PATHS)
                .filter(|(_, p)| p.0 == self.roam)
                .map(|p| p.0),
        );
        chosen.extend(
            (OPACITY..)
                .zip(Settings::OPACITIES)
                .filter(|(_, n)| *n == self.opacity)
                .map(|p| p.0),
        );
        let parts = (0..Intent::COUNT).filter(|&i| self.touch.parts[i]);
        chosen.extend(parts.map(part));
        let pool = (0..Action::COUNT).filter(|&i| self.routine.pool[i]);
        chosen.extend(pool.map(|i| POOL + i as i32));
        chosen.extend(
            (PACE..)
                .zip(Pace::ALL)
                .filter(|p| p.1.0 == self.routine.pace)
                .map(|p| p.0),
        );
        panel.choose(chosen, self.touch, self.routine);
        let parts: Vec<_> = (0..Intent::COUNT).map(part).collect();
        panel.enable(&parts, self.touch.on);
        panel.enable(&[GRAB], self.touch.on);
        panel.enable(&[PACE, PACE + 1, PACE + 2], self.routine.on);
        panel.enable(&Action::ALL.map(|a| POOL + a.0 as i32), self.routine.on);
    }

    fn selected(&self, panel: &Panel) -> Option<&Favorite> {
        self.favorites.get(panel.selected()?)
    }

    fn show_collection(&self, panel: &Panel) {
        let saved = self.selected(panel);
        let current = saved.is_some_and(|f| Some(f.id) == self.favorite_id);
        let preferred = self.preferred.map_or("随品种", Action::name);
        let off = if !self.routine.on {
            "（自动动作已关）"
        } else if self
            .preferred
            .is_some_and(|a| !self.routine.pool[a as usize])
        {
            "（动作未勾选）"
        } else {
            ""
        };
        panel.caption(PREFERRED, &format!("{preferred}{off}"));
        panel.caption(
            NAME,
            if self.nickname.is_empty() {
                "取名…"
            } else {
                "改名…"
            },
        );
        panel.caption(
            SAVE_AS,
            if self.favorite_id.is_some() {
                "另存收藏…"
            } else {
                "收藏当前鱼…"
            },
        );
        panel.caption(
            RECALL,
            if current {
                "恢复收藏设置"
            } else {
                "换上选中的鱼"
            },
        );
        panel.enable(&[NAME, SAVE_AS], !self.pending);
        panel.enable(&[FEED], self.feed.is_enabled());
        panel.enable(&[UPDATE], current && !self.pending);
        panel.enable(&[RECALL, REMOVE], saved.is_some() && !self.pending);
        let (tip, alarm) = if self.feedback.is_empty() {
            (COLLECTION_HINT, false)
        } else {
            (self.feedback, self.failed)
        };
        panel.feedback(FEEDBACK, tip, alarm);
    }

    /// 登记或取消快捷键，返回是否生效。被别的程序占用时取消勾选。
    fn set_hotkey(&self, on: bool) -> bool {
        let keys = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let done = unsafe {
            if on {
                RegisterHotKey(None, HOTKEY_ID, keys, 'H' as u32)
            } else {
                UnregisterHotKey(None, HOTKEY_ID)
            }
        };
        let applied = match done {
            Ok(()) => {
                self.hotkey.set_text(format!("快捷键 {HOTKEY}"));
                on
            }
            Err(e) => {
                let reason = if on {
                    "已被占用或无法注册"
                } else {
                    "未能关闭"
                };
                log::warn!("快捷键 {HOTKEY} {reason}：{e}");
                self.hotkey.set_text(format!("快捷键 {HOTKEY}（{reason}）"));
                self.notice(
                    "快捷键设置失败",
                    &format!("{HOTKEY} {reason}。仍可右键任务栏的锦鲤图标，选择“显示小鱼”。"),
                );
                !on
            }
        };
        self.hotkey.set_checked(applied);
        applied
    }

    /// 打开小窗口；已经开着就提到前面。
    fn open(&mut self, kind: Kind) {
        if (kind == Kind::Fish || kind.editing())
            && let Some((_, panel)) = self.panels.iter().find(|(k, _)| k.editing())
        {
            return panel.raise();
        }
        if let Some((_, panel)) = self.panels.iter().find(|(k, _)| *k == kind) {
            return panel.raise();
        }
        let panel = match kind {
            Kind::Fish => fish_panel(Panel::open),
            Kind::Name | Kind::SaveAs => {
                let save = kind == Kind::SaveAs;
                let label = if save {
                    "收藏当前小鱼"
                } else {
                    "给小鱼取名"
                };
                let note = if save {
                    "为这份收藏取一个新名字。"
                } else if self.favorite_id.is_some() {
                    "当前使用的收藏会一起改名。"
                } else {
                    "给桌面上的小鱼起个昵称。"
                };
                let initial = if save && self.favorite_id.is_some() {
                    ""
                } else {
                    &self.nickname
                };
                let hint = format!("最多 {NAME_UNITS} 个汉字，部分表情占两格。");
                Panel::open(
                    label,
                    440,
                    &[
                        Item::Text(note),
                        Item::Name(initial, FEEDBACK, &hint),
                        Item::Buttons(&[
                            (CLOSE, "取消"),
                            (ACCEPT, if save { "收藏" } else { "确定" }),
                        ]),
                    ],
                )
            }
            Kind::Remove(id) => {
                let Some(fish) = self.favorites.iter().find(|f| f.id == id) else {
                    return;
                };
                Panel::open(
                    "移除收藏？",
                    440,
                    &[
                        Item::Text(&format!("从本机收藏中移除“{}”？", fish.nickname)),
                        Item::Note("桌面上的小鱼会保留。"),
                        Item::Danger(&[(CLOSE, "取消"), (ACCEPT, "移除")]),
                    ],
                )
            }
            Kind::About => about_panel(Panel::open),
            Kind::Clean => clean_panel(Panel::open),
        };
        match panel {
            Ok(panel) => {
                if kind == Kind::Fish {
                    panel.favorites(&self.favorites, self.favorite_id);
                } else if kind.editing()
                    && let Some((_, fish)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish)
                {
                    fish.allow_input(false);
                    self.variety_menu.set_enabled(false);
                }
                self.panels.push((kind, panel));
            }
            Err(e) => {
                log::warn!("无法打开小窗口：{e}");
                self.notice(
                    "窗口未能打开",
                    "请稍后重试，或从任务栏的锦鲤图标退出后重新启动。",
                );
            }
        }
    }

    /// 在设置窗口里点了一项，效果与点菜单里的同一项相同。
    fn adjusted(&mut self, button: i32) -> Option<Command> {
        let flip = |item: &CheckMenuItem| item.set_checked(!item.is_checked());
        let id = match button {
            FEED => self.feed.id(),
            DAY_CYCLE => {
                self.day_cycle = !self.day_cycle;
                return Some(Command::DayCycle(self.day_cycle));
            }
            SNOOZE => self.snooze.id(),
            TOGGLE => self.show.id(),
            DEFAULT_SIZE => return self.dragged(100),
            SIDE => self.views[0].0.id(),
            TOP => self.views[1].0.id(),
            TOUCH => {
                flip(&self.touching);
                self.touching.id()
            }
            ROUTINE => {
                flip(&self.playing);
                self.playing.id()
            }
            AVOID_TEXT => {
                flip(&self.avoid_text);
                self.avoid_text.id()
            }
            FULLSCREEN => {
                flip(&self.fullscreen);
                self.fullscreen.id()
            }
            SHORTCUT => {
                flip(&self.hotkey);
                self.hotkey.id()
            }
            AUTOSTART => {
                flip(&self.autostart);
                self.autostart.id()
            }
            // 勾选要等每块屏幕确认，这里不翻。
            HIDE_CAPTURE => self.capture.id(),
            _ => match self.varieties.get((button - CELL) as usize) {
                Some((item, _)) => item.id(),
                None => return self.tuned(button),
            },
        };
        let id = id.clone();
        self.clicked(&id)
    }

    /// 只在设置窗口里有的开关。
    fn tuned(&mut self, button: i32) -> Option<Command> {
        if button == GRAB {
            self.touch.grab ^= true;
            return Some(Command::Touch(self.touch));
        }
        if let Some(i) = (0..Intent::COUNT).find(|&i| part(i) == button) {
            self.touch.parts[i] ^= true;
            return Some(Command::Touch(self.touch));
        }
        let index = |base: i32| usize::try_from(button - base).ok();
        if let Some((roam, _)) = index(ROAM).and_then(|i| PATHS.get(i)) {
            self.roam = *roam;
            return Some(Command::Roam(*roam));
        }
        if let Some(level) = index(OPACITY).and_then(|i| Settings::OPACITIES.get(i)) {
            self.opacity = *level;
            return Some(Command::Opacity(*level));
        }
        if let Some(pace) = index(PACE).and_then(|i| Pace::ALL.get(i)) {
            self.routine.pace = pace.0;
        } else {
            let on = self.routine.pool.get_mut(index(POOL)?)?;
            *on = !*on;
        }
        Some(Command::Routine(self.routine))
    }

    fn close(&mut self, kind: Kind) {
        self.panels.retain(|(k, _)| *k != kind);
    }

    fn close_editor(&mut self) {
        if let Some(index) = self.panels.iter().position(|(kind, _)| kind.editing()) {
            self.variety_menu.set_enabled(true);
            if let Some((_, fish)) = self.panels.iter().find(|(k, _)| *k == Kind::Fish) {
                fish.allow_input(true);
            }
            self.panels.remove(index);
        }
    }

    /// 点了小窗口里的按钮。window 是那个窗口的句柄。
    fn pressed(&mut self, button: i32, window: isize) -> Option<Command> {
        let &(from, ref panel) = self.panels.iter().find(|(_, p)| p.is(window))?;
        if from.editing() {
            if self.pending {
                return None;
            }
            if button != ACCEPT {
                self.close_editor();
                self.refresh();
                return None;
            }
            let edit = if let Kind::Remove(id) = from {
                Edit::Remove(id)
            } else {
                let Some(name) = panel.nickname() else {
                    panel.feedback(FEEDBACK, "名字中有未完成的字符，请重新输入。", true);
                    return None;
                };
                if from == Kind::Name {
                    Edit::Name(name)
                } else {
                    Edit::SaveAs(name)
                }
            };
            self.pending = true;
            panel.enable(&[ACCEPT], false);
            return Some(Command::Edit(edit));
        }
        if from == Kind::Fish && button == MORE {
            panel.show_menu(MORE, &self.more);
            return None;
        }
        if from == Kind::Fish && button == DISPLAY {
            panel.show_menu(DISPLAY, &self.displays.menu);
            return None;
        }
        if from == Kind::Fish && button != CLOSE {
            let command = match button {
                BOOK => {
                    self.feedback = "";
                    None
                }
                NAME | SAVE_AS if !self.pending => {
                    self.open(if button == NAME {
                        Kind::Name
                    } else {
                        Kind::SaveAs
                    });
                    None
                }
                PREFERRED => {
                    self.preferred = panel.pick_action(PREFERRED, self.preferred)?;
                    Some(Command::Preferred(self.preferred))
                }
                REMOVE | UPDATE | RECALL if !self.pending => {
                    let saved = self.favorites.get(panel.selected()?)?;
                    let id = saved.id;
                    if button == UPDATE && self.favorite_id != Some(id) {
                        return None;
                    }
                    if button == REMOVE {
                        self.open(Kind::Remove(id));
                        None
                    } else {
                        self.pending = true;
                        Some(Command::Edit(if button == UPDATE {
                            Edit::Update
                        } else {
                            // 编辑串行，所选条目和主线程同源。先切换，回执不再覆盖随后做的改动。
                            self.favorite_id = Some(id);
                            self.nickname.clone_from(&saved.nickname);
                            self.variety = saved.variety;
                            self.length = saved.length;
                            self.preferred = saved.preferred;
                            self.routine = saved.routine;
                            self.playing.set_checked(self.routine.on);
                            for (item, variety) in &self.varieties {
                                item.set_checked(*variety == saved.variety);
                            }
                            for (item, view) in &self.views {
                                item.set_checked(*view == saved.view);
                            }
                            Edit::Recall(id)
                        }))
                    }
                }
                _ => self.adjusted(button),
            };
            self.refresh();
            return command;
        }
        self.close(from);
        match (from, button) {
            (Kind::Clean, CLEAN) => {
                if !self.isolated
                    && let Err(e) = autostart::set(false)
                {
                    log::warn!("取消开机启动失败：{e}");
                    super::alert("未能取消开机启动。请在 Windows 的“启动应用”中手动禁用桌面鱼宠。");
                }
                Some(Command::Clean)
            }
            _ => None,
        }
    }
}

fn set_capture_state(item: &CheckMenuItem, requested: bool, applied: bool) {
    item.set_checked(requested && applied);
    item.set_text(match (requested, applied) {
        (_, true) => CAPTURE,
        (true, false) => "截图隐藏未完全生效（点此取消）",
        (false, false) => "截图隐藏未完全关闭（点此开启）",
    });
    item.set_enabled(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PM_NOREMOVE, PeekMessageW, SetTimer};

    #[test]
    fn an_editor_or_a_repeat_click_cannot_switch_fish() {
        let menu = Menu::new();
        let fish = Submenu::new("鱼种", true);
        let current = Variety::Kohaku;
        let items = [
            (CheckMenuItem::new("红白", true, true, None), current),
            (
                CheckMenuItem::new("熊猫蝶尾", true, false, None),
                Variety::Panda,
            ),
        ];
        fish.append_items(&[&items[0].0, &items[1].0]).unwrap();
        menu.append(&fish).unwrap();
        let click = |i: usize| {
            let item = &items[i].0;
            item.set_checked(!item.is_checked());
            choose_variety(&items, item.id(), current, fish.is_enabled())
        };
        fish.set_enabled(false);
        assert_eq!(click(1), None);
        assert!(items[0].0.is_checked() && !items[1].0.is_checked());
        fish.set_enabled(true);
        assert_eq!(click(0), None);
        assert!(items[0].0.is_checked() && !items[1].0.is_checked());
        assert_eq!(click(1), Some(Variety::Panda));
        assert!(!items[0].0.is_checked() && items[1].0.is_checked());
    }

    #[test]
    fn display_menu_keeps_the_selected_identity_until_it_returns() {
        let mut screens = Displays::new(Display::One(17)).unwrap();
        let a = (17, "显示器 1 · A&B".to_owned());
        let b = (32, "显示器 2".to_owned());
        screens.update(vec![a.clone(), b.clone()]).unwrap();
        assert!(screens.items[2].0.is_checked());
        assert_eq!(screens.caption(), "显示器 1 · A&B");
        screens.update(vec![b.clone()]).unwrap();
        assert_eq!(screens.menu.items().len(), 3);
        assert!(screens.items.iter().all(|(item, _)| !item.is_checked()));
        assert!(screens.caption().contains("指定屏幕未连接"));
        screens.update(vec![b, a]).unwrap();
        assert!(screens.items[3].0.is_checked());
        let primary = screens.items[1].0.id();
        assert_eq!(choose(&screens.items, primary), Some(Display::Primary));
        assert!(screens.items[1].0.is_checked() && !screens.items[3].0.is_checked());
    }

    #[test]
    fn timed_and_manual_hiding_do_not_look_like_fullscreen() {
        assert!(status(true, false, false, None).contains("全屏"));
        assert!(status(true, false, true, None).contains("未连接"));
        assert!(status(false, false, false, None).contains("等待你叫回"));
        let timed = status(false, false, true, Some(12));
        assert!(timed.contains("12 分钟") && timed.contains("未连接"));
        assert_eq!(status(true, true, false, None), SHOWING);
        assert_eq!(habit(Variety::Panda), "熊猫蝶尾偏爱吐泡和打盹");
    }

    #[test]
    fn breeds_name_their_own_group() {
        let mut index = 0;
        for (group, count) in Variety::GROUPS {
            for (variety, _, name) in Variety::ALL.into_iter().skip(index).take(count) {
                assert_eq!(breed(variety), format!("{name} · {group}"));
            }
            index += count;
        }
        assert_eq!(index, Variety::ALL.len());
        assert_eq!(
            shortcut_label("快捷键 Ctrl+Alt+H（已被占用或无法注册）"),
            "快捷键 Ctrl+Alt+H（不可用）"
        );
    }

    #[test]
    fn capture_is_checked_only_after_all_windows_confirm() {
        let item = CheckMenuItem::new(CAPTURE, false, false, None);
        for (requested, applied) in [(true, true), (true, false), (false, false), (false, true)] {
            set_capture_state(&item, requested, applied);
            assert_eq!(item.is_checked(), requested && applied);
            assert_eq!(item.text() == CAPTURE, applied);
            assert!(item.is_enabled());
        }
    }

    #[test]
    fn slider_recovers_the_exact_tray_presets() {
        for (_, length) in SIZES {
            assert_eq!(slider_length(percent(length)), length);
        }
        for value in PERCENT.0..=PERCENT.1 {
            assert_eq!(percent(slider_length(value)), value);
        }
    }

    fn tray_with(run: impl FnOnce() + Send + 'static) -> Tray {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // 建立独立的消息队列，不创建图标、窗口或热键。
            unsafe {
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
                tx.send(GetCurrentThreadId()).unwrap();
            }
            run();
        });
        Tray {
            thread_id: rx.recv().unwrap(),
            thread,
            updates: mpsc::channel().0,
        }
    }

    #[test]
    fn shutdown_retries_a_quit_consumed_by_an_inner_loop() {
        let (tx, rx) = mpsc::channel();
        let tray = tray_with(move || unsafe {
            // 第一个循环取走退出消息。定时器保证即使没有重发，测试也能结束。
            let timer = SetTimer(None, 0, 1500, None);
            assert_ne!(timer, 0);
            let mut msg = MSG::default();
            let mut quit = || GetMessageW(&mut msg, None, 0, 0).0 == 0;
            let twice = quit() && quit();
            let _ = KillTimer(None, timer);
            tx.send(twice).unwrap();
        });
        drop(tray);
        assert!(rx.try_recv().unwrap());
    }

    #[test]
    fn stuck_tray_cannot_hold_the_last_frame_indefinitely() {
        let (release, wait) = mpsc::channel();
        let tray = tray_with(move || {
            let _ = wait.recv_timeout(Duration::from_secs(2));
        });
        let start = std::time::Instant::now();
        drop(tray);
        assert!(start.elapsed() < Duration::from_secs(1));
        release.send(()).unwrap();
    }
}
