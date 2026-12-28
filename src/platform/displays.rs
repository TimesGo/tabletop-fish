//! 显示编号和位置会变。只用 Windows 分配给监视器的设备接口来记住选屏。

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW, EnumDisplayDevicesW,
    GetMonitorInfoW, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, GetWindowRect, MONITORINFOF_PRIMARY, SWP_HIDEWINDOW, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, WINDOWPOS, WM_DISPLAYCHANGE, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
};
use windows::core::PCWSTR;
use winit::monitor::MonitorHandle;
use winit::platform::windows::MonitorHandleExtWindows;
use winit::window::Window;

use super::DisplayInfo;

// 拔屏时 Windows 可能先把原窗口挪到主屏。移动前随同一次操作隐藏，留给主循环重建。
static CHANGED: AtomicBool = AtomicBool::new(false);

pub fn watch_display(window: &Window) {
    if let Some(hwnd) = super::windows::hwnd(window)
        && !unsafe { SetWindowSubclass(hwnd, Some(on_overlay), 0, 0) }.as_bool()
    {
        log::warn!("无法监视覆盖窗口的位置变化，仍定时检查显示器");
    }
}

pub fn displays_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

unsafe extern "system" fn on_overlay(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => CHANGED.store(true, Ordering::Relaxed),
        WM_WINDOWPOSCHANGING if lp.0 != 0 => {
            let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            let mut old = RECT::default();
            if !pos.flags.contains(SWP_NOMOVE | SWP_NOSIZE)
                && unsafe { GetWindowRect(hwnd, &mut old) }.is_ok()
                && relocating(pos, old)
            {
                pos.flags &= !SWP_SHOWWINDOW;
                pos.flags |= SWP_HIDEWINDOW;
                CHANGED.store(true, Ordering::Relaxed);
            }
        }
        WM_NCDESTROY => {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(on_overlay), id) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

fn relocating(pos: &WINDOWPOS, old: RECT) -> bool {
    let moved = !pos.flags.contains(SWP_NOMOVE) && (pos.x, pos.y) != (old.left, old.top);
    let resized = !pos.flags.contains(SWP_NOSIZE)
        && (pos.cx, pos.cy) != (old.right - old.left, old.bottom - old.top);
    moved || resized
}

pub fn display_info(m: &MonitorHandle) -> Option<DisplayInfo> {
    inspect(HMONITOR(m.hmonitor() as _))
}

fn inspect(handle: HMONITOR) -> Option<DisplayInfo> {
    // 枚举和取详情之间可能发生拔插。直接查一次，避免分别取名称、位置和尺寸。
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(handle, (&raw mut info).cast()) }.as_bool() {
        return None;
    }
    let rect = info.monitorInfo.rcMonitor;
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return None;
    }
    let devices = (0..).map_while(|index| {
        let mut d = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplayDevicesW(
                PCWSTR(info.szDevice.as_ptr()),
                index,
                &mut d,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        };
        ok.as_bool().then_some(d)
    });
    Some(DisplayInfo {
        pos: (rect.left, rect.top).into(),
        size: (
            rect.right.abs_diff(rect.left),
            rect.bottom.abs_diff(rect.top),
        )
            .into(),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        identity: identity(&info.szDevice, devices),
    })
}

fn identity(
    adapter: &[u16],
    devices: impl Iterator<Item = DISPLAY_DEVICEW>,
) -> Option<(u64, String)> {
    // 复制显示时，一个桌面区域可能对应多台活动监视器，无法保证只在指定屏显示。
    let mut active = devices.filter(|d| d.StateFlags.contains(DISPLAY_DEVICE_ACTIVE));
    let d = active.next()?;
    if active.next().is_some() || d.StateFlags.contains(DISPLAY_DEVICE_MIRRORING_DRIVER) {
        return None;
    }
    let n = d.DeviceID.iter().position(|&c| c == 0)?;
    if n == 0 || n + 1 == d.DeviceID.len() {
        return None; // 空标识或可能被截断。
    }
    // 文件中只保存 FNV-1a 摘要，避免保留原始路径，也不依赖编译器的默认散列。
    let path = String::from_utf16(&d.DeviceID[..n]).ok()?;
    let id = path.bytes().fold(0xcbf29ce484222325_u64, |h, c| {
        (h ^ u64::from(c.to_ascii_lowercase())).wrapping_mul(0x100000001b3)
    });
    let wide =
        |s: &[u16]| String::from_utf16_lossy(s.split(|&c| c == 0).next().unwrap_or_default());
    let name = wide(adapter);
    let mut label = name
        .strip_prefix(r"\\.\DISPLAY")
        .map_or_else(|| "显示器".to_string(), |number| format!("显示器 {number}"));
    let mut model = wide(&d.DeviceString);
    model.retain(|c| !c.is_control());
    if !model.trim().is_empty() {
        label.push_str(" · ");
        label.push_str(model.trim());
    }
    (id != 0).then_some((id, label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_moves_and_resizes_invalidate_the_overlay() {
        let old = RECT {
            left: -1080,
            top: -100,
            right: 0,
            bottom: 1820,
        };
        let mut pos = WINDOWPOS {
            x: -1080,
            y: -100,
            cx: 1080,
            cy: 1920,
            ..Default::default()
        };
        assert!(!relocating(&pos, old));
        pos.x = 0;
        pos.flags = SWP_SHOWWINDOW | SWP_NOSIZE;
        assert!(relocating(&pos, old));
        pos.flags = SWP_NOMOVE;
        assert!(!relocating(&pos, old));
        pos.cy = 1080;
        assert!(relocating(&pos, old));
        for flag in [SWP_HIDEWINDOW, SWP_SHOWWINDOW] {
            pos.flags = flag | SWP_NOMOVE | SWP_NOSIZE;
            assert!(!relocating(&pos, old));
        }
    }

    fn device(path: &str) -> DISPLAY_DEVICEW {
        let mut d = DISPLAY_DEVICEW {
            StateFlags: DISPLAY_DEVICE_ACTIVE,
            ..Default::default()
        };
        for (dest, c) in d.DeviceID.iter_mut().zip(path.encode_utf16()) {
            *dest = c;
        }
        d
    }

    #[test]
    fn display_number_and_description_do_not_identify_a_monitor() {
        let a: Vec<_> = r"\\.\DISPLAY1".encode_utf16().collect();
        let b: Vec<_> = r"\\.\DISPLAY4".encode_utf16().collect();
        let left = device(r"\\?\DISPLAY#Model#Left");
        let mut moved = device(r"\\?\display#model#left");
        for (dest, c) in moved
            .DeviceString
            .iter_mut()
            .zip(" 示例\t屏 ".encode_utf16())
        {
            *dest = c;
        }
        let (id, name) = identity(&a, [left].into_iter()).unwrap();
        let (again, renamed) = identity(&b, [moved].into_iter()).unwrap();
        let replacement = device(r"\\?\DISPLAY#Model#Right");
        // 已保存的选屏在升级后要能继续匹配。
        assert_eq!(id, 0x4996_8560_3467_c122);
        assert_eq!(id, again);
        assert_ne!(id, identity(&a, [replacement].into_iter()).unwrap().0);
        assert_eq!(name, "显示器 1");
        assert_eq!(renamed, "显示器 4 · 示例屏");
    }

    #[test]
    fn no_guess_for_ambiguous_missing_or_truncated_paths() {
        let one = device("active");
        let mut off = device("off");
        off.StateFlags = Default::default();
        let mut mirror = device("mirror");
        mirror.StateFlags |= DISPLAY_DEVICE_MIRRORING_DRIVER;
        let key = |devices: &[DISPLAY_DEVICEW]| identity(&[], devices.iter().copied());
        assert_eq!(key(&[off, one]), key(&[one]));
        assert_eq!(key(&[off]), None);
        assert_eq!(key(&[one, one]), None);
        assert_eq!(key(&[one, device("other")]), None);
        assert_eq!(key(&[mirror]), None);
        assert_eq!(key(&[device("")]), None);
        assert_eq!(key(&[device(&"x".repeat(127))]), None);
        assert_eq!(key(&[device(&"x".repeat(128))]), None);
        assert!(inspect(HMONITOR::default()).is_none());
    }
}
