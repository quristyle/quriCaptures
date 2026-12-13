//! 툴바 아이콘. Windows 판 `EditorWindow::DrawIcon`을 그대로 옮긴 것.
//!
//! 글꼴 글리프를 쓰지 않는다. 처음에는 `▭ ◯ ✎` 같은 기호 문자로 찍었는데,
//! 글꼴에 없는 글자가 두부(□)로 나오고 **배포판마다 달랐다.** 어느 글꼴이
//! 깔려 있든 같은 그림이 나와야 하고, Windows 판과도 같아야 하므로
//! 도형으로 직접 그린다. 저쪽이 Direct2D로 하던 일을 여기서는
//! tiny-skia로 한다 — 좌표와 비율은 한 줄씩 맞췄다.
//!
//! 공통 규칙(Windows와 동일):
//!
//! - 버튼 상자에서 `8 * scale`만큼 안으로 들어간 `in` 사각형에 그린다
//! - 선 굵기는 `1.6 * scale`
//! - 글자가 들어가는 둘은(`T`, 번호) 상자 한가운데에 굵게 놓는다

use qc_core::render::{theme, widgets as w, SharedFonts};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect as SkRect, Transform};

/// 어떤 그림을 그릴지. 툴바 항목과 1:1로 대응한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Select,
    Rectangle,
    FilledRectangle,
    Ellipse,
    FilledEllipse,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Number,
    /// 다음에 찍을 번호를 동그라미 안에 그대로 보여 준다.
    NumberValue(i32),
    Mosaic,
    Blur,
    Crop,
    Ocr,
    RotateLeft,
    RotateRight,
    Undo,
    Redo,
    Copy,
    Save,
    SaveAs,
}

pub fn draw(pm: &mut Pixmap, fonts: &SharedFonts, icon: Icon, box_: SkRect, color: Color, scale: f32) {
    // 여백과 선 굵기를 **상자 크기에 비례**시킨다.
    //
    // 전에는 `8.0 * scale` 로 못 박아 두었다. 그러면 단추를 줄여도 여백은
    // 그대로라 아이콘만 혼자 쪼그라들고, 단추를 키우면 아이콘이 상자를
    // 꽉 채워 답답해진다. 실제로 "툴바 아이콘이 너무 크다"는 말이 나왔을 때
    // `btn()` 만 줄여서는 비율이 맞지 않았다.
    //
    // 0.27 은 전에 쓰던 비율 그대로다 — 단추 30px(배율 1.23 에서 36.9px)에
    // 여백 9.84px 이 0.267 이었다. 지금 크기에서 보이는 모양은 그대로 두고
    // **크기만 따라오게** 하는 것이 목적이다.
    let side = box_.width().min(box_.height()).max(1.0);
    let inset = side * 0.27;
    let l = box_.left() + inset;
    let t = box_.top() + inset;
    let r = box_.right() - inset;
    let b = box_.bottom() - inset;
    let (iw, ih) = ((r - l).max(1.0), (b - t).max(1.0));
    let cx = (box_.left() + box_.right()) * 0.5;
    let cy = (box_.top() + box_.bottom()) * 0.5;
    // 선 굵기도 같이 따라간다. 작아진 아이콘에 굵기만 그대로면 뭉개진다.
    let sw = (side * 0.043).max(1.0);
    let _ = scale;

    // 상자 한가운데에 글자를 놓는다. Windows의 `text_icon`과 같은 자리.
    //
    // `cap_px`는 **눈에 보이는 글자 높이**다. Windows는 DirectWrite 글자
    // 크기를 그대로 적었지만, 그 수를 그대로 옮기면 Noto Sans CJK에서는
    // 한참 작게 나온다(em 상자가 한자를 담느라 크다). 그려진 높이를
    // 기준으로 역산해야 두 판이 같아진다.
    let text_icon = |pm: &mut Pixmap, glyph: &str, cap_px: f32| {
        let first = glyph.chars().next().unwrap_or('0');
        let size = fonts.size_for_glyph_height(first, cap_px * scale, true);
        let tw = fonts.measure(glyph, size, true);
        // 세로 가운데는 ascent/descent가 아니라 **그려진 높이**로 맞춘다.
        // 숫자·대문자는 baseline 위로만 올라가므로 그 절반을 내리면 된다.
        fonts.draw(pm, glyph, cx - tw / 2.0, cy + cap_px * scale / 2.0, size, true, color);
    };

    match icon {
        // 커서 모양 삼각형. 네 점을 이어 채운다.
        Icon::Select => {
            let mut pb = PathBuilder::new();
            pb.move_to(l, t);
            pb.line_to(l, b);
            pb.line_to(l + iw * 0.35, b - ih * 0.30);
            pb.line_to(r, t + ih * 0.55);
            pb.close();
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(color);
                paint.anti_alias = true;
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }

        Icon::Rectangle => w::stroke_rect(pm, w::rect(l, t, iw, ih), color, sw),

        // 속을 채운 사각형. 테두리만 그리는 쪽과 한눈에 구분돼야 하므로
        // 안쪽을 통째로 칠한다.
        Icon::FilledRectangle => w::fill_rect(pm, w::rect(l, t, iw, ih), color),

        Icon::Ellipse => w::stroke_ellipse(pm, w::rect(l, t, iw, ih), color, sw),

        Icon::FilledEllipse => w::fill_ellipse(pm, w::rect(l, t, iw, ih), color),

        Icon::Line => w::line(pm, l, b, r, t, color, sw),

        // 선 하나에 짧은 꺾쇠 둘. 화살촉을 따로 채우지 않는 것이 Windows 판이다.
        Icon::Arrow => {
            w::line(pm, l, b, r, t, color, sw);
            w::line(pm, r, t, r - 5.0 * scale, t, color, sw);
            w::line(pm, r, t, r, t + 5.0 * scale, color, sw);
        }

        // 꺾인 선 두 개로 연필 모양.
        Icon::Pen => {
            w::line(pm, l, b, l + ih * 0.4, t, color, sw);
            w::line(pm, l + ih * 0.4, t, r, b - ih * 0.3, color, sw);
        }

        // 가로로 누운 반투명 막대.
        Icon::Highlighter => {
            w::fill_rect(
                pm,
                w::rect(l, cy - 3.0 * scale, iw, 6.0 * scale),
                theme::with_alpha(color, color.alpha() * 0.55),
            );
        }

        Icon::Text => text_icon(pm, "T", 10.5),

        Icon::Number => {
            w::stroke_ellipse(pm, w::rect(l, t, iw, ih), color, sw);
            text_icon(pm, "1", 7.0);
        }

        // 두 자리도 동그라미 안에 들어가야 한다.
        Icon::NumberValue(n) => {
            let rr = (box_.right() - box_.left()) * 0.36;
            let ry = (box_.bottom() - box_.top()) * 0.36;
            w::stroke_ellipse(pm, w::rect(cx - rr, cy - ry, rr * 2.0, ry * 2.0), color, sw);
            let text = n.to_string();
            text_icon(pm, &text, if text.chars().count() > 1 { 6.3 } else { 7.7 });
        }

        // 3×3 바둑판에서 한 칸 걸러 채운다.
        Icon::Mosaic => {
            let cell = iw / 3.0;
            let cellh = ih / 3.0;
            for row in 0..3 {
                for col in 0..3 {
                    if (row + col) % 2 != 0 {
                        continue;
                    }
                    w::fill_rect(
                        pm,
                        w::rect(l + col as f32 * cell, t + row as f32 * cellh, cell, cellh),
                        color,
                    );
                }
            }
        }

        // 옅은 동심원 셋. 겹치면서 가운데가 진해져 번진 것처럼 보인다.
        Icon::Blur => {
            let rad = iw * 0.5;
            let faint = theme::with_alpha(color, color.alpha() * 0.30);
            for i in (1..=3).rev() {
                let f = i as f32 / 3.0;
                w::fill_ellipse(pm, w::rect(cx - rad * f, cy - rad * f, rad * f * 2.0, rad * f * 2.0), faint);
            }
        }

        // 자르기 표시 — 어긋난 두 쌍의 선.
        Icon::Crop => {
            let o = 3.0 * scale;
            w::line(pm, l + o, t, l + o, b - o, color, sw);
            w::line(pm, l, b - o, r - o, b - o, color, sw);
            w::line(pm, r - o, t + o, r - o, b, color, sw);
            w::line(pm, l + o, t + o, r, t + o, color, sw);
        }

        // 텍스트 추출(OCR) — 네 모서리 프레임 안에 글줄 셋.
        Icon::Ocr => {
            let c = (iw.min(ih) * 0.28).max(2.0);
            // 왼위 · 오른위 · 왼아래 · 오른아래 꺾쇠
            w::line(pm, l, t, l + c, t, color, sw);
            w::line(pm, l, t, l, t + c, color, sw);
            w::line(pm, r - c, t, r, t, color, sw);
            w::line(pm, r, t, r, t + c, color, sw);
            w::line(pm, l, b - c, l, b, color, sw);
            w::line(pm, l, b, l + c, b, color, sw);
            w::line(pm, r, b - c, r, b, color, sw);
            w::line(pm, r - c, b, r, b, color, sw);
            // 안쪽 글줄(위·가운데·아래 — 마지막 줄은 조금 짧게)
            let tx0 = l + iw * 0.22;
            let tx1 = r - iw * 0.22;
            let tx_short = l + iw * 0.60;
            w::line(pm, tx0, t + ih * 0.32, tx1, t + ih * 0.32, color, sw);
            w::line(pm, tx0, cy, tx1, cy, color, sw);
            w::line(pm, tx0, b - ih * 0.32, tx_short, b - ih * 0.32, color, sw);
        }

        // 반원 호 + 끝에 방향 꺾쇠.
        Icon::RotateLeft | Icon::RotateRight => {
            let left = icon == Icon::RotateLeft;
            let rad = iw * 0.5;
            arc_top(pm, cx, cy, rad, color, sw);
            let tipx = if left { cx - rad } else { cx + rad };
            let d = 4.0 * scale;
            let dx = if left { d } else { -d };
            w::line(pm, tipx, cy, tipx + dx, cy - d, color, sw);
            w::line(pm, tipx, cy, tipx + dx, cy + d, color, sw);
        }

        // 가로선 + 한쪽 끝의 화살촉.
        Icon::Undo | Icon::Redo => {
            let undo = icon == Icon::Undo;
            let d = 4.0 * scale;
            let tipx = if undo { l } else { r };
            let dx = if undo { d } else { -d };
            w::line(pm, l, cy, r, cy, color, sw);
            w::line(pm, tipx, cy, tipx + dx, cy - d, color, sw);
            w::line(pm, tipx, cy, tipx + dx, cy + d, color, sw);
        }

        // 겹친 사각형 둘.
        Icon::Copy => {
            let o = 3.0 * scale;
            w::stroke_rect(pm, w::rect(l, t, iw - o, ih - o), color, sw);
            w::stroke_rect(pm, w::rect(l + o, t + o, iw - o, ih - o), color, sw);
        }

        // 아래로 향한 화살표 + 바닥선.
        Icon::Save => {
            let d = 4.0 * scale;
            w::line(pm, cx, t, cx, b - d, color, sw);
            w::line(pm, cx, b - d, cx - d, b - d * 2.0, color, sw);
            w::line(pm, cx, b - d, cx + d, b - d * 2.0, color, sw);
            w::line(pm, l, b, r, b, color, sw);
        }

        // 저장 아이콘을 왼쪽으로 밀고 점 세 개를 붙였다 — 창이 하나 더
        // 뜬다는 뜻의 흔한 표시다.
        Icon::SaveAs => {
            let d = 3.5 * scale;
            let ax = cx - 2.5 * scale;
            w::line(pm, ax, t, ax, b - d, color, sw);
            w::line(pm, ax, b - d, ax - d, b - d * 2.0, color, sw);
            w::line(pm, ax, b - d, ax + d, b - d * 2.0, color, sw);
            w::line(pm, l, b, r, b, color, sw);
            let dot = 1.1 * scale;
            for i in 0..3 {
                let dy = t + dot + i as f32 * dot * 3.2;
                w::fill_ellipse(pm, w::rect(r - dot, dy - dot, dot * 2.0, dot * 2.0), color);
            }
        }

    }
}

/// 위쪽 반원. Direct2D의 `AddArc(…, CLOCKWISE, SMALL)`과 같은 모양을
/// 점으로 쪼개 그린다. 호 하나뿐이라 베지어로 근사할 값을 못 한다.
fn arc_top(pm: &mut Pixmap, cx: f32, cy: f32, radius: f32, color: Color, width: f32) {
    const STEPS: usize = 24;
    let mut pb = PathBuilder::new();
    for i in 0..=STEPS {
        // θ: π → 0 (왼쪽 끝에서 위를 지나 오른쪽 끝으로)
        let th = std::f32::consts::PI * (1.0 - i as f32 / STEPS as f32);
        let (x, y) = (cx + radius * th.cos(), cy - radius * th.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        let mut st = tiny_skia::Stroke::default();
        st.width = width;
        st.line_cap = tiny_skia::LineCap::Round;
        st.line_join = tiny_skia::LineJoin::Round;
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pm.stroke_path(&path, &paint, &st, Transform::identity(), None);
    }
}
