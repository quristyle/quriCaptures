//! 화면에 고정하기(핀). Windows 판의 PinWindow / PinBoard 자리.
//!
//! 캡처한 그림을 항상 위에 뜨는 작은 창으로 남긴다. 참고 자료를 띄워 놓고
//! 다른 일을 할 때 쓴다.
//!
//! | 조작 | 동작 |
//! |---|---|
//! | 끌기 | 옮기기 |
//! | 휠 | 확대 / 축소 (10%~400%) |
//! | `Ctrl`+휠 | 투명도 |
//! | `0` | 실제 크기 |
//! | 더블클릭 또는 `Esc` | 닫기 |
//! | 오른쪽 클릭 | 복사 · 저장 · 실제 크기 · 닫기 |
//!
//! 투명도는 `_NET_WM_WINDOW_OPACITY` 속성으로 합성 관리자에게 맡긴다.
//! 우리가 알파를 섞어 그리면 "뒤에 있는 것이 비치는" 효과가 안 나온다 —
//! 창 아래에 무엇이 있는지는 합성 관리자만 안다.

use qc_core::app::hotkey::keysym;
use qc_core::image::{CpuImage, Rect};
use qc_ui::x11::SharedX11;
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use qc_ui::x11::{window as winmod, Keyboard, Surface, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
use qc_core::{qc_debug, qc_info};
use tiny_skia::Pixmap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode, Window};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

/// 핀 창이 바깥에 요청하는 것. 메인 루프가 받아 처리한다.
pub enum PinAction {
    Copy(CpuImage),
    Save(CpuImage),
    Closed,
    None,
}

const ZOOM_MIN: f32 = 0.10;
const ZOOM_MAX: f32 = 4.0;
const DOUBLE_CLICK_MS: u32 = 400;

pub struct Pin {
    x11: SharedX11,
    window: Window,
    surface: Surface,
    keyboard: Keyboard,
    image: CpuImage,
    source: Pixmap,
    zoom: f32,
    opacity: f32,
    /// 끌기 시작한 지점 (창 안쪽 좌표).
    drag: Option<(i32, i32)>,
    last_click: u32,
    pub closed: bool,
}

impl Pin {
    pub fn new(x11: SharedX11, image: CpuImage, at: (i32, i32)) -> Result<Pin, String> {
        let source = pixels::image_to_pixmap(&image).ok_or("그림을 옮기지 못했습니다")?;

        // 너무 크면 화면을 다 덮는다. 처음부터 화면의 절반에 맞춰 줄여 연다.
        let screen = x11.refresh_screen_size();
        let max_w = (screen.width() as f32 * 0.5).max(160.0);
        let max_h = (screen.height() as f32 * 0.5).max(120.0);
        let fit = (max_w / image.width as f32).min(max_h / image.height as f32).min(1.0);
        let zoom = fit.max(ZOOM_MIN);

        let (vw, vh) = view_size(&image, zoom);
        // 커서 자리에 왼쪽 위를 맞추되 화면 밖으로 나가지 않게 민다.
        let x = at.0.min(screen.right - vw as i32 - 8).max(screen.left + 8);
        let y = at.1.min(screen.bottom - vh as i32 - 8).max(screen.top + 8);
        let rect = Rect::from_xywh(x, y, vw as i32, vh as i32);

        let window = winmod::create(&x11, WindowOptions::new(WindowKind::Pin, rect, "quriCapture 핀"))?;
        winmod::map(&x11, window);
        let keyboard = Keyboard::new(x11.clone());
        let surface = Surface::new(x11.clone(), window, vw, vh)?;

        let mut pin = Pin {
            x11, window, surface, keyboard, image, source,
            zoom, opacity: 1.0, drag: None, last_click: 0, closed: false,
        };
        pin.apply_opacity();
        pin.redraw();
        qc_info!("핀 고정 {}×{} ({}%)", pin.image.width, pin.image.height, (zoom * 100.0) as i32);
        Ok(pin)
    }

    pub fn window(&self) -> Window { self.window }

    pub fn handle_event(&mut self, event: &Event, fonts: &SharedFonts) -> PinAction {
        match event {
            Event::Expose(e) if e.window == self.window => {
                self.surface.present_all();
            }

            Event::KeyPress(e) if e.event == self.window => {
                let sym = self.keyboard.keysym(e.detail, u16::from(e.state));
                match sym {
                    keysym::ESCAPE => return self.close(),
                    0x30 | 0xFFB0 => {
                        // '0' — 실제 크기
                        self.set_zoom(1.0);
                    }
                    0x2B | 0x3D => self.set_zoom(self.zoom * 1.1), // + =
                    0x2D => self.set_zoom(self.zoom / 1.1),        // -
                    _ => {}
                }
            }

            Event::ButtonPress(e) if e.event == self.window => match e.detail {
                1 => {
                    if e.time.saturating_sub(self.last_click) < DOUBLE_CLICK_MS {
                        return self.close();
                    }
                    self.last_click = e.time;
                    self.drag = Some((e.event_x as i32, e.event_y as i32));
                }
                3 => return self.context_menu(fonts, (e.root_x as i32, e.root_y as i32)),
                4 | 5 => {
                    let up = e.detail == 4;
                    if u16::from(e.state) & u16::from(x11rb::protocol::xproto::KeyButMask::CONTROL) != 0 {
                        // Ctrl+휠 — 투명도. 0.15 아래로는 못 내린다.
                        // 완전히 투명해지면 다시 찾을 방법이 없다.
                        self.opacity = (self.opacity + if up { 0.08 } else { -0.08 }).clamp(0.15, 1.0);
                        self.apply_opacity();
                    } else {
                        self.set_zoom(self.zoom * if up { 1.12 } else { 1.0 / 1.12 });
                    }
                }
                _ => {}
            },

            Event::ButtonRelease(e) if e.event == self.window && e.detail == 1 => {
                self.drag = None;
            }

            Event::MotionNotify(e) if e.event == self.window => {
                if let Some((gx, gy)) = self.drag {
                    let nx = e.root_x as i32 - gx;
                    let ny = e.root_y as i32 - gy;
                    let _ = self.x11.conn.configure_window(
                        self.window,
                        &x11rb::protocol::xproto::ConfigureWindowAux::new().x(nx).y(ny),
                    );
                    let _ = self.x11.conn.flush();
                }
            }

            Event::ClientMessage(e)
                if e.window == self.window
                    && e.data.as_data32()[0] == self.x11.atoms.WM_DELETE_WINDOW =>
            {
                return self.close();
            }

            _ => {}
        }
        PinAction::None
    }

    fn context_menu(&mut self, fonts: &SharedFonts, at: (i32, i32)) -> PinAction {
        use crate::popup::Item;
        let items = vec![
            Item::new("클립보드로 복사").accel("Ctrl+C"),
            Item::new("파일로 저장").accel("Ctrl+S"),
            Item::sep(),
            Item::new("실제 크기").accel("0"),
            Item::new(format!("지금 {}%", (self.zoom * 100.0).round() as i32)).enabled(false),
            Item::sep(),
            Item::new("닫기").accel("Esc"),
        ];
        match crate::popup::run(&self.x11, fonts, &items, at) {
            Some(0) => PinAction::Copy(self.image.clone()),
            Some(1) => PinAction::Save(self.image.clone()),
            Some(3) => {
                self.set_zoom(1.0);
                PinAction::None
            }
            Some(6) => self.close(),
            _ => PinAction::None,
        }
    }

    fn close(&mut self) -> PinAction {
        if !self.closed {
            self.closed = true;
            qc_debug!("핀 닫기");
        }
        PinAction::Closed
    }

    fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        if (zoom - self.zoom).abs() < 0.001 {
            return;
        }
        self.zoom = zoom;
        let (vw, vh) = view_size(&self.image, zoom);

        // 가운데를 유지하며 키운다. 왼쪽 위를 고정하면 커지는 쪽이 한쪽으로만
        // 쏠려서 손이 따라가야 한다.
        if let Some(g) = self.x11.conn.get_geometry(self.window).ok().and_then(|c| c.reply().ok()) {
            let cx = g.x as i32 + g.width as i32 / 2;
            let cy = g.y as i32 + g.height as i32 / 2;
            winmod::move_resize(
                &self.x11,
                self.window,
                Rect::from_xywh(cx - vw as i32 / 2, cy - vh as i32 / 2, vw as i32, vh as i32),
            );
        }
        self.surface.resize(vw, vh);
        self.redraw();
    }

    fn apply_opacity(&self) {
        // 0xFFFFFFFF가 완전 불투명이다.
        let value = (self.opacity.clamp(0.0, 1.0) * u32::MAX as f32) as u32;
        let atom = self
            .x11
            .conn
            .intern_atom(false, b"_NET_WM_WINDOW_OPACITY")
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom);
        if let Some(atom) = atom {
            let _ = self.x11.conn.change_property32(
                PropMode::REPLACE, self.window, atom, AtomEnum::CARDINAL, &[value],
            );
            let _ = self.x11.conn.flush();
        }
    }

    pub fn redraw(&mut self) {
        let (vw, vh) = (self.surface.width(), self.surface.height());
        let pm = &mut self.surface.pixmap;
        pm.fill(theme::bg());

        // 최근접 확대/축소. 핀은 "원래 픽셀을 그대로 보려고" 쓰는 일이 많아
        // 부드럽게 보간하면 오히려 글자가 뭉개진다.
        let (sw, sh) = (self.source.width() as f32, self.source.height() as f32);
        let src = self.source.pixels();
        let dst = pm.pixels_mut();
        for y in 0..vh {
            let sy = ((y as f32 + 0.5) / vh as f32 * sh) as u32;
            let sy = sy.min(self.source.height().saturating_sub(1));
            for x in 0..vw {
                let sx = ((x as f32 + 0.5) / vw as f32 * sw) as u32;
                let sx = sx.min(self.source.width().saturating_sub(1));
                dst[(y * vw + x) as usize] = src[(sy * self.source.width() + sx) as usize];
            }
        }

        // 가는 테두리. 장식이 없으므로 이것이 없으면 밝은 캡처가 배경과
        // 이어져 보여서 창인지 알 수 없다.
        w::stroke_rect(
            pm,
            w::rect(0.5, 0.5, vw as f32 - 1.0, vh as f32 - 1.0),
            theme::rgba(0xFF, 0xFF, 0xFF, 0x50),
            1.0,
        );
        self.surface.present_all();
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        winmod::destroy(&self.x11, self.window);
    }
}

fn view_size(image: &CpuImage, zoom: f32) -> (u32, u32) {
    (
        ((image.width as f32 * zoom).round() as u32).max(24),
        ((image.height as f32 * zoom).round() as u32).max(24),
    )
}

/// 떠 있는 핀 전부.
#[derive(Default)]
pub struct PinBoard {
    pins: Vec<Pin>,
}

impl PinBoard {
    pub fn add(&mut self, x11: SharedX11, image: CpuImage, at: (i32, i32)) -> Result<(), String> {
        let pin = Pin::new(x11, image, at)?;
        self.pins.push(pin);
        Ok(())
    }

    pub fn len(&self) -> usize { self.pins.len() }

    pub fn owns(&self, window: Window) -> bool {
        self.pins.iter().any(|p| p.window() == window)
    }

    /// 이벤트를 해당 핀에 넘긴다. 핀이 바깥에 요청한 것이 있으면 돌려준다.
    pub fn handle_event(&mut self, event: &Event, fonts: &SharedFonts) -> PinAction {
        let mut action = PinAction::None;
        for pin in self.pins.iter_mut() {
            match pin.handle_event(event, fonts) {
                PinAction::None => {}
                other => {
                    action = other;
                    break;
                }
            }
        }
        self.pins.retain(|p| !p.closed);
        action
    }

    pub fn close_all(&mut self) {
        let n = self.pins.len();
        self.pins.clear();
        if n > 0 {
            qc_info!("핀 {n}개를 모두 닫았습니다");
        }
    }

}
