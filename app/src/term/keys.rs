//! What a key press sends to the program in a terminal.

use gpui::{Keystroke, Modifiers};

/// The parts of the terminal's mode that change what a key sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    /// Arrow keys send `ESC O` sequences, which full-screen programs ask for.
    pub app_cursor: bool,
    /// A paste is wrapped in markers, so the program can tell it from typing.
    pub bracketed_paste: bool,
    /// What the program asked to hear of the mouse.
    pub mouse: Tracking,
    /// Mouse reports take the form that has no limit on the column.
    pub sgr_mouse: bool,
    /// The wheel moves the cursor of a full-screen program that did not ask for the mouse.
    pub wheel_as_arrows: bool,
}

/// How much of the mouse a program asked to hear about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tracking {
    #[default]
    Off,
    /// Presses, releases and the wheel.
    Clicks,
    /// Also movement while a button is held.
    Drags,
    /// Also movement with no button held.
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Press,
    Release,
    /// Movement, with the button held if there is one.
    Move,
}

/// The report a mouse event sends for the cell it happened on, counted from
/// zero. `None` when the program did not ask to hear of it.
pub fn mouse(
    button: Option<Button>,
    act: Act,
    col: usize,
    row: usize,
    held: &Modifiers,
    mode: Mode,
) -> Option<Vec<u8>> {
    let wheel = matches!(button, Some(Button::WheelUp | Button::WheelDown));
    let asked = match (act, button) {
        (Act::Move, None) => Tracking::Motion,
        (Act::Move, Some(_)) => Tracking::Drags,
        _ => Tracking::Clicks,
    };
    if mode.mouse < asked || (wheel && act != Act::Press) || (button.is_none() && act != Act::Move) {
        return None;
    }
    let mut code = match button {
        Some(Button::Left) => 0,
        Some(Button::Middle) => 1,
        Some(Button::Right) => 2,
        Some(Button::WheelUp) => 64,
        Some(Button::WheelDown) => 65,
        None => 3,
    };
    if act == Act::Move {
        code += 32;
    }
    code += 4 * usize::from(held.shift) + 8 * usize::from(held.alt) + 16 * usize::from(held.control);
    let (col, row) = (col + 1, row + 1);
    if mode.sgr_mouse {
        let end = if act == Act::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{col};{row}{end}").into_bytes());
    }
    // The older form names no button on release, and holds each number in one byte.
    if act == Act::Release {
        code = code - (code & 3) + 3;
    }
    let byte = |n: usize| u8::try_from(n + 32).ok();
    Some(vec![0x1b, b'[', b'M', byte(code)?, byte(col)?, byte(row)?])
}

/// The bytes a key press sends, or `None` when the key means nothing to a
/// terminal. On a Mac, keys held with cmd belong to the app, except the line-editing ones.
pub fn bytes_for(stroke: &Keystroke, mode: Mode) -> Option<Vec<u8>> {
    let mods = stroke.modifiers;
    if mods.platform {
        // A Mac terminal sends these as the control keys a line editor reads.
        return match stroke.key.as_str() {
            "backspace" => Some(vec![0x15]),
            "left" => Some(vec![0x01]),
            "right" => Some(vec![0x05]),
            _ => None,
        };
    }
    let key = stroke.key.as_str();
    let esc = |rest: &str| Some(format!("\x1b{rest}").into_bytes());
    let arrow = |letter: char| {
        // xterm's modifier parameter: 2 shift, 3 alt, 5 control, and their sums.
        let held = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.control);
        if held > 1 {
            esc(&format!("[1;{held}{letter}"))
        } else if mode.app_cursor {
            esc(&format!("O{letter}"))
        } else {
            esc(&format!("[{letter}"))
        }
    };
    match key {
        // Shift and alt both ask for a line break without sending the line.
        "enter" if mods.shift => return Some(b"\n".to_vec()),
        "enter" if mods.alt => return esc("\r"),
        "enter" => return Some(b"\r".to_vec()),
        "tab" if mods.shift => return esc("[Z"),
        "tab" => return Some(b"\t".to_vec()),
        "backspace" if mods.alt => return esc("\x7f"),
        "backspace" => return Some(b"\x7f".to_vec()),
        "escape" => return Some(b"\x1b".to_vec()),
        "space" if mods.control => return Some(vec![0]),
        "space" => return Some(b" ".to_vec()),
        "up" => return arrow('A'),
        "down" => return arrow('B'),
        "right" => return arrow('C'),
        "left" => return arrow('D'),
        "home" => return arrow('H'),
        "end" => return arrow('F'),
        "pageup" => return esc("[5~"),
        "pagedown" => return esc("[6~"),
        "insert" => return esc("[2~"),
        "delete" => return esc("[3~"),
        "f1" => return esc("OP"),
        "f2" => return esc("OQ"),
        "f3" => return esc("OR"),
        "f4" => return esc("OS"),
        "f5" => return esc("[15~"),
        "f6" => return esc("[17~"),
        "f7" => return esc("[18~"),
        "f8" => return esc("[19~"),
        "f9" => return esc("[20~"),
        "f10" => return esc("[21~"),
        "f11" => return esc("[23~"),
        "f12" => return esc("[24~"),
        _ => {}
    }
    let mut chars = key.chars();
    let single = match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    };
    if mods.control {
        // Control with a letter or one of `@[\]^_` is that character's low five bits.
        let c = single?.to_ascii_uppercase();
        return ('@'..='_').contains(&c).then(|| vec![c as u8 & 0x1f]);
    }
    if mods.alt {
        // Alt sends escape and then the key itself, which is what readline
        // and the agents' editors read as a meta key.
        let c = single?;
        let c = if mods.shift { c.to_ascii_uppercase() } else { c };
        return Some(format!("\x1b{c}").into_bytes());
    }
    stroke.key_char.as_ref().filter(|text| !text.is_empty()).map(|text| text.clone().into_bytes())
}

/// Pasted text as the program should receive it.
pub fn paste(text: &str, mode: Mode) -> Vec<u8> {
    if mode.bracketed_paste {
        // The end marker inside the text would end the paste early and let
        // the rest run as typing.
        let safe = text.replace("\x1b[201~", "");
        format!("\x1b[200~{safe}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(text: &'static str) -> Option<Vec<u8>> {
        bytes_for(&Keystroke::parse(text).unwrap(), Mode::default())
    }

    fn typed(key: &'static str, key_char: &str) -> Option<Vec<u8>> {
        let mut stroke = Keystroke::parse(key).unwrap();
        stroke.key_char = Some(key_char.to_string());
        bytes_for(&stroke, Mode::default())
    }

    fn sgr(mouse: Tracking) -> Mode {
        Mode { mouse, sgr_mouse: true, ..Mode::default() }
    }

    fn report(button: Option<Button>, act: Act, mode: Mode) -> Option<String> {
        mouse(button, act, 9, 4, &Modifiers::default(), mode).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    #[test]
    fn the_mouse_is_reported_only_as_far_as_the_program_asked() {
        let left = Some(Button::Left);
        assert_eq!(report(left, Act::Press, Mode::default()), None);
        assert_eq!(report(left, Act::Press, sgr(Tracking::Clicks)).as_deref(), Some("\x1b[<0;10;5M"));
        assert_eq!(report(left, Act::Release, sgr(Tracking::Clicks)).as_deref(), Some("\x1b[<0;10;5m"));
        assert_eq!(report(Some(Button::WheelUp), Act::Press, sgr(Tracking::Clicks)).as_deref(), Some("\x1b[<64;10;5M"));
        assert_eq!(
            report(Some(Button::WheelDown), Act::Press, sgr(Tracking::Clicks)).as_deref(),
            Some("\x1b[<65;10;5M")
        );
        assert_eq!(report(left, Act::Move, sgr(Tracking::Clicks)), None);
        assert_eq!(report(left, Act::Move, sgr(Tracking::Drags)).as_deref(), Some("\x1b[<32;10;5M"));
        assert_eq!(report(None, Act::Move, sgr(Tracking::Drags)), None);
        assert_eq!(report(None, Act::Move, sgr(Tracking::Motion)).as_deref(), Some("\x1b[<35;10;5M"));
    }

    #[test]
    fn a_report_carries_the_keys_held_with_it() {
        let held = Modifiers { control: true, alt: true, ..Modifiers::default() };
        let bytes = mouse(Some(Button::Right), Act::Press, 0, 0, &held, sgr(Tracking::Clicks)).unwrap();
        assert_eq!(bytes, b"\x1b[<26;1;1M");
    }

    #[test]
    fn the_older_form_is_one_byte_a_number_and_stops_where_a_byte_does() {
        let old = Mode { mouse: Tracking::Clicks, ..Mode::default() };
        let none = Modifiers::default();
        assert_eq!(mouse(Some(Button::Left), Act::Press, 9, 4, &none, old).unwrap(), b"\x1b[M\x20\x2a\x25");
        assert_eq!(mouse(Some(Button::Left), Act::Release, 9, 4, &none, old).unwrap(), b"\x1b[M\x23\x2a\x25");
        assert_eq!(mouse(Some(Button::Left), Act::Press, 300, 4, &none, old), None);
    }

    #[test]
    fn a_typed_character_is_sent_as_it_is() {
        assert_eq!(typed("a", "a"), Some(b"a".to_vec()));
        assert_eq!(typed("shift-a", "A"), Some(b"A".to_vec()));
        assert_eq!(typed("e", "é"), Some("é".as_bytes().to_vec()));
        assert_eq!(press("space"), Some(b" ".to_vec()));
    }

    #[test]
    fn the_editing_keys_send_what_a_terminal_sends() {
        assert_eq!(press("enter"), Some(b"\r".to_vec()));
        assert_eq!(press("shift-enter"), Some(b"\n".to_vec()));
        assert_eq!(press("alt-enter"), Some(b"\x1b\r".to_vec()));
        assert_eq!(press("backspace"), Some(b"\x7f".to_vec()));
        assert_eq!(press("tab"), Some(b"\t".to_vec()));
        assert_eq!(press("shift-tab"), Some(b"\x1b[Z".to_vec()));
        assert_eq!(press("escape"), Some(b"\x1b".to_vec()));
        assert_eq!(press("delete"), Some(b"\x1b[3~".to_vec()));
    }

    #[test]
    fn control_and_alt_change_the_character() {
        assert_eq!(press("ctrl-c"), Some(vec![3]));
        assert_eq!(press("ctrl-["), Some(vec![27]));
        assert_eq!(press("ctrl-space"), Some(vec![0]));
        assert_eq!(press("alt-b"), Some(b"\x1bb".to_vec()));
        assert_eq!(press("alt-backspace"), Some(b"\x1b\x7f".to_vec()));
        assert_eq!(press("ctrl-1"), None);
    }

    #[test]
    fn arrows_follow_the_cursor_mode_and_carry_modifiers() {
        assert_eq!(press("up"), Some(b"\x1b[A".to_vec()));
        let app = Mode { app_cursor: true, ..Mode::default() };
        assert_eq!(bytes_for(&Keystroke::parse("up").unwrap(), app), Some(b"\x1bOA".to_vec()));
        assert_eq!(press("shift-left"), Some(b"\x1b[1;2D".to_vec()));
        assert_eq!(press("ctrl-right"), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(press("alt-left"), Some(b"\x1b[1;3D".to_vec()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_key_held_with_cmd_is_the_apps() {
        assert_eq!(press("cmd-c"), None);
        assert_eq!(press("cmd-enter"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cmd_edits_the_line_as_it_does_in_a_mac_terminal() {
        assert_eq!(press("cmd-backspace"), Some(vec![0x15]));
        assert_eq!(press("cmd-left"), Some(vec![0x01]));
        assert_eq!(press("cmd-right"), Some(vec![0x05]));
    }

    #[test]
    fn a_paste_is_marked_when_the_program_asks() {
        assert_eq!(paste("a\nb", Mode::default()), b"a\rb");
        let bracketed = Mode { bracketed_paste: true, ..Mode::default() };
        assert_eq!(paste("a\nb", bracketed), b"\x1b[200~a\nb\x1b[201~");
        assert_eq!(paste("x\x1b[201~rm -rf", bracketed), b"\x1b[200~xrm -rf\x1b[201~");
    }
}
