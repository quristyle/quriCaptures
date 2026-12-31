//! Windows 아이콘 — 우리 `.ico` 를 `HICON` 으로 만든다.
//!
//! 트레이(`tray_win`)와 창(`backend_win`)이 같이 쓴다. 창 쪽은 창 클래스의
//! `hIcon`·`hIconSm` 과 `WM_SETICON` 에 넣는다 — 작업 표시줄 단추는 실행
//! 파일 리소스의 아이콘을 쓰지만, 단추에 마우스를 올렸을 때 뜨는 **미리보기
//! 창의 제목줄**은 창의 작은 아이콘을 쓴다. 그 자리가 비어 있으면 빈
//! 아이콘이 나온다.

use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXICON, SM_CXSMICON,
};

/// 우리 아이콘을 `HICON` 으로. 원본은 두 OS 가 함께 쓰는 `.ico` 하나다
/// (`qc_core::app::icon`).
///
/// `LoadIcon` 으로 리소스에서 꺼내지 않고 픽셀에서 만드는 이유는, 리눅스
/// 쪽이 이미 그렇게 하고 있어서 **두 판이 같은 코드로 같은 크기를 고르게**
/// 하려는 것이다. 리소스에서 꺼내면 크기 고르기를 OS 가 하고, 그 규칙이
/// `icon::render` 의 것과 다르다.
pub(crate) fn make_icon(size: u32) -> Option<HICON> {
    let img = qc_core::app::icon::render(size);
    let (w, h) = (img.width as i32, img.height as i32);

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // 음수 = 위에서 아래로. 우리 픽셀 배열과 같은 방향이다.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let color: HBITMAP =
        unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()? };
    if bits.is_null() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        return None;
    }

    // 우리 내부 표현은 RGBA, Windows DIB 는 BGRA 다.
    unsafe {
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        let mut i = 0usize;
        for y in 0..img.height {
            for px in img.row(y).chunks_exact(4) {
                dst[i] = px[2];
                dst[i + 1] = px[1];
                dst[i + 2] = px[0];
                dst[i + 3] = px[3];
                i += 4;
            }
        }
    }

    // 32 비트 색 비트맵을 쓰면 알파가 모양을 정하므로 마스크는 비워 둔다.
    let mask: HBITMAP = unsafe { CreateBitmap(w, h, 1, 1, None) };

    let ii = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = unsafe { CreateIconIndirect(&ii) };

    unsafe {
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
    }

    icon.ok()
}

/// 창에 붙일 큰·작은 아이콘 한 벌. 프로세스 내내 쓰므로 한 번 만들어 둔다
/// (지우지 않는다 — 창 클래스가 끝까지 들고 있다).
///
/// 크기는 시스템이 정한 것(`SM_CXICON`·`SM_CXSMICON`)을 따른다. 매니페스트가
/// DPI 인식을 켜 두었으므로 배율이 반영된 값이 온다.
pub(crate) fn window_icons() -> (HICON, HICON) {
    use std::sync::OnceLock;
    static ICONS: OnceLock<(isize, isize)> = OnceLock::new();
    let (big, small) = *ICONS.get_or_init(|| {
        let (big, small) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)) };
        let big = make_icon(if big > 0 { big as u32 } else { 32 }).unwrap_or_default();
        let small = make_icon(if small > 0 { small as u32 } else { 16 }).unwrap_or_default();
        (big.0 as isize, small.0 as isize)
    });
    (HICON(big as _), HICON(small as _))
}
