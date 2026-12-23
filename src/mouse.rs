//! Sends mouse and keyboard input to Windows.

use crate::keys;
use crate::mapping::Frame;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MOUSE_EVENT_FLAGS,
};

pub trait Mouse {
    fn event(&mut self, dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS);
    /// Turns the wheel; 120 is one notch up.
    fn wheel(&mut self, amount: i32);
    /// Presses or releases the button at the side that goes back, or the one that goes forward.
    fn side(&mut self, _forward: bool, _down: bool) {}
    /// Presses or releases a keyboard key.
    fn key(&mut self, code: u16, down: bool);
    /// The controller has told something, `waited` seconds after the time before. By its own
    /// clock, if that is known, it was `own` seconds. The movement in it comes after this.
    fn report(&mut self, _waited: f32, _own: Option<f32>) {}
}

pub struct WindowsMouse;

impl Mouse for WindowsMouse {
    fn event(&mut self, dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) {
        let mi = MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        send_input(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
    }

    fn wheel(&mut self, amount: i32) {
        let mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: amount as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 };
        send_input(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
    }

    fn side(&mut self, forward: bool, down: bool) {
        let flags = if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP };
        let mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: if forward { 2 } else { 1 }, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        send_input(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
    }

    fn key(&mut self, code: u16, down: bool) {
        // Many games only look at the scan code.
        // SAFETY: only looks up a number.
        let scan = match code {
            // Windows answers with the code that only holds together with Alt.
            keys::PRINT_SCREEN => 0x37,
            _ => (unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_VSC) }) as u16,
        };
        // Players of music look at the other one.
        let media = keys::is_media(code);
        let mut flags = if media { 0 } else { KEYEVENTF_SCANCODE };
        if keys::is_extended(code) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        let ki = KEYBDINPUT { wVk: if media { code } else { 0 }, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        send_input(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } });
    }
}

fn send_input(input: INPUT) {
    // SAFETY: one valid INPUT is passed, with its size. Windows refuses input while a
    // window with higher rights is in front; there is nothing useful to do then.
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
}

/// Sends what changed between two frames, plus the movement of the new one.
pub fn send(mouse: &mut dyn Mouse, old: &Frame, new: &Frame) {
    let mut flags = 0;
    if new.mouse_move != (0, 0) {
        flags |= MOUSEEVENTF_MOVE;
    }
    for (was, is, down, up) in [
        (old.mouse_left, new.mouse_left, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        (old.mouse_right, new.mouse_right, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        (old.mouse_middle, new.mouse_middle, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    ] {
        match (was, is) {
            (false, true) => flags |= down,
            (true, false) => flags |= up,
            _ => {}
        }
    }
    if flags != 0 {
        mouse.event(new.mouse_move.0, new.mouse_move.1, flags);
    }
    for (was, is, forward) in [(old.mouse_back, new.mouse_back, false), (old.mouse_forward, new.mouse_forward, true)] {
        if was != is {
            mouse.side(forward, is);
        }
    }
    if new.wheel != 0 {
        mouse.wheel(new.wheel);
    }
    if old.keys != new.keys {
        // Alt and Windows first, so that the key after them arrives as a shortcut.
        let all = [keys::ALT, keys::WINDOWS].into_iter().chain(keys::ALL.iter().map(|k| k.0)).chain([keys::PRINT_SCREEN]);
        for code in all {
            let down = new.keys.contains(code);
            if old.keys.contains(code) != down {
                mouse.key(code, down);
            }
        }
    }
}
