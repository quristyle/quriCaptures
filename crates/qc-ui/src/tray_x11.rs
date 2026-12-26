//! X11 트레이 — 두 길을 차례로 시도한다.
//!
//! ## 1. XEmbed 로 직접 꽂는다 (먼저)
//!
//! XEmbed(freedesktop 시스템 트레이 규약)로 꽂으면 아이콘이 **우리 X 창**이
//! 된다. 버튼 이벤트가 그대로 우리에게 오고, 무엇으로 읽을지는 우리가
//! 정한다. 대신 아이콘을 직접 그려야 하고 메뉴도 우리가 띄운다.
//!
//! ## 2. StatusNotifierItem (막혔을 때)
//!
//! 항목 목록만 D-Bus 로 넘기면 데스크톱이 자기 테마로 그려 준다. 다른
//! 트레이 아이콘과 모양이 맞는 대신, **클릭을 어떻게 읽을지는 데스크톱이
//! 정한다.** 우분투의 AppIndicator 확장은 왼쪽 클릭 한 번을 자기가 먹고
//! 400ms 뒤 메뉴를 연다(`indicatorStatusIcon.js` 의 `_waitForDoubleClick`).
//! `Activate` 는 **두 번 눌렀을 때만** 온다. 설정으로 바꿀 수 있는 것도
//! 아니다.
//!
//! 그래서 "한 번 누르면 영역 선택, 두 번 누르면 활성 창"을 낼 수 없다.
//! Windows 의 `Shell_NotifyIcon` 은 클릭 메시지를 그대로 주므로 그쪽은
//! 자연스럽게 되는데, 두 판의 동작을 맞추려면 X11 쪽이 따라가야 한다.
//! 그것이 1번을 먼저 시도하는 이유다.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Icon, MenuItem, OfflineReason, ToolTip};
use qc_core::app::icon;
use qc_core::common::Waker;
use qc_core::image::Rect;
use qc_core::{qc_debug, qc_info, qc_warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt as _, EventMask, CLIENT_MESSAGE_EVENT,
};

use super::{TrayEvent, TrayItem, TrayModel, DOUBLE_CLICK, ICON_SIZE};
use crate::x11::SharedX11;
use crate::{Event, MouseButton, Ui, WindowId, WindowKind, WindowOptions};

/// 시스템 트레이 규약의 opcode. 0 = REQUEST_DOCK.
const SYSTEM_TRAY_REQUEST_DOCK: u32 = 0;

pub struct Imp {
    xembed: Option<Xembed>,
    sni: Option<ksni::blocking::Handle<SniTray>>,
    rx: Receiver<TrayEvent>,
}

impl Imp {
    pub fn new(ui: &mut Ui, waker: &Waker, model: TrayModel) -> Option<Imp> {
        let (tx, rx) = channel();

        // 먼저 우리가 직접 꽂아 본다. 그래야 왼쪽 클릭 한 번이 바로 동작한다.
        if let Some(x) = Xembed::try_dock(ui) {
            return Some(Imp { xembed: Some(x), sni: None, rx });
        }

        use ksni::blocking::TrayMethods;
        let tray = SniTray { tx, waker: waker.clone(), model };

        // `assume_sni_available(true)` 가 핵심이다.
        //
        // 우리는 자동 실행으로 로그인 직후에 뜨는데, 그 시점에 GNOME 의
        // AppIndicator 확장이 아직 안 올라와 있는 일이 흔하다. 기본값으로는
        // 그때 `spawn()` 이 바로 실패하고 **아이콘이 영영 안 보인다** —
        // 재부팅 뒤 실제로 그 증상이 났다. 이 옵션을 켜면 "아직 없음"을
        // 무른 오류로 보고, 그려 줄 쪽이 나타나면 그때 올린다.
        //
        // 대가는 하나다. 트레이 지원이 정말로 없는 환경에서는 실패 사실을
        // 즉시 알 수 없다. 그래서 `watcher_offline` 에서 로그를 남긴다.
        match tray.assume_sni_available(true).spawn() {
            Ok(handle) => Some(Imp { xembed: None, sni: Some(handle), rx }),
            Err(e) => {
                // 여기까지 오는 것은 D-Bus 자체가 없는 경우다. 그래도
                // 단축키와 명령줄은 그대로 동작한다.
                qc_warn!("트레이에 올리지 못했습니다: {e} — 단축키로는 그대로 쓸 수 있습니다");
                None
            }
        }
    }

    pub fn update(&mut self, model: TrayModel) {
        if let Some(h) = &self.sni {
            h.update(|t| t.model = model);
        }
        // XEmbed 쪽은 아이콘만 그리므로 모델을 들고 있을 이유가 없다.
        // 메뉴는 부르는 쪽이 ContextMenu 를 받고 그때 띄운다.
    }

    pub fn draws_own_menu(&self) -> bool {
        self.xembed.is_some()
    }

    pub fn handle_event(&mut self, ui: &mut Ui, event: &Event) -> Option<TrayEvent> {
        self.xembed.as_mut()?.handle_event(ui, event)
    }

    pub fn owns_window(&self, window: WindowId) -> bool {
        self.xembed.as_ref().is_some_and(|x| x.window == window)
    }

    pub fn poll(&mut self) -> Option<TrayEvent> {
        // D-Bus 스레드가 넣어 둔 것이 먼저다.
        if let Ok(e) = self.rx.try_recv() {
            return Some(e);
        }
        self.xembed.as_mut()?.tick()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.xembed.as_ref()?.pending_at()
    }

    pub fn destroy(&mut self, ui: &mut Ui) {
        if let Some(x) = self.xembed.take() {
            ui.destroy_window(x.window);
        }
        self.sni = None;
    }
}

// ---------------------------------------------------------------------------
// 1. XEmbed — 우리 창을 트레이에 꽂는다
// ---------------------------------------------------------------------------

struct Xembed {
    window: WindowId,
    /// 트레이 주인이 정해 준 크기. 패널 높이와 테마에 따라 22 가 아닐 수
    /// 있고, **우리가 요청한 크기를 지켜 주지도 않는다.** 바뀔 때마다
    /// 표면을 맞추지 않으면 가장자리에 쓰레기가 남는다.
    size: (u32, u32),
    /// 한 번 눌린 시각. 이 시간 안에 또 눌리면 두 번으로 친다.
    pending_click: Option<Instant>,
}

impl Xembed {
    fn try_dock(ui: &mut Ui) -> Option<Xembed> {
        let x11 = ui.x11();
        let owner = tray_owner(&x11)?;

        let window = ui
            .create_window(WindowOptions::new(
                WindowKind::TrayIcon,
                Rect::from_xywh(0, 0, ICON_SIZE as i32, ICON_SIZE as i32),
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
        Some(Xembed { window, size: (ICON_SIZE, ICON_SIZE), pending_click: None })
    }

    fn pending_at(&self) -> Option<Instant> {
        self.pending_click.map(|t| t + DOUBLE_CLICK)
    }

    fn tick(&mut self) -> Option<TrayEvent> {
        let at = self.pending_click?;
        if at.elapsed() < DOUBLE_CLICK {
            return None;
        }
        self.pending_click = None;
        qc_debug!("트레이 한 번 클릭");
        Some(TrayEvent::Activate)
    }

    fn handle_event(&mut self, ui: &mut Ui, event: &Event) -> Option<TrayEvent> {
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

            // `TrayEvent::SessionEnding` 은 X11 에서 올라오지 않는다.
            // 로그아웃은 세션 관리자가 `SIGTERM`·`SIGHUP` 으로 알리고,
            // 그쪽은 신호 처리기가 받는다.
            Event::MouseDown { button, screen, .. } => match button {
                MouseButton::Left => {
                    // 두 번째면 기다리던 것을 버린다.
                    if self.pending_click.take().is_some() {
                        qc_debug!("트레이 두 번 클릭");
                        return Some(TrayEvent::ActivateTwice);
                    }
                    self.pending_click = Some(Instant::now());
                    None
                }
                MouseButton::Right => Some(TrayEvent::ContextMenu { at: screen }),
                MouseButton::Middle => Some(TrayEvent::Middle),
            },

            _ => None,
        }
    }

    fn redraw(&mut self, ui: &mut Ui) {
        let (w, h) = self.size;
        // 정사각형으로 그리고 가운데에 둔다. 패널이 가로로 넓게 잡아 주는
        // 경우가 있어, 짧은 쪽에 맞추지 않으면 잘린다.
        let side = w.min(h).max(1);
        let img = icon::render(side);

        let Some(surface) = ui.surface(self.window) else { return };
        let pm = surface.pixmap();
        pm.fill(qc_core::render::theme::rgba(0, 0, 0, 0));
        if let Some(src) = qc_core::render::pixels::image_to_pixmap(&img) {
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

// ---------------------------------------------------------------------------
// 2. StatusNotifierItem — 데스크톱이 그려 준다
// ---------------------------------------------------------------------------

struct SniTray {
    tx: Sender<TrayEvent>,
    waker: Waker,
    model: TrayModel,
}

impl SniTray {
    fn send(&self, e: TrayEvent) {
        let _ = self.tx.send(e);
        // 메인 루프는 X11 소켓에서 자고 있다. 깨우지 않으면 다음 X 이벤트가
        // 올 때까지 — 즉 사용자가 마우스를 움직일 때까지 — 반응이 없다.
        self.waker.wake();
    }
}

impl ksni::Tray for SniTray {
    fn id(&self) -> String {
        "quriCapture".into()
    }

    fn title(&self) -> String {
        "quriCapture".into()
    }

    /// 트레이를 그려 줄 쪽(StatusNotifierWatcher)이 붙었다.
    fn watcher_online(&self) {
        qc_info!("트레이 아이콘을 올렸습니다");
    }

    /// 그려 줄 쪽이 없다. `false` 를 돌려주면 트레이 서비스를 접는다.
    ///
    /// 접지 않는다 — 나중에 붙을 수 있다(셸 재시작, 확장 켜기). 그 동안
    /// 단축키와 명령줄은 그대로 동작한다.
    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        qc_warn!(
            "트레이를 그려 줄 쪽이 없습니다 ({reason:?}) — 붙으면 그때 올립니다. \
             그 동안에도 단축키와 `quriCapture --region` 은 그대로 동작합니다"
        );
        true
    }

    /// 왼쪽 클릭. 데스크톱에 따라 **두 번 눌렀을 때만** 온다(머리말).
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayEvent::Activate);
    }

    /// 가운데 클릭.
    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayEvent::Middle);
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        // 여러 크기를 함께 낸다. 패널 높이에 따라 데스크톱이 골라 쓴다.
        [22u32, 32, 48]
            .iter()
            .map(|&s| {
                let (width, height, data) = icon::argb32(s);
                Icon { width, height, data }
            })
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.model.tooltip_title.clone(),
            description: self.model.tooltip_body.clone(),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.model.menu.iter().map(to_ksni).collect()
    }
}

/// 중립 항목 하나를 ksni 항목으로. 하위 메뉴는 재귀한다.
fn to_ksni(item: &TrayItem) -> MenuItem<SniTray> {
    if item.separator {
        return MenuItem::Separator;
    }

    if !item.children.is_empty() {
        return SubMenu {
            label: item.label.clone(),
            enabled: item.enabled,
            submenu: item.children.iter().map(to_ksni).collect(),
            ..Default::default()
        }
        .into();
    }

    let id = item.id;

    // 단축키는 데스크톱 메뉴에서 탭 뒤에 붙인다. 오른쪽에 흐리게 나온다.
    let label = if item.accel.is_empty() {
        item.label.clone()
    } else {
        format!("{}\t{}", item.label, item.accel)
    };

    match item.check {
        Some(checked) => CheckmarkItem {
            label,
            checked,
            enabled: item.enabled,
            activate: Box::new(move |t: &mut SniTray| t.send(TrayEvent::MenuItem(id))),
            ..Default::default()
        }
        .into(),
        None => StandardItem {
            label,
            enabled: item.enabled,
            activate: Box::new(move |t: &mut SniTray| t.send(TrayEvent::MenuItem(id))),
            ..Default::default()
        }
        .into(),
    }
}
