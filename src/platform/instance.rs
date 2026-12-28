//! 防止重复打开。第二个实例只负责叫醒第一个，然后退出。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::core::HSTRING;

pub struct Instance(HANDLE);

impl Instance {
    /// 返回 None 表示已有实例在运行，并且已经通知它现身。
    /// 以设置文件区分实例，这样测试不会影响正在使用的那个。
    pub fn acquire(settings: &Path) -> windows::core::Result<Option<Self>> {
        let mut hasher = DefaultHasher::new();
        settings.to_string_lossy().to_lowercase().hash(&mut hasher);
        let name = HSTRING::from(format!("Local\\TabletopFish-{:016x}", hasher.finish()));
        unsafe {
            let event = CreateEventW(None, false, false, &name)?;
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let instance = Self(event);
            if exists {
                SetEvent(event)?;
                return Ok(None);
            }
            Ok(Some(instance))
        }
    }

    /// 是否有人再次打开了程序。
    pub fn called(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
