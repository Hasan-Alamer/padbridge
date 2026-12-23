//! Windows ends programs without asking when it shuts down. Only a window hears about it before.

use std::sync::OnceLock;
use std::thread;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, WM_ENDSESSION, WNDCLASSW,
};

static ACTION: OnceLock<fn()> = OnceLock::new();

/// Does this when the user signs out or the computer shuts down. Only the first call counts.
pub fn when_it_ends(action: fn()) {
    if ACTION.set(action).is_ok() {
        thread::spawn(listen);
    }
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_ENDSESSION && w != 0 {
        if let Some(action) = ACTION.get() {
            action();
        }
        return 0;
    }
    DefWindowProcW(window, message, w, l)
}

/// Waits for messages at a window that is never shown.
fn listen() {
    let name = w!("PadbridgeSession");
    // SAFETY: the class and the message are valid for the calls, and all other pointers may be null.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: instance, lpszClassName: name, ..std::mem::zeroed() };
        RegisterClassW(&class);
        let none = std::ptr::null_mut();
        let window = CreateWindowExW(0, name, name, 0, 0, 0, 0, 0, none, none, instance, std::ptr::null());
        let mut message = std::mem::zeroed();
        while !window.is_null() && GetMessageW(&mut message, none, 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}
