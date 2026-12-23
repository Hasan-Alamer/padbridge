//! Builds the reports that set rumble and lightbar colour of PlayStation controllers; the ones
//! of the Switch controller are in `switch`. No I/O here.

use crate::profile::Feel;
use crate::report::{crc32, Connection, Model, BLUETOOTH_LEN, CRC_OUTPUT};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Left, heavy motor.
    pub strong: u8,
    /// Right, light motor.
    pub weak: u8,
    pub color: [u8; 3],
    /// Only a PS5 controller can do this.
    pub feel: Feel,
}

/// The mode of a trigger motor and its numbers: where it starts, where it ends, how strong.
fn trigger(feel: Feel) -> [u8; 4] {
    match feel {
        Feel::Off => [0x05, 0, 0, 0],
        Feel::Firm => [0x01, 0x20, 0x90, 0],
        Feel::Click => [0x02, 0x40, 0x90, 0xC0],
    }
}

/// `first` must be set on the first report after connecting; `sequence` counts reports.
pub fn build(model: Model, connection: Connection, o: &Output, first: bool, sequence: u8) -> Vec<u8> {
    let (mut report, start) = match (model, connection) {
        (Model::DualShock4, Connection::Usb) => (vec![0x05], 1),
        (_, Connection::Usb) => (vec![0x02], 1),
        // 0xC0: this is a HID report with a checksum. 4: reporting interval in ms.
        (Model::DualShock4, Connection::Bluetooth) => (vec![0x11, 0xC0 | 4, 0], 3),
        (_, Connection::Bluetooth) => (vec![0x31, sequence << 4, 0x10], 3),
    };
    let len = match (model, connection) {
        (Model::DualShock4, Connection::Usb) => 32,
        (_, Connection::Usb) => 48,
        (_, Connection::Bluetooth) => BLUETOOTH_LEN,
    };
    report.resize(len, 0);
    let d = &mut report[start..];
    match model {
        Model::DualShock4 => {
            // Rumble, lightbar colour, and lightbar blinking (left at zero: off).
            d[0] = 0x01 | 0x02 | 0x04;
            d[3] = o.weak;
            d[4] = o.strong;
            d[5..8].copy_from_slice(&o.color);
        }
        _ => {
            // Rumble like a DualShock 4 instead of audio haptics, and both triggers.
            d[0] = 0x01 | 0x02 | 0x04 | 0x08;
            d[10..14].copy_from_slice(&trigger(o.feel));
            d[21..25].copy_from_slice(&trigger(o.feel));
            d[1] = 0x04; // lightbar colour
            d[2] = o.weak;
            d[3] = o.strong;
            if first {
                // Over Bluetooth the lightbar ignores colours until its start animation is ended.
                d[38] = 0x02;
                d[41] = 0x02;
            }
            d[44..47].copy_from_slice(&o.color);
        }
    }
    if connection == Connection::Bluetooth {
        let end = BLUETOOTH_LEN - 4;
        let crc = crc32(CRC_OUTPUT, &report[..end]).to_le_bytes();
        report[end..].copy_from_slice(&crc);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use {Connection::*, Model::*};

    const O: Output = Output { strong: 200, weak: 100, color: [1, 2, 3], feel: Feel::Click };

    #[test]
    fn dualshock4_usb() {
        let r = build(DualShock4, Usb, &O, true, 0);
        assert_eq!(r.len(), 32);
        assert_eq!(r[..11], [0x05, 0x07, 0, 0, 100, 200, 1, 2, 3, 0, 0]);
    }

    #[test]
    fn dualsense_usb() {
        let r = build(DualSense, Usb, &O, false, 0);
        assert_eq!(r.len(), 48);
        assert_eq!(r[..5], [0x02, 0x0F, 0x04, 100, 200]);
        assert_eq!((&r[11..15], &r[22..26]), (&trigger(Feel::Click)[..], &trigger(Feel::Click)[..]));
        assert_eq!(r[45..48], [1, 2, 3]);
        assert_eq!((r[39], r[42]), (0, 0));
        let r = build(DualSense, Usb, &O, true, 0);
        assert_eq!((r[39], r[42]), (2, 2));
    }

    #[test]
    fn bluetooth_reports_have_a_checksum() {
        let ds4 = build(DualShock4, Bluetooth, &O, true, 0);
        assert_eq!(ds4[..11], [0x11, 0xC4, 0, 0x07, 0, 0, 100, 200, 1, 2, 3]);
        let ds5 = build(DualSense, Bluetooth, &O, false, 18);
        assert_eq!(ds5[..7], [0x31, 0x20, 0x10, 0x0F, 0x04, 100, 200]);
        assert_eq!(ds5[47..50], [1, 2, 3]);
        for r in [ds4, ds5] {
            assert_eq!(r.len(), 78);
            assert_eq!(r[74..], crc32(CRC_OUTPUT, &r[..74]).to_le_bytes());
        }
    }
}
