//! 전역 단축키 — 창에 매이지 않은 키 조합을 가로챈다.
//!
//! 두 OS 가 성질은 같고 함정이 다르다.
//!
//! | | 잡는 법 | 들어오는 길 | 막히는 자리 |
//! |---|---|---|---|
//! | X11 | `XGrabKey` (루트 창) | 보통 키 이벤트 | 먼저 잡은 쪽이 임자 (`BadAccess`) |
//! | Windows | `RegisterHotKey` | `WM_HOTKEY` | 먼저 등록한 쪽이 임자. `Win+Shift+S` 는 OS 가 쥐고 있다 |
//!
//! 설정에 적히는 것은 두 OS 가 **같다** — `"Super+Shift+S"` 라는 글자이고,
//! 메모리에 들고 있을 때는 X11 keysym 이다([`qc_core::app::hotkey`]).
//! Windows 는 가상 키 코드를 받으므로 그쪽 백엔드에서만 표를 하나 거친다.
//! keysym 을 정본으로 둔 것은 설정 파일이 OS 를 타지 않게 하려는 것이다 —
//! 같은 `config.json` 을 두 OS 에서 그대로 쓸 수 있어야 한다.
//!
//! ## 들어오는 길이 둘이라 받는 자리도 둘이다
//!
//! X11 에서 잡아 둔 조합은 **보통 키 이벤트**로 루트 창에 온다. Windows 의
//! `WM_HOTKEY` 는 창에 매이지 않은 메시지다. 그래서 부르는 쪽은
//! [`Hotkeys::handle_event`] 와 [`Hotkeys::poll`] 을 둘 다 부른다 — 자기
//! OS 에서 쓰이지 않는 쪽은 언제나 `None` 을 준다.

use qc_core::app::hotkey::Hotkey;

/// 단축키 하나에 붙이는 번호. 부르는 쪽이 뜻을 정한다.
pub type HotkeyId = u32;

/// 등록을 시도한 결과 한 건. 설정 창과 로그가 쓴다.
#[derive(Clone, Debug)]
pub struct Registration {
    pub id: HotkeyId,
    pub hotkey: Hotkey,
    pub ok: bool,
    pub reason: Option<String>,
}

pub struct Hotkeys {
    inner: imp::Imp,
}

impl Hotkeys {
    pub fn new(ui: &crate::Ui) -> Hotkeys {
        Hotkeys { inner: imp::Imp::new(ui) }
    }

    /// 목록을 통째로 등록한다. 먼저 잡아 둔 것은 전부 푼다.
    pub fn register(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        self.inner.register(list)
    }

    pub fn unregister_all(&mut self) {
        self.inner.unregister_all();
    }

    /// 다른 프로그램이나 OS 가 쥐고 있는 조합을 **가로챌지.**
    ///
    /// Windows 에서만 뜻이 있다 — 거절당한 조합을 저수준 키보드 후크로
    /// 내려받는다. X11 에서는 아무 일도 하지 않는다. 그쪽에서 같은 문제는
    /// 데스크톱 설정을 정식으로 바꿔서 푼다(`qc_core::app::desktop_keys`).
    /// 성격이 다르다 — 후크는 OS 몰래 가로채는 것이고, gsettings 쪽은
    /// 되돌릴 수 있는 설정 변경이다.
    ///
    /// [`Self::register`] 보다 **먼저** 불러야 한다.
    pub fn set_intercept(&mut self, on: bool) {
        self.inner.set_intercept(on);
    }

    /// 키보드 배열이 바뀌었다. 같은 설정으로 다시 잡는다.
    pub fn remap(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        self.inner.remap(list)
    }

    /// 창 층에서 올라온 이벤트가 우리 단축키인지 본다. **X11 쪽 길.**
    pub fn handle_event(&self, event: &crate::Event) -> Option<HotkeyId> {
        self.inner.handle_event(event)
    }

    /// 밀려 있는 단축키를 꺼낸다. **Windows 쪽 길.**
    pub fn poll(&mut self) -> Option<HotkeyId> {
        self.inner.poll()
    }
}

#[cfg(unix)]
#[path = "hotkey_x11.rs"]
mod imp;

#[cfg(windows)]
#[path = "hotkey_win.rs"]
mod imp;
