//! Starting together with Windows, through the current user's Run key. No admin rights needed.

use windows_sys::core::{w, PCWSTR};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("Padbridge");
/// Tells the window to start out of the way.
pub const MINIMIZED: &str = "--minimized";

fn command() -> Option<Vec<u16>> {
    let exe = std::env::current_exe().ok()?;
    let text = format!("\"{}\" {MINIMIZED}", exe.to_str()?);
    Some(text.encode_utf16().chain([0]).collect())
}

/// True if Windows starts this very file; an entry for a moved one does not count.
pub fn is_on() -> bool {
    let Some(wanted) = command() else { return false };
    let mut found = vec![0u16; wanted.len()];
    let mut size = (found.len() * 2) as u32;
    // SAFETY: `size` is the size of the buffer in bytes; longer values are refused.
    let result = unsafe {
        let data = found.as_mut_ptr().cast();
        RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, std::ptr::null_mut(), data, &mut size)
    };
    result == ERROR_SUCCESS && found == wanted
}

pub fn set(on: bool) -> Result<(), String> {
    // SAFETY: all strings end with a zero and the size is that of the buffer in bytes.
    let result = unsafe {
        if on {
            let text = command().ok_or("the path of this program is unusual")?;
            let size = (text.len() * 2) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ, text.as_ptr().cast(), size)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME)
        }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND if !on => Ok(()),
        e => Err(std::io::Error::from_raw_os_error(e as i32).to_string()),
    }
}
