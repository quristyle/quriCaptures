//! Windows 트레이 — `Shell_NotifyIcon`.
//!
//! 리눅스와 달리 트레이 아이콘이 **창이 아니라 등록**이다. 아이콘 비트맵과
//! "클릭하면 이 창에 이 메시지를 보내라"를 한 번 넘겨 두면, 그 뒤로 클릭이
//! 콜백 메시지로 온다.
//!
//! ## 왜 자기 창을 따로 만드나
//!
//! 받을 창이 하나 필요한데, 그 창은 **보이지 않고 그릴 것도 없다.**
//! `backend_win` 의 창 만들기를 쓰면 쓰지도 않을 DIB 섹션 한 장이 딸려
//! 오고, 콜백 메시지를 중립 [`crate::Event`] 로 옮기는 변종을 하나 늘려야
//! 한다 — X11 에서는 영영 오지 않을 변종을.
//!
//! 그래서 이 모듈이 자기 창 클래스와 창 프로시저를 들고 있다. 메시지 펌프는
//! `backend_win` 의 것을 그대로 탄다 — 같은 스레드의 `DispatchMessage` 가
//! 알아서 우리 프로시저를 부른다.
//!
//! **메시지 전용 창(`HWND_MESSAGE`)을 쓰지 않는다.** 그쪽은 방송 메시지를
//! 받지 못하는데, 탐색기가 다시 뜰 때 오는 `TaskbarCreated` 가 방송이다.
//! 그것을 놓치면 탐색기를 재시작한 뒤 아이콘이 영영 사라진다.
//!
//! ## 한 번과 두 번
//!
//! C++ 판은 왼쪽 클릭 한 번을 바로 영역 캡처로 썼다. 여기서는 X11 쪽과
//! 맞춰 **한 번은 기다렸다 확정한다** — 두 번 눌렀을 때 다른 일을 하기로
//! 했으면 한 번은 기다려야 확정되기 때문이다(`tray_x11.rs` 머리말).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Instant;

use qc_core::common::Waker;
use qc_core::{qc_info, qc_warn};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    RegisterClassExW, RegisterWindowMessageW, HICON, ICONINFO, WM_CONTEXTMENU, WM_ENDSESSION,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MBUTTONUP, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::{TrayEvent, TrayModel, DOUBLE_CLICK, ICON_SIZE};
use crate::{Event, Ui};

const CLASS: PCWSTR = w!("quriCaptureTray");

/// 트레이가 클릭을 알려 올 때 쓰는 메시지. `WM_APP` 위라 OS 와 겹치지 않는다.
const MSG_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

/// 아이콘 하나뿐이라 번호는 고정이다.
const ICON_UID: u32 = 1;

thread_local! {
    /// 창 프로시저가 밀어 넣고 [`Imp::poll`] 이 꺼내 간다. UI 는 한
    /// 스레드에서만 돌므로 잠금이 필요 없다 — `backend_win` 과 같은 사정이다.
    static QUEUE: RefCell<VecDeque<Raw>> = RefCell::new(VecDeque::new());

    /// 탐색기가 다시 떴을 때 오는 방송 메시지의 번호. 실행할 때 정해진다.
    static TASKBAR_CREATED: RefCell<u32> = const { RefCell::new(0) };

    /// **오른쪽 클릭 하나를 어느 메시지로 셀 것인가.**
    ///
    /// 한 번 누르면 껍데기가 `WM_RBUTTONDOWN` · `WM_RBUTTONUP` · (버전 4 면)
    /// `WM_CONTEXTMENU` 를 **줄줄이** 보낸다. 실제로 받아 보고 확인한 차례다:
    ///
    /// ```text
    /// 0x0406 (NIN_POPUPCLOSE) · 0x0204 · 0x0205 · 0x007B
    /// ```
    ///
    /// 그래서 `WM_RBUTTONUP | WM_CONTEXTMENU` 를 함께 받으면 **한 번 누른
    /// 것이 두 번으로 센다.** 메뉴가 뜨고, 고른 일이 돌고, 그 다음 `poll`
    /// 이 큐에 남은 두 번째를 꺼내 **방금 누른 자리에 메뉴를 다시 띄웠다**
    /// (아래로 자리가 없어 위로 뒤집혀 나오는 바로 그 증상).
    ///
    /// 메뉴를 띄우는 동안에는 팝업이 자기 메시지 펌프를 돌리므로 두 번째가
    /// 그때 도착한다 — 돌려주기 직전에 큐를 비우는 것으로는 못 막는다.
    /// 막을 자리는 **들어오는 길목** 하나뿐이다.
    ///
    /// 버전 4 를 받아 줬으면 `WM_CONTEXTMENU` 만 센다. 그쪽이 더 넓다 —
    /// 키보드로 부른 것(메뉴 키 · Shift+F10)도 이 메시지로만 온다.
    /// `NIM_SETVERSION` 이 거절당했으면 옛 방식뿐이라 `WM_RBUTTONUP` 을 센다.
    static RIGHT_MSG: RefCell<u32> = const { RefCell::new(WM_RBUTTONUP) };
}

/// 창 프로시저가 올리는 날것. 두 번 클릭을 가리는 일은 [`Imp`] 가 한다.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Raw {
    Left,
    LeftDouble,
    Middle,
    /// 오른쪽 클릭과 **그 클릭이 일어난 화면 좌표**. 메뉴를 거기 띄운다.
    Right((i32, i32)),
    /// 탐색기가 다시 떴다. 아이콘을 다시 올려야 한다.
    Restored,
    /// 로그아웃·종료·재시작.
    SessionEnd,
}

pub struct Imp {
    hwnd: HWND,
    icon: HICON,
    /// 한 번 눌린 시각. 이 시간 안에 두 번째가 오면 두 번으로 친다.
    pending_click: Option<Instant>,
    /// 다시 올릴 때 쓰려고 들고 있는다.
    tooltip: String,
}

impl Imp {
    pub fn new(_ui: &mut Ui, _waker: &Waker, model: TrayModel) -> Option<Imp> {
        // Windows 의 트레이 콜백은 **우리 스레드로** 바로 온다. 깨울 일이
        // 없으므로 waker 를 쓰지 않는다 (리눅스는 D-Bus 스레드에서 와서
        // 메인 루프를 깨워야 한다).
        register_class().ok()?;
        register_taskbar_message();

        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).ok()?.into() };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!("quriCapture"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            )
        }
        .ok()?;
        if hwnd.is_invalid() {
            qc_warn!("트레이용 창을 만들지 못했습니다");
            return None;
        }

        let icon = make_icon(ICON_SIZE).unwrap_or_default();
        let tooltip = tooltip_text(&model);

        let mut me = Imp { hwnd, icon, pending_click: None, tooltip };
        if !me.add() {
            unsafe {
                let _ = DestroyWindow(me.hwnd);
            }
            return None;
        }
        qc_info!("트레이 아이콘을 올렸습니다");
        Some(me)
    }

    /// `Shell_NotifyIcon(NIM_ADD)`. 탐색기가 다시 떴을 때도 이것을 부른다.
    fn add(&mut self) -> bool {
        let mut data = self.base();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = MSG_TRAY;
        data.hIcon = self.icon;
        copy_wide(&mut data.szTip, &self.tooltip);

        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                qc_warn!("Shell_NotifyIcon(NIM_ADD) 이 거절했습니다");
                return false;
            }
            // 버전 4 로 올리면 좌표가 화면 기준으로 오고 `WM_CONTEXTMENU` 를
            // 받을 수 있다. 실패해도 옛 방식으로 돈다.
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let v4 = Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool();
            RIGHT_MSG.with(|m| {
                *m.borrow_mut() = if v4 { WM_CONTEXTMENU } else { WM_RBUTTONUP }
            });
        }
        true
    }

    fn base(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_UID,
            ..Default::default()
        }
    }

    pub fn update(&mut self, model: TrayModel) {
        // Windows 트레이에 넘길 것은 **풍선 도움말 한 덩이**뿐이다. 메뉴는
        // 우리가 그리므로 모델을 들고 있을 이유가 없다 — 부르는 쪽이
        // ContextMenu 를 받고 그때 같은 목록으로 띄운다.
        let text = tooltip_text(&model);
        if text == self.tooltip {
            return;
        }
        self.tooltip = text;

        let mut data = self.base();
        data.uFlags = NIF_TIP;
        copy_wide(&mut data.szTip, &self.tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn draws_own_menu(&self) -> bool {
        true
    }

    pub fn handle_event(&mut self, _ui: &mut Ui, _event: &Event) -> Option<TrayEvent> {
        // 트레이 클릭은 중립 이벤트로 오지 않는다. [`Self::poll`] 이 받는다.
        None
    }

    /// Windows 의 트레이 아이콘은 창이 아니라 등록이다. 우리 창 하나가
    /// 메시지를 받지만 그 창은 `Ui` 가 모르므로 여기 올라올 일이 없다.
    pub fn owns_window(&self, _window: crate::WindowId) -> bool {
        false
    }

    pub fn poll(&mut self) -> Option<TrayEvent> {
        while let Some(raw) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
            match raw {
                Raw::Restored => {
                    qc_info!("탐색기가 다시 떠서 트레이 아이콘을 다시 올립니다");
                    self.add();
                }
                Raw::Left => {
                    // 두 번째가 올지 기다린다.
                    self.pending_click = Some(Instant::now());
                }
                Raw::LeftDouble => {
                    self.pending_click = None;
                    return Some(TrayEvent::ActivateTwice);
                }
                Raw::Middle => return Some(TrayEvent::Middle),
                Raw::Right(at) => return Some(TrayEvent::ContextMenu { at }),
                Raw::SessionEnd => return Some(TrayEvent::SessionEnding),
            }
        }

        // 기다리던 한 번 클릭이 확정됐나.
        let at = self.pending_click?;
        if at.elapsed() < DOUBLE_CLICK {
            return None;
        }
        self.pending_click = None;
        Some(TrayEvent::Activate)
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending_click.map(|t| t + DOUBLE_CLICK)
    }

    pub fn destroy(&mut self, _ui: &mut Ui) {
        if self.hwnd.is_invalid() {
            return;
        }
        let data = self.base();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if !self.icon.is_invalid() {
                let _ = DestroyIcon(self.icon);
            }
            let _ = DestroyWindow(self.hwnd);
        }
        self.hwnd = HWND::default();
    }

    pub fn balloon_sink(&self) -> Option<(HWND, u32)> {
        if self.hwnd.is_invalid() {
            None
        } else {
            Some((self.hwnd, ICON_UID))
        }
    }
}

impl Drop for Imp {
    fn drop(&mut self) {
        // 아이콘을 지우지 않고 끝나면 알림 영역에 **죽은 아이콘이 남는다** —
        // 마우스를 올려야 비로소 사라진다.
        if !self.hwnd.is_invalid() {
            let data = self.base();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                if !self.icon.is_invalid() {
                    let _ = DestroyIcon(self.icon);
                }
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// 도움말은 네 줄짜리 한 덩이다. `szTip` 은 128 칸이라 넘치면 잘린다.
fn tooltip_text(model: &TrayModel) -> String {
    if model.tooltip_body.is_empty() {
        model.tooltip_title.clone()
    } else {
        format!("{}\n{}", model.tooltip_title, model.tooltip_body)
    }
}

fn copy_wide(dst: &mut [u16], src: &str) {
    let mut wide: Vec<u16> = src.encode_utf16().collect();
    wide.truncate(dst.len() - 1);
    dst[..wide.len()].copy_from_slice(&wide);
    dst[wide.len()] = 0;
}

fn register_taskbar_message() {
    TASKBAR_CREATED.with(|m| {
        if *m.borrow() == 0 {
            *m.borrow_mut() = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        }
    });
}

fn register_class() -> Result<(), String> {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    let mut err = None;
    ONCE.call_once(|| unsafe {
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                err = Some(e.to_string());
                return;
            }
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_proc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            err = Some("트레이 창 클래스를 등록하지 못했습니다".into());
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar = TASKBAR_CREATED.with(|m| *m.borrow());
    if taskbar != 0 && msg == taskbar {
        QUEUE.with(|q| q.borrow_mut().push_back(Raw::Restored));
        return LRESULT(0);
    }

    // 로그아웃·종료. 우리 트레이 창이 이 프로세스의 유일한 최상위 창이라
    // 여기로 온다.
    //
    // `WM_QUERYENDSESSION` 에 TRUE 를 돌려주는 것이 "끝내도 좋다" 는 뜻이다.
    // FALSE 를 돌려주면 **시스템 종료를 막는다** — 캡처 도구가 그럴 이유가
    // 없고, 그랬다가는 사용자가 전원 단추를 눌러도 꺼지지 않는다.
    if msg == WM_QUERYENDSESSION {
        return LRESULT(1);
    }
    if msg == WM_ENDSESSION {
        // wParam 이 참일 때만 진짜로 끝난다. 거짓이면 누군가 취소한 것이다.
        if wparam.0 != 0 {
            QUEUE.with(|q| q.borrow_mut().push_back(Raw::SessionEnd));
        }
        return LRESULT(0);
    }

    if msg == MSG_TRAY {
        // 버전 4 에서는 아래 16 비트가 마우스 메시지, 위 16 비트가 아이콘
        // 번호다. 아이콘이 하나뿐이라 번호는 보지 않는다.
        let what = (lparam.0 & 0xFFFF) as u32;
        // 같은 버전에서 wParam 이 그 클릭의 화면 좌표다. 모니터가 주
        // 모니터 왼쪽에 있으면 음수라 i16 으로 받아야 한다.
        let at = (
            (wparam.0 & 0xFFFF) as i16 as i32,
            ((wparam.0 >> 16) & 0xFFFF) as i16 as i32,
        );
        let raw = match what {
            WM_LBUTTONUP => Some(Raw::Left),
            WM_LBUTTONDBLCLK => Some(Raw::LeftDouble),
            WM_MBUTTONUP => Some(Raw::Middle),
            // 한 번 누른 것이 두 번으로 세지 않도록 **하나만** 받는다.
            // 어느 쪽인지는 `RIGHT_MSG` 머리말에 적었다.
            _ if what == RIGHT_MSG.with(|m| *m.borrow()) => Some(Raw::Right(at)),
            _ => None,
        };
        if let Some(r) = raw {
            QUEUE.with(|q| q.borrow_mut().push_back(r));
        }
        return LRESULT(0);
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// 아이콘
// ---------------------------------------------------------------------------

/// 우리 아이콘을 `HICON` 으로. 원본은 두 OS 가 함께 쓰는 `.ico` 하나다
/// (`qc_core::app::icon`).
///
/// `LoadIcon` 으로 리소스에서 꺼내지 않고 픽셀에서 만드는 이유는, 리눅스
/// 쪽이 이미 그렇게 하고 있어서 **두 판이 같은 코드로 같은 크기를 고르게**
/// 하려는 것이다. 리소스에서 꺼내면 크기 고르기를 OS 가 하고, 그 규칙이
/// `icon::render` 의 것과 다르다.
fn make_icon(size: u32) -> Option<HICON> {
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
