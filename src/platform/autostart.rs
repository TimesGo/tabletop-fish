//! 开机启动：当前用户的 Run 注册表项，不需要管理员权限。

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// 用户在任务管理器里禁用启动项时，系统把状态记在这里。
const APPROVED: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: PCWSTR = w!("TabletopFish");

pub fn enabled() -> bool {
    command().is_some() && !disabled_by_user()
}

pub fn set(on: bool) -> windows::core::Result<()> {
    if !on {
        return ignore_missing(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) });
    }
    let exe = std::env::current_exe().map_err(windows::core::Error::from)?;
    let text: Vec<u16> = format!("\"{}\"", exe.display())
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            size_of_val(&text[..]) as u32,
        )
        .ok()?;
        // 清掉任务管理器里的禁用标记，否则勾选了也不会启动。
        ignore_missing(RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME))
    }
}

/// 程序被移动过位置时，更新已登记的路径。
pub fn repair() {
    let Some(command) = command() else { return };
    if !Path::new(command.trim_matches('"')).exists()
        && !disabled_by_user()
        && let Err(e) = set(true)
    {
        log::warn!("更新开机启动路径失败：{e}");
    }
}

fn command() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    // 长度包含结尾的 0。
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn disabled_by_user() -> bool {
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // 首字节为奇数表示已禁用。
    found.is_ok() && buf[0] & 1 == 1
}

fn ignore_missing(e: WIN32_ERROR) -> windows::core::Result<()> {
    if e == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        e.ok()
    }
}
