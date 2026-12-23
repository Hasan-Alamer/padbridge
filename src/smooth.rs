//! Moves the mouse evenly. A controller tells only now and then how far the finger went, over a
//! slow Bluetooth connection thirty times a second, and some of that comes late and then two or
//! three at once. So the movement is shown a moment later, as evenly as the finger made it. How
//! much later depends on how late the reports have been; over a good connection it is nothing.

use crate::mouse::Mouse;
use crate::priority;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_MOVE, MOUSE_EVENT_FLAGS};

/// The time between two small steps.
const STEP: Duration = Duration::from_millis(2);
/// Reports that follow each other faster than this, and are late by less, are even enough.
const EVEN: (f32, f32) = (0.012, 0.006);
/// After a longer pause nothing is known about how late a report is.
const PAUSE: f32 = 0.25;
/// Movement is not held back for longer than this, even if some of it comes later.
const MOST_DELAY: f32 = 0.035;
/// How much of the delay goes away in every second without a late report.
const FORGET: f32 = 0.01;
/// The clocks of the controller and of the computer differ by less than this share.
const CLOCKS: f32 = 1.005;

/// How far the finger went, and in what time.
struct Move {
    way: (f32, f32),
    time: f32,
}

/// What is still to be shown, and when. All times are seconds.
#[derive(Default)]
struct Glide {
    moves: VecDeque<Move>,
    /// Nothing is shown until this is over.
    hold: f32,
    /// Movement smaller than a pixel.
    rest: (f32, f32),
    /// The time that the last report is about.
    span: f32,
    /// How late the last report was, compared with the earliest ones.
    late: f32,
    delay: f32,
}

impl Glide {
    fn report(&mut self, waited: f32, own: Option<f32>) {
        if waited > PAUSE {
            self.late = 0.0;
            return;
        }
        self.span = match own {
            Some(own) => own,
            // Without a clock the usual time has to do.
            None if self.span == 0.0 => waited,
            None => self.span + (waited - self.span) * 0.1,
        };
        self.late = (self.late + waited - self.span * CLOCKS).max(0.0);
        self.delay = self.late.min(MOST_DELAY).max(self.delay - self.span * FORGET);
    }

    fn is_even(&self) -> bool {
        self.span < EVEN.0 && self.delay < EVEN.1
    }

    fn add(&mut self, dx: i32, dy: i32) {
        if self.moves.is_empty() {
            self.hold = (self.delay - self.late).max(0.0);
        }
        self.moves.push_back(Move { way: (dx as f32, dy as f32), time: self.span.max(0.001) });
    }

    /// The pixels to move now, after `passed` seconds.
    fn step(&mut self, mut passed: f32) -> (i32, i32) {
        let held = self.hold.min(passed);
        self.hold -= held;
        passed -= held;
        // Catches up after a report that was later than the delay.
        let left: f32 = self.moves.iter().map(|m| m.time).sum();
        let over = left - self.delay - self.span * 1.2;
        passed *= (1.0 + over / 0.03).clamp(1.0, 2.5);
        while let Some(first) = self.moves.front_mut().filter(|_| passed > 0.0) {
            let share = (passed / first.time).min(1.0);
            self.rest.0 += first.way.0 * share;
            self.rest.1 += first.way.1 * share;
            passed -= first.time * share;
            if share < 1.0 {
                first.way = (first.way.0 * (1.0 - share), first.way.1 * (1.0 - share));
                first.time *= 1.0 - share;
            } else {
                self.moves.pop_front();
            }
        }
        let now = (self.rest.0.round(), self.rest.1.round());
        // At the end everything is a whole number again.
        self.rest = if self.moves.is_empty() { (0.0, 0.0) } else { (self.rest.0 - now.0, self.rest.1 - now.1) };
        (now.0 as i32, now.1 as i32)
    }

    fn is_done(&self) -> bool {
        self.moves.is_empty()
    }
}

struct Inner<M> {
    mouse: M,
    glide: Glide,
    stepped: Instant,
    closing: bool,
}

impl<M: Mouse> Inner<M> {
    fn step(&mut self, all: bool) {
        let now = Instant::now();
        let passed = if all { 1e6 } else { (now - self.stepped).as_secs_f32() };
        self.stepped = now;
        let (dx, dy) = self.glide.step(passed);
        if (dx, dy) != (0, 0) {
            self.mouse.event(dx, dy, MOUSEEVENTF_MOVE);
        }
    }
}

pub struct SmoothMouse<M: Mouse + Send + 'static> {
    inner: Arc<(Mutex<Inner<M>>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

fn lock<M>(inner: &Mutex<Inner<M>>) -> MutexGuard<'_, Inner<M>> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<M: Mouse + Send + 'static> SmoothMouse<M> {
    pub fn new(mouse: M) -> SmoothMouse<M> {
        let now = Instant::now();
        let inner = Inner { mouse, glide: Glide::default(), stepped: now, closing: false };
        let inner = Arc::new((Mutex::new(inner), Condvar::new()));
        let shared = Arc::clone(&inner);
        let thread = thread::spawn(move || {
            priority::raise_this_thread();
            let (inner, changed) = &*shared;
            loop {
                let now = lock(inner);
                let mut now = changed.wait_while(now, |i| i.glide.is_done() && !i.closing).unwrap_or_else(PoisonError::into_inner);
                if now.closing {
                    return;
                }
                now.step(false);
                drop(now);
                thread::sleep(STEP);
            }
        });
        SmoothMouse { inner, thread: Some(thread) }
    }
}

impl<M: Mouse + Send + 'static> Mouse for SmoothMouse<M> {
    fn event(&mut self, dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) {
        let mut inner = lock(&self.inner.0);
        if (dx, dy) != (0, 0) {
            let now = Instant::now();
            if inner.glide.is_done() {
                inner.stepped = now;
            }
            if inner.glide.is_done() && inner.glide.is_even() {
                inner.mouse.event(dx, dy, flags);
                return;
            }
            inner.glide.add(dx, dy);
        }
        let clicks = flags & !MOUSEEVENTF_MOVE;
        if clicks != 0 {
            // A click belongs where the pointer was going.
            inner.step(true);
            inner.mouse.event(0, 0, clicks);
        }
        self.inner.1.notify_all();
    }

    fn wheel(&mut self, amount: i32) {
        lock(&self.inner.0).mouse.wheel(amount);
    }

    fn key(&mut self, code: u16, down: bool) {
        lock(&self.inner.0).mouse.key(code, down);
    }

    fn report(&mut self, waited: f32, own: Option<f32>) {
        lock(&self.inner.0).glide.report(waited, own);
    }
}

impl<M: Mouse + Send + 'static> Drop for SmoothMouse<M> {
    fn drop(&mut self) {
        lock(&self.inner.0).closing = true;
        self.inner.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Sender};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN;

    /// Milliseconds from one report to the next, from a real PS4 controller over Bluetooth, which
    /// made them every 29.1.
    const REAL: [u16; 160] = [
        59, 1, 29, 30, 30, 60, 1, 29, 30, 30, 60, 1, 29, 60, 1, 59, 1, 29, 30, 30,
        61, 1, 28, 30, 30, 30, 31, 29, 30, 1, 59, 1, 30, 29, 30, 30, 30, 31, 29, 30,
        30, 30, 31, 29, 30, 30, 30, 31, 29, 30, 30, 30, 31, 29, 30, 30, 30, 31, 1, 58,
        1, 59, 1, 30, 29, 30, 30, 30, 30, 60, 1, 29, 30, 30, 60, 1, 29, 30, 30, 60,
        1, 29, 30, 30, 60, 1, 29, 30, 1, 89, 1, 1, 58, 1, 89, 1, 1, 58, 1, 89,
        1, 1, 58, 1, 89, 1, 1, 58, 1, 89, 1, 1, 58, 1, 89, 1, 1, 57, 1, 89,
        1, 1, 58, 1, 89, 1, 1, 57, 1, 89, 1, 1, 58, 1, 89, 1, 1, 58, 1, 89,
        1, 1, 58, 1, 89, 1, 1, 57, 1, 89, 1, 1, 58, 1, 89, 1, 1, 58, 1, 89,
    ];

    #[test]
    fn late_reports_are_not_felt() {
        let mut glide = Glide::default();
        let (mut arrives, mut time, mut steps) = (0.0, 0.0, Vec::new());
        for (i, gap) in REAL.iter().cycle().take(REAL.len() * 2).enumerate() {
            let waited = f32::from(*gap) / 1000.0;
            arrives += waited;
            while time < arrives {
                steps.push((i, glide.step(0.002).0));
                time += 0.002;
            }
            glide.report(waited, Some(0.0291));
            glide.add(32, -9);
        }
        // What a screen shows in each of its sixty pictures a second, once it has seen the worst.
        let steps: Vec<i32> = steps.iter().filter(|(i, _)| *i >= REAL.len()).map(|(_, x)| *x).collect();
        let pictures: Vec<i32> = steps.chunks_exact(8).map(|c| c.iter().sum()).collect();
        let usual = pictures.iter().sum::<i32>() as f32 / pictures.len() as f32;
        let uneven = pictures.iter().filter(|x| !(0.4 * usual..1.6 * usual).contains(&(**x as f32))).count();
        assert!(uneven * 50 < pictures.len(), "{uneven} of {}: {pictures:?}", pictures.len());
        assert!(glide.delay <= MOST_DELAY);
    }

    #[test]
    fn nothing_gets_lost() {
        let mut glide = Glide::default();
        let mut sum = (0, 0);
        for i in 0..50 {
            glide.report(0.03, None);
            glide.add(i, -7);
            for _ in 0..5 {
                let (x, y) = glide.step(0.004);
                sum = (sum.0 + x, sum.1 + y);
            }
        }
        let (x, y) = glide.step(1e6);
        assert!(glide.is_done());
        assert_eq!((sum.0 + x, sum.1 + y), ((0..50).sum::<i32>(), -350));
    }

    #[test]
    fn a_fast_connection_is_not_held_back() {
        let mut glide = Glide::default();
        for i in 0..200 {
            glide.report([0.003, 0.005][i % 2], Some(0.004));
            assert!(glide.is_even());
        }
        glide.report(0.03, Some(0.004));
        assert!(!glide.is_even());
    }

    struct Tell(Sender<(i32, i32, u32)>);
    impl Mouse for Tell {
        fn event(&mut self, dx: i32, dy: i32, flags: u32) {
            self.0.send((dx, dy, flags)).unwrap();
        }
        fn wheel(&mut self, _: i32) {}
        fn key(&mut self, _: u16, _: bool) {}
    }

    #[test]
    fn a_click_comes_after_the_movement_before_it() {
        let (tell, told) = mpsc::channel();
        let mut mouse = SmoothMouse::new(Tell(tell));
        mouse.report(0.05, Some(0.05));
        mouse.event(40, 0, MOUSEEVENTF_MOVE);
        mouse.event(10, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_LEFTDOWN);
        thread::sleep(Duration::from_millis(30));
        drop(mouse);
        let all: Vec<_> = told.iter().collect();
        assert_eq!(all.last(), Some(&(0, 0, MOUSEEVENTF_LEFTDOWN)), "{all:?}");
        assert_eq!(all.iter().map(|e| e.0).sum::<i32>(), 50);
    }
}
