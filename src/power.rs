//! Switches off the power saving of Windows that gets in the way of a controller.

use crate::mapping::XboxState;
use std::ptr;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex, SetThreadExecutionState,
    ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

/// USB settings, and in them "USB selective suspend": Windows turns off USB devices, such as a
/// Bluetooth adapter, that seem to have nothing to do. `powercfg /q` lists both.
const USB: GUID = GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3);
const SUSPEND: GUID = GUID::from_u128(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226);

/// Keeps USB devices on while this lives, also the ones that seem to do nothing. Only while
/// plugged in: a laptop on its battery keeps its own setting.
pub struct UsbAwake {
    /// The power plan that was changed, to put it back.
    plan: Option<GUID>,
}

impl UsbAwake {
    pub fn new() -> UsbAwake {
        let plan = active_plan().filter(|plan| usb_saving(plan) == Some(true) && set_usb_saving(plan, false));
        UsbAwake { plan }
    }
}

impl Drop for UsbAwake {
    fn drop(&mut self) {
        if let Some(plan) = self.plan.take() {
            set_usb_saving(&plan, true);
        }
    }
}

fn active_plan() -> Option<GUID> {
    let mut found: *mut GUID = ptr::null_mut();
    // SAFETY: on success `found` is a GUID that we have to free, which happens once.
    unsafe {
        if PowerGetActiveScheme(ptr::null_mut(), &mut found) != 0 || found.is_null() {
            return None;
        }
        let plan = *found;
        LocalFree(found.cast());
        Some(plan)
    }
}

fn usb_saving(plan: &GUID) -> Option<bool> {
    let mut value = 0;
    // SAFETY: all pointers are to values that live during the call.
    let error = unsafe { PowerReadACValueIndex(ptr::null_mut(), plan, &USB, &SUSPEND, &mut value) };
    (error == 0).then_some(value != 0)
}

fn set_usb_saving(plan: &GUID, on: bool) -> bool {
    // SAFETY: all pointers are to values that live during the call.
    unsafe {
        if PowerWriteACValueIndex(ptr::null_mut(), plan, &USB, &SUSPEND, u32::from(on)) != 0 {
            return false;
        }
        // It counts once the plan is chosen again. Another plan that was chosen since stays.
        if active_plan().is_some_and(|now| same(&now, plan)) {
            PowerSetActiveScheme(ptr::null_mut(), plan);
        }
    }
    true
}

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// Windows does not notice that a controller is used, and turns the screen off in the middle of
/// a game that does not prevent it.
#[derive(Default)]
pub struct ScreenAwake {
    /// When Windows was told, and what the controller did then.
    told: Option<(Instant, XboxState)>,
}

/// The shortest time after which Windows can turn the screen off is a minute.
const TELL: Duration = Duration::from_secs(20);

impl ScreenAwake {
    /// Whether Windows was told now that somebody uses the controller.
    pub fn used(&mut self, now: Instant, pad: &XboxState) -> bool {
        let (soon, last) = self.told.map_or((false, XboxState::default()), |(t, last)| (now - t < TELL, last));
        if soon || !moved(&last, pad) {
            return false;
        }
        self.told = Some((now, *pad));
        // SAFETY: this only starts the waiting time of Windows anew.
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        true
    }
}

/// Not for a stick that trembles, or for a button that something lies on.
fn moved(a: &XboxState, b: &XboxState) -> bool {
    let far = |a: i16, b: i16| (i32::from(a) - i32::from(b)).abs() > 3000;
    a.buttons != b.buttons
        || a.left_trigger.abs_diff(b.left_trigger) > 20
        || a.right_trigger.abs_diff(b.right_trigger) > 20
        || far(a.left_x, b.left_x)
        || far(a.left_y, b.left_y)
        || far(a.right_x, b.right_x)
        || far(a.right_y, b.right_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_stays_on_while_the_controller_is_used() {
        let mut awake = ScreenAwake::default();
        let start = Instant::now();
        let after = |s| start + Duration::from_secs(s);
        let stick = |left_x| XboxState { left_x, ..Default::default() };
        assert!(!awake.used(start, &stick(0)));
        assert!(!awake.used(start, &stick(2000)), "it only trembles");
        assert!(awake.used(start, &stick(3500)), "slowly, it still gets there");
        assert!(!awake.used(after(1), &stick(30000)), "not again at once");
        assert!(!awake.used(after(30), &stick(3500)), "nothing moved");
        assert!(awake.used(after(31), &stick(0)));
    }

    /// Changes the setting of this computer for a moment, and puts it back.
    #[test]
    #[ignore]
    fn usb_devices_stay_on() {
        let plan = active_plan().unwrap();
        let before = usb_saving(&plan).unwrap();
        let awake = UsbAwake::new();
        println!("saving before: {before}, changed: {}", awake.plan.is_some());
        let during = usb_saving(&plan);
        drop(awake);
        assert_eq!(during, Some(false));
        assert_eq!(usb_saving(&plan), Some(before));
    }
}
