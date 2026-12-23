//! The modes of a controller, to choose one, and to add, name and delete them.

use crate::kit::{area, arabic, chip, click, start, text, tr, INK, LINE, MUTED, OFF, SOFT, START, WARNING};
use eframe::egui::epaint::PathShape;
use eframe::egui::{vec2, Align2, Color32, Event, Key, Painter, Pos2, Rect, Stroke, Ui};
use padbridge::profile::NAME;

/// How many fit on the window at once.
const PLACES: usize = 15;

pub struct Entry {
    pub mode: usize,
    pub name: String,
    pub games: Vec<String>,
}

/// What the list remembers.
#[derive(Default)]
pub struct List {
    /// It is shown to choose what this mode is copied to.
    copying: bool,
    /// Filled again when it is empty.
    pub entries: Vec<Entry>,
    /// The mode that gets a name, and what was typed so far.
    pub naming: Option<(usize, String)>,
    deleting: Option<usize>,
    page: usize,
}

#[derive(Debug, PartialEq)]
pub enum Wish {
    Choose(usize),
    Copy(usize),
    Add,
    Name(usize, String),
    Delete(usize),
}

/// What a mode is called.
pub fn label(mode: usize, name: &str) -> String {
    if name.is_empty() { format!("{} {mode}", tr("Mode", "الوضع")) } else { name.to_string() }
}

/// The same, never longer than this many letters.
pub fn short(words: &str, most: usize) -> String {
    if words.chars().count() <= most { words.to_string() } else { words.chars().take(most - 1).chain(['…']).collect() }
}

pub fn cell(i: usize) -> Rect {
    area(START + 300.0 * (i % 3) as f32, 190.0 + 76.0 * (i / 3) as f32, 280.0, 62.0)
}

/// Where the controls at the end of a mode are; the last one is for deleting.
pub fn control(i: usize, which: usize) -> Rect {
    area(START + 300.0 * (i % 3) as f32 + 196.0 + 40.0 * which as f32, 190.0 + 76.0 * (i / 3) as f32 + 13.0, 36.0, 36.0)
}

fn pencil(p: &Painter, c: Pos2, color: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    p.line_segment([at(-4.0, 4.0), at(5.5, -5.5)], Stroke::new(4.0, color));
    p.add(PathShape::convex_polygon(vec![at(-8.0, 8.0), at(-6.5, 3.0), at(-3.0, 6.5)], color, Stroke::NONE));
}

fn cross(p: &Painter, c: Pos2, color: Color32) {
    for way in [-1.0, 1.0] {
        p.line_segment([c - vec2(5.0, 5.0 * way), c + vec2(5.0, 5.0 * way)], Stroke::new(2.2, color));
    }
}

/// Adds what is typed to the name. Returns whether that is done, and with which end.
fn typing(ui: &Ui, name: &mut String) -> Option<bool> {
    let mut done = None;
    ui.input(|i| {
        for event in &i.events {
            match event {
                Event::Text(new) | Event::Paste(new) => {
                    name.extend(new.chars().filter(|c| !c.is_control()));
                    *name = name.chars().take(NAME).collect();
                }
                Event::Key { key: Key::Backspace, pressed: true, .. } => _ = name.pop(),
                Event::Key { key: Key::Enter, pressed: true, .. } => done = Some(true),
                Event::Key { key: Key::Escape, pressed: true, .. } => done = Some(false),
                _ => {}
            }
        }
    });
    done
}

/// Shows the list. `now` is the mode that is used.
pub fn show(ui: &Ui, list: &mut List, now: usize) -> Option<Wish> {
    let p = ui.painter().clone();
    let mut wish = None;
    let (title, why) = if list.copying {
        (tr("Copy this mode to which one?", "تنسخ هذا الوضع لوين؟"), tr("That one keeps its name and its games", "يبقى له اسمه وألعابه"))
    } else {
        (tr("Modes", "الأوضاع"), tr("Every mode has all settings of its own. Click one to use it", "كل وضع له إعداداته كاملة. اضغط واحد عشان يشتغل"))
    };
    start(&p, START, 132.0, title, 20.0, true, INK);
    start(&p, START, 160.0, why, 15.0, false, MUTED);

    let shown: Vec<usize> = (0..list.entries.len()).filter(|i| !list.copying || list.entries[*i].mode != now).collect();
    let all = shown.len() + usize::from(!list.copying);
    let pages = all.div_ceil(PLACES).max(1);
    list.page = list.page.min(pages - 1);
    // A click next to the name means that it is finished.
    let away = ui.input(|i| i.pointer.primary_clicked());

    for place in 0..PLACES.min(all - list.page * PLACES) {
        let rect = cell(place);
        let Some(&i) = shown.get(list.page * PLACES + place) else {
            let r = click(ui, "new mode", rect);
            p.rect(rect, 14.0, Color32::WHITE, Stroke::new(1.5, if r.hovered() { INK } else { LINE }));
            text(&p, rect.center(), Align2::CENTER_CENTER, tr("+  New mode", "+  وضع جديد"), 16.0, true, INK);
            if r.clicked() && list.naming.is_none() {
                wish = Some(Wish::Add);
            }
            continue;
        };
        let entry = &list.entries[i];
        let mode = entry.mode;
        let x = START + 300.0 * (place % 3) as f32 + 18.0;
        let y = rect.center().y;

        if let Some((_, name)) = list.naming.as_mut().filter(|(m, _)| *m == mode) {
            let done = typing(ui, name).or((away && !ui.rect_contains_pointer(rect)).then_some(true));
            p.rect(rect, 14.0, Color32::WHITE, Stroke::new(2.5, INK));
            let wide = if name.is_empty() {
                start(&p, x + 6.0, y, tr("Type a name", "اكتب اسم"), 16.0, false, OFF);
                0.0
            } else {
                start(&p, x, y, name, 16.0, true, INK)
            };
            if ui.input(|i| i.time) % 1.0 < 0.6 {
                p.rect_filled(area(x + wide + 2.0, y - 10.0, 2.0, 20.0), 0.0, INK);
            }
            if let Some(keep) = done {
                let name = name.trim().to_string();
                wish = wish.or(keep.then_some(Wish::Name(mode, name)));
                list.naming = None;
            }
            continue;
        }
        if list.deleting == Some(mode) {
            p.rect(rect, 14.0, Color32::WHITE, Stroke::new(2.0, WARNING));
            start(&p, x, y, tr("Delete it?", "تحذفه؟"), 16.0, true, INK);
            let at = START + 300.0 * (place % 3) as f32;
            if chip(ui, ("delete yes", mode), area(at + 128.0, y - 18.0, 70.0, 36.0), tr("Delete", "احذف"), true).clicked() {
                (wish, list.deleting) = (Some(Wish::Delete(mode)), None);
            }
            if chip(ui, ("delete no", mode), area(at + 204.0, y - 18.0, 64.0, 36.0), tr("No", "لا"), false).clicked() {
                list.deleting = None;
            }
            continue;
        }

        let r = click(ui, ("mode", mode), rect);
        let on = mode == now;
        let border = if r.hovered() || on { INK } else { LINE };
        p.rect(rect, 14.0, if on { INK } else { Color32::WHITE }, Stroke::new(1.5, border));
        let ink = if on { Color32::WHITE } else { INK };
        let most = if list.copying { NAME } else { 19 };
        let words = short(&label(mode, &entry.name), most);
        match entry.games.first() {
            Some(game) => {
                start(&p, x, y - 10.0, &words, 16.0, true, ink);
                start(&p, x, y + 12.0, &short(game.trim_end_matches(".exe"), 22), 13.0, false, if on { LINE } else { MUTED });
            }
            None => _ = start(&p, x, y, &words, 16.0, true, ink),
        }
        if r.clicked() && list.naming.is_none() {
            wish = Some(if list.copying { Wish::Copy(mode) } else { Wish::Choose(mode) });
        }
        if list.copying {
            continue;
        }
        // The last one must stay.
        for which in 0..if list.entries.len() > 1 { 2 } else { 1 } {
            let rect = control(place, which);
            let r = click(ui, ("mode control", mode, which), rect);
            let color = if r.hovered() { INK } else if on { LINE } else { OFF };
            if r.hovered() {
                p.rect_filled(rect, 10.0, if on { Color32::WHITE } else { SOFT });
            }
            if which == 0 { pencil(&p, rect.center(), color) } else { cross(&p, rect.center(), color) }
            if r.clicked() {
                if which == 0 {
                    (list.naming, list.deleting) = (Some((mode, entry.name.clone())), None);
                } else {
                    list.deleting = Some(mode);
                }
            }
        }
    }

    if pages > 1 {
        let words = format!("{} / {pages}", list.page + 1);
        text(&p, crate::kit::at(480.0, 590.0), Align2::CENTER_CENTER, &words, 15.0, true, INK);
        let (back, on) = if arabic() { ("›", "‹") } else { ("‹", "›") };
        if list.page > 0 && chip(ui, "page back", area(390.0, 572.0, 48.0, 36.0), back, false).clicked() {
            list.page -= 1;
        }
        if list.page + 1 < pages && chip(ui, "page on", area(522.0, 572.0, 48.0, 36.0), on, false).clicked() {
            list.page += 1;
        }
    }
    wish
}

impl List {
    pub fn to_copy() -> List {
        List { copying: true, ..Default::default() }
    }

    /// Shows the page with this mode, to give it a name.
    pub fn name_new(&mut self, mode: usize) {
        (self.naming, self.page) = (Some((mode, String::new())), self.entries.len() / PLACES);
    }
}
