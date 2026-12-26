//! 트레이 아이콘 — 세 가지 길을 한 모양으로 덮는다.
//!
//! | | 어떻게 올라가나 | 메뉴를 누가 그리나 | 클릭 정책 |
//! |---|---|---|---|
//! | Windows | `Shell_NotifyIcon` | **우리** | 우리 |
//! | X11 · XEmbed | 우리 창을 트레이에 꽂는다 | **우리** | 우리 |
//! | X11 · StatusNotifierItem | D-Bus 로 항목 목록만 넘긴다 | 데스크톱 | 데스크톱 |
//!
//! X11 에서 XEmbed 를 먼저 시도하는 이유는 `imp_x11` 머리말에 적어 두었다 —
//! 한마디로 **왼쪽 클릭 한 번**을 우리가 읽을 수 있어야 Windows 판과 동작이
//! 맞는다.
//!
//! ## 메뉴는 한 번만 적는다
//!
//! 전에는 같은 메뉴를 두 벌 적었다. ksni 쪽에 한 벌, 우리가 그리는 팝업에
//! 한 벌. 항목을 더할 때마다 두 곳을 고쳐야 했고, 고르는 자리는 **번호**로
//! 맞춰져 있어서(`Some(10) => ShowHistory`) 사이에 항목을 끼워 넣으면 그
//! 아래가 전부 어긋났다.
//!
//! 그래서 [`TrayMenu`] 하나만 만들어 넘긴다. 데스크톱이 그려 주는 길에서는
//! 그대로 D-Bus 로 나가고, 우리가 그리는 길에서는 [`TrayEvent::ContextMenu`]
//! 가 올라와 부르는 쪽이 같은 목록으로 팝업을 띄운다. 고른 결과는 양쪽 다
//! **항목에 붙인 id** 로 돌아온다 — 번호가 아니라.

use std::time::Instant;

use qc_core::common::Waker;

/// 메뉴 항목 하나.
#[derive(Clone, Debug)]
pub struct TrayItem {
    /// 골랐을 때 돌아올 값. 순서가 아니라 **뜻**이다.
    pub id: u32,
    pub label: String,
    /// 오른쪽에 흐리게 붙는 단축키 글자. 없으면 빈 칸.
    pub accel: String,
    pub enabled: bool,
    /// 켬/끔 표시가 붙는 항목. `None` 이면 보통 항목.
    pub check: Option<bool>,
    /// 구분선. 이것이 참이면 나머지 칸은 뜻이 없다.
    pub separator: bool,
    /// 하위 메뉴. 비어 있지 않으면 `id` 는 쓰이지 않는다.
    pub children: Vec<TrayItem>,
}

impl TrayItem {
    pub fn new(id: u32, label: impl Into<String>) -> TrayItem {
        TrayItem {
            id,
            label: label.into(),
            accel: String::new(),
            enabled: true,
            check: None,
            separator: false,
            children: Vec::new(),
        }
    }

    pub fn accel(mut self, a: impl Into<String>) -> TrayItem {
        self.accel = a.into();
        self
    }

    pub fn enabled(mut self, on: bool) -> TrayItem {
        self.enabled = on;
        self
    }

    pub fn check(mut self, on: bool) -> TrayItem {
        self.check = Some(on);
        self
    }

    pub fn submenu(mut self, items: Vec<TrayItem>) -> TrayItem {
        self.children = items;
        self
    }

    pub fn separator() -> TrayItem {
        TrayItem {
            id: 0,
            label: String::new(),
            accel: String::new(),
            enabled: false,
            check: None,
            separator: true,
            children: Vec::new(),
        }
    }
}

/// 트레이가 보여 줄 것 전부. 바뀔 때마다 통째로 다시 넘긴다 —
/// 항목 하나를 집어 고치는 길을 두면 세 백엔드가 제각각 어긋난다.
#[derive(Clone, Debug, Default)]
pub struct TrayModel {
    pub tooltip_title: String,
    pub tooltip_body: String,
    pub menu: Vec<TrayItem>,
}

/// 트레이에서 올라온 일.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayEvent {
    /// 왼쪽 클릭 한 번.
    Activate,
    /// 왼쪽 클릭 두 번.
    ActivateTwice,
    /// 가운데 클릭.
    Middle,
    /// 오른쪽 클릭 — **부르는 쪽이 메뉴를 띄워야 한다.**
    /// 데스크톱이 메뉴를 그려 주는 길에서는 이것이 오지 않는다.
    ///
    /// `at` 은 **그 클릭이 들고 온** 화면 좌표다. 받고 나서 포인터를 다시
    /// 물어보면 안 된다 — XWayland 에서는 데스크톱이 버튼 이벤트를 지어내
    /// 보내므로 X 포인터가 아이콘 쪽으로 움직이지 않는다
    /// (`Event::MouseDown::screen`).
    ContextMenu { at: (i32, i32) },
    /// 데스크톱이 그려 준 메뉴에서 항목을 골랐다.
    MenuItem(u32),
    /// **세션이 끝나고 있다** — 로그아웃·종료·재시작.
    ///
    /// 받으면 평소 종료 경로로 접어야 한다. 워치독에게 "일부러 끝낸 것"
    /// 이라고 알리지 않으면 로그아웃 중에 캡처를 다시 띄우려 든다.
    ///
    /// **Windows 에서만 올라온다.** 거기서는 이것이 창 메시지
    /// (`WM_ENDSESSION`)로 오고, 트레이 창이 우리의 유일한 최상위 창이라
    /// 그 메시지를 받는 자리가 여기다. 유닉스에서는 같은 일이 `SIGTERM`·
    /// `SIGHUP` 으로 오고 그쪽은 신호 처리기가 받는다.
    SessionEnding,
}

/// 트레이 아이콘 하나.
pub struct Tray {
    inner: imp::Imp,
}

impl Tray {
    /// 트레이에 올린다. 올릴 곳이 아예 없으면 `None`.
    ///
    /// `waker` 는 메뉴 콜백이 **다른 스레드에서** 불리는 길(D-Bus) 때문에
    /// 필요하다. 메인 루프가 소켓에서 자고 있으면 깨워야 한다.
    pub fn new(ui: &mut crate::Ui, waker: &Waker, model: TrayModel) -> Option<Tray> {
        imp::Imp::new(ui, waker, model).map(|inner| Tray { inner })
    }

    /// 보여 줄 것이 바뀌었다. 통째로 다시 넘긴다.
    pub fn update(&mut self, model: TrayModel) {
        self.inner.update(model);
    }

    /// 지금 쓰는 길이 **메뉴를 우리가 그려야 하는** 길인가.
    ///
    /// 참이면 [`TrayEvent::ContextMenu`] 가 올라오고, 거짓이면 대신
    /// [`TrayEvent::MenuItem`] 이 올라온다.
    pub fn draws_own_menu(&self) -> bool {
        self.inner.draws_own_menu()
    }

    /// 창 층에서 올라온 이벤트가 트레이 것인지 보고 처리한다.
    pub fn handle_event(&mut self, ui: &mut crate::Ui, event: &crate::Event) -> Option<TrayEvent> {
        self.inner.handle_event(ui, event)
    }

    /// 그 창이 트레이 아이콘인가.
    ///
    /// X11 에서 XEmbed 로 꽂았을 때만 참이 된다 — 그때는 아이콘이 진짜 우리
    /// 창이라, 부르는 쪽이 "내 창 목록에 없는데 누가 눌렀지" 하고 헤매지
    /// 않게 알려 줘야 한다. 다른 길에서는 트레이가 창이 아니므로 언제나
    /// 거짓이다.
    pub fn owns_window(&self, window: crate::WindowId) -> bool {
        self.inner.owns_window(window)
    }

    /// 다른 스레드나 타이머에서 밀린 일을 꺼낸다. 루프를 돌 때마다 부른다.
    pub fn poll(&mut self) -> Option<TrayEvent> {
        self.inner.poll()
    }

    /// 기다리는 것이 확정될 시각. 메인 루프가 그때 깨어나야 한다.
    ///
    /// 왼쪽 클릭 한 번은 **두 번째가 올지 기다려야** 확정된다. 이건 피할 수
    /// 없다 — "한 번"과 "두 번"을 다르게 쓰기로 한 순간 한 번은 기다려야
    /// 한다.
    pub fn deadline(&self) -> Option<Instant> {
        self.inner.deadline()
    }

    pub fn destroy(&mut self, ui: &mut crate::Ui) {
        self.inner.destroy(ui);
    }

    /// 풍선을 띄울 자리. **Windows 전용** — `notify.rs` 가 쓴다.
    #[cfg(windows)]
    pub fn balloon_sink(&self) -> Option<(windows::Win32::Foundation::HWND, u32)> {
        self.inner.balloon_sink()
    }
}

/// 트레이 아이콘 한 변의 기준 크기. 패널이 더 작게 그려도 우리는 이 크기로
/// 그린다 — 트레이 주인이 줄여 보여 준다.
pub(crate) const ICON_SIZE: u32 = 22;

/// 두 번 누른 것으로 칠 시간.
///
/// 데스크톱의 더블클릭 간격(보통 400ms)과 맞추는 것이 옳지만, 그만큼
/// 기다리면 한 번 클릭이 굼뜨게 느껴진다. 사람이 두 번 누르는 간격은
/// 대개 그보다 짧다.
///
/// 트레이 아이콘뿐 아니라 **제목 표시줄 더블클릭**(편집 창 최대화)도 이
/// 값을 본다. 한 프로그램 안에서 기준이 둘이면 손이 헷갈린다.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(280);

#[cfg(unix)]
#[path = "tray_x11.rs"]
mod imp;

#[cfg(windows)]
#[path = "tray_win.rs"]
mod imp;
