//! Keyboard shortcuts, the same as in Chrome. They arrive from the toolbar
//! and, as Windows key codes, from the pages.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    /// Counted from 0; the ninth is always the last.
    GoToTab(usize),
    Address,
    Reload,
    Back,
    Forward,
    Bookmark,
    History,
    Downloads,
    FullScreen,
}

/// `key` is a virtual key code of Windows.
pub fn shortcut(key: u32, m: Mods) -> Option<Command> {
    let letter = u8::try_from(key).unwrap_or(0);
    Some(match (letter, m.ctrl, m.shift, m.alt) {
        (b'T', true, false, false) => Command::NewTab,
        (b'T', true, true, false) => Command::ReopenTab,
        (b'W', true, false, false) | (0x73, true, false, false) => Command::CloseTab,
        (0x09, true, false, false) | (0x22, true, false, false) => Command::NextTab,
        (0x09, true, true, false) | (0x21, true, false, false) => Command::PreviousTab,
        (n @ b'1'..=b'8', true, false, false) => Command::GoToTab(usize::from(n - b'1')),
        (b'9', true, false, false) => Command::GoToTab(usize::MAX),
        (b'L', true, false, false) | (b'D', false, false, true) | (0x75, false, false, false) => {
            Command::Address
        }
        (b'R', true, _, false) | (0x74, _, _, false) => Command::Reload,
        (0x25, false, false, true) => Command::Back,
        (0x27, false, false, true) => Command::Forward,
        (b'D', true, false, false) => Command::Bookmark,
        (b'H', true, false, false) => Command::History,
        (b'J', true, false, false) => Command::Downloads,
        (0x7A, false, false, false) => Command::FullScreen,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_not_a_shortcut() {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        // AltGr is Ctrl and Alt: it writes characters.
        let altgr = Mods { alt: true, ..ctrl };
        assert_eq!(shortcut(b'T'.into(), ctrl), Some(Command::NewTab));
        assert_eq!(
            shortcut(b'9'.into(), ctrl),
            Some(Command::GoToTab(usize::MAX))
        );
        assert_eq!(shortcut(b'T'.into(), Mods::default()), None);
        for key in 0..=0xFF {
            if key != 0x74 {
                assert_eq!(shortcut(key, altgr), None, "{key}");
            }
        }
    }
}
