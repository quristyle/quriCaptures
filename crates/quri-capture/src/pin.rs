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

use qc_core::image::{CpuImage, Rect};
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use qc_ui::{Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use qc_core::{qc_debug, qc_info};
use std::time::Instant;
use tiny_skia::Pixmap;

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
    window: WindowId,
    /// 지금 보이는 크기. 그릴 때마다 표면에 물어보면 `ui` 를 빌려야 한다.
    size: (u32, u32),
    image: CpuImage,
    source: Pixmap,
    zoom: f32,
    opacity: f32,
    /// 끌기 시작한 지점 (창 안쪽 좌표).
    drag: Option<(i32, i32)>,
    /// 더블클릭 판정용. X 의 이벤트 시각 대신 우리 시계를 쓴다 — 중립
    /// 이벤트에는 시각이 없고, 어차피 플랫폼마다 기준이 다르다.
    last_click: Option<Instant>,
    pub closed: bool,
    /// 이 핀을 닫고 나서 앞으로 되돌릴 창.
    ///
    /// 핀은 창 관리자가 다루는 보통 창이라, 뜰 때 포커스를 가져간다.
    /// 닫히면 창 관리자가 **자기 기준으로** 다음 창을 고르는데, 그게
    /// 핀을 띄운 창이라는 보장이 없다. 히스토리에서 핀을 띄우고 Esc 로
    /// 닫으면 히스토리가 남의 창 뒤로 밀려 내려갔다 — 그래서 어디서
    /// 왔는지 적어 두고 직접 되돌린다.
    return_to: Option<WindowId>,
}

impl Pin {
    pub fn new(
        ui: &mut Ui,
        image: CpuImage,
        at: (i32, i32),
        return_to: Option<WindowId>,
    ) -> Result<Pin, String> {
        let source = pixels::image_to_pixmap(&image).ok_or("그림을 옮기지 못했습니다")?;

        // 너무 크면 화면을 다 덮는다. 처음부터 화면의 절반에 맞춰 줄여 연다.
        let screen = ui.screen_rect();
        let max_w = (screen.width() as f32 * 0.5).max(160.0);
        let max_h = (screen.height() as f32 * 0.5).max(120.0);
        let fit = (max_w / image.width as f32).min(max_h / image.height as f32).min(1.0);
        let zoom = fit.max(ZOOM_MIN);

        let (vw, vh) = view_size(&image, zoom);
        // 커서 자리에 왼쪽 위를 맞추되 화면 밖으로 나가지 않게 민다.
        let x = at.0.min(screen.right - vw as i32 - 8).max(screen.left + 8);
        let y = at.1.min(screen.bottom - vh as i32 - 8).max(screen.top + 8);
        let rect = Rect::from_xywh(x, y, vw as i32, vh as i32);

        let window = ui
            .create_window(WindowOptions::new(WindowKind::Pin, rect, "quriCapture 핀"))?
            .id();
        // 핀은 캡처 그림을 가장자리까지 꽉 채워 그린다. 모서리가 깎이면
        // 그림의 네 귀퉁이가 잘려 나간다.
        ui.set_square_corners(window);
        ui.show(window);

        let mut pin = Pin {
            window, size: (vw, vh), image, source,
            zoom, opacity: 1.0, drag: None, last_click: None, closed: false,
            return_to,
        };
        pin.apply_opacity(ui);
        pin.redraw(ui);
        qc_info!("핀 고정 {}×{} ({}%)", pin.image.width, pin.image.height, (zoom * 100.0) as i32);
        Ok(pin)
    }

    pub fn window(&self) -> WindowId { self.window }

    pub fn handle_event(
        &mut self,
        ui: &mut Ui,
        event: &Event,
        fonts: &SharedFonts,
    ) -> PinAction {
        if event.window() != self.window {
            return PinAction::None;
        }
        match *event {
            Event::Expose { .. } => self.redraw(ui),

            Event::KeyDown { key, .. } => match key {
                Key::Escape => return self.close(),
                Key::Char('0') => self.set_zoom(ui, 1.0),
                Key::Char('+') | Key::Char('=') => self.set_zoom(ui, self.zoom * 1.1),
                Key::Char('-') => self.set_zoom(ui, self.zoom / 1.1),
                _ => {}
            },

            Event::MouseDown { x, y, button, .. } => match button {
                MouseButton::Left => {
                    let now = Instant::now();
                    if self
                        .last_click
                        .is_some_and(|t| now.duration_since(t).as_millis() < DOUBLE_CLICK_MS as u128)
                    {
                        return self.close();
                    }
                    self.last_click = Some(now);
                    self.drag = Some((x as i32, y as i32));
                }
                MouseButton::Right => {
                    let at = ui.window_to_screen(self.window, x as i32, y as i32);
                    return self.context_menu(ui, fonts, at);
                }
                MouseButton::Middle => {}
            },

            Event::Wheel { delta, mods, .. } => {
                let up = delta > 0;
                if mods.ctrl {
                    // Ctrl+휠 — 투명도. 0.15 아래로는 못 내린다.
                    // 완전히 투명해지면 다시 찾을 방법이 없다.
                    self.opacity = (self.opacity + if up { 0.08 } else { -0.08 }).clamp(0.15, 1.0);
                    self.apply_opacity(ui);
                } else {
                    self.set_zoom(ui, self.zoom * if up { 1.12 } else { 1.0 / 1.12 });
                }
            }

            Event::MouseUp { button, .. } => {
                if button == MouseButton::Left {
                    self.drag = None;
                }
            }

            Event::MouseMove { .. } => {
                if let Some((gx, gy)) = self.drag {
                    // 화면 좌표가 필요하다. 창을 옮기는 중이라 창 안쪽
                    // 좌표는 기준이 계속 바뀐다 — 포인터의 절대 위치를 쓴다.
                    let (px, py) = ui.pointer_position();
                    let rect = ui.window_rect(self.window);
                    ui.move_resize(
                        self.window,
                        Rect::from_xywh(px - gx, py - gy, rect.width(), rect.height()),
                    );
                }
            }

            Event::CloseRequested { .. } => return self.close(),

            _ => {}
        }
        PinAction::None
    }

    fn context_menu(&mut self, ui: &mut Ui, fonts: &SharedFonts, at: (i32, i32)) -> PinAction {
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
        match crate::popup::run(ui, fonts, &items, at) {
            Some(0) => PinAction::Copy(self.image.clone()),
            Some(1) => PinAction::Save(self.image.clone()),
            Some(3) => {
                self.set_zoom(ui, 1.0);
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

    fn set_zoom(&mut self, ui: &mut Ui, zoom: f32) {
        let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        if (zoom - self.zoom).abs() < 0.001 {
            return;
        }
        self.zoom = zoom;
        let (vw, vh) = view_size(&self.image, zoom);

        // 가운데를 유지하며 키운다. 왼쪽 위를 고정하면 커지는 쪽이 한쪽으로만
        // 쏠려서 손이 따라가야 한다.
        let g = ui.window_rect(self.window);
        let cx = g.left + g.width() / 2;
        let cy = g.top + g.height() / 2;
        ui.move_resize(
            self.window,
            Rect::from_xywh(cx - vw as i32 / 2, cy - vh as i32 / 2, vw as i32, vh as i32),
        );
        self.size = (vw, vh);
        if let Some(s) = ui.surface(self.window) {
            s.resize(vw, vh);
        }
        self.redraw(ui);
    }

    fn apply_opacity(&self, ui: &mut Ui) {
        ui.set_opacity(self.window, self.opacity);
    }

    pub fn redraw(&mut self, ui: &mut Ui) {
        let (vw, vh) = self.size;
        let Some(mut pm) = ui
            .surface(self.window)
            .map(|s| std::mem::replace(s.pixmap(), Pixmap::new(1, 1).unwrap()))
        else {
            return;
        };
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
            &mut pm,
            w::rect(0.5, 0.5, vw as f32 - 1.0, vh as f32 - 1.0),
            theme::rgba(0xFF, 0xFF, 0xFF, 0x50),
            1.0,
        );
        if let Some(s) = ui.surface(self.window) {
            *s.pixmap() = pm;
            s.present_all();
        }
    }
}

impl Pin {
    /// 창을 치운다. `Drop` 으로 못 하는 것은 `ui` 가 필요해서다.
    pub fn destroy(&self, ui: &mut Ui) {
        ui.destroy_window(self.window);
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
    pub fn add(&mut self, ui: &mut Ui, image: CpuImage, at: (i32, i32)) -> Result<(), String> {
        self.add_from(ui, image, at, None)
    }

    /// `return_to` 창에서 띄운 핀. 닫힐 때 그 창을 다시 앞으로 올린다.
    pub fn add_from(
        &mut self,
        ui: &mut Ui,
        image: CpuImage,
        at: (i32, i32),
        return_to: Option<WindowId>,
    ) -> Result<(), String> {
        let pin = Pin::new(ui, image, at, return_to)?;
        self.pins.push(pin);
        Ok(())
    }

    pub fn len(&self) -> usize { self.pins.len() }

    pub fn owns(&self, window: WindowId) -> bool {
        self.pins.iter().any(|p| p.window() == window)
    }

    /// 이벤트를 해당 핀에 넘긴다. 핀이 바깥에 요청한 것이 있으면 돌려준다.
    pub fn handle_event(&mut self, ui: &mut Ui, event: &Event, fonts: &SharedFonts) -> PinAction {
        let mut action = PinAction::None;
        for pin in self.pins.iter_mut() {
            match pin.handle_event(ui, event, fonts) {
                PinAction::None => {}
                other => {
                    action = other;
                    break;
                }
            }
        }
        // 닫힌 것의 창을 치운다. Drop 으로 못 하는 것은 ui 가 필요해서다.
        //
        // 치운 **뒤에** 되돌린다. 핀이 아직 떠 있는 동안 올려 봐야 창
        // 관리자가 핀이 사라지면서 포커스를 다시 옮긴다.
        let mut back: Vec<WindowId> = Vec::new();
        for pin in self.pins.iter().filter(|p| p.closed) {
            pin.destroy(ui);
            if let Some(w) = pin.return_to {
                back.push(w);
            }
        }
        self.pins.retain(|p| !p.closed);
        for w in back {
            ui.raise(w);
        }
        action
    }

    pub fn close_all(&mut self, ui: &mut Ui) {
        let n = self.pins.len();
        for pin in &self.pins {
            pin.destroy(ui);
        }
        self.pins.clear();
        if n > 0 {
            qc_info!("핀 {n}개를 모두 닫았습니다");
        }
    }

}
