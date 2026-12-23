//! Opens programs and files, and lets the user choose one.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_NODEREFERENCELINKS,
    OFN_OVERWRITEPROMPT, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Opens something like a double click does. This can take a moment.
pub fn open(path: &str) -> bool {
    // Programs expect to begin in their own folder; pages have none.
    let folder = std::path::Path::new(path).parent().filter(|_| !path.contains("://"));
    let folder = wide(&folder.map(|f| f.to_string_lossy()).unwrap_or_default());
    let path = wide(path);
    let none = std::ptr::null();
    // SAFETY: the texts end with a zero and live until the call is over.
    unsafe { ShellExecuteW(std::ptr::null_mut(), w!("open"), path.as_ptr(), none, folder.as_ptr(), SW_SHOWNORMAL) as usize > 32 }
}

/// Whether a program with this file name is running.
fn is_running(name: &str) -> bool {
    // SAFETY: zeros are valid for the entry, its size is set, and the handle is closed once.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut entry) != 0;
        let mut found = false;
        while more && !found {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            found = String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(name);
            more = Process32NextW(all, &mut entry) != 0;
        }
        CloseHandle(all);
        found
    }
}

/// Opens a program unless it is running. Of a shortcut that is not known, so it is only opened once.
pub fn open_once(path: &str) -> bool {
    static OPENED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let file = std::path::Path::new(path);
    let first = match file.file_name().and_then(|n| n.to_str()) {
        Some(name) if name.to_lowercase().ends_with(".exe") => !is_running(name),
        _ => OPENED.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_string()),
    };
    first && open(path)
}

/// Asks for a program. Waits until the user is done.
pub fn choose_program() -> Option<String> {
    ask("*.exe, *.lnk, *.url, *.bat\0*.exe;*.lnk;*.url;*.bat\0", "", false)
}

/// Asks for a file with settings: a new one to write, or one that is there. Waits like that too.
pub fn choose_settings(new: bool) -> Option<String> {
    ask("Padbridge (*.toml)\0*.toml\0", if new { "padbridge.toml" } else { "" }, new)
}

fn ask(kinds: &str, first: &str, new: bool) -> Option<String> {
    let mut name = vec![0u16; 1024];
    name.iter_mut().zip(first.encode_utf16()).for_each(|(to, from)| *to = from);
    let (kinds, ending) = (wide(kinds), wide("toml"));
    // SAFETY: zeros are valid for everything that is not set, and the pointers live long enough.
    let ok = unsafe {
        let mut ask: OPENFILENAMEW = std::mem::zeroed();
        ask.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ask.lpstrFilter = kinds.as_ptr();
        ask.lpstrFile = name.as_mut_ptr();
        ask.nMaxFile = name.len() as u32;
        ask.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR;
        if new {
            ask.lpstrDefExt = ending.as_ptr();
            ask.Flags |= OFN_OVERWRITEPROMPT;
            GetSaveFileNameW(&mut ask)
        } else {
            ask.Flags |= OFN_FILEMUSTEXIST | OFN_NODEREFERENCELINKS;
            GetOpenFileNameW(&mut ask)
        }
    };
    let len = name.iter().position(|c| *c == 0)?;
    (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&name[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_out_what_is_running() {
        let own = std::env::current_exe().unwrap();
        let name = own.file_name().unwrap().to_str().unwrap();
        assert!(is_running(name) && is_running(&name.to_uppercase()) && !is_running("no such program.exe"));
        assert!(!open_once(own.to_str().unwrap()), "it is already open");
    }
}
