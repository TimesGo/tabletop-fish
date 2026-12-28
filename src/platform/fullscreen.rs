//! 判断每块屏幕是否被全屏程序占据。
//!
//! 不能只看前台窗口：副屏全屏放视频、主屏在工作时，前台窗口并不是那个视频。
//! 因此从最上层窗口往下看，每块屏幕上第一个“正经窗口”说了算。

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, WS_CAPTION, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

use crate::textmap::Bounds;

#[derive(Clone, Debug)]
struct Seen {
    bounds: Bounds,
    class: String,
    style: u32,
    ex_style: u32,
    maximized: bool,
}

/// 与传入的屏幕一一对应，true 表示被全屏程序占据。
pub fn fullscreen(screens: &[Bounds]) -> Vec<bool> {
    let mut seen: Vec<Seen> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut seen as isize)) };
    screens
        .iter()
        .map(|s| {
            let owner = occupant(*s, &seen);
            if let Some(w) = owner {
                log::debug!("{s:?} 被全屏窗口占据：{}", w.class);
            }
            owner.is_some()
        })
        .collect()
}

fn occupant(screen: Bounds, windows: &[Seen]) -> Option<&Seen> {
    // 各种悬浮层（录屏、显卡面板、输入法，以及本程序自己）都不算。
    let overlay = (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0;
    for w in windows {
        if w.ex_style & overlay != 0 || w.class == "Windows.UI.Core.CoreWindow" {
            continue;
        }
        if matches!(w.class.as_str(), "Progman" | "WorkerW") {
            // 看到桌面了，说明上面没有全屏窗口。
            return None;
        }
        if covers(screen, w) {
            return Some(w);
        }
        // 置顶小窗（计算器、画中画）不影响下面的全屏程序。
        let topmost = w.ex_style & WS_EX_TOPMOST.0 != 0;
        if !topmost && overlap(screen, w.bounds) > 0.1 {
            return None;
        }
    }
    None
}

fn covers(screen: Bounds, w: &Seen) -> bool {
    let [l, t, r, b] = w.bounds;
    if l > screen[0] || t > screen[1] || r < screen[2] || b < screen[3] {
        return false;
    }
    // 任务栏自动隐藏时，普通的最大化窗口也会盖满屏幕，但它带标题栏，且边框略微超出。
    let framed = w.style & WS_CAPTION.0 == WS_CAPTION.0;
    !(framed && w.maximized && w.bounds != screen)
}

/// 窗口占屏幕面积的比例。
fn overlap(s: Bounds, w: Bounds) -> f64 {
    let side = |a0: i32, a1: i32, b0: i32, b1: i32| (a1.min(b1) - a0.max(b0)).max(0) as f64;
    let area = side(s[0], s[2], w[0], w[2]) * side(s[1], s[3], w[1], w[3]);
    area / ((s[2] - s[0]) as f64 * (s[3] - s[1]) as f64).max(1.0)
}

unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
    let out = unsafe { &mut *(out.0 as *mut Vec<Seen>) };
    if let Some(seen) = unsafe { inspect(hwnd) } {
        out.push(seen);
    }
    true.into()
}

unsafe fn inspect(hwnd: HWND) -> Option<Seen> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
        // 其他虚拟桌面上的窗口、挂起的商店应用，看似可见，实际被系统遮住了。
        let mut cloaked = 0u32;
        let size = size_of::<u32>() as u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
        if cloaked != 0 {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        Some(Seen {
            bounds: [r.left, r.top, r.right, r.bottom],
            class: String::from_utf16_lossy(&class[..n]),
            style: GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            ex_style: GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            maximized: IsZoomed(hwnd).as_bool(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Bounds = [0, 0, 1920, 1080];
    const RIGHT: Bounds = [1920, 0, 3840, 1080];

    fn win(bounds: Bounds, style: u32, ex_style: u32, maximized: bool) -> Seen {
        Seen {
            bounds,
            class: "App".into(),
            style,
            ex_style,
            maximized,
        }
    }

    fn desktop() -> Seen {
        Seen {
            class: "Progman".into(),
            ..win([0, 0, 3840, 1080], 0, 0, false)
        }
    }

    fn blocked(screen: Bounds, windows: &[Seen]) -> bool {
        occupant(screen, windows).is_some()
    }

    #[test]
    fn plain_desktop_and_ordinary_windows() {
        let normal = win([100, 100, 900, 800], WS_CAPTION.0, 0, false);
        assert!(!blocked(S, &[desktop()]));
        assert!(!blocked(S, &[normal, desktop()]));
        // 任务栏自动隐藏时的最大化窗口。
        let maximized = win([-8, -8, 1928, 1088], WS_CAPTION.0, 0, true);
        assert!(!blocked(S, &[maximized, desktop()]));
    }

    #[test]
    fn fullscreen_only_blocks_its_own_screen() {
        // 主屏在前台工作，副屏全屏放视频。
        let work = win([100, 100, 1500, 900], WS_CAPTION.0, 0, false);
        let video = win(RIGHT, 0, 0, false);
        let all = [work, video, desktop()];
        assert!(!blocked(S, &all));
        assert!(blocked(RIGHT, &all));
    }

    #[test]
    fn window_in_front_of_fullscreen_wins() {
        let front = win([200, 100, 1500, 900], WS_CAPTION.0, 0, false);
        let game = win(S, 0, 0, false);
        assert!(!blocked(S, &[front, game.clone(), desktop()]));
        // 置顶小窗和透明悬浮层不算。
        let pip = win(
            [1400, 700, 1900, 1050],
            WS_CAPTION.0,
            WS_EX_TOPMOST.0,
            false,
        );
        let hud = win(S, 0, WS_EX_TRANSPARENT.0, false);
        assert!(blocked(S, &[hud.clone(), pip, game, desktop()]));
        assert!(!blocked(S, &[hud, desktop()]));
    }
}
