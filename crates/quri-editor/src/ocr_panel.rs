//! 텍스트 추출(OCR) 결과 패널.
//!
//! 편집 창 오른쪽에 붙는 비모달 패널이다. 별도 팝업으로 띄워 입력을
//! 가로채지 않으므로, 추출된 글자를 보면서 원본 캡처 영역과 바로 대조하거나
//! 다른 영역을 연속으로 끌어 다시 추출할 수 있다.
//!
//! 지원하는 조작:
//! - 긴 줄 자동 줄바꿈(한글·영문 혼합) 및 마우스 휠·스크롤바 세로 스크롤
//! - 마우스 끌기로 일부 선택, 두 번 클릭으로 줄 선택, `Ctrl+A` 전체 선택
//! - `Ctrl+C` 또는 「복사」 단추로 클립보드에 복사
//! - `Esc` 또는 「닫기」 단추로 패널 닫기

use qc_core::image::Rect;
use qc_core::render::{theme, widgets as w, FontSet, SharedFonts};
use tiny_skia::{Pixmap, PixmapPaint, Rect as SkRect, Transform};

/// 패널의 현재 상태.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcrState {
    /// 작업 스레드에서 OCR 을 돌리는 중.
    Loading,
    /// 추출 완료. 빈 문자열이면 선택한 영역에 글자가 없었다는 뜻이다.
    Ready(String),
    /// OCR 엔진을 실행하지 못함(도구 미설치 등). 안내 문구도 복사할 수 있다.
    Error(String),
}

/// 패널 조작이 편집 창에 요청하는 일.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelAction {
    None,
    CopyText(String),
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PanelHit {
    CloseX,
    TextArea,
    Scrollbar,
    CopyBtn,
    CloseBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WrappedLine {
    /// `display_text` 안에서의 시작 바이트 위치 (UTF-8 경계).
    byte_start: usize,
    /// `display_text` 안에서의 끝 바이트 위치 (`\n` 제외).
    byte_end: usize,
}

pub struct OcrPanel {
    /// 지금 패널이 기다리거나 보여 주고 있는 OCR 요청 번호.
    /// 사용자가 새 영역을 끌면 번호가 올라가므로 늦게 도착한 이전 결과를 버린다.
    pub request_id: u64,
    /// 어느 탭의 어느 영역(이미지 좌표)을 뽑았는지. 캔버스에 테두리를 남겨 대조한다.
    pub source_region: Option<(usize, Rect)>,
    pub state: OcrState,
    pub focused: bool,

    /// 선택 범위(바이트 오프셋). `anchor` 는 누른 자리, `cursor` 는 끝 자리.
    sel_anchor: Option<usize>,
    sel_cursor: Option<usize>,
    selecting: bool,
    last_click: Option<(std::time::Instant, f32, f32)>,

    /// 세로 스크롤(px).
    scroll_y: f32,
    sb_drag: Option<f32>,

    /// 마지막으로 그린 배치. 히트테스트·선택 계산이 같은 사각형을 본다.
    bounds: SkRect,
    close_x_rect: SkRect,
    text_box_rect: SkRect,
    text_inner_rect: SkRect,
    sb_rect: Option<SkRect>,
    copy_btn_rect: SkRect,
    close_btn_rect: SkRect,

    /// 마지막 줄바꿈 캐시.
    lines: Vec<WrappedLine>,
    line_height: f32,
    content_height: f32,

    hover: Option<PanelHit>,
    pressed: Option<PanelHit>,
    /// 복사 직후 패널 안에 짧게 보여 줄 안내.
    notice: String,
}

impl OcrPanel {
    pub fn loading(request_id: u64, tab_index: usize, region: Rect) -> Self {
        let z = w::rect(0.0, 0.0, 1.0, 1.0);
        OcrPanel {
            request_id,
            source_region: Some((tab_index, region)),
            state: OcrState::Loading,
            focused: true,
            sel_anchor: None,
            sel_cursor: None,
            selecting: false,
            last_click: None,
            scroll_y: 0.0,
            sb_drag: None,
            bounds: z,
            close_x_rect: z,
            text_box_rect: z,
            text_inner_rect: z,
            sb_rect: None,
            copy_btn_rect: z,
            close_btn_rect: z,
            lines: Vec::new(),
            line_height: theme::px(20.0),
            content_height: 0.0,
            hover: None,
            pressed: None,
            notice: String::new(),
        }
    }

    pub fn set_loading(&mut self, request_id: u64, tab_index: usize, region: Rect) {
        self.request_id = request_id;
        self.source_region = Some((tab_index, region));
        self.state = OcrState::Loading;
        self.focused = true;
        self.clear_selection();
        self.scroll_y = 0.0;
        self.sb_drag = None;
        self.notice.clear();
    }

    pub fn set_result(&mut self, result: Result<String, String>) {
        self.state = match result {
            Ok(text) => OcrState::Ready(text),
            Err(err) => OcrState::Error(err),
        };
        self.focused = true;
        self.clear_selection();
        self.scroll_y = 0.0;
        self.sb_drag = None;
        self.notice.clear();
    }

    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = msg.into();
    }

    pub fn is_dragging(&self) -> bool {
        self.selecting || self.sb_drag.is_some() || self.pressed.is_some()
    }

    /// 선택·복사 대상 텍스트. 추출 중이거나 빈 결과면 `None`.
    pub fn copyable_text(&self) -> Option<&str> {
        match &self.state {
            OcrState::Ready(s) if !s.is_empty() => Some(s.as_str()),
            OcrState::Error(s) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let text = self.copyable_text()?;
        let (a, b) = (self.sel_anchor?, self.sel_cursor?);
        let lo = a.min(b).min(text.len());
        let hi = a.max(b).min(text.len());
        (lo < hi).then_some((lo, hi))
    }

    /// 지금 복사할 텍스트 — 일부 선택이 있으면 그 부분만, 없으면 전체.
    pub fn text_to_copy(&self) -> Option<String> {
        let text = self.copyable_text()?;
        match self.selection_range() {
            Some((lo, hi)) => Some(text[lo..hi].to_string()),
            None => Some(text.to_string()),
        }
    }

    pub fn select_all(&mut self) {
        if let Some(text) = self.copyable_text() {
            let len = text.len();
            self.sel_anchor = Some(0);
            self.sel_cursor = Some(len);
        }
    }

    pub fn clear_selection(&mut self) {
        self.sel_anchor = None;
        self.sel_cursor = None;
        self.selecting = false;
    }

    pub fn scroll_by(&mut self, delta_px: f32) {
        let max_scroll = (self.content_height - self.text_inner_rect.height()).max(0.0);
        self.scroll_y = (self.scroll_y + delta_px).clamp(0.0, max_scroll);
    }

    // -----------------------------------------------------------------------
    // 입력 처리
    // -----------------------------------------------------------------------

    pub fn on_mouse_down(&mut self, fonts: &FontSet, x: f32, y: f32) -> PanelAction {
        self.focused = true;
        let hit = self.hit(x, y);
        self.pressed = hit;

        match hit {
            Some(PanelHit::Scrollbar) => {
                if let Some(sb) = self.sb_rect {
                    let (off, len) = sb_thumb(sb.height(), self.content_height, self.text_inner_rect.height(), self.scroll_y);
                    let local = y - sb.top();
                    let grab = if local >= off && local < off + len {
                        local - off
                    } else {
                        len / 2.0
                    };
                    self.sb_drag = Some(grab);
                    self.drag_scrollbar(y);
                }
            }
            Some(PanelHit::TextArea) => {
                if let Some(text) = self.copyable_text().map(|s| s.to_string()) {
                    let now = std::time::Instant::now();
                    let double = self.last_click.is_some_and(|(t, lx, ly)| {
                        now.duration_since(t) < qc_ui::DOUBLE_CLICK
                            && (lx - x).abs() < 6.0
                            && (ly - y).abs() < 6.0
                    });
                    if double {
                        self.last_click = None;
                        self.select_line_at(&text, y);
                        self.selecting = false;
                    } else {
                        self.last_click = Some((now, x, y));
                        let pos = self.byte_offset_at(fonts, &text, x, y);
                        self.sel_anchor = Some(pos);
                        self.sel_cursor = Some(pos);
                        self.selecting = true;
                    }
                }
            }
            _ => {}
        }
        PanelAction::None
    }

    pub fn on_mouse_move(&mut self, fonts: &FontSet, x: f32, y: f32) -> bool {
        if self.sb_drag.is_some() {
            self.drag_scrollbar(y);
            return true;
        }
        if self.selecting {
            if let Some(text) = self.copyable_text().map(|s| s.to_string()) {
                let pos = self.byte_offset_at(fonts, &text, x, y);
                if self.sel_cursor != Some(pos) {
                    self.sel_cursor = Some(pos);
                    return true;
                }
            }
            return false;
        }
        let h = self.hit(x, y);
        if h != self.hover {
            self.hover = h;
            return true;
        }
        false
    }

    pub fn on_mouse_up(&mut self, x: f32, y: f32) -> PanelAction {
        self.selecting = false;
        self.sb_drag = None;
        let Some(pressed) = self.pressed.take() else {
            return PanelAction::None;
        };
        let up = self.hit(x, y);
        if up != Some(pressed) {
            return PanelAction::None;
        }
        match pressed {
            PanelHit::CloseX | PanelHit::CloseBtn => PanelAction::Close,
            PanelHit::CopyBtn => match self.text_to_copy() {
                Some(t) => PanelAction::CopyText(t),
                None => PanelAction::None,
            },
            _ => PanelAction::None,
        }
    }

    pub fn on_wheel(&mut self, delta: i32) {
        let step = self.line_height.max(theme::px(18.0)) * 2.5;
        self.scroll_by(-(delta as f32) * step);
    }

    fn hit(&self, x: f32, y: f32) -> Option<PanelHit> {
        if w::hit(self.close_x_rect, x, y) {
            return Some(PanelHit::CloseX);
        }
        if let Some(sb) = self.sb_rect {
            let wide = w::rect(sb.left() - theme::px(6.0), sb.top(), sb.width() + theme::px(8.0), sb.height());
            if w::hit(wide, x, y) {
                return Some(PanelHit::Scrollbar);
            }
        }
        if w::hit(self.copy_btn_rect, x, y) {
            return Some(PanelHit::CopyBtn);
        }
        if w::hit(self.close_btn_rect, x, y) {
            return Some(PanelHit::CloseBtn);
        }
        if w::hit(self.text_box_rect, x, y) {
            return Some(PanelHit::TextArea);
        }
        None
    }

    fn drag_scrollbar(&mut self, y: f32) {
        let Some(grab) = self.sb_drag else { return };
        let Some(sb) = self.sb_rect else { return };
        let view_h = self.text_inner_rect.height();
        let (_, len) = sb_thumb(sb.height(), self.content_height, view_h, 0.0);
        let room = (sb.height() - len).max(1.0);
        let t = ((y - grab - sb.top()) / room).clamp(0.0, 1.0);
        self.scroll_y = t * (self.content_height - view_h).max(0.0);
    }

    fn select_line_at(&mut self, text: &str, y: f32) {
        if self.lines.is_empty() {
            return;
        }
        let row = ((y - self.text_inner_rect.top() + self.scroll_y) / self.line_height)
            .floor()
            .clamp(0.0, (self.lines.len() - 1) as f32) as usize;
        let line = self.lines[row];
        // 논리 줄 전체를 고른다(자동 줄바꿈으로 갈린 한 문장).
        let start = text[..line.byte_start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let end = text[line.byte_end..].find('\n').map(|i| line.byte_end + i).unwrap_or(text.len());
        self.sel_anchor = Some(start);
        self.sel_cursor = Some(end);
    }

    fn byte_offset_at(&self, fonts: &FontSet, text: &str, x: f32, y: f32) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let row = ((y - self.text_inner_rect.top() + self.scroll_y) / self.line_height)
            .floor()
            .clamp(0.0, (self.lines.len() - 1) as f32) as usize;
        let line = self.lines[row];
        let slice = &text[line.byte_start..line.byte_end];
        let target_x = (x - self.text_inner_rect.left()).max(0.0);
        let font_size = theme::font_size();

        let mut prev_w = 0.0f32;
        for (idx, ch) in slice.char_indices() {
            let next_idx = idx + ch.len_utf8();
            let w_after = fonts.measure(&slice[..next_idx], font_size, false);
            let mid = (prev_w + w_after) * 0.5;
            if target_x < mid {
                return line.byte_start + idx;
            }
            prev_w = w_after;
        }
        line.byte_end
    }

    // -----------------------------------------------------------------------
    // 그리기
    // -----------------------------------------------------------------------

    pub fn draw(&mut self, pm: &mut Pixmap, fonts: &SharedFonts, panel_rect: SkRect) {
        self.bounds = panel_rect;
        let pad = theme::px(12.0);
        let header_h = theme::px(36.0);
        let footer_h = theme::px(44.0);
        let notice_h = if self.notice.is_empty() { 0.0 } else { theme::px(20.0) };

        // 배경과 왼쪽 구분선
        w::fill_rect(pm, panel_rect, theme::bg_raised());
        w::fill_rect(
            pm,
            w::rect(panel_rect.left(), panel_rect.top(), 1.0, panel_rect.height()),
            theme::border_strong(),
        );

        // 1) 헤더
        let hx = panel_rect.left() + pad;
        let hy = panel_rect.top();
        let close_side = theme::px(24.0);
        self.close_x_rect = w::rect(
            panel_rect.right() - pad - close_side,
            hy + (header_h - close_side) / 2.0,
            close_side,
            close_side,
        );
        if self.hover == Some(PanelHit::CloseX) {
            w::fill_rect(pm, self.close_x_rect, theme::bg_hover());
        }
        let cx = self.close_x_rect.left() + close_side / 2.0;
        let cy = self.close_x_rect.top() + close_side / 2.0;
        let cs = theme::px(4.5);
        let xfg = if self.hover == Some(PanelHit::CloseX) { theme::text() } else { theme::text_dim() };
        w::line(pm, cx - cs, cy - cs, cx + cs, cy + cs, xfg, 1.5);
        w::line(pm, cx + cs, cy - cs, cx - cs, cy + cs, xfg, 1.5);

        let title = "텍스트 추출";
        let title_sz = theme::font_size();
        let tm = fonts.metrics(title_sz, true);
        let title_w = fonts.draw(
            pm,
            title,
            hx,
            hy + (header_h - (tm.ascent + tm.descent)) / 2.0 + tm.ascent,
            title_sz,
            true,
            theme::text(),
        );

        // 글자·줄 수 요약 배지
        if let OcrState::Ready(ref s) = self.state {
            if !s.is_empty() {
                let chars = s.chars().filter(|c| !c.is_whitespace()).count();
                let line_cnt = s.lines().count().max(1);
                let meta = format!("{line_cnt}줄 · {chars}자");
                let ms = theme::font_size_small();
                let mm = fonts.metrics(ms, false);
                let mx = hx + title_w + theme::px(8.0);
                let max_mw = (self.close_x_rect.left() - mx - theme::px(6.0)).max(0.0);
                if max_mw > theme::px(30.0) {
                    let shown = fonts.ellipsize(&meta, ms, false, max_mw);
                    fonts.draw(
                        pm,
                        &shown,
                        mx,
                        hy + (header_h - (mm.ascent + mm.descent)) / 2.0 + mm.ascent,
                        ms,
                        false,
                        theme::text_dim(),
                    );
                }
            }
        }
        w::separator(pm, panel_rect.left() + 1.0, panel_rect.right(), hy + header_h - 1.0);

        // 2) 본문 텍스트 상자
        let box_top = hy + header_h + pad;
        let box_bottom = (panel_rect.bottom() - footer_h - notice_h - theme::px(6.0)).max(box_top + theme::px(40.0));
        self.text_box_rect = w::rect(
            panel_rect.left() + pad,
            box_top,
            (panel_rect.width() - pad * 2.0).max(theme::px(40.0)),
            (box_bottom - box_top).max(theme::px(40.0)),
        );
        w::fill_rect(pm, self.text_box_rect, theme::bg_sunken());
        let border_col = if self.focused { theme::border_strong() } else { theme::border() };
        w::stroke_rect(pm, self.text_box_rect, border_col, 1.0);

        let inner_pad = theme::px(10.0);
        let sb_space = theme::px(10.0);
        self.text_inner_rect = w::rect(
            self.text_box_rect.left() + inner_pad,
            self.text_box_rect.top() + inner_pad,
            (self.text_box_rect.width() - inner_pad * 2.0 - sb_space).max(theme::px(20.0)),
            (self.text_box_rect.height() - inner_pad * 2.0).max(theme::px(20.0)),
        );

        let font_size = theme::font_size();
        let m = fonts.metrics(font_size, false);
        self.line_height = (m.line_height * 1.25).max(font_size * 1.4);

        match &self.state {
            OcrState::Loading => {
                self.lines.clear();
                self.content_height = 0.0;
                self.sb_rect = None;
                draw_centered_message(pm, fonts, self.text_box_rect, "텍스트를 추출하는 중…", theme::text_dim());
            }
            OcrState::Ready(text) if text.is_empty() => {
                self.lines.clear();
                self.content_height = 0.0;
                self.sb_rect = None;
                draw_centered_message(
                    pm,
                    fonts,
                    self.text_box_rect,
                    "선택한 영역에서 글자를 찾지 못했습니다.",
                    theme::text_dim(),
                );
            }
            OcrState::Ready(text) | OcrState::Error(text) => {
                let is_err = matches!(self.state, OcrState::Error(_));
                let text = text.clone();
                self.lines = wrap_text(fonts, &text, font_size, self.text_inner_rect.width());
                self.content_height = self.lines.len() as f32 * self.line_height;
                let max_scroll = (self.content_height - self.text_inner_rect.height()).max(0.0);
                self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);

                // 자름(clip)을 깔끔하게 처리하려고 텍스트 영역만 임시 픽스맵에 그려 붙인다.
                let iw = self.text_inner_rect.width().ceil().max(1.0) as u32;
                let ih = self.text_inner_rect.height().ceil().max(1.0) as u32;
                if let Some(mut sub) = Pixmap::new(iw, ih) {
                    let sel = self.selection_range();
                    let fg = if is_err { theme::warn() } else { theme::text() };
                    let sel_bg = theme::with_alpha(theme::accent(), 0.48);

                    for (idx, line) in self.lines.iter().enumerate() {
                        let ly = idx as f32 * self.line_height - self.scroll_y;
                        if ly + self.line_height < 0.0 {
                            continue;
                        }
                        if ly > ih as f32 {
                            break;
                        }

                        if let Some((slo, shi)) = sel {
                            let hlo = slo.max(line.byte_start);
                            let hhi = shi.min(line.byte_end);
                            let covers_newline = shi > line.byte_end && slo <= line.byte_end;
                            if hlo < hhi || (covers_newline && line.byte_start == line.byte_end && slo <= line.byte_start) {
                                let x0 = fonts.measure(&text[line.byte_start..hlo], font_size, false);
                                let mut x1 = fonts.measure(&text[line.byte_start..hhi], font_size, false);
                                if covers_newline {
                                    x1 += theme::px(6.0);
                                }
                                if x1 > x0 {
                                    w::fill_rect(
                                        &mut sub,
                                        w::rect(x0, ly, (x1 - x0).min(iw as f32 - x0), self.line_height),
                                        sel_bg,
                                    );
                                }
                            }
                        }

                        let slice = &text[line.byte_start..line.byte_end];
                        if !slice.is_empty() {
                            let base_y = ly + (self.line_height - (m.ascent + m.descent)) / 2.0 + m.ascent;
                            fonts.draw(&mut sub, slice, 0.0, base_y, font_size, false, fg);
                        }
                    }

                    pm.draw_pixmap(
                        self.text_inner_rect.left().round() as i32,
                        self.text_inner_rect.top().round() as i32,
                        sub.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                }

                // 세로 스크롤바
                if max_scroll > 0.5 {
                    let sb_w = theme::px(5.0);
                    let sb_pad = theme::px(4.0);
                    let sb = w::rect(
                        self.text_box_rect.right() - sb_w - sb_pad,
                        self.text_box_rect.top() + sb_pad,
                        sb_w,
                        (self.text_box_rect.height() - sb_pad * 2.0).max(1.0),
                    );
                    w::fill_rect(pm, sb, theme::with_alpha(theme::bg_raised(), 0.7));
                    let (off, len) = sb_thumb(sb.height(), self.content_height, self.text_inner_rect.height(), self.scroll_y);
                    let thumb_col = if self.sb_drag.is_some() || self.hover == Some(PanelHit::Scrollbar) {
                        theme::text_dim()
                    } else {
                        theme::border_strong()
                    };
                    w::fill_rect(pm, w::rect(sb.left(), sb.top() + off, sb.width(), len), thumb_col);
                    self.sb_rect = Some(sb);
                } else {
                    self.sb_rect = None;
                }
            }
        }

        // 3) 짧은 안내 문구(복사 완료 등)
        if !self.notice.is_empty() {
            let ny = box_bottom + theme::px(4.0);
            let ns = theme::font_size_small();
            let shown = fonts.ellipsize(&self.notice, ns, false, panel_rect.width() - pad * 2.0);
            fonts.draw_top_left(pm, &shown, panel_rect.left() + pad, ny, ns, false, theme::ok());
        }

        // 4) 하단 버튼 (복사 · 닫기)
        let btn_h = theme::px(28.0);
        let btn_y = panel_rect.bottom() - footer_h + (footer_h - btn_h) / 2.0;
        let gap = theme::px(8.0);
        let close_w = theme::px(64.0);
        let copy_w = theme::px(92.0);

        self.close_btn_rect = w::rect(panel_rect.right() - pad - close_w, btn_y, close_w, btn_h);
        self.copy_btn_rect = w::rect(self.close_btn_rect.left() - gap - copy_w, btn_y, copy_w, btn_h);

        let can_copy = self.copyable_text().is_some();
        let copy_label = if self.has_selection() { "선택 복사" } else { "전체 복사" };
        let copy_state = w::State::from(
            self.hover == Some(PanelHit::CopyBtn),
            self.pressed == Some(PanelHit::CopyBtn),
            can_copy,
        );
        w::button(
            pm,
            fonts,
            self.copy_btn_rect,
            copy_label,
            copy_state,
            &w::ButtonStyle { accent: true, ..Default::default() },
        );

        let close_state = w::State::from(
            self.hover == Some(PanelHit::CloseBtn),
            self.pressed == Some(PanelHit::CloseBtn),
            true,
        );
        w::button(
            pm,
            fonts,
            self.close_btn_rect,
            "닫기",
            close_state,
            &w::ButtonStyle::default(),
        );

        // 왼쪽 여백에 단축키 힌트(자리가 남을 때만)
        let hint_space = self.copy_btn_rect.left() - (panel_rect.left() + pad) - gap;
        if hint_space > theme::px(70.0) {
            let hint = "Ctrl+C 복사";
            let hs = theme::font_size_small();
            let hm = fonts.metrics(hs, false);
            let shown = fonts.ellipsize(hint, hs, false, hint_space);
            fonts.draw(
                pm,
                &shown,
                panel_rect.left() + pad,
                btn_y + (btn_h - (hm.ascent + hm.descent)) / 2.0 + hm.ascent,
                hs,
                false,
                theme::text_faint(),
            );
        }
    }
}

fn draw_centered_message(pm: &mut Pixmap, fonts: &FontSet, box_: SkRect, msg: &str, color: tiny_skia::Color) {
    let size = theme::font_size();
    let max_w = (box_.width() - theme::px(24.0)).max(20.0);
    let lines = wrap_text(fonts, msg, size, max_w);
    let m = fonts.metrics(size, false);
    let lh = m.line_height * 1.25;
    let total_h = lines.len() as f32 * lh;
    let start_y = box_.top() + (box_.height() - total_h) / 2.0;

    for (i, line) in lines.iter().enumerate() {
        let slice = &msg[line.byte_start..line.byte_end];
        let tw = fonts.measure(slice, size, false);
        let x = box_.left() + (box_.width() - tw) / 2.0;
        let y = start_y + i as f32 * lh + (lh - (m.ascent + m.descent)) / 2.0 + m.ascent;
        fonts.draw(pm, slice, x, y, size, false, color);
    }
}

/// 트랙 안 세로 스크롤바 손잡이의 (시작 오프셋, 길이).
fn sb_thumb(track: f32, content: f32, view: f32, scroll_y: f32) -> (f32, f32) {
    let min_thumb = theme::px(24.0).min(track);
    let len = (track * (view / content.max(1.0)).clamp(0.0, 1.0)).max(min_thumb).min(track);
    let scrollable = (content - view).max(1.0);
    let t = (scroll_y / scrollable).clamp(0.0, 1.0);
    ((track - len) * t, len)
}

/// `text` 를 `max_width` 에 맞게 줄바꿈한 바이트 구간 목록.
///
/// 모든 구간은 `text` 안의 유효한 UTF-8 경계다. 영문 단어가 끊기지 않게
/// 공백 뒤를 우선 자르고, 공백이 없는 긴 문자열이나 한글은 글자 경계에서
/// 자연스럽게 넘긴다.
fn wrap_text(fonts: &FontSet, text: &str, size: f32, max_width: f32) -> Vec<WrappedLine> {
    let mut out = Vec::new();
    let max_width = max_width.max(16.0);

    let mut pos = 0usize;
    while pos <= text.len() {
        let nl = text[pos..].find('\n').map(|i| pos + i).unwrap_or(text.len());
        let line = &text[pos..nl];

        if line.is_empty() {
            out.push(WrappedLine { byte_start: pos, byte_end: pos });
        } else {
            let mut seg_start = 0usize;
            let mut last_space_after: Option<usize> = None;

            for (i, ch) in line.char_indices() {
                let next = i + ch.len_utf8();
                while fonts.measure(&line[seg_start..next], size, false) > max_width && i > seg_start {
                    let cut = match last_space_after {
                        Some(sp) if sp > seg_start && sp <= i => sp,
                        _ => i,
                    };
                    out.push(WrappedLine { byte_start: pos + seg_start, byte_end: pos + cut });
                    seg_start = cut;
                    last_space_after = None;
                }
                if ch == ' ' || ch == '\t' {
                    last_space_after = Some(next);
                }
            }
            if seg_start < line.len() {
                out.push(WrappedLine { byte_start: pos + seg_start, byte_end: pos + line.len() });
            }
        }

        if nl == text.len() {
            break;
        }
        pos = nl + 1;
    }

    if out.is_empty() {
        out.push(WrappedLine { byte_start: 0, byte_end: 0 });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 전체_복사와_선택_복사를_구분한다() {
        let mut p = OcrPanel::loading(1, 0, Rect::from_xywh(0, 0, 10, 10));
        assert_eq!(p.text_to_copy(), None);

        p.set_result(Ok("안녕 세상".into()));
        assert_eq!(p.text_to_copy().as_deref(), Some("안녕 세상"));

        // "안녕" 은 UTF-8 로 6바이트
        p.sel_anchor = Some(0);
        p.sel_cursor = Some("안녕".len());
        assert!(p.has_selection());
        assert_eq!(p.text_to_copy().as_deref(), Some("안녕"));

        p.select_all();
        assert_eq!(p.text_to_copy().as_deref(), Some("안녕 세상"));
    }

    #[test]
    fn 빈_결과는_복사할_수_없다() {
        let mut p = OcrPanel::loading(1, 0, Rect::from_xywh(0, 0, 10, 10));
        p.set_result(Ok(String::new()));
        assert_eq!(p.copyable_text(), None);
        assert_eq!(p.text_to_copy(), None);
    }

    #[test]
    fn 줄바꿈은_utf8_경계를_지키고_원문을_잃지_않는다() {
        let Some(fonts) = FontSet::load() else { return };
        let sample = "첫 번째 줄 한글과 English 혼합 테스트입니다.\n\n세번째줄아주긴단어abcdefghijk";
        let lines = wrap_text(&fonts, sample, 13.0, 90.0);
        assert!(lines.len() >= 3);
        for l in &lines {
            assert!(sample.is_char_boundary(l.byte_start));
            assert!(sample.is_char_boundary(l.byte_end));
            assert!(l.byte_start <= l.byte_end);
        }
    }

    #[test]
    fn 패널_그리기와_복사_닫기_단추가_동작한다() {
        let Some(fonts) = FontSet::load() else { return };
        let mut pm = Pixmap::new(340, 420).unwrap();
        let rect = w::rect(0.0, 0.0, 340.0, 420.0);

        let mut p = OcrPanel::loading(1, 0, Rect::from_xywh(10, 10, 80, 40));
        p.draw(&mut pm, &fonts, rect);

        p.set_result(Ok(String::new()));
        p.draw(&mut pm, &fonts, rect);

        p.set_result(Err("테스트 오류".into()));
        p.draw(&mut pm, &fonts, rect);

        p.set_result(Ok("추출된 첫 줄\n두 번째 줄 Hello 123".into()));
        p.select_all();
        p.draw(&mut pm, &fonts, rect);

        // 복사 단추 클릭
        let cx = p.copy_btn_rect.left() + p.copy_btn_rect.width() / 2.0;
        let cy = p.copy_btn_rect.top() + p.copy_btn_rect.height() / 2.0;
        p.on_mouse_down(&fonts, cx, cy);
        assert_eq!(
            p.on_mouse_up(cx, cy),
            PanelAction::CopyText("추출된 첫 줄\n두 번째 줄 Hello 123".into())
        );

        // 닫기 단추 클릭
        let dx = p.close_btn_rect.left() + p.close_btn_rect.width() / 2.0;
        let dy = p.close_btn_rect.top() + p.close_btn_rect.height() / 2.0;
        p.on_mouse_down(&fonts, dx, dy);
        assert_eq!(p.on_mouse_up(dx, dy), PanelAction::Close);
    }
}
