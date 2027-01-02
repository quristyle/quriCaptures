//! Windows 한/영 전환 — `SendInput(VK_HANGUL)`.
//!
//! 한국어 IME 가 기다리는 키가 `VK_HANGUL`(0x15) 하나라 할 일이 많지 않다.
//! 조심할 것 둘만 적어 둔다.
//!
//! **1. 주사 코드(scan code)를 같이 넣는다.** 가상 키만 보내도 대개 먹지만,
//! 주사 코드를 보고 판단하는 앱이 있다. `MapVirtualKey` 가 0 을 돌려주면
//! (지금 배열에 한/영 키가 없다는 뜻이다) 0 인 채로 보낸다 — 가상 키만으로도
//! IME 는 알아듣는다.
//!
//! **2. Shift 가 눌린 채로 간다.** 단축키가 Shift+Space 면 전환 키를 넣는
//! 순간에도 사용자의 Shift 는 아직 내려가 있다. 떼었다 다시 눌러 주지
//! 않는다 — 같은 방식으로 도는 nShiftSpace(nexa-shortcut)가 그대로 동작하고,
//! 중간에 Shift 를 올리면 그 뗌이 포그라운드 앱으로 새어 나간다.
//!
//! 한계: 관리자 권한으로 뜬 창이 앞에 있으면 우리 입력이 그 창에 닿지
//! 않는다(UIPI). 단축키 자체도 같은 이유로 안 먹으므로 새로 생기는 제약은
//! 아니다.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, VK_HANGUL,
};

pub struct Imp {
    /// 한 번 찾아 두고 계속 쓴다. 배열이 바뀌면 0 이 되거나 값이 달라질 수
    /// 있지만, 가상 키 쪽이 정본이라 전환은 그대로 된다.
    scan: u16,
}

impl Imp {
    pub fn new(_ui: &crate::Ui) -> Imp {
        let scan = unsafe { MapVirtualKeyW(VK_HANGUL.0 as u32, MAPVK_VK_TO_VSC) } as u16;
        Imp { scan }
    }

    /// 가상 키가 정본이라 다시 찾을 것이 없다.
    pub fn keyboard_changed(&mut self) {}

    pub fn toggle_hangul(&mut self) -> Result<(), String> {
        let down = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VK_HANGUL, wScan: self.scan, ..Default::default() },
            },
        };
        let up = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_HANGUL,
                    wScan: self.scan,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        };
        let batch = [down, up];
        let sent = unsafe { SendInput(&batch, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == batch.len() {
            Ok(())
        } else {
            // 막히는 자리는 사실상 하나다 — 앞에 있는 창이 우리보다 높은
            // 권한이라 입력을 받지 않는 경우(UIPI).
            Err("한/영 키를 보내지 못했습니다 (앞 창이 관리자 권한일 수 있습니다)".into())
        }
    }
}
