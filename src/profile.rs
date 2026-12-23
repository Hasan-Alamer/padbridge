//! User settings, stored as one TOML file per profile.

use crate::keys;
use crate::macros::{self, Step};
use crate::report::Button;
use crate::sticks::Calibration;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// What a button does.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    None,
    A,
    B,
    X,
    Y,
    Lb,
    Rb,
    Lt,
    Rt,
    Back,
    Start,
    Guide,
    LeftStick,
    RightStick,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    MouseLeft,
    MouseRight,
    MouseMiddle,
    WheelUp,
    WheelDown,
    /// Windows+Print Screen, which saves a picture of the screen.
    Screenshot,
    /// Alt+Tab, for as long as the button is held.
    SwitchWindow,
    /// The next set of settings of this controller.
    NextMode,
    /// Turns the controller off, over Bluetooth.
    TurnOff,
    /// Several buttons one after the other; see `macros`.
    Macro,
    /// Opens a program; see `programs`.
    Program,
    /// The light shows how full the battery is, for a moment.
    Battery,
    /// The buttons at the side of a mouse.
    MouseBack,
    MouseForward,
    /// Moves the mouse for as long as the button is held.
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    /// Pushes a stick that games see.
    LsUp,
    LsDown,
    LsLeft,
    LsRight,
    RsUp,
    RsDown,
    RsLeft,
    RsRight,
    /// A keyboard key, as a Windows virtual key code from `keys::ALL`.
    Key(u16),
}

impl Target {
    /// Everything except the keyboard keys.
    pub const ALL: [(Target, &'static str); 44] = [
        (Target::None, "Nothing"),
        (Target::A, "A"),
        (Target::B, "B"),
        (Target::X, "X"),
        (Target::Y, "Y"),
        (Target::Lb, "LB"),
        (Target::Rb, "RB"),
        (Target::Lt, "LT"),
        (Target::Rt, "RT"),
        (Target::Back, "Back"),
        (Target::Start, "Start"),
        (Target::Guide, "Guide"),
        (Target::LeftStick, "Left stick click"),
        (Target::RightStick, "Right stick click"),
        (Target::DpadUp, "D-pad up"),
        (Target::DpadDown, "D-pad down"),
        (Target::DpadLeft, "D-pad left"),
        (Target::DpadRight, "D-pad right"),
        (Target::MouseLeft, "Mouse left button"),
        (Target::MouseRight, "Mouse right button"),
        (Target::MouseMiddle, "Mouse middle button"),
        (Target::WheelUp, "Scroll up"),
        (Target::WheelDown, "Scroll down"),
        (Target::Screenshot, "Screenshot"),
        (Target::SwitchWindow, "Switch window (Alt+Tab)"),
        (Target::NextMode, "Next mode"),
        (Target::TurnOff, "Turn off the controller"),
        (Target::Macro, "Macro"),
        (Target::Program, "Open a program"),
        (Target::Battery, "Show the battery"),
        (Target::MouseBack, "Mouse back button"),
        (Target::MouseForward, "Mouse forward button"),
        (Target::MoveUp, "Move the mouse up"),
        (Target::MoveDown, "Move the mouse down"),
        (Target::MoveLeft, "Move the mouse left"),
        (Target::MoveRight, "Move the mouse right"),
        (Target::LsUp, "Left stick up"),
        (Target::LsDown, "Left stick down"),
        (Target::LsLeft, "Left stick left"),
        (Target::LsRight, "Left stick right"),
        (Target::RsUp, "Right stick up"),
        (Target::RsDown, "Right stick down"),
        (Target::RsLeft, "Right stick left"),
        (Target::RsRight, "Right stick right"),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Target::Key(code) => keys::name(code).unwrap_or(""),
            _ => Self::ALL.iter().find(|(t, _)| *t == self).map_or("", |(_, name)| name),
        }
    }

    pub fn default_for(button: Button) -> Target {
        match button {
            Button::Cross => Target::A,
            Button::Circle => Target::B,
            Button::Square => Target::X,
            Button::Triangle => Target::Y,
            Button::L1 => Target::Lb,
            Button::R1 => Target::Rb,
            Button::L2 => Target::Lt,
            Button::R2 => Target::Rt,
            Button::Share => Target::Back,
            Button::Options => Target::Start,
            Button::Ps => Target::Guide,
            Button::L3 => Target::LeftStick,
            Button::R3 => Target::RightStick,
            Button::Up => Target::DpadUp,
            Button::Down => Target::DpadDown,
            Button::Left => Target::DpadLeft,
            Button::Right => Target::DpadRight,
            // Until they are given something, these stay a part of the stick or the touchpad.
            _ => Target::None,
        }
    }
}

/// What holding a button does.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Press {
    #[default]
    Normal,
    /// Presses again and again.
    Turbo,
    /// Stays pressed until the button is pressed again.
    Stays,
}

/// Which of its jobs a button does.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum When {
    #[default]
    Normal,
    /// While the button for the second layer is held.
    Second,
    /// Pressed twice, one soon after the other.
    Twice,
    /// Held for a while.
    Long,
}

impl When {
    pub const ALL: [When; 4] = [When::Normal, When::Twice, When::Long, When::Second];
}

impl From<bool> for When {
    fn from(second: bool) -> When {
        if second { When::Second } else { When::Normal }
    }
}

/// Everything about what a button does.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Action<'a> {
    pub target: Target,
    pub press: Press,
    /// Only for `Target::Macro`.
    pub steps: &'a [Step],
    /// Only for `Target::Program`; empty while none is chosen.
    pub program: &'a str,
}

/// What the buttons do instead, for one of the other jobs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layer {
    pub turbo: BTreeSet<Button>,
    pub stays: BTreeSet<Button>,
    /// The others are not in here.
    pub buttons: BTreeMap<Button, Target>,
    pub macros: BTreeMap<Button, Vec<Step>>,
    pub programs: BTreeMap<Button, String>,
}

/// Which controller games get to see.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Xbox,
    /// For games that show PlayStation buttons or use motion and touch.
    Ps4,
    /// None at all: only the keyboard and the mouse.
    None,
}

/// What a stick does.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StickUse {
    #[default]
    Stick,
    Mouse,
    /// W A S D for the left stick and the arrows for the right one.
    Keys,
}

/// How a stick answers when it is moved a little.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    /// Small movements do less, for aiming.
    Fine,
    #[default]
    Normal,
    /// Small movements do more.
    Quick,
}

/// How L2 and R2 of a PS5 controller feel.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feel {
    #[default]
    Off,
    /// Resistance all the way.
    Firm,
    /// Like the trigger of a gun.
    Click,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GyroMode {
    #[default]
    Off,
    RightStick,
    Mouse,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gyro {
    pub mode: GyroMode,
    pub sensitivity: f32,
    /// Only active while this button is held; always active if absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<Button>,
    /// Some controllers of other brands report turning the wrong way round.
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for Gyro {
    fn default() -> Gyro {
        Gyro { mode: GyroMode::Off, sensitivity: 1.0, hold: None, invert_x: false, invert_y: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touchpad {
    pub mouse: bool,
    /// Swipes press the arrows of the D-pad.
    pub swipes: bool,
    pub sensitivity: f32,
}

impl Default for Touchpad {
    fn default() -> Touchpad {
        Touchpad { mouse: false, swipes: false, sensitivity: 1.0 }
    }
}

/// What else happens while a button is held.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Extra {
    /// The light has this colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<[u8; 3]>,
    /// The controller shakes this strongly, in percent.
    pub rumble: u8,
    /// The mouse is this many times as fast.
    pub mouse: f32,
}

impl Default for Extra {
    fn default() -> Extra {
        Extra { light: None, rumble: 0, mouse: 1.0 }
    }
}

/// The longest name of a mode, in letters.
pub const NAME: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// What the user calls this mode; empty if only its number is used.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// A program that is opened when this mode is chosen.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub launch: String,
    pub lightbar: [u8; 3],
    /// The light goes through all colours instead.
    pub rainbow: bool,
    /// The light goes from green to red with the battery instead.
    pub battery_light: bool,
    /// The light comes and goes slowly while the controller is charging.
    pub breathe: bool,
    /// Strength in percent.
    pub rumble: u8,
    /// Percent of the stick's range.
    pub left_deadzone: u8,
    pub right_deadzone: u8,
    /// Percent of the way L2 and R2 go before anything happens.
    pub trigger_deadzone: u8,
    /// Percent of the way L2 and R2 go until they count as fully pulled.
    pub trigger_full: u8,
    pub trigger_feel: Feel,
    pub left_use: StickUse,
    pub right_use: StickUse,
    /// Speed of a stick that moves the mouse.
    pub stick_mouse: f32,
    pub response: Response,
    /// Left and right, or up and down, swapped on a stick.
    pub invert_left_x: bool,
    pub invert_left_y: bool,
    pub invert_right_x: bool,
    pub invert_right_y: bool,
    /// Turns the controller off after this many minutes without use; 0 never does.
    pub idle_off: u8,
    /// Leaves Bluetooth when a cable is plugged in, which charges faster.
    pub quick_charge: bool,
    /// The light blinks red when the battery is nearly empty.
    pub low_battery_blink: bool,
    /// Programs, like `game.exe`, that switch to these settings while they are in front.
    pub games: Vec<String>,
    /// Buttons that press again and again while they are held.
    pub turbo: BTreeSet<Button>,
    /// Buttons that stay pressed until they are pressed again.
    pub stays: BTreeSet<Button>,
    pub seen_as: Kind,
    /// While this button is held, the others do what is in `second`. It does nothing else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shift: Option<Button>,
    /// Buttons that differ from the default layout.
    pub buttons: BTreeMap<Button, Target>,
    pub macros: BTreeMap<Button, Vec<Step>>,
    pub programs: BTreeMap<Button, String>,
    pub second: Layer,
    /// What buttons do when they are pressed twice, or held for a while.
    pub twice: Layer,
    pub long: Layer,
    /// The buttons that count as one when they are all held.
    pub together: BTreeMap<Button, BTreeSet<Button>>,
    pub extras: BTreeMap<Button, Extra>,
    pub gyro: Gyro,
    pub touchpad: Touchpad,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile {
            name: String::new(),
            launch: String::new(),
            lightbar: [0, 0, 120],
            rainbow: false,
            battery_light: false,
            breathe: false,
            rumble: 100,
            // Worn sticks rest slightly off centre; without this, characters walk by themselves.
            left_deadzone: 5,
            right_deadzone: 5,
            trigger_deadzone: 0,
            trigger_full: 100,
            trigger_feel: Feel::Off,
            left_use: StickUse::Stick,
            right_use: StickUse::Stick,
            stick_mouse: 1.0,
            response: Response::Normal,
            invert_left_x: false,
            invert_left_y: false,
            invert_right_x: false,
            invert_right_y: false,
            idle_off: 0,
            quick_charge: false,
            low_battery_blink: true,
            games: Vec::new(),
            turbo: BTreeSet::new(),
            stays: BTreeSet::new(),
            seen_as: Kind::Xbox,
            shift: None,
            buttons: BTreeMap::new(),
            macros: BTreeMap::new(),
            programs: BTreeMap::new(),
            second: Layer::default(),
            twice: Layer::default(),
            long: Layer::default(),
            together: BTreeMap::new(),
            extras: BTreeMap::new(),
            gyro: Gyro::default(),
            touchpad: Touchpad::default(),
        }
    }
}

pub const MAX_DEADZONE: u8 = 90;
pub const SENSITIVITY: std::ops::RangeInclusive<f32> = 0.1..=10.0;

impl Profile {
    /// The settings of another mode or of a file, but still this mode: what it is called and what
    /// it belongs to do not change.
    pub fn like(&self, other: Profile) -> Profile {
        Profile { name: self.name.clone(), launch: self.launch.clone(), games: self.games.clone(), ..other }
    }

    pub fn extra(&self, button: Button) -> Extra {
        self.extras.get(&button).copied().unwrap_or_default()
    }

    pub fn set_extra(&mut self, button: Button, extra: Extra) {
        if extra == Extra::default() {
            self.extras.remove(&button);
        } else {
            self.extras.insert(button, extra);
        }
    }

    pub fn target(&self, button: Button) -> Target {
        let changed = self.buttons.get(&button).copied();
        changed.unwrap_or_else(|| Target::default_for(button))
    }

    pub fn set_target(&mut self, button: Button, target: Target) {
        if target == Target::default_for(button) {
            self.buttons.remove(&button);
        } else {
            self.buttons.insert(button, target);
        }
    }

    fn layer(&self, when: When) -> Option<&Layer> {
        match when {
            When::Normal => None,
            When::Second => Some(&self.second),
            When::Twice => Some(&self.twice),
            When::Long => Some(&self.long),
        }
    }

    fn layer_mut(&mut self, when: When) -> Option<&mut Layer> {
        match when {
            When::Normal => None,
            When::Second => Some(&mut self.second),
            When::Twice => Some(&mut self.twice),
            When::Long => Some(&mut self.long),
        }
    }

    /// Whether a button was given something of its own for this.
    pub fn has(&self, when: When, button: Button) -> bool {
        match self.layer(when) {
            Some(layer) => layer.buttons.contains_key(&button),
            None => self.target(button) != Target::default_for(button),
        }
    }

    /// The jobs that count now.
    fn jobs(&self) -> impl Iterator<Item = When> + '_ {
        When::ALL.into_iter().filter(|w| *w != When::Second || self.shift.is_some())
    }

    /// Whether a button is in any way not as usual for this.
    pub fn is_changed(&self, when: When, button: Button) -> bool {
        let normal = || {
            let unused = || !self.jobs().any(|w| self.has(w, button));
            self.extras.contains_key(&button) || self.turbo.contains(&button) || self.stays.contains(&button)
                || self.together.contains_key(&button) && unused()
        };
        self.jobs().any(|w| w == when) && (self.has(when, button) || when == When::Normal && normal())
    }

    /// Everything that `is_changed`.
    pub fn changes(&self) -> Vec<(When, Button)> {
        let buttons = Button::ALL.iter().filter(|b| Some(**b) != self.shift);
        buttons.flat_map(|b| self.jobs().map(|w| (w, *b))).filter(|(w, b)| self.is_changed(*w, *b)).collect()
    }

    /// Makes a button as usual for this.
    pub fn forget(&mut self, when: When, button: Button) {
        let (buttons, macros, programs, turbo, stays) = match self.layer_mut(when) {
            Some(l) => (&mut l.buttons, &mut l.macros, &mut l.programs, &mut l.turbo, &mut l.stays),
            None => (&mut self.buttons, &mut self.macros, &mut self.programs, &mut self.turbo, &mut self.stays),
        };
        buttons.remove(&button);
        macros.remove(&button);
        programs.remove(&button);
        turbo.remove(&button);
        stays.remove(&button);
        if when == When::Normal {
            self.extras.remove(&button);
        }
        if !self.extras.contains_key(&button) && !self.jobs().any(|w| self.has(w, button)) {
            self.together.remove(&button);
        }
    }

    /// What a button does. While the button for the second layer is held, that is the same as
    /// always unless it was given something else.
    pub fn action(&self, when: impl Into<When>, button: Button) -> Action<'_> {
        let when = when.into();
        let (target, macros, programs, turbo, stays) = match self.layer(when).and_then(|l| Some((l, *l.buttons.get(&button)?))) {
            Some((l, target)) => (target, &l.macros, &l.programs, &l.turbo, &l.stays),
            None if matches!(when, When::Twice | When::Long) => {
                return Action { target: Target::None, press: Press::Normal, steps: &[], program: "" };
            }
            None => (self.target(button), &self.macros, &self.programs, &self.turbo, &self.stays),
        };
        let press = match () {
            // Once each time is enough.
            () if target == Target::Program => Press::Normal,
            () if turbo.contains(&button) => Press::Turbo,
            () if stays.contains(&button) => Press::Stays,
            () => Press::Normal,
        };
        let program = programs.get(&button).map_or("", String::as_str);
        Action { target, press, steps: macros.get(&button).map_or(&[], Vec::as_slice), program }
    }

    /// What a button does in games. A macro without a recording and a program that is not chosen
    /// yet must not leave it dead, so until then it does what it did before.
    pub fn working_action(&self, when: impl Into<When>, button: Button) -> Action<'_> {
        let when = when.into();
        let action = self.action(when, button);
        let ready = match action.target {
            Target::Macro => !action.steps.is_empty(),
            Target::Program => !action.program.is_empty(),
            _ => true,
        };
        match when {
            _ if ready => action,
            When::Second => self.working_action(When::Normal, button),
            When::Normal => Action { target: Target::default_for(button), press: Press::Normal, steps: &[], program: "" },
            When::Twice | When::Long => Action { target: Target::None, press: Press::Normal, steps: &[], program: "" },
        }
    }

    /// What a button goes back to when it is not given anything for this.
    pub fn usual(&self, when: When, button: Button) -> Target {
        match when {
            When::Normal => Target::default_for(button),
            When::Second => self.target(button),
            When::Twice | When::Long => Target::None,
        }
    }

    pub fn set_target_in(&mut self, when: impl Into<When>, button: Button, target: Target) {
        let when = when.into();
        let usual = self.usual(when, button);
        let Some(layer) = self.layer_mut(when) else { return self.set_target(button, target) };
        if target == usual && !matches!(target, Target::Macro | Target::Program) {
            layer.buttons.remove(&button);
            layer.turbo.remove(&button);
            layer.stays.remove(&button);
        } else {
            layer.buttons.insert(button, target);
        }
    }

    pub fn set_press(&mut self, when: impl Into<When>, button: Button, press: Press) {
        let when = when.into();
        let usual = self.usual(when, button);
        let (turbo, stays) = match self.layer_mut(when) {
            Some(layer) => {
                layer.buttons.entry(button).or_insert(usual);
                (&mut layer.turbo, &mut layer.stays)
            }
            None => (&mut self.turbo, &mut self.stays),
        };
        for (set, on) in [(turbo, press == Press::Turbo), (stays, press == Press::Stays)] {
            if on { set.insert(button) } else { set.remove(&button) };
        }
    }

    pub fn set_macro(&mut self, when: impl Into<When>, button: Button, steps: Vec<Step>) {
        let macros = match self.layer_mut(when.into()) {
            Some(layer) => &mut layer.macros,
            None => &mut self.macros,
        };
        macros.insert(button, steps);
    }

    pub fn set_program(&mut self, when: impl Into<When>, button: Button, path: String) {
        let programs = match self.layer_mut(when.into()) {
            Some(layer) => &mut layer.programs,
            None => &mut self.programs,
        };
        programs.insert(button, path);
    }

    /// Buttons together work when they are pressed, without waiting for a second time. In
    /// earlier versions they could be given only that, by mistake.
    fn simplify_together(&mut self) {
        for &all in Button::TOGETHER {
            for when in [When::Twice, When::Long] {
                if !self.together.contains_key(&all) || self.has(When::Normal, all) || !self.has(when, all) {
                    continue;
                }
                let Action { target, press, steps, program } = self.action(when, all);
                let (steps, program) = (steps.to_vec(), program.to_string());
                self.set_target(all, target);
                self.set_press(When::Normal, all, press);
                if target == Target::Macro {
                    self.set_macro(When::Normal, all, steps);
                } else if target == Target::Program {
                    self.set_program(When::Normal, all, program);
                }
                self.forget(when, all);
            }
        }
        for (i, first) in Button::TOGETHER.iter().enumerate() {
            for second in &Button::TOGETHER[i + 1..] {
                let same = self.together.get(first).is_some_and(|parts| self.together.get(second) == Some(parts));
                if same && self.has(When::Normal, *first) && self.action(When::Normal, *first) == self.action(When::Normal, *second) {
                    self.forget(When::Normal, *second);
                }
            }
        }
    }

    pub fn from_toml(text: &str) -> Result<Profile, String> {
        let mut p: Profile = toml::from_str(text).map_err(|e| e.to_string())?;
        if p.rumble > 100 {
            return Err("rumble must be 0 to 100".into());
        }
        if p.left_deadzone.max(p.right_deadzone).max(p.trigger_deadzone) > MAX_DEADZONE {
            return Err(format!("dead zones must be 0 to {MAX_DEADZONE}"));
        }
        if p.trigger_full > 100 || p.trigger_full <= p.trigger_deadzone {
            return Err("trigger_full must be more than trigger_deadzone and at most 100".into());
        }
        let valid = |s: f32| SENSITIVITY.contains(&s);
        if !valid(p.stick_mouse) || !valid(p.gyro.sensitivity) || !valid(p.touchpad.sensitivity) {
            return Err("sensitivity must be 0.1 to 10".into());
        }
        if p.name.chars().count() > NAME || p.name.chars().any(char::is_control) {
            return Err(format!("name must have at most {NAME} letters"));
        }
        if p.extras.values().any(|e| e.rumble > 100 || !valid(e.mouse)) {
            return Err("extras must have a rumble of 0 to 100 and a mouse of 0.1 to 10".into());
        }
        let real = |b: &Button| Button::REAL.contains(b);
        if !p.together.iter().all(|(b, parts)| Button::TOGETHER.contains(b) && parts.len() > 1 && parts.iter().all(real)) {
            return Err("together needs two or more real buttons for together1 to together4".into());
        }
        let unknown = |t: &Target| matches!(t, Target::Key(code) if keys::name(*code).is_none());
        let layers = [&p.second, &p.twice, &p.long];
        let steps = || p.macros.values().chain(layers.into_iter().flat_map(|l| l.macros.values()));
        let targets = p.buttons.values().chain(layers.into_iter().flat_map(|l| l.buttons.values()));
        if targets.chain(steps().flatten().map(|s| &s.target)).any(unknown) {
            return Err("unknown keyboard key".into());
        }
        if !steps().all(|s| macros::is_valid(s)) {
            return Err("a macro is too long or contains something it cannot".into());
        }
        p.simplify_together();
        Ok(p)
    }

    pub fn load(path: &Path) -> Result<Profile, String> {
        fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| Profile::from_toml(&text))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write(path, &toml::to_string(self).map_err(|e| e.to_string())?)
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    // Write next to the target first so a crash cannot leave half a file.
    let temp = path.with_extension("tmp");
    fs::write(&temp, text).and_then(|()| fs::rename(&temp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// The sets of settings every controller has until some are added or deleted.
const MODES: [usize; 3] = [1, 2, 3];

/// The folder that holds saved profiles.
#[derive(Clone)]
pub struct Store(PathBuf);

impl Store {
    pub fn open(folder: PathBuf) -> Result<Store, String> {
        fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(Store(folder))
    }

    /// `%APPDATA%\padbridge\profiles`
    pub fn open_default() -> Result<Store, String> {
        let appdata = std::env::var_os("APPDATA").ok_or("APPDATA is not set")?;
        Store::open(Path::new(&appdata).join("padbridge").join("profiles"))
    }

    pub fn names(&self) -> Vec<String> {
        let files = fs::read_dir(&self.0).into_iter().flatten().flatten().map(|f| f.path());
        let mut names: Vec<String> = files
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    pub fn load(&self, name: &str) -> Result<Profile, String> {
        Profile::load(&self.path(name)?)
    }

    pub fn save(&self, name: &str, profile: &Profile) -> Result<(), String> {
        profile.save(&self.path(name)?)
    }

    /// Renames an unreadable profile so that saving cannot overwrite it.
    pub fn set_aside(&self, name: &str) -> Result<(), String> {
        let path = self.path(name)?;
        fs::rename(&path, path.with_extension("broken")).map_err(|e| e.to_string())
    }

    pub fn delete(&self, name: &str) -> Result<(), String> {
        fs::remove_file(self.path(name)?).map_err(|e| e.to_string())
    }

    /// The numbers of the modes of a controller. There is always at least one.
    pub fn modes(&self, id: &str) -> Vec<usize> {
        let text = self.path(id).ok().and_then(|p| fs::read_to_string(p.with_extension("modes")).ok()).unwrap_or_default();
        let modes: BTreeSet<usize> = text.split_whitespace().filter_map(|m| m.parse().ok()).filter(|m| *m > 0).collect();
        if modes.is_empty() { MODES.to_vec() } else { modes.into_iter().collect() }
    }

    pub fn set_modes(&self, id: &str, modes: &[usize]) -> Result<(), String> {
        let text = modes.iter().map(usize::to_string).collect::<Vec<_>>().join(" ");
        write(&self.path(id)?.with_extension("modes"), &text)
    }

    /// Which of its modes a controller used last.
    pub fn mode(&self, id: &str) -> usize {
        let text = self.path(id).and_then(|p| fs::read_to_string(p.with_extension("mode")).map_err(|e| e.to_string()));
        let modes = self.modes(id);
        text.ok().and_then(|t| t.parse().ok()).filter(|m| modes.contains(m)).unwrap_or(modes[0])
    }

    /// How the sticks of a controller are corrected, if they were tested.
    pub fn calibration(&self, id: &str) -> Option<Calibration> {
        let text = fs::read_to_string(self.path(id).ok()?.with_extension("sticks")).ok()?;
        Calibration::from_toml(&text).ok()
    }

    /// `None` forgets it.
    pub fn set_calibration(&self, id: &str, calibration: Option<&Calibration>) -> Result<(), String> {
        let path = self.path(id)?.with_extension("sticks");
        let Some(calibration) = calibration else {
            let _ = fs::remove_file(path);
            return Ok(());
        };
        write(&path, &toml::to_string(calibration).map_err(|e| e.to_string())?)
    }

    /// A setting of the whole program.
    pub fn setting(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.path(name).ok()?.with_extension("setting")).ok()
    }

    /// Losing this is harmless, so errors are ignored.
    pub fn set_setting(&self, name: &str, value: &str) {
        if let Ok(path) = self.path(name) {
            let _ = fs::write(path.with_extension("setting"), value);
        }
    }

    /// Losing this is harmless, so errors are ignored.
    pub fn set_mode(&self, id: &str, mode: usize) {
        if let Ok(path) = self.path(id) {
            let _ = fs::write(path.with_extension("mode"), mode.to_string());
        }
    }

    /// Names become file names, so only harmless characters are accepted.
    fn path(&self, name: &str) -> Result<PathBuf, String> {
        let allowed = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
        if name.is_empty() || name.len() > 60 || name.trim() != name || !name.chars().all(allowed) {
            return Err("Use letters, numbers, spaces, - and _ in a profile name.".into());
        }
        let upper = name.to_uppercase();
        let port = upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT"));
        if port || ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str()) {
            return Err("Windows reserves that name.".into());
        }
        Ok(self.0.join(format!("{name}.toml")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_together_need_no_second_press() {
        let mut p = Profile::default();
        p.together.insert(Button::Together1, [Button::Circle, Button::Triangle].into());
        for b in [Button::Together2, Button::Together3] {
            p.together.insert(b, [Button::Cross, Button::Circle].into());
            p.set_target_in(When::Twice, b, Target::Y);
        }
        p.set_target_in(When::Twice, Button::Together1, Target::Program);
        p.set_program(When::Twice, Button::Together1, "x.exe".into());
        let p = Profile::from_toml(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.changes(), [(When::Normal, Button::Together1), (When::Normal, Button::Together2)], "and none is there twice");
        assert_eq!((p.target(Button::Together2), p.action(false, Button::Together1).program), (Target::Y, "x.exe"));
        assert_eq!((p.together.len(), &p.twice), (2, &Layer::default()));
    }

    #[test]
    fn whatever_was_changed_is_listed_and_can_be_forgotten() {
        let usual = Profile::default();
        let mut p = usual.clone();
        for when in When::ALL {
            p.set_target_in(when, Button::Cross, Target::Macro);
            p.set_macro(when, Button::Cross, vec![Step { target: Target::A, from: 0, to: 50 }]);
            p.set_press(when, Button::Cross, Press::Stays);
            p.set_program(when, Button::Cross, "x.exe".into());
        }
        p.set_press(When::Normal, Button::R1, Press::Turbo);
        p.set_extra(Button::L1, Extra { light: None, rumble: 60, mouse: 1.0 });
        p.together.insert(Button::Together1, [Button::Circle, Button::Triangle].into());
        p.together.insert(Button::Together2, [Button::Cross, Button::Circle].into());
        p.set_target_in(When::Twice, Button::Together1, Target::X);
        // Nobody can hold a button for the second layer yet.
        assert_eq!(p.changes().len(), 7, "{:?}", p.changes());
        p.shift = Some(Button::L2);
        assert_eq!(p.changes().len(), 8);
        assert!(p.is_changed(When::Twice, Button::Together1) && !p.is_changed(When::Normal, Button::Together1));
        assert!(p.is_changed(When::Normal, Button::Together2), "without a job it can still be removed");
        for (when, button) in p.changes() {
            p.forget(when, button);
            assert!(!p.is_changed(when, button), "{when:?} {button:?}");
        }
        p.shift = None;
        assert_eq!(p, usual);
    }

    #[test]
    fn round_trips_through_toml() {
        let mut p = Profile { lightbar: [1, 2, 3], rumble: 50, left_deadzone: 5, ..Default::default() };
        p.set_target(Button::Cross, Target::B);
        p.set_target(Button::Touchpad, Target::MouseLeft);
        p.set_target(Button::L1, Target::Key(0x20));
        p.gyro = Gyro { mode: GyroMode::Mouse, sensitivity: 2.5, hold: Some(Button::L2), invert_x: true, ..Default::default() };
        p.set_target(Button::L3, Target::Program);
        p.set_program(false, Button::L3, r"C:\a b\ي.exe".into());
        (p.rainbow, p.touchpad.swipes) = (true, true);
        p.turbo.insert(Button::R2);
        p.games.push("game.exe".into());
        p.set_target(Button::Mute, Target::Screenshot);
        (p.left_use, p.response, p.trigger_feel, p.trigger_full) = (StickUse::Keys, Response::Fine, Feel::Click, 60);
        p.touchpad.mouse = true;
        (p.seen_as, p.shift) = (Kind::Ps4, Some(Button::L2));
        p.set_target(Button::Up, Target::Macro);
        p.set_macro(false, Button::Up, vec![Step { target: Target::A, from: 0, to: 60 }, Step { target: Target::Key(0x20), from: 20, to: 90 }]);
        p.set_target_in(true, Button::Cross, Target::Macro);
        p.set_macro(true, Button::Cross, vec![Step { target: Target::B, from: 0, to: 60 }]);
        p.set_press(true, Button::Square, Press::Stays);
        p.set_target_in(When::Twice, Button::Cross, Target::MouseBack);
        p.set_target_in(When::Long, Button::SwipeLeft, Target::RsUp);
        (p.battery_light, p.breathe, p.invert_left_x) = (true, true, true);
        (p.name, p.launch, p.quick_charge) = ("سباق".into(), r"C:\a.exe".into(), true);
        p.together.insert(Button::Together1, [Button::L1, Button::R1, Button::Cross].into());
        p.set_extra(Button::L2, Extra { light: Some([1, 2, 3]), rumble: 40, mouse: 0.5 });
        let text = toml::to_string(&p).unwrap();
        assert!(text.contains("cross = \"b\"") && text.contains("hold = \"l2\""), "{text}");
        assert_eq!(Profile::from_toml(&text).unwrap(), p);
    }

    #[test]
    fn missing_settings_use_defaults_and_bad_ones_are_refused() {
        assert_eq!(Profile::from_toml("").unwrap(), Profile::default());
        assert_eq!(Profile::from_toml("rumble = 10").unwrap().rumble, 10);
        for bad in [
            "rumble = 101",
            "left_deadzone = 95",
            "trigger_deadzone = 91",
            "trigger_full = 101",
            "trigger_full = 20\ntrigger_deadzone = 20",
            "stick_mouse = 0.0",
            "colour = 1",
            "[buttons]\ncross = \"zzz\"",
            "[buttons]\ncross = { key = 91 }",
            "[buttons]\ncross = \"macro\"\n[[macros.cross]]\ntarget = \"macro\"\nfrom = 0\nto = 50",
            "[[macros.cross]]\ntarget = \"a\"\nfrom = 50\nto = 50",
            "[second.buttons]\ncross = { key = 91 }",
            "[long.buttons]\ncross = { key = 91 }",
            "seen_as = \"ps3\"",
            "name = \"a name that is longer than it may be\"",
            "[together]\ntogether1 = [\"cross\"]",
            "[together]\ncross = [\"l1\", \"r1\"]",
            "[together]\ntogether1 = [\"l1\", \"tilt_up\"]",
            "[extras.cross]\nrumble = 101",
            "[extras.cross]\nmouse = 0.0",
            "[gyro]\nsensitivity = nan",
            "[touchpad]\nsensitivity = -1.0",
        ] {
            assert!(Profile::from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn choosing_the_default_target_removes_the_override() {
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::None);
        assert_eq!(p.target(Button::Cross), Target::None);
        p.set_target(Button::Cross, Target::A);
        assert_eq!(p, Profile::default());
    }

    #[test]
    fn the_second_layer_only_changes_what_was_changed_there() {
        let mut p = Profile::default();
        p.set_target(Button::Cross, Target::B);
        p.set_press(false, Button::Cross, Press::Turbo);
        let first = p.action(false, Button::Cross);
        assert_eq!((first.target, first.press), (Target::B, Press::Turbo));
        assert_eq!(p.action(true, Button::Cross), first);
        p.set_target_in(true, Button::Cross, Target::X);
        let second = p.action(true, Button::Cross);
        assert_eq!((second.target, second.press), (Target::X, Press::Normal));
        assert_eq!(p.action(false, Button::Cross).target, Target::B);
        p.set_target_in(true, Button::Cross, Target::B);
        assert_eq!(p.second, Layer::default());
        p.set_press(true, Button::Circle, Press::Stays);
        assert_eq!((p.action(true, Button::Circle).press, p.action(false, Button::Circle).press), (Press::Stays, Press::Normal));
    }

    #[test]
    fn pressing_twice_and_holding_have_nothing_until_they_are_given_something() {
        let mut p = Profile::default();
        for when in [When::Twice, When::Long] {
            assert_eq!(p.action(when, Button::Cross).target, Target::None);
            p.set_target_in(when, Button::Cross, Target::Program);
            assert_eq!(p.working_action(when, Button::Cross).target, Target::None, "none chosen yet");
            p.set_program(when, Button::Cross, "a.exe".into());
            assert_eq!(p.working_action(when, Button::Cross).program, "a.exe");
            assert_eq!(p.action(When::Normal, Button::Cross).target, Target::A);
            p.set_target_in(when, Button::Cross, Target::None);
            assert!(!p.has(when, Button::Cross));
        }
    }

    #[test]
    fn store_saves_lists_and_deletes() {
        let folder = std::env::temp_dir().join(format!("padbridge-test-{}", std::process::id()));
        let store = Store::open(folder.clone()).unwrap();
        let p = Profile { rumble: 7, ..Default::default() };
        store.save("Racing 2", &p).unwrap();
        store.save("Racing 2", &p).unwrap();
        store.save("لعبة", &p).unwrap();
        assert_eq!(store.names(), ["Racing 2", "لعبة"]);
        assert_eq!(store.load("Racing 2").unwrap(), p);
        for bad in ["", "..", "../x", "a/b", "a\\b", "a.b", "nul", "Com1", " x", "a:b"] {
            assert!(store.save(bad, &p).is_err(), "{bad:?}");
        }
        assert_eq!(store.mode("Racing 2"), 1);
        store.set_mode("Racing 2", 3);
        assert_eq!(store.mode("Racing 2"), 3);
        store.set_mode("Racing 2", 9);
        assert_eq!(store.mode("Racing 2"), 1);
        assert_eq!(store.modes("Racing 2"), [1, 2, 3]);
        store.set_modes("Racing 2", &[2, 9, 12]).unwrap();
        assert_eq!((store.modes("Racing 2"), store.mode("Racing 2")), (vec![2, 9, 12], 9));
        store.set_mode("Racing 2", 1);
        assert_eq!(store.mode("Racing 2"), 2);
        store.set_aside("Racing 2").unwrap();
        assert!(store.load("Racing 2").is_err());
        fs::remove_file(folder.join("Racing 2.broken")).unwrap();
        fs::remove_file(folder.join("Racing 2.mode")).unwrap();
        fs::remove_file(folder.join("Racing 2.modes")).unwrap();
        let c = Calibration::default();
        assert_eq!(store.calibration("لعبة"), None);
        store.set_calibration("لعبة", Some(&c)).unwrap();
        assert_eq!(store.calibration("لعبة"), Some(c));
        store.set_calibration("لعبة", None).unwrap();
        assert_eq!(store.calibration("لعبة"), None);
        store.delete("لعبة").unwrap();
        assert!(store.names().is_empty());
        fs::remove_dir(folder).unwrap();
    }
}
