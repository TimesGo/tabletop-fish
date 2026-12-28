//! 设置窗口里的预览画面。鱼在主线程里画，窗口在托盘线程里，两边通过这里交换。

use std::f32::consts::{PI, TAU};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::fish::{Action, Intent, Press, Variety};

/// 缩略图编号：前面是各品种（在 `Variety::ALL` 里的位置），从这里起是各动作。
pub const ACTION_THUMBS: usize = Variety::ALL.len();
/// 缩略图一共几张。
pub const THUMBS: usize = ACTION_THUMBS + Action::COUNT;

/// 预览里想看什么。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// 只是游。
    #[default]
    Swim,
    /// 按真实节律随机做动作。
    Random,
    /// 指定的动作，以及是否循环。
    Act(Action, bool),
}

/// 预览区怎么用鼠标。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// 转着看：镜头跟着鱼，拖动旋转。
    #[default]
    Look,
    /// 逗一逗：镜头固定，光标逗鱼。
    Tease,
}

/// 窗口里此刻的要求。
#[derive(Clone, Copy, Debug, Default)]
pub struct Wanted {
    pub show: Show,
    /// 每点一次加一，重复点同一项也算新的要求。
    pub serial: u32,
    pub mode: Mode,
    /// 桌面互动关闭时，用户单独点了预览试玩。
    pub trial: bool,
    /// 试玩时的光标，相对预览区左上角的像素。
    pub cursor: Option<(f64, f64)>,
}

/// 预览里的鱼在做什么。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    pub playing: Option<Action>,
    pub mood: Option<Intent>,
    pub held: bool,
}

/// 一张画好的图，BGRA，颜色已预乘不透明度。
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// 画成了实际大小的几倍。放不下时小于 1。
    pub zoom: f32,
}

/// 窗口需要多大的图（物理像素），随缩放比例变化。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sizes {
    pub main: (u32, u32),
    /// 品种和动作的格子大小不同。
    pub portrait: (u32, u32),
    pub thumb: (u32, u32),
    pub scale: f64,
}

/// 还没被窗口取走的图。
#[derive(Default)]
pub struct Pictures {
    pub main: Option<Picture>,
    /// 缩略图，编号见 `ACTION_THUMBS`。
    pub thumbs: Vec<(usize, Picture)>,
    pub status: Status,
}

#[derive(Default)]
struct Shared {
    sizes: Sizes,
    /// 用户把鱼转到了哪里：左右和俯仰（弧度）。
    turn: [f32; 2],
    held: bool,
    /// “逗一逗”的点按与拖动，独立于“转着看”的镜头角度。
    press: Option<Press>,
    wanted: Wanted,
    pictures: Pictures,
    /// 窗口已经换下的主图。只留一张，缩略图不参与交换。
    spare: Vec<u8>,
}

/// 窗口关闭后随之释放，主线程只留弱引用，据此停止绘制。
pub struct Stage {
    shared: Mutex<Shared>,
    /// 通知窗口来取图。
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Stage {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            shared: Mutex::default(),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn sizes(&self) -> Sizes {
        self.lock().sizes
    }

    pub fn resize(&self, sizes: Sizes) {
        self.lock().sizes = sizes;
    }

    /// 按住或松开预览里的鱼。
    pub fn hold(&self, held: bool) {
        self.lock().held = held;
    }

    pub fn wanted(&self) -> Wanted {
        self.lock().wanted
    }

    pub fn ask(&self, show: Show) {
        let mut s = self.lock();
        s.wanted.show = show;
        s.wanted.serial = s.wanted.serial.wrapping_add(1);
    }

    /// 换模式时松开手、收走光标，转过的角度随后自己转回去。
    pub fn set_mode(&self, mode: Mode) {
        let mut s = self.lock();
        s.wanted.mode = mode;
        s.wanted.trial = false;
        s.wanted.cursor = None;
        if mode == Mode::Tease && s.wanted.show == Show::Random {
            s.wanted.show = Show::Swim;
            s.wanted.serial = s.wanted.serial.wrapping_add(1);
        }
        s.held = false;
        s.press = None;
    }

    pub fn set_trial(&self, trial: bool) {
        let mut s = self.lock();
        s.wanted.trial = trial && s.wanted.mode == Mode::Tease;
        s.wanted.cursor = None;
        s.press = None;
    }

    /// 光标在预览区里的位置，离开时为 None。只有“逗一逗”时理会。
    pub fn point(&self, cursor: Option<(f64, f64)>) {
        let mut s = self.lock();
        s.wanted.cursor = cursor.filter(|_| s.wanted.mode == Mode::Tease);
    }

    pub fn press(&self, at: (f64, f64)) {
        let mut s = self.lock();
        if s.wanted.mode == Mode::Tease {
            s.press = Some(Press::new(at, s.sizes.scale));
        }
    }

    pub fn pull(&self, at: (f64, f64), released: bool) {
        if let Some(p) = &mut self.lock().press {
            p.update(at, released);
        }
    }

    pub fn lost_capture(&self) {
        let mut s = self.lock();
        s.held = false;
        // 正常松手也会收到这条消息。保留尚未画出的最后一个落点。
        s.press = s.press.filter(|p| p.released);
    }

    pub fn sample_press(&self) -> Option<Press> {
        Press::sample(&mut self.lock().press)
    }

    /// 主线程报告鱼的状态，随下一张画面取走。
    pub fn report(&self, status: Status) {
        self.lock().pictures.status = status;
    }

    /// 拖动时转动多少弧度。
    pub fn drag(&self, across: f32, up: f32) {
        let mut s = self.lock();
        if s.wanted.mode == Mode::Tease {
            return;
        }
        s.turn[0] = (s.turn[0] + across + PI).rem_euclid(TAU) - PI;
        s.turn[1] = (s.turn[1] + up).clamp(-1.9, 1.9);
    }

    /// 当前转到的角度。松手后慢慢转回去。
    pub fn turn(&self, dt: f32) -> [f32; 2] {
        let mut s = self.lock();
        if !s.held {
            s.turn = s.turn.map(|t| t * (-dt / 0.35).exp());
        }
        s.turn
    }

    pub fn show(&self, picture: Picture) {
        self.put(|p| p.main = Some(picture));
    }

    pub fn recycle(&self, old: Picture) {
        self.lock().spare = old.bgra;
    }

    pub fn main_buffer(&self, bytes: usize) -> Vec<u8> {
        let mut pixels = std::mem::take(&mut self.lock().spare);
        if pixels.len() != bytes {
            return Vec::with_capacity(bytes);
        }
        pixels.clear();
        pixels
    }

    pub fn show_thumb(&self, index: usize, picture: Picture) {
        self.put(|p| p.thumbs.push((index, picture)));
    }

    /// 上一批还没取走时不重复通知，窗口忙的时候也不会积压。
    fn put(&self, add: impl FnOnce(&mut Pictures)) {
        let mut s = self.lock();
        let waiting = s.pictures.main.is_some() || !s.pictures.thumbs.is_empty();
        add(&mut s.pictures);
        drop(s);
        if !waiting {
            (self.wake)();
        }
    }

    pub fn take(&self) -> Pictures {
        let mut s = self.lock();
        let status = s.pictures.status;
        std::mem::replace(
            &mut s.pictures,
            Pictures {
                status,
                ..Default::default()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn picture() -> Picture {
        Picture {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
            zoom: 1.0,
        }
    }

    #[test]
    fn wakes_once_until_taken() {
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        let stage = Stage::new(move || {
            seen.fetch_add(1, Ordering::Relaxed);
        });
        stage.show(picture());
        stage.show(picture());
        stage.show_thumb(3, picture());
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let taken = stage.take();
        assert!(taken.main.is_some() && taken.thumbs.len() == 1);
        stage.show(picture());
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn only_reuses_retired_main_pixels_of_the_right_size() {
        let stage = Stage::new(|| {});
        stage.show(picture());
        let shown = stage.take().main.unwrap();
        let ptr = shown.bgra.as_ptr();
        let fresh = stage.main_buffer(4);
        assert_ne!(fresh.as_ptr(), ptr);
        stage.recycle(shown);
        let next = stage.main_buffer(4);
        assert_eq!(next.as_ptr(), ptr);
        assert!(next.is_empty());
        stage.recycle(picture());
        assert_eq!(stage.main_buffer(16).capacity(), 16);
    }

    #[test]
    fn every_click_is_a_new_request() {
        let stage = Stage::new(|| {});
        stage.ask(Show::Act(Action::Peck, false));
        let first = stage.wanted();
        stage.ask(Show::Act(Action::Peck, false));
        let second = stage.wanted();
        assert!(first.show == second.show && first.serial != second.serial);
    }

    #[test]
    fn the_cursor_only_counts_while_teasing() {
        let stage = Stage::new(|| {});
        stage.point(Some((1.0, 2.0)));
        assert_eq!(stage.wanted().cursor, None);
        stage.set_mode(Mode::Tease);
        stage.point(Some((1.0, 2.0)));
        stage.drag(1.0, 1.0);
        assert_eq!(stage.wanted().cursor, Some((1.0, 2.0)));
        assert_eq!(stage.turn(0.0), [0.0; 2]);
        stage.set_mode(Mode::Look);
        assert_eq!(stage.wanted().cursor, None);
    }

    #[test]
    fn preview_preserves_quick_clicks_and_cancels_unfinished_drags() {
        let stage = Stage::new(|| {});
        let from = (140.0, 115.0);
        stage.resize(Sizes {
            scale: 1.5,
            ..Default::default()
        });
        stage.press(from);
        assert!(stage.sample_press().is_none());
        stage.set_mode(Mode::Tease);
        stage.press(from);
        stage.pull((145.0, 115.0), true);
        stage.lost_capture();
        let click = stage.sample_press().unwrap();
        assert!(click.fresh && click.released && !click.dragged);
        assert!(stage.sample_press().is_none());
        stage.press(from);
        stage.pull((146.0, 115.0), false);
        stage.pull(from, false);
        assert!(stage.sample_press().unwrap().dragged);
        stage.lost_capture();
        assert!(stage.sample_press().is_none());
        stage.press(from);
        stage.set_mode(Mode::Look);
        assert!(stage.sample_press().is_none());
    }

    #[test]
    fn status_stays_after_pictures_are_taken() {
        let stage = Stage::new(|| {});
        let status = Status {
            playing: Some(Action::Doze),
            mood: None,
            held: false,
        };
        stage.report(status);
        stage.show(picture());
        assert_eq!(stage.take().status, status);
        assert_eq!(stage.take().status, status);
    }

    #[test]
    fn turns_back_after_release() {
        let stage = Stage::new(|| {});
        stage.hold(true);
        stage.drag(4.0, 9.0);
        let [across, up] = stage.turn(1.0);
        assert!((across - (4.0 - TAU)).abs() < 1e-5 && up == 1.9);
        stage.hold(false);
        assert!(stage.turn(3.0)[0].abs() < 1e-3);
    }
}
