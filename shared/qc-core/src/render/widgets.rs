//! 직접 그리는 UI 조각들.
//!
//! GTK를 쓰지 않으므로 버튼도 체크상자도 손으로 그린다. 들여다보면 Windows
//! 판이 Direct2D로 툴바를 그리고 Win32 컨트롤을 코드로 배치하던 것과 같은
//! 일이다 — 거기서도 결국 창 하나하나를 직접 만들고 있었다.
//!
//! 상태를 들고 있지 않다. 각 창이 자기 컨트롤 목록을 들고 있고, 여기서는
//! "이 사각형에 이 모양을 그려라"만 한다. 창마다 배치 방식이 많이 달라서
//! (툴바는 가로로 붙이고, 설정 창은 줄 단위, 히스토리는 격자) 공통 레이아웃
//! 엔진을 두는 쪽이 오히려 더 복잡해졌다.

use tiny_skia::{
    Color, FillRule, Paint, PathBuilder, Pixmap, Rect as SkRect, Stroke, Transform,
};

use super::font::FontSet;
use super::theme;

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> SkRect {
    SkRect::from_xywh(x, y, w.max(0.01), h.max(0.01)).unwrap_or(
        SkRect::from_xywh(0.0, 0.0, 1.0, 1.0).unwrap(),
    )
}

fn paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

pub fn fill_rect(pm: &mut Pixmap, r: SkRect, color: Color) {
    pm.fill_rect(r, &paint(color), Transform::identity(), None);
}

/// 모서리가 둥근 사각형의 경로.
pub fn rounded_path(r: SkRect, radius: f32) -> Option<tiny_skia::Path> {
    let radius = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    if radius <= 0.1 {
        return PathBuilder::from_rect(r).into();
    }
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    // 원에 가까운 베지어 제어점 비율.
    let k = radius * 0.5523;
    let mut pb = PathBuilder::new();
    pb.move_to(l + radius, t);
    pb.line_to(rt - radius, t);
    pb.cubic_to(rt - radius + k, t, rt, t + radius - k, rt, t + radius);
    pb.line_to(rt, b - radius);
    pb.cubic_to(rt, b - radius + k, rt - radius + k, b, rt - radius, b);
    pb.line_to(l + radius, b);
    pb.cubic_to(l + radius - k, b, l, b - radius + k, l, b - radius);
    pb.line_to(l, t + radius);
    pb.cubic_to(l, t + radius - k, l + radius - k, t, l + radius, t);
    pb.close();
    pb.finish()
}

pub fn fill_rounded(pm: &mut Pixmap, r: SkRect, radius: f32, color: Color) {
    if let Some(path) = rounded_path(r, radius) {
        pm.fill_path(&path, &paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

pub fn stroke_rounded(pm: &mut Pixmap, r: SkRect, radius: f32, color: Color, width: f32) {
    if let Some(path) = rounded_path(r, radius) {
        let mut st = Stroke::default();
        st.width = width;
        pm.stroke_path(&path, &paint(color), &st, Transform::identity(), None);
    }
}

pub fn stroke_rect(pm: &mut Pixmap, r: SkRect, color: Color, width: f32) {
    if let Some(path) = PathBuilder::from_rect(r).into() {
        let path: tiny_skia::Path = path;
        let mut st = Stroke::default();
        st.width = width;
        pm.stroke_path(&path, &paint(color), &st, Transform::identity(), None);
    }
}

pub fn line(pm: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        let mut st = Stroke::default();
        st.width = width;
        st.line_cap = tiny_skia::LineCap::Round;
        pm.stroke_path(&path, &paint(color), &st, Transform::identity(), None);
    }
}

pub fn fill_ellipse(pm: &mut Pixmap, r: SkRect, color: Color) {
    if let Some(path) = ellipse_path(r) {
        pm.fill_path(&path, &paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

pub fn stroke_ellipse(pm: &mut Pixmap, r: SkRect, color: Color, width: f32) {
    if let Some(path) = ellipse_path(r) {
        let mut st = Stroke::default();
        st.width = width;
        pm.stroke_path(&path, &paint(color), &st, Transform::identity(), None);
    }
}

pub fn ellipse_path(r: SkRect) -> Option<tiny_skia::Path> {
    let (cx, cy) = (r.left() + r.width() / 2.0, r.top() + r.height() / 2.0);
    let (rx, ry) = (r.width() / 2.0, r.height() / 2.0);
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let (kx, ky) = (rx * 0.5523, ry * 0.5523);
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

/// 패널 아래 깔리는 부드러운 그림자.
///
/// 진짜 가우시안 블러를 돌리지 않는다. 투명도를 낮춰 가며 둥근 사각형을
/// 여러 겹 그리는 것으로 충분히 비슷하고, 훨씬 싸다 — 툴바가 움직일 때마다
/// 블러를 돌리면 그 비용이 눈에 띈다.
pub fn drop_shadow(pm: &mut Pixmap, r: SkRect, radius: f32, spread: f32) {
    let layers = (spread.round() as i32).clamp(1, 12);
    for i in (1..=layers).rev() {
        let t = i as f32;
        let alpha = 0.055 * (1.0 - t / (layers as f32 + 1.0));
        let grown = rect(
            r.left() - t,
            r.top() - t * 0.6 + 1.0,
            r.width() + t * 2.0,
            r.height() + t * 2.0,
        );
        fill_rounded(pm, grown, radius + t, theme::rgba(0, 0, 0, (alpha * 255.0) as u8));
    }
}

// ---------------------------------------------------------------------------
// 컨트롤
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Normal,
    Hover,
    Pressed,
    Disabled,
}

impl State {
    pub fn from(hover: bool, pressed: bool, enabled: bool) -> State {
        if !enabled {
            State::Disabled
        } else if pressed {
            State::Pressed
        } else if hover {
            State::Hover
        } else {
            State::Normal
        }
    }
}

pub struct ButtonStyle {
    pub accent: bool,
    pub danger: bool,
    pub flat: bool,
}

impl Default for ButtonStyle {
    fn default() -> Self {
        Self { accent: false, danger: false, flat: false }
    }
}

pub fn button(
    pm: &mut Pixmap,
    fonts: &FontSet,
    r: SkRect,
    label: &str,
    state: State,
    style: &ButtonStyle,
    scale: f32,
) {
    let base = if style.accent {
        theme::accent()
    } else if style.danger {
        theme::danger()
    } else if style.flat {
        theme::rgba(0, 0, 0, 0)
    } else {
        theme::bg_raised()
    };

    let bg = match state {
        State::Normal => base,
        State::Hover => {
            if style.flat {
                theme::bg_hover()
            } else if style.accent {
                theme::accent_hover()
            } else {
                theme::shade(base, 1.18)
            }
        }
        State::Pressed => theme::shade(if style.flat { theme::bg_hover() } else { base }, 0.84),
        State::Disabled => theme::shade(base, 0.6),
    };

    fill_rounded(pm, r, theme::RADIUS * scale, bg);
    if !style.flat && !style.accent && !style.danger {
        stroke_rounded(pm, r, theme::RADIUS * scale, theme::border(), 1.0);
    }

    let fg = match state {
        State::Disabled => theme::text_faint(),
        _ if style.accent || style.danger => theme::text_on_accent(),
        _ => theme::text(),
    };
    let size = theme::FONT_SIZE * scale;
    let tw = fonts.measure(label, size, false);
    let m = fonts.metrics(size, false);
    let tx = r.left() + (r.width() - tw) / 2.0;
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    fonts.draw(pm, label, tx, ty, size, false, fg);
}

pub fn checkbox(
    pm: &mut Pixmap,
    fonts: &FontSet,
    r: SkRect,
    label: &str,
    checked: bool,
    state: State,
    scale: f32,
) {
    let box_side = 17.0 * scale;
    let by = r.top() + (r.height() - box_side) / 2.0;
    let bx = r.left();
    let brect = rect(bx, by, box_side, box_side);

    let enabled = state != State::Disabled;
    if checked {
        let c = if enabled { theme::accent() } else { theme::shade(theme::accent(), 0.5) };
        fill_rounded(pm, brect, 4.0 * scale, c);
        // 체크 표시
        let (l, t, s) = (bx, by, box_side);
        let col = if enabled { theme::text_on_accent() } else { theme::text_faint() };
        line(pm, l + s * 0.24, t + s * 0.52, l + s * 0.43, t + s * 0.71, col, 2.0 * scale);
        line(pm, l + s * 0.43, t + s * 0.71, l + s * 0.77, t + s * 0.30, col, 2.0 * scale);
    } else {
        let bg = if state == State::Hover { theme::bg_hover() } else { theme::bg_sunken() };
        fill_rounded(pm, brect, 4.0 * scale, bg);
        stroke_rounded(
            pm,
            brect,
            4.0 * scale,
            if enabled { theme::border_strong() } else { theme::border() },
            1.0,
        );
    }

    let size = theme::FONT_SIZE * scale;
    let m = fonts.metrics(size, false);
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    let fg = if enabled { theme::text() } else { theme::text_faint() };
    fonts.draw(pm, label, bx + box_side + 9.0 * scale, ty, size, false, fg);
}

/// 글자 입력 칸. 커서 위치(`caret`)가 `Some`이면 깜빡이지 않는 세로선을 그린다.
pub fn text_field(
    pm: &mut Pixmap,
    fonts: &FontSet,
    r: SkRect,
    text: &str,
    placeholder: &str,
    focused: bool,
    caret: Option<usize>,
    scale: f32,
) {
    fill_rounded(pm, r, theme::RADIUS * scale, theme::bg_sunken());
    stroke_rounded(
        pm,
        r,
        theme::RADIUS * scale,
        if focused { theme::accent() } else { theme::border() },
        if focused { 2.0 } else { 1.0 },
    );

    let size = theme::FONT_SIZE * scale;
    let m = fonts.metrics(size, false);
    let pad = 8.0 * scale;
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    let avail = r.width() - pad * 2.0;

    if text.is_empty() && !placeholder.is_empty() {
        let shown = fonts.ellipsize(placeholder, size, false, avail);
        fonts.draw(pm, &shown, r.left() + pad, ty, size, false, theme::text_faint());
    } else {
        // 커서가 보이도록 뒤에서부터 잘라 낸다. 긴 경로를 넣었을 때 끝이
        // 안 보이면 무엇을 치고 있는지 알 수 없다.
        let shown = if fonts.measure(text, size, false) <= avail {
            text.to_string()
        } else {
            let mut s = String::new();
            let mut w = 0.0;
            for ch in text.chars().rev() {
                let cw = fonts.measure(&ch.to_string(), size, false);
                if w + cw > avail {
                    break;
                }
                s.insert(0, ch);
                w += cw;
            }
            s
        };
        fonts.draw(pm, &shown, r.left() + pad, ty, size, false, theme::text());

        if focused {
            let before: String = match caret {
                Some(n) => shown.chars().take(n.min(shown.chars().count())).collect(),
                None => shown.clone(),
            };
            let cx = r.left() + pad + fonts.measure(&before, size, false);
            line(
                pm,
                cx,
                r.top() + 6.0 * scale,
                cx,
                r.bottom() - 6.0 * scale,
                theme::text(),
                1.5,
            );
        }
    }
}

/// 가로 슬라이더. `value`는 0.0~1.0.
pub fn slider(pm: &mut Pixmap, r: SkRect, value: f32, state: State, scale: f32) {
    let t = value.clamp(0.0, 1.0);
    let track_h = 4.0 * scale;
    let ty = r.top() + (r.height() - track_h) / 2.0;
    let knob_r = 7.0 * scale;
    let usable = r.width() - knob_r * 2.0;
    let kx = r.left() + knob_r + usable * t;

    fill_rounded(pm, rect(r.left(), ty, r.width(), track_h), track_h / 2.0, theme::bg_sunken());
    fill_rounded(
        pm,
        rect(r.left(), ty, (kx - r.left()).max(track_h), track_h),
        track_h / 2.0,
        theme::accent(),
    );

    let knob_color = match state {
        State::Pressed => theme::shade(theme::accent(), 0.85),
        State::Hover => theme::accent_hover(),
        State::Disabled => theme::text_faint(),
        State::Normal => theme::rgb(0xF0, 0xF2, 0xF5),
    };
    let cy = r.top() + r.height() / 2.0;
    fill_ellipse(pm, rect(kx - knob_r, cy - knob_r, knob_r * 2.0, knob_r * 2.0), knob_color);
}

/// 드롭다운처럼 보이는 칸. 실제 목록은 창이 따로 띄운다.
pub fn combo(
    pm: &mut Pixmap,
    fonts: &FontSet,
    r: SkRect,
    text: &str,
    state: State,
    open: bool,
    scale: f32,
) {
    let bg = match state {
        State::Hover => theme::bg_hover(),
        State::Pressed => theme::bg_active(),
        State::Disabled => theme::shade(theme::bg_raised(), 0.7),
        State::Normal => theme::bg_raised(),
    };
    fill_rounded(pm, r, theme::RADIUS * scale, bg);
    stroke_rounded(
        pm,
        r,
        theme::RADIUS * scale,
        if open { theme::accent() } else { theme::border() },
        1.0,
    );

    let size = theme::FONT_SIZE * scale;
    let m = fonts.metrics(size, false);
    let pad = 9.0 * scale;
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    let fg = if state == State::Disabled { theme::text_faint() } else { theme::text() };
    let shown = fonts.ellipsize(text, size, false, r.width() - pad * 2.0 - 16.0 * scale);
    fonts.draw(pm, &shown, r.left() + pad, ty, size, false, fg);

    // 꺾쇠
    let cx = r.right() - pad - 4.0 * scale;
    let cy = r.top() + r.height() / 2.0;
    let s = 4.0 * scale;
    let dir = if open { -1.0 } else { 1.0 };
    line(pm, cx - s, cy - s * 0.5 * dir, cx, cy + s * 0.5 * dir, theme::text_dim(), 1.6 * scale);
    line(pm, cx, cy + s * 0.5 * dir, cx + s, cy - s * 0.5 * dir, theme::text_dim(), 1.6 * scale);
}

/// 구분선.
pub fn separator(pm: &mut Pixmap, x0: f32, x1: f32, y: f32) {
    fill_rect(pm, rect(x0, y, x1 - x0, 1.0), theme::border());
}

/// 마우스를 올렸을 때 뜨는 설명. 글자 길이에 맞춰 상자 크기를 잡는다.
pub fn tooltip(pm: &mut Pixmap, fonts: &FontSet, x: f32, y: f32, text: &str, scale: f32) -> SkRect {
    let size = theme::FONT_SIZE_SMALL * scale;
    let pad = 7.0 * scale;
    let m = fonts.metrics(size, false);
    let w = fonts.measure(text, size, false) + pad * 2.0;
    let h = m.ascent + m.descent + pad * 1.4;

    // 화면 밖으로 나가지 않게 당긴다.
    let x = x.min(pm.width() as f32 - w - 4.0).max(4.0);
    let y = y.min(pm.height() as f32 - h - 4.0).max(4.0);
    let r = rect(x, y, w, h);

    drop_shadow(pm, r, 5.0 * scale, 5.0);
    fill_rounded(pm, r, 5.0 * scale, theme::rgb(0x33, 0x36, 0x3B));
    stroke_rounded(pm, r, 5.0 * scale, theme::border_strong(), 1.0);
    fonts.draw(pm, text, x + pad, y + h / 2.0 - (m.ascent + m.descent) / 2.0 + m.ascent, size, false, theme::text());
    r
}

/// 색 견본 한 칸.
pub fn swatch(pm: &mut Pixmap, r: SkRect, color: Color, selected: bool, hover: bool, scale: f32) {
    let inset = if selected { 2.5 * scale } else { 0.0 };
    let inner = rect(
        r.left() + inset,
        r.top() + inset,
        r.width() - inset * 2.0,
        r.height() - inset * 2.0,
    );
    fill_rounded(pm, inner, 4.0 * scale, color);
    // 검정 견본이 어두운 바탕에 묻히지 않게 늘 가는 테두리를 둔다.
    stroke_rounded(pm, inner, 4.0 * scale, theme::rgba(0xFF, 0xFF, 0xFF, 0x24), 1.0);
    if selected {
        stroke_rounded(pm, r, 5.5 * scale, theme::text(), 2.0 * scale);
    } else if hover {
        stroke_rounded(pm, r, 4.5 * scale, theme::border_strong(), 1.5 * scale);
    }
}

/// 점 하나로 굵기를 보여 주는 견본.
pub fn thickness_swatch(pm: &mut Pixmap, r: SkRect, thickness: f32, selected: bool, hover: bool, scale: f32) {
    if selected {
        fill_rounded(pm, r, 5.0 * scale, theme::bg_active());
    } else if hover {
        fill_rounded(pm, r, 5.0 * scale, theme::bg_hover());
    }
    let d = (thickness * scale).min(r.height() - 8.0 * scale).max(2.0);
    let cx = r.left() + r.width() / 2.0;
    let cy = r.top() + r.height() / 2.0;
    fill_ellipse(pm, rect(cx - d / 2.0, cy - d / 2.0, d, d), theme::text());
}

/// 세로 스크롤 막대. 격자 목록이 길어졌을 때만 그린다.
pub fn scrollbar(pm: &mut Pixmap, r: SkRect, offset: f32, visible: f32, total: f32, scale: f32) {
    if total <= visible || total <= 0.0 {
        return;
    }
    fill_rounded(pm, r, r.width() / 2.0, theme::bg_sunken());
    let frac = (visible / total).clamp(0.05, 1.0);
    let thumb_h = (r.height() * frac).max(24.0 * scale);
    let max_off = (total - visible).max(1.0);
    let t = (offset / max_off).clamp(0.0, 1.0);
    let ty = r.top() + (r.height() - thumb_h) * t;
    fill_rounded(
        pm,
        rect(r.left(), ty, r.width(), thumb_h),
        r.width() / 2.0,
        theme::border_strong(),
    );
}

/// 점이 사각형 안에 있는지. 컨트롤 히트테스트.
pub fn hit(r: SkRect, x: f32, y: f32) -> bool {
    x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom()
}
