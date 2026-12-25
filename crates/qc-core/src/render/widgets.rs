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

/// 제목 표시줄의 최소화 기호 — 가로선 하나.
///
/// 가운데가 아니라 **아래쪽**에 둔다. 「내린다」는 뜻이 모양에 담긴다.
///
/// 세 창(편집·설정·히스토리)이 자기 제목줄에 같은 기호를 그린다. 모양이
/// 창마다 조금씩 어긋나면 셋을 나란히 띄웠을 때 바로 보여서, 그릴 자리만
/// 받고 모양은 여기 한 곳에 둔다.
pub fn minimize_glyph(pm: &mut Pixmap, box_: SkRect, color: Color) {
    let (g, gx, gy, sw) = glyph_box(box_);
    fill_rect(pm, rect(gx, gy + g - sw, g, sw), color);
}

/// 최대화 기호. `restored` 가 참이면 **겹친 네모 둘** — 지금 꽉 차 있어
/// 누르면 되돌아간다는 뜻이다. 단추만 보고 상태를 알 수 있어야 한다.
///
/// `behind` 는 뒤쪽 네모를 지워 낼 바탕색이다. 겹친 선이 그대로 비치면
/// 두 네모가 한 덩어리로 보인다.
pub fn maximize_glyph(pm: &mut Pixmap, box_: SkRect, color: Color, restored: bool, behind: Color) {
    let (g, gx, gy, sw) = glyph_box(box_);
    if !restored {
        stroke_rect(pm, rect(gx, gy, g, g), color, sw);
        return;
    }
    let d = theme::px(2.5);
    stroke_rect(pm, rect(gx + d, gy, g - d, g - d), color, sw);
    fill_rect(pm, rect(gx, gy + d, g - d, g - d), behind);
    stroke_rect(pm, rect(gx, gy + d, g - d, g - d), color, sw);
}

/// 단추 상자 안에서 기호가 쓸 정사각형과 선 굵기.
fn glyph_box(box_: SkRect) -> (f32, f32, f32, f32) {
    let g = theme::px(10.0);
    let gx = box_.left() + (box_.width() - g) / 2.0;
    let gy = box_.top() + (box_.height() - g) / 2.0;
    (g, gx, gy, theme::px(1.0).max(1.0))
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
/// 진짜 가우시안 블러를 돌리지 않는다. 투명도를 낮춰 가며 사각형을 여러 겹
/// 그리는 것으로 충분히 비슷하고, 훨씬 싸다 — 툴바가 움직일 때마다 블러를
/// 돌리면 그 비용이 눈에 띈다.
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
        // 겹마다 `radius + t` 로 키우던 것을 `radius` 로 고정했다. 넓힌 겹의
        // 반지름까지 키우면 반지름 0(각진 창)으로 둔 상자 밑에서도 바깥
        // 겹만 둥글어져, 모서리에 둥근 그림자 귀가 비어져 나온다.
        fill_rounded(pm, grown, radius, theme::rgba(0, 0, 0, (alpha * 255.0) as u8));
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

    fill_rounded(pm, r, theme::radius(), bg);
    if !style.flat && !style.accent && !style.danger {
        stroke_rounded(pm, r, theme::radius(), theme::border(), 1.0);
    }

    let fg = match state {
        State::Disabled => theme::text_faint(),
        _ if style.accent || style.danger => theme::text_on_accent(),
        _ => theme::text(),
    };
    let size = theme::font_size();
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
) {
    let box_side = theme::px(17.0);
    let by = r.top() + (r.height() - box_side) / 2.0;
    let bx = r.left();
    let brect = rect(bx, by, box_side, box_side);

    // 상자도 창과 같은 반지름을 쓴다. 전에는 제 몫으로 4.0 을 들고 있었는데,
    // 그러면 테두리 반지름을 바꿀 때 체크박스만 뒤처진다.
    let box_radius = theme::radius();

    let enabled = state != State::Disabled;
    if checked {
        let c = if enabled { theme::accent() } else { theme::shade(theme::accent(), 0.5) };
        fill_rounded(pm, brect, box_radius, c);
        // 체크 표시
        let (l, t, s) = (bx, by, box_side);
        let col = if enabled { theme::text_on_accent() } else { theme::text_faint() };
        line(pm, l + s * 0.24, t + s * 0.52, l + s * 0.43, t + s * 0.71, col, theme::px(2.0));
        line(pm, l + s * 0.43, t + s * 0.71, l + s * 0.77, t + s * 0.30, col, theme::px(2.0));
    } else {
        let bg = if state == State::Hover { theme::bg_hover() } else { theme::bg_sunken() };
        fill_rounded(pm, brect, box_radius, bg);
        stroke_rounded(
            pm,
            brect,
            box_radius,
            if enabled { theme::border_strong() } else { theme::border() },
            1.0,
        );
    }

    let size = theme::font_size();
    let m = fonts.metrics(size, false);
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    let fg = if enabled { theme::text() } else { theme::text_faint() };
    fonts.draw(pm, label, bx + box_side + theme::px(9.0), ty, size, false, fg);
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
) {
    fill_rounded(pm, r, theme::radius(), theme::bg_sunken());
    stroke_rounded(
        pm,
        r,
        theme::radius(),
        if focused { theme::accent() } else { theme::border() },
        if focused { 2.0 } else { 1.0 },
    );

    let size = theme::font_size();
    let m = fonts.metrics(size, false);
    let pad = theme::px(8.0);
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
                r.top() + theme::px(6.0),
                cx,
                r.bottom() - theme::px(6.0),
                theme::text(),
                1.5,
            );
        }
    }
}

/// 가로 슬라이더. `value`는 0.0~1.0.
pub fn slider(pm: &mut Pixmap, r: SkRect, value: f32, state: State) {
    let t = value.clamp(0.0, 1.0);
    let track_h = theme::px(4.0);
    let ty = r.top() + (r.height() - track_h) / 2.0;
    let knob_r = theme::px(7.0);
    let usable = r.width() - knob_r * 2.0;
    let kx = r.left() + knob_r + usable * t;

    // 홈의 양 끝을 둥글게 깎던 것을 그만뒀다. 끝만 둥글면 각진 손잡이와
    // 만나는 자리가 어긋나 보인다.
    fill_rect(pm, rect(r.left(), ty, r.width(), track_h), theme::bg_sunken());
    fill_rect(
        pm,
        rect(r.left(), ty, (kx - r.left()).max(track_h), track_h),
        theme::accent(),
    );

    let knob_color = match state {
        State::Pressed => theme::shade(theme::accent(), 0.85),
        State::Hover => theme::accent_hover(),
        State::Disabled => theme::text_faint(),
        State::Normal => theme::rgb(0xF0, 0xF2, 0xF5),
    };
    let cy = r.top() + r.height() / 2.0;
    // 손잡이는 **둥근 점**이다. 편집기 툴바의 슬라이더와 같은 모양으로
    // 맞췄다 — 한 프로그램 안에서 같은 물건이 두 모양이면 안 된다.
    //
    // **가로 반폭은 `knob_r` 그대로 둔다** — 부르는 쪽이 누른 자리를 값으로
    // 되돌릴 때 같은 숫자를 쓰고 있어서, 폭을 건드리면 그리는 자리와 집는
    // 자리가 끝에서 어긋난다. 지름이 곧 그 폭이다.
    let d = (knob_r * 2.0).min(r.height());
    fill_ellipse(pm, rect(kx - d / 2.0, cy - d / 2.0, d, d), knob_color);
}

/// 드롭다운처럼 보이는 칸. 실제 목록은 창이 따로 띄운다.
pub fn combo(
    pm: &mut Pixmap,
    fonts: &FontSet,
    r: SkRect,
    text: &str,
    state: State,
    open: bool,
) {
    let bg = match state {
        State::Hover => theme::bg_hover(),
        State::Pressed => theme::bg_active(),
        State::Disabled => theme::shade(theme::bg_raised(), 0.7),
        State::Normal => theme::bg_raised(),
    };
    fill_rounded(pm, r, theme::radius(), bg);
    stroke_rounded(
        pm,
        r,
        theme::radius(),
        if open { theme::accent() } else { theme::border() },
        1.0,
    );

    let size = theme::font_size();
    let m = fonts.metrics(size, false);
    let pad = theme::px(9.0);
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    let fg = if state == State::Disabled { theme::text_faint() } else { theme::text() };
    let shown = fonts.ellipsize(text, size, false, r.width() - pad * 2.0 - theme::px(16.0));
    fonts.draw(pm, &shown, r.left() + pad, ty, size, false, fg);

    // 꺾쇠
    let cx = r.right() - pad - theme::px(4.0);
    let cy = r.top() + r.height() / 2.0;
    let s = theme::px(4.0);
    let dir = if open { -1.0 } else { 1.0 };
    line(pm, cx - s, cy - s * 0.5 * dir, cx, cy + s * 0.5 * dir, theme::text_dim(), theme::px(1.6));
    line(pm, cx, cy + s * 0.5 * dir, cx + s, cy - s * 0.5 * dir, theme::text_dim(), theme::px(1.6));
}

/// 탭 하나. 고른 것은 글자가 밝아지고 **아래에 강조색 줄**이 깔린다.
///
/// 네모 칸을 그리지 않는 것은, 설정 창 안이 이미 입력칸과 체크박스로
/// 네모투성이라 탭까지 네모로 두면 어느 것이 누를 것인지 안 보이기
/// 때문이다. 줄 하나면 "지금 여기" 가 충분히 읽힌다.
pub fn tab(pm: &mut Pixmap, fonts: &FontSet, r: SkRect, label: &str, selected: bool, state: State) {
    if !selected && matches!(state, State::Hover | State::Pressed) {
        fill_rounded(pm, rect(r.left(), r.top(), r.width(), r.height() - 2.0),
            theme::radius(), theme::bg_hover());
    }

    let size = theme::font_size();
    // 고른 탭만 굵게. 색만으로 가르면 밝기 차이가 작은 테마에서 묻힌다.
    let bold = selected;
    let fg = if selected {
        theme::text()
    } else if matches!(state, State::Hover | State::Pressed) {
        theme::text()
    } else {
        theme::text_dim()
    };

    let tw = fonts.measure(label, size, bold);
    let m = fonts.metrics(size, bold);
    let tx = r.left() + (r.width() - tw) / 2.0;
    let ty = r.top() + (r.height() - (m.ascent + m.descent)) / 2.0 + m.ascent;
    fonts.draw(pm, label, tx, ty, size, bold, fg);

    if selected {
        fill_rect(pm, rect(r.left(), r.bottom() - 2.0, r.width(), 2.0), theme::accent());
    }
}

/// 탭 줄 하나의 너비. 글자 길이에 여백을 더한 값이라 라벨마다 다르다.
pub fn tab_width(fonts: &FontSet, label: &str) -> f32 {
    fonts.measure(label, theme::font_size(), true) + theme::px(30.0)
}

/// 구분선.
pub fn separator(pm: &mut Pixmap, x0: f32, x1: f32, y: f32) {
    fill_rect(pm, rect(x0, y, x1 - x0, 1.0), theme::border());
}

/// 마우스를 올렸을 때 뜨는 설명. 글자 길이에 맞춰 상자 크기를 잡는다.
pub fn tooltip(pm: &mut Pixmap, fonts: &FontSet, x: f32, y: f32, text: &str) -> SkRect {
    let size = theme::font_size_small();
    let pad = theme::px(7.0);
    let m = fonts.metrics(size, false);
    let w = fonts.measure(text, size, false) + pad * 2.0;
    let h = m.ascent + m.descent + pad * 1.4;

    // 화면 밖으로 나가지 않게 당긴다.
    let x = x.min(pm.width() as f32 - w - 4.0).max(4.0);
    let y = y.min(pm.height() as f32 - h - 4.0).max(4.0);
    let r = rect(x, y, w, h);

    // 제 몫의 5.0 을 들고 있던 것을 공용 반지름으로 모았다. 설명 상자만
    // 혼자 둥글게 남는 일이 없어야 한다.
    drop_shadow(pm, r, theme::radius(), 5.0);
    fill_rounded(pm, r, theme::radius(), theme::rgb(0x33, 0x36, 0x3B));
    stroke_rounded(pm, r, theme::radius(), theme::border_strong(), 1.0);
    fonts.draw(pm, text, x + pad, y + h / 2.0 - (m.ascent + m.descent) / 2.0 + m.ascent, size, false, theme::text());
    r
}

/// 색 견본 한 칸.
pub fn swatch(pm: &mut Pixmap, r: SkRect, color: Color, selected: bool, hover: bool) {
    let inset = if selected { theme::px(2.5) } else { 0.0 };
    let inner = rect(
        r.left() + inset,
        r.top() + inset,
        r.width() - inset * 2.0,
        r.height() - inset * 2.0,
    );
    // 견본·고른 테두리·올린 테두리가 4.0/5.5/4.5 로 제각각이었다. 반지름이
    // 조금씩 다르면 고를 때마다 모서리가 미세하게 움직인다 — 공용 반지름
    // 하나로 모았다.
    fill_rounded(pm, inner, theme::radius(), color);
    // 검정 견본이 어두운 바탕에 묻히지 않게 늘 가는 테두리를 둔다.
    stroke_rounded(pm, inner, theme::radius(), theme::rgba(0xFF, 0xFF, 0xFF, 0x24), 1.0);
    if selected {
        stroke_rounded(pm, r, theme::radius(), theme::text(), theme::px(2.0));
    } else if hover {
        stroke_rounded(pm, r, theme::radius(), theme::border_strong(), theme::px(1.5));
    }
}

/// 점 하나로 굵기를 보여 주는 견본.
pub fn thickness_swatch(pm: &mut Pixmap, r: SkRect, thickness: f32, selected: bool, hover: bool) {
    if selected {
        fill_rounded(pm, r, theme::radius(), theme::bg_active());
    } else if hover {
        fill_rounded(pm, r, theme::radius(), theme::bg_hover());
    }
    // 점 자체는 원으로 둔다. 이건 UI 장식이 아니라 **펜이 찍을 자국** 이라서,
    // 네모로 바꾸면 실제로 그려질 모양과 다른 것을 보여 주게 된다.
    let d = theme::px(thickness).min(r.height() - theme::px(8.0)).max(2.0);
    let cx = r.left() + r.width() / 2.0;
    let cy = r.top() + r.height() / 2.0;
    fill_ellipse(pm, rect(cx - d / 2.0, cy - d / 2.0, d, d), theme::text());
}

/// 세로 스크롤 막대. 격자 목록이 길어졌을 때만 그린다.
pub fn scrollbar(pm: &mut Pixmap, r: SkRect, offset: f32, visible: f32, total: f32) {
    if total <= visible || total <= 0.0 {
        return;
    }
    // 알약 모양(반지름 = 반폭)을 그만두고 네모 막대로 둔다. 막대 하나가
    // 창에서 가장 둥근 것으로 남아 혼자 튀었다.
    fill_rect(pm, r, theme::bg_sunken());
    let frac = (visible / total).clamp(0.05, 1.0);
    let thumb_h = (r.height() * frac).max(theme::px(24.0));
    let max_off = (total - visible).max(1.0);
    let t = (offset / max_off).clamp(0.0, 1.0);
    let ty = r.top() + (r.height() - thumb_h) * t;
    fill_rect(pm, rect(r.left(), ty, r.width(), thumb_h), theme::border_strong());
}

/// 점이 사각형 안에 있는지. 컨트롤 히트테스트.
pub fn hit(r: SkRect, x: f32, y: f32) -> bool {
    x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom()
}
