//! **우리가 그리는** 작은 대화상자 — 확인과 알림.
//!
//! 전에는 OS 것을 썼다(Windows `MessageBoxW`, 유닉스 `zenity`). 동작은
//! 멀쩡했지만 **프로그램 한가운데서 혼자 다른 프로그램처럼 보였다.**
//! 편집 창은 장식을 떼고 테두리까지 우리가 그리는데, 닫으려고 하면
//! Win32 회색 상자가 뜨고 단추에는 밑줄 친 `예(Y)` 가 붙었다.
//!
//! ## 파일 고르기는 왜 그대로 두나
//!
//! 저장 위치를 고르는 창은 OS 것을 계속 쓴다. 그쪽은 모양이 아니라
//! **기능**이다 — 최근에 간 자리, 즐겨찾기, 네트워크 드라이브, 파일 이름
//! 자동 완성, 한글 입력기. 우리가 그려서 더 나아질 수 있는 종류가 아니고,
//! 어설프게 흉내 내면 "이 프로그램은 내 폴더를 못 찾는다" 가 된다.
//!
//! ## 모달을 어떻게 잡나
//!
//! 입력을 독차지하지 **않는다**(`grab_input`). 메뉴는 바깥을 누르면 닫혀야
//! 해서 포인터를 잡지만, 대화상자는 반대다 — 바깥을 눌러도 닫히지 않아야
//! 하고, 그동안 다른 프로그램은 평소대로 쓸 수 있어야 한다. 포인터를
//! 잡으면 OS 전체의 마우스가 이 창으로 빨려 든다.
//!
//! 대신 창을 **맨 위에** 두고 포커스를 받는다. 부른 쪽은 이 함수 안에서
//! 멈춰 있으므로 그 창은 그동안 아무것도 처리하지 못한다 — 그것이 곧
//! 모달이다.
//!
//! ## 자리는 화면 좌표로 가린다
//!
//! 마우스가 어느 단추 위인지는 **화면 좌표**로 판정한다. 이벤트에 실려
//! 오는 창 번호와 창 기준 좌표를 믿으면 안 된다 — 부른 쪽이 마우스를
//! 쥐고 있을 수 있기 때문이다(`grab_input`). 편집 창은 선을 그을 때
//! 포인터를 잡는데, 그 상태로 확인 창을 띄우면 클릭이 전부 편집 창
//! 번호로 들어와서 **단추가 눌리지 않는다.** 실제로 그렇게 났다.
//! 오른쪽 클릭 메뉴(`quri-capture/popup.rs`)가 같은 자리에서 같은 답을
//! 쓰고 있다.

use qc_core::image::Rect;
use qc_core::render::{theme, widgets as w, SharedFonts};

use crate::{Event, Key, Ui, WindowId, WindowKind, WindowOptions};

/// 단추 하나.
struct Choice<'a> {
    label: &'a str,
    style: w::ButtonStyle,
}

/// 대화상자 한 벌에 들어가는 것 전부.
struct Spec<'a> {
    title: &'a str,
    text: &'a str,
    choices: &'a [Choice<'a>],
    /// Esc 로 닫거나 창이 사라졌을 때 고른 것으로 칠 자리.
    fallback: usize,
    error: bool,
}

/// 예/아니요를 묻는다. 「예」를 골랐으면 `true`.
///
/// `over` 를 주면 그 창 한가운데에 띄운다. 없으면 커서가 있는 모니터
/// 한가운데다.
pub fn confirm(
    ui: &mut Ui,
    fonts: &SharedFonts,
    over: Option<WindowId>,
    title: &str,
    text: &str,
    yes: &str,
    no: &str,
) -> bool {
    let choices = [
        Choice { label: yes, style: w::ButtonStyle { accent: true, ..Default::default() } },
        Choice { label: no, style: w::ButtonStyle::default() },
    ];
    // 기본값은 **아니요**다. Esc 로 닫거나 창이 사라지면 "하지 않는다" 로
    // 가야 한다 — 묻는 것이 대개 되돌릴 수 없는 일이라서다.
    run(ui, fonts, over, Spec { title, text, choices: &choices, fallback: 1, error: false }) == 0
}

/// 알리고 「확인」 하나만 받는다.
pub fn message(
    ui: &mut Ui,
    fonts: &SharedFonts,
    over: Option<WindowId>,
    title: &str,
    text: &str,
    error: bool,
) {
    let choices =
        [Choice { label: "확인", style: w::ButtonStyle { accent: true, ..Default::default() } }];
    run(ui, fonts, over, Spec { title, text, choices: &choices, fallback: 0, error });
}

// ---------------------------------------------------------------------------

fn pad() -> f32 { theme::px(22.0) }
fn btn_h() -> f32 { theme::px(32.0) }
fn btn_min_w() -> f32 { theme::px(88.0) }
fn btn_gap() -> f32 { theme::px(8.0) }
fn line_h() -> f32 { theme::px(22.0) }
/// 글이 이보다 넓어지면 줄을 바꾼다.
fn max_text_w() -> f32 { theme::px(420.0) }

/// 고른 단추의 자리. 닫히거나 Esc 면 `fallback`.
fn run(ui: &mut Ui, fonts: &SharedFonts, over: Option<WindowId>, spec: Spec<'_>) -> usize {
    let size = theme::font_size();
    let title_size = theme::font_size_large();
    let choices = spec.choices;

    let lines = wrap(fonts, spec.text, size, max_text_w());
    let mut content_w = fonts.measure(spec.title, title_size, true);
    for l in &lines {
        content_w = content_w.max(fonts.measure(l, size, false));
    }
    let buttons_w: f32 = choices
        .iter()
        .map(|c| (fonts.measure(c.label, size, false) + theme::px(28.0)).max(btn_min_w()))
        .sum::<f32>()
        + btn_gap() * (choices.len().saturating_sub(1)) as f32;

    let width = (content_w.max(buttons_w) + pad() * 2.0).max(theme::px(300.0));
    let height = pad()
        + theme::px(26.0)                       // 제목 줄
        + theme::px(10.0)
        + line_h() * lines.len() as f32
        + theme::px(18.0)
        + btn_h()
        + pad();

    // 부른 창 한가운데. 없으면 커서가 있는 모니터 한가운데.
    let (cx, cy) = match over.map(|wid| ui.window_rect(wid)) {
        Some(r) if !r.is_empty() => ((r.left + r.right) / 2, (r.top + r.bottom) / 2),
        _ => {
            let p = ui.pointer_position();
            let m = ui.monitor_rect_at(p.0, p.1);
            ((m.left + m.right) / 2, (m.top + m.bottom) / 2)
        }
    };
    let screen = ui.monitor_rect_at(cx, cy);
    let x = (cx - width as i32 / 2).clamp(screen.left, (screen.right - width as i32).max(screen.left));
    let y = (cy - height as i32 / 2).clamp(screen.top, (screen.bottom - height as i32).max(screen.top));

    let rect = Rect::from_xywh(x, y, width as i32, height as i32);
    let Ok(window) = ui.create_window(WindowOptions::new(WindowKind::Popup, rect, spec.title)) else {
        return spec.fallback;
    };
    let window = window.id();
    // 네 귀퉁이를 OS 가 깎으면 우리가 그린 테두리가 모서리에서 잘린다.
    ui.set_square_corners(window);
    ui.show(window);
    ui.raise(window);

    let mut st = State { hover: None, pressed: None, focus: 0, lines, error: spec.error };
    let mut result = None;

    let waker = qc_core::common::Waker::new();
    while result.is_none() {
        redraw(ui, window, fonts, &spec, &st, (width, height));

        let Some(event) = ui.poll_event() else {
            if let Some(wk) = &waker {
                ui.wait(wk, Some(std::time::Duration::from_millis(50)));
            }
            continue;
        };

        match event {
            Event::MouseMove { .. } => {
                let at = hit(choices, fonts, ui.pointer_position(), rect, (width, height));
                if at != st.hover {
                    st.hover = at;
                }
            }
            Event::MouseDown { .. } => {
                st.pressed = hit(choices, fonts, ui.pointer_position(), rect, (width, height));
                if let Some(i) = st.pressed {
                    st.focus = i;
                }
            }
            Event::MouseUp { .. } => {
                let at = hit(choices, fonts, ui.pointer_position(), rect, (width, height));
                if let (Some(a), Some(b)) = (at, st.pressed) {
                    if a == b {
                        result = Some(a);
                    }
                }
                st.pressed = None;
            }
            Event::KeyDown { key, .. } => match key {
                Key::Escape => result = Some(spec.fallback),
                Key::Enter => result = Some(st.focus),
                Key::Left | Key::Up => st.focus = st.focus.saturating_sub(1),
                Key::Right | Key::Down | Key::Tab => {
                    st.focus = (st.focus + 1).min(choices.len() - 1)
                }
                _ => {}
            },
            // 창 관리자가 닫으라고 하면 "하지 않는다" 로 간다.
            Event::CloseRequested { window: w_ } if w_ == window => result = Some(spec.fallback),
            _ => {}
        }
    }

    ui.destroy_window(window);
    result.unwrap_or(spec.fallback)
}

struct State {
    hover: Option<usize>,
    pressed: Option<usize>,
    /// 키보드가 가리키는 단추. Enter 가 이것을 누른다.
    focus: usize,
    lines: Vec<String>,
    error: bool,
}

/// 단추들의 자리. 오른쪽 아래에 차례로 붙인다.
fn button_rects(
    choices: &[Choice<'_>],
    fonts: &SharedFonts,
    (width, height): (f32, f32),
) -> Vec<tiny_skia::Rect> {
    let size = theme::font_size();
    let widths: Vec<f32> = choices
        .iter()
        .map(|c| (fonts.measure(c.label, size, false) + theme::px(28.0)).max(btn_min_w()))
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + btn_gap() * (choices.len().saturating_sub(1)) as f32;
    let mut x = width - pad() - total;
    let y = height - pad() - btn_h();
    let mut out = Vec::new();
    for bw in widths {
        out.push(w::rect(x, y, bw, btn_h()));
        x += bw + btn_gap();
    }
    out
}

/// 화면 좌표 `at` 이 어느 단추 위인가. 창 밖이면 `None`.
fn hit(
    choices: &[Choice<'_>],
    fonts: &SharedFonts,
    at: (i32, i32),
    rect: Rect,
    size: (f32, f32),
) -> Option<usize> {
    if !rect.contains(at.0, at.1) {
        return None;
    }
    let (x, y) = ((at.0 - rect.left) as f32, (at.1 - rect.top) as f32);
    button_rects(choices, fonts, size)
        .into_iter()
        .position(|r| w::hit(r, x, y))
}

fn redraw(
    ui: &mut Ui,
    window: WindowId,
    fonts: &SharedFonts,
    spec: &Spec<'_>,
    st: &State,
    (width, height): (f32, f32),
) {
    let rects = button_rects(spec.choices, fonts, (width, height));
    let Some(surface) = ui.surface(window) else { return };
    let pm = surface.pixmap();

    let all = w::rect(0.0, 0.0, width, height);
    w::fill_rect(pm, all, theme::bg());
    w::stroke_rect(pm, all, theme::border_strong(), 1.0);

    let size = theme::font_size();
    let title_size = theme::font_size_large();
    let m = fonts.metrics(title_size, true);
    let mut y = pad() + m.ascent;
    fonts.draw(
        pm,
        spec.title,
        pad(),
        y,
        title_size,
        true,
        if st.error { theme::danger() } else { theme::text() },
    );
    y += theme::px(10.0) + theme::px(26.0) - m.ascent;

    let bm = fonts.metrics(size, false);
    for line in &st.lines {
        fonts.draw(pm, line, pad(), y + bm.ascent, size, false, theme::text_dim());
        y += line_h();
    }

    for (i, (c, r)) in spec.choices.iter().zip(rects).enumerate() {
        let state = if st.pressed == Some(i) {
            w::State::Pressed
        } else if st.hover == Some(i) {
            w::State::Hover
        } else {
            w::State::Normal
        };
        w::button(pm, fonts, r, c.label, state, &c.style);
        // 키보드가 가리키는 단추에 테두리 한 줄. 눌리는 것이 어느 것인지
        // 보이지 않으면 Enter 를 누르기가 겁난다.
        if st.focus == i && st.hover.is_none() {
            w::stroke_rounded(pm, r, theme::radius(), theme::text(), 1.4);
        }
    }

    surface.present_all();
}

/// 폭에 맞춰 줄을 나눈다. `\n` 은 그대로 지키고, 그보다 긴 줄만 더 나눈다.
fn wrap(fonts: &SharedFonts, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split('\n') {
        if fonts.measure(raw, size, false) <= max_w {
            out.push(raw.to_string());
            continue;
        }
        let mut line = String::new();
        for word in raw.split_inclusive(' ') {
            let candidate = format!("{line}{word}");
            if !line.is_empty() && fonts.measure(&candidate, size, false) > max_w {
                out.push(line.trim_end().to_string());
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            out.push(line.trim_end().to_string());
        }
    }
    out
}
