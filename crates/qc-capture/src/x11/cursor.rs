//! 커서를 캡처 이미지에 얹는다.
//!
//! X11의 GetImage는 커서를 포함하지 않는다 — 커서는 하드웨어 평면에 따로
//! 그려지기 때문이다. 넣고 싶으면 XFIXES로 지금 모양과 위치를 따로 받아
//! 직접 합성해야 한다. (Windows 판에서 DXGI 중복화가 커서를 안 준다고 적어
//! 둔 것과 같은 사정이다)
//!
//! XFIXES가 주는 픽셀은 **알파가 곱해진** ARGB다. 그대로 더하면 반투명한
//! 커서(I빔의 테두리, 로딩 커서의 그림자)가 두 번 어두워진다.

use x11rb::protocol::xfixes::ConnectionExt as _;

use qc_core::image::{CpuImage, Rect};
use qc_ui::x11::X11;

/// 캡처 결과 위에 커서를 그린다. `origin`은 그 이미지의 왼쪽 위가 화면
/// 어디였는지다.
///
/// 커서가 이미지 바깥에 있으면 아무 일도 하지 않는다 — 다른 모니터를 찍는
/// 동안 커서가 이쪽에 있는 경우가 그렇다.
pub fn composite_cursor(x11: &X11, image: &mut CpuImage, origin: (i32, i32)) -> bool {
    if !x11.ext.xfixes {
        return false;
    }
    let Some(c) = x11.conn.xfixes_get_cursor_image().ok().and_then(|c| c.reply().ok()) else {
        return false;
    };
    if c.width == 0 || c.height == 0 {
        return false;
    }

    // 커서 그림의 왼쪽 위가 이미지 안에서 어디인지.
    let cx = c.x as i32 - c.xhot as i32 - origin.0;
    let cy = c.y as i32 - c.yhot as i32 - origin.1;

    let bounds = Rect::from_xywh(0, 0, image.width as i32, image.height as i32);
    let cursor_rect = Rect::from_xywh(cx, cy, c.width as i32, c.height as i32);
    let visible = cursor_rect.intersect(&bounds);
    if visible.is_empty() {
        return false;
    }

    for y in visible.top..visible.bottom {
        let src_y = (y - cy) as usize;
        let row = image.row_mut(y as u32);
        for x in visible.left..visible.right {
            let src_x = (x - cx) as usize;
            let argb = c.cursor_image[src_y * c.width as usize + src_x];
            let a = (argb >> 24) & 0xFF;
            if a == 0 {
                continue;
            }
            // 알파가 곱해져 있으므로 `src + dst*(1-a)`로 섞는다.
            let (sr, sg, sb) = ((argb >> 16) & 0xFF, (argb >> 8) & 0xFF, argb & 0xFF);
            let d = (x as usize) * 4;
            let inv = 255 - a;
            row[d] = (sr + (row[d] as u32 * inv) / 255).min(255) as u8;
            row[d + 1] = (sg + (row[d + 1] as u32 * inv) / 255).min(255) as u8;
            row[d + 2] = (sb + (row[d + 2] as u32 * inv) / 255).min(255) as u8;
            row[d + 3] = 255;
        }
    }
    true
}
