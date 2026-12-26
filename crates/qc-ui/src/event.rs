//! 창에서 올라오는 일을 플랫폼을 모르는 말로 옮긴 것.
//!
//! X11의 `KeyPress`와 Windows의 `WM_KEYDOWN`은 담고 있는 것이 다르다 —
//! X11은 키코드와 수식 비트를, Windows는 가상 키와 별도의 `WM_CHAR`를 준다.
//! 편집기가 그 차이를 알 이유가 없으므로 여기서 한 모양으로 맞춘다.
//!
//! **글자와 키를 따로 둔 것**이 설계의 핵심이다. `Key::Char('s')`는 "S 자리
//! 키를 눌렀다"이고, `text: Some('s')`는 "글자 s가 입력됐다"이다. 단축키는
//! 앞의 것을, 텍스트 도구는 뒤의 것을 본다. 한 가지로 합치면 `Ctrl+S`를
//! 누를 때 텍스트 상자에 's'가 들어가거나, 대문자 입력이 단축키로 새어 나간다.

/// 창 하나를 가리키는 번호. 플랫폼 손잡이를 밖으로 내지 않으려고 둔다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct WindowId(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// 유닉스의 Super, Windows의 Win.
    pub meta: bool,
}

impl Modifiers {
    pub fn none(&self) -> bool {
        !self.ctrl && !self.alt && !self.meta
    }
}

/// 누른 키. 글자 키는 **소문자로 정규화해서** 담는다 — `Shift+S`도
/// `Key::Char('s')`이고, 대문자가 필요한 쪽은 `text`를 본다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Function(u8),
    Escape,
    Enter,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// 다시 그려야 한다.
    Expose { window: WindowId },
    Resized { window: WindowId, width: u32, height: u32 },
    /// 창 닫기 단추나 그에 준하는 요청. 닫을지는 받는 쪽이 정한다.
    CloseRequested { window: WindowId },
    KeyDown {
        window: WindowId,
        key: Key,
        mods: Modifiers,
        text: Option<char>,
        /// 플랫폼이 그 키에 붙인 **자기 번호**. X11 은 Shift 를 뗀 기본
        /// keysym, Windows 는 가상 키 코드다.
        ///
        /// 전역 단축키를 **녹화**할 때만 쓴다. 사용자가 아무 키 조합이나
        /// 누르면 그것을 설정 파일에 적고 다음에 다시 잡아야 하는데,
        /// [`Key`]는 우리가 뜻을 아는 키만 담으므로 그 용도로는 모자란다.
        /// 그 밖의 자리에서 이 값을 보고 있다면 거의 틀린 것이다.
        native: u32,
    },
    MouseDown {
        window: WindowId,
        x: f32,
        y: f32,
        /// 같은 자리를 **화면 기준**으로 적은 것.
        ///
        /// 창을 넘나드는 판정(메뉴 안인가 바깥인가)은 창 기준 좌표로 할 수
        /// 없어서 전에는 그때그때 포인터를 물어봤다(`Ui::pointer_position`).
        /// 그 길이 XWayland 에서 무너진다 — 패널의 트레이 아이콘을 누르면
        /// 데스크톱이 **버튼 이벤트를 지어내 보내므로**(GNOME 의
        /// `ShellTrayIcon.click`) X 포인터는 움직이지 않고, 물어보면 엉뚱한
        /// 자리가 나온다. 이벤트가 **자기 자리를 들고 오면** 묻지 않아도 된다.
        screen: (i32, i32),
        button: MouseButton,
        mods: Modifiers,
    },
    MouseUp { window: WindowId, x: f32, y: f32, screen: (i32, i32), button: MouseButton },
    MouseMove { window: WindowId, x: f32, y: f32, screen: (i32, i32), mods: Modifiers },
    /// 위로 굴리면 양수.
    Wheel { window: WindowId, x: f32, y: f32, delta: i32, mods: Modifiers },
    /// 입력이 다른 데로 갔다. 모달 창이 스스로 접을 때 쓴다.
    FocusLost { window: WindowId },
    /// 창이 정말 사라졌다.
    Destroyed { window: WindowId },

    /// 키보드 배열이 바뀌었다.
    ///
    /// 전역 단축키를 **다시 잡아야 한다.** 키 번호가 달라졌을 수 있다.
    /// (X11 `MappingNotify` / Windows `WM_INPUTLANGCHANGE`)
    ///
    /// 창이 없는 일이라 [`Event::window`]는 기본값을 준다.
    KeyboardChanged,

    /// 모니터 구성이 바뀌었다 — 해상도·대수·배치.
    ///
    /// (X11 RandR 알림 / Windows `WM_DISPLAYCHANGE`)
    ScreenChanged,

    // 트레이와 전역 단축키는 **여기 없다.**
    //
    // Windows 에서 그 둘은 창에 매이지 않은 메시지(`WM_HOTKEY`,
    // `Shell_NotifyIcon` 콜백)로 오고, X11 에서는 각각 루트 창의 키 이벤트와
    // 우리 트레이 창의 마우스 이벤트로 온다 — 담는 것이 서로 전혀 다르다.
    // 중립 이벤트 하나로 억지로 맞추면 한쪽에서는 영영 오지 않는 변종이
    // 생기므로, `tray` 와 `hotkey` 모듈이 각자 자기 길로 받아
    // `poll()` · `handle_event()` 로 올려 준다.
}

impl Event {
    pub fn window(&self) -> WindowId {
        match self {
            Event::Expose { window }
            | Event::Resized { window, .. }
            | Event::CloseRequested { window }
            | Event::KeyDown { window, .. }
            | Event::MouseDown { window, .. }
            | Event::MouseUp { window, .. }
            | Event::MouseMove { window, .. }
            | Event::Wheel { window, .. }
            | Event::FocusLost { window }
            | Event::Destroyed { window } => *window,
            // 창에 매이지 않은 일. 받는 쪽이 창으로 가르지 않게 기본값을 준다.
            Event::KeyboardChanged | Event::ScreenChanged => WindowId::default(),
        }
    }

    /// 마우스가 움직인 것인지. 이동 이벤트는 모아서 마지막 것만 쓰므로
    /// 루프에서 자주 묻는다.
    pub fn is_mouse_move(&self) -> bool {
        matches!(self, Event::MouseMove { .. })
    }
}
