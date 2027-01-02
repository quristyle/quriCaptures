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
use qc_core::app::autostart;
use qc_core::app::update::{self, Phase, Release, Updater};
// gsettings 로 데스크톱 단축키를 주고받는 일은 X11 에만 있다. Windows 에서
// 같은 자리는 저수준 키보드 후크이고, 그쪽은 `qc_ui::Hotkeys` 가 맡는다.
#[cfg(unix)]
use qc_core::app::desktop_keys;
use qc_core::image::Rect;
use qc_core::common::paths;
use qc_core::io::ImageFormat;
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_ui::{dialogs, Event, Key, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use qc_core::qc_info;
use tiny_skia::Rect as SkRect;

/// 「최신 버전으로 업데이트」가 다 됐나 — 이제 바꿔 뜰 때인가.
///
/// 따로 떼어 둔 것은 **틀리면 창이 소리 없이 사라지기** 때문이다. 누르지도
/// 않았는데 참이면 설정을 보던 사람의 창이 닫히고, 갈아 끼운 뒤에도 거짓이면
/// 새 판이 영영 안 뜬다. 창을 띄워 놓고는 경우를 하나씩 짚어 볼 수 없다.
fn restart_now(pressed: bool, phase: &Phase) -> bool {
    pressed && matches!(phase, Phase::Done(_))
}

pub enum SettingsAction {
    /// 확인을 눌렀다. 이 설정으로 바꾼다.
    Apply(Box<Settings>),
    Closed,
    /// 업데이트를 갈아 끼웠다. 부르는 쪽이 새 실행 파일로 다시 시작해야 한다.
    Restart,
    None,
}

/// 설정 묶음. 한 화면에 다 쏟아 놓으면 찾는 항목을 못 찾는다.
///
/// 나누는 기준은 **언제 찾게 되나**다.
///
/// * `저장` — 처음 한 번 정하고 잘 안 건드린다 (폴더·이름·형식)
/// * `캡처` — 쓰다가 마음이 바뀌면 들어온다 (클립보드·편집창·돋보기)
/// * `단축키` — 조합이 안 먹을 때만 들어온다
/// * `일반` — 알림·자동 실행·설정 파일
/// * `업데이트` — 새 버전 확인과 갈아 끼우기
/// * `제작자` — 만든 사람과 닿는 길. 평생 한두 번 볼 자리라 맨 끝이다.
///
/// 「알림」을 `일반`에 둔 것은 두 칸뿐이라 탭 하나를 쓰기 아까워서다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Save,
    Capture,
    Hotkeys,
    General,
    Update,
    About,
}

impl Tab {
    fn all() -> &'static [Tab] {
        &[Tab::Save, Tab::Capture, Tab::Hotkeys, Tab::General, Tab::Update, Tab::About]
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Save => "저장",
            Tab::Capture => "캡처",
            Tab::Hotkeys => "단축키",
            Tab::General => "일반",
            Tab::Update => "업데이트",
            Tab::About => "제작자",
        }
    }
}

/// 어떤 컨트롤인지. 그리기와 클릭 처리가 같은 목록을 본다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Id {
    /// 우리가 그린 제목 표시줄. 누르면 OS 가 창을 끈다.
    TitleBar,
    /// 제목 표시줄 오른쪽의 닫기(×).
    Close,
    /// 작업 표시줄로 내린다.
    Minimize,
    /// 탭 하나. 묶음을 바꾼다.
    Tab(Tab),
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
    EditorOnTop,
    PinCapture,
    Autostart,
    GrabDesktop,
    HotkeyRegion,
    HotkeyMonitor,
    HotkeyWindow,
    HotkeyRepeat,
    /// 한/영 전환. 캡처가 아니지만 같은 키 공간을 쓰므로 같은 탭에 있다.
    HotkeyHangul,
    /// 한/영 전환 단축키를 쓸지. 기본은 끔.
    HangulEnabled,
    /// Caps Lock 을 Ctrl 로 쓸지. 기본은 끔.
    CapsLockCtrl,
    RecommendHotkeys,
    OpenConfigFile,
    /// 깃허브에 새 버전이 있는지 물어본다.
    AutoUpdate,
    UpdateNow,
    CheckUpdate,
    /// 찾은 새 버전을 받아 갈아 끼운다.
    InstallUpdate,
    /// 배포 사이트를 브라우저로 연다 — 직접 받아 갈 사람용.
    DownloadPage,
    /// 만든 사람에게 편지를 쓴다.
    AuthorMail,
    /// 홈페이지를 브라우저로 연다.
    Homepage,
    /// 문의 페이지를 브라우저로 연다.
    ContactPage,
    /// 갈아 끼운 뒤 다시 시작한다.
    RestartNow,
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
// 한 묶음만 보이므로 창이 작아졌다. 전에는 다섯 묶음을 세로로 이어
// 붙여 860 이었고, 그래도 넘쳐서 스크롤이 생겼다. 지금은 제일 긴 묶음
// (일반)이 280 쯤이라 아래 고정 줄까지 넣어도 남는다.
fn height() -> i32 { theme::px(430.0) as i32 }
/// 탭 줄의 높이.
fn tab_h() -> f32 { theme::px(38.0) }
/// 우리가 그리는 제목 표시줄의 높이.
fn title_h() -> f32 { theme::px(40.0) }
/// 제목 표시줄의 왼쪽 들여쓰기. **본문 여백(22)과 다른 값이다.**
///
/// 22 로 두면 오른쪽으로 밀린 것처럼 보인다. 재 보면 이유가 분명하다 —
/// 오른쪽 끝 단추는 폭이 44 라 그 안의 기호 **중심**이 가장자리에서 22 에
/// 선다. 왼쪽은 16px 아이콘의 **왼쪽 끝**이 22 라 중심이 30 이다. 8px 이
/// 어긋나고, 그 차이가 "살짝 오른쪽" 으로 읽힌다.
///
/// 14 로 두면 아이콘 중심이 22 에 서서 오른쪽 기호와 맞물린다.
fn title_pad() -> f32 { theme::px(14.0) }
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
    /// 지금 보고 있는 묶음.
    tab: Tab,
    /// 제목 표시줄을 끄는 중. (누를 때의 포인터 화면 좌표, 그때의 창 자리)
    drag: Option<((i32, i32), Rect)>,
    format_open: bool,
    /// 바뀐 설정 때문에 알려 줄 것이 있으면 아래에 한 줄로 적는다.
    note: String,
    /// 업데이트 확인·내려받기. 일은 **다른 실마리에서** 돈다 — 여기서는
    /// 지금 어디까지 왔는지만 물어보고 그린다.
    updater: Updater,
    /// 이 설치를 스스로 바꿀 수 있는지. **한 번만 본다** — 알아보는 길이
    /// 폴더에 시험 파일을 썼다 지우는 것이라, 다시 그릴 때마다 부르면
    /// 마우스를 움직이는 동안 초당 수십 번 디스크를 건드린다.
    install_kind: Option<update::Install>,
    /// 「최신 버전으로 업데이트」를 눌렀다. 다 되면 묻지 않고 다시 뜬다.
    ///
    /// 누른 사람의 뜻이 **바꾸는 것**이지 받아 두는 것이 아니라서다. 자동
    /// 업데이트가 손이 빌 때를 기다리는 것과 다르다 — 그쪽은 아무도 부탁하지
    /// 않은 일이고, 이쪽은 지금 이 창을 보며 누른 일이다.
    restart_when_done: bool,
    /// 마지막으로 그렸을 때의 [`Updater::generation`]. 다르면 다시 그린다.
    drawn_gen: u64,
    pub closed: bool,
}

impl SettingsWindow {
    /// `screen` 은 **띄울 모니터**다. 부르는 쪽이 정한다 — 창 층은 커서가
    /// 어느 모니터에 있는지 모르고, `Ui::screen_rect()` 는 모든 모니터를
    /// 합친 가상 화면이라 거기 가운데를 잡으면 모니터 경계에 걸친다.
    /// `updater` 는 상주 프로세스가 쥐고 있는 것을 **복제해서** 받는다.
    /// 여기서 새로 만들면 자동 업데이트가 받는 중인 것을 이 창이 모르고,
    /// 「새 버전 확인」이 같은 자리에 두 번째 내려받기를 걸 수 있다.
    pub fn open(
        ui: &mut Ui,
        settings: &Settings,
        screen: Rect,
        updater: Updater,
    ) -> Result<SettingsWindow, String> {
        let h = height().min(screen.height() - 80);
        let rect = Rect::from_xywh(
            screen.left + (screen.width() - width()) / 2,
            screen.top + (screen.height() - h) / 2,
            width(),
            h,
        );
        // 장식 없는 창. 제목 표시줄·테두리·닫기 단추를 우리가 그린다
        // (`redraw` 의 `title_bar`). OS 가 그려 주는 것과 섞이면 창 하나에
        // 테마가 둘이 되어 — 바깥은 OS 색, 안쪽은 우리 색 — 어수선하다.
        let window = ui
            .create_window(WindowOptions::new(WindowKind::Frameless, rect, "quriCapture 설정"))?
            .id();
        // Windows 11 이면 모서리를 깎아 준다. 그 밖에서는 아무 일도 없다.
        ui.set_square_corners(window);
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
            tab: Tab::Save,
            drag: None,
            format_open: false,
            note: String::new(),
            updater,
            install_kind: None,
            restart_when_done: false,
            drawn_gen: 0,
            closed: false,
        })
    }

    /// 메인 루프가 한 바퀴 돌 때마다 부른다.
    ///
    /// 업데이트 일은 다른 실마리에서 도는데, **거기서 값이 바뀌어도 화면은
    /// 그대로다** — 이 창은 UI 이벤트가 와야 다시 그리기 때문이다. 깨우기만
    /// 해 놓고 이것을 빠뜨렸더니 「깃허브에 묻고 있습니다…」에서 멎은 것처럼
    /// 보였다. 여기서 바뀐 것이 있는지 보고 있을 때만 다시 그린다.
    pub fn tick(&mut self, ui: &mut Ui, fonts: &SharedFonts) -> SettingsAction {
        let g = self.updater.generation();
        if g != self.drawn_gen {
            self.drawn_gen = g;
            self.redraw(ui, fonts);
        }
        // 「최신 버전으로 업데이트」가 끝났으면 그대로 바꿔 뜬다. 눌린 적이
        // 없으면 아무 일도 없다 — 자동 업데이트가 갈아 끼워 둔 것까지
        // 창이 열려 있다는 이유로 끌고 가지 않는다.
        if restart_now(self.restart_when_done, &self.updater.phase()) {
            self.restart_when_done = false;
            return SettingsAction::Restart;
        }
        SettingsAction::None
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
                if let Some((grab_at, start)) = self.drag {
                    let now = ui.pointer_position();
                    let (dx, dy) = (now.0 - grab_at.0, now.1 - grab_at.1);
                    // 크기는 그대로 두고 자리만 옮긴다.
                    ui.move_resize(
                        self.window,
                        Rect::from_xywh(start.left + dx, start.top + dy,
                            start.width(), start.height()),
                    );
                    return SettingsAction::None;
                }
                let h = self.hit(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.redraw(ui, fonts);
                }
            }

            Event::MouseDown { x, y, button, .. } => {
                if button == MouseButton::Left {
                    let hit = self.hit(x, y);
                    // 제목 표시줄을 잡으면 **우리가 끈다.**
                    //
                    // OS 에 맡기는 길을 먼저 해 봤는데 장식 없는 창에서는
                    // 듣지 않았다(`qc_ui::WindowKind::Frameless` 머리말).
                    // 포인터를 잡아 두는 것이 핵심이다 — 안 잡으면 창
                    // 바깥으로 나가는 순간 이동 이벤트가 끊겨 창이 그
                    // 자리에 멈춘다.
                    if hit == Some(Id::TitleBar) {
                        if ui.grab_input(self.window) {
                            self.drag = Some((ui.pointer_position(), ui.window_rect(self.window)));
                        }
                        self.pressed = None;
                        return SettingsAction::None;
                    }
                    self.pressed = hit;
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
                    if self.drag.take().is_some() {
                        ui.release_input();
                        return SettingsAction::None;
                    }
                    let up = self.hit(x, y);
                    let pressed = self.pressed.take();
                    if up.is_some() && up == pressed {
                        let action = self.activate(ui, up.unwrap(), x, fonts);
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
                    self.set_hotkey(id, Hotkey::new(mods_bits(mods), native));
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
            Id::HotkeyHangul => self.draft.hotkey_hangul = hk,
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
            Id::HotkeyHangul => self.draft.hotkey_hangul,
            _ => Hotkey::none(),
        }
    }

    fn activate(
        &mut self,
        ui: &mut Ui,
        id: Id,
        click_x: f32,
        fonts: &SharedFonts,
    ) -> SettingsAction {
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

            // 업데이트. 단추는 **맡기기만** 한다 — 기다리는 일은 전부
            // `Updater` 가 다른 실마리에서 하고, 여기서는 곧바로 돌아온다.
            // 한 번에 끝낸다 — 확인하고, 받고, 갈아 끼우고, 다시 뜬다.
            // 다시 뜨는 것만 여기서 못 한다(자물쇠를 쥔 쪽이 `main` 이다).
            // 그래서 끝났다는 신호를 기다렸다가 `tick` 이 올린다.
            Id::UpdateNow => {
                self.updater.update_now();
                self.restart_when_done = true;
            }
            Id::CheckUpdate => self.updater.check(),
            Id::InstallUpdate => {
                if let Phase::Found(rel) = self.updater.phase() {
                    let r: Release = *rel;
                    self.updater.install(r);
                }
            }
            // 브라우저로 연다. `open_path` 는 Windows 에서 `explorer.exe`,
            // 유닉스에서 `xdg-open` 이라 둘 다 주소를 그대로 받는다.
            Id::DownloadPage => dialogs::open_path(std::path::Path::new(update::DOWNLOAD_PAGE)),
            // `mailto:` 는 기본 메일 프로그램이 받는다. 없으면 OS 가
            // "이 파일을 열 앱을 고르세요" 를 띄운다 — 조용히 아무 일도
            // 안 하는 것보다는 낫다.
            // 제목의 빈칸은 `%20` 으로 적는다. 날것으로 두면 받는 쪽마다
            // 거기서 주소를 끊어 읽는 것이 있다.
            Id::AuthorMail => dialogs::open_path(std::path::Path::new(&format!(
                "mailto:{}?subject=quriCapture%20{}",
                qc_core::AUTHOR_MAIL,
                qc_core::APP_VERSION
            ))),
            Id::Homepage => dialogs::open_path(std::path::Path::new(qc_core::HOMEPAGE)),
            Id::ContactPage => dialogs::open_path(std::path::Path::new(qc_core::CONTACT_PAGE)),
            Id::RestartNow => {
                self.closed = true;
                return SettingsAction::Restart;
            }
            Id::OpenConfigFile => {
                // 파일이 아직 없으면 지금 한 벌 써 두고 연다 — 빈 파일을
                // 여는 것보다 기본값이 보이는 편이 고치기 쉽다.
                let path = Settings::config_path();
                if !path.exists() {
                    let _ = self.draft.save();
                }
                dialogs::open_path(&path);
            }
            // 끌기는 누르는 순간 이미 OS 가 가져갔다. 여기서 할 일이 없다.
            Id::TitleBar => {}
            Id::Close => {
                self.closed = true;
                return SettingsAction::Closed;
            }
            Id::Minimize => ui.minimize(self.window),
            Id::Tab(t) => {
                // 묶음을 옮기면 스크롤을 처음으로 되돌린다. 긴 탭에서
                // 내려 둔 자리가 짧은 탭에 그대로 남으면 빈 화면이 뜬다.
                if self.tab != t {
                    self.tab = t;
                    self.scroll = 0.0;
                    // 단축키 입력을 기다리던 중이었으면 접는다. 다른 탭에
                    // 가 있는데 키를 가로채고 있으면 아무것도 안 먹는다.
                    self.capturing = None;
                    self.focus = None;
                    self.note.clear();
                }
            }
            Id::FormatCombo => self.pick_format(ui, fonts),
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
            Id::EditorOnTop => self.draft.editor_on_top = !self.draft.editor_on_top,
            Id::PinCapture => self.draft.pin_capture = !self.draft.pin_capture,
            Id::Autostart => self.draft.autostart = !self.draft.autostart,
            Id::AutoUpdate => self.draft.auto_update = !self.draft.auto_update,
            Id::HangulEnabled => {
                self.draft.hotkey_hangul_enabled = !self.draft.hotkey_hangul_enabled;
                let dups = self.draft.duplicate_hotkeys();
                self.note = if let Some((a, b)) = dups.first() {
                    format!("'{a}'와 '{b}'가 같은 조합입니다 — 둘 중 하나만 동작합니다")
                } else if self.draft.hotkey_hangul_enabled {
                    "한/영 전환 단축키를 씁니다 (확인을 눌러야 적용됩니다)".into()
                } else {
                    "한/영 전환 단축키를 쓰지 않습니다 (확인을 눌러야 적용됩니다)".into()
                };
            }
            Id::CapsLockCtrl => {
                self.draft.caps_lock_as_ctrl = !self.draft.caps_lock_as_ctrl;
                self.note = if self.draft.caps_lock_as_ctrl {
                    "Caps Lock 을 Ctrl 로 씁니다 (확인을 눌러야 적용됩니다)".into()
                } else {
                    "Caps Lock 을 원래대로 씁니다 (확인을 눌러야 적용됩니다)".into()
                };
            }
            Id::GrabDesktop => {
                self.draft.grab_desktop_hotkeys = !self.draft.grab_desktop_hotkeys;
                // 켰을 때 벌어지는 일이 OS 마다 다르다 — 우분투는 데스크톱
                // 설정을 정식으로 바꿔 가져오고(되돌릴 수 있다), Windows 는
                // 저수준 키보드 후크로 가로챈다.
                #[cfg(unix)]
                let (on, off) = (
                    "데스크톱이 쥔 조합을 가져옵니다 (끄면 그대로 돌려줍니다)",
                    "데스크톱에서 가져왔던 단축키를 확인할 때 돌려줍니다",
                );
                #[cfg(windows)]
                let (on, off) = (
                    "윈도우가 쥔 조합도 가로챕니다 (Win+Shift+S)",
                    "윈도우가 쥔 조합은 그쪽으로 갑니다",
                );
                self.note = if self.draft.grab_desktop_hotkeys {
                    on.into()
                } else {
                    off.into()
                };
            }
            Id::HotkeyRegion
            | Id::HotkeyMonitor
            | Id::HotkeyWindow
            | Id::HotkeyRepeat
            | Id::HotkeyHangul => {
                self.capturing = Some(id);
                self.focus = None;
                self.note = "누를 조합을 입력하세요 (Backspace 지우기 · Esc 취소)".into();
            }
            Id::RecommendHotkeys => {
                self.draft.apply_recommended_hotkeys();
                self.note =
                    "기본값으로 되돌렸습니다 — Super+Shift 계열 · 한/영 조합 Shift+Space · 가로채기 켬".into();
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
        //
        // X11 에만 있는 일이다. 거기서는 데스크톱 설정을 **정식으로 바꿔서**
        // 조합을 가져오므로 되돌릴 것이 남는다. Windows 의 키보드 후크는
        // 아무것도 바꾸지 않고 가로채기만 하므로, 끄면 그 순간 끝이다.
        #[cfg(unix)]
        if !out.grab_desktop_hotkeys && !out.released_bindings.is_empty() {
            desktop_keys::restore(&out.released_bindings);
            out.released_bindings.clear();
        }

        self.closed = true;
        SettingsAction::Apply(Box::new(out))
    }

    /// 저장 형식 목록을 칸 바로 아래에 펼친다.
    ///
    /// 전에는 누를 때마다 PNG → JPEG → BMP → WebP 로 **차례로 돌렸다.**
    /// 네 가지뿐이라 그걸로 충분하다고 봤는데, 쓰는 쪽에서는 무엇이
    /// 있는지 한 번에 보이지 않고 원하는 것을 지나치면 세 번을 더 눌러야
    /// 한다. 고르는 칸은 고를 수 있게 보여야 한다.
    ///
    /// 메뉴 그리기는 오른쪽 클릭 메뉴(`popup.rs`)를 그대로 쓴다. 그쪽이
    /// 이미 바깥을 누르면 닫히고 위아래 키로 움직이는 목록이라, 드롭다운에
    /// 필요한 것이 전부 들어 있다.
    fn pick_format(&mut self, ui: &mut Ui, fonts: &SharedFonts) {
        let Some(r) = self.controls.iter().find(|c| c.id == Id::FormatCombo).map(|c| c.rect)
        else {
            return;
        };

        // `controls` 의 자리는 스크롤을 타기 **전** 좌표다. 보이는 자리로
        // 내린 뒤 화면 좌표로 옮긴다 — 메뉴는 창 바깥에도 걸칠 수 있어서
        // 창 좌표로는 띄울 수 없다.
        let (sx, sy) = ui.window_to_screen(
            self.window,
            r.left() as i32,
            (r.bottom() - self.scroll) as i32,
        );

        let all = ImageFormat::all();
        let items: Vec<crate::popup::Item> = all
            .iter()
            .map(|f| {
                // 팝업에 체크 표시가 없어 글머리로 나타낸다. 트레이 메뉴와
                // 같은 표기다(`menu.rs`).
                let mark = if *f == self.draft.format { "● " } else { "○ " };
                crate::popup::Item::new(format!("{mark}{}", f.label()))
                    .accel(format!(".{}", f.extension()))
            })
            .collect();

        // 칸을 열린 모양으로 바꿔 놓고 띄운다. 안 그러면 목록이 떠 있는
        // 동안에도 칸은 닫힌 화살표를 그리고 있다.
        self.format_open = true;
        self.redraw(ui, fonts);

        let picked = crate::popup::run(ui, fonts, &items, (sx, sy));

        self.format_open = false;
        match picked.and_then(|i| all.get(i)) {
            Some(f) => {
                self.draft.format = *f;
                self.note = format!("{} 로 저장합니다", f.label());
            }
            // 취소다. 고른 것이 없으니 아무 말도 하지 않는다.
            None => {}
        }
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

        // 제목 표시줄과 탭 줄. 둘 다 스크롤을 타지 않는다 — 어느 창의
        // 어느 묶음을 보고 있는지는 언제나 보여야 한다.
        self.title_bar(&mut pm, fonts, vw);
        self.tab_bar(&mut pm, fonts, vw);

        let mut y = title_h() + tab_h() + pad() - self.scroll;
        let fx = pad() + label_w();        // 칸이 시작하는 선
        let fw = vw - fx - pad();          // 칸 하나가 끝까지 쓰는 너비
        let half = (fw - gap()) / 2.0;     // 반 칸 — 체크박스 두 줄과 짧은 입력칸
        let col1 = fx + half + gap();      // 오른쪽 반 칸

        // 체크박스 두 줄을 같은 선에 맞춰 놓는 도우미. 왼쪽 끝에 붙여 두면
        // 라벨 달린 줄과 시작점이 둘로 갈려서 창이 어수선해 보인다.
        let check = |s: &mut Self, pm: &mut tiny_skia::Pixmap, id: Id, label: &str, on: bool, col: usize, row: f32, enabled: bool| {
            let x = fx + col as f32 * (half + gap());
            s.checkbox(pm, fonts, id, w::rect(x, row, half, check_h()), label, on, enabled);
        };

        match self.tab {
            // ---------------------------------------------------------------
            Tab::Save => {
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
                y += row() + pad();
            }

            // ---------------------------------------------------------------
            Tab::Capture => {
                check(self, &mut pm, Id::CopyClipboard, "클립보드로 복사", self.draft.copy_to_clipboard, 0, y, true);
                check(self, &mut pm, Id::SaveFile, "파일로 저장", self.draft.save_to_file, 1, y, true);
                y += check_h() + check_gap();
                check(self, &mut pm, Id::OpenEditor, "캡처 후 편집 창 열기", self.draft.open_editor, 0, y, true);
                check(self, &mut pm, Id::PinCapture, "캡처를 화면에 고정", self.draft.pin_capture, 1, y, true);
                y += check_h() + check_gap();
                check(self, &mut pm, Id::IncludeCursor, "커서 포함", self.draft.include_cursor, 0, y, true);
                check(self, &mut pm, Id::ShowBorder, "캡처한 영역에 테두리 표시", self.draft.show_capture_border, 1, y, true);
                y += check_h() + check_gap();
                check(self, &mut pm, Id::ShowMagnifier, "선택 중 돋보기", self.draft.show_magnifier, 0, y, true);
                check(self, &mut pm, Id::EditorOnTop, "편집 창을 항상 위에", self.draft.editor_on_top, 1, y, true);
                y += check_h() + theme::px(2.0);
                self.hint(&mut pm, fonts, fx + theme::px(26.0), y,
                    "영역을 고르는 동안 커서 아래를 확대해 보여 줍니다 (고르는 중에 M 으로도 켜고 끕니다).");
                y += theme::px(18.0) + pad();
            }

            // ---------------------------------------------------------------
            Tab::Hotkeys => {
                // 네 줄 오른쪽이 통째로 비어 있었다. 거기에 「그 밖의 단축키
                // 설정」 둘을 넣는다.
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

                // 한/영 전환은 **캡처가 아니다.** 위 넷과 한 줄 띄우고 설명을
                // 붙여 둔다 — 붙여 놓으면 "이것도 찍는 것"으로 읽힌다.
                y += section_gap() - theme::px(6.0);
                self.label(&mut pm, fonts, "한/영 전환", y);
                let hangul = self.draft.hotkey_hangul;
                let text = if self.capturing == Some(Id::HotkeyHangul) {
                    "조합을 누르세요…".to_string()
                } else if hangul.enabled() {
                    hangul.format()
                } else {
                    "사용 안 함".to_string()
                };
                self.hotkey_field(&mut pm, fonts, Id::HotkeyHangul,
                    w::rect(fx, y, half, row()), &text);
                // 조합 칸 오른쪽에 「사용」 칸. 기본은 꺼져 있다 — 켜면
                // Shift+Space 가 전역에서 삼켜지므로 원하는 사람만 켠다.
                check(self, &mut pm, Id::HangulEnabled, "사용",
                    self.draft.hotkey_hangul_enabled, 1, y + (row() - check_h()) / 2.0, true);
                // 안내는 두 줄로 나눈다. `hint` 는 접지도 줄이지도 않아서
                // 한 줄에 다 적으면 창 밖으로 흘러 나간다.
                y += row() + theme::px(4.0);
                self.hint(&mut pm, fonts, fx, y,
                    "「사용」을 켜면 그 조합이 어디서나 한/영 전환이 됩니다 — 띄어쓰기로 가지 않습니다.");
                y += theme::px(18.0);
                self.hint(&mut pm, fonts, fx, y,
                    "기본은 꺼져 있습니다. 조합을 바꾸려면 칸을 누르고 새 조합을 누릅니다.");
                y += theme::px(18.0);

                // 막힌 조합을 뚫는 방법이 OS 마다 다르다. 스위치는 하나지만
                // 켰을 때 벌어지는 일이 달라서, 라벨과 안내도 갈라 적는다.
                //
                // 전에는 X11 쪽 말만 있어서 Windows 에서 거짓말을 했다 —
                // "gsettings 가 없어 할 일이 없습니다" 라고 흐리게 띄워 놓고는
                // 정작 Win+Shift+S 를 키보드 후크로 가로채고 있었다. 칸도
                // 눌리지 않아 끌 수가 없었다.
                #[cfg(unix)]
                let (grab_label, grab_hint, grab_enabled) = (
                    "데스크톱 단축키도 가로채기",
                    if desktop_keys::gsettings_available() {
                        "켜면 GNOME에서 가져오고, 끄면 돌려줍니다."
                    } else {
                        "gsettings가 없어 할 일이 없습니다."
                    },
                    desktop_keys::gsettings_available(),
                );
                #[cfg(windows)]
                let (grab_label, grab_hint, grab_enabled) = (
                    "윈도우가 쓰는 단축키도 가로채기",
                    "끄면 Win+Shift+S 가 윈도우의 캡처 도구로 갑니다.",
                    true,
                );

                self.checkbox(&mut pm, fonts, Id::GrabDesktop,
                    w::rect(col1, hk_top + row() + theme::px(9.0), half, check_h()),
                    grab_label, self.draft.grab_desktop_hotkeys, grab_enabled);
                self.hint(&mut pm, fonts, col1 + theme::px(26.0), hk_top + row() + check_h() + theme::px(11.0), grab_hint);

                // Caps Lock → Ctrl. 단축키는 아니지만 같은 「키보드」 이야기라
                // 가로채기 아래, 오른쪽 칸의 비어 있던 셋째·넷째 줄에 둔다.
                let caps_supported = qc_ui::CapsCtrl::supported();
                #[cfg(unix)]
                let caps_hint = if caps_supported {
                    "데스크톱 키보드 설정에 적습니다. 끄면 되돌립니다."
                } else {
                    "이 데스크톱에서는 바꿀 수 없습니다."
                };
                #[cfg(windows)]
                let caps_hint = "프로그램이 떠 있는 동안 Caps Lock 이 Ctrl 이 됩니다.";
                let caps_top = hk_top + (row() + theme::px(6.0)) * 2.0 + theme::px(16.0);
                self.checkbox(&mut pm, fonts, Id::CapsLockCtrl,
                    w::rect(col1, caps_top, half, check_h()),
                    "Caps Lock 을 Ctrl 로 쓰기", self.draft.caps_lock_as_ctrl, caps_supported);
                self.hint(&mut pm, fonts, col1 + theme::px(26.0), caps_top + check_h() + theme::px(2.0), caps_hint);
                y += pad();
            }

            // ---------------------------------------------------------------
            Tab::General => {
                y = self.section(&mut pm, fonts, "알림", y, vw);
                // 모든 알림 끄기가 켜져 있으면 위쪽 체크는 하는 일이 없어진다.
                let notify_enabled = !self.draft.mute_notifications;
                check(self, &mut pm, Id::NotifyCapture, "캡처 후 알림 표시", self.draft.notify_on_capture, 0, y, notify_enabled);
                check(self, &mut pm, Id::MuteAll, "모든 알림 끄기", self.draft.mute_notifications, 1, y, true);
                y += check_h() + theme::px(2.0);
                self.hint(&mut pm, fonts, fx, y,
                    "모두 끄면 실패·경고 알림까지 막습니다. 막은 알림도 로그에는 남습니다.");
                y += theme::px(18.0) + section_gap();

                // 자동 실행은 캡처 동작이 아니다. 「캡처할 때 무엇을 하나」
                // 묶음에 끼어 있어서 찾는 사람이 엉뚱한 데를 보게 됐다.
                y = self.section(&mut pm, fonts, "시작과 설정 파일", y, vw);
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
            }

            // ---------------------------------------------------------------
            Tab::Update => {
                y = self.update_tab(&mut pm, fonts, y, fx, fw, half, col1, vw);
            }

            // ---------------------------------------------------------------
            Tab::About => {
                y = self.about_tab(&mut pm, fonts, y, fx, half, col1);
            }
        }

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
            w::scrollbar(&mut pm,
                w::rect(vw - theme::px(8.0), title_h() + tab_h() + theme::px(4.0),
                    theme::px(5.0), bar_y - title_h() - tab_h() - theme::px(8.0)),
                self.scroll, bar_y, self.content_h);
        }

        // 창 둘레 테두리. **맨 마지막에 그린다** — 아래 고정 줄과 제목
        // 표시줄이 가장자리까지 칠하므로, 먼저 그으면 덮인다.
        //
        // OS 가 그려 주던 테두리를 뺐으니 이것이 없으면 창의 끝이 어디인지
        // 보이지 않는다. 바탕이 어두운 창 위에 겹쳤을 때 특히 그렇다.
        w::stroke_rect(&mut pm, w::rect(0.0, 0.0, vw, vh), theme::border_strong(), 1.0);

        if let Some(s) = ui.surface(self.window) {
            *s.pixmap() = pm;
            s.present_all();
        }
    }

    // --- 그리기 도우미 ---

    /// 우리가 그리는 제목 표시줄. **스크롤을 타지 않는다.**
    ///
    /// 아이콘·제목·닫기(×) 셋뿐이다. 최소화와 최대화는 두지 않았다 —
    /// 크기가 고정된 설정 창이라 최대화는 뜻이 없고, 잠깐 열었다 닫는
    /// 창이라 최소화도 쓸 일이 없다.
    fn title_bar(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, vw: f32) {
        let h = title_h();
        w::fill_rect(pm, w::rect(0.0, 0.0, vw, h), theme::bg_raised());

        // **닫기 단추를 먼저 등록한다.** `hit()` 은 목록에서 먼저 맞는 것을
        // 고르는데, 닫기는 제목 표시줄 사각형 **안에** 들어 있다. 순서를
        // 거꾸로 두면 × 를 눌러도 제목 표시줄이 먼저 맞아 창이 끌리기만
        // 하고 영영 닫히지 않는다 — 실제로 그렇게 한 번 내놨다.
        let bw = theme::px(44.0);
        let cr = w::rect(vw - bw, 0.0, bw, h);
        let nr = w::rect(vw - bw * 2.0, 0.0, bw, h);
        self.controls.push(Control {
            id: Id::Close,
            rect: w::rect(cr.left(), cr.top() + self.scroll, cr.width(), cr.height()),
        });
        self.controls.push(Control {
            id: Id::Minimize,
            rect: w::rect(nr.left(), nr.top() + self.scroll, nr.width(), nr.height()),
        });
        self.controls.push(Control {
            id: Id::TitleBar,
            rect: w::rect(0.0, self.scroll, vw, h),
        });

        // 아이콘. 두 OS 가 같은 .ico 하나를 쓴다(`qc_core::app::icon`).
        let side = theme::px(16.0);
        let img = qc_core::app::icon::render(side as u32);
        if let Some(src) = qc_core::render::pixels::image_to_pixmap(&img) {
            pm.draw_pixmap(
                title_pad() as i32,
                ((h - side) / 2.0) as i32,
                src.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::identity(),
                None,
            );
        }

        let size = theme::font_size();
        let m = fonts.metrics(size, true);
        fonts.draw(pm, "quriCapture 설정", title_pad() + side + theme::px(10.0),
            (h - (m.ascent + m.descent)) / 2.0 + m.ascent, size, true, theme::text());

        // 최소화(─). 올렸을 때만 옅은 바탕이 깔린다 — 닫기만 빨갛고 이쪽은
        // 평범해야, 어느 것이 되돌릴 수 없는 일인지 눈으로 바로 갈린다.
        // 최대화는 없다: 칸 배치가 정해진 창이라 늘려 봐야 빈자리만 는다.
        let nst = self.state_of(Id::Minimize, true);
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

        // 닫기(×). 다른 단추와 달리 네모를 그리지 않다가 올리면 **빨갛게**
        // 켜진다 — 창을 닫는 단추를 평소에 눈에 띄게 둘 이유가 없고,
        // 올렸을 때는 무엇이 일어날지 분명해야 한다.
        let st = self.state_of(Id::Close, true);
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
        fonts.draw(pm, "×", cr.left() + (bw - xw) / 2.0,
            (h - (xm.ascent + xm.descent)) / 2.0 + xm.ascent, x_sz, false, fg);
    }

    /// 묶음 탭 줄. 제목 표시줄 바로 아래이고, 역시 스크롤을 타지 않는다.
    /// 「업데이트」 묶음.
    ///
    /// 그리는 것은 [`Phase`] 하나에서 갈린다. 단추가 할 일을 바로 하지
    /// 않고 [`Updater`] 에 맡기는 것은, 깃허브에 묻고 수십 MB 를 받는 동안
    /// 창이 통째로 멎으면 안 되기 때문이다.
    #[allow(clippy::too_many_arguments)]
    fn update_tab(
        &mut self,
        pm: &mut tiny_skia::Pixmap,
        fonts: &SharedFonts,
        mut y: f32,
        fx: f32,
        fw: f32,
        half: f32,
        col1: f32,
        vw: f32,
    ) -> f32 {
        let sc = self.scroll;
        let text = |pm: &mut tiny_skia::Pixmap, x: f32, y: f32, t: &str, dim: bool| {
            fonts.draw_top_left(pm, t, x, y - sc + theme::px(8.0), theme::font_size(), false,
                if dim { theme::text_dim() } else { theme::text() });
        };

        self.label(pm, fonts, "지금 버전", y);
        text(pm, fx, y, &format!("{}", update::current()), false);
        y += row() + row_gap();

        // 스스로 갈아 끼울 수 없는 설치인지 **먼저** 말한다. 받아 놓고
        // 마지막에 "못 바꿉니다" 라고 하면 시간만 버린다.
        let kind = self.install_kind.get_or_insert_with(update::install_kind);
        let blocked = kind.why_blocked().map(str::to_string);
        // `.deb` 는 **눌렀을 때만** 올린다. 자동으로 돌면 아무도 부탁하지
        // 않았는데 비밀번호 창이 뜬다.
        let auto_ok = kind.can_update_silently();
        let kind_can_update = kind.can_update();
        let deb = matches!(kind, update::Install::Package(_));

        // 스스로 바꿀 수 없는 자리에서는 **끄고 잠근다.** 켜 두어도 아무
        // 일도 일어나지 않는데 켜 보이면, 안 올라오는 까닭을 엉뚱한 데서
        // 찾게 된다.
        self.checkbox(pm, fonts, Id::AutoUpdate, w::rect(fx, y, fw, check_h()),
            "새 버전으로 자동으로 바꿉니다",
            self.draft.auto_update && auto_ok, auto_ok);
        y += check_h();
        self.hint(pm, fonts, fx, y, if deb {
            "패키지로 깔린 자리라 자동으로는 안 바꿉니다. 아래 단추로 올립니다."
        } else {
            "받아서 갈아 끼우고 다시 뜹니다. 핀·창이 떠 있으면 손이 빌 때까지 기다립니다."
        });
        y += theme::px(18.0) + row_gap();

        self.label(pm, fonts, "상태", y);
        let phase = self.updater.phase();
        let busy = self.updater.busy();

        match &phase {
            Phase::Idle => text(pm, fx, y, "아직 확인하지 않았습니다.", true),
            Phase::Checking => text(pm, fx, y, "깃허브에 묻고 있습니다…", true),
            Phase::Latest(v) => text(pm, fx, y, &format!("최신입니다 (깃허브도 {v})"), false),
            Phase::Found(rel) => text(pm, fx, y,
                &format!("새 버전 {} 이 있습니다{}", rel.version,
                    if rel.published.is_empty() { String::new() } else { format!("  ({})", rel.published) }),
                false),
            Phase::Downloading { got, total } => {
                let t = if *total > 0 {
                    format!("내려받는 중  {:.1} / {:.1} MB", mb(*got), mb(*total))
                } else {
                    format!("내려받는 중  {:.1} MB", mb(*got))
                };
                text(pm, fx, y, &t, false);
            }
            Phase::Done(v) => text(pm, fx, y, &format!("{v} 로 바꿨습니다. 다시 시작하면 적용됩니다."), false),
            Phase::Failed(_) => text(pm, fx, y, "실패했습니다 — 아래를 보세요.", false),
        }

        // 「확인」 단추는 일하는 중이 아닐 때만. 그려 두고 눌러도 아무 일이
        // 없는 것보다 아예 자리를 내주는 쪽이 덜 헷갈린다.
        if !busy {
            let label = if matches!(phase, Phase::Idle) { "새 버전 확인" } else { "다시 확인" };
            self.button(pm, fonts, Id::CheckUpdate, w::rect(col1, y, half, row()), label, false);
        }
        y += row() + theme::px(6.0);

        // 한 번에 끝내는 길. **확인 → 받기 → 다시 뜨기**가 단추 하나다.
        //
        // 아래의 단계별 단추들을 남겨 둔 것은 그 길을 걷고 싶은 사람(먼저
        // 확인만 해 보고 크기를 보고 정하는 사람)이 있어서지, 그것이 보통의
        // 길이어서가 아니다. 보통은 이 단추 하나다.
        //
        // 스스로 바꿀 수 없는 자리에서는 그리지 않는다 — `.deb` 는 받아 봐야
        // 놓을 데가 없고, 그 까닭은 바로 아래 줄에 적힌다.
        if kind_can_update {
            let label = match &phase {
                Phase::Checking => "확인하는 중…".to_string(),
                Phase::Downloading { got, total } if *total > 0 => {
                    format!("받는 중  {:.0}%", (*got as f32 / *total as f32 * 100.0).min(100.0))
                }
                Phase::Downloading { .. } => "받는 중…".to_string(),
                Phase::Done(v) => format!("{v} 로 다시 뜹니다…"),
                _ => "최신 버전으로 업데이트".to_string(),
            };
            // 늘 그린다. 일하는 중에는 그 자리가 진행률을 보여 주는 자리가
            // 되고, 그때 눌러도 `update_now` 가 스스로 접는다(`busy`).
            self.button(pm, fonts, Id::UpdateNow, w::rect(fx, y, fw, row()), &label, true);
            y += row() + theme::px(4.0);
            self.hint(pm, fonts, fx, y - sc, if deb {
                "누르면 받아서 apt 로 올리고 다시 뜹니다. 비밀번호를 한 번 묻습니다."
            } else {
                "누르면 확인하고, 받고, 갈아 끼우고, 새 판으로 다시 뜹니다."
            });
            y += theme::px(18.0) + theme::px(4.0);
        }

        // 진행률 막대.
        if let Phase::Downloading { got, total } = &phase {
            let r = w::rect(fx, y, fw, theme::px(6.0));
            w::fill_rect(pm, w::rect(r.left(), r.top() - sc, r.width(), r.height()), theme::bg_sunken());
            let frac = if *total > 0 { (*got as f32 / *total as f32).clamp(0.0, 1.0) } else { 0.0 };
            if frac > 0.0 {
                w::fill_rect(pm, w::rect(r.left(), r.top() - sc, r.width() * frac, r.height()), theme::accent());
            }
            y += theme::px(16.0);
        }

        if let Phase::Failed(why) = &phase {
            // 줄바꿈이 든 메시지가 있다 (체크섬 불일치). 줄째로 적는다.
            for line in why.lines().take(4) {
                self.hint(pm, fonts, fx, y - sc, line);
                y += theme::px(16.0);
            }
            y += theme::px(6.0);
        }

        if let Some(why) = &blocked {
            y += theme::px(4.0);
            self.hint(pm, fonts, fx, y - sc, why);
            y += theme::px(18.0);
        }

        // 배포 사이트는 **언제나 보인다.** 전에는 「새 버전을 찾았다」일
        // 때만 나왔는데, 정작 이 줄이 필요한 사람은 확인이 **안 되는**
        // 사람이다 — 사내망·방화벽·프록시에서 깃허브 API 가 막히면 상태가
        // 「아직 확인하지 않았습니다」나 「실패했습니다」에서 멈추고, 그
        // 상태에서는 받으러 갈 길이 화면에 하나도 없었다.
        //
        // 주소를 글자로도 적는다. 브라우저가 안 열리는 자리(원격 세션,
        // 기본 브라우저가 없는 설치)에서는 눈으로 읽어 옮겨 적어야 한다.
        y += theme::px(6.0);
        self.label(pm, fonts, "받는 곳", y);
        text(pm, fx, y, update::DOWNLOAD_PAGE.trim_start_matches("https://"), false);
        self.button(pm, fonts, Id::DownloadPage, w::rect(col1, y, half, row()),
            "직접 다운로드 받기", false);
        y += row() + theme::px(4.0);
        self.hint(pm, fonts, fx, y - sc,
            "확인이 막히는 환경에서는 이 주소에서 새 버전을 보고 직접 받습니다.");
        y += theme::px(18.0);

        // 새것을 찾았을 때만 나오는 줄.
        if let Phase::Found(rel) = &phase {
            y += theme::px(6.0);
            self.label(pm, fonts, "할 일", y);
            // 받을 것이 자리마다 다르다 — `.deb` 는 꾸러미를, 그 밖은
            // 묶음을 받는다. 크기도 그 둘이 다르다.
            let want = if deb { rel.deb.as_ref() } else { rel.asset.as_ref() };
            if want.is_none() {
                text(pm, fx, y,
                    if deb { "릴리스에 .deb 꾸러미가 없습니다." } else { "이 OS 용 묶음이 릴리스에 없습니다." },
                    true);
            } else if blocked.is_some() {
                text(pm, fx, y, "직접 받아서 바꿔 주세요.", true);
            } else if !busy {
                let size = want.map(|a| a.size).unwrap_or(0);
                let label = if deb {
                    format!("받아서 apt 로 올리기 ({:.1} MB)", mb(size))
                } else {
                    format!("내려받아 바꾸기 ({:.1} MB)", mb(size))
                };
                self.button(pm, fonts, Id::InstallUpdate, w::rect(fx, y, half, row()),
                    &label, true);
            }
            // 「직접 다운로드 받기」는 위 「받는 곳」 줄에 늘 있다. 여기에
            // 또 그리면 같은 Id 가 컨트롤 목록에 두 번 들어가 hover 가
            // 엉뚱한 자리에 붙는다.
            y += row() + row_gap();
        }

        if let Phase::Done(_) = &phase {
            y += theme::px(6.0);
            self.label(pm, fonts, "할 일", y);
            self.button(pm, fonts, Id::RestartNow, w::rect(fx, y, half, row()), "지금 다시 시작", true);
            y += row() + row_gap();
        }

        y += theme::px(8.0);
        w::separator(pm, pad(), vw - pad(), y - sc);
        y += theme::px(12.0);
        self.hint(pm, fonts, pad(), y - sc,
            &format!("{} 의 릴리스를 봅니다. 바꾸는 것은 같은 폴더의 실행 파일뿐이고,", update::REPO));
        y += theme::px(16.0);
        self.hint(pm, fonts, pad(), y - sc,
            "설정과 최근 캡처는 그대로 둡니다. 옛 실행 파일은 다음에 뜰 때 치웁니다.");
        y += theme::px(16.0) + pad();
        y
    }

    /// 「제작자」 묶음. 닿는 길 셋뿐이다.
    fn about_tab(
        &mut self,
        pm: &mut tiny_skia::Pixmap,
        fonts: &SharedFonts,
        mut y: f32,
        fx: f32,
        half: f32,
        col1: f32,
    ) -> f32 {
        let sc = self.scroll;
        let text = |pm: &mut tiny_skia::Pixmap, x: f32, y: f32, t: &str| {
            fonts.draw_top_left(pm, t, x, y - sc + theme::px(8.0), theme::font_size(), false, theme::text());
        };

        self.label(pm, fonts, "전자우편", y);
        text(pm, fx, y, qc_core::AUTHOR_MAIL);
        self.button(pm, fonts, Id::AuthorMail, w::rect(col1, y, half, row()), "편지 쓰기", false);
        y += row() + row_gap();

        self.label(pm, fonts, "홈페이지", y);
        // `https://` 는 떼고 보여 준다. 주소창이 아니라 읽을 글자다.
        text(pm, fx, y, qc_core::HOMEPAGE.trim_start_matches("https://"));
        self.button(pm, fonts, Id::Homepage, w::rect(col1, y, half, row()), "홈페이지 열기", false);
        y += row() + row_gap();

        self.label(pm, fonts, "문의", y);
        text(pm, fx, y, qc_core::CONTACT_PAGE.trim_start_matches("https://"));
        self.button(pm, fonts, Id::ContactPage, w::rect(col1, y, half, row()), "문의하기", false);
        y += row() + pad();
        y
    }

    fn tab_bar(&mut self, pm: &mut tiny_skia::Pixmap, fonts: &SharedFonts, vw: f32) {
        let top = title_h();
        let h = tab_h();
        w::fill_rect(pm, w::rect(0.0, top, vw, h), theme::bg_raised());
        w::separator(pm, 0.0, vw, top + h - 1.0);

        let mut x = pad();
        for &t in Tab::all() {
            let tw = w::tab_width(fonts, t.label());
            let r = w::rect(x, top, tw, h);
            // 아래 고정 줄과 같은 사정이다 — hit() 이 scroll 을 더하므로
            // 등록할 때 빼 둔다.
            self.controls.push(Control {
                id: Id::Tab(t),
                rect: w::rect(r.left(), r.top() + self.scroll, r.width(), r.height()),
            });
            w::tab(pm, fonts, r, t.label(), self.tab == t, self.state_of(Id::Tab(t), true));
            x += tw;
        }
    }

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


/// 중립 수식 키를 `qc-core` 의 비트로.
///
/// 단축키를 **녹화**할 때만 쓴다 — 사용자가 아무 조합이나 누르면 그것을
/// 설정에 적어야 하는데, 그때 수식 키를 설정 파일과 같은 말로 옮겨야 한다.
fn mods_bits(m: qc_ui::Modifiers) -> u32 {
    use qc_core::app::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
    let mut out = 0;
    if m.ctrl {
        out |= MOD_CTRL;
    }
    if m.alt {
        out |= MOD_ALT;
    }
    if m.shift {
        out |= MOD_SHIFT;
    }
    if m.meta {
        out |= MOD_SUPER;
    }
    out
}

/// 바이트를 MB 로. 진행률에 숫자가 길게 늘어지지 않게.
fn mb(bytes: u64) -> f32 {
    bytes as f32 / (1024.0 * 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qc_core::app::update::{Release, Version};

    fn done() -> Phase {
        Phase::Done(Version(1, 9, 0))
    }

    fn found() -> Phase {
        Phase::Found(Box::new(Release {
            tag: "v1.9.0".into(),
            version: Version(1, 9, 0),
            page: String::new(),
            published: String::new(),
            asset: None,
            sums: None,
            deb: None,
        }))
    }

    #[test]
    fn 누른_뒤_다_됐을_때만_바꿔_뜬다() {
        assert!(restart_now(true, &done()));
    }

    #[test]
    fn 안_눌렀으면_갈아_끼워져_있어도_안_뜬다() {
        // 자동 업데이트가 받아 둔 것을 **설정 창이 끌고 가지 않는다.** 보고
        // 있는 사람의 창이 제 발로 닫히는 것이 이 자리에서 가장 나쁜 일이다.
        assert!(!restart_now(false, &done()));
    }

    #[test]
    fn 누르고_아직_안_끝났으면_기다린다() {
        let half = Phase::Downloading { got: 1, total: 2 };
        for p in [
            Phase::Idle,
            Phase::Checking,
            Phase::Latest(Version(1, 0, 0)),
            found(),
            half,
            Phase::Failed("망이 끊겼습니다".into()),
        ] {
            assert!(!restart_now(true, &p), "{p:?} 에서 떠 버렸다");
        }
    }
}
