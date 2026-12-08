use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::app::Action;

/// `finding` means query entry, not the confirmed search-navigation mode.
/// Confirmed searches use command keys; App routes n/N to search occurrences.
pub fn action(key: KeyEvent, finding: bool) -> Option<Action> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c') => Some(Action::Quit),
            KeyCode::Char('d') if !finding => Some(Action::Move(8)),
            KeyCode::Char('u') if !finding => Some(Action::Move(-8)),
            _ => None,
        };
    }
    if key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return None;
    }
    if finding {
        return match key.code {
            KeyCode::Esc => Some(Action::CancelFind),
            KeyCode::Enter => Some(Action::AcceptFind),
            KeyCode::Backspace => Some(Action::Erase),
            KeyCode::Char(character) if !character.is_control() => Some(Action::Text(character)),
            _ => None,
        };
    }
    Some(match key.code {
        KeyCode::Char('q') => Action::Quit,
        KeyCode::Char('?') => Action::Help,
        KeyCode::Char('e') => Action::Errors,
        KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => Action::Back,
        KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => Action::Open,
        KeyCode::Down | KeyCode::Char('j') => Action::Move(1),
        KeyCode::Up | KeyCode::Char('k') => Action::Move(-1),
        KeyCode::PageDown => Action::Move(10),
        KeyCode::PageUp => Action::Move(-10),
        KeyCode::Home => Action::First,
        KeyCode::Char('g') => Action::TopPrefix,
        KeyCode::End | KeyCode::Char('G') => Action::Last,
        KeyCode::Char('r') => Action::MarkRead,
        KeyCode::Char('R') => Action::Refresh,
        KeyCode::Char(key @ ('o' | 'O')) => Action::Link(key),
        KeyCode::Char('/') => Action::Find,
        KeyCode::Char('n') => Action::NextUnread(false),
        KeyCode::Char('N') => Action::NextUnread(true),
        KeyCode::Char(digit @ '0'..='9') => Action::Digit(digit as u8 - b'0'),
        _ => return None,
    })
}

/// Configured actions override o/O or add otherwise-unbound character keys.
/// Query entry, modifiers and key releases retain normal input handling.
pub fn configured_action(
    key: KeyEvent,
    finding: bool,
    config: &crate::config::Config,
) -> Option<Action> {
    if !finding
        && key.kind != KeyEventKind::Release
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        && let KeyCode::Char(ch) = key.code
        && config.actions.contains_key(&ch)
    {
        return Some(Action::Link(ch));
    }
    action(key, finding)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(character: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
    }

    #[test]
    fn release_and_unknown_keys_are_ignored() {
        let mut event = key('q');
        event.kind = KeyEventKind::Release;
        assert!(action(event, false).is_none());
        assert!(action(key('z'), false).is_none());
        assert_eq!(action(key('R'), false), Some(Action::Refresh));
    }

    #[test]
    fn command_and_text_modes_are_distinct() {
        assert_eq!(action(key('r'), false), Some(Action::MarkRead));
        assert_eq!(action(key('e'), false), Some(Action::Errors));
        assert_eq!(action(key('e'), true), Some(Action::Text('e')));
        assert_eq!(action(key('i'), false), None);
        assert_eq!(action(key('i'), true), Some(Action::Text('i')));
        assert_eq!(action(key('n'), false), Some(Action::NextUnread(false)));
        assert_eq!(action(key('N'), false), Some(Action::NextUnread(true)));
        assert_eq!(action(key('n'), true), Some(Action::Text('n')));
        assert_eq!(action(key('N'), true), Some(Action::Text('N')));
        assert_eq!(action(key('q'), false), Some(Action::Quit));
        assert_eq!(action(key('q'), true), Some(Action::Text('q')));
        assert_eq!(action(key('r'), true), Some(Action::Text('r')));
        assert_eq!(action(key('R'), true), Some(Action::Text('R')));
        assert_eq!(action(key('j'), true), Some(Action::Text('j')));
        assert_eq!(action(key('3'), false), Some(Action::Digit(3)));
    }

    #[test]
    fn configured_keys_preserve_text_input_modifiers_and_case() {
        let config = crate::config::Config::parse(
            "[actions.v]\ncommand = ['mpv', '{url}']\n[actions.V]\ncommand = ['vlc', '{url}']",
        )
        .unwrap();
        for ch in ['v', 'V', 'o', 'O'] {
            assert_eq!(
                configured_action(key(ch), false, &config),
                Some(Action::Link(ch))
            );
            assert_eq!(
                configured_action(key(ch), true, &config),
                Some(Action::Text(ch))
            );
            let mut modified = key(ch);
            modified.modifiers = KeyModifiers::CONTROL;
            assert!(configured_action(modified, false, &config).is_none());
            modified.modifiers = KeyModifiers::ALT;
            assert!(configured_action(modified, false, &config).is_none());
            modified = key(ch);
            modified.kind = KeyEventKind::Release;
            assert!(configured_action(modified, false, &config).is_none());
        }
        assert_eq!(
            configured_action(key('q'), false, &config),
            Some(Action::Quit)
        );
    }

    #[test]
    fn control_c_quits_even_while_finding() {
        let event = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(action(event, true), Some(Action::Quit));
    }
}
