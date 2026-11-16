//! A key press as rako names it. The names are the ones config.toml uses
//! ("e", "tab", "ctrl+e", "alt+1", " " for space), so the key table compares
//! a press with a setting as written.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What kind of key it was, for the places that type text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Characters to type: a letter, a digit, a pasted run, the space.
    Text,
    Backspace,
    Enter,
    Esc,
    Up,
    Down,
    CtrlC,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// The key's name, as config.toml writes it.
    pub name: String,
    pub kind: Kind,
    /// The characters it types; empty for a key that types none.
    pub text: String,
}

impl Key {
    /// The key called name: what a terminal sends for it.
    pub fn named(name: &str) -> Key {
        let (kind, text) = match name {
            "backspace" => (Kind::Backspace, ""),
            "enter" => (Kind::Enter, ""),
            "esc" => (Kind::Esc, ""),
            "up" => (Kind::Up, ""),
            "down" => (Kind::Down, ""),
            "ctrl+c" => (Kind::CtrlC, ""),
            _ if name.chars().count() == 1 => (Kind::Text, name),
            _ => (Kind::Other, ""),
        };
        Key { name: name.to_string(), kind, text: text.to_string() }
    }

    /// A run of characters arriving as one event, as a paste does.
    pub fn typed(text: &str) -> Key {
        Key { name: text.to_string(), kind: Kind::Text, text: text.to_string() }
    }

    /// The key for a terminal event; None for one that is no key press rako
    /// names (a lone modifier, a media key).
    pub fn from_event(event: KeyEvent) -> Option<Key> {
        let mods = event.modifiers;
        let (ctrl, alt, shift) = (
            mods.contains(KeyModifiers::CONTROL),
            mods.contains(KeyModifiers::ALT),
            mods.contains(KeyModifiers::SHIFT),
        );
        let alt_prefix = if alt { "alt+" } else { "" };

        if let KeyCode::Char(c) = event.code {
            if ctrl {
                // The terminal sends ctrl+i as tab and ctrl+m as enter.
                let name = match c.to_ascii_lowercase() {
                    'i' => "tab".to_string(),
                    'm' => "enter".to_string(),
                    c => format!("ctrl+{c}"),
                };
                return Some(Key::named(&format!("{alt_prefix}{name}")));
            }
            if alt {
                return Some(Key { name: format!("alt+{c}"), kind: Kind::Other, text: String::new() });
            }
            return Some(Key { name: c.to_string(), kind: Kind::Text, text: c.to_string() });
        }

        let base = match event.code {
            KeyCode::Up => "up".to_string(),
            KeyCode::Down => "down".to_string(),
            KeyCode::Left => "left".to_string(),
            KeyCode::Right => "right".to_string(),
            KeyCode::Enter => "enter".to_string(),
            KeyCode::Esc => "esc".to_string(),
            KeyCode::Tab => "tab".to_string(),
            KeyCode::BackTab => "shift+tab".to_string(),
            KeyCode::Backspace => "backspace".to_string(),
            KeyCode::Delete => "delete".to_string(),
            KeyCode::Insert => "insert".to_string(),
            KeyCode::Home => "home".to_string(),
            KeyCode::End => "end".to_string(),
            KeyCode::PageUp => "pgup".to_string(),
            KeyCode::PageDown => "pgdown".to_string(),
            KeyCode::F(n) => format!("f{n}"),
            _ => return None,
        };
        let moves = matches!(
            event.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End | KeyCode::PageUp | KeyCode::PageDown
        );
        let shift_prefix = if shift && moves { "shift+" } else { "" };
        let ctrl_prefix = if ctrl && moves { "ctrl+" } else { "" };
        let name = format!("{alt_prefix}{ctrl_prefix}{shift_prefix}{base}");
        // A chord is not the plain key: alt+enter does not confirm.
        if name == base { Some(Key::named(&name)) } else { Some(Key { name, kind: Kind::Other, text: String::new() }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(code: KeyCode, mods: KeyModifiers) -> String {
        Key::from_event(KeyEvent::new(code, mods)).map(|k| k.name).unwrap_or_default()
    }

    #[test]
    fn names_are_the_ones_config_toml_uses() {
        let none = KeyModifiers::NONE;
        assert_eq!(name(KeyCode::Char('e'), none), "e");
        assert_eq!(name(KeyCode::Char('E'), KeyModifiers::SHIFT), "E");
        assert_eq!(name(KeyCode::Char(' '), none), " ");
        assert_eq!(name(KeyCode::Char('c'), KeyModifiers::CONTROL), "ctrl+c");
        assert_eq!(name(KeyCode::Char('1'), KeyModifiers::ALT), "alt+1");
        assert_eq!(name(KeyCode::Char('r'), KeyModifiers::ALT), "alt+r");
        assert_eq!(name(KeyCode::Char('i'), KeyModifiers::CONTROL), "tab");
        assert_eq!(name(KeyCode::Tab, none), "tab");
        assert_eq!(name(KeyCode::BackTab, KeyModifiers::SHIFT), "shift+tab");
        assert_eq!(name(KeyCode::PageDown, none), "pgdown");
        assert_eq!(name(KeyCode::Delete, none), "delete");
        assert_eq!(name(KeyCode::F(2), none), "f2");
        assert_eq!(name(KeyCode::Up, KeyModifiers::CONTROL), "ctrl+up");
        assert_eq!(name(KeyCode::Enter, KeyModifiers::ALT), "alt+enter");
        assert_eq!(name(KeyCode::CapsLock, none), "");
    }

    #[test]
    fn kinds_tell_typing_from_steering() {
        assert_eq!(Key::named("a").kind, Kind::Text);
        assert_eq!(Key::named(" ").text, " ");
        assert_eq!(Key::named("enter").kind, Kind::Enter);
        assert_eq!(Key::named("ctrl+c").kind, Kind::CtrlC);
        assert_eq!(Key::named("alt+e").kind, Kind::Other);
        let alt = Key::from_event(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT)).unwrap();
        assert!(alt.text.is_empty(), "an alt chord types nothing");
        assert_eq!(Key::typed("pasted").text, "pasted");
    }
}
