//! 화면에 있는 창 알아보기 — `EnumWindows` + DWM.
//!
//! ## 눈에 보이는 경계가 창 경계가 아니다
//!
//! `GetWindowRect` 는 **그림자와 리사이즈 여백까지 포함한** 사각형을 준다.
//! Windows 10 이후로 그 여백이 변마다 7~8px 쯤 되고, 그대로 캡처하면 창
//! 둘레에 투명한 띠가 생긴다. 사용자가 "이 창" 이라고 가리킨 것과 다르다.
//!
//! `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 가 **실제로 그려진
//! 경계**를 준다. X11 쪽에서 `_NET_FRAME_EXTENTS` 로 같은 일을 하고 있고,
//! `WindowInfo` 가 `rect`(보이는 것)와 `raw_rect`(속성 그대로)를 둘 다
//! 들고 다니는 것도 같은 이유다.
//!
//! ## 무엇을 "창" 으로 치나
//!
//! `EnumWindows` 는 보이지 않는 도구 창, 셸의 내부 창, 크기 0 짜리까지
//! 전부 준다. 사용자가 창이라고 부르는 것만 남기려고 넷을 건다 —
//! 보이는가 · 최소화되지 않았는가 · 작업 표시줄에 오르는가 · 유령 창이
//! 아닌가. 마지막은 `DWMWA_CLOAKED` 로 거른다. 다른 가상 데스크톱에 있는
//! 창과 UWP 앱의 껍데기 창이 여기 걸린다 — 안 거르면 **빈 사각형이 창
//! 후보로 잡힌다.**

use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    WindowFromPoint, GA_ROOT, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::Win32::Foundation::{CloseHandle, POINT};

use qc_core::image::Rect;

use crate::types::{WindowHandle, WindowInfo};

/// 사용자가 "창" 이라고 부를 만한 것 전부, **위에서 아래 순서로.**
///
/// `EnumWindows` 가 z 순서(위부터)로 준다. X11 쪽 `visible_windows` 는
/// 아래부터 주므로 뒤집어 맞춘다 — 부르는 쪽(오버레이)이 "앞에 있는 것
/// 부터" 로 훑기 때문이다.
pub fn visible_windows(exclude: &[WindowHandle]) -> Vec<WindowInfo> {
    let mut raw: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut raw as *mut Vec<HWND> as isize));
    }

    raw.into_iter()
        .filter(|h| !exclude.iter().any(|e| e.0 == h.0 as u64))
        .filter_map(describe_hwnd)
        .filter(|w| w.rect.width() > 1 && w.rect.height() > 1)
        .collect()
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if is_user_window(hwnd) {
        let out = &mut *(lparam.0 as *mut Vec<HWND>);
        out.push(hwnd);
    }
    TRUE
}

/// 사용자가 창이라고 부를 만한 것인가.
unsafe fn is_user_window(hwnd: HWND) -> bool {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return false;
    }
    // 루트 창만 본다. 자식 창이나 소유된 대화상자는 부모가 대표한다.
    if GetAncestor(hwnd, GA_ROOT) != hwnd {
        return false;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 {
        return false;
    }
    if GetWindowTextLengthW(hwnd) == 0 {
        return false;
    }
    if is_cloaked(hwnd) {
        return false;
    }
    true
}

/// 다른 가상 데스크톱에 있거나 셸이 숨겨 둔 창. 보이는 척하지만 그릴 것이 없다.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// 최소화된 창인가. 최소화된 창은 **화면에 그림이 없고** 좌표도
/// (-32000,-32000) 으로 치워져 있다 — 모르고 오려 내면 검정 네모가 된다.
pub fn is_minimized(window: WindowHandle) -> bool {
    let hwnd = HWND(window.0 as *mut core::ffi::c_void);
    !hwnd.is_invalid() && unsafe { IsIconic(hwnd).as_bool() }
}

pub fn describe(window: WindowHandle) -> Option<WindowInfo> {
    describe_hwnd(HWND(window.0 as *mut core::ffi::c_void))
}

fn describe_hwnd(hwnd: HWND) -> Option<WindowInfo> {
    if hwnd.is_invalid() {
        return None;
    }
    let raw_rect = window_rect_raw(hwnd)?;
    let rect = extended_frame(hwnd).unwrap_or(raw_rect);

    Some(WindowInfo {
        window: WindowHandle(hwnd.0 as u64),
        title: window_title_hwnd(hwnd),
        class: process_name(hwnd),
        pid: window_pid(hwnd),
        rect,
        raw_rect,
    })
}

fn window_rect_raw(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some(Rect::new(r.left, r.top, r.right, r.bottom))
}

/// 눈에 보이는 경계. 그림자와 리사이즈 여백이 빠져 있다.
fn extended_frame(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut core::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if ok.is_err() || r.right <= r.left || r.bottom <= r.top {
        return None;
    }
    Some(Rect::new(r.left, r.top, r.right, r.bottom))
}

fn window_title_hwnd(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// X11 의 `WM_CLASS` 자리. 거기서 쓰는 것과 같은 뜻 — "무슨 프로그램인가" —
/// 이고, Windows 에서 그에 가장 가까운 것이 실행 파일 이름이다.
fn process_name(hwnd: HWND) -> String {
    let Some(pid) = window_pid(hwnd) else { return String::new() };
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = vec![0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        if ok.is_err() {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit('\\').next().unwrap_or(&full).to_string()
    }
}

/// 그 자리에 있는 창. 우리 창은 뺀다.
pub fn window_at(x: i32, y: i32, exclude: &[WindowHandle]) -> Option<WindowInfo> {
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if hwnd.is_invalid() {
        return None;
    }
    // 자식 창이 잡혔을 수 있다. 사용자가 가리킨 것은 그 창의 주인이다.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if exclude.iter().any(|e| e.0 == root.0 as u64) {
        return None;
    }
    if !unsafe { is_user_window(root) } {
        // 작업 표시줄처럼 걸러 낸 것 위에서는 목록을 훑어 가장 위의 것을 준다.
        return visible_windows(exclude).into_iter().find(|w| w.rect.contains(x, y));
    }
    describe_hwnd(root)
}

/// 활성 창. 없으면 커서 아래 창.
pub fn active_or_pointer_window(exclude: &[WindowHandle]) -> Option<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    if !fg.is_invalid()
        && !exclude.iter().any(|e| e.0 == fg.0 as u64)
        && unsafe { is_user_window(fg) }
    {
        return describe_hwnd(fg);
    }
    let (x, y) = super::monitor::pointer_position();
    window_at(x, y, exclude)
}

/// 제목에 그 글자가 든 첫 창. 진단 CLI 의 `--window` 가 쓴다.
pub fn find_by_title(needle: &str) -> Option<WindowInfo> {
    let lower = needle.to_lowercase();
    visible_windows(&[]).into_iter().find(|w| w.title.to_lowercase().contains(&lower))
}
