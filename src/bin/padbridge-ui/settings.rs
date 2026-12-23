//! Everything that can be set for one controller, one thing per row: what it is, what it does
//! in a few words, and the control at the end.

use crate::exam;
use crate::icon::{self, Icon};
use crate::kit::{
    area, at, chip, click, end, cells, segments, slider, start, switch, tr, wrapped, END, INK, LINE, MUTED, OFF, SOFT, START, WARNING,
};
use crate::mode_list::List;
use crate::modes::{default_profile, FIRST_COLORS};
use crate::picture::{self, Look, Place};
use eframe::egui::{vec2, Color32, CursorIcon, FontId, Id, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use padbridge::arabic::shape;
use padbridge::bridge::{battery_color, rainbow, Exam, XBOX_MOST};
use padbridge::hub::Pad;
use padbridge::hide;
use padbridge::keys;
use padbridge::macros::{self, Recording, Step};
use padbridge::open;
use padbridge::profile::{Feel, GyroMode, Kind, Press, Profile, Response, StickUse, Store, Target, When};
use padbridge::report::{Battery, Button, Buttons, Connection, Model, State};
use padbridge::setup;
use padbridge::sticks::Test;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

/// Minutes without use.
const IDLE: [u8; 4] = [0, 5, 10, 30];
pub const HIDHIDE_PAGE: &str = "https://github.com/nefarius/HidHide/releases/latest";

/// The largest dead zone here, in percent; files may have more.
const DEADZONE: f32 = 40.0;

/// What is shown, and what the lightbar needs to look like that.
const COLORS: [(Color32, [u8; 3]); 8] = [
    (Color32::from_rgb(0x25, 0x63, 0xEB), FIRST_COLORS[0]),
    (Color32::from_rgb(0xDC, 0x26, 0x26), FIRST_COLORS[1]),
    (Color32::from_rgb(0x15, 0xA3, 0x4A), FIRST_COLORS[2]),
    (Color32::from_rgb(0xDB, 0x27, 0x9A), FIRST_COLORS[3]),
    (Color32::from_rgb(0x93, 0x33, 0xEA), [90, 0, 140]),
    (Color32::from_rgb(0xF9, 0x73, 0x16), [160, 50, 0]),
    (Color32::from_rgb(0x08, 0x91, 0xB2), [0, 90, 110]),
    (Color32::from_rgb(0x64, 0x64, 0x6E), [0, 0, 0]),
];

/// Everything a button can be, except the keyboard keys. The last ones are after those.
pub const TARGETS: [&[Target]; 4] = [
    &[
        Target::A, Target::B, Target::X, Target::Y, Target::Lb, Target::Rb, Target::Back,
        Target::Lt, Target::Rt, Target::LeftStick, Target::RightStick, Target::Guide, Target::None, Target::Start,
        Target::DpadUp, Target::DpadDown, Target::DpadLeft, Target::DpadRight,
    ],
    &[Target::MouseLeft, Target::MouseRight, Target::MouseMiddle, Target::WheelUp, Target::WheelDown],
    &[Target::Screenshot, Target::SwitchWindow, Target::NextMode, Target::TurnOff],
    &[Target::Macro, Target::Program],
];

/// The same on the second page, which is rarely needed: sticks, mouse with the battery, and sound.
pub const MORE_TARGETS: [&[Target]; 3] = [
    &[
        Target::LsUp, Target::LsDown, Target::LsLeft, Target::LsRight, Target::RsUp, Target::RsDown, Target::RsLeft, Target::RsRight,
    ],
    &[Target::MouseBack, Target::MouseForward, Target::MoveUp, Target::MoveDown, Target::MoveLeft, Target::MoveRight, Target::Battery],
    &[
        Target::Key(0xAE), Target::Key(0xAF), Target::Key(0xAD), Target::Key(0xB1), Target::Key(0xB3), Target::Key(0xB0),
        Target::Key(0xB2),
    ],
];

/// The movements that can work like buttons, four in a row, and buttons that are pressed together.
fn movements() -> [(&'static str, &'static [Button]); 6] {
    let all = Button::EXTRA;
    [
        (tr("Left stick", "العصا اليسرى"), &all[..4]),
        (tr("Right stick", "العصا اليمنى"), &all[4..8]),
        (tr("Press the touchpad", "اضغط لوحة اللمس"), &all[8..12]),
        (tr("Swipe on it", "اسحب عليها"), &all[12..16]),
        (tr("Tilt the controller", "ميّل اليد"), &all[16..20]),
        (tr("Buttons together", "أزرار مع بعض"), Button::TOGETHER),
    ]
}

/// A colour of the light as it looks, which is brighter than its numbers.
fn seen(led: [u8; 3]) -> Color32 {
    let most = led.into_iter().max().unwrap_or(0).max(1);
    let [r, g, b] = led.map(|c| (u32::from(c) * 215 / u32::from(most)) as u8);
    if led == [0; 3] { COLORS[7].0 } else { Color32::from_rgb(r, g, b) }
}

pub fn light(profile: &Profile, battery: Option<Battery>) -> Color32 {
    if let Some(battery) = battery.filter(|_| profile.battery_light) {
        return seen(battery_color(battery.percent));
    }
    if profile.rainbow {
        static BEGAN: OnceLock<Instant> = OnceLock::new();
        let [r, g, b] = rainbow(BEGAN.get_or_init(Instant::now).elapsed().as_millis()).map(|c| 40 + (u32::from(c) * 3 / 2) as u8);
        return Color32::from_rgb(r, g, b);
    }
    let known = COLORS.iter().find(|(_, led)| *led == profile.lightbar);
    known.map_or(seen(profile.lightbar), |(shown, _)| *shown)
}

fn target_name(target: Target) -> &'static str {
    match target {
        Target::None => tr("Nothing", "لا شيء"),
        Target::Guide => tr("Xbox button", "زر Xbox"),
        Target::LeftStick => tr("Left stick click (L3)", "ضغطة العصا اليسرى L3"),
        Target::RightStick => tr("Right stick click (R3)", "ضغطة العصا اليمنى R3"),
        Target::DpadUp => tr("Arrow up", "سهم فوق"),
        Target::DpadDown => tr("Arrow down", "سهم تحت"),
        Target::DpadLeft => tr("Arrow left", "سهم يسار"),
        Target::DpadRight => tr("Arrow right", "سهم يمين"),
        Target::MouseLeft => tr("Mouse left click", "ماوس يسار"),
        Target::MouseRight => tr("Mouse right click", "ماوس يمين"),
        Target::MouseMiddle => tr("Mouse middle click", "زر الماوس الأوسط"),
        Target::WheelUp => tr("Scroll up", "تمرير لفوق"),
        Target::WheelDown => tr("Scroll down", "تمرير لتحت"),
        Target::Screenshot => tr("Screenshot", "صورة للشاشة"),
        Target::SwitchWindow => tr("Switch window (Alt+Tab)", "تبديل النافذة Alt+Tab"),
        Target::NextMode => tr("Next mode", "الوضع التالي"),
        Target::TurnOff => tr("Turn off the controller", "طفّ اليد"),
        Target::Battery => tr("Show the battery with the light", "ورّني البطارية بلون الإضاءة"),
        Target::MouseBack => tr("Mouse back (button 4)", "ماوس رجوع (زر 4)"),
        Target::MouseForward => tr("Mouse forward (button 5)", "ماوس تقدّم (زر 5)"),
        Target::MoveUp => tr("Move the mouse up", "حرّك الماوس فوق"),
        Target::MoveDown => tr("Move the mouse down", "حرّك الماوس تحت"),
        Target::MoveLeft => tr("Move the mouse left", "حرّك الماوس يسار"),
        Target::MoveRight => tr("Move the mouse right", "حرّك الماوس يمين"),
        Target::LsUp => tr("Left stick up", "العصا اليسرى فوق"),
        Target::LsDown => tr("Left stick down", "العصا اليسرى تحت"),
        Target::LsLeft => tr("Left stick left", "العصا اليسرى يسار"),
        Target::LsRight => tr("Left stick right", "العصا اليسرى يمين"),
        Target::RsUp => tr("Right stick up", "العصا اليمنى فوق"),
        Target::RsDown => tr("Right stick down", "العصا اليمنى تحت"),
        Target::RsLeft => tr("Right stick left", "العصا اليمنى يسار"),
        Target::RsRight => tr("Right stick right", "العصا اليمنى يمين"),
        Target::Key(0xAD) => tr("Sound off and on", "كتم الصوت"),
        Target::Key(0xAE) => tr("Volume down", "وطّ الصوت"),
        Target::Key(0xAF) => tr("Volume up", "علّ الصوت"),
        Target::Key(0xB0) => tr("Next song", "المقطع التالي"),
        Target::Key(0xB1) => tr("Previous song", "المقطع السابق"),
        Target::Key(0xB2) => tr("Stop the music", "وقّف المقطع"),
        Target::Key(0xB3) => tr("Play or pause", "تشغيل أو إيقاف مؤقت"),
        Target::Macro => tr("Macro: several buttons with one", "ماكرو: كم زر بضغطة وحدة"),
        Target::Program => tr("Open a program", "افتح برنامج"),
        _ => target.name(),
    }
}

pub fn pressed_keys() -> Vec<u16> {
    // SAFETY: only reads whether a key is down.
    let down = |code: u16| unsafe { GetAsyncKeyState(i32::from(code)) } < 0;
    keys::ALL.iter().map(|(code, _)| *code).filter(|code| down(*code)).collect()
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Tab {
    Buttons,
    Sticks,
    Triggers,
    Motion,
    Light,
    Battery,
    More,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Buttons, Tab::Sticks, Tab::Triggers, Tab::Motion, Tab::Light, Tab::Battery, Tab::More];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Buttons => tr("Buttons", "الأزرار"),
            Tab::Sticks => tr("Sticks", "العصي"),
            Tab::Triggers => "L2 / R2",
            Tab::Motion => tr("Motion & touchpad", "الحركة واللمس"),
            Tab::Light => tr("Light & vibration", "الإضاءة والاهتزاز"),
            Tab::Battery => tr("Battery", "البطارية"),
            Tab::More => tr("Games & more", "الألعاب وغيرها"),
        }
    }
}

/// What the page behind a card remembers.
pub struct Page {
    pub id: String,
    pub tab: Tab,
    /// The button whose function is being changed.
    pub picked: Option<Button>,
    /// The buttons are shown with what they do for this job.
    pub when: When,
    /// Which part of the list of changes is shown, if it is long.
    pub part: usize,
    /// The settings before something was removed from the list, and after.
    pub removed: Option<Box<(Profile, Profile)>>,
    /// The movements that can work like buttons are shown.
    pub movements: bool,
    /// The second page of what a button can be is shown.
    pub more: bool,
    /// Keyboard keys that were down in the last frame.
    pub keys: Vec<u16>,
    /// The test of the sticks that has just ended.
    pub result: Option<Test>,
    /// A program is being chosen for this button, in this layer.
    pub choosing: Option<(When, Button, Receiver<Option<String>>)>,
    /// A file is being chosen, to write these settings to or to read others from.
    pub filing: Option<(bool, Receiver<Option<String>>)>,
    /// What came of that.
    pub note: Option<(&'static str, bool)>,
    /// A program is being chosen that opens with this mode.
    pub launching: Option<Receiver<Option<String>>>,
    /// The list of the modes is shown instead of all this.
    pub modes: Option<List>,
}

impl Page {
    pub fn new(id: String) -> Page {
        Page {
            id,
            tab: Tab::Buttons,
            picked: None,
            when: When::Normal,
            part: 0,
            removed: None,
            movements: false,
            more: false,
            keys: pressed_keys(),
            result: None,
            choosing: None,
            filing: None,
            note: None,
            launching: None,
            modes: None,
        }
    }
}

/// What the settings need besides the controller.
pub struct World<'a> {
    /// The games that were open last.
    pub recent: &'a [String],
    pub store: Option<&'a Store>,
    pub error: &'a mut Option<String>,
    /// Whether emulators are told how the controllers are turned, and why that failed.
    pub motion: &'a mut bool,
    pub motion_error: Option<&'a str>,
    /// Whether games cannot see the real controllers.
    pub hide: &'a mut bool,
    pub hiding: Hiding,
    /// Whether the controllers go off together with this program.
    pub exit_off: &'a mut bool,
    /// Whether PS and the touchpad together turn a controller off.
    pub ps_touch: &'a mut bool,
    /// The numbers that are in use, and the one this controller is to have.
    pub numbers: Vec<usize>,
    pub number: usize,
}

/// What is needed for that.
#[derive(Copy, Clone, Default)]
pub struct Hiding {
    pub installed: bool,
    /// It could not be changed.
    pub failed: bool,
}

/// How far L2 and R2 are pulled; nothing for other buttons.
pub fn pull(input: &State, button: Button) -> Option<u8> {
    match button {
        Button::L2 => Some(input.l2),
        Button::R2 => Some(input.r2),
        _ => None,
    }
}

pub const TABS_AT: f32 = 120.0;
/// The middle of the first row, and from one to the next.
pub const ROW: (f32, f32) = (214.0, 60.0);
/// The same where there are more of them.
pub const TIGHT_ROW: (f32, f32) = (203.0, 53.0);

/// Places one row after the other.
struct Rows {
    p: Painter,
    y: f32,
    step: f32,
}

impl Rows {
    /// Returns the middle of the row.
    fn next(&mut self, title: &str, why: &str) -> f32 {
        let y = self.y;
        row(&self.p, START, y, self.step, title, why);
        self.y += self.step;
        y
    }

    /// The place for a control at the end of a new row.
    fn control(&mut self, title: &str, why: &str, width: f32) -> Rect {
        area(END - width, self.next(title, why) - 19.0, width, 38.0)
    }

    fn toggle(&mut self, ui: &Ui, title: &str, why: &str, on: &mut bool) {
        let rect = area(END - 60.0, self.next(title, why) - 16.0, 60.0, 32.0);
        *on ^= switch(ui, title, rect, *on, INK).clicked();
    }

    fn choice<T: Copy + PartialEq>(&mut self, ui: &Ui, title: &str, why: &str, width: f32, all: &[(T, &str)], now: &mut T) {
        let rect = self.control(title, why, width);
        let labels: Vec<&str> = all.iter().map(|(_, label)| *label).collect();
        // Something else from a file shows as none of them.
        let at = all.iter().position(|(value, _)| value == now).unwrap_or(all.len());
        if let Some(i) = segments(ui, title, rect, &labels, at) {
            *now = all[i].0;
        }
    }

    /// `shown` is what belongs to the number; the values go from `from` to `to`.
    fn slide(&mut self, ui: &Ui, title: &str, why: &str, now: f32, (from, to): (f32, f32), shown: &str) -> (Option<f32>, bool) {
        let y = self.next(title, why);
        let (share, done) = slider(ui, title, y, (now - from) / (to - from), shown);
        (share.map(|share| from + share * (to - from)), done)
    }

    fn speed(&mut self, ui: &Ui, title: &str, why: &str, value: &mut f32) {
        if let (Some(new), _) = self.slide(ui, title, why, *value, (0.2, 4.0), &format!("{value:.1}x")) {
            *value = (new * 10.0).round() / 10.0;
        }
    }
}

fn row(p: &Painter, x: f32, y: f32, step: f32, title: &str, why: &str) {
    start(p, x, y - 11.0, title, 16.0, true, INK);
    start(p, x, y + 11.0, why, 14.0, false, MUTED);
    p.line_segment([at(x, y + step / 2.0), at(END, y + step / 2.0)], Stroke::new(1.0, LINE));
}

/// Returns the dead zones that the test of the sticks found, which every mode needs.
pub fn show(ui: &mut Ui, pad: &Pad, page: &mut Page, profile: &mut Profile, world: &mut World) -> Option<[u8; 2]> {
    let names = Tab::ALL.map(Tab::name);
    let now = Tab::ALL.iter().position(|tab| *tab == page.tab).unwrap_or(0);
    if let Some(i) = segments(ui, "tab", area(START, TABS_AT, END - START, 44.0), &names, now) {
        page.tab = Tab::ALL[i];
        (page.picked, page.result, page.choosing) = (None, None, None);
        (page.movements, page.note, page.launching) = (false, None, None);
        pad.shared.end_exam();
    }
    let (y, step) = if page.tab == Tab::Sticks { TIGHT_ROW } else { ROW };
    let mut rows = Rows { p: ui.painter().clone(), y, step };
    match page.tab {
        Tab::Buttons => buttons(ui, pad, page, profile),
        Tab::Sticks => {
            let (busy, deadzones) = exam::show(ui, pad, page, world);
            if !busy {
                sticks(ui, &mut rows, pad, page, profile, world);
            }
            return deadzones;
        }
        Tab::Triggers => triggers(ui, &mut rows, pad, profile),
        Tab::Motion => motion(ui, &mut rows, pad, profile, world),
        Tab::Light => light_and_vibration(ui, &mut rows, pad, profile),
        Tab::Battery => battery(ui, &mut rows, pad, profile, world),
        Tab::More => more(ui, &mut rows, pad, page, profile, world),
    }
    None
}

/// Where the picture on the first tab is.
pub fn picture_place() -> Place {
    Place::new(area(START, 200.0, 440.0, 0.0).min, 440.0)
}

/// Where the choices for a button are, by their group and place in it.
pub fn target_cell(group: usize, i: usize) -> Rect {
    // The last group is in the same row as the one before, after the keyboard.
    let (top, i) = [(244.0, i), (392.0, i), (456.0, i), (456.0, 5 + i)][group];
    area(PANEL + 57.0 * (i % 7) as f32, top + 40.0 * (i / 7) as f32, 54.0, 36.0)
}

/// The same on the second page.
pub fn more_cell(group: usize, i: usize) -> Rect {
    // Each stick has a row of its own.
    let (top, wide) = [(244.0, 4), (380.0, 7), (448.0, 7)][group];
    area(PANEL + 57.0 * (i % wide) as f32, top + 40.0 * (i / wide) as f32, 54.0, 36.0)
}

/// Where the movements that can be buttons are.
pub fn movement_cell(row: usize, i: usize) -> Rect {
    area(END - 66.0 * (4 - i) as f32 + 6.0, 232.0 + 50.0 * row as f32, 60.0, 44.0)
}

/// Where the button that shows them is.
pub fn movements_button() -> Rect {
    area(PANEL, LAYERS.1, END - PANEL, 40.0)
}

/// Where the part next to the picture begins.
const PANEL: f32 = 524.0;
pub const LAYERS: (f32, f32) = (START, 540.0);
pub const PRESS_AT: f32 = 530.0;
pub const RECORD_AT: f32 = 580.0;

/// The buttons that can bring the second layer.
pub const SHIFTS: [Button; 10] = [
    Button::L1, Button::R1, Button::L2, Button::R2, Button::L3, Button::R3, Button::Share, Button::Options, Button::Ps, Button::Touchpad,
];

/// The jobs in the order in which they can be chosen.
const JOBS: [When; 4] = [When::Normal, When::Twice, When::Long, When::Second];
/// How long a change is lit after it was used.
const LIT: Duration = Duration::from_millis(700);
/// How many changes fit under each other.
pub const LINES: usize = 6;

/// Where a change is in the list, and next to it what removes it.
pub fn change_cell(line: usize) -> (Rect, Rect) {
    let y = 236.0 + 48.0 * line as f32;
    (area(PANEL, y, END - PANEL - 50.0, 42.0), area(END - 42.0, y, 42.0, 42.0))
}

/// Where "Delete" and "Done" are, above what a button can be.
pub fn delete_button() -> Rect {
    area(END - 176.0, 185.0, 84.0, 38.0)
}

pub fn done_button() -> Rect {
    area(END - 84.0, 185.0, 84.0, 38.0)
}

pub fn shift_cell(i: usize) -> Rect {
    area(PANEL + 78.0 * (i % 5) as f32, 280.0 + 58.0 * (i / 5) as f32, 70.0, 50.0)
}

/// What is pressed: the button, or the parts if it is several together, and what is held with it.
fn pressed(pad: &Pad, profile: &Profile, when: When, button: Button) -> Vec<Icon> {
    let mut all: Vec<Button> = profile.shift.into_iter().filter(|_| when == When::Second).collect();
    match profile.together.get(&button) {
        Some(parts) if !parts.is_empty() => all.extend(parts),
        _ => all.push(button),
    }
    all.into_iter().map(|b| icon::on(pad.model, b, None)).collect()
}

/// Pictures with a plus between them, smaller if there is little room. Returns where they end.
fn joined(p: &Painter, icons: &[Icon], x: f32, y: f32, room: f32) -> f32 {
    let wide = |size: f32| icons.iter().map(|i| icon::width(*i, size) + size * 0.7).sum::<f32>() - size * 0.7;
    let size = 30.0 * (room / wide(30.0)).min(1.0);
    let mut x = x;
    for (i, &icon) in icons.iter().enumerate() {
        if i > 0 {
            crate::kit::text(p, at(x + size * 0.35, y), eframe::egui::Align2::CENTER_CENTER, "+", size * 0.6, true, MUTED);
            x += size * 0.7;
        }
        let wide = icon::width(icon, size);
        icon::draw(p, at(x + wide / 2.0, y), size, icon, INK, Color32::WHITE);
        x += wide;
    }
    x
}

fn trash(p: &Painter, center: Pos2, color: Color32) {
    let pen = Stroke::new(1.8, color);
    let line = |a: (f32, f32), b: (f32, f32)| p.line_segment([center + vec2(a.0, a.1), center + vec2(b.0, b.1)], pen);
    line((-8.0, -5.5), (8.0, -5.5));
    line((-3.0, -8.5), (3.0, -8.5));
    let can = [(-6.0, -5.5), (-5.0, 8.5), (5.0, 8.5), (6.0, -5.5)].map(|(x, y)| center + vec2(x, y));
    p.add(Shape::line(can.to_vec(), pen));
    line((-2.0, -2.0), (-1.7, 5.0));
    line((2.0, -2.0), (1.7, 5.0));
}

/// Goes to what a button does for one of its jobs.
fn pick(page: &mut Page, profile: &Profile, when: When, button: Button) {
    let now = profile.action(when, button).target;
    (page.when, page.picked, page.movements, page.removed) = (when, Some(button), false, None);
    page.more = !TARGETS.iter().any(|g| g.contains(&now)) && MORE_TARGETS.iter().any(|g| g.contains(&now));
    page.keys = pressed_keys();
}

/// Back to the list of what was changed.
fn done(page: &mut Page) {
    (page.when, page.picked, page.movements, page.more) = (When::Normal, None, false, false);
}

/// Everything that was changed, to open it or to remove it.
fn changes(ui: &Ui, pad: &Pad, page: &mut Page, profile: &mut Profile) {
    let p = ui.painter();
    // The button for the second layer comes first, without a job of its own.
    let shift = profile.shift.map(|b| (None, b));
    let all: Vec<(Option<When>, Button)> = shift.into_iter().chain(profile.changes().into_iter().map(|(w, b)| (Some(w), b))).collect();
    let title = match all.is_empty() {
        false => tr("What you changed", "الأزرار اللي غيّرتها"),
        true if profile.seen_as == Kind::Ps4 => tr("Every button works like on a PS4 controller", "كل الأزرار تشتغل مثل يد PS4"),
        true if profile.seen_as == Kind::None => tr("Give the buttons a key or the mouse", "عطِ الأزرار كيبورد أو ماوس"),
        true => tr("Every button works like on an Xbox controller", "كل الأزرار تشتغل مثل يد Xbox"),
    };
    start(p, PANEL, 208.0, title, 17.0, true, INK);
    if page.removed.as_ref().is_some_and(|r| r.1 != *profile) {
        page.removed = None;
    }
    let worked = pad.shared.worked();
    if !all.is_empty() {
        start(p, START, 526.0, tr("Press it on the controller: its line turns green.", "اضغطه من يدك: سطره يصير أخضر إذا اشتغل."), 14.0, false, MUTED);
    }
    let parts = all.len().div_ceil(LINES).max(1);
    page.part = page.part.min(parts - 1);
    if parts > 1 && chip(ui, "part", area(END - 60.0, 190.0, 60.0, 36.0), &format!("{} / {parts}", page.part + 1), false).clicked() {
        page.part = (page.part + 1) % parts;
    }
    if page.removed.is_some() {
        let r = chip(ui, "undo", area(END - 156.0, 190.0, 88.0, 36.0), tr("Undo", "رجّعه"), false);
        if let Some(before) = r.clicked().then(|| page.removed.take()).flatten() {
            *profile = before.0;
            return;
        }
    }
    for (line, &(when, button)) in all.iter().skip(page.part * LINES).take(LINES).enumerate() {
        let (cell, bin) = change_cell(line);
        let y = cell.center().y;
        // It lights up when it is used, so that everyone can see that it works.
        let lit = worked.is_some_and(|(w, b, at)| (Some(w), b) == (when, button) && at.elapsed() < LIT);
        let r = chip(ui, ("change", line), cell, "", false).on_hover_text(shape(tr("Click to change it", "اضغط عشان تغيّره")));
        if lit {
            p.rect(cell, 10.0, Color32::from_rgb(0xDC, 0xF5, 0xE4), Stroke::new(2.0, crate::kit::GREEN));
        }
        if let Some(when) = when {
            joined(p, &pressed(pad, profile, when, button), PANEL + 12.0, y, 134.0);
            let word = match when {
                When::Twice => tr("Twice", "مرتين"),
                When::Long => tr("Long", "مطوّلة"),
                When::Normal | When::Second => "",
            };
            start(p, PANEL + 154.0, y, word, 14.0, false, MUTED);
            icon::arrow(p, at(PANEL + 224.0, y), MUTED);
            joined(p, &[icon::seen(profile.action(when, button).target, profile.seen_as)], PANEL + 248.0, y, 88.0);
        } else {
            let x = joined(p, &[icon::on(pad.model, button, None)], PANEL + 12.0, y, 134.0);
            start(p, x + 12.0, y, tr("Hold it for the second jobs", "امسكه للوظايف الثانية"), 14.0, false, MUTED);
        }
        if r.clicked() {
            pick(page, profile, when.unwrap_or_default(), button);
            pad.shared.end_exam();
            return;
        }
        let r = chip(ui, ("remove", line), bin, "", false);
        trash(p, bin.center(), if r.hovered() { crate::kit::RED } else { MUTED });
        if r.on_hover_text(shape(tr("Delete", "احذفه"))).clicked() {
            let before = profile.clone();
            match when {
                Some(when) => profile.forget(when, button),
                None => profile.shift = None,
            }
            page.removed = Some(Box::new((before, profile.clone())));
            return;
        }
    }
}

/// The four ways to press a button. Each can do something else.
fn jobs(ui: &Ui, pad: &Pad, page: &mut Page, profile: &Profile, button: Button) {
    let p = ui.painter();
    let holding = tr("While holding", "وانت ماسك");
    // Room for the picture of the button, in the same words for both languages.
    let label = format!("{holding}{}", if profile.shift.is_some() { "         " } else { tr(" a button", " زر") });
    let labels = [tr("Once", "ضغطة"), tr("Twice", "مرتين"), tr("Long", "مطوّلة"), label.as_str()];
    let bar = area(LAYERS.0, LAYERS.1, 440.0, 40.0);
    if let Some(i) = segments(ui, "layer", bar, &labels, JOBS.iter().position(|w| *w == page.when).unwrap_or(0)) {
        pick(page, profile, JOBS[i], button);
        pad.shared.end_exam();
    }
    let cells = cells(bar, &labels);
    for (when, cell) in JOBS.into_iter().zip(&cells) {
        if profile.is_changed(when, button) {
            // It does something of its own for this.
            p.circle_filled(cell.right_top() + vec2(-10.0, 10.0), 2.5, if page.when == when { Color32::WHITE } else { INK });
        }
    }
    if let Some(shift) = profile.shift {
        let wide = p.layout_no_wrap(shape(holding), FontId::new(15.0, crate::kit::bold()), INK).size().x;
        let side = if crate::kit::arabic() { -1.0 } else { 1.0 };
        let (fill, mark) = if page.when == When::Second { (Color32::WHITE, INK) } else { (INK, Color32::WHITE) };
        icon::draw(p, cells[3].center() + vec2(side * (wide / 2.0 + 6.0), 0.0), 24.0, icon::on(pad.model, shift, None), fill, mark);
    }
}

fn fits(p: &Painter, words: &str, size: f32, room: f32) -> bool {
    p.layout_no_wrap(shape(words), FontId::new(size, crate::kit::bold()), INK).size().x <= room
}

/// The picture, and next to it what the chosen button does.
fn buttons(ui: &mut Ui, pad: &Pad, page: &mut Page, profile: &mut Profile) {
    let p = ui.painter().clone();
    let input = pad.shared.status().input;
    let place = picture_place();
    let r = ui.interact(Rect::from_min_size(place.origin, place.size()), Id::new("picture"), Sense::click());
    let hovered = r.hover_pos().and_then(|at| place.button_at(pad.model, at));
    if hovered.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if r.clicked() {
        let clicked = r.interact_pointer_pos().and_then(|at| place.button_at(pad.model, at));
        match clicked.filter(|b| page.picked != Some(*b)) {
            Some(button) => pick(page, profile, When::Normal, button),
            None => done(page),
        }
        pad.shared.end_exam();
    }
    let look = Look { model: pad.model, input: input.as_ref(), light: light(profile, input.as_ref().and_then(|s| s.battery)), rays: false, picked: page.picked, hovered };
    picture::draw(&p, place, &look);

    let given = page.picked.filter(|b| Some(*b) != profile.shift);
    // Several buttons together are already special enough.
    if let Some(button) = given.filter(|b| !Button::TOGETHER.contains(b) || page.when != When::Normal) {
        jobs(ui, pad, page, profile, button);
    }

    // What a button does, from here on.
    let pair = |profile: &Profile, x: f32, when: When, y: f32, button: Button| {
        let done = joined(&p, &pressed(pad, profile, when, button), x, y, 110.0);
        icon::arrow(&p, at(done + 24.0, y), MUTED);
        joined(&p, &[icon::seen(profile.action(when, button).target, profile.seen_as)], done + 48.0, y, 90.0)
    };
    if let Some(button) = hovered.filter(|b| page.picked.is_none() && Some(*b) != profile.shift) {
        pair(profile, 200.0, When::Normal, 500.0, button);
    } else if page.picked.is_none() {
        start(&p, START, 500.0, tr("Click a button on the picture to change it.", "اضغط أي زر في الصورة عشان تغيّره."), 16.0, false, MUTED);
    }
    if page.when == When::Second && profile.shift.is_none() || page.picked.is_some() && given.is_none() {
        return choose_shift(ui, pad, page, profile);
    }
    let when = page.when;
    let Some(button) = page.picked else {
        let r = chip(ui, "movements", movements_button(), tr("Buttons together, sticks, touchpad, tilting", "أزرار مع بعض، والعصي واللمس والميلان"), page.movements);
        page.movements ^= r.clicked();
        if page.movements {
            return choose_movement(ui, page, profile);
        }
        return changes(ui, pad, page, profile);
    };
    if let Some(Exam::Macro(recording)) = pad.shared.exam() {
        return record(ui, pad, page, profile, button, &recording);
    }
    if Button::TOGETHER.contains(&button) && choose_together(ui, pad, page, profile, button) {
        return;
    }

    if matches!(when, When::Twice | When::Long) && !Button::TOGETHER.contains(&button) && profile.target(button) != Target::None {
        let why = tr("Its normal job then waits a moment, to be sure.", "وضغطته العادية تتأخر شوي، عشان يتأكد.");
        start(&p, START, 500.0, why, 14.0, false, MUTED);
    }
    if chip(ui, "done", done_button(), tr("Done", "تمام"), true).clicked() {
        return done(page);
    }
    if profile.is_changed(when, button) && chip(ui, "delete", delete_button(), tr("Delete", "احذف"), false).clicked() {
        let before = profile.clone();
        profile.forget(when, button);
        page.removed = Some(Box::new((before, profile.clone())));
        return done(page);
    }

    let now = profile.action(when, button).target;
    let end_of_pair = pair(profile, PANEL, when, 204.0, button);
    // Letters and keys are already on the picture.
    if now == Target::Macro {
        // Its pictures are below.
    } else if (target_name(now) != now.name() || !matches!(now, Target::Key(_)) && now.name().len() > 5)
        && fits(&p, target_name(now), 16.0, PANEL + 200.0 - end_of_pair)
    {
        start(&p, end_of_pair + 12.0, 204.0, target_name(now), 16.0, true, INK);
    }
    let pages: &[&[Target]] = if page.more { &MORE_TARGETS } else { &TARGETS };
    for (group, targets) in pages.iter().enumerate() {
        for (i, &target) in targets.iter().enumerate() {
            if when == When::Second && target == Target::NextMode {
                // The other modes would not have the way back.
                continue;
            }
            let cell = if page.more { more_cell(group, i) } else { target_cell(group, i) };
            let r = chip(ui, ("target", page.more, group, i), cell, "", target == now);
            let (fill, mark) = if target == now { (Color32::WHITE, INK) } else { (INK, Color32::WHITE) };
            icon::draw(&p, cell.center(), 25.0, icon::seen(target, profile.seen_as), fill, mark);
            let name = match icon::twin(target) {
                Some(twin) if profile.seen_as == Kind::Ps4 => twin.name(),
                _ => target_name(target),
            };
            if r.on_hover_text(shape(name)).clicked() {
                profile.set_target_in(when, button, target);
            }
            let back = profile.usual(when, button);
            if target == back && target != now {
                // The one to go back to.
                p.circle_filled(cell.right_top() + vec2(-7.0, 7.0), 2.5, OFF);
            }
        }
    }
    // The other page, at the end of the first group.
    let rest = target_cell(0, 19).union(target_cell(0, 20));
    page.more ^= chip(ui, "more targets", rest, if page.more { tr("Back", "رجوع") } else { tr("More", "أكثر") }, false).clicked();
    let seen = if profile.seen_as == Kind::Ps4 { "PS4" } else { "Xbox" };
    let words = if page.more {
        [(233.0, tr("Sticks", "العصي")), (369.0, tr("Mouse, and the battery", "الماوس، والبطارية")), (437.0, tr("Sound and music", "الصوت والمقاطع"))]
    } else {
        [(233.0, seen), (381.0, tr("Mouse", "الماوس")), (445.0, tr("Shortcuts, or press any key on your keyboard", "اختصارات، أو اضغط أي زر في الكيبورد"))]
    };
    for (y, word) in words {
        start(&p, PANEL, y, word, 13.0, false, MUTED);
    }
    if !page.more {
        let cell = target_cell(2, 4);
        if let Target::Key(_) = now {
            p.rect_filled(cell, 10.0, INK);
            icon::draw(&p, cell.center(), 24.0, Icon::Target(now), Color32::WHITE, INK);
        } else {
            p.rect_stroke(cell, 10.0, Stroke::new(1.0, LINE));
            icon::draw(&p, cell.center(), 26.0, Icon::Keyboard, OFF, Color32::WHITE);
        }
    }

    let action = profile.action(when, button);
    let is_macro = action.target == Target::Macro;
    if !matches!(action.target, Target::None | Target::Program | Target::Battery | Target::NextMode | Target::TurnOff) {
        start(&p, PANEL, PRESS_AT, tr("When held", "إذا مسكته"), 16.0, true, INK);
        let all = [
            (Press::Normal, if is_macro { tr("Once", "مرة وحدة") } else { tr("Normal", "عادي") }),
            (Press::Turbo, if is_macro { tr("Repeats", "يتكرر") } else { tr("Turbo", "تكرار سريع") }),
            (Press::Stays, tr("On / off", "يعلق")),
        ];
        let labels = all.map(|(_, word)| word);
        let at = all.iter().position(|(press, _)| *press == action.press).unwrap_or(0);
        if let Some(i) = segments(ui, "press", area(END - 290.0, PRESS_AT - 19.0, 290.0, 38.0), &labels, at) {
            profile.set_press(when, button, all[i].0);
        }
    }
    if is_macro {
        let steps = profile.action(when, button).steps;
        if steps.is_empty() {
            start(&p, PANEL, RECORD_AT, tr("Nothing recorded yet", "ما سجّلت شي للحين"), 15.0, false, MUTED);
        } else {
            show_steps(&p, steps, profile.seen_as, (PANEL, RECORD_AT), 1, END - 140.0);
        }
        if chip(ui, "record", area(END - 120.0, RECORD_AT - 19.0, 120.0, 38.0), tr("Record", "سجّل"), steps.is_empty()).clicked() {
            page.keys = pressed_keys();
            pad.shared.begin_exam(Exam::Macro(Recording::default()));
        }
    }

    if page.more && !is_macro && !(Button::EXTRA.contains(&button) && !Button::TOGETHER.contains(&button)) {
        meanwhile(ui, profile, button);
    }

    if let Some((layer, button, answer)) = &page.choosing {
        match answer.try_recv() {
            Err(TryRecvError::Empty) => {}
            answer => {
                if let Ok(Some(path)) = answer {
                    profile.set_program(*layer, *button, path);
                }
                page.choosing = None;
                // Enter may still be down.
                page.keys = pressed_keys();
            }
        }
    }
    let action = profile.action(when, button);
    if action.target == Target::Program {
        let name = std::path::Path::new(action.program).file_stem().map(|n| n.to_string_lossy().chars().take(28).collect::<String>());
        match &name {
            Some(name) => start(&p, PANEL, PRESS_AT, name, 16.0, true, INK),
            None => start(&p, PANEL, PRESS_AT, tr("Which program?", "أي برنامج؟"), 15.0, false, MUTED),
        };
        let choose = chip(ui, "program", area(END - 120.0, PRESS_AT - 19.0, 120.0, 38.0), tr("Choose", "اختر"), name.is_none());
        if choose.clicked() && page.choosing.is_none() {
            page.choosing = Some((when, button, ask_program(ui)));
        }
    }

    // Keys sent by the controller itself must not count.
    let quiet = input.map_or(true, |s| s.buttons == Buttons::NONE);
    let down = pressed_keys();
    if quiet && page.choosing.is_none() && ui.input(|i| i.focused) {
        if let Some(&code) = down.iter().find(|k| !page.keys.contains(k)) {
            profile.set_target_in(when, button, Target::Key(code));
        }
    }
    page.keys = down;
}

/// Lets the user choose a program. The window goes on meanwhile.
fn ask_program(ui: &Ui) -> Receiver<Option<String>> {
    let (tell, answer) = mpsc::channel();
    let ctx = ui.ctx().clone();
    thread::spawn(move || {
        let _ = tell.send(open::choose_program());
        ctx.request_repaint();
    });
    answer
}

/// What else can happen while a button is held.
fn meanwhile(ui: &Ui, profile: &mut Profile, button: Button) {
    let p = ui.painter();
    let mut extra = profile.extra(button);
    start(p, PANEL, RECORD_AT, tr("And with it", "ومعه"), 16.0, true, INK);
    let cell = |i: usize| area(END - 290.0 + 98.0 * i as f32, RECORD_AT - 19.0, 94.0, 38.0);
    if chip(ui, ("with it", 0), cell(0), tr("Shake", "اهتزاز"), extra.rumble > 0).clicked() {
        extra.rumble = if extra.rumble > 0 { 0 } else { 60 };
    }
    let words = tr("Mouse", "ماوس");
    let words = if extra.mouse == 1.0 { words.to_string() } else { format!("{words} {}%", (extra.mouse * 100.0).round()) };
    if chip(ui, ("with it", 1), cell(1), &words, extra.mouse != 1.0).clicked() {
        const SPEEDS: [f32; 4] = [1.0, 0.5, 0.25, 2.0];
        let now = SPEEDS.iter().position(|s| *s == extra.mouse).unwrap_or(SPEEDS.len() - 1);
        extra.mouse = SPEEDS[(now + 1) % SPEEDS.len()];
    }
    let r = chip(ui, ("with it", 2), cell(2), tr("Light", "إضاءة"), false);
    let colors = &COLORS[..COLORS.len() - 1];
    let now = extra.light.map(|led| colors.iter().position(|(_, l)| *l == led));
    if let Some(led) = extra.light {
        // The whole field, so that the colour is not to be missed.
        p.rect_filled(cell(2), 10.0, seen(led));
        crate::kit::text(p, cell(2).center(), eframe::egui::Align2::CENTER_CENTER, tr("Light", "إضاءة"), 15.0, true, Color32::WHITE);
    }
    if r.on_hover_text(shape(tr("Click again for the next colour", "اضغط مرة ثانية للون اللي بعده"))).clicked() {
        let next = now.map_or(0, |at| at.map_or(colors.len(), |i| i + 1));
        extra.light = colors.get(next).map(|(_, led)| *led);
    }
    profile.set_extra(button, extra);
}

/// Which buttons count as one when they are pressed together. Returns whether that is still
/// being found out.
fn choose_together(ui: &Ui, pad: &Pad, page: &mut Page, profile: &mut Profile, button: Button) -> bool {
    let p = ui.painter();
    let row = |buttons: &[Button], x: f32, y: f32| {
        let mut x = x;
        for (i, b) in buttons.iter().enumerate() {
            if i > 0 {
                x += 8.0 + start(p, x, y, "+", 18.0, true, MUTED);
            }
            let icon = icon::on(pad.model, *b, None);
            let wide = icon::width(icon, 30.0);
            icon::draw(p, at(x + wide / 2.0, y), 30.0, icon, INK, Color32::WHITE);
            x += wide + 8.0;
        }
    };
    let parts: Vec<Button> = profile.together.get(&button).into_iter().flatten().copied().collect();
    let running = match pad.shared.exam() {
        Some(Exam::Buttons(all)) => Some(all),
        _ => None,
    };
    let Some(all) = running else {
        if parts.is_empty() {
            pad.shared.begin_exam(Exam::Buttons(Buttons::NONE));
            return true;
        }
        row(&parts, START, 500.0);
        if chip(ui, "other buttons", area(360.0, 481.0, 120.0, 38.0), tr("Change", "غيّرها"), false).clicked() {
            pad.shared.begin_exam(Exam::Buttons(Buttons::NONE));
        }
        return false;
    };
    let pressed: Vec<Button> = Button::REAL.iter().copied().filter(|b| all.contains(*b)).collect();
    p.circle_filled(at(PANEL + 7.0, 208.0), 6.0, crate::kit::RED);
    start(p, PANEL + 24.0, 208.0, tr("Press the buttons together", "اضغط الأزرار مع بعض"), 17.0, true, INK);
    let why = tr("On the controller, two or more, and let go. Then you choose what they do.", "على اليد، زرين أو أكثر، واتركهم. وبعدها تختار وش يسوون.");
    wrapped(p, PANEL, 238.0, END - PANEL, why, 14.0, MUTED);
    p.rect_filled(area(PANEL, 284.0, END - PANEL, 90.0), 14.0, SOFT);
    row(&pressed[..pressed.len().min(7)], PANEL + 16.0, 329.0);
    let free = pad.shared.status().input.map_or(true, |s| s.buttons == Buttons::NONE);
    if free && pressed.len() > 1 {
        let parts = pressed.into_iter().collect();
        pad.shared.end_exam();
        // The same ones again: that is a change of what is there, not another one.
        if let Some((&same, _)) = profile.together.iter().find(|(b, all)| **b != button && **all == parts) {
            pick(page, profile, When::Normal, same);
            return true;
        }
        profile.together.insert(button, parts);
        page.keys = pressed_keys();
    } else if chip(ui, "cancel together", area(PANEL, 394.0, 120.0, 42.0), tr("Cancel", "إلغاء"), false).clicked() {
        pad.shared.end_exam();
        if parts.is_empty() {
            page.picked = None;
        }
    }
    true
}

/// The movements that can work like buttons, to choose one.
fn choose_movement(ui: &Ui, page: &mut Page, profile: &Profile) {
    let p = ui.painter();
    start(p, PANEL, 208.0, tr("Choose one, and give it a button", "اختر وحدة وعطها زر"), 17.0, true, INK);
    for (row, (title, buttons)) in movements().into_iter().enumerate() {
        start(p, PANEL, movement_cell(row, 0).center().y, title, 15.0, false, INK);
        for (i, &button) in buttons.iter().enumerate() {
            let job = JOBS.into_iter().find(|w| profile.is_changed(*w, button));
            let (cell, on) = (movement_cell(row, i), job.is_some());
            if chip(ui, ("movement", row, i), cell, "", on).clicked() {
                pick(page, profile, job.unwrap_or_default(), button);
            }
            let (fill, mark) = if on { (Color32::WHITE, INK) } else { (INK, Color32::WHITE) };
            icon::draw(p, cell.center(), 28.0, Icon::Pad(button, None), fill, mark);
        }
    }
}

/// Which button brings the second layer.
fn choose_shift(ui: &Ui, pad: &Pad, page: &mut Page, profile: &mut Profile) {
    let p = ui.painter();
    start(p, PANEL, 208.0, tr("Hold a button, and the others do something else", "امسك زر، والباقي يصير لهم وظيفة ثانية"), 17.0, true, INK);
    start(p, PANEL, 238.0, tr("Which one do you want to hold? It does nothing else then.", "أي زر تبي تمسك؟ ما راح يسوي شي غيره."), 14.0, false, MUTED);
    for (i, &button) in SHIFTS.iter().enumerate() {
        let on = profile.shift == Some(button);
        let cell = shift_cell(i);
        let (fill, mark) = if on { (Color32::WHITE, INK) } else { (INK, Color32::WHITE) };
        if chip(ui, ("shift", i), cell, "", on).clicked() {
            // The button that was being changed goes on, unless it is now the one to hold.
            let other = page.picked.filter(|b| *b != button && Some(*b) != profile.shift);
            profile.shift = Some(button);
            match other {
                Some(other) => pick(page, profile, When::Second, other),
                None => done(page),
            }
        }
        icon::draw(p, cell.center(), 30.0, icon::on(pad.model, button, None), fill, mark);
    }
    if chip(ui, "done", area(PANEL, 410.0, 110.0, 42.0), tr("Back", "رجوع"), false).clicked() {
        return done(page);
    }
    if profile.shift.is_some() && chip(ui, "no shift", area(PANEL + 120.0, 410.0, 110.0, 42.0), tr("Delete", "احذف"), false).clicked() {
        let before = profile.clone();
        profile.shift = None;
        page.removed = Some(Box::new((before, profile.clone())));
        done(page);
    }
}

/// The buttons of a macro in order, in this many lines.
fn show_steps(p: &Painter, steps: &[Step], seen_as: Kind, (from, top): (f32, f32), lines: usize, to: f32) {
    let (mut x, mut line) = (from, 0);
    // The end is what matters while recording more than fits.
    let widths: Vec<f32> = steps.iter().map(|s| icon::width(icon::seen(s.target, seen_as), 26.0) + 8.0).collect();
    let room = (to - from - 20.0) * lines as f32 - 40.0 * (lines - 1) as f32;
    let mut first = 0;
    while lines > 1 && widths[first..].iter().sum::<f32>() > room {
        first += 1;
    }
    for (step, width) in steps.iter().zip(widths).skip(first) {
        if x + width > to - 16.0 {
            line += 1;
            x = from;
            if line == lines {
                start(p, to - 14.0, top + 34.0 * (lines - 1) as f32, "…", 16.0, true, MUTED);
                return;
            }
        }
        icon::draw(p, at(x + (width - 8.0) / 2.0, top + 34.0 * line as f32), 26.0, icon::seen(step.target, seen_as), INK, Color32::WHITE);
        x += width;
    }
}

/// Shows what is recorded, until the user is done.
fn record(ui: &Ui, pad: &Pad, page: &mut Page, profile: &mut Profile, button: Button, recording: &Recording) {
    let p = ui.painter();
    let now = Instant::now();
    let steps = recording.steps(now);
    p.circle_filled(at(PANEL + 7.0, 208.0), 6.0, crate::kit::RED);
    start(p, PANEL + 24.0, 208.0, tr("Recording: press the buttons in order", "يسجّل: اضغط الأزرار بالترتيب"), 17.0, true, INK);
    let why = tr("On the controller or the keyboard. It remembers the time between them. The game does not get them.", "من اليد أو الكيبورد. يحفظ الوقت بينهم بعد. واللعبة ما يوصلها شي.");
    wrapped(p, PANEL, 238.0, END - PANEL, why, 14.0, MUTED);
    p.rect_filled(area(PANEL, 284.0, END - PANEL, 190.0), 14.0, SOFT);
    if !steps.is_empty() {
        show_steps(p, &steps, profile.seen_as, (PANEL + 14.0, 312.0), 5, END - 8.0);
        let seconds = f64::from(macros::length(&steps)) / 1000.0;
        end(p, END, 494.0, &format!("{seconds:.1} {}", tr("s", "ث")), 14.0, true, MUTED);
    }
    let keys = pressed_keys();
    if ui.input(|i| i.focused) {
        let down: Vec<Target> = keys.iter().filter(|k| !page.keys.contains(k)).map(|k| Target::Key(*k)).collect();
        pad.shared.record_keys(&down);
    }
    // Keys that were held before do not count until they are let go.
    page.keys.retain(|k| keys.contains(k));
    let done = chip(ui, "recorded", area(PANEL, 514.0, 150.0, 42.0), tr("Done", "تمام"), true).clicked() || recording.is_full(now);
    let cancel = chip(ui, "cancel", area(PANEL + 160.0, 514.0, 120.0, 42.0), tr("Cancel", "إلغاء"), false).clicked();
    if done || cancel {
        pad.shared.end_exam();
        page.keys = keys;
        if done && !steps.is_empty() {
            profile.set_macro(page.when, button, steps);
        }
    }
}

/// The middle of the stick enlarged, with the part where it does nothing in grey.
fn stick(p: &Painter, y: f32, deadzone: u8, now: Option<(u8, u8)>) {
    let (center, radius) = (at(586.0, y), 22.0);
    p.circle(center, radius, Color32::WHITE, Stroke::new(1.5, OFF));
    p.circle_filled(center, radius * (f32::from(deadzone) / DEADZONE).min(1.0), Color32::from_gray(0xB8));
    if let Some((x, y)) = now {
        let away = vec2(f32::from(x) - 128.0, f32::from(y) - 128.0) / 128.0 * 100.0 / DEADZONE;
        p.circle_filled(center + away / away.length().max(1.0) * radius, 3.5, INK);
    }
}

fn sticks(ui: &Ui, rows: &mut Rows, pad: &Pad, page: &mut Page, profile: &mut Profile, world: &mut World) {
    let input = pad.shared.status().input;
    let corrected = pad.shared.calibration().is_some();
    let why = if corrected {
        tr("Your sticks are corrected. Test again if they get worse", "عصيك متعدّلة. أعد الفحص إذا رجعت تخرب")
    } else {
        tr("For sticks that move by themselves: turn them, and it fixes them", "إذا العصا تتحرك لحالها: لفها بس، والبرنامج يضبطها")
    };
    let rect = rows.control(tr("Drift test", "فحص الانحراف"), why, 140.0);
    if chip(ui, "drift", rect, tr("Start", "ابدأ"), !corrected).clicked() && input.is_some() {
        exam::begin(pad, page);
    }
    if corrected && chip(ui, "uncorrected", area(END - 290.0, rows.y - rows.step - 19.0, 142.0, 38.0), tr("Undo", "شيل التعديل"), false).clicked() {
        pad.shared.set_calibration(None);
        if let Some(Err(e)) = world.store.map(|s| s.set_calibration(&pad.id, None)) {
            *world.error = Some(e);
        }
    }
    let (stick_word, mouse) = (tr("Stick", "عصا"), tr("Mouse", "ماوس"));
    for (title, value, keys) in [
        (tr("Left stick works as", "العصا اليسرى تشتغل كـ"), &mut profile.left_use, "W A S D"),
        (tr("Right stick works as", "العصا اليمنى تشتغل كـ"), &mut profile.right_use, tr("Arrow keys", "أسهم الكيبورد")),
    ] {
        let all = [(StickUse::Stick, stick_word), (StickUse::Mouse, mouse), (StickUse::Keys, keys)];
        rows.choice(ui, title, tr("Stick is right for almost every game", "خلها عصا لأغلب الألعاب"), 300.0, &all, value);
    }
    let why = tr("If it moves by itself, raise this until the dot stays in the grey", "إذا تتحرك لحالها، زوّدها لين تبقى النقطة داخل الرمادي");
    for (title, value, now) in [
        (tr("Left stick dead zone", "ثبات العصا اليسرى"), &mut profile.left_deadzone, input.map(|s| (s.left_x, s.left_y))),
        (tr("Right stick dead zone", "ثبات العصا اليمنى"), &mut profile.right_deadzone, input.map(|s| (s.right_x, s.right_y))),
    ] {
        stick(&rows.p, rows.y, *value, now);
        if let (Some(new), _) = rows.slide(ui, title, why, f32::from(*value), (0.0, DEADZONE), &format!("{value}%")) {
            *value = new.round() as u8;
        }
    }
    let all = [(Response::Fine, tr("Precise", "دقيقة")), (Response::Normal, tr("Normal", "عادية")), (Response::Quick, tr("Fast", "سريعة"))];
    rows.choice(ui, tr("Response", "الاستجابة"), tr("Precise: small movements do less, better for aiming", "دقيقة: الحركة الصغيرة أبطأ، أفضل للتصويب"), 300.0, &all, &mut profile.response);
    let rect = rows.control(tr("Flip a stick", "اعكس العصا"), tr("Push up to look down, like in a plane", "ادفع فوق عشان تنظر تحت، مثل الطيارة"), 300.0);
    let all = [
        ("L ↔", &mut profile.invert_left_x),
        ("L ↕", &mut profile.invert_left_y),
        ("R ↔", &mut profile.invert_right_x),
        ("R ↕", &mut profile.invert_right_y),
    ];
    for (i, (label, on)) in all.into_iter().enumerate() {
        let rect = area(END - 300.0 + 76.0 * i as f32, rect.top(), 72.0, 38.0);
        *on ^= chip(ui, ("invert", i), rect, label, *on).clicked();
    }
    if [profile.left_use, profile.right_use].contains(&StickUse::Mouse) {
        rows.speed(ui, tr("Mouse speed", "سرعة الماوس"), tr("For the stick that works as a mouse", "للعصا اللي تشتغل كماوس"), &mut profile.stick_mouse);
    }
}

fn triggers(ui: &Ui, rows: &mut Rows, pad: &Pad, profile: &mut Profile) {
    let input = pad.shared.status().input;
    let y = rows.next(tr("Now", "الحين"), tr("Pull them to see how far they go", "اضغطهم وشوف لوين يوصلون"));
    for (x, button) in [(710.0, Button::L2), (840.0, Button::R2)] {
        let value = input.as_ref().and_then(|s| pull(s, button));
        icon::draw(&rows.p, at(x, y), 36.0, icon::on(pad.model, button, value), INK, Color32::WHITE);
        end(&rows.p, x + 80.0, y, &format!("{}%", icon::percent(value.unwrap_or(0))), 16.0, true, INK);
    }
    let (from, to) = (&mut profile.trigger_deadzone, &mut profile.trigger_full);
    let why = tr("Raise it if they press by themselves", "زوّدها إذا كانت تنضغط لحالها");
    if let (Some(new), _) = rows.slide(ui, tr("Starts at", "تبدأ من"), why, f32::from(*from), (0.0, 40.0), &format!("{from}%")) {
        *from = (new.round() as u8).min(to.saturating_sub(5));
    }
    let why = tr("Lower it to shoot with a short pull", "نزّلها عشان تطلق بضغطة قصيرة");
    if let (Some(new), _) = rows.slide(ui, tr("Fully pressed at", "تنحسب كاملة عند"), why, f32::from(*to), (10.0, 100.0), &format!("{to}%")) {
        *to = (new.round() as u8).max(*from + 5);
    }
    if pad.model == Model::DualSense {
        let all = [(Feel::Off, tr("Off", "مطفي")), (Feel::Firm, tr("Firm", "ثقيل")), (Feel::Click, tr("Gun", "زناد"))];
        rows.choice(ui, tr("Trigger resistance", "مقاومة الضغطة"), tr("Only PS5 controllers have this", "موجودة في يد PS5 بس"), 300.0, &all, &mut profile.trigger_feel);
    }
}

fn motion(ui: &Ui, rows: &mut Rows, pad: &Pad, profile: &mut Profile, world: &mut World) {
    if exam::motion(ui, pad, light(profile, None), *world.motion) {
        return;
    }
    let gyro = &mut profile.gyro;
    let all = [(GyroMode::Off, tr("Off", "مطفي")), (GyroMode::RightStick, tr("Right stick", "العصا اليمنى")), (GyroMode::Mouse, tr("Mouse", "ماوس"))];
    rows.choice(ui, tr("Aim by tilting the controller", "صوّب بتحريك اليد"), tr("Tilting moves the right stick or the mouse", "تحريك اليد يحرك العصا اليمنى أو الماوس"), 330.0, &all, &mut gyro.mode);
    if gyro.mode != GyroMode::Off {
        let rect = rows.control(tr("When", "متى تشتغل"), tr("All the time, or only while you hold a button", "دايم، أو بس وانت ماسك زر"), 260.0);
        let holds = [None, Some(Button::L2), Some(Button::R1)];
        let labels = [tr("Always", "دايم"), "      ", "      "];
        let now = holds.iter().position(|h| *h == gyro.hold).unwrap_or(holds.len());
        if let Some(i) = segments(ui, "hold", rect, &labels, now) {
            gyro.hold = holds[i];
        }
        for (i, cell) in cells(rect, &labels).into_iter().enumerate() {
            if let Some(button) = holds[i] {
                let (fill, mark) = if i == now { (Color32::WHITE, INK) } else { (INK, Color32::WHITE) };
                icon::draw(&rows.p, cell.center(), 24.0, Icon::Pad(button, None), fill, mark);
            }
        }
        rows.speed(ui, tr("Tilt speed", "سرعة الحركة"), tr("How far the aim goes when you tilt", "كم يتحرك التصويب إذا حركت اليد"), &mut gyro.sensitivity);
        let rect = rows.control(tr("Flip the direction", "اعكس الاتجاه"), tr("If it goes the wrong way", "إذا كان يروح بالعكس"), 300.0);
        let labels = [tr("Left and right", "يمين ويسار"), tr("Up and down", "فوق وتحت")];
        for (i, on) in [&mut gyro.invert_x, &mut gyro.invert_y].into_iter().enumerate() {
            let rect = area(END - 300.0 + 154.0 * i as f32, 0.0, 146.0, 1.0).with_min_y(rect.top()).with_max_y(rect.bottom());
            *on ^= chip(ui, ("flip", i), rect, labels[i], *on).clicked();
        }
    }
    let touchpad = &mut profile.touchpad;
    let why = match (touchpad.mouse, touchpad.swipes) {
        (true, _) => tr("Slide to move, tap to click, two fingers to scroll", "اسحب يتحرك، نقرة تضغط، وإصبعين للتمرير"),
        (_, true) => tr("Every swipe presses an arrow of the controller", "كل سحبة تضغط سهم من أسهم اليد"),
        _ => tr("It can move the mouse or press the arrows", "تقدر تحرك الماوس أو تضغط الأسهم"),
    };
    let all = [((false, false), tr("Off", "مطفي")), ((true, false), tr("Mouse", "ماوس")), ((false, true), tr("Arrows", "أسهم"))];
    let mut now = (touchpad.mouse, touchpad.swipes && !touchpad.mouse);
    rows.choice(ui, tr("Touchpad", "لوحة اللمس"), why, 330.0, &all, &mut now);
    (touchpad.mouse, touchpad.swipes) = now;
    if profile.touchpad.mouse {
        rows.speed(ui, tr("Touchpad speed", "سرعة اللمس"), tr("How far the pointer goes", "كم يتحرك المؤشر"), &mut profile.touchpad.sensitivity);
    }
    let title = tr("Motion for emulators", "الحركة للمحاكيات");
    if chip(ui, "try motion", area(END - 172.0, rows.y - 19.0, 96.0, 38.0), tr("Try it", "جرّبها"), false).clicked() {
        pad.shared.begin_exam(Exam::Motion(Default::default()));
    }
    let why = tr("For Cemu, Dolphin, Yuzu... Choose Cemuhook or DSU there. For all modes", "لـ Cemu وDolphin وYuzu... اختر فيها Cemuhook أو DSU. لكل الأوضاع");
    rows.toggle(ui, title, world.motion_error.unwrap_or(why), world.motion);
    if world.motion_error.is_some() {
        rows.p.circle_filled(at(START - 14.0, rows.y - rows.step), 4.0, WARNING);
    }
}

pub fn color_at(i: usize) -> f32 {
    END - 16.0 - 40.0 * (COLORS.len() - 1 - i) as f32
}

fn light_and_vibration(ui: &mut Ui, rows: &mut Rows, pad: &Pad, profile: &mut Profile) {
    let y = rows.next(tr("Light colour", "لون الإضاءة"), tr("Your own, by battery, all in turn, or one of these", "لونك، أو حسب البطارية، أو كلها، أو وحدة"));
    let p = rows.p.clone();
    let center = at(color_at(0) - 40.0, y);
    let r = click(ui, "rainbow", Rect::from_center_size(center, vec2(38.0, 40.0)));
    for (i, (shown, _)) in COLORS[..COLORS.len() - 1].iter().enumerate() {
        let part = std::f32::consts::TAU / (COLORS.len() - 1) as f32;
        let edge = |k: usize| center + 12.0 * Vec2::angled(part * (i as f32 + k as f32 / 4.0));
        p.add(Shape::convex_polygon([center].into_iter().chain((0..=4).map(edge)).collect(), *shown, Stroke::NONE));
    }
    let rainbow = profile.rainbow && !profile.battery_light;
    if rainbow || r.hovered() {
        p.circle_stroke(center, 16.0, Stroke::new(2.5, if rainbow { INK } else { LINE }));
    }
    if r.on_hover_text(shape(tr("All colours, one after the other", "كل الألوان ورا بعض"))).clicked() {
        (profile.rainbow, profile.battery_light) = (true, false);
    }

    let center = at(color_at(0) - 80.0, y);
    let r = click(ui, "battery light", Rect::from_center_size(center, vec2(38.0, 40.0)));
    if profile.battery_light || r.hovered() {
        p.circle_stroke(center, 16.0, Stroke::new(2.5, if profile.battery_light { INK } else { LINE }));
    }
    icon::draw(&p, center, 18.0, Icon::Target(Target::Battery), seen(battery_color(100)), Color32::WHITE);
    let words = tr("Green when the battery is full, red when it is empty", "أخضر إذا البطارية مليانة، وأحمر إذا فاضية");
    if r.on_hover_text(shape(words)).clicked() {
        profile.battery_light = true;
    }

    // Any other colour, from the picker of the window library.
    let center = at(color_at(0) - 120.0, y);
    let own = !profile.rainbow && !profile.battery_light && !COLORS.iter().any(|(_, led)| *led == profile.lightbar);
    let mut led = if own { profile.lightbar } else { [235, 235, 240] };
    let r = ui.scope(|ui| {
        ui.spacing_mut().interact_size = vec2(24.0, 24.0);
        ui.put(Rect::from_center_size(center, vec2(24.0, 24.0)), |ui: &mut Ui| ui.color_edit_button_srgb(&mut led))
    });
    if r.inner.changed() {
        (profile.lightbar, profile.rainbow, profile.battery_light) = (led, false, false);
    }
    if own {
        p.circle_stroke(center, 16.0, Stroke::new(2.5, INK));
    }
    let r = r.inner.on_hover_text(shape(tr("Your own colour", "اللون اللي تبيه")));
    if !own && !r.has_focus() {
        p.line_segment([center - vec2(5.0, 0.0), center + vec2(5.0, 0.0)], Stroke::new(2.0, INK));
        p.line_segment([center - vec2(0.0, 5.0), center + vec2(0.0, 5.0)], Stroke::new(2.0, INK));
    }
    for (i, (shown, led)) in COLORS.iter().enumerate() {
        let center = at(color_at(i), y);
        let r = click(ui, ("color", i), Rect::from_center_size(center, vec2(38.0, 40.0)));
        let chosen = *led == profile.lightbar && !profile.rainbow && !profile.battery_light;
        if i + 1 == COLORS.len() {
            p.circle_stroke(center, 11.0, Stroke::new(2.0, OFF));
            p.line_segment([center + vec2(-7.0, 7.0), center + vec2(7.0, -7.0)], Stroke::new(2.0, OFF));
        } else {
            p.circle_filled(center, 12.0, *shown);
        }
        if chosen || r.hovered() {
            p.circle_stroke(center, 16.0, Stroke::new(2.5, if chosen { INK } else { LINE }));
        }
        if r.clicked() {
            (profile.lightbar, profile.rainbow, profile.battery_light) = (*led, false, false);
        }
    }
    let why = tr("0% turns it off", "0% يطفيه");
    let (new, done) = rows.slide(ui, tr("Vibration strength", "قوة الاهتزاز"), why, f32::from(profile.rumble), (0.0, 100.0), &format!("{}%", profile.rumble));
    if let Some(new) = new {
        profile.rumble = (new / 5.0).round() as u8 * 5;
    }
    let rect = rows.control(tr("Test the vibration", "جرّب الاهتزاز"), tr("The controller shakes for a moment", "تهتز اليد لحظة"), 140.0);
    // Feeling the new strength says more than a number.
    if chip(ui, "try", rect, tr("Test", "جرّب"), false).clicked() || done {
        pad.shared.set_profile(profile.clone());
        pad.shared.test_rumble();
    }
}

fn battery(ui: &Ui, rows: &mut Rows, pad: &Pad, profile: &mut Profile, world: &mut World) {
    let y = rows.y;
    let labels = [tr("Never", "لا"), tr("5 min", "5 د"), tr("10 min", "10 د"), tr("30 min", "30 د")];
    let all: Vec<(u8, &str)> = IDLE.into_iter().zip(labels).collect();
    let why = tr("Only over Bluetooth. PS turns it on again", "بالبلوتوث بس. زر PS يرجّعها");
    rows.choice(ui, tr("Turn it off when nobody uses it", "طفّ اليد إذا تركتها"), why, 300.0, &all, &mut profile.idle_off);
    if pad.shared.status().controller.is_some_and(|(_, c)| c == Connection::Bluetooth) {
        if chip(ui, "turn off", area(END - 390.0, y - 19.0, 76.0, 38.0), tr("Now", "الحين"), false).clicked() {
            pad.shared.turn_off();
        }
    }
    let y = rows.y;
    let why = tr("Press both together. Over Bluetooth, for all modes", "اضغطهم مع بعض. بالبلوتوث، ولكل الأوضاع");
    rows.toggle(ui, tr("PS and the touchpad turn it off", "زر PS مع لوحة اللمس يطفّونها"), why, world.ps_touch);
    for (x, button) in [(END - 158.0, Button::Ps), (END - 104.0, Button::Touchpad)] {
        icon::draw(&rows.p, at(x, y), 28.0, icon::on(pad.model, button, None), if *world.ps_touch { INK } else { OFF }, Color32::WHITE);
    }
    let why = tr("Bluetooth controllers, so that the battery lasts. For all modes", "أيدي البلوتوث، عشان البطارية ما تخلص. لكل الأوضاع");
    rows.toggle(ui, tr("Turn off the controller when I exit Padbridge", "طفّ اليد إذا سكّرت البرنامج"), why, world.exit_off);
    let why = tr("Plugged in, it leaves Bluetooth. In the computer it goes on by cable", "إذا شبكتها تترك البلوتوث. ومن الكمبيوتر تكمل بالكيبل");
    rows.toggle(ui, tr("Charge faster", "شحن أسرع"), why, &mut profile.quick_charge);
    let why = tr("The light slowly comes and goes until you unplug it", "الإضاءة تخفت وترجع بهدوء لين تفصلها");
    rows.toggle(ui, tr("Show that it is charging", "بيّن إنها تشحن"), why, &mut profile.breathe);
    let why = tr("When 10% is left, it blinks red and Windows tells you", "إذا بقى 10% ترمش أحمر ويطلع لك تنبيه");
    rows.toggle(ui, tr("Warn when the battery is low", "نبّهني إذا البطارية قليلة"), why, &mut profile.low_battery_blink);
}

/// A program that opens together with this mode.
fn launch(ui: &Ui, rows: &mut Rows, page: &mut Page, profile: &mut Profile) {
    if let Some(answer) = &page.launching {
        match answer.try_recv() {
            Err(TryRecvError::Empty) => {}
            answer => {
                if let Ok(Some(path)) = answer {
                    profile.launch = path;
                }
                page.launching = None;
            }
        }
    }
    let name = std::path::Path::new(&profile.launch).file_stem().map(|n| n.to_string_lossy().chars().take(40).collect::<String>());
    let why = tr("Like the game itself. It opens when you go over to this mode", "مثل اللعبة نفسها. يفتح إذا انتقلت لهذا الوضع");
    let rect = rows.control(tr("Open a program with this mode", "افتح برنامج مع هذا الوضع"), name.as_deref().unwrap_or(why), 120.0);
    if chip(ui, "launch", rect, tr("Choose", "اختر"), false).clicked() && page.launching.is_none() {
        page.launching = Some(ask_program(ui));
    }
    if name.is_some() && chip(ui, "no launch", area(END - 222.0, rect.top(), 94.0, 38.0), tr("Remove", "شيله"), false).clicked() {
        profile.launch.clear();
    }
}

fn hiding(ui: &Ui, rows: &mut Rows, world: &mut World) {
    let title = tr("Hide the real controller", "إخفاء اليد الأصلية");
    let open = |what: String| thread::spawn(move || open::open(&what));
    if !world.hiding.installed {
        let progress = crate::setup_line(setup::now());
        let why = tr("Then games do not see two. This needs the free program HidHide", "عشان اللعبة ما تشوف يدين. يحتاج برنامج HidHide المجاني");
        let rect = rows.control(title, progress.as_ref().map_or(why, |(line, _)| line), 140.0);
        match progress {
            Some((_, false)) => {}
            Some((_, true)) => {
                if chip(ui, "get hidhide", rect, tr("Open the page", "افتح الصفحة"), false).clicked() {
                    open(HIDHIDE_PAGE.into());
                }
            }
            None => {
                if chip(ui, "get hidhide", rect, tr("Install", "ركّبه"), false).clicked() {
                    setup::begin(false);
                }
            }
        }
        return;
    }
    let why = match (world.hiding.failed, *world.hide) {
        (true, _) => tr("Did not work. Close the HidHide window and try again", "ما ضبطت. سكّر نافذة HidHide وجرّب مرة ثانية"),
        (_, true) => tr("Games only see one controller. For all modes", "اللعبة تشوف يد وحدة بس. لكل الأوضاع"),
        (_, false) => tr("Visible now. Games may see two controllers", "ظاهرة الحين. ممكن اللعبة تشوف يدين"),
    };
    let y = rows.next(title, why);
    *world.hide ^= switch(ui, title, area(END - 60.0, y - 16.0, 60.0, 32.0), *world.hide, INK).clicked();
    if world.hiding.failed {
        rows.p.circle_filled(at(START - 14.0, y), 4.0, WARNING);
    }
    // Everything else is in the program that comes with the driver.
    if chip(ui, "hidhide", area(END - 194.0, y - 19.0, 120.0, 38.0), "HidHide", false).clicked() {
        hide::control_panel().map(open);
    }
}

fn more(ui: &Ui, rows: &mut Rows, pad: &Pad, page: &mut Page, profile: &mut Profile, world: &mut World) {
    let p = rows.p.clone();
    // This row is higher, for the names below.
    let y = rows.y;
    start(&p, START, y - 11.0, tr("Turn on this mode when a game opens", "شغّل هذا الوضع لحاله إذا فتحت لعبة"), 16.0, true, INK);
    start(&p, START, y + 11.0, tr("Choose the game. When you leave it, the mode from before comes back", "اختر اللعبة. وإذا طلعت منها يرجع الوضع اللي قبل"), 14.0, false, MUTED);
    let mut x = START;
    let others = world.recent.iter().filter(|p| !profile.games.contains(p));
    let all: Vec<(String, bool)> = profile.games.iter().map(|g| (g.clone(), true)).chain(others.map(|g| (g.clone(), false))).collect();
    for (program, on) in &all {
        let name: String = program.trim_end_matches(".exe").chars().take(24).collect();
        let label = if *on { format!("{name}  ×") } else { format!("+  {name}") };
        let width = p.layout_no_wrap(shape(&label), FontId::new(15.0, crate::kit::bold()), INK).size().x + 30.0;
        if x + width > END {
            break;
        }
        if chip(ui, ("game", program), area(x, y + 30.0, width, 38.0), &label, *on).clicked() {
            if *on {
                profile.games.retain(|g| g != program);
            } else {
                profile.games.push(program.clone());
            }
        }
        x += width + 8.0;
    }
    if all.is_empty() {
        start(&p, START, y + 49.0, tr("Open the game once, and it shows up here.", "افتح اللعبة مرة وتطلع لك هنا."), 15.0, false, INK);
    }
    p.line_segment([at(START, y + 80.0), at(END, y + 80.0)], Stroke::new(1.0, LINE));
    rows.y = y + 110.0;

    let all = [(Kind::Xbox, "Xbox"), (Kind::Ps4, "PS4"), (Kind::None, tr("Nothing", "ولا شي"))];
    let why = if pad.number > XBOX_MOST {
        tr("PS4, because Windows only knows 4 Xbox ones. For Xbox, give it number 1 to 4 below", "PS4، لأن ويندوز يعرف 4 أيدي Xbox بس. تبيها Xbox؟ عطها رقم من 1 إلى 4 تحت")
    } else {
        tr("Xbox is best, also with Steam. PS4 for PlayStation buttons or motion", "Xbox أحسن شي، ومع ستيم بعد. PS4 لأزرار بلايستيشن أو الحركة")
    };
    rows.choice(ui, tr("Games see it as", "اللعبة تشوف يدك كـ"), why, 290.0, &all, &mut profile.seen_as);
    hiding(ui, rows, world);
    launch(ui, rows, page, profile);
    this_mode(ui, rows, pad, page, profile);
    if world.numbers.len() > 1 {
        let names: Vec<String> = world.numbers.iter().map(usize::to_string).collect();
        let all: Vec<(usize, &str)> = world.numbers.iter().copied().zip(names.iter().map(String::as_str)).collect();
        let why = tr("Player 1 in the game, and so on. Games lose them for a moment", "اللاعب الأول في اللعبة وهكذا. تنفصل الأيدي لحظة وترجع");
        rows.choice(ui, tr("Number of this controller", "رقم هذي اليد"), why, 42.0 * all.len() as f32 + 20.0, &all, &mut world.number);
    }
}

/// Everything that can be done with the settings of this mode as a whole.
fn this_mode(ui: &Ui, rows: &mut Rows, pad: &Pad, page: &mut Page, profile: &mut Profile) {
    if let Some((new, answer)) = &page.filing {
        match answer.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Some(path)) => {
                let path = std::path::Path::new(&path);
                page.note = Some(if *new {
                    match profile.save(path) {
                        Ok(()) => (tr("Saved to the file", "انحفظت في الملف"), false),
                        Err(_) => (tr("That file could not be written", "ما قدر يكتب الملف"), true),
                    }
                } else {
                    match Profile::load(path) {
                        // Which game belongs to it, and its name, are not the business of a file.
                        Ok(other) => {
                            *profile = profile.like(other);
                            (tr("This mode is now like the file", "صار الوضع مثل الملف"), false)
                        }
                        Err(_) => (tr("That file is not from Padbridge", "هذا الملف مو من Padbridge"), true),
                    }
                });
                page.filing = None;
            }
            _ => page.filing = None,
        }
    }
    let why = tr("Copy it to another mode, or keep it in a file", "انسخه لوضع ثاني، أو احفظه في ملف");
    let (why, problem) = page.note.unwrap_or((why, false));
    let y = rows.next(tr("All settings of this mode", "كل إعدادات هذا الوضع"), why);
    if problem {
        rows.p.circle_filled(at(START - 14.0, y), 4.0, WARNING);
    }
    let words = [(tr("Copy to", "انسخ لـ"), 96.0), (tr("Save", "احفظ"), 80.0), (tr("Open", "افتح"), 80.0), (tr("Reset", "الأصلي"), 84.0)];
    let mut x = END - words.iter().map(|(_, width)| width + 8.0).sum::<f32>() + 8.0;
    for (i, (word, width)) in words.into_iter().enumerate() {
        let clicked = chip(ui, ("whole", i), area(x, y - 19.0, width, 38.0), word, false).clicked();
        x += width + 8.0;
        if !clicked {
            continue;
        }
        page.note = None;
        match i {
            0 => page.modes = Some(List::to_copy()),
            3 => *profile = profile.like(default_profile(pad.number)),
            _ if page.filing.is_none() => {
                let (new, (tell, answer), ctx) = (i == 1, mpsc::channel(), ui.ctx().clone());
                page.filing = Some((new, answer));
                thread::spawn(move || {
                    let _ = tell.send(open::choose_settings(new));
                    ctx.request_repaint();
                });
            }
            _ => {}
        }
    }
}
