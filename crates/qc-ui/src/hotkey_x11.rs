//! X11 전역 단축키 — `XGrabKey`.
//!
//! ## 손이 가는 두 가지
//!
//! **1. keysym 이 아니라 키코드로 잡는다.** 설정에는 "S" 라고 적혀 있지만
//! `XGrabKey` 가 받는 것은 물리 키 번호다. 키보드 배열이 바뀌면 그 번호도
//! 바뀌므로, 배열이 바뀔 때마다 다시 잡아야 한다(`MappingNotify`).
//!
//! **2. 잠금 키 조합을 전부 잡아야 한다.** CapsLock 이 켜져 있으면 들어오는
//! 이벤트의 상태값에 `LockMask` 가 섞인다. 그 조합을 따로 잡아 두지 않으면
//! **CapsLock 을 켠 순간 단축키가 안 먹는다.** NumLock·ScrollLock 도 같아서,
//! 셋의 조합 여덟 가지를 전부 잡는다. X11 단축키의 고전적인 함정이다.

use std::collections::HashMap;

use qc_core::app::hotkey::{self, Hotkey, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use qc_core::{qc_debug, qc_info, qc_warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, Keycode, ModMask};

use super::{HotkeyId, Registration};
use crate::x11::SharedX11;
use crate::Event;

pub struct Imp {
    x11: SharedX11,
    /// (키코드, 수식 비트) → 번호. 잠금 키가 섞인 조합은 들어오기 전에 걸러
    /// 내므로 여기에는 깨끗한 조합만 있다.
    bindings: HashMap<(Keycode, u16), HotkeyId>,
    /// 지금 걸려 있는 설정 그대로. 들어온 키를 **keysym 으로** 맞춰 보는 데
    /// 쓴다 — 창 층이 키코드를 올려 주지 않고, keysym 비교가 키보드 배열이
    /// 바뀌어도 그대로 맞는다.
    wanted: Vec<(HotkeyId, Hotkey)>,
    /// 실제로 서버에 잡아 둔 것들. 풀 때 그대로 되돌린다.
    grabbed: Vec<(Keycode, u16)>,
    /// 무시해야 하는 잠금 비트(CapsLock | NumLock | ScrollLock).
    lock_mask: u16,
    super_mask: u16,
    alt_mask: u16,
}

impl Imp {
    pub fn new(ui: &crate::Ui) -> Imp {
        let x11 = ui.x11();
        let (lock_mask, super_mask, alt_mask) = discover_modifiers(&x11);
        qc_debug!(
            "수식 키: Super=0x{super_mask:02x} Alt=0x{alt_mask:02x} 잠금=0x{lock_mask:02x}"
        );
        Imp {
            x11,
            bindings: HashMap::new(),
            wanted: Vec::new(),
            grabbed: Vec::new(),
            lock_mask,
            super_mask,
            alt_mask,
        }
    }

    /// X11 에서는 아무 일도 하지 않는다. 데스크톱이 쥔 조합은
    /// `qc_core::app::desktop_keys` 가 gsettings 로 가져온다.
    pub fn set_intercept(&mut self, _on: bool) {}

    pub fn unregister_all(&mut self) {
        let combos = self.lock_combinations();
        for (code, mods) in std::mem::take(&mut self.grabbed) {
            for extra in &combos {
                let _ = self.x11.conn.ungrab_key(code, self.x11.root, ModMask::from(mods | *extra));
            }
        }
        self.bindings.clear();
        let _ = self.x11.conn.flush();
    }

    pub fn register(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        self.unregister_all();
        self.wanted = list.to_vec();
        let mut out = Vec::new();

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
            let Some(code) = self.keycode_for(hk.key) else {
                out.push(Registration {
                    id: *id,
                    hotkey: *hk,
                    ok: false,
                    reason: Some(format!(
                        "'{}' 키가 지금 키보드 배열에 없습니다",
                        hotkey::keysym_name(hk.key)
                    )),
                });
                continue;
            };
            let mods = self.x_modifiers(hk.modifiers);

            match self.grab(code, mods) {
                Ok(()) => {
                    self.bindings.insert((code, mods), *id);
                    self.grabbed.push((code, mods));
                    qc_info!("단축키 등록 {}", hk.format());
                    out.push(Registration { id: *id, hotkey: *hk, ok: true, reason: None });
                }
                Err(e) => {
                    qc_warn!("단축키 등록 실패 {}: {e}", hk.format());
                    out.push(Registration { id: *id, hotkey: *hk, ok: false, reason: Some(e) });
                }
            }
        }
        let _ = self.x11.conn.flush();
        out
    }

    /// 잠금 키 조합 여덟 가지를 전부 잡는다. 하나라도 실패하면 이미 잡은
    /// 것을 되돌리고 실패로 돌려준다 — 반쯤 잡힌 상태가 가장 나쁘다
    /// (CapsLock 을 켰을 때만 안 먹는 식으로 증상이 숨는다).
    fn grab(&self, code: Keycode, mods: u16) -> Result<(), String> {
        let mut done = Vec::new();
        for extra in self.lock_combinations() {
            let result = self
                .x11
                .conn
                .grab_key(
                    true, // owner_events: 다른 창으로도 이벤트가 가게 둔다
                    self.x11.root,
                    ModMask::from(mods | extra),
                    code,
                    x11rb::protocol::xproto::GrabMode::ASYNC,
                    x11rb::protocol::xproto::GrabMode::ASYNC,
                )
                .map_err(|e| e.to_string())
                .and_then(|c| c.check().map_err(|e| describe_grab_error(&e)));

            match result {
                Ok(()) => done.push(extra),
                Err(e) => {
                    for d in done {
                        let _ =
                            self.x11.conn.ungrab_key(code, self.x11.root, ModMask::from(mods | d));
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// CapsLock·NumLock·ScrollLock 이 켜져 있을 수 있는 경우의 수.
    fn lock_combinations(&self) -> Vec<u16> {
        let bits: Vec<u16> = (0..16u16)
            .map(|i| 1u16 << i)
            .filter(|b| self.lock_mask & b != 0)
            .collect();
        let mut out = vec![0u16];
        for b in bits {
            let mut more: Vec<u16> = out.iter().map(|m| m | b).collect();
            out.append(&mut more);
        }
        out
    }

    /// 우리 수식 비트를 X11 비트로. Super 가 어느 Mod 에 붙어 있는지는
    /// 키보드마다 달라서 실행할 때 찾아 둔 값을 쓴다.
    fn x_modifiers(&self, mods: u32) -> u16 {
        let mut m = 0u16;
        if mods & MOD_SHIFT != 0 {
            m |= u16::from(ModMask::SHIFT);
        }
        if mods & MOD_CTRL != 0 {
            m |= u16::from(ModMask::CONTROL);
        }
        if mods & MOD_ALT != 0 {
            m |= self.alt_mask;
        }
        if mods & MOD_SUPER != 0 {
            m |= self.super_mask;
        }
        m
    }

    fn keycode_for(&self, keysym: u32) -> Option<Keycode> {
        let setup = self.x11.conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let reply = self.x11.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let per = reply.keysyms_per_keycode as usize;
        for (i, chunk) in reply.keysyms.chunks(per).enumerate() {
            // 첫 두 칸(수식 없음 / Shift)만 본다. 그 뒤는 AltGr 층이라
            // 단축키로 쓰면 배열에 따라 엉뚱한 키가 걸린다.
            if chunk.iter().take(2).any(|&s| s == keysym) {
                return Some(min + i as u8);
            }
        }
        None
    }

    /// 들어온 키 이벤트가 우리 단축키인지 본다.
    ///
    /// 창 층이 키코드를 올려 주지 않으므로 — 플랫폼마다 뜻이 다른 번호라서다
    /// — 설정에 적힌 것과 같은 기준(keysym + 수식)으로 비교한다. 잠금 키는
    /// 창 층이 수식에 넣지 않으므로 걸러 낼 것이 없다.
    pub fn handle_event(&self, event: &Event) -> Option<HotkeyId> {
        let Event::KeyDown { native, mods, .. } = event else { return None };
        let bits = mods_bits(*mods);
        self.wanted
            .iter()
            .find(|(_, hk)| hk.enabled() && hk.key == *native && hk.modifiers == bits)
            .map(|(id, _)| *id)
    }

    /// X11 에서는 쓰이지 않는다. 단축키가 보통 키 이벤트로 오기 때문이다.
    pub fn poll(&mut self) -> Option<HotkeyId> {
        None
    }

    pub fn remap(&mut self, list: &[(HotkeyId, Hotkey)]) -> Vec<Registration> {
        qc_info!("키보드 배열이 바뀌어 단축키를 다시 등록합니다");
        let (lock, sup, alt) = discover_modifiers(&self.x11);
        self.lock_mask = lock;
        self.super_mask = sup;
        self.alt_mask = alt;
        self.register(list)
    }
}

impl Drop for Imp {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

/// 중립 수식 키를 `qc-core` 의 비트로.
fn mods_bits(m: crate::Modifiers) -> u32 {
    let mut out = 0;
    if m.ctrl {
        out |= MOD_CTRL;
    }
    if m.alt {
        out |= MOD_ALT;
    }
    if m.shift {
        out |= MOD_SHIFT;
    }
    if m.meta {
        out |= MOD_SUPER;
    }
    out
}

/// `BadAccess` 를 사람이 읽을 수 있게 바꾼다. 이 오류 하나가 "다른 프로그램이
/// 이미 쓰고 있다"는 뜻인데, 그대로 내보내면 아무도 못 알아본다.
fn describe_grab_error(e: &x11rb::errors::ReplyError) -> String {
    let text = e.to_string();
    if text.contains("Access") {
        "다른 프로그램(또는 데스크톱)이 이미 쓰고 있는 조합입니다".to_string()
    } else {
        text
    }
}

/// Super·Alt 가 어느 Mod 비트에 붙어 있는지, 잠금 키는 어느 비트인지 찾는다.
///
/// 거의 모든 배열에서 Super=Mod4, Alt=Mod1, NumLock=Mod2 지만 "거의"다.
/// 키보드 설정을 손댄 사람에게서 어긋나고, 그때 증상이 "슈퍼 키 단축키만
/// 안 먹는다"라 원인을 찾기 어렵다. 그래서 물어본다.
fn discover_modifiers(x11: &SharedX11) -> (u16, u16, u16) {
    let mut lock = u16::from(ModMask::LOCK); // CapsLock 은 늘 LockMask 다
    let mut super_mask = u16::from(ModMask::M4);
    let mut alt_mask = u16::from(ModMask::M1);

    let Some(mapping) = x11.conn.get_modifier_mapping().ok().and_then(|c| c.reply().ok()) else {
        return (lock | u16::from(ModMask::M2), super_mask, alt_mask);
    };
    let per = mapping.keycodes_per_modifier() as usize;
    if per == 0 {
        return (lock | u16::from(ModMask::M2), super_mask, alt_mask);
    }

    let setup = x11.conn.setup();
    let min = setup.min_keycode;
    let Some(km) = x11
        .conn
        .get_keyboard_mapping(min, setup.max_keycode - min + 1)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return (lock | u16::from(ModMask::M2), super_mask, alt_mask);
    };
    let kper = km.keysyms_per_keycode as usize;
    let keysym_of = |code: u8| -> Option<u32> {
        if code < min {
            return None;
        }
        let idx = (code - min) as usize * kper;
        km.keysyms.get(idx).copied()
    };

    // 순서: Shift, Lock, Control, Mod1 … Mod5
    let mut found_super = false;
    for (mod_index, codes) in mapping.keycodes.chunks(per).enumerate() {
        let bit = 1u16 << mod_index;
        for &code in codes {
            let Some(sym) = keysym_of(code) else { continue };
            match sym {
                hotkey::keysym::SUPER_L | hotkey::keysym::SUPER_R => {
                    super_mask = bit;
                    found_super = true;
                }
                hotkey::keysym::ALT_L | hotkey::keysym::ALT_R => alt_mask = bit,
                hotkey::keysym::NUM_LOCK => lock |= bit,
                // ScrollLock
                0xFF14 => lock |= bit,
                _ => {}
            }
        }
    }
    if !found_super {
        qc_warn!("Super 키가 어느 수식 자리에도 없습니다 — Super 조합 단축키는 동작하지 않습니다");
    }
    (lock, super_mask, alt_mask)
}
