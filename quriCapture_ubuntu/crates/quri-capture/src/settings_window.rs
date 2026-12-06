//! 설정 창. Windows 판의 SettingsWindow 자리.
//!
//! 저쪽은 Win32 컨트롤을 코드로 배치했고, 여기서는 컨트롤까지 직접 그린다.
//! 겉보기에는 큰 차이지만 하는 일은 같다 — 줄 단위로 라벨과 입력칸을
//! 놓고, 누른 자리를 찾아 값을 바꾸고, 확인을 눌러야 적용한다.
//!
//! **확인을 눌러야 적용된다.** 바꾸는 즉시 반영하면 단축키를 고치다가
//! 중간 상태가 등록되고, 그 조합이 다른 프로그램과 부딪히면 왜 그런지
//! 알기 어렵다. 복사본을 고치고 한 번에 반영한다.

use qc_core::app::hotkey::{self, Hotkey};
use qc_core::app::settings::Settings;
use qc_core::app::{autostart, desktop_keys};
use qc_core::image::Rect;
use qc_core::common::paths;
use qc_core::io::{dialogs, ImageFormat};
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::{Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use qc_core::qc_info;
use tiny_skia::Rect as SkRect;

pub enum SettingsAction {
    /// 확인을 눌렀다. 이 설정으로 바꾼다.
    Apply(Box<Settings>),
    Closed,
    None,
}

/// 어떤 컨트롤인지. 그리기와 클릭 처리가 같은 목록을 본다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Id {
    SaveDir,
    BrowseDir,
    OpenDir,
    Template,
    FormatCombo,
    Quality,
    CopyClipboard,
    SaveFile,
    IncludeCursor,
    ShowMagnifier,
    ShowBorder,
    NotifyCapture,
    MuteAll,
    OpenEditor,
    PinCapture,
    Autostart,
    GrabDesktop,
    HotkeyRegion,
    HotkeyMonitor,
    HotkeyWindow,
    HotkeyRepeat,
    RecommendHotkeys,
    OpenConfigFile,
    Ok,
    Cancel,
}

struct Control {
    id: Id,
    rect: SkRect,
}

// 치수는 **격자 하나**에서 나온다. 들쭉날쭉해 보였던 것은 라벨 달린
// 줄은 x=168 에서, 체크박스는 x=18 에서 시작하고, 오른쪽 끝도 칸마다
// 제각각이었기 때문이다. 왼쪽 선 하나와 오른쪽 선 하나로 모은다.
//
//   pad() ─ 라벨 ─┬─ 칸 ──────────────────────────┬─ pad()
//               │  CONTENT_X              오른쪽 끝
//               ├─ 반 칸 ─┬─ 반 칸 ─┤   ← 체크박스 두 줄
//
// 반 칸 너비가 짧은 입력칸(형식·단축키·단추)의 너비이기도 해서, 세로로
// 선이 두 개만 생긴다.
fn width() -> i32 { theme::px(640.0) as i32 }
fn height() -> i32 { theme::px(860.0) as i32 }
fn pad() -> f32 { theme::px(22.0) }
fn label_w() -> f32 { theme::px(108.0) }
fn row() -> f32 { theme::px(32.0) }
fn gap() -> f32 { theme::px(8.0) }
/// 줄과 줄 사이.
fn row_gap() -> f32 { theme::px(10.0) }
/// 체크박스 한 줄의 높이와 사이.
fn check_h() -> f32 { theme::px(26.0) }
fn check_gap() -> f32 { theme::px(4.0) }
/// 묶음과 묶음 사이.
fn section_gap() -> f32 { theme::px(20.0) }

pub struct SettingsWindow {
    window: WindowId,
    /// 지금 창 크기. 스크롤 한계를 셀 때 쓴다.
    size: (u32, u32),
    /// 고치는 중인 복사본. 확인을 눌러야 바깥으로 나간다.
    draft: Settings,
    original: Settings,
    controls: Vec<Control>,
    hover: Option<Id>,
    pressed: Option<Id>,
    focus: Option<Id>,
    /// 단축키 입력을 기다리는 칸.
    capturing: Option<Id>,
    caret: usize,
    scroll: f32,
    content_h: f32,
    format_open: bool,
    /// 바뀐 설정 때문에 알려 줄 것이 있으면 아래에 한 줄로 적는다.
    note: String,
    pub closed: bool,
}

impl SettingsWindow {
    pub fn open(ui: &mut Ui, settings: &Settings) -> Result<SettingsWindow, String> {
        let screen = ui.screen_rect();
        let h = height().min(screen.height() - 80);
        let rect = Rect::from_xywh(
            screen.left + (screen.width() - width()) / 2,
            screen.top + (screen.height() - h) / 2,
            width(),
            h,
        );
        let window = ui
            .create_window(WindowOptions::new(WindowKind::Dialog, rect, "quriCapture 설정"))?
            .id();
        ui.show(window);

        let mut draft = settings.clone();
        draft.autostart = autostart::is_enabled();

        Ok(SettingsWindow {
            size: (width() as u32, h as u32),
            window,
            original: draft.clone(),
            draft,
            controls: Vec::new(),
            hover: None,
            pressed: None,
            focus: None,
            capturing: None,
            caret: 0,
            scroll: 0.0,
            content_h: 0.0,
            format_open: false,
            note: String::new(),
            closed: false,
        })
    }

    /// 창을 치운다. `Drop` 으로 하지 못하는 것은 `ui` 가 필요해서다 —
    /// 빠뜨리면 닫히지 않는 유령 창이 남는다.
    pub fn destroy(&self, ui: &mut Ui) {
        ui.destroy_window(self.window);
    }

    pub fn window(&self) -> WindowId {
        self.window
    }

    pub fn handle_event(
        &mut self,
        ui: &mut Ui,
        event: &Event,
        fonts: &SharedFonts,
    ) -> SettingsAction {
        if event.window() != self.window {
            return SettingsAction::None;
        }
        match *event {
            Event::Expose { .. } => self.redraw(ui, fonts),

            Event::Resized { width, height, .. } => {
                if (width, height) != self.size {
                    self.size = (width, height);
                    if let Some(s) = ui.surface(self.window) {
                        s.resize(width, height);
                    }
                    self.redraw(ui, fonts);
                }
            }

            Event::CloseRequested { .. } => {
                self.closed = true;
                return SettingsAction::Closed;
            }

            Event::KeyDown { key, mods, native, text, .. } => {
                return self.on_key(ui, key, mods, native, text, fonts)
            }

            Event::MouseMove { x, y, .. } => {
                let h = self.hit(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.redraw(ui, fonts);
                }
            }

            Event::MouseDown { x, y, button, .. } => {
                if button == MouseButton::Left {
                    self.pressed = self.hit(x, y);
                    self.redraw(ui, fonts);
                }
            }

            Event::Wheel { delta, .. } => {
                let view = self.size.1 as f32;
                let max = (self.content_h - view).max(0.0);
                self.scroll = (self.scroll - delta as f32 * theme::px(60.0)).clamp(0.0, max);
                self.redraw(ui, fonts);
            }

            Event::MouseUp { x, y, button, .. } => {
                if button == MouseButton::Left {
                    let up = self.hit(x, y);
                    let pressed = self.pressed.take();
                    if up.is_some() && up == pressed {
                        let action = self.activate(up.unwrap(), x, fonts);
                        self.redraw(ui, fonts);
                        return action;
                    }
                    self.redraw(ui, fonts);
                }
            }

            _ => {}
        }
        SettingsAction::None
    }

    fn on_key(
        &mut self,
        ui: &mut Ui,
        key: Key,
        mods: qc_ui::Modifiers,
        native: u32,
        text: Option<char>,
        fonts: &SharedFonts,
    ) -> SettingsAction {
        // 단축키 입력 대기 중이면 다른 모든 키 처리를 가로챈다.
        //
        // 여기만 **생 키 값**(native)을 쓴다. 사용자가 아무 조합이나 누르면
        // 그대로 적어 두었다가 다음에 다시 잡아야 하는데, 중립 Key 는 우리가
        // 뜻을 아는 키만 담아서 그 용도로는 모자란다.
        if let Some(id) = self.capturing {
            if hotkey::is_modifier_keysym(native) {
                return SettingsAction::None; // 수식 키만 눌렀다. 기다린다.
            }
            match key {
                Key::Escape => {
                    self.capturing = None;
                    self.note = "단축키 입력을 취소했습니다".into();
                }
                Key::Backspace | Key::Delete => {
                    self.set_hotkey(id, Hotkey::none());
                    self.capturing = None;
                }
                _ => {
                    self.set_hotkey(id, Hotkey::new(crate::hotkeys::mods_bits(mods), native));
                    self.capturing = None;
                }
            }
            self.redraw(ui, fonts);
            return SettingsAction::None;
        }

        match key {
            Key::Escape => {
                self.closed = true;
                return SettingsAction::Closed;
            }
            Key::Enter => {
                if self.focus.is_some() {
                    self.focus = None;
                } else {
                    return self.apply();
                }
            }
            Key::Tab => {
                self.focus = match self.focus {
                    Some(Id::SaveDir) => Some(Id::Template),
                    _ => Some(Id::SaveDir),
                };
                self.caret = self.focused_text().chars().count();
            }
            Key::Backspace => {
                if let Some(id) = self.focus {
                    let mut text = self.focused_text();
                    let n = text.chars().count();
                    if self.caret > 0 && self.caret <= n {
                        let at = self.caret - 1;
                        text = text
                            .chars()
                            .enumerate()
                            .filter(|(i, _)| *i != at)
                            .map(|(_, c)| c)
                            .collect();
                        self.caret -= 1;
                        self.set_text(id, text);
                    }
                }
            }
            Key::Left => self.caret = self.caret.saturating_sub(1),
            Key::Right => {
                self.caret = (self.caret + 1).min(self.focused_text().chars().count());
            }
            Key::Home => self.caret = 0,
            Key::End => self.caret = self.focused_text().chars().count(),
            _ => {
                if let (Some(id), Some(ch)) = (self.focus, text) {
                    if !ch.is_control() {
                        let mut text = self.focused_text();
                        let at = self.caret.min(text.chars().count());
                        let mut out: String = text.chars().take(at).collect();
                        out.push(ch);
                        out.extend(text.chars().skip(at));
                        text = out;
                        self.caret = at + 1;
                        self.set_text(id, text);
                    }
                }
            }
        }
        self.redraw(ui, fonts);
        SettingsAction::None
    }

    fn focused_text(&self) -> String {
        match self.focus {
            Some(Id::SaveDir) => self.draft.save_directory.clone(),
            Some(Id::Template) => self.draft.filename_template.clone(),
            _ => String::new(),
        }
    }

    fn set_text(&mut self, id: Id, text: String) {
        match id {
            Id::SaveDir => self.draft.save_directory = text,
            Id::Template => self.draft.filename_template = text,
            _ => {}
        }
    }

    fn set_hotkey(&mut self, id: Id, hk: Hotkey) {
        match id {
            Id::HotkeyRegion => self.draft.hotkey_region = hk,
            Id::HotkeyMonitor => self.draft.hotkey_monitor = hk,
            Id::HotkeyWindow => self.draft.hotkey_window = hk,
            Id::HotkeyRepeat => self.draft.hotkey_repeat = hk,
            _ => return,
        }
        let dups = self.draft.duplicate_hotkeys();
        self.note = if let Some((a, b)) = dups.first() {
            format!("'{a}'와 '{b}'가 같은 조합입니다 — 둘 중 하나만 동작합니다")
        } else {
            format!("{} 으로 바꿨습니다 (확인을 눌러야 적용됩니다)", hk.format())
        };
    }

    fn hotkey_of(&self, id: Id) -> Hotkey {
        match id {
            Id::HotkeyRegion => self.draft.hotkey_region,
            Id::HotkeyMonitor => self.draft.hotkey_monitor,
            Id::HotkeyWindow => self.draft.hotkey_window,
            Id::HotkeyRepeat => self.draft.hotkey_repeat,
            _ => Hotkey::none(),
        }
    }

    fn activate(&mut self, id: Id, click_x: f32, _fonts: &SharedFonts) -> SettingsAction {
        match id {
            Id::SaveDir | Id::Template => {
                self.focus = Some(id);
                self.caret = self.focused_text().chars().count();
            }
            Id::BrowseDir => {
                let start = self.draft.save_dir();
                if let Some(p) = dialogs::pick_directory("저장 폴더 고르기", &start) {
                    self.draft.save_directory = paths::shrink_tilde(&p);
                }
            }
            Id::OpenDir => dialogs::open_path(&self.draft.save_dir()),
            Id::OpenConfigFile => {
                // 파일이 아직 없으면 지금 한 벌 써 두고 연다 — 빈 파일을
                // 여는 것보다 기본값이 보이는 편이 고치기 쉽다.
                let path = Settings::config_path();
                if !path.exists() {
                    let _ = self.draft.save();
                }
                dialogs::open_path(&path);
            }
            Id::FormatCombo => {
                // 목록을 따로 띄우지 않고 차례로 돌린다. 네 가지뿐이라
                // 드롭다운을 만드는 값을 못 한다.
                let all = ImageFormat::all();
                let i = all.iter().position(|f| *f == self.draft.format).unwrap_or(0);
                self.draft.format = all[(i + 1) % all.len()];
                self.note = format!("{} 로 저장합니다", self.draft.format.label());
            }
            Id::Quality => {
                // 슬라이더는 누른 자리로 값을 잡는다.
                if let Some(c) = self.controls.iter().find(|c| c.id == Id::Quality) {
                    let t = ((click_x - c.rect.left() - theme::px(7.0)) / (c.rect.width() - theme::px(14.0))).clamp(0.0, 1.0);
                    self.draft.jpeg_quality = (1.0 + t * 99.0).round() as u32;
                }
            }
            Id::CopyClipboard => self.draft.copy_to_clipboard = !self.draft.copy_to_clipboard,
            Id::SaveFile => self.draft.save_to_file = !self.draft.save_to_file,
            Id::IncludeCursor => self.draft.include_cursor = !self.draft.include_cursor,
            Id::ShowMagnifier => self.draft.show_magnifier = !self.draft.show_magnifier,
            Id::ShowBorder => self.draft.show_capture_border = !self.draft.show_capture_border,
            Id::NotifyCapture => self.draft.notify_on_capture = !self.draft.notify_on_capture,
            Id::MuteAll => {
                self.draft.mute_notifications = !self.draft.mute_notifications;
                self.note = if self.draft.mute_notifications {
                    "알림을 전부 막습니다. 막은 알림은 로그에 남습니다".into()
                } else {
                    String::new()
                };
            }
            Id::OpenEditor => self.draft.open_editor = !self.draft.open_editor,
            Id::PinCapture => self.draft.pin_capture = !self.draft.pin_capture,
            Id::Autostart => self.draft.autostart = !self.draft.autostart,
            Id::GrabDesktop => {
                self.draft.grab_desktop_hotkeys = !self.draft.grab_desktop_hotkeys;
                self.note = if self.draft.grab_desktop_hotkeys {
                    "데스크톱이 쥔 조합을 가져옵니다 (끄면 그대로 돌려줍니다)".into()
                } else {
                    "데스크톱에서 가져왔던 단축키를 확인할 때 돌려줍니다".into()
                };
            }
            Id::HotkeyRegion | Id::HotkeyMonitor | Id::HotkeyWindow | Id::HotkeyRepeat => {
                self.capturing = Some(id);
                self.focus = None;
                self.note = "누를 조합을 입력하세요 (Backspace 지우기 · Esc 취소)".into();
            }
            Id::RecommendHotkeys => {
                self.draft.apply_recommended_hotkeys();
                self.note = "Super+Shift 계열로 되돌렸습니다 (가로채기도 켰습니다)".into();
            }
            Id::Ok => return self.apply(),
            Id::Cancel => {
                self.closed = true;
                return SettingsAction::Closed;
            }
        }
        SettingsAction::None
    }

    fn apply(&mut self) -> SettingsAction {
        let mut out = self.draft.clone();
        out.apply_defaults();

        // 자동 실행은 설정 파일이 아니라 `.desktop` 파일이 정한다.
        if out.autostart != autostart::is_enabled() {
            if let Err(e) = autostart::set_enabled(out.autostart) {
                qc_info!("자동 실행 설정 실패: {e}");
            }
        }

        // 가로채기를 껐으면 빼앗아 온 것을 돌려준다.
        if !out.grab_desktop_hotkeys && !out.released_bindings.is_empty() {
            desktop_keys::restore(&out.released_bindings);
            out.released_bindings.clear();
        }

        self.closed = true;
        SettingsAction::Apply(Box::new(out))
    }

    fn hit(&self, x: f32, y: f32) -> Option<Id> {
        self.controls
            .iter()
            .find(|c| w::hit(c.rect, x, y + self.scroll))
            .map(|c| c.id)
    }

    // -----------------------------------------------------------------------
    // 배치 + 그리기
    //
    // 둘을 한 함수에서 한다. 레이아웃을 따로 두면 두 곳이 어긋나서 "보이는
    // 자리와 눌리는 자리가 다른" 버그가 나는데, 그게 제일 찾기 어렵다.
    // -----------------------------------------------------------------------
    pub fn redraw(&mut self, ui: &mut Ui, fonts: &SharedFonts) {
        let (vw, vh) = (self.size.0 as f32, self.size.1 as f32);
        self.controls.clear();

        // 픽스맵을 잠시 떼어 낸다 — 그리는 동안 `self` 를 통째로 빌려야 해서
        // 표면 빌림과 겹치지 않게 한다.
        let Some(mut pm) = ui
            .surface(self.window)
            .map(|s| std::mem::replace(s.pixmap(), tiny_skia::Pixmap::new(1, 1).unwrap()))
        else {
            return;
        };
        pm.fill(theme::bg());

        let mut y = pad() - self.scroll;
        let fx = pad() + label_w();          // 칸이 시작하는 선
        let fw = vw - fx - pad();          // 칸 하나가 끝까지 쓰는 너비
        let half = (fw - gap()) / 2.0;     // 반 칸 — 체크박스 두 줄과 짧은 입력칸

        // --- 저장 ---
        y = self.section(&mut pm, fonts, "저장", y, vw);

        self.label(&mut pm, fonts, "저장 폴더", y);
        let browse_w = if dialogs::available() { theme::px(88.0) } else { 0.0 };
        let open_w = theme::px(64.0);
        let tf_w = fw - browse_w - open_w - gap() * 2.0;
        self.field(&mut pm, fonts, Id::SaveDir, w::rect(fx, y, tf_w, row()),
            &self.draft.save_directory.clone(),
            &paths::shrink_tilde(&paths::default_save_dir()));
        if browse_w > 0.0 {
            self.button(&mut pm, fonts, Id::BrowseDir, w::rect(fx + tf_w + gap(), y, browse_w, row()), "찾아보기…", false);
        }
        self.button(&mut pm, fonts, Id::OpenDir,
            w::rect(fx + tf_w + browse_w + gap() * 2.0, y, open_w, row()), "열기", false);
        y += row() + row_gap();

        self.label(&mut pm, fonts, "파일 이름", y);
        self.field(&mut pm, fonts, Id::Template, w::rect(fx, y, fw, row()),
            &self.draft.filename_template.clone(), "quriCapture_{date}_{time}");
        y += row() + theme::px(3.0);
        self.hint(&mut pm, fonts, fx, y, "{date} {time} {datetime} {seq} {width} {height}");
        y += theme::px(18.0) + row_gap();

        self.label(&mut pm, fonts, "형식", y);
        let combo_w = theme::px(150.0);
        self.combo(&mut pm, fonts, Id::FormatCombo, w::rect(fx, y, combo_w, row()), self.draft.format.label());
        if self.draft.format == ImageFormat::Jpeg {
            let sx = fx + combo_w + gap() * 2.0;
            let sw = fw - combo_w - gap() * 2.0 - theme::px(56.0);
            self.slider(&mut pm, Id::Quality, w::rect(sx, y, sw, row()),
                (self.draft.jpeg_quality as f32 - 1.0) / 99.0);
            fonts.draw_top_left(&mut pm, &format!("품질 {}", self.draft.jpeg_quality),
                sx + sw + gap(), y + theme::px(9.0), theme::font_size(), false, theme::text_dim());
        } else {
            // 전에는 이것을 hint 로 그렸다. 작고 흐려서 한 줄에 같이 있는
            // 설명이 아니라 어딘가에서 떨어져 나온 글자처럼 보였다.
            fonts.draw_top_left(&mut pm,
                if self.draft.format.keeps_alpha() { "투명도를 그대로 둡니다" } else { "투명한 자리는 흰색이 됩니다" },
                fx + combo_w + gap() * 2.0, y + theme::px(9.0), theme::font_size(), false, theme::text_dim());
        }
        y += row() + section_gap();

        // --- 캡처 동작 ---
        //
        // 체크박스도 칸이 시작하는 선에 맞춘다. 왼쪽 끝에 붙여 두면 라벨
        // 달린 줄과 시작점이 둘로 갈려서 창이 어수선해 보인다.
        y = self.section(&mut pm, fonts, "캡처 동작", y, vw);
        let check = |s: &mut Self, pm: &mut tiny_skia::Pixmap, id: Id, label: &str, on: bool, col: usize, row: f32, enabled: bool| {
            let x = fx + col as f32 * (half + gap());
            s.checkbox(pm, fonts, id, w::rect(x, row, half, check_h()), label, on, enabled);
        };
        check(self, &mut pm, Id::CopyClipboard, "클립보드로 복사", self.draft.copy_to_clipboard, 0, y, true);
        check(self, &mut pm, Id::SaveFile, "파일로 저장", self.draft.save_to_file, 1, y, true);
        y += check_h() + check_gap();
        check(self, &mut pm, Id::IncludeCursor, "커서 포함", self.draft.include_cursor, 0, y, true);
        check(self, &mut pm, Id::ShowMagnifier, "선택 중 돋보기", self.draft.show_magnifier, 1, y, true);
        y += check_h() + check_gap();
        check(self, &mut pm, Id::OpenEditor, "캡처 후 편집 창 열기", self.draft.open_editor, 0, y, true);
        check(self, &mut pm, Id::PinCapture, "캡처를 화면에 고정", self.draft.pin_capture, 1, y, true);
        y += check_h() + check_gap();
        check(self, &mut pm, Id::ShowBorder, "캡처한 영역에 테두리 표시", self.draft.show_capture_border, 0, y, true);
        y += check_h() + section_gap();

        // --- 알림 ---
        y = self.section(&mut pm, fonts, "알림", y, vw);
        // 모든 알림 끄기가 켜져 있으면 위쪽 체크는 하는 일이 없어진다.
        let notify_enabled = !self.draft.mute_notifications;
        check(self, &mut pm, Id::NotifyCapture, "캡처 후 알림 표시", self.draft.notify_on_capture, 0, y, notify_enabled);
        check(self, &mut pm, Id::MuteAll, "모든 알림 끄기", self.draft.mute_notifications, 1, y, true);
        y += check_h() + theme::px(2.0);
        self.hint(&mut pm, fonts, fx, y,
            "모두 끄면 실패·경고 알림까지 막습니다. 막은 알림도 로그에는 남습니다.");
        y += theme::px(18.0) + section_gap();

        // --- 단축키 ---
        y = self.section(&mut pm, fonts, "전역 단축키", y, vw);
        // 네 줄 오른쪽이 통째로 비어 있었다. 거기에 「그 밖의 단축키
        // 설정」 둘을 넣는다 — 창이 한 화면에 들어가 스크롤이 없어진다.
        let col1 = fx + half + gap();
        let hk_top = y;
        for (id, name) in [
            (Id::HotkeyRegion, "영역 선택"),
            (Id::HotkeyMonitor, "모니터 전체"),
            (Id::HotkeyWindow, "활성 창"),
            (Id::HotkeyRepeat, "직전 영역 다시"),
        ] {
            self.label(&mut pm, fonts, name, y);
            let hk = self.hotkey_of(id);
            let text = if self.capturing == Some(id) {
                "조합을 누르세요…".to_string()
            } else if hk.enabled() {
                hk.format()
            } else {
                "사용 안 함".to_string()
            };
            self.hotkey_field(&mut pm, fonts, id, w::rect(fx, y, half, row()), &text);
            y += row() + theme::px(6.0);
        }
        self.button(&mut pm, fonts, Id::RecommendHotkeys,
            w::rect(col1, hk_top, half, row()), "추천 기본값 (Super+Shift)", false);
        self.checkbox(&mut pm, fonts, Id::GrabDesktop,
            w::rect(col1, hk_top + row() + theme::px(9.0), half, check_h()),
            "데스크톱 단축키도 가로채기", self.draft.grab_desktop_hotkeys, desktop_keys::gsettings_available());
        let grab_hint = if desktop_keys::gsettings_available() {
            "켜면 GNOME에서 가져오고, 끄면 돌려줍니다."
        } else {
            "gsettings가 없어 할 일이 없습니다."
        };
        self.hint(&mut pm, fonts, col1 + theme::px(26.0), hk_top + row() + check_h() + theme::px(11.0), grab_hint);
        y += section_gap() - theme::px(6.0);

        // --- 일반 ---
        //
        // 자동 실행은 캡처 동작이 아니다. 「캡처할 때 무엇을 하나」 묶음에
        // 끼어 있어서 찾는 사람이 엉뚱한 데를 보게 됐다.
        y = self.section(&mut pm, fonts, "일반", y, vw);
        self.checkbox(&mut pm, fonts, Id::Autostart, w::rect(fx, y, fw, check_h()),
            "로그인할 때 자동 실행", self.draft.autostart, true);
        y += check_h() + row_gap();

        self.label(&mut pm, fonts, "설정 파일", y);
        let cfg = Settings::config_path();
        fonts.draw_top_left(&mut pm, &format!(
            "{}{}", paths::shrink_tilde(&cfg),
            if Settings::is_portable() { "  (포터블 모드)" } else { "" }
        ), fx, y - self.scroll + theme::px(10.0), theme::font_size_small(), false, theme::text_dim());
        self.button(&mut pm, fonts, Id::OpenConfigFile, w::rect(col1, y, half, row()), "설정 파일 열기", false);
        y += row() + pad();

        self.content_h = y + self.scroll + theme::px(60.0);

        // --- 아래 고정 줄 (확인 / 취소) ---
        let bar_h = theme::px(56.0);
        let bar_y = vh - bar_h;
        w::fill_rect(&mut pm, w::rect(0.0, bar_y, vw, bar_h), theme::bg_raised());
        w::separator(&mut pm, 0.0, vw, bar_y);
        if !self.note.is_empty() {
            let shown = fonts.ellipsize(&self.note, theme::font_size_small(), false, vw - theme::px(230.0));
            fonts.draw_top_left(&mut pm, &shown, pad(), bar_y + theme::px(20.0), theme::font_size_small(), false, theme::text_dim());
        }
        // 아래 줄 컨트롤은 스크롤을 타지 않는다. hit()이 scroll을 더하므로
        // 등록할 때 빼 둔다.
        let ok_r = w::rect(vw - pad() - theme::px(96.0), bar_y + theme::px(12.0), theme::px(96.0), theme::px(32.0));
        let cancel_r = w::rect(vw - pad() - theme::px(96.0) - gap() - theme::px(80.0), bar_y + theme::px(12.0), theme::px(80.0), theme::px(32.0));
        self.fixed_button(&mut pm, fonts, Id::Cancel, cancel_r, "취소", false);
        self.fixed_button(&mut pm, fonts, Id::Ok, ok_r, "확인", true);

        // 스크롤 막대
        if self.content_h > vh {
            w::scrollbar(&mut pm, w::rect(vw - theme::px(8.0), theme::px(4.0), theme::px(5.0), bar_y - theme::px(8.0)), self.scroll, bar_y, self.content_h);
        }

        if let Some(s) = ui.surface(self.window) {
            *s.pixmap() = pm;
            s.present_all();
        }
    }

    // --- 그리기 도우미 ---

    fn section(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, title: &str, y: f32, vw: f32) -> f32 {
        fonts.draw_top_left(pm, title, pad(), y, theme::font_size(), true, theme::accent());
        w::separator(pm, pad(), vw - pad(), y + theme::px(21.0));
        y + theme::px(30.0)
    }

    fn label(&self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, text: &str, y: f32) {
        fonts.draw_top_left(pm, text, pad(), y + theme::px(8.0), theme::font_size(), false, theme::text_dim());
    }

    fn hint(&self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, x: f32, y: f32, text: &str) {
        fonts.draw_top_left(pm, text, x, y, theme::font_size_small(), false, theme::text_faint());
    }

    fn state_of(&self, id: Id, enabled: bool) -> w::State {
        w::State::from(self.hover == Some(id), self.pressed == Some(id), enabled)
    }

    fn button(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, accent: bool) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::button(pm, fonts, draw_r, label, self.state_of(id, true),
            &w::ButtonStyle { accent, ..Default::default() });
    }

    /// 아래 고정 줄용 — 스크롤을 타지 않는다.
    fn fixed_button(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, accent: bool) {
        self.controls.push(Control { id, rect: w::rect(r.left(), r.top() + self.scroll, r.width(), r.height()) });
        w::button(pm, fonts, r, label, self.state_of(id, true),
            &w::ButtonStyle { accent, ..Default::default() });
    }

    fn checkbox(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, on: bool, enabled: bool) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::checkbox(pm, fonts, draw_r, label, on, self.state_of(id, enabled));
    }

    fn field(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str, placeholder: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        let focused = self.focus == Some(id);
        w::text_field(pm, fonts, draw_r, text, placeholder, focused, focused.then_some(self.caret));
    }

    fn hotkey_field(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        let capturing = self.capturing == Some(id);
        w::text_field(pm, fonts, draw_r, text, "", capturing, None);
        if !capturing && self.hover == Some(id) {
            w::stroke_rounded(pm, draw_r, theme::radius(), theme::border_strong(), 1.0);
        }
    }

    fn combo(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::combo(pm, fonts, draw_r, text, self.state_of(id, true), self.format_open);
    }

    fn slider(&mut self, pm: &mut tiny_skia::Pixmap, id: Id, r: SkRect, value: f32) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::slider(pm, draw_r, value, self.state_of(id, true));
    }

    /// 취소하고 닫을 때 바뀐 것이 있었는지. 로그에 적는다.
    pub fn was_modified(&self) -> bool {
        serde_json::to_string(&self.draft).ok() != serde_json::to_string(&self.original).ok()
    }
}

