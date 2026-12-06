//! 영역 선택 오버레이. Windows 판의 SelectionOverlay 자리.
//!
//! ## 먼저 얼리고 나중에 자른다
//!
//! 단축키를 누른 순간 화면 전체를 한 장 찍어 두고, 그 그림을 전체화면에
//! 깔아 놓은 뒤 그 위에서 영역을 고르게 한다. 영상이 재생 중이어도 고르는
//! 동안 화면이 움직이지 않고, 고른 결과가 눈으로 본 것과 정확히 같다.
//! 돋보기·색 추출·창 자동 인식이 전부 이 "얼린 그림" 위에서 돈다.
//!
//! ## 창 관리자를 거치지 않는다
//!
//! 오버레이 창은 `override_redirect`로 만든다. 보통 창으로 만들면 GNOME이
//! 창 열기 애니메이션을 붙이는데, 그 0.2초 동안 배경이 비쳐서 "얼어붙은"
//! 느낌이 깨진다. 대신 창 관리자가 포커스를 주지 않으므로 키보드와 포인터를
//! 직접 잡아야 한다.
//!
//! ## 한 프레임을 통째로 다시 그린다
//!
//! 바뀐 자리만 골라 그리는 대신 매 프레임 전체를 다시 그린다. 1920×1080
//! 기준 실측 3~5ms(복사 1ms + UI 2ms + 올리기 2ms)라 충분히 빠르고, 선택
//! 사각형·돋보기·안내선·창 테두리가 서로 겹치며 움직이는 자리에서 어디가
//! 더러워졌는지 따지는 코드가 통째로 없어진다. 대신 **마우스 이동 이벤트는
//! 모아서 마지막 것만 쓴다** — 이걸 안 하면 이벤트가 쌓이는 만큼 늦게 따라온다.

use qc_core::image::{CpuImage, Rect};
use qc_capture::{window_detector, WindowInfo};
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use qc_ui::{Cursor, Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use qc_core::{qc_debug, qc_info, qc_warn};
use tiny_skia::{Pixmap, PremultipliedColorU8};

#[derive(Clone, Copy, Debug)]
pub enum OverlayResult {
    /// 드래그로 고른 영역. 얼린 그림에서 그대로 오려 낸다.
    Region(Rect),
    /// 클릭으로 고른 창. 가려진 부분까지 온전히 잡으려고 **다시** 찍는다.
    Window(u32),
    Cancelled,
}

/// 돋보기 설정.
const MAG_ZOOM: i32 = 8;
const MAG_CELLS: i32 = 15; // 홀수여야 가운데 칸이 생긴다
const MAG_SIZE: i32 = MAG_ZOOM * MAG_CELLS;

/// 이만큼 안 움직이면 "끌지 않고 클릭했다"로 본다.
const CLICK_SLOP: i32 = 4;

// 키는 이제 중립 Key 로 온다. 대소문자와 숫자판 Enter 는 창 층이 한
// 가지로 모아 주므로(Key::Char 는 소문자, 숫자판 Enter 도 Key::Enter)
// 여기서 keysym 값을 늘어놓을 일이 없어졌다.

pub struct Overlay {
    fonts: SharedFonts,
    window: WindowId,
    /// 그릴 버퍼. 표면에서 떼어 와 들고 있다가 한 프레임을 다 그리면
    /// 돌려놓는다 — 한 프레임을 통째로 다시 그리는 구조라(머리말) 매번
    /// 꺼냈다 넣는 것보다 이쪽이 단순하다.
    canvas: Pixmap,
    /// 얼린 화면 (원본).
    frozen: CpuImage,
    /// 원본을 그대로 옮겨 담은 것. 선택 영역을 되살릴 때 여기서 복사한다.
    bright: Pixmap,
    /// 어둡게 깐 바탕. 매 프레임 여기서 출발한다.
    dim: Pixmap,
    screen: Rect,

    show_magnifier: bool,
    windows: Vec<WindowInfo>,
    /// 모니터 배치. 안내문을 커서가 있는 화면에 띄우려고 든다. 고르는
    /// 동안 바뀌지 않으므로 열 때 한 번만 읽는다.
    monitors: Vec<qc_capture::MonitorInfo>,

    anchor: Option<(i32, i32)>,
    cursor: (i32, i32),
    selection: Option<Rect>,
    hover: Option<usize>,
    /// 안내문을 아직 보여 줄지. 한 번 끌기 시작하면 치운다.
    show_hint: bool,
}

impl Overlay {
    /// 오버레이를 띄우고 사용자가 고를 때까지 돈다.
    ///
    /// 이 함수는 **돌아올 때까지 블로킹한다.** 선택은 길어야 몇 초라
    /// 모달로 두는 쪽이 단순하다. (편집 창은 몇 분씩 열려 있을 수 있어
    /// 반대로 모달이 아니다)
    pub fn run(
        ui: &mut Ui,
        fonts: SharedFonts,
        frozen: CpuImage,
        screen: Rect,
        show_magnifier: bool,
        exclude: &[u32],
    ) -> OverlayResult {
        let mut overlay = match Overlay::new(ui, fonts, frozen, screen, show_magnifier, exclude) {
            Ok(o) => o,
            Err(e) => {
                qc_warn!("오버레이를 띄우지 못했습니다: {e}");
                return OverlayResult::Cancelled;
            }
        };
        let result = overlay.event_loop(ui);
        overlay.teardown(ui);
        result
    }

    fn new(
        ui: &mut Ui,
        fonts: SharedFonts,
        frozen: CpuImage,
        screen: Rect,
        show_magnifier: bool,
        exclude: &[u32],
    ) -> Result<Overlay, String> {
        let bright = pixels::image_to_pixmap(&frozen).ok_or("얼린 화면을 옮기지 못했습니다")?;
        let dim = make_dim(&bright);

        let window = ui
            .create_window(WindowOptions::new(
                WindowKind::Overlay,
                screen,
                "quriCapture 영역 선택",
            ))?
            .id();
        // 십자 커서. 선택 중이라는 것이 모양으로도 보여야 한다.
        ui.set_cursor(window, Cursor::Crosshair);
        ui.show(window);

        // 창 관리자를 거치지 않으므로 입력을 직접 잡는다. 못 잡으면 키가
        // 다른 창으로 가 버려서 Esc도 안 먹는다 — 그 상태로 두느니 접는다.
        if !ui.grab_input(window) {
            ui.destroy_window(window);
            return Err("입력을 잡지 못했습니다 — 다른 프로그램이 쥐고 있습니다".into());
        }

        let canvas = Pixmap::new(screen.width() as u32, screen.height() as u32)
            .ok_or("오버레이 버퍼를 잡지 못했습니다")?;

        let windows: Vec<WindowInfo> = {
            let mut ex = exclude.to_vec();
            ex.push(window.0 as u32);
            window_detector::visible_windows(&ui.x11(), &ex)
        };
        qc_debug!("오버레이 시작 — 집을 수 있는 창 {}개", windows.len());

        let monitors = qc_capture::monitor::enumerate(&ui.x11());
        let cursor = ui.pointer_position();
        Ok(Overlay {
            fonts,
            window,
            canvas,
            frozen,
            bright,
            dim,
            screen,
            show_magnifier,
            windows,
            monitors,
            anchor: None,
            cursor,
            selection: None,
            hover: None,
            show_hint: true,
        })
    }

    fn teardown(&mut self, ui: &mut Ui) {
        ui.release_input();
        ui.destroy_window(self.window);
        ui.flush();
    }

    fn event_loop(&mut self, ui: &mut Ui) -> OverlayResult {
        self.update_hover();
        self.redraw(ui);

        // 창 안쪽 좌표를 화면 좌표로. 오버레이는 화면 전체를 덮지만, 모니터를
        // 왼쪽에 붙여 두면 화면 좌표가 0에서 시작하지 않는다.
        let screen = self.screen;
        let to_screen = move |x: f32, y: f32| (screen.left + x as i32, screen.top + y as i32);

        let waker = qc_core::common::Waker::new();
        loop {
            // 종료 신호가 왔으면 고르는 중이라도 접는다. 입력을 잡고 있는
            // 동안에는 우리가 보지 않으면 아무도 못 멈춘다.
            if crate::terminating() {
                qc_info!("종료 신호를 받아 선택을 접습니다");
                return OverlayResult::Cancelled;
            }
            let Some(event) = ui.poll_event() else {
                match &waker {
                    Some(w) => ui.wait(w, Some(std::time::Duration::from_millis(50))),
                    None => return OverlayResult::Cancelled,
                }
                continue;
            };

            match event {
                Event::Expose { .. } => self.redraw(ui),

                Event::KeyDown { key, mods, .. } => match self.on_key(ui, key, mods) {
                    Some(r) => return r,
                    None => self.redraw(ui),
                },

                Event::MouseDown { x, y, button, .. } => match button {
                    MouseButton::Left => {
                        let p = to_screen(x, y);
                        self.anchor = Some(p);
                        self.cursor = p;
                        self.show_hint = false;
                        self.selection = Some(Rect::from_points(p.0, p.1, p.0, p.1));
                        self.redraw(ui);
                    }
                    MouseButton::Right => {
                        // 오른쪽 버튼은 선택 해제. 선택이 없으면 취소다 —
                        // 두 번 누르면 빠져나올 수 있게 한다.
                        if self.selection.is_some() {
                            self.selection = None;
                            self.anchor = None;
                            self.show_hint = true;
                            self.update_hover();
                            self.redraw(ui);
                        } else {
                            return OverlayResult::Cancelled;
                        }
                    }
                    MouseButton::Middle => {}
                },

                Event::MouseUp { x, y, button, .. } => {
                    if button != MouseButton::Left {
                        continue;
                    }
                    let up = to_screen(x, y);
                    let Some(down) = self.anchor.take() else { continue };
                    let moved =
                        (up.0 - down.0).abs() > CLICK_SLOP || (up.1 - down.1).abs() > CLICK_SLOP;

                    if moved {
                        // 끌었다 → 그 영역으로 확정.
                        let r = Rect::from_points(down.0, down.1, up.0, up.1);
                        if !r.is_empty() {
                            return OverlayResult::Region(r);
                        }
                        self.selection = None;
                        self.redraw(ui);
                    } else {
                        // 끌지 않고 클릭 → 커서 아래 창을 통째로.
                        self.cursor = up;
                        self.update_hover();
                        if let Some(i) = self.hover {
                            return OverlayResult::Window(self.windows[i].window);
                        }
                        self.selection = None;
                        self.redraw(ui);
                    }
                }

                Event::MouseMove { x, y, .. } => {
                    // 이동 이벤트를 모아 마지막 것만 쓴다. 안 그러면 쌓인
                    // 만큼 커서보다 늦게 따라온다.
                    let mut last = to_screen(x, y);
                    while let Some(next) = ui.poll_event() {
                        match next {
                            Event::MouseMove { x, y, .. } => last = to_screen(x, y),
                            // 이동이 아닌 것이 섞여 나왔다. 버리면 클릭을
                            // 잃으므로, 지금 자리까지 반영하고 다음 바퀴에서
                            // 제대로 처리되도록 되돌려 넣는다.
                            other => {
                                self.apply_cursor(last);
                                self.redraw(ui);
                                ui.push_back(other);
                                break;
                            }
                        }
                    }
                    self.apply_cursor(last);
                    self.redraw(ui);
                }

                // 다른 프로그램이 입력을 가로채 갔다. 그 상태로 남아 있으면
                // 화면을 덮은 채 아무 키도 안 먹는 창이 된다.
                Event::FocusLost { window: w } if w == self.window => {
                    qc_info!("다른 프로그램이 입력을 가져가 선택을 취소합니다");
                    return OverlayResult::Cancelled;
                }

                _ => {}
            }
        }
    }

    /// 커서를 옮기고, 끌고 있으면 선택을 따라가게 한다.
    fn apply_cursor(&mut self, at: (i32, i32)) {
        self.cursor = at;
        match self.anchor {
            Some(a) => self.selection = Some(Rect::from_points(a.0, a.1, at.0, at.1)),
            None => self.update_hover(),
        }
    }

    fn on_key(
        &mut self,
        ui: &mut Ui,
        key: Key,
        mods: qc_ui::Modifiers,
    ) -> Option<OverlayResult> {
        let step = if mods.shift { 10 } else { 1 };

        match key {
            Key::Escape => return Some(OverlayResult::Cancelled),

            Key::Enter => {
                // Enter — 선택이 있으면 확정, 없으면 커서 아래 창.
                if let Some(r) = self.selection {
                    if !r.is_empty() {
                        return Some(OverlayResult::Region(r));
                    }
                }
                if let Some(i) = self.hover {
                    return Some(OverlayResult::Window(self.windows[i].window));
                }
            }

            // 전체 화면 그대로.
            Key::Char('a') => {
                return Some(OverlayResult::Region(self.screen));
            }

            Key::Left | Key::Right | Key::Up | Key::Down => {
                let (dx, dy) = match key {
                    Key::Left => (-step, 0),
                    Key::Right => (step, 0),
                    Key::Up => (0, -step),
                    _ => (0, step),
                };
                match &mut self.selection {
                    // 선택이 있으면 오른쪽 아래 모서리를 미세 조정한다.
                    Some(r) => {
                        // min/max를 차례로 건다. clamp(a, b)는 a > b면
                        // 패닉하는데, 선택이 화면 밖에서 시작하면 그럴 수 있다.
                        r.right = (r.right + dx).min(self.screen.right).max(r.left);
                        r.bottom = (r.bottom + dy).min(self.screen.bottom).max(r.top);
                    }
                    // 없으면 커서를 옮긴다 — 키보드만으로도 고를 수 있게.
                    None => {
                        self.cursor.0 = (self.cursor.0 + dx).min(self.screen.right - 1).max(self.screen.left);
                        self.cursor.1 = (self.cursor.1 + dy).min(self.screen.bottom - 1).max(self.screen.top);
                        ui.warp_pointer(self.cursor.0, self.cursor.1);
                        self.update_hover();
                    }
                }
            }

            // 돋보기 켜고 끄기
            Key::Char('m') => self.show_magnifier = !self.show_magnifier,

            _ => {}
        }
        None
    }

    fn update_hover(&mut self) {
        let (x, y) = self.cursor;
        self.hover = self.windows.iter().position(|w| w.rect.contains(x, y));
    }

    // -----------------------------------------------------------------------
    // 그리기
    // -----------------------------------------------------------------------

    fn redraw(&mut self, ui: &mut Ui) {
        // 1. 어두운 바탕을 통째로 깐다.
        self.canvas.data_mut().copy_from_slice(self.dim.data());

        // 2. 고른 자리(또는 커서 아래 창)만 원래 밝기로 되살린다.
        let highlight = self.selection.filter(|r| !r.is_empty()).or_else(|| {
            if self.anchor.is_none() {
                self.hover.map(|i| self.windows[i].rect)
            } else {
                None
            }
        });
        if let Some(r) = highlight {
            self.restore_bright(r);
        }

        // 데스크톱 글꼴에 맞춘 배율. 오버레이의 글자·안내 상자도 같이 간다.
        let scale = theme::ui_scale();
        let (sel_exists, is_window_hint) = (self.selection.is_some(), self.anchor.is_none() && self.hover.is_some());

        if let Some(r) = highlight {
            let local = self.to_local(r);
            let color = if is_window_hint && !sel_exists {
                theme::window_hint_border()
            } else {
                theme::selection_border()
            };
            w::stroke_rect(
                &mut self.canvas,
                w::rect(local.left as f32 - 0.5, local.top as f32 - 0.5, local.width() as f32 + 1.0, local.height() as f32 + 1.0),
                color,
                1.5,
            );
            if sel_exists {
                self.draw_handles(local);
            }
            self.draw_size_label(local, r, color);
        }

        // 3. 안내선 — 선택 전에만. 커서가 어디를 가리키는지 알려 준다.
        if !sel_exists && self.hover.is_none() {
            let c = self.to_local_point(self.cursor);
            let g = theme::guide_line();
            w::fill_rect(&mut self.canvas, w::rect(0.0, c.1 as f32, self.screen.width() as f32, 1.0), g);
            w::fill_rect(&mut self.canvas, w::rect(c.0 as f32, 0.0, 1.0, self.screen.height() as f32), g);
        }

        // 4. 돋보기
        if self.show_magnifier {
            self.draw_magnifier();
        }

        // 5. 처음 한 번 안내문
        if self.show_hint {
            self.draw_hint(scale);
        }

        // 다 그렸으면 한 번에 올린다.
        if let Some(s) = ui.surface(self.window) {
            s.pixmap().data_mut().copy_from_slice(self.canvas.data());
            s.present_all();
        }
    }

    /// 화면 좌표를 오버레이 창 안쪽 좌표로. 모니터를 왼쪽에 붙여 두면
    /// 화면 좌표가 0에서 시작하지 않을 수 있다.
    fn to_local(&self, r: Rect) -> Rect {
        r.offset(-self.screen.left, -self.screen.top)
    }
    fn to_local_point(&self, p: (i32, i32)) -> (i32, i32) {
        (p.0 - self.screen.left, p.1 - self.screen.top)
    }

    /// 어두운 바탕 위에 원래 그림을 다시 붙인다.
    fn restore_bright(&mut self, r: Rect) {
        let local = self.to_local(r).intersect(&Rect::from_xywh(0, 0, self.canvas.width() as i32, self.canvas.height() as i32));
        if local.is_empty() {
            return;
        }
        let w = self.canvas.width() as usize;
        let src = self.bright.pixels();
        let dst = self.canvas.pixels_mut();
        for y in local.top..local.bottom {
            let row = (y as usize) * w;
            let a = row + local.left as usize;
            let b = row + local.right as usize;
            dst[a..b].copy_from_slice(&src[a..b]);
        }
    }

    /// 네 모서리의 작은 네모. "여기를 끌면 된다"가 아니라 "여기까지다"를
    /// 보여 주는 표시다 — 오버레이에서는 크기 조절을 방향키로 한다.
    fn draw_handles(&mut self, local: Rect) {
        let s = theme::px(6.0);
        let pts = [
            (local.left as f32, local.top as f32),
            (local.right as f32, local.top as f32),
            (local.left as f32, local.bottom as f32),
            (local.right as f32, local.bottom as f32),
        ];
        for (x, y) in pts {
            w::fill_rect(
                &mut self.canvas,
                w::rect(x - s / 2.0, y - s / 2.0, s, s),
                theme::selection_border(),
            );
        }
    }

    /// `1200 × 800` 과 시작 좌표. 선택 사각형 바로 위(자리가 없으면 안쪽)에.
    fn draw_size_label(&mut self, local: Rect, screen_rect: Rect, accent: tiny_skia::Color) {
        let text = format!(
            "{} × {}   ({}, {})",
            screen_rect.width(), screen_rect.height(), screen_rect.left, screen_rect.top
        );
        let size = theme::font_size();
        let pad = theme::px(6.0);
        let tw = self.fonts.measure(&text, size, false);
        let m = self.fonts.metrics(size, false);
        let bw = tw + pad * 2.0;
        let bh = m.ascent + m.descent + pad;

        let mut bx = local.left as f32;
        let mut by = local.top as f32 - bh - theme::px(6.0);
        if by < 2.0 {
            by = local.top as f32 + theme::px(6.0);
        }
        if bx + bw > self.canvas.width() as f32 {
            bx = self.canvas.width() as f32 - bw - 2.0;
        }
        bx = bx.max(2.0);

        let r = w::rect(bx, by, bw, bh);
        w::fill_rounded(&mut self.canvas, r, theme::px(4.0), theme::rgba(0x12, 0x14, 0x17, 0xDC));
        w::stroke_rounded(&mut self.canvas, r, theme::px(4.0), theme::with_alpha(accent, 0.6), 1.0);
        self.fonts.draw(
            &mut self.canvas, &text,
            bx + pad, by + bh / 2.0 - (m.ascent + m.descent) / 2.0 + m.ascent,
            size, false, theme::text(),
        );
    }

    /// 커서 아래 픽셀을 확대해 보여 주고, 좌표와 `#RRGGBB`를 적는다.
    fn draw_magnifier(&mut self) {
        let (cx, cy) = self.cursor;
        let half = MAG_CELLS / 2;
        let local = self.to_local_point(self.cursor);

        // 커서를 가리지 않게 네 방향 중 자리가 나는 쪽에 붙인다.
        let gap = theme::px(22.0) as i32;
        // 글자 두 줄(좌표·색)이 들어가는 띠. 데스크톱 글꼴이 커지면 글자도
        // 커지므로 띠도 같이 키운다 — 안 그러면 아래 줄이 잘린다.
        // 돋보기 자체(`MAG_SIZE`)는 그대로 둔다. 화면 픽셀 하나를 여덟 배로
        // 보여 주는 자리라, 배율을 곱하면 "한 픽셀"이 무엇인지 흐려진다.
        let text_h = theme::px(34.0) as i32;
        let box_w = MAG_SIZE;
        let box_h = MAG_SIZE + text_h;
        let mut bx = local.0 + gap;
        let mut by = local.1 + gap;
        if bx + box_w + 4 > self.canvas.width() as i32 {
            bx = local.0 - gap - box_w;
        }
        if by + box_h + 4 > self.canvas.height() as i32 {
            by = local.1 - gap - box_h;
        }
        bx = bx.max(4);
        by = by.max(4);

        // 확대한 픽셀
        {
            let pm = &mut self.canvas;
            for row in 0..MAG_CELLS {
                for col in 0..MAG_CELLS {
                    let sx = cx - self.screen.left + col - half;
                    let sy = cy - self.screen.top + row - half;
                    let (r, g, b) = if sx >= 0
                        && sy >= 0
                        && sx < self.frozen.width as i32
                        && sy < self.frozen.height as i32
                    {
                        self.frozen.pixel(sx as u32, sy as u32)
                    } else {
                        (0x20, 0x20, 0x20)
                    };
                    let px = PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
                    for dy in 0..MAG_ZOOM {
                        for dx in 0..MAG_ZOOM {
                            let x = bx + col * MAG_ZOOM + dx;
                            let y = by + row * MAG_ZOOM + dy;
                            if x >= 0 && y >= 0 && x < pm.width() as i32 && y < pm.height() as i32 {
                                let i = (y as usize) * (pm.width() as usize) + (x as usize);
                                pm.pixels_mut()[i] = px;
                            }
                        }
                    }
                }
            }
        }

        let bxf = bx as f32;
        let byf = by as f32;
        // 가운데 칸 표시 — 지금 집고 있는 픽셀이 어느 것인지.
        let center = w::rect(
            bxf + (half * MAG_ZOOM) as f32,
            byf + (half * MAG_ZOOM) as f32,
            MAG_ZOOM as f32,
            MAG_ZOOM as f32,
        );
        w::stroke_rect(&mut self.canvas, center, theme::rgb(0xFF, 0x3B, 0x30), 1.5);
        w::stroke_rect(
            &mut self.canvas,
            w::rect(bxf - 1.0, byf - 1.0, MAG_SIZE as f32 + 2.0, MAG_SIZE as f32 + 2.0),
            theme::rgba(0xFF, 0xFF, 0xFF, 0xAA),
            1.0,
        );

        // 좌표 + 색
        let (r, g, b) = if cx - self.screen.left >= 0 && cy - self.screen.top >= 0 {
            self.frozen.pixel((cx - self.screen.left) as u32, (cy - self.screen.top) as u32)
        } else {
            (0, 0, 0)
        };
        let info_rect = w::rect(bxf - 1.0, byf + MAG_SIZE as f32 + 1.0, MAG_SIZE as f32 + 2.0, text_h as f32);
        w::fill_rect(&mut self.canvas, info_rect, theme::rgba(0x12, 0x14, 0x17, 0xE6));
        let s = theme::font_size_small();
        self.fonts.draw_top_left(
            &mut self.canvas, &format!("{cx}, {cy}"),
            bxf + theme::px(5.0), byf + MAG_SIZE as f32 + theme::px(3.0), s, false, theme::text_dim(),
        );
        // 색 견본 한 칸을 글자 옆에 붙인다. 숫자만으로는 감이 안 온다.
        let sw = w::rect(bxf + theme::px(5.0), byf + MAG_SIZE as f32 + theme::px(19.0), theme::px(10.0), theme::px(10.0));
        w::fill_rect(&mut self.canvas, sw, theme::rgb(r, g, b));
        w::stroke_rect(&mut self.canvas, sw, theme::rgba(0xFF, 0xFF, 0xFF, 0x66), 1.0);
        self.fonts.draw_top_left(
            &mut self.canvas, &format!("#{r:02X}{g:02X}{b:02X}"),
            bxf + theme::px(20.0), byf + MAG_SIZE as f32 + theme::px(17.0), s, false, theme::text(),
        );
    }

    /// 처음 뜰 때 한 번 보여 주는 조작 안내.
    fn draw_hint(&mut self, scale: f32) {
        let lines = [
            "드래그로 영역을 고릅니다 · 창 위에서 그냥 클릭하면 그 창 전체",
            "방향키 1px (Shift 10px) · Enter 확정 · A 전체 화면 · M 돋보기 · 오른쪽 버튼 해제 · Esc 취소",
        ];
        let size = theme::font_size();
        let small = theme::font_size_small();
        let pad = 14.0 * scale;
        let w0 = self.fonts.measure(lines[0], size, true);
        let w1 = self.fonts.measure(lines[1], small, false);
        let bw = w0.max(w1) + pad * 2.0;
        let bh = 56.0 * scale;

        // 커서가 있는 모니터 가운데 위쪽에 둔다. 모니터를 여러 대 쓸 때
        // 엉뚱한 화면에 안내가 뜨면 보이지도 않는다.
        let m = qc_capture::monitor::monitor_at(&self.monitors, self.cursor.0, self.cursor.1)
            .map(|m| m.rect)
            .unwrap_or(self.screen);
        let local = self.to_local(m);
        let bx = local.left as f32 + (local.width() as f32 - bw) / 2.0;
        let by = local.top as f32 + 52.0 * scale;

        let r = w::rect(bx, by, bw, bh);
        w::drop_shadow(&mut self.canvas, r, theme::px(8.0), theme::px(8.0));
        w::fill_rounded(&mut self.canvas, r, theme::px(8.0), theme::rgba(0x1A, 0x1C, 0x20, 0xF0));
        w::stroke_rounded(&mut self.canvas, r, theme::px(8.0), theme::border_strong(), 1.0);
        self.fonts.draw_top_left(
            &mut self.canvas, lines[0],
            bx + pad, by + 10.0 * scale, size, true, theme::text(),
        );
        self.fonts.draw_top_left(
            &mut self.canvas, lines[1],
            bx + pad, by + 31.0 * scale, small, false, theme::text_dim(),
        );
    }
}

/// 원본을 어둡게 깐 사본. 매 프레임 여기서 출발한다.
fn make_dim(bright: &Pixmap) -> Pixmap {
    let mut dim = bright.clone();
    let f = 1.0 - theme::OVERLAY_DIM;
    // 256 분모로 정수 곱셈만 쓴다. 2백만 픽셀이라 부동소수점으로 돌리면
    // 오버레이가 뜨는 시간에 그대로 얹힌다.
    let mul = (f * 256.0) as u32;
    for px in dim.pixels_mut() {
        let r = ((px.red() as u32 * mul) >> 8) as u8;
        let g = ((px.green() as u32 * mul) >> 8) as u8;
        let b = ((px.blue() as u32 * mul) >> 8) as u8;
        *px = PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
    }
    dim
}


