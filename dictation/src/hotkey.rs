use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_F1, VK_SPACE,
};

#[derive(Clone, Copy, Debug)]
pub struct Hotkey {
    pub modifiers: HOT_KEY_MODIFIERS,
    pub vk: u32,
}

pub fn parse_hotkey(spec: &str) -> Result<Hotkey, String> {
    let mut modifiers = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;
    for part in spec.split('+') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_lowercase().as_str() {
            "ctrl" | "control" | "контроль" => modifiers |= MOD_CONTROL,
            "alt" => modifiers |= MOD_ALT,
            "shift" | "шифт" => modifiers |= MOD_SHIFT,
            "win" | "windows" => modifiers |= MOD_WIN,
            other => {
                if vk.is_some() {
                    return Err("В горячей клавише должна быть одна основная клавиша.".into());
                }
                vk = Some(parse_vk(other)?);
            }
        }
    }
    let vk = vk.ok_or_else(|| "Не указана основная клавиша горячей клавиши.".to_string())?;
    if modifiers == MOD_NOREPEAT {
        return Err("Добавьте модификатор: Ctrl, Alt, Shift или Win.".into());
    }
    Ok(Hotkey { modifiers, vk })
}

fn parse_vk(token: &str) -> Result<u32, String> {
    if token.eq_ignore_ascii_case("space") || token == "пробел" {
        return Ok(VK_SPACE.0 as u32);
    }
    if let Some(rest) = token.strip_prefix('f').or_else(|| token.strip_prefix('F')) {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Ok(VK_F1.0 as u32 + n - 1);
            }
        }
    }
    if token.len() == 1 {
        let c = token.chars().next().unwrap().to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Ok(c as u32);
        }
    }
    match token.to_lowercase().as_str() {
        "pause" => Ok(0x13),
        "insert" | "ins" => Ok(0x2D),
        "home" => Ok(0x24),
        "end" => Ok(0x23),
        "pgup" | "pageup" => Ok(0x21),
        "pgdn" | "pagedown" => Ok(0x22),
        _ => Err(format!("Неизвестная клавиша: {token}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_hotkey() {
        let hotkey = parse_hotkey("Ctrl+Alt+D").unwrap();
        assert_eq!(hotkey.vk, b'D' as u32);
        assert_ne!(hotkey.modifiers & MOD_CONTROL, HOT_KEY_MODIFIERS(0));
        assert_ne!(hotkey.modifiers & MOD_ALT, HOT_KEY_MODIFIERS(0));
        assert_ne!(hotkey.modifiers & MOD_NOREPEAT, HOT_KEY_MODIFIERS(0));
    }

    #[test]
    fn rejects_hotkey_without_modifier() {
        assert!(parse_hotkey("D").is_err());
    }

    #[test]
    fn rejects_two_main_keys() {
        assert!(parse_hotkey("Ctrl+A+B").is_err());
    }

    #[test]
    fn parses_capitalized_russian_modifier() {
        let hotkey = parse_hotkey("Контроль+Alt+D").unwrap();
        assert_ne!(hotkey.modifiers & MOD_CONTROL, HOT_KEY_MODIFIERS(0));
    }
}
