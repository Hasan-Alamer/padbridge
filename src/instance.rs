//! Makes sure only one bridge runs, because each one creates its own virtual controller.

use windows_sys::core::w;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;

/// Held for as long as this program may run a bridge.
pub struct Instance(HANDLE);

impl Instance {
    /// `None` if another one is running for this user session.
    pub fn acquire() -> Option<Instance> {
        // SAFETY: the name is a valid constant string; the other arguments may be null.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, w!("Local\\padbridge"));
            // The mutex only serves as a flag, so failing to create it is no reason to stop.
            let running = GetLastError() == ERROR_ALREADY_EXISTS;
            let instance = Instance(handle);
            (!running).then_some(instance)
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle is ours and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }
}
