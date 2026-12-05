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
}

pub struct Backend {
    x11: SharedX11,
    keyboard: Keyboard,
    clipboard: Clipboard,
    windows: HashMap<u64, Entry>,
    /// 번역해 둔 이벤트. X 이벤트 하나가 중립 이벤트 0~1개가 된다.
    pending: std::collections::VecDeque<Event>,
    grabbed: bool,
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
        })
    }

    pub fn create_window(&mut self, opts: &WindowOptions<'_>) -> Result<WindowId, String> {
        let kind = match opts.kind {
            WindowKind::Normal => CoreKind::Normal,
            WindowKind::Dialog => CoreKind::Dialog,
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
            Entry { surface: crate::Surface { inner: SurfaceImpl { inner: surface } }, managed },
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
        let _ = self
            .x11
            .conn
            .grab_keyboard(true, w, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
        winmod::focus(&self.x11, w);
        self.grabbed = ok;
        ok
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

    pub fn window_rect(&self, window: WindowId) -> Rect {
        match self
            .x11
            .conn
            .get_geometry(window.0 as u32)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(g) => Rect::from_xywh(g.x as i32, g.y as i32, g.width as i32, g.height as i32),
            None => Rect::from_xywh(0, 0, 0, 0),
        }
    }

    /// 글꼴 커서(`cursor` 글꼴)에서 모양을 꺼내 창에 건다.
    ///
    /// X11 의 표준 커서는 `cursor` 라는 글꼴의 글리프로 들어 있다. 34/35 가
    /// 십자(XC_crosshair)와 그 마스크다. 창마다 한 번만 걸면 되므로
    /// 만들자마자 버려도 서버 쪽에 남는다.
    pub fn set_cursor(&mut self, window: WindowId, cursor: crate::Cursor) {
        use x11rb::protocol::xproto::ChangeWindowAttributesAux;

        let glyph = match cursor {
            crate::Cursor::Default => {
                let _ = self.x11.conn.change_window_attributes(
                    window.0 as u32,
                    &ChangeWindowAttributesAux::new().cursor(x11rb::NONE),
                );
                return;
            }
            crate::Cursor::Crosshair => 34u16,
        };

        let (Ok(font), Ok(cur)) = (self.x11.conn.generate_id(), self.x11.conn.generate_id()) else {
            return;
        };
        if self.x11.conn.open_font(font, b"cursor").is_err() {
            return;
        }
        let _ = self.x11.conn.create_glyph_cursor(
            cur, font, font, glyph, glyph + 1, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF,
        );
        let _ = self
            .x11
            .conn
            .change_window_attributes(window.0 as u32, &ChangeWindowAttributesAux::new().cursor(cur));
        let _ = self.x11.conn.close_font(font);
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
                    button: button_from(b)?,
                    mods: mods_from(u16::from(e.state)),
                },
            },
            XEvent::ButtonRelease(e) => Event::MouseUp {
                window: id(e.event),
                x: e.event_x as f32,
                y: e.event_y as f32,
                button: button_from(e.detail)?,
            },
            XEvent::MotionNotify(e) => Event::MouseMove {
                window: id(e.event),
                x: e.event_x as f32,
                y: e.event_y as f32,
                mods: mods_from(u16::from(e.state)),
            },
            XEvent::FocusOut(e) => {
                use x11rb::protocol::xproto::NotifyMode;
                // 우리가 입력을 잡거나 놓을 때도 FocusOut 이 온다(GRAB /
                // UNGRAB). 그것은 "포커스를 잃었다"가 아니라 잡는 행위
                // **자체의 부산물**이다.
                //
                // 가리지 않고 올렸더니, 오른쪽 클릭 메뉴가 입력을 잡는
                // 그 순간 이전 창의 FocusOut 이 메뉴에게 날아들어 **뜨자마자
                // 닫혔다.** 선택 오버레이도 같은 길에 있었다.
                if matches!(e.mode, NotifyMode::GRAB | NotifyMode::UNGRAB) {
                    return None;
                }
                Event::FocusLost { window: id(e.event) }
            }
            _ => return None,
        })
    }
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
