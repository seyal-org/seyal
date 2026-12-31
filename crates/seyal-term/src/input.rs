use seyal_protocol::screen::{Key, KeyPress, Mods};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

/// The key a press names. With Alt the logical key carries the effect of Option (a Mac composes
/// "\u{222b}" for Option-b), so the key is the one on the keycap and the composed text travels
/// as the text; without Alt the logical key is used as it is.
pub(crate) fn pressed_key(logical: &WinitKey, base: &WinitKey, state: ModifiersState) -> WinitKey {
    match (logical, base) {
        (WinitKey::Character(_), WinitKey::Character(_)) if state.alt_key() => base.clone(),
        _ => logical.clone(),
    }
}

/// What an Option key typed on a Mac (option-as-alt is off: the only state): a symbol the layout
/// composes, ASCII or not (German Option+L is "@", Option+5 is "[", Option+Space is a no-break
/// space). It is typed as it is, never behind ESC. `mac` is false elsewhere, where Alt is Alt and
/// the text is the key's own (or its shifted) character. The key is the keycap.
pub(crate) fn composed_option_text(press: &KeyPress, mac: bool) -> Option<&str> {
    let Key::Char(base) = press.key else {
        return None;
    };
    let text = press.text.as_deref()?;
    let own = |c: String| text == c;
    (mac && press.mods.alt
        && !press.mods.ctrl
        && !press.mods.logo
        && !text.is_empty()
        && !text.chars().any(char::is_control)
        && !own(base.to_string())
        && !own(base.to_uppercase().collect()))
    .then_some(text)
}

pub(crate) fn key_press(
    key: &WinitKey,
    state: ModifiersState,
    text: Option<String>,
) -> Option<KeyPress> {
    let key = match key {
        WinitKey::Character(s) => Key::Char(unshifted(s.chars().next()?).to_ascii_lowercase()),
        WinitKey::Named(named) => match named {
            NamedKey::Space => Key::Char(' '),
            NamedKey::Enter => Key::Enter,
            NamedKey::Tab => Key::Tab,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Escape => Key::Escape,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Insert => Key::Insert,
            NamedKey::Delete => Key::Delete,
            NamedKey::F1 => Key::Function(1),
            NamedKey::F2 => Key::Function(2),
            NamedKey::F3 => Key::Function(3),
            NamedKey::F4 => Key::Function(4),
            NamedKey::F5 => Key::Function(5),
            NamedKey::F6 => Key::Function(6),
            NamedKey::F7 => Key::Function(7),
            NamedKey::F8 => Key::Function(8),
            NamedKey::F9 => Key::Function(9),
            NamedKey::F10 => Key::Function(10),
            NamedKey::F11 => Key::Function(11),
            NamedKey::F12 => Key::Function(12),
            _ => return None,
        },
        _ => return None,
    };
    let shifted_symbol = matches!(key, Key::Char(_))
        && text
            .as_ref()
            .and_then(|s| s.chars().next())
            .is_some_and(|c| unshifted(c) != c);
    Some(KeyPress {
        key,
        mods: Mods {
            shift: state.shift_key() || shifted_symbol,
            ctrl: state.control_key(),
            alt: state.alt_key(),
            logo: state.super_key(),
        },
        text,
    })
}

fn unshifted(c: char) -> char {
    match c {
        '~' => '`',
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::NamedKey;

    #[test]
    fn maps_named_keys_and_modifiers() {
        let press = key_press(
            &WinitKey::Named(NamedKey::ArrowLeft),
            ModifiersState::SHIFT | ModifiersState::CONTROL,
            None,
        )
        .unwrap();
        assert_eq!(press.key, Key::Left);
        assert!(press.mods.shift && press.mods.ctrl);
    }

    #[test]
    fn maps_text_character_and_ignores_unhandled_named_keys() {
        assert_eq!(
            key_press(
                &WinitKey::Character("x".into()),
                ModifiersState::empty(),
                Some("x".into())
            )
            .unwrap()
            .key,
            Key::Char('x')
        );
        assert!(
            key_press(
                &WinitKey::Named(NamedKey::F20),
                ModifiersState::empty(),
                None
            )
            .is_none()
        );
    }

    #[test]
    fn option_keys_are_the_keycap_and_carry_the_composed_text() {
        let alt = ModifiersState::ALT;
        let composed = WinitKey::Character("\u{222b}".into());
        let base = WinitKey::Character("b".into());
        let key = pressed_key(&composed, &base, alt);
        let p = key_press(&key, alt, Some("\u{222b}".into())).unwrap();
        assert_eq!(
            (p.key, p.text.as_deref()),
            (Key::Char('b'), Some("\u{222b}"))
        );
        assert!(p.mods.alt && !p.mods.shift);
        // Shift: Option+Shift+1 on a Linux layout types "!".
        let key = pressed_key(
            &WinitKey::Character("!".into()),
            &WinitKey::Character("1".into()),
            alt | ModifiersState::SHIFT,
        );
        let p = key_press(&key, alt | ModifiersState::SHIFT, Some("!".into())).unwrap();
        assert_eq!(
            (p.key, p.text.as_deref(), p.mods.shift),
            (Key::Char('1'), Some("!"), true)
        );
        // No Alt: the logical key is kept.
        assert_eq!(
            pressed_key(&composed, &base, ModifiersState::empty()),
            composed
        );
    }

    #[test]
    fn a_macs_option_text_is_composed_whatever_it_is_and_other_systems_have_none() {
        let alt = Mods {
            alt: true,
            ..Mods::default()
        };
        let press = |c, shift, text: &str| KeyPress {
            key: Key::Char(c),
            mods: Mods { shift, ..alt },
            text: Some(text.into()),
        };
        for (c, shift, text) in [('b', false, "\u{222b}"), ('l', true, "@")] {
            assert_eq!(
                composed_option_text(&press(c, shift, text), true),
                Some(text)
            );
            assert_eq!(composed_option_text(&press(c, shift, text), false), None);
        }
        // The key's own character is Alt plus that character, not a composition.
        for (c, shift, text) in [('f', false, "f"), ('a', true, "A")] {
            assert_eq!(composed_option_text(&press(c, shift, text), true), None);
        }
    }

    #[test]
    fn shifted_symbol_maps_to_physical_base_with_shift() {
        let p = key_press(
            &WinitKey::Character("}".into()),
            ModifiersState::empty(),
            Some("}".into()),
        )
        .unwrap();
        assert_eq!(p.key, Key::Char(']'));
        assert!(p.mods.shift);
    }
}
