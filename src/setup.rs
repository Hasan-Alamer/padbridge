//! Installs the drivers that are missing, so that nobody has to look for them: ViGEmBus makes
//! the virtual controllers and HidHide hides the real ones. Both come from the official pages of
//! their maker, always in the same version, and nothing runs that is not exactly that file.

use crate::{hide, virtual_pad};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED, ERROR_SUCCESS};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    MsiConfigureProductExW, MsiEnumProductsW, MsiGetProductInfoW, MsiSetInternalUI, INSTALLLEVEL_DEFAULT,
    INSTALLPROPERTY_INSTALLEDPRODUCTNAME, INSTALLSTATE_ABSENT, INSTALLUILEVEL_NONE,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// The program starts itself with this as an administrator, and the folder of the files.
pub const INSTALL: &str = "--install-drivers";
/// The usual answer of an installer that wants the computer to be restarted.
const RESTART: i32 = 3010;
const RESTARTS: i32 = 1641;
/// Without a word, and without restarting the computer.
const QUIET: [&str; 3] = ["/exenoui", "/qn", "/norestart"];
/// How long a new driver may take until it answers.
const WAKE_UP: Duration = Duration::from_secs(20);

struct Driver {
    file: &'static str,
    /// What Windows calls it in the list of programs.
    name: &'static str,
    /// On github.com.
    path: &'static str,
    size: usize,
    /// SHA-256, as Microsoft's package list has it too.
    hash: &'static str,
    is_installed: fn() -> bool,
}

const DRIVERS: [Driver; 2] = [
    Driver {
        file: "ViGEmBus.exe",
        name: "ViGEm Bus Driver",
        path: "/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe",
        size: 6_278_576,
        hash: "89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a",
        is_installed: || virtual_pad::check().map_or_else(|e| e != virtual_pad::NO_DRIVER, |()| true),
    },
    Driver {
        file: "HidHide.exe",
        name: "HidHide",
        path: "/nefarius/HidHide/releases/download/v1.5.230.0/HidHide_1.5.230_x64.exe",
        size: 8_078_016,
        hash: "f4bbbcb82e6258641b887c74bc81c4c5f66e4aa811808dfc304347687b7605f6",
        is_installed: hide::is_installed,
    },
];

/// How far it is.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Setup {
    Idle,
    /// Percent of the files that are here.
    Loading(u8),
    /// Windows asks whether it may, or it is being done.
    Installing,
    /// Whether the computer must be restarted before all of it works.
    Done { restart: bool },
    Failed,
}

static NOW: Mutex<Setup> = Mutex::new(Setup::Idle);

pub fn now() -> Setup {
    *NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set(to: Setup) {
    *NOW.lock().unwrap_or_else(PoisonError::into_inner) = to;
}

/// Gets and installs what is missing, or everything again, unless that is going on already.
pub fn begin(all: bool) {
    if matches!(now(), Setup::Loading(_) | Setup::Installing) {
        return;
    }
    set(Setup::Loading(0));
    thread::spawn(move || {
        let folder = std::env::temp_dir().join(format!("padbridge-setup-{}", std::process::id()));
        let result = everything(&folder, all);
        let _ = std::fs::remove_dir_all(&folder);
        set(result.unwrap_or(Setup::Failed));
    });
}

fn everything(folder: &Path, all: bool) -> Result<Setup, String> {
    let missing: Vec<&Driver> = DRIVERS.iter().filter(|d| all || !(d.is_installed)()).collect();
    if missing.is_empty() {
        return Ok(Setup::Done { restart: false });
    }
    let replaced = hide::is_running() && (all || !hide::is_installed());
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let total: usize = missing.iter().map(|d| d.size).sum();
    let mut before = 0;
    for driver in &missing {
        let data = download("github.com", driver.path, driver.size, |here| set(Setup::Loading(((before + here) * 100 / total) as u8)))?;
        check(driver, &data)?;
        std::fs::write(folder.join(driver.file), data).map_err(|e| e.to_string())?;
        before += driver.size;
    }
    set(Setup::Installing);
    let Some(code) = as_administrator(folder)? else { return Ok(Setup::Idle) };
    if code != 0 && code != RESTART {
        return Err(format!("the installer said {code}"));
    }
    let since = Instant::now();
    while since.elapsed() < WAKE_UP && !missing.iter().all(|d| (d.is_installed)()) {
        thread::sleep(Duration::from_millis(500));
    }
    Ok(Setup::Done { restart: replaced || code == RESTART || !missing.iter().all(|d| (d.is_installed)()) })
}

fn check(driver: &Driver, data: &[u8]) -> Result<(), String> {
    if data.len() == driver.size && sha256(data)? == driver.hash { Ok(()) } else { Err(format!("{} is not the right file", driver.file)) }
}

fn sha256(data: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    let len = u32::try_from(data.len()).map_err(|e| e.to_string())?;
    // SAFETY: both buffers are as long as is said.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), len, hash.as_mut_ptr(), 32) };
    if status == 0 { Ok(hash.iter().map(|b| format!("{b:02x}")).collect()) } else { Err(format!("no checksum: {status:x}")) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Something of WinHTTP that must be closed.
struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Handle, String> {
        // SAFETY: only reads why it failed.
        if handle.is_null() { Err(format!("no connection: {}", unsafe { GetLastError() })) } else { Ok(Handle(handle)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is open, and closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Gets a file over a secure connection. More than `size` bytes are refused.
fn download(server: &str, path: &str, size: usize, mut tell: impl FnMut(usize)) -> Result<Vec<u8>, String> {
    let (server, path, none) = (wide(server), wide(path), std::ptr::null());
    let good = |ok: i32| if ok != 0 { Ok(()) } else { Err(format!("no connection: {}", unsafe { GetLastError() })) };
    // SAFETY: the texts end with a zero and outlive the calls, and so do the handles, which are
    // closed from the last to the first. The buffers are as long as is said.
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Padbridge"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0))?;
        good(WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 30_000))?;
        let connection = Handle::new(WinHttpConnect(session.0, server.as_ptr(), 443, 0))?;
        // It follows to other servers, but only over secure connections.
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), path.as_ptr(), none, none, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        good(WinHttpSendRequest(request.0, none, 0, std::ptr::null(), 0, 0, 0))?;
        good(WinHttpReceiveResponse(request.0, std::ptr::null_mut()))?;
        let (mut status, mut len) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        good(WinHttpQueryHeaders(request.0, what, none, (&mut status as *mut u32).cast(), &mut len, std::ptr::null_mut()))?;
        if status != 200 {
            return Err(format!("the page said {status}"));
        }
        let mut data = Vec::with_capacity(size);
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut here = 0u32;
            good(WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut here))?;
            if here == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&part[..here as usize]);
            if data.len() > size {
                return Err("the file is too big".into());
            }
            tell(data.len());
        }
    }
}

/// Runs the second half with the rights it needs. Nothing if the user said no.
fn as_administrator(folder: &Path) -> Result<Option<i32>, String> {
    let own = wide(&std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy());
    let words = wide(&format!("{INSTALL} \"{}\"", folder.display()));
    // SAFETY: zeros are valid here; the texts live until the call is over, and the handle of the
    // new program is closed once.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        (info.lpVerb, info.lpFile, info.lpParameters) = (w!("runas"), own.as_ptr(), words.as_ptr());
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            return match GetLastError() {
                ERROR_CANCELLED => Ok(None),
                e => Err(format!("not started: {e}")),
            };
        }
        if info.hProcess.is_null() {
            return Err("not started".into());
        }
        let mut code = 1u32;
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(Some(code as i32))
    }
}

/// The second half, as an administrator: installs the files that are in the folder. What this
/// returns is what the program ends with.
pub fn install(folder: &str) -> i32 {
    // Only administrators can change something there, so nobody can swap a file in between.
    let safe = std::env::var("ProgramFiles").map(|p| PathBuf::from(p).join(format!("Padbridge setup {}", std::process::id())));
    let Ok(safe) = safe else { return 1 };
    let code = install_from(Path::new(folder), &safe, |driver, file| {
        // Over one that is there, even a broken one, the installer would do nothing.
        remove(driver.name);
        Command::new(file).args(QUIET).status().ok()?.code()
    });
    let _ = std::fs::remove_dir_all(&safe);
    code
}

/// The codes of the installed programs with this name, as Windows Installer has them.
fn products(name: &str) -> Vec<[u16; 39]> {
    let mut found = Vec::new();
    let mut code = [0u16; 39];
    // SAFETY: a code always has 38 letters and a zero; the other buffer is as long as is said.
    unsafe {
        let mut i = 0;
        while MsiEnumProductsW(i, code.as_mut_ptr()) == ERROR_SUCCESS {
            let (mut text, mut len) = ([0u16; 128], 128u32);
            let result = MsiGetProductInfoW(code.as_ptr(), INSTALLPROPERTY_INSTALLEDPRODUCTNAME, text.as_mut_ptr(), &mut len);
            if result == ERROR_SUCCESS && String::from_utf16_lossy(&text[..len as usize]) == name {
                found.push(code);
            }
            i += 1;
        }
    }
    found
}

/// Removes a driver. If that fails, installing it tells.
fn remove(name: &str) {
    for code in products(name) {
        // SAFETY: the texts end with a zero, and there is no window to give.
        unsafe {
            MsiSetInternalUI(INSTALLUILEVEL_NONE, std::ptr::null_mut());
            MsiConfigureProductExW(code.as_ptr(), INSTALLLEVEL_DEFAULT, INSTALLSTATE_ABSENT, w!("REBOOT=ReallySuppress"));
        }
    }
}

fn install_from(folder: &Path, safe: &Path, run: impl Fn(&Driver, &Path) -> Option<i32>) -> i32 {
    let mut restart = false;
    for driver in &DRIVERS {
        let from = folder.join(driver.file);
        if !from.exists() {
            continue;
        }
        let Ok(data) = std::fs::read(&from) else { return 1 };
        let file = safe.join(driver.file);
        if check(driver, &data).is_err() || std::fs::create_dir_all(safe).is_err() || std::fs::write(&file, data).is_err() {
            return 1;
        }
        match run(driver, &file) {
            Some(0) => {}
            Some(RESTART | RESTARTS) => restart = true,
            code => return code.unwrap_or(1),
        }
    }
    if restart { RESTART } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_right() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(DRIVERS.iter().all(|d| d.hash.len() == 64 && d.path.ends_with(".exe")));
    }

    #[test]
    fn a_wrong_file_is_never_run() {
        let folder = std::env::temp_dir().join(format!("padbridge-wrong-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let safe = folder.join("safe");
        let never = |_: &Driver, _: &Path| -> Option<i32> { panic!("it ran") };
        assert_eq!(install_from(&folder, &safe, never), 0, "nothing to do");
        // As long as the real one, but something else.
        std::fs::write(folder.join(DRIVERS[0].file), vec![0; DRIVERS[0].size]).unwrap();
        assert_eq!(install_from(&folder, &safe, never), 1);
        assert!(!safe.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// Needs both drivers.
    #[test]
    #[ignore]
    fn installed_drivers_are_found_by_name() {
        assert!(DRIVERS.iter().all(|d| products(d.name).len() == 1));
        assert!(products("HidHid").is_empty());
    }

    /// Needs the internet: gets the real installers and checks them, but does not run them.
    #[test]
    #[ignore]
    fn the_real_files_are_right() {
        for driver in &DRIVERS {
            let data = download("github.com", driver.path, driver.size, |_| ()).unwrap();
            check(driver, &data).unwrap();
            if let Ok(folder) = std::env::var("PADBRIDGE_KEEP") {
                std::fs::write(Path::new(&folder).join(driver.file), data).unwrap();
            }
        }
    }

    /// Needs the internet: a picture from this program's own page.
    #[test]
    #[ignore]
    fn a_file_arrives_whole() {
        let own = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/home.png")).unwrap();
        let path = "/Hasan-Alamer/padbridge/raw/main/docs/home.png";
        let mut told = 0;
        let data = download("github.com", path, own.len(), |n| told = n).unwrap();
        assert!(data == own && told == own.len());
        assert!(download("github.com", path, 1000, |_| ()).is_err(), "bigger than it may be");
        assert!(download("github.com", "/Hasan-Alamer/padbridge/raw/main/nothing", 1000, |_| ()).is_err());
    }
}
