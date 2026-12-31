//! Windows 백엔드 — Win32 창 + GDI 표면.
//!
//! 하는 일은 X11 쪽과 같다. 창을 만들고, 메시지를 중립 이벤트로 옮기고,
//! 픽셀 한 장을 올린다. 다른 점만 적어 둔다.
//!
//! **그리기** — `CreateDIBSection`으로 잡은 top-down BGRA 비트맵을 메모리
//! DC에 걸어 두고, 더러워진 사각형만 `BitBlt`로 창에 옮긴다. tiny-skia의
//! 픽스맵은 RGBA라 옮기기 전에 그 사각형의 행만 채널을 뒤집는다. 전체를
//! 매번 변환하면 1920×1080에서 8MB가 왔다 갔다 한다.
//!
//! **키 입력** — `WM_KEYDOWN`은 가상 키만, `WM_CHAR`는 글자만 준다. 둘을
//! 한 이벤트로 합치려 들면 순서 문제로 늘 어긋난다. 그래서 역할을 나눴다.
//!
//! * 글자가 아닌 키(Esc·Enter·화살표·F키…)와 Ctrl/Alt가 눌린 조합은
//!   `WM_KEYDOWN`에서 `text: None`으로 올린다. 단축키는 전부 여기로 온다.
//! * 그 밖의 키는 `WM_KEYDOWN`에서 삼키고 `WM_CHAR`가 올릴 때 글자를 담는다.
//!   한글 IME가 조합을 끝내고 보내는 글자도 같은 길로 들어와서, IME를
//!   따로 다루지 않아도 한글이 입력된다.
//!
//! **메시지 펌프** — 편집기는 자기 루프를 돌리므로 `GetMessage` 루프를 쓸 수
//! 없다. `poll_event`에서 `PeekMessage`로 큐를 비우고, `wait`에서
//! `MsgWaitForMultipleObjects`로 메시지와 깨우기 신호를 함께 기다린다.
//!
//! **창 프로시저와 큐** — WndProc은 C 콜백이라 `&mut self`를 받을 수 없다.
//! 이벤트를 스레드 지역 큐에 밀어 넣고 `poll_event`가 꺼내 간다. UI는 한
//! 스레드에서만 돌므로 잠금이 필요 없다.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use qc_core::image::{CpuImage, Rect};
use qc_core::common::Waker;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint,
    GetDC,
    GetPixel, GetStockObject, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, HGDIOBJ, NULL_BRUSH, PAINTSTRUCT,
    SRCCOPY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F12, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetWindowRect, SetCursor, SetCursorPos, SetLayeredWindowAttributes, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetCursorPos, GetSystemMetrics, LoadCursorW, MsgWaitForMultipleObjects, PeekMessageW,
    RegisterClassExW, SetForegroundWindow, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, CS_HREDRAW,
    CS_VREDRAW, CW_USEDEFAULT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, LWA_ALPHA, MSG, PM_REMOVE,
    HTCLIENT, QS_ALLINPUT,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_SHOW, SW_SHOWNOACTIVATE,
    WM_CHAR, WM_CLOSE,
    WM_DESTROY,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN,
    SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON,
    WNDCLASSEXW, WS_CAPTION, WS_CLIPCHILDREN, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU,
};

use crate::event::{Event, Key, Modifiers, MouseButton, WindowId};
use crate::{WindowKind, WindowOptions};

const CLASS_NORMAL: PCWSTR = w!("quriEditorWindow");
const CLASS_POPUP: PCWSTR = w!("quriEditorPopup");

thread_local! {
    /// WndProc이 밀어 넣고 `poll_event`가 꺼내 간다.
    static QUEUE: RefCell<VecDeque<Event>> = RefCell::new(VecDeque::new());

    /// 창마다 고른 포인터 모양.
    ///
    /// WndProc 은 C 콜백이라 `&mut Backend` 를 못 본다. Windows 는 마우스가
    /// 창 위에 올 때마다 `WM_SETCURSOR` 로 다시 물어보므로, 그때 답하려면
    /// 콜백에서 닿는 자리에 둬야 한다. UI 는 한 스레드에서만 돈다.
    static CURSORS: RefCell<HashMap<isize, crate::Cursor>> = RefCell::new(HashMap::new());
}

fn push(e: Event) {
    QUEUE.with(|q| q.borrow_mut().push_back(e));
}

// ---------------------------------------------------------------------------
// 표면
// ---------------------------------------------------------------------------

/// DIB 섹션 한 장과 그것을 걸어 둔 메모리 DC.
pub struct SurfaceImpl {
    hwnd: HWND,
    pixmap: tiny_skia::Pixmap,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    /// DIB 섹션이 쥐고 있는 BGRA 바이트. 우리가 지우지 않는다.
    bits: *mut u8,
    width: u32,
    height: u32,
    /// 이번 `present` 묶음에서 창에 옮겨야 할 자리.
    dirty: Vec<Rect>,
}

impl SurfaceImpl {
    fn new(hwnd: HWND, width: u32, height: u32) -> Result<SurfaceImpl, String> {
        let pixmap = tiny_skia::Pixmap::new(width.max(1), height.max(1))
            .ok_or_else(|| format!("{width}×{height} 버퍼를 잡지 못했습니다"))?;
        let (mem_dc, bitmap, old_bitmap, bits) = make_dib(width.max(1), height.max(1))?;
        Ok(SurfaceImpl {
            hwnd,
            pixmap,
            mem_dc,
            bitmap,
            old_bitmap,
            bits,
            width: width.max(1),
            height: height.max(1),
            dirty: Vec::new(),
        })
    }

    pub fn pixmap_mut(&mut self) -> &mut tiny_skia::Pixmap {
        &mut self.pixmap
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, w: u32, h: u32) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if w == self.width && h == self.height {
            return false;
        }
        let Some(pm) = tiny_skia::Pixmap::new(w, h) else { return false };
        let Ok((mem_dc, bitmap, old_bitmap, bits)) = make_dib(w, h) else { return false };
        self.release();
        self.pixmap = pm;
        self.mem_dc = mem_dc;
        self.bitmap = bitmap;
        self.old_bitmap = old_bitmap;
        self.bits = bits;
        self.width = w;
        self.height = h;
        true
    }

    /// 그 사각형만 RGBA → BGRA로 옮긴다. 창에 올리는 것은 `finish`에서
    /// 한꺼번에 — DC를 사각형마다 잡았다 놓으면 그 비용이 더 크다.
    pub fn present(&mut self, r: Rect) {
        let x0 = r.left.max(0) as usize;
        let y0 = r.top.max(0) as usize;
        let x1 = (r.right.max(0) as usize).min(self.width as usize);
        let y1 = (r.bottom.max(0) as usize).min(self.height as usize);
        if x0 >= x1 || y0 >= y1 || self.bits.is_null() {
            return;
        }
        let stride = self.width as usize * 4;
        let src = self.pixmap.data();
        let run = (x1 - x0) * 4;
        for y in y0..y1 {
            let off = y * stride + x0 * 4;
            let s = &src[off..off + run];
            let d = unsafe { std::slice::from_raw_parts_mut(self.bits.add(off), run) };
            for (sp, dp) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
                dp[0] = sp[2];
                dp[1] = sp[1];
                dp[2] = sp[0];
                dp[3] = 255;
            }
        }
        self.dirty.push(r);
    }

    pub fn finish(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        unsafe {
            let dc = GetDC(self.hwnd);
            if !dc.is_invalid() {
                for r in self.dirty.drain(..) {
                    let _ = BitBlt(
                        dc,
                        r.left,
                        r.top,
                        r.width(),
                        r.height(),
                        self.mem_dc,
                        r.left,
                        r.top,
                        SRCCOPY,
                    );
                }
                ReleaseDC(self.hwnd, dc);
            }
        }
        self.dirty.clear();
    }

    fn release(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_bitmap);
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap);
            }
        }
        self.mem_dc = HDC::default();
        self.bitmap = HBITMAP::default();
        self.bits = std::ptr::null_mut();
    }
}

impl Drop for SurfaceImpl {
    fn drop(&mut self) {
        self.release();
    }
}

/// top-down 32비트 DIB 섹션과 그것을 건 메모리 DC를 만든다.
fn make_dib(w: u32, h: u32) -> Result<(HDC, HBITMAP, HGDIOBJ, *mut u8), String> {
    unsafe {
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            // 음수 = top-down. 기본인 bottom-up이면 행을 뒤집어 올려야 한다.
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(HDC::default(), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("DIB 섹션을 잡지 못했습니다: {e}"))?;
        if bits.is_null() {
            let _ = DeleteObject(bitmap);
            return Err("DIB 섹션이 비어 있습니다".into());
        }
        let mem_dc = CreateCompatibleDC(HDC::default());
        if mem_dc.is_invalid() {
            let _ = DeleteObject(bitmap);
            return Err("메모리 DC를 만들지 못했습니다".into());
        }
        let old = SelectObject(mem_dc, bitmap);
        Ok((mem_dc, bitmap, old, bits as *mut u8))
    }
}

// ---------------------------------------------------------------------------
// 백엔드
// ---------------------------------------------------------------------------

struct Entry {
    hwnd: HWND,
    surface: crate::Surface,
    /// 마지막으로 정한 포인터 모양.
    ///
    /// 실제로 `WM_SETCURSOR` 가 보는 것은 스레드 지역 맵(`CURSORS`)이다 —
    /// 창 프로시저가 C 콜백이라 `self` 를 볼 수 없기 때문이다. 여기 둔 것은
    /// **달라졌을 때만 다시 세우려고** 비교할 값이다.
    cursor: crate::Cursor,
}

pub struct Backend {
    windows: HashMap<u64, Entry>,
    /// 지금 마우스를 독차지하고 있는 창.
    captured: Option<HWND>,
}

impl Backend {
    pub fn new() -> Result<Backend, String> {
        register_classes()?;
        Ok(Backend { windows: HashMap::new(), captured: None })
    }

    pub fn create_window(&mut self, opts: &WindowOptions<'_>) -> Result<WindowId, String> {
        let title: Vec<u16> = opts.title.encode_utf16().chain(std::iter::once(0)).collect();
        let (class, style, ex) = match opts.kind {
            WindowKind::Normal => {
                (CLASS_NORMAL, WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, Default::default())
            }
            // 대화상자 — 제목 표시줄은 두고 크기 조절만 뺀다.
            WindowKind::Dialog => (
                CLASS_NORMAL,
                WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
                Default::default(),
            ),
            // 장식 없는 창. 그래도 **창 관리자가 관리한다** — 포커스를
            // 평소처럼 받고 Alt+Tab 에도 뜬다. 제목 표시줄만 우리가 그린다.
            // `WS_POPUP` 에 `WS_EX_TOOLWINDOW` 를 붙이지 않는 것이 그 차이다.
            WindowKind::Frameless => {
                (CLASS_NORMAL, WS_POPUP | WS_CLIPCHILDREN, Default::default())
            }
            // 팝업은 장식도 작업 표시줄 항목도 없이 위에 뜬다.
            WindowKind::Popup => (CLASS_POPUP, WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW),
            // 오버레이는 전체화면을 덮는다. X11 의 override-redirect 에
            // 해당하는 것이 Windows 에는 없다 — 애초에 창 관리자가 끼어들어
            // 애니메이션을 붙이지 않으므로 topmost 팝업이면 충분하다.
            WindowKind::Overlay => (CLASS_POPUP, WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW),
            // 핀은 항상 위에 두되, 투명도를 걸 수 있게 레이어드로 만든다.
            // WS_EX_TOOLWINDOW 가 Alt+Tab 과 작업 표시줄에서 빼 준다 —
            // X11 의 _NET_WM_STATE_SKIP_TASKBAR·SKIP_PAGER 자리다.
            WindowKind::Pin => (
                CLASS_POPUP,
                WS_POPUP,
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            ),
            // 트레이 아이콘은 Windows 에서 창이 아니다. 이 창은 보여 주지
            // 않고 Shell_NotifyIcon 의 콜백 메시지만 받는다.
            WindowKind::TrayIcon => (CLASS_POPUP, WS_POPUP, WS_EX_TOOLWINDOW),
        };
        let r = opts.rect;
        let (x, y) = if r.left == 0 && r.top == 0 && opts.kind == WindowKind::Normal {
            (CW_USEDEFAULT, CW_USEDEFAULT)
        } else {
            (r.left, r.top)
        };
        let hinst: HINSTANCE =
            unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?.into();
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class,
                PCWSTR(title.as_ptr()),
                style,
                x,
                y,
                r.width().max(1),
                r.height().max(1),
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("창을 만들지 못했습니다: {e}"))?
        };

        // 창마다 아이콘도 직접 건다. 클래스 아이콘만 두면 `WM_GETICON` 이
        // 비어 돌아와, 그것을 먼저 묻는 쪽(작업 표시줄 미리보기 등)이
        // 빈 아이콘을 그리는 경우가 있다.
        if matches!(opts.kind, WindowKind::Normal | WindowKind::Dialog | WindowKind::Frameless) {
            let (big, small) = crate::icon_win::window_icons();
            unsafe {
                if !big.is_invalid() {
                    SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big.0 as isize));
                }
                if !small.is_invalid() {
                    SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(small.0 as isize));
                }
            }
        }

        // 테두리를 뺀 안쪽이 실제 그릴 크기다. 요청한 값과 다를 수 있다.
        let (cw, ch) = client_size(hwnd);
        let surface = SurfaceImpl::new(hwnd, cw, ch)?;
        let id = hwnd.0 as u64;
        self.windows.insert(
            id,
            Entry { hwnd, surface: crate::Surface { inner: surface }, cursor: crate::Cursor::Default },
        );
        Ok(WindowId(id))
    }

    pub fn destroy_window(&mut self, window: WindowId) {
        if let Some(e) = self.windows.remove(&window.0) {
            unsafe {
                let _ = DestroyWindow(e.hwnd);
            }
        }
    }

    pub fn show(&mut self, window: WindowId, visible: bool) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = ShowWindow(e.hwnd, if visible { SW_SHOW } else { SW_HIDE });
            }
        }
    }

    /// 보이되 **앞으로 끌어내지 않는다.**
    ///
    /// `SW_SHOW` 는 창을 활성으로 만든다. 메뉴의 하위 메뉴처럼 이미 입력을
    /// 쥔 창 **옆에** 띄우는 창에서는 그것이 곧 사고다 — 새 창이 포커스를
    /// 가져가면서 먼저 뜬 창이 `WM_KILLFOCUS` 를 받고(메뉴는 그것을 "딴 데를
    /// 눌렀다"로 읽어 접는다), 쥐고 있던 마우스 캡처까지 놓는다.
    pub fn show_inactive(&mut self, window: WindowId) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = ShowWindow(e.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// 작업 표시줄로 내린다.
    ///
    /// 최대화는 여기 없다. 장식 없는 창(`WS_POPUP`)이라 OS 의 최대화는
    /// 작업 표시줄까지 덮어 버린다. 부르는 쪽이 [`Self::monitor_rect_at`]
    /// (작업 영역)으로 **직접 늘린다** — 그래야 두 OS 가 같은 모양이 된다.
    pub fn minimize(&mut self, window: WindowId) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = ShowWindow(e.hwnd, SW_MINIMIZE);
            }
        }
    }

    pub fn raise(&mut self, window: WindowId) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = SetWindowPos(
                    e.hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                );
                // `HWND_TOP` 은 **우리 프로세스가 이미 앞에 있을 때만** 다른
                // 프로그램 위로 올린다. 편집 창은 따로 된 프로세스라, 캡처가
                // 끝난 순간에는 앞에 있지 않다 — 그래서 다른 프로그램 뒤에
                // 떴다. 활성 창을 바꿔 달라고 정식으로 부탁한다. 캡처 쪽이
                // `allow_foreground_handoff` 로 허락해 두었으면 통한다.
                let _ = SetForegroundWindow(e.hwnd);
                let _ = SetFocus(e.hwnd);
            }
        }
    }

    /// 창을 늘 위에 두거나(`HWND_TOPMOST`) 보통 층으로 돌린다.
    /// 활성 창은 건드리지 않는다.
    pub fn set_topmost(&mut self, window: WindowId, on: bool) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = SetWindowPos(
                    e.hwnd,
                    if on { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn set_title(&mut self, window: WindowId, title: &str) {
        if let Some(e) = self.windows.get(&window.0) {
            let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = SetWindowTextW(e.hwnd, PCWSTR(t.as_ptr()));
            }
        }
    }

    pub fn move_resize(&mut self, window: WindowId, rect: Rect) {
        if let Some(e) = self.windows.get(&window.0) {
            unsafe {
                let _ = SetWindowPos(
                    e.hwnd,
                    HWND::default(),
                    rect.left,
                    rect.top,
                    rect.width().max(1),
                    rect.height().max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn size(&self, window: WindowId) -> (u32, u32) {
        match self.windows.get(&window.0) {
            Some(e) => (e.surface.width(), e.surface.height()),
            None => (0, 0),
        }
    }

    /// 화면 좌표로 본 창의 자리와 크기.
    pub fn window_rect(&self, window: WindowId) -> Rect {
        let Some(e) = self.windows.get(&window.0) else {
            return Rect::from_xywh(0, 0, 0, 0);
        };
        let mut r = RECT::default();
        unsafe {
            if GetWindowRect(e.hwnd, &mut r).is_err() {
                return Rect::from_xywh(0, 0, 0, 0);
            }
        }
        Rect::from_xywh(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    /// 창 클래스에 커서를 거는 대신 창마다 바꾼다.
    ///
    /// Windows 는 마우스가 창 위에 올 때마다 `WM_SETCURSOR` 로 물어본다.
    /// 여기서 고른 것을 기억해 두었다가 그때 세운다 — `SetCursor` 를 지금
    /// 한 번 부르면 다음 마우스 이동에 바로 되돌아간다.
    pub fn set_cursor(&mut self, window: WindowId, cursor: crate::Cursor) {
        let Some(e) = self.windows.get_mut(&window.0) else { return };
        // 같은 모양이면 그냥 돌아간다. 가장자리를 끌어 크기를 조절하게 되면서
        // 이 함수가 **마우스가 움직일 때마다** 불린다 — 그때마다 커서를 다시
        // 세우면 움직이는 내내 깜빡인다.
        if e.cursor == cursor {
            return;
        }
        e.cursor = cursor;
        CURSORS.with(|m| m.borrow_mut().insert(e.hwnd.0 as isize, cursor));
        // 지금 포인터가 그 창 위에 있으면 바로 바뀌게 한 번 세운다. 다음
        // 마우스 이동부터는 아래 WM_SETCURSOR 가 유지해 준다.
        unsafe {
            if let Ok(c) = LoadCursorW(None, cursor_name(cursor)) {
                SetCursor(c);
            }
        }
    }

    /// 레이어드 창의 알파. `WS_EX_LAYERED` 가 걸려 있어야 듣는다(Pin).
    pub fn set_opacity(&mut self, window: WindowId, value: f32) {
        let Some(e) = self.windows.get(&window.0) else { return };
        unsafe {
            let _ = SetLayeredWindowAttributes(
                e.hwnd,
                COLORREF(0),
                (value * 255.0) as u8,
                LWA_ALPHA,
            );
        }
    }

    pub fn warp_pointer(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
    }

    pub fn surface(&mut self, window: WindowId) -> Option<&mut crate::Surface> {
        self.windows.get_mut(&window.0).map(|e| &mut e.surface)
    }

    /// 팝업이 바깥 클릭까지 받아야 한다. X11의 포인터 그랩에 해당한다.
    pub fn grab_input(&mut self, window: WindowId) -> bool {
        let Some(e) = self.windows.get(&window.0) else { return false };
        unsafe {
            // 앞으로 끌어내지 않으면 **바깥을 눌러도 닫히지 않는다.**
            // 트레이 아이콘에서 띄운 메뉴가 그렇다 — 그때 앞에 있는 것은
            // 다른 프로그램이고, 그 상태에서는 SetFocus 도 캡처도 먹지
            // 않는다. Win32 의 고전적인 알림 영역 메뉴 함정이다.
            let _ = SetForegroundWindow(e.hwnd);
            SetCapture(e.hwnd);
            let _ = SetFocus(e.hwnd);
        }
        self.captured = Some(e.hwnd);
        true
    }

    pub fn release_input(&mut self) {
        if self.captured.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    pub fn poll_event(&mut self) -> Option<Event> {
        loop {
            if let Some(e) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
                // 크기가 바뀌었으면 표면도 따라가야 한다. 편집기가
                // `resize`를 부르지만, 그 전에 그려 버리는 경로가 있어
                // 여기서도 맞춰 둔다.
                if let Event::Resized { window, width, height } = e {
                    if let Some(entry) = self.windows.get_mut(&window.0) {
                        entry.surface.resize(width, height);
                    }
                }
                return Some(e);
            }
            if !pump_once() {
                return None;
            }
        }
    }

    pub fn push_back(&mut self, event: Event) {
        QUEUE.with(|q| q.borrow_mut().push_front(event));
    }

    pub fn wait(&mut self, waker: &Waker, timeout: Option<Duration>) {
        if QUEUE.with(|q| !q.borrow().is_empty()) {
            return;
        }
        let handles = [waker.event()];
        let ms = match timeout {
            Some(d) => d.as_millis().min(u32::MAX as u128 - 1) as u32,
            None => INFINITE,
        };
        unsafe {
            MsgWaitForMultipleObjects(Some(&handles), false, ms, QS_ALLINPUT);
        }
    }

    pub fn flush(&mut self) {}

    pub fn window_to_screen(&self, window: WindowId, x: i32, y: i32) -> (i32, i32) {
        let Some(e) = self.windows.get(&window.0) else { return (x, y) };
        let mut p = POINT { x, y };
        unsafe {
            use windows::Win32::Graphics::Gdi::ClientToScreen;
            if ClientToScreen(e.hwnd, &mut p).as_bool() {
                return (p.x, p.y);
            }
        }
        (x, y)
    }

    pub fn screen_rect(&self) -> Rect {
        unsafe {
            Rect::from_xywh(
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
            )
        }
    }

    pub fn pointer_position(&self) -> (i32, i32) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        (p.x, p.y)
    }

    pub fn screen_pixel(&self, x: i32, y: i32) -> Option<(u8, u8, u8)> {
        unsafe {
            let dc = GetDC(HWND::default());
            if dc.is_invalid() {
                return None;
            }
            let c: COLORREF = GetPixel(dc, x, y);
            ReleaseDC(HWND::default(), dc);
            // CLR_INVALID — 화면 밖을 찍었다.
            if c.0 == 0xFFFF_FFFF {
                return None;
            }
            Some((
                (c.0 & 0xFF) as u8,
                ((c.0 >> 8) & 0xFF) as u8,
                ((c.0 >> 16) & 0xFF) as u8,
            ))
        }
    }

    /// CF_DIB과 PNG 두 가지로 올린다. 그림판처럼 DIB만 아는 프로그램과
    /// 투명도를 살려 받는 프로그램을 모두 맞추려는 것이다.
    pub fn set_clipboard_image(
        &mut self,
        mut image: CpuImage,
        _file_uri: Option<String>,
    ) -> Result<(), String> {
        if !image.is_valid() {
            return Err("빈 이미지는 클립보드에 넣을 수 없습니다".into());
        }
        image.compact();
        let png = qc_core::io::image_encoder::encode(
            &image,
            qc_core::io::image_encoder::ImageFormat::Png,
            90,
        )?;

        unsafe {
            OpenClipboard(HWND::default()).map_err(|e| format!("클립보드를 열지 못했습니다: {e}"))?;
            let result = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| e.to_string())?;

                // CF_DIB — 헤더 + bottom-up BGRA.
                let w = image.width as usize;
                let h = image.height as usize;
                let header = std::mem::size_of::<BITMAPINFOHEADER>();
                let mut dib = vec![0u8; header + w * h * 4];
                {
                    let hdr = BITMAPINFOHEADER {
                        biSize: header as u32,
                        biWidth: w as i32,
                        biHeight: h as i32,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        biSizeImage: (w * h * 4) as u32,
                        ..Default::default()
                    };
                    let src = std::slice::from_raw_parts(
                        &hdr as *const _ as *const u8,
                        header,
                    );
                    dib[..header].copy_from_slice(src);
                }
                for y in 0..h {
                    let srow = image.row(y as u32);
                    let dst = header + (h - 1 - y) * w * 4;
                    for x in 0..w {
                        let s = &srow[x * 4..x * 4 + 4];
                        let d = &mut dib[dst + x * 4..dst + x * 4 + 4];
                        d[0] = s[2];
                        d[1] = s[1];
                        d[2] = s[0];
                        d[3] = s[3];
                    }
                }
                put_clipboard(CF_DIB_FORMAT, &dib)?;

                let png_fmt = RegisterClipboardFormatW(w!("PNG"));
                if png_fmt != 0 {
                    put_clipboard(png_fmt, &png)?;
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        }
    }

    /// UTF-16LE(`CF_UNICODETEXT`) 로 텍스트를 클립보드에 올린다.
    ///
    /// Windows 의 메모장·편집기들이 CRLF 를 기대하므로 `\n` 을 `\r\n` 으로
    /// 맞춰 넣는다.
    pub fn set_clipboard_text(&mut self, text: String) -> Result<(), String> {
        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let utf16: Vec<u16> = crlf.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(utf16.as_ptr() as *const u8, utf16.len() * 2)
        };

        unsafe {
            OpenClipboard(HWND::default()).map_err(|e| format!("클립보드를 열지 못했습니다: {e}"))?;
            let result = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| e.to_string())?;
                put_clipboard(CF_UNICODETEXT_FORMAT, bytes)?;
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        }
    }

    /// Windows 11 에게 모서리를 깎지 말라고 이른다. 그 아래 판에서는 조용히
    /// 실패한다 — Windows 10 은 애초에 깎지 않으므로 결과가 같다.
    ///
    /// 전에는 `DWMWCP_ROUND` 를 넣어 **둥글게** 했다. 창 안을 전부 각지게
    /// 그리기로 하면서 뒤집었다 — 안쪽이 네모인데 OS 가 네 귀퉁이만 깎으면
    /// 거기만 바탕이 비친다.
    pub fn set_square_corners(&mut self, window: WindowId) {
        use windows::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        };

        let Some(e) = self.windows.get(&window.0) else { return };
        let pref = DWMWCP_DONOTROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                e.hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }

    /// `MonitorFromPoint` + `GetMonitorInfo`. 작업 영역(`rcWork`)을 준다 —
    /// 작업 표시줄에 가리는 자리를 빼고 받는 쪽이 따로 셈하지 않아도 된다.
    pub fn monitor_rect_at(&self, x: i32, y: i32) -> Rect {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };

        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let r = mi.rcWork;
                return Rect::new(r.left, r.top, r.right, r.bottom);
            }
        }
        self.screen_rect()
    }

    pub fn internal_windows(&self) -> Vec<u64> {
        // Windows 에서는 이 층이 스스로 만드는 창이 없다. 트레이와 단축키가
        // 쓰는 보이지 않는 창은 자기 모듈이 들고 있고, 크기가 0 이라
        // 창 목록에도 오르지 않는다.
        Vec::new()
    }

    pub fn flush_clipboard_on_exit(&mut self) {
        // Windows는 올려 둔 데이터를 OS가 들고 있어서 할 일이 없다.
        // X11에서만 클립보드 관리자에게 넘겨 줘야 한다.
    }
}

const CF_DIB_FORMAT: u32 = 8; // CF_DIB
const CF_UNICODETEXT_FORMAT: u32 = 13; // CF_UNICODETEXT

/// 바이트를 전역 메모리에 옮겨 클립보드에 건다. 성공하면 소유권이 OS로 간다.
unsafe fn put_clipboard(format: u32, bytes: &[u8]) -> Result<(), String> {
    let mem = GlobalAlloc(GHND, bytes.len()).map_err(|e| e.to_string())?;
    let p = GlobalLock(mem);
    if p.is_null() {
        return Err("전역 메모리를 잠그지 못했습니다".into());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
    let _ = GlobalUnlock(mem);
    SetClipboardData(format, HANDLE(mem.0 as _))
        .map_err(|e| format!("클립보드에 올리지 못했습니다: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 메시지 펌프와 창 프로시저
// ---------------------------------------------------------------------------

/// 메시지 하나를 처리한다. 더 없으면 `false`.
fn pump_once() -> bool {
    let mut msg = MSG::default();
    unsafe {
        if !PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            return false;
        }
        // WM_CHAR를 만들어 내는 것이 이 호출이다. 빼면 글자가 안 들어온다.
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    true
}

fn register_classes() -> Result<(), String> {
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
        let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default();
        let (big_icon, small_icon) = crate::icon_win::window_icons();
        for class in [CLASS_NORMAL, CLASS_POPUP] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                // 크기가 바뀌면 통째로 다시 그린다. 우리는 전체를 매번
                // 새로 그리므로 부분 무효화로 얻을 것이 없다.
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                hCursor: cursor,
                // 창 아이콘. 비워 두면 작업 표시줄 단추는 실행 파일
                // 아이콘으로 나와도, 단추 위에 마우스를 올렸을 때 뜨는
                // 미리보기 창의 제목줄 아이콘이 빈 아이콘이 된다.
                hIcon: big_icon,
                hIconSm: small_icon,
                // 배경을 OS가 칠하지 않게 둔다. 우리가 덮어쓰므로
                // 칠하게 두면 창을 키울 때 흰 띠가 번쩍인다.
                hbrBackground: HBRUSH(GetStockObject(NULL_BRUSH).0),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                err = Some(format!("창 클래스를 등록하지 못했습니다"));
                return;
            }
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    (((r.right - r.left).max(1)) as u32, ((r.bottom - r.top).max(1)) as u32)
}

fn cursor_name(cursor: crate::Cursor) -> PCWSTR {
    match cursor {
        crate::Cursor::Default => IDC_ARROW,
        crate::Cursor::Crosshair => IDC_CROSS,
        crate::Cursor::ResizeH => IDC_SIZEWE,
        crate::Cursor::ResizeV => IDC_SIZENS,
        crate::Cursor::ResizeNwse => IDC_SIZENWSE,
        crate::Cursor::ResizeNesw => IDC_SIZENESW,
    }
}

/// 마우스 메시지가 들고 온 **창 기준** 자리를 화면 기준으로 옮긴다.
///
/// 창을 넘나드는 판정에 쓴다 (`Event::MouseDown::screen`).
unsafe fn screen_of(hwnd: HWND, l: LPARAM) -> (i32, i32) {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut p = POINT {
        x: ((l.0 & 0xFFFF) as i16) as i32,
        y: (((l.0 >> 16) & 0xFFFF) as i16) as i32,
    };
    let _ = ClientToScreen(hwnd, &mut p);
    (p.x, p.y)
}

fn modifiers() -> Modifiers {
    let down = |k: VIRTUAL_KEY| unsafe { (GetKeyState(k.0 as i32) as u16 & 0x8000) != 0 };
    Modifiers {
        ctrl: down(VK_CONTROL),
        alt: down(VK_MENU),
        shift: down(VK_SHIFT),
        meta: down(VK_LWIN) || down(VK_RWIN),
    }
}

/// 가상 키를 중립 키로. 글자 키는 `None`을 돌려 `WM_CHAR`에게 넘긴다.
fn special_key(vk: VIRTUAL_KEY) -> Option<Key> {
    Some(match vk {
        VK_ESCAPE => Key::Escape,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_INSERT => Key::Insert,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        _ if vk.0 >= VK_F1.0 && vk.0 <= VK_F12.0 => Key::Function((vk.0 - VK_F1.0 + 1) as u8),
        _ => return None,
    })
}

/// Ctrl/Alt 조합일 때 가상 키에서 글자를 되살린다. `Ctrl+S`는 `WM_CHAR`로
/// 0x13(제어 문자)만 와서 어느 키였는지 알 수 없다.
fn char_for_vk(vk: VIRTUAL_KEY) -> Option<char> {
    match vk.0 {
        0x30..=0x39 => Some((b'0' + (vk.0 - 0x30) as u8) as char),
        0x41..=0x5A => Some((b'a' + (vk.0 - 0x41) as u8) as char),
        0xBB => Some('='), // VK_OEM_PLUS
        0xBD => Some('-'), // VK_OEM_MINUS
        0xDB => Some('['), // VK_OEM_4
        0xDD => Some(']'), // VK_OEM_6
        0x6D => Some('-'), // VK_SUBTRACT
        0x6B => Some('+'), // VK_ADD
        0x60..=0x69 => Some((b'0' + (vk.0 - 0x60) as u8) as char), // 숫자판
        _ => None,
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let id = WindowId(hwnd.0 as u64);
    let lo = |l: LPARAM| ((l.0 & 0xFFFF) as i16) as f32;
    let hi = |l: LPARAM| (((l.0 >> 16) & 0xFFFF) as i16) as f32;

    match msg {
        WM_SETCURSOR => {
            // lParam 아래 16비트가 히트테스트 결과다. 창 안쪽(HTCLIENT)일
            // 때만 우리가 정한다 — 테두리에서는 크기 조절 화살표가 나와야
            // 한다. 처리했으면 TRUE 를 돌려 기본 동작을 막는다.
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let want = CURSORS.with(|m| m.borrow().get(&(hwnd.0 as isize)).copied());
                if let Some(c) = want {
                    if let Ok(h) = LoadCursorW(None, cursor_name(c)) {
                        SetCursor(h);
                        return LRESULT(1);
                    }
                }
            }
        }
        WM_PAINT => {
            // 우리가 BitBlt로 올리므로 여기서 그릴 것은 없다. 무효 영역만
            // 치우고 편집기에게 "다시 그려라"를 올린다.
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            push(Event::Expose { window: id });
            return LRESULT(0);
        }
        WM_SIZE => {
            let (w, h) = ((lparam.0 & 0xFFFF) as u32, ((lparam.0 >> 16) & 0xFFFF) as u32);
            if w > 0 && h > 0 {
                push(Event::Resized { window: id, width: w, height: h });
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            push(Event::CloseRequested { window: id });
            return LRESULT(0);
        }
        WM_DESTROY => {
            CURSORS.with(|m| m.borrow_mut().remove(&(hwnd.0 as isize)));
            push(Event::Destroyed { window: id });
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            push(Event::FocusLost { window: id });
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            let mods = modifiers();
            if let Some(k) = special_key(vk) {
                push(Event::KeyDown { window: id, key: k, mods, text: None, native: vk.0 as u32 });
                return LRESULT(0);
            }
            if mods.ctrl || mods.alt {
                if let Some(c) = char_for_vk(vk) {
                    push(Event::KeyDown { window: id, key: Key::Char(c), mods, text: None, native: vk.0 as u32 });
                }
                return LRESULT(0);
            }
            // 글자 키는 WM_CHAR가 맡는다 (IME도 그 길로 온다).
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                if !c.is_control() {
                    push(Event::KeyDown {
                        window: id,
                        key: Key::Char(c.to_lowercase().next().unwrap_or(c)),
                        mods: modifiers(),
                        text: Some(c),
                        // WM_CHAR 는 가상 키를 주지 않는다. 단축키 녹화는
                        // WM_KEYDOWN 갈래로만 오므로 여기서는 쓰지 않는다.
                        native: 0,
                    });
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            push(Event::MouseMove {
                window: id,
                x: lo(lparam),
                y: hi(lparam),
                screen: screen_of(hwnd, lparam),
                mods: modifiers(),
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
            let button = match msg {
                WM_LBUTTONDOWN => MouseButton::Left,
                WM_MBUTTONDOWN => MouseButton::Middle,
                _ => MouseButton::Right,
            };
            // 창 밖으로 끌고 나가도 이동과 뗌을 계속 받는다.
            SetCapture(hwnd);
            push(Event::MouseDown {
                window: id,
                x: lo(lparam),
                y: hi(lparam),
                screen: screen_of(hwnd, lparam),
                button,
                mods: modifiers(),
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
            let button = match msg {
                WM_LBUTTONUP => MouseButton::Left,
                WM_MBUTTONUP => MouseButton::Middle,
                _ => MouseButton::Right,
            };
            let _ = ReleaseCapture();
            push(Event::MouseUp {
                window: id,
                x: lo(lparam),
                y: hi(lparam),
                screen: screen_of(hwnd, lparam),
                button,
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // 휠만 화면 좌표로 온다. 창 안쪽 좌표로 바꿔 올린다.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32 / 120;
            let mut p = POINT { x: lo(lparam) as i32, y: hi(lparam) as i32 };
            use windows::Win32::Graphics::Gdi::ScreenToClient;
            let _ = ScreenToClient(hwnd, &mut p);
            push(Event::Wheel {
                window: id,
                x: p.x as f32,
                y: p.y as f32,
                delta,
                mods: modifiers(),
            });
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
