//! Hides the real controllers from games while this program runs, so that no game gets every
//! press twice. That is what the HidHide driver is for; without it nothing happens here.

use crate::session;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows_sys::core::{w, PCWSTR};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, QueryFullProcessImageNameW, PROCESS_NAME_NATIVE};
use windows_sys::Win32::System::IO::DeviceIoControl;

/// The programs that may see hidden devices.
const GET_PROGRAMS: u32 = code(2048);
const SET_PROGRAMS: u32 = code(2049);
const GET_DEVICES: u32 = code(2050);
const SET_DEVICES: u32 = code(2051);
const SET_ACTIVE: u32 = code(2053);

/// CTL_CODE of HidHide's own device type, buffered, with read access.
const fn code(function: u32) -> u32 {
    0x8001 << 16 | 1 << 14 | function << 2
}

/// A connection to the driver. It accepts only one at a time, so they are kept short.
struct Driver(HANDLE);

impl Driver {
    fn open() -> Option<Driver> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        // SAFETY: the name is a constant string and everything else may be null.
        let handle = unsafe {
            let (none, no_file) = (std::ptr::null(), std::ptr::null_mut());
            CreateFileW(w!(r"\\.\HidHide"), GENERIC_READ, share, none, OPEN_EXISTING, 0, no_file)
        };
        (handle != INVALID_HANDLE_VALUE).then_some(Driver(handle))
    }

    /// Returns how many bytes the answer has.
    fn call<T>(&self, code: u32, input: &[T], output: &mut [u16]) -> Option<usize> {
        let mut len = 0;
        let (input_size, output_size) = (std::mem::size_of_val(input) as u32, std::mem::size_of_val(output) as u32);
        let output = if output.is_empty() { std::ptr::null_mut() } else { output.as_mut_ptr().cast() };
        // SAFETY: the pointers are valid for the sizes that go with them.
        let ok = unsafe {
            let none = std::ptr::null_mut();
            DeviceIoControl(self.0, code, input.as_ptr().cast(), input_size, output, output_size, &mut len, none)
        };
        (ok != 0).then_some(len as usize)
    }

    fn list(&self, code: u32) -> Option<Vec<String>> {
        let mut text = vec![0u16; self.call::<u8>(code, &[], &mut [])? / 2];
        self.call::<u8>(code, &[], &mut text)?;
        Some(split(&text))
    }

    /// Changes a list only if that is needed.
    fn change(&self, get: u32, set: u32, edit: impl Fn(&mut Vec<String>)) -> Option<Vec<String>> {
        let before = self.list(get)?;
        let mut after = before.clone();
        edit(&mut after);
        if after != before {
            self.call(set, &join(&after), &mut [])?;
        }
        Some(after)
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: the handle is open and not used again.
        unsafe { CloseHandle(self.0) };
    }
}

/// The driver separates texts with a zero and ends with one more.
fn split(text: &[u16]) -> Vec<String> {
    text.split(|c| *c == 0).filter(|t| !t.is_empty()).map(String::from_utf16_lossy).collect()
}

fn join(list: &[String]) -> Vec<u16> {
    list.iter().flat_map(|t| t.encode_utf16().chain([0])).chain([0]).collect()
}

fn add(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|i| i.eq_ignore_ascii_case(item)) {
        list.push(item.to_string());
    }
}

/// `\\?\HID#VID_054C#7&1&0#{class}` is the device `HID\VID_054C\7&1&0`.
pub fn device(path: &CStr) -> Option<String> {
    let (device, _class) = path.to_str().ok()?.strip_prefix(r"\\?\")?.rsplit_once('#')?;
    Some(device.replace('#', r"\").to_uppercase())
}

/// This program, the way the driver names it: `\Device\HarddiskVolume3\...`
fn this_program() -> Option<String> {
    let mut name = [0u16; 1024];
    let mut len = name.len() as u32;
    // SAFETY: `len` is the length of the buffer.
    let ok = unsafe { QueryFullProcessImageNameW(GetCurrentProcess(), PROCESS_NAME_NATIVE, name.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&name[..len as usize]))
}

/// The devices this program has hidden.
static HIDDEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The controllers it uses, hidden or not.
static USED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Controllers of earlier times, the latest at the end. They are hidden before they connect, or
/// else a program like Steam could be faster and keep them open.
static KNOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// How many of them to remember.
const MOST_KNOWN: usize = 16;
/// The user wants to have them visible.
static OFF: AtomicBool = AtomicBool::new(false);

fn lock(list: &'static Mutex<Vec<String>>) -> MutexGuard<'static, Vec<String>> {
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The controllers that were ever used, one in a line, to keep for the next start.
pub fn known() -> String {
    lock(&KNOWN).join("\n")
}

/// Takes what `known` gave the last time. Counts for hubs that start after this.
pub fn set_known(lines: &str) {
    *lock(&KNOWN) = lines.lines().filter(|l| l.starts_with(r"HID\")).map(str::to_string).collect();
}

fn remember(list: &mut Vec<String>, device: &str) {
    list.retain(|d| !d.eq_ignore_ascii_case(device));
    list.push(device.to_string());
    list.drain(..list.len().saturating_sub(MOST_KNOWN));
}

/// Whether the driver is there, and stays.
pub fn is_installed() -> bool {
    is_running() && !is_leaving(w!("SYSTEM\\CurrentControlSet\\Services\\HidHide"))
}

/// Whether the driver answers, also after it was removed: Windows cannot let go of it before the
/// computer is restarted, and a new one waits for that.
pub fn is_running() -> bool {
    // SAFETY: only asks why opening failed; it also fails while another program has it open.
    Driver::open().is_some() || unsafe { GetLastError() } != ERROR_FILE_NOT_FOUND
}

/// Whether a driver was removed, but still runs until the computer is restarted.
fn is_leaving(service: PCWSTR) -> bool {
    let (mut flag, mut size) = (0u32, 4u32);
    // SAFETY: the texts end with a zero, and the buffer is as long as is said.
    let result = unsafe {
        let data = (&mut flag as *mut u32).cast();
        RegGetValueW(HKEY_LOCAL_MACHINE, service, w!("DeleteFlag"), RRF_RT_REG_DWORD, std::ptr::null_mut(), data, &mut size)
    };
    result == ERROR_SUCCESS && flag != 0
}

/// The program that comes with the driver, for everything else it can do.
pub fn control_panel() -> Option<String> {
    let folder = std::env::var("ProgramFiles").ok()?;
    let path = format!(r"{folder}\Nefarius Software Solutions\HidHide\x64\HidHideClient.exe");
    std::path::Path::new(&path).exists().then_some(path)
}

/// Hides the controllers from now on, or shows them. Programs that are open already notice it
/// when they look for controllers again. Nothing changes if this fails, which happens while the
/// driver's own program is open.
pub fn switch(on: bool) -> bool {
    let used = lock(&USED).clone();
    let done = if on { used.iter().all(|device| hide(device)) } else { show(&used) && show_all() };
    if done {
        OFF.store(!on, Ordering::Relaxed);
    }
    done
}

fn hide(device: &str) -> bool {
    let done = (|| {
        let driver = Driver::open()?;
        let program = this_program()?;
        driver.change(GET_PROGRAMS, SET_PROGRAMS, |list| add(list, &program))?;
        driver.change(GET_DEVICES, SET_DEVICES, |list| add(list, device))?;
        driver.call(SET_ACTIVE, &[1u8], &mut [])
    })();
    if done.is_some() {
        add(&mut lock(&HIDDEN), device);
    }
    done.is_some()
}

/// The driver remembers its list after a restart, so nothing of ours may stay there.
fn show_all() -> bool {
    let hidden = lock(&HIDDEN).clone();
    let done = show(&hidden);
    if done {
        lock(&HIDDEN).retain(|h| !hidden.contains(h));
    }
    done
}

fn show(devices: &[String]) -> bool {
    let ours = |item: &String| devices.iter().any(|h| h.eq_ignore_ascii_case(item));
    let show = || Driver::open()?.change(GET_DEVICES, SET_DEVICES, |list| list.retain(|item| !ours(item)));
    devices.is_empty() || show().is_some()
}

/// Shows the controllers again when it is dropped, or when Windows shuts down.
pub struct Hider(());

impl Default for Hider {
    fn default() -> Hider {
        session::when_it_ends(|| _ = show_all());
        for device in lock(&KNOWN).clone() {
            add(&mut lock(&USED), &device);
            if !OFF.load(Ordering::Relaxed) {
                hide(&device);
            }
        }
        Hider(())
    }
}

impl Hider {
    /// Programs that opened the controller before this keep it until it reconnects.
    pub fn hide(&mut self, path: &CStr) -> bool {
        let Some(device) = device(path) else { return false };
        add(&mut lock(&USED), &device);
        remember(&mut lock(&KNOWN), &device);
        if OFF.load(Ordering::Relaxed) {
            // It can still be hidden from another time that did not end well.
            show(&[device]);
            return false;
        }
        hide(&device)
    }
}

impl Drop for Hider {
    fn drop(&mut self) {
        lock(&USED).clear();
        show_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_devices_like_the_driver() {
        assert_eq!(code(2048), 0x8001_6000);
        let path = c"\\\\?\\HID#VID_054C&PID_05C4#7&1a&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(device(path).unwrap(), r"HID\VID_054C&PID_05C4\7&1A&0&0000");
        assert_eq!(device(c"COM3"), None);
        let program = this_program().unwrap();
        assert!(program.starts_with(r"\Device\") && program.ends_with(".exe"), "{program}");
    }

    #[test]
    fn remembers_the_latest_controllers() {
        let mut list = Vec::new();
        for i in 0..20 {
            remember(&mut list, &format!(r"HID\{i}"));
        }
        remember(&mut list, r"hid\10");
        assert_eq!((list.len(), list[0].as_str(), list[15].as_str()), (16, r"HID\4", r"hid\10"));
        set_known("HID\\A\n\nnonsense\nHID\\B");
        assert_eq!(known(), "HID\\A\nHID\\B");
        set_known("");
    }

    #[test]
    fn lists_survive_the_way_to_the_driver() {
        let mut list = vec!["a b".to_string(), "ي".to_string()];
        add(&mut list, "A B");
        assert_eq!(split(&join(&list)), list);
        assert_eq!((join(&[]), split(&[0, 0])), (vec![0], vec![]));
    }
}
