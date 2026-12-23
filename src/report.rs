//! Parser for DualShock 4 and DualSense input reports. No I/O here. The Switch controller is
//! in `switch`, because its reports only make sense together with its calibration.

use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Model {
    DualShock4,
    DualSense,
    SwitchPro,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    Usb,
    Bluetooth,
}

macro_rules! buttons {
    ($($variant:ident $name:literal),* $(,)?) => {
        /// A control that is either pressed or not. The discriminant is its bit in `Buttons`.
        #[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Button { $($variant),* }

        impl Button {
            pub const ALL: &'static [Button] = &[$(Button::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Button::$variant => $name),* }
            }
        }
    };
}

// The first 15 are in report order: face buttons, then two whole bytes.
buttons! {
    Square "Square", Cross "Cross", Circle "Circle", Triangle "Triangle",
    L1 "L1", R1 "R1", L2 "L2", R2 "R2", Share "Share", Options "Options", L3 "L3", R3 "R3",
    Ps "PS", Touchpad "Touchpad", Mute "Mute",
    Up "Up", Down "Down", Left "Left", Right "Right",
    // No controller reports the rest as buttons; `mapping` finds out when they are pressed.
    LeftStickUp "Left stick up", LeftStickDown "Left stick down",
    LeftStickLeft "Left stick left", LeftStickRight "Left stick right",
    RightStickUp "Right stick up", RightStickDown "Right stick down",
    RightStickLeft "Right stick left", RightStickRight "Right stick right",
    TouchLeft "Touchpad left half", TouchRight "Touchpad right half",
    TouchUpper "Touchpad upper edge", TouchTwo "Touchpad with two fingers",
    SwipeUp "Swipe up", SwipeDown "Swipe down", SwipeLeft "Swipe left", SwipeRight "Swipe right",
    TiltUp "Tilt up", TiltDown "Tilt down", TiltLeft "Tilt left", TiltRight "Tilt right",
    // Several buttons together; the profile says which.
    Together1 "Together 1", Together2 "Together 2", Together3 "Together 3", Together4 "Together 4",
}

impl Button {
    /// The ones that can be seen on a controller.
    pub const REAL: &'static [Button] = Button::ALL.split_at(19).0;
    /// Movements that can work like buttons, and at the end several buttons together.
    pub const EXTRA: &'static [Button] = Button::ALL.split_at(19).1;
    pub const TOGETHER: &'static [Button] = Button::ALL.split_at(39).1;
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Buttons(u64);

impl Buttons {
    pub const NONE: Buttons = Buttons(0);

    pub fn contains(self, button: Button) -> bool {
        self.0 & (1 << button as u64) != 0
    }

    pub fn count(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn union(self, other: Buttons) -> Buttons {
        Buttons(self.0 | other.0)
    }

    pub fn insert(&mut self, button: Button) {
        self.0 |= 1 << button as u64;
    }

    pub fn remove(&mut self, button: Button) {
        self.0 &= !(1 << button as u64);
    }

    pub fn names(self) -> Vec<&'static str> {
        let pressed = Button::ALL.iter().filter(|b| self.contains(**b));
        pressed.map(|b| b.name()).collect()
    }

    /// `raw` is the three button bytes, starting with the d-pad and face buttons.
    fn parse(raw: &[u8], model: Model) -> Buttons {
        // On the DualShock 4 the rest of the third byte is a counter.
        let special = match model {
            Model::DualSense => raw[2] & 0b111,
            _ => raw[2] & 0b011,
        };
        let face = u64::from(raw[0] >> 4);
        let mut buttons = Buttons(face | u64::from(raw[1]) << 4 | u64::from(special) << 12);
        // Clock position: 0 = up, 2 = right, 4 = down, 6 = left, 8 = released.
        let hat = raw[0] & 0x0F;
        for (button, pressed) in [
            (Button::Up, matches!(hat, 7 | 0 | 1)),
            (Button::Right, matches!(hat, 1..=3)),
            (Button::Down, matches!(hat, 3..=5)),
            (Button::Left, matches!(hat, 5..=7)),
        ] {
            if pressed {
                buttons.insert(button);
            }
        }
        buttons
    }
}

/// A finger on the touchpad. The id stays the same until it is lifted.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Touch {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

impl Touch {
    fn parse(raw: &[u8]) -> Option<Touch> {
        // The top bit is set while there is no contact.
        (raw[0] & 0x80 == 0).then(|| Touch {
            id: raw[0],
            x: u16::from(raw[1]) | u16::from(raw[2] & 0x0F) << 8,
            y: u16::from(raw[2] >> 4) | u16::from(raw[3]) << 4,
        })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Controls of the controller. Sticks are 0..=255 with 128 as centre; Y grows downwards.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub left_x: u8,
    pub left_y: u8,
    pub right_x: u8,
    pub right_y: u8,
    pub l2: u8,
    pub r2: u8,
    pub buttons: Buttons,
    /// Raw pitch, yaw and roll speed; see `GYRO_PER_DEGREE`.
    pub gyro: [i16; 3],
    /// Raw pull on the x, y and z axis; see `ACCEL_PER_G`.
    pub accel: [i16; 3],
    /// `None` when the report says nothing about the touchpad.
    pub touch: Option<[Option<Touch>; 2]>,
    /// `None` when unknown.
    pub battery: Option<Battery>,
    /// When the controller made this report, which says more than when it arrived.
    pub clock: Option<Clock>,
}

/// The time by the clock in the controller. It begins again after it has reached `most`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    pub ticks: u32,
    pub most: u32,
    pub nanoseconds_per_tick: u32,
}

impl Clock {
    pub fn seconds_since(self, earlier: Clock) -> f32 {
        let ticks = self.ticks.wrapping_sub(earlier.ticks) & self.most;
        (f64::from(ticks) * f64::from(self.nanoseconds_per_tick) * 1e-9) as f32
    }
}

/// Nominal raw gyro units per degree per second. Factory calibration is not applied.
pub const GYRO_PER_DEGREE: f32 = 16.4;
/// Raw units for the pull of the earth.
pub const ACCEL_PER_G: f32 = 8192.0;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    TooShort(usize),
    UnknownReport(u8),
    BadChecksum,
}

/// Length of a full Bluetooth report; the last four bytes are a checksum.
pub const BLUETOOTH_LEN: usize = 78;
/// First byte fed to the checksum, for input and for output reports.
const CRC_INPUT: u8 = 0xA1;
pub const CRC_OUTPUT: u8 = 0xA2;

/// Parses an input report, with the report id as first byte.
/// Sony's wireless adapter goes on reporting while its controller is off, and says so here.
pub fn adapter_is_empty(report: &[u8]) -> bool {
    report.first() == Some(&0x01) && report.get(31).is_some_and(|b| b & 0x04 != 0)
}

pub fn parse(model: Model, connection: Connection, report: &[u8]) -> Result<State, ParseError> {
    use {Connection::*, Model::*};
    let id = *report.first().ok_or(ParseError::TooShort(0))?;
    let need = |len| if report.len() < len { Err(ParseError::TooShort(report.len())) } else { Ok(()) };
    match (model, connection, id) {
        (DualShock4, Usb, 0x01) => {
            need(64)?;
            Ok(parse_dualshock4(&report[1..]))
        }
        (DualSense, Usb, 0x01) => {
            need(64)?;
            Ok(parse_dualsense(&report[1..]))
        }
        (DualShock4, Bluetooth, 0x11) => {
            check_bluetooth(report)?;
            Ok(parse_dualshock4(&report[3..]))
        }
        (DualSense, Bluetooth, 0x31) => {
            check_bluetooth(report)?;
            Ok(parse_dualsense(&report[2..]))
        }
        // Sent by both models until they are switched to full reports.
        (_, Bluetooth, 0x01) => {
            need(10)?;
            Ok(parse_basic(&report[1..], DualShock4))
        }
        _ => Err(ParseError::UnknownReport(id)),
    }
}

fn check_bluetooth(report: &[u8]) -> Result<(), ParseError> {
    if report.len() < BLUETOOTH_LEN {
        return Err(ParseError::TooShort(report.len()));
    }
    let (data, crc) = report[..BLUETOOTH_LEN].split_at(BLUETOOTH_LEN - 4);
    if crc32(CRC_INPUT, data).to_le_bytes() != crc {
        return Err(ParseError::BadChecksum);
    }
    Ok(())
}

/// CRC-32 as used by zlib, over `first` followed by `data`.
pub fn crc32(first: u8, data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in std::iter::once(&first).chain(data) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Three numbers of two bytes.
pub fn axes(raw: &[u8]) -> [i16; 3] {
    [0, 2, 4].map(|i| i16::from_le_bytes([raw[i], raw[i + 1]]))
}

fn parse_basic(d: &[u8], model: Model) -> State {
    State {
        left_x: d[0],
        left_y: d[1],
        right_x: d[2],
        right_y: d[3],
        buttons: Buttons::parse(&d[4..7], model),
        l2: d[7],
        r2: d[8],
        ..Default::default()
    }
}

fn parse_dualshock4(d: &[u8]) -> State {
    let level = d[29] & 0x0F;
    let cable = d[29] & 0x10 != 0;
    let battery = match (cable, level) {
        (_, 0..=9) => Some(Battery { percent: level * 10 + 5, charging: cable }),
        (true, 10) => Some(Battery { percent: 100, charging: true }),
        (true, 11) => Some(Battery { percent: 100, charging: false }),
        (false, _) => Some(Battery { percent: 100, charging: false }),
        // The controller reports a charging error.
        (true, _) => None,
    };
    // Several touch reports can be queued up; the last one is the newest.
    let touch = match usize::from(d[32]) {
        count @ 1..=3 => {
            let points = &d[34 + (count - 1) * 9..];
            Some([Touch::parse(&points[0..4]), Touch::parse(&points[4..8])])
        }
        _ => None,
    };
    State {
        gyro: axes(&d[12..18]),
        accel: axes(&d[18..24]),
        touch,
        battery,
        clock: Some(Clock { ticks: u16::from_le_bytes([d[9], d[10]]).into(), most: 0xFFFF, nanoseconds_per_tick: 5333 }),
        ..parse_basic(d, Model::DualShock4)
    }
}

fn parse_dualsense(d: &[u8]) -> State {
    let percent = ((d[52] & 0x0F) * 10 + 5).min(100);
    let battery = match d[52] >> 4 {
        0 => Some(Battery { percent, charging: false }),
        1 => Some(Battery { percent, charging: true }),
        2 => Some(Battery { percent: 100, charging: false }),
        _ => None,
    };
    State {
        left_x: d[0],
        left_y: d[1],
        right_x: d[2],
        right_y: d[3],
        l2: d[4],
        r2: d[5],
        buttons: Buttons::parse(&d[7..10], Model::DualSense),
        gyro: axes(&d[15..21]),
        accel: axes(&d[21..27]),
        touch: Some([Touch::parse(&d[32..36]), Touch::parse(&d[36..40])]),
        battery,
        clock: Some(Clock { ticks: u32::from_le_bytes([d[27], d[28], d[29], d[30]]), most: u32::MAX, nanoseconds_per_tick: 333 }),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use {Connection::*, Model::*};

    /// Idle USB report.
    pub fn idle(model: Model) -> [u8; 64] {
        let mut r = [0; 64];
        r[..5].copy_from_slice(&[0x01, 128, 128, 128, 128]);
        match model {
            DualShock4 => r[5] = 0x08,
            _ => {
                r[8] = 0x08;
                r[33] = 0x80;
                r[37] = 0x80;
            }
        }
        r
    }

    /// Wraps the data of a USB report the way the controller sends it over Bluetooth.
    fn over_bluetooth(model: Model, usb: &[u8; 64]) -> Vec<u8> {
        let (id, start) = match model {
            DualShock4 => (0x11, 3),
            _ => (0x31, 2),
        };
        let mut r = vec![0; BLUETOOTH_LEN];
        r[0] = id;
        r[start..start + 63].copy_from_slice(&usb[1..]);
        let crc = crc32(CRC_INPUT, &r[..74]).to_le_bytes();
        r[74..].copy_from_slice(&crc);
        r
    }

    fn names(model: Model, byte: usize, value: u8) -> Vec<&'static str> {
        let mut r = idle(model);
        r[byte] = value;
        parse(model, Usb, &r).unwrap().buttons.names()
    }

    #[test]
    fn the_adapter_says_when_its_controller_is_off() {
        let mut report = idle(Model::DualShock4);
        report[31] = 0;
        assert!(!adapter_is_empty(&report) && !adapter_is_empty(&[]) && !adapter_is_empty(&[1; 9]));
        report[31] = 0x04;
        assert!(adapter_is_empty(&report));
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc32(b'1', b"23456789"), 0xCBF4_3926);
    }

    #[test]
    fn idle_reports_have_nothing_pressed() {
        for model in [DualShock4, DualSense] {
            let s = parse(model, Usb, &idle(model)).unwrap();
            assert_eq!(s.buttons, Buttons::default());
            assert_eq!([s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2], [128, 128, 128, 128, 0, 0]);
            assert_eq!(s.gyro, [0; 3]);
            assert_eq!(s.touch.unwrap_or_default(), [None, None]);
        }
    }

    #[test]
    fn every_button_bit_maps_to_one_button() {
        for (model, first) in [(DualShock4, 5), (DualSense, 8)] {
            for (bit, name) in ["Square", "Cross", "Circle", "Triangle"].iter().enumerate() {
                assert_eq!(names(model, first, 0x08 | 0x10 << bit), [*name]);
            }
            let second = ["L1", "R1", "L2", "R2", "Share", "Options", "L3", "R3"];
            for (bit, name) in second.iter().enumerate() {
                assert_eq!(names(model, first + 1, 1 << bit), [*name]);
            }
            assert_eq!(names(model, first + 2, 1), ["PS"]);
            assert_eq!(names(model, first + 2, 2), ["Touchpad"]);
        }
        assert_eq!(names(DualSense, 10, 4), ["Mute"]);
        assert!(names(DualShock4, 7, 0xFC).is_empty(), "counter bits are not buttons");
    }

    #[test]
    fn dpad_covers_all_positions() {
        let expected: [&[&str]; 9] = [
            &["Up"],
            &["Up", "Right"],
            &["Right"],
            &["Down", "Right"],
            &["Down"],
            &["Down", "Left"],
            &["Left"],
            &["Up", "Left"],
            &[],
        ];
        for (hat, want) in expected.iter().enumerate() {
            assert_eq!(names(DualShock4, 5, hat as u8), *want);
            assert_eq!(names(DualSense, 8, hat as u8), *want);
        }
    }

    #[test]
    fn analog_values_come_from_their_own_bytes() {
        let mut r = idle(DualShock4);
        r[1..5].copy_from_slice(&[1, 2, 3, 4]);
        r[8..10].copy_from_slice(&[5, 6]);
        let s = parse(DualShock4, Usb, &r).unwrap();
        assert_eq!([s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2], [1, 2, 3, 4, 5, 6]);

        let mut r = idle(DualSense);
        r[1..7].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        let s = parse(DualSense, Usb, &r).unwrap();
        assert_eq!([s.left_x, s.left_y, s.right_x, s.right_y, s.l2, s.r2], [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn motion_and_touch() {
        // Finger 5 at x = 0x312, y = 0x2A4; the second finger is up.
        let touch = [0x05, 0x12, 0x43, 0x2A, 0x80, 0, 0, 0];
        let want = Some([Some(Touch { id: 5, x: 0x312, y: 0x2A4 }), None]);
        let gyro = [0x01, 0x00, 0xFF, 0xFF, 0x00, 0x80];

        let mut r = idle(DualShock4);
        r[13..19].copy_from_slice(&gyro);
        r[19..25].copy_from_slice(&[2, 0, 0xFE, 0xFF, 0, 0x20]);
        r[33] = 1;
        r[35..43].copy_from_slice(&touch);
        let s = parse(DualShock4, Usb, &r).unwrap();
        assert_eq!((s.gyro, s.accel, s.touch), ([1, -1, -32768], [2, -2, 8192], want));

        // With two queued reports the second one counts.
        r[33] = 2;
        r[35..39].copy_from_slice(&[0x05, 0, 0, 0]);
        r[44..52].copy_from_slice(&touch);
        assert_eq!(parse(DualShock4, Usb, &r).unwrap().touch, want);

        let mut r = idle(DualSense);
        r[16..22].copy_from_slice(&gyro);
        r[22..28].copy_from_slice(&[2, 0, 0xFE, 0xFF, 0, 0x20]);
        r[33..41].copy_from_slice(&touch);
        let s = parse(DualSense, Usb, &r).unwrap();
        assert_eq!((s.gyro, s.accel, s.touch), ([1, -1, -32768], [2, -2, 8192], want));
    }

    #[test]
    fn battery() {
        let level = |model, byte, value| {
            let mut r = idle(model);
            r[byte] = value;
            parse(model, Usb, &r).unwrap().battery.map(|b| (b.percent, b.charging))
        };
        assert_eq!(level(DualShock4, 30, 0x03), Some((35, false)));
        assert_eq!(level(DualShock4, 30, 0x13), Some((35, true)));
        assert_eq!(level(DualShock4, 30, 0x1B), Some((100, false)));
        assert_eq!(level(DualShock4, 30, 0x1E), None);
        assert_eq!(level(DualSense, 53, 0x07), Some((75, false)));
        assert_eq!(level(DualSense, 53, 0x1A), Some((100, true)));
        assert_eq!(level(DualSense, 53, 0x2A), Some((100, false)));
        assert_eq!(level(DualSense, 53, 0xF0), None);
    }

    #[test]
    fn bluetooth_carries_the_same_data() {
        for model in [DualShock4, DualSense] {
            let mut usb = idle(model);
            for (i, byte) in usb.iter_mut().enumerate().skip(1) {
                *byte = i as u8;
            }
            usb[33] = 1;
            let mut bt = over_bluetooth(model, &usb);
            // Windows pads reads up to the longest report.
            bt.resize(128, 0);
            assert_eq!(parse(model, Bluetooth, &bt), parse(model, Usb, &usb));
            bt[10] ^= 1;
            assert_eq!(parse(model, Bluetooth, &bt), Err(ParseError::BadChecksum));
        }
    }

    #[test]
    fn basic_bluetooth_report() {
        let r = [0x01, 1, 2, 3, 4, 0x28, 0x01, 0, 5, 6];
        for model in [DualShock4, DualSense] {
            let s = parse(model, Bluetooth, &r).unwrap();
            assert_eq!(s.buttons.names(), ["Cross", "L1"]);
            assert_eq!((s.left_x, s.l2, s.r2, s.battery, s.touch), (1, 5, 6, None, None));
        }
    }

    #[test]
    fn rejects_short_and_foreign_reports() {
        assert_eq!(parse(DualShock4, Usb, &[]), Err(ParseError::TooShort(0)));
        assert_eq!(parse(DualShock4, Usb, &idle(DualShock4)[..63]), Err(ParseError::TooShort(63)));
        assert_eq!(parse(DualShock4, Usb, &[0x11; 78]), Err(ParseError::UnknownReport(0x11)));
        assert_eq!(parse(DualSense, Bluetooth, &[0x31; 40]), Err(ParseError::TooShort(40)));
    }
}
