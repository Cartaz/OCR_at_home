//! Keyboard shortcuts.

use iced::keyboard::{self, Key, Modifiers};

use super::ShortcutAction;

pub(super) fn map_shortcut(key: &Key, modifiers: Modifiers) -> Option<ShortcutAction> {
    if modifiers.control() && !modifiers.alt() {
        match key {
            Key::Character(c) if c.eq_ignore_ascii_case("o") && !modifiers.shift() => {
                return Some(ShortcutAction::OpenFile);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("c") && modifiers.shift() => {
                return Some(ShortcutAction::CopySingle);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("v") && !modifiers.shift() => {
                return Some(ShortcutAction::Paste);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("q") && !modifiers.shift() => {
                return Some(ShortcutAction::Quit);
            }
            Key::Named(keyboard::key::Named::Enter) => {
                return Some(ShortcutAction::RunActive);
            }
            _ => {}
        }
    }
    if matches!(key, Key::Named(keyboard::key::Named::Escape)) {
        return Some(ShortcutAction::Escape);
    }
    None
}
