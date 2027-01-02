//! 입력기(IME) 한/영 전환 — 전환 키를 **흘려 넣는다.**
//!
//! 우리가 한글을 조합하는 것이 아니다. 전환은 포그라운드 앱이 쓰는 입력기
//! (Windows 의 한국어 IME · 리눅스의 ibus/fcitx)가 하고, 우리는 그 입력기가
//! 기다리는 **전환 키 한 번**을 대신 눌러 줄 뿐이다. 그래서 어느 창에
//! 포커스가 있든 그 창의 입력기가 알아서 받는다.
//!
//! | | 보내는 것 | 보내는 길 | 막히는 자리 |
//! |---|---|---|---|
//! | Windows | `VK_HANGUL` | `SendInput` | 관리자 권한 창 (UIPI) |
//! | X11 | `XK_Hangul` keysym | XTEST | 지금 배열에 그 키가 없을 때 |
//!
//! X11 쪽 「없을 때」는 흔하다 — 101 키 배열에는 한/영 키가 아예 없다.
//! 그때는 비어 있는 키코드 하나를 빌려 거기에 `XK_Hangul` 을 올려 두고
//! 쓴다([`ime_x11`](../ime_x11/index.html) 의 「빌린 키코드」 절).
//!
//! ## 되먹임(피드백) 걱정은 없다
//!
//! 우리가 넣은 키를 우리가 다시 보면 무한히 돈다. 두 길 다 막혀 있다 —
//! Windows 의 저수준 후크는 `LLKHF_INJECTED` 를 보고 우리 입력을 건너뛰고
//! ([`hotkey_win`](../hotkey_win/index.html)), X11 에서 우리가 잡아 둔 것은
//! Shift+Space 같은 **조합**이지 `XK_Hangul` 단독이 아니다.

/// 전환 키를 흘려 넣는 기계. 한 프로세스에 하나만 두면 된다.
///
/// X11 백엔드가 연결과 빌린 키코드를 들고 있어야 해서 함수가 아니라
/// 구조체다 — 누를 때마다 키보드 배열을 다시 읽으면 한 번에 수십 KB 를
/// 주고받게 된다.
pub struct Ime {
    inner: imp::Imp,
}

impl Ime {
    pub fn new(ui: &crate::Ui) -> Ime {
        Ime { inner: imp::Imp::new(ui) }
    }

    /// 한/영 전환 키를 한 번 누른다(누름 + 뗌).
    ///
    /// 실패하면 **왜 안 됐는지**를 글로 돌려준다. 부르는 쪽이 그대로 로그와
    /// 알림에 쓴다 — 전환이 안 될 때 사용자가 볼 수 있는 유일한 단서다.
    pub fn toggle_hangul(&mut self) -> Result<(), String> {
        self.inner.toggle_hangul()
    }

    /// 키보드 배열이 바뀌었다. 찾아 둔 키 번호를 잊고 다음에 누를 때 다시
    /// 찾는다 — Caps Lock 을 Ctrl 로 바꾸는 것처럼 데스크톱이 배열을 통째로
    /// 다시 걸면 빌려 둔 키코드가 지워진다.
    pub fn keyboard_changed(&mut self) {
        self.inner.keyboard_changed()
    }
}

#[cfg(unix)]
#[path = "ime_x11.rs"]
mod imp;

#[cfg(windows)]
#[path = "ime_win.rs"]
mod imp;
