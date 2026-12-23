//! The Switch Pro controller: how to wake it, what its reports mean and how it vibrates.
//! Written after DS4Windows and the notes of the people who took the controller apart; not
//! tried with a real one yet.

use crate::report::{axes, Battery, Button, Buttons, ParseError, State, GYRO_PER_DEGREE};
use std::time::{Duration, Instant};

/// The connection to a controller.
pub trait Wire {
    fn write(&mut self, report: &[u8]) -> Result<(), String>;
    /// Returns the length of the report, 0 if none came in time.
    fn read(&mut self, report: &mut [u8], timeout: Duration) -> Result<usize, String>;
}

const LEN: usize = 64;
const BLUETOOTH_LEN: usize = 49;
const ANSWER: Duration = Duration::from_millis(250);
const TRIES: usize = 3;
/// No vibration: for the left motor and for the right one.
const QUIET: [u8; 4] = [0x00, 0x01, 0x40, 0x40];

const FULL_REPORT: u8 = 0x30;
const ANSWER_REPORT: u8 = 0x21;

/// How far one axis goes, in the numbers of the controller.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Axis {
    center: u16,
    below: u16,
    above: u16,
}

/// Good enough when the controller does not tell.
const USUAL: Axis = Axis { center: 2048, below: 1300, above: 1300 };

impl Axis {
    fn new(center: u16, below: u16, above: u16) -> Axis {
        let good = (1000..3100).contains(&center) && [below, above].iter().all(|s| (400..2100).contains(s));
        if good { Axis { center, below, above } } else { USUAL }
    }

    /// -1 to 1. Counts as all the way a little before the end, like on the Switch.
    fn share(self, raw: u16) -> f32 {
        let away = f32::from(raw) - f32::from(self.center);
        let span = f32::from(if away < 0.0 { self.below } else { self.above });
        (away / (span * 0.93)).clamp(-1.0, 1.0)
    }
}

/// Both axes of the left and the right stick.
#[derive(Clone, Debug, PartialEq)]
pub struct Calibration([[Axis; 2]; 2]);

impl Default for Calibration {
    fn default() -> Calibration {
        Calibration([[USUAL; 2]; 2])
    }
}

/// Two numbers of 12 bits in three bytes.
fn pair(raw: &[u8]) -> [u16; 2] {
    [u16::from(raw[0]) | u16::from(raw[1] & 0x0F) << 8, u16::from(raw[1]) >> 4 | u16::from(raw[2]) << 4]
}

fn command(number: u8, counter: u8, data: &[u8]) -> Vec<u8> {
    let mut report = vec![0x01, counter & 0x0F];
    report.extend(QUIET);
    report.extend(QUIET);
    report.push(number);
    report.extend(data);
    report
}

/// Sends a command until it is answered, and returns the answer.
fn ask(wire: &mut dyn Wire, len: usize, counter: &mut u8, number: u8, data: &[u8]) -> Result<Vec<u8>, String> {
    for _ in 0..TRIES {
        let mut report = command(number, *counter, data);
        *counter = counter.wrapping_add(1);
        report.resize(len, 0);
        wire.write(&report)?;
        let end = Instant::now() + ANSWER;
        while Instant::now() < end {
            let mut answer = [0; 512];
            let got = wire.read(&mut answer, ANSWER)?;
            if got >= 20 && answer[0] == ANSWER_REPORT && answer[14] == number {
                return Ok(answer.to_vec());
            }
        }
    }
    Err(format!("the Switch controller does not answer command {number:#x}"))
}

/// The Bluetooth address, which the controller also tells by cable.
pub fn address(wire: &mut dyn Wire) -> Option<String> {
    let mut report = [0; LEN];
    report[..2].copy_from_slice(&[0x80, 0x01]);
    wire.write(&report).ok()?;
    for _ in 0..10 {
        let mut answer = [0; 512];
        let len = wire.read(&mut answer, Duration::from_millis(50)).ok()?;
        if len >= 10 && answer[..2] == [0x81, 0x01] {
            return Some(answer[4..10].iter().rev().map(|b| format!("{b:02x}")).collect());
        }
    }
    None
}

/// Switches everything on. Takes about half a second.
pub fn start(wire: &mut dyn Wire, usb: bool) -> Result<Calibration, String> {
    let len = if usb { LEN } else { BLUETOOTH_LEN };
    if usb {
        // Greeting, faster connection, greeting again, and: stay with the cable.
        for step in [2, 3, 2, 4] {
            let mut report = [0; LEN];
            report[..2].copy_from_slice(&[0x80, step]);
            wire.write(&report)?;
            let mut answer = [0; 512];
            wire.read(&mut answer, Duration::from_millis(50))?;
        }
    }
    let mut counter = 0;
    let mut ask = |number: u8, data: &[u8]| ask(wire, len, &mut counter, number, data);
    ask(0x03, &[FULL_REPORT])?;
    // Nothing of this is needed for the buttons: motion, its range, vibration and a light.
    for (number, data) in [(0x40, &[1][..]), (0x41, &[3, 0, 0, 0]), (0x48, &[1]), (0x30, &[1])] {
        let _ = ask(number, data);
    }
    let mut memory = |place: u16, len: u8| {
        let [low, high] = place.to_le_bytes();
        ask(0x10, &[low, high, 0, 0, len]).ok().map(|a| a[20..20 + usize::from(len)].to_vec())
    };
    // What the user measured on a Switch counts more than what the factory did.
    let mut stick = |mark: u16, factory: u16| {
        let own = memory(mark, 2).is_some_and(|m| m == [0xB2, 0xA1]);
        let data = memory(if own { mark + 2 } else { factory }, 9)?;
        Some([pair(&data[..3]), pair(&data[3..6]), pair(&data[6..9])])
    };
    let left = stick(0x8010, 0x603D);
    let right = stick(0x801B, 0x6046);
    let axis = |numbers: Option<[[u16; 2]; 3]>, [center, below, above]: [usize; 3]| {
        let one = |i: usize| numbers.map_or(USUAL, |n| Axis::new(n[center][i], n[below][i], n[above][i]));
        [one(0), one(1)]
    };
    Ok(Calibration([axis(left, [1, 2, 0]), axis(right, [0, 1, 2])]))
}

const RIGHT: [(u8, Button); 6] = [
    // By place, not by letter: B is where a PlayStation controller has its cross.
    (0x01, Button::Square),
    (0x02, Button::Triangle),
    (0x04, Button::Cross),
    (0x08, Button::Circle),
    (0x40, Button::R1),
    (0x80, Button::R2),
];
const MIDDLE: [(u8, Button); 6] = [
    (0x01, Button::Share),
    (0x02, Button::Options),
    (0x04, Button::R3),
    (0x08, Button::L3),
    (0x10, Button::Ps),
    (0x20, Button::Touchpad),
];
const LEFT: [(u8, Button); 6] = [
    (0x01, Button::Down),
    (0x02, Button::Up),
    (0x04, Button::Right),
    (0x08, Button::Left),
    (0x40, Button::L1),
    (0x80, Button::L2),
];

pub fn parse(calibration: &Calibration, r: &[u8]) -> Result<State, ParseError> {
    let id = *r.first().ok_or(ParseError::TooShort(0))?;
    if !matches!(id, FULL_REPORT | ANSWER_REPORT) {
        return Err(ParseError::UnknownReport(id));
    }
    if r.len() < 49 {
        return Err(ParseError::TooShort(r.len()));
    }
    let mut buttons = Buttons::NONE;
    for (byte, names) in [(r[3], RIGHT), (r[4], MIDDLE), (r[5], LEFT)] {
        names.iter().filter(|(bit, _)| byte & bit != 0).for_each(|(_, b)| buttons.insert(*b));
    }
    let stick = |raw: &[u8], [x, y]: [Axis; 2]| {
        let [raw_x, raw_y] = pair(raw);
        // Up is more here, and less on the others.
        [x.share(raw_x), -y.share(raw_y)].map(|v| (128.0 + v * 127.5).round().clamp(0.0, 255.0) as u8)
    };
    let [left_x, left_y] = stick(&r[6..9], calibration.0[0]);
    let [right_x, right_y] = stick(&r[9..12], calibration.0[1]);
    let full = |b: Button| if buttons.contains(b) { 255 } else { 0 };
    let mut state = State {
        left_x,
        left_y,
        right_x,
        right_y,
        l2: full(Button::L2),
        r2: full(Button::R2),
        buttons,
        battery: Some(Battery { percent: (r[2] >> 5) * 25, charging: r[2] & 0x10 != 0 }),
        ..Default::default()
    };
    state.battery = state.battery.map(|b| Battery { percent: b.percent.clamp(5, 100), ..b });
    if id == FULL_REPORT {
        // Three measurements, the last one is the newest. Turned into how a PS4 controller counts.
        let accel = axes(&r[37..43]).map(i32::from);
        let gyro = axes(&r[43..49]).map(|v| f32::from(v) * 0.070 * GYRO_PER_DEGREE);
        let short = |v: i32| v.clamp(-32768, 32767) as i16;
        state.accel = [short(-2 * accel[1]), short(2 * accel[2]), short(-2 * accel[0])];
        state.gyro = [-gyro[1] as i16, gyro[2] as i16, -gyro[0] as i16];
    }
    Ok(state)
}

/// How one motor is told its strength.
fn motor(strength: u8) -> [u8; 4] {
    let share = f32::from(strength) / 255.0;
    // The controller counts loudness, not strength.
    let level = match share {
        _ if share > 0.23 => (share * 8.7).log2() * 32.0,
        _ if share > 0.12 => (share * 17.0).log2() * 16.0,
        _ => share * 130.0,
    };
    let level = if strength == 0 { 0 } else { (level.round() as u16).clamp(1, 100) };
    let low = (level & 1) << 15 | (0x40 + level / 2);
    // 320 Hz for the high part and 160 Hz for the low one.
    [0x00, 0x01 + 2 * level as u8, 0x40 + (low >> 8) as u8, low as u8]
}

pub fn vibrate(strong: u8, weak: u8, usb: bool, counter: usize) -> Vec<u8> {
    let mut report = vec![0x10, counter as u8 & 0x0F];
    report.extend(motor(strong));
    report.extend(motor(weak));
    report.resize(if usb { LEN } else { BLUETOOTH_LEN }, 0);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> [u8; 64] {
        let mut r = [0; 64];
        r[0] = FULL_REPORT;
        r[2] = 0x60;
        // 2048 on every axis.
        r[6..12].copy_from_slice(&[0x00, 0x08, 0x80, 0x00, 0x08, 0x80]);
        r
    }

    #[test]
    fn sticks_buttons_and_battery() {
        let c = Calibration::default();
        let s = parse(&c, &idle()).unwrap();
        assert_eq!([s.left_x, s.left_y, s.right_x, s.right_y], [128; 4]);
        assert_eq!((s.buttons, s.battery), (Buttons::NONE, Some(Battery { percent: 75, charging: false })));
        let mut r = idle();
        r[3..6].copy_from_slice(&[0x84, 0x20, 0x02]);
        // Left stick all the way to the right and up.
        r[6..9].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        let s = parse(&c, &r).unwrap();
        assert_eq!(s.buttons.names(), ["Cross", "R2", "Touchpad", "Up"]);
        assert_eq!((s.left_x, s.left_y, s.r2), (255, 1, 255));
        for (table, byte) in [(RIGHT, 3), (MIDDLE, 4), (LEFT, 5)] {
            for (bit, button) in table {
                let mut r = idle();
                r[byte] = bit;
                assert_eq!(parse(&c, &r).unwrap().buttons.names(), [button.name()]);
            }
        }
        assert!(parse(&c, &[0x3F; 64]).is_err() && parse(&c, &idle()[..40]).is_err());
    }

    #[test]
    fn motion_counts_like_a_ps4_controller() {
        let mut r = idle();
        // Lying flat: 1 g is 4096 here.
        r[41..43].copy_from_slice(&4096i16.to_le_bytes());
        r[45..47].copy_from_slice(&(-1000i16).to_le_bytes());
        let s = parse(&Calibration::default(), &r).unwrap();
        assert_eq!(s.accel, [0, 8192, 0]);
        // -1000 is 70 degrees per second.
        assert!((s.gyro[0] - 1148).abs() <= 1, "{:?}", s.gyro);
    }

    #[test]
    fn vibration() {
        assert_eq!(motor(0), [0x00, 0x01, 0x40, 0x40]);
        assert_eq!(motor(255), [0x00, 0xC9, 0x40, 0x72]);
        let level = |s| motor(s)[1];
        assert!((1..=255).all(|s| level(s) >= level(s - 1)));
        assert_eq!(vibrate(255, 0, false, 17)[..3], [0x10, 1, 0x00]);
    }

    /// Answers like a controller, but leaves out every third answer.
    struct Fake {
        asked: Vec<u8>,
        answer: Option<Vec<u8>>,
        count: usize,
    }

    impl Wire for Fake {
        fn write(&mut self, r: &[u8]) -> Result<(), String> {
            let mut a = vec![0; 64];
            if r[0] == 0x80 {
                a[..10].copy_from_slice(&[0x81, r[1], 0, 3, 0xAF, 0xBE, 1, 2, 3, 4]);
            } else {
                self.asked.push(r[10]);
                self.count += 1;
                if self.count % 3 == 0 {
                    return Ok(());
                }
                (a[0], a[14]) = (ANSWER_REPORT, r[10]);
                let place = u16::from_le_bytes([r[11], r[12]]);
                if r[10] == 0x10 && place == 0x603D {
                    // Above 1500 and 1400, centre 2000 and 2100, below 1450 and 1350.
                    let numbers = [[1500u16, 1400], [2000, 2100], [1450, 1350]];
                    for (i, [x, y]) in numbers.into_iter().enumerate() {
                        let raw = [x as u8, (x >> 8 | (y & 15) << 4) as u8, (y >> 4) as u8];
                        a[20 + 3 * i..23 + 3 * i].copy_from_slice(&raw);
                    }
                }
            }
            self.answer = Some(a);
            Ok(())
        }

        fn read(&mut self, r: &mut [u8], _: Duration) -> Result<usize, String> {
            // Without an answer there are normal reports.
            let a = self.answer.take().unwrap_or(idle().to_vec());
            r[..a.len()].copy_from_slice(&a);
            Ok(a.len())
        }
    }

    #[test]
    fn starts_and_reads_the_calibration_even_if_answers_get_lost() {
        let mut fake = Fake { asked: vec![], answer: None, count: 0 };
        assert_eq!(address(&mut fake).unwrap(), "04030201beaf");
        let c = start(&mut fake, true).unwrap();
        let axis = |center, below, above| Axis { center, below, above };
        assert_eq!(c.0, [[axis(2000, 1450, 1500), axis(2100, 1350, 1400)], [USUAL; 2]]);
        assert!([0x03, 0x40, 0x48, 0x10].iter().all(|n| fake.asked.contains(n)));
    }
}
