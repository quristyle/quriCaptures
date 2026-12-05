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
use qc_ui::x11::SharedX11;
use qc_core::common::paths;
use qc_core::io::{dialogs, ImageFormat};
use qc_ui::x11::keyboard::modifiers_of;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::x11::{window as winmod, Keyboard, Surface, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
use qc_core::qc_info;
use tiny_skia::Rect as SkRect;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::Window;
use x11rb::protocol::Event;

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

const WIDTH: i32 = 620;
const HEIGHT: i32 = 700;
const PAD: f32 = 18.0;
const LABEL_W: f32 = 150.0;
const ROW: f32 = 34.0;
const GAP: f32 = 8.0;

pub struct SettingsWindow {
    x11: SharedX11,
    window: Window,
    surface: Surface,
    keyboard: Keyboard,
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
    pub fn open(x11: SharedX11, settings: &Settings) -> Result<SettingsWindow, String> {
        let screen = x11.refresh_screen_size();
        let h = HEIGHT.min(screen.height() - 80);
        let rect = Rect::from_xywh(
            screen.left + (screen.width() - WIDTH) / 2,
            screen.top + (screen.height() - h) / 2,
            WIDTH,
            h,
        );
        let window = winmod::create(&x11, WindowOptions::new(WindowKind::Normal, rect, "quriCapture 설정"))?;
        winmod::map(&x11, window);
        let keyboard = Keyboard::new(x11.clone());
        let surface = Surface::new(x11.clone(), window, WIDTH as u32, h as u32)?;

        let mut draft = settings.clone();
        draft.autostart = autostart::is_enabled();

        Ok(SettingsWindow {
            x11,
            window,
            surface,
            keyboard,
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

    pub fn window(&self) -> Window {
        self.window
    }

    pub fn handle_event(&mut self, event: &Event, fonts: &SharedFonts) -> SettingsAction {
        match event {
            Event::Expose(e) if e.window == self.window => self.redraw(fonts),
            Event::ConfigureNotify(e) if e.window == self.window => {
                if self.surface.resize(e.width as u32, e.height as u32) {
                    self.redraw(fonts);
                }
            }
            Event::ClientMessage(e)
                if e.window == self.window
                    && e.data.as_data32()[0] == self.x11.atoms.WM_DELETE_WINDOW =>
            {
                self.closed = true;
                return SettingsAction::Closed;
            }
            Event::KeyPress(e) if e.event == self.window => {
                return self.on_key(e.detail, u16::from(e.state), fonts);
            }
            Event::MotionNotify(e) if e.event == self.window => {
                let mut p = (e.event_x as f32, e.event_y as f32);
                while let Ok(Some(Event::MotionNotify(m))) = self.x11.conn.poll_for_event() {
                    if m.event == self.window {
                        p = (m.event_x as f32, m.event_y as f32);
                    }
                }
                let h = self.hit(p.0, p.1);
                if h != self.hover {
                    self.hover = h;
                    self.redraw(fonts);
                }
            }
            Event::ButtonPress(e) if e.event == self.window => match e.detail {
                1 => {
                    self.pressed = self.hit(e.event_x as f32, e.event_y as f32);
                    self.redraw(fonts);
                }
                4 | 5 => {
                    let dir = if e.detail == 4 { -1.0 } else { 1.0 };
                    let view = self.surface.height() as f32;
                    let max = (self.content_h - view).max(0.0);
                    self.scroll = (self.scroll + dir * 60.0).clamp(0.0, max);
                    self.redraw(fonts);
                }
                _ => {}
            },
            Event::ButtonRelease(e) if e.event == self.window && e.detail == 1 => {
                let up = self.hit(e.event_x as f32, e.event_y as f32);
                let pressed = self.pressed.take();
                if up.is_some() && up == pressed {
                    let action = self.activate(up.unwrap(), e.event_x as f32, fonts);
                    self.redraw(fonts);
                    return action;
                }
                self.redraw(fonts);
            }
            _ => {}
        }
        SettingsAction::None
    }

    fn on_key(&mut self, code: u8, state: u16, fonts: &SharedFonts) -> SettingsAction {
        use qc_core::app::hotkey::keysym;
        let sym = self.keyboard.keysym(code, state);

        // 단축키 입력 대기 중이면 다른 모든 키 처리를 가로챈다.
        if let Some(id) = self.capturing {
            if hotkey::is_modifier_keysym(self.keyboard.base_keysym(code)) {
                return SettingsAction::None; // 수식 키만 눌렀다. 기다린다.
            }
            if sym == keysym::ESCAPE {
                self.capturing = None;
                self.note = "단축키 입력을 취소했습니다".into();
            } else if sym == keysym::BACKSPACE || sym == keysym::DELETE {
                self.set_hotkey(id, Hotkey::none());
                self.capturing = None;
            } else {
                // keysym을 소문자 기준으로 되돌린다 — Shift+S로 잡았을 때
                // 'S'가 아니라 's'로 저장해야 설정 파일이 일관된다.
                let base = self.keyboard.base_keysym(code);
                let hk = Hotkey::new(modifiers_of(state), if base != 0 { base } else { sym });
                self.set_hotkey(id, hk);
                self.capturing = None;
            }
            self.redraw(fonts);
            return SettingsAction::None;
        }

        match sym {
            keysym::ESCAPE => {
                self.closed = true;
                return SettingsAction::Closed;
            }
            keysym::RETURN => {
                if self.focus.is_some() {
                    self.focus = None;
                } else {
                    return self.apply();
                }
            }
            keysym::TAB => {
                self.focus = match self.focus {
                    Some(Id::SaveDir) => Some(Id::Template),
                    _ => Some(Id::SaveDir),
                };
                self.caret = self.focused_text().chars().count();
            }
            keysym::BACKSPACE => {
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
            keysym::LEFT => self.caret = self.caret.saturating_sub(1),
            keysym::RIGHT => {
                self.caret = (self.caret + 1).min(self.focused_text().chars().count());
            }
            keysym::HOME => self.caret = 0,
            keysym::END => self.caret = self.focused_text().chars().count(),
            _ => {
                if let (Some(id), Some(ch)) = (self.focus, self.keyboard.char_for(sym, state)) {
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
        self.redraw(fonts);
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
                    let t = ((click_x - c.rect.left() - 7.0) / (c.rect.width() - 14.0)).clamp(0.0, 1.0);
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
    pub fn redraw(&mut self, fonts: &SharedFonts) {
        let vw = self.surface.width() as f32;
        let vh = self.surface.height() as f32;
        self.controls.clear();

        let mut pm = std::mem::replace(&mut self.surface.pixmap, tiny_skia::Pixmap::new(1, 1).unwrap());
        pm.fill(theme::bg());

        let mut y = PAD - self.scroll;
        let field_x = PAD + LABEL_W;
        let field_w = vw - field_x - PAD;

        // --- 저장 ---
        y = self.section(&mut pm, fonts, "저장", y, vw);

        self.label(&mut pm, fonts, "저장 폴더", y);
        let browse_w = if dialogs::available() { 90.0 } else { 0.0 };
        let open_w = 76.0;
        let tf_w = field_w - browse_w - open_w - GAP * 2.0;
        self.field(&mut pm, fonts, Id::SaveDir, w::rect(field_x, y, tf_w, ROW),
            &self.draft.save_directory.clone(),
            &paths::shrink_tilde(&paths::default_save_dir()));
        if browse_w > 0.0 {
            self.button(&mut pm, fonts, Id::BrowseDir, w::rect(field_x + tf_w + GAP, y, browse_w, ROW), "찾아보기…", false);
        }
        self.button(&mut pm, fonts, Id::OpenDir,
            w::rect(field_x + tf_w + browse_w + GAP * 2.0, y, open_w, ROW), "열기", false);
        y += ROW + GAP;

        self.label(&mut pm, fonts, "파일 이름", y);
        self.field(&mut pm, fonts, Id::Template, w::rect(field_x, y, field_w, ROW),
            &self.draft.filename_template.clone(), "quriCapture_{date}_{time}");
        y += ROW + 2.0;
        self.hint(&mut pm, fonts, field_x, y, "{date} {time} {datetime} {seq} {width} {height}");
        y += 20.0 + GAP;

        self.label(&mut pm, fonts, "형식", y);
        let combo_w = 130.0;
        self.combo(&mut pm, fonts, Id::FormatCombo, w::rect(field_x, y, combo_w, ROW), self.draft.format.label());
        if self.draft.format == ImageFormat::Jpeg {
            let sx = field_x + combo_w + GAP * 2.0;
            let sw = field_w - combo_w - GAP * 2.0 - 54.0;
            self.slider(&mut pm, Id::Quality, w::rect(sx, y, sw, ROW),
                (self.draft.jpeg_quality as f32 - 1.0) / 99.0);
            fonts.draw_top_left(&mut pm, &format!("품질 {}", self.draft.jpeg_quality),
                sx + sw + GAP, y + 9.0, theme::FONT_SIZE, false, theme::text_dim());
        } else {
            self.hint(&mut pm, fonts, field_x + combo_w + GAP * 2.0, y + 9.0,
                if self.draft.format.keeps_alpha() { "투명도 유지" } else { "투명한 자리는 흰색이 됩니다" });
        }
        y += ROW + GAP * 2.0;

        // --- 동작 ---
        y = self.section(&mut pm, fonts, "캡처 동작", y, vw);
        let col_w = (vw - PAD * 2.0 - GAP) / 2.0;
        let check = |s: &mut Self, pm: &mut tiny_skia::Pixmap, id: Id, label: &str, on: bool, col: usize, row: f32, enabled: bool| {
            let x = PAD + col as f32 * (col_w + GAP);
            s.checkbox(pm, fonts, id, w::rect(x, row, col_w, 26.0), label, on, enabled);
        };
        check(self, &mut pm, Id::CopyClipboard, "클립보드로 복사", self.draft.copy_to_clipboard, 0, y, true);
        check(self, &mut pm, Id::SaveFile, "파일로 저장", self.draft.save_to_file, 1, y, true);
        y += 28.0;
        check(self, &mut pm, Id::IncludeCursor, "커서 포함", self.draft.include_cursor, 0, y, true);
        check(self, &mut pm, Id::ShowMagnifier, "선택 중 돋보기", self.draft.show_magnifier, 1, y, true);
        y += 28.0;
        check(self, &mut pm, Id::OpenEditor, "캡처 후 편집 창 열기", self.draft.open_editor, 0, y, true);
        check(self, &mut pm, Id::PinCapture, "캡처를 화면에 고정", self.draft.pin_capture, 1, y, true);
        y += 28.0;
        check(self, &mut pm, Id::ShowBorder, "캡처한 영역에 테두리 표시", self.draft.show_capture_border, 0, y, true);
        check(self, &mut pm, Id::Autostart, "로그인할 때 자동 실행", self.draft.autostart, 1, y, true);
        y += 28.0 + GAP;

        // --- 알림 ---
        y = self.section(&mut pm, fonts, "알림", y, vw);
        // 모든 알림 끄기가 켜져 있으면 위쪽 체크는 하는 일이 없어진다.
        let notify_enabled = !self.draft.mute_notifications;
        check(self, &mut pm, Id::NotifyCapture, "캡처 후 알림 표시", self.draft.notify_on_capture, 0, y, notify_enabled);
        y += 28.0;
        check(self, &mut pm, Id::MuteAll, "모든 알림 끄기 (실패·경고 알림까지)", self.draft.mute_notifications, 0, y, true);
        y += 26.0;
        self.hint(&mut pm, fonts, PAD + 26.0, y,
            "발표·화면 녹화용. 막은 알림도 로그에는 그대로 남습니다.");
        y += 22.0 + GAP;

        // --- 단축키 ---
        y = self.section(&mut pm, fonts, "전역 단축키", y, vw);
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
            self.hotkey_field(&mut pm, fonts, id, w::rect(field_x, y, 230.0, ROW), &text);
            y += ROW + 6.0;
        }
        self.button(&mut pm, fonts, Id::RecommendHotkeys,
            w::rect(field_x, y, 260.0, ROW), "추천 기본값 (Super+Shift 계열)", false);
        y += ROW + 6.0;
        self.checkbox(&mut pm, fonts, Id::GrabDesktop,
            w::rect(PAD, y, vw - PAD * 2.0, 26.0),
            "데스크톱이 쓰는 단축키도 가로채기", self.draft.grab_desktop_hotkeys, desktop_keys::gsettings_available());
        y += 26.0;
        let grab_hint = if desktop_keys::gsettings_available() {
            "GNOME이 Super+Shift+S를 쥐고 있습니다. 켜 두면 가져오고, 끄면 돌려줍니다."
        } else {
            "gsettings가 없어 이 데스크톱에서는 할 일이 없습니다."
        };
        self.hint(&mut pm, fonts, PAD + 26.0, y, grab_hint);
        y += 22.0 + GAP;

        // --- 설정 파일 ---
        y = self.section(&mut pm, fonts, "설정 파일", y, vw);
        let cfg = Settings::config_path();
        self.hint(&mut pm, fonts, PAD, y, &format!(
            "{}{}", paths::shrink_tilde(&cfg),
            if Settings::is_portable() { "  (포터블 모드)" } else { "" }
        ));
        y += 22.0;
        self.button(&mut pm, fonts, Id::OpenConfigFile, w::rect(PAD, y, 140.0, ROW), "설정 파일 열기", false);
        y += ROW + PAD;

        self.content_h = y + self.scroll + 60.0;

        // --- 아래 고정 줄 (확인 / 취소) ---
        let bar_h = 56.0;
        let bar_y = vh - bar_h;
        w::fill_rect(&mut pm, w::rect(0.0, bar_y, vw, bar_h), theme::bg_raised());
        w::separator(&mut pm, 0.0, vw, bar_y);
        if !self.note.is_empty() {
            let shown = fonts.ellipsize(&self.note, theme::FONT_SIZE_SMALL, false, vw - 230.0);
            fonts.draw_top_left(&mut pm, &shown, PAD, bar_y + 20.0, theme::FONT_SIZE_SMALL, false, theme::text_dim());
        }
        // 아래 줄 컨트롤은 스크롤을 타지 않는다. hit()이 scroll을 더하므로
        // 등록할 때 빼 둔다.
        let ok_r = w::rect(vw - PAD - 96.0, bar_y + 12.0, 96.0, 32.0);
        let cancel_r = w::rect(vw - PAD - 96.0 - GAP - 80.0, bar_y + 12.0, 80.0, 32.0);
        self.fixed_button(&mut pm, fonts, Id::Cancel, cancel_r, "취소", false);
        self.fixed_button(&mut pm, fonts, Id::Ok, ok_r, "확인", true);

        // 스크롤 막대
        if self.content_h > vh {
            w::scrollbar(&mut pm, w::rect(vw - 8.0, 4.0, 5.0, bar_y - 8.0), self.scroll, bar_y, self.content_h, 1.0);
        }

        self.surface.pixmap = pm;
        self.surface.present_all();
    }

    // --- 그리기 도우미 ---

    fn section(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, title: &str, y: f32, vw: f32) -> f32 {
        fonts.draw_top_left(pm, title, PAD, y, theme::FONT_SIZE, true, theme::accent());
        w::separator(pm, PAD, vw - PAD, y + 21.0);
        y + 30.0
    }

    fn label(&self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, text: &str, y: f32) {
        fonts.draw_top_left(pm, text, PAD, y + 8.0, theme::FONT_SIZE, false, theme::text_dim());
    }

    fn hint(&self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, x: f32, y: f32, text: &str) {
        fonts.draw_top_left(pm, text, x, y, theme::FONT_SIZE_SMALL, false, theme::text_faint());
    }

    fn state_of(&self, id: Id, enabled: bool) -> w::State {
        w::State::from(self.hover == Some(id), self.pressed == Some(id), enabled)
    }

    fn button(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, accent: bool) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::button(pm, fonts, draw_r, label, self.state_of(id, true),
            &w::ButtonStyle { accent, ..Default::default() }, 1.0);
    }

    /// 아래 고정 줄용 — 스크롤을 타지 않는다.
    fn fixed_button(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, accent: bool) {
        self.controls.push(Control { id, rect: w::rect(r.left(), r.top() + self.scroll, r.width(), r.height()) });
        w::button(pm, fonts, r, label, self.state_of(id, true),
            &w::ButtonStyle { accent, ..Default::default() }, 1.0);
    }

    fn checkbox(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, label: &str, on: bool, enabled: bool) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::checkbox(pm, fonts, draw_r, label, on, self.state_of(id, enabled), 1.0);
    }

    fn field(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str, placeholder: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        let focused = self.focus == Some(id);
        w::text_field(pm, fonts, draw_r, text, placeholder, focused, focused.then_some(self.caret), 1.0);
    }

    fn hotkey_field(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        let capturing = self.capturing == Some(id);
        w::text_field(pm, fonts, draw_r, text, "", capturing, None, 1.0);
        if !capturing && self.hover == Some(id) {
            w::stroke_rounded(pm, draw_r, theme::RADIUS, theme::border_strong(), 1.0);
        }
    }

    fn combo(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, id: Id, r: SkRect, text: &str) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::combo(pm, fonts, draw_r, text, self.state_of(id, true), self.format_open, 1.0);
    }

    fn slider(&mut self, pm: &mut tiny_skia::Pixmap, id: Id, r: SkRect, value: f32) {
        self.controls.push(Control { id, rect: r });
        let draw_r = w::rect(r.left(), r.top() - self.scroll, r.width(), r.height());
        w::slider(pm, draw_r, value, self.state_of(id, true), 1.0);
    }

    /// 취소하고 닫을 때 바뀐 것이 있었는지. 로그에 적는다.
    pub fn was_modified(&self) -> bool {
        serde_json::to_string(&self.draft).ok() != serde_json::to_string(&self.original).ok()
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        winmod::destroy(&self.x11, self.window);
    }
}
