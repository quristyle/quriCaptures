//! Windows Caps Lock → Ctrl — 저수준 키보드 후크.
//!
//! 후크가 사용자가 누른 `VK_CAPITAL` 을 삼키고, 그 자리에 `VK_LCONTROL` 의
//! 누름·뗌을 `SendInput` 으로 넣는다. 그래서 OS 와 앞 창이 보는 것은 처음부터
//! 끝까지 왼쪽 Ctrl 이다.
//!
//! 단축키 후크(`hotkey_win`)와 **따로 건다.** 그쪽은 막힌 조합이 있을 때만
//! 걸리고 풀리므로 한데 묶으면 서로의 수명에 얽힌다. 후크가 둘이어도
//! Windows 는 사슬로 차례차례 부른다. 우리가 넣은 Ctrl 은 `LLKHF_INJECTED` 가
//! 붙어 있어 두 후크가 다 건너뛰지만, `GetAsyncKeyState` 에는 잡히므로
//! 단축키 후크가 Caps(=Ctrl)+키 조합을 그대로 알아본다.
//!
//! 후크 안에서는 비교하고 `SendInput` 한 번 하는 것 말고는 하지 않는다 —
//! 300ms 를 넘기면 Windows 가 후크를 떼어 낸다(`hotkey_win` 머리말).

use std::cell::Cell;

use qc_core::{qc_info, qc_warn};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_CAPITAL, VK_LCONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

thread_local! {
    /// 우리가 Ctrl 누름을 넣고 아직 뗌을 넣지 않았다. 후크를 뗄 때 이것이
    /// 켜져 있으면 뗌을 마저 넣는다 — 안 그러면 Ctrl 이 눌린 채로 걸린다.
    static CTRL_DOWN: Cell<bool> = const { Cell::new(false) };
}

pub fn supported() -> bool {
    true
}

pub struct Imp {
    hook: HHOOK,
}

impl Imp {
    pub fn new(_ui: &crate::Ui) -> Imp {
        Imp { hook: HHOOK::default() }
    }

    pub fn enable(&mut self) -> Result<(), String> {
        if !self.hook.is_invalid() {
            return Ok(());
        }
        // 바꾼 뒤에는 잠금을 풀 키가 없다. 잠겨 있으면 먼저 한 번 눌러 푼다.
        // 우리가 넣는 것이라 `LLKHF_INJECTED` 가 붙어 후크가 건너뛴다.
        if unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0 {
            send(VK_CAPITAL, false);
            send(VK_CAPITAL, true);
        }
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("Caps Lock 후크를 걸지 못했습니다: {e}"))?
            .into();
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(caps_proc), hinst, 0) } {
            Ok(h) => {
                self.hook = h;
                qc_info!("Caps Lock 을 Ctrl 로 바꿨습니다 (키보드 후크)");
                Ok(())
            }
            Err(e) => {
                qc_warn!("Caps Lock 후크를 걸지 못했습니다: {e}");
                Err(format!("Caps Lock 후크를 걸지 못했습니다: {e}"))
            }
        }
    }

    pub fn disable(&mut self) -> Result<(), String> {
        if self.hook.is_invalid() {
            return Ok(());
        }
        unsafe {
            let _ = UnhookWindowsHookEx(self.hook);
        }
        self.hook = HHOOK::default();
        if CTRL_DOWN.with(|c| c.replace(false)) {
            send(VK_LCONTROL, true);
        }
        qc_info!("Caps Lock 을 되돌렸습니다");
        Ok(())
    }
}

impl Drop for Imp {
    fn drop(&mut self) {
        let _ = self.disable();
    }
}

fn send(vk: VIRTUAL_KEY, up: bool) {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn caps_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let ev = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if ev.vkCode == VK_CAPITAL.0 as u32 && ev.flags.0 & LLKHF_INJECTED.0 == 0 {
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if down || up {
                // 누르고 있는 동안의 자동 반복도 그대로 넘긴다 — 진짜 Ctrl 도
                // 반복 누름을 보낸다.
                send(VK_LCONTROL, up);
                CTRL_DOWN.with(|c| c.set(down));
                return LRESULT(1); // Caps Lock 자체는 아무도 보지 못한다
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
