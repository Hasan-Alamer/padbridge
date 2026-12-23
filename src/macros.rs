//! A macro presses several buttons, one after the other, with a single one. No I/O here.

use crate::profile::Target;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// One button of a macro, in milliseconds since its beginning.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub target: Target,
    pub from: u32,
    pub to: u32,
}

/// Games look at the controller only so often, and a slow connection plays only so fast, so
/// nothing is shorter than this.
pub const SHORTEST: u32 = 50;
pub const MOST_STEPS: usize = 60;
/// A recording ends by itself after this.
pub const LONGEST: u32 = 20_000;

pub fn length(steps: &[Step]) -> u32 {
    steps.iter().map(|s| s.to).max().unwrap_or(0)
}

/// Whether a macro may contain this.
pub fn is_allowed(target: Target) -> bool {
    !matches!(target, Target::None | Target::Macro | Target::Program | Target::Battery | Target::NextMode | Target::TurnOff)
}

pub fn is_valid(steps: &[Step]) -> bool {
    let good = |s: &Step| s.from < s.to && s.to <= 2 * LONGEST && is_allowed(s.target);
    steps.len() <= MOST_STEPS && steps.iter().all(good)
}

/// Where a recorded button comes from. Each tells only about its own.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum From {
    Controller,
    Keyboard,
}

#[derive(Clone, Debug, Default)]
pub struct Recording {
    began: Option<Instant>,
    held: Vec<(From, Target, u32)>,
    steps: Vec<Step>,
}

impl Recording {
    /// Tells everything that is held now.
    pub fn hold(&mut self, now: Instant, from: From, targets: &[Target]) {
        if self.began.is_none() && targets.iter().any(|t| is_allowed(*t)) {
            // The time before the first button does not count.
            self.began = Some(now);
        }
        let Some(began) = self.began else { return };
        let time = (now - began).as_millis().min(u128::from(LONGEST)) as u32;
        let steps = &mut self.steps;
        self.held.retain(|&(f, target, since)| {
            let still = f != from || targets.contains(&target);
            if !still {
                steps.push(Step { target, from: since, to: time });
            }
            still
        });
        if self.is_full(now) {
            return;
        }
        for &target in targets.iter().filter(|t| is_allowed(**t)) {
            if !self.held.iter().any(|(_, t, _)| *t == target) {
                self.held.push((from, target, time));
            }
        }
    }

    pub fn is_full(&self, now: Instant) -> bool {
        let over = self.began.is_some_and(|b| (now - b).as_millis() >= u128::from(LONGEST));
        over || self.steps.len() + self.held.len() >= MOST_STEPS
    }

    /// What was recorded so far, in order, with nothing too short to be noticed.
    pub fn steps(&self, now: Instant) -> Vec<Step> {
        let time = self.began.map_or(0, |b| (now - b).as_millis().min(u128::from(LONGEST)) as u32);
        let held = self.held.iter().map(|&(_, target, from)| Step { target, from, to: time });
        let mut all: Vec<Step> = self.steps.iter().copied().chain(held).collect();
        all.sort_by_key(|s| s.from);
        for i in 0..all.len() {
            // The same button twice needs a pause in between.
            let before = all[..i].iter().filter(|s| s.target == all[i].target).map(|s| s.to + SHORTEST).max();
            let step = &mut all[i];
            step.from = step.from.max(before.unwrap_or(0));
            step.to = step.to.max(step.from + SHORTEST);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn records_what_is_pressed_and_for_how_long() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(1000 + ms);
        let mut r = Recording::default();
        r.hold(start, From::Controller, &[]);
        r.hold(at(0), From::Controller, &[Target::DpadDown]);
        r.hold(at(100), From::Controller, &[Target::DpadDown, Target::DpadRight, Target::NextMode]);
        r.hold(at(160), From::Keyboard, &[Target::Key(0x20)]);
        r.hold(at(200), From::Controller, &[Target::A]);
        r.hold(at(210), From::Controller, &[]);
        r.hold(at(220), From::Controller, &[Target::A]);
        r.hold(at(230), From::Controller, &[]);
        let step = |target, from, to| Step { target, from, to };
        let steps = r.steps(at(300));
        assert_eq!(steps, [
            step(Target::DpadDown, 0, 200),
            step(Target::DpadRight, 100, 200),
            step(Target::Key(0x20), 160, 300),
            step(Target::A, 200, 250),
            step(Target::A, 300, 350),
        ]);
        assert!(is_valid(&steps) && length(&steps) == 350);
    }

    #[test]
    fn a_recording_ends_by_itself() {
        let start = Instant::now();
        let mut r = Recording::default();
        r.hold(start, From::Controller, &[Target::A]);
        let late = start + Duration::from_secs(30);
        assert!(!r.is_full(start) && r.is_full(late));
        r.hold(late, From::Controller, &[Target::B]);
        assert_eq!(r.steps(late), [Step { target: Target::A, from: 0, to: LONGEST }]);
        for bad in [Step { target: Target::Macro, from: 0, to: 9 }, Step { target: Target::A, from: 9, to: 9 }] {
            assert!(!is_valid(&[bad]));
        }
    }
}
