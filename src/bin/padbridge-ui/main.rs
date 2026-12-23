//! The window: a card for every controller that shows what is pressed, and behind each card
//! everything that can be set for it.
#![windows_subsystem = "windows"]

mod exam;
mod icon;
mod kit;
mod mode_list;
mod modes;
mod picture;
mod settings;
mod tray;

use eframe::egui::epaint::PathShape;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontData, FontDefinitions, FontFamily, Painter, Rect, Response, Shape,
    Stroke, Ui, ViewportCommand,
};
use kit::*;
use mode_list::{Entry, List, Wish};
use modes::{default_profile, file, load, Modes, Recent};
use padbridge::arabic::shape;
use padbridge::autostart;
use padbridge::bridge::{LOW_BATTERY, PS_TOUCH_OFF, XBOX_MOST};
use padbridge::device::ON_ADAPTER;
use padbridge::hide;
use padbridge::hub::{Hub, Pad, View};
use padbridge::instance::Instance;
use padbridge::mouse::WindowsMouse;
use padbridge::smooth::SmoothMouse;
use padbridge::profile::{Kind, Profile, Store, Target};
use padbridge::profile::When;
use padbridge::report::{Battery, Button, Connection, Model, State};
use padbridge::setup::{self, Setup};
use padbridge::virtual_pad::{self, NO_DRIVER};
use picture::{Look, Place};
use tray::Tray;
use settings::{light, pull, Hiding, HIDHIDE_PAGE, Page, World};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows_sys::core::w;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, MSG, SC_CLOSE, SW_RESTORE, SW_SHOWNOACTIVATE, WM_CLOSE,
    WM_SYSCOMMAND,
};
use winit::platform::windows::EventLoopBuilderExtWindows;

const TITLE: &str = "Padbridge";
const DRIVER_PAGE: &str = "https://github.com/nefarius/ViGEmBus/releases/latest";
const SAVE_AFTER: Duration = Duration::from_millis(600);
/// The name of the setting for the language, and its value for Arabic.
const LANGUAGE: (&str, &str) = ("language", "ar");
/// The same for telling emulators how the controllers are turned.
const MOTION: (&str, &str) = ("motion", "on");
/// The same for games seeing the real controllers.
const HIDE: (&str, &str) = ("hide", "off");
/// The same for turning the controllers off at the end.
const EXIT_OFF: (&str, &str) = ("exit-off", "on");
/// The same for PS and the touchpad together.
const PS_TOUCH: (&str, &str) = ("ps-touch", "off");
/// The same for a window that is only hidden when it is closed.
const CLOSE_HIDES: (&str, &str) = ("close-hides", "on");
/// How long the controllers get to notice that.
const GOODBYE: Duration = Duration::from_millis(400);

fn main() -> eframe::Result {
    // The second half of installing the drivers, as an administrator.
    let args: Vec<String> = std::env::args().collect();
    if let [_, what, folder] = args.as_slice() {
        if what == setup::INSTALL {
            std::process::exit(setup::install(folder));
        }
    }
    // Made-up controllers disturb nobody, and nobody them.
    let made_up = cfg!(debug_assertions) && std::env::args().any(|a| a == "--demo");
    let instance = Instance::acquire();
    if instance.is_none() && !made_up {
        // SAFETY: the title is a constant string; a missing window is checked for.
        unsafe {
            // With the class, because a folder window can have the same title.
            let window = FindWindowW(w!("Window Class"), w!("Padbridge"));
            if !window.is_null() {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
        return Ok(());
    }
    let minimized = std::env::args().any(|a| a == autostart::MINIMIZED);
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(SIZE).with_resizable(false).with_maximize_button(false).with_icon(icon(false));
    if made_up {
        // Outside of the screen, for pictures of it while someone uses the computer.
        viewport = viewport.with_active(false).with_position([-4000.0, 0.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        // Some graphics drivers keep a processor core busy while waiting for the screen.
        vsync: false,
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_msg_hook(wake_to_close);
        })),
        ..Default::default()
    };
    eframe::run_native(TITLE, options, Box::new(move |cc| {
        cc.egui_ctx.set_fonts(fonts());
        cc.egui_ctx.set_style(style());
        if minimized {
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        let mut app = App::new(Store::open_default());
        set_arabic(app.store.as_ref().and_then(|s| s.setting(LANGUAGE.0)).as_deref() == Some(LANGUAGE.1));
        #[cfg(debug_assertions)]
        if demo::fill(&mut app) {
            return Ok(Box::new(app));
        }
        #[cfg(debug_assertions)]
        if std::env::args().any(|a| a == "--accept-virtual") {
            padbridge::virtual_pad::accept_virtual();
        }
        app.tray = Some(Tray::start());
        app.start();
        Ok(Box::new(app))
    }))
}

/// A minimized window is not drawn, and only notices while drawing that it should close. So
/// bring it back when it is closed from the taskbar.
fn wake_to_close(message: *const std::ffi::c_void) -> bool {
    // SAFETY: winit passes the message it has just received.
    unsafe {
        let m = &*message.cast::<MSG>();
        let close = m.message == WM_CLOSE || m.message == WM_SYSCOMMAND && m.wParam as u32 & 0xFFF0 == SC_CLOSE;
        if close && IsIconic(m.hwnd) != 0 {
            ShowWindow(m.hwnd, SW_SHOWNOACTIVATE);
        }
    }
    false
}

/// A dark tile with the four face buttons, or a white one for a dark taskbar.
fn icon(white: bool) -> egui::IconData {
    let pixel = |i: usize| {
        let (x, y) = ((i % 32) as f32 - 15.5, (i / 32) as f32 - 15.5);
        let near = |(cx, cy): (f32, f32)| (x - cx).hypot(y - cy) < 4.0;
        let dot = [(0.0, -8.0), (8.0, 0.0), (0.0, 8.0), (-8.0, 0.0)].into_iter().any(near);
        let corner = (x.abs() - 8.0).max(0.0).hypot((y.abs() - 8.0).max(0.0)) > 8.0;
        let shade = if dot != white { 0xFF } else { 0x11 };
        [shade, shade, shade, if corner { 0 } else { 0xFF }]
    };
    egui::IconData { rgba: (0..32 * 32).flat_map(pixel).collect(), width: 32, height: 32 }
}

/// The fonts that come with Windows contain the joined Arabic letters; egui's own do not.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold(), fallback);
    for (family, file) in [(FontFamily::Proportional, "segoeui.ttf"), (bold(), "seguisb.ttf")] {
        let folder = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        if let Ok(data) = std::fs::read(format!("{folder}\\Fonts\\{file}")) {
            fonts.font_data.insert(file.into(), FontData::from_owned(data));
            fonts.families.entry(family).or_default().insert(0, file.into());
        }
    }
    fonts
}

fn style() -> egui::Style {
    let mut style = egui::Style { visuals: egui::Visuals::light(), ..Default::default() };
    for id in style.text_styles.values_mut() {
        id.size = 17.0;
    }
    style.spacing.button_padding = vec2(14.0, 8.0);
    style.spacing.interact_size.y = 40.0;
    let w = &mut style.visuals.widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.weak_bg_fill = Color32::WHITE;
        state.bg_stroke = Stroke::new(2.0, INK);
        state.fg_stroke = Stroke::new(1.5, INK);
        state.rounding = 12.0.into();
        state.expansion = 0.0;
    }
    style.visuals.selection.bg_fill = LINE;
    style.visuals.selection.stroke = Stroke::new(1.0, INK);
    style
}

fn pad_name(pad: &Pad) -> String {
    if pad.name.contains(' ') {
        pad.name.to_string()
    } else if arabic() {
        format!("يد {}", pad.name)
    } else {
        format!("{} controller", pad.name)
    }
}

fn charge(pad: &Pad) -> Option<Battery> {
    pad.shared.status().input.and_then(|s| s.battery)
}

/// How a controller is doing, and whether that is a problem.
fn condition(pad: &Pad) -> (String, bool) {
    let status = pad.shared.status();
    let Some((_, connection)) = status.controller else {
        return (tr("Disconnected. Connect it and it continues", "انقطعت، شبّكها وترجع لحالها").into(), true);
    };
    if charge(pad).is_some_and(|b| b.percent <= LOW_BATTERY && !b.charging) {
        return (tr("Battery almost empty. Charge it", "البطارية بتخلص، اشبكها بالشاحن").into(), true);
    }
    if status.weak_signal && connection == Connection::Bluetooth {
        return (tr("Slow Bluetooth. A cable is better", "البلوتوث بطيء، الكيبل أحسن").into(), true);
    }
    let line = match connection {
        Connection::Usb if pad.name == ON_ADAPTER => tr("Without a cable", "بدون كيبل"),
        Connection::Usb => tr("Cable", "بالكيبل"),
        Connection::Bluetooth => tr("Bluetooth", "بالبلوتوث"),
    };
    // The places for Xbox controllers were taken.
    let other = pad.shared.profile().seen_as == Kind::Xbox && pad.number > XBOX_MOST;
    (if other { format!("{line} · PS4") } else { line.into() }, false)
}

/// The one thing the user should know now, and how to fix it if it is a problem.
#[derive(Debug, PartialEq)]
struct Headline {
    title: String,
    line: String,
    needs_driver: bool,
}

fn headline(running: bool, error: Option<&str>, view: &View) -> Headline {
    let say = |title: &str, line: &str| Headline { title: title.into(), line: line.into(), needs_driver: false };
    if let Some(error) = error {
        if error == NO_DRIVER {
            let line = tr("Press Install and say yes. It adds ViGEmBus and HidHide", "اضغط ركّب ووافق. يضيف ViGEmBus وHidHide");
            return Headline { needs_driver: true, ..say(tr("One step left", "باقي خطوة وحدة"), line) };
        }
        return say(tr("Something went wrong. Switch on again", "صار خطأ، شغّل المفتاح من جديد"), error);
    }
    if !running {
        return say(tr("Off", "متوقف"), tr("Controllers work as normal PlayStation controllers now", "الأيدي تشتغل الحين كأيدي PlayStation عادية"));
    }
    let line = if view.pads.iter().any(|p| p.number > XBOX_MOST && p.shared.profile().seen_as == Kind::Xbox) {
        tr("Xbox-only games see 1 to 4. You can change the numbers in the settings", "ألعاب Xbox بس تشوف من 1 إلى 4. تقدر تغيّر الأرقام من الإعدادات")
    } else {
        tr("Click a controller for its settings", "اضغط على مربع اليد لكل إعداداتها")
    };
    match view.pads.iter().filter(|p| p.shared.status().controller.is_some()).count() {
        0 if view.blocked => say(
            tr("Another program is using the controller", "فيه برنامج ثاني يستخدم اليد"),
            tr("Close DS4Windows or any other controller program", "سكّر DS4Windows أو أي برنامج يد ثاني، وترجع لحالها"),
        ),
        0 => say(
            tr("Connect a controller", "وصّل اليد"),
            tr("Use a cable, or press PS if it is paired over Bluetooth", "اشبكها بالكيبل، أو اضغط زر PS إذا كانت مقترنة بالبلوتوث"),
        ),
        1 => say(tr("Controller ready", "اليد جاهزة"), line),
        n if arabic() => say(&if n == 2 { "يدين جاهزة".into() } else { format!("{n} أيدي جاهزة") }, line),
        n => say(&format!("{n} controllers ready"), line),
    }
}

/// What to say while the drivers are being installed, and whether that failed.
fn setup_line(setup: Setup) -> Option<(String, bool)> {
    let line = match setup {
        Setup::Idle => return None,
        Setup::Loading(percent) if arabic() => format!("يحمّل {percent}%"),
        Setup::Loading(percent) => format!("Downloading {percent}%"),
        Setup::Installing => tr("Installing. Say yes if Windows asks", "يركّب. وافق إذا سألك ويندوز").into(),
        Setup::Done { restart: true } => tr("Installed. Restart the computer once", "تركّب. أعد تشغيل الجهاز مرة وحدة").into(),
        Setup::Done { restart: false } => return None,
        Setup::Failed => return Some((tr("Did not work. Get it from its official page", "ما ضبط. نزّله من صفحته الرسمية").into(), true)),
    };
    Some((line, false))
}

/// Gives another mode what must be the same in all of them, after one was changed.
fn share(before: &Profile, now: &Profile, other: &mut Profile) {
    for &button in Button::ALL {
        let is_next = |p: &Profile| p.target(button) == Target::NextMode;
        // Without it there, the way back would be missing; and it goes when it goes here.
        match (is_next(before), is_next(now), is_next(other)) {
            (false, true, _) => other.set_target(button, Target::NextMode),
            (true, false, true) => other.set_target(button, Target::default_for(button)),
            _ => {}
        }
    }
    // A game can only have one mode.
    other.games.retain(|g| !now.games.contains(g) || before.games.contains(g));
}

struct App {
    hub: Option<Hub>,
    /// What the hub says, once per frame.
    view: View,
    error: Option<String>,
    store: Option<Store>,
    recent: Recent,
    page: Option<Page>,
    /// Changes that are not on disk yet, by file name.
    unsaved: BTreeMap<String, (Profile, Instant)>,
    autostart: bool,
    /// Whether emulators are told how the controllers are turned, and why that failed.
    motion: bool,
    motion_error: Option<String>,
    /// Whether games cannot see the real controllers.
    hide: bool,
    hiding: Hiding,
    /// Whether games see two controllers only because HidHide is missing.
    unhidden: bool,
    /// Whether to switch on again as soon as the drivers are installed again.
    resume: bool,
    /// Whether the controllers go off together with this program.
    exit_off: bool,
    /// Whether closing the window only hides it.
    close_hides: bool,
    tray: Option<Tray>,
    /// Whether it was noticed that the drivers were installed.
    set_up: bool,
}

impl App {
    /// Does not look for controllers yet.
    fn new(store: Result<Store, String>) -> App {
        let (store, error) = match store {
            Ok(store) => (Some(store), None),
            Err(e) => (None, Some(e)),
        };
        App {
            hub: None,
            view: View::default(),
            error,
            store,
            recent: Recent::default(),
            page: None,
            unsaved: BTreeMap::new(),
            autostart: autostart::is_on(),
            motion: false,
            motion_error: None,
            hide: true,
            hiding: Hiding::default(),
            unhidden: false,
            resume: false,
            exit_off: false,
            close_hides: false,
            tray: None,
            set_up: false,
        }
    }

    fn start(&mut self) {
        self.save(Duration::ZERO);
        self.hide = self.store.as_ref().and_then(|s| s.setting(HIDE.0)).as_deref() != Some(HIDE.1);
        hide::set_known(&self.store.as_ref().and_then(|s| s.setting(modes::KNOWN)).unwrap_or_default());
        self.hiding.installed = hide::is_installed();
        self.unhidden = self.hide && !self.hiding.installed;
        hide::switch(self.hide);
        let modes = Modes::new(self.store.clone(), self.recent.clone());
        self.hub = Some(Hub::start(Box::new(modes), || Box::new(SmoothMouse::new(WindowsMouse))));
        self.motion = self.store.as_ref().and_then(|s| s.setting(MOTION.0)).as_deref() == Some(MOTION.1);
        self.tell_motion();
        let is = |(name, value): (&str, &str)| self.store.as_ref().and_then(|s| s.setting(name)).as_deref() == Some(value);
        (self.exit_off, self.close_hides) = (is(EXIT_OFF), is(CLOSE_HIDES));
        PS_TOUCH_OFF.store(!is(PS_TOUCH), Ordering::Relaxed);
        self.name_menu();
    }

    fn name_menu(&self) {
        tray::set_menu(tr("Open", "افتح"), tr("Exit", "سكّر البرنامج"));
        tray::set_warning(tr("Battery almost empty", "البطارية بتخلص"), tr("charge it", "اشبكها بالشاحن"));
    }

    fn tell_motion(&mut self) {
        let Some(hub) = &self.hub else { return };
        self.motion_error = hub.tell_motion(self.motion).err().map(|_| {
            tr("Another program is already doing this. Close it and switch on again", "فيه برنامج ثاني يسويها الحين. سكّره وشغّلها من جديد").into()
        });
        self.motion &= self.motion_error.is_none();
    }

    fn stop(&mut self) {
        self.hub = None;
        self.view = View::default();
        self.page = None;
        tray::set_controllers(String::new());
    }

    /// Writes the changes that are at least this old.
    fn save(&mut self, age: Duration) {
        let Some(store) = &self.store else { return };
        let error = &mut self.error;
        self.unsaved.retain(|name, (profile, since)| {
            if since.elapsed() < age {
                return true;
            }
            if let Err(e) = store.save(name, profile) {
                *error = Some(e);
            }
            // Also after an error, so that it is not tried again on every frame.
            false
        });
    }

    /// Goes on as soon as the drivers are there.
    fn see_setup(&mut self) {
        if self.resume && !matches!(setup::now(), Setup::Loading(_) | Setup::Installing) {
            self.resume = false;
            self.start();
        }
        let done = matches!(setup::now(), Setup::Done { .. });
        if done && !self.set_up {
            self.hiding.installed = hide::is_installed();
            if self.error.as_deref() == Some(NO_DRIVER) && virtual_pad::check().is_ok() {
                self.error = None;
                self.start();
            } else if self.hiding.installed && self.unhidden {
                self.unhidden = false;
                self.hiding.failed = !hide::switch(self.hide);
            }
        }
        self.set_up = done;
    }

    /// Installs the drivers again, which cannot go while they are in use.
    fn reinstall(&mut self) {
        self.stop();
        self.error = None;
        self.resume = true;
        setup::begin(true);
    }

    fn home(&mut self, ui: &mut Ui) {
        let running = self.hub.is_some() || !self.view.pads.is_empty();
        let mut head = headline(running, self.error.as_deref(), &self.view);
        let progress = setup_line(setup::now());
        // What must be seen, whatever else there is to say.
        let news = matches!(setup::now(), Setup::Done { restart: true } | Setup::Failed) || self.resume;
        if self.resume {
            head.title = tr("Installing everything again", "يركّب كل شي من جديد").into();
        }
        let hidhide = running && self.unhidden;
        if hidhide {
            head.line = tr("Install HidHide, so that games do not see two controllers", "ركّب HidHide عشان اللعبة ما تشوف يدين").into();
        }
        if let (true, Some((line, _))) = (head.needs_driver || hidhide || news, &progress) {
            head.line = line.clone();
        }
        let p = ui.painter().clone();
        start(&p, START, 40.0, &head.title, 28.0, true, INK);
        start(&p, START, 74.0, &head.line, 16.0, false, MUTED);
        let word = if running { tr("On", "شغّال") } else { tr("Off", "متوقف") };
        end(&p, END - 110.0, 54.0, word, 19.0, true, INK);
        if switch(ui, "power", area(END - 96.0, 28.0, 96.0, 52.0), running, GREEN).clicked() && !self.resume {
            self.error = None;
            if running {
                self.stop();
            } else {
                self.start();
            }
        }
        let button = area(570.0, 30.0, 170.0, 48.0);
        match progress {
            None if !head.needs_driver && !hidhide => {}
            None => {
                if chip(ui, "driver", button, tr("Install", "ركّب"), true).clicked() {
                    setup::begin(false);
                }
            }
            Some((_, true)) => {
                if chip(ui, "driver", button, tr("Open the page", "افتح الصفحة"), true).clicked() {
                    let _ = std::process::Command::new("explorer").arg(if hidhide { HIDHIDE_PAGE } else { DRIVER_PAGE }).spawn();
                }
            }
            Some(_) => {}
        }
        p.hline(0.0..=SIZE.x, 104.0, Stroke::new(1.0, LINE));

        let pads = self.view.pads.clone();
        let (columns, places) = match pads.len() {
            0..=2 => (2, 2),
            3 | 4 => (2, 4),
            _ => (4, 8),
        };
        let height = if places > 2 { 202.0 } else { 422.0 };
        let width = (END - START + 20.0) / columns as f32 - 20.0;
        for place in 0..places {
            let (x, y) = (START + (width + 20.0) * (place % columns) as f32, 124.0 + 220.0 * (place / columns) as f32);
            let Some(pad) = pads.get(place) else {
                let label = if place == 0 { tr("Connect a controller", "وصّل يد") } else { tr("Connect another one", "وصّل يد ثانية") };
                empty_card(&p, area(x, y, width, height), label, running);
                continue;
            };
            if card(ui, x, y, vec2(width, height), pad).clicked() {
                self.open(pad);
            }
        }

        start(&p, START + 74.0, 585.0, tr("Start with Windows", "يشتغل مع ويندوز"), 17.0, false, INK);
        if switch(ui, "autostart", area(START, 569.0, 60.0, 32.0), self.autostart, INK).clicked() {
            match autostart::set(!self.autostart) {
                Ok(()) => self.autostart ^= true,
                Err(e) => self.error = Some(e),
            }
        }
        start(&p, START + 334.0, 585.0, tr("Closing only hides it", "إذا سكّرت النافذة يبقى شغّال"), 17.0, false, INK);
        if switch(ui, "close hides", area(START + 260.0, 569.0, 60.0, 32.0), self.close_hides, INK).clicked() {
            self.close_hides ^= true;
            self.set(CLOSE_HIDES, self.close_hides, "off");
        }
        // Not while the button at the top says the same.
        if !head.needs_driver && !hidhide && !self.resume {
            let hint = tr("If something stopped working. Installs ViGEmBus and HidHide again", "إذا خرب شي. يركّب ViGEmBus وHidHide من جديد");
            let r = chip(ui, "reinstall", area(602.0, 566.0, 106.0, 38.0), tr("Reinstall", "أعد التركيب"), false);
            if r.on_hover_text(shape(hint)).clicked() {
                return self.reinstall();
            }
        }
        // Always both in their own language, so that the way back can be read.
        if let Some(i) = segments(ui, "language", area(END - 200.0, 566.0, 200.0, 38.0), &["English", "عربي"], usize::from(arabic())) {
            set_arabic(i == 1);
            self.name_menu();
            if let Some(store) = &self.store {
                store.set_setting(LANGUAGE.0, if i == 1 { LANGUAGE.1 } else { "en" });
            }
        }
    }

    fn set(&self, (name, value): (&str, &str), on: bool, other: &str) {
        if let Some(store) = &self.store {
            store.set_setting(name, if on { value } else { other });
        }
    }

    fn open(&mut self, pad: &Pad) {
        self.page = Some(Page::new(pad.id.clone()));
        self.hiding = Hiding { installed: hide::is_installed(), failed: false };
    }

    /// The settings of one mode, also when they are not on disk yet.
    fn settings_of(&self, pad: &Pad, mode: usize) -> Profile {
        let unsaved = self.unsaved.get(&file(&pad.id, mode)).map(|(profile, _)| profile.clone());
        unsaved.unwrap_or_else(|| load(self.store.as_ref(), &pad.id, mode, pad.number))
    }

    /// Goes over to a mode because the user wants to.
    fn choose(&mut self, pad: &Pad, page: &mut Page, mode: usize) {
        if mode != pad.shared.mode() {
            modes::change(pad, mode, self.settings_of(pad, mode));
        }
        if let Some(store) = &self.store {
            store.set_mode(&pad.id, mode);
        }
        (page.picked, page.choosing, page.launching) = (None, None, None);
        (page.when, page.note) = (When::Normal, None);
        pad.shared.end_exam();
    }

    fn keep(&mut self, pad: &Pad, mode: usize, profile: Profile) {
        if mode == pad.shared.mode() {
            pad.shared.set_profile(profile.clone());
        }
        self.unsaved.insert(file(&pad.id, mode), (profile, Instant::now()));
    }

    /// The list of the modes, in place of the settings.
    fn list(&mut self, ui: &Ui, pad: &Pad, page: &mut Page, list: &mut List) -> bool {
        let numbers = modes::numbers(self.store.as_ref(), &pad.id);
        if list.entries.is_empty() {
            let entry = |&mode: &usize| {
                let p = if mode == pad.shared.mode() { pad.shared.profile() } else { self.settings_of(pad, mode) };
                Entry { mode, name: p.name, games: p.games }
            };
            list.entries = numbers.iter().map(entry).collect();
        }
        let Some(wish) = mode_list::show(ui, list, pad.shared.mode()) else { return true };
        list.entries.clear();
        match wish {
            Wish::Choose(mode) => self.choose(pad, page, mode),
            Wish::Copy(mode) => {
                self.keep(pad, mode, self.settings_of(pad, mode).like(pad.shared.profile()));
                page.note = Some((tr("Copied", "انسخ"), false));
            }
            Wish::Name(mode, name) => {
                let now = if mode == pad.shared.mode() { pad.shared.profile() } else { self.settings_of(pad, mode) };
                self.keep(pad, mode, Profile { name, ..now });
                return true;
            }
            Wish::Add => {
                let now = pad.shared.profile();
                let mut profile = default_profile(pad.number);
                share(&Profile::default(), &now, &mut profile);
                (profile.left_deadzone, profile.right_deadzone) = (now.left_deadzone, now.right_deadzone);
                let mode = (1..).find(|m| !numbers.contains(m)).unwrap_or(1);
                let result = self.store.as_ref().map(|store| {
                    store.save(&file(&pad.id, mode), &profile)?;
                    store.set_modes(&pad.id, &[&numbers[..], &[mode]].concat())
                });
                match result {
                    Some(Ok(())) => {
                        self.choose(pad, page, mode);
                        list.name_new(mode);
                    }
                    Some(Err(e)) => self.error = Some(e),
                    None => {}
                }
                return true;
            }
            Wish::Delete(mode) => {
                let rest: Vec<usize> = numbers.into_iter().filter(|m| *m != mode).collect();
                if let (Some(store), Some(&first)) = (&self.store, rest.first()) {
                    if let Err(e) = store.set_modes(&pad.id, &rest) {
                        self.error = Some(e);
                        return true;
                    }
                    if mode == pad.shared.mode() {
                        self.choose(pad, page, first);
                    }
                    self.unsaved.remove(&file(&pad.id, mode));
                    if let Some(store) = &self.store {
                        // It is not there if nothing was ever changed in that mode.
                        let _ = store.delete(&file(&pad.id, mode));
                    }
                }
                return true;
            }
        }
        false
    }

    /// Everything about one controller. Returns false when the user is done.
    fn details(&mut self, ui: &mut Ui, pad: &Pad, page: &mut Page) -> bool {
        let p = ui.painter().clone();
        let mode = pad.shared.mode();
        let mut profile = pad.shared.profile();
        let before = profile.clone();
        let mut stay = true;

        let back = chip(ui, "back", area(START, 28.0, 52.0, 48.0), "", false);
        let way = if arabic() { -1.0 } else { 1.0 };
        let arrow = [(4.0, -8.0), (-4.0, 0.0), (4.0, 8.0)].map(|(x, y)| back.rect.center() + vec2(x * way, y));
        p.add(PathShape::line(arrow.to_vec(), Stroke::new(3.0, INK)));
        // While something is recorded, Escape is a key like any other.
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape)) && pad.shared.exam().is_none();
        if page.modes.is_some() && (back.clicked() || escape) {
            // Escape first ends the typing of a name.
            if page.modes.as_ref().is_some_and(|l| l.naming.is_none() || back.clicked()) {
                page.modes = None;
            }
        } else if back.clicked() || escape {
            pad.shared.end_exam();
            stay = false;
        }
        let (mut line, problem) = condition(pad);
        if pad.shared.status().weak_signal && problem {
            line = tr("Slow Bluetooth. Use a cable, or put the adapter in another USB port", "البلوتوث بطيء. استخدم كيبل، أو انقل قطعة البلوتوث لمنفذ USB ثاني").into();
        }
        let interval = pad.shared.status().interval;
        if interval > 0.0 && !problem {
            // How old a press can be when it arrives.
            line += &format!("  ·  {} ms", interval.round().max(1.0));
        }
        start(&p, START + 70.0, 38.0, &format!("{}  {}", pad.number, pad_name(pad)), 24.0, true, INK);
        let wide = start(&p, START + 70.0, 69.0, &line, 15.0, false, if problem { WARNING } else { MUTED });
        if let Some(b) = charge(pad) {
            battery(&p, START + 86.0 + wide, 70.0, b);
        }

        let words = mode_list::short(&mode_list::label(mode, &profile.name), 20);
        let rect = area(END - 230.0, 28.0, 230.0, 48.0);
        let open = page.modes.is_some();
        if chip(ui, "modes", rect, &words, open).clicked() {
            page.modes = if open { None } else { Some(List::default()) };
            page.picked = None;
            pad.shared.end_exam();
        }
        let (c, tip) = (at(END - 20.0, 52.0), if open { -3.5 } else { 3.5 });
        let points = vec![c + vec2(-6.0, -tip), c + vec2(0.0, tip), c + vec2(6.0, -tip)];
        p.add(PathShape::line(points, Stroke::new(2.2, if open { Color32::WHITE } else { INK })));
        p.hline(0.0..=SIZE.x, 104.0, Stroke::new(1.0, LINE));
        if let Some(mut list) = page.modes.take() {
            if self.list(ui, pad, page, &mut list) {
                page.modes = Some(list);
            }
            return stay;
        }

        let (motion, hide) = (self.motion, self.hide);
        let recent = self.recent.list();
        let mut ps_touch = PS_TOUCH_OFF.load(Ordering::Relaxed);
        let before_touch = ps_touch;
        let mut world = World {
            recent: &recent,
            store: self.store.as_ref(),
            error: &mut self.error,
            motion: &mut self.motion,
            motion_error: self.motion_error.as_deref(),
            hide: &mut self.hide,
            hiding: self.hiding,
            exit_off: &mut self.exit_off,
            ps_touch: &mut ps_touch,
            numbers: self.view.pads.iter().map(|p| p.number).collect(),
            number: pad.number,
        };
        let exit_off = *world.exit_off;
        let deadzones = settings::show(ui, pad, page, &mut profile, &mut world);
        let number = world.number;
        if self.exit_off != exit_off {
            self.set(EXIT_OFF, self.exit_off, "off");
        }
        if ps_touch != before_touch {
            PS_TOUCH_OFF.store(ps_touch, Ordering::Relaxed);
            self.set(PS_TOUCH, !ps_touch, "on");
        }
        if let Some(hub) = self.hub.as_ref().filter(|_| number != pad.number) {
            hub.renumber(&pad.id, number);
        }
        if self.motion != motion {
            if let Some(store) = &self.store {
                store.set_setting(MOTION.0, if self.motion { MOTION.1 } else { "off" });
            }
            self.tell_motion();
        }
        if self.hide != hide {
            self.hiding.failed = !hide::switch(self.hide);
            if self.hiding.failed {
                self.hide = hide;
            } else if let Some(store) = &self.store {
                store.set_setting(HIDE.0, if self.hide { "on" } else { HIDE.1 });
            }
        }
        if let Some([left, right]) = deadzones {
            (profile.left_deadzone, profile.right_deadzone) = (left, right);
        }
        let changed = profile != before || deadzones.is_some();
        let others = if changed { modes::numbers(self.store.as_ref(), &pad.id) } else { vec![] };
        for other in others.into_iter().filter(|m| *m != mode) {
            let now = self.settings_of(pad, other);
            let mut changed = now.clone();
            share(&before, &profile, &mut changed);
            if let Some([left, right]) = deadzones {
                (changed.left_deadzone, changed.right_deadzone) = (left, right);
            }
            if changed != now {
                self.unsaved.insert(file(&pad.id, other), (changed, Instant::now()));
            }
        }
        if profile != before {
            pad.shared.set_profile(profile.clone());
            self.unsaved.insert(file(&pad.id, mode), (profile, Instant::now()));
        }
        stay
    }

    fn show(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::none().fill(Color32::WHITE);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let mut page = self.page.take();
            // The page closes when its controller stays away.
            let pad = page.as_ref().and_then(|page| self.view.pads.iter().find(|p| p.id == page.id)).cloned();
            match (&mut page, pad) {
                (Some(page), Some(pad)) => {
                    if !self.details(ui, &pad, page) {
                        return;
                    }
                }
                _ => return self.home(ui),
            }
            self.page = page;
        });
        // Before a game may ask for another mode.
        let focused = ctx.input(|i| i.focused);
        self.save(if focused { SAVE_AFTER } else { Duration::ZERO });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(gl) = frame.gl() {
            picture::solid::tidy(gl);
        }
        if let Some(hub) = &self.hub {
            self.view = hub.view();
            // The hub only ends by itself when something failed.
            if let Some(e) = self.view.error.take() {
                self.stop();
                self.error = Some(e);
            }
        }
        self.see_setup();
        self.show(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.close_hides && self.tray.is_some() && !tray::is_leaving() {
            // The icon next to the clock brings it back.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        #[cfg(debug_assertions)]
        demo::take_picture(ctx);
        // Leave the computer to the game while that is in front.
        let pause = ctx.input(|i| match i.viewport() {
            v if v.minimized == Some(true) || self.view.pads.is_empty() => 500,
            v if v.focused == Some(false) => 100,
            // egui takes one frame off this, which leaves 60 pictures a second.
            _ => 33,
        });
        ctx.request_repaint_after(Duration::from_millis(pause));
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.exit_off {
            self.view.pads.iter().for_each(|pad| pad.shared.turn_off());
            std::thread::sleep(GOODBYE);
        }
        self.stop();
        self.save(Duration::ZERO);
    }
}

/// A controller at a glance: which one it is, how it is doing and what is pressed.
fn card(ui: &Ui, x: f32, y: f32, size: egui::Vec2, pad: &Pad) -> Response {
    let height = size.y;
    let rect = area(x, y, size.x, height);
    let r = click(ui, ("card", pad.number), rect);
    let p = ui.painter();
    let status = pad.shared.status();
    let color = light(&pad.shared.profile(), charge(pad));
    let border = if r.hovered() { Stroke::new(3.0, color) } else { Stroke::new(1.5, LINE) };
    p.rect(rect, 20.0, Color32::WHITE, border);

    let (line, problem) = condition(pad);
    let tone = if problem { WARNING } else { MUTED };
    let number = pad.number.to_string();
    let word = tr("Settings", "الإعدادات");
    let look = Look { model: pad.model, input: status.input.as_ref(), light: color, rays: size.x > 300.0, picked: None, hovered: None };
    let x = x + 20.0;
    if size.x < 300.0 {
        // One of eight.
        let x = x - 4.0;
        start(p, x, y + 24.0, &format!("{number}  {}", mode_list::short(pad.name, 14)), 16.0, true, INK);
        picture::draw(p, Place::new(area(x, y + 44.0, 173.0, 0.0).min + vec2(8.0, 0.0), 157.0), &look);
        wrapped(p, x, y + 150.0, 178.0, &line, 12.5, tone);
        if let Some(b) = charge(pad).filter(|_| !problem) {
            battery(p, x, y + 178.0, b);
        }
    } else if height < 300.0 {
        picture::draw(p, Place::new(area(x + 168.0, y + 46.0, 228.0, 0.0).min, 228.0), &look);
        start(p, x, y + 28.0, &format!("{number}  {}", pad_name(pad)), 18.0, true, INK);
        wrapped(p, x, y + 56.0, 150.0, &line, 14.0, tone);
        if let Some(b) = charge(pad) {
            battery(p, x + 88.0, y + height - 23.0, b);
        }
        pressed(p, area(x, y + 102.0, 160.0, 58.0), 24.0, pad.model, status.input.as_ref(), color);
        start(p, x, y + height - 24.0, word, 16.0, true, INK);
    } else {
        start(p, x, y + 32.0, &pad_name(pad), 21.0, true, INK);
        let wide = start(p, x, y + 62.0, &line, 15.0, false, tone);
        if let Some(b) = charge(pad) {
            battery(p, x + wide + 16.0, y + 63.0, b);
        }
        end(p, x + 386.0, y + 40.0, &number, 40.0, true, color);
        picture::draw(p, Place::new(rect.min + vec2(37.0, 128.0), 356.0), &look);
        let row = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 74.0), vec2(394.0, 30.0));
        pressed(p, row, 30.0, pad.model, status.input.as_ref(), color);
        let button = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 32.0), vec2(150.0, 40.0));
        p.rect_filled(button, 12.0, if r.hovered() { INK } else { SOFT });
        text(p, button.center(), Align2::CENTER_CENTER, word, 16.0, true, if r.hovered() { Color32::WHITE } else { INK });
    }
    r
}

/// The pressed buttons as pictures, in as many rows as fit. L2 and R2 fill up, with the number.
fn pressed(p: &Painter, area: Rect, height: f32, model: Model, input: Option<&State>, color: Color32) {
    const GAP: f32 = 7.0;
    let Some(input) = input else { return };
    let mut rows: Vec<Vec<(Button, f32)>> = vec![vec![]];
    let length = |row: &[(Button, f32)]| row.iter().map(|(_, w)| w + GAP).sum::<f32>() - GAP;
    let number = height * 1.35;
    for &button in Button::REAL {
        let pull = pull(input, button);
        if pull.map_or(input.buttons.contains(button), |v| v > 0) {
            let width = icon::width(icon::on(model, button, pull), height) + if pull.is_some() { number } else { 0.0 };
            let last = rows.len() - 1;
            if !rows[last].is_empty() && length(&rows[last]) + GAP + width > area.width() {
                rows.push(vec![]);
            }
            let last = rows.len() - 1;
            rows[last].push((button, width));
        }
    }
    let fit = ((area.height() + 4.0) / (height + 4.0)) as usize;
    for (n, row) in rows.iter().take(fit).enumerate() {
        // In the middle when there is only one row, else from the start.
        let long = length(row);
        let from = if fit == 1 { (area.width() - long) / 2.0 } else { 0.0 };
        let mut done = from;
        let y = area.top() + height / 2.0 + n as f32 * (height + 4.0);
        // The middle of something this wide, as the language is read.
        let place = |done: f32, wide: f32| {
            pos2(if arabic() { area.right() - done - wide / 2.0 } else { area.left() + done + wide / 2.0 }, y)
        };
        for &(button, width) in row {
            let picture = icon::on(model, button, pull(input, button));
            let wide = icon::width(picture, height);
            icon::draw(p, place(done, wide), height, picture, color, Color32::WHITE);
            if let Some(v) = pull(input, button) {
                // The place is always as wide as "100%", so that nothing moves while pulling.
                let words = format!("{}%", icon::percent(v));
                text(p, place(done + wide, number), Align2::CENTER_CENTER, &words, height * 0.52, true, color);
            }
            done += width + GAP;
        }
    }
}

fn empty_card(p: &Painter, rect: Rect, label: &str, running: bool) {
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let stroke = Stroke::new(1.5, LINE);
    for side in [[pos2(l, t), pos2(r, t)], [pos2(r, t), pos2(r, b)], [pos2(r, b), pos2(l, b)], [pos2(l, b), pos2(l, t)]] {
        p.extend(Shape::dashed_line(&side, stroke, 8.0, 7.0));
    }
    if running {
        let c = rect.center() - vec2(0.0, 18.0);
        p.line_segment([c - vec2(11.0, 0.0), c + vec2(11.0, 0.0)], Stroke::new(3.0, OFF));
        p.line_segment([c - vec2(0.0, 11.0), c + vec2(0.0, 11.0)], Stroke::new(3.0, OFF));
        text(p, rect.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, label, 17.0, false, MUTED);
    }
}

/// Made-up controllers, for the tests and for looking at the window without any:
/// `padbridge-ui --demo <controllers> [<page> <tab> <button> <arabic>]`
#[cfg(debug_assertions)]
mod demo {
    use super::*;
    use crate::settings::Tab;
    use crate::modes::default_profile;
    use padbridge::bridge::{Exam, Shared, Status};
    use padbridge::macros::{From, Recording, Step};
    use std::sync::Arc;

    pub fn pad(number: usize, name: &'static str, model: Model) -> Pad {
        let shared = Arc::new(Shared::new(default_profile(number)));
        let battery = Some(Battery { percent: 85, charging: false });
        let input = State { left_x: 128, left_y: 128, right_x: 128, right_y: 128, battery, ..Default::default() };
        shared.set_status(Status { controller: Some((model, Connection::Bluetooth)), input: Some(input), weak_signal: false, interval: 29.1 });
        Pad { number, id: format!("test-{number}"), name, model, shared }
    }

    /// Saves what the window shows in the file that PADBRIDGE_PICTURE names, and ends.
    pub fn take_picture(ctx: &egui::Context) {
        let Ok(path) = std::env::var("PADBRIDGE_PICTURE") else { return };
        let image = ctx.input(|i| i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        }));
        if let Some(image) = image {
            let mut data = format!("P6 {} {} 255\n", image.size[0], image.size[1]).into_bytes();
            data.extend(image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]));
            let _ = std::fs::write(path, data);
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.frame_nr() > 5 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }

    pub fn fill(app: &mut App) -> bool {
        let args: Vec<String> = std::env::args().collect();
        let Some(at) = args.iter().position(|a| a == "--demo") else { return false };
        let arg = |n: usize| args.get(at + n).and_then(|a| a.parse::<usize>().ok()).unwrap_or(0);
        let kinds: Vec<_> = [("PS4", Model::DualShock4), ("PS5", Model::DualSense), ("Razer Raiju", Model::DualShock4), ("PS5", Model::DualSense)].into_iter().cycle().take(8).collect();
        set_arabic(arg(5) == 1);
        for (i, (name, model)) in kinds.into_iter().enumerate().take(arg(1)) {
            let pad = pad(i + 1, name, model);
            let mut status = pad.shared.status();
            if let Some(input) = &mut status.input {
                for button in [[Button::Cross, Button::L1], [Button::Triangle, Button::Up], [Button::R1, Button::Square], [Button::Mute, Button::Ps]][i % 4] {
                    input.buttons.insert(button);
                }
                (input.r2, input.left_x, input.left_y) = ([150, 40, 255, 0][i % 4], 200, 60);
                input.l2 = [0, 0, 97, 1][i % 4];
                let (percent, charging) = [(85, false), (60, true), (100, false), (30, false), (45, false), (75, true), (10, false), (95, false)][i % 8];
                input.battery = Some(Battery { percent, charging });
            }
            status.weak_signal = i == 2;
            pad.shared.set_status(status);
            app.view.pads.push(pad);
        }
        app.unhidden = arg(1) > 0 && arg(2) == 9;
        if arg(1) == 0 && arg(2) > 0 {
            app.error = Some(NO_DRIVER.into());
            setup::set([Setup::Idle, Setup::Loading(40), Setup::Installing, Setup::Done { restart: true }, Setup::Failed][(arg(2) - 1) % 5]);
            if arg(2) == 6 {
                app.error = Some("cannot connect to the ViGEmBus driver".into());
            }
        }
        if let Some(pad) = app.view.pads.get(arg(2).wrapping_sub(1)).cloned() {
            let mut profile = pad.shared.profile();
            profile.set_target(Button::Share, Target::Screenshot);
            profile.set_target(Button::Circle, Target::Key(0x20));
            profile.gyro.mode = padbridge::profile::GyroMode::RightStick;
            profile.touchpad.mouse = true;
            profile.trigger_deadzone = 8;
            profile.set_target(Button::Square, Target::Program);
            profile.set_program(false, Button::Square, r"C:\Program Files\Steam\steam.exe".into());
            profile.games.push("eldenring.exe".into());
            profile.set_target(Button::SwipeLeft, Target::Key(0xAE));
            profile.set_target(Button::Up, Target::Macro);
            let step = |target, from| Step { target, from, to: from + 60 };
            profile.set_macro(false, Button::Up, vec![step(Target::DpadDown, 0), step(Target::DpadRight, 100), step(Target::X, 200)]);
            pad.shared.set_profile(profile);
            ["celeste.exe", "hades.exe"].iter().for_each(|p| app.recent.add(p));
            app.open(&pad);
            if let Some(page) = &mut app.page {
                page.tab = Tab::ALL[arg(3) % 7];
                page.picked = [None, Some(Button::L2), Some(Button::Share), Some(Button::Up), Some(Button::Up), None, None, Some(Button::Square), None, Some(Button::SwipeLeft)][arg(4) % 10];
                (page.movements, page.more) = (arg(4) == 8, arg(4) == 9);
                if (10..=14).contains(&arg(4)) {
                    let mut profile = pad.shared.profile();
                    if arg(4) == 10 {
                        let entry = |(i, (name, game)): (usize, (&str, &str))| Entry { mode: i + 1, name: name.into(), games: vec![game.into()].into_iter().filter(|g: &String| !g.is_empty()).collect() };
                        let names = [("سباق", "forza.exe"), ("Shooter", ""), ("", ""), ("Eld Ring with a long name", "eldenring.exe"), ("ماوس", "")];
                        let mut list = List::default();
                        list.entries = names.into_iter().enumerate().map(entry).collect();
                        list.naming = Some((5, "ماوس".into()));
                        (page.modes, page.picked, profile.name) = (Some(list), None, "سباق".into());
                    } else if arg(4) >= 13 {
                        // What the user had: buttons together, pressed twice.
                        page.picked = (arg(4) == 14).then_some(Button::Together1);
                        page.when = if arg(4) == 14 { When::Twice } else { When::Normal };
                        profile.together.insert(Button::Together1, [Button::Circle, Button::Triangle].into());
                        profile.together.insert(Button::Together3, [Button::L1, Button::R1, Button::Cross].into());
                        profile.set_target_in(When::Twice, Button::Together1, Target::X);
                        profile.set_target_in(When::Twice, Button::Together3, Target::Key(0x2C));
                        profile.set_target_in(When::Long, Button::Circle, Target::MouseLeft);
                        profile.set_target_in(When::Second, Button::Cross, Target::NextMode);
                        profile.shift = Some(Button::L2);
                        profile.seen_as = padbridge::profile::Kind::Ps4;
                    } else {
                        (page.picked, page.more) = (Some(Button::Together1), true);
                        profile.together.insert(Button::Together1, [Button::L1, Button::R1, Button::Cross].into());
                        profile.set_target(Button::Together1, Target::Key(0xAF));
                        profile.set_extra(Button::Together1, padbridge::profile::Extra { light: Some([140, 0, 0]), rumble: 0, mouse: 0.5 });
                        profile.launch = r"C:\Program Files\Steam\steam.exe".into();
                        if arg(4) == 12 {
                            let mut all = padbridge::report::Buttons::NONE;
                            [Button::L2, Button::Cross].iter().for_each(|b| all.insert(*b));
                            pad.shared.begin_exam(Exam::Buttons(all));
                        }
                    }
                    pad.shared.set_profile(profile);
                    return true;
                }
                // The rest are the other views of the first two tabs.
                let special = if arg(4) >= 7 { 0 } else { arg(4).max(3) - 3 };
                if page.tab == Tab::Motion && special >= 1 {
                    let moves: &[(usize, f32)] = [&[(0, 35.0), (1, 15.0)][..], &[(2, 40.0)], &[(0, 40.0), (0, -80.0), (0, 40.0), (2, 40.0), (2, -80.0), (2, 40.0)]][(special - 1).min(2)];
                    page.picked = None;
                    app.motion = special >= 2;
                    pad.shared.begin_exam(Exam::Motion(padbridge::tilt::sample(moves).0));
                } else if page.tab == Tab::Sticks {
                    match special {
                        1 => pad.shared.begin_exam(Exam::Sticks(Box::new(exam::sample(false)))),
                        2 => pad.shared.begin_exam(Exam::Sticks(Box::new(exam::sample(true)))),
                        _ => {}
                    }
                } else if special >= 2 {
                    (page.when, page.picked) = (When::Second, Some(Button::Cross));
                    let mut profile = pad.shared.profile();
                    profile.shift = [None, Some(Button::L1)][(special - 2).min(1)];
                    profile.set_target_in(true, Button::Cross, Target::MouseLeft);
                    pad.shared.set_profile(profile);
                } else if special == 1 {
                    let mut recording = Recording::default();
                    let start = Instant::now();
                    let targets = [Target::DpadDown, Target::DpadRight, Target::X, Target::Key(0x20), Target::Rt, Target::A, Target::Lb, Target::X];
                    for i in 0..15usize {
                        let held: &[Target] = if i % 2 == 0 { &targets[i / 2..=i / 2] } else { &[] };
                        recording.hold(start + Duration::from_millis(120 * i as u64), From::Controller, held);
                    }
                    pad.shared.begin_exam(Exam::Macro(recording));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::demo::pad;
    use crate::settings::Tab;
    use crate::modes::default_profile;
    use eframe::egui::Pos2;
    use super::*;
    use padbridge::bridge::{Exam, Status};
    use padbridge::macros::{From, Recording, Step};
    use padbridge::profile::{Extra, Feel, GyroMode, Kind, Press, StickUse};

    fn change(pad: &Pad, change: impl Fn(&mut Status)) {
        let mut status = pad.shared.status();
        change(&mut status);
        pad.shared.set_status(status);
    }

    #[test]
    fn headline_names_the_most_important_thing() {
        let title = |running, error, view: &View| headline(running, error, view).title;
        let none = View::default();
        assert_eq!(title(false, None, &none), "Off");
        assert_eq!(title(true, None, &none), "Connect a controller");
        assert_eq!(title(true, None, &View { blocked: true, ..none.clone() }), "Another program is using the controller");
        assert!(headline(false, Some(NO_DRIVER), &none).needs_driver);
        // Whoever has more than four must know that some games do not see all of them.
        let five = |number| View { pads: vec![pad(1, "PS4", Model::DualShock4), pad(number, "PS4", Model::DualShock4)], ..View::default() };
        assert!(headline(true, None, &five(5)).line.contains("1 to 4") && !headline(true, None, &five(4)).line.contains("1 to 4"));
        assert_eq!(condition(&pad(5, "PS4", Model::DualShock4)).0, "Bluetooth · PS4");
        assert_eq!(condition(&pad(4, "PS4", Model::DualShock4)).0, "Bluetooth");
        assert!(!headline(false, Some("other"), &none).needs_driver);
        let view = View { pads: vec![pad(1, "PS4", Model::DualShock4), pad(2, "PS5", Model::DualSense)], ..none };
        assert_eq!(title(true, None, &view), "2 controllers ready");
        set_arabic(true);
        assert_eq!(title(true, None, &view), "يدين جاهزة");
    }

    #[test]
    fn a_card_tells_what_is_wrong_with_its_controller() {
        let pad = pad(1, "PS4", Model::DualShock4);
        assert_eq!(condition(&pad), ("Bluetooth".into(), false));
        assert_eq!(pad_name(&pad), "PS4 controller");
        change(&pad, |s| s.weak_signal = true);
        assert!(condition(&pad).0.starts_with("Slow Bluetooth"));
        change(&pad, |s| s.controller = Some((Model::DualShock4, Connection::Usb)));
        assert!(!condition(&pad).1);
        change(&pad, |s| s.input.as_mut().unwrap().battery = Some(Battery { percent: 10, charging: false }));
        assert!(condition(&pad).0.starts_with("Battery"));
        change(&pad, |s| s.controller = None);
        assert!(condition(&pad).0.starts_with("Disconnected"));
        set_arabic(true);
        assert_eq!((condition(&pad).0.as_str(), pad_name(&pad).as_str()), ("انقطعت، شبّكها وترجع لحالها", "يد PS4"));
    }

    #[test]
    fn every_target_can_be_chosen() {
        assert!(Target::ALL.iter().all(|(t, _)| settings::TARGETS.concat().contains(t) || settings::MORE_TARGETS.concat().contains(t)));
    }

    #[test]
    fn a_button_for_the_next_mode_is_the_same_in_all_modes() {
        let (none, mut next) = (Profile::default(), Profile::default());
        next.set_target(Button::Cross, Target::NextMode);
        let after = |before: &Profile, now: &Profile, mut other: Profile| {
            share(before, now, &mut other);
            other
        };
        assert_eq!(after(&none, &next, none.clone()), next);
        // Changed again to something else, it goes everywhere.
        let mut x = none.clone();
        x.set_target(Button::Cross, Target::X);
        assert_eq!(after(&next, &x, next.clone()), none);
        // Other changes stay where they are.
        assert_eq!((after(&none, &x, none.clone()), after(&x, &none, x.clone())), (none.clone(), x.clone()));
    }

    /// Drives the window without showing it.
    struct Window {
        ctx: egui::Context,
        app: App,
        time: f64,
    }

    impl Window {
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.03;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, SIZE));
            // Without focus, keys that someone types during the test are ignored.
            let input = egui::RawInput {
                screen_rect,
                time: Some(self.time),
                events,
                focused: false,
                ..Default::default()
            };
            let app = &mut self.app;
            let _ = self.ctx.run(input, |ctx| app.show(ctx));
        }

        fn click(&mut self, pos: Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
        }
    }

    /// The middle of the control in a row of the settings, this far from the end.
    fn control(row: usize, from_end: f32) -> Pos2 {
        at(END - from_end, settings::ROW.0 + settings::ROW.1 * row as f32)
    }

    /// The same for the sticks, which have more rows.
    fn tight(row: usize, from_end: f32) -> Pos2 {
        at(END - from_end, settings::TIGHT_ROW.0 + settings::TIGHT_ROW.1 * row as f32)
    }

    fn click_through(arab: bool) {
        let folder = std::env::temp_dir().join(format!("padbridge-ui-test-{arab}-{}", std::process::id()));
        let mut app = App::new(Store::open(folder.clone()));
        let (first, second) = (pad(1, "PS4", Model::DualShock4), pad(2, "PS5", Model::DualSense));
        app.view.pads = vec![first.clone(), second.clone()];
        app.recent.add("game.exe");
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        ctx.set_style(style());
        let mut w = Window { ctx, app, time: 0.0 };
        w.frame(vec![]);
        w.frame(vec![]);
        if arab {
            w.click(at(END - 40.0, 585.0));
            assert!(arabic());
            assert_eq!(w.app.store.as_ref().unwrap().setting(LANGUAGE.0).as_deref(), Some(LANGUAGE.1));
        }

        // Everything pressed at once, in big and small cards.
        change(&first, |s| {
            let input = s.input.as_mut().unwrap();
            Button::REAL.iter().for_each(|b| input.buttons.insert(*b));
            (input.l2, input.r2) = (1, 255);
        });
        w.frame(vec![]);
        w.app.view.pads.extend([first.clone(), second.clone()]);
        w.frame(vec![]);
        w.app.view.pads.extend([1, 2, 1, 2].map(|i| [&first, &second][i - 1].clone()));
        w.frame(vec![]);
        w.app.view.pads.truncate(2);

        // Into the second card, which changes only the second controller.
        w.click(at(700.0, 300.0));
        assert_eq!(w.app.page.as_ref().unwrap().id, second.id);
        w.click(settings::picture_place().center(Button::Cross));
        assert_eq!(w.app.page.as_ref().unwrap().picked, Some(Button::Cross));
        w.click(settings::target_cell(0, 1).center());
        w.click(at(END - 140.0, settings::PRESS_AT)); // turbo
        w.click(settings::picture_place().center(Button::Share));
        w.click(settings::target_cell(2, 2).center());

        // A program, which is not chosen here.
        w.click(settings::picture_place().center(Button::Options));
        w.click(settings::target_cell(3, 1).center());
        assert_eq!(second.shared.profile().target(Button::Options), Target::Program);
        w.click(settings::target_cell(0, 13).center());

        // A macro of two buttons.
        w.click(settings::picture_place().center(Button::Up));
        w.click(settings::target_cell(3, 0).center());
        w.click(at(END - 60.0, settings::RECORD_AT));
        assert!(second.shared.exam().is_some());
        let mut recording = Recording::default();
        let start = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        for (ms, held) in [(0, &[Target::A][..]), (100, &[Target::B]), (200, &[])] {
            recording.hold(start + Duration::from_millis(ms), From::Controller, held);
        }
        second.shared.begin_exam(Exam::Macro(recording));
        w.click(at(600.0, 535.0));
        assert!(second.shared.exam().is_none());

        // While L2 is held, circle is Y and stays pressed.
        let layer = |i: f32| at(START + 440.0 * i, settings::LAYERS.1 + 20.0);
        w.click(settings::picture_place().center(Button::Circle));
        w.click(layer(0.85));
        w.click(settings::shift_cell(2).center());
        assert_eq!(w.app.page.as_ref().unwrap().picked, Some(Button::Circle), "it goes on with the same button");
        w.click(settings::target_cell(0, 3).center());
        w.click(at(END - 20.0, settings::PRESS_AT));
        // Pressed twice, triangle goes back in a browser; held, a swipe is louder sound.
        w.click(settings::picture_place().center(Button::Triangle));
        w.click(layer(0.3));
        w.click(settings::target_cell(0, 20).center());
        w.click(settings::more_cell(1, 0).center());
        w.click(settings::done_button().center());
        w.click(settings::movements_button().center());
        w.click(settings::movement_cell(3, 0).center());
        assert_eq!(w.app.page.as_ref().unwrap().picked, Some(Button::SwipeUp));
        w.click(settings::target_cell(0, 20).center());
        w.click(settings::more_cell(2, 1).center());
        let p = second.shared.profile();
        assert_eq!((p.action(When::Twice, Button::Triangle).target, p.target(Button::SwipeUp)), (Target::MouseBack, Target::Key(0xAF)));

        // Three buttons together are the space key; with it the light, and a slow mouse.
        w.click(settings::picture_place().center(Button::Triangle));
        w.click(settings::picture_place().center(Button::Triangle));
        w.click(settings::movements_button().center());
        w.click(settings::movement_cell(5, 1).center());
        assert!(matches!(second.shared.exam(), Some(Exam::Buttons(_))));
        let mut all = padbridge::report::Buttons::NONE;
        [Button::L1, Button::R1, Button::Cross].iter().for_each(|b| all.insert(*b));
        second.shared.begin_exam(Exam::Buttons(all));
        w.frame(vec![]);
        assert!(second.shared.exam().is_none());
        w.click(settings::target_cell(2, 0).center());
        w.click(settings::target_cell(0, 20).center());
        w.click(at(END - 146.0, settings::RECORD_AT));
        w.click(at(END - 47.0, settings::RECORD_AT));
        w.click(at(END - 47.0, settings::RECORD_AT));
        let p = second.shared.profile();
        assert_eq!(p.together[&Button::Together2], [Button::Cross, Button::L1, Button::R1].into());
        assert_eq!(p.target(Button::Together2), Target::Screenshot);
        assert_eq!(p.extra(Button::Together2), Extra { light: Some([140, 0, 0]), rumble: 0, mouse: 0.5 });

        // Every change is in the list. There it can be removed, brought back and opened.
        w.click(settings::done_button().center());
        let line = |when, button| {
            let i = 1 + p.changes().iter().position(|c| *c == (when, button)).unwrap();
            (i / settings::LINES, settings::change_cell(i % settings::LINES))
        };
        let (mut part, undo) = (0, at(END - 112.0, 208.0));
        for (when, button) in p.changes() {
            let (wanted, (open, remove)) = line(when, button);
            while part != wanted {
                w.click(at(END - 30.0, 208.0));
                part += 1;
            }
            w.click(remove.center());
            assert!(!second.shared.profile().is_changed(when, button), "{when:?} {button:?}");
            w.click(undo);
            assert_eq!(second.shared.profile(), p);
            w.click(open.center());
            assert_eq!((w.app.page.as_ref().unwrap().when, w.app.page.as_ref().unwrap().picked), (when, Some(button)));
            w.click(settings::delete_button().center());
            assert!(!second.shared.profile().is_changed(when, button) && w.app.page.as_ref().unwrap().picked.is_none());
            w.click(undo);
            assert_eq!(second.shared.profile(), p);
        }
        while part % (p.changes().len() + 1).div_ceil(settings::LINES) != 0 {
            w.click(at(END - 30.0, 208.0));
            part += 1;
        }
        w.click(settings::change_cell(0).1.center());
        assert_eq!(second.shared.profile().shift, None);
        w.click(undo);
        assert_eq!(second.shared.profile(), p);

        let tab = |w: &mut Window, tab: Tab| {
            let names = Tab::ALL.map(|t| t.name());
            let bar = area(START, settings::TABS_AT, END - START, 44.0);
            w.click(cells(bar, &names)[Tab::ALL.iter().position(|t| *t == tab).unwrap()].center());
            assert_eq!(w.app.page.as_ref().unwrap().tab, tab);
        };
        let slide = END - (TRACK.0 + TRACK.1) / 2.0;
        tab(&mut w, Tab::Sticks);
        w.click(tight(0, 60.0));
        assert!(second.shared.exam().is_some());
        w.click(at(480.0, 583.0));
        assert!(second.shared.exam().is_none(), "cancelled");
        w.click(tight(0, 60.0));
        second.shared.begin_exam(Exam::Sticks(Box::new(exam::sample(true))));
        w.frame(vec![]);
        assert!(second.shared.exam().is_none() && second.shared.calibration().is_some());
        w.click(at(550.0, 583.0));
        w.click(tight(2, 190.0)); // the right one as a mouse
        w.click(tight(3, slide));
        w.click(tight(5, 20.0)); // fast
        w.click(tight(6, 30.0));
        tab(&mut w, Tab::Triggers);
        w.click(control(1, slide));
        w.click(control(2, slide));
        w.click(control(3, 20.0));
        tab(&mut w, Tab::Motion);
        w.click(control(0, 20.0));
        w.click(control(1, 30.0)); // while R1 is held
        w.click(control(3, 280.0));
        w.click(control(4, 160.0)); // the touchpad as a mouse
        w.click(control(6, 120.0));
        let tilted = padbridge::tilt::sample(&[(2, 40.0)]).0;
        assert!(matches!(second.shared.exam(), Some(Exam::Motion(_))));
        second.shared.begin_exam(Exam::Motion(tilted.clone()));
        w.click(at(690.0, 551.0));
        let Some(Exam::Motion(straight)) = second.shared.exam() else { panic!() };
        assert!((tilted.turn()[0][1] - 0.64).abs() < 0.03 && straight.turn()[0][1].abs() < 0.01);
        w.click(at(845.0, 551.0));
        assert!(second.shared.exam().is_none());
        tab(&mut w, Tab::Light);
        w.click(at(settings::color_at(0) - 40.0, settings::ROW.0));
        assert!(second.shared.profile().rainbow);
        w.click(at(settings::color_at(0), settings::ROW.0));
        assert!(!second.shared.profile().rainbow);
        w.click(at(settings::color_at(0) - 80.0, settings::ROW.0));
        assert!(second.shared.profile().battery_light);
        w.click(at(settings::color_at(0), settings::ROW.0));
        w.click(control(1, slide));
        tab(&mut w, Tab::Battery);
        w.click(control(0, 30.0));
        w.click(control(1, 30.0));
        // The other test changes the same switch.
        assert!(w.app.store.as_ref().unwrap().setting(PS_TOUCH.0).is_some());
        w.click(control(2, 30.0));
        assert!(w.app.exit_off);
        w.click(control(3, 30.0));
        w.click(control(4, 30.0));
        w.click(control(5, 30.0));
        tab(&mut w, Tab::More);
        w.click(at(START + 30.0, settings::ROW.0 + 49.0));
        w.click(control(0, 150.0) + vec2(0.0, 110.0)); // as a PS4 controller
        w.app.hiding.installed = true;
        w.click(control(1, 20.0) + vec2(0.0, 110.0));
        assert!(!w.app.hide && !w.app.hiding.failed);
        assert_eq!(w.app.store.as_ref().unwrap().setting(HIDE.0).as_deref(), Some(HIDE.1));
        w.click(control(3, 316.0) + vec2(0.0, 110.0)); // copied to the third mode
        w.click(mode_list::cell(1).center());
        assert!(w.app.page.as_ref().unwrap().modes.is_none());
        let p = second.shared.profile();
        assert_eq!(w.app.settings_of(&second, 3), Profile { games: vec![], ..p.clone() });
        assert_eq!((p.target(Button::Cross), p.target(Button::Share)), (Target::B, Target::NextMode));
        assert_eq!(p.turbo.iter().collect::<Vec<_>>(), [&Button::Cross]);
        let step = |target, from| Step { target, from, to: from + 100 };
        assert_eq!(p.action(false, Button::Up).steps, [step(Target::A, 0), step(Target::B, 100)]);
        let action = p.action(true, Button::Circle);
        assert_eq!((p.shift, action.target, action.press), (Some(Button::L2), Target::Y, Press::Stays));
        assert_eq!((p.target(Button::Circle), p.seen_as), (Target::B, Kind::Ps4));
        let found = exam::sample(true).verdicts().map(|v| v.deadzone);
        assert_eq!((p.left_use, p.right_use, p.response), (StickUse::Stick, StickUse::Mouse, padbridge::profile::Response::Quick));
        assert_eq!((p.left_deadzone, p.right_deadzone, p.invert_right_y), (20, found[1], true));
        assert_eq!((p.trigger_deadzone, p.trigger_full, p.trigger_feel), (20, 55, Feel::Click));
        assert_eq!((p.gyro.mode, p.gyro.hold, p.touchpad.mouse), (GyroMode::Mouse, Some(Button::R1), true));
        assert_eq!((p.gyro.invert_x, p.gyro.invert_y), (true, false));
        assert_eq!((p.lightbar, p.low_battery_blink, p.breathe, p.rumble), ([0, 0, 120], false, true, 50));
        assert_eq!((p.idle_off, p.quick_charge), (30, true));
        assert_eq!(p.games, ["game.exe"]);
        assert_eq!(first.shared.profile(), default_profile(1));

        // Another mode starts fresh, except for the way back.
        let choose = |w: &mut Window, place: usize| {
            w.click(at(END - 115.0, 52.0));
            w.click(mode_list::cell(place).center());
        };
        choose(&mut w, 1);
        let mut fresh = default_profile(2);
        fresh.set_target(Button::Share, Target::NextMode);
        [fresh.left_deadzone, fresh.right_deadzone] = found;
        assert_eq!((second.shared.mode(), second.shared.profile()), (2, fresh));
        // The game moves over when it is chosen here.
        w.click(at(START + 30.0, settings::ROW.0 + 49.0));
        choose(&mut w, 0);
        let p = Profile { games: vec![], ..p };
        assert_eq!((second.shared.mode(), second.shared.profile()), (1, p.clone()));

        // A fourth one with a name, that is deleted again.
        let modes = |w: &Window| w.app.store.as_ref().unwrap().modes(&second.id);
        choose(&mut w, 3);
        assert_eq!((modes(&w), second.shared.mode()), (vec![1, 2, 3, 4], 4));
        assert_eq!(second.shared.profile().target(Button::Share), Target::NextMode);
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        w.frame(vec![egui::Event::Text("سباقق".into())]);
        w.frame(vec![key(egui::Key::Backspace)]);
        w.frame(vec![key(egui::Key::Enter)]);
        w.frame(vec![]);
        assert_eq!(second.shared.profile().name, "سباق");
        w.app.save(Duration::ZERO);
        assert_eq!(w.app.settings_of(&second, 4).name, "سباق");
        w.click(mode_list::control(3, 1).center());
        w.click(mode_list::cell(3).center() + vec2(if arabic() { -23.0 } else { 23.0 }, 0.0));
        assert_eq!((modes(&w), second.shared.mode()), (vec![1, 2, 3], 1));
        assert!(!w.app.store.as_ref().unwrap().names().contains(&file(&second.id, 4)));
        w.click(at(START + 20.0, 52.0));
        assert!(w.app.page.as_ref().unwrap().modes.is_none());

        w.click(at(START + 20.0, 52.0));
        assert!(w.app.page.is_none());
        w.app.save(Duration::ZERO);
        let store = Store::open(folder.clone()).unwrap();
        assert_eq!(load(Some(&store), &second.id, store.mode(&second.id), 2), p);
        assert_eq!(load(Some(&store), &second.id, 2, 2).games, ["game.exe"]);
        assert_eq!(store.calibration(&second.id), second.shared.calibration());

        w.click(at(700.0, 300.0));
        tab(&mut w, Tab::More);
        w.click(control(3, 42.0) + vec2(0.0, 110.0));
        assert_eq!(second.shared.profile(), default_profile(2));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn clicking_through_the_window_changes_and_saves_settings() {
        click_through(false);
    }

    #[test]
    fn the_same_in_arabic() {
        click_through(true);
    }
}
