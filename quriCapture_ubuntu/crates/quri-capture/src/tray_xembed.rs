//! 시스템 트레이 아이콘을 **우리가 직접 그리는** 길 (XEmbed).
//!
//! ## 왜 StatusNotifierItem 으로는 안 되나
//!
//! 기본은 `tray.rs`(StatusNotifierItem)다. 항목 목록만 D-Bus 로 넘기면
//! 데스크톱이 자기 테마로 그려 주므로 다른 트레이 아이콘과 모양이 맞는다.
//!
//! 그런데 **클릭을 어떻게 읽을지는 데스크톱이 정한다.** 우분투의
//! AppIndicator 확장은 왼쪽 클릭 한 번을 자기가 먹고 400ms 뒤 메뉴를 연다
//! (`indicatorStatusIcon.js` 의 `_waitForDoubleClick`). `Activate` 는
//! **두 번 눌렀을 때만** 온다. 설정으로 바꿀 수 있는 것도 아니다.
//!
//! 그래서 "한 번 누르면 영역 선택, 두 번 누르면 활성 창"을 낼 수 없다.
//! Windows 의 `Shell_NotifyIcon` 은 클릭 메시지를 그대로 주므로 그쪽은
//! 자연스럽게 되는데, 두 판의 동작을 맞추려면 X11 쪽이 따라가야 한다.
//!
//! ## 옛 방식으로 꽂는다
//!
//! XEmbed(freedesktop 시스템 트레이 규약)로 꽂으면 아이콘이 **우리 X 창**이
//! 된다. 확장은 버튼 이벤트를 그대로 우리에게 넘기고(`_icon.click(event)`),
//! 무엇으로 읽을지는 우리가 정한다. 대신 아이콘을 직접 그려야 하고,
//! 메뉴도 우리가 띄운다(`popup.rs`).
//!
//! 이 길이 막혀 있으면(레거시 트레이 끔, 주인 없음) `tray.rs` 로 내려간다.
//! 그때는 클릭 정책이 데스크톱 것이 된다 — README 에 적어 두었다.
//!
//! ## 한 번 눌렀는데 왜 바로 안 되나
//!
//! 두 번째 클릭이 올지 기다려야 하기 때문이다. 이건 피할 수 없다 — "한
//! 번"과 "두 번"을 다르게 쓰기로 한 순간 한 번은 기다려야 확정된다.
//! 기다리는 시간은 [`DOUBLE_CLICK`] 이고, 그 뒤에 영역 선택이 뜬다.

use std::time::{Duration, Instant};

use qc_core::image::Rect;
use qc_core::{qc_debug, qc_info, qc_warn};
use qc_ui::x11::SharedX11;
use qc_ui::{Event, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt as _, EventMask, CLIENT_MESSAGE_EVENT,
};

use crate::hotkeys::CaptureMode;
use crate::tray::TrayCommand;

/// 아이콘 한 변. 패널이 더 작게 그려도 우리는 이 크기로 그린다 —
/// 트레이 주인이 줄여 보여 준다.
const SIZE: u32 = 22;

/// 두 번째 클릭을 기다리는 시간.
///
/// 데스크톱의 더블클릭 간격(보통 400ms)과 맞추는 것이 옳지만, 그만큼
/// 기다리면 한 번 클릭이 굼뜨게 느껴진다. 사람이 두 번 누르는 간격은
/// 대개 그보다 짧다.
const DOUBLE_CLICK: Duration = Duration::from_millis(280);

/// 시스템 트레이 규약의 opcode. 0 = REQUEST_DOCK.
const SYSTEM_TRAY_REQUEST_DOCK: u32 = 0;

pub struct XembedTray {
    window: WindowId,
    /// 트레이 주인이 정해 준 크기. 패널 높이와 테마에 따라 22 가 아닐 수
    /// 있고, **우리가 요청한 크기를 지켜 주지도 않는다.** 바뀔 때마다
    /// 표면을 맞추지 않으면 가장자리에 쓰레기가 남는다.
    size: (u32, u32),
    /// 한 번 눌린 시각. 이 시간 안에 또 눌리면 두 번으로 친다.
    pending_click: Option<Instant>,
}

impl XembedTray {
    /// 트레이에 꽂아 본다. 꽂을 곳이 없으면 `None` — 부르는 쪽이
    /// StatusNotifierItem 으로 내려간다.
    pub fn try_dock(ui: &mut Ui) -> Option<XembedTray> {
        let x11 = ui.x11();
        let owner = tray_owner(&x11)?;

        let window = ui
            .create_window(WindowOptions::new(
                WindowKind::TrayIcon,
                Rect::from_xywh(0, 0, SIZE as i32, SIZE as i32),
                "quriCapture",
            ))
            .map_err(|e| qc_warn!("트레이 아이콘 창을 만들지 못했습니다: {e}"))
            .ok()?
            .id();

        // 꽂아 달라고 한다. 주인이 우리 창을 자기 밑으로 데려간다
        // (ReparentNotify 로 확인할 수 있지만, 안 와도 할 일은 없다).
        let ev = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: owner,
            type_: intern(&x11, "_NET_SYSTEM_TRAY_OPCODE")?,
            data: [x11rb::CURRENT_TIME, SYSTEM_TRAY_REQUEST_DOCK, window.0 as u32, 0, 0].into(),
        };
        if x11.conn.send_event(false, owner, EventMask::NO_EVENT, ev).is_err() {
            qc_warn!("트레이에 꽂아 달라는 요청을 보내지 못했습니다");
            ui.destroy_window(window);
            return None;
        }
        let _ = x11.conn.flush();

        qc_info!("트레이 아이콘을 직접 꽂았습니다 (왼쪽 클릭이 바로 동작합니다)");
        Some(XembedTray { window, size: (SIZE, SIZE), pending_click: None })
    }

    pub fn window(&self) -> WindowId {
        self.window
    }

    /// 기다리던 한 번 클릭이 확정될 시각. 메인 루프가 그때 깨어난다.
    pub fn pending_at(&self) -> Option<Instant> {
        self.pending_click.map(|t| t + DOUBLE_CLICK)
    }

    /// 기다리는 시간이 지났으면 한 번 클릭으로 확정한다.
    pub fn tick(&mut self) -> Option<TrayCommand> {
        let at = self.pending_click?;
        if at.elapsed() < DOUBLE_CLICK {
            return None;
        }
        self.pending_click = None;
        qc_debug!("트레이 한 번 클릭 → 영역 선택");
        Some(TrayCommand::Capture { mode: CaptureMode::Region, from_menu: false })
    }

    /// 우리 아이콘에서 난 일인지 보고 처리한다.
    pub fn handle_event(&mut self, ui: &mut Ui, event: &Event) -> Option<TrayCommand> {
        if event.window() != self.window {
            return None;
        }
        match *event {
            Event::Expose { .. } => {
                self.redraw(ui);
                None
            }

            Event::Resized { width, height, .. } => {
                if (width, height) != self.size && width > 0 && height > 0 {
                    self.size = (width, height);
                    if let Some(s) = ui.surface(self.window) {
                        s.resize(width, height);
                    }
                    self.redraw(ui);
                }
                None
            }

            Event::MouseDown { button, .. } => match button {
                MouseButton::Left => {
                    // 두 번째면 기다리던 것을 버리고 활성 창으로 간다.
                    if self.pending_click.take().is_some() {
                        qc_debug!("트레이 두 번 클릭 → 활성 창");
                        return Some(TrayCommand::Capture {
                            mode: CaptureMode::Window,
                            from_menu: false,
                        });
                    }
                    self.pending_click = Some(Instant::now());
                    None
                }
                // 메뉴는 우리가 그린다. 트레이 주인이 그려 주는 길
                // (StatusNotifierItem)을 쓰지 않으니 이쪽도 우리 몫이다.
                MouseButton::Right => Some(TrayCommand::ShowTrayMenu),
                MouseButton::Middle => Some(TrayCommand::ShowHistory),
            },

            _ => None,
        }
    }

    pub fn redraw(&mut self, ui: &mut Ui) {
        let (w, h) = self.size;
        // 정사각형으로 그리고 가운데에 둔다. 패널이 가로로 넓게 잡아 주는
        // 경우가 있어, 짧은 쪽에 맞추지 않으면 잘린다.
        let side = w.min(h).max(1);
        let icon = qc_core::app::icon::render(side);

        let Some(surface) = ui.surface(self.window) else { return };
        let pm = surface.pixmap();
        pm.fill(qc_core::render::theme::rgba(0, 0, 0, 0));
        if let Some(src) = qc_core::render::pixels::image_to_pixmap(&icon) {
            pm.draw_pixmap(
                ((w - side) / 2) as i32,
                ((h - side) / 2) as i32,
                src.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::identity(),
                None,
            );
        }
        surface.present_all();
    }

    pub fn destroy(&self, ui: &mut Ui) {
        ui.destroy_window(self.window);
    }
}

fn intern(x11: &SharedX11, name: &str) -> Option<u32> {
    x11.conn
        .intern_atom(false, name.as_bytes())
        .ok()?
        .reply()
        .ok()
        .map(|r| r.atom)
}

/// 트레이를 그려 주는 쪽을 찾는다. 없으면 이 환경에는 XEmbed 트레이가 없다.
fn tray_owner(x11: &SharedX11) -> Option<u32> {
    let sel = intern(x11, "_NET_SYSTEM_TRAY_S0")?;
    let owner = x11.conn.get_selection_owner(sel).ok()?.reply().ok()?.owner;
    if owner == 0 {
        qc_info!("XEmbed 트레이 주인이 없습니다 — StatusNotifierItem 으로 갑니다");
        return None;
    }
    Some(owner)
}
