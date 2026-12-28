//! 尚未适配的平台。macOS 版会在这里换成 AppKit 实现。
use std::path::Path;

use winit::window::{Window, WindowAttributes};

use crate::Command;
use crate::settings::Settings;
use crate::textmap::{Bounds, Rows};

pub fn display_info(m: &winit::monitor::MonitorHandle) -> Option<super::DisplayInfo> {
    Some(super::DisplayInfo {
        pos: m.position(),
        size: m.size(),
        primary: false,
        identity: None,
    })
}

pub fn overlay_attributes(attrs: WindowAttributes) -> WindowAttributes {
    attrs
}

pub fn finish_overlay(_window: &Window) {}

pub fn watch_display(_window: &Window) {}

pub fn displays_changed() -> bool {
    false
}

pub fn local_minute() -> u16 {
    12 * 60
}

pub fn show_overlay(window: &Window, visible: bool) {
    window.set_visible(visible);
}

pub fn hide_from_capture(_window: &Window, hide: bool) -> bool {
    !hide
}

pub fn alert(text: &str) {
    eprintln!("{text}");
}

pub fn cursor_position() -> Option<(f64, f64)> {
    None
}

pub struct Pointer;

impl Pointer {
    pub fn new(_: &Window, _: Bounds) -> std::io::Result<Self> {
        Ok(Self)
    }

    pub fn show(&mut self, _: &[Bounds], _: Bounds) {}
    pub fn hide(&mut self) {}
    pub fn sample(&self) -> Option<crate::fish::Press> {
        None
    }
}

pub fn fullscreen(screens: &[Bounds]) -> Vec<bool> {
    vec![false; screens.len()]
}

pub mod autostart {
    pub fn repair() {}
}

pub struct Capture;

impl Capture {
    pub fn new(_bounds: Bounds) -> Option<Self> {
        None
    }

    pub fn refresh(&mut self) {}
}

impl Rows for Capture {
    fn rows(&mut self, _y: i32, _height: i32) -> Option<&[u8]> {
        None
    }
}

pub struct Instance;

impl Instance {
    pub fn acquire(_settings: &Path) -> Result<Option<Self>, String> {
        Ok(Some(Self))
    }

    pub fn called(&self) -> bool {
        false
    }
}

pub struct Tray;

impl Tray {
    pub fn new(
        _settings: Settings,
        _isolated: bool,
        _on_command: impl Fn(Command) + Send + 'static,
    ) -> Result<Self, String> {
        Ok(Self)
    }

    pub fn update(&self, _update: super::TrayUpdate) {}
}
