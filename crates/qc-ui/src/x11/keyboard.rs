//! 키코드를 keysym과 글자로 옮긴다.
//!
//! X11은 키 이벤트에 **물리 키 번호(키코드)** 만 실어 보낸다. "사용자가 S를
//! 눌렀다"를 알려면 지금 키보드 배열표를 보고 번역해야 하고, 그 표는 배열을
//! 바꾸면 달라진다(`MappingNotify`).
//!
//! ## 한글 입력에 대하여
//!
//! 여기서 하는 것은 **키 하나 → 글자 하나** 번역까지다. 한글은 자모를
//! 조합해야 글자가 되므로 입력기(ibus·fcitx)를 거쳐야 하는데, 그러려면
//! XIM이나 D-Bus로 입력기와 붙어야 한다. Windows 판도 편집 창의 텍스트
//! 도구에 IME를 붙이지 않았고(README의 "깜빡이는 커서가 없다" 항목), 여기서도
//! 같은 선에서 멈춘다. 영문·숫자·기호는 그대로 들어가고, 한글은 클립보드로
//! 붙여 넣는 길을 열어 둔다.

use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, Keycode, KeyButMask};

use qc_core::app::hotkey::keysym;
use super::conn::SharedX11;

pub struct Keyboard {
    x11: SharedX11,
    min: u8,
    per: usize,
    table: Vec<u32>,
    /// Shift·CapsLock·Mod를 뺀 "글자 키" 판정에 쓰는 잠금 비트.
    num_lock_mask: u16,
}

impl Keyboard {
    pub fn new(x11: SharedX11) -> Keyboard {
        let mut kb = Keyboard { x11, min: 8, per: 0, table: Vec::new(), num_lock_mask: 0x10 };
        kb.refresh();
        kb
    }

    /// 배열이 바뀌었을 때 다시 읽는다.
    pub fn refresh(&mut self) {
        let setup = self.x11.conn.setup();
        self.min = setup.min_keycode;
        let count = setup.max_keycode - setup.min_keycode + 1;
        if let Some(r) = self
            .x11
            .conn
            .get_keyboard_mapping(self.min, count)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            self.per = r.keysyms_per_keycode as usize;
            self.table = r.keysyms;
        }
    }

    fn row(&self, code: Keycode) -> Option<&[u32]> {
        if self.per == 0 || code < self.min {
            return None;
        }
        let i = (code - self.min) as usize * self.per;
        self.table.get(i..i + self.per)
    }

    /// 눌린 키의 keysym. Shift와 CapsLock을 반영한다.
    pub fn keysym(&self, code: Keycode, state: u16) -> u32 {
        let Some(row) = self.row(code) else { return 0 };
        let shift = state & u16::from(KeyButMask::SHIFT) != 0;
        let caps = state & u16::from(KeyButMask::LOCK) != 0;

        let plain = row.first().copied().unwrap_or(0);
        let shifted = row.get(1).copied().unwrap_or(plain);

        // 영문자는 CapsLock이 Shift와 같은 일을 한다. 그 밖의 키(숫자·기호)는
        // CapsLock의 영향을 받지 않는다 — 이것을 섞으면 CapsLock을 켠 채로
        // 숫자를 치면 기호가 나온다.
        let is_alpha = (0x41..=0x5A).contains(&plain)
            || (0x61..=0x7A).contains(&plain)
            || (0x41..=0x5A).contains(&shifted);

        if is_alpha {
            if shift ^ caps { shifted } else { plain }
        } else if shift {
            shifted
        } else {
            plain
        }
    }

    /// 수식 키를 뺀 keysym. 단축키 비교처럼 "어느 키냐"만 필요할 때.
    pub fn base_keysym(&self, code: Keycode) -> u32 {
        self.row(code).and_then(|r| r.first().copied()).unwrap_or(0)
    }

    /// 그 keysym이 글자라면 무엇인지.
    ///
    /// X11 keysym은 두 체계가 섞여 있다. 0x20~0xFF는 Latin-1 코드포인트와
    /// 같고, 0x01000000 이상은 `0x01000000 + 유니코드`다. 그 밖(기능 키,
    /// 숫자판)은 표로 따로 처리한다.
    pub fn char_for(&self, sym: u32, state: u16) -> Option<char> {
        if let Some(c) = keypad_char(sym, state & self.num_lock_mask != 0) {
            return Some(c);
        }
        match sym {
            0x20..=0x7E => char::from_u32(sym),
            0xA0..=0xFF => char::from_u32(sym),
            0x0100_0000..=0x0110_FFFF => char::from_u32(sym - 0x0100_0000),
            keysym::RETURN => Some('\n'),
            keysym::TAB => Some('\t'),
            _ => None,
        }
    }

    /// 키 이벤트 한 건을 바로 글자로.
    pub fn char_of_event(&self, code: Keycode, state: u16) -> Option<char> {
        let sym = self.keysym(code, state);
        self.char_for(sym, state)
    }
}

/// 숫자판. NumLock이 켜져 있으면 숫자, 아니면 방향키 노릇을 한다.
fn keypad_char(sym: u32, num_lock: bool) -> Option<char> {
    if !num_lock {
        return None;
    }
    let table: &[(u32, char)] = &[
        (0xFFB0, '0'), (0xFFB1, '1'), (0xFFB2, '2'), (0xFFB3, '3'), (0xFFB4, '4'),
        (0xFFB5, '5'), (0xFFB6, '6'), (0xFFB7, '7'), (0xFFB8, '8'), (0xFFB9, '9'),
        (0xFFAA, '*'), (0xFFAB, '+'), (0xFFAD, '-'), (0xFFAE, '.'), (0xFFAF, '/'),
        (0xFFAC, ','),
    ];
    table
        .iter()
        .find_map(|&(s, c)| if s == sym { Some(c) } else { None })
        .or_else(|| {
            let lazy: HashMap<u32, char> = HashMap::new();
            let _ = lazy;
            None
        })
}

/// 수식 키 상태를 우리 비트로 묶는다. 편집 창의 `Ctrl+S` 같은 조합 판정용.
pub fn modifiers_of(state: u16) -> u32 {
    use qc_core::app::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
    let mut m = 0;
    if state & u16::from(KeyButMask::SHIFT) != 0 { m |= MOD_SHIFT; }
    if state & u16::from(KeyButMask::CONTROL) != 0 { m |= MOD_CTRL; }
    if state & u16::from(KeyButMask::MOD1) != 0 { m |= MOD_ALT; }
    if state & u16::from(KeyButMask::MOD4) != 0 { m |= MOD_SUPER; }
    m
}
