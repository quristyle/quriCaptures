//! 커서 아래에 있는 창을 찾고, 그 창이 **눈에 보이는 경계**를 구한다.
//!
//! Windows 판에서 가장 손이 많이 간 곳이 여기였다. `GetWindowRect`가 주는
//! 사각형에는 눈에 안 보이는 리사이즈 여백이 들어 있어서, 그대로 잡으면
//! 창 둘레에 투명한 띠가 같이 찍힌다. 그래서 `DWMWA_EXTENDED_FRAME_BOUNDS`를
//! 따로 물었다.
//!
//! 리눅스에도 똑같은 문제가 있고, 원인도 같다. GTK 앱은 창 자체를 실제보다
//! 크게 잡고 바깥쪽 여백에 그림자를 그린다(클라이언트 사이드 데코레이션).
//! 그 여백 크기를 `_GTK_FRAME_EXTENTS` 속성으로 알려 주므로, 빼면 된다.
//! 반대로 창 관리자가 테두리를 그리는 앱(서버 사이드 데코레이션)은
//! `_NET_FRAME_EXTENTS`만큼 **더해야** 제목 표시줄까지 들어온다.
//!
//! ```text
//!   _NET_FRAME_EXTENTS        _GTK_FRAME_EXTENTS
//!   ┌──────────────┐          ┌ ─ ─ ─ ─ ─ ─ ─ ┐   ← 그림자(투명)
//!   │ 제목 표시줄  │            ┌─────────────┐
//!   ├──────────────┤          │ │   창 내용   │ │
//!   │   창 내용    │            └─────────────┘
//!   └──────────────┘          └ ─ ─ ─ ─ ─ ─ ─ ┘
//!   바깥쪽을 더한다            바깥쪽을 뺀다
//! ```

use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, GetWindowAttributesReply, MapState, Window,
};

use qc_core::image::Rect;
use qc_ui::x11::X11;

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub window: Window,
    pub title: String,
    pub class: String,
    pub pid: Option<u32>,
    /// 눈에 보이는 경계 (화면 좌표). 그림자 여백은 빠져 있다.
    pub rect: Rect,
    /// 속성 그대로의 경계. 디버깅용.
    pub raw_rect: Rect,
}

impl WindowInfo {
    pub fn label(&self) -> String {
        if self.title.is_empty() {
            format!("0x{:x} {}", self.window, self.rect)
        } else {
            format!("{} ({})", self.title, self.rect)
        }
    }
}

/// 창 관리자가 관리하는 창 목록을 **아래에서 위 순서로** 돌려준다.
///
/// `_NET_CLIENT_LIST_STACKING`을 쓴다. 루트의 자식을 직접 훑지 않는 이유는
/// 그 목록에 창 관리자의 장식용 프레임, 숨은 유틸리티 창, 입력 전용 창이
/// 전부 섞여 있어서 "사용자가 창이라고 부르는 것"과 멀기 때문이다.
pub fn stacking_order(x11: &X11) -> Vec<Window> {
    let list = x11.get_prop32(x11.root, x11.atoms._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW.into());
    list.into_iter().collect()
}

pub fn active_window(x11: &X11) -> Option<Window> {
    let v = x11.get_prop32(x11.root, x11.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW.into());
    v.first().copied().filter(|w| *w != 0)
}

fn attributes(x11: &X11, w: Window) -> Option<GetWindowAttributesReply> {
    x11.conn.get_window_attributes(w).ok()?.reply().ok()
}

/// 창의 화면 좌표 경계. 프레임/그림자 보정까지 끝낸 값.
pub fn window_rect(x11: &X11, w: Window) -> Option<(Rect, Rect)> {
    let geom = x11.conn.get_geometry(w).ok()?.reply().ok()?;
    // 좌표를 루트 기준으로 옮긴다. get_geometry의 x/y는 부모 기준이라
    // 창 관리자가 프레임을 씌운 창에서는 그대로 쓸 수 없다.
    let t = x11
        .conn
        .translate_coordinates(w, x11.root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let mut rect = Rect::from_xywh(
        t.dst_x as i32,
        t.dst_y as i32,
        geom.width as i32,
        geom.height as i32,
    );
    let raw = rect;

    // 서버가 장식을 그리는 창: 제목 표시줄까지 포함하도록 바깥으로 넓힌다.
    let frame = x11.get_prop32(w, x11.atoms._NET_FRAME_EXTENTS, AtomEnum::CARDINAL.into());
    if frame.len() >= 4 {
        rect.left -= frame[0] as i32;
        rect.right += frame[1] as i32;
        rect.top -= frame[2] as i32;
        rect.bottom += frame[3] as i32;
    }

    // GTK 그림자 여백: 안쪽으로 좁힌다. 둘 다 있는 경우는 없다 —
    // 장식을 누가 그리는지에 따라 하나만 붙는다.
    let gtk = x11.get_prop32(w, x11.atoms._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL.into());
    if gtk.len() >= 4 {
        rect.left += gtk[0] as i32;
        rect.right -= gtk[1] as i32;
        rect.top += gtk[2] as i32;
        rect.bottom -= gtk[3] as i32;
    }

    if rect.is_empty() {
        return Some((raw, raw));
    }
    Some((rect, raw))
}

pub fn window_title(x11: &X11, w: Window) -> String {
    x11.get_prop_text(w, x11.atoms._NET_WM_NAME)
        .or_else(|| x11.get_prop_text(w, AtomEnum::WM_NAME.into()))
        .unwrap_or_default()
}

pub fn window_class(x11: &X11, w: Window) -> String {
    // WM_CLASS는 "instance\0class\0" 모양이다. 뒤쪽이 사람이 아는 이름이다.
    let Some(text) = x11.get_prop_text(w, x11.atoms.WM_CLASS) else {
        return String::new();
    };
    text.split('\0').filter(|s| !s.is_empty()).last().unwrap_or("").to_string()
}

pub fn window_pid(x11: &X11, w: Window) -> Option<u32> {
    x11.get_prop32(w, x11.atoms._NET_WM_PID, AtomEnum::CARDINAL.into())
        .first()
        .copied()
}

pub fn describe(x11: &X11, w: Window) -> Option<WindowInfo> {
    let (rect, raw_rect) = window_rect(x11, w)?;
    Some(WindowInfo {
        window: w,
        title: window_title(x11, w),
        class: window_class(x11, w),
        pid: window_pid(x11, w),
        rect,
        raw_rect,
    })
}

/// 눈에 보이는 창 전부를 **위에서 아래 순서로**.
///
/// `exclude`에 든 창은 건너뛴다. 선택 오버레이가 자기 자신을 "커서 아래 창"
/// 으로 집는 일을 막으려는 것이다.
pub fn visible_windows(x11: &X11, exclude: &[Window]) -> Vec<WindowInfo> {
    let mut out = Vec::new();
    for w in stacking_order(x11).into_iter().rev() {
        if exclude.contains(&w) {
            continue;
        }
        let Some(attrs) = attributes(x11, w) else { continue };
        if attrs.map_state != MapState::VIEWABLE {
            continue;
        }
        // 클릭이 통과하는 창은 건너뛴다.
        //
        // 화면 필터(야간 모드, 색 보정)나 화면 녹화 표시기 같은 상주
        // 프로그램이 화면 전체를 덮는 입력 전용 창을 띄워 둔다. 그걸 집으면
        // "창을 클릭했는데 화면 전체가 잡히는" 일이 생긴다. Windows 판에서
        // WS_EX_TRANSPARENT를 걸러 낸 것과 같은 이유다.
        if attrs.class == x11rb::protocol::xproto::WindowClass::INPUT_ONLY {
            continue;
        }
        if attrs.override_redirect {
            // 메뉴·툴팁처럼 창 관리자를 거치지 않는 것들. 목록에 보통 없지만
            // 들어오면 걸러 낸다.
            continue;
        }
        let Some(info) = describe(x11, w) else { continue };
        if info.rect.is_empty() {
            continue;
        }
        out.push(info);
    }
    out
}

/// 그 점 위에 있는 창 중 가장 위에 있는 것.
pub fn window_at(x11: &X11, x: i32, y: i32, exclude: &[Window]) -> Option<WindowInfo> {
    visible_windows(x11, exclude).into_iter().find(|w| w.rect.contains(x, y))
}

/// 지금 활성 창의 정보. 활성 창 캡처가 쓴다.
///
/// `_NET_ACTIVE_WINDOW`가 비어 있거나(창 관리자가 아직 안 떴다) 그 창이
/// 사라졌으면, 커서 아래 창으로 대신한다. 단축키를 눌렀는데 아무 일도
/// 일어나지 않는 것보다는 낫다.
pub fn active_or_pointer_window(x11: &X11, exclude: &[Window]) -> Option<WindowInfo> {
    if let Some(w) = active_window(x11) {
        if !exclude.contains(&w) {
            if let Some(info) = describe(x11, w) {
                if !info.rect.is_empty() {
                    return Some(info);
                }
            }
        }
    }
    let (px, py) = qc_ui::x11::pointer_position(x11);
    window_at(x11, px, py, exclude)
}

/// 제목에 그 글자가 들어가는 첫 창. 검증 CLI의 `--window "메모장"`용.
pub fn find_by_title(x11: &X11, needle: &str) -> Option<WindowInfo> {
    let lower = needle.to_lowercase();
    visible_windows(x11, &[])
        .into_iter()
        .find(|w| w.title.to_lowercase().contains(&lower) || w.class.to_lowercase().contains(&lower))
}
