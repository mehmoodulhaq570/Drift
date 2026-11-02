use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

use crate::models::KeyChord;

/// Builds a chord for `key` from the current modifier state of the calling thread.
pub fn chord(key: u32) -> KeyChord {
    // SAFETY: GetKeyState only reads the thread's keyboard state.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    KeyChord {
        key,
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
    }
}
