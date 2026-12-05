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

use qc_core::app::hotkey::keysym;
use qc_core::image::{CpuImage, Rect};
use qc_ui::x11::SharedX11;
use qc_capture::{window_detector, WindowInfo};
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use qc_ui::x11::{window as winmod, Keyboard, Surface, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
use qc_core::{qc_debug, qc_info, qc_warn};
use tiny_skia::{Pixmap, PremultipliedColorU8};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, CursorEnum, EventMask, GrabMode};
use x11rb::protocol::Event;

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

// match 패턴 안에서는 `b'a' as u32` 같은 변환을 쓸 수 없어 값을 적어 둔다.
const KEY_A_LOWER: u32 = 0x61;
const KEY_A_UPPER: u32 = 0x41;
const KEY_M_LOWER: u32 = 0x6D;
const KEY_M_UPPER: u32 = 0x4D;
/// 숫자판 Enter.
const KEY_KP_ENTER: u32 = 0xFF8D;

pub struct Overlay {
    x11: SharedX11,
    fonts: SharedFonts,
    keyboard: Keyboard,
    window: u32,
    surface: Surface,
    /// 얼린 화면 (원본).
    frozen: CpuImage,
    /// 원본을 그대로 옮겨 담은 것. 선택 영역을 되살릴 때 여기서 복사한다.
    bright: Pixmap,
    /// 어둡게 깐 바탕. 매 프레임 여기서 출발한다.
    dim: Pixmap,
    screen: Rect,

    show_magnifier: bool,
    windows: Vec<WindowInfo>,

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
        x11: SharedX11,
        fonts: SharedFonts,
        frozen: CpuImage,
        screen: Rect,
        show_magnifier: bool,
        exclude: &[u32],
    ) -> OverlayResult {
        let mut overlay = match Overlay::new(x11, fonts, frozen, screen, show_magnifier, exclude) {
            Ok(o) => o,
            Err(e) => {
                qc_warn!("오버레이를 띄우지 못했습니다: {e}");
                return OverlayResult::Cancelled;
            }
        };
        let result = overlay.event_loop();
        overlay.teardown();
        result
    }

    fn new(
        x11: SharedX11,
        fonts: SharedFonts,
        frozen: CpuImage,
        screen: Rect,
        show_magnifier: bool,
        exclude: &[u32],
    ) -> Result<Overlay, String> {
        let bright = pixels::image_to_pixmap(&frozen).ok_or("얼린 화면을 옮기지 못했습니다")?;
        let dim = make_dim(&bright);

        let window = winmod::create(
            &x11,
            WindowOptions::new(WindowKind::Overlay, screen, "quriCapture 영역 선택"),
        )?;
        // 십자 커서. 선택 중이라는 것이 모양으로도 보여야 한다.
        set_crosshair(&x11, window);
        winmod::map(&x11, window);

        // 창 관리자를 거치지 않으므로 입력을 직접 잡는다. 못 잡으면 키가
        // 다른 창으로 가 버려서 Esc도 안 먹는다 — 그 상태로 두느니 접는다.
        grab_input(&x11, window)?;
        winmod::focus(&x11, window);

        let surface = Surface::new(
            x11.clone(),
            window,
            screen.width() as u32,
            screen.height() as u32,
        )?;

        let windows: Vec<WindowInfo> = {
            let mut ex = exclude.to_vec();
            ex.push(window);
            window_detector::visible_windows(&x11, &ex)
        };
        qc_debug!("오버레이 시작 — 집을 수 있는 창 {}개", windows.len());

        let cursor = qc_ui::x11::pointer_position(&x11);
        let keyboard = Keyboard::new(x11.clone());
        Ok(Overlay {
            x11,
            fonts,
            keyboard,
            window,
            surface,
            frozen,
            bright,
            dim,
            screen,
            show_magnifier,
            windows,
            anchor: None,
            cursor,
            selection: None,
            hover: None,
            show_hint: true,
        })
    }

    fn teardown(&mut self) {
        let _ = self.x11.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        let _ = self.x11.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        winmod::destroy(&self.x11, self.window);
        let _ = self.x11.conn.flush();
    }

    fn event_loop(&mut self) -> OverlayResult {
        self.update_hover();
        self.redraw();

        loop {
            let Ok(event) = self.x11.conn.wait_for_event() else {
                return OverlayResult::Cancelled;
            };
            match event {
                Event::Expose(_) => self.redraw(),

                Event::KeyPress(e) => {
                    let state = u16::from(e.state);
                    let sym = self.keyboard.keysym(e.detail, state);
                    match self.on_key(sym, state) {
                        Some(r) => return r,
                        None => self.redraw(),
                    }
                }

                Event::ButtonPress(e) => match e.detail {
                    1 => {
                        self.anchor = Some((e.root_x as i32, e.root_y as i32));
                        self.cursor = (e.root_x as i32, e.root_y as i32);
                        self.show_hint = false;
                        self.selection = Some(Rect::from_points(
                            self.cursor.0, self.cursor.1, self.cursor.0, self.cursor.1,
                        ));
                        self.redraw();
                    }
                    3 => {
                        // 오른쪽 버튼은 선택 해제. 선택이 없으면 취소다 —
                        // 두 번 누르면 빠져나올 수 있게 한다.
                        if self.selection.is_some() {
                            self.selection = None;
                            self.anchor = None;
                            self.show_hint = true;
                            self.update_hover();
                            self.redraw();
                        } else {
                            return OverlayResult::Cancelled;
                        }
                    }
                    _ => {}
                },

                Event::ButtonRelease(e) if e.detail == 1 => {
                    let up = (e.root_x as i32, e.root_y as i32);
                    let Some(down) = self.anchor.take() else { continue };
                    let moved = (up.0 - down.0).abs() > CLICK_SLOP || (up.1 - down.1).abs() > CLICK_SLOP;

                    if moved {
                        // 끌었다 → 그 영역으로 확정.
                        let r = Rect::from_points(down.0, down.1, up.0, up.1);
                        if !r.is_empty() {
                            return OverlayResult::Region(r);
                        }
                        self.selection = None;
                        self.redraw();
                    } else {
                        // 끌지 않고 클릭 → 커서 아래 창을 통째로.
                        self.cursor = up;
                        self.update_hover();
                        if let Some(i) = self.hover {
                            return OverlayResult::Window(self.windows[i].window);
                        }
                        self.selection = None;
                        self.redraw();
                    }
                }

                Event::MotionNotify(e) => {
                    // 이동 이벤트를 모아 마지막 것만 쓴다. 안 그러면 쌓인
                    // 만큼 커서보다 늦게 따라온다.
                    let mut last = (e.root_x as i32, e.root_y as i32);
                    while let Ok(Some(Event::MotionNotify(m))) = self.x11.conn.poll_for_event() {
                        last = (m.root_x as i32, m.root_y as i32);
                    }
                    self.cursor = last;
                    if let Some(a) = self.anchor {
                        self.selection = Some(Rect::from_points(a.0, a.1, last.0, last.1));
                    } else {
                        self.update_hover();
                    }
                    self.redraw();
                }

                // 다른 프로그램이 입력을 가로채 갔다. 그 상태로 남아 있으면
                // 화면을 덮은 채 아무 키도 안 먹는 창이 된다.
                Event::FocusOut(e)
                    if e.mode == x11rb::protocol::xproto::NotifyMode::WHILE_GRABBED =>
                {
                    qc_info!("다른 프로그램이 입력을 가져가 선택을 취소합니다");
                    return OverlayResult::Cancelled;
                }

                _ => {}
            }
        }
    }

    fn on_key(&mut self, sym: u32, state: u16) -> Option<OverlayResult> {
        let shift = state & u16::from(x11rb::protocol::xproto::KeyButMask::SHIFT) != 0;
        let step = if shift { 10 } else { 1 };

        match sym {
            keysym::ESCAPE => return Some(OverlayResult::Cancelled),

            keysym::RETURN | KEY_KP_ENTER => {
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
            KEY_A_LOWER | KEY_A_UPPER => {
                return Some(OverlayResult::Region(self.screen));
            }

            keysym::LEFT | keysym::RIGHT | keysym::UP | keysym::DOWN => {
                let (dx, dy) = match sym {
                    keysym::LEFT => (-step, 0),
                    keysym::RIGHT => (step, 0),
                    keysym::UP => (0, -step),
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
                        let _ = self.x11.conn.warp_pointer(
                            x11rb::NONE, self.x11.root, 0, 0, 0, 0,
                            self.cursor.0 as i16, self.cursor.1 as i16,
                        );
                        self.update_hover();
                    }
                }
            }

            // 돋보기 켜고 끄기
            KEY_M_LOWER | KEY_M_UPPER => self.show_magnifier = !self.show_magnifier,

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

    fn redraw(&mut self) {
        // 1. 어두운 바탕을 통째로 깐다.
        self.surface.pixmap.data_mut().copy_from_slice(self.dim.data());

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

        let scale = 1.0f32;
        let (sel_exists, is_window_hint) = (self.selection.is_some(), self.anchor.is_none() && self.hover.is_some());

        if let Some(r) = highlight {
            let local = self.to_local(r);
            let color = if is_window_hint && !sel_exists {
                theme::window_hint_border()
            } else {
                theme::selection_border()
            };
            w::stroke_rect(
                &mut self.surface.pixmap,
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
            w::fill_rect(&mut self.surface.pixmap, w::rect(0.0, c.1 as f32, self.screen.width() as f32, 1.0), g);
            w::fill_rect(&mut self.surface.pixmap, w::rect(c.0 as f32, 0.0, 1.0, self.screen.height() as f32), g);
        }

        // 4. 돋보기
        if self.show_magnifier {
            self.draw_magnifier();
        }

        // 5. 처음 한 번 안내문
        if self.show_hint {
            self.draw_hint(scale);
        }

        self.surface.present_all();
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
        let local = self.to_local(r).intersect(&self.surface.bounds());
        if local.is_empty() {
            return;
        }
        let w = self.surface.width() as usize;
        let src = self.bright.pixels();
        let dst = self.surface.pixmap.pixels_mut();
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
        let s = 6.0;
        let pts = [
            (local.left as f32, local.top as f32),
            (local.right as f32, local.top as f32),
            (local.left as f32, local.bottom as f32),
            (local.right as f32, local.bottom as f32),
        ];
        for (x, y) in pts {
            w::fill_rect(
                &mut self.surface.pixmap,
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
        let size = theme::FONT_SIZE;
        let pad = 6.0;
        let tw = self.fonts.measure(&text, size, false);
        let m = self.fonts.metrics(size, false);
        let bw = tw + pad * 2.0;
        let bh = m.ascent + m.descent + pad;

        let mut bx = local.left as f32;
        let mut by = local.top as f32 - bh - 6.0;
        if by < 2.0 {
            by = local.top as f32 + 6.0;
        }
        if bx + bw > self.surface.width() as f32 {
            bx = self.surface.width() as f32 - bw - 2.0;
        }
        bx = bx.max(2.0);

        let r = w::rect(bx, by, bw, bh);
        w::fill_rounded(&mut self.surface.pixmap, r, 4.0, theme::rgba(0x12, 0x14, 0x17, 0xDC));
        w::stroke_rounded(&mut self.surface.pixmap, r, 4.0, theme::with_alpha(accent, 0.6), 1.0);
        self.fonts.draw(
            &mut self.surface.pixmap, &text,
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
        let gap = 22;
        let text_h = 34;
        let box_w = MAG_SIZE;
        let box_h = MAG_SIZE + text_h;
        let mut bx = local.0 + gap;
        let mut by = local.1 + gap;
        if bx + box_w + 4 > self.surface.width() as i32 {
            bx = local.0 - gap - box_w;
        }
        if by + box_h + 4 > self.surface.height() as i32 {
            by = local.1 - gap - box_h;
        }
        bx = bx.max(4);
        by = by.max(4);

        // 확대한 픽셀
        {
            let pm = &mut self.surface.pixmap;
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
        w::stroke_rect(&mut self.surface.pixmap, center, theme::rgb(0xFF, 0x3B, 0x30), 1.5);
        w::stroke_rect(
            &mut self.surface.pixmap,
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
        w::fill_rect(&mut self.surface.pixmap, info_rect, theme::rgba(0x12, 0x14, 0x17, 0xE6));
        let s = theme::FONT_SIZE_SMALL;
        self.fonts.draw_top_left(
            &mut self.surface.pixmap, &format!("{cx}, {cy}"),
            bxf + 5.0, byf + MAG_SIZE as f32 + 3.0, s, false, theme::text_dim(),
        );
        // 색 견본 한 칸을 글자 옆에 붙인다. 숫자만으로는 감이 안 온다.
        let sw = w::rect(bxf + 5.0, byf + MAG_SIZE as f32 + 19.0, 10.0, 10.0);
        w::fill_rect(&mut self.surface.pixmap, sw, theme::rgb(r, g, b));
        w::stroke_rect(&mut self.surface.pixmap, sw, theme::rgba(0xFF, 0xFF, 0xFF, 0x66), 1.0);
        self.fonts.draw_top_left(
            &mut self.surface.pixmap, &format!("#{r:02X}{g:02X}{b:02X}"),
            bxf + 20.0, byf + MAG_SIZE as f32 + 17.0, s, false, theme::text(),
        );
    }

    /// 처음 뜰 때 한 번 보여 주는 조작 안내.
    fn draw_hint(&mut self, scale: f32) {
        let lines = [
            "드래그로 영역을 고릅니다 · 창 위에서 그냥 클릭하면 그 창 전체",
            "방향키 1px (Shift 10px) · Enter 확정 · A 전체 화면 · M 돋보기 · 오른쪽 버튼 해제 · Esc 취소",
        ];
        let size = theme::FONT_SIZE;
        let small = theme::FONT_SIZE_SMALL;
        let pad = 14.0 * scale;
        let w0 = self.fonts.measure(lines[0], size, true);
        let w1 = self.fonts.measure(lines[1], small, false);
        let bw = w0.max(w1) + pad * 2.0;
        let bh = 56.0 * scale;

        // 커서가 있는 모니터 가운데 위쪽에 둔다. 모니터를 여러 대 쓸 때
        // 엉뚱한 화면에 안내가 뜨면 보이지도 않는다.
        let mons = qc_capture::monitor::enumerate(&self.x11);
        let m = qc_capture::monitor::monitor_at(&mons, self.cursor.0, self.cursor.1)
            .map(|m| m.rect)
            .unwrap_or(self.screen);
        let local = self.to_local(m);
        let bx = local.left as f32 + (local.width() as f32 - bw) / 2.0;
        let by = local.top as f32 + 52.0 * scale;

        let r = w::rect(bx, by, bw, bh);
        w::drop_shadow(&mut self.surface.pixmap, r, 8.0, 8.0);
        w::fill_rounded(&mut self.surface.pixmap, r, 8.0, theme::rgba(0x1A, 0x1C, 0x20, 0xF0));
        w::stroke_rounded(&mut self.surface.pixmap, r, 8.0, theme::border_strong(), 1.0);
        self.fonts.draw_top_left(
            &mut self.surface.pixmap, lines[0],
            bx + pad, by + 10.0 * scale, size, true, theme::text(),
        );
        self.fonts.draw_top_left(
            &mut self.surface.pixmap, lines[1],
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

fn set_crosshair(x11: &SharedX11, window: u32) {
    // 글꼴 커서 중 십자(XC_crosshair = 34). 커서 테마를 읽어 오는 것보다
    // 이쪽이 어느 환경에서나 똑같이 나온다.
    let Ok(font) = x11.conn.generate_id() else { return };
    let Ok(cursor) = x11.conn.generate_id() else { return };
    if x11.conn.open_font(font, b"cursor").is_err() {
        return;
    }
    let _ = x11.conn.create_glyph_cursor(cursor, font, font, 34, 35, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF);
    let _ = x11.conn.change_window_attributes(
        window,
        &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().cursor(cursor),
    );
    let _ = x11.conn.close_font(font);
    let _ = CursorEnum::NONE;
}

fn grab_input(x11: &SharedX11, window: u32) -> Result<(), String> {
    let kb = x11
        .conn
        .grab_keyboard(true, window, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
        .map_err(|e| format!("키보드를 잡지 못했습니다: {e}"))?
        .reply()
        .map_err(|e| format!("키보드를 잡지 못했습니다: {e}"))?;
    if kb.status != x11rb::protocol::xproto::GrabStatus::SUCCESS {
        return Err(format!("키보드를 잡지 못했습니다 ({:?}) — 다른 프로그램이 쥐고 있습니다", kb.status));
    }

    let ptr = x11
        .conn
        .grab_pointer(
            true,
            window,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            x11rb::CURRENT_TIME,
        )
        .map_err(|e| format!("포인터를 잡지 못했습니다: {e}"))?
        .reply()
        .map_err(|e| format!("포인터를 잡지 못했습니다: {e}"))?;
    if ptr.status != x11rb::protocol::xproto::GrabStatus::SUCCESS {
        let _ = x11.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        return Err(format!("포인터를 잡지 못했습니다 ({:?})", ptr.status));
    }
    Ok(())
}
