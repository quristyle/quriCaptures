//! 전역 단축키 한 개를 나타내는 값과, 사람이 읽는 글자 사이의 변환.
//!
//! 수식 키 비트는 Windows 판(`MOD_ALT`/`MOD_CONTROL`/`MOD_SHIFT`/`MOD_WIN`)과
//! 같은 값을 쓴다. 설정 파일에는 어차피 `"Super+Shift+S"` 같은 글자로 적히지만,
//! 두 판의 코드를 나란히 놓고 볼 일이 많아 숫자까지 맞춰 두었다.
//!
//! 키 자체는 **X11 keysym**으로 들고 있다. 키코드가 아니라 keysym인 이유는
//! 키보드 배열이 바뀌어도 "S 자리"가 따라가야 하기 때문이다 — Dvorak으로
//! 바꾸면 S의 물리 위치는 달라지지만 사용자가 기대하는 것은 여전히 S다.

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CTRL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_SUPER: u32 = 0x0008;

/// 전역 단축키 하나. `key == 0`이면 "사용 안 함"이다.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Hotkey {
    pub modifiers: u32,
    /// X11 keysym. 영문자는 소문자 keysym(`a` = 0x61)으로 들고 있는다.
    pub key: u32,
}

impl Hotkey {
    pub const fn new(modifiers: u32, key: u32) -> Self {
        Self { modifiers, key }
    }

    pub const fn enabled(&self) -> bool {
        self.key != 0
    }

    pub const fn none() -> Self {
        Self { modifiers: 0, key: 0 }
    }

    /// `Super+Shift+S` 모양의 글자로. 비어 있으면 빈 문자열.
    ///
    /// 순서를 Super → Ctrl → Alt → Shift로 고정한다. 같은 조합이 설정
    /// 파일에서 매번 같은 글자로 보여야 diff가 읽히고, 사람이 입으로 읽는
    /// 순서("슈퍼 시프트 에스")와도 맞는다.
    pub fn format(&self) -> String {
        if !self.enabled() {
            return String::new();
        }
        let mut s = String::new();
        if self.modifiers & MOD_SUPER != 0 { s.push_str("Super+"); }
        if self.modifiers & MOD_CTRL != 0 { s.push_str("Ctrl+"); }
        if self.modifiers & MOD_ALT != 0 { s.push_str("Alt+"); }
        if self.modifiers & MOD_SHIFT != 0 { s.push_str("Shift+"); }
        s.push_str(&keysym_name(self.key));
        s
    }

    /// `Super+Shift+S` / `<Super><Shift>s` 둘 다 받는다. 뒤쪽은 GNOME의
    /// gsettings가 쓰는 표기라, 데스크톱 쪽 단축키와 비교할 때 그대로 넣는다.
    pub fn parse(text: &str) -> Option<Hotkey> {
        let text = text.trim();
        if text.is_empty() || text.eq_ignore_ascii_case("none") || text == "-" {
            return Some(Hotkey::none());
        }

        let mut modifiers = 0u32;
        let mut rest = text;

        // GNOME 표기: <Shift><Super>s
        while rest.starts_with('<') {
            let end = rest.find('>')?;
            let name = &rest[1..end];
            modifiers |= modifier_bit(name)?;
            rest = &rest[end + 1..];
        }

        // 보통 표기: Super+Shift+S
        if modifiers == 0 || rest.contains('+') {
            let parts: Vec<&str> = rest.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
            if parts.is_empty() {
                return None;
            }
            for p in &parts[..parts.len() - 1] {
                modifiers |= modifier_bit(p)?;
            }
            rest = parts[parts.len() - 1];
        }

        let key = keysym_from_name(rest.trim())?;
        Some(Hotkey { modifiers, key })
    }

    /// GNOME gsettings가 쓰는 표기로. 이쪽은 GNOME이 스스로 내보내는 순서
    /// (Control → Alt → Shift → Super)를 그대로 따른다 — 글자끼리 비교할
    /// 일이 생겼을 때 모양이 어긋나지 않게 하려는 것이다.
    pub fn to_gnome(&self) -> String {
        if !self.enabled() {
            return String::new();
        }
        let mut s = String::new();
        if self.modifiers & MOD_CTRL != 0 { s.push_str("<Control>"); }
        if self.modifiers & MOD_ALT != 0 { s.push_str("<Alt>"); }
        if self.modifiers & MOD_SHIFT != 0 { s.push_str("<Shift>"); }
        if self.modifiers & MOD_SUPER != 0 { s.push_str("<Super>"); }
        s.push_str(&gnome_key_name(self.key));
        s
    }
}

fn modifier_bit(name: &str) -> Option<u32> {
    match name.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "primary" => Some(MOD_CTRL),
        "alt" | "mod1" | "meta" => Some(MOD_ALT),
        "shift" => Some(MOD_SHIFT),
        "super" | "win" | "mod4" | "logo" | "cmd" => Some(MOD_SUPER),
        _ => None,
    }
}

// X11 keysym 상수 중 우리가 쓰는 것만. <X11/keysymdef.h>와 같은 값이다.
pub mod keysym {
    pub const BACKSPACE: u32 = 0xFF08;
    pub const TAB: u32 = 0xFF09;
    pub const RETURN: u32 = 0xFF0D;
    pub const ESCAPE: u32 = 0xFF1B;
    pub const HOME: u32 = 0xFF50;
    pub const LEFT: u32 = 0xFF51;
    pub const UP: u32 = 0xFF52;
    pub const RIGHT: u32 = 0xFF53;
    pub const DOWN: u32 = 0xFF54;
    pub const PAGE_UP: u32 = 0xFF55;
    pub const PAGE_DOWN: u32 = 0xFF56;
    pub const END: u32 = 0xFF57;
    pub const PRINT: u32 = 0xFF61;
    pub const INSERT: u32 = 0xFF63;
    pub const MENU: u32 = 0xFF67;
    pub const NUM_LOCK: u32 = 0xFF7F;
    pub const F1: u32 = 0xFFBE;
    pub const F12: u32 = 0xFFC9;
    pub const F24: u32 = 0xFFD5;
    pub const SHIFT_L: u32 = 0xFFE1;
    pub const SHIFT_R: u32 = 0xFFE2;
    pub const CONTROL_L: u32 = 0xFFE3;
    pub const CONTROL_R: u32 = 0xFFE4;
    pub const CAPS_LOCK: u32 = 0xFFE5;
    pub const ALT_L: u32 = 0xFFE9;
    pub const ALT_R: u32 = 0xFFEA;
    pub const SUPER_L: u32 = 0xFFEB;
    pub const SUPER_R: u32 = 0xFFEC;
    pub const DELETE: u32 = 0xFFFF;
    pub const SPACE: u32 = 0x0020;
    /// 한/영 전환 키(`XK_Hangul`). 단축키 **조합**으로 쓰는 키가 아니라,
    /// 전환을 일으키려고 우리가 **흘려 넣는** 키다(`qc_ui::ime`).
    pub const HANGUL: u32 = 0xFF31;
}

/// 수식 키 자체인지. 단축키 입력 칸에서 Shift만 눌렀을 때 그걸 키로 잡으면
/// 안 되므로 걸러 내는 데 쓴다.
pub fn is_modifier_keysym(sym: u32) -> bool {
    matches!(
        sym,
        keysym::SHIFT_L | keysym::SHIFT_R | keysym::CONTROL_L | keysym::CONTROL_R
            | keysym::ALT_L | keysym::ALT_R | keysym::SUPER_L | keysym::SUPER_R
            | keysym::CAPS_LOCK | keysym::NUM_LOCK
    ) || (0xFE00..0xFF00).contains(&sym)
}

/// keysym을 사람이 읽는 이름으로.
pub fn keysym_name(sym: u32) -> String {
    match sym {
        0 => return String::new(),
        keysym::SPACE => return "Space".into(),
        keysym::TAB => return "Tab".into(),
        keysym::RETURN => return "Enter".into(),
        keysym::ESCAPE => return "Esc".into(),
        keysym::BACKSPACE => return "Backspace".into(),
        keysym::DELETE => return "Delete".into(),
        keysym::INSERT => return "Insert".into(),
        keysym::HOME => return "Home".into(),
        keysym::END => return "End".into(),
        keysym::PAGE_UP => return "PageUp".into(),
        keysym::PAGE_DOWN => return "PageDown".into(),
        keysym::LEFT => return "Left".into(),
        keysym::RIGHT => return "Right".into(),
        keysym::UP => return "Up".into(),
        keysym::DOWN => return "Down".into(),
        keysym::PRINT => return "Print".into(),
        keysym::MENU => return "Menu".into(),
        keysym::HANGUL => return "Hangul".into(),
        _ => {}
    }
    if (keysym::F1..=keysym::F24).contains(&sym) {
        return format!("F{}", sym - keysym::F1 + 1);
    }
    if (0x61..=0x7a).contains(&sym) {
        // 소문자 keysym은 대문자로 보여 준다 — 사람이 그렇게 읽는다.
        return ((sym as u8 - 32) as char).to_string();
    }
    if (0x20..0x7f).contains(&sym) {
        return (sym as u8 as char).to_string();
    }
    format!("0x{sym:04X}")
}

/// 이름을 keysym으로. 영문자는 소문자 keysym으로 돌려준다.
pub fn keysym_from_name(name: &str) -> Option<u32> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let lower = n.to_ascii_lowercase();
    let sym = match lower.as_str() {
        "space" => keysym::SPACE,
        "tab" => keysym::TAB,
        "enter" | "return" => keysym::RETURN,
        "esc" | "escape" => keysym::ESCAPE,
        "backspace" => keysym::BACKSPACE,
        "delete" | "del" => keysym::DELETE,
        "insert" | "ins" => keysym::INSERT,
        "home" => keysym::HOME,
        "end" => keysym::END,
        "pageup" | "prior" | "page_up" => keysym::PAGE_UP,
        "pagedown" | "next" | "page_down" => keysym::PAGE_DOWN,
        "left" => keysym::LEFT,
        "right" => keysym::RIGHT,
        "up" => keysym::UP,
        "down" => keysym::DOWN,
        "print" | "printscreen" | "prtsc" | "sysreq" => keysym::PRINT,
        "menu" => keysym::MENU,
        "hangul" | "hanyeong" => keysym::HANGUL,
        _ => {
            if let Some(rest) = lower.strip_prefix('f') {
                if let Ok(n) = rest.parse::<u32>() {
                    if (1..=24).contains(&n) {
                        return Some(keysym::F1 + n - 1);
                    }
                }
            }
            if let Some(hex) = lower.strip_prefix("0x") {
                return u32::from_str_radix(hex, 16).ok();
            }
            let mut chars = n.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            if c.is_ascii_alphabetic() {
                return Some(c.to_ascii_lowercase() as u32);
            }
            if c.is_ascii_graphic() {
                return Some(c as u32);
            }
            return None;
        }
    };
    Some(sym)
}

/// GNOME gsettings가 쓰는 키 이름. 거의 X11 keysym 이름 그대로다.
fn gnome_key_name(sym: u32) -> String {
    match sym {
        keysym::PRINT => "Print".into(),
        keysym::SPACE => "space".into(),
        _ if (0x61..=0x7a).contains(&sym) => (sym as u8 as char).to_string(),
        _ => keysym_name(sym),
    }
}

// ---------------------------------------------------------------------------
// 추천 기본 단축키 — Super+Shift 계열.
//
// Windows 판이 Win+Shift+{S,F,A,D}를 고른 이유를 그대로 가져왔다. PrintScreen을
// 쓰지 않는다 — 70% 배열처럼 그 키가 아예 없는 키보드가 흔하고, 있더라도 손을
// 옮겨야 한다. 머리글자를 맞춰 묶었다: Select / Full / Active / Dasi(다시).
//
// 리눅스 쪽 사정도 비슷하다. GNOME은 Print·Shift+Print·Alt+Print를 자기 캡처
// 도구에 묶어 두었고, Super+Shift+S도 GNOME 42부터 캡처 UI가 쥐고 있다 —
// Windows에서 Win+Shift+S가 막혀 있던 것과 같은 모양이다. 그래서 기본값에서
// `grab_desktop_hotkeys`가 켜져 있다 (settings.rs 참고).
// ---------------------------------------------------------------------------
pub const DEFAULT_REGION: Hotkey = Hotkey::new(MOD_SUPER | MOD_SHIFT, b's' as u32);
pub const DEFAULT_MONITOR: Hotkey = Hotkey::new(MOD_SUPER | MOD_SHIFT, b'f' as u32);
pub const DEFAULT_WINDOW: Hotkey = Hotkey::new(MOD_SUPER | MOD_SHIFT, b'a' as u32);
pub const DEFAULT_REPEAT: Hotkey = Hotkey::new(MOD_SUPER | MOD_SHIFT, b'd' as u32);

/// 한/영 전환. 위 넷과 달리 **우리가 쓰는 조합이 아니라 통째로 삼키는
/// 조합이다** — 켜져 있으면 글을 쓰다 Shift+Space 를 눌러도 띄어쓰기가
/// 아니라 한/영 전환이 된다.
///
/// 그래도 기본으로 켠다. 한/영 키가 없는 101 키 배열에서 Shift+Space 로
/// 전환하는 것이 국내에서는 사실상 관례이고, 그 하나 때문에 상주 프로그램을
/// 따로 띄우던 자리를 대신하려고 넣은 기능이라 꺼 두면 있는 줄도 모른다.
/// 원하지 않으면 설정 창의 그 칸에서 Backspace 로 지우면 된다.
pub const DEFAULT_HANGUL: Hotkey = Hotkey::new(MOD_SHIFT, keysym::SPACE);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for text in ["Super+Shift+S", "Ctrl+Alt+F5", "Print", "Shift+Space"] {
            let hk = Hotkey::parse(text).expect(text);
            assert_eq!(hk.format(), text, "{text}");
        }
    }

    #[test]
    fn gnome_notation() {
        let hk = Hotkey::parse("<Shift><Super>s").unwrap();
        assert_eq!(hk, DEFAULT_REGION);
        assert_eq!(hk.to_gnome(), "<Shift><Super>s");
    }

    #[test]
    fn hangul_roundtrip() {
        // 전환 키 자체를 단축키 칸에서 누르는 사람이 있다. 0xFF31 로 보이면
        // 무슨 키인지 알 수 없으므로 이름을 준다.
        assert_eq!(keysym_name(keysym::HANGUL), "Hangul");
        assert_eq!(keysym_from_name("Hangul"), Some(keysym::HANGUL));
        assert_eq!(DEFAULT_HANGUL.format(), "Shift+Space");
        assert_eq!(Hotkey::parse("Shift+Space"), Some(DEFAULT_HANGUL));
    }

    #[test]
    fn empty_means_disabled() {
        assert!(!Hotkey::parse("").unwrap().enabled());
        assert_eq!(Hotkey::none().format(), "");
    }
}
