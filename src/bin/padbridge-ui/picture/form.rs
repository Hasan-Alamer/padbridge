//! The controller as a body that can be seen from all sides, made of triangles. It is worked out
//! from the same shapes as the flat picture: x to the right, y towards the player, z out of the
//! face.

use super::{body, buttons, colors, Point, Shape, DPAD, PS4_BODY, PS5_BODY, PS5_MIDDLE, WHITE};
use eframe::egui::Color32;
use padbridge::report::{Button, Model};
use std::f32::consts::TAU;

type Vector = [f32; 3];

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Paint {
    Plain(Color32),
    /// Lights up while the button is pressed, or as far as it is pulled.
    Button(Button, Color32),
    /// Always lit.
    Light,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Moves {
    No,
    /// Goes in while it is pressed.
    Press(Button),
    /// Turns around the point under it, as the left or the right stick does.
    Lean(Button, Vector),
    /// Follows this finger on the touchpad.
    Finger(usize),
}

pub struct Part {
    /// Which of the corners in `Form::order` belong to it.
    pub from: usize,
    pub count: usize,
    pub paint: Paint,
    pub moves: Moves,
}

#[derive(Default)]
pub struct Form {
    /// Where a corner is and where its surface faces to.
    pub corners: Vec<[f32; 6]>,
    pub order: Vec<u32>,
    pub parts: Vec<Part>,
}

/// How thick the body is in front of its rim and behind it, and how round it gets there.
const FRONT: Point = (27.0, 32.0);
const BACK: Point = (50.0, 48.0);
const CELL: f32 = 3.0;

/// How far the body is bent away from the player: at the grips and a little at the sides.
fn bend(x: f32, y: f32) -> f32 {
    let down = ((y - 200.0) / 165.0).clamp(0.0, 1.0);
    let out = ((x - 320.0).abs() / 260.0).min(1.2);
    -46.0 * down * down * (1.5 - 0.5 * down) - 14.0 * out * out * out
}

/// A quarter of a circle: 0 at the rim, 1 from `size` on. With its slope as an angle's cosine.
fn round(depth: f32, size: f32) -> (f32, f32) {
    let u = 1.0 - (depth / size).clamp(0.0, 1.0);
    ((1.0 - u * u).sqrt(), u)
}

/// How far points are inside of an outline.
struct Field {
    wide: usize,
    high: usize,
    depth: Vec<f32>,
}

impl Field {
    fn new(outline: &[Point]) -> Field {
        let (wide, high) = (220, 136);
        let mut depth = Vec::with_capacity(wide * high);
        for i in 0..wide * high {
            let (x, y) = ((i % wide) as f32 * CELL - 9.0, (i / wide) as f32 * CELL - 9.0);
            let (mut nearest, mut inside) = (f32::MAX, false);
            for (n, a) in outline.iter().enumerate() {
                let b = outline[(n + 1) % outline.len()];
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let along = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
                nearest = nearest.min((x - a.0 - along * dx).hypot(y - a.1 - along * dy));
                if (a.1 <= y) != (b.1 <= y) && x < a.0 + dx * (y - a.1) / dy {
                    inside = !inside;
                }
            }
            depth.push(if inside { nearest } else { -nearest });
        }
        // Without the ridge where both sides are equally far away.
        for _ in 0..6 {
            let old = depth.clone();
            for y in 1..high - 1 {
                for x in 1..wide - 1 {
                    let i = y * wide + x;
                    if old[i] > 9.0 {
                        depth[i] = (old[i] * 4.0 + old[i - 1] + old[i + 1] + old[i - wide] + old[i + wide]) / 8.0;
                    }
                }
            }
        }
        Field { wide, high, depth }
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let (x, y) = (((x + 9.0) / CELL).clamp(0.0, self.wide as f32 - 1.01), ((y + 9.0) / CELL).clamp(0.0, self.high as f32 - 1.01));
        let (i, fx, fy) = (y as usize * self.wide + x as usize, x.fract(), y.fract());
        let row = |i: usize| self.depth[i] * (1.0 - fx) + self.depth[i + 1] * fx;
        row(i) * (1.0 - fy) + row(i + self.wide) * fy
    }

    /// The direction in which it gets deeper.
    fn inwards(&self, x: f32, y: f32) -> Point {
        let (dx, dy) = (self.at(x + CELL, y) - self.at(x - CELL, y), self.at(x, y + CELL) - self.at(x, y - CELL));
        let length = dx.hypot(dy);
        if length < 1e-3 { (0.0, 0.0) } else { (dx / length, dy / length) }
    }
}

fn slope(x: f32, y: f32) -> Point {
    ((bend(x + 1.0, y) - bend(x - 1.0, y)) / 2.0, (bend(x, y + 1.0) - bend(x, y - 1.0)) / 2.0)
}

impl Form {
    pub fn new(model: Model) -> Form {
        let c = colors(model);
        let mut form = Form::default();
        let ps5 = model == Model::DualSense;
        let field = Field::new(&body(if ps5 { PS5_BODY } else { PS4_BODY }));
        form.part(Paint::Plain(c.body), Moves::No, |f| {
            f.skin(&field, 0.0, FRONT);
            f.skin(&field, 0.0, (-BACK.0, BACK.1));
        });
        let face = |x: f32, y: f32| bend(x, y) + FRONT.0 * round(field.at(x, y), FRONT.1).0;
        if ps5 {
            let middle = Field::new(&body(PS5_MIDDLE));
            form.part(Paint::Plain(Color32::from_rgb(0x22, 0x22, 0x26)), Moves::No, |f| f.skin(&middle, FRONT.0 - 0.5, (2.5, 3.0)));
        }

        // The shoulder buttons: above each other at the far edge.
        for (left, upper, lower) in [(true, Button::L1, Button::L2), (false, Button::R1, Button::R2)] {
            let x = |x: f32, w: f32| if left { x } else { 640.0 - x - w };
            let shape = Shape::Box(x(118.0, 88.0), 42.0, 88.0, 44.0, 14.0);
            form.part(Paint::Button(upper, c.shoulder), Moves::Press(upper), |f| f.block(|g| shape.outline(g), (-14.0, 9.0), 6.0, true));
            let shape = Shape::Box(x(124.0, 78.0), 20.0, 78.0, 66.0, 24.0);
            form.part(Paint::Button(lower, c.shoulder), Moves::Press(lower), |f| f.block(|g| shape.outline(g), (-46.0, -18.0), 10.0, true));
        }
        // The light at the far edge, which shines away from the player.
        if model == Model::DualShock4 {
            form.part(Paint::Light, Moves::No, |f| f.block(|g| Shape::Box(268.0, 55.0, 104.0, 16.0, 5.0).outline(g), (-20.0, -6.0), 3.0, true));
        }

        for (button, shape) in buttons(model).skip(4) {
            let (x, y) = match shape {
                Shape::Round(x, y, _) => (x, y),
                Shape::Box(x, y, w, h, _) => (x + w / 2.0, y + h / 2.0),
                Shape::Arm(dx, dy) => (DPAD.0 + dx * 28.0, DPAD.1 + dy * 28.0),
            };
            let z = face(x, y);
            let outline = |g: f32| shape.outline(g);
            match button {
                Button::L3 | Button::R3 => {
                    form.part(Paint::Plain(c.ring), Moves::No, |f| f.turned(&outline, &[(4.0, z - 16.0), (4.0, z + 1.0), (2.0, z + 3.5), (-1.0, z + 4.0), (-5.0, z + 2.0), (-10.0, z - 3.0)], true));
                    let cap = Shape::Round(x, y, 26.0);
                    let edge = [(-13.0, z - 4.0), (-13.0, z + 14.0), (-3.0, z + 17.0), (-0.6, z + 19.0), (0.0, z + 21.5), (-0.6, z + 24.0), (-2.5, z + 25.6), (-5.0, z + 26.0), (-7.5, z + 25.0), (-12.0, z + 22.6), (-18.0, z + 21.4), (-24.0, z + 21.0)];
                    form.part(Paint::Button(button, c.cap), Moves::Lean(button, [x, y, z - 14.0]), |f| f.turned(&|g| cap.outline(g), &edge, true));
                }
                Button::Touchpad => {
                    form.part(Paint::Button(button, c.touchpad), Moves::Press(button), |f| f.block(outline, (z - 12.0, z + 3.0), 2.5, false));
                    let strips: &[(f32, f32, f32, f32)] = match model {
                        Model::DualShock4 => &[(264.0, 80.0, 112.0, 6.0)],
                        Model::DualSense => &[(222.0, 82.0, 5.0, 80.0), (413.0, 82.0, 5.0, 80.0)],
                        Model::SwitchPro => &[],
                    };
                    for &(x, y, w, h) in strips {
                        let z = if ps5 { face(x, y + h / 2.0) } else { z + 3.0 };
                        form.part(Paint::Light, Moves::No, |f| f.block(|g| Shape::Box(x, y, w, h, 3.0).outline(g), (z - 4.0, z + 1.0), 0.8, false));
                    }
                    for i in 0..2 {
                        form.part(Paint::Light, Moves::Finger(i), |f| f.block(|g| Shape::Round(0.0, 0.0, 8.0).outline(g), (z + 2.0, z + 5.0), 1.5, false));
                    }
                }
                Button::Up | Button::Down | Button::Left | Button::Right => {
                    form.part(Paint::Button(button, c.button), Moves::Press(button), |f| f.block(outline, (z - 12.0, z + 8.0), 2.5, false));
                    let Shape::Arm(dx, dy) = shape else { continue };
                    let at = |along: f32, across: f32| (DPAD.0 + dx * along - dy * across, DPAD.1 + dy * along + dx * across);
                    form.part(Paint::Plain(c.marks[4]), Moves::Press(button), |f| f.flat(&[at(43.0, 0.0), at(33.0, 7.0), at(33.0, -7.0)], z + 8.4));
                }
                Button::Triangle | Button::Circle | Button::Cross | Button::Square => {
                    form.part(Paint::Button(button, c.button), Moves::Press(button), |f| f.block(outline, (z - 14.0, z + 9.0), 3.5, false));
                    let color = |i: usize| Paint::Plain(if model == Model::SwitchPro { WHITE } else { c.marks[i] });
                    let which = [Button::Triangle, Button::Circle, Button::Cross, Button::Square].iter().position(|b| *b == button).unwrap_or(0);
                    form.part(color(which), Moves::Press(button), |f| {
                        for (line, closed) in marks(model, button) {
                            let line: Vec<_> = line.into_iter().map(|(dx, dy)| (x + dx, y + dy)).collect();
                            f.line(&line, closed, 3.4, z + 9.4);
                        }
                    });
                }
                Button::Ps => form.part(Paint::Button(button, if ps5 { c.cap } else { c.marks[4] }), Moves::Press(button), |f| f.block(outline, (z - 8.0, z + 4.0), 2.0, false)),
                Button::Mute => form.part(Paint::Button(button, c.cap), Moves::Press(button), |f| f.block(outline, (z - 8.0, z + 4.5), 1.5, false)),
                _ => form.part(Paint::Button(button, c.button), Moves::Press(button), |f| f.block(outline, (z - 14.0, z + 4.0), 2.0, false)),
            }
        }
        form
    }

    fn part(&mut self, paint: Paint, moves: Moves, make: impl FnOnce(&mut Form)) {
        let from = self.order.len();
        make(self);
        self.parts.push(Part { from, count: self.order.len() - from, paint, moves });
    }

    fn corner(&mut self, at: Vector, facing: Vector) -> u32 {
        let length = facing.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        let [nx, ny, nz] = facing.map(|v| v / length);
        self.corners.push([at[0], at[1], at[2], nx, ny, nz]);
        self.corners.len() as u32 - 1
    }

    /// Everything inside of an outline, raised (or lowered) by a round rim, on the bent body.
    fn skin(&mut self, field: &Field, base: f32, (height, size): Point) {
        let mut corner = |x: f32, y: f32| {
            let (up, u) = round(field.at(x, y), size);
            let (away, bent) = (field.inwards(x, y), slope(x, y));
            // Steep at the rim, so this is written without dividing by zero.
            let (flat, steep, side) = ((1.0 - u * u).sqrt(), u * height.abs() / size, height.signum());
            let facing = [-away.0 * steep - bent.0 * flat * side, -away.1 * steep - bent.1 * flat * side, flat * side];
            self.corner([x, y, base + bend(x, y) + height * up], facing)
        };
        let place = |i: usize| ((i % field.wide) as f32 * CELL - 9.0, (i / field.wide) as f32 * CELL - 9.0);
        let mut known = vec![None; field.depth.len()];
        let mut order = Vec::new();
        for i in (0..field.wide * (field.high - 1)).filter(|i| i % field.wide != field.wide - 1) {
            let cell = [i, i + 1, i + 1 + field.wide, i + field.wide];
            if cell.iter().all(|&i| field.depth[i] <= 0.0) {
                continue;
            }
            let mut around = Vec::with_capacity(6);
            for (n, &a) in cell.iter().enumerate() {
                let b = cell[(n + 1) % 4];
                let (from, to) = (field.depth[a], field.depth[b]);
                if from > 0.0 {
                    around.push(*known[a].get_or_insert_with(|| corner(place(a).0, place(a).1)));
                }
                if (from > 0.0) != (to > 0.0) {
                    let (a, b, t) = (place(a), place(b), from / (from - to));
                    around.push(corner(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
                }
            }
            for n in 2..around.len() {
                order.extend([around[0], around[n - 1], around[n]]);
            }
        }
        self.order.extend(order);
    }

    /// Rings of the outline above each other: how much further out, and how high.
    fn turned(&mut self, outline: &dyn Fn(f32) -> Vec<Point>, rings: &[Point], closed: bool) {
        let shape = outline(0.0);
        let n = shape.len();
        let out = |j: usize| {
            // Corners of rounded boxes may lie on each other.
            let (mut a, mut b) = (shape[(j + n - 1) % n], shape[(j + 1) % n]);
            if (b.0 - a.0).hypot(b.1 - a.1) < 1e-3 {
                (a, b) = (shape[(j + n - 2) % n], shape[(j + 2) % n]);
            }
            let length = (b.0 - a.0).hypot(b.1 - a.1).max(1e-6);
            ((b.1 - a.1) / length, (a.0 - b.0) / length)
        };
        let facing = |i: usize| {
            let (a, b) = (rings[i], rings[i + 1]);
            let length = (b.0 - a.0).hypot(b.1 - a.1).max(1e-6);
            ((b.1 - a.1) / length, (a.0 - b.0) / length)
        };
        for i in 0..rings.len() - 1 {
            let own = facing(i);
            // Soft where the next surface goes on almost the same way.
            let soft = |other: Option<Point>| match other {
                Some(o) if own.0 * o.0 + own.1 * o.1 > 0.6 => (own.0 + o.0, own.1 + o.1),
                _ => own,
            };
            let ends = [(rings[i], soft(i.checked_sub(1).map(facing))), (rings[i + 1], soft((i + 2 < rings.len()).then(|| facing(i + 1))))];
            let rows = ends.map(|((grow, z), (side, up))| {
                let points = outline(grow);
                let first = self.corners.len() as u32;
                for (j, (x, y)) in points.into_iter().enumerate() {
                    let away = out(j);
                    self.corner([x, y, z], [away.0 * side, away.1 * side, up]);
                }
                first
            });
            for j in 0..n as u32 {
                let next = (j + 1) % n as u32;
                self.order.extend([rows[0] + j, rows[0] + next, rows[1] + j, rows[1] + j, rows[0] + next, rows[1] + next]);
            }
        }
        if closed {
            let (grow, z) = rings[rings.len() - 1];
            self.flat(&outline(grow), z);
        }
    }

    /// The outline from a height to another, with round edges.
    fn block(&mut self, outline: impl Fn(f32) -> Vec<Point>, (low, high): Point, edge: f32, both: bool) {
        let arc = (0..=5).map(|i| (TAU / 4.0 * i as f32 / 5.0).sin_cos()).map(|(sin, cos)| (edge * (cos - 1.0), edge * (sin - 1.0)));
        let mut rings: Vec<Point> = arc.clone().rev().filter(|_| both).map(|(grow, z)| (grow, low - z)).collect();
        rings.extend((!both).then_some((0.0, low)));
        rings.extend(arc.map(|(grow, z)| (grow, high + z)));
        self.turned(&outline, &rings, true);
        if both {
            let first = self.corners.len();
            self.flat(&outline(-edge), low);
            self.corners[first..].iter_mut().for_each(|c| c[5] = -1.0);
        }
    }

    /// A convex shape that lies flat.
    fn flat(&mut self, points: &[Point], z: f32) {
        let first = self.corners.len() as u32;
        points.iter().for_each(|(x, y)| _ = self.corner([*x, *y, z], [0.0, 0.0, 1.0]));
        (2..points.len() as u32).for_each(|i| self.order.extend([first, first + i - 1, first + i]));
    }

    fn line(&mut self, points: &[Point], closed: bool, width: f32, z: f32) {
        let n = points.len();
        let way = |i: usize| {
            let (a, b) = (points[i % n], points[(i + 1) % n]);
            let length = (b.0 - a.0).hypot(b.1 - a.1).max(1e-6);
            ((b.0 - a.0) / length, (b.1 - a.1) / length)
        };
        let first = self.corners.len() as u32;
        for i in 0..n {
            let before = way(if i > 0 { i - 1 } else if closed { n - 1 } else { 0 });
            let after = way(if i + 1 < n || closed { i } else { i - 1 });
            // Where the edges of both lines meet.
            let (x, y) = (-(before.1 + after.1), before.0 + after.0);
            let far = width / (x * -after.1 + y * after.0).max(0.4) / 2.0;
            for side in [-far, far] {
                self.corner([points[i].0 + x * side, points[i].1 + y * side, z], [0.0, 0.0, 1.0]);
            }
        }
        for i in 0..if closed { n } else { n - 1 } as u32 {
            let (a, b) = (first + 2 * i, first + 2 * ((i + 1) % n as u32));
            self.order.extend([a, a + 1, b, b, a + 1, b + 1]);
        }
    }
}

/// What is printed on a button, around its middle.
fn marks(model: Model, button: Button) -> Vec<(Vec<Point>, bool)> {
    let open = |line: &[Point]| (line.to_vec(), false);
    let cross = |x: f32, y: f32| vec![open(&[(-x, -y), (x, y)]), open(&[(x, -y), (-x, y)])];
    match (model, button) {
        (Model::SwitchPro, Button::Triangle) => cross(6.0, 8.0),
        (Model::SwitchPro, Button::Circle) => vec![open(&[(-7.0, 8.0), (0.0, -8.0), (7.0, 8.0)]), open(&[(-4.5, 3.0), (4.5, 3.0)])],
        (Model::SwitchPro, Button::Square) => vec![open(&[(-7.0, -8.0), (0.0, 1.0), (7.0, -8.0)]), open(&[(0.0, 0.0), (0.0, 8.0)])],
        (Model::SwitchPro, _) => vec![
            (vec![(-5.0, -8.0), (2.0, -8.0), (5.0, -6.0), (5.0, -2.5), (2.0, -0.5), (-5.0, -0.5)], true),
            (vec![(-5.0, -0.5), (3.0, -0.5), (6.0, 1.5), (6.0, 5.5), (3.0, 8.0), (-5.0, 8.0)], true),
        ],
        (_, Button::Triangle) => vec![(vec![(0.0, -10.5), (9.5, 6.0), (-9.5, 6.0)], true)],
        (_, Button::Circle) => vec![((0..32).map(|i| TAU * i as f32 / 32.0).map(|a| (8.5 * a.cos(), 8.5 * a.sin())).collect(), true)],
        (_, Button::Square) => vec![(vec![(-7.5, -7.5), (7.5, -7.5), (7.5, 7.5), (-7.5, 7.5)], true)],
        _ => cross(7.0, 7.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_controller_is_whole() {
        for model in [Model::DualShock4, Model::DualSense, Model::SwitchPro] {
            let form = Form::new(model);
            assert!(form.corners.len() < 80_000, "{}", form.corners.len());
            assert!(form.corners.iter().flatten().all(|v| v.is_finite()));
            assert!(form.corners.iter().all(|c| (c[3..].iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 0.01));
            assert!(form.order.iter().all(|&i| (i as usize) < form.corners.len()));
            for (button, _) in buttons(model) {
                assert!(form.parts.iter().any(|p| p.count > 0 && matches!(p.paint, Paint::Button(b, _) if b == button)), "{button:?}");
            }
            // The face looks at the player and the back away from them.
            let body = &form.parts[0];
            let near = |z: f32| form.order[body.from..body.from + body.count].iter().map(|&i| form.corners[i as usize]).filter(|c| (c[0] - 320.0).hypot(c[1] - 180.0) < 20.0 && c[2] * z > 0.0).all(|c| c[5] * z > 0.9);
            assert!(near(1.0) && near(-1.0));
        }
    }
}
