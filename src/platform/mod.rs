//! 平台相关能力。其余模块不直接调用系统 API，macOS 版只需补齐同名函数。

use winit::dpi::{PhysicalPosition, PhysicalSize};

pub struct DisplayInfo {
    pub pos: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub primary: bool,
    pub identity: Option<(u64, String)>,
}

/// 主线程通知托盘。手动收起与全屏避让、保存的偏好与系统实际生效的状态分别显示。
pub enum TrayUpdate {
    Welcome,
    OpenSettings,
    Collection(Box<crate::settings::Settings>, &'static str),
    Feedback(&'static str),
    Displays(Vec<(u64, String)>),
    Visibility {
        shown: bool,
        visible: bool,
        missing: bool,
        remaining: Option<u32>,
    },
    Capture {
        on: bool,
        applied: bool,
    },
    SaveFailed(bool),
}

#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod displays;
#[cfg(windows)]
mod fullscreen;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::{
    capture::Capture, displays::*, fullscreen::*, instance::Instance, pointer::Pointer, tray::Tray,
    windows::*,
};

#[cfg(not(windows))]
mod fallback;
#[cfg(not(windows))]
pub use self::fallback::*;
