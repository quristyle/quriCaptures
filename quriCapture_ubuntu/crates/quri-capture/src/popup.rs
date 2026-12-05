//! 오른쪽 클릭 메뉴.
//!
//! GTK를 쓰지 않으므로 메뉴도 직접 그린다. 창 관리자를 거치지 않는
//! (`override_redirect`) 작은 창을 띄우고, 포인터를 잡아 바깥을 누르면
//! 닫는다 — 메뉴라는 것이 결국 그 두 가지다.
//!
//! 트레이 메뉴는 여기 해당하지 않는다. 그쪽은 StatusNotifierItem 규약에
//! 따라 **데스크톱이 그린다**(`tray.rs`). 같은 모양으로 맞추려 들면
//! 데스크톱 테마와 어긋나서 오히려 이상해진다.

use qc_core::app::hotkey::keysym;
use qc_core::image::Rect;
use qc_ui::x11::SharedX11;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::x11::{window as winmod, Keyboard, Surface, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, EventMask, GrabMode};
use x11rb::protocol::Event;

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

const ITEM_H: f32 = 28.0;
const SEP_H: f32 = 9.0;
const PAD_V: f32 = 6.0;
const PAD_H: f32 = 14.0;

/// 메뉴를 띄우고 고를 때까지 돈다. 고른 항목의 번호(구분선 포함 인덱스),
/// 취소하면 `None`.
pub fn run(
    x11: &SharedX11,
    fonts: &SharedFonts,
    items: &[Item],
    at: (i32, i32),
) -> Option<usize> {
    let size = theme::FONT_SIZE;
    let mut width: f32 = 120.0;
    let mut height = PAD_V * 2.0;
    for it in items {
        if it.separator {
            height += SEP_H;
            continue;
        }
        height += ITEM_H;
        let mut w0 = fonts.measure(&it.label, size, false) + PAD_H * 2.0;
        if !it.accel.is_empty() {
            w0 += fonts.measure(&it.accel, theme::FONT_SIZE_SMALL, false) + 26.0;
        }
        width = width.max(w0);
    }

    // 화면 밖으로 넘어가면 반대쪽으로 붙인다.
    let screen = x11.refresh_screen_size();
    let mut x = at.0;
    let mut y = at.1;
    if x + width as i32 > screen.right { x = (at.0 - width as i32).max(screen.left); }
    if y + height as i32 > screen.bottom { y = (at.1 - height as i32).max(screen.top); }

    let rect = Rect::from_xywh(x, y, width as i32, height as i32);
    let window = winmod::create(x11, WindowOptions::new(WindowKind::Overlay, rect, "quriCapture 메뉴")).ok()?;
    winmod::map(x11, window);

    // 바깥을 눌렀을 때도 알아야 하므로 포인터를 잡는다.
    let grabbed = x11
        .conn
        .grab_pointer(
            true, window,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME,
        )
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.status == x11rb::protocol::xproto::GrabStatus::SUCCESS)
        .unwrap_or(false);
    let _ = x11.conn.grab_keyboard(true, window, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
    winmod::focus(x11, window);

    let mut surface = Surface::new(x11.clone(), window, width as u32, height as u32).ok()?;
    let keyboard = Keyboard::new(x11.clone());

    let mut hover: Option<usize> = None;
    let mut result: Option<usize> = None;

    draw(&mut surface, fonts, items, hover);
    surface.present_all();

    loop {
        let Ok(event) = x11.conn.wait_for_event() else { break };
        match event {
            Event::Expose(_) => {
                draw(&mut surface, fonts, items, hover);
                surface.present_all();
            }
            Event::MotionNotify(e) => {
                let mut last = (e.event_x as i32, e.event_y as i32);
                let mut inside = e.event == window;
                while let Ok(Some(Event::MotionNotify(m))) = x11.conn.poll_for_event() {
                    last = (m.event_x as i32, m.event_y as i32);
                    inside = m.event == window;
                }
                let h = if inside { item_at(items, last.0 as f32, last.1 as f32, width) } else { None };
                if h != hover {
                    hover = h;
                    draw(&mut surface, fonts, items, hover);
                    surface.present_all();
                }
            }
            Event::ButtonPress(e) => {
                let (lx, ly) = (e.event_x as i32, e.event_y as i32);
                let inside = lx >= 0 && ly >= 0 && lx < width as i32 && ly < height as i32 && e.event == window;
                if !inside {
                    break; // 바깥을 눌렀다 = 취소
                }
            }
            Event::ButtonRelease(e) => {
                let (lx, ly) = (e.event_x as i32, e.event_y as i32);
                if e.event == window {
                    if let Some(i) = item_at(items, lx as f32, ly as f32, width) {
                        result = Some(i);
                    }
                }
                break;
            }
            Event::KeyPress(e) => {
                let sym = keyboard.keysym(e.detail, u16::from(e.state));
                match sym {
                    keysym::ESCAPE => break,
                    keysym::RETURN => {
                        result = hover;
                        break;
                    }
                    keysym::UP | keysym::DOWN => {
                        let dir: i32 = if sym == keysym::UP { -1 } else { 1 };
                        hover = step(items, hover, dir);
                        draw(&mut surface, fonts, items, hover);
                        surface.present_all();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if grabbed {
        let _ = x11.conn.ungrab_pointer(x11rb::CURRENT_TIME);
    }
    let _ = x11.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
    drop(surface);
    winmod::destroy(x11, window);
    result
}

fn item_rects(items: &[Item], width: f32) -> Vec<(usize, f32, f32)> {
    let mut out = Vec::new();
    let mut y = PAD_V;
    for (i, it) in items.iter().enumerate() {
        if it.separator {
            y += SEP_H;
            continue;
        }
        out.push((i, y, ITEM_H));
        y += ITEM_H;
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

fn draw(surface: &mut Surface, fonts: &SharedFonts, items: &[Item], hover: Option<usize>) {
    let width = surface.width() as f32;
    let height = surface.height() as f32;
    let pm = &mut surface.pixmap;
    pm.fill(theme::rgba(0, 0, 0, 0));

    let all = w::rect(0.0, 0.0, width, height);
    w::fill_rounded(pm, all, 8.0, theme::rgb(0x27, 0x29, 0x2E));
    w::stroke_rounded(pm, all, 8.0, theme::border_strong(), 1.0);

    let size = theme::FONT_SIZE;
    let m = fonts.metrics(size, false);
    let mut y = PAD_V;
    for (i, it) in items.iter().enumerate() {
        if it.separator {
            w::separator(pm, PAD_H * 0.6, width - PAD_H * 0.6, y + SEP_H / 2.0);
            y += SEP_H;
            continue;
        }
        if hover == Some(i) {
            w::fill_rounded(pm, w::rect(4.0, y, width - 8.0, ITEM_H), 5.0, theme::accent());
        }
        let fg = if !it.enabled {
            theme::text_faint()
        } else if hover == Some(i) {
            theme::text_on_accent()
        } else {
            theme::text()
        };
        let ty = y + ITEM_H / 2.0 - (m.ascent + m.descent) / 2.0 + m.ascent;
        fonts.draw(pm, &it.label, PAD_H, ty, size, false, fg);
        if !it.accel.is_empty() {
            let s = theme::FONT_SIZE_SMALL;
            let aw = fonts.measure(&it.accel, s, false);
            let afg = if hover == Some(i) { theme::with_alpha(theme::text_on_accent(), 0.75) } else { theme::text_faint() };
            fonts.draw(pm, &it.accel, width - PAD_H - aw, ty, s, false, afg);
        }
        y += ITEM_H;
    }
}
