//! X11 백엔드.
//!
//! 새로 쓴 것이 거의 없다 — 캡처 본체가 이미 쓰고 있는 `qc_core::render`의
//! 창·표면·키보드와 `qc_ui::x11::clipboard`를 그대로 감싼다. 여기서 하는
//! 일은 **X11 이벤트를 중립 이벤트로 옮기는 번역**뿐이다.
//!
//! 클립보드 이벤트(`SelectionRequest` 등)는 밖으로 올리지 않고 여기서
//! 먹는다. X11에서 클립보드는 "주인이 요청을 받아 그때 건네는" 약속이라
//! 이벤트 루프가 계속 돌아 줘야 하는데, 그 사정을 편집기가 알 이유가 없다.

use std::collections::HashMap;
use std::time::Duration;

use qc_core::image::{CpuImage, Rect};
use qc_core::common::Waker;

use crate::x11::keyboard::modifiers_of;
use crate::x11::{
    clipboard::Clipboard, conn::SharedX11, conn::X11, window as winmod, Keyboard,
    X11WindowKind as CoreKind, X11WindowOptions as CoreOpts,
};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode, KeyButMask};
use x11rb::protocol::Event as XEvent;

use crate::event::{Event, Key, Modifiers, MouseButton, WindowId};
use crate::{WindowKind, WindowOptions};

pub struct SurfaceImpl {
    inner: crate::x11::Surface,
}

impl SurfaceImpl {
    pub fn pixmap_mut(&mut self) -> &mut tiny_skia::Pixmap {
        &mut self.inner.pixmap
    }
    pub fn size(&self) -> (u32, u32) {
        (self.inner.width(), self.inner.height())
    }
    pub fn resize(&mut self, w: u32, h: u32) -> bool {
        self.inner.resize(w, h)
    }
    pub fn present(&mut self, r: Rect) {
        self.inner.present(&[r]);
    }
    pub fn finish(&mut self) {}
}

struct Entry {
    surface: crate::Surface,
    /// 창 관리자가 관리하는 창인지. 올리는 방법이 갈린다.
    managed: bool,
    /// 마지막으로 건 포인터 모양. 같은 것을 다시 걸지 않으려고 둔다.
    cursor: crate::Cursor,
}

pub struct Backend {
    x11: SharedX11,
    keyboard: Keyboard,
    clipboard: Clipboard,
    windows: HashMap<u64, Entry>,
    /// 번역해 둔 이벤트. X 이벤트 하나가 중립 이벤트 0~1개가 된다.
    pending: std::collections::VecDeque<Event>,
    grabbed: bool,
    /// 글리프 번호 → 만들어 둔 커서. 모양당 하나면 모든 창이 나눠 쓴다.
    cursors: HashMap<u16, u32>,
}

impl Backend {
    pub fn new() -> Result<Backend, String> {
        let x11 = X11::connect()?;
        let keyboard = Keyboard::new(x11.clone());
        let clipboard = Clipboard::new(x11.clone())?;
        Ok(Backend {
            x11,
            keyboard,
            clipboard,
            windows: HashMap::new(),
            pending: std::collections::VecDeque::new(),
            grabbed: false,
            cursors: HashMap::new(),
        })
    }

    pub fn create_window(&mut self, opts: &WindowOptions<'_>) -> Result<WindowId, String> {
        let kind = match opts.kind {
            WindowKind::Normal => CoreKind::Normal,
            WindowKind::Dialog => CoreKind::Dialog,
            WindowKind::Frameless => CoreKind::Frameless,
            // 팝업도 창 관리자를 거치지 않는다. 띄우는 애니메이션이 붙으면
            // 고르는 동안 자리가 흔들린다.
            WindowKind::Popup => CoreKind::Overlay,
            WindowKind::Overlay => CoreKind::Overlay,
            WindowKind::Pin => CoreKind::Pin,
            WindowKind::TrayIcon => CoreKind::TrayIcon,
        };
        let win = winmod::create(&self.x11, CoreOpts::new(kind, opts.rect, opts.title))?;
        // override-redirect 로 만든 것(오버레이·팝업·트레이)은 창 관리자가
        // 모른다. 나머지는 관리 대상이다.
        let managed = !matches!(
            opts.kind,
            WindowKind::Overlay | WindowKind::Popup | WindowKind::TrayIcon
        );
        let surface = crate::x11::Surface::new(
            self.x11.clone(),
            win,
            opts.rect.width().max(1) as u32,
            opts.rect.height().max(1) as u32,
        )?;
        self.windows.insert(
            win as u64,
            Entry {
                surface: crate::Surface { inner: SurfaceImpl { inner: surface } },
                managed,
                cursor: crate::Cursor::Default,
            },
        );
        Ok(WindowId(win as u64))
    }

    pub fn destroy_window(&mut self, window: WindowId) {
        if self.windows.remove(&window.0).is_some() {
            winmod::destroy(&self.x11, window.0 as u32);
        }
    }

    pub fn show(&mut self, window: WindowId, visible: bool) {
        if visible {
            winmod::map(&self.x11, window.0 as u32);
        } else {
            winmod::unmap(&self.x11, window.0 as u32);
        }
    }

    /// 보이되 앞으로 끌어내지 않는다. X11 에서는 `show` 와 같은 일이다 —
    /// 창을 올리는 것만으로는 포커스가 움직이지 않는다. Windows 쪽에서만
    /// 뜻이 갈린다.
    pub fn show_inactive(&mut self, window: WindowId) {
        winmod::map(&self.x11, window.0 as u32);
    }

    /// 창을 앞으로 가져온다.
    ///
    /// 창 관리자가 관리하는 창은 **우리가 직접 올리면 안 된다.** 스택을
    /// 직접 건드려도 mutter 는 자기 기준으로 다시 정리하고(그래서 다음
    /// 캡처에서 편집 창이 안 올라왔다), `set_input_focus` 로 포커스를
    /// 빼앗으면 창 관리자가 아는 것과 어긋나 **다른 창을 눌러도 계속 위에
    /// 떠 있는** 창이 된다. 둘 다 실제로 그렇게 났다.
    ///
    /// 그래서 EWMH 로 **부탁한다** — `_NET_ACTIVE_WINDOW`. 창 관리자가
    /// 올리고 포커스를 주고 작업 공간까지 맞춰 준다.
    ///
    /// override-redirect 창(오버레이·팝업·트레이)은 반대다. 창 관리자가
    /// 아예 모르므로 우리가 직접 해야 한다.
    pub fn raise(&mut self, window: WindowId) {
        let w = window.0 as u32;
        let managed = self.windows.get(&window.0).is_some_and(|e| e.managed);

        if managed {
            use x11rb::protocol::xproto::{ClientMessageEvent, CLIENT_MESSAGE_EVENT};
            let ev = ClientMessageEvent {
                response_type: CLIENT_MESSAGE_EVENT,
                format: 32,
                sequence: 0,
                window: w,
                type_: self.x11.atoms._NET_ACTIVE_WINDOW,
                // [출처, 시각, 지금 활성 창]. 출처 1 = 보통 프로그램.
                // 0(옛 방식)으로 보내면 mutter 가 "집중 훔치기 방지"로
                // 무시하고 작업 표시줄만 깜빡인다.
                data: [1, x11rb::CURRENT_TIME, 0, 0, 0].into(),
            };
            let _ = self.x11.conn.send_event(
                false,
                self.x11.root,
                EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
                ev,
            );
            let _ = self.x11.conn.flush();
            return;
        }

        let _ = self.x11.conn.configure_window(
            w,
            &x11rb::protocol::xproto::ConfigureWindowAux::new()
                .stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
        );
        winmod::focus(&self.x11, w);
    }

    /// 창을 늘 위에 두거나 내린다 — `_NET_WM_STATE_ABOVE` 를 창 관리자에게
    /// 부탁한다. override-redirect 창은 창 관리자가 모르므로 손대지 않는다.
    pub fn set_topmost(&mut self, window: WindowId, on: bool) {
        let managed = self.windows.get(&window.0).is_some_and(|e| e.managed);
        if managed {
            winmod::set_above(&self.x11, window.0 as u32, on);
        }
    }

    pub fn set_title(&mut self, window: WindowId, title: &str) {
        winmod::set_title(&self.x11, window.0 as u32, title);
    }

    pub fn move_resize(&mut self, window: WindowId, rect: Rect) {
        winmod::move_resize(&self.x11, window.0 as u32, rect);
    }

    pub fn size(&self, window: WindowId) -> (u32, u32) {
        self.windows
            .get(&window.0)
            .map(|e| e.surface.inner.size())
            .unwrap_or((0, 0))
    }

    pub fn surface(&mut self, window: WindowId) -> Option<&mut crate::Surface> {
        self.windows.get_mut(&window.0).map(|e| &mut e.surface)
    }

    pub fn grab_input(&mut self, window: WindowId) -> bool {
        let w = window.0 as u32;
        let ok = self
            .x11
            .conn
            .grab_pointer(
                true,
                w,
                EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                x11rb::NONE,
                x11rb::NONE,
                x11rb::CURRENT_TIME,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.status == x11rb::protocol::xproto::GrabStatus::SUCCESS)
            .unwrap_or(false);
        // 포인터를 못 잡았으면 키보드도 잡지 않는다. 부르는 쪽은 true 를
        // 받았을 때만 release_input() 을 부르는 규약이라, 여기서 키보드만
        // 잡아 두면 **영영 안 풀린다** — 데스크톱 전체의 키 입력이 이 창으로
        // 빨려 든다. 창 장식(제목 표시줄·가장자리)을 누를 때마다 부르게 되면서
        // 다른 클라이언트가 포인터를 쥐고 있는 순간을 밟을 확률이 커졌다.
        if !ok {
            let _ = self.x11.conn.ungrab_pointer(x11rb::CURRENT_TIME);
            self.grabbed = false;
            return false;
        }
        let _ = self
            .x11
            .conn
            .grab_keyboard(true, w, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
        winmod::focus(&self.x11, w);
        self.grabbed = true;
        true
    }

    pub fn release_input(&mut self) {
        if self.grabbed {
            let _ = self.x11.conn.ungrab_pointer(x11rb::CURRENT_TIME);
            self.grabbed = false;
        }
        let _ = self.x11.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        let _ = self.x11.conn.flush();
    }

    pub fn poll_event(&mut self) -> Option<Event> {
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Some(e);
            }
            match self.x11.conn.poll_for_event() {
                Ok(Some(x)) => {
                    // 클립보드가 먼저 본다. 셀렉션 이벤트는 밖으로 올리지 않는다.
                    if self.clipboard.handle_event(&x) {
                        continue;
                    }
                    if let Some(e) = self.translate(x) {
                        self.pending.push_back(e);
                    }
                }
                _ => return None,
            }
        }
    }

    pub fn push_back(&mut self, event: Event) {
        self.pending.push_front(event);
    }

    pub fn wait(&mut self, waker: &Waker, timeout: Option<Duration>) {
        use std::os::unix::io::AsRawFd;
        let _ = self.x11.conn.flush();
        let mut fds = [
            libc::pollfd {
                fd: self.x11.conn.stream().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd { fd: waker.read_fd(), events: libc::POLLIN, revents: 0 },
        ];
        let ms = match timeout {
            Some(d) => d.as_millis().min(i32::MAX as u128) as i32,
            None => -1,
        };
        unsafe {
            libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms);
        }
    }

    pub fn flush(&mut self) {
        let _ = self.x11.conn.flush();
    }

    pub fn window_to_screen(&self, window: WindowId, x: i32, y: i32) -> (i32, i32) {
        match self
            .x11
            .conn
            .translate_coordinates(window.0 as u32, self.x11.root, x as i16, y as i16)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(t) => (t.dst_x as i32, t.dst_y as i32),
            None => (x, y),
        }
    }

    pub fn x11(&self) -> SharedX11 {
        self.x11.clone()
    }

    /// 창 사각형을 **화면(루트) 좌표**로 돌려준다.
    ///
    /// `get_geometry` 의 x,y 를 그대로 쓰면 안 된다 — 그것은 **부모 기준**
    /// 이고, `Frameless` 는 override-redirect 가 아니라 창 관리자가 reparent
    /// 하므로 대개 0,0 이 온다. 제목 표시줄 끌기·가장자리 크기 조절이 이
    /// 값을 기준점 삼아 `move_resize`(루트 좌표로 해석된다) 로 되돌리기
    /// 때문에, 그대로 두면 창을 조금만 집어도 화면 왼쪽 위로 튄다.
    /// 크기만 `get_geometry` 에서 받고 위치는 `translate_coordinates` 로 낸다.
    pub fn window_rect(&self, window: WindowId) -> Rect {
        let w = window.0 as u32;
        let (width, height) = match self
            .x11
            .conn
            .get_geometry(w)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(g) => (g.width as i32, g.height as i32),
            None => return Rect::from_xywh(0, 0, 0, 0),
        };
        let (x, y) = self.window_to_screen(window, 0, 0);
        Rect::from_xywh(x, y, width, height)
    }

    /// 글꼴 커서(`cursor` 글꼴)에서 모양을 꺼내 창에 건다.
    ///
    /// X11 의 표준 커서는 `cursor` 라는 글꼴의 글리프로 들어 있다. 글리프
    /// 번호는 `X11/cursorfont.h` 의 값이고, 짝수가 그림 · 그 다음 홀수가
    /// 마스크다.
    ///
    /// **만든 커서를 모아 둔다.** 전에는 부를 때마다 글꼴을 열고 커서를
    /// 새로 만들었다. 모양을 한 번 걸고 마는 동안은 티가 안 났는데, 창
    /// 가장자리에서 크기 조절 모양을 보여 주면서 **마우스가 움직일 때마다**
    /// 불리게 됐다 — 그대로 두면 서버에 커서 자원이 끝없이 쌓인다.
    pub fn set_cursor(&mut self, window: WindowId, cursor: crate::Cursor) {
        use x11rb::protocol::xproto::ChangeWindowAttributesAux;

        // 같은 모양이면 왕복을 아낀다. 위와 같은 이유다.
        match self.windows.get_mut(&window.0) {
            Some(e) if e.cursor == cursor => return,
            Some(e) => e.cursor = cursor,
            None => return,
        }

        let glyph = match cursor {
            crate::Cursor::Default => {
                let _ = self.x11.conn.change_window_attributes(
                    window.0 as u32,
                    &ChangeWindowAttributesAux::new().cursor(x11rb::NONE),
                );
                return;
            }
            crate::Cursor::Crosshair => 34u16, // XC_crosshair
            crate::Cursor::ResizeH => 108u16,  // XC_sb_h_double_arrow
            crate::Cursor::ResizeV => 116u16,  // XC_sb_v_double_arrow
            // 대각선에는 양쪽을 가리키는 화살표가 없다. 창 관리자들이 하는
            // 대로 "그 모서리" 글리프를 쓴다 — 왼쪽 위 귀퉁이 모양이 곧
            // ↖↘ 방향으로 읽힌다.
            crate::Cursor::ResizeNwse => 134u16, // XC_top_left_corner
            crate::Cursor::ResizeNesw => 136u16, // XC_top_right_corner
        };

        let cur = match self.cursors.get(&glyph) {
            Some(&c) => c,
            None => {
                let (Ok(font), Ok(cur)) =
                    (self.x11.conn.generate_id(), self.x11.conn.generate_id())
                else {
                    return;
                };
                if self.x11.conn.open_font(font, b"cursor").is_err() {
                    return;
                }
                let _ = self.x11.conn.create_glyph_cursor(
                    cur, font, font, glyph, glyph + 1, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF,
                );
                // 커서가 글꼴을 붙들고 있으므로 손잡이는 바로 닫아도 된다.
                let _ = self.x11.conn.close_font(font);
                self.cursors.insert(glyph, cur);
                cur
            }
        };
        let _ = self
            .x11
            .conn
            .change_window_attributes(window.0 as u32, &ChangeWindowAttributesAux::new().cursor(cur));
    }

    /// `_NET_WM_WINDOW_OPACITY` — 합성 관리자가 읽어 간다. 없으면 무시된다.
    pub fn set_opacity(&mut self, window: WindowId, value: f32) {
        use x11rb::protocol::xproto::{AtomEnum, PropMode};
        use x11rb::wrapper::ConnectionExt as _;

        let Some(atom) = self
            .x11
            .conn
            .intern_atom(false, b"_NET_WM_WINDOW_OPACITY")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
        else {
            return;
        };
        let raw = (value * u32::MAX as f32) as u32;
        let _ = self.x11.conn.change_property32(
            PropMode::REPLACE,
            window.0 as u32,
            atom,
            AtomEnum::CARDINAL,
            &[raw],
        );
        let _ = self.x11.conn.flush();
    }

    pub fn warp_pointer(&mut self, x: i32, y: i32) {
        let _ = self
            .x11
            .conn
            .warp_pointer(x11rb::NONE, self.x11.root, 0, 0, 0, 0, x as i16, y as i16);
        let _ = self.x11.conn.flush();
    }

    pub fn screen_rect(&self) -> Rect {
        self.x11.refresh_screen_size()
    }

    /// RandR 에게 모니터 목록을 묻고 그 점을 품은 것을 고른다.
    ///
    /// RandR 이 없거나 대답이 비면 가상 화면 전체를 돌려준다 — 모니터가
    /// 하나뿐인 환경에서는 그게 정답이기도 하다.
    pub fn monitor_rect_at(&self, x: i32, y: i32) -> Rect {
        use x11rb::protocol::randr::ConnectionExt as _;

        if self.x11.ext.randr {
            if let Some(reply) = self
                .x11
                .conn
                .randr_get_monitors(self.x11.root, true)
                .ok()
                .and_then(|c| c.reply().ok())
            {
                let rects: Vec<Rect> = reply
                    .monitors
                    .iter()
                    .filter(|m| m.width > 0 && m.height > 0)
                    .map(|m| {
                        Rect::from_xywh(
                            m.x as i32,
                            m.y as i32,
                            m.width as i32,
                            m.height as i32,
                        )
                    })
                    .collect();

                // 패널·독이 차지한 자리는 빼고 준다. RandR 은 모니터 크기만
                // 알지 패널은 모른다. Windows 쪽(`rcWork`)과 뜻을 맞춘다 —
                // 이 값으로 창을 최대화하므로, 빼지 않으면 창이 독 밑으로
                // 들어간다.
                let work = self.net_workarea();
                let fit = |r: &Rect| match &work {
                    Some(w) => {
                        let c = r.intersect(w);
                        // 겹치는 자리가 없으면(패널이 다른 모니터에만 있는
                        // 배치) 모니터를 그대로 쓴다.
                        if c.width() > 0 && c.height() > 0 { c } else { *r }
                    }
                    None => *r,
                };

                if let Some(r) = rects.iter().find(|r| r.contains(x, y)) {
                    return fit(r);
                }
                // 어디에도 안 걸리면 가장 가까운 것. 커서가 모니터 사이의
                // 빈 자리에 있을 수 있다(배치가 ㄱ 자일 때).
                if let Some(r) = rects.iter().min_by_key(|r| {
                    let cx = (r.left + r.right) / 2;
                    let cy = (r.top + r.bottom) / 2;
                    let (dx, dy) = ((cx - x) as i64, (cy - y) as i64);
                    dx * dx + dy * dy
                }) {
                    return fit(r);
                }
            }
        }
        self.screen_rect()
    }

    /// 작업 표시줄로 내린다.
    ///
    /// EWMH 에는 "아이콘화" 요청이 따로 없다. 고전 규약인 `WM_CHANGE_STATE`
    /// 를 루트로 보내는 것이 지금도 정해진 길이다(ICCCM 4.1.4) — GNOME·KDE·
    /// Xfce 모두 이것을 받는다.
    ///
    /// 최대화는 여기 없다. `_NET_WM_STATE_MAXIMIZED_*` 를 부탁해도 장식을
    /// 떼어 둔 창에서는 창 관리자마다 다르게 굴고, 되돌릴 때 자리가 틀어진다.
    /// 부르는 쪽이 [`Self::monitor_rect_at`] 으로 **직접 늘린다** — 그래야
    /// 두 OS 가 같은 모양이 된다.
    pub fn minimize(&mut self, window: WindowId) {
        use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask};
        const ICONIC_STATE: u32 = 3;
        let ev = ClientMessageEvent::new(
            32,
            window.0 as u32,
            self.x11.atoms.WM_CHANGE_STATE,
            [ICONIC_STATE, 0, 0, 0, 0],
        );
        let _ = self.x11.conn.send_event(
            false,
            self.x11.root,
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
            ev,
        );
        let _ = self.x11.conn.flush();
    }

    /// 루트의 `_NET_WORKAREA` — 패널·독을 뺀 자리. 없으면 `None`.
    ///
    /// 가상 화면 전체를 덮는 사각형 **하나**라서, 모니터가 여럿이면 그대로
    /// 쓸 수 없다. 부르는 쪽이 모니터 사각형과 겹치는 부분만 잘라 쓴다.
    fn net_workarea(&self) -> Option<Rect> {
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
        let desktop = self
            .x11
            .conn
            .get_property(false, self.x11.root, self.x11.atoms._NET_CURRENT_DESKTOP,
                AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .unwrap_or(0) as usize;

        let reply = self
            .x11
            .conn
            .get_property(false, self.x11.root, self.x11.atoms._NET_WORKAREA,
                AtomEnum::CARDINAL, 0, 4 * 32)
            .ok()?
            .reply()
            .ok()?;
        let v: Vec<u32> = reply.value32()?.collect();
        let base = desktop * 4;
        let s = v.get(base..base + 4)?;
        let (x, y, w, h) = (s[0] as i32, s[1] as i32, s[2] as i32, s[3] as i32);
        (w > 0 && h > 0).then(|| Rect::from_xywh(x, y, w, h))
    }

    pub fn pointer_position(&self) -> (i32, i32) {
        crate::x11::pointer_position(&self.x11)
    }

    pub fn screen_pixel(&self, x: i32, y: i32) -> Option<(u8, u8, u8)> {
        use x11rb::protocol::xproto::ImageFormat;
        let reply = self
            .x11
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.x11.root, x as i16, y as i16, 1, 1, u32::MAX)
            .ok()?
            .reply()
            .ok()?;
        let img = crate::x11::convert(&reply.data, 1, 1, &self.x11.layout);
        Some(img.pixel(0, 0))
    }

    pub fn set_clipboard_image(
        &mut self,
        image: CpuImage,
        file_uri: Option<String>,
    ) -> Result<(), String> {
        self.clipboard.set_image(image, file_uri, x11rb::CURRENT_TIME)
    }

    pub fn set_clipboard_text(&mut self, text: String) -> Result<(), String> {
        self.clipboard.set_text(text, x11rb::CURRENT_TIME)
    }

    /// X11 에는 대응물이 없다. 자세한 사정은 `Ui::set_square_corners` 에 있다.
    pub fn set_square_corners(&mut self, _window: WindowId) {}

    pub fn internal_windows(&self) -> Vec<u64> {
        // 클립보드 소유권을 쥐는 창. 1×1 에 보이지도 않지만 창 목록에는
        // 올라간다.
        vec![self.clipboard.window() as u64]
    }

    pub fn flush_clipboard_on_exit(&mut self) {
        self.clipboard.save_to_manager();
    }

    // -----------------------------------------------------------------------

    fn translate(&mut self, x: XEvent) -> Option<Event> {
        let id = |w: u32| WindowId(w as u64);
        Some(match x {
            XEvent::Expose(e) => Event::Expose { window: id(e.window) },
            XEvent::ConfigureNotify(e) => Event::Resized {
                window: id(e.window),
                width: e.width as u32,
                height: e.height as u32,
            },
            XEvent::ClientMessage(e)
                if e.data.as_data32()[0] == self.x11.atoms.WM_DELETE_WINDOW =>
            {
                Event::CloseRequested { window: id(e.window) }
            }
            XEvent::DestroyNotify(e) => Event::Destroyed { window: id(e.window) },
            XEvent::MappingNotify(e) => {
                // 번역표를 다시 읽는다. 포인터 매핑만 바뀐 것은 키와 무관하다.
                self.keyboard.refresh();
                if e.request == x11rb::protocol::xproto::Mapping::POINTER {
                    return None;
                }
                // 전역 단축키를 쥔 쪽이 다시 잡아야 한다. 한 번 바뀔 때
                // 알림이 여러 번 오므로, 받는 쪽은 모아서 한 번만 처리할 것.
                Event::KeyboardChanged
            }
            XEvent::RandrScreenChangeNotify(_) | XEvent::RandrNotify(_) => Event::ScreenChanged,
            XEvent::KeyPress(e) => {
                let state = u16::from(e.state);
                let sym = self.keyboard.keysym(e.detail, state);
                let base = self.keyboard.base_keysym(e.detail);
                Event::KeyDown {
                    window: id(e.event),
                    key: key_from_keysym(if base != 0 { base } else { sym }),
                    mods: mods_from(state),
                    text: self.keyboard.char_for(sym, state).filter(|c| !c.is_control()),
                    // 단축키 녹화용 — Shift 를 뗀 기본 keysym. 'S' 가 아니라
                    // 's' 로 적어야 설정 파일이 일관된다.
                    native: if base != 0 { base } else { sym },
                }
            }
            XEvent::ButtonPress(e) => match e.detail {
                4 | 5 => Event::Wheel {
                    window: id(e.event),
                    x: e.event_x as f32,
                    y: e.event_y as f32,
                    delta: if e.detail == 4 { 1 } else { -1 },
                    mods: mods_from(u16::from(e.state)),
                },
                b => Event::MouseDown {
                    window: id(e.event),
                    x: e.event_x as f32,
                    y: e.event_y as f32,
                    screen: (e.root_x as i32, e.root_y as i32),
                    button: button_from(b)?,
                    mods: mods_from(u16::from(e.state)),
                },
            },
            XEvent::ButtonRelease(e) => Event::MouseUp {
                window: id(e.event),
                x: e.event_x as f32,
                y: e.event_y as f32,
                screen: (e.root_x as i32, e.root_y as i32),
                button: button_from(e.detail)?,
            },
            XEvent::MotionNotify(e) => Event::MouseMove {
                window: id(e.event),
                x: e.event_x as f32,
                y: e.event_y as f32,
                screen: (e.root_x as i32, e.root_y as i32),
                mods: mods_from(u16::from(e.state)),
            },
            XEvent::FocusOut(e) => {
                if !focus_loss_is_real(e.mode) {
                    return None;
                }
                Event::FocusLost { window: id(e.event) }
            }
            _ => return None,
        })
    }
}

/// 이 `FocusOut` 을 **정말 포커스를 잃은 것**으로 볼 것인가.
///
/// 셋은 아니다.
///
/// `GRAB`·`UNGRAB` 은 우리가 입력을 잡거나 놓는 **행위 자체의 부산물**이다.
/// 가리지 않고 올렸더니 오른쪽 클릭 메뉴가 입력을 잡는 그 순간 이전 창의
/// FocusOut 이 메뉴에게 날아들어 **뜨자마자 닫혔다.**
///
/// `WHILE_GRABBED` 는 **우리가 입력을 쥔 동안** 포커스만 딴 데로 간 것이다.
/// 포커스가 어디로 갔든 키와 클릭은 그랩을 쥔 우리에게 온다 — 잃은 것이
/// 없다. 우분투 26.04(GNOME 50, Xwayland)에서 하위 메뉴를 띄우는 순간
/// mutter 가 X 포커스를 자기 창으로 옮기면서 이것을 보냈고, 메뉴는 하위
/// 메뉴를 펴자마자 통째로 접혔다. 재 보니 포커스는 우리 창도 아닌
/// 0x400003(mutter 쪽)으로 갔다 — "우리 창끼리 옮겼나"로는 가려낼 수 없다.
///
/// 남는 것은 `NORMAL` 뿐이고, 그것이 **아무도 잡고 있지 않은 동안 포커스가
/// 진짜로 떠난** 경우다. 메뉴와 선택 오버레이는 둘 다 입력을 잡고 쓰므로
/// (`grab_input`), 잡는 데 실패한 때만 이 신호에 기댄다.
fn focus_loss_is_real(mode: x11rb::protocol::xproto::NotifyMode) -> bool {
    use x11rb::protocol::xproto::NotifyMode;
    !matches!(mode, NotifyMode::GRAB | NotifyMode::UNGRAB | NotifyMode::WHILE_GRABBED)
}

fn button_from(detail: u8) -> Option<MouseButton> {
    Some(match detail {
        1 => MouseButton::Left,
        2 => MouseButton::Middle,
        3 => MouseButton::Right,
        _ => return None,
    })
}

fn mods_from(state: u16) -> Modifiers {
    use qc_core::app::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
    let m = modifiers_of(state);
    let _ = KeyButMask::SHIFT;
    Modifiers {
        ctrl: m & MOD_CTRL != 0,
        alt: m & MOD_ALT != 0,
        shift: m & MOD_SHIFT != 0,
        meta: m & MOD_SUPER != 0,
    }
}

fn key_from_keysym(sym: u32) -> Key {
    use qc_core::app::hotkey::keysym as ks;
    match sym {
        ks::ESCAPE => Key::Escape,
        ks::RETURN | 0xFF8D => Key::Enter,
        ks::TAB => Key::Tab,
        ks::BACKSPACE => Key::Backspace,
        ks::DELETE => Key::Delete,
        ks::INSERT => Key::Insert,
        ks::HOME => Key::Home,
        ks::END => Key::End,
        ks::PAGE_UP => Key::PageUp,
        ks::PAGE_DOWN => Key::PageDown,
        ks::LEFT => Key::Left,
        ks::RIGHT => Key::Right,
        ks::UP => Key::Up,
        ks::DOWN => Key::Down,
        s if (ks::F1..=ks::F24).contains(&s) => Key::Function((s - ks::F1 + 1) as u8),
        s if (0x20..0x7F).contains(&s) => {
            Key::Char((s as u8 as char).to_ascii_lowercase())
        }
        _ => Key::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::NotifyMode;

    /// 잡고 놓는 행위의 부산물과, **잡고 있는 동안의** 포커스 이동은
    /// 포커스를 잃은 것이 아니다. 셋 중 하나라도 새어 나가면 메뉴가 뜨자마자
    /// 또는 하위 메뉴를 펴자마자 접힌다 — 둘 다 실제로 났다.
    #[test]
    fn 잡는_동안의_포커스_이동은_잃은_것이_아니다() {
        for mode in [NotifyMode::GRAB, NotifyMode::UNGRAB, NotifyMode::WHILE_GRABBED] {
            assert!(!focus_loss_is_real(mode), "{mode:?} 를 잃은 것으로 친다");
        }
    }

    /// 아무도 잡고 있지 않을 때 떠난 것만 진짜다. 이것까지 걸러 내면 화면을
    /// 덮은 선택 오버레이가 입력을 못 잡은 채로 영영 남는다.
    #[test]
    fn 아무도_안_잡은_동안_떠난_것은_진짜다() {
        assert!(focus_loss_is_real(NotifyMode::NORMAL));
    }
}
