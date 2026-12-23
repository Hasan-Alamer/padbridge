use hidapi::HidApi;
use padbridge::bridge::{Shared, Source};
use padbridge::device::{self, Controller};
use padbridge::hub::{Hub, Pad};
use padbridge::instance::Instance;
use padbridge::mouse::WindowsMouse;
use padbridge::smooth::SmoothMouse;
use padbridge::profile::{Profile, Store};
use padbridge::report::{Battery, Connection, State, GYRO_PER_DEGREE};
use std::path::Path;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{BOOL, TRUE};
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};

const USAGE: &str = "\
Use a PS4, PS5 or Switch Pro controller as an Xbox 360 or PS4 controller.

Usage: padbridge <command>

  list            Show connected controllers
  monitor         Print what the controller sends
  run [profile]   Create a virtual controller for each controller and
                  forward input to it. The profile is the name of a saved
                  one, or a .toml file.

Press Ctrl+C to stop monitor or run.";

static SHARED: OnceLock<Shared> = OnceLock::new();

/// The virtual controller could stay plugged in if the process is killed, so ask the main
/// thread to finish and unplug it instead.
unsafe extern "system" fn on_console_event(event: u32) -> BOOL {
    if let Some(shared) = SHARED.get() {
        shared.stop();
    }
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // Closing the window ends the process as soon as this returns.
        thread::sleep(Duration::from_secs(4));
    }
    TRUE
}

/// Creates the shared state and lets Ctrl+C stop it.
fn stoppable() -> Result<&'static Shared, String> {
    let shared = SHARED.get_or_init(Shared::default);
    // SAFETY: the handler only sets an atomic and sleeps.
    if unsafe { SetConsoleCtrlHandler(Some(on_console_event), TRUE) } == 0 {
        return Err("cannot handle Ctrl+C".into());
    }
    Ok(shared)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["list"] => list(),
        ["monitor"] => monitor(),
        ["run"] => run(None),
        ["run", profile] => run(Some(profile)),
        [] | ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn list() -> Result<(), String> {
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let found = device::controllers(&api);
    for f in &found {
        println!("{}", describe(f.name, f.connection));
    }
    if found.is_empty() {
        println!("No controller found.");
    }
    Ok(())
}

fn describe(name: &str, connection: Connection) -> String {
    format!("{name} controller ({})", if connection == Connection::Usb { "USB" } else { "Bluetooth" })
}

fn run(profile: Option<&str>) -> Result<(), String> {
    let profile = match profile {
        None => Profile::default(),
        Some(file) if file.ends_with(".toml") => Profile::load(Path::new(file))?,
        Some(name) => Store::open_default()?.load(name)?,
    };
    // Two bridges would give games two controllers.
    let _instance = Instance::acquire().ok_or("padbridge is already running")?;
    let shared = stoppable()?;
    let hub = Hub::start(Box::new(profile), || Box::new(SmoothMouse::new(WindowsMouse)));
    println!("Waiting for controllers. Press Ctrl+C to stop.");
    let mut before = Vec::new();
    let mut blocked = false;
    while !shared.stopping() {
        let view = hub.view();
        if let Some(e) = view.error {
            return Err(e);
        }
        if view.blocked && !blocked {
            println!("Cannot open a controller. Another program such as DS4Windows may be using it.");
        }
        blocked = view.blocked;
        let connected = |p: &Pad| Some((p.number, describe(p.name, p.shared.status().controller?.1)));
        let now: Vec<_> = view.pads.iter().filter_map(connected).collect();
        for (number, name) in now.iter().filter(|p| !before.contains(*p)) {
            println!("Connected {number}: {name}");
        }
        for (number, name) in before.iter().filter(|p| !now.contains(p)) {
            println!("Disconnected {number}: {name}");
        }
        before = now;
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn monitor() -> Result<(), String> {
    let shared = stoppable()?;
    let mut api = HidApi::new().map_err(|e| e.to_string())?;
    println!("Waiting for a controller...");
    while !shared.stopping() {
        api.refresh_devices().map_err(|e| e.to_string())?;
        let mut open = device::controllers(&api).into_iter().filter_map(|f| Controller::open(&api, &f).ok());
        let Some(mut controller) = open.next() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        println!("Connected: {}", describe(controller.name, controller.connection));
        let mut printer = Printer::default();
        while !shared.stopping() {
            match controller.read(Duration::from_millis(100)) {
                Ok(Some(state)) => printer.show(&state),
                Ok(None) => {}
                Err(_) => {
                    println!("Disconnected.");
                    break;
                }
            }
        }
    }
    Ok(())
}

/// Prints input when it changes noticeably.
#[derive(Default)]
struct Printer {
    controls: Option<State>,
    battery: Option<Battery>,
    touch: Option<(u16, u16)>,
    slow: Option<Instant>,
}

impl Printer {
    fn show(&mut self, s: &State) {
        if self.controls.map_or(true, |old| controls_changed(&old, s)) {
            println!(
                "L({:3},{:3}) R({:3},{:3}) L2 {:3} R2 {:3}  {}",
                s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2, s.buttons.names().join(" + ")
            );
            self.controls = Some(*s);
        }
        if s.battery != self.battery {
            if let Some(b) = s.battery {
                println!("Battery {}%{}", b.percent, if b.charging { ", charging" } else { "" });
            }
            self.battery = s.battery;
        }
        // Touch and motion change all the time, so show only a few per second.
        if self.slow.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return;
        }
        let touch = s.touch.and_then(|t| t[0]).map(|t| (t.x, t.y));
        let [pitch, yaw, roll] = s.gyro.map(|g| (f32::from(g) / GYRO_PER_DEGREE) as i32);
        let turning = [pitch, yaw, roll].iter().any(|v| v.abs() >= 60);
        if touch != self.touch {
            if let Some((x, y)) = touch {
                println!("Touch x {x:4} y {y:4}");
            }
            self.touch = touch;
            self.slow = Some(Instant::now());
        }
        if turning {
            println!("Turning: pitch {pitch:5} yaw {yaw:5} roll {roll:5} degrees/s");
            self.slow = Some(Instant::now());
        }
    }
}

/// True if something changed by more than the sticks' normal jitter.
fn controls_changed(old: &State, new: &State) -> bool {
    let analog = |s: &State| [s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2];
    old.buttons != new.buttons || analog(old).iter().zip(analog(new)).any(|(a, b)| a.abs_diff(b) > 3)
}
