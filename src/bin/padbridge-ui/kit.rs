//! The two languages, and the parts the window is made of. Everything is placed as in English,
//! from the left; in Arabic the whole window is mirrored.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontFamily, FontId, Id, Painter, Pos2, Rect, Response, Sense, Stroke, Ui,
};
use eframe::egui::epaint::PathShape;
use padbridge::arabic::shape;
use padbridge::report::Battery;
use std::cell::Cell;

pub const SIZE: egui::Vec2 = vec2(960.0, 620.0);
/// The edges of what is on the window.
pub const START: f32 = 40.0;
pub const END: f32 = 920.0;

pub const INK: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
pub const MUTED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x61);
pub const LINE: Color32 = Color32::from_rgb(0xDE, 0xDE, 0xE2);
pub const SOFT: Color32 = Color32::from_rgb(0xF1, 0xF1, 0xF4);
pub const OFF: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x95);
pub const GREEN: Color32 = Color32::from_rgb(0x15, 0x80, 0x3D);
pub const WARNING: Color32 = Color32::from_rgb(0xB4, 0x53, 0x09);
pub const RED: Color32 = Color32::from_rgb(0xDC, 0x26, 0x26);

thread_local! {
    static ARABIC: Cell<bool> = const { Cell::new(false) };
}

pub fn arabic() -> bool {
    ARABIC.get()
}

pub fn set_arabic(on: bool) {
    ARABIC.set(on);
}

/// The words in the chosen language.
pub fn tr(english: &'static str, arabic_words: &'static str) -> &'static str {
    if arabic() { arabic_words } else { english }
}

pub fn at(x: f32, y: f32) -> Pos2 {
    pos2(if arabic() { SIZE.x - x } else { x }, y)
}

pub fn area(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect::from_two_pos(at(x, y), at(x + width, y + height))
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn text(p: &Painter, at: Pos2, align: Align2, text: &str, size: f32, strong: bool, color: Color32) -> f32 {
    let family = if strong { bold() } else { FontFamily::Proportional };
    p.text(at, align, shape(text), FontId::new(size, family), color).width()
}

/// Text that begins here. Returns its width.
pub fn start(p: &Painter, x: f32, y: f32, words: &str, size: f32, strong: bool, color: Color32) -> f32 {
    text(p, at(x, y), if arabic() { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, words, size, strong, color)
}

/// Text that ends here. Returns its width.
pub fn end(p: &Painter, x: f32, y: f32, words: &str, size: f32, strong: bool, color: Color32) -> f32 {
    text(p, at(x, y), if arabic() { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER }, words, size, strong, color)
}

/// Text in as many lines as it needs. egui would break shaped Arabic from the wrong end, so the
/// lines are made here.
pub fn wrapped(p: &Painter, x: f32, y: f32, width: f32, words: &str, size: f32, color: Color32) {
    let font = FontId::new(size, FontFamily::Proportional);
    let fits = |line: &str| p.layout_no_wrap(shape(line), font.clone(), color).size().x <= width;
    let mut lines = vec![String::new()];
    for word in words.split(' ') {
        let last = lines.len() - 1;
        let longer = format!("{} {word}", lines[last]);
        if lines[last].is_empty() || fits(&longer) {
            lines[last] = longer.trim_start().to_string();
        } else {
            lines.push(word.to_string());
        }
    }
    for (i, line) in lines.iter().enumerate() {
        start(p, x, y + i as f32 * size * 1.4, line, size, false, color);
    }
}

/// A small battery that is as full as the real one, and the number. Quiet until it gets low.
pub fn battery(p: &Painter, x: f32, y: f32, b: Battery) {
    let share = f32::from(b.percent.min(100)) / 100.0;
    let color = match b.percent {
        _ if b.charging => GREEN,
        0..=10 => RED,
        11..=20 => WARNING,
        _ => MUTED,
    };
    let body = area(x, y - 6.5, 25.0, 13.0);
    p.rect_stroke(body, 3.5, Stroke::new(1.5, color));
    p.rect_filled(area(x + 26.5, y - 2.5, 2.5, 5.0), 1.0, color);
    p.rect_filled(area(x + 2.5, y - 4.0, (20.0 * share).max(1.5), 8.0), 1.5, color);
    if b.charging {
        let bolt = [(2.0, -9.0), (-5.0, 1.5), (-0.5, 1.5), (-2.0, 9.0), (5.0, -1.5), (0.5, -1.5)];
        let c = body.center();
        // Two triangles, because egui only fills convex shapes. The white one keeps it readable.
        for (grow, color) in [(1.35, Color32::WHITE), (1.0, color)] {
            for part in [[0, 1, 4], [3, 4, 1]] {
                let points = part.map(|i| c + vec2(bolt[i].0, bolt[i].1) * grow).to_vec();
                p.add(PathShape::convex_polygon(points, color, Stroke::NONE));
            }
        }
    }
    start(p, x + 34.0, y, &format!("{}%", b.percent), 14.0, true, color);
}

pub fn click(ui: &Ui, id: impl std::hash::Hash, rect: Rect) -> Response {
    let r = ui.interact(rect, Id::new(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(4.0), 12.0, Stroke::new(2.0, INK));
    }
    r
}

/// A button with a word on it.
pub fn chip(ui: &Ui, id: impl std::hash::Hash, rect: Rect, label: &str, on: bool) -> Response {
    let r = click(ui, id, rect);
    let fill = match on {
        true => INK,
        false if r.is_pointer_button_down_on() => LINE,
        false => SOFT,
    };
    let border = if r.hovered() { INK } else { fill };
    ui.painter().rect(rect, 10.0, fill, Stroke::new(1.5, border));
    text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 15.0, true, if on { Color32::WHITE } else { INK });
    r
}

/// Shares a row out from the start. Longer words get more room.
pub fn cells<L: AsRef<str>>(rect: Rect, labels: &[L]) -> Vec<Rect> {
    let weight = |label: &L| label.as_ref().chars().count() as f32 + 5.0;
    let unit = rect.width() / labels.iter().map(weight).sum::<f32>();
    let mut done = 0.0;
    let cell = |label| {
        let width = weight(label) * unit;
        let left = if arabic() { rect.right() - done - width } else { rect.left() + done };
        done += width;
        Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()))
    };
    labels.iter().map(cell).collect()
}

/// A row of choices. Returns the one that was clicked.
pub fn segments<L: AsRef<str>>(ui: &Ui, id: &str, rect: Rect, labels: &[L], now: usize) -> Option<usize> {
    let p = ui.painter();
    p.rect_filled(rect, 12.0, SOFT);
    let mut chosen = None;
    for (i, (label, cell)) in labels.iter().zip(cells(rect, labels)).enumerate() {
        let r = click(ui, (id, i), cell);
        if i == now {
            p.rect_filled(cell.shrink(3.0), 10.0, INK);
        } else if r.hovered() {
            p.rect_filled(cell.shrink(3.0), 10.0, LINE);
        }
        let color = if i == now { Color32::WHITE } else { INK };
        text(p, cell.center(), Align2::CENTER_CENTER, label.as_ref(), 15.0, true, color);
        if r.clicked() && i != now {
            chosen = Some(i);
        }
    }
    chosen
}

/// Where the track of every slider is.
pub const TRACK: (f32, f32) = (630.0, 850.0);

/// Returns the new share while it is dragged, and whether that ended.
pub fn slider(ui: &Ui, id: &str, y: f32, share: f32, shown: &str) -> (Option<f32>, bool) {
    let p = ui.painter();
    let (from, to) = (at(TRACK.0, y), at(TRACK.1, y));
    let r = ui.interact(Rect::from_two_pos(from, to).expand2(vec2(12.0, 22.0)), Id::new(id), Sense::click_and_drag());
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let new = r.interact_pointer_pos().map(|at| ((at.x - from.x) / (to.x - from.x)).clamp(0.0, 1.0));
    let knob = from.lerp(to, share.clamp(0.0, 1.0));
    p.line_segment([from, to], Stroke::new(5.0, LINE));
    p.line_segment([from, knob], Stroke::new(5.0, INK));
    p.circle_filled(knob, if r.hovered() || r.dragged() { 11.0 } else { 9.0 }, INK);
    end(p, END, y, shown, 15.0, true, INK);
    (new, r.drag_stopped() || r.clicked())
}

/// "On" is at the end of the reading direction.
pub fn switch(ui: &Ui, id: &str, rect: Rect, on: bool, color: Color32) -> Response {
    let r = click(ui, id, rect);
    let slide = ui.ctx().animate_bool(r.id, on);
    let radius = rect.height() / 2.0;
    ui.painter().rect_filled(rect, radius, if on { color } else { OFF });
    let (mut off, mut on) = (rect.left() + radius, rect.right() - radius);
    if arabic() {
        (off, on) = (on, off);
    }
    ui.painter().circle_filled(pos2(egui::lerp(off..=on, slide), rect.center().y), radius - 4.0, Color32::WHITE);
    r
}
