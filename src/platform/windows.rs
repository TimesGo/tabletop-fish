use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowDisplayAffinity, GetWindowLongPtrW, HWND_TOPMOST,
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetPropW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{HSTRING, w};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes};

pub fn overlay_attributes(attrs: WindowAttributes) -> WindowAttributes {
    attrs
        // 透明内容由 DirectComposition 提供，不需要系统为窗口再分配一张位图。
        .with_no_redirection_bitmap(true)
        .with_skip_taskbar(true)
        .with_undecorated_shadow(false)
        .with_drag_and_drop(false)
}

/// winit 改动窗口标志时会重写扩展样式，因此要在显示、穿透等设置之后调用。
pub fn finish_overlay(window: &Window) {
    let Some(hwnd) = hwnd(window) else { return };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        // 不抢焦点，也不出现在 Alt+Tab 和任务栏里。
        let extra = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        let removed = WS_EX_APPWINDOW.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (style | extra) & !removed);
        // 避免系统把铺满屏幕的窗口当成全屏应用，从而隐藏任务栏或屏蔽通知。
        if let Err(e) = SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _))) {
            log::warn!("设置 NonRudeHWND 失败：{e}");
        }
    }
}

/// 显示或隐藏覆盖窗口。winit 再次显示窗口时会抢焦点，所以直接调用系统接口。
pub fn show_overlay(window: &Window, visible: bool) {
    let Some(hwnd) = hwnd(window) else { return };
    let keep = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
    let flag = if visible {
        SWP_SHOWWINDOW
    } else {
        SWP_HIDEWINDOW
    };
    if let Err(e) = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, keep | flag) } {
        log::warn!("切换窗口显示失败：{e}");
    }
}

/// 共享屏幕、录屏和截图时是否看不到这个窗口。本机屏幕上始终看得到。
pub fn hide_from_capture(window: &Window, hide: bool) -> bool {
    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    let affinity = if hide {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // Windows 10 2004 之前的系统不支持。
    let mut actual = 0;
    let result = unsafe {
        SetWindowDisplayAffinity(hwnd, affinity)
            .and_then(|_| GetWindowDisplayAffinity(hwnd, &mut actual))
    };
    if let Err(e) = result {
        log::warn!("设置或核对共享屏幕时隐藏失败：{e}");
        return false;
    }
    actual == affinity.0
}

/// 弹出错误提示，等用户关闭后返回。
pub fn alert(text: &str) {
    let flags = MB_OK | MB_ICONERROR | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("桌面鱼宠"), flags) };
}

/// 全局光标位置（物理像素）。只读取，不拦截输入。
pub fn cursor_position() -> Option<(f64, f64)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x as f64, p.y as f64))
}

pub fn local_minute() -> u16 {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    now.wHour * 60 + now.wMinute
}

pub(super) fn hwnd(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
        _ => None,
    }
}
