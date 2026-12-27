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
use qc_core::app::update::Version;
use qc_core::common::paths;
use qc_ui::tray::{TrayItem, TrayModel};
use qc_ui::HotkeyId;

/// 캡처 모드. 단축키 하나가 모드 하나에 대응한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureMode {
    Region,
    Monitor,
    /// 활성 창이 올라가 있는 모니터. [`CaptureMode::Monitor`] 와는 **기준이
    /// 다르다** — 저쪽은 커서가 어디 있느냐로 고른다. 마우스는 딴 화면에 둔
    /// 채로 지금 보고 있는 화면을 찍고 싶을 때 갈린다.
    ActiveMonitor,
    Window,
    Repeat,
}

impl CaptureMode {
    pub fn label(self) -> &'static str {
        match self {
            CaptureMode::Region => "영역 선택",
            CaptureMode::Monitor => "모니터 전체",
            CaptureMode::ActiveMonitor => "활성 모니터",
            CaptureMode::Window => "활성 창",
            CaptureMode::Repeat => "직전 영역 다시",
        }
    }

    /// 메뉴에 적는 이름. [`CaptureMode::label`] 과 달리 **무엇을 고르는지**를
    /// 윗줄 항목과 같은 말로 적는다 — 하위 메뉴에서 같은 것이 다른 이름으로
    /// 보이면 다른 것인 줄 안다.
    pub fn menu_label(self) -> &'static str {
        match self {
            CaptureMode::Region => "영역 선택",
            CaptureMode::Monitor => "커서가 있는 모니터",
            CaptureMode::ActiveMonitor => "활성 모니터",
            CaptureMode::Window => "활성 창",
            CaptureMode::Repeat => "직전 영역 다시",
        }
    }

    /// 지연 캡처를 걸었을 때 띄우는 안내의 뒷말.
    pub fn pending_notice(self) -> &'static str {
        match self {
            CaptureMode::Region => "영역 선택을 띄웁니다",
            CaptureMode::Monitor => "커서가 있는 모니터를 찍습니다",
            CaptureMode::ActiveMonitor => "활성 모니터를 찍습니다",
            CaptureMode::Window => "활성 창을 찍습니다",
            CaptureMode::Repeat => "직전 영역을 다시 찍습니다",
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
            // 설정에 자리가 없는 모드다. 번호는 하나 주되 등록되는 일이
            // 없으니 이 번호로 눌릴 일도 없다.
            CaptureMode::ActiveMonitor => 5,
        }
    }

    pub fn from_hotkey_id(id: HotkeyId) -> Option<CaptureMode> {
        Some(match id {
            1 => CaptureMode::Region,
            2 => CaptureMode::Monitor,
            3 => CaptureMode::Window,
            4 => CaptureMode::Repeat,
            5 => CaptureMode::ActiveMonitor,
            _ => return None,
        })
    }
}

/// 한/영 전환의 단축키 번호. [`CaptureMode`] 가 1~5 를 쓰므로 그 다음이다.
///
/// 캡처 모드가 아니라 모드 열거형에 끼워 넣을 자리가 없다 — 끼우면
/// `from_hotkey_id` 가 캡처가 아닌 것을 캡처라고 돌려주게 된다. 번호만
/// 따로 둔다.
pub const HOTKEY_HANGUL: HotkeyId = 6;

/// 트레이에서 들어오는 요청.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    Capture {
        mode: CaptureMode,
        /// 메뉴에서 고른 것인지. 그렇다면 메뉴가 화면에서 사라질 때까지
        /// 기다렸다 찍어야 한다 — 안 그러면 메뉴가 그림에 같이 들어간다.
        from_menu: bool,
    },
    /// 초 단위 지연 뒤 캡처. 무엇을 찍을지는 모드가 쥔다.
    CaptureDelayed { secs: u32, mode: CaptureMode },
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
    /// 받아 둔 새 판으로 다시 뜬다.
    RestartForUpdate,
    Quit,
}

/// 메뉴 항목 번호. **순서가 아니라 뜻이다.** 사이에 항목을 끼워도
/// 아래가 어긋나지 않는다.
pub mod id {
    pub const REGION: u32 = 10;
    pub const MONITOR: u32 = 11;
    pub const WINDOW: u32 = 12;
    pub const REPEAT: u32 = 13;

    // 지연 캡처는 「몇 초」와 「무엇을」이 곱해져 열두 가지다. 20번대에
    // 열둘을 넣으면 30번대(켬/끔)를 밟으므로 60번대부터 쓴다 — 번호는
    // 순서가 아니라 뜻이라 메뉴에서 어디 놓이든 상관없다.
    pub const DELAY_3_REGION: u32 = 60;
    pub const DELAY_3_MONITOR: u32 = 61;
    pub const DELAY_3_ACTIVE_MONITOR: u32 = 62;
    pub const DELAY_3_WINDOW: u32 = 63;
    pub const DELAY_5_REGION: u32 = 64;
    pub const DELAY_5_MONITOR: u32 = 65;
    pub const DELAY_5_ACTIVE_MONITOR: u32 = 66;
    pub const DELAY_5_WINDOW: u32 = 67;
    pub const DELAY_10_REGION: u32 = 68;
    pub const DELAY_10_MONITOR: u32 = 69;
    pub const DELAY_10_ACTIVE_MONITOR: u32 = 70;
    pub const DELAY_10_WINDOW: u32 = 71;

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

    /// 세션 경고 줄. **누르는 것이 아니라 읽는 것**이라 `command_for` 가
    /// 할 일을 돌려주지 않는 유일한 번호다. 0 은 구분선이 쓰므로 따로 둔다.
    pub const SESSION_WARNING: u32 = 52;
    pub const RESTART_FOR_UPDATE: u32 = 53;
}

/// 지연 캡처 한 가지 — 몇 초 뒤에 무엇을.
pub struct Delayed {
    pub id: u32,
    pub secs: u32,
    pub mode: CaptureMode,
}

/// 지연 캡처 열둘. **메뉴를 그리는 쪽과 고른 번호를 되돌리는 쪽이 같은
/// 표를 본다** — 한쪽만 고치면 메뉴에 보이는 것과 실제로 찍히는 것이
/// 조용히 어긋난다.
pub const DELAYED: [Delayed; 12] = {
    use CaptureMode::{ActiveMonitor, Monitor, Region, Window};
    [
        Delayed { id: id::DELAY_3_REGION, secs: 3, mode: Region },
        Delayed { id: id::DELAY_3_MONITOR, secs: 3, mode: Monitor },
        Delayed { id: id::DELAY_3_ACTIVE_MONITOR, secs: 3, mode: ActiveMonitor },
        Delayed { id: id::DELAY_3_WINDOW, secs: 3, mode: Window },
        Delayed { id: id::DELAY_5_REGION, secs: 5, mode: Region },
        Delayed { id: id::DELAY_5_MONITOR, secs: 5, mode: Monitor },
        Delayed { id: id::DELAY_5_ACTIVE_MONITOR, secs: 5, mode: ActiveMonitor },
        Delayed { id: id::DELAY_5_WINDOW, secs: 5, mode: Window },
        Delayed { id: id::DELAY_10_REGION, secs: 10, mode: Region },
        Delayed { id: id::DELAY_10_MONITOR, secs: 10, mode: Monitor },
        Delayed { id: id::DELAY_10_ACTIVE_MONITOR, secs: 10, mode: ActiveMonitor },
        Delayed { id: id::DELAY_10_WINDOW, secs: 10, mode: Window },
    ]
};

/// 메뉴에 늘어놓을 지연. 이 순서가 그대로 메뉴 순서다.
const DELAY_SECONDS: [u32; 3] = [3, 5, 10];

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
    /// 쓸 수 없는 자리에 떠 있으면 그 까닭 한 줄
    /// (`qc_core::app::session::Session::warning`).
    ///
    /// `model` 이 직접 환경변수를 읽지 않고 **받아서** 쓴다. 안 그러면
    /// 메뉴가 돌리는 장비에 따라 달라져서 시험이 환경을 타게 된다.
    pub session_warning: Option<&'static str>,
    /// 자동 업데이트가 받아 둔 판. 다시 시작하면 이것이 돈다.
    ///
    /// `session_warning` 과 같은 사정으로 **받아서** 쓴다 — `model` 이
    /// 스스로 알아보면 메뉴가 돌리는 장비를 타서 시험할 수 없다.
    pub update_ready: Option<Version>,
}

/// 고른 번호를 할 일로. 모르는 번호면 `None`.
pub fn command_for(item: u32, from_menu: bool) -> Option<TrayCommand> {
    use TrayCommand as C;
    // 지연 캡처는 열둘이라 표에서 찾는다.
    if let Some(d) = DELAYED.iter().find(|d| d.id == item) {
        return Some(C::CaptureDelayed { secs: d.secs, mode: d.mode });
    }
    Some(match item {
        id::REGION => C::Capture { mode: CaptureMode::Region, from_menu },
        id::MONITOR => C::Capture { mode: CaptureMode::Monitor, from_menu },
        id::WINDOW => C::Capture { mode: CaptureMode::Window, from_menu },
        id::REPEAT => C::Capture { mode: CaptureMode::Repeat, from_menu },
        id::TOGGLE_CLIPBOARD => C::ToggleClipboard,
        id::TOGGLE_SAVE => C::ToggleSaveFile,
        id::TOGGLE_EDITOR => C::ToggleEditor,
        id::TOGGLE_PIN => C::ToggleFlag,
        id::HISTORY => C::ShowHistory,
        id::OPEN_EDITOR => C::OpenEditor,
        id::CLOSE_PINS => C::CloseAllPins,
        id::OPEN_FOLDER => C::OpenSaveFolder,
        id::RESTART_FOR_UPDATE => C::RestartForUpdate,
        id::SETTINGS => C::ShowSettings,
        id::QUIT => C::Quit,
        _ => return None,
    })
}

/// 트레이에 넘길 것 전부 — 도움말과 메뉴.
pub fn model(state: &MenuState<'_>) -> TrayModel {
    let s = state.settings;

    // 쓸 수 없는 자리에 떠 있으면 **맨 위에서** 말한다. 트레이에 마우스를
    // 올리거나 오른쪽 클릭 한 번이면 보이는 자리이고, 알림을 꺼 둔 사람도
    // 여기서는 본다.
    let session_warning = state.session_warning;

    let mut lines = Vec::new();
    if let Some(w) = session_warning {
        lines.push(format!("⚠ {w}"));
        lines.push(String::new());
    }
    lines.extend([
        format!("영역 선택  {}", or_dash(&s.hotkey_region.format())),
        format!("모니터 전체  {}", or_dash(&s.hotkey_monitor.format())),
        format!("활성 창  {}", or_dash(&s.hotkey_window.format())),
        format!("직전 영역 다시  {}", or_dash(&s.hotkey_repeat.format())),
    ]);
    lines.push(String::new());
    lines.push(format!("저장 위치  {}", paths::shrink_tilde(&s.save_dir())));

    if let Some(v) = state.update_ready {
        lines.push(String::new());
        lines.push(format!("{v} 로 바꿀 준비가 됐습니다 — 손이 비면 다시 뜹니다"));
    }

    let mut menu = Vec::new();
    if let Some(w) = session_warning {
        menu.push(TrayItem::new(id::SESSION_WARNING, format!("⚠ {w}")).enabled(false));
        menu.push(TrayItem::separator());
    }
    // 받아 둔 것이 있으면 **맨 위**다. 손이 빌 때까지 기다리는 것이
    // 기본이고, 이것은 **지금** 바꾸려는 사람을 위한 자리다.
    if let Some(v) = state.update_ready {
        menu.push(TrayItem::new(id::RESTART_FOR_UPDATE, format!("지금 {v} 로 바꾸기")));
        menu.push(TrayItem::separator());
    }
    menu.extend([
        TrayItem::new(id::REGION, "영역 선택 캡처").accel(&s.hotkey_region.format()),
        TrayItem::new(id::MONITOR, "커서가 있는 모니터").accel(&s.hotkey_monitor.format()),
        TrayItem::new(id::WINDOW, "활성 창").accel(&s.hotkey_window.format()),
        TrayItem::new(id::REPEAT, "직전 영역 다시")
            .accel(&s.hotkey_repeat.format())
            .enabled(state.has_last_region),
    ]);

    // 지연 캡처는 「몇 초 뒤」마다 항목 하나, 그 아래에 무엇을 찍을지가
    // 달린다. 찍는 방식을 하나 더하면 세 메뉴가 한꺼번에 늘어나므로 표
    // 하나에서 뽑는다.
    menu.extend(DELAY_SECONDS.iter().map(|&secs| {
        TrayItem::new(0, format!("{secs}초 뒤")).submenu(
            DELAYED
                .iter()
                .filter(|d| d.secs == secs)
                .map(|d| TrayItem::new(d.id, d.mode.menu_label()))
                .collect(),
        )
    }));

    menu.extend([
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
    ]);

    TrayModel { tooltip_title: "quriCapture".into(), tooltip_body: lines.join("\n"), menu }
}

/// 같은 메뉴를 **우리가 그리는 팝업**(`popup.rs`)이 쓸 모양으로.
///
/// 항목과 번호를 짝지어 돌려준다. 하위 메뉴가 있으므로 번호도 한 줄에
/// 여럿이다 — 윗줄 항목이면 `[그 항목의 번호]`, 하위 메뉴를 단 항목이면
/// `[자식들의 번호…]`. 고른 자리를 [`id_for_path`] 에 넘기면 번호가 나온다.
///
/// **하위 메뉴는 접힌 채로 나간다.** 전에는 펼쳐서 윗줄에 늘어놓았다 —
/// 팝업이 하위 메뉴를 그리지 못했고, 지연 캡처가 세 줄뿐이라 그래도
/// 됐다. 이제 열둘이라 펼치면 메뉴가 화면을 넘긴다.
pub fn popup_items(model: &TrayModel) -> (Vec<crate::popup::Item>, Vec<Vec<u32>>) {
    let mut items = Vec::new();
    let mut ids = Vec::new();

    for it in &model.menu {
        if it.separator {
            items.push(crate::popup::Item::sep());
            ids.push(vec![0]);
            continue;
        }
        let mut item =
            crate::popup::Item::new(popup_label(it)).accel(&it.accel).enabled(it.enabled);
        let mut row = vec![it.id];
        if !it.children.is_empty() {
            row = it.children.iter().map(|c| c.id).collect();
            item = item.submenu(
                it.children
                    .iter()
                    .map(|c| {
                        crate::popup::Item::new(popup_label(c)).accel(&c.accel).enabled(c.enabled)
                    })
                    .collect(),
            );
        }
        items.push(item);
        ids.push(row);
    }

    (items, ids)
}

/// 팝업에서 고른 자리를 항목 번호로. 모르는 자리면 `None`.
pub fn id_for_path(ids: &[Vec<u32>], path: &[usize]) -> Option<u32> {
    match path {
        [i] => ids.get(*i)?.first().copied(),
        [i, j] => ids.get(*i)?.get(*j).copied(),
        _ => None,
    }
}

/// 켬/끔은 글머리로 나타낸다. 팝업에 체크 표시가 따로 없다.
fn popup_label(it: &TrayItem) -> String {
    match it.check {
        Some(true) => format!("● {}", it.label),
        Some(false) => format!("○ {}", it.label),
        None => it.label.clone(),
    }
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "—"
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo_model() -> TrayModel {
        demo_model_on(None)
    }

    fn demo_model_on(session_warning: Option<&'static str>) -> TrayModel {
        demo_model_with(session_warning, None)
    }

    fn demo_model_with(
        session_warning: Option<&'static str>,
        update_ready: Option<Version>,
    ) -> TrayModel {
        let settings = Settings::default();
        model(&MenuState {
            settings: &settings,
            history_count: 1,
            pin_count: 1,
            has_last_region: true,
            editor_running: false,
            session_warning,
            update_ready,
        })
    }

    /// 받아 둔 것이 없으면 그 줄도 그 항목도 없어야 한다. 늘 보이면
    /// 「다시 시작」이 무엇을 적용하는지 알 수 없다.
    #[test]
    fn 받아_둔_것이_없으면_다시_시작_항목도_없다() {
        let m = demo_model_with(None, None);
        assert!(!m.menu.iter().any(|it| it.id == id::RESTART_FOR_UPDATE));
        assert!(!m.tooltip_body.contains("바꿀 준비가 됐습니다"));
    }

    /// 받아 두었으면 **맨 위**다. 설정 창을 열어 탭을 찾아 들어가지 않아도
    /// 한 번에 적용할 수 있어야 한다.
    #[test]
    fn 받아_두었으면_맨_위에_다시_시작이_선다() {
        let m = demo_model_with(None, Some(Version(9, 9, 9)));
        let first = m.menu.first().expect("메뉴가 비었다");
        assert_eq!(first.id, id::RESTART_FOR_UPDATE);
        assert!(first.label.contains("9.9.9"), "{}", first.label);
        assert_eq!(command_for(id::RESTART_FOR_UPDATE, true), Some(TrayCommand::RestartForUpdate));
        assert!(m.tooltip_body.contains("9.9.9"));
    }

    /// 쓸 수 없는 자리 경고가 먼저다. 그것은 **지금 찍으면 검게 나온다**는
    /// 말이라, 다시 시작 안내보다 급하다.
    #[test]
    fn 세션_경고가_다시_시작보다_위다() {
        let m = demo_model_with(Some("시험용 경고"), Some(Version(9, 9, 9)));
        let ids: Vec<u32> = m.menu.iter().map(|it| it.id).collect();
        let warn = ids.iter().position(|&i| i == id::SESSION_WARNING).expect("경고가 없다");
        let restart = ids.iter().position(|&i| i == id::RESTART_FOR_UPDATE).expect("항목이 없다");
        assert!(warn < restart, "{ids:?}");
    }

    /// 메뉴에서 **고를 수 있는 것은 전부** 할 일로 돌아와야 한다. 번호를
    /// 빠뜨리면 눌러도 아무 일이 일어나지 않는데, 눈으로는 멀쩡해 보인다.
    #[test]
    fn every_item_maps_to_a_command() {
        for it in &demo_model().menu {
            if it.separator {
                continue;
            }
            if it.children.is_empty() {
                assert!(
                    command_for(it.id, false).is_some(),
                    "「{}」({}번)이 할 일로 돌아오지 않습니다",
                    it.label,
                    it.id
                );
                continue;
            }
            for c in &it.children {
                assert!(
                    command_for(c.id, false).is_some(),
                    "「{} › {}」({}번)이 할 일로 돌아오지 않습니다",
                    it.label,
                    c.label,
                    c.id
                );
            }
        }
    }

    /// 쓸 수 없는 세션이면 **맨 위 한 줄**로 말하고, 그 줄은 눌러도
    /// 아무 일이 없어야 한다 — 읽으라고 둔 것이지 고르라고 둔 것이 아니다.
    #[test]
    fn session_warning_sits_on_top_and_does_nothing() {
        assert!(
            !demo_model().menu.iter().any(|it| it.id == id::SESSION_WARNING),
            "멀쩡한 세션에는 경고 줄이 없어야 합니다"
        );

        let m = demo_model_on(Some("검게 찍힙니다"));
        let first = &m.menu[0];
        assert_eq!(first.id, id::SESSION_WARNING);
        assert!(first.label.contains("검게 찍힙니다"));
        assert!(!first.enabled);
        assert!(m.menu[1].separator);
        assert!(m.tooltip_body.starts_with("⚠ 검게 찍힙니다"));
        assert_eq!(command_for(id::SESSION_WARNING, false), None);
    }

    /// 지연 캡처는 「몇 초」와 「무엇을」이 둘 다 살아서 돌아와야 한다.
    #[test]
    fn delay_keeps_seconds_and_mode() {
        for d in DELAYED {
            assert_eq!(
                command_for(d.id, false),
                Some(TrayCommand::CaptureDelayed { secs: d.secs, mode: d.mode }),
                "{}번",
                d.id
            );
        }
    }

    /// 우리가 그리는 팝업으로 옮겨도 하위 메뉴의 번호가 그대로 따라온다.
    /// 여기가 어긋나면 **3초를 골랐는데 10초가 걸린다.**
    #[test]
    fn popup_path_finds_the_same_id() {
        let model = demo_model();
        let (items, ids) = popup_items(&model);
        assert_eq!(items.len(), model.menu.len());

        for (i, it) in model.menu.iter().enumerate() {
            if it.separator {
                continue;
            }
            if it.children.is_empty() {
                assert_eq!(id_for_path(&ids, &[i]), Some(it.id));
                continue;
            }
            assert_eq!(items[i].children.len(), it.children.len());
            for (j, c) in it.children.iter().enumerate() {
                assert_eq!(id_for_path(&ids, &[i, j]), Some(c.id), "「{}」", c.label);
            }
        }
    }
}
