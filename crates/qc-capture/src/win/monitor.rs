//! 모니터 목록 — `EnumDisplayMonitors`.
//!
//! X11 의 RandR 자리다. 좌표계도 같은 뜻으로 쓴다 — 모든 모니터를 합친
//! **가상 화면** 하나가 있고, 그 안의 절대 좌표로 모니터가 놓인다. 왼쪽 위
//! 모니터가 (0,0) 이 아닐 수 있다는 점까지 똑같다.
//!
//! 물리 크기(mm)는 `GetDeviceCaps` 의 `HORZSIZE`/`VERTSIZE` 로 묻는다. X11
//! 쪽과 달리 이 값이 **대개 거짓이다** — 드라이버가 EDID 를 안 넘기면
//! Windows 가 96 DPI 를 가정하고 역산한 값을 준다. 그래서 DPI 는 물리
//! 크기가 아니라 `GetDpiForMonitor` 로 따로 묻는 편이 맞지만, 우리는 이
//! 값을 로그와 진단 출력에만 쓰므로 그대로 둔다.

use windows::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetDeviceCaps, GetMonitorInfoW, HDC, HMONITOR, HORZSIZE, MONITORINFOEXW,
    VERTSIZE,
};

use qc_core::image::Rect;

use crate::types::MonitorInfo;

/// 붙어 있는 모니터 전부. 언제나 최소 한 개를 돌려준다 — 하나도 못 찾으면
/// 가상 화면 전체를 모니터 하나로 본다.
pub fn enumerate() -> Vec<MonitorInfo> {
    let mut out: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut out as *mut Vec<MonitorInfo> as isize),
        );
    }

    if out.is_empty() {
        return vec![MonitorInfo {
            index: 0,
            name: "화면".into(),
            rect: virtual_screen(),
            primary: true,
            width_mm: 0,
            height_mm: 0,
        }];
    }

    // 왼쪽 위부터 차례로 번호를 매긴다. `--monitor 0` 이 늘 같은 화면을
    // 가리키게 하려는 것이다 — 열거 순서는 케이블을 바꿔 꽂으면 바뀐다.
    // X11 쪽과 같은 규칙이다.
    out.sort_by_key(|m| (m.rect.top, m.rect.left));
    for (i, m) in out.iter_mut().enumerate() {
        m.index = i;
    }
    out
}

unsafe extern "system" fn collect(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonitorInfo>);

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(hmon, &mut info as *mut _ as *mut _).as_bool() {
        return TRUE;
    }

    let r = info.monitorInfo.rcMonitor;
    let name = String::from_utf16_lossy(&info.szDevice)
        .trim_end_matches('\0')
        .trim_start_matches(r"\\.\")
        .to_string();

    let (mm_w, mm_h) = physical_size(&info);

    out.push(MonitorInfo {
        index: out.len(),
        name: if name.is_empty() { format!("화면 {}", out.len() + 1) } else { name },
        rect: Rect::new(r.left, r.top, r.right, r.bottom),
        // `MONITORINFOF_PRIMARY` 는 바인딩에 상수로 없다. 값은 1 이고
        // 20년 넘게 바뀐 적이 없다 (winuser.h).
        primary: info.monitorInfo.dwFlags & 1 != 0,
        width_mm: mm_w,
        height_mm: mm_h,
    });
    TRUE
}

/// 물리 크기(mm). 못 물으면 (0, 0) — "모른다"는 뜻이다.
fn physical_size(info: &MONITORINFOEXW) -> (u32, u32) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{DeleteDC, CreateDCW};

    unsafe {
        let dc = CreateDCW(
            PCWSTR(info.szDevice.as_ptr()),
            PCWSTR(info.szDevice.as_ptr()),
            PCWSTR::null(),
            None,
        );
        if dc.is_invalid() {
            return (0, 0);
        }
        let w = GetDeviceCaps(dc, HORZSIZE).max(0) as u32;
        let h = GetDeviceCaps(dc, VERTSIZE).max(0) as u32;
        let _ = DeleteDC(dc);
        (w, h)
    }
}

/// 모든 모니터를 합친 사각형.
pub fn virtual_screen() -> Rect {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        Rect::from_xywh(x, y, w, h)
    }
}

/// 커서가 있는 자리.
pub fn pointer_position() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}
