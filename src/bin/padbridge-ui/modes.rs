//! The sets of settings of every controller: their files, and what switches between them.

use crate::mode_list::short;
use crate::tray;
use padbridge::bridge::LOW_BATTERY;
use padbridge::foreground;
use padbridge::hub::{Pad, Settings};
use padbridge::hide;
use padbridge::open;
use padbridge::profile::{Profile, Store};
use padbridge::sticks::Calibration;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const LOOK: Duration = Duration::from_millis(500);
/// How many programs to remember, to choose a game from.
const RECENT: usize = 3;

/// Lightbar colours of the first, second, third and fourth controller.
pub const FIRST_COLORS: [[u8; 3]; 4] = [[0, 0, 120], [140, 0, 0], [0, 120, 0], [150, 0, 70]];

/// The settings a controller starts with. Only the colour depends on which one it is.
pub fn default_profile(number: usize) -> Profile {
    Profile { lightbar: FIRST_COLORS[number.saturating_sub(1) % 4], ..Default::default() }
}

/// Every mode of every controller has its own file.
pub fn file(id: &str, mode: usize) -> String {
    if mode == 1 { id.to_string() } else { format!("{id}-{mode}") }
}

pub fn load(store: Option<&Store>, id: &str, mode: usize, number: usize) -> Profile {
    let name = file(id, mode);
    let saved = store.filter(|s| s.names().contains(&name)).and_then(|store| {
        // An unreadable file is kept, but not used.
        store.load(&name).map_err(|_| store.set_aside(&name)).ok()
    });
    saved.unwrap_or_else(|| default_profile(number))
}

/// The setting with the controllers to hide before they connect.
pub const KNOWN: &str = "known";

/// The numbers of the modes of a controller.
pub fn numbers(store: Option<&Store>, id: &str) -> Vec<usize> {
    store.map_or(vec![1], |s| s.modes(id))
}

/// Goes over to another mode, and opens the program that belongs to it.
pub fn change(pad: &Pad, mode: usize, profile: Profile) {
    if !profile.launch.is_empty() {
        let path = profile.launch.clone();
        // Opening can take a while.
        thread::spawn(move || open::open_once(&path));
    }
    pad.shared.set_mode(mode, profile);
}

/// The programs that were in front last, newest first.
#[derive(Clone, Default)]
pub struct Recent(Arc<Mutex<Vec<String>>>);

impl Recent {
    pub fn list(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn add(&self, program: &str) {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|p| p != program);
        list.insert(0, program.to_string());
        list.truncate(RECENT);
    }
}

/// Switches modes when the button for that is pressed, and when a game comes to the front.
pub struct Modes {
    store: Option<Store>,
    recent: Recent,
    looked: Instant,
    /// The game or other program that is in front.
    program: String,
    /// The modes that a game took the place of, by the id of the controller, and with what.
    before: HashMap<String, (usize, usize)>,
    /// The controllers whose battery was already warned about.
    warned: HashSet<String>,
}

impl Modes {
    pub fn new(store: Option<Store>, recent: Recent) -> Modes {
        Modes { store, recent, looked: Instant::now(), program: String::new(), before: HashMap::new(), warned: HashSet::new() }
    }

    /// Whether to say now that a battery is nearly empty. Once is enough until it was charged.
    fn is_low(&mut self, pad: &Pad) -> bool {
        let Some(battery) = pad.shared.status().input.and_then(|s| s.battery) else { return false };
        if battery.charging || battery.percent > LOW_BATTERY + 5 {
            self.warned.remove(&pad.id);
        }
        let low = battery.percent <= LOW_BATTERY && !battery.charging && pad.shared.profile().low_battery_blink;
        low && self.warned.insert(pad.id.clone())
    }

    fn switch(&self, pad: &Pad, mode: usize) {
        if pad.shared.mode() != mode {
            change(pad, mode, load(self.store.as_ref(), &pad.id, mode, pad.number));
        }
    }

    fn game(&mut self, program: String, pads: &[Pad]) {
        if foreground::is_game(&program) {
            self.recent.add(&program);
        }
        for pad in pads {
            let now = pad.shared.mode();
            let modes = numbers(self.store.as_ref(), &pad.id);
            let wanted = modes.iter().copied().find(|m| load(self.store.as_ref(), &pad.id, *m, pad.number).games.contains(&program));
            // If the user chose another mode since then, that is the one to keep.
            let before = self.before.remove(&pad.id).filter(|(before, with)| *with == now && modes.contains(before)).map(|(before, _)| before);
            if let Some(mode) = wanted {
                self.switch(pad, mode);
                self.before.insert(pad.id.clone(), (before.unwrap_or(now), mode));
            } else if let Some(mode) = before {
                self.switch(pad, mode);
            }
        }
        self.program = program;
    }
}

impl Settings for Modes {
    fn first(&mut self, id: &str, number: usize) -> (usize, Profile) {
        // It was just hidden, and will be from the start the next time.
        if let Some(store) = self.store.as_ref().filter(|s| s.setting(KNOWN).unwrap_or_default() != hide::known()) {
            store.set_setting(KNOWN, &hide::known());
        }
        // So that the game in front is looked at again, for the new controller.
        self.program.clear();
        let mode = self.store.as_ref().map_or(1, |s| s.mode(id));
        (mode, load(self.store.as_ref(), id, mode, number))
    }

    fn calibration(&mut self, id: &str) -> Option<Calibration> {
        self.store.as_ref()?.calibration(id)
    }

    fn follow(&mut self, pads: &[Pad]) {
        for pad in pads.iter().filter(|p| p.shared.take_next_mode()) {
            let (modes, now) = (numbers(self.store.as_ref(), &pad.id), pad.shared.mode());
            let mode = modes.iter().copied().find(|m| *m > now).unwrap_or(modes[0]);
            self.switch(pad, mode);
            if let Some(store) = &self.store {
                store.set_mode(&pad.id, mode);
            }
        }
        if self.looked.elapsed() >= LOOK {
            self.looked = Instant::now();
            tray::set_controllers(tip(pads));
            for pad in pads {
                if self.is_low(pad) {
                    let number = if pads.len() > 1 { format!("{}  ", pad.number) } else { String::new() };
                    tray::warn(&format!("{number}{}", pad.name));
                }
            }
            if let Some(program) = foreground::program().filter(|p| !foreground::is_shell(p) && *p != self.program) {
                self.game(program, pads);
            }
        }
    }
}

/// One line for every connected controller. Windows only shows so many letters, so long names get
/// shorter when there are many, and never the numbers.
fn tip(pads: &[Pad]) -> String {
    let all = |most| pads.iter().filter_map(|p| line(p, most)).collect::<String>();
    (4..=24).rev().map(all).find(|t| t.encode_utf16().count() <= tray::ROOM).unwrap_or_else(|| all(4))
}

/// A connected controller next to the clock, with a name of at most this many letters.
fn line(pad: &Pad, most: usize) -> Option<String> {
    let status = pad.shared.status();
    status.controller?;
    let battery = status.input.and_then(|s| s.battery).map_or(String::new(), |b| format!("  {}%", b.percent));
    Some(format!("\n{}  {}{battery}", pad.number, short(pad.name, most)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::pad;
    use padbridge::report::Model;

    #[test]
    fn the_icon_tells_the_battery_of_connected_controllers() {
        let pad = pad(2, "PS5", Model::DualSense);
        assert_eq!(tip(&[pad.clone()]), "\n2  PS5  85%");
        pad.shared.set_status(Default::default());
        assert_eq!(tip(&[pad]), "");

        // However many, no number is cut off.
        for name in ["PS4", "Razer Raiju", padbridge::device::ON_ADAPTER] {
            let pads: Vec<Pad> = (1..=8).map(|n| self::pad(n, name, Model::DualShock4)).collect();
            let tip = tip(&pads);
            assert!(tip.encode_utf16().count() <= tray::ROOM, "{tip}");
            let lines: Vec<&str> = tip.trim().lines().collect();
            assert_eq!(lines.len(), 8);
            assert!((1..).zip(&lines).all(|(n, l)| l.starts_with(&format!("{n}  ")) && l.ends_with("  85%")), "{tip}");
        }
    }

    #[test]
    fn a_low_battery_is_told_once_until_it_was_charged() {
        let pad = pad(1, "PS4", Model::DualShock4);
        let mut modes = Modes::new(None, Recent::default());
        let mut at = |percent, charging| {
            let mut status = pad.shared.status();
            status.input.as_mut().unwrap().battery = Some(padbridge::report::Battery { percent, charging });
            pad.shared.set_status(status);
            modes.is_low(&pad)
        };
        assert_eq!([at(20, false), at(10, false), at(10, false), at(5, false)], [false, true, false, false]);
        assert_eq!([at(5, true), at(5, false)], [false, true]);
    }

    #[test]
    fn a_game_brings_its_mode_and_takes_it_away_again() {
        let folder = std::env::temp_dir().join(format!("padbridge-modes-test-{}", std::process::id()));
        let store = Store::open(folder.clone()).unwrap();
        let pads = [pad(1, "PS4", Model::DualShock4), pad(2, "PS5", Model::DualSense)];
        let profile = Profile { games: vec!["game.exe".into()], rumble: 30, ..Default::default() };
        store.save(&file(&pads[0].id, 3), &profile).unwrap();
        let recent = Recent::default();
        let mut modes = Modes::new(Some(store.clone()), recent.clone());
        let now = || [pads[0].shared.mode(), pads[1].shared.mode()];

        modes.game("chat.exe".into(), &pads);
        assert_eq!(now(), [1, 1]);
        modes.game("game.exe".into(), &pads);
        assert_eq!((now(), pads[0].shared.profile().rumble), ([3, 1], 30));
        modes.game("chat.exe".into(), &pads);
        assert_eq!(now(), [1, 1]);

        // A mode that is chosen during the game stays.
        modes.game("game.exe".into(), &pads);
        pads[0].shared.set_mode(2, Profile::default());
        modes.game("chat.exe".into(), &pads);
        assert_eq!(now(), [2, 1]);
        assert_eq!(recent.list(), ["chat.exe", "game.exe"]);
        modes.game("steam.exe".into(), &pads);
        assert_eq!(recent.list().len(), 2, "not something to choose");
        assert_eq!(store.mode(&pads[0].id), 1, "only the user's own choice is remembered");

        // The button goes through the modes there are, however many.
        store.set_modes(&pads[0].id, &[2, 5, 11]).unwrap();
        let mut next = || {
            pads[0].shared.press_next_mode();
            modes.follow(&pads);
            pads[0].shared.mode()
        };
        assert_eq!([next(), next(), next(), next()], [5, 11, 2, 5]);
        assert_eq!(store.mode(&pads[0].id), 5);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
