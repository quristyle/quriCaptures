//! 편집기가 올라앉는 **플랫폼 중립 층**.
//!
//! ## 왜 있나
//!
//! 같은 편집기를 우분투와 Windows에서 돌리려고 만들었다. 그 전에는 두 판을
//! 따로 썼는데, 같은 기능을 두 번 구현하고 한쪽은 컴파일조차 못 해 보는
//! 일이 반복됐다 — 색 선택기·굵기·투명도·채운 도형이 전부 그랬다.
//!
//! ## 접점이 왜 이렇게 좁은가
//!
//! 그릴 것을 전부 **CPU에서 tiny-skia로** 만들기 때문이다. Direct2D와
//! Cairo를 추상화할 필요가 없고, 플랫폼이 할 일은 셋뿐이다.
//!
//! 1. 창을 만들고 치운다
//! 2. 입력을 한 모양의 이벤트로 올려 준다
//! 3. 픽셀 버퍼 한 장을 창에 올린다
//!
//! 그 밖에 OS가 쥐고 있어 피할 수 없는 것(클립보드, 파일 대화상자, 화면
//! 픽셀 읽기)만 함께 둔다.
//!
//! ```text
//!            편집기 (문서·캔버스·툴바·아이콘·색 선택기)   ← 전부 공유
//!                              │
//!                            qc-ui                      ← 이 크레이트
//!                   ┌──────────┴──────────┐
//!              X11 백엔드            Windows 백엔드
//!        (qc-core의 X11 코드 재사용)    (Win32 + GDI)
//! ```
//!
//! 캡처 본체(quriCapture)는 이 층을 쓰지 않는다. 거기는 진짜로 OS마다 다른
//! 부분(화면 잡기, 트레이, 전역 단축키)이고 공유해서 얻을 것이 적다.

pub mod event;

#[cfg(unix)]
pub mod x11;

#[cfg(unix)]
#[path = "backend_x11.rs"]
mod backend;

#[cfg(windows)]
#[path = "backend_win.rs"]
mod backend;

#[cfg(windows)]
mod icon_win;

pub mod capslock;
pub mod dialogs;
pub mod hotkey;
pub mod modal;
pub mod ime;
pub mod notify;
pub mod tray;

pub use event::{Event, Key, Modifiers, MouseButton, WindowId};
pub use hotkey::{HotkeyId, Hotkeys, Registration};
pub use capslock::CapsCtrl;
pub use ime::Ime;
pub use notify::{Level, Notifier};
pub use tray::{Tray, TrayEvent, TrayItem, TrayModel, DOUBLE_CLICK};

/// 다른 프로세스가 **앞으로 나오도록 허락한다.**
///
/// Windows 는 방금 입력을 받은 프로세스만 활성 창을 바꿀 수 있게 막는다.
/// 캡처 영역을 누른 것은 캡처 프로세스이므로, 편집 창 프로세스가 제 창을
/// 올리려 하면 작업 표시줄만 깜빡이고 다른 프로그램 뒤에 남는다. 그래서
/// 편집 창에 그림을 넘기기 **직전에** 캡처 쪽이 이것을 부른다.
///
/// X11 에서는 `_NET_ACTIVE_WINDOW` (출처 1) 로 이미 통하므로 할 일이 없다.
pub fn allow_foreground_handoff() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

use qc_core::image::{CpuImage, Rect};

/// 창의 성격. 창 관리자에게 알리는 방식이 플랫폼마다 달라 **뜻만** 받는다.
///
/// X11 에서는 override-redirect 와 `_NET_WM_STATE` 조합으로, Windows 에서는
/// 창 스타일과 확장 스타일로 옮긴다. 부르는 쪽은 "이 창이 무엇인가" 만
/// 말하고 방법은 백엔드가 정한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowKind {
    /// 제목 표시줄이 있는 보통 창. 히스토리 목록 같은 것.
    Normal,
    /// 제목 표시줄은 있지만 크기를 바꿀 수 없는 대화상자.
    Dialog,
    /// 창 관리자(또는 Windows)가 **관리하되 장식이 없는** 창.
    ///
    /// 제목 표시줄과 테두리를 우리가 그린다. [`WindowKind::Overlay`] 와
    /// 다른 점은 **여전히 관리된다**는 것이다 — 작업 공간을 옮기면 따라가고,
    /// 포커스를 평소처럼 받고, Alt+Tab 에도 뜬다.
    ///
    /// 끄는 일도 부르는 쪽 몫이다 — 제목 표시줄을 누른 동안
    /// [`Ui::grab_input`] 으로 포인터를 잡고 [`Ui::move_resize`] 로 옮긴다.
    ///
    /// OS 에게 맡기는 길(`WM_NCLBUTTONDOWN`/`HTCAPTION`,
    /// `_NET_WM_MOVERESIZE`)을 먼저 해 봤는데 **장식 없는 창에서는 듣지
    /// 않았다.** Windows 쪽은 `WM_SYSCOMMAND SC_MOVE` 로도 안 됐다 — 캡션도
    /// 테두리도 없는 창이라 OS 의 끌기 고리가 시작할 자리가 없다. 대신
    /// 스냅(화면 가장자리 붙이기)을 잃는다.
    Frameless,
    /// 장식 없이 위에 뜨는 팝업. 색 선택기·오른쪽 클릭 메뉴.
    ///
    /// 바깥을 누르면 닫혀야 하므로 대개 [`Ui::grab_input`]과 함께 쓴다.
    Popup,
    /// 창 관리자를 아예 거치지 않는 전체화면 오버레이. 영역 선택.
    ///
    /// 창 관리자가 끼어들면 뜨는 애니메이션이나 작업 공간 전환이 선택
    /// 동작에 섞인다. 화면을 얼려 놓고 그 위에서 고르는 UI 라 그 틈이
    /// 있으면 안 된다.
    Overlay,
    /// 시스템 트레이(알림 영역)에 들어갈 아이콘.
    ///
    /// 두 OS 가 하는 일이 꽤 다르다. X11 에서는 **우리 창을 트레이에 꽂고**
    /// (XEmbed) 아이콘을 직접 그리며 버튼 이벤트를 그대로 받는다. Windows
    /// 에서는 창이 아니라 `Shell_NotifyIcon` 등록이고, 이 창은 그 콜백
    /// 메시지를 받는 **보이지 않는 창** 노릇만 한다.
    ///
    /// 같은 것은 결과다 — 어느 쪽이든 클릭이 우리에게 온다. 그래서 클릭을
    /// 무엇으로 읽을지(한 번은 영역, 두 번은 활성 창)는 공용 코드가 정한다.
    TrayIcon,
    /// 항상 위에 뜨고 작업 표시줄·Alt+Tab 에서 빠지는 창. 화면 고정(핀).
    ///
    /// 오버레이와 달리 창 관리자가 **관리해야 한다** — 작업 공간을 옮기면
    /// 따라가야 하기 때문이다.
    Pin,
}

/// 포인터 모양. 쓰는 것만 둔다 — 늘어나면 그때 더한다.
///
/// 크기 조절 모양이 **네 가지뿐인** 것은 Windows 가 거기까지만 주기 때문이다
/// (`IDC_SIZEWE`/`SIZENS`/`SIZENWSE`/`SIZENESW`). 여덟 방향을 두면 X11 에서만
/// 뜻이 있고 Windows 에서는 둘씩 같은 그림으로 접힌다 — 한쪽에만 있는 구분은
/// 부르는 쪽이 두 OS 를 다르게 다루게 만든다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cursor {
    /// 그 창의 기본값(대개 화살표).
    Default,
    /// 십자. 영역을 고를 때 모서리를 정확히 집을 수 있어야 한다.
    Crosshair,
    /// ↔ 좌우 가장자리. 가로만 늘인다.
    ResizeH,
    /// ↕ 위아래 가장자리. 세로만 늘인다.
    ResizeV,
    /// ↖↘ 왼쪽 위·오른쪽 아래 모서리.
    ResizeNwse,
    /// ↗↙ 오른쪽 위·왼쪽 아래 모서리.
    ResizeNesw,
}

pub struct WindowOptions<'a> {
    pub kind: WindowKind,
    pub rect: Rect,
    pub title: &'a str,
}

impl<'a> WindowOptions<'a> {
    pub fn new(kind: WindowKind, rect: Rect, title: &'a str) -> Self {
        Self { kind, rect, title }
    }
}

/// 플랫폼 연결 하나. 창과 이벤트가 전부 여기서 나온다.
pub struct Ui {
    inner: backend::Backend,
}

impl Ui {
    pub fn new() -> Result<Ui, String> {
        Ok(Ui { inner: backend::Backend::new()? })
    }

    /// 데스크톱 글꼴 크기에 UI 배율을 맞춘다. 창을 만들기 전에 한 번 부른다.
    ///
    /// 창 치수와 글자 크기가 전부 이 배율을 곱해 나오므로, 첫 창이 생기기
    /// 전에 정해져 있어야 한다. 늦게 부르면 먼저 만들어진 창만 옛 배율로
    /// 남는다.
    ///
    /// 화면 dpi는 OS마다 묻는 데가 다르다. X11이면 리소스 DB의 `Xft.dpi`고,
    /// Windows는 `qc-core` 쪽에서 `GetDeviceCaps`로 직접 본다.
    pub fn init_ui_scale(&self, fonts: &qc_core::render::FontSet) {
        #[cfg(unix)]
        let dpi = crate::x11::xft_dpi(&self.x11());
        #[cfg(windows)]
        let dpi = None;
        qc_core::render::scale::init(fonts, dpi);
    }

    pub fn create_window(&mut self, opts: WindowOptions<'_>) -> Result<Window, String> {
        let id = self.inner.create_window(&opts)?;
        Ok(Window { id })
    }

    pub fn destroy_window(&mut self, window: WindowId) {
        self.inner.destroy_window(window);
    }

    pub fn show(&mut self, window: WindowId) {
        self.inner.show(window, true);
    }
    pub fn hide(&mut self, window: WindowId) {
        self.inner.show(window, false);
    }
    /// 보이되 포커스는 그대로 둔다. 하위 메뉴처럼 입력을 쥔 창 옆에
    /// 덧붙이는 창에 쓴다 — 자세한 사정은 백엔드 쪽에 적어 두었다.
    pub fn show_inactive(&mut self, window: WindowId) {
        self.inner.show_inactive(window);
    }
    pub fn raise(&mut self, window: WindowId) {
        self.inner.raise(window);
    }
    /// 창을 다른 창보다 늘 위에 둔다(`true`) / 보통 층으로 돌린다(`false`).
    pub fn set_topmost(&mut self, window: WindowId, on: bool) {
        self.inner.set_topmost(window, on);
    }
    pub fn set_title(&mut self, window: WindowId, title: &str) {
        self.inner.set_title(window, title);
    }
    pub fn move_resize(&mut self, window: WindowId, rect: Rect) {
        self.inner.move_resize(window, rect);
    }
    pub fn size(&self, window: WindowId) -> (u32, u32) {
        self.inner.size(window)
    }

    /// 화면 좌표로 본 창의 자리와 크기.
    ///
    /// [`Self::size`]와 달리 **위치까지** 준다. 핀 창을 가운데를 유지하며
    /// 키울 때처럼, 지금 어디에 있는지를 알아야 하는 자리가 있다.
    pub fn window_rect(&self, window: WindowId) -> Rect {
        self.inner.window_rect(window)
    }

    /// 포인터 모양을 바꾼다.
    pub fn set_cursor(&mut self, window: WindowId, cursor: Cursor) {
        self.inner.set_cursor(window, cursor);
    }

    /// 창 전체의 불투명도(0.0~1.0). 핀 창을 흐리게 둘 때 쓴다.
    ///
    /// X11 에서는 합성 관리자가 `_NET_WM_WINDOW_OPACITY` 를 읽어 처리한다 —
    /// **합성 관리자가 없으면 아무 일도 일어나지 않는다.** Windows 는
    /// 레이어드 창 속성이라 항상 듣는다.
    pub fn set_opacity(&mut self, window: WindowId, value: f32) {
        self.inner.set_opacity(window, value.clamp(0.0, 1.0));
    }

    /// 포인터를 화면의 그 자리로 옮긴다.
    ///
    /// 키보드만으로 영역을 고를 수 있게 하려고 둔다 — 화살표 키로 고르는
    /// 동안 포인터가 따라가지 않으면 어디를 집고 있는지 보이지 않는다.
    pub fn warp_pointer(&mut self, x: i32, y: i32) {
        self.inner.warp_pointer(x, y);
    }

    /// 그 창의 그리기 버퍼. `present`로 올린다.
    pub fn surface(&mut self, window: WindowId) -> Option<&mut Surface> {
        self.inner.surface(window)
    }

    /// 모달 팝업이 입력을 독차지한다. 바깥을 눌렀는지 알아야 하므로 필요하다.
    pub fn grab_input(&mut self, window: WindowId) -> bool {
        self.inner.grab_input(window)
    }
    pub fn release_input(&mut self) {
        self.inner.release_input();
    }

    /// 쌓여 있는 이벤트를 하나 꺼낸다. 없으면 `None` — 루프를 막지 않는다.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.inner.poll_event()
    }

    /// 꺼낸 이벤트를 **되돌려 놓는다.** 다음 [`Self::poll_event`]가 이것을
    /// 먼저 준다.
    ///
    /// 마우스 이동을 모을 때 쓴다 — 쌓인 이동을 훑다가 이동이 아닌 것이
    /// 나오면 거기서 멈춰야 하는데, 이미 꺼낸 그것을 버리면 클릭을 잃는다.
    pub fn push_back(&mut self, event: Event) {
        self.inner.push_back(event);
    }

    /// 이벤트나 깨우기 신호가 올 때까지 잔다. CPU를 쓰지 않는다.
    ///
    /// `timeout`이 `None`이면 무한정 기다린다.
    pub fn wait(&mut self, waker: &qc_core::common::Waker, timeout: Option<std::time::Duration>) {
        self.inner.wait(waker, timeout);
    }

    /// 이 연결이 밀린 요청을 서버에 흘려보낸다 (X11에서만 뜻이 있다).
    pub fn flush(&mut self) {
        self.inner.flush();
    }

    /// 창 안쪽 좌표를 화면 좌표로. 팝업을 그 아래에 띄울 때 쓴다.
    pub fn window_to_screen(&self, window: WindowId, x: i32, y: i32) -> (i32, i32) {
        self.inner.window_to_screen(window, x, y)
    }

    /// 모든 모니터를 합친 **가상 화면**.
    ///
    /// 창을 가운데 놓는 데 쓰면 안 된다 — 모니터가 여럿이면 경계에 걸치거나
    /// 화면 바깥에 뜬다. 그 용도로는 [`Ui::monitor_rect_at`] 을 써라.
    /// 여기는 오버레이처럼 **정말로 전부를 덮어야** 하는 것만 쓴다.
    pub fn screen_rect(&self) -> Rect {
        self.inner.screen_rect()
    }

    /// 그 점이 놓인 모니터 하나. 어디에도 안 걸리면 가장 가까운 것.
    ///
    /// 창을 띄울 자리를 정할 때 쓴다. 커서가 있는 모니터에 띄우면 사용자가
    /// 보고 있는 화면에 뜬다 — 편집 창이 가상 화면의 72% 로 열려 **모니터
    /// 셋에 걸쳐 4147px** 로 떴던 적이 있다. 장식을 떼기 전에는 최대화나
    /// 스냅으로 빠져나올 수 있었지만 지금은 그 길도 없다.
    ///
    /// `qc-capture` 도 모니터 목록을 들고 있지만 그쪽은 이름·DPI·주 모니터
    /// 까지 아는 캡처용이고, 편집 창은 별도 프로세스라 그 크레이트를
    /// 의존하지 않는다. 언젠가 한쪽으로 모을 자리다.
    pub fn monitor_rect_at(&self, x: i32, y: i32) -> Rect {
        self.inner.monitor_rect_at(x, y)
    }

    /// 창을 작업 표시줄로 내린다.
    ///
    /// 짝이 되는 「최대화」는 일부러 없다. 세 창 모두 장식을 떼고 테두리를
    /// 우리가 그리는데, 그 상태에서 OS 의 최대화를 쓰면 작업 표시줄까지
    /// 덮거나(Windows 의 `WS_POPUP`) 창 관리자마다 다르게 군다(X11). 부르는
    /// 쪽이 [`Self::monitor_rect_at`] 으로 직접 늘리고 원래 자리를 기억해
    /// 두는 편이 두 OS 에서 똑같이 돈다.
    pub fn minimize(&mut self, window: WindowId) {
        self.inner.minimize(window);
    }

    /// 지금 포인터가 있는 화면 좌표. 스포이드가 "어디를 찍었나"를 알아야 한다.
    pub fn pointer_position(&self) -> (i32, i32) {
        self.inner.pointer_position()
    }

    /// 화면 그 자리의 색. 색 선택기의 스포이드가 쓴다.
    pub fn screen_pixel(&self, x: i32, y: i32) -> Option<(u8, u8, u8)> {
        self.inner.screen_pixel(x, y)
    }

    /// 그림을 클립보드에 올린다. `file_uri`가 있으면 파일로도 붙여 넣게 한다.
    pub fn set_clipboard_image(&mut self, image: CpuImage, file_uri: Option<String>) -> Result<(), String> {
        self.inner.set_clipboard_image(image, file_uri)
    }

    /// 텍스트를 클립보드에 올린다. 추출한 글자 복사 등에 쓴다.
    pub fn set_clipboard_text(&mut self, text: String) -> Result<(), String> {
        self.inner.set_clipboard_text(text)
    }

    /// 모서리를 깎지 말라고 이른다. **Windows 에서만 뜻이 있다.**
    ///
    /// Windows 11 은 장식을 뺀 창까지 모서리를 둥글게 깎아 준다. 창 안을
    /// 전부 각지게 그려 놓아도 OS 가 네 귀퉁이만 둥글게 만들어서,
    /// `DWMWA_WINDOW_CORNER_PREFERENCE` 로 그만두게 한다.
    ///
    /// X11 에는 애초에 대응물이 없다 — 창 모양을 깎으려면 SHAPE 확장을
    /// 써야 하는데 우리는 쓰지 않는다. 그쪽은 늘 네모다.
    pub fn set_square_corners(&mut self, window: WindowId) {
        self.inner.set_square_corners(window);
    }

    /// 끝내기 직전에 부른다. X11에서는 클립보드를 관리자에게 넘긴다.
    pub fn flush_clipboard_on_exit(&mut self) {
        self.inner.flush_clipboard_on_exit();
    }

    /// 이 층이 **스스로** 만든 창들의 플랫폼 손잡이.
    ///
    /// 화면에 보이지 않지만 창 목록에는 올라가는 것들이다 — X11 에서는
    /// 클립보드 소유권을 쥐는 창이 그렇다. 캡처가 "창 하나 고르기" 를 할 때
    /// 이것들을 빼지 않으면 **보이지도 않는 1×1 창이 후보로 잡힌다.**
    ///
    /// 부르는 쪽이 만든 창은 여기 없다. 그쪽은 [`WindowId`] 를 들고 있고,
    /// 그 안의 값이 곧 같은 종류의 손잡이다.
    pub fn internal_windows(&self) -> Vec<u64> {
        self.inner.internal_windows()
    }

    /// 이 층이 쓰고 있는 X 연결. **유닉스 전용 비상구다.**
    ///
    /// 중립 API 로 덮지 않은 자리가 하나 있다 — 캡처 엔진(`qc-capture`)이다.
    /// 그쪽은 X11 에만 있는 일이고 Windows 대응은 따로 있으므로 중립화할
    /// 이유가 없는데, **연결은 같은 것을 써야 한다.** 연결을 둘로 두면 화면을
    /// 얼리고(UI) 그 화면을 읽는(캡처) 두 일의 순서가 서버에서 보장되지
    /// 않는다.
    ///
    /// 새 코드에서 이것을 부르고 있다면 대개 신호다 — 중립 API 에 빠진
    /// 것이 있는지 먼저 보라.
    #[cfg(unix)]
    pub fn x11(&self) -> crate::x11::SharedX11 {
        self.inner.x11()
    }
}

/// 창 하나. 실제 손잡이는 `Ui`가 쥐고 있고 이건 번호표다.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    id: WindowId,
}

impl Window {
    pub fn id(&self) -> WindowId {
        self.id
    }
}

/// 창에 올릴 픽셀 버퍼.
///
/// `pixmap`에 직접 그리고 `present`로 바뀐 자리만 올린다. 전체를 매번
/// 올리면 마우스를 움직일 때마다 8MB가 오간다.
pub struct Surface {
    pub(crate) inner: backend::SurfaceImpl,
}

impl Surface {
    /// 그릴 자리. 버퍼를 백엔드가 쥐고 있는 것은, X11에서는 공유 메모리로
    /// 바로 올리고 Windows에서는 DIB 섹션에 그대로 그리기 위해서다 —
    /// 중간에 한 벌 더 복사하지 않으려는 것이다.
    pub fn pixmap(&mut self) -> &mut tiny_skia::Pixmap {
        self.inner.pixmap_mut()
    }

    pub fn width(&self) -> u32 {
        self.inner.size().0
    }
    pub fn height(&self) -> u32 {
        self.inner.size().1
    }
    pub fn bounds(&self) -> Rect {
        Rect::from_xywh(0, 0, self.width() as i32, self.height() as i32)
    }

    /// 크기가 바뀌었으면 버퍼를 새로 잡는다. 내용은 날아간다.
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == self.width() && height == self.height() {
            return false;
        }
        self.inner.resize(width.max(1), height.max(1))
    }

    pub fn present_all(&mut self) {
        let r = self.bounds();
        self.present(&[r]);
    }

    pub fn present(&mut self, rects: &[Rect]) {
        let bounds = self.bounds();
        for r in rects {
            let r = r.intersect(&bounds);
            if !r.is_empty() {
                self.inner.present(r);
            }
        }
        self.inner.finish();
    }
}
