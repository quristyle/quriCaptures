//! 트레이가 보여 줄 것 — **한 곳에만 적는다.**
//!
//! 트레이에 올라가는 길이 셋이고(`qc_ui::tray` 머리말) 그중 둘은 메뉴를
//! 우리가 그린다. 전에는 같은 메뉴를 두 벌 적었다 — ksni 쪽에 한 벌,
//! 우리가 그리는 팝업에 한 벌. 항목을 더할 때마다 두 곳을 고쳐야 했고,
//! 고른 결과를 **번호**로 맞춰 놔서(`Some(10) => ShowHistory`) 사이에
//! 항목을 끼우면 그 아래가 전부 어긋났다.
//!
//! 여기서 [`model`] 하나를 만들어 트레이에 넘기고, 우리가 그릴 때도 같은
//! 것을 [`popup_items`] 로 옮겨 쓴다. 고른 결과는 양쪽 다 [`id`] 의 **뜻**
//! 으로 돌아온다.

use qc_core::app::settings::Settings;
use qc_core::common::paths;
use qc_ui::tray::{TrayItem, TrayModel};
use qc_ui::HotkeyId;

/// 캡처 모드. 단축키 하나가 모드 하나에 대응한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureMode {
    Region,
    Monitor,
    Window,
    Repeat,
}

impl CaptureMode {
    pub fn label(self) -> &'static str {
        match self {
            CaptureMode::Region => "영역 선택",
            CaptureMode::Monitor => "모니터 전체",
            CaptureMode::Window => "활성 창",
            CaptureMode::Repeat => "직전 영역 다시",
        }
    }

    /// 단축키 층에 넘기는 번호. 메뉴 항목 번호와 겹쳐도 상관없다 —
    /// 쓰는 곳이 다르다.
    pub fn hotkey_id(self) -> HotkeyId {
        match self {
            CaptureMode::Region => 1,
            CaptureMode::Monitor => 2,
            CaptureMode::Window => 3,
            CaptureMode::Repeat => 4,
        }
    }

    pub fn from_hotkey_id(id: HotkeyId) -> Option<CaptureMode> {
        Some(match id {
            1 => CaptureMode::Region,
            2 => CaptureMode::Monitor,
            3 => CaptureMode::Window,
            4 => CaptureMode::Repeat,
            _ => return None,
        })
    }
}

/// 트레이에서 들어오는 요청.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    Capture {
        mode: CaptureMode,
        /// 메뉴에서 고른 것인지. 그렇다면 메뉴가 화면에서 사라질 때까지
        /// 기다렸다 찍어야 한다 — 안 그러면 메뉴가 그림에 같이 들어간다.
        from_menu: bool,
    },
    /// 초 단위 지연 뒤 영역 캡처.
    CaptureDelayed(u32),
    ToggleClipboard,
    ToggleSaveFile,
    ToggleEditor,
    ToggleFlag,
    ShowHistory,
    /// 편집 창을 띄우거나(최근 캡처 한 장과 함께) 앞으로 가져온다.
    OpenEditor,
    CloseAllPins,
    ShowSettings,
    OpenSaveFolder,
    Quit,
}

/// 메뉴 항목 번호. **순서가 아니라 뜻이다.** 사이에 항목을 끼워도
/// 아래가 어긋나지 않는다.
pub mod id {
    pub const REGION: u32 = 10;
    pub const MONITOR: u32 = 11;
    pub const WINDOW: u32 = 12;
    pub const REPEAT: u32 = 13;

    pub const DELAY_3: u32 = 20;
    pub const DELAY_5: u32 = 21;
    pub const DELAY_10: u32 = 22;

    pub const TOGGLE_CLIPBOARD: u32 = 30;
    pub const TOGGLE_SAVE: u32 = 31;
    pub const TOGGLE_EDITOR: u32 = 32;
    pub const TOGGLE_PIN: u32 = 33;

    pub const HISTORY: u32 = 40;
    pub const CLOSE_PINS: u32 = 41;
    pub const OPEN_FOLDER: u32 = 42;
    pub const OPEN_EDITOR: u32 = 43;

    pub const SETTINGS: u32 = 50;
    pub const QUIT: u32 = 51;
}

/// 메뉴를 그리는 데 필요한 지금 상태.
pub struct MenuState<'a> {
    pub settings: &'a Settings,
    pub history_count: usize,
    pub pin_count: usize,
    /// `직전 영역 다시` 를 쓸 수 있는지.
    pub has_last_region: bool,
    /// 편집 창이 지금 떠 있는지. 「편집 창 열기」가 **앞으로 가져오기**가
    /// 될지 **최근 캡처 한 장과 함께 띄우기**가 될지를 가른다.
    pub editor_running: bool,
}

/// 고른 번호를 할 일로. 모르는 번호면 `None`.
pub fn command_for(item: u32, from_menu: bool) -> Option<TrayCommand> {
    use TrayCommand as C;
    Some(match item {
        id::REGION => C::Capture { mode: CaptureMode::Region, from_menu },
        id::MONITOR => C::Capture { mode: CaptureMode::Monitor, from_menu },
        id::WINDOW => C::Capture { mode: CaptureMode::Window, from_menu },
        id::REPEAT => C::Capture { mode: CaptureMode::Repeat, from_menu },
        id::DELAY_3 => C::CaptureDelayed(3),
        id::DELAY_5 => C::CaptureDelayed(5),
        id::DELAY_10 => C::CaptureDelayed(10),
        id::TOGGLE_CLIPBOARD => C::ToggleClipboard,
        id::TOGGLE_SAVE => C::ToggleSaveFile,
        id::TOGGLE_EDITOR => C::ToggleEditor,
        id::TOGGLE_PIN => C::ToggleFlag,
        id::HISTORY => C::ShowHistory,
        id::OPEN_EDITOR => C::OpenEditor,
        id::CLOSE_PINS => C::CloseAllPins,
        id::OPEN_FOLDER => C::OpenSaveFolder,
        id::SETTINGS => C::ShowSettings,
        id::QUIT => C::Quit,
        _ => return None,
    })
}

/// 트레이에 넘길 것 전부 — 도움말과 메뉴.
pub fn model(state: &MenuState<'_>) -> TrayModel {
    let s = state.settings;

    let mut lines = vec![
        format!("영역 선택  {}", or_dash(&s.hotkey_region.format())),
        format!("모니터 전체  {}", or_dash(&s.hotkey_monitor.format())),
        format!("활성 창  {}", or_dash(&s.hotkey_window.format())),
        format!("직전 영역 다시  {}", or_dash(&s.hotkey_repeat.format())),
    ];
    lines.push(String::new());
    lines.push(format!("저장 위치  {}", paths::shrink_tilde(&s.save_dir())));

    let menu = vec![
        TrayItem::new(id::REGION, "영역 선택 캡처").accel(&s.hotkey_region.format()),
        TrayItem::new(id::MONITOR, "커서가 있는 모니터").accel(&s.hotkey_monitor.format()),
        TrayItem::new(id::WINDOW, "활성 창").accel(&s.hotkey_window.format()),
        TrayItem::new(id::REPEAT, "직전 영역 다시")
            .accel(&s.hotkey_repeat.format())
            .enabled(state.has_last_region),
        TrayItem::new(0, "지연 캡처").submenu(vec![
            TrayItem::new(id::DELAY_3, "3초 뒤 영역 선택"),
            TrayItem::new(id::DELAY_5, "5초 뒤 영역 선택"),
            TrayItem::new(id::DELAY_10, "10초 뒤 영역 선택"),
        ]),
        TrayItem::separator(),
        TrayItem::new(id::TOGGLE_CLIPBOARD, "클립보드로 복사").check(s.copy_to_clipboard),
        TrayItem::new(id::TOGGLE_SAVE, "파일로 저장").check(s.save_to_file),
        TrayItem::new(id::TOGGLE_EDITOR, "캡처 후 편집 창 열기").check(s.open_editor),
        TrayItem::new(id::TOGGLE_PIN, "캡처를 화면에 고정").check(s.pin_capture),
        TrayItem::separator(),
        TrayItem::new(
            id::HISTORY,
            if state.history_count > 0 {
                format!("최근 캡처… ({}장)", state.history_count)
            } else {
                "최근 캡처…".to_string()
            },
        )
        .enabled(state.history_count > 0),
        TrayItem::new(
            id::CLOSE_PINS,
            if state.pin_count > 0 {
                format!("고정한 핀 모두 닫기 ({}개)", state.pin_count)
            } else {
                "고정한 핀 모두 닫기".to_string()
            },
        )
        .enabled(state.pin_count > 0),
        // 편집 창은 **빈 채로 뜨지 못한다** — 탭이 하나도 없으면 스스로
        // 접는다. 그래서 떠 있지도 않고 열어 줄 최근 캡처도 없으면 할 일이
        // 없고, 눌러도 아무 일 없는 항목을 두느니 흐려 둔다.
        TrayItem::new(
            id::OPEN_EDITOR,
            if state.editor_running { "편집 창 앞으로" } else { "편집 창 열기" },
        )
        .enabled(state.editor_running || state.history_count > 0),
        TrayItem::new(id::OPEN_FOLDER, "저장 폴더 열기"),
        TrayItem::separator(),
        TrayItem::new(id::SETTINGS, "설정…"),
        TrayItem::new(id::QUIT, "종료"),
    ];

    TrayModel { tooltip_title: "quriCapture".into(), tooltip_body: lines.join("\n"), menu }
}

/// 같은 메뉴를 **우리가 그리는 팝업**(`popup.rs`)이 쓸 모양으로.
///
/// 항목과 번호를 짝지어 돌려준다. 고른 자리의 번호를 [`command_for`] 에
/// 넘기면 된다.
///
/// **하위 메뉴는 펼쳐서 윗줄에 늘어놓는다.** 팝업이 하위 메뉴를 그리지
/// 못해서이기도 하고, 지연 캡처 셋을 펼쳐 봐야 세 줄이라 접어 둘 이유가
/// 없다. 데스크톱이 그려 주는 길에서는 접힌 채로 나간다 — 거기서는 다른
/// 트레이 아이콘들과 모양을 맞추는 쪽이 낫다.
pub fn popup_items(model: &TrayModel) -> (Vec<crate::popup::Item>, Vec<u32>) {
    let mut items = Vec::new();
    let mut ids = Vec::new();

    for it in &model.menu {
        if it.separator {
            items.push(crate::popup::Item::sep());
            ids.push(0);
            continue;
        }
        if !it.children.is_empty() {
            for c in &it.children {
                items.push(
                    crate::popup::Item::new(c.label.clone()).accel(&c.accel).enabled(c.enabled),
                );
                ids.push(c.id);
            }
            continue;
        }
        // 켬/끔은 글머리로 나타낸다. 팝업에 체크 표시가 따로 없다.
        let label = match it.check {
            Some(true) => format!("● {}", it.label),
            Some(false) => format!("○ {}", it.label),
            None => it.label.clone(),
        };
        items.push(crate::popup::Item::new(label).accel(&it.accel).enabled(it.enabled));
        ids.push(it.id);
    }

    (items, ids)
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "—"
    } else {
        s
    }
}
