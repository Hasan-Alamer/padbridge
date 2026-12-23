//! Finds, reads and writes controllers through Windows HID.

use crate::bluetooth;
use crate::bridge::Source;
use crate::output::{self, Output};
use crate::report::{self, Connection, Model, State};
use crate::switch::{self, Calibration, Wire};
use crate::virtual_pad;
use hidapi::{BusType, DeviceInfo, HidApi, HidDevice, HidError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
const USAGE_JOYSTICK: u16 = 0x04;
const USAGE_GAMEPAD: u16 = 0x05;

const SONY: u16 = 0x054C;
const DUALSHOCK4: &str = "PS4";
const DUALSENSE: &str = "PS5";
/// The wireless adapter that Sony sold for PS4 controllers. It works like a cable.
const SONY_ADAPTER: u16 = 0x0BA0;
pub const ON_ADAPTER: &str = "PS4, Sony adapter";
/// Also the id that some controllers of other brands use in their Switch mode.
const SWITCH_PRO: (u16, u16) = (0x057E, 0x2009);
/// A PS3 controller only works with the DsHidMini driver, which can make it speak like a PS4 one.
const DS_HID_MINI: (u16, u16) = (0x7331, 0x0001);
/// Other brands that speak the same language as Sony's controllers when wired. The list was
/// collected from DS4Windows and its forks; none of these has been tried with this program.
const OTHER_BRANDS: &[(u16, u16, Model, &str)] = &[
    (0x0F0D, 0x0055, Model::DualShock4, "Horipad 4 FPS"),
    (0x0F0D, 0x0066, Model::DualShock4, "Horipad 4 FPS Plus"),
    (0x0F0D, 0x0084, Model::DualShock4, "Hori Fighting Commander"),
    (0x0F0D, 0x00C9, Model::DualShock4, "Hori Taiko"),
    (0x0F0D, 0x00EE, Model::DualShock4, "Hori Mini"),
    (0x0F0D, 0x0101, Model::DualShock4, "Hori Mini Hatsune Miku"),
    (0x146B, 0x0D01, Model::DualShock4, "Nacon Revolution Pro 1"),
    (0x146B, 0x0D02, Model::DualShock4, "Nacon Revolution Pro 2"),
    (0x146B, 0x0D08, Model::DualShock4, "Nacon Revolution Unlimited Pro"),
    (0x146B, 0x0D10, Model::DualShock4, "Nacon Revolution Infinite"),
    (0x146B, 0x0D13, Model::DualShock4, "Nacon Revolution Pro 3"),
    (0x3285, 0x0D17, Model::DualShock4, "Nacon Revolution 5 Pro, PS4 mode"),
    (0x3285, 0x0D19, Model::DualSense, "Nacon Revolution 5 Pro, PS5 mode"),
    (0x1532, 0x1000, Model::DualShock4, "Razer Raiju"),
    (0x1532, 0x1004, Model::DualShock4, "Razer Raiju Ultimate"),
    (0x1532, 0x1007, Model::DualShock4, "Razer Raiju Tournament"),
    (0x1532, 0x1100, Model::DualShock4, "Razer Raion"),
    (0x7545, 0x0104, Model::DualShock4, "Armor 3 Level Up Cobra"),
    (0x7545, 0x1122, Model::DualShock4, "Gioteck VX4"),
    (0x2E95, 0x7725, Model::DualShock4, "Scuf Vantage"),
    (0x11C0, 0x4001, Model::DualShock4, "PS4 Fun"),
    (0x0C12, 0x0E15, Model::DualShock4, "Playmax"),
    (0x0C12, 0x0E16, Model::DualShock4, "Steelplay MetalTech"),
    (0x0C12, 0x0E20, Model::DualShock4, "Brook Mars"),
    (0x0C12, 0x1E1C, Model::DualShock4, "snakebyte Game:Pad 4S"),
    (0x0C12, 0x57AB, Model::DualShock4, "Warrior JS083"),
    (0x9886, 0x0025, Model::DualShock4, "Astro C40"),
    (0x0E8F, 0x1114, Model::DualShock4, "Gamo2 Divaller"),
    (0x20D6, 0x792A, Model::DualShock4, "PowerA Fusion Fightpad"),
    (0x044F, 0xD00E, Model::DualShock4, "Thrustmaster eSwap Pro"),
];

fn model(info: &DeviceInfo) -> Option<(Model, &'static str)> {
    let id = (info.vendor_id(), info.product_id());
    let usage = (info.usage_page(), info.usage());
    let pad = usage == (USAGE_PAGE_GENERIC_DESKTOP, USAGE_GAMEPAD);
    // These two do not call themselves a gamepad.
    let other = id == DS_HID_MINI || id == SWITCH_PRO && usage == (USAGE_PAGE_GENERIC_DESKTOP, USAGE_JOYSTICK);
    if !pad && !other {
        return None;
    }
    // Over Bluetooth some of the other brands use reports of their own.
    known(id.0, id.1, matches!(info.bus_type(), BusType::Usb))
}

/// What kind of controller this is and what it is called.
fn known(vendor: u16, product: u16, usb: bool) -> Option<(Model, &'static str)> {
    match (vendor, product) {
        SWITCH_PRO => Some((Model::SwitchPro, "Switch Pro")),
        DS_HID_MINI => Some((Model::DualShock4, "PS3")),
        (SONY, 0x05C4 | 0x09CC) => Some((Model::DualShock4, DUALSHOCK4)),
        (SONY, SONY_ADAPTER) => Some((Model::DualShock4, ON_ADAPTER)),
        (SONY, 0x0CE6) => Some((Model::DualSense, DUALSENSE)),
        (SONY, 0x0DF2) => Some((Model::DualSense, "DualSense Edge")),
        _ if usb => {
            let found = OTHER_BRANDS.iter().find(|(v, p, ..)| (*v, *p) == (vendor, product));
            found.map(|(_, _, model, name)| (*model, *name))
        }
        _ => None,
    }
}

fn connection(info: &DeviceInfo) -> Option<Connection> {
    if (info.vendor_id(), info.product_id()) == DS_HID_MINI {
        // Whatever it is connected with, the driver makes the reports of a cable from it.
        return Some(Connection::Usb);
    }
    match info.bus_type() {
        BusType::Usb => Some(Connection::Usb),
        BusType::Bluetooth => Some(Connection::Bluetooth),
        _ => None,
    }
}

/// A connected controller that is not open yet.
pub struct Found<'a> {
    pub info: &'a DeviceInfo,
    pub model: Model,
    pub connection: Connection,
    pub name: &'static str,
}

/// All connected controllers, the ones on USB first.
pub fn controllers(api: &HidApi) -> Vec<Found<'_>> {
    let mut found: Vec<_> = api
        .device_list()
        .filter_map(|info| {
            let (model, name) = model(info)?;
            if virtual_pad::is_virtual(info.path()) {
                return None;
            }
            Some(Found { info, model, connection: connection(info)?, name })
        })
        .collect();
    found.sort_by_key(|f| f.connection == Connection::Bluetooth);
    found
}

pub struct Controller {
    device: HidDevice,
    pub model: Model,
    pub connection: Connection,
    pub name: &'static str,
    /// Its Bluetooth address, which is the same by cable, or else its type.
    pub id: String,
    writer: Writer,
    /// Only a Switch controller has this, once it is awake.
    switch: Option<Calibration>,
}

impl Wire for &HidDevice {
    fn write(&mut self, report: &[u8]) -> Result<(), String> {
        HidDevice::write(self, report).map(drop).map_err(|e| e.to_string())
    }

    fn read(&mut self, report: &mut [u8], timeout: Duration) -> Result<usize, String> {
        self.read_timeout(report, timeout.as_millis() as i32).map_err(|e| e.to_string())
    }
}

/// How long to wait for the last rumble command before the controller is turned off.
const FLUSH: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Mail {
    next: Option<Output>,
    busy: bool,
    failed: bool,
    closing: bool,
}

/// Sends rumble and light from a thread of its own: over a bad connection that can take long,
/// and the buttons must not wait for it. Only the newest command counts.
struct Writer {
    mail: Arc<(Mutex<Mail>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

fn lock(mail: &Mutex<Mail>) -> MutexGuard<'_, Mail> {
    mail.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Writer {
    /// `send` gets every command with the number of the ones sent before.
    fn start(mut send: impl FnMut(&Output, usize) -> bool + Send + 'static) -> Writer {
        let mail = Arc::new((Mutex::new(Mail::default()), Condvar::new()));
        let shared = Arc::clone(&mail);
        let thread = thread::spawn(move || {
            let (mail, changed) = &*shared;
            let mut sent = 0;
            loop {
                let mut now = changed.wait_while(lock(mail), |m| m.next.is_none() && !m.closing).unwrap_or_else(PoisonError::into_inner);
                let Some(output) = now.next.take() else { return };
                now.busy = true;
                drop(now);
                let ok = send(&output, sent);
                sent += usize::from(ok);
                let mut now = lock(mail);
                now.busy = false;
                now.failed |= !ok;
                changed.notify_all();
            }
        });
        Writer { mail, thread: Some(thread) }
    }

    /// Tells about a failure the next time, because this does not wait.
    fn send(&self, output: Output) -> Result<(), String> {
        let mut mail = lock(&self.mail.0);
        if std::mem::take(&mut mail.failed) {
            return Err("the controller did not take the last command".into());
        }
        mail.next = Some(output);
        self.mail.1.notify_all();
        Ok(())
    }

    fn flush(&self) {
        let _ = self.mail.1.wait_timeout_while(lock(&self.mail.0), FLUSH, |m| m.next.is_some() || m.busy);
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        lock(&self.mail.0).closing = true;
        self.mail.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads the Bluetooth address over USB. The answer has it backwards, after the report id.
fn address(device: &HidDevice, model: Model) -> Option<String> {
    let mut report = [0; 64];
    report[0] = match model {
        Model::DualShock4 => 0x12,
        Model::DualSense => 0x09,
        Model::SwitchPro => return switch::address(&mut &*device),
    };
    let len = device.get_feature_report(&mut report).ok()?;
    let address = report[..len].get(1..7)?;
    let real = address.iter().any(|b| *b != 0) && address.iter().any(|b| *b != 0xFF);
    real.then(|| address.iter().rev().map(|b| format!("{b:02x}")).collect())
}

/// Windows gives the address as the serial number of a Bluetooth controller.
fn serial(info: &DeviceInfo) -> Option<String> {
    let digits: String = info.serial_number()?.chars().filter(char::is_ascii_hexdigit).collect();
    (digits.len() == 12).then(|| digits.to_lowercase())
}

impl Controller {
    pub fn open(api: &HidApi, found: &Found) -> Result<Controller, HidError> {
        let &Found { info, model, connection, name } = found;
        let device = info.open_device(api)?;
        let id = match connection {
            Connection::Usb => address(&device, model),
            Connection::Bluetooth if model == Model::SwitchPro => serial(info),
            Connection::Bluetooth => {
                // Reading the calibration switches the controller to full reports.
                // If it fails, the basic ones still carry sticks and buttons.
                let mut calibration = [0; 1024];
                calibration[0] = 0x05;
                let _ = device.get_feature_report(&mut calibration);
                serial(info)
            }
        };
        let id = id.unwrap_or_else(|| format!("{:04x}-{:04x}", info.vendor_id(), info.product_id()));
        let out = info.open_device(api)?;
        let mut quiet = true;
        let writer = Writer::start(move |output, sent| {
            if model == Model::SwitchPro {
                // It has no coloured light, so there is nothing to tell while it does not vibrate.
                let before = std::mem::replace(&mut quiet, output.strong == 0 && output.weak == 0);
                let report = || switch::vibrate(output.strong, output.weak, connection == Connection::Usb, sent);
                return before && quiet || out.write(&report()).is_ok();
            }
            out.write(&output::build(model, connection, output, sent == 0, sent as u8)).is_ok()
        });
        Ok(Controller { device, model, connection, name, id, writer, switch: None })
    }
}

impl Controller {
    /// Whether this is only an adapter, and the controller is off.
    pub fn is_empty(&self) -> bool {
        let mut buf = [0; 64];
        self.name == ON_ADAPTER && matches!(self.device.read_timeout(&mut buf, 100), Ok(len) if len == 0 || report::adapter_is_empty(&buf[..len]))
    }
}

impl Source for Controller {
    fn read(&mut self, timeout: Duration) -> Result<Option<State>, String> {
        if self.model == Model::SwitchPro && self.switch.is_none() {
            self.switch = Some(switch::start(&mut &self.device, self.connection == Connection::Usb)?);
        }
        // The reports of a Switch controller are padded to more than 300 bytes.
        let mut buf = [0; 512];
        let len = self
            .device
            .read_timeout(&mut buf, timeout.as_millis() as i32)
            .map_err(|e| e.to_string())?;
        if self.name == ON_ADAPTER && report::adapter_is_empty(&buf[..len]) {
            return Err("the controller is off".into());
        }
        Ok(match &self.switch {
            Some(calibration) => switch::parse(calibration, &buf[..len]).ok(),
            None => report::parse(self.model, self.connection, &buf[..len]).ok(),
        })
    }

    fn write(&mut self, output: &Output) -> Result<(), String> {
        self.writer.send(*output)
    }

    fn turn_off(&mut self) {
        if self.connection == Connection::Bluetooth {
            self.writer.flush();
            bluetooth::disconnect(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn a_slow_controller_never_holds_up_the_buttons() {
        let (tell, told) = mpsc::channel();
        let (began, begun) = mpsc::channel();
        let writer = Writer::start(move |output, sent| {
            began.send(()).unwrap();
            thread::sleep(Duration::from_millis(40));
            tell.send((output.strong, sent)).unwrap();
            output.strong != 3
        });
        let send = |strong| writer.send(Output { strong, ..Default::default() });
        send(1).unwrap();
        begun.recv().unwrap();
        // The first is on its way; of these only the newest matters.
        let start = Instant::now();
        send(2).unwrap();
        send(3).unwrap();
        assert!(start.elapsed() < Duration::from_millis(35), "{:?}", start.elapsed());
        writer.flush();
        assert!(send(4).is_err(), "the failure of 3 is told");
        send(5).unwrap();
        drop(writer);
        assert_eq!(told.iter().collect::<Vec<_>>(), [(1, 0), (3, 1), (5, 1)]);
    }

    #[test]
    fn controllers_are_told_apart_by_type() {
        assert_eq!(known(SONY, 0x09CC, false), Some((Model::DualShock4, "PS4")));
        assert_eq!(known(SONY, 0x0CE6, false), Some((Model::DualSense, "PS5")));
        assert_eq!(known(0x3285, 0x0D19, true).unwrap().0, Model::DualSense);
        assert_eq!(known(0x1532, 0x1000, true), Some((Model::DualShock4, "Razer Raiju")));
        assert_eq!(known(0x1532, 0x1000, false), None);
        assert_eq!(known(0x045E, 0x028E, true), None);
        assert_eq!(known(0x057E, 0x2009, false).unwrap().0, Model::SwitchPro);
        assert_eq!(known(SONY, 0x0BA0, true), Some((Model::DualShock4, ON_ADAPTER)));
        assert_eq!(known(0x7331, 0x0001, false), Some((Model::DualShock4, "PS3")));
    }
}
