//! The icon next to the clock. A minimized window goes there, and comes back with a click.

use crate::{icon, TITLE};
use padbridge::{hide, open};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowExW, GetCursorPos, GetMessageW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer, ShowWindowAsync,
    TrackPopupMenu, HICON, MF_STRING, MSG, SW_HIDE, SW_RESTORE, TPM_RETURNCMD, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

/// The icon tells about the mouse with this message.
const TOUCHED: u32 = WM_APP + 1;
/// How often to look whether the window was minimized, in milliseconds.
const LOOK: u32 = 250;
/// Ends the program, also when closing the window only hides it.
const LEAVE: u32 = WM_APP + 2;
static LEAVING: AtomicBool = AtomicBool::new(false);
const OPEN: usize = 1;
const EXIT: usize = 2;
const HIDHIDE: usize = 3;

struct Words {
    open: &'static str,
    exit: &'static str,
    /// What the mouse finds over the icon.
    tip: String,
    /// What to say when a battery is nearly empty.
    low: (&'static str, &'static str),
    /// The controller to say it about.
    warn: Option<String>,
}

static WORDS: Mutex<Words> = Mutex::new(Words { open: "Open", exit: "Exit", tip: String::new(), low: ("", ""), warn: None });

fn words() -> std::sync::MutexGuard<'static, Words> {
    WORDS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_menu(open: &'static str, exit: &'static str) {
    (words().open, words().exit) = (open, exit);
}

/// The title and the line of the message about the battery.
pub fn set_warning(title: &'static str, line: &'static str) {
    words().low = (title, line);
}

/// Shows that message once, for this controller.
pub fn warn(name: &str) {
    words().warn = Some(name.to_string());
}

/// How many letters Windows leaves for that, next to the title and the zero at the end.
pub const ROOM: usize = 128 - 1 - TITLE.len();

/// One line for every controller, after the title.
pub fn set_controllers(lines: String) {
    words().tip = lines;
}

/// Whether the program is to end, and not only its window.
pub fn is_leaving() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

/// Whether the taskbar is dark, as Windows is told in its settings.
fn is_dark() -> bool {
    let (mut light, mut size) = (0u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    // SAFETY: the value is a number of four bytes, and so is what it is written to.
    let result = unsafe {
        let light = std::ptr::from_mut(&mut light).cast();
        RegGetValueW(HKEY_CURRENT_USER, key, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, std::ptr::null_mut(), light, &mut size)
    };
    result == 0 && light == 0
}

/// The icon is there as long as this.
pub struct Tray(Option<JoinHandle<()>>);

impl Tray {
    pub fn start() -> Tray {
        Tray(Some(thread::spawn(run)))
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: only looks for a window and sends it a message.
        unsafe {
            let window = own(w!("PadbridgeTray"), std::ptr::null());
            if !window.is_null() {
                PostMessageW(window, WM_CLOSE, 0, 0);
                let _ = self.0.take().map(JoinHandle::join);
            }
        }
    }
}

/// A window of this program. Others can have the same title, like a folder called "padbridge".
unsafe fn own(class: *const u16, title: *const u16) -> HWND {
    let mut window = std::ptr::null_mut();
    loop {
        window = FindWindowExW(std::ptr::null_mut(), window, class, title);
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        if window.is_null() || process == GetCurrentProcessId() {
            return window;
        }
    }
}

unsafe fn main_window() -> HWND {
    let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
    own(std::ptr::null(), title.as_ptr())
}

unsafe fn picture(white: bool) -> HICON {
    let icon = icon(white);
    // Windows wants blue first.
    let colors: Vec<u8> = icon.rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let mask = vec![0; colors.len() / 32];
    CreateIcon(GetModuleHandleW(std::ptr::null()), icon.width as i32, icon.height as i32, 1, 32, mask.as_ptr(), colors.as_ptr())
}

fn data(window: HWND, picture: HICON) -> NOTIFYICONDATAW {
    // SAFETY: the structure is plain numbers, for which zero is fine.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    (data.hWnd, data.uID, data.hIcon) = (window, 1, picture);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TOUCHED;
    let tip = format!("{TITLE}{}", words().tip);
    // The last one stays zero.
    copy(&mut data.szTip, &tip);
    data
}

fn copy(to: &mut [u16], text: &str) {
    let most = to.len() - 1;
    to[..most].iter_mut().zip(text.encode_utf16()).for_each(|(to, from)| *to = from);
}

fn run() {
    // SAFETY: the window belongs to this thread, and all pointers live as long as the calls.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(on_message);
        (class.hInstance, class.lpszClassName) = (instance, w!("PadbridgeTray"));
        RegisterClassW(&class);
        let none = std::ptr::null_mut();
        let window = CreateWindowExW(0, w!("PadbridgeTray"), w!(""), 0, 0, 0, 0, 0, none, none, instance, std::ptr::null());
        if window.is_null() {
            return;
        }
        let mut dark = is_dark();
        let mut picture = picture(dark);
        let mut ticks = 0u32;
        let restarted = RegisterWindowMessageW(w!("TaskbarCreated"));
        let mut told = data(window, picture);
        let mut there = Shell_NotifyIconW(NIM_ADD, &told) != 0;
        SetTimer(window, 1, LOOK, None);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, none, 0, 0) > 0 {
            if message.message == restarted {
                there = false;
            }
            if message.message == WM_TIMER {
                ticks = ticks.wrapping_add(1);
                if ticks % 8 == 0 && is_dark() != dark {
                    dark = !dark;
                    let old = std::mem::replace(&mut picture, self::picture(dark));
                    Shell_NotifyIconW(NIM_MODIFY, &data(window, picture));
                    DestroyIcon(old);
                }
                let now = data(window, picture);
                if !there {
                    // The taskbar may not have been ready.
                    there = Shell_NotifyIconW(NIM_ADD, &now) != 0;
                } else if now.szTip != told.szTip {
                    Shell_NotifyIconW(NIM_MODIFY, &now);
                }
                told = now;
                let warn = words().warn.take().filter(|_| there);
                if let Some(name) = warn {
                    let mut message = data(window, picture);
                    let (title, line) = words().low;
                    message.uFlags |= NIF_INFO;
                    message.dwInfoFlags = NIIF_WARNING;
                    copy(&mut message.szInfoTitle, title);
                    copy(&mut message.szInfo, &format!("{name}: {line}"));
                    Shell_NotifyIconW(NIM_MODIFY, &message);
                }
                let main = main_window();
                // Without the icon there would be no way back.
                if there && !main.is_null() && IsIconic(main) != 0 && IsWindowVisible(main) != 0 {
                    ShowWindowAsync(main, SW_HIDE);
                }
            }
            DispatchMessageW(&message);
        }
        Shell_NotifyIconW(NIM_DELETE, &told);
        DestroyIcon(picture);
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        TOUCHED => {
            match l as u32 {
                WM_LBUTTONUP => open(),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
                _ => {}
            }
            0
        }
        LEAVE => {
            leave();
            0
        }
        WM_CLOSE => {
            DestroyWindow(window);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(window, message, w, l),
    }
}

unsafe fn open() {
    let main = main_window();
    if !main.is_null() {
        ShowWindowAsync(main, SW_RESTORE);
        SetForegroundWindow(main);
    }
}

unsafe fn leave() {
    LEAVING.store(true, Ordering::Relaxed);
    PostMessageW(main_window(), WM_CLOSE, 0, 0);
}

/// What the menu offers.
fn entries(hidhide: bool) -> Vec<(usize, &'static str)> {
    // Only once: asking again while the first answer is still held would wait forever.
    let words = words();
    let all = [(OPEN, words.open), (HIDHIDE, "HidHide"), (EXIT, words.exit)];
    all.into_iter().filter(|(id, _)| *id != HIDHIDE || hidhide).collect()
}

unsafe fn menu(window: HWND) {
    let menu = CreatePopupMenu();
    // Here it can be reached without a controller.
    let panel = hide::control_panel();
    for (id, word) in entries(panel.is_some()) {
        let word: Vec<u16> = word.encode_utf16().chain([0]).collect();
        AppendMenuW(menu, MF_STRING, id, word.as_ptr());
    }
    let mut at = POINT { x: 0, y: 0 };
    GetCursorPos(&mut at);
    // Without this the menu stays when something else is clicked.
    SetForegroundWindow(window);
    let chosen = TrackPopupMenu(menu, TPM_RETURNCMD, at.x, at.y, 0, window, std::ptr::null());
    DestroyMenu(menu);
    match chosen as usize {
        OPEN => open(),
        HIDHIDE => _ = thread::spawn(move || panel.map(|p| open::open(&p))),
        EXIT => leave(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_has_its_words_without_waiting_for_itself() {
        let ids = |all: Vec<(usize, &str)>| all.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        assert_eq!(ids(entries(true)), [OPEN, HIDHIDE, EXIT]);
        assert_eq!(ids(entries(false)), [OPEN, EXIT]);
    }
}
