//! Finds controllers as they come and go, and gives each its own virtual controller.

use crate::bridge::{self, End, Shared, Status, Teller};
use crate::device::{self, Controller};
use crate::hide::Hider;
use crate::motion::Server;
use crate::mouse::Mouse;
use crate::power::UsbAwake;
use crate::priority;
use crate::profile::Profile;
use crate::report::{Connection, Model};
use crate::sticks::Calibration;
use crate::virtual_pad::{self, VigemPad, VirtualPad};
use hidapi::HidApi;
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation as setup;

/// The fifth and later ones are PS4 controllers for games, because XInput only knows four.
pub const MAX_PADS: usize = 8;
/// How often to ask an adapter without a controller whether there is one now.
const ADAPTER: Duration = Duration::from_secs(3);
/// How long Windows needs to notice that a virtual controller went or came.
const REPLUG: Duration = Duration::from_millis(400);
const LOOK: Duration = Duration::from_millis(500);
/// A device that just appeared may not be ready at once, so look again for a while.
const SETTLE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
/// The virtual controller stays this long after a disconnect, because many games do not
/// notice a new one in the middle of a match.
const COMEBACK: Duration = Duration::from_secs(30);

/// A controller, also for a while after it disconnected.
#[derive(Clone)]
pub struct Pad {
    /// Counts from 1; the lowest free number is given out.
    pub number: usize,
    /// The same for the same controller every time, and usable as a profile name.
    pub id: String,
    pub name: &'static str,
    pub model: Model,
    pub shared: Arc<Shared>,
}

#[derive(Clone, Default)]
pub struct View {
    /// Set when the hub has given up.
    pub error: Option<String>,
    /// A controller is there but another program does not let us use it.
    pub blocked: bool,
    /// Sorted by number.
    pub pads: Vec<Pad>,
}

/// Chooses the settings of the controllers.
pub trait Settings: Send {
    /// The mode and settings to start with, from the id and number of a controller.
    fn first(&mut self, id: &str, number: usize) -> (usize, Profile);
    /// How the sticks of this controller are corrected.
    fn calibration(&mut self, _id: &str) -> Option<Calibration> {
        None
    }
    /// Called many times a second, to switch modes.
    fn follow(&mut self, _pads: &[Pad]) {}
}

/// The same settings for every controller.
impl Settings for Profile {
    fn first(&mut self, _: &str, _: usize) -> (usize, Profile) {
        (1, self.clone())
    }
}

pub type NewMouse = fn() -> Box<dyn Mouse>;

#[derive(Default)]
struct Common {
    stop: AtomicBool,
    view: Mutex<View>,
    motion: Arc<Server>,
    /// The controller that is to have another number.
    renumber: Mutex<Option<(String, usize)>>,
}

impl Common {
    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs in the background until it is dropped, which unplugs all virtual controllers.
pub struct Hub {
    common: Arc<Common>,
    thread: Option<JoinHandle<()>>,
}

impl Hub {
    pub fn start(mut settings: Box<dyn Settings>, mouse: NewMouse) -> Hub {
        priority::never_slow_down();
        let common = Arc::new(Common::default());
        let for_thread = Arc::clone(&common);
        let thread = thread::spawn(move || {
            let _awake = UsbAwake::new();
            let mut slots = Vec::new();
            let result = virtual_pad::check().and_then(|()| supervise(&for_thread, &mut slots, &mut *settings, mouse));
            for slot in &slots {
                slot.pad.shared.stop();
            }
            for slot in slots {
                let _ = slot.thread.join();
            }
            let mut view = for_thread.view();
            *view = View { error: result.err(), ..Default::default() };
        });
        Hub { common, thread: Some(thread) }
    }

    pub fn view(&self) -> View {
        self.common.view().clone()
    }

    /// Gives a controller another number. The one that had it gets the old one.
    pub fn renumber(&self, id: &str, number: usize) {
        *self.common.renumber.lock().unwrap_or_else(PoisonError::into_inner) = Some((id.to_string(), number));
    }

    /// Tells emulators how the controllers are turned, or stops that. Fails if another program
    /// is already doing it.
    pub fn tell_motion(&self, on: bool) -> Result<(), String> {
        self.common.motion.switch(on)
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.common.stop.store(true, Ordering::Relaxed);
        let _ = self.common.motion.switch(false);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Slot {
    pad: Pad,
    connection: Connection,
    path: CString,
    /// Hands over the controller when it comes back.
    back: Sender<Controller>,
    thread: JoinHandle<Result<(), String>>,
}

impl Slot {
    fn connected(&self) -> bool {
        self.pad.shared.status().controller.is_some()
    }

    fn set_number(&mut self, number: usize) {
        self.pad.number = number;
        self.pad.shared.set_number(number);
    }
}

fn renumber(slots: &mut [Slot], id: &str, number: usize) {
    let Some(at) = slots.iter().position(|s| s.pad.id == id && s.pad.number != number) else { return };
    let old = slots[at].pad.number;
    if let Some(other) = slots.iter_mut().find(|s| s.pad.number == number) {
        other.set_number(old);
    }
    slots[at].set_number(number);
    // Windows counts Xbox controllers in the order they come. So all go, and come back in turn.
    slots.sort_by_key(|s| s.pad.number);
    slots.iter().for_each(|s| s.pad.shared.set_away(true));
    thread::sleep(REPLUG);
    for slot in slots.iter() {
        slot.pad.shared.set_away(false);
        thread::sleep(REPLUG);
    }
}

fn supervise(common: &Common, slots: &mut Vec<Slot>, settings: &mut dyn Settings, mouse: NewMouse) -> Result<(), String> {
    let mut api = HidApi::new().map_err(|e| format!("cannot access HID devices: {e}"))?;
    // The ids of controllers that are there twice, by cable and by Bluetooth.
    let mut twins: HashMap<CString, String> = HashMap::new();
    let mut hider = Hider::default();
    let mut devices = Vec::new();
    let mut settled = Instant::now() + SETTLE;
    let mut adapter: Option<Instant> = None;
    while !common.stop.load(Ordering::Relaxed) {
        let mut i = 0;
        while i < slots.len() {
            if slots[i].thread.is_finished() {
                let slot = slots.remove(i);
                slot.thread.join().unwrap_or_else(|_| Err("the bridge crashed".into()))?;
            } else {
                i += 1;
            }
        }

        // Listing the names is cheap. Asking every device what it is, is not, and would be
        // felt in a game, so that only happens when there may be something new.
        let now = hid_devices();
        if now != devices {
            devices = now;
            settled = Instant::now() + SETTLE;
            twins.clear();
        }
        let waiting = slots.iter().any(|s| !s.connected());
        let ask = adapter.is_some_and(|at| at.elapsed() >= ADAPTER);
        if waiting || common.view().blocked || ask || Instant::now() < settled {
            let looked = look(&mut api, slots, &mut twins, &mut hider, settings, mouse, &common.motion)?;
            common.view().blocked = looked.blocked;
            adapter = looked.empty_adapter.then(Instant::now);
        }
        let wanted = common.renumber.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some((id, number)) = wanted {
            renumber(slots, &id, number);
        }

        let mut pads: Vec<Pad> = slots.iter().map(|s| s.pad.clone()).collect();
        pads.sort_by_key(|p| p.number);
        common.view().pads = pads.clone();
        let until = Instant::now() + LOOK;
        while Instant::now() < until && !common.stop.load(Ordering::Relaxed) {
            settings.follow(&pads);
            thread::sleep(POLL);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Looked {
    /// One could not be opened.
    blocked: bool,
    /// There is an adapter whose controller is off.
    empty_adapter: bool,
}

/// Opens every controller that is not in use yet.
fn look(
    api: &mut HidApi,
    slots: &mut Vec<Slot>,
    twins: &mut HashMap<CString, String>,
    hider: &mut Hider,
    settings: &mut dyn Settings,
    mouse: NewMouse,
    motion: &Arc<Server>,
) -> Result<Looked, String> {
    api.refresh_devices().map_err(|e| format!("cannot access HID devices: {e}"))?;
    let mut looked = Looked::default();
    for found in device::controllers(api) {
        let path = found.info.path().to_owned();
        let taken = slots.iter().any(|s| s.connected() && (s.path == path || twins.get(&path) == Some(&s.pad.id)));
        if taken {
            continue;
        }
        let Ok(controller) = Controller::open(api, &found) else {
            looked.blocked = true;
            continue;
        };
        if controller.is_empty() {
            looked.empty_adapter = true;
            continue;
        }
        hider.hide(&path);
        let mut id = controller.id.clone();
        // Cheap controllers may all claim the same id, but one that is there by cable and by
        // Bluetooth is the same controller twice.
        let same = |slots: &[Slot], id: &str| slots.iter().position(|s| s.pad.id == id);
        let mut copy = 1;
        let known = loop {
            match same(slots, &id) {
                Some(i) if !slots[i].connected() => break Some(i),
                Some(i) if slots[i].connection != controller.connection => {
                    twins.insert(path.clone(), id.clone());
                    break Some(i);
                }
                Some(_) => {
                    copy += 1;
                    id = format!("{} {copy}", controller.id);
                }
                None => break None,
            }
        };
        if twins.contains_key(&path) {
            continue;
        }
        let status = Status { controller: Some((controller.model, controller.connection)), ..Default::default() };
        if let Some(i) = known {
            let slot = &mut slots[i];
            slot.connection = controller.connection;
            slot.path = path;
            slot.pad.shared.set_status(status);
            // If the slot is just giving up, it will be gone and replaced next time.
            let _ = slot.back.send(controller);
        } else if slots.len() < MAX_PADS {
            let number = (1..).find(|n| slots.iter().all(|s| s.pad.number != *n)).unwrap_or(1);
            let (mode, profile) = settings.first(&id, number);
            let shared = Arc::new(Shared::default());
            shared.set_mode(mode, profile);
            shared.set_number(number);
            shared.set_status(status);
            shared.set_calibration(settings.calibration(&id));
            let _ = shared.teller.set(Teller { server: Arc::clone(motion), id: id.clone() });
            let pad = Pad { number, id, name: controller.name, model: controller.model, shared: Arc::clone(&shared) };
            let connection = controller.connection;
            let (back, returned) = mpsc::channel();
            let thread = thread::spawn(move || serve(controller, &returned, &shared, mouse));
            slots.push(Slot { pad, connection, path, back, thread });
        }
    }
    Ok(looked)
}

/// Bridges one controller until a stop is requested or it stays away.
fn serve(first: Controller, returned: &Receiver<Controller>, shared: &Shared, mouse: NewMouse) -> Result<(), String> {
    priority::raise_this_thread();
    let mut pad = VigemPad::plug_in(shared.used().seen_as)?;
    let mut mouse = mouse();
    let mut controller = first;
    loop {
        let end = bridge::pump(&mut controller, &mut pad, &mut *mouse, shared)?;
        shared.set_status(Status::default());
        if end == End::Stopped {
            return Ok(());
        }
        let deadline = Instant::now() + COMEBACK;
        controller = loop {
            match returned.recv_timeout(POLL) {
                Ok(controller) => break controller,
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline && !shared.stopping() => {
                    pad.become_kind(shared.used().seen_as)?;
                }
                Err(_) => return Ok(()),
            }
        };
    }
}

/// The names of all HID devices that are connected now.
fn hid_devices() -> Vec<u16> {
    let class = windows_sys::core::GUID::from_u128(0x4D1E55B2_F16F_11CF_88CB_001111000030);
    let mut len = 0;
    let present = setup::CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    // SAFETY: the pointers are valid for the calls, and `len` is the length of the buffer.
    unsafe {
        setup::CM_Get_Device_Interface_List_SizeW(&mut len, &class, std::ptr::null(), present);
        let mut names = vec![0; len as usize];
        setup::CM_Get_Device_Interface_ListW(&class, std::ptr::null(), names.as_mut_ptr(), len, present);
        names
    }
}
