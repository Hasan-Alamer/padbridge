//! Finds out how far off worn sticks are, and corrects them. No I/O here.
//!
//! A worn stick does not come back to the middle, and no longer reaches the edge everywhere.
//! The test learns both while the user lets go of the sticks and turns them around.

use crate::report::State;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

/// The edge is measured in this many directions, clockwise from the right.
pub const DIRECTIONS: usize = 24;
/// From the middle to the edge, in the units of a report.
const RADIUS: f32 = 127.0;
/// Nobody has a use for a stick that reaches less than this; it would only tremble.
const LEAST_REACH: f32 = 0.6;

type Vector = (f32, f32);

/// What is wrong with one stick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Correction {
    /// Where it rests, seen from the middle.
    pub center: [f32; 2],
    /// How far it goes in every direction; 1 is all the way.
    pub reach: [f32; DIRECTIONS],
}

impl Default for Correction {
    fn default() -> Correction {
        Correction { center: [0.0; 2], reach: [1.0; DIRECTIONS] }
    }
}

impl Correction {
    fn is_valid(&self) -> bool {
        self.center.iter().all(|c| c.abs() <= MOST_DRIFT) && self.reach.iter().all(|r| (LEAST_REACH..=1.0).contains(r))
    }

    /// How far the stick goes in this direction, between the ones that were measured.
    fn reach_at(&self, angle: f32) -> f32 {
        let place = angle.rem_euclid(TAU) / TAU * DIRECTIONS as f32;
        let (i, part) = (place as usize, place.fract());
        self.reach[i % DIRECTIONS] * (1.0 - part) + self.reach[(i + 1) % DIRECTIONS] * part
    }

    fn fix(&self, x: &mut u8, y: &mut u8) {
        let (dx, dy) = (offset(*x) - self.center[0], offset(*y) - self.center[1]);
        let reach = self.reach_at(dy.atan2(dx));
        // The middle is 128, so there is one step less on this side.
        let back = |v: f32| (v / reach + 128.0).round().clamp(0.0, 255.0) as u8;
        (*x, *y) = (back(dx), back(dy));
    }
}

/// The corrections of both sticks of a controller.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Calibration {
    pub left: Correction,
    pub right: Correction,
}

impl Calibration {
    pub fn fix(&self, state: &mut State) {
        self.left.fix(&mut state.left_x, &mut state.left_y);
        self.right.fix(&mut state.right_x, &mut state.right_y);
    }

    pub fn from_toml(text: &str) -> Result<Calibration, String> {
        let c: Calibration = toml::from_str(text).map_err(|e| e.to_string())?;
        if c.left.is_valid() && c.right.is_valid() { Ok(c) } else { Err("the correction makes no sense".into()) }
    }
}

fn offset(value: u8) -> f32 {
    f32::from(value) - 128.0
}

/// A stick that rests further off than this is being held, not worn.
const MOST_DRIFT: f32 = 45.0;
/// While it is let go, a stick trembles by less than this.
const TREMBLE: f32 = 5.0;
/// How long both sticks must rest, in seconds.
const REST: f32 = 1.5;
/// A stick this far out counts as being turned around.
const FAR: f32 = 0.5;
/// The right number of times around: often enough to have touched the edge everywhere.
const TURNS: f32 = 3.0;
/// After this many it does not get better any more.
const ENOUGH_TURNS: f32 = 7.0;
/// The smallest dead zone the test sets, in percent, and what it adds to the wobble it saw.
const DEADZONE: (f32, f32) = (3.0, 2.0);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Let go of both sticks.
    Rest,
    /// Turn both around.
    Turn,
    /// Let go again: worn sticks come back to another place every time.
    RestAgain,
    Done,
}

#[derive(Clone, Debug, Default)]
pub struct Trace {
    /// How far the stick went in every direction, 0 before it was there.
    pub reach: [f32; DIRECTIONS],
    /// How often it went around, in both ways together.
    turns: f32,
    /// The angle of the last report, if it was far out.
    angle: Option<f32>,
    /// All places where it rested.
    rests: Vec<Vector>,
    /// The places since it began to rest.
    resting: Vec<Vector>,
}

impl Trace {
    /// How much of the turning is done, up to 1.
    pub fn progress(&self) -> f32 {
        let seen = self.reach.iter().filter(|r| **r > 0.0).count() as f32 / DIRECTIONS as f32;
        if self.turns >= ENOUGH_TURNS { 1.0 } else { seen.min(self.turns / TURNS).min(1.0) }
    }

    fn turn(&mut self, (x, y): Vector) {
        let distance = x.hypot(y) / RADIUS;
        if distance < FAR {
            self.angle = None;
            return;
        }
        let angle = y.atan2(x);
        let place = (angle.rem_euclid(TAU) / TAU * DIRECTIONS as f32).round() as usize % DIRECTIONS;
        self.reach[place] = self.reach[place].max(distance.min(1.0));
        if let Some(before) = self.angle {
            let step = (angle - before + TAU * 1.5).rem_euclid(TAU) - TAU / 2.0;
            self.turns += step.abs() / TAU;
        }
        self.angle = Some(angle);
    }

    /// Whether the stick lies still, and near enough to the middle.
    fn rest(&mut self, at: Vector) -> bool {
        let far = |a: Vector, b: Vector| (a.0 - b.0).hypot(a.1 - b.1);
        let still = self.resting.iter().all(|r| far(*r, at) <= TREMBLE) && far(at, (0.0, 0.0)) <= MOST_DRIFT;
        if !still {
            self.resting.clear();
        }
        self.resting.push(at);
        still
    }

    /// How far off it rests at worst, in percent, if this is taken for the middle.
    fn drift(&self, center: Vector) -> f32 {
        self.rests.iter().map(|r| (r.0 - center.0).hypot(r.1 - center.1)).fold(0.0, f32::max) / RADIUS * 100.0
    }

    fn center(&self) -> Vector {
        // The middle between the ends, so that it is equally near to all of them.
        let middle = |values: &dyn Fn(&Vector) -> f32| {
            let (low, high) = self.rests.iter().map(values).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
            if low <= high { (low + high) / 2.0 } else { 0.0 }
        };
        (middle(&|r| r.0), middle(&|r| r.1))
    }

    /// Fast turning over a slow connection can leave out a direction: it is like the nearest one.
    fn whole_reach(&self) -> [f32; DIRECTIONS] {
        std::array::from_fn(|i| {
            let near = |n: usize| self.reach[(i + n) % DIRECTIONS].max(self.reach[(i + DIRECTIONS - n) % DIRECTIONS]);
            (0..=DIRECTIONS / 2).map(near).find(|r| *r > 0.0).unwrap_or(1.0)
        })
    }

    fn correction(&self) -> Correction {
        let center = self.center();
        let mut reach = self.whole_reach();
        // Seen from the new middle one side is nearer and the other further away.
        for (i, reach) in reach.iter_mut().enumerate() {
            let angle = TAU * i as f32 / DIRECTIONS as f32;
            let nearer = (center.0 * angle.cos() + center.1 * angle.sin()) / RADIUS;
            // Just less than what was seen, so that the edge is reached every time.
            *reach = ((*reach - nearer) * 0.98).clamp(LEAST_REACH, 1.0);
        }
        Correction { center: [center.0, center.1], reach }
    }
}

/// What the test found out about one stick, in percent.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// How far off it rests without and with the correction.
    pub before: f32,
    pub after: f32,
    /// The shortest way to the edge.
    pub reach: f32,
    pub deadzone: u8,
}

/// Watches what the sticks do and leads through the steps. It wants uncorrected input.
#[derive(Clone, Debug)]
pub struct Test {
    pub step: Step,
    pub left: Trace,
    pub right: Trace,
    /// Where the sticks are now, from -1 to 1; y grows downwards.
    pub now: [Vector; 2],
    /// Seconds of rest so far.
    rested: f32,
}

impl Default for Test {
    fn default() -> Test {
        Test { step: Step::Rest, left: Trace::default(), right: Trace::default(), now: [(0.0, 0.0); 2], rested: 0.0 }
    }
}

impl Test {
    /// `seconds` is the time since the report before.
    pub fn report(&mut self, s: &State, seconds: f32) {
        let at = [(offset(s.left_x), offset(s.left_y)), (offset(s.right_x), offset(s.right_y))];
        self.now = at.map(|(x, y)| (x / RADIUS, y / RADIUS));
        let [left, right] = at;
        match self.step {
            Step::Rest | Step::RestAgain => {
                let still = [self.left.rest(left), self.right.rest(right)];
                self.rested = if still == [true; 2] { self.rested + seconds } else { 0.0 };
                if self.rested >= REST {
                    self.rested = 0.0;
                    for trace in [&mut self.left, &mut self.right] {
                        let resting = std::mem::take(&mut trace.resting);
                        trace.rests.extend(resting);
                    }
                    self.step = if self.step == Step::Rest { Step::Turn } else { Step::Done };
                }
            }
            Step::Turn => {
                self.left.turn(left);
                self.right.turn(right);
                if self.left.progress() >= 1.0 && self.right.progress() >= 1.0 {
                    self.step = Step::RestAgain;
                }
            }
            Step::Done => {}
        }
    }

    /// How much of this step is done, up to 1.
    pub fn progress(&self) -> f32 {
        match self.step {
            Step::Rest | Step::RestAgain => (self.rested / REST).min(1.0),
            Step::Turn => (self.left.progress() + self.right.progress()) / 2.0,
            Step::Done => 1.0,
        }
    }

    /// Only makes sense once it is done.
    pub fn calibration(&self) -> Calibration {
        Calibration { left: self.left.correction(), right: self.right.correction() }
    }

    pub fn verdicts(&self) -> [Verdict; 2] {
        [&self.left, &self.right].map(|trace| {
            let after = trace.drift(trace.center());
            Verdict {
                before: trace.drift((0.0, 0.0)),
                after,
                reach: trace.whole_reach().iter().copied().fold(1.0, f32::min) * 100.0,
                deadzone: (after + DEADZONE.1).max(DEADZONE.0).ceil() as u8,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECONDS: f32 = 0.03;

    fn state(left: Vector, right: Vector) -> State {
        let v = |v: f32| (v + 128.0).round().clamp(0.0, 255.0) as u8;
        State { left_x: v(left.0), left_y: v(left.1), right_x: v(right.0), right_y: v(right.1), ..Default::default() }
    }

    fn around(angle: f32, reach: f32, center: Vector) -> Vector {
        (center.0 + angle.cos() * reach * RADIUS, center.1 + angle.sin() * reach * RADIUS)
    }

    /// Someone doing what the test says, as fast as a slow connection allows.
    fn run(test: &mut Test, center: Vector, again: Vector, reach: impl Fn(f32) -> f32) {
        let good = |test: &mut Test, at: Vector, right: Vector| test.report(&state(at, right), SECONDS);
        for i in 0..400 {
            match test.step {
                Step::Rest => good(test, (center.0 + (i % 3) as f32 - 1.0, center.1), (1.0, 0.0)),
                Step::Turn => {
                    let angle = i as f32 * 0.35;
                    good(test, around(angle, reach(angle), center), around(-angle, 1.0, (0.0, 0.0)));
                }
                Step::RestAgain => good(test, again, (0.0, 1.0)),
                Step::Done => return,
            }
        }
        panic!("not done after {:?}, {:?} {:?}", test.step, test.left.progress(), test.right.progress());
    }

    #[test]
    fn a_worn_stick_is_centered_and_reaches_the_edge_again() {
        let mut test = Test::default();
        // Rests 9 units to the right and comes back at another place; only goes 85% to the left.
        let reach = |angle: f32| 0.9 + 0.05 * angle.cos();
        run(&mut test, (9.0, -4.0), (5.0, -2.0), reach);
        let [left, right] = test.verdicts();
        assert!(left.before > 7.0 && left.after < 3.0 && left.deadzone <= 5, "{left:?}");
        assert!(right.before < 2.0 && right.deadzone == 3 && right.reach > 97.0, "{right:?}");

        let c = test.calibration();
        let fixed = |at: Vector| {
            let mut s = state(at, (0.0, 0.0));
            c.fix(&mut s);
            (offset(s.left_x), offset(s.left_y))
        };
        for rest in [(9.0, -4.0), (5.0, -2.0)] {
            let (x, y) = fixed(rest);
            assert!(x.hypot(y) <= 4.0, "{x} {y}");
        }
        for i in 0..48 {
            let angle = TAU * i as f32 / 48.0;
            let (x, y) = fixed(around(angle, reach(angle), (9.0, -4.0)));
            let far = x.hypot(y) / RADIUS;
            assert!((0.95..1.12).contains(&far), "{i}: {far}");
        }
    }

    #[test]
    fn a_good_stick_stays_as_it_is() {
        let mut test = Test::default();
        run(&mut test, (0.0, 0.0), (0.0, 0.0), |_| 1.0);
        let c = test.calibration();
        for (x, y) in [(0u8, 128u8), (255, 128), (128, 0), (128, 255), (128, 128), (0, 0), (255, 255)] {
            let mut s = State { left_x: x, left_y: y, right_x: 128, right_y: 128, ..Default::default() };
            c.fix(&mut s);
            assert!(s.left_x.abs_diff(x) <= 1 && s.left_y.abs_diff(y) <= 1, "{x} {y} {s:?}");
        }
        let mut same = state((50.0, -30.0), (127.0, 3.0));
        let before = same;
        Calibration::default().fix(&mut same);
        assert_eq!(same, before);
    }

    #[test]
    fn a_direction_that_was_left_out_is_like_its_neighbour() {
        let mut test = Test { step: Step::Done, ..Default::default() };
        test.left.reach = [0.9; DIRECTIONS];
        (test.left.reach[5], test.left.reach[6]) = (0.0, 0.0);
        let c = test.calibration();
        assert!(c.left.reach.iter().all(|r| (r - 0.882).abs() < 0.001) && c.right.reach[0] > 0.9);
        assert!((test.verdicts()[0].reach - 90.0).abs() < 0.01);
    }

    #[test]
    fn it_waits_until_both_sticks_are_let_go_and_turned() {
        let mut test = Test::default();
        // One is held to the side, then one still moves.
        (0..100).for_each(|_| test.report(&state((0.0, 0.0), (90.0, 0.0)), SECONDS));
        (0..100).for_each(|i| test.report(&state((0.0, 0.0), ((i % 4) as f32 * 8.0, 0.0)), SECONDS));
        assert_eq!(test.step, Step::Rest);
        (0..60).for_each(|_| test.report(&state((0.0, 0.0), (0.0, 0.0)), SECONDS));
        assert_eq!(test.step, Step::Turn);
        // Only one goes around; pushing the other to one side is not enough.
        (0..100).for_each(|i| test.report(&state(around(i as f32 * 0.3, 1.0, (0.0, 0.0)), (127.0, 0.0)), SECONDS));
        assert_eq!((test.step, test.left.progress()), (Step::Turn, 1.0));
        assert!(test.right.progress() < 0.1);
    }

    #[test]
    fn corrections_survive_the_file_and_nonsense_is_refused() {
        let mut c = Calibration::default();
        (c.left.center, c.right.reach[3]) = ([4.5, -2.0], 0.8);
        let text = toml::to_string(&c).unwrap();
        assert_eq!(Calibration::from_toml(&text).unwrap(), c);
        for bad in ["[left]\ncenter = [90.0, 0.0]", "[left]\ncenter = [nan, 0.0]", "colour = 1"] {
            assert!(Calibration::from_toml(bad).is_err(), "{bad}");
        }
    }
}
