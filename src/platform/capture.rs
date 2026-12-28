//! 读取屏幕像素。
//!
//! 每次向系统读屏都要等一次屏幕刷新，所以一次读较高的一条；又不读整屏，以节省内存。

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SRCCOPY, SelectObject,
};

use crate::textmap::{Bounds, Rows};

/// 每条的高度（像素）。4K 屏上约占 8 MB。
const STRIP: i32 = 512;

pub struct Capture {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    origin: (i32, i32),
    width: i32,
    height: i32,
    /// 缓冲里现有的行：起点和终点。
    loaded: (i32, i32),
}

impl Capture {
    /// bounds 为左、上、右、下（虚拟桌面物理像素）。
    pub fn new(bounds: Bounds) -> Option<Self> {
        let (width, height) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // 负数表示从上往下存放。
                    biHeight: -STRIP,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let none: Option<HANDLE> = None;
            let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, none, 0);
            let Ok(bitmap) = bitmap else {
                let _ = DeleteDC(memory);
                ReleaseDC(None, screen);
                return None;
            };
            Some(Self {
                screen,
                memory,
                old: SelectObject(memory, bitmap.into()),
                bitmap,
                bits: bits.cast(),
                origin: (bounds[0], bounds[1]),
                width,
                height,
                loaded: (0, 0),
            })
        }
    }

    /// 丢弃缓冲，下次重新读屏。
    pub fn refresh(&mut self) {
        self.loaded = (0, 0);
    }

    fn load(&mut self, y: i32) -> Option<()> {
        let height = STRIP.min(self.height - y);
        let (ox, oy) = self.origin;
        unsafe {
            BitBlt(
                self.memory,
                0,
                0,
                self.width,
                height,
                Some(self.screen),
                ox,
                oy + y,
                SRCCOPY,
            )
            .ok()?;
            let _ = GdiFlush();
        }
        self.loaded = (y, y + height);
        Some(())
    }
}

impl Rows for Capture {
    fn rows(&mut self, y: i32, height: i32) -> Option<&[u8]> {
        if y < 0 || height > STRIP || y + height > self.height {
            return None;
        }
        if y < self.loaded.0 || y + height > self.loaded.1 {
            self.load(y)?;
        }
        let stride = self.width as usize * 4;
        let skip = (y - self.loaded.0) as usize * stride;
        // 位图共 STRIP 行，上面已保证所取的行都在其中。
        Some(unsafe { std::slice::from_raw_parts(self.bits.add(skip), height as usize * stride) })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textmap::TextMap;
    use std::time::Instant;

    /// 分析当前主屏并打印分布图（只有 # 和 .，不含任何内容），同时比较不同条高的耗时。
    #[test]
    #[ignore = "读取真实屏幕，用于人工查看"]
    fn live() {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
            SetProcessDpiAwarenessContext,
        };
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        let (w, h, scale) = unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            (w, h, GetDpiForSystem() as f64 / 96.0)
        };
        let mut c = Capture::new([0, 0, w, h]).unwrap();
        let start = Instant::now();
        let map = TextMap::scan([0, 0, w, h], scale, [0; 4], None, &mut c).unwrap();
        println!(
            "读取并分析 {:.1} ms，缩放 {scale}",
            start.elapsed().as_secs_f64() * 1e3
        );
        println!("{}", map.picture());
    }
}
