//! Draws a controller with its live input, and knows where its buttons are.

use eframe::egui::epaint::{CubicBezierShape, Mesh, PathShape};
use crate::icon::percent;
use crate::kit::{text, INK};
use eframe::egui::{pos2, vec2, Align2, Color32, Painter, Pos2, Rect, Stroke};
use padbridge::report::{Button, Model, State};
use padbridge::tilt::Turn;
use std::f32::consts::TAU;
use std::sync::OnceLock;

mod form;
pub mod solid;

/// Everything here is in these units, with the origin at the top left of the shoulder buttons.
pub const WIDTH: f32 = 640.0;
pub const HEIGHT: f32 = 376.0;

type Point = (f32, f32);

const WHITE: Color32 = Color32::WHITE;

/// The outline of a button, which is also exactly what can be clicked.
#[derive(Copy, Clone)]
enum Shape {
    Round(f32, f32, f32),
    /// Left, top, width, height, corner radius.
    Box(f32, f32, f32, f32, f32),
    /// An arm of the d-pad, by the direction it points.
    Arm(f32, f32),
}

/// The part of a convex shape that is below this height.
pub fn below(points: &[Point], y: f32) -> Vec<Point> {
    let mut kept = Vec::new();
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if a.1 >= y {
            kept.push(a);
        }
        if (a.1 >= y) != (b.1 >= y) {
            kept.push((a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1), y));
        }
    }
    kept
}

/// Triangle, circle, cross, square, and all other marks, on a dark button.
pub const MARKS: [Color32; 5] = [
    Color32::from_rgb(0x4C, 0xC9, 0xA4),
    Color32::from_rgb(0xF0, 0x70, 0x7D),
    Color32::from_rgb(0x86, 0xB1, 0xF2),
    Color32::from_rgb(0xE0, 0x95, 0xCB),
    Color32::from_rgb(0xB4, 0xB4, 0xBC),
];

const DPAD: Point = (150.0, 150.0);

impl Shape {
    /// The corners, clockwise, `grow` units further out.
    fn outline(self, grow: f32) -> Vec<Point> {
        match self {
            Shape::Round(x, y, r) => (0..40).map(|i| TAU * i as f32 / 40.0).map(|a| (x + (r + grow) * a.cos(), y + (r + grow) * a.sin())).collect(),
            Shape::Box(x, y, w, h, round) => {
                let round = round.min(h / 2.0);
                let corners = [(x + w - round, y + h - round), (x + round, y + h - round), (x + round, y + round), (x + w - round, y + round)];
                let arc = |(quarter, (cx, cy)): (usize, Point)| {
                    (0..=6).map(move |i| TAU / 4.0 * (quarter as f32 + i as f32 / 6.0)).map(move |a| (cx + (round + grow) * a.cos(), cy + (round + grow) * a.sin()))
                };
                corners.into_iter().enumerate().flat_map(arc).collect()
            }
            Shape::Arm(dx, dy) => {
                let g = grow;
                // Along the arm and across it, for the one pointing right; the others are turned.
                let points = [(6.0 - g * 1.4, 0.0), (21.0 - g * 0.4, -16.0 - g), (47.0 + g, -16.0 - g), (51.0 + g, -12.0 - g), (51.0 + g, 12.0 + g), (47.0 + g, 16.0 + g), (21.0 - g * 0.4, 16.0 + g)];
                points.map(|(along, across)| (DPAD.0 + dx * along - dy * across, DPAD.1 + dy * along + dx * across)).to_vec()
            }
        }
    }
}

const BUTTONS: &[(Button, Shape)] = &[
    (Button::L2, Shape::Box(122.0, 0.0, 80.0, 38.0, 15.0)),
    (Button::R2, Shape::Box(438.0, 0.0, 80.0, 38.0, 15.0)),
    (Button::L1, Shape::Box(114.0, 42.0, 96.0, 20.0, 9.0)),
    (Button::R1, Shape::Box(430.0, 42.0, 96.0, 20.0, 9.0)),
    (Button::Share, Shape::Box(203.0, 84.0, 14.0, 30.0, 7.0)),
    (Button::Options, Shape::Box(423.0, 84.0, 14.0, 30.0, 7.0)),
    (Button::Up, Shape::Arm(0.0, -1.0)),
    (Button::Down, Shape::Arm(0.0, 1.0)),
    (Button::Left, Shape::Arm(-1.0, 0.0)),
    (Button::Right, Shape::Arm(1.0, 0.0)),
    (Button::Triangle, Shape::Round(490.0, 109.0, 20.0)),
    (Button::Circle, Shape::Round(531.0, 150.0, 20.0)),
    (Button::Cross, Shape::Round(490.0, 191.0, 20.0)),
    (Button::Square, Shape::Round(449.0, 150.0, 20.0)),
    (Button::L3, Shape::Round(242.0, 226.0, 37.0)),
    (Button::R3, Shape::Round(398.0, 226.0, 37.0)),
    (Button::Ps, Shape::Round(320.0, 212.0, 14.0)),
    (Button::Mute, Shape::Box(306.0, 240.0, 28.0, 10.0, 5.0)),
    (Button::Touchpad, Shape::Box(230.0, 74.0, 180.0, 96.0, 14.0)),
];

fn buttons(model: Model) -> impl Iterator<Item = (Button, Shape)> {
    BUTTONS.iter().copied().filter(move |(b, _)| *b != Button::Mute || model == Model::DualSense)
}

/// The right half of the body as curves, from the top middle to the bottom middle.
const PS4_BODY: &[[Point; 4]] = &[
    [(320.0, 60.0), (345.0, 60.0), (370.0, 60.0), (396.0, 60.0)],
    [(396.0, 60.0), (420.0, 58.0), (450.0, 54.0), (482.0, 64.0)],
    [(482.0, 64.0), (528.0, 78.0), (554.0, 124.0), (576.0, 202.0)],
    [(576.0, 202.0), (595.0, 270.0), (604.0, 330.0), (575.0, 356.0)],
    [(575.0, 356.0), (547.0, 378.0), (510.0, 356.0), (490.0, 318.0)],
    [(490.0, 318.0), (474.0, 288.0), (462.0, 274.0), (432.0, 274.0)],
];
const PS5_BODY: &[[Point; 4]] = &[
    [(320.0, 58.0), (350.0, 58.0), (380.0, 58.0), (408.0, 58.0)],
    [(408.0, 58.0), (440.0, 52.0), (476.0, 52.0), (504.0, 68.0)],
    [(504.0, 68.0), (552.0, 98.0), (576.0, 170.0), (594.0, 244.0)],
    [(594.0, 244.0), (608.0, 304.0), (606.0, 354.0), (574.0, 364.0)],
    [(574.0, 364.0), (540.0, 374.0), (520.0, 340.0), (496.0, 306.0)],
    [(496.0, 306.0), (478.0, 282.0), (456.0, 278.0), (420.0, 278.0)],
];
/// The dark middle of the PS5 controller.
const PS5_MIDDLE: &[[Point; 4]] = &[
    [(320.0, 180.0), (350.0, 180.0), (380.0, 180.0), (408.0, 180.0)],
    [(408.0, 180.0), (440.0, 180.0), (450.0, 215.0), (446.0, 240.0)],
    [(446.0, 240.0), (442.0, 262.0), (430.0, 276.0), (416.0, 276.0)],
];

fn body(half: &[[Point; 4]]) -> Vec<Point> {
    let mut right = Vec::new();
    for points in half {
        let points = points.map(|(x, y)| pos2(x, y));
        let curve = CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::NONE);
        right.extend((0..16).map(|i| curve.sample(i as f32 / 16.0)).map(|p| (p.x, p.y)));
    }
    right.extend(half.last().map(|curve| curve[3]));
    let left: Vec<_> = right.iter().skip(1).rev().map(|(x, y)| (WIDTH - x, *y)).collect();
    right.extend(left);
    right
}

struct Colors {
    body: Color32,
    edge: Color32,
    button: Color32,
    shoulder: Color32,
    touchpad: Color32,
    ring: Color32,
    cap: Color32,
    /// As in `MARKS`.
    marks: [Color32; 5],
}

fn colors(model: Model) -> Colors {
    let rgb = Color32::from_rgb;
    match model {
        Model::DualShock4 | Model::SwitchPro => Colors {
            body: rgb(0x2F, 0x2F, 0x34),
            edge: rgb(0x1C, 0x1C, 0x20),
            button: rgb(0x17, 0x17, 0x1A),
            shoulder: rgb(0x3C, 0x3C, 0x42),
            touchpad: rgb(0x3A, 0x3A, 0x40),
            ring: rgb(0x17, 0x17, 0x1A),
            cap: rgb(0x46, 0x46, 0x4D),
            marks: MARKS,
        },
        Model::DualSense => Colors {
            body: rgb(0xF6, 0xF6, 0xF8),
            edge: rgb(0xBF, 0xBF, 0xC7),
            button: rgb(0xDF, 0xDF, 0xE4),
            shoulder: rgb(0xD0, 0xD0, 0xD7),
            touchpad: rgb(0xFF, 0xFF, 0xFF),
            ring: rgb(0x33, 0x33, 0x38),
            cap: rgb(0x54, 0x54, 0x5B),
            marks: [rgb(0x5C, 0x5C, 0x64); 5],
        },
    }
}

/// What a turned picture turns around, and how far away the eye is.
const MIDDLE: Point = (320.0, 180.0);
const EYE: f32 = 1100.0;

/// Where the picture goes: `rect` is as wide as the picture, which starts at its top.
#[derive(Copy, Clone)]
pub struct Place {
    pub origin: Pos2,
    pub scale: f32,
    /// How the controller is held, if the picture is to show that.
    pub turn: Option<Turn>,
}

impl Place {
    pub fn new(top_left: Pos2, width: f32) -> Place {
        Place { origin: top_left, scale: width / WIDTH, turn: None }
    }

    pub fn size(self) -> eframe::egui::Vec2 {
        vec2(WIDTH, HEIGHT) * self.scale
    }

    fn at(self, (x, y): Point) -> Pos2 {
        let Some([right, _, near]) = self.turn else { return self.origin + vec2(x, y) * self.scale };
        // Seen from above: what comes closer gets bigger.
        let (dx, dy) = (x - MIDDLE.0, y - MIDDLE.1);
        let [x, up, y] = [0, 1, 2].map(|i| right[i] * dx + near[i] * dy);
        let size = EYE / (EYE - up);
        self.origin + vec2(MIDDLE.0 + x * size, MIDDLE.1 + y * size) * self.scale
    }

    /// The button under the pointer. A little more than the button itself, for small ones.
    pub fn button_at(self, model: Model, pointer: Pos2) -> Option<Button> {
        let p = (pointer - self.origin) / self.scale;
        let inside = |shape: Shape| {
            let points = shape.outline(4.0);
            (0..points.len()).all(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                (b.0 - a.0) * (p.y - a.1) - (b.1 - a.1) * (p.x - a.0) >= 0.0
            })
        };
        buttons(model).find(|(_, shape)| inside(*shape)).map(|(b, _)| b)
    }

    #[cfg(test)]
    pub fn center(self, button: Button) -> Pos2 {
        let shape = BUTTONS.iter().find(|(b, _)| *b == button).unwrap().1.outline(0.0);
        let n = shape.len() as f32;
        self.at((shape.iter().map(|p| p.0).sum::<f32>() / n, shape.iter().map(|p| p.1).sum::<f32>() / n))
    }
}

/// A part of the body, worked out once because it is drawn many times a second.
struct Part {
    outline: Vec<Point>,
    /// Vertical lines from edge to edge: x, top and bottom. egui can only fill convex shapes,
    /// so the space between these is filled instead. No vertical line leaves and enters again.
    strips: Vec<(f32, f32, f32)>,
}

impl Part {
    fn new(half: &[[Point; 4]]) -> Part {
        let outline = body(half);
        let crossings = |x: f32| {
            let mut range: Option<Point> = None;
            for (i, a) in outline.iter().enumerate() {
                let b = outline[(i + 1) % outline.len()];
                if (a.0 <= x) != (b.0 <= x) {
                    let y = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
                    range = Some(range.map_or((y, y), |(top, bottom)| (top.min(y), bottom.max(y))));
                }
            }
            range
        };
        let strips = (0..=WIDTH as i32).map(|step| step as f32);
        let strips = strips.filter_map(|x| crossings(x).map(|(top, bottom)| (x, top, bottom))).collect();
        Part { outline, strips }
    }

    fn fill(&self, p: &Painter, place: Place, color: Color32) {
        let mut mesh = Mesh::default();
        for &(x, top, bottom) in &self.strips {
            let n = mesh.vertices.len() as u32;
            mesh.colored_vertex(place.at((x, top)), color);
            mesh.colored_vertex(place.at((x, bottom)), color);
            if n >= 2 {
                mesh.add_triangle(n - 2, n - 1, n);
                mesh.add_triangle(n - 1, n, n + 1);
            }
        }
        p.add(mesh);
    }
}

/// The PS4 body, the PS5 body and its dark middle.
fn parts() -> &'static [Part; 3] {
    static PARTS: OnceLock<[Part; 3]> = OnceLock::new();
    PARTS.get_or_init(|| [Part::new(PS4_BODY), Part::new(PS5_BODY), Part::new(PS5_MIDDLE)])
}

/// What to draw besides the controller itself.
pub struct Look<'a> {
    pub model: Model,
    /// Without input everything is pale.
    pub input: Option<&'a State>,
    pub light: Color32,
    pub rays: bool,
    pub picked: Option<Button>,
    pub hovered: Option<Button>,
}

pub fn draw(p: &Painter, place: Place, look: &Look) {
    let c = colors(look.model);
    let input = look.input;
    let tone = |color: Color32| {
        if input.is_some() { color } else { Color32::from_rgb(color.r() / 5 + 200, color.g() / 5 + 200, color.b() / 5 + 200) }
    };
    let light = tone(look.light);
    let pressed = |b: Button| input.is_some_and(|s| s.buttons.contains(b));
    let points = |shape: Shape, grow: f32| -> Vec<Pos2> { shape.outline(grow).into_iter().map(|at| place.at(at)).collect() };
    let shape = |s: Shape, color: Color32| p.add(PathShape::convex_polygon(points(s, 0.0), color, Stroke::NONE));
    let line = |at: &[Point], closed: bool, width: f32, color| {
        let at = at.iter().map(|at| place.at(*at)).collect();
        let stroke = Stroke::new(width * place.scale, color);
        p.add(if closed { PathShape::closed_line(at, stroke) } else { PathShape::line(at, stroke) });
    };
    let mark = |b: Button, own: Color32| if pressed(b) { WHITE } else { tone(own) };

    if look.rays && input.is_some() {
        for (from, to) in [((186.0, -14.0), (166.0, -46.0)), ((272.0, -16.0), (262.0, -52.0)), ((368.0, -16.0), (378.0, -52.0)), ((454.0, -14.0), (474.0, -46.0))] {
            line(&[from, to], false, 7.0, light);
            for end in [from, to] {
                p.circle_filled(place.at(end), 3.5 * place.scale, light);
            }
        }
    }

    // The shoulder buttons are behind the body.
    for &(button, s) in &BUTTONS[..4] {
        shape(s, if pressed(button) && !matches!(button, Button::L2 | Button::R2) { light } else { tone(c.shoulder) });
        let pull = match button {
            Button::L2 => input.map_or(0, |s| s.l2),
            Button::R2 => input.map_or(0, |s| s.r2),
            _ => 0,
        };
        if let (1.., Shape::Box(x, y, w, h, _)) = (pull, s) {
            // Fills up from below, exactly as far as it is pulled, with the number on it.
            let level = y + h * (1.0 - f32::from(pull) / 255.0);
            let filled = below(&s.outline(0.0), level).into_iter().map(|at| place.at(at)).collect();
            p.add(PathShape::convex_polygon(filled, light, Stroke::NONE));
            let size = 25.0 * place.scale;
            if size > 12.0 {
                let on_top = Rect::from_min_max(place.at((x, level)), place.at((x + w, y + h)));
                let empty = if look.model == Model::DualSense { INK } else { WHITE };
                for (p, color) in [(p.clone(), empty), (p.with_clip_rect(on_top.intersect(p.clip_rect())), WHITE)] {
                    let word = format!("{}%", percent(pull));
                    text(&p, place.at((x + w / 2.0, y + h / 2.0)), Align2::CENTER_CENTER, &word, size, true, color);
                }
            }
        }
    }

    let [ps4, ps5, middle] = parts();
    let part = if look.model == Model::DualSense { ps5 } else { ps4 };
    part.fill(p, place, tone(c.body));
    line(&part.outline, true, 3.0, tone(c.edge));

    for (button, s) in buttons(look.model).skip(4) {
        let color = match button {
            _ if pressed(button) => light,
            Button::Touchpad => tone(c.touchpad),
            // Drawn below, with the parts that move or lie under them.
            Button::L3 | Button::R3 | Button::Ps | Button::Mute => continue,
            _ => tone(c.button),
        };
        shape(s, color);
    }
    line(&Shape::Box(230.0, 74.0, 180.0, 96.0, 14.0).outline(0.0), true, 2.5, tone(c.edge));
    match look.model {
        Model::SwitchPro => {}
        Model::DualShock4 => _ = shape(Shape::Box(262.0, 80.0, 116.0, 7.0, 3.5), light),
        Model::DualSense => {
            for x in [221.0, 414.0] {
                shape(Shape::Box(x, 78.0, 5.0, 88.0, 2.5), light);
            }
            let dark = tone(Color32::from_rgb(0x22, 0x22, 0x26));
            middle.fill(p, place, dark);
            line(&middle.outline, true, 3.0, dark);
        }
    }
    for finger in input.and_then(|s| s.touch).into_iter().flatten().flatten() {
        let at = (238.0 + f32::from(finger.x) / 1920.0 * 164.0, 94.0 + f32::from(finger.y) / 1080.0 * 68.0);
        p.circle_filled(place.at(at), 8.0 * place.scale, light);
    }

    // What is printed above Share and Options.
    let ink = tone(c.marks[4]);
    for (from, to) in [((210.0, 79.0), (210.0, 70.0)), ((204.0, 80.0), (199.0, 73.0)), ((216.0, 80.0), (221.0, 73.0))] {
        line(&[from, to], false, 2.2, ink);
    }
    for y in [70.0, 74.5, 79.0] {
        line(&[(423.0, y), (437.0, y)], false, 2.0, ink);
    }

    for (b, dx, dy) in [(Button::Up, 0.0, -1.0), (Button::Down, 0.0, 1.0), (Button::Left, -1.0, 0.0), (Button::Right, 1.0, 0.0)] {
        let at = |along: f32, across: f32| place.at((DPAD.0 + dx * along - dy * across, DPAD.1 + dy * along + dx * across));
        p.add(PathShape::convex_polygon(vec![at(42.0, 0.0), at(32.0, 7.0), at(32.0, -7.0)], mark(b, c.marks[4]), Stroke::NONE));
    }

    if look.model == Model::SwitchPro {
        for (b, letter, x, y) in [(Button::Triangle, "X", 490.0, 109.0), (Button::Circle, "A", 531.0, 150.0), (Button::Cross, "B", 490.0, 191.0), (Button::Square, "Y", 449.0, 150.0)] {
            text(p, place.at((x, y)), Align2::CENTER_CENTER, letter, 24.0 * place.scale, true, mark(b, WHITE));
        }
    } else {
        let (x, y) = (490.0, 108.0);
        line(&[(x, y - 9.5), (x + 9.5, y + 6.5), (x - 9.5, y + 6.5)], true, 3.0, mark(Button::Triangle, c.marks[0]));
        p.circle_stroke(place.at((531.0, 150.0)), 8.5 * place.scale, Stroke::new(3.0 * place.scale, mark(Button::Circle, c.marks[1])));
        for (from, to) in [((483.0, 184.0), (497.0, 198.0)), ((497.0, 184.0), (483.0, 198.0))] {
            line(&[from, to], false, 3.0, mark(Button::Cross, c.marks[2]));
        }
        line(&[(441.5, 142.5), (456.5, 142.5), (456.5, 157.5), (441.5, 157.5)], true, 3.0, mark(Button::Square, c.marks[3]));
    }

    let sticks = input.map_or([(128, 128); 2], |s| [(s.left_x, s.left_y), (s.right_x, s.right_y)]);
    for ((x, b), (dx, dy)) in [(242.0, Button::L3), (398.0, Button::R3)].into_iter().zip(sticks) {
        p.circle_filled(place.at((x, 226.0)), 37.0 * place.scale, tone(c.ring));
        let lean = |v: u8| (f32::from(v) - 128.0) / 128.0 * 11.0;
        let moved = lean(dx).hypot(lean(dy)) > 1.0;
        let at = place.at((x + lean(dx), 226.0 + lean(dy)));
        p.circle_filled(at, 26.0 * place.scale, if pressed(b) { light } else { tone(c.cap) });
        if moved && !pressed(b) {
            p.circle_stroke(at, 25.0 * place.scale, Stroke::new(3.0 * place.scale, light));
        }
    }
    let small = if look.model == Model::DualSense { c.cap } else { c.marks[4] };
    shape(Shape::Round(320.0, 212.0, 14.0), if pressed(Button::Ps) { light } else { tone(small) });
    if look.model == Model::DualSense {
        shape(Shape::Box(306.0, 240.0, 28.0, 10.0, 5.0), if pressed(Button::Mute) { light } else { tone(c.cap) });
    }

    for (which, width, color) in [(look.hovered, 3.0, Color32::from_gray(0x8E)), (look.picked, 4.5, look.light)] {
        let Some((_, s)) = buttons(look.model).find(|(b, _)| Some(*b) == which) else { continue };
        // White on both sides, so that it is visible on any controller.
        p.add(PathShape::closed_line(points(s, 4.0), Stroke::new((width + 5.0) * place.scale, WHITE)));
        p.add(PathShape::closed_line(points(s, 4.0), Stroke::new(width * place.scale, color)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_picture_shows_what_is_closer_bigger() {
        let mut place = Place::new(pos2(0.0, 0.0), WIDTH);
        let wide = |place: Place, y: f32| place.at((500.0, y)).x - place.at((140.0, y)).x;
        let turn = |moves: &[(usize, f32)]| Some(padbridge::tilt::sample(moves).0.turn());
        place.turn = turn(&[]);
        assert!((place.at((500.0, 300.0)) - pos2(500.0, 300.0)).length() < 0.5);
        place.turn = turn(&[(0, 40.0)]);
        assert!(wide(place, 60.0) > wide(place, 300.0) + 20.0, "the upper edge came up");
        place.turn = turn(&[(1, 40.0)]);
        assert!(place.at((500.0, 180.0)).y < 80.0, "turned to the left, the right side is further up");
        place.turn = turn(&[(2, 40.0)]);
        let far = |x: f32| (place.at((x, 180.0)).x - MIDDLE.0).abs();
        assert!(far(500.0) > far(140.0) + 20.0, "the right side came up");
    }

    #[test]
    fn every_button_is_found_at_its_center_and_not_next_to_it() {
        let place = Place::new(pos2(10.0, 20.0), 520.0);
        for &button in Button::REAL {
            let model = Model::DualSense;
            assert_eq!(place.button_at(model, place.center(button)), Some(button));
        }
        assert_eq!(place.button_at(Model::DualShock4, place.center(Button::Mute)), None);
        // Between the face buttons, and in the middle of the d-pad.
        for at in [(490.0, 150.0), DPAD, (320.0, 340.0), (511.0, 125.0)] {
            let found = place.button_at(Model::DualShock4, place.at(at));
            assert!(found.is_none(), "{at:?} {found:?}");
        }
    }
}
