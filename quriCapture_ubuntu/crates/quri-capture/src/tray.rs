//! 트레이 아이콘과 메뉴. Windows 판의 TrayIcon 자리.
//!
//! 리눅스에는 "트레이"라는 OS 기능이 없다. 대신 **StatusNotifierItem**이라는
//! D-Bus 규약이 있고, 데스크톱 쪽 구현(우분투 GNOME의 AppIndicator 확장,
//! KDE의 시스템 트레이)이 그것을 읽어 아이콘과 메뉴를 그려 준다.
//!
//! 그래서 메뉴를 우리가 그리지 않는다. 항목 목록만 D-Bus로 내보내고
//! **데스크톱이 자기 테마로 그린다.** 오른쪽 클릭 메뉴(`popup.rs`)를 직접
//! 그리는 것과 대조적인데, 이쪽은 그렇게 해야 시스템의 다른 트레이 아이콘과
//! 같은 모양이 된다.
//!
//! 메뉴 콜백은 **D-Bus 스레드에서** 불린다. 거기서 X11을 만지면 안 되므로
//! 명령만 채널로 넘기고, 메인 루프가 깨어나 처리한다.

use std::sync::mpsc::Sender;

use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Icon, MenuItem, OfflineReason, ToolTip};
use qc_core::app::icon;
use qc_core::{qc_info, qc_warn};

use crate::hotkeys::CaptureMode;
use qc_core::common::Waker;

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
    /// 우리가 그리는 트레이 메뉴를 띄운다 (XEmbed 로 꽂았을 때만).
    ShowTrayMenu,
    CloseAllPins,
    ShowSettings,
    OpenSaveFolder,
    Quit,
}

/// 트레이가 보여 줄 상태. 메인 루프가 바뀔 때마다 갱신한다.
#[derive(Clone, Debug)]
pub struct TrayState {
    pub copy_to_clipboard: bool,
    pub save_to_file: bool,
    pub open_editor: bool,
    pub pin_capture: bool,
    pub history_count: usize,
    pub pin_count: usize,
    pub hotkey_region: String,
    pub hotkey_monitor: String,
    pub hotkey_window: String,
    pub hotkey_repeat: String,
    pub save_dir: String,
}

pub struct QuriTray {
    tx: Sender<TrayCommand>,
    waker: Waker,
    pub state: TrayState,
}

impl QuriTray {
    pub fn new(tx: Sender<TrayCommand>, waker: Waker, state: TrayState) -> QuriTray {
        QuriTray { tx, waker, state }
    }

    fn send(&self, cmd: TrayCommand) {
        let _ = self.tx.send(cmd);
        // 메인 루프는 X11 소켓에서 자고 있다. 깨우지 않으면 다음 X 이벤트가
        // 올 때까지 — 즉 사용자가 마우스를 움직일 때까지 — 반응이 없다.
        self.waker.wake();
    }
}

impl ksni::Tray for QuriTray {
    fn id(&self) -> String {
        "quriCapture".into()
    }

    /// 트레이를 그려 줄 쪽(StatusNotifierWatcher)이 붙었다.
    ///
    /// 로그인 직후에는 이쪽이 아직 안 떠 있다. 우리는 자동 실행으로
    /// 뜨므로 GNOME의 AppIndicator 확장보다 먼저 올라오는 일이 흔하고,
    /// 그때 한 번 실패하고 끝내면 **아이콘이 영영 안 보인다.**
    /// 실제로 재부팅 뒤 그 증상이 났다.
    fn watcher_online(&self) {
        qc_info!("트레이 아이콘을 올렸습니다");
    }

    /// 그려 줄 쪽이 없다. `false`를 돌려주면 트레이 서비스를 접는다.
    ///
    /// 접지 않는다 — 나중에 붙을 수 있다(셸 재시작, 확장 켜기). 그 동안
    /// 단축키와 명령줄은 그대로 동작한다.
    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        qc_warn!(
            "트레이를 그려 줄 쪽이 없습니다 ({reason:?}) — 붙으면 그때 올립니다. \
             그 동안에도 단축키와 `quriCapture --region` 은 그대로 동작합니다"
        );
        true
    }

    fn title(&self) -> String {
        "quriCapture".into()
    }

    /// 왼쪽 클릭 — 영역 캡처. 가장 자주 쓰는 것을 한 번에 둔다.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Capture { mode: CaptureMode::Region, from_menu: false });
    }

    /// 가운데 클릭 — 최근 캡처.
    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::ShowHistory);
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        // 여러 크기를 함께 낸다. 패널 높이에 따라 데스크톱이 골라 쓴다.
        [22u32, 32, 48]
            .iter()
            .map(|&s| {
                let (width, height, data) = icon::argb32(s);
                Icon { width, height, data }
            })
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        let s = &self.state;
        let mut lines = vec![format!("영역 선택  {}", or_dash(&s.hotkey_region))];
        lines.push(format!("모니터 전체  {}", or_dash(&s.hotkey_monitor)));
        lines.push(format!("활성 창  {}", or_dash(&s.hotkey_window)));
        lines.push(format!("직전 영역 다시  {}", or_dash(&s.hotkey_repeat)));
        lines.push(String::new());
        lines.push(format!("저장 위치  {}", s.save_dir));
        ToolTip {
            title: "quriCapture".into(),
            description: lines.join("\n"),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let s = self.state.clone();
        vec![
            StandardItem {
                label: format!("영역 선택 캡처\t{}", or_dash(&s.hotkey_region)),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::Capture { mode: CaptureMode::Region, from_menu: true })),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: format!("커서가 있는 모니터\t{}", or_dash(&s.hotkey_monitor)),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::Capture { mode: CaptureMode::Monitor, from_menu: true })),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: format!("활성 창\t{}", or_dash(&s.hotkey_window)),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::Capture { mode: CaptureMode::Window, from_menu: true })),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: format!("직전 영역 다시\t{}", or_dash(&s.hotkey_repeat)),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::Capture { mode: CaptureMode::Repeat, from_menu: true })),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "지연 캡처".into(),
                submenu: vec![
                    delay_item(3),
                    delay_item(5),
                    delay_item(10),
                ],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "클립보드로 복사".into(),
                checked: s.copy_to_clipboard,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ToggleClipboard)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "파일로 저장".into(),
                checked: s.save_to_file,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ToggleSaveFile)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "캡처 후 편집 창 열기".into(),
                checked: s.open_editor,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ToggleEditor)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "캡처를 화면에 고정".into(),
                checked: s.pin_capture,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ToggleFlag)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: if s.history_count > 0 {
                    format!("최근 캡처… ({}장)", s.history_count)
                } else {
                    "최근 캡처…".into()
                },
                enabled: s.history_count > 0,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ShowHistory)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if s.pin_count > 0 {
                    format!("고정한 핀 모두 닫기 ({}개)", s.pin_count)
                } else {
                    "고정한 핀 모두 닫기".into()
                },
                enabled: s.pin_count > 0,
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::CloseAllPins)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "저장 폴더 열기".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::OpenSaveFolder)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "설정…".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::ShowSettings)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "종료".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn delay_item(secs: u32) -> MenuItem<QuriTray> {
    StandardItem {
        label: format!("{secs}초 뒤 영역 선택"),
        activate: Box::new(move |t: &mut QuriTray| t.send(TrayCommand::CaptureDelayed(secs))),
        ..Default::default()
    }
    .into()
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "—"
    } else {
        s
    }
}
