//! GDI `BitBlt` — **마지막 안전망.**
//!
//! 셋 중 가장 오래됐고 가장 잘 돈다. 원격 데스크톱, 가상 머신, 아주 오래된
//! 드라이버, 그리고 WGC·DXGI 가 둘 다 거절하는 자리에서도 그림이 나온다.
//!
//! 대신 **가속 화면이 검게 나온다.** 전체화면 게임, 하드웨어 가속을 켠
//! 동영상 재생기, 일부 브라우저의 비디오 영역이 그렇다. 그 창들은 화면에
//! 그려지는 것이 아니라 **스캔아웃 직전에 겹쳐지기** 때문에 GDI 가 읽는
//! 창 표면에는 아무것도 없다. 이것이 WGC 와 DXGI 가 있는 이유 전부다.
//!
//! 그러니 여기까지 내려왔다면 로그에 남긴다 — 사용자가 "왜 검게 나오냐" 고
//! 물을 때 답이 로그에 있어야 한다.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP,
    HGDIOBJ, SRCCOPY,
};

use qc_core::image::{CpuImage, Rect};

/// 화면의 그 영역을 읽는다. 좌표는 **가상 화면 기준**이다.
pub fn grab(rect: Rect) -> Result<CpuImage, String> {
    let (w, h) = (rect.width(), rect.height());
    if w <= 0 || h <= 0 {
        return Err("빈 영역입니다".into());
    }

    unsafe {
        // `GetDC(None)` 은 화면 전체의 DC 다. 가상 화면 좌표가 그대로 통한다.
        let screen = GetDC(HWND::default());
        if screen.is_invalid() {
            return Err("화면 DC 를 얻지 못했습니다".into());
        }
        let guard = DcGuard(screen);

        let mem = CreateCompatibleDC(screen);
        if mem.is_invalid() {
            return Err("메모리 DC 를 만들지 못했습니다".into());
        }

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // 음수 = 위에서 아래로. 우리 `CpuImage` 와 같은 방향이다.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap: HBITMAP = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| {
                let _ = DeleteDC(mem);
                format!("DIB 섹션을 만들지 못했습니다: {e}")
            })?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem);
            return Err("DIB 섹션이 비어 있습니다".into());
        }

        let old = SelectObject(mem, HGDIOBJ(bitmap.0));

        // `CAPTUREBLT` 가 있어야 **레이어드 창**(반투명 창·일부 툴팁)이
        // 같이 담긴다. 없으면 그 자리가 구멍처럼 비어 나온다.
        let ok = BitBlt(mem, 0, 0, w, h, screen, rect.left, rect.top, SRCCOPY | CAPTUREBLT);

        let mut image = CpuImage::new(w as u32, h as u32);
        if ok.is_ok() {
            let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            image.pixels.copy_from_slice(src);
            // GDI 는 BGRX 로 준다. 알파 자리는 쓰레기라 `bgrx_to_rgba_in_place`
            // 가 255 로 채운다.
            image.bgrx_to_rgba_in_place();
        }

        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem);
        drop(guard);

        if ok.is_err() {
            return Err("BitBlt 이 실패했습니다".into());
        }
        Ok(image)
    }
}

struct DcGuard(windows::Win32::Graphics::Gdi::HDC);

impl Drop for DcGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(HWND::default(), self.0);
        }
    }
}
