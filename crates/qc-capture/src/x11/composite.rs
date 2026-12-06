//! 가려진 창 한 장만 찍기.
//!
//! X11의 GetImage는 "그 자리의 화면 픽셀"을 준다. 화면 전체를 찍을 때는 그
//! 성질이 고마운데(합성이 끝난 결과가 그대로 나온다), **창 하나**를 찍을
//! 때는 반대가 된다 — 위에 덮인 창이 같이 들어온다.
//!
//! XComposite가 그 문제를 푼다. 합성 관리자가 돌고 있으면 모든 창이 화면이
//! 아니라 오프스크린 픽스맵에 그려지는데, `NameWindowPixmap`으로 그 픽스맵에
//! 이름을 붙여 직접 읽으면 **덮이기 전의 그 창만** 나온다.
//!
//! 합성 관리자가 없으면(가벼운 창 관리자, 가상머신) 창이 리다이렉트되지
//! 않아 이 길이 막힌다. 그때는 화면에서 그 창 자리를 오려 내는 수밖에 없고,
//! 그러면 덮인 창이 같이 들어온다 — 호출한 쪽에 그 사실을 알려 준다.

use x11rb::connection::Connection;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Pixmap, Window};

use qc_core::{qc_debug, qc_warn};

use qc_core::image::Rect;
use qc_ui::x11::{SharedX11, X11};

/// 루트의 바로 아래 자식까지 거슬러 올라간다.
///
/// 창 관리자가 장식을 씌우면 클라이언트 창은 프레임 창의 자식이 된다.
/// 픽스맵에 이름을 붙여야 하는 것은 **프레임 쪽**이다 — 제목 표시줄까지
/// 한 장에 들어 있어야 사용자가 기대하는 "창 한 장"이 된다.
pub fn toplevel_of(x11: &X11, window: Window) -> Window {
    let mut current = window;
    for _ in 0..16 {
        let Some(tree) = x11.conn.query_tree(current).ok().and_then(|c| c.reply().ok()) else {
            return current;
        };
        if tree.parent == x11.root || tree.parent == 0 {
            return current;
        }
        current = tree.parent;
    }
    current
}

/// 창의 오프스크린 픽스맵. 쓰고 나면 반드시 `free`로 돌려줘야 한다.
pub struct WindowPixmap {
    x11: SharedX11,
    pixmap: Pixmap,
    /// 픽스맵의 왼쪽 위가 화면 어디인지.
    pub origin: (i32, i32),
    pub width: u16,
    pub height: u16,
}

impl WindowPixmap {
    pub fn drawable(&self) -> u32 { self.pixmap }

    /// 픽스맵 안쪽 좌표로 바꾼다.
    pub fn to_local(&self, rect: Rect) -> Rect {
        rect.offset(-self.origin.0, -self.origin.1)
            .intersect(&Rect::from_xywh(0, 0, self.width as i32, self.height as i32))
    }
}

impl Drop for WindowPixmap {
    fn drop(&mut self) {
        let _ = self.x11.conn.free_pixmap(self.pixmap);
        let _ = self.x11.conn.flush();
    }
}

/// 창의 픽스맵을 얻는다. 합성 관리자가 없으면 `None`.
pub fn name_window_pixmap(x11: &SharedX11, window: Window) -> Option<WindowPixmap> {
    if !x11.ext.composite {
        return None;
    }
    let top = toplevel_of(x11, window);

    // 합성 관리자가 없는 환경에서도 우리 손으로 리다이렉트를 걸 수 있지만,
    // 그러면 화면에서 그 창이 사라진다(아무도 합성해 주지 않으므로).
    // 캡처 한 번 하자고 남의 창을 지울 수는 없어서 걸지 않는다 —
    // 리다이렉트가 이미 걸려 있을 때만 이 길을 쓴다.
    let geom = x11.conn.get_geometry(top).ok()?.reply().ok()?;
    let trans = x11.conn.translate_coordinates(top, x11.root, 0, 0).ok()?.reply().ok()?;

    let pixmap = x11.conn.generate_id().ok()?;
    let result = x11
        .conn
        .composite_name_window_pixmap(top, pixmap)
        .map_err(|e| e.to_string())
        .and_then(|c| c.check().map_err(|e| e.to_string()));

    match result {
        Ok(()) => {
            qc_debug!(
                "창 0x{top:x}의 오프스크린 픽스맵을 얻었습니다 ({}×{})",
                geom.width, geom.height
            );
            Some(WindowPixmap {
                x11: x11.clone(),
                pixmap,
                origin: (trans.dst_x as i32, trans.dst_y as i32),
                width: geom.width,
                height: geom.height,
            })
        }
        Err(e) => {
            // 합성 관리자가 없으면 BadMatch가 난다. 흔한 일이라 경고 수준은
            // 낮춰 두고, 호출한 쪽이 화면 오려내기로 넘어간다.
            qc_debug!("창 픽스맵을 얻지 못했습니다 (합성 관리자 없음?): {e}");
            let _ = x11.conn.free_pixmap(pixmap);
            None
        }
    }
}

/// 합성 관리자가 돌고 있는지. `_NET_WM_CM_S<screen>` 셀렉션의 주인이 있으면
/// 돌고 있는 것이다 — EWMH가 정해 둔 확인 방법이다.
pub fn compositor_running(x11: &X11) -> bool {
    let name = format!("_NET_WM_CM_S{}", x11.screen_num);
    let Some(atom) = x11
        .conn
        .intern_atom(false, name.as_bytes())
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
    else {
        return false;
    };
    x11.conn
        .get_selection_owner(atom)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.owner != 0)
        .unwrap_or(false)
}

/// 창 전체를 우리가 직접 리다이렉트해서 찍는 길. 쓰지 않지만, 왜 쓰지
/// 않는지를 남겨 두려고 한 줄 적어 둔다.
#[allow(dead_code)]
fn why_not_manual_redirect() {
    let _ = composite::Redirect::MANUAL;
    qc_warn!("수동 리다이렉트는 화면에서 그 창을 지우므로 쓰지 않는다");
}
