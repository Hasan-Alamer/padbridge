//! Virtual Xbox 360 or PS4 controller. ViGEmBus is behind a trait so it can be replaced later.

use crate::mapping::{Motion, XboxState};
use crate::profile::Kind;
use crate::report::Touch;
use std::collections::BTreeSet;
use std::ffi::CStr;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use vigem_client::{Client, Error, TargetId, XButtons, XGamepad, Xbox360Wired};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BUSY, ERROR_DEV_NOT_EXIST, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SUPPORTED, ERROR_NO_MORE_ITEMS, HANDLE,
};
use windows_sys::Win32::System::Threading::CreateEventW;
use windows_sys::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};

/// Error when the ViGEmBus driver is missing.
pub const NO_DRIVER: &str = "the ViGEmBus driver is not installed";

/// How long the driver may refuse updates before that counts as a failure.
const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// Errors that go away by themselves. Right after the virtual controller appears, the driver
/// refuses updates for some milliseconds because Windows is not asking for input yet.
fn is_temporary(e: Error) -> bool {
    matches!(
        e,
        Error::TargetNotReady | Error::WinError(ERROR_BUSY) | Error::WinError(ERROR_NO_MORE_ITEMS)
    )
}

pub trait VirtualPad {
    /// Returns false if the pad is busy; the state must then be sent again.
    fn send(&mut self, state: &XboxState, motion: &Motion) -> Result<bool, String>;
    /// Strength of the strong and the weak motor that the game asked for last.
    fn rumble(&self) -> (u8, u8);
    /// Changes into this kind. Games see the old one go and a new one come.
    fn become_kind(&mut self, _: Kind) -> Result<(), String> {
        Ok(())
    }
}

/// Virtual controller made by the ViGEmBus driver. Dropping it unplugs the controller.
pub struct VigemPad {
    target: Target,
    /// Strong motor in the high byte, weak one in the low byte.
    rumble: Arc<AtomicU16>,
    /// Since when every update has been refused.
    refused_since: Option<Instant>,
}

enum Target {
    Xbox(Xbox360Wired<Client>),
    Ps4(Ps4),
    /// Games see nothing.
    None,
}

impl Target {
    fn update(&mut self, s: &XboxState, motion: &Motion) -> Result<(), Error> {
        match self {
            Target::Xbox(target) => target.update(&XGamepad {
                buttons: XButtons { raw: s.buttons },
                left_trigger: s.left_trigger,
                right_trigger: s.right_trigger,
                thumb_lx: s.left_x,
                thumb_ly: s.left_y,
                thumb_rx: s.right_x,
                thumb_ry: s.right_y,
            }),
            Target::Ps4(target) => target.update(s, motion),
            Target::None => Err(Error::NotPluggedIn),
        }
    }
}

fn connect() -> Result<Client, String> {
    Client::connect().map_err(|e| match e {
        Error::BusNotFound => NO_DRIVER.to_string(),
        e => format!("cannot connect to the ViGEmBus driver: {e}"),
    })
}

/// Tells whether the driver is there, without creating a controller.
pub fn check() -> Result<(), String> {
    connect().map(drop)
}

impl VigemPad {
    pub fn plug_in(kind: Kind) -> Result<VigemPad, String> {
        if kind == Kind::None {
            // The driver is not needed for this.
            return Ok(VigemPad { target: Target::None, rumble: Arc::default(), refused_since: None });
        }
        let client = connect()?;
        let failed = |e| format!("cannot create the virtual controller: {e}");
        let mut target = match kind {
            Kind::Xbox => {
                let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
                target.plugin().map_err(failed)?;
                Target::Xbox(target)
            }
            Kind::Ps4 => Target::Ps4(Ps4::plug_in(client).map_err(failed)?),
            Kind::None => Target::None,
        };

        // Updates are refused until Windows has started the device, which can take some
        // seconds the first time. `wait_ready` is no help here: the driver gives up after
        // about a second and then keeps failing even once the device works.
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            match target.update(&XboxState::default(), &Motion::default()) {
                Ok(()) => break,
                Err(e) if is_temporary(e) && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(format!("the virtual controller did not start: {e}")),
            }
        }

        let rumble = Arc::new(AtomicU16::new(0));
        let latest = Arc::clone(&rumble);
        // The threads end by themselves when the target is unplugged.
        match &mut target {
            Target::Xbox(target) => {
                let request = target.request_notification().map_err(|e| format!("cannot receive rumble: {e}"))?;
                request.spawn_thread(move |_, n| {
                    let both = u16::from_be_bytes([n.large_motor, n.small_motor]);
                    latest.store(both, Ordering::Relaxed);
                });
            }
            Target::Ps4(target) => target.listen(latest),
            Target::None => {}
        }
        Ok(VigemPad { target, rumble, refused_since: None })
    }

    fn kind(&self) -> Kind {
        match self.target {
            Target::Xbox(_) => Kind::Xbox,
            Target::Ps4(_) => Kind::Ps4,
            Target::None => Kind::None,
        }
    }
}

impl VirtualPad for VigemPad {
    fn send(&mut self, s: &XboxState, motion: &Motion) -> Result<bool, String> {
        if self.kind() == Kind::None {
            return Ok(true);
        }
        match self.target.update(s, motion) {
            Ok(()) => {
                self.refused_since = None;
                Ok(true)
            }
            Err(e) => {
                let since = *self.refused_since.get_or_insert_with(Instant::now);
                if is_temporary(e) && since.elapsed() < READY_TIMEOUT {
                    Ok(false)
                } else {
                    Err(format!("the virtual controller stopped responding: {e}"))
                }
            }
        }
    }

    fn rumble(&self) -> (u8, u8) {
        let [strong, weak] = self.rumble.load(Ordering::Relaxed).to_be_bytes();
        (strong, weak)
    }

    fn become_kind(&mut self, kind: Kind) -> Result<(), String> {
        if self.kind() != kind {
            // The old one goes first, so that games never see two.
            self.target = Target::None;
            *self = VigemPad::plug_in(kind)?;
        }
        Ok(())
    }
}

/// CTL_CODE of the driver's own numbers.
const PLUG_IN: u32 = 0x2A_A004;
const UNPLUG: u32 = 0x2A_A008;
const SUBMIT: u32 = 0x2A_A80C;
/// Waits for the next report from a game. Drivers before 1.19 only know the other one.
const AWAIT_OUTPUT: u32 = 0x2A_E820;
const REQUEST_RUMBLE: u32 = 0x2A_A810;
const KIND_PS4: u32 = 2;
const REPORT: usize = 63;

/// The tests use virtual controllers of others as if they were real.
static ACCEPT_VIRTUAL: AtomicBool = AtomicBool::new(false);

/// Lets the driver tests do that from now on. Virtual controllers that are there already belong
/// to someone else and stay out of it.
#[doc(hidden)]
pub fn accept_virtual() {
    if ACCEPT_VIRTUAL.load(Ordering::Relaxed) {
        return;
    }
    let api = hidapi::HidApi::new().expect("HID devices");
    ours().extend(api.device_list().filter_map(|info| number(&parent(info.path())?)));
    ACCEPT_VIRTUAL.store(true, Ordering::Relaxed);
}

/// The numbers of our own virtual PS4 controllers, which are never input.
static OURS: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

fn ours() -> MutexGuard<'static, BTreeSet<u32>> {
    OURS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this device only exists because a program made it: this one, or another one like it.
/// They look like real ones, and nothing but this keeps output from becoming input.
pub fn is_virtual(path: &CStr) -> bool {
    let Some(number) = parent(path).and_then(|p| number(&p)) else { return false };
    !ACCEPT_VIRTUAL.load(Ordering::Relaxed) || ours().contains(&number)
}

/// ViGEmBus calls its third one `USB\VID_054C&PID_05C4&REV_0100\1&1A590E2C&0&03`. Devices at a
/// real USB port have no revision in their name.
fn number(device: &str) -> Option<u32> {
    let (kind, place) = device.strip_prefix(r"USB\")?.split_once('\\')?;
    if !kind.contains("&REV_") || !place.starts_with("1&") {
        return None;
    }
    place.rsplit('&').next()?.parse().ok()
}

/// The device that a HID device belongs to.
fn parent(path: &CStr) -> Option<String> {
    let id: Vec<u16> = crate::hide::device(path)?.encode_utf16().chain([0]).collect();
    let (mut node, mut parent, mut name) = (0, 0, [0u16; 256]);
    // SAFETY: the name ends with a zero, and the other pointers are valid for the calls.
    let ok = unsafe {
        CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS
            && CM_Get_Parent(&mut parent, node, 0) == CR_SUCCESS
            && CM_Get_Device_IDW(parent, name.as_mut_ptr(), name.len() as u32, 0) == CR_SUCCESS
    };
    let len = name.iter().position(|c| *c == 0)?;
    ok.then(|| String::from_utf16_lossy(&name[..len]).to_uppercase())
}

/// Sends a request to the driver and waits for the end. The answer replaces the request.
fn request<T>(client: &Client, code: u32, data: &mut T, answer: bool) -> Result<(), Error> {
    let device = client.as_raw_handle() as HANDLE;
    let size = size_of::<T>() as u32;
    let data = std::ptr::from_mut(data).cast();
    // SAFETY: `data` is plain numbers of this size and stays there until the request is over.
    unsafe {
        let mut wait: OVERLAPPED = std::mem::zeroed();
        wait.hEvent = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        let (out, out_size) = if answer { (data, size) } else { (std::ptr::null_mut(), 0) };
        let mut len = 0;
        DeviceIoControl(device, code, data, size, out, out_size, &mut len, &mut wait);
        let ok = GetOverlappedResult(device, &wait, &mut len, 1) != 0;
        let error = GetLastError();
        CloseHandle(wait.hEvent);
        match error {
            _ if ok => Ok(()),
            // Windows has not made the new device yet.
            ERROR_DEV_NOT_EXIST => Err(Error::TargetNotReady),
            error => Err(Error::WinError(error)),
        }
    }
}

#[repr(C)]
struct PlugIn {
    size: u32,
    number: u32,
    kind: u32,
    vendor: u16,
    product: u16,
}

#[repr(C)]
struct Unplug {
    size: u32,
    number: u32,
}

#[repr(C, packed)]
struct Submit {
    size: u32,
    number: u32,
    report: [u8; REPORT],
}

#[repr(C)]
struct Rumble {
    size: u32,
    number: u32,
    weak: u8,
    strong: u8,
    color: [u8; 3],
}

#[repr(C)]
struct Output {
    size: u32,
    number: u32,
    /// As a PS4 controller gets it by cable.
    report: [u8; 64],
}

/// The strong and the weak motor.
fn next_rumble(client: &Client, number: u32) -> Result<(u8, u8), Error> {
    let mut data = Output { size: size_of::<Output>() as u32, number, report: [0; 64] };
    match request(client, AWAIT_OUTPUT, &mut data, true) {
        Err(Error::WinError(ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER)) => {}
        done => return done.map(|()| (data.report[5], data.report[4])),
    }
    let mut data = Rumble { size: size_of::<Rumble>() as u32, number, weak: 0, strong: 0, color: [0; 3] };
    request(client, REQUEST_RUMBLE, &mut data, true).map(|()| (data.strong, data.weak))
}

/// A virtual PS4 controller with motion and touch, which `vigem_client` cannot do.
struct Ps4 {
    client: Arc<Client>,
    number: u32,
    counter: u8,
    began: Instant,
}

impl Ps4 {
    fn plug_in(client: Client) -> Result<Ps4, Error> {
        // Held until the number is known, so that nobody takes the new controller for a real one.
        let mut ours = ours();
        // The driver only says that a number is taken, not which one is free.
        for number in 1..200 {
            let mut data = PlugIn { size: size_of::<PlugIn>() as u32, number, kind: KIND_PS4, vendor: 0x054C, product: 0x05C4 };
            if request(&client, PLUG_IN, &mut data, false).is_ok() {
                ours.insert(number);
                return Ok(Ps4 { client: Arc::new(client), number, counter: 0, began: Instant::now() });
            }
        }
        Err(Error::NoFreeSlot)
    }

    fn update(&mut self, s: &XboxState, motion: &Motion) -> Result<(), Error> {
        self.counter = self.counter.wrapping_add(1);
        let report = ps4_report(s, motion, self.counter, self.began.elapsed());
        request(&self.client, SUBMIT, &mut Submit { size: size_of::<Submit>() as u32, number: self.number, report }, false)
    }

    fn listen(&self, latest: Arc<AtomicU16>) {
        let (client, number) = (Arc::clone(&self.client), self.number);
        thread::spawn(move || {
            while let Ok((strong, weak)) = next_rumble(&client, number) {
                latest.store(u16::from_be_bytes([strong, weak]), Ordering::Relaxed);
            }
        });
    }
}

impl Drop for Ps4 {
    fn drop(&mut self) {
        let _ = request(&self.client, UNPLUG, &mut Unplug { size: size_of::<Unplug>() as u32, number: self.number }, false);
        ours().remove(&self.number);
    }
}

/// The report of a PS4 controller by cable, without the first byte.
fn ps4_report(s: &XboxState, motion: &Motion, counter: u8, time: Duration) -> [u8; REPORT] {
    let mut r = [0; REPORT];
    let byte = |v: i32| ((v + 32768) >> 8).clamp(0, 255) as u8;
    r[0] = byte(i32::from(s.left_x));
    r[1] = byte(-i32::from(s.left_y));
    r[2] = byte(i32::from(s.right_x));
    r[3] = byte(-i32::from(s.right_y));
    let has = |bit: u16| s.buttons & bit != 0;
    let hat = match (has(1), has(8), has(2), has(4)) {
        (true, false, false, false) => 0,
        (true, true, ..) => 1,
        (false, true, false, false) => 2,
        (_, true, true, _) => 3,
        (false, false, true, false) => 4,
        (_, _, true, true) => 5,
        (false, false, false, true) => 6,
        (true, _, _, true) => 7,
        _ => 8,
    };
    let bits = |all: [bool; 8]| all.iter().enumerate().fold(0, |sum, (i, on)| sum | u8::from(*on) << i);
    // X, A, B and Y are square, cross, circle and triangle.
    r[4] = hat | bits([false, false, false, false, has(0x4000), has(0x1000), has(0x2000), has(0x8000)]);
    let (l2, r2) = (s.left_trigger, s.right_trigger);
    r[5] = bits([has(0x0100), has(0x0200), l2 > 0, r2 > 0, has(0x0020), has(0x0010), has(0x0040), has(0x0080)]);
    r[6] = u8::from(has(0x0400)) | u8::from(motion.touch_click) << 1 | counter << 2;
    (r[7], r[8]) = (l2, r2);
    // In steps of 5.33 microseconds.
    r[9..11].copy_from_slice(&((time.as_micros() * 3 / 16) as u16).to_le_bytes());
    for (i, value) in motion.gyro.iter().chain(&motion.accel).enumerate() {
        r[12 + 2 * i..14 + 2 * i].copy_from_slice(&value.to_le_bytes());
    }
    // By cable and full.
    r[29] = 0x1B;
    r[32] = 1;
    r[33] = counter;
    for (i, finger) in motion.touch.iter().enumerate() {
        let Touch { id, x, y } = finger.unwrap_or(Touch { id: 0x80, x: 0, y: 0 });
        r[34 + 4 * i..38 + 4 * i].copy_from_slice(&[id, x as u8, (x >> 8) as u8 & 0x0F | (y as u8) << 4, (y >> 4) as u8]);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::Mapper;
    use crate::profile::Profile;
    use crate::report::{parse, Button, Connection, Model, State};

    /// Made from a PS4 controller and read as one again, everything is the same.
    #[test]
    fn a_virtual_ps4_controller_says_what_the_real_one_said() {
        let profile = Profile { seen_as: Kind::Ps4, left_deadzone: 0, right_deadzone: 0, ..Default::default() };
        let through = |s: &State| {
            let frame = Mapper::new(profile.clone()).apply(s, 0.004);
            let mut report = vec![1];
            report.extend(ps4_report(&frame.xbox, &frame.motion, 77, Duration::from_secs(1)));
            let mut back = parse(Model::DualShock4, Connection::Usb, &report).unwrap();
            back.battery = None;
            back
        };
        let touch = Some([Some(Touch { id: 5, x: 0x312, y: 0x2A4 }), None]);
        let rest = State { left_x: 128, left_y: 128, right_x: 128, right_y: 128, touch, ..Default::default() };
        let mut all = vec![State { gyro: [1, -2, 3], accel: [-4, 8192, i16::MIN], ..rest }];
        for v in [0, 1, 77, 127, 129, 200, 254, 255] {
            all.push(State { left_x: v, left_y: v, right_x: 255 - v, right_y: v, ..rest });
        }
        for &button in Button::REAL.iter().filter(|b| **b != Button::Mute) {
            let mut s = rest;
            s.buttons.insert(button);
            (s.l2, s.r2) = (if button == Button::L2 { 200 } else { 0 }, if button == Button::R2 { 1 } else { 0 });
            all.push(s);
        }
        for pair in [[Button::Up, Button::Right], [Button::Right, Button::Down], [Button::Down, Button::Left], [Button::Left, Button::Up]] {
            let mut s = rest;
            pair.iter().for_each(|b| s.buttons.insert(*b));
            all.push(s);
        }
        for s in all {
            // It has a clock of its own.
            assert_eq!(State { clock: None, ..through(&s) }, s);
        }
    }

    #[test]
    fn knows_virtual_controllers_by_their_place() {
        assert_eq!(number(r"USB\VID_054C&PID_05C4&REV_0100\1&1A590E2C&0&03"), Some(3));
        assert_eq!(number(r"USB\VID_054C&PID_05C4\5&17411534&0&2"), None);
        assert_eq!(number(r"BTHENUM\{0000}_VID&0002054C_PID&05C4\7&1A2B3C4D&0&0123"), None);
    }
}
