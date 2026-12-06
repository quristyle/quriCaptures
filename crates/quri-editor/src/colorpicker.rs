//! 색 선택기. 툴바의 견본 여덟 칸만으로는 모자랄 때 쓴다.
//!
//! Windows 판에는 없는 것이다 — 저쪽은 여덟 색 고정이다. 쓰다 보면
//! "이 캡처에 있는 그 색"으로 표시하고 싶은 일이 많아서 넣었다.
//!
//! ```text
//!   ┌──────────────────────────────┐
//!   │  채도·명도 사각형             │   가로 = 채도, 세로 = 명도
//!   │                              │
//!   ├──────────────────────────────┤
//!   │  색상 띠                      │   가로 = 색상(0~360°)
//!   ├──────────────────────────────┤
//!   │  투명도 띠                    │   가로 = 불투명도, 바탕은 체커보드
//!   ├──────┬───────────┬───────────┤
//!   │ 미리 │ #RRGGBB   │ 스포이드  │   16진은 눌러서 고쳐 쓸 수 있다
//!   ├──────┴───────────┴───────────┤
//!   │  최근 쓴 색                   │
//!   └──────────────────────────────┘
//! ```
//!
//! **스포이드**가 이 창의 핵심이다. 누르면 선택기를 잠깐 감추고 포인터를
//! 잡아, 화면 아무 데나 찍으면 그 자리의 색을 가져온다. 캡처 안의 색과
//! 똑같이 맞추는 일이 주석 도구에서 제일 잦은 요구다.

use qc_core::image::Rect;
use qc_core::render::color;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_core::qc_debug;
use qc_ui::{Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use tiny_skia::{Color, PremultipliedColorU8, Rect as SkRect};

fn pad() -> f32 { theme::px(14.0) }
fn sv_w() -> f32 { theme::px(240.0) }
fn sv_h() -> f32 { theme::px(150.0) }
fn hue_h() -> f32 { theme::px(16.0) }
fn row_h() -> f32 { theme::px(30.0) }
fn swatch() -> f32 { theme::px(18.0) }
fn win_w() -> f32 { sv_w() + pad() * 2.0 }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    SvSquare,
    HueStrip,
    AlphaStrip,
    HexField,
    Eyedropper,
    Recent(usize),
    Ok,
    Cancel,
}

pub struct Picker {
    window: WindowId,
    size: (u32, u32),
    fonts: SharedFonts,

    hue: f32,
    sat: f32,
    val: f32,
    /// 불투명도 0~1. 1이면 완전히 불투명.
    alpha: f32,
    recent: Vec<Color>,

    /// 16진 칸을 고쳐 쓰는 중이면 그 글자.
    editing: Option<String>,
    dragging: Option<Hit>,
    hover: Option<Hit>,
    result: Option<Color>,
    done: bool,
}

/// 색 선택기를 띄우고 고를 때까지 돈다. 취소하면 `None`.
///
/// 모달이다 — 색을 고르는 일은 길어야 몇 초라 그동안 편집 창을 멈춰도 된다.
/// (편집 창 자체가 모달이 아닌 것과는 사정이 다르다. 그쪽은 몇 분씩 열려 있다)
pub fn run(
    ui: &mut Ui,
    fonts: &SharedFonts,
    initial: Color,
    recent: &[Color],
    at: (i32, i32),
) -> Option<Color> {
    let rows = if recent.is_empty() { 0.0 } else { swatch() + theme::px(20.0) };
    let height = pad() * 2.0 + sv_h() + theme::px(8.0) + hue_h() + theme::px(8.0) + hue_h()
        + theme::px(10.0) + row_h() + theme::px(10.0) + rows + row_h();

    // 화면 밖으로 넘어가면 반대쪽으로 붙인다.
    let screen = ui.screen_rect();
    let mut x = at.0;
    let mut y = at.1;
    if x + win_w() as i32 > screen.right {
        x = (screen.right - win_w() as i32 - 8).max(screen.left);
    }
    if y + height as i32 > screen.bottom {
        y = (screen.bottom - height as i32 - 8).max(screen.top);
    }

    let rect = Rect::from_xywh(x, y, win_w() as i32, height as i32);
    let window = ui
        .create_window(WindowOptions::new(WindowKind::Popup, rect, "quriEditor 색 고르기"))
        .ok()?
        .id();
    // 각진 테두리를 직접 긋는 창이라 OS 가 모서리를 깎으면 그 자리가 뜯겨
    // 보인다. Windows 11 에서만 뜻이 있다.
    ui.set_square_corners(window);
    ui.show(window);
    ui.grab_input(window);

    let (hue, sat, val) = color::to_hsv(initial);

    let mut p = Picker {
        window,
        size: (win_w() as u32, height as u32),
        fonts: fonts.clone(),
        hue,
        sat,
        val,
        alpha: initial.alpha(),
        recent: recent.to_vec(),
        editing: None,
        dragging: None,
        hover: None,
        result: None,
        done: false,
    };
    p.redraw(ui);
    let picked = p.event_loop(ui);

    ui.release_input();
    ui.destroy_window(window);
    picked
}

impl Picker {
    fn color(&self) -> Color {
        let c = color::from_hsv(self.hue, self.sat, self.val);
        color::with_alpha8(c, (self.alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    fn event_loop(&mut self, ui: &mut Ui) -> Option<Color> {
        let waker = qc_core::common::Waker::new();
        while !self.done {
            let Some(event) = ui.poll_event() else {
                if let Some(w) = &waker {
                    ui.wait(w, Some(std::time::Duration::from_millis(50)));
                }
                continue;
            };

            // 우리 창이 아닌 이벤트 — 바깥을 눌렀다는 뜻이다. 색 선택기는
            // 고르는 동안 계속 보여 주므로, 밖을 누르는 것은 "이걸로 됐다"로
            // 읽는 쪽이 자연스럽다.
            if event.window() != self.window {
                if matches!(event, Event::MouseDown { .. }) {
                    self.result = Some(self.color());
                    break;
                }
                continue;
            }

            match event {
                Event::Expose { .. } => self.redraw(ui),

                Event::KeyDown { key, text, .. } => {
                    self.on_key(key, text);
                    if self.done {
                        break;
                    }
                    self.redraw(ui);
                }

                Event::MouseDown { x, y, button, .. } => {
                    if button != MouseButton::Left {
                        continue;
                    }
                    let inside = x >= 0.0
                        && y >= 0.0
                        && x < self.size.0 as f32
                        && y < self.size.1 as f32;
                    if !inside {
                        self.result = Some(self.color());
                        break;
                    }
                    let hit = self.hit(x, y);
                    self.dragging = hit;
                    if let Some(h) = hit {
                        self.on_press(ui, h, x, y);
                    }
                    if self.done {
                        break;
                    }
                    self.redraw(ui);
                }

                Event::MouseUp { .. } => self.dragging = None,

                Event::MouseMove { x, y, .. } => {
                    match self.dragging {
                        Some(Hit::SvSquare) => self.set_sv(x, y),
                        Some(Hit::HueStrip) => self.set_hue(x),
                        Some(Hit::AlphaStrip) => self.set_alpha(x),
                        _ => {
                            let h = self.hit(x, y);
                            if h == self.hover {
                                continue;
                            }
                            self.hover = h;
                        }
                    }
                    self.redraw(ui);
                }

                Event::CloseRequested { .. } => {
                    self.result = None;
                    break;
                }

                _ => {}
            }
        }
        self.result
    }

    fn on_key(&mut self, key: Key, text: Option<char>) {
        // 16진을 고쳐 쓰는 중이면 글자를 받는다.
        if let Some(buf) = &mut self.editing {
            match key {
                Key::Escape => self.editing = None,
                Key::Enter => {
                    let typed = buf.clone();
                    if let Some(c) = color::parse_hex(&typed) {
                        let (h, s, v) = color::to_hsv(c);
                        self.hue = h;
                        self.sat = s;
                        self.val = v;
                        self.alpha = c.alpha();
                    }
                    self.editing = None;
                }
                Key::Backspace => {
                    buf.pop();
                }
                _ => {
                    if let Some(ch) = text {
                        if ch.is_ascii_hexdigit() && buf.len() < 8 {
                            buf.push(ch.to_ascii_uppercase());
                        }
                    }
                }
            }
            return;
        }

        match key {
            Key::Escape => {
                self.result = None;
                self.done = true;
            }
            Key::Enter => {
                self.result = Some(self.color());
                self.done = true;
            }
            // 방향키로 미세 조정 — 마우스로는 1도 단위를 맞추기 어렵다.
            Key::Left => self.hue = (self.hue - 2.0).rem_euclid(360.0),
            Key::Right => self.hue = (self.hue + 2.0).rem_euclid(360.0),
            Key::Up => self.val = (self.val + 0.02).min(1.0),
            Key::Down => self.val = (self.val - 0.02).max(0.0),
            // Page Up/Down으로 투명도. 방향키 넷은 이미 색에 쓰고 있다.
            Key::PageUp => self.alpha = (self.alpha + 0.05).min(1.0),
            Key::PageDown => self.alpha = (self.alpha - 0.05).max(0.0),
            _ => {}
        }
    }

    fn on_press(&mut self, ui: &mut Ui, hit: Hit, lx: f32, ly: f32) {
        match hit {
            Hit::SvSquare => self.set_sv(lx, ly),
            Hit::HueStrip => self.set_hue(lx),
            Hit::AlphaStrip => self.set_alpha(lx),
            Hit::HexField => self.editing = Some(String::new()),
            Hit::Eyedropper => self.pick_from_screen(ui),
            Hit::Recent(i) => {
                if let Some(c) = self.recent.get(i).copied() {
                    let (h, s, v) = color::to_hsv(c);
                    self.hue = h;
                    self.sat = s;
                    self.val = v;
                    self.alpha = c.alpha();
                }
            }
            Hit::Ok => {
                self.result = Some(self.color());
                self.done = true;
            }
            Hit::Cancel => {
                self.result = None;
                self.done = true;
            }
        }
    }

    fn set_sv(&mut self, lx: f32, ly: f32) {
        let r = self.sv_rect();
        self.sat = ((lx - r.left()) / r.width()).clamp(0.0, 1.0);
        self.val = 1.0 - ((ly - r.top()) / r.height()).clamp(0.0, 1.0);
    }

    fn set_hue(&mut self, lx: f32) {
        let r = self.hue_rect();
        self.hue = (((lx - r.left()) / r.width()).clamp(0.0, 1.0)) * 360.0;
    }

    fn set_alpha(&mut self, lx: f32) {
        let r = self.alpha_rect();
        self.alpha = ((lx - r.left()) / r.width()).clamp(0.0, 1.0);
    }

    /// 화면 아무 데서나 색을 집는다.
    ///
    /// 선택기를 잠깐 감추는 것이 중요하다 — 안 그러면 선택기 자신의 픽셀을
    /// 집게 된다. 포인터를 잡고 한 번 누를 때까지 기다린다.
    /// 화면 아무 데서나 색을 집는다.
    ///
    /// 선택기를 잠깐 감추는 것이 중요하다 — 안 그러면 선택기 자신의 픽셀을
    /// 집게 된다. 그 뒤로 한 번 누를 때까지 기다린다.
    fn pick_from_screen(&mut self, ui: &mut Ui) {
        ui.hide(self.window);
        ui.flush();
        // 창이 실제로 사라질 때까지 한 박자. 바로 읽으면 아직 남아 있다.
        std::thread::sleep(std::time::Duration::from_millis(80));

        let waker = qc_core::common::Waker::new();
        let mut picked = None;
        loop {
            let Some(event) = ui.poll_event() else {
                if let Some(w) = &waker {
                    ui.wait(w, Some(std::time::Duration::from_millis(30)));
                }
                continue;
            };
            match event {
                // 창 좌표가 아니라 **화면 좌표**가 필요하다. 창을 감춘
                // 상태라 어디를 찍었는지는 포인터에게 직접 묻는다.
                Event::MouseDown { .. } => {
                    picked = Some(ui.pointer_position());
                    break;
                }
                Event::KeyDown { .. } => break, // 아무 키나 누르면 취소
                _ => {}
            }
        }

        if let Some((px, py)) = picked {
            if let Some((r, g, b)) = ui.screen_pixel(px, py) {
                let c = color::from_rgb8(r, g, b);
                let (h, s, v) = color::to_hsv(c);
                self.hue = h;
                self.sat = s;
                self.val = v;
                qc_debug!("스포이드: ({px}, {py}) → {}", color::to_hex(c));
            }
        }

        ui.show(self.window);
        ui.raise(self.window);
        ui.flush();
    }

    // --- 배치 ---

    fn sv_rect(&self) -> SkRect {
        w::rect(pad(), pad(), sv_w(), sv_h())
    }
    fn hue_rect(&self) -> SkRect {
        w::rect(pad(), pad() + sv_h() + theme::px(8.0), sv_w(), hue_h())
    }
    fn alpha_rect(&self) -> SkRect {
        w::rect(pad(), pad() + sv_h() + theme::px(8.0) + hue_h() + theme::px(8.0), sv_w(), hue_h())
    }
    fn row_y(&self) -> f32 {
        pad() + sv_h() + theme::px(8.0) + hue_h() + theme::px(8.0) + hue_h() + theme::px(10.0)
    }
    fn hex_rect(&self) -> SkRect {
        w::rect(pad() + row_h() + theme::px(8.0), self.row_y(), sv_w() - row_h() * 2.0 - theme::px(16.0), row_h())
    }
    fn eyedropper_rect(&self) -> SkRect {
        w::rect(pad() + sv_w() - row_h(), self.row_y(), row_h(), row_h())
    }
    fn recent_rect(&self, i: usize) -> SkRect {
        let y = self.row_y() + row_h() + theme::px(10.0) + theme::px(16.0);
        w::rect(pad() + i as f32 * (swatch() + theme::px(4.0)), y, swatch(), swatch())
    }
    fn ok_rect(&self) -> SkRect {
        w::rect(pad() + sv_w() - 70.0, self.size.1 as f32 - row_h() - 8.0, 70.0, row_h())
    }
    fn cancel_rect(&self) -> SkRect {
        w::rect(pad() + sv_w() - 70.0 - 66.0, self.size.1 as f32 - row_h() - 8.0, 60.0, row_h())
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if w::hit(self.sv_rect(), x, y) { return Some(Hit::SvSquare); }
        if w::hit(self.hue_rect(), x, y) { return Some(Hit::HueStrip); }
        if w::hit(self.alpha_rect(), x, y) { return Some(Hit::AlphaStrip); }
        if w::hit(self.hex_rect(), x, y) { return Some(Hit::HexField); }
        if w::hit(self.eyedropper_rect(), x, y) { return Some(Hit::Eyedropper); }
        if w::hit(self.ok_rect(), x, y) { return Some(Hit::Ok); }
        if w::hit(self.cancel_rect(), x, y) { return Some(Hit::Cancel); }
        for i in 0..self.recent.len() {
            if w::hit(self.recent_rect(i), x, y) {
                return Some(Hit::Recent(i));
            }
        }
        None
    }

    // --- 그리기 ---

    fn redraw(&mut self, ui: &mut Ui) {
        let (vw, vh) = (self.size.0 as f32, self.size.1 as f32);
        let current = self.color();
        let hue = self.hue;
        let (sat, val) = (self.sat, self.val);
        let hover = self.hover;
        let row_y_v = self.row_y();
        let hex_r_v = self.hex_rect();
        let eye_v = self.eyedropper_rect();
        let editing = self.editing.clone();
        let recent = self.recent.clone();
        let sv = self.sv_rect();
        let hr = self.hue_rect();
        let ar = self.alpha_rect();
        let alpha = self.alpha;
        let opaque = color::from_hsv(hue, sat, val);

        let Some(surface) = ui.surface(self.window) else { return };
        let pm = surface.pixmap();
        pm.fill(theme::rgba(0, 0, 0, 0));
        let all = w::rect(0.0, 0.0, vw, vh);
        // 모서리를 깎지 않는다. 팝업만 둥글면 그것을 띄운 편집 창과 따로
        // 노는 물건처럼 보인다.
        w::fill_rect(pm, all, theme::rgb(0x27, 0x29, 0x2E));
        w::stroke_rect(pm, all, theme::border_strong(), 1.0);

        // 채도·명도 사각형 — 픽셀마다 색을 만든다. 240×150이라 1ms 남짓이다.
        {
            let (x0, y0) = (sv.left() as u32, sv.top() as u32);
            let (sw, sh) = (sv.width() as u32, sv.height() as u32);
            let stride = pm.width() as usize;
            let data = pm.pixels_mut();
            for yy in 0..sh {
                let v = 1.0 - yy as f32 / (sh - 1).max(1) as f32;
                for xx in 0..sw {
                    let s = xx as f32 / (sw - 1).max(1) as f32;
                    let c = color::from_hsv(hue, s, v);
                    let (r, g, b) = color::to_rgb8(c);
                    let idx = (y0 + yy) as usize * stride + (x0 + xx) as usize;
                    if let Some(px) = data.get_mut(idx) {
                        *px = PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
                    }
                }
            }
        }
        w::stroke_rect(pm, sv, theme::rgba(0xFF, 0xFF, 0xFF, 0x33), 1.0);

        // 사각형 위의 손잡이 — 밝은 바탕에서도 보이게 흰 테두리 + 검은 테두리.
        let hx = sv.left() + sv.width() * sat;
        let hy = sv.top() + sv.height() * (1.0 - val);
        w::stroke_ellipse(pm, w::rect(hx - theme::px(7.0), hy - theme::px(7.0), theme::px(14.0), theme::px(14.0)), theme::rgb(0, 0, 0), 3.0);
        w::stroke_ellipse(pm, w::rect(hx - theme::px(7.0), hy - theme::px(7.0), theme::px(14.0), theme::px(14.0)), theme::rgb(0xFF, 0xFF, 0xFF), 1.6);

        // 색상 띠
        {
            let (x0, y0) = (hr.left() as u32, hr.top() as u32);
            let (hw, hh) = (hr.width() as u32, hr.height() as u32);
            let stride = pm.width() as usize;
            let data = pm.pixels_mut();
            for xx in 0..hw {
                let c = color::from_hsv(xx as f32 / (hw - 1).max(1) as f32 * 360.0, 1.0, 1.0);
                let (r, g, b) = color::to_rgb8(c);
                let px = PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
                for yy in 0..hh {
                    let idx = (y0 + yy) as usize * stride + (x0 + xx) as usize;
                    if let Some(d) = data.get_mut(idx) {
                        *d = px;
                    }
                }
            }
        }
        w::stroke_rect(pm, hr, theme::rgba(0xFF, 0xFF, 0xFF, 0x33), 1.0);
        let hux = hr.left() + hr.width() * (hue / 360.0);
        w::stroke_rect(pm, w::rect(hux - 3.0, hr.top() - 2.0, 6.0, hr.height() + 4.0), theme::rgb(0, 0, 0), 3.0);
        w::stroke_rect(pm, w::rect(hux - 3.0, hr.top() - 2.0, 6.0, hr.height() + 4.0), theme::rgb(0xFF, 0xFF, 0xFF), 1.4);

        // 투명도 띠 — 바탕에 체커보드를 깔고 그 위에 투명 → 불투명 그러데이션.
        // 체커보드가 없으면 어두운 바탕에서 "검정에 가까운 색"과 "투명"이
        // 구분되지 않는다.
        color::draw_checker(pm, ar, 5.0);
        {
            let (x0, y0) = (ar.left() as u32, ar.top() as u32);
            let (aw, ah) = (ar.width() as u32, ar.height() as u32);
            let stride = pm.width() as usize;
            let (orr, og, ob) = color::to_rgb8(opaque);
            let data = pm.pixels_mut();
            for xx in 0..aw {
                let a = xx as f32 / (aw - 1).max(1) as f32;
                for yy in 0..ah {
                    let idx = (y0 + yy) as usize * stride + (x0 + xx) as usize;
                    let Some(d) = data.get_mut(idx) else { continue };
                    let blend = |src: u8, dst: u8| (src as f32 * a + dst as f32 * (1.0 - a)) as u8;
                    *d = PremultipliedColorU8::from_rgba(
                        blend(orr, d.red()), blend(og, d.green()), blend(ob, d.blue()), 255,
                    ).unwrap();
                }
            }
        }
        w::stroke_rect(pm, ar, theme::rgba(0xFF, 0xFF, 0xFF, 0x33), 1.0);
        let aux = ar.left() + ar.width() * alpha;
        w::stroke_rect(pm, w::rect(aux - 3.0, ar.top() - 2.0, 6.0, ar.height() + 4.0), theme::rgb(0, 0, 0), 3.0);
        w::stroke_rect(pm, w::rect(aux - 3.0, ar.top() - 2.0, 6.0, ar.height() + 4.0), theme::rgb(0xFF, 0xFF, 0xFF), 1.4);

        // 미리보기 + 16진 + 스포이드
        let row_y = row_y_v;
        let prev = w::rect(pad(), row_y, row_h(), row_h());
        color::draw_checker(pm, prev, 5.0);
        w::fill_rect(pm, prev, current);
        w::stroke_rect(pm, prev, theme::rgba(0xFF, 0xFF, 0xFF, 0x59), 1.0);

        let hex_r = hex_r_v;
        let hex_text = match &editing {
            Some(buf) => format!("#{buf}"),
            None => color::to_hex(current),
        };
        w::text_field(pm, &self.fonts, hex_r, &hex_text, "#RRGGBB", editing.is_some(), None);

        let eye = eye_v;
        let eye_hot = hover == Some(Hit::Eyedropper);
        w::fill_rect(pm, eye, if eye_hot { theme::bg_hover() } else { theme::bg_raised() });
        w::stroke_rect(pm, eye, theme::border(), 1.0);
        draw_eyedropper(pm, eye, theme::text());

        // 최근 쓴 색
        if !recent.is_empty() {
            let label_y = row_y + row_h() + theme::px(10.0);
            self.fonts.draw_top_left(pm, "최근 쓴 색", pad(), label_y, theme::font_size_small(), false, theme::text_faint());
            for (i, c) in recent.iter().enumerate() {
                let r = w::rect(pad() + i as f32 * (swatch() + theme::px(4.0)), label_y + theme::px(16.0), swatch(), swatch());
                color::draw_checker(pm, r, 4.0);
                w::fill_rect(pm, r, *c);
                w::stroke_rect(pm, r, theme::rgba(0xFF, 0xFF, 0xFF, 0x40), 1.0);
                if hover == Some(Hit::Recent(i)) {
                    w::stroke_rect(pm, r, theme::text(), 1.6);
                }
            }
        }

        // 확인 / 취소
        let ok = w::rect(pad() + sv_w() - 70.0, vh - row_h() - 8.0, 70.0, row_h());
        let cancel = w::rect(pad() + sv_w() - 70.0 - 66.0, vh - row_h() - 8.0, 60.0, row_h());
        w::button(pm, &self.fonts, cancel, "취소",
            w::State::from(hover == Some(Hit::Cancel), false, true), &Default::default());
        w::button(pm, &self.fonts, ok, "확인",
            w::State::from(hover == Some(Hit::Ok), false, true),
            &w::ButtonStyle { accent: true, ..Default::default() });

        surface.present_all();
    }
}

/// 스포이드 아이콘 — 기울어진 관과 끝의 방울.
fn draw_eyedropper(pm: &mut tiny_skia::Pixmap, box_: SkRect, color: Color) {
    let inset = theme::px(8.0);
    let l = box_.left() + inset;
    let t = box_.top() + inset;
    let r = box_.right() - inset;
    let b = box_.bottom() - inset;
    w::line(pm, l, b, r - 3.0, t + 3.0, color, 1.8);
    w::line(pm, r - 6.0, t, r, t + 6.0, color, 2.4);
    w::fill_ellipse(pm, w::rect(l - 2.0, b - 2.0, 4.0, 4.0), color);
}
