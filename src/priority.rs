//! Keeps the controller responsive while a game uses the whole processor.

use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, ProcessPowerThrottling, SetProcessInformation, SetThreadPriority,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    THREAD_PRIORITY_HIGHEST,
};

/// For the threads that forward input. They sleep nearly all the time, so nothing else suffers.
pub fn raise_this_thread() {
    // SAFETY: the handle is always valid, and a failure changes nothing.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
}

/// Windows slows down programs whose window is not in front, which is always so in a game.
pub fn never_slow_down() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    let size = std::mem::size_of_val(&state) as u32;
    // SAFETY: the pointer and size describe `state`. Older versions of Windows refuse this.
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, std::ptr::from_ref(&state).cast(), size) };
}
