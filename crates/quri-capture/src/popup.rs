//! 오른쪽 클릭 메뉴.
//!
//! GTK를 쓰지 않으므로 메뉴도 직접 그린다. 창 관리자를 거치지 않는
//! (`override_redirect`) 작은 창을 띄우고, 포인터를 잡아 바깥을 누르면
//! 닫는다 — 메뉴라는 것이 결국 그 두 가지다.
//!
//! 트레이 메뉴는 여기 해당하지 않는다. 그쪽은 StatusNotifierItem 규약에
//! 따라 **데스크톱이 그린다**(`tray.rs`). 같은 모양으로 맞추려 들면
//! 데스크톱 테마와 어긋나서 오히려 이상해진다.
//!
//! ## 하위 메뉴
//!
//! 항목에 [`Item::submenu`] 로 자식을 달면 **창을 하나 더 띄워** 오른쪽에
//! 붙인다. 한 창 안에 ㄱ 자로 그리는 길은 없다 — Windows 의 팝업 창은
//! 레이어드가 아니라 픽셀 단위로 투명해지지 않아서, 비는 자리가 검게 남는다.
//!
//! 창이 둘이 되면 "이 이벤트가 메뉴 안인가"를 **창 번호로 가릴 수 없다.**
//! 두 OS 가 입력을 잡는 방식이 달라서 같은 손짓이 서로 다른 창 번호로 온다
//! (X11 은 포인터가 있는 우리 창, Windows 는 캡처를 쥔 창). 그래서 자리
//! 판정은 전부 **화면 좌표**로 한다 — 창이 몇이든, 어느 창이 이벤트를 받든
//! 답이 하나다.
//!
//! 그 좌표는 **이벤트가 들고 온 것**(`Event::MouseDown::screen`)을 쓴다.
//! 그때그때 포인터를 물어보면(`Ui::pointer_position`) XWayland 에서 무너진다
//! — 패널의 트레이 아이콘은 데스크톱이 버튼 이벤트를 지어내 보내므로 X
//! 포인터가 그리로 움직이지 않고, 메뉴가 엉뚱한 자리에 떠서 다가가는 순간
//! "바깥을 눌렀다"로 읽혀 닫혔다.

use std::time::{Duration, Instant};

use qc_core::image::Rect;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::{Event, Key, Surface, Ui, WindowId, WindowKind, WindowOptions};

pub struct Item {
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    /// 오른쪽에 흐리게 적는 단축키 안내.
    pub accel: String,
    /// 하위 메뉴. 비어 있지 않으면 이 항목은 고를 수 없고, 가리키면
    /// 오른쪽에 창이 하나 더 열린다.
    pub children: Vec<Item>,
}

impl Item {
    pub fn new(label: impl Into<String>) -> Item {
        Item {
            label: label.into(),
            enabled: true,
            separator: false,
            accel: String::new(),
            children: Vec::new(),
        }
    }
    pub fn accel(mut self, a: impl Into<String>) -> Item {
        self.accel = a.into();
        self
    }
    pub fn enabled(mut self, on: bool) -> Item {
        self.enabled = on;
        self
    }
    pub fn submenu(mut self, items: Vec<Item>) -> Item {
        self.children = items;
        self
    }
    pub fn sep() -> Item {
        Item {
            label: String::new(),
            enabled: false,
            separator: true,
            accel: String::new(),
            children: Vec::new(),
        }
    }
}

/// 하위 메뉴가 있다는 표시.
const ARROW: &str = "›";

fn item_h() -> f32 { theme::px(28.0) }
fn sep_h() -> f32 { theme::px(9.0) }
fn pad_v() -> f32 { theme::px(6.0) }
fn pad_h() -> f32 { theme::px(14.0) }

/// 메뉴를 띄우고 고를 때까지 돈다. 고른 항목의 번호(구분선 포함 인덱스),
/// 취소하면 `None`.
///
/// 하위 메뉴가 없는 메뉴에 쓴다. 자식이 달린 메뉴라면 [`run_path`] 로
/// 어느 자식을 골랐는지까지 받아야 한다.
pub fn run(ui: &mut Ui, fonts: &SharedFonts, items: &[Item], at: (i32, i32)) -> Option<usize> {
    match run_path(ui, fonts, items, at)?.as_slice() {
        [i] => Some(*i),
        _ => None,
    }
}

/// 고른 자리. 윗줄에서 골랐으면 `[자리]`, 하위 메뉴에서 골랐으면
/// `[부모 자리, 자식 자리]`. 취소하면 `None`.
pub fn run_path(
    ui: &mut Ui,
    fonts: &SharedFonts,
    items: &[Item],
    at: (i32, i32),
) -> Option<Vec<usize>> {
    let (width, height) = measure(fonts, items);

    // 화면 밖으로 넘어가면 반대쪽으로 붙인다. 기준은 **가상 화면 전체가
    // 아니라 누른 자리의 모니터**다. 전체를 기준으로 삼으면 오른쪽에 다른
    // 모니터가 붙어 있을 때 메뉴가 거기까지 흘러 두 화면에 걸친다.
    let screen = ui.monitor_rect_at(at.0, at.1);
    let mut x = at.0;
    let mut y = at.1;
    if x + width as i32 > screen.right {
        x = (at.0 - width as i32).max(screen.left);
    }
    if y + height as i32 > screen.bottom {
        y = (at.1 - height as i32).max(screen.top);
    }

    let rect = Rect::from_xywh(x, y, width as i32, height as i32);
    let window = create(ui, rect)?;
    ui.show(window);

    // 바깥을 눌렀을 때도 알아야 하므로 입력을 독차지한다. 못 잡으면
    // 바깥 클릭을 못 보지만 메뉴 자체는 쓸 수 있으니 접지는 않는다.
    if !ui.grab_input(window) {
        qc_core::qc_warn!("메뉴가 입력을 잡지 못했습니다 — 다른 프로그램이 쥐고 있습니다");
    }
    ui.raise(window);

    let mut root = Pane { window, rect, hover: None };
    // 열려 있는 하위 메뉴. 어느 항목의 것인지를 같이 들고 있어야 포인터가
    // 다른 항목으로 넘어갔을 때 바꿔 달 수 있다.
    let mut sub: Option<(usize, Pane)> = None;
    let mut result: Option<Vec<usize>> = None;
    redraw(ui, &root, fonts, items);

    // 메뉴를 **누름(press)으로 연다.** 그 뗌(release)이 곧장 우리에게
    // 오는데, 그것을 고른 것으로 치면 메뉴가 뜨자마자 닫힌다.
    //
    // 그래서 두 가지를 다 받는다.
    //   · 누르고 끌어서 떼기 — 떼는 자리의 항목을 고른다
    //   · 눌렀다 바로 떼기 — 메뉴가 떠 있고, 다음 누름이 고른다
    //
    // 가르는 기준은 "메뉴 안에서 눌린 적이 있는가"와 "연 지 얼마나
    // 됐는가"다. 연 직후의 뗌은 메뉴를 연 그 클릭의 꼬리로 본다.
    let opened = Instant::now();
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

        match event {
            // 어느 창이 다시 그려 달라 하는지는 봐야 한다 — 하위 메뉴가
            // 떠 있으면 창이 둘이다.
            Event::Expose { window: w, .. } => {
                if w == root.window {
                    redraw(ui, &root, fonts, items);
                } else if let Some((i, p)) = &sub {
                    if w == p.window {
                        redraw(ui, p, fonts, &items[*i].children);
                    }
                }
            }

            Event::MouseMove { screen: at, .. } => {
                let (over_sub, over_root) = (
                    sub.as_ref().and_then(|(i, p)| hit(p, &items[*i].children, at)),
                    hit(&root, items, at),
                );

                // 하위 메뉴 위에 있으면 그 안에서만 움직인다. 부모 항목의
                // 불은 켜 둔 채로 — 어디서 나온 메뉴인지 보여야 한다.
                if let Some(j) = over_sub {
                    if let Some((i, p)) = &mut sub {
                        if p.hover != Some(j) {
                            p.hover = Some(j);
                            redraw(ui, p, fonts, &items[*i].children);
                        }
                    }
                    continue;
                }

                if let Some(i) = over_root {
                    if root.hover != Some(i) {
                        root.hover = Some(i);
                        redraw(ui, &root, fonts, items);
                    }
                    // 자식이 달린 항목으로 넘어왔으면 그 메뉴를 연다.
                    // 다른 항목이면 열려 있던 것을 닫는다.
                    if items[i].enabled && !items[i].children.is_empty() {
                        if sub.as_ref().map(|(p, _)| *p) != Some(i) {
                            close_sub(ui, &mut sub);
                            sub = open_sub(ui, fonts, &root, items, i)
                                .map(|p| (i, p));
                            if let Some((i, p)) = &sub {
                                redraw(ui, p, fonts, &items[*i].children);
                            }
                        }
                    } else {
                        close_sub(ui, &mut sub);
                    }
                } else if root.hover.is_some() && sub.is_none() {
                    // 메뉴 밖. 하위 메뉴가 떠 있으면 부모 항목의 불은
                    // 그대로 둔다 — 그 메뉴로 가는 길이 포인터가 잠깐
                    // 바깥을 스치는 길이기도 하다.
                    root.hover = None;
                    redraw(ui, &root, fonts, items);
                }
            }

            Event::MouseDown { screen: at, .. } => {
                // 여기서는 **항목이 아니라 자리**를 본다. 구분선이나 흐린
                // 항목을 눌렀다고 메뉴가 닫히면 곤란하다.
                if !in_any(&root, &sub, at) {
                    break; // 바깥을 눌렀다 = 취소
                }
                pressed_inside = true;
            }

            Event::MouseUp { screen: at, .. } => {
                // 메뉴를 연 그 클릭의 뗌이면 무시한다.
                if !pressed_inside && opened.elapsed() < Duration::from_millis(300) {
                    continue;
                }
                match hit_any(&root, items, &sub, at) {
                    // 자식이 달린 항목은 고르는 것이 아니다. 가리키면
                    // 이미 열려 있으니 눌러도 메뉴를 열어 둔 채로 둔다.
                    Some(path) if path.len() == 1 && !items[path[0]].children.is_empty() => {
                        continue
                    }
                    Some(path) => {
                        result = Some(path);
                        break;
                    }
                    None => break,
                }
            }

            Event::KeyDown { key, .. } => match key {
                // 하위 메뉴가 떠 있으면 그것만 접는다.
                Key::Escape => {
                    if sub.is_some() {
                        close_sub(ui, &mut sub);
                        redraw(ui, &root, fonts, items);
                    } else {
                        break;
                    }
                }
                Key::Enter => {
                    if let Some((i, p)) = &sub {
                        if let Some(j) = p.hover {
                            result = Some(vec![*i, j]);
                            break;
                        }
                        continue;
                    }
                    let Some(i) = root.hover else { continue };
                    if items[i].children.is_empty() {
                        result = Some(vec![i]);
                        break;
                    }
                    sub = open_sub(ui, fonts, &root, items, i).map(|mut p| {
                        p.hover = step(&items[i].children, None, 1);
                        (i, p)
                    });
                    if let Some((i, p)) = &sub {
                        redraw(ui, p, fonts, &items[*i].children);
                    }
                }
                Key::Up | Key::Down => {
                    let dir: i32 = if key == Key::Up { -1 } else { 1 };
                    if let Some((i, p)) = &mut sub {
                        p.hover = step(&items[*i].children, p.hover, dir);
                        redraw(ui, p, fonts, &items[*i].children);
                    } else {
                        root.hover = step(items, root.hover, dir);
                        redraw(ui, &root, fonts, items);
                    }
                }
                // 오른쪽으로 들어가고 왼쪽으로 나온다.
                Key::Right => {
                    if sub.is_some() {
                        continue;
                    }
                    let Some(i) = root.hover else { continue };
                    if items[i].children.is_empty() {
                        continue;
                    }
                    sub = open_sub(ui, fonts, &root, items, i).map(|mut p| {
                        p.hover = step(&items[i].children, None, 1);
                        (i, p)
                    });
                    if let Some((i, p)) = &sub {
                        redraw(ui, p, fonts, &items[*i].children);
                    }
                }
                Key::Left if sub.is_some() => {
                    close_sub(ui, &mut sub);
                    redraw(ui, &root, fonts, items);
                }
                _ => {}
            },

            // 다른 창이 포커스를 가져갔다 — 접는다. **우리 창의 것만**
            // 본다. 메뉴를 띄우면 그 전에 포커스를 쥐고 있던 창도
            // FocusOut 을 받는데, 그것까지 세면 뜨자마자 닫힌다.
            //
            // 하위 메뉴는 포커스를 건드리지 않고 뜬다(`show_inactive`).
            Event::FocusLost { window: w } if w == root.window => break,

            _ => {}
        }
    }

    close_sub(ui, &mut sub);
    ui.release_input();
    ui.destroy_window(root.window);
    result
}

/// 떠 있는 메뉴 창 하나.
struct Pane {
    window: WindowId,
    /// 화면 좌표로 본 자리. 모든 자리 판정의 기준이다.
    rect: Rect,
    hover: Option<usize>,
}

fn create(ui: &mut Ui, rect: Rect) -> Option<WindowId> {
    let window = ui
        .create_window(WindowOptions::new(WindowKind::Popup, rect, "quriCapture 메뉴"))
        .ok()?
        .id();
    // 메뉴 테두리를 1px 로 직접 긋는다. Windows 11 이 WS_POPUP 네 귀퉁이를
    // 깎아 버리면 그 테두리가 모서리에서 잘려 바탕이 비친다.
    ui.set_square_corners(window);
    Some(window)
}

/// `parent` 의 `index` 번째 항목에 붙는 하위 메뉴를 띄운다.
///
/// 오른쪽에 붙이되 화면 밖으로 넘어가면 왼쪽으로 넘긴다. 세로는 그 항목에
/// 줄을 맞춘다 — 첫 줄이 부모 항목과 같은 높이에 오도록.
fn open_sub(
    ui: &mut Ui,
    fonts: &SharedFonts,
    parent: &Pane,
    items: &[Item],
    index: usize,
) -> Option<Pane> {
    let children = &items[index].children;
    if children.is_empty() {
        return None;
    }
    let (width, height) = measure(fonts, children);
    // 부모 메뉴가 놓인 모니터 안에서만 자리를 잡는다 — 옆 모니터로
    // 흘러가면 하위 메뉴만 딴 화면에 뜬다.
    let screen = ui.monitor_rect_at(parent.rect.left, parent.rect.top);
    let overlap = theme::px(2.0) as i32;

    let mut x = parent.rect.right - overlap;
    if x + width as i32 > screen.right {
        x = (parent.rect.left - width as i32 + overlap).max(screen.left);
    }
    let mut y = parent.rect.top + item_top(items, index) as i32 - pad_v() as i32;
    if y + height as i32 > screen.bottom {
        y = (screen.bottom - height as i32).max(screen.top);
    }

    let rect = Rect::from_xywh(x, y, width as i32, height as i32);
    let window = create(ui, rect)?;
    // **앞으로 끌어내지 않는다.** 포커스를 가져가면 부모 메뉴가 그것을
    // "딴 데를 눌렀다"로 읽어 접힌다. `raise` 도 같은 이유로 부르지 않는다 —
    // Windows 쪽 `raise` 는 `SetFocus` 까지 한다. 늦게 뜬 창이 어차피 위로
    // 가고, 두 메뉴가 겹치는 곳은 맞닿은 2px 뿐이다.
    ui.show_inactive(window);
    Some(Pane { window, rect, hover: None })
}

fn close_sub(ui: &mut Ui, sub: &mut Option<(usize, Pane)>) {
    if let Some((_, p)) = sub.take() {
        ui.destroy_window(p.window);
    }
}

/// 메뉴 한 벌의 크기.
fn measure(fonts: &SharedFonts, items: &[Item]) -> (f32, f32) {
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
        if !it.children.is_empty() {
            w0 += fonts.measure(ARROW, size, false) + theme::px(12.0);
        }
        width = width.max(w0);
    }
    (width, height)
}

/// 창 위쪽에서 `index` 번째 항목까지의 거리.
fn item_top(items: &[Item], index: usize) -> f32 {
    let mut y = pad_v();
    for (i, it) in items.iter().enumerate() {
        if i == index {
            break;
        }
        y += if it.separator { sep_h() } else { item_h() };
    }
    y
}

/// 화면 좌표가 이 메뉴의 어느 항목 위인지.
fn hit(pane: &Pane, items: &[Item], at: (i32, i32)) -> Option<usize> {
    if !pane.rect.contains(at.0, at.1) {
        return None;
    }
    item_at(items, (at.1 - pane.rect.top) as f32)
}

/// 두 메뉴를 함께 보고 고른 자리를 돌려준다. 하위 메뉴가 위에 있으므로
/// 그쪽을 먼저 본다.
fn hit_any(
    root: &Pane,
    items: &[Item],
    sub: &Option<(usize, Pane)>,
    at: (i32, i32),
) -> Option<Vec<usize>> {
    if let Some((i, p)) = sub {
        if let Some(j) = hit(p, &items[*i].children, at) {
            return Some(vec![*i, j]);
        }
    }
    hit(root, items, at).map(|i| vec![i])
}

/// 두 메뉴 중 어느 하나 안인지. 항목까지는 따지지 않는다.
fn in_any(root: &Pane, sub: &Option<(usize, Pane)>, at: (i32, i32)) -> bool {
    root.rect.contains(at.0, at.1)
        || sub.as_ref().is_some_and(|(_, p)| p.rect.contains(at.0, at.1))
}

fn item_rects(items: &[Item]) -> Vec<(usize, f32, f32)> {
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
    out
}

fn item_at(items: &[Item], y: f32) -> Option<usize> {
    item_rects(items)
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
fn redraw(ui: &mut Ui, pane: &Pane, fonts: &SharedFonts, items: &[Item]) {
    let Some(surface) = ui.surface(pane.window) else { return };
    draw(surface, fonts, items, pane.hover);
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
        if !it.children.is_empty() {
            let aw = fonts.measure(ARROW, size, false);
            fonts.draw(pm, ARROW, width - pad_h() * 0.7 - aw, ty, size, false, fg);
        }
        y += item_h();
    }
}
