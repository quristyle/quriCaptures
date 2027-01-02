//! X11 한/영 전환 — XTEST 로 `XK_Hangul` 을 흘려 넣는다.
//!
//! ibus(ibus-hangul)·fcitx 는 둘 다 `XK_Hangul` 을 전환 키로 받아 준다.
//! 그래서 할 일은 "그 keysym 이 올라앉은 **키코드**를 찾아 XTEST 로 눌러
//! 주는 것" 하나다. 어려운 것은 찾는 쪽이다.
//!
//! ## 빌린 키코드
//!
//! XTEST 가 받는 것은 keysym 이 아니라 물리 키 번호다. 한/영 키가 달린
//! 한글 키보드라면 그 번호가 있지만, **101 키 배열에는 아예 없다** — 그쪽이
//! 오히려 흔하고, 그 사람들이 Shift+Space 로 전환하고 싶어 한다.
//!
//! 없으면 비어 있는 키코드(keysym 이 하나도 없는 번호) 하나를 빌려 거기에
//! `XK_Hangul` 을 올린다. `xdotool` 이 임의의 keysym 을 넣을 때 쓰는 수법과
//! 같다. 다른 점은 **되돌리는 시점**이다 — xdotool 은 한 번 쓰고 바로
//! 되돌리는데, 우리는 프로세스가 사는 동안 빌린 채로 두고 접을 때 돌려준다.
//!
//! 배열을 바꾸면 서버가 `MappingNotify` 를 뿌리고, 그것을 받은 우리는 전역
//! 단축키를 **전부 풀었다 다시 건다**(`app.rs` 의 `remap_pending`). 누를
//! 때마다 되돌리면 Shift+Space 한 번에 그 일이 두 번씩 일어난다. 빌린 채로
//! 두면 프로세스당 한 번으로 끝난다.
//!
//! 빌리는 자리는 **keysym 이 하나도 없는 번호**뿐이라 남의 키를 밟지 않는다.
//!
//! ## 넣기 전에 수식 키를 떼 준다
//!
//! 단축키가 Shift+Space 면 전환 키를 넣는 **그 순간에도 사용자의 Shift 는
//! 내려가 있다.** 그대로 넣으면 입력기가 보는 것은 `Hangul` 이 아니라
//! `Shift+Hangul` 이고, ibus 는 전환 키를 `(keyval, 수식)` 쌍으로 맞춰
//! 보므로 **아무 일도 일어나지 않는다.** Windows 는 IME 가 가상 키만 보고
//! 판단해서 이 문제가 없다 — X11 에만 있는 함정이다.
//!
//! 그래서 지금 내려가 있는 수식 키를 XTEST 로 떼고 넣는다. **다시 눌러
//! 주지는 않는다.** 떼기만 하면 최악이 "사용자가 Shift 를 쥐고 있는데
//! 서버는 떼진 줄 안다"(다음에 누르면 바로 맞는다)지만, 다시 눌러 주다
//! 그 사이에 사용자가 진짜로 떼면 **수식 키가 눌린 채로 걸린다.** 그쪽은
//! 화면 전체가 이상해지고 원인도 안 보인다 (`qc-capture-test --release`
//! 가 그 사고를 푸는 명령이다 — 우리가 그 사고를 만들 수는 없다).

use qc_core::app::hotkey::keysym;
use qc_core::{qc_info, qc_warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, Keycode};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::wrapper::ConnectionExt as _;

use crate::x11::SharedX11;

/// `xtest_fake_input` 의 이벤트 종류. `KeyPress` = 2, `KeyRelease` = 3.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;

pub struct Imp {
    x11: SharedX11,
    /// 전환 키를 넣을 번호. 처음 누를 때 한 번 찾는다.
    code: Option<Keycode>,
    /// 빌려 쓰는 중이면 (번호, 한 번호당 keysym 칸 수). 접을 때 되돌린다.
    borrowed: Option<(Keycode, u8)>,
    /// 지금 배열에서 수식 키들이 앉은 번호. 넣기 전에 떼 줄 것들이다.
    mod_codes: Vec<Keycode>,
    /// 한 번 못 찾았으면 누를 때마다 배열을 다시 읽지 않는다.
    gave_up: bool,
}

impl Imp {
    pub fn new(ui: &crate::Ui) -> Imp {
        Imp { x11: ui.x11(), code: None, borrowed: None, mod_codes: Vec::new(), gave_up: false }
    }

    pub fn toggle_hangul(&mut self) -> Result<(), String> {
        let code = match self.code {
            Some(c) => c,
            None => {
                if self.gave_up {
                    return Err(NO_SLOT.into());
                }
                match self.resolve() {
                    Some(c) => {
                        self.code = Some(c);
                        c
                    }
                    None => {
                        self.gave_up = true;
                        return Err(NO_SLOT.into());
                    }
                }
            }
        };

        self.release_modifiers();

        let fake = |kind: u8, code: Keycode| {
            self.x11
                .conn
                .xtest_fake_input(kind, code, 0, self.x11.root, 0, 0, 0)
                .map_err(|e| format!("한/영 키를 넣지 못했습니다: {e}"))
        };
        fake(KEY_PRESS, code)?;
        fake(KEY_RELEASE, code)?;
        self.x11.conn.flush().map_err(|e| format!("한/영 키를 넣지 못했습니다: {e}"))?;
        Ok(())
    }

    /// 배열이 바뀌었다 — 다음에 누를 때 번호를 다시 찾는다. 빌린 번호
    /// 기록(`borrowed`)은 남겨 둔다. 접을 때 그 자리를 비워 주는 것은 배열이
    /// 바뀐 뒤에도 해가 없다(애초에 빈 번호만 빌린다).
    pub fn keyboard_changed(&mut self) {
        self.code = None;
        self.gave_up = false;
    }

    /// 지금 내려가 있는 수식 키를 떼 준다. 머리말의 「넣기 전에 수식 키를
    /// 떼 준다」 절 참고 — **떼기만 하고 다시 누르지 않는다.**
    ///
    /// 못 해도 그냥 간다. 수식이 섞인 채로 들어가면 전환이 안 될 뿐이지,
    /// 여기서 멈추면 아무 일도 일어나지 않아 더 나쁘다.
    fn release_modifiers(&self) {
        if self.mod_codes.is_empty() {
            return;
        }
        let Ok(cookie) = self.x11.conn.query_keymap() else { return };
        let Ok(map) = cookie.reply() else { return };
        for &code in &self.mod_codes {
            // 32 바이트 비트맵. 번호 n 은 n/8 번째 바이트의 n%8 번째 비트다.
            let down = map.keys[code as usize / 8] & (1 << (code % 8)) != 0;
            if down {
                let _ =
                    self.x11.conn.xtest_fake_input(KEY_RELEASE, code, 0, self.x11.root, 0, 0, 0);
            }
        }
    }

    /// `XK_Hangul` 을 넣을 키코드를 정한다. 배열에 있으면 그것을, 없으면
    /// 빈 번호 하나를 빌린다.
    fn resolve(&mut self) -> Option<Keycode> {
        let setup = self.x11.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = self.x11.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let per = reply.keysyms_per_keycode;
        if per == 0 {
            return None;
        }

        // 떼 줘야 하는 수식 키들. 왼쪽·오른쪽을 다 모은다 — 어느 쪽을
        // 쥐고 있는지 알 수 없고, 같은 keysym 이 여러 번호에 앉기도 한다.
        const MODS: [u32; 8] = [
            keysym::SHIFT_L,
            keysym::SHIFT_R,
            keysym::CONTROL_L,
            keysym::CONTROL_R,
            keysym::ALT_L,
            keysym::ALT_R,
            keysym::SUPER_L,
            keysym::SUPER_R,
        ];
        self.mod_codes.clear();

        // 한 바퀴로 셋을 다 모은다. **중간에 빠져나가지 않는다** — 한/영
        // 키를 먼저 찾고 돌아서면 그 뒤 번호에 앉은 수식 키(대개 Super 가
        // 뒤쪽이다)를 못 보고, 그러면 떼 줘야 할 것을 놓친다.
        let mut found = None;
        let mut spare = None;
        for (i, chunk) in reply.keysyms.chunks(per as usize).enumerate() {
            let code = min + i as u8;
            if chunk.first().is_some_and(|s| MODS.contains(s)) {
                self.mod_codes.push(code);
            }
            // **첫 칸만** 본다. 뒤 칸은 Shift·AltGr 층이라, 그 번호를 그냥
            // 누르면 한/영이 아니라 첫 칸의 키가 들어간다.
            if found.is_none() && chunk.first() == Some(&keysym::HANGUL) {
                found = Some(code);
            }
            // 빈 번호는 **뒤쪽 것**을 쓴다(찾을 때마다 덮어쓴다). 앞쪽 낮은
            // 번호는 배열을 바꾸면 채워지는 일이 있지만 끝자락은 대개 끝까지
            // 비어 있다.
            if chunk.iter().all(|&s| s == 0) {
                spare = Some(code);
            }
        }

        if let Some(code) = found {
            qc_info!("한/영 전환: 키코드 {code} 를 씁니다");
            return Some(code);
        }

        let code = spare?;
        let mut syms = vec![0u32; per as usize];
        syms[0] = keysym::HANGUL;
        if self.x11.conn.change_keyboard_mapping(1, code, per, &syms).is_err()
            || self.x11.conn.sync().is_err()
        {
            qc_warn!("한/영 전환: 빈 키코드 {code} 에 전환 키를 올리지 못했습니다");
            return None;
        }
        self.borrowed = Some((code, per));
        qc_info!("한/영 전환: 배열에 한/영 키가 없어 빈 키코드 {code} 를 빌렸습니다");
        Some(code)
    }
}

impl Drop for Imp {
    fn drop(&mut self) {
        // 빌린 번호는 돌려놓는다. 두고 나가면 우리가 죽은 뒤에도 그 키가
        // 한/영으로 남아 있고, 그것을 되돌릴 방법이 사용자에게 보이지 않는다.
        let Some((code, per)) = self.borrowed.take() else { return };
        let syms = vec![0u32; per as usize];
        let _ = self.x11.conn.change_keyboard_mapping(1, code, per, &syms);
        let _ = self.x11.conn.flush();
    }
}

const NO_SLOT: &str =
    "한/영 전환 키를 넣을 자리를 찾지 못했습니다 (키보드 배열에 한/영 키가 없고 빈 키코드도 없습니다)";
