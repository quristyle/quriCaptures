//! 창을 만들고 창 관리자에게 성격을 알린다.
//!
//! X11에서 "항상 위에 뜨는 장식 없는 창"을 만드는 방법은 하나가 아니다.
//! 어느 쪽을 쓰느냐에 따라 동작이 꽤 달라져서, 창 종류마다 정리해 둔다.
//!
//! | 창 | 방법 | 왜 |
//! |---|---|---|
//! | 선택 오버레이 | `override_redirect` + 키보드/포인터 잡기 | 창 관리자를 아예 거치지 않는다. 애니메이션·작업 공간 전환이 끼어들 틈이 없어야 한다 |
//! | 핀 | 보통 창 + `_NET_WM_STATE_ABOVE` + Motif 장식 끄기 | 창 관리자가 관리해야 다른 작업 공간으로 따라가고, Alt+Tab에서 빠진다 |
//! | 편집·설정·히스토리 | 보통 창 | 제목 표시줄과 최대화가 필요하다 |
//!
//! 오버레이에 `override_redirect`를 쓰는 것이 핵심이다. 보통 창으로 만들면
//! GNOME이 창 열기 애니메이션(확대되며 나타남)을 붙이는데, 그 0.2초 동안
//! 배경이 비쳐서 "화면이 얼어붙은" 느낌이 깨진다.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Window, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::COPY_DEPTH_FROM_PARENT;

use qc_core::app::icon;
use qc_core::image::Rect;
use super::conn::SharedX11;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowKind {
    /// 창 관리자를 거치지 않는 전체화면 오버레이.
    Overlay,
    /// 제목 표시줄이 있는 보통 창.
    Normal,
    /// 항상 위, 장식 없음, 작업 표시줄에서 숨김.
    Pin,
    /// 제목 표시줄이 있지만 크기를 바꿀 수 없는 대화상자.
    Dialog,
    /// 창 관리자가 관리하되 **장식이 없는** 창. 제목 표시줄을 우리가 그린다.
    Frameless,
    /// 시스템 트레이에 꽂을 아이콘 창(XEmbed).
    ///
    /// 창 관리자에게 아무것도 알리지 않는다 — 이 창의 부모는 루트가 아니라
    /// **트레이 주인**이 된다. 보여 주는 것도 그쪽이 정하므로 map 하지
    /// 않는다(`_XEMBED_INFO` 의 MAPPED 비트로 알린다).
    TrayIcon,
}

pub struct WindowOptions<'a> {
    pub kind: WindowKind,
    pub rect: Rect,
    pub title: &'a str,
    /// 받을 이벤트. 기본값에 더해진다.
    pub extra_events: EventMask,
}

impl<'a> WindowOptions<'a> {
    pub fn new(kind: WindowKind, rect: Rect, title: &'a str) -> Self {
        Self { kind, rect, title, extra_events: EventMask::NO_EVENT }
    }
}

fn base_events() -> EventMask {
    EventMask::EXPOSURE
        | EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::FOCUS_CHANGE
        | EventMask::LEAVE_WINDOW
        | EventMask::ENTER_WINDOW
}

pub fn create(x11: &SharedX11, opts: WindowOptions<'_>) -> Result<Window, String> {
    let window = x11.conn.generate_id().map_err(|e| format!("창 식별자: {e}"))?;
    let override_redirect = opts.kind == WindowKind::Overlay;

    let aux = CreateWindowAux::new()
        .event_mask(base_events() | opts.extra_events)
        .override_redirect(override_redirect as u32)
        // 배경을 칠하지 않는다. 창 관리자가 흰 사각형을 한 프레임 보여 주고
        // 그 뒤에 우리 그림이 올라오면 깜빡여 보인다.
        .background_pixmap(x11rb::NONE)
        .bit_gravity(x11rb::protocol::xproto::Gravity::NORTH_WEST);

    x11.conn
        .create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            x11.root,
            opts.rect.left as i16,
            opts.rect.top as i16,
            opts.rect.width().max(1) as u16,
            opts.rect.height().max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &aux,
        )
        .map_err(|e| format!("창을 만들지 못했습니다: {e}"))?;

    set_title(x11, window, opts.title);
    set_class(x11, window);
    set_icon(x11, window);
    set_pid(x11, window);

    // 창을 닫으려 할 때 메시지로 알려 달라고 한다. 이게 없으면 창 관리자가
    // 연결을 끊어 버려서 프로세스가 통째로 죽는다 — 편집 중이던 그림을
    // 저장할지 물어볼 기회가 사라진다.
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        x11.atoms.WM_PROTOCOLS,
        AtomEnum::ATOM,
        &[x11.atoms.WM_DELETE_WINDOW],
    );

    match opts.kind {
        // 트레이 아이콘은 창 관리자 몫이 아니다. 위에서 건 WM_PROTOCOLS 도
        // 뜻이 없지만, 있다고 해로울 것은 없어 그대로 둔다.
        WindowKind::TrayIcon => {
            // [버전, 플래그]. 플래그 1 = XEMBED_MAPPED — 꽂자마자 보여 달라.
            // 이 속성이 없으면 트레이 주인이 꽂아 주지 않는다.
            let xembed_info = x11
                .conn
                .intern_atom(false, b"_XEMBED_INFO")
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.atom);
            if let Some(a) = xembed_info {
                let _ = x11.conn.change_property32(PropMode::REPLACE, window, a, a, &[0, 1]);
            }
        }
        WindowKind::Overlay => {
            set_window_type(x11, window, x11.atoms._NET_WM_WINDOW_TYPE_DOCK);
            // 합성 관리자에게 "이 창이 떠 있는 동안 합성을 꺼도 된다"고 알린다.
            // 전체화면을 덮는 동안 합성 비용을 아끼려는 것이다.
            let _ = x11.conn.change_property32(
                PropMode::REPLACE,
                window,
                x11.atoms._NET_WM_BYPASS_COMPOSITOR,
                AtomEnum::CARDINAL,
                &[1u32],
            );
        }
        WindowKind::Pin => {
            set_window_type(x11, window, x11.atoms._NET_WM_WINDOW_TYPE_UTILITY);
            set_undecorated(x11, window);
            let _ = x11.conn.change_property32(
                PropMode::REPLACE,
                window,
                x11.atoms._NET_WM_STATE,
                AtomEnum::ATOM,
                &[
                    x11.atoms._NET_WM_STATE_ABOVE,
                    x11.atoms._NET_WM_STATE_SKIP_TASKBAR,
                    x11.atoms._NET_WM_STATE_SKIP_PAGER,
                ],
            );
        }
        WindowKind::Dialog => {
            set_window_type(x11, window, x11.atoms._NET_WM_WINDOW_TYPE_DIALOG);
        }
        WindowKind::Frameless => {
            // 대화상자로 알리되 장식만 뺀다. 창 관리자가 여전히 관리하므로
            // 작업 공간을 옮기면 따라가고, 포커스도 평소처럼 받는다 —
            // override-redirect(Overlay)와 다른 점이다.
            set_window_type(x11, window, x11.atoms._NET_WM_WINDOW_TYPE_DIALOG);
            set_undecorated(x11, window);
        }
        WindowKind::Normal => {
            set_window_type(x11, window, x11.atoms._NET_WM_WINDOW_TYPE_NORMAL);
        }
    }

    Ok(window)
}

pub fn set_title(x11: &SharedX11, window: Window, title: &str) {
    let _ = x11.conn.change_property8(
        PropMode::REPLACE,
        window,
        x11.atoms._NET_WM_NAME,
        x11.atoms.UTF8_STRING,
        title.as_bytes(),
    );
    // 고전 WM_NAME도 같이 채운다. 작업 표시줄 구현에 따라 이쪽만 보는 것이 있다.
    let _ = x11.conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        title.as_bytes(),
    );
}

fn set_class(x11: &SharedX11, window: Window) {
    // "instance\0class\0". 데스크톱이 창을 .desktop 파일과 이어 붙일 때
    // 이 값을 본다 — 작업 표시줄 아이콘이 제대로 나오려면 필요하다.
    let value = b"quricapture\0quriCapture\0";
    let _ = x11.conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        value,
    );
}

fn set_pid(x11: &SharedX11, window: Window) {
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        x11.atoms._NET_WM_PID,
        AtomEnum::CARDINAL,
        &[std::process::id()],
    );
}

fn set_icon(x11: &SharedX11, window: Window) {
    let data = icon::net_wm_icon(&[22, 32, 48]);
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        x11.atoms._NET_WM_ICON,
        AtomEnum::CARDINAL,
        &data,
    );
}

fn set_window_type(x11: &SharedX11, window: Window, ty: u32) {
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        x11.atoms._NET_WM_WINDOW_TYPE,
        AtomEnum::ATOM,
        &[ty],
    );
}

/// Motif 힌트로 장식을 끈다. 20년 넘은 규약이지만 거의 모든 창 관리자가
/// 아직 본다 — 이보다 나은 표준이 생기지 않았다.
pub fn set_undecorated(x11: &SharedX11, window: Window) {
    // flags=2(장식 지정) · functions=0 · decorations=0 · input_mode=0 · status=0
    let hints: [u32; 5] = [2, 0, 0, 0, 0];
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        x11.atoms._MOTIF_WM_HINTS,
        x11.atoms._MOTIF_WM_HINTS,
        &hints,
    );
}

/// 창이 떠 있는 동안 크기를 못 바꾸게 한다. 설정 창처럼 배치가 고정된 창용.
pub fn set_fixed_size(x11: &SharedX11, window: Window, width: u32, height: u32) {
    // WM_NORMAL_HINTS: flags(PMinSize|PMaxSize = 0x30), 그 뒤 패딩을 포함한 배열.
    let w = width as u32;
    let h = height as u32;
    let hints: [u32; 18] = [
        0x30, 0, 0, 0, 0, // flags, x, y, width, height (뒤 넷은 쓰이지 않는다)
        w, h, // min
        w, h, // max
        0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let _ = x11.conn.change_property32(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &hints,
    );
}

/// 이미 떠 있는 창을 항상 위로 올리거나 내린다.
pub fn set_above(x11: &SharedX11, window: Window, on: bool) {
    let data = [
        if on { 1u32 } else { 0 }, // _NET_WM_STATE_ADD / REMOVE
        x11.atoms._NET_WM_STATE_ABOVE,
        0,
        1, // 소스: 보통 앱
        0,
    ];
    let event = x11rb::protocol::xproto::ClientMessageEvent::new(32, window, x11.atoms._NET_WM_STATE, data);
    let _ = x11.conn.send_event(
        false,
        x11.root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    );
    let _ = x11.conn.flush();
}

pub fn map(x11: &SharedX11, window: Window) {
    let _ = x11.conn.map_window(window);
    let _ = x11.conn.flush();
}

pub fn unmap(x11: &SharedX11, window: Window) {
    let _ = x11.conn.unmap_window(window);
    let _ = x11.conn.flush();
}

pub fn destroy(x11: &SharedX11, window: Window) {
    let _ = x11.conn.destroy_window(window);
    let _ = x11.conn.flush();
}

pub fn move_resize(x11: &SharedX11, window: Window, rect: Rect) {
    let _ = x11.conn.configure_window(
        window,
        &x11rb::protocol::xproto::ConfigureWindowAux::new()
            .x(rect.left)
            .y(rect.top)
            .width(rect.width().max(1) as u32)
            .height(rect.height().max(1) as u32),
    );
    let _ = x11.conn.flush();
}

/// 창을 포커스로 올린다. 오버레이처럼 창 관리자를 거치지 않는 창은
/// 스스로 포커스를 가져와야 키 입력을 받는다.
pub fn focus(x11: &SharedX11, window: Window) {
    let _ = x11.conn.set_input_focus(
        x11rb::protocol::xproto::InputFocus::PARENT,
        window,
        x11rb::CURRENT_TIME,
    );
    let _ = x11.conn.flush();
}
