//! Turns controller state into Xbox state and mouse input, following a profile. No I/O here.

use crate::keys;
use crate::macros;
use crate::profile::{Action, GyroMode, Kind, Press, Profile, Response, StickUse, Target, When};
use crate::report::{Button, Buttons, State, Touch, ACCEL_PER_G, GYRO_PER_DEGREE};

/// Xbox 360 controller state. Button bits are the XInput ones; Y grows upwards.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct XboxState {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
}

/// What a PS4 controller has besides that. Nothing of it moves while games see an Xbox controller.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Motion {
    /// As in `State`.
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
    pub touch: [Option<Touch>; 2],
    pub touch_click: bool,
}

/// Everything one input report leads to.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub xbox: XboxState,
    pub motion: Motion,
    /// Pixels to move by; Y grows downwards.
    pub mouse_move: (i32, i32),
    pub mouse_left: bool,
    pub mouse_right: bool,
    pub mouse_middle: bool,
    pub mouse_back: bool,
    pub mouse_forward: bool,
    /// How far to turn the mouse wheel; 120 is one notch up.
    pub wheel: i32,
    /// The button for the next mode is held.
    pub next_mode: bool,
    /// The button that turns the controller off is held.
    pub turn_off: bool,
    /// The button that shows the battery is held.
    pub battery: bool,
    /// The button that opens a program is held, for this job.
    pub open: Option<(When, Button)>,
    /// The colour of the light and the strength of the shaking, in percent, while a button is held.
    pub light: Option<[u8; 3]>,
    pub shake: u8,
    pub keys: Keys,
}

/// The keyboard keys that are held, one bit per virtual key code.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Keys([u64; 4]);

impl Keys {
    pub fn insert(&mut self, code: u16) {
        self.0[usize::from(code >> 6 & 3)] |= 1 << (code & 63);
    }

    pub fn contains(self, code: u16) -> bool {
        self.0[usize::from(code >> 6 & 3)] & 1 << (code & 63) != 0
    }
}

/// Turning slower than this, in degrees per second, is treated as noise.
const GYRO_NOISE: f32 = 1.5;
/// Turning speed that pushes the stick all the way at sensitivity 1.
const GYRO_FULL_STICK: f32 = 200.0;
/// Mouse pixels per degree at sensitivity 1.
const GYRO_MOUSE: f32 = 10.0;
/// Mouse pixels per second for a stick that is pushed all the way, at sensitivity 1.
const STICK_MOUSE: f32 = 1200.0;
/// How far a stick must go to press a key.
const STICK_KEY: f32 = 0.45;
/// Time from one press to the next while a turbo button is held.
const TURBO: f64 = 0.1;
/// One notch of the mouse wheel, and the time between two while a button is held.
const NOTCH: i32 = 120;
const NOTCH_TIME: f64 = 0.08;
/// A touch that is shorter than this and hardly moves is a tap.
const TAP_TIME: f64 = 0.25;
const TAP_MOVE: f32 = 40.0;
/// How long the click of a tap lasts.
const TAP_CLICK: f64 = 0.04;

/// A second tap this soon after the first holds the mouse button, to pull something along.
const DRAG_TIME: f64 = 0.2;
/// The button must be seen as let go before it is pressed again.
const DRAG_PAUSE: f64 = 0.03;

/// How long a button must be held for its job for that, and how soon it must be pressed again
/// for the job for two presses.
const LONG: f64 = 0.4;
const TWICE: f64 = 0.25;
/// The same for a button that does nothing when it is pressed once, because then nobody waits.
const TWICE_AT_EASE: f64 = 0.4;
/// How long a button is pressed when it was already let go before that was decided.
const SHORT_PRESS: f64 = 0.06;
/// Nobody presses two buttons at exactly the same time. Until then a button waits for the others
/// that it can be together with, so that a game does not get it by itself first.
const TOGETHER: f64 = 0.045;
/// How strongly a button without a strength of its own moves the mouse, of 255.
const MOVE: u8 = 160;
/// How far the controller must be tilted to press something, as the sine of the angle.
const TILT: f32 = 0.55;
/// The middle of the touchpad, and its upper edge.
const TOUCH_MIDDLE: u16 = 960;
const TOUCH_EDGE: u16 = 240;

/// How far a finger must go for an arrow, of 1920 across the touchpad, and how long that lasts.
const SWIPE: f32 = 260.0;
const SWIPE_PRESS: f64 = 0.06;

/// What happened since the fingers went down on the touchpad.
#[derive(Default)]
struct Gesture {
    began: f64,
    moved: f32,
    two_fingers: bool,
}

/// Finding out whether a button is pressed once, twice or for long.
#[derive(Copy, Clone, Default)]
enum Wait {
    #[default]
    Nothing,
    /// Pressed since then.
    Down(f64),
    /// Pressed and let go, at that time.
    Up(f64),
    /// Decided. Pressed until then, or until it is let go.
    Clear(When, Option<f64>),
}

/// A button that can be one of several together.
#[derive(Copy, Clone, Default)]
enum Part {
    #[default]
    Up,
    /// Pressed since then, and nobody knows yet.
    Waiting(f64),
    /// Pressed as itself.
    Down,
    /// It was let go while waiting, and is pressed as itself until then.
    Tap(f64),
}

/// Everything with a strength, from all buttons together.
#[derive(Default)]
struct Pushes {
    wheel: i32,
    /// Up, down, left and right of both sticks.
    sticks: [[u8; 4]; 2],
    /// The same for the mouse.
    mouse: [u8; 4],
}

/// How strongly the buttons that are directions of a stick are pressed.
type Amounts = [u8; 8];

/// What a button has been doing.
#[derive(Copy, Clone, Default)]
struct Held {
    since: Option<f64>,
    wait: Wait,
    /// The job it was pressed for, which it keeps until it is let go.
    when: When,
    /// It was pressed to stay pressed.
    stays: bool,
    /// When its macro began.
    playing: Option<f64>,
}

pub struct Mapper {
    profile: Profile,
    /// Seconds of input so far.
    clock: f64,
    held: [Held; Button::ALL.len()],
    fingers: [Option<Touch>; 2],
    gesture: Gesture,
    /// The right button for a tap with two fingers, else the left one, until the time.
    tap: Option<(bool, f64)>,
    /// Mouse movement smaller than a pixel, kept for the next report.
    remainder: (f32, f32),
    scrolled: f32,
    next_notch: f64,
    /// When the finger tapped, and since when the next one holds the mouse button.
    tapped: Option<f64>,
    drag: Option<f64>,
    /// Where the finger was when the last swipe ended.
    swipe_from: Option<Touch>,
    /// The last swipe, and until when it is pressed.
    swiped: Option<(Button, f64)>,
    /// The touchpad is pressed down, and the part of it that counts as a button of its own.
    pressed_part: Option<Option<Button>>,
    /// Buttons that were part of several together, and were not let go since.
    hidden: Buttons,
    parts: [Part; Button::REAL.len()],
    /// The last change of the user that was used.
    worked: Option<(When, Button)>,
}

impl Mapper {
    pub fn new(profile: Profile) -> Mapper {
        Mapper {
            profile,
            clock: 0.0,
            held: [Held::default(); Button::ALL.len()],
            fingers: [None; 2],
            gesture: Gesture::default(),
            tap: None,
            remainder: (0.0, 0.0),
            scrolled: 0.0,
            next_notch: 0.0,
            tapped: None,
            drag: None,
            swipe_from: None,
            swiped: None,
            pressed_part: None,
            hidden: Buttons::NONE,
            parts: [Part::Up; Button::REAL.len()],
            worked: None,
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Which of the changed buttons began to do its job since this was last asked.
    pub fn take_worked(&mut self) -> Option<(When, Button)> {
        self.worked.take()
    }

    /// `seconds` is the time since the previous report.
    pub fn apply(&mut self, state: &State, seconds: f32) -> Frame {
        self.clock += f64::from(seconds);
        let mut state = *state;
        let shifted = self.profile.shift.is_some_and(|b| state.buttons.contains(b));
        self.together(shifted, &mut state);
        let p = &self.profile;
        let mut left = stick(state.left_x, state.left_y, p.left_deadzone, p.response);
        let mut right = stick(state.right_x, state.right_y, p.right_deadzone, p.response);
        for (value, invert) in [
            (&mut left.0, p.invert_left_x),
            (&mut left.1, p.invert_left_y),
            (&mut right.0, p.invert_right_x),
            (&mut right.1, p.invert_right_y),
        ] {
            if invert {
                *value = value.saturating_neg();
            }
        }
        let mut amounts = [0; 8];
        self.directions(shifted, &mut left, &mut amounts[..4], &mut state, Button::LeftStickUp);
        self.directions(shifted, &mut right, &mut amounts[4..], &mut state, Button::RightStickUp);
        self.tilt(shifted, &mut state);
        self.part_of_touchpad(shifted, &mut state);
        let arrow = self.swipe(shifted, &mut state);
        let state = &state;

        let (mut frame, mut pushes) = self.buttons(state, shifted, &amounts);
        if let Some(arrow) = arrow {
            press(&mut frame, &mut pushes, arrow, 255);
        }
        let mut movement = self.touchpad(state, &mut frame);
        let p = &self.profile;
        let mut mouse = 1.0;
        for (_, extra) in p.extras.iter().filter(|(b, _)| state.buttons.contains(**b)) {
            frame.light = extra.light.or(frame.light);
            frame.shake = frame.shake.max(extra.rumble);
            mouse *= extra.mouse;
        }
        for (at, purpose, xbox, keys) in [
            (left, p.left_use, (&mut frame.xbox.left_x, &mut frame.xbox.left_y), [0x57, 0x53, 0x41, 0x44]),
            (right, p.right_use, (&mut frame.xbox.right_x, &mut frame.xbox.right_y), [0x26, 0x28, 0x25, 0x27]),
        ] {
            let (x, y) = (f32::from(at.0) / 32767.0, f32::from(at.1) / 32767.0);
            match purpose {
                StickUse::Stick => (*xbox.0, *xbox.1) = at,
                StickUse::Mouse => {
                    // Squared, so that small movements are precise.
                    let speed = x.hypot(y).min(1.0) * STICK_MOUSE * p.stick_mouse * seconds;
                    movement.0 += x * speed;
                    movement.1 -= y * speed;
                }
                StickUse::Keys => {
                    let [up, down, left, right] = keys;
                    for (far, key) in [(y, up), (-y, down), (-x, left), (x, right)] {
                        if far > STICK_KEY {
                            frame.keys.insert(key);
                        }
                    }
                }
            }
        }

        let [ls, rs] = pushes.sticks.map(|[up, down, left, right]| (part(right) - part(left), part(up) - part(down)));
        for (value, push) in [
            (&mut frame.xbox.left_x, ls.0),
            (&mut frame.xbox.left_y, ls.1),
            (&mut frame.xbox.right_x, rs.0),
            (&mut frame.xbox.right_y, rs.1),
        ] {
            *value = (f32::from(*value) + push * 32767.0) as i16;
        }
        let [up, down, left, right] = pushes.mouse.map(|v| part(v) * part(v) * STICK_MOUSE * p.stick_mouse * seconds);
        movement.0 += right - left;
        movement.1 += down - up;

        let gyro = &p.gyro;
        let held = gyro.hold.map_or(true, |b| state.buttons.contains(b));
        if held && gyro.mode != GyroMode::Off {
            // Positive pitch tilts up and positive yaw turns left.
            let turn = |raw, inverted| if inverted { -degrees_per_second(raw) } else { degrees_per_second(raw) };
            let (up, left) = (turn(state.gyro[0], gyro.invert_y), turn(state.gyro[1], gyro.invert_x));
            match gyro.mode {
                GyroMode::Off => {}
                GyroMode::RightStick => {
                    let scale = gyro.sensitivity / GYRO_FULL_STICK * 32767.0;
                    let add = |stick: i16, turn: f32| (f32::from(stick) + turn * scale) as i16;
                    frame.xbox.right_x = add(frame.xbox.right_x, -left);
                    frame.xbox.right_y = add(frame.xbox.right_y, up);
                }
                GyroMode::Mouse => {
                    let scale = gyro.sensitivity * GYRO_MOUSE * seconds;
                    movement.0 -= left * scale;
                    movement.1 -= up * scale;
                }
            }
        }
        frame.mouse_move = self.whole_pixels((movement.0 * mouse, movement.1 * mouse));
        frame
    }

    /// Whether a movement was given something to do, so that it works like a button.
    fn is_given(&self, shifted: bool, button: Button) -> bool {
        shifted && self.profile.has(When::Second, button)
            || [When::Normal, When::Twice, When::Long].iter().any(|w| self.profile.working_action(*w, button).target != Target::None)
    }

    /// Buttons that are held together count as one, and no longer as themselves.
    fn together(&mut self, shifted: bool, state: &mut State) {
        if self.profile.together.is_empty() {
            return;
        }
        let mut hidden = self.hidden;
        let (mut found, mut parted) = (Buttons::NONE, Buttons::NONE);
        for (&all, parts) in &self.profile.together {
            if !self.is_given(shifted, all) {
                continue;
            }
            parts.iter().for_each(|b| parted.insert(*b));
            if parts.iter().all(|b| state.buttons.contains(*b)) {
                found.insert(all);
                parts.iter().for_each(|b| hidden.insert(*b));
            }
        }
        for (&button, part) in Button::REAL.iter().zip(&mut self.parts) {
            if !hidden.contains(button) {
                let (now, down) = (self.clock, state.buttons.contains(button));
                *part = match *part {
                    _ if !parted.contains(button) => Part::Up,
                    Part::Up if down => Part::Waiting(now),
                    Part::Waiting(_) if !down => Part::Tap(now + SHORT_PRESS),
                    Part::Waiting(since) if now - since >= TOGETHER => Part::Down,
                    Part::Down if !down => Part::Up,
                    Part::Tap(until) if now >= until => if down { Part::Waiting(now) } else { Part::Up },
                    same => same,
                };
                match (*part, button) {
                    (Part::Waiting(_), _) => {
                        state.buttons.remove(button);
                        match button {
                            Button::L2 => state.l2 = 0,
                            Button::R2 => state.r2 = 0,
                            _ => {}
                        }
                    }
                    (Part::Tap(_), _) => {
                        state.buttons.insert(button);
                        match button {
                            Button::L2 => state.l2 = 255,
                            Button::R2 => state.r2 = 255,
                            _ => {}
                        }
                    }
                    _ => {}
                }
                continue;
            }
            *part = Part::Up;
            if !state.buttons.contains(button) {
                hidden.remove(button);
                continue;
            }
            state.buttons.remove(button);
            match button {
                Button::L2 => state.l2 = 0,
                Button::R2 => state.r2 = 0,
                _ => {}
            }
        }
        state.buttons = state.buttons.union(found);
        self.hidden = hidden;
    }

    /// Takes the directions that work like buttons away from a stick. `first` is the one for
    /// up; down, left and right come after it.
    fn directions(&self, shifted: bool, at: &mut (i16, i16), amounts: &mut [u8], state: &mut State, first: Button) {
        for (i, amount) in amounts.iter_mut().enumerate() {
            let button = Button::ALL[first as usize + i];
            if !self.is_given(shifted, button) {
                continue;
            }
            let axis = if i < 2 { &mut at.1 } else { &mut at.0 };
            let far = if i == 0 || i == 3 { i32::from(*axis) } else { -i32::from(*axis) };
            if far > 0 {
                *amount = (far * 255 / 32767).min(255) as u8;
                *axis = 0;
                if part(*amount) > STICK_KEY {
                    state.buttons.insert(button);
                }
            }
        }
    }

    fn tilt(&self, shifted: bool, state: &mut State) {
        let [x, _, z] = state.accel.map(|v| f32::from(v) / ACCEL_PER_G);
        for (far, button) in [(-z, Button::TiltUp), (z, Button::TiltDown), (x, Button::TiltLeft), (-x, Button::TiltRight)] {
            if far > TILT && self.is_given(shifted, button) {
                state.buttons.insert(button);
            }
        }
    }

    /// Pressing the touchpad down can be something else in some places.
    fn part_of_touchpad(&mut self, shifted: bool, state: &mut State) {
        if !state.buttons.contains(Button::Touchpad) || self.profile.shift == Some(Button::Touchpad) {
            self.pressed_part = None;
            return;
        }
        // It stays the same while the finger moves on.
        let part = self.pressed_part.unwrap_or_else(|| {
            let mut fingers = state.touch.iter().flatten().flatten();
            let finger = fingers.next()?;
            let side = if finger.x < TOUCH_MIDDLE { Button::TouchLeft } else { Button::TouchRight };
            let two = fingers.next().map(|_| Button::TouchTwo);
            let edge = (finger.y < TOUCH_EDGE).then_some(Button::TouchUpper);
            [two, edge, Some(side)].into_iter().flatten().find(|b| self.is_given(shifted, *b))
        });
        self.pressed_part = Some(part);
        if let Some(part) = part {
            state.buttons.remove(Button::Touchpad);
            state.buttons.insert(part);
        }
    }

    /// Finds out which job of a button is wanted, and whether it is pressed for that.
    fn decide(&mut self, pressed: bool, shifted: bool, button: Button) -> (When, bool) {
        let p = &self.profile;
        let [twice, long] = [When::Twice, When::Long].map(|w| p.working_action(w, button).target != Target::None);
        let within = if p.working_action(When::Normal, button).target == Target::None { TWICE_AT_EASE } else { TWICE };
        let direct = !twice && !long || shifted && p.has(When::Second, button);
        let (now, held) = (self.clock, &mut self.held[button as usize]);
        held.wait = match held.wait {
            Wait::Nothing if direct => return (shifted.into(), pressed),
            Wait::Nothing if pressed => Wait::Down(now),
            Wait::Down(_) if !pressed && twice => Wait::Up(now),
            Wait::Down(_) if !pressed => Wait::Clear(When::Normal, Some(now + SHORT_PRESS)),
            Wait::Down(since) if long && now - since >= LONG => Wait::Clear(When::Long, None),
            Wait::Down(since) if !long && now - since >= within => Wait::Clear(When::Normal, None),
            Wait::Up(_) if pressed => Wait::Clear(When::Twice, None),
            Wait::Up(since) if now - since >= within => Wait::Clear(When::Normal, Some(now + SHORT_PRESS)),
            Wait::Clear(_, None) if !pressed => Wait::Nothing,
            Wait::Clear(_, Some(until)) if now >= until => if pressed { Wait::Down(now) } else { Wait::Nothing },
            same => same,
        };
        match held.wait {
            Wait::Clear(when, _) => (when, true),
            _ => (When::Normal, false),
        }
    }

    /// Follows one button. Returns whether it counts as pressed now, how many
    /// milliseconds of its macro have passed, and what it does.
    fn follow(&mut self, when: When, pressed: bool, button: Button) -> (bool, u32, Action<'_>) {
        let clock = self.clock;
        let held = &mut self.held[button as usize];
        if held.since.is_none() && !held.stays && held.playing.is_none() {
            held.when = when;
        }
        let action = self.profile.working_action(held.when, button);
        let began = pressed && held.since.is_none();
        if began && self.profile.is_changed(held.when, button) {
            self.worked = Some((held.when, button));
        }
        if began {
            held.stays = action.press == Press::Stays && !held.stays;
        }
        held.since = if pressed { held.since.or(Some(clock)) } else { None };
        let mut down = match action.press {
            Press::Normal => pressed,
            // On and off, beginning with on.
            Press::Turbo => held.since.is_some_and(|since| (clock - since) % TURBO < TURBO / 2.0),
            Press::Stays => held.stays,
        };
        if action.target == Target::Macro {
            // Plays to the end, and then again if it is told to.
            let again = action.press == Press::Turbo && pressed || held.stays;
            let end = f64::from(macros::length(action.steps) + macros::SHORTEST) / 1000.0;
            held.playing = match held.playing {
                Some(start) if clock - start < end => Some(start),
                Some(_) if again => Some(clock),
                _ if began => Some(clock),
                _ => None,
            };
            down = held.playing.is_some();
        }
        let time = held.playing.map_or(0.0, |start| (clock - start) * 1000.0);
        // Half a millisecond for what gets lost in adding up.
        (down, (time + 0.5) as u32, action)
    }

    fn buttons(&mut self, state: &State, shifted: bool, amounts: &Amounts) -> (Frame, Pushes) {
        let mut frame = Frame::default();
        let mut pushes = Pushes::default();
        let shift = self.profile.shift;
        for &button in Button::ALL.iter().filter(|b| Some(**b) != shift) {
            let (deadzone, full) = (self.profile.trigger_deadzone, self.profile.trigger_full);
            let (when, pressed) = self.decide(state.buttons.contains(button), shifted, button);
            let direct = matches!(self.held[button as usize].wait, Wait::Nothing);
            let (down, time, action) = self.follow(when, pressed, button);
            match action.target {
                Target::Macro if down => {
                    for step in action.steps.iter().filter(|s| (s.from..s.to).contains(&time)) {
                        press(&mut frame, &mut pushes, step.target, 255);
                    }
                }
                target if has_strength(target) => {
                    // L2, R2 and the sticks keep their analog value; other buttons press fully.
                    let analog = match button {
                        Button::L2 => Some(pull(state.l2, deadzone, full)),
                        Button::R2 => Some(pull(state.r2, deadzone, full)),
                        _ => amounts.get((button as usize).wrapping_sub(Button::LeftStickUp as usize)).copied(),
                    };
                    let value = match (analog.filter(|_| direct), action.press) {
                        (Some(value), Press::Normal) => value,
                        (Some(value), Press::Turbo) if down => value,
                        (_, Press::Stays) | (None, _) if down => if is_movement(target) { MOVE } else { 255 },
                        _ => 0,
                    };
                    press(&mut frame, &mut pushes, target, value);
                }
                Target::Program if down => frame.open = Some((self.held[button as usize].when, button)),
                target if down => press(&mut frame, &mut pushes, target, 255),
                _ => {}
            }
        }
        if pushes.wheel == 0 {
            self.next_notch = 0.0;
        } else if self.clock >= self.next_notch {
            frame.wheel = pushes.wheel;
            self.next_notch = self.clock + NOTCH_TIME;
        }
        if self.profile.seen_as == Kind::Ps4 {
            let click = state.buttons.contains(Button::Touchpad) && self.profile.target(Button::Touchpad) == Target::None;
            frame.motion = Motion {
                gyro: state.gyro,
                accel: state.accel,
                touch: state.touch.unwrap_or_default(),
                touch_click: click && !self.profile.touchpad.mouse,
            };
        }
        (frame, pushes)
    }

    /// Slide to move, tap to click, two fingers to scroll. Returns the movement.
    fn touchpad(&mut self, state: &State, frame: &mut Frame) -> (f32, f32) {
        let Some(fingers) = state.touch else { return (0.0, 0.0) };
        let before = std::mem::replace(&mut self.fingers, fingers);
        if !self.profile.touchpad.mouse {
            return (0.0, 0.0);
        }
        let count = |fingers: &[Option<Touch>; 2]| fingers.iter().flatten().count();
        let press = state.buttons.contains(Button::Touchpad);
        if press && self.profile.target(Button::Touchpad) == Target::None {
            // Pressing the pad down clicks, like on a laptop.
            if fingers == [None; 2] || count(&fingers) == 1 { frame.mouse_left = true } else { frame.mouse_right = true }
        }
        if count(&before) == 0 {
            self.gesture = Gesture { began: self.clock, ..Default::default() };
        }
        self.gesture.two_fingers |= count(&fingers) == 2;
        if count(&before) == 0 && count(&fingers) == 1 {
            self.drag = self.tapped.take().filter(|at| self.clock - at <= DRAG_TIME).map(|at| (at + TAP_CLICK + DRAG_PAUSE).max(self.clock));
        }
        let dragging = self.drag.is_some_and(|from| self.clock >= from);
        if count(&fingers) == 0 || self.gesture.two_fingers {
            self.drag = None;
        }
        frame.mouse_left |= self.drag.is_some() && dragging;
        if press {
            self.gesture.moved = f32::MAX;
        }
        if count(&before) > 0 && count(&fingers) == 0 {
            let quick = self.clock - self.gesture.began <= TAP_TIME && self.gesture.moved <= TAP_MOVE;
            let quick = quick && !dragging;
            self.tap = quick.then_some((self.gesture.two_fingers, self.clock + TAP_CLICK));
            self.tapped = (quick && !self.gesture.two_fingers).then_some(self.clock);
        }
        match self.tap {
            Some((true, until)) if self.clock < until => frame.mouse_right = true,
            Some((false, until)) if self.clock < until => frame.mouse_left = true,
            _ => self.tap = None,
        }

        let mut moved = (0.0, 0.0);
        for (a, b) in before.iter().zip(&fingers) {
            if let (Some(a), Some(b)) = (a, b) {
                if a.id == b.id {
                    moved.0 += f32::from(b.x) - f32::from(a.x);
                    moved.1 += f32::from(b.y) - f32::from(a.y);
                }
            }
        }
        self.gesture.moved += moved.0.hypot(moved.1);
        let speed = self.profile.touchpad.sensitivity;
        if self.gesture.two_fingers {
            // The page follows the fingers. Small steps look smoother than whole notches.
            self.scrolled += moved.1 / 2.0 * 1.5 * speed;
            let steps = (self.scrolled / 30.0).trunc() * 30.0;
            self.scrolled -= steps;
            frame.wheel += steps as i32;
            return (0.0, 0.0);
        }
        self.scrolled = 0.0;
        (moved.0 * speed, moved.1 * speed)
    }

    /// Presses something for a moment every time the finger went far enough: a button of its
    /// own, or an arrow, which is returned.
    fn swipe(&mut self, shifted: bool, state: &mut State) -> Option<Target> {
        const ALL: [Button; 4] = [Button::SwipeUp, Button::SwipeDown, Button::SwipeLeft, Button::SwipeRight];
        let touchpad = &self.profile.touchpad;
        let arrows = touchpad.swipes;
        if touchpad.mouse || !arrows && !ALL.iter().any(|b| self.is_given(shifted, *b)) {
            return None;
        }
        let finger = state.touch?.iter().flatten().next().copied();
        let from = self.swipe_from.filter(|from| finger.is_some_and(|f| f.id == from.id));
        self.swipe_from = from.or(finger);
        // A pause after each, so that two in the same direction are two.
        let mut now = self.swiped.filter(|(_, until)| self.clock < *until).map(|(button, _)| button);
        if self.swiped.is_some_and(|(_, until)| self.clock >= until + SWIPE_PRESS) {
            self.swiped = None;
        }
        if let (None, Some(from), Some(at)) = (self.swiped, from, finger) {
            let (x, y) = (f32::from(at.x) - f32::from(from.x), f32::from(at.y) - f32::from(from.y));
            if x.abs().max(y.abs()) >= SWIPE {
                let button = match () {
                    () if x.abs() > y.abs() => if x > 0.0 { Button::SwipeRight } else { Button::SwipeLeft },
                    () => if y > 0.0 { Button::SwipeDown } else { Button::SwipeUp },
                };
                now = Some(button);
                self.swiped = Some((button, self.clock + SWIPE_PRESS));
                self.swipe_from = finger;
            }
        }
        let button = now?;
        if self.is_given(shifted, button) {
            state.buttons.insert(button);
            return None;
        }
        let arrow = match button {
            Button::SwipeUp => Target::DpadUp,
            Button::SwipeDown => Target::DpadDown,
            Button::SwipeLeft => Target::DpadLeft,
            _ => Target::DpadRight,
        };
        arrows.then_some(arrow)
    }

    fn whole_pixels(&mut self, movement: (f32, f32)) -> (i32, i32) {
        let total = (self.remainder.0 + movement.0, self.remainder.1 + movement.1);
        self.remainder = (total.0.fract(), total.1.fract());
        (total.0 as i32, total.1 as i32)
    }
}

/// A strength from 0 to 1.
fn part(value: u8) -> f32 {
    f32::from(value) / 255.0
}

fn is_movement(target: Target) -> bool {
    matches!(target, Target::MoveUp | Target::MoveDown | Target::MoveLeft | Target::MoveRight)
}

fn is_stick(target: Target) -> bool {
    let left = matches!(target, Target::LsUp | Target::LsDown | Target::LsLeft | Target::LsRight);
    left || matches!(target, Target::RsUp | Target::RsDown | Target::RsLeft | Target::RsRight)
}

/// Whether there is something between pressed and not pressed.
fn has_strength(target: Target) -> bool {
    matches!(target, Target::Lt | Target::Rt) || is_movement(target) || is_stick(target)
}

/// Presses something. `value` only matters for what has a strength.
fn press(frame: &mut Frame, pushes: &mut Pushes, target: Target, value: u8) {
    let mut push = |stick: Option<usize>, way: usize| {
        let all = match stick {
            Some(stick) => &mut pushes.sticks[stick],
            None => &mut pushes.mouse,
        };
        all[way] = all[way].max(value);
    };
    match target {
        Target::LsUp => push(Some(0), 0),
        Target::LsDown => push(Some(0), 1),
        Target::LsLeft => push(Some(0), 2),
        Target::LsRight => push(Some(0), 3),
        Target::RsUp => push(Some(1), 0),
        Target::RsDown => push(Some(1), 1),
        Target::RsLeft => push(Some(1), 2),
        Target::RsRight => push(Some(1), 3),
        Target::MoveUp => push(None, 0),
        Target::MoveDown => push(None, 1),
        Target::MoveLeft => push(None, 2),
        Target::MoveRight => push(None, 3),
        Target::Lt => frame.xbox.left_trigger = frame.xbox.left_trigger.max(value),
        Target::Rt => frame.xbox.right_trigger = frame.xbox.right_trigger.max(value),
        Target::MouseBack => frame.mouse_back = true,
        Target::MouseForward => frame.mouse_forward = true,
        Target::Battery => frame.battery = true,
        Target::MouseLeft => frame.mouse_left = true,
        Target::MouseRight => frame.mouse_right = true,
        Target::MouseMiddle => frame.mouse_middle = true,
        Target::WheelUp => pushes.wheel = NOTCH,
        Target::WheelDown => pushes.wheel = -NOTCH,
        Target::Key(code) => frame.keys.insert(code),
        Target::Screenshot => [keys::WINDOWS, keys::PRINT_SCREEN].iter().for_each(|k| frame.keys.insert(*k)),
        Target::SwitchWindow => [keys::ALT, keys::TAB].iter().for_each(|k| frame.keys.insert(*k)),
        Target::NextMode => frame.next_mode = true,
        Target::TurnOff => frame.turn_off = true,
        _ => frame.xbox.buttons |= xbox_bit(target),
    }
}

/// XInput button bit; 0 for targets that are not Xbox buttons.
fn xbox_bit(target: Target) -> u16 {
    match target {
        Target::DpadUp => 0x0001,
        Target::DpadDown => 0x0002,
        Target::DpadLeft => 0x0004,
        Target::DpadRight => 0x0008,
        Target::Start => 0x0010,
        Target::Back => 0x0020,
        Target::LeftStick => 0x0040,
        Target::RightStick => 0x0080,
        Target::Lb => 0x0100,
        Target::Rb => 0x0200,
        // Not in the public XInput header, but understood by the driver.
        Target::Guide => 0x0400,
        Target::A => 0x1000,
        Target::B => 0x2000,
        Target::X => 0x4000,
        Target::Y => 0x8000,
        _ => 0,
    }
}

fn degrees_per_second(raw: i16) -> f32 {
    let speed = f32::from(raw) / GYRO_PER_DEGREE;
    if speed.abs() < GYRO_NOISE { 0.0 } else { speed }
}

/// Maps 0..=255 to the full i16 range while keeping 128 at exactly 0.
fn axis(value: u8) -> i16 {
    let offset = i32::from(value) - 128;
    let scaled = if offset < 0 { offset * 256 } else { offset * 32767 / 127 };
    scaled as i16
}

/// Converts a trigger so that it goes from nothing at `start` to everything at `full`, both in
/// percent.
fn pull(value: u8, start: u8, full: u8) -> u8 {
    let [start, full] = [start, full].map(|share| 255 * u32::from(share.min(100)) / 100);
    let used = u32::from(value).saturating_sub(start) * 255 / full.saturating_sub(start).max(1);
    used.min(255) as u8
}

/// Converts a stick, with a round dead zone after which movement starts from zero.
fn stick(x: u8, y: u8, deadzone: u8, response: Response) -> (i16, i16) {
    let (x, y) = (axis(x), axis(y).saturating_neg());
    if deadzone == 0 && response == Response::Normal {
        return (x, y);
    }
    let deadzone = f32::from(deadzone) / 100.0;
    let (fx, fy) = (f32::from(x) / 32767.0, f32::from(y) / 32767.0);
    let distance = fx.hypot(fy);
    if distance <= deadzone {
        return (0, 0);
    }
    let far = (distance - deadzone) / (1.0 - deadzone);
    // Beyond 1 are the corners, which must stay reachable.
    let far = match response {
        Response::Normal => far,
        _ if far >= 1.0 => far,
        Response::Fine => far.powf(1.7),
        Response::Quick => far.powf(0.6),
    };
    let scale = far / distance * 32767.0;
    ((fx * scale) as i16, (fy * scale) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Extra;
    use crate::report::{parse, tests::idle, Connection, Model};
    use windows_sys::Win32::UI::Input::XboxController as xi;

    const IDLE: State = State {
        left_x: 128,
        left_y: 128,
        right_x: 128,
        right_y: 128,
        l2: 0,
        r2: 0,
        buttons: Buttons::NONE,
        gyro: [0; 3],
        accel: [0; 3],
        touch: None,
        battery: None,
        clock: None,
    };

    fn pressing(buttons: &[Button]) -> State {
        let mut s = IDLE;
        buttons.iter().for_each(|b| s.buttons.insert(*b));
        s
    }

    fn map(profile: &Profile, state: &State) -> Frame {
        Mapper::new(profile.clone()).apply(state, 0.004)
    }

    fn default_map(state: &State) -> XboxState {
        map(&Profile { left_deadzone: 0, right_deadzone: 0, ..Default::default() }, state).xbox
    }

    #[test]
    fn idle_maps_to_neutral() {
        for model in [Model::DualShock4, Model::DualSense] {
            let state = parse(model, Connection::Usb, &idle(model)).unwrap();
            assert_eq!(map(&Profile::default(), &state), Frame::default());
        }
    }

    #[test]
    fn default_buttons_match_the_windows_constants() {
        let expected = [
            (Button::Cross, xi::XINPUT_GAMEPAD_A),
            (Button::Circle, xi::XINPUT_GAMEPAD_B),
            (Button::Square, xi::XINPUT_GAMEPAD_X),
            (Button::Triangle, xi::XINPUT_GAMEPAD_Y),
            (Button::L1, xi::XINPUT_GAMEPAD_LEFT_SHOULDER),
            (Button::R1, xi::XINPUT_GAMEPAD_RIGHT_SHOULDER),
            (Button::Share, xi::XINPUT_GAMEPAD_BACK),
            (Button::Options, xi::XINPUT_GAMEPAD_START),
            (Button::L3, xi::XINPUT_GAMEPAD_LEFT_THUMB),
            (Button::R3, xi::XINPUT_GAMEPAD_RIGHT_THUMB),
            (Button::Up, xi::XINPUT_GAMEPAD_DPAD_UP),
            (Button::Down, xi::XINPUT_GAMEPAD_DPAD_DOWN),
            (Button::Left, xi::XINPUT_GAMEPAD_DPAD_LEFT),
            (Button::Right, xi::XINPUT_GAMEPAD_DPAD_RIGHT),
            (Button::Ps, 0x0400),
            (Button::L2, 0),
            (Button::R2, 0),
            (Button::Touchpad, 0),
            (Button::Mute, 0),
        ];
        assert_eq!(expected.len(), Button::REAL.len());
        for (button, want) in expected {
            assert_eq!(default_map(&pressing(&[button])).buttons, want, "{button:?}");
        }
        let both = default_map(&pressing(&[Button::Cross, Button::Up])).buttons;
        assert_eq!(both, xi::XINPUT_GAMEPAD_A | xi::XINPUT_GAMEPAD_DPAD_UP);
    }

    #[test]
    fn axes_reach_both_ends_and_flip_y() {
        let at = |v| default_map(&State { left_x: v, left_y: v, right_x: v, right_y: v, ..IDLE });
        let low = at(0);
        assert_eq!((low.left_x, low.left_y, low.right_x, low.right_y), (-32768, 32767, -32768, 32767));
        let high = at(255);
        assert_eq!((high.left_x, high.left_y, high.right_x, high.right_y), (32767, -32767, 32767, -32767));
        for v in 1..=255u8 {
            assert!(axis(v) > axis(v - 1), "at {v}");
        }
    }

    #[test]
    fn deadzone_is_round_and_keeps_full_range() {
        assert_eq!(stick(138, 118, 20, Response::Normal), (0, 0));
        assert_eq!(stick(255, 128, 20, Response::Normal), (32767, 0));
        let (x, _) = stick(128 + 26, 128, 20, Response::Normal);
        assert!((1..700).contains(&x), "starts from zero, got {x}");
        let (x, y) = stick(0, 0, 20, Response::Normal);
        assert_eq!((x, y), (-32768, 32767), "corners stay in range");
    }

    #[test]
    fn triggers_are_analog_and_can_be_remapped() {
        let mut state = pressing(&[Button::L2, Button::L1]);
        state.l2 = 40;
        assert_eq!(default_map(&state).left_trigger, 40);

        let mut p = Profile::default();
        p.set_target(Button::L2, Target::A);
        p.set_target(Button::L1, Target::Rt);
        let x = map(&p, &state).xbox;
        assert_eq!((x.buttons, x.left_trigger, x.right_trigger), (0x1000, 0, 255));
    }

    #[test]
    fn keyboard_keys() {
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::Key(0x20));
        p.set_target(Button::L2, Target::Key(0xBC));
        let f = map(&p, &pressing(&[Button::Cross, Button::L2]));
        let held: Vec<u16> = (0..256).filter(|k| f.keys.contains(*k)).collect();
        assert_eq!((held, f.xbox), (vec![0x20, 0xBC], XboxState::default()));
    }

    #[test]
    fn worn_sticks_rest_at_the_centre() {
        let worn = State { left_x: 133, left_y: 125, ..IDLE };
        assert_eq!(map(&Profile::default(), &worn), Frame::default());
    }

    #[test]
    fn mouse_buttons() {
        let mut p = Profile::default();
        p.set_target(Button::Touchpad, Target::MouseLeft);
        let f = map(&p, &pressing(&[Button::Touchpad]));
        assert_eq!((f.mouse_left, f.mouse_right, f.xbox), (true, false, XboxState::default()));
    }

    #[test]
    fn touchpad_moves_the_mouse_only_while_the_same_finger_is_down() {
        let mut p = Profile::default();
        p.touchpad.mouse = true;
        p.touchpad.sensitivity = 0.5;
        let mut m = Mapper::new(p);
        let mut step = |finger: Option<(u8, u16, u16)>| {
            let touch = finger.map(|(id, x, y)| Touch { id, x, y });
            m.apply(&State { touch: Some([touch, None]), ..IDLE }, 0.004).mouse_move
        };
        assert_eq!(step(Some((1, 100, 100))), (0, 0));
        assert_eq!(step(Some((1, 110, 96))), (5, -2));
        assert_eq!(step(Some((1, 111, 96))), (0, 0));
        assert_eq!(step(Some((1, 112, 96))), (1, 0), "half pixels add up");
        assert_eq!(step(None), (0, 0));
        assert_eq!(step(Some((2, 900, 900))), (0, 0), "a new finger does not jump");
    }

    #[test]
    fn gyro_only_acts_when_enabled_and_held() {
        // 100 degrees per second to the left and up.
        let turn = State { gyro: [1640, 1640, 0], ..IDLE };
        assert_eq!(map(&Profile::default(), &turn), Frame::default());

        let mut p = Profile::default();
        p.gyro.mode = GyroMode::RightStick;
        let x = map(&p, &turn).xbox;
        assert!((-16400..-16300).contains(&x.right_x) && (16300..16400).contains(&x.right_y), "{x:?}");

        p.gyro.mode = GyroMode::Mouse;
        assert_eq!(Mapper::new(p.clone()).apply(&turn, 0.0105).mouse_move, (-10, -10));
        p.gyro.invert_x = true;
        assert_eq!(Mapper::new(p.clone()).apply(&turn, 0.0105).mouse_move, (10, -10));
        p.gyro.invert_y = true;
        assert_eq!(Mapper::new(p.clone()).apply(&turn, 0.0105).mouse_move, (10, 10));

        p.gyro.hold = Some(Button::L2);
        assert_eq!(map(&p, &turn), Frame::default());
    }

    #[test]
    fn gyro_ignores_noise_and_does_not_overflow() {
        let mut p = Profile::default();
        p.gyro.mode = GyroMode::RightStick;
        assert_eq!(map(&p, &State { gyro: [20, -20, 0], ..IDLE }), Frame::default());
        p.gyro.sensitivity = 20.0;
        let x = map(&p, &State { gyro: [i16::MAX, i16::MIN, 0], ..IDLE }).xbox;
        assert_eq!((x.right_x, x.right_y), (32767, 32767));
    }

    #[test]
    fn trigger_dead_zone_and_inverted_stick() {
        assert_eq!([0, 25, 128, 255].map(|v| pull(v, 0, 100)), [0, 25, 128, 255]);
        assert_eq!([0, 25, 255].map(|v| pull(v, 10, 100)), [0, 0, 255]);
        assert_eq!([0, 63, 127, 128, 255].map(|v| pull(v, 0, 50)), [0, 126, 255, 255, 255]);
        assert!((1..=255).all(|v| pull(v, 10, 60) >= pull(v - 1, 10, 60)));
        let profile = Profile { invert_right_y: true, right_deadzone: 0, ..Default::default() };
        let up = State { right_y: 0, ..IDLE };
        assert_eq!(Mapper::new(profile).apply(&up, 0.0).xbox.right_y, -32767);
    }

    #[test]
    fn response_changes_the_middle_but_not_the_ends() {
        let at = |x, response| stick(x, 128, 5, response).0;
        for response in [Response::Fine, Response::Normal, Response::Quick] {
            assert_eq!((at(255, response), at(130, response), at(0, response)), (32767, 0, -32768), "{response:?}");
            assert_eq!(stick(0, 0, 0, response), (-32768, 32767));
            assert!((130..=255).all(|x| at(x, response) >= at(x - 1, response)));
        }
        assert!(at(190, Response::Fine) < at(190, Response::Normal));
        assert!(at(190, Response::Quick) > at(190, Response::Normal));
    }

    #[test]
    fn sticks_can_be_a_mouse_or_keys() {
        let mut p = Profile { left_use: StickUse::Keys, right_use: StickUse::Mouse, ..Default::default() };
        let state = State { left_x: 255, left_y: 0, right_x: 255, ..IDLE };
        let f = map(&p, &state);
        let held: Vec<u16> = (0..256).filter(|k| f.keys.contains(*k)).collect();
        assert_eq!((held, f.xbox), (vec![0x44, 0x57], XboxState::default()));
        assert_eq!(Mapper::new(p.clone()).apply(&state, 0.01).mouse_move, (12, 0));
        p.right_use = StickUse::Keys;
        assert!(map(&p, &State { right_y: 255, ..IDLE }).keys.contains(0x28));
        assert_eq!(map(&p, &IDLE), Frame::default());
    }

    #[test]
    fn turbo_presses_again_and_again_from_the_first_moment() {
        let mut p = Profile::default();
        p.turbo.extend([Button::Cross, Button::R2]);
        let mut m = Mapper::new(p);
        let mut state = pressing(&[Button::Cross, Button::Circle, Button::R2]);
        state.r2 = 200;
        let seen: Vec<_> = (0..100).map(|_| m.apply(&state, 0.01).xbox).collect();
        assert_eq!((seen[0].buttons, seen[0].right_trigger), (0x3000, 200));
        assert!(seen.iter().all(|x| x.buttons & 0x2000 != 0));
        let presses = seen.windows(2).filter(|w| w[0].buttons & 0x1000 == 0 && w[1].buttons & 0x1000 != 0).count();
        assert!((9..=10).contains(&presses), "{presses} in a second");
        assert!(seen.iter().any(|x| x.right_trigger == 0));
        assert_eq!(m.apply(&IDLE, 0.01), Frame::default());
    }

    /// Runs steps of 10 ms and tells the Xbox buttons after each.
    fn hold(m: &mut Mapper, buttons: &[Button], steps: usize) -> Vec<u16> {
        (0..steps).map(|_| m.apply(&pressing(buttons), 0.01).xbox.buttons).collect()
    }

    #[test]
    fn a_button_can_stay_pressed() {
        let mut p = Profile::default();
        p.set_press(false, Button::Cross, Press::Stays);
        p.set_press(false, Button::R2, Press::Stays);
        let mut m = Mapper::new(p);
        assert_eq!(hold(&mut m, &[Button::Cross], 3), [0x1000; 3]);
        assert_eq!(hold(&mut m, &[], 3), [0x1000; 3]);
        assert_eq!(hold(&mut m, &[Button::Cross], 3), [0; 3]);
        assert_eq!(hold(&mut m, &[], 3), [0; 3]);
        m.apply(&pressing(&[Button::R2]), 0.01);
        assert_eq!(m.apply(&IDLE, 0.01).xbox.right_trigger, 255);
    }

    #[test]
    fn the_second_layer_works_while_its_button_is_held() {
        let mut p = Profile { shift: Some(Button::L1), ..Default::default() };
        p.set_target_in(true, Button::Cross, Target::Y);
        p.set_target_in(true, Button::R2, Target::Rb);
        let mut m = Mapper::new(p);
        assert_eq!(hold(&mut m, &[Button::Cross], 2), [0x1000; 2]);
        // Held from before, it stays what it was; pressed again it is the other one.
        assert_eq!(hold(&mut m, &[Button::Cross, Button::L1], 1), [0x1000]);
        assert_eq!(hold(&mut m, &[Button::L1], 1), [0], "the button for the layer itself does nothing");
        assert_eq!(hold(&mut m, &[Button::Cross, Button::Circle, Button::L1], 1), [0xA000]);
        assert_eq!(hold(&mut m, &[Button::Cross], 1), [0x8000]);
        assert_eq!(hold(&mut m, &[], 1), [0]);
        assert_eq!(hold(&mut m, &[Button::Cross], 1), [0x1000]);
        let pulled = State { r2: 255, ..pressing(&[Button::R2, Button::L1]) };
        m.apply(&IDLE, 0.01);
        m.apply(&pressing(&[Button::L1]), 0.01);
        let x = m.apply(&pulled, 0.01).xbox;
        assert_eq!((x.buttons, x.right_trigger), (0x0200, 0));
    }

    #[test]
    fn a_macro_plays_once_to_its_end() {
        let step = |target, from, to| macros::Step { target, from, to };
        let mut p = Profile::default();
        p.set_target(Button::Up, Target::Macro);
        p.set_macro(false, Button::Up, vec![step(Target::DpadDown, 0, 60), step(Target::A, 50, 100), step(Target::Rt, 50, 100)]);
        let mut m = Mapper::new(p.clone());
        let mut seen = hold(&mut m, &[Button::Up], 2);
        seen.extend(hold(&mut m, &[], 14));
        let want = [vec![0x0002; 5], vec![0x1002], vec![0x1000; 4], vec![0; 6]].concat();
        assert_eq!(seen, want);
        // Held, it still plays only once, unless it is told to repeat.
        let presses = |all: Vec<u16>| all.windows(2).filter(|w| w[0] & 0x1000 == 0 && w[1] & 0x1000 != 0).count();
        assert_eq!(presses(hold(&mut m, &[Button::Up], 100)), 1);
        p.set_press(false, Button::Up, Press::Turbo);
        let mut m = Mapper::new(p.clone());
        assert_eq!(presses(hold(&mut m, &[Button::Up], 100)), 6);
        p.set_press(false, Button::Up, Press::Stays);
        let mut m = Mapper::new(p);
        hold(&mut m, &[Button::Up], 2);
        assert!(presses(hold(&mut m, &[], 100)) >= 6);
        hold(&mut m, &[Button::Up], 1);
        assert!(hold(&mut m, &[], 100)[20..].iter().all(|b| *b == 0));
        // Even the slowest steps skip nothing.
        let mut m = Mapper::new(Profile::default());
        m.profile.set_target(Button::Up, Target::Macro);
        m.profile.set_macro(false, Button::Up, vec![step(Target::A, 0, 50), step(Target::B, 50, 100), step(Target::X, 100, 150)]);
        let seen: Vec<u16> = (0..6).map(|_| m.apply(&pressing(&[Button::Up]), 0.05).xbox.buttons).collect();
        assert_eq!(seen, [0x1000, 0x2000, 0x4000, 0, 0, 0]);
    }

    #[test]
    fn a_button_keeps_working_until_its_macro_is_recorded() {
        let mut p = Profile { shift: Some(Button::L1), ..Default::default() };
        p.set_target(Button::Cross, Target::Macro);
        p.set_press(false, Button::Cross, Press::Stays);
        p.set_target(Button::Circle, Target::Y);
        p.set_target_in(true, Button::Circle, Target::Macro);
        let mut m = Mapper::new(p);
        assert_eq!(hold(&mut m, &[Button::Cross], 3), [0x1000; 3]);
        assert_eq!(hold(&mut m, &[], 2), [0; 2]);
        hold(&mut m, &[Button::L1], 1);
        assert_eq!(hold(&mut m, &[Button::L1, Button::Circle], 3), [0x8000; 3]);
    }

    #[test]
    fn a_ps4_controller_also_gets_motion_and_touch() {
        let touch = Some([Some(Touch { id: 1, x: 5, y: 6 }), None]);
        let state = State { gyro: [1, 2, 3], accel: [4, 5, 6], touch, ..pressing(&[Button::Touchpad]) };
        assert_eq!(map(&Profile::default(), &state).motion, Motion::default());
        let p = Profile { seen_as: Kind::Ps4, ..Default::default() };
        let want = Motion { gyro: [1, 2, 3], accel: [4, 5, 6], touch: touch.unwrap(), touch_click: true };
        assert_eq!(map(&p, &state).motion, want);
    }

    #[test]
    fn swipes_press_the_arrows() {
        let mut p = Profile::default();
        p.touchpad.swipes = true;
        let mut m = Mapper::new(p);
        let mut at = |x, y| {
            let touch = Some([Some(Touch { id: 1, x, y }), None]);
            m.apply(&State { touch, ..IDLE }, 0.04).xbox.buttons
        };
        assert_eq!([at(500, 500), at(600, 500), at(800, 520), at(820, 520), at(820, 520), at(820, 520)], [0, 0, 8, 8, 0, 0]);
        assert_eq!([at(820, 200), at(820, 200), at(820, 200), at(820, 200), at(500, 200)], [1, 1, 0, 0, 4]);
        m.apply(&State { touch: Some([None; 2]), ..IDLE }, 1.0);
        let jump = State { touch: Some([Some(Touch { id: 2, x: 1500, y: 900 }), None]), ..IDLE };
        assert_eq!(m.apply(&jump, 0.04).xbox.buttons, 0, "a new finger is no swipe");
    }

    #[test]
    fn a_button_opens_a_program_once_it_is_chosen() {
        let mut p = Profile { shift: Some(Button::L1), ..Default::default() };
        p.set_target(Button::Cross, Target::Program);
        let pressed = pressing(&[Button::Cross]);
        assert_eq!((map(&p, &pressed).open, map(&p, &pressed).xbox.buttons), (None, 0x1000));
        p.set_program(false, Button::Cross, "a.exe".into());
        let f = map(&p, &pressed);
        assert_eq!((f.open, f.xbox.buttons), (Some((When::Normal, Button::Cross)), 0));
        p.set_target_in(true, Button::Circle, Target::Program);
        p.set_program(true, Button::Circle, "b.exe".into());
        assert_eq!(map(&p, &pressing(&[Button::L1, Button::Circle])).open, Some((When::Second, Button::Circle)));
    }

    #[test]
    fn shortcuts_and_wheel() {
        let mut p = Profile::default();
        p.set_target(Button::Share, Target::Screenshot);
        p.set_target(Button::Mute, Target::NextMode);
        p.set_target(Button::Up, Target::WheelUp);
        let f = map(&p, &pressing(&[Button::Share, Button::Mute]));
        assert!(f.keys.contains(keys::WINDOWS) && f.keys.contains(keys::PRINT_SCREEN) && f.next_mode);
        let mut m = Mapper::new(p);
        let turns: i32 = (0..100).map(|_| m.apply(&pressing(&[Button::Up]), 0.01).wheel).sum();
        assert!((11 * NOTCH..=13 * NOTCH).contains(&turns), "{turns}");
    }

    #[test]
    fn touchpad_taps_and_scrolls_like_a_laptop() {
        let mut p = Profile::default();
        p.touchpad.mouse = true;
        let run = |steps: &[[Option<(u8, u16, u16)>; 2]], seconds: f32| {
            let mut m = Mapper::new(p.clone());
            let steps = steps.iter().map(|s| s.map(|f| f.map(|(id, x, y)| Touch { id, x, y })));
            steps.map(|touch| m.apply(&State { touch: Some(touch), ..IDLE }, seconds)).collect::<Vec<_>>()
        };
        let (one, two, none) = ([Some((1, 500, 500)), None], [Some((1, 500, 500)), Some((2, 900, 500))], [None; 2]);
        let tap = run(&[one, one, none, none, none, none, none], 0.025);
        assert_eq!(tap.iter().map(|f| f.mouse_left).collect::<Vec<_>>(), [false, false, true, true, false, false, false]);
        assert!(run(&[one, two, one, none], 0.02)[3].mouse_right);
        assert!(!run(&[one, one, none], 0.2)[2].mouse_left, "resting is not a tap");
        assert!(!run(&[one, [Some((1, 600, 500)), None], none], 0.02)[2].mouse_left, "sliding is not a tap");
        let down = [Some((1, 500, 600)), Some((2, 900, 600))];
        let scroll = run(&[two, down], 0.02)[1];
        assert_eq!((scroll.wheel, scroll.mouse_move), (150, (0, 0)));
        let press = State { touch: Some([None; 2]), ..pressing(&[Button::Touchpad]) };
        assert!(map(&p, &press).mouse_left);
    }

    #[test]
    fn a_button_can_do_more_when_pressed_twice_or_for_long() {
        let mut p = Profile::default();
        p.set_target_in(When::Twice, Button::Cross, Target::B);
        p.set_target_in(When::Long, Button::Cross, Target::X);
        p.set_target_in(When::Long, Button::R2, Target::Y);
        // Pressed and let go in turns, for this many steps of 10 ms.
        let run = |button: Button, steps: &[usize]| {
            let mut m = Mapper::new(p.clone());
            let mut seen = vec![];
            for (i, steps) in steps.iter().enumerate() {
                let pressed = [button];
                seen.extend(hold(&mut m, if i % 2 == 0 { &pressed[..] } else { &[] }, *steps));
            }
            seen.dedup();
            seen
        };
        assert_eq!(run(Button::Cross, &[5, 60]), [0, 0x1000, 0], "once");
        assert_eq!(run(Button::Cross, &[5, 5, 5, 60]), [0, 0x2000, 0], "twice");
        assert_eq!(run(Button::Cross, &[80, 60]), [0, 0x4000, 0], "long");
        assert_eq!(run(Button::Cross, &[5, 50, 5, 60]), [0, 0x1000, 0, 0x1000, 0], "twice, but slowly");
        assert_eq!(run(Button::R2, &[80, 60]), [0, 0x8000, 0]);
        // Nothing else waits, and L2 or R2 is all or nothing.
        assert_eq!(run(Button::Circle, &[1]), [0x2000]);
        let mut m = Mapper::new(p.clone());
        let pulled = State { r2: 90, ..pressing(&[Button::R2]) };
        assert_eq!(m.apply(&pulled, 0.01).xbox.right_trigger, 0);
        assert_eq!(m.apply(&IDLE, 0.01).xbox.right_trigger, 255);
    }

    /// Every button and movement, for all four jobs, at the speed of a cable and of slow Bluetooth.
    #[test]
    fn every_button_does_every_job() {
        const KEY: u16 = 0x20;
        let turned = |b: Button| match b {
            Button::LeftStickUp => State { left_y: 0, ..IDLE },
            Button::LeftStickDown => State { left_y: 255, ..IDLE },
            Button::LeftStickLeft => State { left_x: 0, ..IDLE },
            Button::LeftStickRight => State { left_x: 255, ..IDLE },
            Button::RightStickUp => State { right_y: 0, ..IDLE },
            Button::RightStickDown => State { right_y: 255, ..IDLE },
            Button::RightStickLeft => State { right_x: 0, ..IDLE },
            Button::RightStickRight => State { right_x: 255, ..IDLE },
            Button::Together1 => pressing(&[Button::Circle, Button::Triangle]),
            Button::Together2 => pressing(&[Button::Cross, Button::Circle]),
            b => State { l2: if b == Button::L2 { 255 } else { 0 }, r2: if b == Button::R2 { 255 } else { 0 }, ..pressing(&[b]) },
        };
        let moves = [
            Button::LeftStickUp, Button::LeftStickDown, Button::LeftStickLeft, Button::LeftStickRight,
            Button::RightStickUp, Button::RightStickDown, Button::RightStickLeft, Button::RightStickRight,
            Button::Together1, Button::Together2,
        ];
        for step in [0.004, 0.0294] {
            for &button in Button::REAL.iter().chain(&moves) {
                let shift = if button == Button::L1 { Button::R1 } else { Button::L1 };
                for job in When::ALL {
                    let mut p = Profile { shift: (job == When::Second).then_some(shift), ..Default::default() };
                    p.together.insert(Button::Together1, [Button::Circle, Button::Triangle].into());
                    p.together.insert(Button::Together2, [Button::Cross, Button::Circle].into());
                    p.set_target_in(job, button, Target::Key(KEY));
                    // How often the key goes down, for this many seconds pressed and not pressed in turns.
                    let run = |held: bool, times: &[f32]| {
                        let mut m = Mapper::new(p.clone());
                        let (mut before, mut count) = (false, 0);
                        for (i, time) in times.iter().chain(&[1.0]).enumerate() {
                            for _ in 0..(time / step).ceil() as usize {
                                let mut state = if i % 2 == times.len() % 2 { IDLE } else { turned(button) };
                                if held {
                                    state.buttons.insert(shift);
                                }
                                let now = m.apply(&state, step).keys.contains(KEY);
                                count += usize::from(now && !before);
                                before = now;
                            }
                        }
                        assert!(!before, "{job:?} {button:?} is let go in the end");
                        count
                    };
                    let (once, twice, long) = (&[0.09][..], &[0.09, 0.12, 0.09][..], &[0.7][..]);
                    let seen = [run(false, once), run(false, twice), run(false, long), run(true, once)];
                    let want = match job {
                        When::Normal => [1, 2, 1, 1],
                        When::Twice => [0, 1, 0, 0],
                        When::Long => [0, 0, 1, 0],
                        When::Second => [0, 0, 0, 1],
                    };
                    assert_eq!(seen, want, "{job:?} {button:?} every {step} s");
                }
            }
        }
    }

    #[test]
    fn directions_of_a_stick_can_be_buttons() {
        let mut p = Profile { left_deadzone: 0, right_deadzone: 0, ..Default::default() };
        p.set_target(Button::LeftStickUp, Target::Key(0x20));
        p.set_target(Button::RightStickLeft, Target::LsLeft);
        p.set_target(Button::Up, Target::RsUp);
        let f = map(&p, &State { left_y: 0, left_x: 255, ..IDLE });
        assert!(f.keys.contains(0x20));
        assert_eq!((f.xbox.left_x, f.xbox.left_y), (32767, 0), "the other directions stay");
        assert_eq!(map(&p, &State { left_y: 255, ..IDLE }).xbox.left_y, -32767);
        assert!(!map(&p, &State { left_y: 100, ..IDLE }).keys.contains(0x20), "only when it is far enough");
        let f = map(&p, &State { right_x: 64, ..IDLE });
        assert!((-16500..-16300).contains(&f.xbox.left_x) && f.xbox.right_x == 0, "as strong as it is pushed: {:?}", f.xbox);
        assert_eq!(map(&p, &pressing(&[Button::Up])).xbox.right_y, 32767);
        // Only in the second layer, it is a stick the rest of the time.
        let mut p = Profile { shift: Some(Button::L1), ..Default::default() };
        p.set_target_in(true, Button::LeftStickUp, Target::A);
        let up = State { left_y: 0, ..IDLE };
        assert_eq!((map(&p, &up).xbox.left_y, map(&p, &up).xbox.buttons), (32767, 0));
        let f = map(&p, &State { left_y: 0, ..pressing(&[Button::L1]) });
        assert_eq!((f.xbox.left_y, f.xbox.buttons), (0, 0x1000));
    }

    #[test]
    fn sticks_can_go_the_other_way() {
        let p = Profile { invert_left_x: true, invert_left_y: true, invert_right_x: true, ..Default::default() };
        let x = map(&p, &State { left_x: 255, left_y: 0, right_x: 0, right_y: 0, ..IDLE }).xbox;
        assert!(x.left_x < -30000 && x.left_y < -30000 && x.right_x > 30000 && x.right_y > 30000, "{x:?}");
    }

    #[test]
    fn parts_of_the_touchpad_and_tilting_can_be_buttons() {
        let mut p = Profile { seen_as: Kind::Ps4, ..Default::default() };
        p.set_target(Button::TouchRight, Target::B);
        p.set_target(Button::TouchTwo, Target::X);
        p.set_target(Button::TouchUpper, Target::Y);
        let finger = |id, x, y| Some(Touch { id, x, y });
        let click = |m: &mut Mapper, touch| {
            let f = m.apply(&State { touch: Some(touch), ..pressing(&[Button::Touchpad]) }, 0.01);
            (f.xbox.buttons, f.motion.touch_click)
        };
        let new = || Mapper::new(p.clone());
        assert_eq!(click(&mut new(), [finger(1, 300, 600), None]), (0, true), "nothing given there");
        assert_eq!(click(&mut new(), [finger(1, 300, 600), finger(2, 900, 600)]), (0x4000, false));
        assert_eq!(click(&mut new(), [finger(1, 300, 100), None]), (0x8000, false));
        let mut m = new();
        assert_eq!(click(&mut m, [finger(1, 1500, 600), None]), (0x2000, false));
        assert_eq!(click(&mut m, [finger(1, 200, 100), None]), (0x2000, false), "the same until it is let go");

        p.set_target(Button::SwipeLeft, Target::A);
        p.set_target(Button::TiltLeft, Target::Lb);
        p.set_target(Button::TiltUp, Target::Rb);
        let mut m = Mapper::new(p.clone());
        let mut at = |x| m.apply(&State { touch: Some([finger(1, x, 500), None]), ..IDLE }, 0.04).xbox.buttons;
        assert_eq!([at(1500), at(1100), at(1100), at(1100)], [0, 0x1000, 0x1000, 0]);
        assert_eq!([at(1600), at(1600), at(1600)], [0; 3], "to the right there is nothing");
        let tilted = |accel| map(&p, &State { accel, ..IDLE }).xbox.buttons;
        assert_eq!([tilted([0, 8192, 0]), tilted([6000, 5500, 0]), tilted([-6000, 5500, 0]), tilted([0, 5500, -6000])], [0, 0x0100, 0, 0x0200]);
    }

    #[test]
    fn buttons_can_move_the_mouse_and_use_all_of_its_buttons() {
        let mut p = Profile::default();
        p.set_target(Button::Up, Target::MoveUp);
        p.set_target(Button::Right, Target::MoveRight);
        p.set_target(Button::L1, Target::MouseBack);
        p.set_target(Button::Mute, Target::Battery);
        let mut m = Mapper::new(p);
        let state = pressing(&[Button::Up, Button::Right, Button::L1, Button::Mute]);
        let moved = (0..100).map(|_| m.apply(&state, 0.01).mouse_move).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        assert!((460..485).contains(&moved.0) && moved.1 == -moved.0, "{moved:?}");
        let f = m.apply(&state, 0.01);
        assert_eq!((f.mouse_back, f.mouse_forward, f.battery, f.xbox), (true, false, true, XboxState::default()));
    }

    #[test]
    fn several_buttons_together_are_one_and_not_themselves() {
        let mut p = Profile { trigger_deadzone: 0, ..Default::default() };
        let all = [Button::L2, Button::R1, Button::Cross];
        p.together.insert(Button::Together1, all.into());
        let pulled = |buttons: &[Button]| State { l2: if buttons.contains(&Button::L2) { 255 } else { 0 }, ..pressing(buttons) };
        // Without a job it changes nothing.
        let usual = map(&p, &pulled(&all)).xbox;
        assert_eq!((usual.buttons, usual.left_trigger), (xi::XINPUT_GAMEPAD_A | xi::XINPUT_GAMEPAD_RIGHT_SHOULDER, 255));

        p.set_target(Button::Together1, Target::Key(0x20));
        let mut m = Mapper::new(p);
        let mut run = |buttons: &[Button]| {
            let f = m.apply(&pulled(buttons), 0.01);
            (f.keys.contains(0x20), f.xbox.buttons, f.xbox.left_trigger)
        };
        for _ in 0..5 {
            assert_eq!(run(&all[..2]), (false, 0, 0), "the third one can still come");
        }
        assert_eq!(run(&all[..2]), (false, xi::XINPUT_GAMEPAD_RIGHT_SHOULDER, 255));
        assert_eq!(run(&all), (true, 0, 0));
        assert_eq!(run(&[Button::L2, Button::R1, Button::Cross, Button::Circle]), (true, xi::XINPUT_GAMEPAD_B, 0));
        assert_eq!(run(&all[1..]), (false, 0, 0), "the rest stays quiet until it is let go");
        assert_eq!(run(&[Button::R1]), (false, 0, 0));
        assert_eq!(run(&[]), (false, 0, 0));
        // Alone and short, it still arrives. Others do not wait at all.
        assert_eq!(run(&[Button::R1]), (false, 0, 0));
        for _ in 0..6 {
            assert_eq!(run(&[]), (false, xi::XINPUT_GAMEPAD_RIGHT_SHOULDER, 0));
        }
        run(&[]);
        assert_eq!(run(&[]), (false, 0, 0));
        assert_eq!(run(&[Button::Circle]), (false, xi::XINPUT_GAMEPAD_B, 0));
    }

    /// What the user had, pressed like people do it: one button a little after the other.
    #[test]
    fn buttons_together_never_reach_the_game_as_themselves() {
        let mut p = Profile { seen_as: Kind::Ps4, ..Default::default() };
        p.together.insert(Button::Together1, [Button::Circle, Button::Triangle].into());
        p.together.insert(Button::Together2, [Button::Cross, Button::Circle].into());
        p.set_target(Button::Together1, Target::X);
        p.set_target(Button::Together2, Target::Y);
        for step in [0.004, 0.0294] {
            for (first, second, want, all) in [
                (Button::Circle, Button::Triangle, 0x4000, Button::Together1), (Button::Triangle, Button::Circle, 0x4000, Button::Together1),
                (Button::Cross, Button::Circle, 0x8000, Button::Together2), (Button::Circle, Button::Cross, 0x8000, Button::Together2),
            ] {
                let mut m = Mapper::new(p.clone());
                let mut seen = vec![];
                for _ in 0..3 {
                    for (buttons, time) in [(&[first][..], 0.028), (&[first, second], 0.12), (&[second], 0.03), (&[], 0.15)] {
                        for _ in 0..(time / step as f64).ceil() as usize {
                            seen.push(m.apply(&pressing(buttons), step).xbox.buttons);
                        }
                    }
                    assert_eq!(m.take_worked(), Some((When::Normal, all)));
                }
                seen.dedup();
                assert_eq!(seen, [0, want, 0, want, 0, want, 0], "{first:?} {second:?} {step}");
            }
        }
    }

    #[test]
    fn a_held_button_can_change_the_light_the_shaking_and_the_mouse() {
        let mut p = Profile { right_use: StickUse::Mouse, right_deadzone: 0, ..Default::default() };
        p.set_extra(Button::L1, Extra { light: Some([1, 2, 3]), rumble: 30, mouse: 0.5 });
        p.set_extra(Button::R1, Extra { light: None, rumble: 60, mouse: 1.0 });
        let run = |buttons: &[Button]| {
            let mut m = Mapper::new(p.clone());
            let state = State { right_x: 255, ..pressing(buttons) };
            let moved: i32 = (0..100).map(|_| m.apply(&state, 0.01).mouse_move.0).sum();
            let f = m.apply(&state, 0.01);
            (f.light, f.shake, moved)
        };
        let (light, shake, all) = run(&[]);
        assert_eq!((light, shake), (None, 0));
        let (light, shake, half) = run(&[Button::L1, Button::R1]);
        assert_eq!((light, shake), (Some([1, 2, 3]), 60));
        assert!((all / 2 - half).abs() < 3, "{all} {half}");
    }

    #[test]
    fn tapping_and_then_holding_pulls_something_along() {
        let mut p = Profile::default();
        p.touchpad.mouse = true;
        let mut m = Mapper::new(p);
        let mut run = |finger: Option<(u8, u16)>, steps: usize| {
            let touch = Some([finger.map(|(id, x)| Touch { id, x, y: 500 }), None]);
            let mut seen: Vec<bool> = (0..steps).map(|_| m.apply(&State { touch, ..IDLE }, 0.01).mouse_left).collect();
            seen.dedup();
            seen
        };
        assert_eq!(run(Some((1, 500)), 5), [false]);
        assert_eq!(run(None, 10), [true, false], "the tap");
        assert_eq!(run(Some((2, 510)), 30), [true], "held as long as the finger is there");
        assert_eq!(run(Some((2, 700)), 30), [true]);
        assert_eq!(run(None, 40), [false], "and no click after it");
        assert_eq!(run(Some((3, 500)), 30), [false]);
    }
}
