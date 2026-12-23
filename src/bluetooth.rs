//! Turns a controller off by ending its Bluetooth connection.

use windows_sys::Win32::Devices::Bluetooth::{
    BluetoothFindFirstRadio, BluetoothFindNextRadio, BluetoothFindRadioClose, BLUETOOTH_FIND_RADIO_PARAMS,
};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::IO::DeviceIoControl;

/// From bthioctl.h, which windows-sys does not have.
const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;

/// The address as the driver wants it, from twelve hexadecimal digits.
fn parse(address: &str) -> Option<u64> {
    (address.len() == 12).then(|| u64::from_str_radix(address, 16).ok()).flatten()
}

/// Asks every Bluetooth radio, because only one of them knows the controller.
pub fn disconnect(address: &str) -> bool {
    let Some(address) = parse(address) else { return false };
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut done = false;
    // SAFETY: all pointers are to live variables of the right size, and every handle that is
    // handed out is closed once.
    unsafe {
        let mut radio = std::ptr::null_mut();
        let search = BluetoothFindFirstRadio(&params, &mut radio);
        if search.is_null() {
            return false;
        }
        loop {
            let mut returned = 0;
            let (input, size) = (std::ptr::from_ref(&address).cast(), std::mem::size_of::<u64>() as u32);
            let none = std::ptr::null_mut();
            done |= DeviceIoControl(radio, IOCTL_BTH_DISCONNECT_DEVICE, input, size, none, 0, &mut returned, none.cast()) != 0;
            CloseHandle(radio);
            if done || BluetoothFindNextRadio(search, &mut radio) == 0 {
                break;
            }
        }
        BluetoothFindRadioClose(search);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_addresses_are_used() {
        assert_eq!(parse("0123456789ab"), Some(0x0123_4567_89AB));
        assert_eq!([parse("054c-09cc"), parse("0123456789xy"), parse("")], [None; 3]);
        assert!(!disconnect("054c-09cc"));
    }
}
