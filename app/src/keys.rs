//! Which key marks a shortcut: cmd on a Mac, and ctrl everywhere else.

use gpui::Modifiers;

/// Whether this is a Mac, whose shortcuts, menus and window buttons are the system's own.
pub const MAC: bool = cfg!(target_os = "macos");

/// Whether the shortcut key is held. Windows reports AltGr as ctrl with alt, and AltGr types a character.
pub fn held(mods: &Modifiers) -> bool {
    if MAC { mods.platform } else { mods.control && !mods.alt }
}

/// Whether a key pressed in a terminal is the app's. Ctrl alone belongs to
/// the program in it, so elsewhere than on a Mac shift is held as well.
pub fn held_in_terminal(mods: &Modifiers) -> bool {
    held(mods) && (MAC || mods.shift)
}

/// Whether a key held with these types a character, instead of being a shortcut.
pub fn types(mods: &Modifiers) -> bool {
    !mods.platform && (!mods.control || (!MAC && mods.alt))
}

/// A label with its keys written as this system writes them. The code names them with a Mac's signs.
pub fn shown(label: &str) -> String {
    named(label, "Ctrl+")
}

/// The same for a key pressed inside a terminal, where a shortcut takes shift as well.
pub fn shown_in_terminal(label: &str) -> String {
    named(label, "Ctrl+Shift+")
}

fn named(label: &str, held: &str) -> String {
    if MAC {
        return label.to_string();
    }
    label
        .replace("\u{21e7}\u{2318}", "Ctrl+Shift+")
        .replace('\u{2318}', held)
        .replace('\u{21e7}', "Shift+")
        .replace("\u{2325} ", "Alt+")
        .replace('\u{2325}', "Alt+")
        .replace('\u{232b}', "Backspace")
        .replace('\u{21b5}', "Enter")
        .replace('\u{21e5}', "Tab")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_names_the_keys_this_system_has() {
        let (send, note, hide) =
            (shown("send  \u{2318}\u{21b5}"), shown("\u{21e7}\u{2318}K"), shown_in_terminal("hide  \u{2318}J"));
        if MAC {
            assert_eq!((send.as_str(), note.as_str()), ("send  \u{2318}\u{21b5}", "\u{21e7}\u{2318}K"));
        } else {
            assert_eq!((send.as_str(), note.as_str()), ("send  Ctrl+Enter", "Ctrl+Shift+K"));
            assert_eq!(hide, "hide  Ctrl+Shift+J");
        }
    }

    #[test]
    fn a_key_that_types_is_no_shortcut() {
        let mods = |keys: &'static str| gpui::Keystroke::parse(keys).unwrap().modifiers;
        let held_k = if MAC { "cmd-k" } else { "ctrl-k" };
        assert!(types(&mods("a")) && types(&mods("shift-a")) && !types(&mods("ctrl-a")));
        // AltGr arrives as ctrl with alt.
        assert_eq!(types(&mods("ctrl-alt-q")), !MAC);
        assert!(held(&mods(held_k)) && !held(&mods("k")));
        assert_eq!(held_in_terminal(&mods(held_k)), MAC);
    }
}
