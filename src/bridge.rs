//! Moves input from a controller to the virtual pad, and rumble back.

use crate::macros::{self, Recording};
use crate::mapping::{Frame, Mapper, Motion, XboxState};
use crate::motion::Server;
use crate::mouse::{self, Mouse};
use crate::open;
use crate::output::Output;
use crate::power::ScreenAwake;
use crate::profile::{Feel, Kind, Profile, Target, When};
use crate::report::{Battery, Button, Buttons, Clock, Connection, Model, State};
use crate::sticks::{self, Calibration};
use crate::tilt;
use crate::virtual_pad::VirtualPad;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// A connected controller reports at least a hundred times a second, so this long without
/// a usable report means the last one can no longer be trusted.
const STALE: Duration = Duration::from_millis(500);
/// Upper bound for how long a stop request can go unnoticed.
const POLL: Duration = Duration::from_millis(100);
/// Shortest time between two output reports, so rumble cannot flood a Bluetooth link.
const OUTPUT_INTERVAL: Duration = Duration::from_millis(10);
/// The controller stops rumbling by itself unless it is told again.
const RUMBLE_REFRESH: Duration = Duration::from_secs(1);
/// A failed write can block for a second, so do not try again right away.
const OUTPUT_RETRY: Duration = Duration::from_secs(5);
/// How long to keep trying to release all buttons at the end.
const RELEASE_TIMEOUT: Duration = Duration::from_millis(500);
const RUMBLE_TEST: Duration = Duration::from_millis(600);
/// The battery is nearly empty at this percentage.
pub const LOW_BATTERY: u8 = 10;
const BLINK: Duration = Duration::from_millis(600);
const RED: [u8; 3] = [160, 0, 0];
/// How long the light shows the battery when a button asks for that.
const SHOW_BATTERY: Duration = Duration::from_secs(3);
/// One time brighter and darker while charging.
const BREATH: f32 = 4.0;

/// Whether PS and the touchpad, pressed together, turn a controller off.
pub static PS_TOUCH_OFF: AtomicBool = AtomicBool::new(true);

/// XInput, and so every game that only knows Xbox controllers, knows this many.
pub const XBOX_MOST: usize = 4;

/// A physical controller.
pub trait Source {
    /// `Ok(None)` means nothing usable arrived in time; `Err` means the controller is gone.
    fn read(&mut self, timeout: Duration) -> Result<Option<State>, String>;
    fn write(&mut self, output: &Output) -> Result<(), String>;
    /// Turns the controller off, if it is one that can be.
    fn turn_off(&mut self) {}
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub controller: Option<(Model, Connection)>,
    /// Last input; `None` while there is none.
    pub input: Option<State>,
    /// Input has been arriving with noticeable gaps for some seconds.
    pub weak_signal: bool,
    /// Milliseconds from one report to the next, on average; 0 while unknown.
    pub interval: f32,
}

/// A gap this long between two reports can be felt in a game. Normal is 1 to 10 ms.
const GAP: Duration = Duration::from_millis(40);
/// How many seconds in a row must be bad, or good, before the verdict changes.
const GAP_SECONDS: u32 = 3;

/// Judges the connection by the gaps between reports.
struct Signal {
    weak: bool,
    second_ends: Instant,
    gap_seen: bool,
    /// Seconds in a row that contradict `weak`.
    against: u32,
    /// Reports in this second, and the time between them in the last one.
    count: u32,
    interval: f32,
}

impl Signal {
    fn new(now: Instant) -> Signal {
        Signal { weak: false, second_ends: now + Duration::from_secs(1), gap_seen: false, against: 0, count: 0, interval: 0.0 }
    }

    /// `waited` is the time since the report before.
    fn report(&mut self, now: Instant, waited: Duration) -> bool {
        self.gap_seen |= waited >= GAP;
        self.count += 1;
        if now >= self.second_ends {
            self.against = if self.gap_seen != self.weak { self.against + 1 } else { 0 };
            if self.against >= GAP_SECONDS {
                self.weak = !self.weak;
                self.against = 0;
            }
            self.gap_seen = false;
            self.interval = 1000.0 / self.count as f32;
            self.count = 0;
            self.second_ends = now + Duration::from_secs(1);
        }
        self.weak
    }
}

/// Finds out how much time a report is about.
#[derive(Default)]
struct Timer {
    last: Option<Clock>,
    /// By the clock of the controller, and by ours, since they were last compared.
    sums: (f32, f32),
    /// The clock of the controller goes right. Some copies only send zeros.
    good: bool,
}

impl Timer {
    /// `waited` is the time since the report before, in seconds.
    fn report(&mut self, waited: f32, clock: Option<Clock>) -> Option<f32> {
        let own = clock.zip(self.last).map(|(now, last)| now.seconds_since(last));
        self.last = clock;
        if waited > 0.25 {
            // It may have begun again in between.
            self.sums = (0.0, 0.0);
            return None;
        }
        self.sums.0 += own.unwrap_or(0.0);
        self.sums.1 += waited;
        if self.sums.1 >= 2.0 {
            self.good = (0.85..1.15).contains(&(self.sums.0 / self.sums.1));
            self.sums = (0.0, 0.0);
        }
        own.filter(|own| self.good && (0.0005..0.12).contains(own))
    }
}

/// Notices when nobody uses the controller.
struct Idle {
    since: Instant,
    /// Where the sticks and triggers were when they last moved.
    last: [u8; 6],
}

impl Idle {
    /// Sticks and triggers that change by less than this are only trembling.
    const MOVED: u8 = 12;

    fn new(now: Instant) -> Idle {
        Idle { since: now, last: [0; 6] }
    }

    fn report(&mut self, now: Instant, s: &State) {
        let at = [s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2];
        let moved = at.iter().zip(self.last).any(|(a, b)| a.abs_diff(b) >= Idle::MOVED);
        let touched = s.touch.is_some_and(|fingers| fingers.iter().any(Option::is_some));
        if moved {
            self.last = at;
        }
        if moved || touched || s.buttons != Buttons::NONE {
            self.since = now;
        }
    }

    fn over(&self, now: Instant, minutes: u8) -> bool {
        minutes > 0 && now - self.since >= Duration::from_secs(60 * u64::from(minutes))
    }
}

/// Decides when a controller leaves Bluetooth by itself.
#[derive(Default)]
struct Leaving {
    together: bool,
    charging: bool,
}

impl Leaving {
    /// Says so once each time.
    fn report(&mut self, state: &mut State, quick_charge: bool) -> bool {
        let keys = [Button::Ps, Button::Touchpad];
        let together = PS_TOUCH_OFF.load(Ordering::Relaxed) && keys.iter().all(|b| state.buttons.contains(*b));
        if together {
            // The game does not need to know.
            keys.iter().for_each(|b| state.buttons.remove(*b));
        }
        let charging = quick_charge && state.battery.is_some_and(|b| b.charging);
        let began = together && !self.together || charging && !self.charging;
        (self.together, self.charging) = (together, charging);
        began
    }
}

/// Something the window does with the controller. Meanwhile games get nothing from it.
#[derive(Clone, Debug)]
pub enum Exam {
    Sticks(Box<sticks::Test>),
    Macro(Recording),
    /// All buttons that were pressed since it began.
    Buttons(Buttons),
    /// How the controller is tilted.
    Motion(tilt::Test),
}

/// Without a window that looks at it, an exam ends, so that the controller is not dead in games.
const FORGOTTEN: Duration = Duration::from_secs(2);

/// Tells emulators about the controller.
pub struct Teller {
    pub server: Arc<Server>,
    pub id: String,
}

/// Connects a running bridge with whoever controls it.
#[derive(Default)]
pub struct Shared {
    stop: AtomicBool,
    /// The number of the mode, counted from 1, and its settings.
    profile: Mutex<(usize, Profile)>,
    /// Goes up with every profile change.
    profile_version: AtomicU32,
    status: Mutex<Status>,
    test_rumble: AtomicBool,
    turn_off: AtomicBool,
    next_mode: AtomicBool,
    calibration: Mutex<Option<Calibration>>,
    /// With the time the window looked at it last.
    exam: Mutex<Option<(Exam, Instant)>>,
    /// The last changed button that did its job, and when.
    worked: Mutex<Option<(When, Button, Instant)>>,
    pub teller: OnceLock<Teller>,
    /// Counts from 1; 0 while there is none.
    number: AtomicUsize,
    /// Games see nothing for a moment.
    away: AtomicBool,
}

/// The data is plain values, so it is still fine after a panic elsewhere.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn new(profile: Profile) -> Shared {
        Shared { profile: Mutex::new((1, profile)), ..Default::default() }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Changes the settings of the current mode.
    pub fn set_profile(&self, profile: Profile) {
        lock(&self.profile).1 = profile;
        self.profile_version.fetch_add(1, Ordering::Release);
    }

    pub fn set_mode(&self, mode: usize, profile: Profile) {
        *lock(&self.profile) = (mode, profile);
        self.profile_version.fetch_add(1, Ordering::Release);
    }

    pub fn profile(&self) -> Profile {
        lock(&self.profile).1.clone()
    }

    pub fn mode(&self) -> usize {
        lock(&self.profile).0
    }

    /// The settings as far as they are possible now.
    pub fn used(&self) -> Profile {
        let mut profile = self.profile();
        let number = self.number.load(Ordering::Relaxed);
        profile.seen_as = match profile.seen_as {
            _ if self.away.load(Ordering::Relaxed) => Kind::None,
            // As Xbox controllers no game would find these.
            Kind::Xbox if number > XBOX_MOST => Kind::Ps4,
            kind => kind,
        };
        profile
    }

    pub fn set_number(&self, number: usize) {
        self.number.store(number, Ordering::Relaxed);
        self.profile_version.fetch_add(1, Ordering::Release);
    }

    fn slot(&self) -> usize {
        self.number.load(Ordering::Relaxed).saturating_sub(1)
    }

    /// Takes the controller away from games, or gives it back.
    pub fn set_away(&self, away: bool) {
        self.away.store(away, Ordering::Relaxed);
        self.profile_version.fetch_add(1, Ordering::Release);
    }

    pub fn set_status(&self, status: Status) {
        *lock(&self.status) = status;
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Makes the controller rumble for a moment.
    pub fn test_rumble(&self) {
        self.test_rumble.store(true, Ordering::Relaxed);
    }

    pub fn turn_off(&self) {
        self.turn_off.store(true, Ordering::Relaxed);
    }

    pub fn calibration(&self) -> Option<Calibration> {
        lock(&self.calibration).clone()
    }

    /// Corrects the sticks from now on, or no longer.
    pub fn set_calibration(&self, calibration: Option<Calibration>) {
        *lock(&self.calibration) = calibration;
    }

    pub fn begin_exam(&self, exam: Exam) {
        *lock(&self.exam) = Some((exam, Instant::now()));
    }

    /// The last changed button that did its job, and when.
    pub fn worked(&self) -> Option<(When, Button, Instant)> {
        *lock(&self.worked)
    }

    /// How the exam is going. It must be asked for again and again to go on.
    pub fn exam(&self) -> Option<Exam> {
        let mut exam = lock(&self.exam);
        let (exam, looked) = exam.as_mut()?;
        *looked = Instant::now();
        Some(exam.clone())
    }

    pub fn end_exam(&self) -> Option<Exam> {
        lock(&self.exam).take().map(|(exam, _)| exam)
    }

    /// The way it is held now is straight.
    pub fn straighten(&self) {
        if let Some((Exam::Motion(test), _)) = &mut *lock(&self.exam) {
            test.straighten();
        }
    }

    /// Adds the keyboard keys that are held to a macro.
    pub fn record_keys(&self, targets: &[Target]) {
        if let Some((Exam::Macro(recording), _)) = &mut *lock(&self.exam) {
            recording.hold(Instant::now(), macros::From::Keyboard, targets);
        }
    }

    /// Shows the exam what the controller does. Returns false if there is none.
    fn examine(&self, now: Instant, state: &State, seconds: f32, profile: &Profile) -> bool {
        let mut exam = lock(&self.exam);
        if exam.as_ref().is_some_and(|(_, looked)| now.saturating_duration_since(*looked) > FORGOTTEN) {
            *exam = None;
        }
        match &mut *exam {
            None => return false,
            Some((Exam::Sticks(test), _)) => test.report(state, seconds),
            Some((Exam::Macro(recording), _)) => {
                let pressed = Button::ALL.iter().filter(|b| state.buttons.contains(**b));
                let targets: Vec<Target> = pressed.map(|b| profile.target(*b)).collect();
                recording.hold(now, macros::From::Controller, &targets);
            }
            Some((Exam::Buttons(all), _)) => *all = all.union(state.buttons),
            Some((Exam::Motion(test), _)) => test.report(state, seconds),
        }
        true
    }

    pub fn press_next_mode(&self) {
        self.next_mode.store(true, Ordering::Relaxed);
    }

    /// Whether the button for the next mode was pressed since this was last asked.
    pub fn take_next_mode(&self) -> bool {
        self.next_mode.swap(false, Ordering::Relaxed)
    }
}

/// Why `pump` returned without a pad failure.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Stopped,
    Disconnected(String),
}

/// Goes through all colours in eight seconds. Ten steps a second are enough for the eye, and
/// leave the connection to the buttons.
pub fn rainbow(millis: u128) -> [u8; 3] {
    let place = (millis / 100 % 80) as f32 / 80.0;
    [0.0, 1.0 / 3.0, 2.0 / 3.0].map(|at| {
        let away = (place - at + 0.5).rem_euclid(1.0) - 0.5;
        ((2.0 - 6.0 * away.abs()).clamp(0.0, 1.0) * 140.0) as u8
    })
}

/// Green when full and red when empty, over yellow.
pub fn battery_color(percent: u8) -> [u8; 3] {
    let full = u32::from(percent.min(100));
    [(100 - full) * 2, full * 2, 0].map(|c| (c.min(100) * 14 / 10) as u8)
}

/// The colour now, darker and brighter again. Only ten steps a second, like the rainbow.
fn breath(color: [u8; 3], millis: u128) -> [u8; 3] {
    let place = (millis / 100) as f32 / 10.0 / BREATH * std::f32::consts::TAU;
    let share = 0.55 + 0.45 * place.cos();
    color.map(|c| (f32::from(c) * share) as u8)
}

/// Decides when the controller needs a new output report.
struct Outputs {
    sent: Option<Output>,
    not_before: Instant,
    sent_at: Instant,
    test_until: Option<Instant>,
    began: Instant,
    battery: Option<Battery>,
    /// The light shows the battery until then.
    show_until: Option<Instant>,
    /// The light and the shaking that belong to a held button.
    held: (Option<[u8; 3]>, u8),
}

impl Outputs {
    fn new() -> Outputs {
        let now = Instant::now();
        Outputs { sent: None, not_before: now, sent_at: now, test_until: None, began: now, battery: None, show_until: None, held: (None, 0) }
    }

    fn update(&mut self, source: &mut dyn Source, pad: &dyn VirtualPad, profile: &Profile, shared: &Shared) {
        let now = Instant::now();
        if shared.test_rumble.swap(false, Ordering::Relaxed) {
            self.test_until = Some(now + RUMBLE_TEST);
        }
        let (strong, weak) = match self.test_until {
            Some(until) if now < until => (255, 255),
            _ => pad.rumble(),
        };
        let scale = |motor: u8| (u32::from(motor) * u32::from(profile.rumble.min(100)) / 100) as u8;
        let shake = (u32::from(self.held.1) * 255 / 100) as u8;
        let color = self.held.0.unwrap_or_else(|| self.color(now, profile));
        let wanted = Output { strong: scale(strong).max(shake), weak: scale(weak).max(shake), color, feel: profile.trigger_feel };
        let rumbling = wanted.strong > 0 || wanted.weak > 0;
        let refresh = rumbling && now >= self.sent_at + RUMBLE_REFRESH;
        if now < self.not_before || (self.sent == Some(wanted) && !refresh) {
            return;
        }
        let pause = match source.write(&wanted) {
            Ok(()) => {
                self.sent = Some(wanted);
                self.sent_at = now;
                OUTPUT_INTERVAL
            }
            // Input still works, so this is not worth ending the connection for.
            Err(_) => OUTPUT_RETRY,
        };
        self.not_before = Instant::now() + pause;
    }

    /// The chosen colour, in turns with red while the battery is nearly empty.
    fn color(&self, now: Instant, profile: &Profile) -> [u8; 3] {
        let low = self.battery.is_some_and(|b| b.percent <= LOW_BATTERY && !b.charging);
        let turn = (now - self.began).as_millis() / BLINK.as_millis() % 2 == 0;
        let millis = (now - self.began).as_millis();
        if let (Some(battery), Some(_)) = (self.battery, self.show_until.filter(|until| now < *until)) {
            return battery_color(battery.percent);
        }
        let color = match self.battery {
            Some(battery) if profile.battery_light => battery_color(battery.percent),
            _ if profile.rainbow => rainbow(millis),
            _ => profile.lightbar,
        };
        match color {
            [0, 0, 0] => color,
            _ if low && profile.low_battery_blink => if turn { RED } else { [0, 0, 0] },
            _ if profile.breathe && self.battery.is_some_and(|b| b.charging) => breath(color, millis),
            _ => color,
        }
    }

    /// Turns the motors off if they may be running.
    fn finish(&self, source: &mut dyn Source) {
        if let Some(Output { color, strong, weak, feel }) = self.sent {
            if strong > 0 || weak > 0 || feel != Feel::Off {
                let _ = source.write(&Output { color, ..Default::default() });
            }
        }
    }
}

/// Forwards input until the controller disconnects or a stop is requested. All buttons are
/// released at the end. `Err` means the virtual pad failed.
pub fn pump(
    source: &mut dyn Source,
    pad: &mut dyn VirtualPad,
    mouse: &mut dyn Mouse,
    shared: &Shared,
) -> Result<End, String> {
    let mut sent = Frame::default();
    let result = forward(source, pad, mouse, shared, &mut sent);
    // Also when the pad failed: a held mouse button would outlive this program.
    mouse::send(mouse, &sent, &Frame::default());
    lock(&shared.status).input = None;
    if let Some(t) = shared.teller.get() {
        t.server.gone(shared.slot());
    }
    let end = result?;
    let deadline = Instant::now() + RELEASE_TIMEOUT;
    while !pad.send(&XboxState::default(), &Motion::default())? && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    Ok(end)
}

fn forward(
    source: &mut dyn Source,
    pad: &mut dyn VirtualPad,
    mouse: &mut dyn Mouse,
    shared: &Shared,
    sent: &mut Frame,
) -> Result<End, String> {
    let mut version = shared.profile_version.load(Ordering::Acquire);
    let mut mapper = Mapper::new(shared.used());
    let mut slot = shared.slot();
    pad.become_kind(mapper.profile().seen_as)?;
    let mut outputs = Outputs::new();
    let mut last_input = Instant::now();
    let mut signal = Signal::new(last_input);
    let mut weak = false;
    let mut timer = Timer::default();
    let mut idle = Idle::new(last_input);
    let mut screen = ScreenAwake::default();
    let mut leaving = Leaving::default();
    // Only a request from now on counts.
    shared.turn_off.store(false, Ordering::Relaxed);
    // What the pad has accepted last.
    let mut delivered = None;
    loop {
        let wanted = (sent.xbox, sent.motion);
        if delivered != Some(wanted) && pad.send(&wanted.0, &wanted.1)? {
            delivered = Some(wanted);
        }
        if shared.stopping() {
            outputs.finish(source);
            return Ok(End::Stopped);
        }
        let latest = shared.profile_version.load(Ordering::Acquire);
        if latest != version {
            version = latest;
            let kind = mapper.profile().seen_as;
            mapper = Mapper::new(shared.used());
            let before = std::mem::replace(&mut slot, shared.slot());
            if let Some(t) = shared.teller.get().filter(|_| slot != before) {
                t.server.gone(before);
            }
            if mapper.profile().seen_as != kind {
                pad.become_kind(mapper.profile().seen_as)?;
                delivered = None;
            }
        }
        outputs.update(source, pad, mapper.profile(), shared);

        let mut input = match source.read(POLL) {
            Ok(input) => input,
            Err(reason) => return Ok(End::Disconnected(reason)),
        };
        let frame = match &mut input {
            Some(state) => {
                // After a gap the speed in between is unknown, so do not count all of it.
                let now = Instant::now();
                let waited = (now - last_input).as_secs_f32();
                let own = timer.report(waited, state.clock);
                let seconds = own.unwrap_or(waited.min(0.05));
                mouse.report(waited, own);
                weak = signal.report(now, now - last_input);
                last_input = now;
                idle.report(now, state);
                outputs.battery = state.battery.or(outputs.battery);
                // The exam wants to see the sticks as they are.
                let connection = lock(&shared.status).controller.map_or(Connection::Usb, |(_, c)| c);
                let leave = connection == Connection::Bluetooth && leaving.report(state, mapper.profile().quick_charge);
                let examined = shared.examine(now, state, seconds, mapper.profile());
                if let Some(calibration) = &*lock(&shared.calibration) {
                    calibration.fix(state);
                }
                if let Some(t) = shared.teller.get() {
                    t.server.report(slot, &t.id, connection, state, seconds);
                }
                if shared.turn_off.swap(false, Ordering::Relaxed) || leave && !examined || idle.over(now, mapper.profile().idle_off) {
                    // By cable nothing happens, so do not ask again all the time.
                    idle.since = now;
                    outputs.finish(source);
                    source.turn_off();
                }
                let frame = mapper.apply(state, seconds);
                if let Some((when, button)) = mapper.take_worked() {
                    *lock(&shared.worked) = Some((when, button, now));
                }
                if examined { Frame::default() } else { frame }
            }
            None if last_input.elapsed() >= STALE => Frame::default(),
            None => continue,
        };
        let mut status = lock(&shared.status);
        status.input = input;
        status.weak_signal = weak;
        status.interval = signal.interval;
        drop(status);
        if frame.next_mode && !sent.next_mode {
            shared.press_next_mode();
        }
        if frame.battery && !sent.battery {
            outputs.show_until = Some(Instant::now() + SHOW_BATTERY);
        }
        if let Some((when, button)) = frame.open.filter(|_| frame.open != sent.open) {
            let path = mapper.profile().action(when, button).program.to_string();
            // Opening can take a while, and the controller must go on.
            thread::spawn(move || open::open(&path));
        }
        if frame.turn_off && !sent.turn_off {
            shared.turn_off();
        }
        outputs.held = (frame.light, frame.shake);
        screen.used(Instant::now(), &frame.xbox);
        mouse::send(mouse, sent, &frame);
        *sent = frame;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    const A: u16 = 0x1000;
    /// Marks a keyboard key in the log.
    const KEY: u32 = u32::MAX;

    type Step = Box<dyn FnMut(&Shared) -> Option<State>>;

    /// Plays the steps, then reports a disconnect.
    struct Script<'a> {
        steps: VecDeque<Step>,
        shared: &'a Shared,
        outputs: Vec<Output>,
        write_fails: bool,
        turned_off: u32,
    }

    impl Source for Script<'_> {
        fn read(&mut self, _: Duration) -> Result<Option<State>, String> {
            let mut step = self.steps.pop_front().ok_or("unplugged")?;
            Ok(step(self.shared))
        }

        fn write(&mut self, output: &Output) -> Result<(), String> {
            self.outputs.push(*output);
            if self.write_fails { Err("no".into()) } else { Ok(()) }
        }

        fn turn_off(&mut self) {
            self.turned_off += 1;
        }
    }

    #[derive(Default)]
    struct Recorder {
        sent: Vec<u16>,
        mouse: Vec<(i32, i32, u32)>,
        fail_at: Option<usize>,
        /// How many more times to refuse updates once a button is pressed.
        busy: u32,
        rumble: (u8, u8),
        kinds: Vec<Kind>,
    }

    impl VirtualPad for Recorder {
        fn send(&mut self, state: &XboxState, _: &Motion) -> Result<bool, String> {
            if self.busy > 0 && !self.sent.is_empty() {
                self.busy -= 1;
                return Ok(false);
            }
            if self.fail_at == Some(self.sent.len()) {
                return Err("pad failed".into());
            }
            self.sent.push(state.buttons);
            Ok(true)
        }

        fn rumble(&self) -> (u8, u8) {
            self.rumble
        }

        fn become_kind(&mut self, kind: Kind) -> Result<(), String> {
            self.kinds.push(kind);
            Ok(())
        }
    }

    #[derive(Default)]
    struct MouseLog(Vec<(i32, i32, u32)>);

    impl Mouse for MouseLog {
        fn event(&mut self, dx: i32, dy: i32, flags: u32) {
            self.0.push((dx, dy, flags));
        }

        fn wheel(&mut self, amount: i32) {
            self.0.push((amount, 0, MOUSEEVENTF_WHEEL));
        }

        fn key(&mut self, code: u16, down: bool) {
            self.0.push((i32::from(code), i32::from(down), KEY));
        }
    }

    fn cross() -> Step {
        let mut state = State { left_x: 128, left_y: 128, right_x: 128, right_y: 128, ..Default::default() };
        state.buttons.insert(Button::Cross);
        Box::new(move |_| Some(state))
    }

    fn silence(time: Duration) -> Step {
        Box::new(move |_| {
            thread::sleep(time);
            None
        })
    }

    fn play(steps: Vec<Step>, pad: &mut Recorder, shared: &Shared) -> (Result<End, String>, Vec<Output>) {
        let mut script = Script { steps: steps.into(), shared, outputs: vec![], write_fails: false, turned_off: 0 };
        let mut mouse = MouseLog::default();
        let end = pump(&mut script, pad, &mut mouse, shared);
        pad.mouse = mouse.0;
        (end, script.outputs)
    }

    #[test]
    fn releases_buttons_on_disconnect_and_skips_repeats() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let (end, _) = play(vec![cross(), cross()], &mut pad, &shared);
        assert_eq!(end, Ok(End::Disconnected("unplugged".into())));
        assert_eq!(pad.sent, [0, A, 0]);
        assert!(shared.status().input.is_none());
    }

    #[test]
    fn short_silence_keeps_buttons_but_long_silence_releases_them() {
        let mut pad = Recorder::default();
        let steps = vec![cross(), silence(Duration::ZERO), cross(), silence(STALE), cross()];
        play(steps, &mut pad, &Shared::default()).0.unwrap();
        assert_eq!(pad.sent, [0, A, 0, A, 0]);
    }

    #[test]
    fn refused_updates_are_sent_again_even_without_new_input() {
        let mut pad = Recorder { busy: 2, ..Default::default() };
        let nothing = || silence(Duration::ZERO);
        let steps = vec![cross(), nothing(), nothing(), nothing()];
        play(steps, &mut pad, &Shared::default()).0.unwrap();
        assert_eq!(pad.sent, [0, A, 0]);

        // The release at the end is repeated too.
        let mut pad = Recorder { busy: 5, ..Default::default() };
        play(vec![cross()], &mut pad, &Shared::default()).0.unwrap();
        assert_eq!(pad.sent, [0, 0]);
    }

    #[test]
    fn signal_is_weak_only_after_several_bad_seconds() {
        let start = Instant::now();
        let mut signal = Signal::new(start);
        let mut second = |n: u64, gap: u64| {
            signal.report(start + Duration::from_millis(n * 1000 - 500), Duration::from_millis(gap));
            signal.report(start + Duration::from_secs(n), Duration::from_millis(4))
        };
        let seen: Vec<bool> = [(1, 90), (2, 4), (3, 90), (4, 90), (5, 90), (6, 4), (7, 4), (8, 90), (9, 4), (10, 4), (11, 4)]
            .map(|(n, gap)| second(n, gap))
            .to_vec();
        assert_eq!(seen, [false, false, false, false, true, true, true, true, true, true, false]);
    }

    #[test]
    fn the_clock_of_the_controller_counts_when_it_goes_right() {
        let clock = |ticks: u32| Some(Clock { ticks: ticks & 0xFFFF, most: 0xFFFF, nanoseconds_per_tick: 5333 });
        let mut timer = Timer::default();
        let mut last = None;
        for i in 0..200u32 {
            // Made every 29.1 ms, but two at a time arrive together.
            last = timer.report([0.0572, 0.001][i as usize % 2], clock(5457 * i));
        }
        assert!((last.unwrap() - 0.0291).abs() < 0.0001);
        assert_eq!(timer.report(1.0, clock(0)), None);
        let mut copy = Timer::default();
        assert!((0..200).all(|_| copy.report(0.03, clock(0)).is_none()));
    }

    #[test]
    fn the_light_can_show_the_battery() {
        assert_eq!([0, 50, 100].map(battery_color), [[140, 0, 0], [140, 140, 0], [0, 140, 0]]);
        let mut o = Outputs::new();
        let now = Instant::now();
        let mut p = Profile { lightbar: [0, 0, 100], breathe: true, ..Default::default() };
        let color = |o: &Outputs, p: &Profile, after: u64| o.color(now + Duration::from_millis(after), p);
        assert_eq!(color(&o, &p, 0), [0, 0, 100]);
        o.battery = Some(Battery { percent: 100, charging: false });
        assert_eq!(color(&o, &p, 2000), [0, 0, 100], "it only breathes while charging");
        o.battery = Some(Battery { percent: 100, charging: true });
        assert!((5..15).contains(&color(&o, &p, 2050)[2]) && color(&o, &p, 4050)[2] >= 95);
        o.show_until = Some(now + Duration::from_secs(1));
        assert_eq!((color(&o, &p, 0), color(&o, &p, 4050)[1]), ([0, 140, 0], 0));
        (p.battery_light, p.breathe) = (true, false);
        assert_eq!(color(&o, &p, 5000), [0, 140, 0]);
        o.battery = Some(Battery { percent: 5, charging: false });
        assert!([color(&o, &p, 5000), color(&o, &p, 5600)].contains(&RED));
    }

    #[test]
    fn a_rainbow_has_all_colours() {
        assert_eq!((rainbow(0), rainbow(8000)), ([140, 0, 0], [140, 0, 0]));
        assert_eq!((rainbow(2700)[1], rainbow(5300)[2]), (140, 140));
        assert!((0..80).all(|i| rainbow(i * 100).iter().any(|c| *c >= 130)));
    }

    #[test]
    fn idle_means_nothing_is_touched_for_long() {
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(60 * minutes);
        let rest = State { left_x: 128, left_y: 128, right_x: 128, right_y: 128, ..Default::default() };
        let mut idle = Idle::new(start);
        idle.report(at(1), &rest);
        // A stick that trembles does not count, a pressed button and a pulled trigger do.
        idle.report(at(5), &State { left_x: 134, ..rest });
        assert!(!idle.over(at(10), 10) && idle.over(at(11), 10) && !idle.over(at(99), 0));
        let mut pressed = rest;
        pressed.buttons.insert(Button::Cross);
        idle.report(at(20), &pressed);
        idle.report(at(29), &rest);
        assert!(!idle.over(at(29), 10) && idle.over(at(30), 10));
        idle.report(at(30), &State { r2: 40, ..rest });
        assert!(!idle.over(at(39), 10));
    }

    #[test]
    fn turns_off_on_request_only_once() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let ask: Step = Box::new(|shared| {
            shared.turn_off();
            Some(State::default())
        });
        let mut script = Script { steps: vec![cross(), ask, cross()].into(), shared: &shared, outputs: vec![], write_fails: false, turned_off: 0 };
        pump(&mut script, &mut pad, &mut MouseLog::default(), &shared).unwrap();
        assert_eq!(script.turned_off, 1);
    }

    fn on_bluetooth(shared: &Shared) {
        shared.set_status(Status { controller: Some((Model::DualShock4, Connection::Bluetooth)), ..Default::default() });
    }

    #[test]
    fn ps_and_the_touchpad_turn_it_off_and_so_does_charging_if_wanted() {
        let hold = |buttons: &'static [Button], charging| -> Step {
            let mut state = State { battery: Some(Battery { percent: 50, charging }), ..Default::default() };
            buttons.iter().for_each(|b| state.buttons.insert(*b));
            Box::new(move |_| Some(state))
        };
        let run = |steps: Vec<Step>, quick_charge, bluetooth| {
            let (mut pad, shared) = (Recorder::default(), Shared::new(Profile { quick_charge, ..Default::default() }));
            if bluetooth {
                on_bluetooth(&shared);
            }
            let mut script = Script { steps: steps.into(), shared: &shared, outputs: vec![], write_fails: false, turned_off: 0 };
            pump(&mut script, &mut pad, &mut MouseLog::default(), &shared).unwrap();
            pad.sent.dedup();
            (script.turned_off, pad.sent)
        };
        const BOTH: &[Button] = &[Button::Ps, Button::Touchpad];
        let press = || vec![hold(&[], false), hold(&[Button::Ps], false), hold(BOTH, false), hold(BOTH, false)];
        assert_eq!(run(press(), false, true), (1, vec![0, 0x0400, 0]));
        assert_eq!(run(press(), false, false).0, 0, "not by cable");
        assert_eq!(run(vec![hold(&[Button::Touchpad], false)], false, true).0, 0);
        let plug = || vec![hold(&[], false), hold(&[], true), hold(&[], true)];
        assert_eq!((run(plug(), true, true).0, run(plug(), false, true).0, run(plug(), true, false).0), (1, 0, 0));
    }

    #[test]
    fn a_held_button_can_bring_its_own_light_and_shaking() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let mut p = Profile { rumble: 0, ..Default::default() };
        p.set_extra(Button::Cross, crate::profile::Extra { light: Some([7, 8, 9]), rumble: 100, mouse: 1.0 });
        shared.set_profile(p);
        let wait = || silence(OUTPUT_INTERVAL * 2);
        let rest: Step = Box::new(|_| Some(State { left_x: 128, left_y: 128, right_x: 128, right_y: 128, ..Default::default() }));
        let (_, outputs) = play(vec![wait(), cross(), wait(), wait(), rest, wait(), wait()], &mut pad, &shared);
        let seen: Vec<_> = outputs.iter().map(|o| (o.color, o.strong, o.weak)).collect();
        assert_eq!(seen, [([0, 0, 120], 0, 0), ([7, 8, 9], 255, 255), ([0, 0, 120], 0, 0)]);
    }

    #[test]
    fn only_four_can_be_xbox_controllers() {
        let shared = Shared::default();
        let seen = |number, kind| {
            shared.set_number(number);
            shared.set_profile(Profile { seen_as: kind, ..Default::default() });
            shared.used().seen_as
        };
        assert_eq!([seen(4, Kind::Xbox), seen(5, Kind::Xbox), seen(5, Kind::None)], [Kind::Xbox, Kind::Ps4, Kind::None]);
        assert_eq!(shared.profile().seen_as, Kind::None, "what was chosen stays");
        shared.set_away(true);
        assert_eq!(seen(1, Kind::Xbox), Kind::None);
    }

    #[test]
    fn a_nearly_empty_battery_blinks_red() {
        let now = Instant::now();
        let mut outputs = Outputs::new();
        outputs.began = now;
        let colors = |outputs: &Outputs, p: &Profile| [0, 700, 1300].map(|ms| outputs.color(now + Duration::from_millis(ms), p));
        let mut p = Profile::default();
        assert_eq!(colors(&outputs, &p), [p.lightbar; 3]);
        outputs.battery = Some(Battery { percent: 10, charging: false });
        assert_eq!(colors(&outputs, &p), [RED, [0; 3], RED]);
        p.low_battery_blink = false;
        assert_eq!(colors(&outputs, &p), [p.lightbar; 3]);
        (p.low_battery_blink, p.lightbar) = (true, [0; 3]);
        assert_eq!(colors(&outputs, &p), [[0; 3]; 3], "a light that is off stays off");
    }

    #[test]
    fn next_mode_is_asked_for_once_per_press() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::NextMode);
        shared.set_profile(p);
        let look: Step = Box::new(|shared| {
            assert!(shared.take_next_mode());
            let mut state = State::default();
            state.buttons.insert(Button::Cross);
            Some(state)
        });
        play(vec![cross(), cross(), look, cross()], &mut pad, &shared).0.unwrap();
        assert!(!shared.take_next_mode());
        assert!(pad.sent.iter().all(|b| *b == 0));
    }

    #[test]
    fn a_button_can_turn_the_controller_off() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::TurnOff);
        shared.set_profile(p);
        let mut script = Script { steps: vec![cross(), cross(), cross()].into(), shared: &shared, outputs: vec![], write_fails: false, turned_off: 0 };
        pump(&mut script, &mut pad, &mut MouseLog::default(), &shared).unwrap();
        assert_eq!(script.turned_off, 1);
    }

    #[test]
    fn games_get_nothing_during_an_exam_which_ends_when_nobody_looks() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        shared.begin_exam(Exam::Macro(Recording::default()));
        let look: Step = Box::new(|shared| {
            let Some(Exam::Macro(r)) = shared.exam() else { panic!() };
            assert_eq!(r.steps(Instant::now())[0].target, Target::A);
            None
        });
        let forget: Step = Box::new(|shared| {
            let long_ago = Instant::now().checked_sub(FORGOTTEN * 2).unwrap();
            lock(&shared.exam).as_mut().unwrap().1 = long_ago;
            None
        });
        play(vec![cross(), look, cross(), forget, cross()], &mut pad, &shared).0.unwrap();
        assert_eq!(pad.sent, [0, A, 0]);
        assert!(shared.end_exam().is_none());
    }

    #[test]
    fn sticks_are_corrected_but_the_test_sees_them_as_they_are() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let mut c = Calibration::default();
        c.left.center = [10.0, 0.0];
        shared.set_calibration(Some(c));
        shared.begin_exam(Exam::Sticks(Box::default()));
        let worn: Step = Box::new(|_| Some(State { left_x: 138, left_y: 128, right_x: 128, right_y: 128, ..Default::default() }));
        let look: Step = Box::new(|shared| {
            let Some(Exam::Sticks(test)) = shared.exam() else { panic!() };
            assert!(test.now[0].0 > 0.07);
            assert_eq!(shared.status().input.unwrap().left_x, 128);
            None
        });
        play(vec![worn, look], &mut pad, &shared).0.unwrap();
    }

    #[test]
    fn games_see_the_kind_that_was_chosen() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let change: Step = Box::new(|shared| {
            shared.set_profile(Profile { seen_as: Kind::Ps4, ..Default::default() });
            None
        });
        let again: Step = Box::new(|shared| {
            shared.set_profile(Profile { seen_as: Kind::Ps4, rumble: 5, ..Default::default() });
            None
        });
        play(vec![cross(), change, cross(), again, cross()], &mut pad, &shared).0.unwrap();
        assert_eq!(pad.kinds, [Kind::Xbox, Kind::Ps4]);
        // The new one starts with nothing pressed and is told at once.
        assert_eq!(pad.sent, [0, A, A, 0]);
    }

    #[test]
    fn stops_on_request() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        shared.stop();
        assert_eq!(play(vec![cross()], &mut pad, &shared).0, Ok(End::Stopped));
        assert_eq!(pad.sent, [0, 0]);
    }

    #[test]
    fn pad_failure_is_an_error() {
        let mut pad = Recorder { fail_at: Some(1), ..Default::default() };
        assert_eq!(play(vec![cross()], &mut pad, &Shared::default()).0, Err("pad failed".into()));
    }

    #[test]
    fn profile_changes_apply_while_running() {
        let (mut pad, shared) = (Recorder::default(), Shared::default());
        let change: Step = Box::new(|shared| {
            let mut p = Profile { lightbar: [9, 9, 9], ..Default::default() };
            p.set_target(Button::Cross, Target::B);
            shared.set_profile(p);
            thread::sleep(OUTPUT_INTERVAL);
            None
        });
        let (_, outputs) = play(vec![cross(), change, cross()], &mut pad, &shared);
        assert_eq!(pad.sent, [0, A, 0x2000, 0]);
        assert_eq!(outputs.last().unwrap().color, [9, 9, 9]);
    }

    #[test]
    fn mouse_button_is_released_when_the_controller_or_the_pad_goes_away() {
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::MouseLeft);
        let clicks = [(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)];
        let mut pad = Recorder::default();
        play(vec![cross(), cross()], &mut pad, &Shared::new(p.clone())).0.unwrap();
        assert_eq!(pad.mouse, clicks);

        let mut space = Profile::default();
        space.set_target(Button::Cross, Target::Key(0x20));
        let mut pad = Recorder::default();
        play(vec![cross(), cross()], &mut pad, &Shared::new(space)).0.unwrap();
        assert_eq!(pad.mouse, [(0x20, 1, KEY), (0x20, 0, KEY)]);

        let mut circle = State { left_x: 0, ..Default::default() };
        circle.buttons.insert(Button::Cross);
        let mut pad = Recorder { fail_at: Some(2), ..Default::default() };
        let steps: Vec<Step> = vec![cross(), Box::new(move |_| Some(circle)), cross()];
        // The first state differs from neutral only by the mouse button.
        assert!(play(steps, &mut pad, &Shared::new(p)).0.is_err());
        assert_eq!(pad.mouse, clicks);
    }

    #[test]
    fn rumble_is_scaled_sent_once_and_stopped() {
        let shared = Shared::new(Profile { rumble: 50, lightbar: [1, 2, 3], ..Default::default() });
        let mut pad = Recorder { rumble: (200, 100), ..Default::default() };
        let stop: Step = Box::new(|shared| {
            thread::sleep(OUTPUT_INTERVAL * 2);
            shared.stop();
            None
        });
        let (_, outputs) = play(vec![cross(), silence(OUTPUT_INTERVAL * 2), stop], &mut pad, &shared);
        let quiet = Output { color: [1, 2, 3], ..Default::default() };
        assert_eq!(outputs, [Output { strong: 100, weak: 50, ..quiet }, quiet]);
    }

    #[test]
    fn write_errors_do_not_stop_input_and_are_not_retried_at_once() {
        let shared = Shared::default();
        let mut pad = Recorder::default();
        let steps = vec![cross(), silence(OUTPUT_INTERVAL * 2), cross()];
        let mut script = Script { steps: steps.into(), shared: &shared, outputs: vec![], write_fails: true, turned_off: 0 };
        pump(&mut script, &mut pad, &mut MouseLog::default(), &shared).unwrap();
        assert_eq!(pad.sent, [0, A, 0]);
        assert_eq!(script.outputs.len(), 1);
    }
}
