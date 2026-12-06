//! 오른쪽 클릭 메뉴.
//!
//! GTK를 쓰지 않으므로 메뉴도 직접 그린다. 창 관리자를 거치지 않는
//! (`override_redirect`) 작은 창을 띄우고, 포인터를 잡아 바깥을 누르면
//! 닫는다 — 메뉴라는 것이 결국 그 두 가지다.
//!
//! 트레이 메뉴는 여기 해당하지 않는다. 그쪽은 StatusNotifierItem 규약에
//! 따라 **데스크톱이 그린다**(`tray.rs`). 같은 모양으로 맞추려 들면
//! 데스크톱 테마와 어긋나서 오히려 이상해진다.

use std::time::Duration;

use qc_core::image::Rect;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::{Event, Key, Surface, Ui, WindowId, WindowKind, WindowOptions};

pub struct Item {
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    /// 오른쪽에 흐리게 적는 단축키 안내.
    pub accel: String,
}

impl Item {
    pub fn new(label: impl Into<String>) -> Item {
        Item { label: label.into(), enabled: true, separator: false, accel: String::new() }
    }
    pub fn accel(mut self, a: impl Into<String>) -> Item {
        self.accel = a.into();
        self
    }
    pub fn enabled(mut self, on: bool) -> Item {
        self.enabled = on;
        self
    }
    pub fn sep() -> Item {
        Item { label: String::new(), enabled: false, separator: true, accel: String::new() }
    }
}

fn item_h() -> f32 { theme::px(28.0) }
fn sep_h() -> f32 { theme::px(9.0) }
fn pad_v() -> f32 { theme::px(6.0) }
fn pad_h() -> f32 { theme::px(14.0) }

/// 메뉴를 띄우고 고를 때까지 돈다. 고른 항목의 번호(구분선 포함 인덱스),
/// 취소하면 `None`.
pub fn run(
    ui: &mut Ui,
    fonts: &SharedFonts,
    items: &[Item],
    at: (i32, i32),
) -> Option<usize> {
    let size = theme::font_size();
    let mut width: f32 = theme::px(120.0);
    let mut height = pad_v() * 2.0;
    for it in items {
        if it.separator {
            height += sep_h();
            continue;
        }
        height += item_h();
        let mut w0 = fonts.measure(&it.label, size, false) + pad_h() * 2.0;
        if !it.accel.is_empty() {
            w0 += fonts.measure(&it.accel, theme::font_size_small(), false) + theme::px(26.0);
        }
        width = width.max(w0);
    }

    // 화면 밖으로 넘어가면 반대쪽으로 붙인다.
    let screen = ui.screen_rect();
    let mut x = at.0;
    let mut y = at.1;
    if x + width as i32 > screen.right {
        x = (at.0 - width as i32).max(screen.left);
    }
    if y + height as i32 > screen.bottom {
        y = (at.1 - height as i32).max(screen.top);
    }

    let rect = Rect::from_xywh(x, y, width as i32, height as i32);
    let window = ui
        .create_window(WindowOptions::new(WindowKind::Popup, rect, "quriCapture 메뉴"))
        .ok()?
        .id();
    // 메뉴 테두리를 1px 로 직접 긋는다. Windows 11 이 WS_POPUP 네 귀퉁이를
    // 깎아 버리면 그 테두리가 모서리에서 잘려 바탕이 비친다.
    ui.set_square_corners(window);
    ui.show(window);

    // 바깥을 눌렀을 때도 알아야 하므로 입력을 독차지한다. 못 잡으면
    // 바깥 클릭을 못 보지만 메뉴 자체는 쓸 수 있으니 접지는 않는다.
    if !ui.grab_input(window) {
        qc_core::qc_warn!("메뉴가 입력을 잡지 못했습니다 — 다른 프로그램이 쥐고 있습니다");
    }
    ui.raise(window);

    let mut hover: Option<usize> = None;
    let mut result: Option<usize> = None;
    redraw(ui, window, fonts, items, hover);

    // 메뉴를 **누름(press)으로 연다.** 그 뗌(release)이 곧장 우리에게
    // 오는데, 그것을 고른 것으로 치면 메뉴가 뜨자마자 닫힌다.
    //
    // 그래서 두 가지를 다 받는다.
    //   · 누르고 끌어서 떼기 — 떼는 자리의 항목을 고른다
    //   · 눌렀다 바로 떼기 — 메뉴가 떠 있고, 다음 누름이 고른다
    //
    // 가르는 기준은 "메뉴 안에서 눌린 적이 있는가"와 "연 지 얼마나
    // 됐는가"다. 연 직후의 뗌은 메뉴를 연 그 클릭의 꼬리로 본다.
    let opened = std::time::Instant::now();
    let mut pressed_inside = false;

    let waker = qc_core::common::Waker::new();
    loop {
        // 메뉴도 입력을 잡는다. 종료 신호가 오면 고르던 것을 버리고 접는다.
        if crate::terminating() {
            result = None;
            break;
        }
        let Some(event) = ui.poll_event() else {
            if let Some(w) = &waker {
                ui.wait(w, Some(Duration::from_millis(50)));
            }
            continue;
        };

        // 메뉴 안인지 가리려면 **창 번호와 좌표를 함께** 봐야 한다.
        //
        // 포인터를 잡고 있으면(owner_events) 이벤트가 세 갈래로 온다.
        //
        //   메뉴 위       창 = 메뉴, 좌표 = 메뉴 기준      → 안
        //   우리 다른 창  창 = 그 창, 좌표 = 그 창 기준    → 밖
        //   남의 창       창 = 메뉴, 좌표 = 메뉴 기준(밖)  → 밖
        //
        // 좌표만 보면 가운데 갈래가 틀린다. 히스토리 창 위에서 움직인
        // 좌표가 우연히 메뉴 크기 안에 들어오면 **엉뚱한 항목에 불이
        // 들어온다.** 실제로 그렇게 보였다.
        let inside = |w: WindowId, px: f32, py: f32| {
            w == window && px >= 0.0 && py >= 0.0 && px < width && py < height
        };

        match event {
            Event::Expose { .. } => redraw(ui, window, fonts, items, hover),

            Event::MouseMove { window: w, x: px, y: py, .. } => {
                let h = if inside(w, px, py) { item_at(items, px, py, width) } else { None };
                if h != hover {
                    hover = h;
                    redraw(ui, window, fonts, items, hover);
                }
            }

            Event::MouseDown { window: w, x: px, y: py, .. } => {
                if !inside(w, px, py) {
                    break; // 바깥을 눌렀다 = 취소
                }
                pressed_inside = true;
            }

            Event::MouseUp { window: w, x: px, y: py, .. } => {
                // 메뉴를 연 그 클릭의 뗌이면 무시한다.
                if !pressed_inside && opened.elapsed() < Duration::from_millis(300) {
                    continue;
                }
                if inside(w, px, py) {
                    result = item_at(items, px, py, width);
                }
                break;
            }

            Event::KeyDown { key, .. } => match key {
                Key::Escape => break,
                Key::Enter => {
                    result = hover;
                    break;
                }
                Key::Up | Key::Down => {
                    let dir: i32 = if key == Key::Up { -1 } else { 1 };
                    hover = step(items, hover, dir);
                    redraw(ui, window, fonts, items, hover);
                }
                _ => {}
            },

            // 다른 창이 포커스를 가져갔다 — 접는다. **우리 창의 것만**
            // 본다. 메뉴를 띄우면 그 전에 포커스를 쥐고 있던 창도
            // FocusOut 을 받는데, 그것까지 세면 뜨자마자 닫힌다.
            Event::FocusLost { window: w } if w == window => break,

            _ => {}
        }
    }

    ui.release_input();
    ui.destroy_window(window);
    result
}

fn item_rects(items: &[Item], width: f32) -> Vec<(usize, f32, f32)> {
    let mut out = Vec::new();
    let mut y = pad_v();
    for (i, it) in items.iter().enumerate() {
        if it.separator {
            y += sep_h();
            continue;
        }
        out.push((i, y, item_h()));
        y += item_h();
    }
    let _ = width;
    out
}

fn item_at(items: &[Item], _x: f32, y: f32, width: f32) -> Option<usize> {
    item_rects(items, width)
        .into_iter()
        .find(|(i, top, h)| y >= *top && y < top + h && items[*i].enabled)
        .map(|(i, _, _)| i)
}

fn step(items: &[Item], from: Option<usize>, dir: i32) -> Option<usize> {
    let usable: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| !it.separator && it.enabled)
        .map(|(i, _)| i)
        .collect();
    if usable.is_empty() {
        return None;
    }
    let pos = from.and_then(|f| usable.iter().position(|&u| u == f));
    let next = match pos {
        Some(p) => ((p as i32 + dir).rem_euclid(usable.len() as i32)) as usize,
        None if dir > 0 => 0,
        None => usable.len() - 1,
    };
    Some(usable[next])
}

/// 표면을 꺼내 그리고 올린다.
///
/// 픽스맵을 잠시 떼어 내는 것은 빌림 때문이다 — `ui.surface()` 가 `ui` 를
/// 빌리고 있으면 그리는 동안 `ui` 를 못 쓴다.
fn redraw(ui: &mut Ui, window: WindowId, fonts: &SharedFonts, items: &[Item], hover: Option<usize>) {
    let Some(surface) = ui.surface(window) else { return };
    draw(surface, fonts, items, hover);
    surface.present_all();
}

fn draw(surface: &mut Surface, fonts: &SharedFonts, items: &[Item], hover: Option<usize>) {
    let width = surface.width() as f32;
    let height = surface.height() as f32;
    let pm = surface.pixmap();
    pm.fill(theme::rgba(0, 0, 0, 0));

    let all = w::rect(0.0, 0.0, width, height);
    w::fill_rect(pm, all, theme::rgb(0x27, 0x29, 0x2E));
    w::stroke_rect(pm, all, theme::border_strong(), 1.0);

    let size = theme::font_size();
    let m = fonts.metrics(size, false);
    let mut y = pad_v();
    for (i, it) in items.iter().enumerate() {
        if it.separator {
            w::separator(pm, pad_h() * 0.6, width - pad_h() * 0.6, y + sep_h() / 2.0);
            y += sep_h();
            continue;
        }
        if hover == Some(i) {
            w::fill_rect(pm, w::rect(theme::px(4.0), y, width - theme::px(8.0), item_h()), theme::accent());
        }
        let fg = if !it.enabled {
            theme::text_faint()
        } else if hover == Some(i) {
            theme::text_on_accent()
        } else {
            theme::text()
        };
        let ty = y + item_h() / 2.0 - (m.ascent + m.descent) / 2.0 + m.ascent;
        fonts.draw(pm, &it.label, pad_h(), ty, size, false, fg);
        if !it.accel.is_empty() {
            let s = theme::font_size_small();
            let aw = fonts.measure(&it.accel, s, false);
            let afg = if hover == Some(i) { theme::with_alpha(theme::text_on_accent(), 0.75) } else { theme::text_faint() };
            fonts.draw(pm, &it.accel, width - pad_h() - aw, ty, s, false, afg);
        }
        y += item_h();
    }
}
