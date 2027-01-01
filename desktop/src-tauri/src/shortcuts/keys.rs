//! As teclas no Linux: o código virtual do Windows (`VK_*`, o que o app grava e o Chromium manda no
//! `keyCode`) de um lado, e do outro o código do kernel (`KEY_*`), o nome do `xkb` que o portal
//! espera e o nome que a pessoa lê.

use super::combo::{Combo, MouseButton};

/// `(VK, código do kernel, nome no xkb, nome na tela)`.
///
/// A pontuação segue a posição do teclado americano, como o Chromium faz.
#[rustfmt::skip]
const KEYS: &[(u16, u16, &str, &str)] = &[
    (0x1B, 1, "Escape", "Esc"),
    (0x31, 2, "1", "1"), (0x32, 3, "2", "2"), (0x33, 4, "3", "3"), (0x34, 5, "4", "4"),
    (0x35, 6, "5", "5"), (0x36, 7, "6", "6"), (0x37, 8, "7", "7"), (0x38, 9, "8", "8"),
    (0x39, 10, "9", "9"), (0x30, 11, "0", "0"),
    (0xBD, 12, "minus", "-"), (0xBB, 13, "equal", "="),
    (0x08, 14, "BackSpace", "Backspace"), (0x09, 15, "Tab", "Tab"),
    (0x51, 16, "q", "Q"), (0x57, 17, "w", "W"), (0x45, 18, "e", "E"), (0x52, 19, "r", "R"),
    (0x54, 20, "t", "T"), (0x59, 21, "y", "Y"), (0x55, 22, "u", "U"), (0x49, 23, "i", "I"),
    (0x4F, 24, "o", "O"), (0x50, 25, "p", "P"),
    (0xDB, 26, "bracketleft", "["), (0xDD, 27, "bracketright", "]"),
    (0x0D, 28, "Return", "Enter"),
    (0xA2, 29, "", "Ctrl"),
    (0x41, 30, "a", "A"), (0x53, 31, "s", "S"), (0x44, 32, "d", "D"), (0x46, 33, "f", "F"),
    (0x47, 34, "g", "G"), (0x48, 35, "h", "H"), (0x4A, 36, "j", "J"), (0x4B, 37, "k", "K"),
    (0x4C, 38, "l", "L"),
    (0xBA, 39, "semicolon", ";"), (0xDE, 40, "apostrophe", "'"), (0xC0, 41, "grave", "`"),
    (0xA0, 42, "", "Shift"),
    (0xDC, 43, "backslash", "\\"),
    (0x5A, 44, "z", "Z"), (0x58, 45, "x", "X"), (0x43, 46, "c", "C"), (0x56, 47, "v", "V"),
    (0x42, 48, "b", "B"), (0x4E, 49, "n", "N"), (0x4D, 50, "m", "M"),
    (0xBC, 51, "comma", ","), (0xBE, 52, "period", "."), (0xBF, 53, "slash", "/"),
    (0xA1, 54, "", "Shift direito"),
    (0x6A, 55, "KP_Multiply", "Num *"),
    (0xA4, 56, "", "Alt"),
    (0x20, 57, "space", "Espaço"), (0x14, 58, "Caps_Lock", "Caps Lock"),
    (0x70, 59, "F1", "F1"), (0x71, 60, "F2", "F2"), (0x72, 61, "F3", "F3"),
    (0x73, 62, "F4", "F4"), (0x74, 63, "F5", "F5"), (0x75, 64, "F6", "F6"),
    (0x76, 65, "F7", "F7"), (0x77, 66, "F8", "F8"), (0x78, 67, "F9", "F9"),
    (0x79, 68, "F10", "F10"),
    (0x90, 69, "Num_Lock", "Num Lock"), (0x91, 70, "Scroll_Lock", "Scroll Lock"),
    (0x67, 71, "KP_7", "Num 7"), (0x68, 72, "KP_8", "Num 8"), (0x69, 73, "KP_9", "Num 9"),
    (0x6D, 74, "KP_Subtract", "Num -"),
    (0x64, 75, "KP_4", "Num 4"), (0x65, 76, "KP_5", "Num 5"), (0x66, 77, "KP_6", "Num 6"),
    (0x6B, 78, "KP_Add", "Num +"),
    (0x61, 79, "KP_1", "Num 1"), (0x62, 80, "KP_2", "Num 2"), (0x63, 81, "KP_3", "Num 3"),
    (0x60, 82, "KP_0", "Num 0"), (0x6E, 83, "KP_Decimal", "Num ."),
    (0xE2, 86, "less", "\\ ou <"),
    (0x7A, 87, "F11", "F11"), (0x7B, 88, "F12", "F12"),
    (0xA3, 97, "", "Ctrl direito"),
    (0x6F, 98, "KP_Divide", "Num /"), (0x2C, 99, "Print", "Print Screen"),
    (0xA5, 100, "", "Alt direito"),
    (0x24, 102, "Home", "Home"), (0x26, 103, "Up", "Seta para cima"),
    (0x21, 104, "Prior", "Page Up"), (0x25, 105, "Left", "Seta para a esquerda"),
    (0x27, 106, "Right", "Seta para a direita"), (0x23, 107, "End", "End"),
    (0x28, 108, "Down", "Seta para baixo"), (0x22, 109, "Next", "Page Down"),
    (0x2D, 110, "Insert", "Insert"), (0x2E, 111, "Delete", "Delete"),
    (0x13, 119, "Pause", "Pause"),
    (0x5B, 125, "", "Super"), (0x5C, 126, "", "Super direito"), (0x5D, 127, "Menu", "Menu"),
    (0x7C, 183, "F13", "F13"), (0x7D, 184, "F14", "F14"), (0x7E, 185, "F15", "F15"),
    (0x7F, 186, "F16", "F16"), (0x80, 187, "F17", "F17"), (0x81, 188, "F18", "F18"),
    (0x82, 189, "F19", "F19"), (0x83, 190, "F20", "F20"), (0x84, 191, "F21", "F21"),
    (0x85, 192, "F22", "F22"), (0x86, 193, "F23", "F23"), (0x87, 194, "F24", "F24"),
];

/// O nome da tecla na tela.
pub fn key_name(vk: u16) -> String {
    KEYS.iter()
        .find(|(key, ..)| *key == vk)
        .map_or_else(|| format!("Tecla {vk}"), |(.., name)| (*name).into())
}

/// A tecla de um código do kernel.
pub fn from_kernel(code: u16) -> Option<u16> {
    KEYS.iter()
        .find(|(_, kernel, ..)| *kernel == code)
        .map(|(key, ..)| *key)
}

/// O botão do mouse de um código do kernel: `BTN_MIDDLE`, `BTN_SIDE`/`BTN_BACK` e
/// `BTN_EXTRA`/`BTN_FORWARD`.
pub fn mouse_from_kernel(code: u16) -> Option<MouseButton> {
    match code {
        0x112 => Some(MouseButton::Middle),
        0x113 | 0x116 => Some(MouseButton::X1),
        0x114 | 0x115 => Some(MouseButton::X2),
        _ => None,
    }
}

/// A combinação como o portal a pede (`CTRL+SHIFT+m`). `None`: o portal não tem como representar
/// (um botão do mouse, ou só modificadores).
pub fn portal_trigger(combo: &Combo) -> Option<String> {
    if combo.mouse.is_some() {
        return None;
    }
    let key = combo.key?;
    let name = KEYS
        .iter()
        .find(|(vk, ..)| *vk == key)
        .map(|(_, _, name, _)| *name)
        .filter(|name| !name.is_empty())?;
    let modifiers = combo.modifiers;
    let mut trigger = String::new();
    for (on, modifier) in [
        (modifiers.ctrl, "CTRL+"),
        (modifiers.alt, "ALT+"),
        (modifiers.shift, "SHIFT+"),
        (modifiers.win, "LOGO+"),
    ] {
        if on {
            trigger.push_str(modifier);
        }
    }
    trigger.push_str(name);
    Some(trigger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::combo::Modifiers;

    fn combo(key: Option<u16>, mouse: Option<MouseButton>) -> Combo {
        Combo {
            modifiers: Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
            key,
            mouse,
        }
    }

    #[test]
    fn nenhuma_tecla_repetida_na_tabela() {
        for (index, (vk, code, ..)) in KEYS.iter().enumerate() {
            for (other_vk, other_code, ..) in &KEYS[index + 1..] {
                assert_ne!(vk, other_vk);
                assert_ne!(code, other_code);
            }
        }
    }

    #[test]
    fn a_combinacao_no_formato_do_portal() {
        assert_eq!(
            portal_trigger(&combo(Some(0x4D), None)).as_deref(),
            Some("CTRL+SHIFT+m")
        );
        // Só modificadores e botões do mouse o portal não representa.
        assert_eq!(portal_trigger(&combo(Some(0xA0), None)), None);
        assert_eq!(portal_trigger(&combo(None, Some(MouseButton::X1))), None);
    }
}
