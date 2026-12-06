//! 최근 캡처. Windows 판의 HistoryStore / HistoryWindow 자리.
//!
//! ## 썸네일만 들고 원본은 파일을 가리킨다
//!
//! 20장을 원본으로 들고 있으면 4K 기준 660MB다. 그래서 목록에는 긴 변
//! 320px짜리 썸네일만 두고(장당 400KB 남짓), 원본이 필요해지면 그때 파일을
//! 읽는다. 파일로 저장하는 설정이면 저장 폴더의 그 파일을, 아니면
//! `~/.cache/quriCapture/history`에 따로 써 둔 PNG를 쓴다.
//!
//! **이 캐시는 프로그램을 끄면 지운다.** 히스토리는 이번 실행 동안만
//! 유지된다. 재시작 뒤에도 남기려면 색인과 썸네일을 복원해야 하는데,
//! 그 비용이 기동 시간에 그대로 들어간다.
//!
//! 편집 모드에서는 **편집 결과가 아니라 찍은 그대로**가 목록에 남는다.
//! 편집 창이 다른 프로세스가 된 뒤로 무엇을 어떻게 고쳤는지 이쪽에서 알
//! 길이 없고, 알자고 수십 MB를 되돌려 받을 일도 아니다. 오히려 원본이
//! 남는 편이 낫다 — 목록에서 다시 꺼내면 손대기 전 상태에서 시작한다.

use std::path::{Path, PathBuf};

use qc_core::image::{CpuImage, Rect};
use qc_core::common::logger::local_datetime;
use qc_core::common::paths;
use qc_core::io::{image_encoder, ImageFormat};
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use qc_ui::{Cursor, Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use qc_core::{qc_debug, qc_warn};
use tiny_skia::{Pixmap, Rect as SkRect};

pub const MAX_ENTRIES: usize = 20;
const THUMB_SIDE: u32 = 320;

pub struct Entry {
    pub id: u64,
    pub thumb: CpuImage,
    /// 원본 파일. 저장 폴더의 진짜 파일이거나 우리 캐시 PNG다.
    pub path: PathBuf,
    /// 우리 캐시인지. 프로그램을 끌 때 이것만 지운다 — 사용자가 저장한
    /// 파일까지 지우면 큰일이다.
    pub cached: bool,
    pub label: String,
    pub when: String,
    pub width: u32,
    pub height: u32,
}

impl Entry {
    /// 원본을 읽어 온다. 파일이 사라졌으면 `None`.
    pub fn load_full(&self) -> Option<CpuImage> {
        match image_encoder::decode_file(&self.path) {
            Ok(img) => Some(img),
            Err(e) => {
                qc_warn!("원본을 읽지 못했습니다 ({}): {e}", self.path.display());
                None
            }
        }
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }
}

#[derive(Default)]
pub struct HistoryStore {
    entries: Vec<Entry>,
    next_id: u64,
}

impl HistoryStore {
    pub fn new() -> HistoryStore {
        let dir = paths::history_cache_dir();
        // 전에 돌다 강제 종료된 프로세스의 캐시가 남아 있을 수 있다.
        // 뜰 때 한 번 치운다 — 디스크에 조용히 쌓이지 않게.
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        HistoryStore { entries: Vec::new(), next_id: 1 }
    }

    pub fn entries(&self) -> &[Entry] { &self.entries }
    pub fn len(&self) -> usize { self.entries.len() }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }

    /// 캡처 한 장을 목록에 넣는다.
    ///
    /// `saved_path`가 있으면 그 파일을 가리키고(프로그램을 꺼도 남는다),
    /// 없으면 캐시에 PNG로 따로 써 둔다.
    pub fn push(&mut self, image: &CpuImage, label: impl Into<String>, saved_path: Option<PathBuf>) {
        let thumb = image_encoder::downscale(image, THUMB_SIDE);
        let (_, _, _, h, mi, s) = local_datetime();
        let id = self.next_id;
        self.next_id += 1;

        let (path, cached) = match saved_path {
            Some(p) => (p, false),
            None => {
                let dir = paths::history_cache_dir();
                if paths::ensure_dir(&dir).is_err() {
                    qc_warn!("히스토리 캐시 폴더를 만들지 못해 이 캡처는 목록에만 둡니다");
                    (PathBuf::new(), true)
                } else {
                    let p = dir.join(format!("{id:04}.png"));
                    match image_encoder::encode_to_file(image, &p, ImageFormat::Png, 100) {
                        Ok(()) => (p, true),
                        Err(e) => {
                            qc_warn!("히스토리 캐시를 쓰지 못했습니다: {e}");
                            (PathBuf::new(), true)
                        }
                    }
                }
            }
        };

        self.entries.insert(
            0,
            Entry {
                id,
                thumb,
                path,
                cached,
                label: label.into(),
                when: format!("{h:02}:{mi:02}:{s:02}"),
                width: image.width,
                height: image.height,
            },
        );

        while self.entries.len() > MAX_ENTRIES {
            if let Some(old) = self.entries.pop() {
                if old.cached && old.path.is_file() {
                    let _ = std::fs::remove_file(&old.path);
                }
            }
        }
        qc_debug!("히스토리 {}장", self.entries.len());
    }

    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self.entries.iter().position(|e| e.id == id) {
            let e = self.entries.remove(i);
            if e.cached && e.path.is_file() {
                let _ = std::fs::remove_file(&e.path);
            }
        }
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// 썸네일이 쓰는 메모리 총합.
    pub fn memory_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.thumb.byte_len()).sum()
    }

    /// 프로그램을 끝낼 때. 캐시만 지운다.
    pub fn cleanup(&mut self) {
        self.entries.clear();
        let dir = paths::history_cache_dir();
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

// ---------------------------------------------------------------------------
// 목록 창
// ---------------------------------------------------------------------------

/// 목록 창이 바깥에 요청하는 것.
pub enum HistoryAction {
    Open(u64),
    Copy(u64),
    SaveAs(u64),
    Pin(u64),
    Reveal(u64),
    Remove(u64),
    Closed,
    None,
}

fn cell_w() -> f32 { theme::px(196.0) }
fn cell_h() -> f32 { theme::px(152.0) }
fn gap() -> f32 { theme::px(12.0) }
/// 장수와 안내가 적히는 줄. 제목 표시줄 바로 아래다.
///
/// 전에는 44 였고 여기에 창 제목까지 같이 적었다. 제목이 위로 올라간
/// 지금은 설명 한 줄만 남아서 그만한 높이가 필요 없다.
fn header_h() -> f32 { theme::px(32.0) }

// --- 우리가 그리는 창 장식 ---
//
// 아래 셋은 설정 창(`settings_window.rs`)과 **같은 값이어야 한다.** 두 창의
// 제목 표시줄 높이나 닫기 단추 크기가 다르면 한 프로그램처럼 보이지 않는다.
/// 제목 표시줄 높이.
fn title_h() -> f32 { theme::px(40.0) }
/// 제목 표시줄 왼쪽 여백 — 아이콘이 시작하는 선.
/// 제목 표시줄의 왼쪽 들여쓰기. **본문 여백(22)과 다른 값이다.**
///
/// 22 로 두면 오른쪽으로 밀린 것처럼 보인다. 재 보면 이유가 분명하다 —
/// 오른쪽 끝 단추는 폭이 44 라 그 안의 기호 **중심**이 가장자리에서 22 에
/// 선다. 왼쪽은 16px 아이콘의 **왼쪽 끝**이 22 라 중심이 30 이다. 8px 이
/// 어긋나고, 그 차이가 "살짝 오른쪽" 으로 읽힌다.
///
/// 14 로 두면 아이콘 중심이 22 에 서서 오른쪽 기호와 맞물린다.
fn title_pad() -> f32 { theme::px(14.0) }
/// 닫기(×) 단추의 너비.
fn close_w() -> f32 { theme::px(44.0) }

/// 격자가 시작하는 선. 제목 표시줄과 머리글은 스크롤을 타지 않는다.
fn content_top() -> f32 { title_h() + header_h() }

/// 크기를 잡을 수 있는 가장자리의 폭.
///
/// OS 테두리를 뺐으니 늘리고 줄이는 고리도 우리 몫이다. 너무 좁으면
/// 못 잡고 너무 넓으면 칸을 누르려다 창이 늘어난다.
fn grip() -> f32 { theme::px(5.0) }

/// 더 줄일 수 없는 크기. 한 열과 한 줄은 보여야 한다.
fn min_w() -> i32 { (cell_w() + gap() * 2.0 + theme::px(14.0)) as i32 }
fn min_h() -> i32 { (content_top() + cell_h() + gap() * 2.0) as i32 }

/// 잡고 있는 가장자리.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Edge {
    /// (가로, 세로) 로 어느 변이 따라오는지. -1 은 왼쪽/위, 1 은 오른쪽/아래.
    fn axes(self) -> (i32, i32) {
        match self {
            Edge::Left => (-1, 0),
            Edge::Right => (1, 0),
            Edge::Top => (0, -1),
            Edge::Bottom => (0, 1),
            Edge::TopLeft => (-1, -1),
            Edge::TopRight => (1, -1),
            Edge::BottomLeft => (-1, 1),
            Edge::BottomRight => (1, 1),
        }
    }

    fn cursor(self) -> Cursor {
        match self {
            Edge::Left | Edge::Right => Cursor::ResizeH,
            Edge::Top | Edge::Bottom => Cursor::ResizeV,
            Edge::TopLeft | Edge::BottomRight => Cursor::ResizeNwse,
            Edge::TopRight | Edge::BottomLeft => Cursor::ResizeNesw,
        }
    }

    /// 잡은 가장자리를 포인터가 움직인 만큼 끌어당긴 창 자리.
    fn apply(self, start: Rect, dx: i32, dy: i32) -> Rect {
        let (hx, hy) = self.axes();
        let (mut l, mut t, mut r, mut b) = (start.left, start.top, start.right, start.bottom);
        match hx {
            -1 => l = start.left + dx,
            1 => r = start.right + dx,
            _ => {}
        }
        match hy {
            -1 => t = start.top + dy,
            1 => b = start.bottom + dy,
            _ => {}
        }
        // 최소 크기에 걸리면 **잡지 않은 쪽**을 고정한다. 그냥 너비만
        // 다시 재면 왼쪽을 끌 때 창이 오른쪽으로 달아난다.
        //
        // 움직인 축만 본다(`hx != 0`). 위/아래만 끄는 중에도 가로를 재면
        // hx==0 이 else 가지로 떨어져 `r = l + min_w()` 가 되어 — 세로를
        // 끌었는데 창이 옆으로 벌어진다.
        if hx != 0 && r - l < min_w() {
            if hx < 0 { l = r - min_w(); } else { r = l + min_w(); }
        }
        if hy != 0 && b - t < min_h() {
            if hy < 0 { t = b - min_h(); } else { b = t + min_h(); }
        }
        Rect::new(l, t, r, b)
    }
}

pub struct HistoryWindow {
    window: WindowId,
    /// 지금 창 크기. 스크롤 한계와 열 수를 셀 때 쓴다 — 표면에서 매번
    /// 물어보면 `ui` 를 빌려야 해서, 바뀔 때마다 여기 적어 둔다.
    size: (u32, u32),
    /// 썸네일을 그릴 준비가 된 형태로 캐시해 둔다. 스크롤할 때마다
    /// RGBA를 다시 옮기면 눈에 띄게 끊긴다.
    thumbs: Vec<(u64, Pixmap)>,
    scroll: f32,
    hover: Option<usize>,
    selected: Option<usize>,
    columns: usize,
    content_height: f32,
    /// 제목 표시줄을 끄는 중. (누를 때의 포인터 화면 좌표, 그때의 창 자리)
    drag: Option<((i32, i32), Rect)>,
    /// 가장자리를 끄는 중. (어느 변, 포인터 화면 좌표, 그때의 창 자리)
    resize: Option<(Edge, (i32, i32), Rect)>,
    hover_close: bool,
    pressed_close: bool,
    hover_min: bool,
    pressed_min: bool,
    /// 직전 왼쪽 누름이 **칸이 아니라 창 장식**에 떨어졌다.
    ///
    /// 더블클릭은 바깥(`App::on_history_event`)이 센다. 그쪽은 어디를
    /// 눌렀는지 모르고 두 번 눌렸다는 것만 알아서, 제목 표시줄을 두 번
    /// 누르면 **고른 적도 없는 칸이 편집 창으로 열린다.** 눌린 자리를 아는
    /// 것은 여기뿐이라 여기서 막는다.
    chrome_click: bool,
    pub closed: bool,
}

impl HistoryWindow {
    /// `screen` 은 띄울 모니터다 (`SettingsWindow::open` 과 같은 사정).
    pub fn open(ui: &mut Ui, store: &HistoryStore, screen: Rect) -> Result<HistoryWindow, String> {
        // 최소 크기 아래로는 열지 않는다. 세로가 짧은 화면이나 배율이 높은
        // 데스크톱이면 `screen.height()-120` 이 min_h() 밑으로 내려가는데,
        // 그대로 열면 가장자리를 처음 잡는 순간 Edge::apply 가 min 으로
        // 튕겨 올려 창이 갑자기 커진다. 편집 창도 같은 식으로 막는다.
        let width = ((cell_w() * 3.0 + gap() * 4.0 + theme::px(14.0)) as i32).max(min_w());
        let height = (theme::px(540.0) as i32).min(screen.height() - 120).max(min_h());
        let rect = Rect::from_xywh(
            screen.left + (screen.width() - width) / 2,
            screen.top + (screen.height() - height) / 2,
            width,
            height,
        );
        // 장식 없는 창. 제목 표시줄·테두리·닫기 단추를 우리가 그린다
        // (설정 창과 같은 방식 — `settings_window.rs` 참고). 창 관리자가
        // 그려 주던 것과 섞이면 창 하나에 테마가 둘이 된다.
        let window = ui
            .create_window(WindowOptions::new(
                WindowKind::Frameless,
                rect,
                "quriCapture — 최근 캡처",
            ))?
            .id();
        // Windows 11 이 모서리를 깎지 않게. 그 밖에서는 아무 일도 없다.
        ui.set_square_corners(window);
        ui.show(window);

        let mut w = HistoryWindow {
            window,
            size: (width as u32, height as u32),
            thumbs: Vec::new(), scroll: 0.0, hover: None, selected: None,
            columns: 3, content_height: 0.0,
            drag: None, resize: None,
            hover_close: false, pressed_close: false,
            hover_min: false, pressed_min: false, chrome_click: false,
            closed: false,
        };
        w.rebuild(store);
        Ok(w)
    }

    pub fn window(&self) -> WindowId { self.window }

    /// 창을 치운다.
    ///
    /// `Drop` 으로 하지 못하는 것은 `ui` 가 필요해서다. 빠뜨리면 창이
    /// **화면에 남은 채 라우팅에서만 빠진다** — 닫히지도 않고 눌러도
    /// 반응하지 않는 유령 창이 된다. 실제로 그렇게 났다.
    pub fn destroy(&self, ui: &mut Ui) {
        ui.destroy_window(self.window);
    }

    /// 목록이 바뀌었을 때 썸네일 캐시를 맞춘다.
    pub fn rebuild(&mut self, store: &HistoryStore) {
        self.thumbs.clear();
        for e in store.entries() {
            if let Some(pm) = pixels::image_to_pixmap(&e.thumb) {
                self.thumbs.push((e.id, pm));
            }
        }
        self.selected = None;
    }

    pub fn handle_event(
        &mut self,
        ui: &mut Ui,
        event: &Event,
        store: &HistoryStore,
        fonts: &SharedFonts,
    ) -> HistoryAction {
        if event.window() != self.window {
            return HistoryAction::None;
        }
        match *event {
            Event::Expose { .. } => self.redraw(ui, store, fonts),

            Event::Resized { width, height, .. } => {
                if (width, height) != self.size {
                    self.size = (width, height);
                    if let Some(s) = ui.surface(self.window) {
                        s.resize(width, height);
                    }
                    self.redraw(ui, store, fonts);
                }
            }

            Event::CloseRequested { .. } => {
                self.closed = true;
                return HistoryAction::Closed;
            }

            Event::KeyDown { key, .. } => return self.on_key(ui, key, store, fonts),

            Event::MouseMove { x, y, .. } => {
                // 끄는 중이면 그것 말고는 아무것도 보지 않는다.
                if let Some((edge, grab_at, start)) = self.resize {
                    let now = ui.pointer_position();
                    ui.move_resize(self.window, edge.apply(start, now.0 - grab_at.0, now.1 - grab_at.1));
                    return HistoryAction::None;
                }
                if let Some((grab_at, start)) = self.drag {
                    let now = ui.pointer_position();
                    // 크기는 그대로 두고 자리만 옮긴다.
                    ui.move_resize(
                        self.window,
                        Rect::from_xywh(
                            start.left + (now.0 - grab_at.0),
                            start.top + (now.1 - grab_at.1),
                            start.width(),
                            start.height(),
                        ),
                    );
                    return HistoryAction::None;
                }

                let edge = self.edge_at(x, y);
                ui.set_cursor(self.window, edge.map_or(Cursor::Default, Edge::cursor));

                let close = edge.is_none() && w::hit(self.close_rect(), x, y);
                let mini = edge.is_none() && w::hit(self.min_rect(), x, y);
                // 가장자리 위에서는 칸을 집지 않는다. 눌러도 크기 조절로
                // 가는 자리라, 칸이 밝아지면 누를 수 있는 것처럼 보인다.
                let h = if edge.is_some() { None } else { self.cell_at(x, y, store.len()) };
                if h != self.hover || close != self.hover_close || mini != self.hover_min {
                    self.hover = h;
                    self.hover_close = close;
                    self.hover_min = mini;
                    self.redraw(ui, store, fonts);
                }
            }

            Event::MouseDown { x, y, button, .. } => match button {
                MouseButton::Left => {
                    // 가장자리를 제목 표시줄보다 **먼저** 본다 — 위쪽
                    // 가장자리는 제목 표시줄 안에 겹쳐 있다.
                    if let Some(edge) = self.edge_at(x, y) {
                        self.chrome_click = true;
                        // 포인터를 잡지 않으면 창 바깥으로 나가는 순간
                        // 이동 이벤트가 끊겨 크기가 그대로 멈춘다.
                        if ui.grab_input(self.window) {
                            self.resize = Some((edge, ui.pointer_position(), ui.window_rect(self.window)));
                        }
                        return HistoryAction::None;
                    }
                    if w::hit(self.close_rect(), x, y) {
                        self.chrome_click = true;
                        self.pressed_close = true;
                        self.redraw(ui, store, fonts);
                        return HistoryAction::None;
                    }
                    // 닫기 **다음에** 본다. 둘 다 제목 표시줄 안이지만 서로
                    // 겹치지는 않으므로 순서는 자유롭다 — 다만 제목 표시줄
                    // 끌기보다는 먼저여야 한다(아래 `y < title_h()`).
                    if w::hit(self.min_rect(), x, y) {
                        self.chrome_click = true;
                        self.pressed_min = true;
                        self.redraw(ui, store, fonts);
                        return HistoryAction::None;
                    }
                    if y < title_h() {
                        // 제목 표시줄 끌기도 우리 몫이다. OS 에 맡기는 길은
                        // 장식 없는 창에서 듣지 않는다(`WindowKind::Frameless`
                        // 머리말).
                        self.chrome_click = true;
                        if ui.grab_input(self.window) {
                            self.drag = Some((ui.pointer_position(), ui.window_rect(self.window)));
                        }
                        return HistoryAction::None;
                    }
                    self.chrome_click = y < content_top();
                    self.selected = self.cell_at(x, y, store.len());
                    self.redraw(ui, store, fonts);
                }
                MouseButton::Right => {
                    self.selected = self.cell_at(x, y, store.len());
                    self.redraw(ui, store, fonts);
                    if let Some(i) = self.selected {
                        if let Some(entry) = store.entries().get(i) {
                            // 메뉴는 화면 좌표에 띄운다.
                            let at = ui.window_to_screen(self.window, x as i32, y as i32);
                            return self.context_menu(ui, fonts, entry, at);
                        }
                    }
                }
                MouseButton::Middle => {}
            },

            Event::MouseUp { x, y, button, .. } => {
                if button == MouseButton::Left {
                    if self.resize.take().is_some() || self.drag.take().is_some() {
                        ui.release_input();
                        return HistoryAction::None;
                    }
                    if self.pressed_close {
                        self.pressed_close = false;
                        if w::hit(self.close_rect(), x, y) {
                            self.closed = true;
                            return HistoryAction::Closed;
                        }
                        self.redraw(ui, store, fonts);
                    }
                    if self.pressed_min {
                        self.pressed_min = false;
                        if w::hit(self.min_rect(), x, y) {
                            ui.minimize(self.window);
                        }
                        self.redraw(ui, store, fonts);
                    }
                }
            }

            Event::Wheel { delta, .. } => {
                // 위로 굴리면 양수 — 목록은 위로 올라가야 하므로 뒤집는다.
                self.scroll_by(-delta as f32 * theme::px(70.0));
                self.redraw(ui, store, fonts);
            }

            _ => {}
        }
        HistoryAction::None
    }

    /// 더블클릭. 바깥(App)이 시각을 들고 있다가 알려 준다.
    ///
    /// 직전 누름이 창 장식에 떨어졌으면 **아무 일도 하지 않는다.** 제목
    /// 표시줄을 두 번 누르는 것은 창을 옮기려던 것이지 고른 칸을 열려던
    /// 것이 아니다.
    pub fn activate_selected(&self, store: &HistoryStore) -> HistoryAction {
        if self.chrome_click {
            return HistoryAction::None;
        }
        self.open_selected(store)
    }

    fn open_selected(&self, store: &HistoryStore) -> HistoryAction {
        match self.selected.and_then(|i| store.entries().get(i)) {
            Some(e) => HistoryAction::Open(e.id),
            None => HistoryAction::None,
        }
    }

    fn on_key(
        &mut self,
        ui: &mut Ui,
        key: Key,
        store: &HistoryStore,
        fonts: &SharedFonts,
    ) -> HistoryAction {
        let n = store.len();
        match key {
            Key::Escape => {
                self.closed = true;
                return HistoryAction::Closed;
            }
            // 키로 여는 것은 눌린 자리와 상관이 없다. 장식 누름을 막는
            // `activate_selected` 가 아니라 속의 것을 바로 부른다.
            Key::Enter => return self.open_selected(store),
            Key::Delete => {
                if let Some(e) = self.selected.and_then(|i| store.entries().get(i)) {
                    return HistoryAction::Remove(e.id);
                }
            }
            Key::Left | Key::Right | Key::Up | Key::Down if n > 0 => {
                let step: i32 = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    Key::Up => -(self.columns as i32),
                    _ => self.columns as i32,
                };
                let cur = self.selected.unwrap_or(0) as i32;
                self.selected = Some((cur + step).clamp(0, n as i32 - 1) as usize);
                self.ensure_visible();
                self.redraw(ui, store, fonts);
            }
            _ => {}
        }
        HistoryAction::None
    }

    fn context_menu(&self, ui: &mut Ui, fonts: &SharedFonts, entry: &Entry, at: (i32, i32)) -> HistoryAction {
        use crate::popup::Item;
        let has_file = entry.exists();
        let items = vec![
            Item::new("편집 창으로 열기").enabled(has_file),
            Item::new("클립보드로 복사").enabled(has_file),
            Item::new("다른 이름으로 저장…").enabled(has_file),
            Item::new("화면에 고정").enabled(has_file),
            Item::sep(),
            Item::new("파일 위치 열기").enabled(!entry.cached && has_file),
            Item::new("목록에서 지우기").accel("Delete"),
        ];
        match crate::popup::run(ui, fonts, &items, at) {
            Some(0) => HistoryAction::Open(entry.id),
            Some(1) => HistoryAction::Copy(entry.id),
            Some(2) => HistoryAction::SaveAs(entry.id),
            Some(3) => HistoryAction::Pin(entry.id),
            Some(5) => HistoryAction::Reveal(entry.id),
            Some(6) => HistoryAction::Remove(entry.id),
            _ => HistoryAction::None,
        }
    }

    /// 닫기(×) 단추 자리. 제목 표시줄 오른쪽 끝에 붙는다.
    fn close_rect(&self) -> SkRect {
        w::rect(self.size.0 as f32 - close_w(), 0.0, close_w(), title_h())
    }

    /// 최소화(─) 단추 자리. 닫기 바로 왼쪽이다.
    ///
    /// 최대화는 두지 않았다. 썸네일 격자라 넓히면 한 줄에 더 들어가긴
    /// 하지만, 창 크기는 가장자리를 끌어 정하면 되고 단추를 늘릴수록
    /// 좁은 제목줄에서 제목이 먼저 잘린다.
    fn min_rect(&self) -> SkRect {
        w::rect(self.size.0 as f32 - close_w() * 2.0, 0.0, close_w(), title_h())
    }

    /// 포인터가 창 가장자리에 걸쳤나. 걸쳤으면 어느 변인가.
    fn edge_at(&self, x: f32, y: f32) -> Option<Edge> {
        let (vw, vh) = (self.size.0 as f32, self.size.1 as f32);
        let g = grip();
        let (l, r) = (x < g, x > vw - g);
        let (t, b) = (y < g, y > vh - g);
        // 창 바깥으로 나간 좌표는 가장자리가 아니다 — 끌고 있는 동안
        // 음수 좌표가 들어오는데, 그것까지 집으면 잡는 자리가 넓어진다.
        if x < 0.0 || y < 0.0 || x > vw || y > vh {
            return None;
        }
        Some(match (l, r, t, b) {
            (true, _, true, _) => Edge::TopLeft,
            (_, true, true, _) => Edge::TopRight,
            (true, _, _, true) => Edge::BottomLeft,
            (_, true, _, true) => Edge::BottomRight,
            (true, ..) => Edge::Left,
            (_, true, ..) => Edge::Right,
            (_, _, true, _) => Edge::Top,
            (_, _, _, true) => Edge::Bottom,
            _ => return None,
        })
    }

    fn scroll_by(&mut self, dy: f32) {
        let max = (self.content_height - (self.size.1 as f32 - content_top())).max(0.0);
        self.scroll = (self.scroll + dy).clamp(0.0, max);
    }

    fn ensure_visible(&mut self) {
        let Some(i) = self.selected else { return };
        let row = (i / self.columns.max(1)) as f32;
        let top = row * (cell_h() + gap());
        let view = self.size.1 as f32 - content_top();
        if top < self.scroll {
            self.scroll = top;
        } else if top + cell_h() > self.scroll + view {
            self.scroll = top + cell_h() - view;
        }
    }

    fn cell_at(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        if y < content_top() {
            return None;
        }
        // 그리는 쪽은 content_top() + gap() 에서 첫 줄을 시작한다(redraw 참고).
        // 여기서 gap() 을 빼먹으면 눌리는 자리가 칸보다 12px 위로 밀려,
        // 칸 아래쪽을 눌러도 아무 일이 없다.
        let gy = y - content_top() - gap() + self.scroll;
        if gy < 0.0 {
            return None;
        }
        let col = ((x - gap()) / (cell_w() + gap())).floor();
        let row = (gy / (cell_h() + gap())).floor();
        if col < 0.0 || row < 0.0 || col >= self.columns as f32 {
            return None;
        }
        // 칸 사이 틈을 누른 것은 아무것도 아니다.
        let ix = (x - gap()) % (cell_w() + gap());
        let iy = gy % (cell_h() + gap());
        if ix > cell_w() || iy > cell_h() {
            return None;
        }
        let idx = row as usize * self.columns + col as usize;
        (idx < count).then_some(idx)
    }

    pub fn redraw(&mut self, ui: &mut Ui, store: &HistoryStore, fonts: &SharedFonts) {
        let (vw, vh) = (self.size.0 as f32, self.size.1 as f32);
        self.columns = (((vw - gap()) / (cell_w() + gap())).floor() as usize).max(1);
        let rows = (store.len() + self.columns - 1) / self.columns.max(1);
        self.content_height = rows as f32 * (cell_h() + gap()) + gap();
        // 창을 늘리면 보이는 높이가 커지고 열 수도 달라져 스크롤 한계가
        // 줄어든다. 그대로 두면 끝까지 내려 둔 목록이 화면 위로 다 빠져
        // 나가 빈 바탕만 남는다. 열 수를 다시 센 지금 여기서 가둔다.
        self.scroll = self.scroll.clamp(0.0, (self.content_height - (vh - content_top())).max(0.0));

        // 픽스맵을 잠시 떼어 낸다 — 그리는 동안 `self` 를 통째로 빌려야 해서
        // 표면 빌림과 겹치지 않게 한다.
        let Some(mut pm) = ui
            .surface(self.window)
            .map(|s| std::mem::replace(s.pixmap(), tiny_skia::Pixmap::new(1, 1).unwrap()))
        else {
            return;
        };
        pm.fill(theme::bg());

        if store.is_empty() {
            let msg = "캡처하면 여기에 쌓입니다. 프로그램을 끄면 목록은 비워집니다.";
            let tw = fonts.measure(msg, theme::font_size(), false);
            fonts.draw_top_left(&mut pm, msg, (vw - tw) / 2.0, vh / 2.0 - theme::px(10.0), theme::font_size(), false, theme::text_faint());
            self.chrome(&mut pm, fonts, store, vw, vh);
            put_back(ui, self.window, pm);
            return;
        }

        for (i, entry) in store.entries().iter().enumerate() {
            let col = i % self.columns;
            let row = i / self.columns;
            let x = gap() + col as f32 * (cell_w() + gap());
            let y = content_top() + gap() + row as f32 * (cell_h() + gap()) - self.scroll;
            if y + cell_h() < content_top() || y > vh {
                continue; // 보이지 않는 칸은 건너뛴다
            }
            let cell = w::rect(x, y, cell_w(), cell_h());

            let selected = self.selected == Some(i);
            let hovered = self.hover == Some(i);
            let bg = if selected {
                theme::bg_active()
            } else if hovered {
                theme::bg_hover()
            } else {
                theme::bg_raised()
            };
            // 모서리를 깎지 않는다. 전에는 8px 둥근 칸이었는데, 창과 단추가
            // 모두 각진 지금은 여기만 둥글면 따로 논다.
            w::fill_rect(&mut pm, cell, bg);
            if selected {
                w::stroke_rect(&mut pm, cell, theme::accent(), 2.0);
            }

            // 썸네일 — 칸 안에 비율을 지켜 넣는다.
            if let Some((_, thumb)) = self.thumbs.iter().find(|(id, _)| *id == entry.id) {
                let area_w = cell_w() - theme::px(16.0);
                let area_h = cell_h() - theme::px(44.0);
                let s = (area_w / thumb.width() as f32).min(area_h / thumb.height() as f32).min(1.0);
                let dw = (thumb.width() as f32 * s) as u32;
                let dh = (thumb.height() as f32 * s) as u32;
                let dx = (x + theme::px(8.0) + (area_w - dw as f32) / 2.0) as i32;
                let dy = (y + theme::px(8.0) + (area_h - dh as f32) / 2.0) as i32;
                blit_scaled(&mut pm, thumb, dx, dy, dw, dh);
                w::stroke_rect(
                    &mut pm,
                    w::rect(dx as f32 - 0.5, dy as f32 - 0.5, dw as f32 + 1.0, dh as f32 + 1.0),
                    theme::rgba(0xFF, 0xFF, 0xFF, 0x30),
                    1.0,
                );
            }

            let line = format!("{}  {}×{}", entry.when, entry.width, entry.height);
            fonts.draw_top_left(&mut pm, &line, x + theme::px(10.0), y + cell_h() - theme::px(34.0), theme::font_size_small(), false, theme::text());
            let sub = fonts.ellipsize(&entry.label, theme::font_size_small(), false, cell_w() - theme::px(20.0));
            fonts.draw_top_left(&mut pm, &sub, x + theme::px(10.0), y + cell_h() - theme::px(19.0), theme::font_size_small(), false, theme::text_faint());
        }

        // 제목 표시줄과 머리글은 **칸보다 나중에** 그린다. 스크롤을 타지
        // 않는 줄인데, 위로 밀려 올라간 칸이 먼저 그려지면 그 위를 덮는다.
        self.chrome(&mut pm, fonts, store, vw, vh);

        // 스크롤 막대
        let view = vh - content_top();
        if self.content_height > view {
            w::scrollbar(
                &mut pm,
                w::rect(vw - theme::px(9.0), content_top() + theme::px(4.0), theme::px(5.0), view - theme::px(8.0)),
                self.scroll,
                view,
                self.content_height);
        }
        put_back(ui, self.window, pm);
    }

    /// 우리가 그리는 창 장식 — 제목 표시줄·머리글·창 둘레 테두리.
    fn chrome(&self, pm: &mut Pixmap, fonts: &SharedFonts, store: &HistoryStore, vw: f32, vh: f32) {
        self.title_bar(pm, fonts, vw);

        // 머리글. 장수와 쓰는 법만 적는다 — 창 이름은 위로 올라갔다.
        let top = title_h();
        w::fill_rect(pm, w::rect(0.0, top, vw, header_h()), theme::bg_raised());
        w::separator(pm, 0.0, vw, top + header_h() - 1.0);
        let note = if store.is_empty() {
            "아직 없습니다".to_string()
        } else {
            format!(
                "{}장 · 썸네일 {:.1}MB · 더블클릭으로 편집, 오른쪽 클릭으로 메뉴",
                store.len(),
                store.memory_bytes() as f64 / (1024.0 * 1024.0)
            )
        };
        let m = fonts.metrics(theme::font_size_small(), false);
        fonts.draw(pm, &note, gap(),
            top + (header_h() - (m.ascent + m.descent)) / 2.0 + m.ascent,
            theme::font_size_small(), false, theme::text_dim());

        // 창 둘레 테두리. **맨 마지막이다** — 제목 표시줄과 머리글이
        // 가장자리까지 칠하므로 먼저 그으면 덮인다. OS 테두리를 뺐으니
        // 이것이 없으면 어두운 바탕 위에서 창의 끝이 보이지 않는다.
        w::stroke_rect(pm, w::rect(0.0, 0.0, vw, vh), theme::border_strong(), 1.0);
    }

    /// 제목 표시줄. 아이콘·제목·닫기(×) 셋뿐이다.
    ///
    /// 최소화·최대화는 두지 않았다 — 설정 창과 같은 이유다. 잠깐 열었다
    /// 닫는 창이고, 크기는 가장자리를 끌어 바꾼다.
    fn title_bar(&self, pm: &mut Pixmap, fonts: &SharedFonts, vw: f32) {
        let h = title_h();
        w::fill_rect(pm, w::rect(0.0, 0.0, vw, h), theme::bg_raised());

        // 아이콘. 두 OS 가 같은 .ico 하나를 쓴다(`qc_core::app::icon`).
        let side = theme::px(16.0);
        let img = qc_core::app::icon::render(side as u32);
        if let Some(src) = pixels::image_to_pixmap(&img) {
            pm.draw_pixmap(
                title_pad() as i32,
                ((h - side) / 2.0) as i32,
                src.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::identity(),
                None,
            );
        }

        // 제목은 단추 앞에서 끊는다. 창을 가장 좁게 줄이면(min_w 234px)
        // 글자가 단추 자리까지 밀고 들어와 ─ 와 × 위에 겹쳐 그려진다.
        // 단추가 하나일 때도 아슬아슬했는데 둘이 되면서 확실히 넘친다.
        let size = theme::font_size();
        let m = fonts.metrics(size, true);
        let tx = title_pad() + side + theme::px(10.0);
        let avail = (self.min_rect().left() - tx - theme::px(8.0)).max(1.0);
        let shown = fonts.ellipsize("quriCapture — 최근 캡처", size, true, avail);
        fonts.draw(pm, &shown, tx,
            (h - (m.ascent + m.descent)) / 2.0 + m.ascent, size, true, theme::text());

        // 최소화(─). 올렸을 때만 옅은 바탕이 깔린다 — 닫기만 빨갛고 이쪽은
        // 평범해야, 어느 것이 되돌릴 수 없는 일인지 눈으로 바로 갈린다.
        let nr = self.min_rect();
        let nst = w::State::from(self.hover_min, self.pressed_min, true);
        if matches!(nst, w::State::Hover | w::State::Pressed) {
            w::fill_rect(pm, nr, if matches!(nst, w::State::Pressed) {
                theme::bg_sunken()
            } else {
                theme::bg_hover()
            });
        }
        w::minimize_glyph(pm, nr, if matches!(nst, w::State::Hover | w::State::Pressed) {
            theme::text()
        } else {
            theme::text_dim()
        });

        // 닫기(×). 평소에는 네모를 그리지 않다가 올리면 빨갛게 켜진다.
        let cr = self.close_rect();
        let st = w::State::from(self.hover_close, self.pressed_close, true);
        if matches!(st, w::State::Hover | w::State::Pressed) {
            let c = if matches!(st, w::State::Pressed) {
                theme::shade(theme::danger(), 0.82)
            } else {
                theme::danger()
            };
            w::fill_rect(pm, cr, c);
        }
        let fg = if matches!(st, w::State::Hover | w::State::Pressed) {
            theme::text_on_accent()
        } else {
            theme::text_dim()
        };
        let x_sz = theme::font_size_large();
        let xw = fonts.measure("×", x_sz, false);
        let xm = fonts.metrics(x_sz, false);
        fonts.draw(pm, "×", cr.left() + (close_w() - xw) / 2.0,
            (h - (xm.ascent + xm.descent)) / 2.0 + xm.ascent, x_sz, false, fg);
    }
}

/// 떼어 냈던 픽스맵을 표면에 돌려놓고 올린다.
fn put_back(ui: &mut Ui, window: WindowId, pm: Pixmap) {
    if let Some(s) = ui.surface(window) {
        *s.pixmap() = pm;
        s.present_all();
    }
}

/// 썸네일을 그 자리에 축소해 찍는다. 이미 작은 그림이라 최근접으로 충분하다.
fn blit_scaled(dst: &mut Pixmap, src: &Pixmap, dx: i32, dy: i32, dw: u32, dh: u32) {
    let (dstw, dsth) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width(), src.height());
    let spx = src.pixels().to_vec();
    let out = dst.pixels_mut();
    for y in 0..dh {
        let ty = dy + y as i32;
        if ty < 0 || ty >= dsth {
            continue;
        }
        let sy = (y as u64 * sh as u64 / dh.max(1) as u64) as u32;
        for x in 0..dw {
            let tx = dx + x as i32;
            if tx < 0 || tx >= dstw {
                continue;
            }
            let sx = (x as u64 * sw as u64 / dw.max(1) as u64) as u32;
            out[(ty as usize) * (dstw as usize) + tx as usize] =
                spx[(sy.min(sh - 1) * sw + sx.min(sw - 1)) as usize];
        }
    }
}

/// 파일 관리자로 그 파일이 있는 자리를 연다.
pub fn reveal_in_file_manager(path: &Path) {
    // 대부분의 데스크톱이 D-Bus의 FileManager1을 구현하지만, 없으면
    // xdg-open으로 폴더만 연다. 둘 다 없으면 조용히 넘어간다.
    //
    // **`--print-reply` 가 꼭 있어야 한다.** 그게 없으면 `dbus-send` 는
    // 메시지를 넣고 바로 빠져나오면서 **언제나 0** 을 돌려준다. 받을 쪽이
    // 아예 없어도 성공으로 보이니 아래 대체 경로를 영영 타지 못하고,
    // 사용자에게는 "눌러도 아무 일이 없는" 메뉴가 된다. 실제로 그랬다.
    // 게다가 답을 기다리지 않으면 버스가 서비스를 띄우다 말기도 한다.
    //
    // 기다리는 일이니 **따로 떼어 보낸다.** 파일 관리자가 처음 뜨는 데
    // 몇 초가 걸리는데, 그동안 메인 루프가 멈추면 창이 먹통처럼 보인다.
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let parent = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let uri = format!("file://{}", path.display());
        let dbus = std::process::Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--reply-timeout=10000",
                "--dest=org.freedesktop.FileManager1",
                "--type=method_call",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
                &format!("array:string:{uri}"),
                "string:",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if matches!(dbus, Ok(s) if s.success()) {
            qc_debug!("파일 관리자에서 {} 를 보여 줍니다", path.display());
            return;
        }
        qc_debug!("FileManager1 이 없습니다 — 폴더만 엽니다");
        match std::process::Command::new("xdg-open")
            .arg(&parent)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => {}
            Err(e) => qc_warn!("파일 위치를 열지 못했습니다 ({}): {e}", parent.display()),
        }
    });
}
