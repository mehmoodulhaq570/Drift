//! Keyboard shortcuts → commands. Shared by the window (address bar focused) and the engine
//! (web content focused), so both behave the same.

use super::commands::Command;
use crate::models::{KeyChord, KeyDisposition};

/// Windows virtual-key codes used by Drift's shortcuts.
mod vk {
    pub const TAB: u32 = 0x09;
    pub const ESCAPE: u32 = 0x1B;
    pub const B: u32 = 0x42;
    pub const PAGE_UP: u32 = 0x21;
    pub const PAGE_DOWN: u32 = 0x22;
    pub const LEFT: u32 = 0x25;
    pub const RIGHT: u32 = 0x27;
    pub const DIGIT_1: u32 = 0x31;
    pub const DIGIT_9: u32 = 0x39;
    pub const D: u32 = 0x44;
    pub const F: u32 = 0x46;
    pub const H: u32 = 0x48;
    pub const L: u32 = 0x4C;
    pub const R: u32 = 0x52;
    pub const T: u32 = 0x54;
    pub const W: u32 = 0x57;
    pub const NUMPAD_1: u32 = 0x61;
    pub const NUMPAD_9: u32 = 0x69;
    pub const F4: u32 = 0x73;
    pub const F5: u32 = 0x74;
    pub const F6: u32 = 0x75;
    pub const F11: u32 = 0x7A;
    pub const BROWSER_BACK: u32 = 0xA6;
    pub const BROWSER_FORWARD: u32 = 0xA7;
    pub const BROWSER_REFRESH: u32 = 0xA8;
}

pub fn command_for(chord: KeyChord) -> Option<Command> {
    use vk::*;
    let KeyChord {
        key,
        ctrl,
        shift,
        alt,
    } = chord;
    let command = match (key, ctrl, shift, alt) {
        (L, true, false, false) | (D, false, false, true) | (F6, false, false, false) => {
            Command::FocusAddressBar
        }
        (F5, false, false, false) | (R, true, false, false) | (BROWSER_REFRESH, ..) => {
            Command::Reload {
                bypass_cache: false,
            }
        }
        (F5, true, false, false) | (F5, false, true, false) | (R, true, true, false) => {
            Command::Reload { bypass_cache: true }
        }
        (LEFT, false, false, true) | (BROWSER_BACK, ..) => Command::Back,
        (RIGHT, false, false, true) | (BROWSER_FORWARD, ..) => Command::Forward,
        (ESCAPE, false, false, false) => Command::Stop,
        (T, true, false, false) => Command::NewTab,
        (H, true, false, false) => Command::OpenHistory,
        (D, true, false, false) => Command::ToggleBookmark,
        (B, true, true, false) => Command::ToggleBookmarkBar,
        (T, true, true, false) => Command::ReopenClosedTab,
        (W, true, false, false) | (F4, true, false, false) => Command::CloseActiveTab,
        (TAB, true, false, false) | (PAGE_DOWN, true, false, false) => Command::CycleTab(1),
        (TAB, true, true, false) | (PAGE_UP, true, false, false) => Command::CycleTab(-1),
        (DIGIT_9 | NUMPAD_9, true, false, false) => Command::SelectLastTab,
        (DIGIT_1..DIGIT_9, true, false, false) => Command::SelectTab((key - DIGIT_1) as usize),
        (NUMPAD_1..NUMPAD_9, true, false, false) => Command::SelectTab((key - NUMPAD_1) as usize),
        (F11, false, false, false) => Command::ToggleFullscreen,
        (F, false, false, true) => Command::OpenMenu,
        _ => return None,
    };
    Some(command)
}

/// Esc stays visible to the page (closing a dialog must keep working); other shortcuts are ours.
pub fn disposition(chord: KeyChord) -> KeyDisposition {
    match command_for(chord) {
        None => KeyDisposition::Ignore,
        Some(Command::Stop) => KeyDisposition::Notify,
        Some(_) => KeyDisposition::Consume,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(key: u32, ctrl: bool, shift: bool, alt: bool) -> KeyChord {
        KeyChord {
            key,
            ctrl,
            shift,
            alt,
        }
    }

    #[test]
    fn address_bar_shortcuts() {
        for c in [
            chord(vk::L, true, false, false),
            chord(vk::D, false, false, true),
            chord(vk::F6, false, false, false),
        ] {
            assert_eq!(command_for(c), Some(Command::FocusAddressBar));
        }
    }

    #[test]
    fn reload_and_hard_reload() {
        let soft = Some(Command::Reload {
            bypass_cache: false,
        });
        let hard = Some(Command::Reload { bypass_cache: true });
        assert_eq!(command_for(chord(vk::F5, false, false, false)), soft);
        assert_eq!(command_for(chord(vk::R, true, false, false)), soft);
        assert_eq!(command_for(chord(vk::F5, true, false, false)), hard);
        assert_eq!(command_for(chord(vk::R, true, true, false)), hard);
    }

    #[test]
    fn history_navigation() {
        assert_eq!(
            command_for(chord(vk::LEFT, false, false, true)),
            Some(Command::Back)
        );
        assert_eq!(
            command_for(chord(vk::RIGHT, false, false, true)),
            Some(Command::Forward)
        );
        assert_eq!(
            command_for(chord(vk::BROWSER_BACK, false, false, false)),
            Some(Command::Back)
        );
        // Plain arrows belong to the page.
        assert_eq!(command_for(chord(vk::LEFT, false, false, false)), None);
    }

    #[test]
    fn tab_shortcuts() {
        assert_eq!(
            command_for(chord(vk::T, true, false, false)),
            Some(Command::NewTab)
        );
        assert_eq!(
            command_for(chord(vk::T, true, true, false)),
            Some(Command::ReopenClosedTab)
        );
        assert_eq!(
            command_for(chord(vk::W, true, false, false)),
            Some(Command::CloseActiveTab)
        );
        assert_eq!(
            command_for(chord(vk::F4, true, false, false)),
            Some(Command::CloseActiveTab)
        );
        assert_eq!(
            command_for(chord(vk::TAB, true, false, false)),
            Some(Command::CycleTab(1))
        );
        assert_eq!(
            command_for(chord(vk::TAB, true, true, false)),
            Some(Command::CycleTab(-1))
        );
        assert_eq!(
            command_for(chord(vk::PAGE_UP, true, false, false)),
            Some(Command::CycleTab(-1))
        );
        // Plain Tab moves focus inside the page.
        assert_eq!(command_for(chord(vk::TAB, false, false, false)), None);
    }

    #[test]
    fn numbered_tabs() {
        assert_eq!(
            command_for(chord(vk::DIGIT_1, true, false, false)),
            Some(Command::SelectTab(0))
        );
        assert_eq!(
            command_for(chord(vk::DIGIT_1 + 7, true, false, false)),
            Some(Command::SelectTab(7))
        );
        assert_eq!(
            command_for(chord(vk::DIGIT_9, true, false, false)),
            Some(Command::SelectLastTab)
        );
        assert_eq!(
            command_for(chord(vk::NUMPAD_1 + 2, true, false, false)),
            Some(Command::SelectTab(2))
        );
        // Ctrl+Shift+1 is not ours.
        assert_eq!(command_for(chord(vk::DIGIT_1, true, true, false)), None);
    }

    #[test]
    fn window_shortcuts() {
        assert_eq!(
            command_for(chord(vk::F11, false, false, false)),
            Some(Command::ToggleFullscreen)
        );
        assert_eq!(
            command_for(chord(vk::F, false, false, true)),
            Some(Command::OpenMenu)
        );
    }

    #[test]
    fn dispositions() {
        assert_eq!(
            disposition(chord(vk::ESCAPE, false, false, false)),
            KeyDisposition::Notify
        );
        assert_eq!(
            disposition(chord(vk::L, true, false, false)),
            KeyDisposition::Consume
        );
        assert_eq!(
            disposition(chord(0x41, true, false, false)),
            KeyDisposition::Ignore
        ); // Ctrl+A
    }
}
