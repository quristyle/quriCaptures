//! 커서를 그림 위에 얹는다.
//!
//! 캡처 API 들은 커서를 주지 않는다 — WGC 는 줄 수 있지만 끄는 편이 낫고,
//! DXGI 와 GDI 는 아예 안 준다. 공통으로 **찍은 뒤에 우리가 얹는다.**
//! X11 쪽에서 XFIXES 로 커서 그림을 받아 합성하는 것과 같은 자리다.
//!
//! ## 왜 `DrawIconEx` 로 그리나
//!
//! 커서의 픽셀을 직접 꺼내려면 비트맵 둘(색·마스크)을 받아 1비트 마스크와
//! 32비트 색을 손으로 합성해야 하고, 그 규칙이 커서 종류마다 다르다
//! (단색 커서·반전 커서·알파 커서). Windows 에게 그려 달라고 하면 그
//! 규칙을 OS 가 맡는다.
//!
//! 그래서 임시 DIB 한 장에 커서만 그려 놓고 그 결과를 우리 그림에
//! 알파 합성한다. 임시 DIB 는 커서 크기(대개 32×32)뿐이라 싸다.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HICON,
};

use qc_core::image::CpuImage;

/// 커서를 그림에 얹는다. `origin` 은 그림 왼쪽 위의 화면 좌표.
///
/// 커서가 숨어 있거나(전체화면 영상 재생 중) 그림 밖이면 아무 일도 하지
/// 않고 `false` 를 준다.
pub fn composite_cursor(image: &mut CpuImage, origin: (i32, i32)) -> bool {
    let Some((icon, hotspot, pos)) = current_cursor() else { return false };

    // 커서 그림의 왼쪽 위가 놓일 자리 (그림 안 좌표).
    let x = pos.0 - hotspot.0 - origin.0;
    let y = pos.1 - hotspot.1 - origin.1;

    // 커서 크기는 묻지 않고 넉넉히 잡는다. `DrawIconEx` 에 0 을 주면
    // 아이콘의 제 크기로 그린다.
    let side = 128i32;
    if x + side < 0 || y + side < 0 || x >= image.width as i32 || y >= image.height as i32 {
        return false;
    }

    let Some(sprite) = render_icon(icon, side as u32) else { return false };
    blend(image, &sprite, x, y);
    true
}

/// 지금 커서. (아이콘, 핫스팟, 화면 좌표)
fn current_cursor() -> Option<(HICON, (i32, i32), (i32, i32))> {
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        GetCursorInfo(&mut ci).ok()?;
        if ci.flags != CURSOR_SHOWING || ci.hCursor.is_invalid() {
            return None;
        }

        let icon = HICON(ci.hCursor.0);
        let mut ii = Default::default();
        GetIconInfo(icon, &mut ii).ok()?;
        // `GetIconInfo` 가 비트맵 둘을 만들어 준다. 우리는 핫스팟만 쓰고
        // 그리기는 OS 에 맡기므로 바로 돌려준다 — 안 지우면 샌다.
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }

        let POINT { x, y } = ci.ptScreenPos;
        Some((icon, (ii.xHotspot as i32, ii.yHotspot as i32), (x, y)))
    }
}

/// 커서를 투명 배경 위에 그려 RGBA 로 돌려준다.
fn render_icon(icon: HICON, side: u32) -> Option<CpuImage> {
    unsafe {
        let screen = GetDC(HWND::default());
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        ReleaseDC(HWND::default(), screen);
        if mem.is_invalid() {
            return None;
        }

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side as i32,
                biHeight: -(side as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap): Result<HBITMAP, _> =
            CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem);
            return None;
        }

        let old = SelectObject(mem, HGDIOBJ(bitmap.0));
        // DIB 는 0 으로 시작한다 — 알파 0, 즉 완전 투명이다.
        let ok = DrawIconEx(mem, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);

        let mut out = CpuImage::new(side, side);
        if ok.is_ok() {
            let src = std::slice::from_raw_parts(bits as *const u8, (side * side * 4) as usize);
            out.pixels.copy_from_slice(src);
        }

        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem);

        if ok.is_err() {
            return None;
        }

        // BGRA → RGBA. 알파는 그대로 둔다 (여기서는 뜻이 있는 값이다).
        for px in out.pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Some(out)
    }
}

/// 커서 그림을 알파 합성한다.
///
/// **알파가 0 인 커서가 있다.** 32비트 커서가 아닌 옛 커서는 `DrawIconEx`
/// 가 색만 쓰고 알파 자리를 건드리지 않아 전부 0 으로 남는다. 그 상태로
/// 알파를 믿으면 커서가 통째로 사라지므로, 색이 들어 있으면 불투명으로
/// 친다.
fn blend(dst: &mut CpuImage, src: &CpuImage, ox: i32, oy: i32) {
    for sy in 0..src.height {
        let dy = oy + sy as i32;
        if dy < 0 || dy >= dst.height as i32 {
            continue;
        }
        for sx in 0..src.width {
            let dx = ox + sx as i32;
            if dx < 0 || dx >= dst.width as i32 {
                continue;
            }
            let si = (sy as usize) * (src.stride as usize) + (sx as usize) * 4;
            let (r, g, b, mut a) =
                (src.pixels[si], src.pixels[si + 1], src.pixels[si + 2], src.pixels[si + 3]);
            if a == 0 {
                if r == 0 && g == 0 && b == 0 {
                    continue; // 정말로 빈 자리
                }
                a = 255; // 알파를 안 채우는 옛 커서
            }
            let di = (dy as usize) * (dst.stride as usize) + (dx as usize) * 4;
            let m = a as u32;
            let inv = 255 - m;
            for (k, s) in [r, g, b].into_iter().enumerate() {
                let d = dst.pixels[di + k] as u32;
                dst.pixels[di + k] = ((s as u32 * m + d * inv) / 255) as u8;
            }
        }
    }
}
