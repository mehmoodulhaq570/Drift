//! Keyboard shortcuts → commands. Shared by the window (address bar focused) and the engine
//! (web content focused), so both behave the same.

use super::commands::Command;
use crate::models::{KeyChord, KeyDisposition};

/// Windows virtual-key codes used by Drift's shortcuts.
mod vk {
    pub const ESCAPE: u32 = 0x1B;
    pub const LEFT: u32 = 0x25;
    pub const RIGHT: u32 = 0x27;
    pub const D: u32 = 0x44;
    pub const L: u32 = 0x4C;
    pub const R: u32 = 0x52;
    pub const F5: u32 = 0x74;
    pub const F6: u32 = 0x75;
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
