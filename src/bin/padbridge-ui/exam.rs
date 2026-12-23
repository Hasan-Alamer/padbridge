//! The test of the sticks: two circles to turn the sticks in, and what came out.

use crate::kit::{area, at, chip, text, tr, GREEN, INK, LINE, MUTED, OFF, SOFT};
use crate::icon::{self, Icon};
use crate::picture::{self, Look, Place};
use crate::settings::{Page, World};
use eframe::egui::epaint::PathShape;
use eframe::egui::{vec2, Align2, Color32, Id, Painter, Pos2, Rect, Stroke, Ui};
use padbridge::bridge::Exam;
use padbridge::hub::Pad;
use padbridge::report::Button;
use padbridge::tilt::{between, Turn};
use padbridge::sticks::{Step, Trace, Verdict, DIRECTIONS};
use std::f32::consts::TAU;

const CENTERS: [(f32, f32); 2] = [(290.0, 382.0), (670.0, 382.0)];
const RADIUS: f32 = 100.0;
const BUTTONS_AT: f32 = 562.0;

pub fn begin(pad: &Pad, page: &mut Page) {
    page.result = None;
    pad.shared.begin_exam(Exam::Sticks(Box::default()));
}

/// Draws the test while there is one. Returns whether there is, and new dead zones once it is
/// done.
pub fn show(ui: &Ui, pad: &Pad, page: &mut Page, world: &mut World) -> (bool, Option<[u8; 2]>) {
    let running = match pad.shared.exam() {
        Some(Exam::Sticks(test)) => Some(*test),
        _ => None,
    };
    let Some(test) = running.or_else(|| page.result.clone()) else { return (false, None) };
    let p = ui.painter();
    let done = test.step == Step::Done;
    let (title, why) = match test.step {
        Step::Rest => (tr("Let go of both sticks", "اترك العصاتين"), tr("Put the controller down for a moment", "حط اليد لحظة لا تلمسها")),
        Step::Turn => (tr("Turn both sticks around", "لف العصاتين لفات كاملة"), tr("All the way at the edge, until both rings are green", "على الحافة تماماً، لين تخضر الحلقتين")),
        Step::RestAgain => (tr("Let go again", "اتركهم مرة ثانية"), tr("Now it sees where they come back to", "الحين يشوف وين يرجعون")),
        Step::Done => (tr("Done, both sticks are corrected", "خلاص، تعدّلت العصاتين"), tr("Move them: the dot is what games get now", "حركهم: النقطة هي اللي توصل اللعبة الحين")),
    };
    text(p, at(480.0, 202.0), Align2::CENTER_CENTER, title, 24.0, true, INK);
    text(p, at(480.0, 232.0), Align2::CENTER_CENTER, why, 15.0, false, MUTED);

    let after = pad.shared.status().input.map(|s| [(s.left_x, s.left_y), (s.right_x, s.right_y)]);
    let verdicts = test.verdicts();
    let names = [tr("Left", "اليسرى"), tr("Right", "اليمنى")];
    for (i, trace) in [&test.left, &test.right].into_iter().enumerate() {
        // The left stick is on the left in every language.
        let center = eframe::egui::pos2(CENTERS[i].0, CENTERS[i].1);
        let corrected = after.map(|a| ((f32::from(a[i].0) - 128.0) / 127.0, (f32::from(a[i].1) - 128.0) / 127.0));
        circle(p, center, trace, if done { corrected.unwrap_or_default() } else { test.now[i] });
        let words = if done { drift(&verdicts[i]) } else { names[i].to_string() };
        text(p, center + vec2(0.0, RADIUS + 34.0), Align2::CENTER_CENTER, &words, 16.0, true, INK);
    }

    let mut deadzones = None;
    if done {
        if page.result.is_none() {
            // Only once, when it has just ended.
            pad.shared.end_exam();
            let calibration = test.calibration();
            if let Some(Err(e)) = world.store.map(|s| s.set_calibration(&pad.id, Some(&calibration))) {
                *world.error = Some(e);
            }
            pad.shared.set_calibration(Some(calibration));
            deadzones = Some(verdicts.map(|v| v.deadzone));
            page.result = Some(test);
        }
        if chip(ui, "again", area(330.0, BUTTONS_AT, 145.0, 42.0), tr("Again", "من جديد"), false).clicked() {
            begin(pad, page);
        }
        if chip(ui, "done", area(485.0, BUTTONS_AT, 145.0, 42.0), tr("Done", "تمام"), true).clicked() {
            page.result = None;
        }
    } else {
        let bar = area(330.0, 540.0, 300.0, 8.0);
        p.rect_filled(bar, 4.0, SOFT);
        p.rect_filled(area(330.0, 540.0, 300.0 * test.progress(), 8.0), 4.0, GREEN);
        if chip(ui, "cancel", area(410.0, BUTTONS_AT, 140.0, 42.0), tr("Cancel", "إلغاء"), false).clicked() {
            pad.shared.end_exam();
        }
    }
    (true, deadzones)
}

fn drift(v: &Verdict) -> String {
    let word = tr("Drift", "الانحراف");
    let (before, after) = (v.before.round(), v.after.round());
    if before <= after {
        return format!("{word} {before}%");
    }
    match crate::kit::arabic() {
        true => format!("{word} كان {before}% وصار {after}%"),
        false => format!("{word} {before}%, now {after}%"),
    }
}

/// The ring turns green where the stick has been at the edge.
fn circle(p: &Painter, center: Pos2, trace: &Trace, (x, y): (f32, f32)) {
    p.circle(center, RADIUS, Color32::WHITE, Stroke::new(1.5, LINE));
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
        let way = vec2(dx, dy) * RADIUS;
        p.line_segment([center - way, center + way], Stroke::new(1.0, LINE));
    }
    let step = TAU / DIRECTIONS as f32;
    for (i, reach) in trace.reach.iter().enumerate() {
        let from = (i as f32 - 0.42) * step;
        let arc = (0..=5).map(|n| from + 0.84 * step * n as f32 / 5.0).map(|a| center + vec2(a.cos(), a.sin()) * (RADIUS + 10.0));
        let color = if *reach > 0.0 { GREEN } else { LINE };
        p.add(PathShape::line(arc.collect(), Stroke::new(6.0, color)));
    }
    // Where the edge really is, once all of it is known.
    if trace.reach.iter().all(|r| *r > 0.0) {
        let edge = trace.reach.iter().enumerate().map(|(i, r)| (i as f32 * step, *r));
        let edge = edge.map(|(a, r)| center + vec2(a.cos(), a.sin()) * (RADIUS * r));
        p.add(PathShape::closed_line(edge.collect(), Stroke::new(1.5, OFF)));
    }
    let away = vec2(x, y);
    p.circle_filled(center + away / away.length().max(1.0) * RADIUS, 8.0, INK);
}

/// Shows how the controller is held, while that is being tried. Returns whether it is.
pub fn motion(ui: &Ui, pad: &Pad, light: Color32, on: bool) -> bool {
    let Some(Exam::Motion(test)) = pad.shared.exam() else { return false };
    let p = ui.painter();
    let input = pad.shared.status().input;
    let (title, why) = match () {
        () if test.silent => (tr("This controller tells nothing about motion", "هذي اليد ما فيها حساس حركة"), tr("It has no sensor for that", "ما نقدر نعرف كيف ماسكها")),
        () if test.is_done() => (tr("The motion works", "الحركة شغّالة"), tr("All four ways arrived", "الجهات الأربع كلها وصلت")),
        () => (tr("Tilt the controller all four ways", "ميّل اليد للجهات الأربع"), tr("It moves like your hand, and what works turns green", "تتحرك مثل يدك، واللي يشتغل يصير أخضر")),
    };
    text(p, at(480.0, 202.0), Align2::CENTER_CENTER, title, 24.0, true, if test.is_done() { GREEN } else { INK });
    text(p, at(480.0, 232.0), Align2::CENTER_CENTER, why, 15.0, false, MUTED);

    // The controller follows a little softly: over Bluetooth there may be few reports a second.
    let (now, id) = (ui.input(|i| i.time), Id::new("turn"));
    let last: Option<(f64, Turn)> = ui.data(|d| d.get_temp(id));
    let turn = match last {
        Some((then, turn)) if now - then < 0.3 => between(turn, test.turn(), 1.0 - (-(now - then) as f32 / 0.03).exp()),
        _ => test.turn(),
    };
    ui.data_mut(|d| d.insert_temp(id, (now, turn)));
    let look = Look { model: pad.model, input: input.as_ref(), light, rays: false, picked: None, hovered: None };
    // The same in every language, because the hands are.
    let middle = at(330.0, 430.0);
    if !picture::solid::draw(p, Rect::from_center_size(middle, vec2(560.0, 364.0)), 0.76, turn, &look) {
        let mut place = Place::new(middle - vec2(150.0, 92.0), 300.0);
        place.turn = Some(turn);
        picture::draw(p, place, &look);
    }
    let ways = [(0.0, -1.0, Button::TiltUp), (0.0, 1.0, Button::TiltDown), (-1.0, 0.0, Button::TiltLeft), (1.0, 0.0, Button::TiltRight)];
    for (((x, y, button), reached), far) in ways.into_iter().zip(test.reached).zip(test.far()) {
        let at = at(770.0, 368.0) + vec2(x, y) * 62.0;
        let (back, mark) = if reached { (GREEN, Color32::WHITE) } else { (SOFT, INK) };
        p.circle_filled(at, 27.0, back);
        icon::draw(p, at, 34.0, Icon::Pad(button, None), mark, mark);
        // Fills up while the controller is tilted that way.
        let arc = (0..=40).map(|n| (n as f32 / 40.0 * far - 0.25) * TAU).map(|a| at + vec2(a.cos(), a.sin()) * 31.0);
        if far > 0.05 {
            p.add(PathShape::line(arc.collect(), Stroke::new(3.0, GREEN)));
        }
    }

    let listeners = pad.shared.teller.get().map_or(0, |t| t.server.listeners());
    let (words, color) = match (on, listeners) {
        (false, _) => (tr("Emulators get nothing: it is switched off", "المحاكيات ما يوصلها شي: الخيار مطفي"), MUTED),
        (true, 0) => (tr("No emulator is asking for it now", "ما فيه محاكي متصل الحين"), MUTED),
        (true, _) => (tr("An emulator is connected and gets it", "فيه محاكي متصل وتوصله الحركة"), GREEN),
    };
    text(p, at(770.0, 502.0), Align2::CENTER_CENTER, words, 14.0, listeners > 0, color);
    if chip(ui, "straighten", area(620.0, 530.0, 145.0, 42.0), tr("Straighten", "عدّلها"), false).clicked() {
        pad.shared.straighten();
    }
    if chip(ui, "motion done", area(775.0, 530.0, 145.0, 42.0), tr("Done", "تمام"), true).clicked() {
        pad.shared.end_exam();
    }
    true
}

/// For the tests and the made-up controllers: a stick that went around.
#[cfg(debug_assertions)]
pub fn sample(done: bool) -> padbridge::sticks::Test {
    use padbridge::report::State;
    use padbridge::sticks::Test;
    let mut test = Test::default();
    for i in 0..if done { 1000 } else { 85 } {
        let turning = test.step == Step::Turn;
        let place = |rest: (f32, f32), reach: f32| {
            let angle = i as f32 * 0.3;
            let (x, y) = if turning { (angle.cos() * reach * 127.0, angle.sin() * reach * 127.0) } else { rest };
            ((x + 128.0) as u8, (y + 128.0) as u8)
        };
        let (left, right) = (place((9.0, -4.0), 0.9), place((1.0, 1.0), 1.0));
        test.report(&State { left_x: left.0, left_y: left.1, right_x: right.0, right_y: right.1, ..Default::default() }, 0.03);
    }
    test
}
