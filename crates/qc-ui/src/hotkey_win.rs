//! Windows 전역 단축키 — `RegisterHotKey`, 막히면 저수준 키보드 후크.
//!
//! ## 두 단으로 간다
//!
//! 먼저 `RegisterHotKey` 로 정식 등록한다. 거절당하면 — 다른 프로그램이나
//! Windows 자신이 이미 쥐고 있다는 뜻이다 — **가로채기**가 켜져 있을 때만
//! 저수준 키보드 후크(`WH_KEYBOARD_LL`)로 내려간다.
//!
//! `Win+Shift+S` 가 바로 그 경우다. Windows 의 기본 캡처 도구가 쥐고 있어서
//! `RegisterHotKey` 가 언제나 거절한다. 후크는 OS 보다 **먼저** 키를 보므로
//! 그 조합을 가로챌 수 있다.
//!
//! X11 쪽에서 같은 문제를 gsettings 로 푸는 것과 성격이 다르다. 그쪽은
//! 데스크톱 **설정을 정식으로 바꾸는 것**이라 되돌릴 수 있고, 이쪽은 OS
//! 몰래 가로채는 것이다. 그래서 기본값으로 켜 두되 끌 수 있게 했다.
//!
//! ## 후크 안에서는 아무것도 하지 않는다
//!
//! 후크 콜백은 **모든 키 입력마다** 불린다. 여기서 꾸물거리면(기본 300ms 를
//! 넘기면) Windows 가 후크를 통째로 떼어 낸다. 그래서 비교하고 큐에 번호
//! 하나 넣는 일만 한다 — 로그도, 캡처도, 할당도 여기서는 하지 않는다.

use std::cell::RefCell;
use std::collections::VecDeque;

use qc_core::app::hotkey::{self, Hotkey};
use qc_core::{qc_info, qc_warn};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT,
    INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_NOREPEAT, VIRTUAL_KEY, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    WH_KEYBOARD_LL, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::{HotkeyId, Registration};
use crate::Event;

const CLASS: PCWSTR = w!("quriCaptureHotkeys");

thread_local! {
    /// 창 프로시저와 후크가 밀어 넣고 [`Imp::poll`] 이 꺼내 간다.
    static FIRED: RefCell<VecDeque<HotkeyId>> = RefCell::new(VecDeque::new());

    /// 후크가 가로챌 조합들. 후크 콜백은 이 스레드에서 불리므로
    /// 스레드 지역으로 충분하다.
    static HOOKED: RefCell<Vec<(HotkeyId, u32 /*mods*/, u16 /*vk*/)>> =
        const { RefCell::new(Vec::new()) };

    /// 지금 삼키고 있는 키. 누름을 삼켰으면 **뗌도 삼켜야** 한다 — 짝을
    /// 맞춰 주지 않으면 키를 받지 못한 앱이 "누른 적 없는 키를 뗐다"는
    /// 이벤트를 받고 상태가 어긋난다.
    static FIRING: RefCell<u16> = const { RefCell::new(0) };
}

pub struct Imp {
    hwnd: HWND,
    /// 정식으로 등록해 둔 번호들. 풀 때 그대로 되돌린다.
    registered: Vec<HotkeyId>,
    hook: HHOOK,
    /// 막힌 조합을 후크로 가로챌 것인가. 설정의 "윈도우가 쓰는 단축키도
    /// 가로채기".
    intercept: bool,
}

impl Imp {
    pub fn new(_ui: &crate::Ui) -> Imp {
        let hwnd = create_window().unwrap_or(HWND::default());
        if hwnd.is_invalid() {
            qc_warn!("단축키용 창을 만들지 못했습니다 — 전역 단축키가 동작하지 않습니다");
        }
        Imp { hwnd, registered: Vec::new(), hook: HHOOK::default(), intercept: true }
    }

    /// 막힌 조합을 저수준 후크로 가로챌지. **Windows 에서만 뜻이 있다.**
    pub fn set_intercept(&mut self, on: bool) {
        self.intercept = on;
    }

    pub fn unregister_all(&mut self) {
        if !self.hwnd.is_invalid() {
            for id in self.registered.drain(..) {
                unsafe {
                    let _ = UnregisterHotKey(self.hwnd, id as i32);
                }
            }
        } else {
            self.registered.clear();
        }
        HOOKED.with(|h| h.borrow_mut().clear());
        self.remove_hook();
    }

    pub fn register(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        self.unregister_all();
        let mut out = Vec::new();
        let mut to_hook = Vec::new();

        for (id, hk) in list {
            if !hk.enabled() {
                out.push(Registration {
                    id: *id,
                    hotkey: *hk,
                    ok: true,
                    reason: Some("사용 안 함".into()),
                });
                continue;
            }
            let Some(vk) = keysym_to_vk(hk.key) else {
                out.push(Registration {
                    id: *id,
                    hotkey: *hk,
                    ok: false,
                    reason: Some(format!(
                        "'{}' 키는 Windows 에서 단축키로 쓸 수 없습니다",
                        hotkey::keysym_name(hk.key)
                    )),
                });
                continue;
            };

            // 수식 비트는 두 OS 가 같은 값을 쓴다 — qc_core 의 MOD_* 가
            // Windows 의 MOD_ALT/MOD_CONTROL/MOD_SHIFT/MOD_WIN 과 같다.
            // MOD_NOREPEAT: 키를 누르고 있어도 한 번만 발생한다.
            let mods = HOT_KEY_MODIFIERS(hk.modifiers) | MOD_NOREPEAT;
            let ok = !self.hwnd.is_invalid()
                && unsafe { RegisterHotKey(self.hwnd, *id as i32, mods, vk as u32).is_ok() };

            if ok {
                self.registered.push(*id);
                qc_info!("단축키 등록 {}", hk.format());
                out.push(Registration { id: *id, hotkey: *hk, ok: true, reason: None });
                continue;
            }

            if self.intercept {
                to_hook.push((*id, hk.modifiers, vk));
                qc_info!("단축키 가로채기 {} (RegisterHotKey 거절 — 키보드 후크로 처리)", hk.format());
                out.push(Registration { id: *id, hotkey: *hk, ok: true, reason: None });
            } else {
                qc_warn!("단축키 등록 실패 {} — 다른 프로그램이 쓰고 있습니다", hk.format());
                out.push(Registration {
                    id: *id,
                    hotkey: *hk,
                    ok: false,
                    reason: Some("다른 프로그램(또는 Windows)이 이미 쓰고 있는 조합입니다".into()),
                });
            }
        }

        if to_hook.is_empty() {
            return out;
        }

        HOOKED.with(|h| *h.borrow_mut() = to_hook.clone());
        self.install_hook();

        if self.hook.is_invalid() {
            // 후크마저 못 걸었으면 그냥 실패다. 동작하지도 않는 것을
            // "가로채는 중"이라고 보고하면 키가 왜 안 먹는지 영영 알 수 없다.
            HOOKED.with(|h| h.borrow_mut().clear());
            for (id, _, _) in &to_hook {
                if let Some(r) = out.iter_mut().find(|r| r.id == *id) {
                    r.ok = false;
                    r.reason = Some("키보드 후크를 걸지 못했습니다".into());
                }
            }
        }
        out
    }

    /// Windows 에서는 키보드 배열이 바뀌어도 가상 키 번호는 그대로다.
    /// 그래도 같은 설정으로 다시 잡아 둔다 — 배열이 바뀌는 김에 다른
    /// 프로그램이 조합을 놓았을 수 있다.
    pub fn remap(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        self.register(list)
    }

    /// Windows 에서는 쓰이지 않는다. 단축키가 `WM_HOTKEY` 로 온다.
    pub fn handle_event(&self, _event: &Event) -> Option<HotkeyId> {
        None
    }

    pub fn poll(&mut self) -> Option<HotkeyId> {
        FIRED.with(|q| q.borrow_mut().pop_front())
    }

    fn install_hook(&mut self) {
        if !self.hook.is_invalid() {
            return;
        }
        let hinst: HINSTANCE = match unsafe { GetModuleHandleW(None) } {
            Ok(h) => h.into(),
            Err(_) => return,
        };
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_proc), hinst, 0) } {
            Ok(h) => self.hook = h,
            Err(e) => qc_warn!("키보드 후크를 걸지 못했습니다: {e}"),
        }
    }

    fn remove_hook(&mut self) {
        if !self.hook.is_invalid() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.hook);
            }
            self.hook = HHOOK::default();
        }
    }
}

impl Drop for Imp {
    fn drop(&mut self) {
        self.unregister_all();
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 받는 창
// ---------------------------------------------------------------------------

fn create_window() -> Option<HWND> {
    register_class().ok()?;
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).ok()?.into() };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("quriCapture hotkeys"),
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
        None
    } else {
        Some(hwnd)
    }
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
            lpfnWndProc: Some(hotkey_proc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            err = Some("단축키 창 클래스를 등록하지 못했습니다".into());
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

unsafe extern "system" fn hotkey_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_HOTKEY {
        FIRED.with(|q| q.borrow_mut().push_back(wparam.0 as HotkeyId));
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// 저수준 키보드 후크
// ---------------------------------------------------------------------------

unsafe extern "system" fn low_level_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let ev = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if swallow(wparam.0 as u32, ev) {
            return LRESULT(1); // 삼킨다 — Windows 도 다른 앱도 이 키를 보지 못한다
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 이 키를 삼킬 것인가. **여기서 할당하거나 기다리면 안 된다.**
unsafe fn swallow(message: u32, ev: &KBDLLHOOKSTRUCT) -> bool {
    // 시작 메뉴를 막으려고 우리가 넣은 키는 우리가 다시 보지 않는다.
    if ev.flags.0 & LLKHF_INJECTED.0 != 0 {
        return false;
    }

    let vk = ev.vkCode as u16;
    let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
    let up = message == WM_KEYUP || message == WM_SYSKEYUP;

    if up {
        return FIRING.with(|f| {
            if *f.borrow() != 0 && *f.borrow() == vk {
                *f.borrow_mut() = 0;
                true
            } else {
                false
            }
        });
    }
    if !down {
        return false;
    }
    // 누르고 있는 동안의 자동 반복. 한 번만 쏜다.
    if FIRING.with(|f| *f.borrow() == vk) {
        return true;
    }

    // `GetKeyState` 는 이 스레드의 메시지 큐 기준이라 저수준 후크에서는
    // 믿을 수 없다. 실제 키 상태를 묻는 `GetAsyncKeyState` 를 쓴다.
    let down_now = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
    let mut mods = 0u32;
    if down_now(VK_CONTROL) {
        mods |= hotkey::MOD_CTRL;
    }
    if down_now(VK_SHIFT) {
        mods |= hotkey::MOD_SHIFT;
    }
    if down_now(VK_MENU) {
        mods |= hotkey::MOD_ALT;
    }
    if down_now(VK_LWIN) || down_now(VK_RWIN) {
        mods |= hotkey::MOD_SUPER;
    }

    let hit = HOOKED.with(|h| {
        h.borrow().iter().find(|(_, m, k)| *k == vk && *m == mods).map(|(id, m, _)| (*id, *m))
    });
    let Some((id, hit_mods)) = hit else { return false };

    FIRING.with(|f| *f.borrow_mut() = vk);
    FIRED.with(|q| q.borrow_mut().push_back(id));

    if hit_mods & hotkey::MOD_SUPER != 0 {
        // Win 을 누른 채 다른 키를 삼켜 버리면 Windows 는 "Win 만 눌렀다
        // 뗐다"로 보고 시작 메뉴를 연다. 아무 데도 쓰이지 않는 키를 하나
        // 넣어 그 판단을 깬다.
        let filler = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                    ki: KEYBDINPUT { wVk: VK_CONTROL, ..Default::default() },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_CONTROL,
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            },
        ];
        SendInput(&filler, std::mem::size_of::<INPUT>() as i32);
    }
    true
}

// ---------------------------------------------------------------------------
// keysym → 가상 키
// ---------------------------------------------------------------------------

/// 설정 파일이 OS 를 타지 않게 하려고 키를 X11 keysym 으로 들고 다닌다
/// (`qc_core::app::hotkey` 머리말). Windows 는 가상 키를 받으므로 여기서
/// 한 번 옮긴다.
///
/// 쓰는 키만 둔다 — 단축키로 쓸 만한 것은 글자·숫자·기능키와 몇 개뿐이고,
/// 표를 넓히면 "설정 창에서는 고를 수 있는데 등록은 안 되는 키"가 생긴다.
fn keysym_to_vk(sym: u32) -> Option<u16> {
    use hotkey::keysym as ks;
    use windows::Win32::UI::Input::KeyboardAndMouse as k;

    // 영문자: keysym 은 소문자(0x61..0x7A), VK 는 대문자 자리(0x41..0x5A).
    if (0x61..=0x7a).contains(&sym) {
        return Some((sym - 0x20) as u16);
    }
    // 숫자는 값이 그대로 맞는다 (0x30..0x39).
    if (0x30..=0x39).contains(&sym) {
        return Some(sym as u16);
    }
    if (ks::F1..=ks::F24).contains(&sym) {
        return Some(k::VK_F1.0 + (sym - ks::F1) as u16);
    }

    Some(match sym {
        ks::SPACE => k::VK_SPACE.0,
        ks::RETURN => k::VK_RETURN.0,
        ks::ESCAPE => k::VK_ESCAPE.0,
        ks::TAB => k::VK_TAB.0,
        ks::BACKSPACE => k::VK_BACK.0,
        ks::DELETE => k::VK_DELETE.0,
        ks::INSERT => k::VK_INSERT.0,
        ks::HOME => k::VK_HOME.0,
        ks::END => k::VK_END.0,
        ks::PAGE_UP => k::VK_PRIOR.0,
        ks::PAGE_DOWN => k::VK_NEXT.0,
        ks::LEFT => k::VK_LEFT.0,
        ks::RIGHT => k::VK_RIGHT.0,
        ks::UP => k::VK_UP.0,
        ks::DOWN => k::VK_DOWN.0,
        ks::PRINT => k::VK_SNAPSHOT.0,
        ks::MENU => k::VK_APPS.0,
        // 글쇠판 기호. keysym 은 ASCII 값 그대로이고 VK 는 OEM 번호다.
        0x60 => k::VK_OEM_3.0,  // `
        0x2D => k::VK_OEM_MINUS.0,
        0x3D => k::VK_OEM_PLUS.0,
        0x5B => k::VK_OEM_4.0,  // [
        0x5D => k::VK_OEM_6.0,  // ]
        0x5C => k::VK_OEM_5.0,  // \
        0x3B => k::VK_OEM_1.0,  // ;
        0x27 => k::VK_OEM_7.0,  // '
        0x2C => k::VK_OEM_COMMA.0,
        0x2E => k::VK_OEM_PERIOD.0,
        0x2F => k::VK_OEM_2.0,  // /
        _ => return None,
    })
}
