//! 画鱼的窗口始终穿透。另用一个不绘制、不激活的窗口接收鱼身轮廓内的鼠标消息。
//! 直接裁画面会裁掉影子和水花，按上一帧的光标位置切换整屏穿透则可能挡住别的窗口。

use std::cell::Cell;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreatePolyPolygonRgn, CreateRectRgn, DeleteObject, SetWindowRgn, WINDING,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;
use winit::window::Window;

use crate::fish::Press;
use crate::textmap::Bounds;

pub struct Pointer {
    hwnd: HWND,
    origin: (i32, i32),
    shown: bool,
    // 窗口过程和主循环同线程。Box 保持地址不变，直到解除子类化。
    pending: Box<Cell<Option<Press>>>,
}

impl Pointer {
    pub fn new(window: &Window, [x, y, right, bottom]: Bounds) -> windows::core::Result<Self> {
        let style = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        unsafe {
            let hwnd = CreateWindowExW(
                style,
                w!("STATIC"),
                w!("Tabletop Fish Input"),
                WS_POPUP,
                x,
                y,
                right - x,
                bottom - y,
                super::hwnd(window),
                None,
                None,
                None,
            )?;
            let pointer = Self {
                hwnd,
                origin: (x, y),
                shown: false,
                pending: Box::default(),
            };
            let data = std::ptr::from_ref(&*pointer.pending) as usize;
            SetWindowSubclass(hwnd, Some(on_mouse), 0, data).ok()?;
            SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _)))?;
            Ok(pointer)
        }
    }

    pub fn show(&mut self, rows: &[Bounds], [left, top, right, bottom]: Bounds) {
        let (x, y) = self.origin;
        let mut points = Vec::with_capacity(4 * rows.len());
        for &[l, t, r, b] in rows {
            let (l, t, r, b) = (l.max(left), t.max(top), r.min(right), b.min(bottom));
            if l >= r || t >= b {
                continue;
            }
            points.extend(
                [(l, t), (r, t), (r, b), (l, b)].map(|(u, v)| POINT { x: u - x, y: v - y }),
            );
        }
        unsafe {
            let region = if !points.is_empty() {
                CreatePolyPolygonRgn(points.as_ptr(), &vec![4; points.len() / 4], WINDING)
            } else if self.pending.get().is_some() {
                // 跨屏拖动时原窗口不再挡住桌面，但仍负责接收松手。
                CreateRectRgn(0, 0, 0, 0)
            } else {
                return self.hide();
            };
            // 成功时区域归系统所有。失败时决不显示未裁剪的窗口。
            if region.is_invalid() || SetWindowRgn(self.hwnd, Some(region), false) == 0 {
                if !region.is_invalid() {
                    let _ = DeleteObject(region.into());
                }
                return self.hide();
            }
            if !self.shown {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.shown = true;
            }
        }
    }

    pub fn hide(&mut self) {
        if !self.shown {
            return;
        }
        self.pending.set(None);
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            self.shown = false;
        }
    }

    pub fn sample(&self) -> Option<Press> {
        let mut p = self.pending.get()?;
        // 不抢前台焦点时，移出窗口后系统可能不再发移动和松开消息。
        // 仅在鱼身上开始的按压期间补读鼠标主键，绝不从轮询开始一次手势。
        if !p.released
            && let Some(at) = super::cursor_position()
        {
            unsafe {
                let button = if GetSystemMetrics(SM_SWAPBUTTON) == 0 {
                    VK_LBUTTON
                } else {
                    VK_RBUTTON
                };
                p.update(at, GetAsyncKeyState(button.0 as i32) >= 0);
                if p.released && GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
        let mut pending = Some(p);
        let sample = Press::sample(&mut pending);
        self.pending.set(pending);
        sample
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(on_mouse), 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn on_mouse(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let pending = &*(data as *const Cell<Option<Press>>);
        match msg {
            WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
                return LRESULT(1);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | WM_LBUTTONUP => {
                let mut pt = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                if ClientToScreen(hwnd, &mut pt).as_bool() {
                    let at = (pt.x as f64, pt.y as f64);
                    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
                        SetCapture(hwnd);
                        pending.set(Some(Press::new(at, GetDpiForWindow(hwnd) as f64 / 96.0)));
                    } else if let Some(mut p) = pending.get().filter(|p| !p.released) {
                        p.update(at, msg == WM_LBUTTONUP);
                        pending.set(Some(p));
                        if p.released && GetCapture() == hwnd {
                            let _ = ReleaseCapture();
                        }
                    }
                }
            }
            WM_CAPTURECHANGED => pending.set(pending.get().filter(|p| p.released)),
            WM_CANCELMODE => {
                pending.set(None);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            _ => return DefSubclassProc(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}
