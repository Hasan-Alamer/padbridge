//! Runs the whole path on the real ViGEmBus driver: virtual PlayStation controllers as input,
//! read back through XInput like a game does, and rumble the other way.
//!
//! Run with: cargo test --test driver -- --ignored
//!
//! It only sends stick and trigger values below the usual dead zones, so programs that
//! react to controllers do nothing. Buttons are covered by the unit tests.

use padbridge::bridge::{self, Shared};
use padbridge::device::{self, Controller};
use padbridge::hub::Hub;
use padbridge::mapping::{Motion, XboxState};
use padbridge::mouse::Mouse;
use padbridge::priority;
use padbridge::profile::{Kind, Profile};
use padbridge::report::{parse, Connection, Model, Touch};
use padbridge::virtual_pad::{VigemPad, VirtualPad, accept_virtual};
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use vigem_client::{Client, DS4Report, DualShock4Wired, TargetId};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::CreateEventW;
use windows_sys::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XInputSetState, XINPUT_GAMEPAD, XINPUT_STATE, XINPUT_VIBRATION};

fn xinput(slot: u32) -> Option<XINPUT_GAMEPAD> {
    // SAFETY: XINPUT_STATE is plain data and the pointer is valid for the call.
    unsafe {
        let mut state: XINPUT_STATE = std::mem::zeroed();
        (XInputGetState(slot, &mut state) == 0).then_some(state.Gamepad)
    }
}

fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn values(g: &XINPUT_GAMEPAD) -> (u16, u8, u8, i16, i16, i16, i16) {
    (g.wButtons, g.bLeftTrigger, g.bRightTrigger, g.sThumbLX, g.sThumbLY, g.sThumbRX, g.sThumbRY)
}

const NEUTRAL: (u16, u8, u8, i16, i16, i16, i16) = (0, 0, 0, 0, 0, 0, 0);

struct NoMouse;
impl Mouse for NoMouse {
    fn event(&mut self, _: i32, _: i32, _: u32) {
        panic!("the default profile must not touch the mouse");
    }
    fn wheel(&mut self, _: i32) {
        panic!("the default profile must not touch the mouse");
    }
    fn key(&mut self, _: u16, _: bool) {
        panic!("the default profile must not touch the keyboard");
    }
}

fn plug_in(vendor: u16, product: u16) -> DualShock4Wired<Client> {
    let mut pad = DualShock4Wired::new(Client::connect().unwrap(), TargetId { vendor, product });
    pad.plugin().unwrap();
    pad
}

fn report(trigger: u8) -> DS4Report {
    DS4Report {
        thumb_lx: 128 + 10,
        thumb_ly: 128 + 12,
        thumb_rx: 128 - 14,
        thumb_ry: 128 - 16,
        trigger_l: trigger,
        ..Default::default()
    }
}

/// One test, because both parts count the controllers Windows has.
#[test]
#[ignore = "needs the ViGEmBus driver"]
fn controllers_reach_xinput() {
    accept_virtual();
    let api = hidapi::HidApi::new().unwrap();
    assert_eq!(device::controllers(&api).len(), 0, "disconnect the real controller first");
    let taken: Vec<u32> = (0..4).filter(|&slot| xinput(slot).is_some()).collect();
    let ours = || (0..4).filter(|slot| !taken.contains(slot)).filter_map(|slot| Some((slot, xinput(slot)?)));

    let pad = VigemPad::plug_in(Kind::Xbox).unwrap();
    let slot = wait_for("the Xbox controller in XInput", || Some(ours().next()?.0));
    for want in [(200, 100), (0, 0)] {
        let v = XINPUT_VIBRATION {
            wLeftMotorSpeed: u16::from(want.0) << 8,
            wRightMotorSpeed: u16::from(want.1) << 8,
        };
        // SAFETY: the pointer is valid for the call.
        assert_eq!(unsafe { XInputSetState(slot, &v) }, 0);
        wait_for("rumble from XInput", || (pad.rumble() == want).then_some(()));
    }
    drop(pad);
    wait_for("the Xbox controller to go away", || (ours().count() == 0).then_some(()));

    // The test only uses values that a dead zone would hide.
    let profile = Profile { left_deadzone: 0, right_deadzone: 0, ..Default::default() };
    let hub = Hub::start(Box::new(profile), || Box::new(NoMouse));
    let arrives = |pad: &mut DualShock4Wired<Client>, trigger: u8| {
        let want = (0, trigger, 0, 2580, -3096, -3584, 4096);
        wait_for("PS4 input in XInput", || {
            // Refused until the virtual PS4 controller has started.
            let _ = pad.update(&report(trigger));
            ours().any(|(_, state)| values(&state) == want).then_some(())
        });
    };

    // Two at once reach two different Xbox controllers.
    let mut first = plug_in(0x054C, 0x05C4);
    arrives(&mut first, 11);
    let mut second = plug_in(0x054C, 0x09CC);
    arrives(&mut second, 22);
    arrives(&mut first, 12);
    assert_eq!(ours().count(), 2);
    let ids = |hub: &Hub| hub.view().pads.iter().map(|p| (p.number, p.id.clone())).collect::<Vec<_>>();
    let before = ids(&hub);
    println!("{before:?}");
    assert_ne!(before[0].1, before[1].1);

    // When one goes away its buttons are released, and its Xbox controller waits for it.
    drop(first);
    wait_for("release after unplugging", || ours().any(|(_, s)| values(&s) == NEUTRAL).then_some(()));
    assert_eq!(ours().count(), 2);
    let mut first = plug_in(0x054C, 0x05C4);
    arrives(&mut first, 13);
    println!("{:?}", ids(&hub));
    assert_eq!(ids(&hub), before);

    // Each is treated as what it is. The reports of this one are not those of a PS5 controller,
    // so only its type is checked.
    let ps5 = plug_in(0x054C, 0x0CE6);
    let razer = plug_in(0x1532, 0x1000);
    let kinds = wait_for("all four", || {
        let pads = hub.view().pads;
        let kind = |i: usize| Some((pads.get(i)?.name, pads[i].shared.status().controller?));
        Some([kind(0)?, kind(1)?, kind(2)?, kind(3)?])
    });
    let usb = |model| (model, Connection::Usb);
    assert_eq!(kinds[..2], [("PS4", usb(Model::DualShock4)); 2]);
    assert!(kinds.contains(&("PS5", usb(Model::DualSense))));
    assert!(kinds.contains(&("Razer Raiju", usb(Model::DualShock4))));

    drop(hub);
    wait_for("the Xbox controllers to go away", || (ours().count() == 0).then_some(()));
    drop((first, second, ps5, razer));
    all_eight();
}

/// The most there can be: every one is used and tells its battery, and games see four Xbox
/// controllers. A ninth has to wait until there is room.
fn all_eight() {
    let taken: Vec<u32> = (0..4).filter(|&slot| xinput(slot).is_some()).collect();
    let ours = || (0..4).filter(|slot| !taken.contains(slot)).filter_map(|slot| Some((slot, xinput(slot)?)));
    let profile = Profile { left_deadzone: 0, right_deadzone: 0, ..Default::default() };
    let hub = Hub::start(Box::new(profile), || Box::new(NoMouse));
    let mut pads = Vec::new();
    for n in 1..=8usize {
        let mut pad = Raw::plug_in();
        wait_for("the next controller", || {
            pad.send(n as u8);
            let view = hub.view();
            let input = view.pads.iter().find(|p| p.number == n)?.shared.status().input?;
            // Each has another battery: 15%, 25% and so on, without a cable.
            (input.battery?.percent == n as u8 * 10 + 5 && input.l2 == n as u8).then_some(())
        });
        pads.push(pad);
    }
    let view = hub.view();
    let batteries: Vec<_> = view.pads.iter().map(|p| (p.number, p.shared.status().input.unwrap().battery.unwrap().percent)).collect();
    println!("{batteries:?}, xbox {}", ours().count());
    assert_eq!(batteries, (1..=8).map(|n| (n, n as u8 * 10 + 5)).collect::<Vec<_>>());
    let xbox = 4 - taken.len();
    wait_for("the Xbox controllers", || (ours().count() == xbox).then_some(()));
    assert!(view.pads.iter().all(|p| p.shared.used().seen_as == if p.number > 4 { Kind::Ps4 } else { Kind::Xbox }));

    let mut ninth = Raw::plug_in();
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        ninth.send(9);
        pads.iter_mut().zip(1..).for_each(|(pad, n)| pad.send(n));
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(hub.view().pads.len(), 8);
    drop(hub);
    wait_for("all to go away", || (ours().count() == 0).then_some(()));
}

/// A virtual PS4 controller of which everything can be said, also the battery.
struct Raw {
    client: Client,
    number: u32,
}

impl Raw {
    fn plug_in() -> Raw {
        let client = Client::connect().unwrap();
        for number in 1..200u32 {
            // Size, number, PS4 controller, vendor and product.
            let words = [16, number, 2, 0x05C4_054C];
            if request(&client, 0x2A_A004, &words.map(u32::to_le_bytes).concat()) {
                return Raw { client, number };
            }
        }
        panic!("no room for another controller");
    }

    /// With this much on L2, and as many tenths of the battery left.
    fn send(&mut self, level: u8) {
        let mut data = [71, self.number].map(u32::to_le_bytes).concat();
        data.resize(71, 0);
        let report = &mut data[8..];
        report[..5].copy_from_slice(&[128, 128, 128, 128, 8]);
        (report[7], report[29]) = (level, level);
        request(&self.client, 0x2A_A80C, &data);
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        request(&self.client, 0x2A_A008, &[8, self.number].map(u32::to_le_bytes).concat());
    }
}

/// Sends this to the driver and waits until it is done.
fn request(client: &Client, code: u32, data: &[u8]) -> bool {
    let device = client.as_raw_handle() as HANDLE;
    // SAFETY: the data and the structure stay there until the request is over.
    unsafe {
        let mut wait: OVERLAPPED = std::mem::zeroed();
        wait.hEvent = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        let mut len = 0;
        DeviceIoControl(device, code, data.as_ptr().cast(), data.len() as u32, std::ptr::null_mut(), 0, &mut len, &mut wait);
        let ok = GetOverlappedResult(device, &wait, &mut len, 1) != 0;
        CloseHandle(wait.hEvent);
        ok
    }
}

/// A virtual PS4 controller of our own: other programs see its motion and touch and can make it
/// rumble, and we never take it for a real one. Works while a real controller is connected.
#[test]
#[ignore = "needs the ViGEmBus driver"]
fn a_virtual_ps4_controller_works_and_is_not_taken_for_a_real_one() {
    let mut api = hidapi::HidApi::new().unwrap();
    let is_ps4 = |d: &hidapi::DeviceInfo| (d.vendor_id(), d.product_id()) == (0x054C, 0x05C4) && d.usage() == 5;
    let paths = |api: &hidapi::HidApi| api.device_list().filter(|d| is_ps4(d)).map(|d| d.path().to_owned()).collect::<Vec<_>>();
    accept_virtual();
    let before = device::controllers(&api).len();
    let others = paths(&api);

    let mut pad = VigemPad::plug_in(Kind::Xbox).unwrap();
    pad.become_kind(Kind::Ps4).unwrap();
    let path = wait_for("the PS4 controller", || {
        api.refresh_devices().ok()?;
        paths(&api).into_iter().find(|p| !others.contains(p))
    });
    assert_eq!(device::controllers(&api).len(), before, "our own output must not be input");

    let touch = [Some(Touch { id: 3, x: 700, y: 500 }), None];
    let motion = Motion { gyro: [100, -200, 300], accel: [-400, 8192, 600], touch, touch_click: false };
    let state = XboxState { left_x: 2600, left_y: -2600, left_trigger: 9, ..Default::default() };
    let device = api.open_path(&path).unwrap();
    let mut buffer = [0; 64];
    let got = wait_for("its report", || {
        pad.send(&state, &motion).unwrap();
        let len = device.read_timeout(&mut buffer, 100).unwrap();
        let s = parse(Model::DualShock4, Connection::Usb, &buffer[..len]).ok()?;
        (s.l2 == 9).then_some(s)
    });
    assert_eq!((got.gyro, got.accel, got.touch), (motion.gyro, motion.accel, Some(touch)));
    assert_eq!((got.left_x, got.left_y, got.right_x), (138, 138, 128));

    let rumble = |strong: u8, weak: u8| {
        let mut report = [0; 32];
        (report[0], report[1], report[4], report[5]) = (5, 0xFF, weak, strong);
        device.write(&report).unwrap();
    };
    // Again and again, because the first one can come before anyone listens.
    wait_for("rumble", || {
        rumble(180, 90);
        (pad.rumble() == (180, 90)).then_some(())
    });
    // However fast they come, the last one counts: it must not go on rumbling.
    for round in 0..30 {
        (1..=20).rev().for_each(|i| rumble(i * 10, i));
        rumble(0, round);
        wait_for("the last one", || (pad.rumble() == (0, round)).then_some(()));
    }
    // Back again, without anything left behind.
    pad.become_kind(Kind::Xbox).unwrap();
    wait_for("it to go away", || {
        api.refresh_devices().ok()?;
        (paths(&api) == others).then_some(())
    });
}

/// How long a change on the PS4 side takes until a game sees it, on a quiet computer and while
/// every processor core is busy. Works while a real controller is connected over Bluetooth.
#[test]
#[ignore = "needs the ViGEmBus driver"]
fn delay_is_short() {
    accept_virtual();
    let taken: Vec<u32> = (0..4).filter(|&slot| xinput(slot).is_some()).collect();
    let mut api = hidapi::HidApi::new().unwrap();
    let others: Vec<_> = device::controllers(&api).iter().map(|f| f.info.path().to_owned()).collect();
    let mut ps4 = plug_in(0x054C, 0x05C4);
    wait_for("the PS4 controller to start", || ps4.update(&report(5)).ok());
    let mut controller = wait_for("the PS4 controller", || {
        api.refresh_devices().ok()?;
        let found = device::controllers(&api).into_iter().find(|f| !others.iter().any(|o| o.as_c_str() == f.info.path()))?;
        Controller::open(&api, &found).ok()
    });
    let shared = Shared::new(Profile { left_deadzone: 0, right_deadzone: 0, ..Default::default() });
    let busy = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            priority::raise_this_thread();
            let mut pad = VigemPad::plug_in(Kind::Xbox).unwrap();
            bridge::pump(&mut controller, &mut pad, &mut NoMouse, &shared).unwrap();
        });
        for _ in 0..thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if !busy.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(5));
                    }
                }
            });
        }
        let slot = wait_for("the Xbox controller", || (0..4).find(|s| !taken.contains(s) && xinput(*s).is_some()));
        let mut slowest = [0.0; 2];
        for loaded in [false, true] {
            busy.store(loaded, Ordering::Relaxed);
            thread::sleep(Duration::from_millis(200));
            let mut times: Vec<f64> = (0..1500u16)
                .map(|i| {
                    let value = 5 + (i % 20) as u8;
                    let sent = Instant::now();
                    ps4.update(&report(value)).unwrap();
                    while xinput(slot).map(|g| g.bLeftTrigger) != Some(value) {
                        assert!(sent.elapsed() < Duration::from_secs(2), "{value} never arrived");
                        std::hint::spin_loop();
                    }
                    let took = sent.elapsed().as_secs_f64() * 1000.0;
                    thread::sleep(Duration::from_millis(2));
                    took
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let share = |s: f64| times[(times.len() as f64 * s) as usize];
            println!("busy {loaded}: half within {:.2} ms, 99% within {:.2}, slowest {:.2}", share(0.5), share(0.99), times[times.len() - 1]);
            slowest[usize::from(loaded)] = share(0.99);
        }
        done.store(true, Ordering::Relaxed);
        shared.stop();
        assert!(slowest[0] < 5.0 && slowest[1] < 20.0, "{slowest:?}");
    });
}
