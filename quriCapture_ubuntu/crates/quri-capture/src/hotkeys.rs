//! 전역 단축키. Windows 판의 HotkeyManager 자리.
//!
//! X11에서는 `XGrabKey`로 루트 창의 키 조합을 잡는다. `RegisterHotKey`와
//! 성질이 거의 같고, 막히는 자리도 같다 — **먼저 잡은 쪽이 임자**라서 이미
//! 누가 쥐고 있으면 `BadAccess`로 거절당한다.
//!
//! ## 손이 가는 두 가지
//!
//! **1. keysym이 아니라 키코드로 잡는다.** 설정에는 "S"라고 적혀 있지만
//! `XGrabKey`가 받는 것은 물리 키 번호다. 키보드 배열이 바뀌면 그 번호도
//! 바뀌므로, 배열이 바뀔 때마다 다시 잡아야 한다(`MappingNotify`).
//!
//! **2. 잠금 키 조합을 전부 잡아야 한다.** CapsLock이 켜져 있으면 들어오는
//! 이벤트의 상태값에 `LockMask`가 섞인다. 그 조합을 따로 잡아 두지 않으면
//! **CapsLock을 켠 순간 단축키가 안 먹는다.** NumLock·ScrollLock도 같아서,
//! 셋의 조합 여덟 가지를 전부 잡는다. X11 단축키의 고전적인 함정이다.

use std::collections::HashMap;

use qc_core::app::hotkey::{self, Hotkey, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use qc_ui::x11::SharedX11;
use qc_core::{qc_debug, qc_info, qc_warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, Keycode, ModMask};

/// 캡처 모드. 단축키 하나가 모드 하나에 대응한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureMode {
    Region,
    Monitor,
    Window,
    Repeat,
}

impl CaptureMode {
    pub fn label(self) -> &'static str {
        match self {
            CaptureMode::Region => "영역 선택",
            CaptureMode::Monitor => "모니터 전체",
            CaptureMode::Window => "활성 창",
            CaptureMode::Repeat => "직전 영역 다시",
        }
    }
}

/// 등록을 시도한 결과 한 건. 설정 창과 로그가 쓴다.
#[derive(Clone, Debug)]
pub struct Registration {
    pub mode: CaptureMode,
    pub hotkey: Hotkey,
    pub ok: bool,
    pub reason: Option<String>,
}

pub struct HotkeyManager {
    x11: SharedX11,
    /// (키코드, 수식 비트) → 모드. 잠금 키가 섞인 조합은 들어오기 전에 걸러
    /// 내므로 여기에는 깨끗한 조합만 있다.
    bindings: HashMap<(Keycode, u16), CaptureMode>,
    /// 지금 걸려 있는 설정 그대로. 들어온 키를 **keysym 으로** 맞춰 보는 데
    /// 쓴다 — 창 층이 키코드를 올려 주지 않고, keysym 비교가 키보드 배열이
    /// 바뀌어도 그대로 맞는다.
    wanted: Vec<(CaptureMode, Hotkey)>,
    /// 실제로 서버에 잡아 둔 것들. 풀 때 그대로 되돌린다.
    grabbed: Vec<(Keycode, u16)>,
    /// 무시해야 하는 잠금 비트(CapsLock | NumLock | ScrollLock).
    lock_mask: u16,
    super_mask: u16,
    alt_mask: u16,
    last: Vec<Registration>,
}

impl HotkeyManager {
    pub fn new(x11: SharedX11) -> HotkeyManager {
        let (lock_mask, super_mask, alt_mask) = discover_modifiers(&x11);
        qc_debug!(
            "수식 키: Super=0x{super_mask:02x} Alt=0x{alt_mask:02x} 잠금=0x{lock_mask:02x}"
        );
        HotkeyManager {
            x11,
            bindings: HashMap::new(),
            wanted: Vec::new(),
            grabbed: Vec::new(),
            lock_mask,
            super_mask,
            alt_mask,
            last: Vec::new(),
        }
    }

    /// 잡아 둔 것을 전부 푼다.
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

    /// 네 단축키를 한꺼번에 등록한다. 결과를 모드별로 돌려준다.
    pub fn register(&mut self, list: &[(CaptureMode, Hotkey)]) -> Vec<Registration> {
        self.unregister_all();
        self.wanted = list.to_vec();
        let mut out = Vec::new();

        for (mode, hk) in list {
            if !hk.enabled() {
                out.push(Registration { mode: *mode, hotkey: *hk, ok: true, reason: Some("사용 안 함".into()) });
                continue;
            }
            let Some(code) = self.keycode_for(hk.key) else {
                out.push(Registration {
                    mode: *mode,
                    hotkey: *hk,
                    ok: false,
                    reason: Some(format!("'{}' 키가 지금 키보드 배열에 없습니다", hotkey::keysym_name(hk.key))),
                });
                continue;
            };
            let mods = self.x_modifiers(hk.modifiers);

            match self.grab(code, mods) {
                Ok(()) => {
                    self.bindings.insert((code, mods), *mode);
                    self.grabbed.push((code, mods));
                    qc_info!("단축키 등록 {} → {}", hk.format(), mode.label());
                    out.push(Registration { mode: *mode, hotkey: *hk, ok: true, reason: None });
                }
                Err(e) => {
                    qc_warn!("단축키 등록 실패 {} ({}): {e}", hk.format(), mode.label());
                    out.push(Registration { mode: *mode, hotkey: *hk, ok: false, reason: Some(e) });
                }
            }
        }
        let _ = self.x11.conn.flush();
        self.last = out.clone();
        out
    }

    /// 잠금 키 조합 여덟 가지를 전부 잡는다. 하나라도 실패하면 이미 잡은
    /// 것을 되돌리고 실패로 돌려준다 — 반쯤 잡힌 상태가 가장 나쁘다
    /// (CapsLock을 켰을 때만 안 먹는 식으로 증상이 숨는다).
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
                        let _ = self.x11.conn.ungrab_key(code, self.x11.root, ModMask::from(mods | d));
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// CapsLock·NumLock·ScrollLock이 켜져 있을 수 있는 경우의 수.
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

    /// 우리 수식 비트를 X11 비트로. Super가 어느 Mod에 붙어 있는지는
    /// 키보드마다 달라서 실행할 때 찾아 둔 값을 쓴다.
    fn x_modifiers(&self, mods: u32) -> u16 {
        let mut m = 0u16;
        if mods & MOD_SHIFT != 0 { m |= u16::from(ModMask::SHIFT); }
        if mods & MOD_CTRL != 0 { m |= u16::from(ModMask::CONTROL); }
        if mods & MOD_ALT != 0 { m |= self.alt_mask; }
        if mods & MOD_SUPER != 0 { m |= self.super_mask; }
        m
    }

    fn keycode_for(&self, keysym: u32) -> Option<Keycode> {
        let setup = self.x11.conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let reply = self
            .x11
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()?
            .reply()
            .ok()?;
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
    /// 상태값에서 잠금 비트를 지우고 비교한다 — 잡을 때 여덟 가지를 전부
    /// 잡았으므로 어떤 잠금 상태에서도 이벤트가 오고, 비교는 깨끗한 조합
    /// 하나로 끝낸다.
    /// keysym 과 우리 수식 비트로 맞춰 본다.
    ///
    /// 창 층(`qc-ui`)은 키코드를 올려 주지 않는다 — 플랫폼마다 뜻이 다른
    /// 번호라서다. 대신 설정에 적힌 것과 같은 기준(keysym + 수식)으로
    /// 비교한다. 잠금 키는 창 층이 수식에 넣지 않으므로 걸러 낼 것이 없다.
    pub fn match_keysym(&self, keysym: u32, mods: u32) -> Option<CaptureMode> {
        self.wanted
            .iter()
            .find(|(_, hk)| hk.enabled() && hk.key == keysym && hk.modifiers == mods)
            .map(|(mode, _)| *mode)
    }

    /// 키보드 배열이 바뀌었다(`MappingNotify`). 키코드가 달라졌을 수 있으니
    /// 같은 설정으로 다시 잡는다.
    pub fn remap(&mut self, list: &[(CaptureMode, Hotkey)]) {
        qc_info!("키보드 배열이 바뀌어 단축키를 다시 등록합니다");
        let (lock, sup, alt) = discover_modifiers(&self.x11);
        self.lock_mask = lock;
        self.super_mask = sup;
        self.alt_mask = alt;
        self.register(list);
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

/// `BadAccess`를 사람이 읽을 수 있게 바꾼다. 이 오류 하나가 "다른 프로그램이
/// 이미 쓰고 있다"는 뜻인데, 그대로 내보내면 아무도 못 알아본다.
fn describe_grab_error(e: &x11rb::errors::ReplyError) -> String {
    let text = e.to_string();
    if text.contains("Access") {
        "다른 프로그램(또는 데스크톱)이 이미 쓰고 있는 조합입니다".to_string()
    } else {
        text
    }
}

/// Super·Alt가 어느 Mod 비트에 붙어 있는지, 잠금 키는 어느 비트인지 찾는다.
///
/// 거의 모든 배열에서 Super=Mod4, Alt=Mod1, NumLock=Mod2지만 "거의"다.
/// 키보드 설정을 손댄 사람에게서 어긋나고, 그때 증상이 "슈퍼 키 단축키만
/// 안 먹는다"라 원인을 찾기 어렵다. 그래서 물어본다.
fn discover_modifiers(x11: &SharedX11) -> (u16, u16, u16) {
    let mut lock = u16::from(ModMask::LOCK); // CapsLock은 늘 LockMask다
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
    let mut found_alt = false;
    for (mod_index, codes) in mapping.keycodes.chunks(per).enumerate() {
        let bit = 1u16 << mod_index;
        for &code in codes {
            let Some(sym) = keysym_of(code) else { continue };
            match sym {
                hotkey::keysym::SUPER_L | hotkey::keysym::SUPER_R => {
                    super_mask = bit;
                    found_super = true;
                }
                hotkey::keysym::ALT_L | hotkey::keysym::ALT_R => {
                    alt_mask = bit;
                    found_alt = true;
                }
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
    let _ = found_alt;
    (lock, super_mask, alt_mask)
}

/// 중립 수식 키를 qc-core 의 비트로. 설정과 단축키 매칭이 이 비트를 쓴다.
pub fn mods_bits(m: qc_ui::Modifiers) -> u32 {
    let mut out = 0;
    if m.ctrl { out |= MOD_CTRL; }
    if m.alt { out |= MOD_ALT; }
    if m.shift { out |= MOD_SHIFT; }
    if m.meta { out |= MOD_SUPER; }
    out
}
