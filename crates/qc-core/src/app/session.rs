//! 지금 어떤 세션 위에 떠 있나.
//!
//! X11 전용인 것은 **우리 사정이지 쓰는 사람 사정이 아니다.** Wayland 에
//! 떠도 Xwayland 덕에 창은 멀쩡히 뜨고 트레이도 올라가고 단축키도 잡힌다.
//! 화면만 X 로는 검게 읽힌다 — 그 자리에서 아무 말도 안 하면 프로그램이
//! 고장 난 줄 안다. 그래서 세션 종류를 한 번 보고 들고 다닌다.
//!
//! 이제 Wayland 에서도 화면은 **포털로** 받는다. 그래서 세션만 보고는
//! 「검게 찍힌다」고 말할 수 없다 — 포털이 있는지는 캡처 엔진이 안다
//! (`qc_capture::Capture::session_note`). 여기 있는 말은 **포털이 없을
//! 때**의 말이다.
//!
//! Windows 에는 갈릴 것이 없다.

/// 우리가 가릴 수 있는 만큼의 세션 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Session {
    /// 설계한 그 자리. 화면 전체를 읽을 수 있다.
    X11,
    /// Xwayland 위다. 루트 창에는 아무것도 그려져 있지 않아 **X 로는**
    /// 화면을 읽을 수 없다. 화면은 포털에게 받는다.
    Wayland,
    /// Windows, 또는 알아낼 수 없는 자리.
    Other,
}

impl Session {
    /// 사람에게 보여 줄 한 줄. **포털이 없을 때**의 말이다.
    ///
    /// 문장이 **여기 한 번만** 적혀 있다. 시작 로그·트레이 도움말·트레이
    /// 메뉴·검게 나온 캡처 알림·`--doctor` 가 모두 이것을 가져다 쓴다.
    /// 포털이 있는지는 캡처 엔진만 아므로, 부르는 쪽은 대개 이것을 바로
    /// 쓰지 않고 `Capture::session_note` 를 거친다.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Session::Wayland => Some(
                "화면 포털이 없어 캡처가 검게 찍힙니다 (xdg-desktop-portal 을 깔거나 X11 세션에서 쓰세요)",
            ),
            _ => None,
        }
    }
}

/// 환경변수만 본다. X 서버에 묻는 길은 없다 — Xwayland 도 똑같이 대답한다.
///
/// `XDG_SESSION_TYPE` 이 정본이고, 그것을 안 채워 주는 로그인 관리자가
/// 있어 소켓 쪽을 안전망으로 둔다. 순서가 중요하다: 진짜 X11 세션에서도
/// 중첩 컴포지터 때문에 `WAYLAND_DISPLAY` 가 남아 있을 수 있다.
#[cfg(unix)]
pub fn current() -> Session {
    match std::env::var("XDG_SESSION_TYPE").unwrap_or_default().as_str() {
        t if t.eq_ignore_ascii_case("wayland") => Session::Wayland,
        t if t.eq_ignore_ascii_case("x11") => Session::X11,
        _ if std::env::var_os("WAYLAND_DISPLAY").is_some() => Session::Wayland,
        _ if std::env::var_os("DISPLAY").is_some() => Session::X11,
        _ => Session::Other,
    }
}

#[cfg(windows)]
pub fn current() -> Session {
    Session::Other
}
