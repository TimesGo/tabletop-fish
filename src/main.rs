// 发布版不弹出控制台窗口。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fish;
mod food;
mod icon;
mod platform;
mod render;
mod scanner;
mod settings;
mod stage;
mod textmap;

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fish::{Action, Area, Fish, Roam, Routine, Touch, Variety, View};
use food::Feeding;
use platform::{Instance, Pointer, Tray, TrayUpdate};
use render::{Frame, Gpu, Preview, Target};
use scanner::Scanner;
use settings::{Display, Edit, Settings};
use stage::Stage;
use textmap::Bounds;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId, WindowLevel};

/// 每隔多久检查一次显示器变化、全屏程序和重复打开。隐藏时程序只剩这项工作。
const SCAN: Duration = Duration::from_millis(500);
/// 每隔多久重新看一次屏幕上的文字。
const TEXT_SCAN: Duration = Duration::from_millis(1500);
/// 全屏程序消失后等多久再出现，避免切换窗口时闪进闪出。
const RETURN_DELAY: Duration = Duration::from_millis(1200);
const SNOOZE: Duration = Duration::from_secs(30 * 60);
const STATS_EVERY: Duration = Duration::from_secs(5);

/// 早六点到八点渐醒，晚八点到十点渐静。过渡两端放缓。
fn night_level(minute: u16) -> f32 {
    let t = match minute {
        360..480 => f32::from(480 - minute) / 120.0,
        480..1200 => 0.0,
        1200..1320 => f32::from(minute - 1200) / 120.0,
        _ => 1.0,
    };
    t * t * (3.0 - 2.0 * t)
}

/// 手动选择覆盖旧的定时收起。全屏与缺屏是独立的临时限制。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presence {
    Shown,
    Hidden,
    Until(Instant),
}

impl Presence {
    fn remaining(self, now: Instant) -> Option<u32> {
        match self {
            Self::Until(end) if end > now => {
                let minute = Duration::from_secs(60);
                Some((end - now).as_nanos().div_ceil(minute.as_nanos()) as u32)
            }
            _ => None,
        }
    }

    fn tick(&mut self, now: Instant) {
        if matches!(*self, Self::Until(end) if now >= end) {
            *self = Self::Shown;
        }
    }

    fn visible(self, selected: bool, blocked_at: Option<Instant>, now: Instant) -> bool {
        self == Self::Shown && selected && blocked_at.is_none_or(|t| now - t >= RETURN_DELAY)
    }
}

/// 调试和自动检查用的命令行参数。
struct Options {
    /// 停在主屏中央，便于自动检查。
    hold: bool,
    fps: f64,
    /// 临时指定体长（逻辑像素），不写入设置。
    length: Option<f64>,
    /// 设置文件位置，测试时用来与日常使用的隔离。
    settings: Option<PathBuf>,
    isolated: bool,
    /// 运行多少秒后退出。
    seconds: Option<f64>,
    /// 假装启动失败，用来检查错误提示。
    fail: bool,
}

impl Options {
    fn parse() -> Result<Self, String> {
        let mut o = Self {
            hold: false,
            fps: 60.0,
            length: None,
            settings: settings::default_path(),
            isolated: false,
            seconds: None,
            fail: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == "--settings" {
                o.isolated = true;
                o.settings = Some(args.next().ok_or("--settings 需要文件路径")?.into());
                continue;
            }
            let mut num = || {
                let v = args.next().and_then(|v| v.parse::<f64>().ok());
                v.filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or(format!("{a} 需要一个正数"))
            };
            match a.as_str() {
                "--hold" => o.hold = true,
                "--fail" => o.fail = true,
                "--fps" => o.fps = num()?.clamp(1.0, 240.0),
                "--length" => {
                    let (min, max) = Settings::LENGTHS.into_inner();
                    o.length = Some(num()?.clamp(min, max));
                }
                "--seconds" => o.seconds = Some(num()?),
                _ => return Err(format!("未知参数：{a}")),
            }
        }
        Ok(o)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Screen {
    pos: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
    primary: bool,
    identity: Option<(u64, String)>,
}

impl Screen {
    fn selected(&self, display: Display) -> bool {
        match display {
            Display::All => true,
            Display::Primary => self.primary,
            Display::One(id) => self.identity.as_ref().is_some_and(|p| p.0 == id),
        }
    }

    /// 同一位置的镜像只建一个窗口，身份有歧义时不给它分配固定屏。
    fn normalize(screens: &mut Vec<Self>) {
        screens.retain(|s| s.size.width > 0 && s.size.height > 0);
        screens.sort_by_key(|s| (s.pos.x, s.pos.y));
        screens.dedup_by(|other, first| {
            if other.pos != first.pos {
                return false;
            }
            first.primary |= other.primary;
            first.identity = None;
            true
        });
        for i in 0..screens.len() {
            let (before, rest) = screens.split_at_mut(i + 1);
            let screen = &mut before[i];
            if let Some(&(id, _)) = screen.identity.as_ref() {
                for other in rest.iter_mut().filter(|s| s.selected(Display::One(id))) {
                    other.identity = None;
                    screen.identity = None;
                }
            }
        }
    }

    fn bounds(&self) -> Bounds {
        let (x, y) = (self.pos.x, self.pos.y);
        [
            x,
            y,
            x + self.size.width as i32,
            y + self.size.height as i32,
        ]
    }

    fn area(&self) -> Area {
        Area {
            x: self.pos.x as f64,
            y: self.pos.y as f64,
            w: self.size.width as f64,
            h: self.size.height as f64,
            scale: self.scale,
        }
    }

    fn swim_bounds(&self, roam: Roam) -> Bounds {
        let a = roam.area(self.area());
        [a.x, a.y, a.x + a.w, a.y + a.h].map(|v| v as i32)
    }

    fn contains(&self, (x, y): (f64, f64)) -> bool {
        let [l, t, r, b] = self.bounds().map(f64::from);
        (l..r).contains(&x) && (t..b).contains(&y)
    }
}

/// 盖在一块显示器上的透明窗口。
struct Overlay {
    pointer: Pointer,
    target: Target,
    window: Arc<Window>,
    screen: Screen,
    visible: bool,
    capture_applied: bool,
    /// 最近一次发现应当隐藏的时间。
    blocked_at: Option<Instant>,
}

struct App {
    options: Options,
    settings: Settings,
    /// 设置改过但还没写入文件。拖动滑块时改动很密，攒到下次扫描再写。
    unsaved: bool,
    retry_at: Option<Instant>,
    /// 不保存，重新打开程序总会看到它。
    presence: Presence,
    /// 计时变化只在剩余分钟改变时通知窗口。
    remaining: Option<u32>,
    /// 鱼目前不在任何可见的屏幕上，下次出现时从边缘游进来。
    away: bool,
    tray: Tray,
    instance: Option<Instance>,
    /// 关闭“避开文字”时为 None，不读取屏幕。
    scanner: Option<Scanner>,
    next_text_scan: Instant,
    /// 上一帧鱼和影子所在的区域。
    fish_region: Bounds,
    overlays: Vec<Overlay>,
    gpu: Option<Gpu>,
    fish: Option<Fish>,
    food: Option<Feeding>,
    night: f32,
    /// 设置窗口开着时才有。
    preview: Option<Preview>,
    start: Instant,
    last_draw: Instant,
    next_frame: Instant,
    next_scan: Instant,
    stats: Stats,
    error: Option<render::Error>,
}

/// 只在开关需要时读光标；全部关掉后一次都不读。
fn cursor_for(touch: Touch, read: impl FnOnce() -> Option<(f64, f64)>) -> Option<(f64, f64)> {
    touch.reads().then(read).flatten()
}

struct Stats {
    since: Instant,
    last: Option<Instant>,
    frames: u32,
    worst: Duration,
    output: Option<std::sync::mpsc::SyncSender<(f64, f64, f32)>>,
}

impl Stats {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            last: Some(now),
            frames: 0,
            worst: Duration::ZERO,
            output: Self::output(),
        }
    }

    // 日志接收端有时比一帧还慢。最多积压一条统计，渲染线程不等写入。
    fn output() -> Option<std::sync::mpsc::SyncSender<(f64, f64, f32)>> {
        if !log::log_enabled!(log::Level::Info) {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            if std::io::stderr().as_raw_handle().is_null() {
                return None;
            }
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("stats".into())
            .spawn(move || {
                for (fps, worst, opacity) in rx {
                    log::info!("{fps:.1} 帧/秒，最长间隔 {worst:.1} ms，不透明度 {opacity:.2}");
                }
            })
            .ok()?;
        Some(tx)
    }

    fn pause(&mut self) {
        self.last = None;
    }

    fn frame(&mut self, now: Instant, opacity: f32, submitted: bool) {
        // 全部隐藏后，从重新游入屏幕的第一张画面起算。
        let Some(last) = self.last else {
            if submitted {
                self.since = now;
                self.last = Some(now);
                self.frames = 0;
                self.worst = Duration::ZERO;
            }
            return;
        };
        self.worst = self.worst.max(now - last);
        if submitted {
            self.last = Some(now);
            self.frames += 1;
        }
        let span = now - self.since;
        if span >= STATS_EVERY {
            if let Some(output) = &self.output {
                let _ = output.try_send((
                    self.frames as f64 / span.as_secs_f64(),
                    self.worst.as_secs_f64() * 1e3,
                    opacity,
                ));
            }
            self.since = now;
            self.frames = 0;
            self.worst = Duration::ZERO;
        }
    }
}

impl App {
    /// 让覆盖窗口与当前显示器一一对应。
    fn sync_screens(&mut self, el: &ActiveEventLoop, rebuild: bool) -> Result<bool, render::Error> {
        if rebuild {
            self.scanner = None;
        }
        let mut screens: Vec<Screen> = el
            .available_monitors()
            .filter_map(|m| {
                let info = platform::display_info(&m)?;
                Some(Screen {
                    pos: info.pos,
                    size: info.size,
                    scale: m.scale_factor(),
                    primary: info.primary,
                    identity: info.identity,
                })
            })
            .collect();
        Screen::normalize(&mut screens);

        let mut blocked = Vec::new();
        let previous = self.overlays.len();
        self.overlays.retain(|o| {
            if !rebuild && screens.contains(&o.screen) {
                return true;
            }
            // 重建窗口时仍要遵守这块屏幕退出全屏后的等待时间。
            if let Some(at) = o.blocked_at {
                blocked.push((o.screen.clone(), at));
            }
            false
        });
        let changed = self.overlays.len() != previous || self.overlays.len() != screens.len();
        if changed {
            self.scanner = None;
        }
        for screen in screens {
            if !self.overlays.iter().any(|o| o.screen == screen) {
                let mut overlay = self.open(el, screen)?;
                overlay.blocked_at = blocked.iter().find_map(|(old, at)| {
                    let same = match &old.identity {
                        Some((id, _)) => overlay.screen.selected(Display::One(*id)),
                        None => *old == overlay.screen,
                    };
                    same.then_some(*at)
                });
                self.overlays.push(overlay);
            }
        }
        if changed {
            self.cancel_feed();
            let choices = self
                .overlays
                .iter()
                .filter_map(|o| {
                    let s = &o.screen;
                    let (id, name) = s.identity.as_ref()?;
                    let suffix = if s.primary { " · 主屏" } else { "" };
                    Some((
                        *id,
                        format!("{name} · {}×{}{suffix}", s.size.width, s.size.height),
                    ))
                })
                .collect();
            self.tray.update(TrayUpdate::Displays(choices));
            self.report_capture();
        }
        Ok(changed)
    }

    fn report_capture(&self) {
        self.tray.update(TrayUpdate::Capture {
            on: self.settings.hide_in_capture,
            applied: self.overlays.iter().all(|o| o.capture_applied),
        });
    }

    fn open(&mut self, el: &ActiveEventLoop, screen: Screen) -> Result<Overlay, render::Error> {
        let attrs = Window::default_attributes()
            .with_title("Tabletop Fish")
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_active(false)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_position(screen.pos)
            .with_inner_size(screen.size);
        let window = Arc::new(el.create_window(platform::overlay_attributes(attrs))?);
        window.set_cursor_hittest(false)?;
        platform::finish_overlay(&window);
        let capture_applied =
            !self.settings.hide_in_capture || platform::hide_from_capture(&window, true);
        if self.options.fail {
            return Err("检查用的假错误".into());
        }
        let target = match &self.gpu {
            Some(gpu) => gpu.target(window.clone())?,
            None => {
                let (gpu, target) = Gpu::new(window.clone())?;
                self.gpu = Some(gpu);
                target
            }
        };
        platform::watch_display(&window);
        log::info!(
            "覆盖显示器 {:?}，窗口实际大小 {:?}",
            screen.pos,
            window.inner_size()
        );
        Ok(Overlay {
            pointer: Pointer::new(&window, screen.bounds())?,
            target,
            window,
            screen,
            visible: false,
            capture_applied,
            blocked_at: None,
        })
    }

    /// 决定每块屏幕上是否显示。隐藏的窗口完全不参与合成，不影响全屏程序。
    fn update_visibility(&mut self, now: Instant, refresh: bool) {
        self.presence.tick(now);
        self.night = if self.settings.day_cycle {
            night_level(platform::local_minute())
        } else {
            0.0
        };
        let shown = self.presence == Presence::Shown;
        let remaining = self.presence.remaining(now);
        let blocked = if shown && self.settings.hide_in_fullscreen {
            let bounds: Vec<_> = self.overlays.iter().map(|o| o.screen.bounds()).collect();
            platform::fullscreen(&bounds)
        } else {
            vec![false; self.overlays.len()]
        };
        let mut changed = refresh;
        let mut missing = true;
        for (o, blocked) in self.overlays.iter_mut().zip(blocked) {
            if !self.settings.hide_in_fullscreen {
                o.blocked_at = None;
            } else if blocked {
                o.blocked_at = Some(now);
            }
            let selected = o.screen.selected(self.settings.display);
            missing &= !selected;
            let visible = self.presence.visible(selected, o.blocked_at, now);
            if visible == o.visible {
                continue;
            }
            changed = true;
            self.scanner = None;
            o.visible = visible;
            if !visible {
                o.pointer.hide();
            }
            if let (false, Some(gpu)) = (visible, &self.gpu) {
                gpu.clear(&mut o.target);
            }
            platform::show_overlay(&o.window, visible);
            log::info!(
                "{} {:?}",
                if visible { "显示" } else { "隐藏" },
                o.screen.pos
            );
        }
        if changed || self.remaining != remaining {
            self.remaining = remaining;
            let visible = self.overlays.iter().any(|o| o.visible);
            self.tray.update(TrayUpdate::Visibility {
                shown,
                visible,
                missing,
                remaining,
            });
            if !visible {
                self.stats.pause();
            }
        }
        if changed {
            self.relocate();
        }
    }

    /// 鱼所在的屏幕被隐藏后，让它从另一块屏幕的边缘游进来；没有别的屏幕就等着。
    fn relocate(&mut self) {
        let Some(fish) = &mut self.fish else { return };
        let mut open = self.overlays.iter().filter(|o| o.visible);
        if !self.away && open.clone().any(|o| o.screen.contains(fish.position())) {
            return;
        }
        self.food = None;
        fish.cancel_feed();
        match open.next() {
            Some(o) => {
                fish.enter(o.screen.area());
                self.away = false;
            }
            None => {
                self.away = true;
                fish.look_away();
            }
        }
    }

    fn cancel_feed(&mut self) {
        self.food = None;
        if let Some(fish) = &mut self.fish {
            fish.cancel_feed();
        }
    }

    /// 只有正在桌面上游的鱼能接食，不因为投喂而解除用户的收起或全屏避让。
    fn feed(&mut self) -> &'static str {
        let Some(fish) = &mut self.fish else {
            return "等小鱼游出来再喂吧";
        };
        let here = self
            .overlays
            .iter()
            .find(|o| o.visible && o.screen.contains(fish.position()));
        let Some(o) = here.filter(|_| !self.options.hold) else {
            return "等小鱼游出来再喂吧";
        };
        if !fish.feed() {
            return "小鱼还在吃，稍等一会儿";
        }
        self.food = Some(Feeding::drop_near(
            fish,
            self.settings.roam.area(o.screen.area()),
        ));
        "已投一粒食，看看桌面上的小鱼"
    }

    fn apply(&mut self, command: Command) {
        let refresh = matches!(command, Command::Display(_));
        match command {
            Command::Quit | Command::Clean => return,
            Command::Preview(stage) => {
                let gpu = self.gpu.as_ref();
                self.preview = gpu.map(|gpu| Preview::new(gpu, stage, &self.settings));
                self.next_frame = Instant::now();
                return;
            }
            Command::Toggle | Command::Hide => {
                // 以已执行的命令为准。热键可能在托盘收到上一次显隐回执之前到达。
                self.presence =
                    if matches!(command, Command::Hide) || self.presence == Presence::Shown {
                        Presence::Hidden
                    } else {
                        Presence::Shown
                    };
                return self.update_visibility(Instant::now(), true);
            }
            Command::Snooze => {
                let now = Instant::now();
                self.presence = Presence::Until(now + SNOOZE);
                return self.update_visibility(now, true);
            }
            Command::Display(display) => {
                if display != self.settings.display {
                    self.scanner = None;
                    self.cancel_feed();
                    self.settings.display = display;
                }
            }
            Command::Roam(roam) => {
                self.scanner = None;
                self.settings.roam = roam;
                if let Some(fish) = &mut self.fish {
                    fish.set_roam(roam);
                }
            }
            Command::Opacity(opacity) => self.settings.opacity = opacity,
            Command::Feed => {
                self.update_visibility(Instant::now(), false);
                let feedback = self.feed();
                return self.tray.update(TrayUpdate::Feedback(feedback));
            }
            Command::Preferred(action) => self.settings.preferred = action,
            Command::DayCycle(on) => self.settings.day_cycle = on,
            Command::Edit(edit) => {
                let recall = matches!(edit, Edit::Recall(_));
                let note = match self.settings.edit(edit) {
                    Ok(message) => message,
                    Err(message) => return self.tray.update(TrayUpdate::Feedback(message)),
                };
                if recall && let Some(fish) = &mut self.fish {
                    fish.cancel_feed();
                    self.food = None;
                    fish.set_variety(self.settings.variety);
                    fish.set_view(self.settings.view);
                    fish.set_length(self.settings.length);
                    fish.set_routine(self.settings.routine);
                }
                self.tray.update(TrayUpdate::Collection(
                    Box::new(self.settings.clone()),
                    note,
                ));
            }
            Command::Length(length) => {
                self.settings.length = length;
                if let Some(fish) = &mut self.fish {
                    fish.set_length(length);
                }
            }
            Command::View(view) => {
                self.settings.view = view;
                if let Some(fish) = &mut self.fish {
                    fish.set_view(view);
                }
            }
            Command::Variety(variety) => {
                self.settings.change_variety(variety);
                if let Some(fish) = &mut self.fish {
                    fish.set_variety(variety);
                }
            }
            Command::HideInFullscreen(on) => self.settings.hide_in_fullscreen = on,
            Command::Touch(touch) => {
                self.settings.touch = touch;
                if !touch.can_grab() {
                    for o in &mut self.overlays {
                        o.pointer.hide();
                    }
                }
                if let Some(fish) = &mut self.fish {
                    fish.set_touch(touch);
                }
            }
            Command::Routine(routine) => {
                self.settings.routine = routine;
                if let Some(fish) = &mut self.fish {
                    fish.set_routine(routine);
                }
            }
            Command::AvoidText(on) => {
                self.settings.avoid_text = on;
                self.settings.welcomed = true;
                if !on {
                    self.scanner = None;
                }
            }
            Command::HideInCapture(on) => {
                self.settings.hide_in_capture = on;
                for o in &mut self.overlays {
                    o.capture_applied = platform::hide_from_capture(&o.window, on);
                }
                self.report_capture();
            }
            Command::Hotkey(on) => self.settings.hotkey = on,
        }
        self.update_visibility(Instant::now(), refresh);
        self.unsaved = true;
    }

    fn save(&mut self, exiting: bool) {
        if !self.unsaved || !exiting && self.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let result = self
            .options
            .settings
            .as_deref()
            .ok_or_else(|| std::io::Error::other("找不到设置目录"))
            .and_then(|path| self.settings.save(path));
        match result {
            Ok(()) => {
                self.unsaved = false;
                if self.retry_at.take().is_some() {
                    self.tray.update(TrayUpdate::SaveFailed(false));
                }
            }
            Err(e) => {
                if self.retry_at.is_none() {
                    log::warn!("保存设置失败：{e}");
                    self.tray.update(TrayUpdate::SaveFailed(true));
                }
                self.retry_at = Some(Instant::now() + Duration::from_secs(5));
            }
        }
    }

    /// 删除保存的设置，并且不再写入。
    fn clean(&mut self) {
        self.unsaved = false;
        let Some(path) = self.options.settings.take() else {
            return;
        };
        // 默认目录里可能有旧版本替换失败时留下的副本。自定义路径旁的文件不归程序所有。
        let default = Some(&path) == settings::default_path().as_ref();
        let temp = default.then(|| path.with_extension("tmp"));
        for file in std::iter::once(&path).chain(temp.as_ref()) {
            if let Err(e) = std::fs::remove_file(file)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("删除设置失败：{e}");
                platform::alert(&format!(
                    "设置没能删除，可以手动删掉这个文件：\n\n{}",
                    file.display()
                ));
            }
        }
        // 只删自己建的文件夹；里面还有别的东西时系统会拒绝。
        if default && let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }

    /// 定时请求读屏。只读鱼所在的那块屏幕。
    fn scan_text(&mut self, now: Instant) {
        if !self.settings.may_read_screen()
            || self.options.hold
            || !self.overlays.iter().any(|o| o.visible)
        {
            self.scanner = None;
            return;
        }
        let Some(fish) = &self.fish else { return };
        if now < self.next_text_scan {
            return;
        }
        self.next_text_scan = now + TEXT_SCAN;
        if self.scanner.is_none() {
            self.scanner = Scanner::new()
                .inspect_err(|e| log::warn!("无法启动读屏线程：{e}"))
                .ok();
        }
        let (x, y) = fish.position();
        let open = self.overlays.iter().filter(|o| o.visible);
        let areas: Vec<Area> = open.clone().map(|o| o.screen.area()).collect();
        let here = fish::nearest(&areas, x, y);
        let Some(o) = open.into_iter().find(|o| Some(o.screen.area()) == here) else {
            return;
        };
        if let Some(scanner) = &mut self.scanner {
            // 读屏期间鱼还在游，四周多留一些。
            let margin = (o.screen.scale * 60.0) as i32;
            let [l, t, r, b] = self.fish_region;
            let skip = [l - margin, t - margin, r + margin, b + margin];
            scanner.request(
                o.screen.swim_bounds(self.settings.roam),
                o.screen.scale,
                skip,
            );
        }
    }

    fn draw(&mut self, now: Instant) {
        self.scan_text(now);
        let dt = (now - self.last_draw).as_secs_f32();
        self.last_draw = now;
        if let (Some(preview), Some(gpu)) = (&mut self.preview, &self.gpu) {
            preview.set_habits(self.settings.preferred, self.night);
            if !preview.draw(gpu, &self.settings, dt) {
                self.preview = None;
            }
        }
        // 鱼收起来时，设置窗口里的预览照常。
        if !self.overlays.iter().any(|o| o.visible) {
            return;
        }
        let open = self.overlays.iter().filter(|o| o.visible);
        let areas: Vec<Area> = open.map(|o| o.screen.area()).collect();
        let Some(gpu) = &mut self.gpu else { return };
        let fish = match &mut self.fish {
            Some(fish) => fish,
            None => {
                let home = self
                    .overlays
                    .iter()
                    .find(|o| o.visible && o.screen.primary)
                    .map_or(areas[0], |o| o.screen.area());
                let length = self.options.length.unwrap_or(self.settings.length);
                let seed = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(1, |d| d.as_nanos() as u64);
                let mut fish = Fish::new(home, length, self.settings.view, seed);
                fish.set_variety(self.settings.variety);
                fish.set_roam(self.settings.roam);
                fish.set_touch(self.settings.touch);
                fish.set_routine(self.settings.routine);
                self.fish.insert(fish)
            }
        };
        fish.set_habits(self.settings.preferred, self.night);
        match areas.first() {
            Some(area) if self.options.hold => fish.hold(*area, dt),
            _ => {
                let cursor = cursor_for(self.settings.touch, platform::cursor_position);
                let text = self.scanner.as_mut().and_then(Scanner::map);
                let press = self.overlays.iter().find_map(|o| o.pointer.sample());
                fish.step_at_zoom(&areas, cursor, text, dt, 1.0, press);
            }
        }
        let food = self.food.and_then(|pellet| {
            let (mouth, progress) = fish.feeding()?;
            pellet.approach(mouth, progress, fish.on_screen())
        });
        if food.is_none() {
            self.food = None;
        }
        let frame = Frame {
            food,
            pose: fish.pose(),
            on_screen: fish.on_screen(),
            height: fish.height(),
            opacity: fish.opacity() * self.settings.alpha(),
            bubbles: fish.bubbles().collect(),
            ripples: fish.ripples().collect(),
        };
        let grab = self.settings.touch.can_grab() && !self.options.hold;
        let at = gpu.draw_fish(&frame, grab);
        // 影子向右下偏移，多算一些。
        let (size, shadow) = (at.size as i32, at.size as i32 / 6);
        self.fish_region = [at.x, at.y, at.x + size + shadow, at.y + size + shadow];
        let mut submitted = false;
        let roam = self.settings.roam;
        let (x, y) = fish.position();
        let home = if roam == Roam::Free {
            None
        } else {
            fish::nearest(&areas, x, y)
        };
        for o in self.overlays.iter_mut().filter(|o| o.visible) {
            let clip = o.screen.swim_bounds(roam);
            if home.is_some_and(|screen| screen != o.screen.area()) {
                o.pointer.show(&[], clip);
                gpu.clear(&mut o.target);
                continue;
            }
            let rows = home.map(|_| {
                let [_, top, _, bottom] = clip;
                let y = o.screen.pos.y;
                ((top - y) as u32, (bottom - y) as u32)
            });
            let drawn = gpu.present(
                &mut o.target,
                (o.screen.pos.x, o.screen.pos.y),
                &frame,
                at,
                rows,
            );
            if drawn && grab {
                o.pointer.show(gpu.hit_rows(), clip);
            }
            submitted |= drawn;
        }
        self.stats.frame(Instant::now(), frame.opacity, submitted);
    }

    fn fail(&mut self, el: &ActiveEventLoop, e: render::Error) {
        self.error = Some(e);
        el.exit();
    }
}

/// 来自托盘的操作。
#[derive(Clone, Debug)]
pub enum Command {
    /// 设置窗口打开了，往这里画预览。
    Preview(Weak<Stage>),
    Toggle,
    Hide,
    Snooze,
    Display(Display),
    Roam(Roam),
    Opacity(u8),
    Feed,
    Edit(Edit),
    DayCycle(bool),
    Preferred(Option<Action>),
    /// 体长（逻辑像素）。
    Length(f64),
    View(View),
    Variety(Variety),
    HideInFullscreen(bool),
    Touch(Touch),
    Routine(Routine),
    /// 用户亲自决定是否避开文字，也就是是否允许读屏。
    AvoidText(bool),
    HideInCapture(bool),
    Hotkey(bool),
    /// 删除设置并退出。
    Clean,
    Quit,
}

impl ApplicationHandler<Command> for App {
    fn user_event(&mut self, el: &ActiveEventLoop, command: Command) {
        match command {
            Command::Quit => el.exit(),
            Command::Clean => {
                self.clean();
                el.exit();
            }
            other => self.apply(other),
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if let Err(e) = self.sync_screens(el, false) {
            return self.fail(el, e);
        }
        self.update_visibility(Instant::now(), true);
        if !self.unsaved
            && let Some(path) = &self.options.settings
            && Some(path) == settings::default_path().as_ref()
            && matches!(path.try_exists(), Ok(false))
        {
            // 第一次正常启动只提示托盘入口。保存默认值，不改变任何读屏授权。
            self.tray.update(TrayUpdate::Welcome);
            self.unsaved = true;
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let WindowEvent::CloseRequested = event {
            el.exit();
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.save(true);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self
            .options
            .seconds
            .is_some_and(|s| (now - self.start).as_secs_f64() >= s)
        {
            return el.exit();
        }
        let rebuild = platform::displays_changed();
        if now >= self.next_scan || rebuild {
            self.next_scan = now + SCAN;
            self.save(false);
            let changed = match self.sync_screens(el, rebuild) {
                Ok(changed) => changed,
                Err(e) => return self.fail(el, e),
            };
            // 收起时先叫回来，已经开着就直接进入设置。
            let called = self.instance.as_ref().is_some_and(Instance::called);
            if called && self.presence == Presence::Shown {
                self.tray.update(TrayUpdate::OpenSettings);
            }
            if called {
                self.presence = Presence::Shown;
            }
            self.update_visibility(now, changed || called);
        }
        if self.preview.is_none() && !self.overlays.iter().any(|o| o.visible) {
            return el.set_control_flow(ControlFlow::WaitUntil(self.next_scan));
        }
        if now >= self.next_frame {
            self.draw(now);
            self.next_frame += Duration::from_secs_f64(1.0 / self.options.fps);
            // 落后太多（例如从睡眠恢复）时不追帧。
            self.next_frame = self
                .next_frame
                .max(Instant::now() - Duration::from_millis(5));
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            // 没有控制台，不提示的话用户只会看到什么都没发生。
            platform::alert(&format!("小鱼没能启动。\n\n{e}"));
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), render::Error> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("tabletop_fish=info,warn"),
    )
    .init();
    let options = Options::parse()?;
    let instance = match &options.settings {
        Some(path) => match Instance::acquire(path) {
            Ok(None) => {
                log::info!("已经在运行，把它叫出来");
                return Ok(());
            }
            Ok(some) => some,
            Err(e) => {
                log::warn!("无法检查重复打开：{e}");
                None
            }
        },
        None => None,
    };
    let settings = options
        .settings
        .as_deref()
        .map(Settings::load)
        .transpose()
        .map_err(|e| {
            format!("无法读取设置，请检查文件权限或占用情况后重试。原设置已保留。\n\n{e}")
        })?
        .unwrap_or_default();
    if !options.isolated {
        platform::autostart::repair();
    }
    let event_loop = EventLoop::<Command>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let tray = Tray::new(settings.clone(), options.isolated, move |command| {
        let _ = proxy.send_event(command);
    })
    .map_err(|e| {
        format!("无法创建任务栏图标，暂时不能设置或退出小鱼。请等任务栏恢复后再试。\n\n{e}")
    })?;
    let now = Instant::now();
    let mut app = App {
        options,
        settings,
        unsaved: false,
        retry_at: None,
        presence: Presence::Shown,
        remaining: None,
        away: false,
        tray,
        instance,
        scanner: None,
        next_text_scan: now,
        fish_region: [0; 4],
        overlays: Vec::new(),
        gpu: None,
        fish: None,
        food: None,
        night: 0.0,
        preview: None,
        start: now,
        last_draw: now,
        next_frame: now,
        next_scan: now + SCAN,
        stats: Stats::new(now),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    let unsaved = app.unsaved;
    let error = app.error.take();
    drop(app);
    if unsaved {
        platform::alert(
            "设置未能保存。请检查设置目录的写入权限和磁盘空间，下次启动时需要重新调整。",
        );
    }
    error.map_or(Ok(()), |e| {
        Err(format!("请确认显卡和驱动支持 DirectX 12。\n\n详细信息：{e}").into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_night_is_continuous_at_midnight_and_through_twilight() {
        for h in [0, 2, 5, 6, 22, 23] {
            assert_eq!(night_level(h * 60), 1.0);
        }
        for h in [8, 12, 18, 20] {
            assert_eq!(night_level(h * 60), 0.0);
        }
        assert_eq!(night_level(7 * 60), 0.5);
        assert_eq!(night_level(21 * 60), 0.5);
        for m in 0..1440 {
            let (a, b) = (night_level(m), night_level((m + 1) % 1440));
            assert!((0.0..=1.0).contains(&a));
            assert!((b - a).abs() < 0.013);
            if (360..480).contains(&m) {
                assert!(a > b);
            }
            if (1200..1320).contains(&m) {
                assert!(a < b);
            }
        }
    }

    #[test]
    fn a_timer_ends_once_and_respects_other_reasons_to_hide() {
        let start = Instant::now();
        let end = start + SNOOZE;
        let mut timed = Presence::Until(end);
        assert_eq!(timed.remaining(start), Some(30));
        assert_eq!(timed.remaining(start + Duration::from_secs(60)), Some(29));
        let last = end - Duration::from_nanos(1);
        timed.tick(last);
        assert_eq!(timed.remaining(last), Some(1));
        assert!(!timed.visible(true, None, last));
        timed.tick(end);
        assert_eq!(timed.remaining(end), None);
        assert!(!timed.visible(false, None, end));
        assert!(!timed.visible(true, Some(end), end));
        assert!(timed.visible(true, Some(end), end + RETURN_DELAY));
        assert!(timed.visible(true, None, end));
        for manual in [Presence::Hidden, Presence::Shown] {
            let mut state = manual;
            state.tick(end + SCAN);
            assert_eq!(state, manual);
            assert_eq!(state.remaining(last), None);
        }
    }

    fn monitor(x: i32, id: u64) -> Screen {
        Screen {
            pos: (x, 0).into(),
            size: (1920, 1080).into(),
            primary: x == 0,
            scale: 1.0,
            identity: Some((id, "同型号".into())),
        }
    }

    #[test]
    fn fixed_display_follows_the_monitor_and_never_borrows_a_replacement() {
        let fixed = Display::One(2);
        let mut left = monitor(-1080, 2);
        left.scale = 1.5;
        left.size = (1080, 1920).into();
        let mut screens = vec![monitor(0, 1), left];
        Screen::normalize(&mut screens);
        assert!(screens.iter().all(|s| s.selected(Display::All)));
        assert!(screens[0].selected(fixed));
        assert!(!screens[0].selected(Display::Primary));
        assert!(!screens[1].selected(fixed));
        screens = vec![monitor(0, 2), monitor(1920, 1)];
        Screen::normalize(&mut screens);
        assert!(screens[0].selected(fixed) && screens[0].selected(Display::Primary));
        screens[0] = monitor(0, 3);
        Screen::normalize(&mut screens);
        assert!(!screens.iter().any(|s| s.selected(fixed)));
    }

    #[test]
    fn cloned_and_ambiguous_displays_cannot_be_pinned() {
        let mut screens = vec![
            monitor(0, 1),
            monitor(0, 2),
            monitor(1920, 3),
            monitor(3840, 3),
        ];
        Screen::normalize(&mut screens);
        assert_eq!(screens.len(), 3);
        assert!(screens[0].selected(Display::Primary));
        assert!(screens.iter().all(|s| s.identity.is_none()));
    }

    #[test]
    fn text_sampling_stays_inside_the_same_band_as_the_fish() {
        let mut screen = monitor(-1080, 2);
        screen.pos.y = -800;
        screen.size = (1080, 1921).into();
        screen.scale = 1.5;
        assert_eq!(screen.swim_bounds(Roam::Free), screen.bounds());
        assert_eq!(screen.swim_bounds(Roam::Top), [-1080, -800, 0, -160]);
        assert_eq!(screen.swim_bounds(Roam::Bottom), [-1080, 481, 0, 1121]);
    }

    #[test]
    fn skipped_redraws_do_not_count_as_frames() {
        let start = Instant::now();
        let mut stats = Stats::new(start);
        stats.frame(start + Duration::from_millis(17), 1.0, true);
        stats.frame(start + Duration::from_millis(34), 1.0, false);
        stats.frame(start + Duration::from_millis(51), 1.0, true);
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.worst, Duration::from_millis(34));
    }

    #[test]
    fn stalled_log_output_does_not_queue_more_frames() {
        let start = Instant::now();
        let mut stats = Stats::new(start);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        stats.output = Some(tx);
        stats.frame(start + STATS_EVERY, 0.5, true);
        stats.frame(start + STATS_EVERY * 2, 0.8, true);
        assert_eq!(rx.try_recv().unwrap().2, 0.5);
        assert!(rx.try_recv().is_err());
        stats.pause();
        stats.frame(start + STATS_EVERY * 3, 0.8, true);
        stats.frame(start + STATS_EVERY * 4, 1.0, true);
        assert_eq!(rx.try_recv().unwrap().2, 1.0);
    }

    #[test]
    fn hidden_time_does_not_count_as_a_stall() {
        let start = Instant::now();
        let mut stats = Stats::new(start);
        let tick = Duration::from_millis(17);
        stats.frame(start + tick, 1.0, true);
        stats.pause();
        let back = start + Duration::from_secs(21);
        stats.frame(back - tick, 1.0, false);
        stats.frame(back, 1.0, true);
        stats.frame(back + tick, 1.0, true);
        assert_eq!(stats.worst, tick);
        assert_eq!(stats.since, back);
        assert_eq!(stats.frames, 1);
    }

    fn reads(touch: Touch) -> u32 {
        let mut count = 0;
        for _ in 0..60 {
            cursor_for(touch, || {
                count += 1;
                Some((0.0, 0.0))
            });
        }
        count
    }

    #[test]
    fn stops_reading_the_cursor_when_switched_off() {
        assert_eq!(reads(Touch::default()), 60);
        let off = Touch {
            on: false,
            ..Default::default()
        };
        assert_eq!(reads(off), 0);
        let nothing = Touch {
            on: true,
            grab: false,
            parts: [false; fish::Intent::COUNT],
        };
        assert_eq!(reads(nothing), 0);
    }
}
