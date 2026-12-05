//! XEmbed 시스템 트레이에 아이콘을 꽂아 보는 확인용 프로그램.
//!
//! `cargo run -p qc-ui --example xembed_probe`
//!
//! 왜 필요한가 — 트레이 아이콘의 **왼쪽 클릭 한 번**으로 바로 동작하게
//! 하려면 StatusNotifierItem 으로는 안 된다. 우분투의 AppIndicator 확장이
//! 한 번 클릭을 자기가 먹고 메뉴를 열기 때문이다(indicatorStatusIcon.js).
//! 옛 방식(XEmbed)으로 꽂으면 아이콘이 **우리 X 창**이 되고, 확장은
//! 버튼 이벤트를 그대로 우리에게 넘겨 준다(`this._icon.click(event)`).
//!
//! 그 길이 이 환경에서 정말 열려 있는지 먼저 본다. 아래 셋을 확인한다.
//!
//!   1. `_NET_SYSTEM_TRAY_S0` 셀렉션 주인이 있는가
//!   2. `SYSTEM_TRAY_REQUEST_DOCK` 을 보내면 아이콘이 패널에 뜨는가
//!   3. 그 아이콘을 누르면 **버튼 이벤트가 우리에게 오는가**
//!
//! 셋째는 사람이 눌러 봐야 안다. 60초 동안 떠 있으면서 받은 것을 찍는다.

use std::time::{Duration, Instant};

use qc_core::render::theme;
use qc_ui::x11::{Surface, X11};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux,
    EventMask, PropMode, WindowClass, CLIENT_MESSAGE_EVENT,
};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

const SIZE: u32 = 22;
/// 시스템 트레이 규약의 opcode. 0 = REQUEST_DOCK.
const SYSTEM_TRAY_REQUEST_DOCK: u32 = 0;

fn atom(x11: &X11, name: &str) -> Result<u32, String> {
    Ok(x11
        .conn
        .intern_atom(false, name.as_bytes())
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .atom)
}

fn main() -> Result<(), String> {
    let x11 = X11::connect()?;

    // ── 1. 주인 찾기 ────────────────────────────────────────────
    let sel = atom(&x11, "_NET_SYSTEM_TRAY_S0")?;
    let owner = x11
        .conn
        .get_selection_owner(sel)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .owner;
    if owner == 0 {
        println!("❌ _NET_SYSTEM_TRAY_S0 주인이 없다. 이 환경에서는 XEmbed 트레이를 쓸 수 없다.");
        return Ok(());
    }
    println!("✅ 트레이 주인: {owner:#x}");

    // 주인이 알려 주는 것들. 세로 패널이면 방향이 다르고, 32비트 비주얼을
    // 주면 반투명 아이콘을 그릴 수 있다. 지금은 읽어서 찍어만 둔다.
    for name in ["_NET_SYSTEM_TRAY_ORIENTATION", "_NET_SYSTEM_TRAY_VISUAL"] {
        let a = atom(&x11, name)?;
        let v = x11
            .conn
            .get_property(false, owner, a, AtomEnum::ANY, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()));
        println!("   {name} = {v:?}");
    }

    // ── 2. 창을 만들어 꽂기 ─────────────────────────────────────
    let win = x11.conn.generate_id().map_err(|e| e.to_string())?;
    x11.conn
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            x11.root,
            0,
            0,
            SIZE as u16,
            SIZE as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::STRUCTURE_NOTIFY,
            ),
        )
        .map_err(|e| e.to_string())?;

    // 이름을 달아 두면 패널이 툴팁에 쓰고, 디버깅할 때 찾기도 쉽다.
    x11.conn
        .change_property8(
            PropMode::REPLACE,
            win,
            Atom::from(AtomEnum::WM_NAME),
            Atom::from(AtomEnum::STRING),
            b"quriCapture",
        )
        .map_err(|e| e.to_string())?;
    // WM_CLASS — 확장이 아이콘을 구분하는 데 쓴다(uniqueId = legacy:<wm_class>:<pid>).
    x11.conn
        .change_property8(
            PropMode::REPLACE,
            win,
            Atom::from(AtomEnum::WM_CLASS),
            Atom::from(AtomEnum::STRING),
            b"quricapture\0quriCapture\0",
        )
        .map_err(|e| e.to_string())?;

    // _XEMBED_INFO — 이것이 없으면 꽂아 주지 않는다. [버전, 플래그],
    // 플래그 1 = XEMBED_MAPPED (꽂자마자 보여 달라).
    let xembed_info = atom(&x11, "_XEMBED_INFO")?;
    x11.conn
        .change_property32(PropMode::REPLACE, win, xembed_info, xembed_info, &[0, 1])
        .map_err(|e| e.to_string())?;

    let opcode = atom(&x11, "_NET_SYSTEM_TRAY_OPCODE")?;
    let ev = ClientMessageEvent {
        response_type: CLIENT_MESSAGE_EVENT,
        format: 32,
        sequence: 0,
        window: owner,
        type_: opcode,
        data: [x11rb::CURRENT_TIME, SYSTEM_TRAY_REQUEST_DOCK, win, 0, 0].into(),
    };
    x11.conn
        .send_event(false, owner, EventMask::NO_EVENT, ev)
        .map_err(|e| e.to_string())?;
    x11.conn.flush().map_err(|e| e.to_string())?;
    println!("→ REQUEST_DOCK 보냈다 (우리 창 {win:#x})");

    // ── 3. 그리고, 눌리는지 본다 ────────────────────────────────
    let mut surface = Surface::new(x11.clone(), win, SIZE, SIZE)?;
    let icon = qc_core::app::icon::render(SIZE);

    let started = Instant::now();
    let mut docked = false;
    let mut clicks = 0;
    println!("\n5분 동안 기다린다. 패널의 아이콘을 눌러 보라.\n");

    while started.elapsed() < Duration::from_secs(300) {
        x11.conn.flush().map_err(|e| e.to_string())?;
        match x11.conn.poll_for_event() {
            Ok(Some(e)) => match e {
                Event::ReparentNotify(r) if r.window == win => {
                    docked = true;
                    println!("✅ 꽂혔다 — 부모가 {:#x} 로 바뀌었다", r.parent);
                }
                Event::Expose(_) | Event::MapNotify(_) => {
                    let pm = &mut surface.pixmap;
                    pm.fill(theme::bg());
                    if let Some(src) = qc_core::render::pixels::image_to_pixmap(&icon) {
                        pm.draw_pixmap(
                            0,
                            0,
                            src.as_ref(),
                            &tiny_skia::PixmapPaint::default(),
                            tiny_skia::Transform::identity(),
                            None,
                        );
                    }
                    surface.present(&[qc_core::image::Rect::from_xywh(0, 0, SIZE as i32, SIZE as i32)]);
                }
                Event::ButtonPress(b) => {
                    clicks += 1;
                    println!("🖱  ButtonPress  단추={} 시각={} ({clicks}번째)", b.detail, b.time);
                }
                Event::ButtonRelease(b) => {
                    println!("🖱  ButtonRelease 단추={} 시각={}", b.detail, b.time);
                }
                _ => {}
            },
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }

    println!("\n── 결과 ──");
    println!("꽂힘      {}", if docked { "예 ✅" } else { "아니오 ❌" });
    println!("받은 클릭 {clicks}번 {}", if clicks > 0 { "✅" } else { "(눌러 보지 않았거나 전달 안 됨)" });
    Ok(())
}
