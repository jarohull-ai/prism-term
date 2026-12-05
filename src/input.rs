//! Wayland clipboard (`wl-copy` / `wl-paste`), detached URL launcher (`xdg-open`),
//! and VT100/ANSI/UTF-8 keyboard encoding for PRISM Terminal.

use std::io::Write;
use std::process::{Command, Stdio};
use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

/// Copy text to Wayland clipboard via `wl-copy`, explicitly closing stdin and reaping child (zero zombies).
pub(crate) fn copy_text_to_clipboard(text: &str) -> bool {
    let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let write_ok = stdin.write_all(text.as_bytes()).is_ok();
        drop(stdin);
        let wait_ok = child.wait().map(|s| s.success()).unwrap_or(false);
        return write_ok && wait_ok;
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Build CLI arguments for `wl-paste` for either primary selection or standard clipboard.
pub(crate) fn build_wl_paste_args(primary: bool) -> Vec<&'static str> {
    if primary {
        vec!["--primary", "--no-newline"]
    } else {
        vec!["--no-newline"]
    }
}

/// Read UTF-8 text from the Wayland clipboard (or primary selection when `primary` is `true`)
/// via `wl-paste`.
///
/// Returns:
/// - `Ok(Some(text))` when `wl-paste` succeeds with non-empty UTF-8 text,
/// - `Ok(None)` when `wl-paste` succeeds with empty or non-UTF-8 output,
/// - `Err(())` when `wl-paste` is unavailable or exits with a non-zero status.
pub(crate) fn paste_text_from_clipboard(primary: bool) -> Result<Option<String>, ()> {
    let mut cmd = Command::new("wl-paste");
    cmd.args(build_wl_paste_args(primary));

    match cmd.output() {
        Ok(output) if output.status.success() => match String::from_utf8(output.stdout) {
            Ok(text) if !text.is_empty() => Ok(Some(text)),
            _ => Ok(None),
        },
        Ok(_) | Err(_) => Err(()),
    }
}

/// Spawn `xdg-open` in a tiny background reaper thread so no zombie child processes ever accumulate.
pub(crate) fn open_url_detached(url: String) {
    std::thread::spawn(move || {
        if let Ok(mut child) = Command::new("xdg-open")
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
    });
}

/// Encode logical key + optional text + modifiers into VT100/ANSI/UTF-8 bytes.
/// Prepend `0x1b` ONLY when `alt && !ctrl` AND `text` is a single ASCII byte (`text.len() == 1 && text.is_ascii()`).
/// Never prepend `0x1b` for non-ASCII UTF-8 characters (e.g. AltGr Polish/German/French/Spanish diacritics).
pub(crate) fn encode_key_to_vt_bytes(
    logical_key: &Key,
    text: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    // Handle Ctrl+<ASCII> combinations first (Ctrl+C, Ctrl+D, Ctrl+L, Ctrl+Z, etc.)
    if ctrl && !alt {
        if let Key::Character(ref s) = logical_key {
            if let Some(ch) = s.chars().next() {
                let lower = ch.to_ascii_lowercase();
                if lower.is_ascii_lowercase() {
                    return Some(vec![(lower as u8) - b'a' + 1]);
                }
                match ch {
                    '[' | '3' => return Some(vec![0x1b]),
                    '\\' | '4' => return Some(vec![0x1c]),
                    ']' | '5' => return Some(vec![0x1d]),
                    '^' | '6' => return Some(vec![0x1e]),
                    '_' | '7' => return Some(vec![0x1f]),
                    ' ' | '@' | '2' => return Some(vec![0x00]),
                    _ => {}
                }
            }
        }
    }

    let named: Option<&[u8]> = match logical_key {
        Key::Named(NamedKey::Enter) => Some(b"\r"),
        Key::Named(NamedKey::Backspace) => Some(&[0x7f]),
        Key::Named(NamedKey::Tab) => Some(if shift { b"\x1b[Z" } else { b"\t" }),
        Key::Named(NamedKey::Escape) => Some(&[0x1b]),
        Key::Named(NamedKey::ArrowUp) => Some(b"\x1b[A"),
        Key::Named(NamedKey::ArrowDown) => Some(b"\x1b[B"),
        Key::Named(NamedKey::ArrowRight) => Some(b"\x1b[C"),
        Key::Named(NamedKey::ArrowLeft) => Some(b"\x1b[D"),
        Key::Named(NamedKey::Home) => Some(b"\x1b[H"),
        Key::Named(NamedKey::End) => Some(b"\x1b[F"),
        Key::Named(NamedKey::Insert) => Some(b"\x1b[2~"),
        Key::Named(NamedKey::Delete) => Some(b"\x1b[3~"),
        Key::Named(NamedKey::PageUp) => Some(b"\x1b[5~"),
        Key::Named(NamedKey::PageDown) => Some(b"\x1b[6~"),
        Key::Named(NamedKey::F4) => Some(b"\x1bOS"),
        Key::Named(NamedKey::F5) => Some(b"\x1b[15~"),
        Key::Named(NamedKey::F6) => Some(b"\x1b[17~"),
        Key::Named(NamedKey::F7) => Some(b"\x1b[18~"),
        Key::Named(NamedKey::F8) => Some(b"\x1b[19~"),
        Key::Named(NamedKey::F9) => Some(b"\x1b[20~"),
        Key::Named(NamedKey::F10) => Some(b"\x1b[21~"),
        Key::Named(NamedKey::F11) => Some(b"\x1b[23~"),
        Key::Named(NamedKey::F12) => Some(b"\x1b[24~"),
        _ => None,
    };

    if let Some(seq) = named {
        return Some(seq.to_vec());
    }

    if let Some(text) = text {
        if !text.is_empty() {
            if alt && !ctrl && text.len() == 1 && text.is_ascii() {
                let mut out = Vec::with_capacity(2);
                out.push(0x1b);
                out.extend_from_slice(text.as_bytes());
                return Some(out);
            }
            return Some(text.as_bytes().to_vec());
        }
    }

    None
}

/// Convert a winit `KeyEvent` into VT100/ANSI/UTF-8 bytes for PTY forwarding.
pub(crate) fn key_event_to_vt_bytes(
    event: &KeyEvent,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    encode_key_to_vt_bytes(&event.logical_key, event.text.as_deref(), ctrl, alt, shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_altgr_utf8_no_escape() {
        // AltGr on European keyboards frequently reports alt=true (or ctrl+alt) alongside UTF-8 text.
        // Non-ASCII diacritics MUST NEVER be prefixed with 0x1b (ESC).
        let diacritics = [
            "ą", "ć", "ę", "ł", "ń", "ó", "ś", "ź", "ż", "ä", "ö", "ü", "ß", "é", "è", "ç", "ñ",
        ];
        for ch in diacritics {
            let key = Key::Character(ch.into());
            let bytes_alt = encode_key_to_vt_bytes(&key, Some(ch), false, true, false)
                .expect("UTF-8 diacritic should produce bytes");
            assert_eq!(
                bytes_alt,
                ch.as_bytes(),
                "AltGr '{}' must NOT prepend 0x1b when alt=true",
                ch
            );
            assert_ne!(bytes_alt[0], 0x1b);

            let bytes_ctrl_alt = encode_key_to_vt_bytes(&key, Some(ch), true, true, false)
                .expect("UTF-8 diacritic with ctrl+alt should produce bytes");
            assert_eq!(
                bytes_ctrl_alt,
                ch.as_bytes(),
                "AltGr '{}' must NOT prepend 0x1b when ctrl+alt=true",
                ch
            );
        }
    }

    #[test]
    fn test_alt_ascii_prepends_escape() {
        for ch in ["a", "b", "f", "x", "1"] {
            let key = Key::Character(ch.into());
            let bytes = encode_key_to_vt_bytes(&key, Some(ch), false, true, false)
                .expect("Alt+ASCII should produce ESC-prefixed bytes");
            assert_eq!(bytes, vec![0x1b, ch.as_bytes()[0]]);
        }

        // Ctrl+Alt+ASCII must NOT prepend ESC (only alt && !ctrl)
        let key = Key::Character("a".into());
        let bytes = encode_key_to_vt_bytes(&key, Some("a"), true, true, false)
            .expect("Ctrl+Alt+a should produce raw byte");
        assert_eq!(bytes, b"a");
    }

    #[test]
    fn test_vt_key_mapping() {
        let enter = encode_key_to_vt_bytes(&Key::Named(NamedKey::Enter), None, false, false, false);
        assert_eq!(enter, Some(vec![0x0d]));

        let esc = encode_key_to_vt_bytes(&Key::Named(NamedKey::Escape), None, false, false, false);
        assert_eq!(esc, Some(vec![0x1b]));

        let ctrl_c =
            encode_key_to_vt_bytes(&Key::Character("c".into()), Some("c"), true, false, false);
        assert_eq!(ctrl_c, Some(vec![0x03]));
    }

    #[test]
    fn test_vt_navigation_and_backtab() {
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Named(NamedKey::Tab), None, false, false, false),
            Some(b"\t".to_vec())
        );
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Named(NamedKey::Tab), None, false, false, true),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Named(NamedKey::ArrowUp), None, false, false, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Named(NamedKey::Delete), None, false, false, false),
            Some(b"\x1b[3~".to_vec())
        );
    }

    #[test]
    fn test_ctrl_special_ascii_mappings() {
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Character("[".into()), Some("["), true, false, false),
            Some(vec![0x1b])
        );
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Character(" ".into()), Some(" "), true, false, false),
            Some(vec![0x00])
        );
        assert_eq!(
            encode_key_to_vt_bytes(&Key::Character("_".into()), Some("_"), true, false, false),
            Some(vec![0x1f])
        );
    }

    #[test]
    fn test_wl_paste_args_selection_modes() {
        assert_eq!(build_wl_paste_args(false), vec!["--no-newline"]);
        assert_eq!(build_wl_paste_args(true), vec!["--primary", "--no-newline"]);
    }
}
