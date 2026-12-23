//! Small pictures of the buttons of both controllers, shown instead of their names.

use crate::picture::{below, MARKS};
use crate::kit::{arabic, text, INK};
use eframe::egui::epaint::PathShape;
use eframe::egui::{pos2, vec2, Align2, Color32, Painter, Pos2, Stroke};
use padbridge::keys;
use padbridge::profile::{Kind, Target};
use padbridge::report::{Button, Model};
use std::f32::consts::TAU;

#[derive(Copy, Clone)]
pub enum Icon {
    /// A button of the real controller. L2 and R2 can show how far they are pulled.
    Pad(Button, Option<u8>),
    Target(Target),
    /// On a Switch controller.
    Letter(&'static str),
    Keyboard,
}

/// A button as it looks on this controller. The other brand has its letters in other places.
pub fn on(model: Model, button: Button, pull: Option<u8>) -> Icon {
    match (model, button) {
        (Model::SwitchPro, Button::Cross) => Icon::Letter("B"),
        (Model::SwitchPro, Button::Circle) => Icon::Letter("A"),
        (Model::SwitchPro, Button::Square) => Icon::Letter("Y"),
        (Model::SwitchPro, Button::Triangle) => Icon::Letter("X"),
        _ => Icon::Pad(button, pull),
    }
}

/// What games see when they see a PS4 controller.
pub fn twin(target: Target) -> Option<Button> {
    Some(match target {
        Target::A => Button::Cross,
        Target::B => Button::Circle,
        Target::X => Button::Square,
        Target::Y => Button::Triangle,
        Target::Lb => Button::L1,
        Target::Rb => Button::R1,
        Target::Lt => Button::L2,
        Target::Rt => Button::R2,
        Target::Back => Button::Share,
        Target::Start => Button::Options,
        Target::Guide => Button::Ps,
        _ => return None,
    })
}

pub fn seen(target: Target, kind: Kind) -> Icon {
    match twin(target) {
        Some(button) if kind == Kind::Ps4 => Icon::Pad(button, None),
        _ => Icon::Target(target),
    }
}

/// The sizes below are for this height.
const HEIGHT: f32 = 32.0;

/// How far a trigger is pulled, in percent: 0 and 100 only at the very ends.
pub fn percent(pull: u8) -> u32 {
    let share = u32::from(pull) * 100 / 255;
    if pull > 0 { share.max(1) } else { 0 }
}

pub fn width(icon: Icon, height: f32) -> f32 {
    let width = match icon {
        Icon::Pad(Button::L1 | Button::R1 | Button::Touchpad, _) | Icon::Keyboard | Icon::Target(Target::Screenshot | Target::SwitchWindow | Target::NextMode | Target::Macro | Target::Program) => 44.0,
        Icon::Target(Target::Lb | Target::Rb | Target::Back | Target::Start) => 44.0,
        Icon::Pad(Button::L2 | Button::R2, _) | Icon::Target(Target::Lt | Target::Rt) => 36.0,
        Icon::Pad(Button::Share | Button::Options, _) | Icon::Target(Target::MouseLeft | Target::MouseRight | Target::MouseMiddle | Target::WheelUp | Target::WheelDown) => 24.0,
        Icon::Target(Target::Key(code)) if keys::is_media(code) => 36.0,
        Icon::Target(Target::Key(code)) => key_width(code),
        Icon::Target(Target::MouseBack | Target::MouseForward | Target::MoveUp | Target::MoveDown | Target::MoveLeft | Target::MoveRight) => 24.0,
        Icon::Target(Target::Battery) => 40.0,
        Icon::Target(target) if direction(target).is_some() => 38.0,
        Icon::Pad(button, _) if Button::EXTRA.contains(&button) => if stick_of(button).is_some() { 38.0 } else { 44.0 },
        _ => 32.0,
    };
    width * height / HEIGHT
}

/// The stick and the direction, which grows downwards, of what pushes one.
fn direction(target: Target) -> Option<(&'static str, Point)> {
    Some(match target {
        Target::LsUp => ("L", (0.0, -1.0)),
        Target::LsDown => ("L", (0.0, 1.0)),
        Target::LsLeft => ("L", (-1.0, 0.0)),
        Target::LsRight => ("L", (1.0, 0.0)),
        Target::RsUp => ("R", (0.0, -1.0)),
        Target::RsDown => ("R", (0.0, 1.0)),
        Target::RsLeft => ("R", (-1.0, 0.0)),
        Target::RsRight => ("R", (1.0, 0.0)),
        _ => return None,
    })
}

/// The same thing, done with the real stick.
fn stick_of(button: Button) -> Option<Target> {
    Some(match button {
        Button::LeftStickUp => Target::LsUp,
        Button::LeftStickDown => Target::LsDown,
        Button::LeftStickLeft => Target::LsLeft,
        Button::LeftStickRight => Target::LsRight,
        Button::RightStickUp => Target::RsUp,
        Button::RightStickDown => Target::RsDown,
        Button::RightStickLeft => Target::RsLeft,
        Button::RightStickRight => Target::RsRight,
        _ => return None,
    })
}

fn key_width(code: u16) -> f32 {
    (14.0 + 9.0 * keys::name(code).unwrap_or("").chars().count() as f32).max(30.0)
}

struct Pen<'a> {
    p: &'a Painter,
    center: Pos2,
    scale: f32,
}

type Point = (f32, f32);

impl Pen<'_> {
    fn at(&self, (x, y): Point) -> Pos2 {
        self.center + vec2(x, y) * self.scale
    }

    fn fill(&self, points: &[Point], color: Color32) {
        if points.len() > 2 {
            let points = points.iter().map(|at| self.at(*at)).collect();
            self.p.add(PathShape::convex_polygon(points, color, Stroke::NONE));
        }
    }

    fn line(&self, points: &[Point], closed: bool, width: f32, color: Color32) {
        let points = points.iter().map(|at| self.at(*at)).collect();
        let stroke = Stroke::new(width * self.scale, color);
        self.p.add(if closed { PathShape::closed_line(points, stroke) } else { PathShape::line(points, stroke) });
    }

    fn disc(&self, at: Point, radius: f32, color: Color32) {
        self.p.circle_filled(self.at(at), radius * self.scale, color);
    }

    fn ring(&self, at: Point, radius: f32, width: f32, color: Color32) {
        self.p.circle_stroke(self.at(at), radius * self.scale, Stroke::new(width * self.scale, color));
    }

    fn word(&self, at: Point, word: &str, size: f32, color: Color32) {
        text(self.p, self.at(at), Align2::CENTER_CENTER, word, size * self.scale, true, color);
    }

    fn slash(&self, reach: f32, color: Color32) {
        self.line(&[(-reach, reach), (reach, -reach)], false, 3.0, color);
    }

    /// `pull` fills the trigger from below, to the exact height.
    fn trigger(&self, name: &str, left: bool, pull: Option<u8>, fill: Color32, mark: Color32) {
        let (outer, inner) = (15.0, 8.0);
        let corners = if left { [outer, inner, 5.0, 5.0] } else { [inner, outer, 5.0, 5.0] };
        let shape = rounded(-17.0, -15.0, 34.0, 30.0, corners);
        let Some(pull) = pull else {
            self.fill(&shape, fill);
            self.word((0.0, 1.0), name, 15.0, mark);
            return;
        };
        // Grey enough for the name to be readable on both parts.
        self.fill(&shape, Color32::from_gray(0x7E));
        self.fill(&below(&shape, 15.0 - 30.0 * f32::from(pull) / 255.0), fill);
        self.word((0.0, 1.0), name, 15.0, mark);
    }

    fn bumper(&self, name: &str, left: bool, fill: Color32, mark: Color32) {
        let corners = if left { [13.0, 5.0, 5.0, 5.0] } else { [5.0, 13.0, 5.0, 5.0] };
        self.fill(&rounded(-21.0, -10.0, 42.0, 20.0, corners), fill);
        self.word((0.0, 0.0), name, 14.0, mark);
    }

    fn stick(&self, name: &str, fill: Color32, mark: Color32) {
        self.ring((0.0, 0.0), 14.5, 2.5, fill);
        self.disc((0.0, 0.0), 11.0, fill);
        self.word((0.0, 0.0), name, 12.0, mark);
    }

    /// The whole d-pad, with one arm standing out.
    fn dpad(&self, dx: f32, dy: f32, fill: Color32) {
        for (x, y) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
            let arm = [(1.5, 0.0), (6.0, -5.0), (15.0, -5.0), (15.0, 5.0), (6.0, 5.0)];
            let arm = arm.map(|(along, across)| (x * along - y * across, y * along + x * across));
            self.fill(&arm, if (x, y) == (dx, dy) { fill } else { fill.gamma_multiply(0.25) });
        }
    }

    /// A mouse with its wheel, and an arrow for the way it turns.
    fn wheel(&self, way: f32, fill: Color32) {
        self.line(&rounded(-10.0, -15.0, 20.0, 30.0, [10.0; 4]), true, 2.0, fill);
        if way == 0.0 {
            self.fill(&rounded(-3.0, -11.0, 6.0, 12.0, [3.0; 4]), fill);
        } else {
            let arrow = [(0.0, -8.0 * way), (6.0 * way, 1.0 * way), (-6.0 * way, 1.0 * way)];
            self.fill(&arrow, fill);
            self.line(&[(0.0, 0.0), (0.0, 8.0 * way)], false, 3.0, fill);
        }
    }

    fn mouse(&self, left: bool, fill: Color32) {
        let body = rounded(-10.0, -15.0, 20.0, 30.0, [10.0; 4]);
        let corners = if left { [9.0, 0.0, 0.0, 0.0] } else { [0.0, 9.0, 0.0, 0.0] };
        self.fill(&rounded(if left { -10.0 } else { 0.0 }, -15.0, 10.0, 13.0, corners), fill);
        self.line(&body, true, 2.0, fill);
        self.line(&[(-10.0, -2.0), (10.0, -2.0)], false, 2.0, fill);
        self.line(&[(0.0, -15.0), (0.0, -2.0)], false, 2.0, fill);
    }

    /// A triangle that points this way, with its middle here.
    fn point(&self, (x, y): Point, (dx, dy): Point, size: f32, color: Color32) {
        let corner = |along: f32, across: f32| (x + (dx * along - dy * across) * size, y + (dy * along + dx * across) * size);
        self.fill(&[corner(1.0, 0.0), corner(-0.7, 1.0), corner(-0.7, -1.0)], color);
    }

    /// A stick that is pushed in one direction.
    fn push(&self, name: &str, (dx, dy): Point, fill: Color32, mark: Color32) {
        self.disc((-2.5 * dx, -2.5 * dy), 9.5, fill);
        self.word((-2.5 * dx, -2.5 * dy), name, 12.0, mark);
        self.point((12.0 * dx, 12.0 * dy), (dx, dy), 4.5, fill);
    }

    fn speaker(&self, fill: Color32) {
        self.fill(&rounded(-15.0, -5.0, 8.0, 10.0, [1.0; 4]), fill);
        self.fill(&[(-8.0, -5.0), (0.0, -11.0), (0.0, 11.0), (-8.0, 5.0)], fill);
    }

    /// The keys for sound and music, as they look on every keyboard.
    fn media(&self, code: u16, fill: Color32) {
        let (left, right) = ((-1.0, 0.0), (1.0, 0.0));
        match code {
            0xAD => {
                self.speaker(fill);
                self.line(&[(5.0, -5.0), (15.0, 5.0)], false, 2.5, fill);
                self.line(&[(15.0, -5.0), (5.0, 5.0)], false, 2.5, fill);
            }
            0xAE | 0xAF => {
                self.speaker(fill);
                self.line(&[(5.0, 0.0), (15.0, 0.0)], false, 2.8, fill);
                if code == 0xAF {
                    self.line(&[(10.0, -5.0), (10.0, 5.0)], false, 2.8, fill);
                }
            }
            0xB0 | 0xB1 => {
                let way = if code == 0xB0 { right } else { left };
                self.point((-6.0 * way.0, 0.0), way, 7.5, fill);
                self.point((5.0 * way.0, 0.0), way, 7.5, fill);
                self.line(&[(13.5 * way.0, -8.0), (13.5 * way.0, 8.0)], false, 3.0, fill);
            }
            0xB2 => self.fill(&rounded(-9.0, -9.0, 18.0, 18.0, [2.0; 4]), fill),
            _ => {
                self.point((-7.0, 0.0), right, 9.0, fill);
                for x in [6.0, 12.5] {
                    self.line(&[(x, -9.0), (x, 9.0)], false, 3.5, fill);
                }
            }
        }
    }

    /// Several buttons together, with the number of this group.
    fn together(&self, number: &str, fill: Color32, mark: Color32) {
        self.fill(&rounded(-21.0, -11.0, 42.0, 22.0, [11.0; 4]), fill);
        for x in [-14.0, -6.0] {
            self.disc((x, 0.0), 5.0, mark);
            self.disc((x, 0.0), 3.0, fill);
        }
        self.word((9.0, 0.0), number, 15.0, mark);
    }

    /// Movements that work like buttons.
    fn movement(&self, button: Button, fill: Color32, mark: Color32) {
        let pad = rounded(-21.0, -13.0, 42.0, 26.0, [6.0; 4]);
        let way = match button {
            Button::SwipeUp | Button::TiltUp => (0.0, -1.0),
            Button::SwipeDown | Button::TiltDown => (0.0, 1.0),
            Button::SwipeLeft | Button::TiltLeft => (-1.0, 0.0),
            _ => (1.0, 0.0),
        };
        match button {
            Button::TouchLeft | Button::TouchRight | Button::TouchUpper => {
                let (x, y, w, h) = match button {
                    Button::TouchLeft => (-21.0, -13.0, 21.0, 26.0),
                    Button::TouchRight => (0.0, -13.0, 21.0, 26.0),
                    _ => (-21.0, -13.0, 42.0, 10.0),
                };
                self.fill(&pad, fill.gamma_multiply(0.25));
                self.fill(&rounded(x, y, w, h, [5.0; 4]), fill);
            }
            Button::TouchTwo => {
                self.fill(&pad, fill);
                self.disc((-8.0, 0.0), 4.0, mark);
                self.disc((8.0, 0.0), 4.0, mark);
            }
            Button::SwipeUp | Button::SwipeDown | Button::SwipeLeft | Button::SwipeRight => {
                self.fill(&pad, fill);
                self.line(&[(-9.0 * way.0, -8.0 * way.1), (3.0 * way.0, 3.0 * way.1)], false, 2.8, mark);
                self.point((6.0 * way.0, 5.0 * way.1), way, 4.5, mark);
            }
            _ => {
                // The controller from behind, leaning to a side, or with an arrow for its front.
                let lean = 0.45 * way.0;
                let turn = |(x, y): Point| (x * lean.cos() - y * lean.sin(), x * lean.sin() + y * lean.cos());
                let body = |w: f32, h: f32| rounded(-w / 2.0, -h / 2.0, w, h, [h / 2.0 - 0.1; 4]).into_iter().map(turn).collect::<Vec<_>>();
                if way.0 == 0.0 {
                    self.fill(&rounded(-14.0, -4.5 - 4.0 * way.1, 28.0, 9.0, [4.5; 4]), fill);
                    self.point((0.0, 9.5 * way.1), way, 5.0, fill);
                } else {
                    self.fill(&body(26.0, 9.0), fill);
                    self.point((16.0 * way.0, -5.0), (0.0, 1.0), 4.0, fill);
                }
            }
        }
    }

    fn letter(&self, letter: &str, back: Color32, ink: Color32) {
        self.disc((0.0, 0.0), 15.0, back);
        self.word((0.0, 0.0), letter, 19.0, ink);
    }
}

/// Corners from the top left, clockwise.
fn rounded(x: f32, y: f32, w: f32, h: f32, [a, b, c, d]: [f32; 4]) -> Vec<Point> {
    let corners = [(x + w - c, y + h - c, c), (x + d, y + h - d, d), (x + a, y + a, a), (x + w - b, y + b, b)];
    let arc = |(quarter, (x, y, r)): (usize, (f32, f32, f32))| {
        let steps = if r > 0.0 { 6 } else { 0 };
        (0..=steps).map(move |i| TAU / 4.0 * (quarter as f32 + i as f32 / 6.0)).map(move |angle| (x + r * angle.cos(), y + r * angle.sin()))
    };
    corners.into_iter().enumerate().flat_map(arc).collect()
}

/// `fill` is the colour of the button and `mark` of what is on it. Buttons that have colours
/// of their own keep them on a black button.
pub fn draw(p: &Painter, center: Pos2, height: f32, icon: Icon, fill: Color32, mark: Color32) {
    let pen = Pen { p, center, scale: height / HEIGHT };
    let rgb = Color32::from_rgb;
    match icon {
        Icon::Pad(button, pull) => {
            let face = |i: usize| {
                pen.disc((0.0, 0.0), 15.0, fill);
                if fill == INK { MARKS[i] } else { mark }
            };
            match button {
                Button::Triangle => pen.line(&[(0.0, -8.5), (8.0, 5.0), (-8.0, 5.0)], true, 2.5, face(0)),
                Button::Circle => pen.ring((0.0, 0.0), 7.5, 2.5, face(1)),
                Button::Cross => {
                    let color = face(2);
                    pen.line(&[(-6.0, -6.0), (6.0, 6.0)], false, 2.5, color);
                    pen.line(&[(6.0, -6.0), (-6.0, 6.0)], false, 2.5, color);
                }
                Button::Square => pen.line(&[(-6.5, -6.5), (6.5, -6.5), (6.5, 6.5), (-6.5, 6.5)], true, 2.5, face(3)),
                Button::Up => pen.dpad(0.0, -1.0, fill),
                Button::Down => pen.dpad(0.0, 1.0, fill),
                Button::Left => pen.dpad(-1.0, 0.0, fill),
                Button::Right => pen.dpad(1.0, 0.0, fill),
                Button::L1 => pen.bumper("L1", true, fill, mark),
                Button::R1 => pen.bumper("R1", false, fill, mark),
                Button::L2 => pen.trigger("L2", true, pull, fill, mark),
                Button::R2 => pen.trigger("R2", false, pull, fill, mark),
                Button::L3 => pen.stick("L3", fill, mark),
                Button::R3 => pen.stick("R3", fill, mark),
                Button::Share => {
                    pen.fill(&rounded(-5.0, -4.0, 10.0, 19.0, [5.0; 4]), fill);
                    for (from, to) in [((0.0, -8.0), (0.0, -15.0)), ((-5.0, -7.0), (-9.0, -13.0)), ((5.0, -7.0), (9.0, -13.0))] {
                        pen.line(&[from, to], false, 2.5, fill);
                    }
                }
                Button::Options => {
                    pen.fill(&rounded(-5.0, -2.0, 10.0, 17.0, [5.0; 4]), fill);
                    for y in [-15.0, -10.5, -6.0] {
                        pen.line(&[(-7.0, y), (7.0, y)], false, 2.2, fill);
                    }
                }
                Button::Ps => {
                    pen.disc((0.0, 0.0), 15.0, fill);
                    pen.word((0.0, 0.0), "PS", 15.0, mark);
                }
                Button::Touchpad => {
                    pen.fill(&rounded(-21.0, -13.0, 42.0, 26.0, [6.0; 4]), fill);
                    pen.disc((0.0, 0.0), 3.5, mark);
                    pen.ring((0.0, 0.0), 7.5, 1.8, mark);
                }
                Button::Mute => {
                    pen.fill(&rounded(-4.5, -14.0, 9.0, 17.0, [4.5; 4]), fill);
                    let cup: Vec<_> = (0..=12).map(|i| TAU / 24.0 * i as f32).map(|a| (8.5 * a.cos(), -1.0 + 8.5 * a.sin())).collect();
                    pen.line(&cup, false, 2.2, fill);
                    pen.line(&[(0.0, 7.5), (0.0, 13.0)], false, 2.2, fill);
                    pen.line(&[(-5.0, 13.5), (5.0, 13.5)], false, 2.2, fill);
                    pen.slash(13.0, fill);
                }
                Button::Together1 => pen.together("1", fill, mark),
                Button::Together2 => pen.together("2", fill, mark),
                Button::Together3 => pen.together("3", fill, mark),
                Button::Together4 => pen.together("4", fill, mark),
                _ => match stick_of(button).and_then(direction) {
                    Some((name, way)) => pen.push(name, way, fill, mark),
                    None => pen.movement(button, fill, mark),
                },
            }
        }
        Icon::Target(target) => match target {
            Target::A => pen.letter("A", rgb(0x3C, 0x9A, 0x2B), Color32::WHITE),
            Target::B => pen.letter("B", rgb(0xD2, 0x2F, 0x2F), Color32::WHITE),
            Target::X => pen.letter("X", rgb(0x1F, 0x6F, 0xD0), Color32::WHITE),
            Target::Y => pen.letter("Y", rgb(0xF5, 0xB8, 0x00), INK),
            Target::Lb => pen.bumper("LB", true, fill, mark),
            Target::Rb => pen.bumper("RB", false, fill, mark),
            Target::Lt => pen.trigger("LT", true, None, fill, mark),
            Target::Rt => pen.trigger("RT", false, None, fill, mark),
            Target::LeftStick => pen.stick("L3", fill, mark),
            Target::RightStick => pen.stick("R3", fill, mark),
            Target::DpadUp => pen.dpad(0.0, -1.0, fill),
            Target::DpadDown => pen.dpad(0.0, 1.0, fill),
            Target::DpadLeft => pen.dpad(-1.0, 0.0, fill),
            Target::DpadRight => pen.dpad(1.0, 0.0, fill),
            // As on the Xbox 360 controller, which is what games see.
            Target::Back | Target::Start => {
                pen.fill(&rounded(-19.0, -10.0, 38.0, 20.0, [10.0; 4]), fill);
                let way = if target == Target::Back { -1.0 } else { 1.0 };
                // Clockwise either way.
                let arrow = [(7.0 * way, 0.0), (-4.0 * way, 6.0 * way), (-4.0 * way, -6.0 * way)];
                pen.fill(&arrow, mark);
            }
            Target::Guide => {
                pen.disc((0.0, 0.0), 15.0, rgb(0x3C, 0x9A, 0x2B));
                pen.disc((0.0, 0.0), 12.0, rgb(0xE4, 0xE4, 0xE8));
                for side in [-1.0, 1.0] {
                    // Two arcs that touch in the middle, like the X on the real one.
                    let arc: Vec<_> = (-6..=6).map(|i| i as f32 / 6.0).map(|t| (side * (1.0 + 6.0 * t * t), 8.0 * t)).collect();
                    pen.line(&arc, false, 3.0, rgb(0x4A, 0x4A, 0x52));
                }
            }
            Target::MouseLeft => pen.mouse(true, fill),
            Target::MouseRight => pen.mouse(false, fill),
            Target::MouseMiddle => pen.wheel(0.0, fill),
            Target::WheelUp => pen.wheel(1.0, fill),
            Target::WheelDown => pen.wheel(-1.0, fill),
            Target::Screenshot => {
                pen.fill(&rounded(-6.0, -13.0, 12.0, 6.0, [3.0; 4]), fill);
                pen.fill(&rounded(-17.0, -9.0, 34.0, 23.0, [5.0; 4]), fill);
                pen.ring((0.0, 2.5), 6.0, 2.5, mark);
            }
            Target::SwitchWindow => {
                pen.line(&rounded(-17.0, -13.0, 23.0, 18.0, [3.0; 4]), true, 2.2, fill);
                pen.fill(&rounded(-7.0, -5.0, 24.0, 18.0, [3.0; 4]), fill);
            }
            Target::NextMode => {
                pen.fill(&rounded(-21.0, -10.0, 42.0, 20.0, [10.0; 4]), fill);
                pen.word((0.0, 0.0), "1 2 3", 13.0, mark);
            }
            Target::TurnOff => {
                let arc: Vec<_> = (0..=20).map(|i| TAU * (-0.15 + 0.8 * i as f32 / 20.0)).map(|a| (12.0 * a.cos(), 1.0 + 12.0 * a.sin())).collect();
                pen.line(&arc, false, 3.0, fill);
                pen.line(&[(0.0, -15.0), (0.0, 0.0)], false, 3.0, fill);
            }
            Target::Macro => {
                // Three presses, one after the other.
                for (i, x) in [-14.0, 0.0, 14.0].into_iter().enumerate() {
                    pen.disc((x, 0.0), 5.5, fill);
                    if i < 2 {
                        pen.line(&[(x + 5.0, 0.0), (x + 9.0, 0.0)], false, 2.5, fill);
                    }
                }
            }
            Target::Program => {
                // A window with something that starts.
                pen.line(&rounded(-17.0, -13.0, 34.0, 26.0, [4.0; 4]), true, 2.5, fill);
                pen.line(&[(-16.0, -7.0), (16.0, -7.0)], false, 2.5, fill);
                pen.fill(&[(-4.0, -4.0), (7.0, 2.5), (-4.0, 9.0)], fill);
            }
            Target::LsUp | Target::LsDown | Target::LsLeft | Target::LsRight | Target::RsUp | Target::RsDown | Target::RsLeft | Target::RsRight => {
                if let Some((name, way)) = direction(target) {
                    pen.push(name, way, fill, mark);
                }
            }
            Target::None => {
                pen.ring((0.0, 0.0), 12.0, 3.0, fill);
                pen.slash(8.0, fill);
            }
            Target::Battery => {
                pen.line(&rounded(-17.0, -9.0, 31.0, 18.0, [4.0; 4]), true, 2.5, fill);
                pen.fill(&rounded(15.0, -4.0, 4.0, 8.0, [1.0; 4]), fill);
                pen.fill(&rounded(-13.0, -5.0, 16.0, 10.0, [1.5; 4]), fill);
            }
            Target::MouseBack | Target::MouseForward => {
                pen.line(&rounded(-10.0, -15.0, 20.0, 30.0, [10.0; 4]), true, 2.0, fill);
                pen.word((0.0, 0.0), if target == Target::MouseBack { "4" } else { "5" }, 17.0, fill);
            }
            Target::MoveUp | Target::MoveDown | Target::MoveLeft | Target::MoveRight => {
                let way = match target {
                    Target::MoveUp => (0.0, -1.0),
                    Target::MoveDown => (0.0, 1.0),
                    Target::MoveLeft => (-1.0, 0.0),
                    _ => (1.0, 0.0),
                };
                pen.line(&rounded(-10.0, -15.0, 20.0, 30.0, [10.0; 4]), true, 2.0, fill);
                pen.point((1.0 * way.0, 1.0 * way.1), way, 6.0, fill);
            }
            Target::Key(code) if keys::is_media(code) => pen.media(code, fill),
            Target::Key(code) => {
                let w = key_width(code);
                pen.fill(&rounded(-w / 2.0, -15.0, w, 30.0, [6.0; 4]), fill);
                pen.line(&rounded(-w / 2.0 + 3.0, -13.0, w - 6.0, 23.0, [4.0; 4]), true, 1.2, mark);
                pen.word((0.0, -1.5), keys::name(code).unwrap_or(""), 14.0, mark);
            }
        },
        Icon::Letter(letter) => pen.letter(letter, fill, mark),
        Icon::Keyboard => {
            pen.line(&rounded(-20.0, -12.0, 40.0, 24.0, [5.0; 4]), true, 2.2, fill);
            for x in [-13.0, -6.5, 0.0, 6.5, 13.0] {
                pen.disc((x, -5.0), 1.7, fill);
                pen.disc((x, 0.5), 1.7, fill);
            }
            pen.line(&[(-8.0, 6.5), (8.0, 6.5)], false, 2.5, fill);
        }
    }
}

/// From the button to what it does, the way the language is read.
pub fn arrow(p: &Painter, center: Pos2, color: Color32) {
    let way = if arabic() { 1.0 } else { -1.0 };
    let at = |x: f32, y: f32| pos2(center.x + x * way, center.y + y);
    p.line_segment([at(-9.0, 0.0), at(9.0, 0.0)], Stroke::new(2.5, color));
    p.add(PathShape::line(vec![at(-3.0, -6.0), at(-9.0, 0.0), at(-3.0, 6.0)], Stroke::new(2.5, color)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_exact_at_the_ends_and_never_goes_back() {
        assert_eq!([0, 1, 2, 128, 254, 255].map(percent), [0, 1, 1, 50, 99, 100]);
        assert!((1..=255).all(|v| percent(v) >= percent(v - 1)));
    }

    /// The share of a trigger's height that is filled is the share it is pulled.
    #[test]
    fn a_trigger_fills_exactly_as_far_as_it_is_pulled() {
        let shape = rounded(0.0, 0.0, 34.0, 30.0, [15.0, 8.0, 5.0, 5.0]);
        for pull in 1..=255u8 {
            let share = f32::from(pull) / 255.0;
            let filled = below(&shape, 30.0 - 30.0 * share);
            let top = filled.iter().map(|p| p.1).fold(f32::MAX, f32::min);
            assert!(((30.0 - top) / 30.0 - share).abs() < 0.001, "{pull}: {top}");
        }
        assert!(below(&shape, 30.1).is_empty());
    }
}
