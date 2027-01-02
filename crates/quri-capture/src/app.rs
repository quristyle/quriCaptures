//! 캡처 본체의 몸통. Windows 판의 App 자리.
//!
//! 트레이에 상주하면서 단축키·트레이 메뉴·CLI·편집 창에서 들어오는 요청을
//! 받아 캡처를 돌리고, 결과를 클립보드·파일·편집 창·핀·히스토리로 보낸다.
//!
//! ## 메인 루프가 기다리는 것
//!
//! X11 소켓 하나만 기다리면 트레이(D-Bus 스레드)와 IPC(수신 스레드)에서
//! 들어온 일을 제때 처리하지 못한다. 그래서 `poll`에 **X11 소켓과 깨우기
//! 파이프를 함께** 넣어 둔다. 다른 스레드는 할 일을 채널에 넣고 파이프에
//! 한 바이트를 써서 깨운다 (`waker.rs`).
//!
//! ```text
//!   ┌─ X11 소켓 ──── 창 이벤트 · 전역 단축키
//!   ├─ 깨우기 파이프 ─ 트레이 메뉴 · IPC 전문
//!   └─ 시간 제한 ──── 지연 캡처 · 캡처 테두리 지우기
//! ```

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use qc_core::app::settings::Settings;
use qc_core::app::{autostart, watchdog};
#[cfg(unix)]
use qc_core::app::desktop_keys;
use qc_core::image::{CpuImage, Rect};
use qc_ui::{dialogs, Event, Ui, WindowId};
use qc_capture::{Capture, CaptureOptions, WindowHandle};
use qc_core::common::paths;
use qc_core::io::{file_namer, SaveQueue};
use qc_core::ipc::{Endpoint, MsgType, Server};
use qc_core::render::{FontSet, SharedFonts};
use qc_core::{qc_debug, qc_error, qc_info, qc_warn};

use crate::editor_client;
use qc_core::app::update;
use crate::history::{HistoryAction, HistoryStore, HistoryWindow};
use crate::menu::{self, CaptureMode, MenuState, TrayCommand};
use crate::overlay::{Overlay, OverlayResult};
use crate::pin::{PinAction, PinBoard};
use crate::settings_window::{SettingsAction, SettingsWindow};
use qc_core::common::Waker;
use qc_ui::{CapsCtrl, Hotkeys, Ime, Notifier, Tray, TrayEvent};

/// 캡처한 영역에 잠깐 보여 주는 테두리가 떠 있는 시간.
const BORDER_FLASH_MS: u64 = 350;
/// 이만큼 조용하면 캡처용 공유 메모리를 돌려준다.
///
/// 트레이에 종일 떠 있는 프로그램이라 쓰지 않는 8MB를 쥐고 있을 이유가 없다.
/// 오랜만에 다시 쓰면 그만큼(실측 1ms) 더 든다 — 의도한 교환이다.
const IDLE_RELEASE: Duration = Duration::from_secs(15);
/// 더블클릭 판정.
const DOUBLE_CLICK_MS: u32 = 400;

pub struct App {
    /// UI 는 전부 이 층 위에 있다 — 창·입력·픽셀 올리기.
    ui: Ui,
    fonts: SharedFonts,
    settings: Settings,
    /// 캡처 엔진. **`ui` 가 쥔 연결 위에 올라앉는다** — X11 에서 연결을
    /// 둘로 두면 화면을 얼리고 그 화면을 읽는 두 일의 순서가 서버에서
    /// 보장되지 않는다(`qc_capture` 머리말).
    capture: Capture,
    saves: SaveQueue,
    save_results: Receiver<qc_core::io::save_queue::SaveResult>,
    notifier: Notifier,
    hotkeys: Hotkeys,
    /// 한/영 전환 키를 흘려 넣는 자리. 단축키가 꺼져 있으면 한 번도
    /// 쓰이지 않지만, 만들어 두는 값이 싸다(X11 쪽도 연결 하나를 빌려
    /// 들 뿐 배열은 처음 누를 때 읽는다).
    ime: Ime,
    /// Caps Lock → Ctrl. 설정이 꺼져 있으면 아무것도 걸지 않는다.
    caps: CapsCtrl,
    waker: Waker,
    ipc: Option<Server>,

    /// 트레이 아이콘. 올릴 곳이 아예 없으면 `None` — 그래도 단축키와
    /// 명령줄은 그대로 동작한다. 어느 길로 올라갔는지(XEmbed ·
    /// StatusNotifierItem · Shell_NotifyIcon)는 `qc_ui` 가 가린다.
    tray: Option<Tray>,

    history: HistoryStore,
    history_window: Option<HistoryWindow>,
    settings_window: Option<SettingsWindow>,
    pins: PinBoard,

    /// 상주하는 동안의 업데이트 일. 설정 창은 이것을 복제해서 쓴다.
    updater: qc_core::app::update::Updater,
    /// 다음 자동 확인 시각. `auto_update` 가 꺼져 있으면 `None`.
    auto_update_at: Option<Instant>,
    /// 갈아 끼워 두었고 아직 그 판으로 바꿔 뜨지 못한 것.
    ///
    /// 손이 빌 때까지 들고 있는다 — [`App::idle_enough_to_restart`].
    update_ready: Option<qc_core::app::update::Version>,

    /// `직전 영역 다시`가 쓸 좌표.
    last_region: Option<Rect>,
    /// 지연 캡처가 발동할 시각.
    pending_capture: Option<(Instant, CaptureMode)>,
    /// 캡처 테두리를 치울 시각과 그 창들.
    border: Option<(Instant, Vec<WindowId>)>,
    /// 히스토리 더블클릭 판정용.
    last_history_click: Option<Instant>,
    /// 키보드 배열이 바뀌었다 — 이번 루프 끝에 단축키를 다시 잡는다.
    remap_pending: bool,
    /// 업데이트를 갈아 끼웠다 — 접은 **뒤에** 새 실행 파일을 띄운다.
    restart_after_update: bool,
    /// 캡처하려고 편집 창을 치워 두었다. 끝나면 되돌려야 한다.
    editor_hidden: bool,

    running: bool,
}

/// 지금 손에 쥔 것. [`can_restart_now`] 이 보는 전부다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InHand {
    pub pins: usize,
    pub settings_open: bool,
    pub history_open: bool,
    /// 지연 캡처를 기다리는 중이거나 캡처 테두리가 떠 있다.
    pub capture_pending: bool,
    pub editor_running: bool,
}

/// 다시 떠도 아무것도 잃지 않는가.
///
/// `App` 에서 떼어 둔 것은 **시험하기 위해서**다. 이 판정이 틀리면 쓰는
/// 사람의 핀이나 보고 있던 창이 소리 없이 사라지는데, 창을 띄워 놓고서는
/// 그 경우를 하나씩 짚어 볼 수 없다.
pub fn can_restart_now(h: InHand) -> bool {
    h.pins == 0 && !h.settings_open && !h.history_open && !h.capture_pending && !h.editor_running
}

impl App {
    pub fn new(restarted: bool) -> Result<App, String> {
        let ui = Ui::new()?;
        let fonts = FontSet::load().ok_or("쓸 수 있는 글꼴을 찾지 못했습니다")?;
        // 창을 만들기 전에 정해 둔다 — 창 크기도 글자 크기도 이 배율에서 나온다.
        ui.init_ui_scale(&fonts);
        let (mut settings, loaded) = Settings::load();
        if !loaded {
            qc_info!("설정 파일이 없어 기본값으로 시작합니다 ({})", Settings::config_path().display());
        }
        settings.apply_defaults();

        let capture = Capture::new(&ui)?;

        // 저장 결과는 워커 스레드에서 온다. 채널로 받아 메인 루프에서 알린다.
        let waker = Waker::new().ok_or("깨우기 파이프를 만들지 못했습니다")?;
        let (save_tx, save_results) = channel();
        let save_waker = waker.clone();
        let saves = SaveQueue::new(Some(std::sync::Arc::new(move |r| {
            let _ = save_tx.send(r);
            save_waker.wake();
        })));

        let notifier = Notifier::new(settings.mute_notifications);
        let hotkeys = Hotkeys::new(&ui);
        let ime = Ime::new(&ui);
        let caps = CapsCtrl::new(&ui);

        let ipc_waker = waker.clone();
        let ipc = match Server::bind_with_waker(
            Endpoint::App,
            Some(std::sync::Arc::new(move || ipc_waker.wake())),
        ) {
            Ok(s) => Some(s),
            Err(e) => {
                // 소켓이 없어도 캡처는 된다. CLI와 편집 창에서 오는 요청만
                // 못 받는다 — 접고 계속한다.
                qc_warn!("명령 소켓을 열지 못했습니다: {e}");
                None
            }
        };

        let mut app = App {
            ui,
            fonts,
            settings,
            capture,
            saves,
            save_results,
            notifier,
            hotkeys,
            ime,
            caps,
            updater: {
                let w = waker.clone();
                qc_core::app::update::Updater::new(std::sync::Arc::new(move || w.wake()))
            },
            auto_update_at: None,
            update_ready: None,
            waker,
            ipc,
            tray: None,
            history: HistoryStore::new(),
            history_window: None,
            settings_window: None,
            pins: PinBoard::default(),
            last_region: None,
            pending_capture: None,
            border: None,
            last_history_click: None,
            remap_pending: false,
            restart_after_update: false,
            editor_hidden: false,
            running: true,
        };

        app.start_tray();
        app.apply_hotkeys();
        // 꺼져 있으면 건드리지 않는다 — 리눅스에서 사용자가 데스크톱에서
        // 직접 켜 둔 `ctrl:nocaps` 를 시작할 때마다 지우면 안 된다.
        if app.settings.caps_lock_as_ctrl {
            app.apply_caps_lock(true);
        }
        app.capture.watch_monitor_changes();
        autostart::refresh_if_stale();
        app.sync_autostart(loaded);
        editor_client::warn_if_missing();
        // 지난 업데이트가 남긴 `.old-update` 를 치운다. 지금은 이미 새것이
        // 돌고 있어 옛것을 잡고 있는 손이 없다.
        update::sweep_leftovers();
        app.schedule_auto_update(update::AUTO_FIRST_DELAY);

        if restarted {
            app.notifier.warn("quriCapture", "자동으로 다시 시작했습니다");
        }
        Ok(app)
    }

    /// 설정의 「로그인할 때 자동 실행」과 실제 등록을 맞춘다.
    ///
    /// 두 자리가 따로 논다. 설정 파일의 `autostart`는 **글자**고, 진짜로
    /// 로그인 때 뜨게 만드는 것은 `~/.config/autostart/quriCapture.desktop`이
    /// 있느냐다. 설정 창은 둘을 같이 바꾸므로 평소에는 어긋나지 않지만,
    /// 어긋나는 길이 둘 있다.
    ///
    /// * 첫 실행 — 기본값이 켬인데 `.desktop`은 아직 없다. 여기서 쓰지
    ///   않으면 "설치했는데 다음 로그인에 안 뜬다"가 된다. 트레이에
    ///   상주하는 프로그램이 안 떠 있으면 단축키도 아이콘도 없으므로,
    ///   쓰는 사람 눈에는 설치가 안 된 것으로 보인다.
    /// * 바깥에서 지웠을 때 — 예전 판의 `uninstall.sh`나 손으로 지운
    ///   경우다. 설정에는 켬으로 남아 설정 창의 체크만 슬그머니 풀린다.
    ///
    /// 그래서 **설정 파일을 임자로 본다.** 끄는 길은 설정 창 하나이고,
    /// 거기서 끄면 글자와 파일이 함께 꺼지므로 여기서 되살아나지 않는다.
    fn sync_autostart(&mut self, loaded: bool) {
        if self.settings.autostart != autostart::is_enabled() {
            if let Err(e) = autostart::set_enabled(self.settings.autostart) {
                qc_warn!("자동 실행을 맞추지 못했습니다: {e}");
                self.settings.autostart = autostart::is_enabled();
            }
        }
        // 첫 실행이면 설정 파일을 남긴다. 기본값이 그대로 파일이 되어야
        // 다음부터는 이 자리가 비교만 하고 지나간다.
        if !loaded {
            if let Err(e) = self.settings.save() {
                qc_warn!("첫 실행 설정을 저장하지 못했습니다: {e}");
            }
        }
    }

    fn start_tray(&mut self) {
        let model = self.tray_model();
        match Tray::new(&mut self.ui, &self.waker, model) {
            Some(t) => {
                // Windows 에서 알림은 트레이 풍선이다. 붙여 두지 않으면
                // 알림이 로그에만 남는다 (우분투에서는 아무 일도 없다).
                self.notifier.attach_tray(&t);
                self.tray = Some(t);
            }
            None => {
                // 트레이에 올리지 못했다. 그래도 단축키와 명령줄은 그대로
                // 동작한다 — 아이콘이 안 보이면 프로그램이 안 떴다고
                // 생각하기 쉬우므로 알려 둔다.
                self.notifier.warn(
                    "quriCapture",
                    "트레이 아이콘을 올리지 못했습니다. 단축키로는 그대로 쓸 수 있습니다.",
                );
            }
        }
    }

    /// 지금 상태로 메뉴와 도움말을 만든다. `menu.rs` 한 곳에만 적혀 있다.
    fn tray_model(&self) -> qc_ui::TrayModel {
        menu::model(&MenuState {
            settings: &self.settings,
            history_count: self.history.len(),
            pin_count: self.pins.len(),
            has_last_region: self.last_region.is_some(),
            editor_running: editor_client::is_running(),
            session_warning: self.capture.session_note(),
            update_ready: self.update_ready,
        })
    }

    fn refresh_tray(&mut self) {
        let model = self.tray_model();
        if let Some(t) = &mut self.tray {
            t.update(model);
        }
    }

    // -----------------------------------------------------------------------
    // 단축키
    // -----------------------------------------------------------------------

    fn hotkey_list(&self) -> Vec<(qc_ui::HotkeyId, qc_core::app::Hotkey)> {
        vec![
            (CaptureMode::Region.hotkey_id(), self.settings.hotkey_region),
            (CaptureMode::Monitor.hotkey_id(), self.settings.hotkey_monitor),
            (CaptureMode::Window.hotkey_id(), self.settings.hotkey_window),
            (CaptureMode::Repeat.hotkey_id(), self.settings.hotkey_repeat),
            (menu::HOTKEY_HANGUL, self.settings.hangul_hotkey()),
        ]
    }

    /// 단축키를 등록한다. 데스크톱이 쥐고 있는 조합은 설정에 따라 가져온다.
    fn apply_hotkeys(&mut self) {
        // 막힌 조합을 어떻게 뚫을지는 OS 마다 다르다. 우분투는 데스크톱
        // 설정을 정식으로 바꿔 가져오고(되돌릴 수 있다), Windows 는 저수준
        // 키보드 후크로 가로챈다. 설정의 스위치 하나가 둘 다를 켠다.
        #[cfg(unix)]
        if self.settings.grab_desktop_hotkeys {
            self.take_desktop_hotkeys();
        }
        self.hotkeys.set_intercept(self.settings.grab_desktop_hotkeys);

        let list = self.hotkey_list();
        let results = self.hotkeys.register(&list);

        let label = |id: qc_ui::HotkeyId| {
            if id == menu::HOTKEY_HANGUL {
                return "한/영 전환";
            }
            CaptureMode::from_hotkey_id(id).map(|m| m.label()).unwrap_or("")
        };
        let failed: Vec<String> = results
            .iter()
            .filter(|r| !r.ok)
            .map(|r| match &r.reason {
                Some(why) => format!("{} ({}) — {why}", r.hotkey.format(), label(r.id)),
                None => format!("{} ({})", r.hotkey.format(), label(r.id)),
            })
            .collect();
        if !failed.is_empty() {
            let body = format!(
                "{}\n설정에서 다른 조합으로 바꾸거나 '데스크톱이 쓰는 단축키도 가로채기'를 켜 보세요.",
                failed.join(", ")
            );
            self.notifier.warn("단축키를 등록하지 못했습니다", &body);
        }
    }

    /// Caps Lock → Ctrl 을 켜거나 끈다. 안 되면 알린다 — 칸을 켰는데 아무
    /// 일도 없으면 사용자가 원인을 알 길이 없다.
    fn apply_caps_lock(&mut self, on: bool) {
        let result = if on { self.caps.enable() } else { self.caps.disable() };
        if let Err(e) = result {
            qc_warn!("Caps Lock 설정을 바꾸지 못했습니다: {e}");
            self.notifier.warn("Caps Lock 을 바꾸지 못했습니다", &e);
        }
    }

    /// 데스크톱(GNOME)이 쥐고 있어 우리가 못 잡는 조합을 가져온다.
    ///
    /// 원래 값을 설정 파일에 적어 두고, 가로채기를 끄거나 프로그램을 지울
    /// 때 그대로 돌려준다. Windows 판의 키보드 후크와 같은 자리지만,
    /// 이쪽은 **되돌릴 수 있는 설정 변경**이라는 점이 다르다.
    #[cfg(unix)]
    fn take_desktop_hotkeys(&mut self) {
        let wanted: Vec<(&str, qc_core::app::Hotkey)> = self
            .settings
            .hotkeys()
            .iter()
            .map(|(name, hk)| (*name, *hk))
            .collect();
        let conflicts = desktop_keys::find_conflicts(&wanted);
        if conflicts.is_empty() {
            return;
        }
        let released = desktop_keys::release(&conflicts, &wanted);
        if released.is_empty() {
            return;
        }
        for r in released {
            if !self
                .settings
                .released_bindings
                .iter()
                .any(|e| e.schema == r.schema && e.key == r.key)
            {
                self.settings.released_bindings.push(r);
            }
        }
        if let Err(e) = self.settings.save() {
            qc_warn!("가져온 단축키 기록을 저장하지 못했습니다: {e} — 되돌리지 못할 수 있습니다");
        }
    }

    // -----------------------------------------------------------------------
    // 캡처
    // -----------------------------------------------------------------------

    fn capture_options(&self) -> CaptureOptions {
        CaptureOptions { include_cursor: self.settings.include_cursor, force_backend: None }
    }

    /// 우리 창들. 캡처하거나 창을 집을 때 빼야 한다.
    ///
    /// 창 층이 스스로 만든 것(클립보드 소유권 창 같은)까지 함께 넣는다 —
    /// 보이지 않지만 창 목록에는 올라가므로, 빼지 않으면 "창 하나 고르기"
    /// 에서 후보로 잡힌다.
    fn own_windows(&self) -> Vec<WindowHandle> {
        let mut v: Vec<WindowHandle> =
            self.ui.internal_windows().into_iter().map(WindowHandle).collect();
        if let Some(h) = &self.history_window {
            v.push(WindowHandle(h.window().0));
        }
        if let Some(s) = &self.settings_window {
            v.push(WindowHandle(s.window().0));
        }
        v
    }

    pub fn start_capture(&mut self, mode: CaptureMode) {
        // 「활성 모니터」는 **숨기기 전에** 어느 모니터인지부터 정한다.
        // 우리 창이나 편집 창을 내리는 순간 활성 창이 다른 것으로 넘어가고,
        // 그러면 그 창이 있던 화면이 아니라 엉뚱한 화면을 찍는다.
        let active_monitor = match mode {
            CaptureMode::ActiveMonitor => self.active_monitor(),
            _ => None,
        };

        // 우리 창이 캡처에 끼어들면 곤란하다. 잠깐 숨긴다.
        let hidden = self.hide_own_windows(mode);

        let result = match mode {
            CaptureMode::Region => self.capture_region_interactive(),
            CaptureMode::Monitor => self
                .capture
                .capture_monitor_at_pointer(self.capture_options())
                .map(|r| Some((r.image, r.rect, format!("모니터 전체 {}×{}", r.rect.width(), r.rect.height())))),
            // 어느 모니터인지 못 알아냈으면 커서가 있는 쪽으로 간다 —
            // 활성 창이 없는 상태(바탕화면만 떠 있는 때)가 그렇다.
            CaptureMode::ActiveMonitor => match active_monitor {
                Some(i) => self
                    .capture
                    .capture_monitor(i, self.capture_options())
                    .map(|r| Some((r.image, r.rect, format!("활성 모니터 {}×{}", r.rect.width(), r.rect.height())))),
                None => self
                    .capture
                    .capture_monitor_at_pointer(self.capture_options())
                    .map(|r| Some((r.image, r.rect, format!("모니터 전체 {}×{}", r.rect.width(), r.rect.height())))),
            },
            CaptureMode::Window => self.capture_active_window(),
            CaptureMode::Repeat => match self.last_region {
                Some(rect) => self
                    .capture
                    .capture_region(rect, self.capture_options())
                    .map(|r| Some((r.image, r.rect, format!("직전 영역 {}×{}", r.rect.width(), r.rect.height())))),
                None => {
                    qc_info!("직전에 캡처한 영역이 없어 영역 선택으로 갑니다");
                    self.capture_region_interactive()
                }
            },
        };

        self.restore_own_windows(hidden);

        match result {
            Ok(Some((image, rect, label))) => {
                if matches!(mode, CaptureMode::Region | CaptureMode::Repeat) {
                    self.last_region = Some(rect);
                }
                self.deliver(image, rect, label);
            }
            Ok(None) => qc_debug!("캡처 취소"),
            Err(e) => {
                qc_error!("캡처 실패: {e}");
                self.notifier.error("캡처하지 못했습니다", &e);
            }
        }
        self.refresh_tray();
    }

    /// 오버레이를 띄워 사용자가 영역이나 창을 고르게 한다.
    fn capture_region_interactive(&mut self) -> Result<Option<(CpuImage, Rect, String)>, String> {
        // [1] 화면 전체를 먼저 얼린다.
        let screen = self.ui.screen_rect();
        let frozen = self.capture.capture_region(screen, CaptureOptions {
            include_cursor: false, // 오버레이에는 커서를 넣지 않는다 — 돋보기가 가린다
            force_backend: None,
        })?;

        // [2][3] 그 위에서 고른다.
        let own = self.own_windows();
        let choice = Overlay::run(
            &mut self.ui,
            &self.capture,
            self.fonts.clone(),
            frozen.image.clone(),
            screen,
            self.settings.show_magnifier,
            &own,
        );

        match choice {
            OverlayResult::Cancelled => Ok(None),

            // [4] 얼린 그림에서 그대로 오려 낸다. 고르는 동안 화면이 바뀌어도
            // 결과가 눈으로 본 것과 어긋나지 않는다.
            OverlayResult::Region(rect) => {
                let local = rect.offset(-screen.left, -screen.top);
                let mut image = frozen.image.crop(local);
                if image.width == 0 {
                    return Err("고른 영역이 비어 있습니다".into());
                }
                if self.settings.include_cursor {
                    self.capture.composite_cursor(&mut image, (rect.left, rect.top));
                }
                let label = format!("영역 {}×{}", image.width, image.height);
                Ok(Some((image, rect, label)))
            }

            // 창을 집었으면 **다시 찍는다.** 합성 관리자가 있으면 가려진
            // 부분까지 온전히 나오기 때문이다 — 얼린 그림에서 오려 내면
            // 위에 덮인 창이 같이 들어간다.
            OverlayResult::Window(win) => {
                let title = self.capture.window_title(win);
                match self.capture.capture_window(win, self.capture_options()) {
                    Ok(r) => {
                        let label = if title.is_empty() {
                            format!("창 {}×{}", r.image.width, r.image.height)
                        } else {
                            format!("창 · {title}")
                        };
                        if let Some(c) = &r.caveat {
                            qc_info!("{c}");
                        }
                        Ok(Some((r.image, r.rect, label)))
                    }
                    Err(e) => {
                        // 창을 다시 못 찍었으면 얼린 그림에서라도 오려 낸다.
                        qc_warn!("창을 다시 찍지 못해 얼린 화면에서 오려 냅니다: {e}");
                        let rect =
                            self.capture.describe_window(win).map(|w| w.rect).unwrap_or(screen);
                        let image = frozen.image.crop(rect.offset(-screen.left, -screen.top));
                        Ok(Some((image, rect, format!("창 {}×{}", rect.width(), rect.height()))))
                    }
                }
            }
        }
    }

    /// 활성 창이 올라가 있는 모니터. 활성 창이 없으면 `None`.
    ///
    /// 창의 **복판**으로 가린다. 모서리로 가리면 화면 경계에 걸쳐 놓은 창이
    /// 눈으로 보는 것과 다른 쪽으로 떨어진다.
    fn active_monitor(&self) -> Option<usize> {
        let own = self.own_windows();
        let r = self.capture.active_or_pointer_window(&own)?.rect;
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        qc_capture::monitor_at(self.capture.monitors(), cx, cy).map(|m| m.index)
    }

    fn capture_active_window(&mut self) -> Result<Option<(CpuImage, Rect, String)>, String> {
        let own = self.own_windows();
        let Some(info) = self.capture.active_or_pointer_window(&own) else {
            return Err("활성 창을 찾지 못했습니다".into());
        };
        let r = self.capture.capture_window(info.window, self.capture_options())?;
        if let Some(c) = &r.caveat {
            qc_info!("{c}");
        }
        let label = if info.title.is_empty() {
            format!("창 {}×{}", r.image.width, r.image.height)
        } else {
            format!("창 · {}", info.title)
        };
        Ok(Some((r.image, r.rect, label)))
    }

    /// 캡처 결과를 갈 곳으로 보낸다.
    ///
    /// Windows 판과 같은 규칙을 지킨다.
    ///
    /// - **편집 창을 열어도 파일 저장은 그대로 한다.** 손대기 전 원본이 늘
    ///   남는다.
    /// - **클립보드도 체크한 대로 넣는다.** 전에는 편집 창이 열리면
    ///   건너뛰었다. "주석 없는 원본이 클립보드에 들어가면 곤란하다" 는
    ///   생각이었는데, 그 결과 설정 창에 체크가 둘 다 켜져 있는데도
    ///   클립보드에 아무것도 안 들어갔다. **켜 둔 것이 조용히 안 되는 쪽이
    ///   더 나쁘다.**
    ///
    ///   원래 걱정도 실제로는 문제가 아니다. 캡처하면 원본이 들어가고,
    ///   주석을 단 뒤 편집 창에서 `Ctrl+C` 를 누르면 그것이 덮어쓴다.
    ///   원본이 먼저 들어가 있는 것은 체크를 켠 사람이 바란 일이다.
    /// - **히스토리에는 찍은 그대로**가 남는다.
    fn deliver(&mut self, image: CpuImage, rect: Rect, label: String) {
        // **검은 그림은 말해 준다.** 캡처 층이 백엔드를 차례로 내려가며
        // 다 해 본 끝이라 여기서 더 할 일은 없지만, 아무 말 없이 새까만
        // 파일을 쥐어 주면 받는 사람은 프로그램이 고장 난 줄 안다.
        // 보호된 화면(DRM)·꺼진 모니터·잠금 화면이 그렇게 나온다.
        if image.is_blank() {
            qc_warn!("내보내는 그림이 전부 검습니다 ({label})");
            // Wayland 라면 짐작할 일이 아니라 **아는 일**이다. 그때까지
            // DRM 과 꺼진 모니터를 대고 있었더니 엉뚱한 데를 찾게 했다.
            self.notifier.warn(
                "캡처가 검게 나왔습니다",
                self.capture
                    .session_note()
                    .unwrap_or("보호된 화면(DRM)이거나 모니터가 꺼져 있을 수 있습니다"),
            );
        }

        let mut to_editor = false;
        if self.settings.open_editor {
            match editor_client::open_image(&image, &label, self.settings.stroke_smoothing, self.settings.editor_on_top) {
                Ok(()) => to_editor = true,
                Err(e) => {
                    qc_warn!("편집 창에 넘기지 못해 평소 경로로 갑니다: {e}");
                    self.notifier.warn("편집 창을 열지 못했습니다", &e);
                }
            }
        }

        // 파일 저장 — 경로는 지금 정하고 쓰기는 워커가 한다.
        let mut saved_path: Option<PathBuf> = None;
        if self.settings.save_to_file {
            match file_namer::build_capture_path(
                &self.settings.save_dir(),
                &self.settings.filename_template,
                self.settings.format,
                image.width,
                image.height,
            ) {
                Ok(path) => {
                    self.saves.push(
                        image.clone(),
                        path.clone(),
                        self.settings.format,
                        self.settings.jpeg_quality as u8,
                        label.clone(),
                    );
                    saved_path = Some(path);
                }
                Err(e) => {
                    qc_error!("저장 경로를 만들지 못했습니다: {e}");
                    self.notifier.error("저장하지 못했습니다", &e);
                }
            }
        }

        // 클립보드 — 켜 둔 대로. 편집 창을 열었는지는 보지 않는다
        // (머리말 참고).
        if self.settings.copy_to_clipboard {
            let uri = saved_path.as_ref().map(|p| format!("file://{}", p.display()));
            if let Err(e) = self.ui.set_clipboard_image(image.clone(), uri) {
                qc_warn!("클립보드에 넣지 못했습니다: {e}");
            }
        }

        // 핀
        if self.settings.pin_capture {
            let at = self.ui.pointer_position();
            if let Err(e) = self.pins.add(&mut self.ui, image.clone(), at) {
                qc_warn!("핀을 띄우지 못했습니다: {e}");
            }
        }

        // 캡처한 자리에 잠깐 테두리
        if self.settings.show_capture_border {
            self.flash_border(rect);
        }

        self.history.push(&image, label.clone(), saved_path.clone());
        if let Some(hw) = &mut self.history_window {
            hw.rebuild(&self.history);
            hw.redraw(&mut self.ui, &self.history, &self.fonts);
        }

        // 알림 — 저장이 끝나면 저장 쪽에서 한 번 더 알리므로, 여기서는
        // 파일로 저장하지 않는 경우에만 알린다. 두 번 뜨면 성가시다.
        if self.settings.may_notify_capture() && saved_path.is_none() {
            // 둘 다 했으면 둘 다 말한다. 하나만 말하면 "클립보드는 안
            // 된 건가" 하고 다시 확인하게 된다.
            let mut did: Vec<&str> = Vec::new();
            if to_editor {
                did.push("편집 창");
            }
            if self.settings.copy_to_clipboard {
                did.push("클립보드");
            }
            let where_to = match did.len() {
                0 => "캡처했습니다".to_string(),
                _ => format!("{} 로 보냈습니다", did.join(" · ")),
            };
            self.notifier.info("quriCapture", &format!("{label} — {where_to}"));
        }
        qc_info!("캡처 {label} ({}×{})", image.width, image.height);
    }

    /// 캡처한 자리에 얇은 테두리를 잠깐 띄운다. "여기를 찍었다"를 눈으로
    /// 확인하는 용도다.
    ///
    /// 창 하나에 구멍을 내는 대신 **가는 창 네 개**를 놓는다. 구멍을 내려면
    /// XShape가 필요하고, 가운데를 덮는 창을 쓰면 찍은 내용이 가려진다.
    /// 캡처한 자리에 테두리를 잠깐 보여 준다.
    ///
    /// 창 네 개로 변을 하나씩 그린다. 가운데가 뚫린 창 하나로 만들 수도
    /// 있지만 그러려면 모양 확장(X11 SHAPE)이나 레이어드 창(Windows)이
    /// 필요하고, 그 둘은 하는 말이 전혀 다르다. 얇은 창 네 개는 어느
    /// 쪽에서도 그냥 된다.
    fn flash_border(&mut self, rect: Rect) {
        use qc_ui::{WindowKind, WindowOptions};
        self.clear_border();

        let t = 2;
        let sides = [
            Rect::from_xywh(rect.left, rect.top, rect.width(), t),
            Rect::from_xywh(rect.left, rect.bottom - t, rect.width(), t),
            Rect::from_xywh(rect.left, rect.top, t, rect.height()),
            Rect::from_xywh(rect.right - t, rect.top, t, rect.height()),
        ];
        let mut windows = Vec::new();
        for side in sides {
            if side.is_empty() {
                continue;
            }
            let Ok(w) = self.ui.create_window(WindowOptions::new(
                WindowKind::Overlay,
                side,
                "quriCapture 테두리",
            )) else {
                continue;
            };
            let id = w.id();
            // 띄운 다음에 칠한다. X11 에서는 창이 올라가기 전에 그리면
            // 그 그림이 버려진다.
            self.ui.show(id);
            if let Some(surface) = self.ui.surface(id) {
                surface.pixmap().fill(qc_core::render::theme::rgba(0x4D, 0x9A, 0xFF, 0xFF));
                surface.present_all();
            }
            windows.push(id);
        }
        self.ui.flush();
        self.border = Some((Instant::now() + Duration::from_millis(BORDER_FLASH_MS), windows));
    }

    fn clear_border(&mut self) {
        if let Some((_, windows)) = self.border.take() {
            for w in windows {
                self.ui.destroy_window(w);
            }
        }
    }

    /// 캡처 직전에 우리 창을 숨긴다. 숨긴 것을 돌려준다.
    /// 캡처 전에 **우리 창을 전부 치운다.** 편집·히스토리·설정 셋이다.
    ///
    /// 「뒤로 보내기」가 아니라 숨기는 이유: 뒤로 보내도 그 자리에 다른 창이
    /// 없으면 그대로 화면에 남아 찍힌다. 찍으려는 것을 가리지 않는다는
    /// 보장은 숨기는 쪽에만 있다.
    ///
    /// 편집 창은 다른 프로세스라 전문을 보낸다. **먼저 보내고** 우리 창을
    /// 숨긴다 — 저쪽이 메시지를 받아 처리하는 동안 이쪽 일을 겹쳐 두면
    /// 기다리는 시간이 한 번으로 줄어든다.
    fn hide_own_windows(&mut self, mode: CaptureMode) -> Vec<qc_ui::WindowId> {
        // 「활성 창」만은 편집 창을 그대로 둔다. 숨기면 그 순간 활성 창이
        // 다른 것으로 넘어가서, 편집 창을 찍으려고 누른 단축키가 **엉뚱한
        // 창을 찍는다.** 이 모드는 오버레이도 없어서 편집 창이 위에 떠
        // 있어도 가리는 것이 없다.
        let editor_was_up =
            !matches!(mode, CaptureMode::Window) && editor_client::is_running();
        if editor_was_up {
            editor_client::set_visible(false);
        }

        let mut hidden = Vec::new();
        for w in [
            self.history_window.as_ref().map(|h| h.window()),
            self.settings_window.as_ref().map(|s| s.window()),
        ]
        .into_iter()
        .flatten()
        {
            self.ui.hide(w);
            hidden.push(w);
        }
        if !hidden.is_empty() || editor_was_up {
            // 창 관리자가 실제로 치울 때까지 한 박자 기다린다. 바로 찍으면
            // 아직 화면에 남아 있다.
            //
            // 편집 창이 끼면 조금 더 준다. 저쪽은 전문을 받아 자기 루프에서
            // 처리한 뒤에야 창이 내려가므로, 한 프로세스 안에서 `hide` 를
            // 부르는 것보다 한 박자가 더 든다.
            self.ui.flush();
            let wait = if editor_was_up { 130 } else { 60 };
            std::thread::sleep(Duration::from_millis(wait));
        }
        self.editor_hidden = editor_was_up;
        hidden
    }

    fn restore_own_windows(&mut self, hidden: Vec<qc_ui::WindowId>) {
        for w in hidden {
            self.ui.show(w);
        }
        if std::mem::take(&mut self.editor_hidden) {
            editor_client::set_visible(true);
        }
    }
}

// ---------------------------------------------------------------------------
// 메인 루프와 요청 처리
// ---------------------------------------------------------------------------

impl App {
    /// `should_stop`이 참이 되면 평소 종료 경로로 접는다. 신호(SIGTERM 등)를
    /// 메인 루프 바깥에서 전하는 길이다.
    pub fn run_until(&mut self, should_stop: impl Fn() -> bool) {
        qc_info!("quriCapture {} 시작", qc_core::APP_VERSION);
        // 떠 있을 자리가 아니면 **뜨자마자** 말한다. Xwayland 가 창도
        // 트레이도 단축키도 받아 주기 때문에, 말하지 않으면 사람은 첫
        // 캡처가 새까맣게 나올 때까지 아무것도 모른다. 트레이 메뉴 맨
        // 위에도 같은 문장이 붙는다 (`menu::model`).
        if let Some(w) = self.capture.session_note() {
            qc_warn!("{w}");
        }
        self.ui.flush();

        while self.running {
            if should_stop() {
                qc_info!("종료 신호를 받았습니다");
                break;
            }
            // 1. X11 이벤트를 먼저 전부 비운다. 버퍼에 남겨 둔 채 poll로
            //    들어가면 이미 와 있는 이벤트 때문에 깨어나지 않는다.
            while let Some(event) = self.ui.poll_event() {
                self.on_ui_event(event);
            }
            if !self.running {
                break;
            }

            // 2. 다른 스레드·OS 메시지에서 온 것들
            self.drain_tray();
            self.drain_hotkeys();
            self.drain_ipc();
            self.drain_save_results();

            // 3. 시간이 된 일
            if self.remap_pending {
                self.remap_pending = false;
                self.ime.keyboard_changed();
                let list = self.hotkey_list();
                self.hotkeys.remap(&list);
            }
            self.run_timers();

            // 업데이트 확인·내려받기가 다른 실마리에서 값을 바꿨으면
            // 설정 창을 다시 그린다. 깨우는 것만으로는 화면이 바뀌지 않는다.
            // 「최신 버전으로 업데이트」가 끝났으면 여기서 그것을 받는다.
            let mut apply_update = false;
            if let Some(sw) = &mut self.settings_window {
                apply_update =
                    matches!(sw.tick(&mut self.ui, &self.fonts), SettingsAction::Restart);
            }
            if apply_update {
                qc_info!("업데이트를 적용하려고 다시 시작합니다");
                self.close_settings_window();
                self.restart_after_update = true;
                self.running = false;
                break;
            }

            // 4. 기다린다
            //
            // 여기서 한 번 더 본다. 위에서 처리한 일(트레이의 [종료],
            // `--quit` 전문)이 `running`을 내렸는데 그대로 poll로 들어가면,
            // 다음에 무슨 일이 생길 때까지 — 아무 일도 없으면 영영 —
            // 잠든 채로 남는다.
            if !self.running {
                break;
            }
            self.ui.flush();
            let timeout = self.next_timeout();
            self.ui.wait(&self.waker, timeout);
            self.waker.drain();
        }

        self.shutdown();
    }

    /// 업데이트를 갈아 끼웠으니 **새 실행 파일로 다시 떠야 하나.**
    ///
    /// 여기서 직접 띄우지 않는 이유가 있다. 단일 인스턴스 자물쇠(Windows 는
    /// 이름 있는 뮤텍스, 유닉스는 `flock`)를 쥔 것은 `main` 이고, 이 프로세스가
    /// 그것을 놓기 전에 새것을 띄우면 **새것이 "이미 떠 있다" 며 곧바로
    /// 접힌다.** 실제로 그렇게 됐었다 — 로그에는 "새 버전으로 다시
    /// 시작했습니다" 가 찍히는데 트레이에는 아무것도 없었다.
    ///
    /// 그래서 띄우는 일은 자물쇠를 놓을 수 있는 `main` 에 맡기고, 여기서는
    /// 그래야 한다고만 알린다.
    pub fn wants_restart(&self) -> bool {
        self.restart_after_update
    }

    /// 다음에 깨어나야 할 때까지의 시간. 기다릴 일이 없으면 `None`.
    fn next_timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        [
            self.pending_capture.map(|(at, _)| at),
            self.border.as_ref().map(|(at, _)| *at),
            // 유휴 반납도 깨어나야 일어난다. 마지막 캡처 뒤 한 번만
            // 깨면 되므로 주기적으로 도는 타이머를 따로 두지 않는다.
            self.capture.idle_release_at(IDLE_RELEASE),
            // 트레이 한 번 클릭이 확정될 시각.
            self.tray.as_ref().and_then(|t| t.deadline()),
            // 다음 자동 업데이트 확인.
            self.auto_update_at,
        ]
        .into_iter()
        .flatten()
        .map(|at| at.saturating_duration_since(now))
        .min()
    }

    fn run_timers(&mut self) {
        let now = Instant::now();
        if let Some((at, mode)) = self.pending_capture {
            if now >= at {
                self.pending_capture = None;
                self.start_capture(mode);
            }
        }
        if let Some((at, _)) = &self.border {
            if now >= *at {
                self.clear_border();
            }
        }
        self.capture.release_idle_resources(IDLE_RELEASE);

        if let Some(at) = self.auto_update_at {
            if now >= at {
                self.run_auto_update();
            }
        }
        self.collect_auto_update();

        // 두 번째 클릭을 기다리던 시간이 지났으면 한 번 클릭으로 친다.
        // `Tray::poll` 이 그 판정을 들고 있으므로 한 번 더 비워 준다.
        self.drain_tray();
    }

    /// 다음 자동 확인을 잡아 둔다. 꺼져 있으면 잡지 않는다.
    fn schedule_auto_update(&mut self, after: Duration) {
        self.auto_update_at =
            self.settings.auto_update.then(|| Instant::now() + after);
    }

    /// 자동 확인을 한 번 돌린다.
    ///
    /// 캡처를 고르는 중이거나 이미 갈아 끼워 둔 것이 있으면 건너뛰고 다음
    /// 차례로 미룬다. 받는 동안 디스크와 망을 쓰는데, 영역을 끌고 있는
    /// 사람에게는 그것이 **끊김으로 보인다.**
    fn run_auto_update(&mut self) {
        self.schedule_auto_update(update::AUTO_INTERVAL);
        if self.update_ready.is_some() || self.pending_capture.is_some() || self.updater.busy() {
            return;
        }
        self.updater.auto();
    }

    /// 자동 업데이트가 끝났으면 그 사실을 거두고, **그 판으로 바꿔 뜬다.**
    ///
    /// 바로 뜨지 않고 [`App::idle_enough_to_restart`] 를 기다린다. 다시
    /// 뜨는 것은 지금 프로세스가 사라지는 일이라, 손이 가 있는 창이 하나라도
    /// 있으면 그것이 함께 사라진다.
    fn collect_auto_update(&mut self) {
        if self.update_ready.is_none() {
            let update::Phase::Done(v) = self.updater.phase() else { return };
            qc_info!("{v} 을 받아 두었습니다 — 손이 비는 대로 그 판으로 바꿔 뜹니다");
            self.update_ready = Some(v);
            self.auto_update_at = None;
            self.refresh_tray();
        }
        self.apply_update_if_idle();
    }

    /// 지금 다시 떠도 아무것도 잃지 않는가.
    ///
    /// 다시 뜨면 이 프로세스가 쥔 창이 전부 닫힌다. 핀은 **화면에 붙여 둔
    /// 그림**이고 히스토리·설정 창은 보고 있는 중이며, 지연 캡처는 아직
    /// 찍지 않은 약속이다. 편집 창은 다른 프로세스라 살아남지만, 그쪽에
    /// 손이 가 있다는 것은 지금이 그때가 아니라는 뜻이다.
    ///
    /// 조건이 영영 안 맞아도 잃는 것은 없다 — 새 실행 파일은 이미 자리에
    /// 있어서 다음에 뜰 때 그대로 돈다. 트레이 맨 위의 항목은 **지금**
    /// 바꾸고 싶은 사람을 위한 것이다.
    fn idle_enough_to_restart(&self) -> bool {
        can_restart_now(InHand {
            pins: self.pins.len(),
            settings_open: self.settings_window.is_some(),
            history_open: self.history_window.is_some(),
            capture_pending: self.pending_capture.is_some() || self.border.is_some(),
            editor_running: editor_client::is_running(),
        })
    }

    fn apply_update_if_idle(&mut self) {
        let Some(v) = self.update_ready else { return };
        if !self.idle_enough_to_restart() {
            return;
        }
        qc_info!("{v} 으로 바꿔 다시 뜹니다");
        self.restart_after_update = true;
        self.running = false;
    }

    /// 우리가 그리는 트레이 메뉴.
    ///
    /// 메뉴를 **우리가 그려야 하는 길**일 때만 불린다(XEmbed · Windows).
    /// 데스크톱이 그려 주는 길에서는 `TrayEvent::ContextMenu` 가 아예 오지
    /// 않는다. 목록은 트레이에 넘긴 것과 같은 것을 쓴다 — `menu.rs` 한 곳.
    ///
    /// `at` 은 **그 오른쪽 클릭이 들고 온** 자리다. 여기서 포인터를 다시
    /// 물어보면 안 된다 (`TrayEvent::ContextMenu`).
    fn show_tray_menu(&mut self, at: (i32, i32)) {
        let model = self.tray_model();
        let (items, ids) = menu::popup_items(&model);
        let fonts = self.fonts.clone();
        // 하위 메뉴가 있으므로 "몇 번째"가 아니라 "어느 자리"로 돌아온다.
        let picked = crate::popup::run_path(&mut self.ui, &fonts, &items, at);
        let Some(path) = picked else { return };
        let Some(id) = menu::id_for_path(&ids, &path) else { return };
        if let Some(cmd) = menu::command_for(id, true) {
            self.on_tray_command(cmd);
        }
    }

    // --- 창 층에서 올라온 일 ---

    fn on_ui_event(&mut self, event: Event) {
        match event {
            // 전역 단축키. 창에 매이지 않은 키는 창 층이 루트 창 이름으로
            // 올려 준다 — 우리 창 중 어느 것도 아니면 그쪽이다.
            Event::KeyDown { window, .. } if !self.owns_window(window) => {
                if let Some(id) = self.hotkeys.handle_event(&event) {
                    self.on_hotkey(id);
                }
                return;
            }

            // 키보드 배열이 바뀌면 키 번호가 달라진다. 다시 잡아야 한다.
            //
            // 다만 한 번 바뀔 때 알림이 여러 번 온다(배열과 수식 매핑이
            // 따로 온다). 올 때마다 다시 잡으면 네 개를 풀었다 거는 일이
            // 연달아 일어나고, **그 틈에 누른 단축키는 사라진다.** 깃발만
            // 올리고 루프 끝에서 한 번만 다시 잡는다.
            Event::KeyboardChanged => {
                self.remap_pending = true;
                return;
            }

            Event::ScreenChanged => {
                self.capture.refresh_monitors();
                qc_info!("모니터 구성이 바뀌었습니다 ({}대)", self.capture.monitors().len());
                return;
            }

            _ => {}
        }

        let window = event.window();

        // 트레이 아이콘 (우리 창으로 꽂았을 때만 우리 것이다)
        if let Some(mut tray) = self.tray.take() {
            let ev = tray.handle_event(&mut self.ui, &event);
            let ours = tray.owns_window(window);
            self.tray = Some(tray);
            if let Some(ev) = ev {
                self.on_tray_event(ev);
                return;
            }
            if ours {
                return;
            }
        }

        // 핀
        if self.pins.owns(window) {
            let action = self.pins.handle_event(&mut self.ui, &event, &self.fonts);
            match action {
                PinAction::Copy(image) => {
                    if let Err(e) = self.ui.set_clipboard_image(image, None) {
                        self.notifier.warn("복사하지 못했습니다", &e);
                    } else {
                        self.notifier.info("quriCapture", "핀을 클립보드에 넣었습니다");
                    }
                }
                PinAction::Save(image) => self.save_as(&image),
                PinAction::Closed => self.refresh_tray(),
                PinAction::None => {}
            }
            return;
        }

        // 히스토리 창
        if self.history_window.as_ref().map(|h| h.window()) == Some(window) {
            self.on_history_event(event);
            return;
        }

        // 설정 창
        if self.settings_window.as_ref().map(|s| s.window()) == Some(window) {
            self.on_settings_event(event);
        }
    }

    /// 그 창이 우리 것인지. 전역 단축키를 가려내는 데 쓴다.
    fn owns_window(&self, window: qc_ui::WindowId) -> bool {
        self.pins.owns(window)
            || self.history_window.as_ref().is_some_and(|h| h.window() == window)
            || self.settings_window.as_ref().is_some_and(|s| s.window() == window)
    }

    fn on_history_event(&mut self, event: Event) {
        // 더블클릭은 창 층이 알려 주지 않는다. 같은 버튼이 짧은 사이에 두 번
        // 눌렸는지 여기서 센다.
        let mut activate = false;
        if let Event::MouseDown { button: qc_ui::MouseButton::Left, .. } = &event {
            let now = Instant::now();
            if self
                .last_history_click
                .is_some_and(|t| now.duration_since(t).as_millis() < DOUBLE_CLICK_MS as u128)
            {
                activate = true;
            }
            self.last_history_click = Some(now);
        }

        let mut hw = match self.history_window.take() {
            Some(hw) => hw,
            None => return,
        };
        let mut action = hw.handle_event(&mut self.ui, &event, &self.history, &self.fonts);
        if activate {
            action = hw.activate_selected(&self.history);
        }
        self.history_window = Some(hw);
        self.apply_history_action(action);
    }

    fn apply_history_action(&mut self, action: HistoryAction) {
        let id = match &action {
            HistoryAction::Open(id)
            | HistoryAction::Copy(id)
            | HistoryAction::SaveAs(id)
            | HistoryAction::Pin(id)
            | HistoryAction::Reveal(id)
            | HistoryAction::Remove(id) => Some(*id),
            _ => None,
        };

        match action {
            HistoryAction::Closed => {
                self.close_history_window();
            }
            HistoryAction::Remove(_) => {
                if let Some(id) = id {
                    self.history.remove(id);
                }
                if let Some(hw) = &mut self.history_window {
                    hw.rebuild(&self.history);
                    hw.redraw(&mut self.ui, &self.history, &self.fonts);
                }
                self.refresh_tray();
            }
            HistoryAction::Reveal(_) => {
                if let Some(e) = id.and_then(|i| self.history.get(i)) {
                    crate::history::reveal_in_file_manager(&e.path);
                }
            }
            HistoryAction::Open(_) | HistoryAction::Copy(_) | HistoryAction::SaveAs(_) | HistoryAction::Pin(_) => {
                let Some(entry) = id.and_then(|i| self.history.get(i)) else { return };
                let label = entry.label.clone();
                let Some(image) = entry.load_full() else {
                    self.notifier.warn("원본을 찾지 못했습니다", "파일이 지워졌거나 옮겨졌습니다");
                    return;
                };
                match action {
                    HistoryAction::Open(_) => {
                        match editor_client::open_image(&image, &label, self.settings.stroke_smoothing, self.settings.editor_on_top) {
                            Ok(()) => {}
                            Err(e) => self.notifier.warn("편집 창을 열지 못했습니다", &e),
                        }
                    }
                    HistoryAction::Copy(_) => {
                        if let Err(e) = self.ui.set_clipboard_image(image, None) {
                            self.notifier.warn("복사하지 못했습니다", &e);
                        } else {
                            self.notifier.info("quriCapture", "클립보드에 넣었습니다");
                        }
                    }
                    HistoryAction::SaveAs(_) => self.save_as(&image),
                    HistoryAction::Pin(_) => {
                        let at = self.ui.pointer_position();
                        // 이 핀은 히스토리 창에서 띄운 것이다. 닫힐 때
                        // 히스토리를 다시 앞으로 올려 달라고 적어 둔다.
                        let back = self.history_window.as_ref().map(|w| w.window());
                        if let Err(e) = self.pins.add_from(&mut self.ui, image, at, back) {
                            self.notifier.warn("핀을 띄우지 못했습니다", &e);
                        }
                        self.refresh_tray();
                    }
                    _ => {}
                }
            }
            HistoryAction::None => {}
        }
    }

    fn on_settings_event(&mut self, event: Event) {
        let Some(sw) = &mut self.settings_window else { return };
        match sw.handle_event(&mut self.ui, &event, &self.fonts) {
            SettingsAction::Apply(new_settings) => {
                self.close_settings_window();
                self.apply_settings(*new_settings);
            }
            SettingsAction::Closed => {
                if sw.was_modified() {
                    qc_info!("설정 창을 취소로 닫았습니다 — 바꾼 값은 버립니다");
                }
                self.close_settings_window();
            }
            SettingsAction::Restart => {
                // 새 실행 파일은 이미 자리에 있다. 지금 프로세스를 끝내고
                // 그것을 띄운다 — 순서가 거꾸로면 단일 인스턴스 검사에
                // 걸려 새것이 곧바로 접힌다.
                qc_info!("업데이트를 적용하려고 다시 시작합니다");
                self.close_settings_window();
                self.restart_after_update = true;
                self.running = false;
            }
            SettingsAction::None => {}
        }
    }

    fn apply_settings(&mut self, new_settings: Settings) {
        let hotkeys_changed = new_settings.hotkey_region != self.settings.hotkey_region
            || new_settings.hotkey_monitor != self.settings.hotkey_monitor
            || new_settings.hotkey_window != self.settings.hotkey_window
            || new_settings.hotkey_repeat != self.settings.hotkey_repeat
            || new_settings.hangul_hotkey() != self.settings.hangul_hotkey()
            || new_settings.grab_desktop_hotkeys != self.settings.grab_desktop_hotkeys;

        let auto_update_changed = new_settings.auto_update != self.settings.auto_update;
        let on_top_changed = new_settings.editor_on_top != self.settings.editor_on_top;
        let caps_changed = new_settings.caps_lock_as_ctrl != self.settings.caps_lock_as_ctrl;

        self.settings = new_settings;
        self.notifier.set_muted(self.settings.mute_notifications);
        // 켠 사람은 **지금** 확인되기를 바란다. 여섯 시간 뒤가 아니라.
        if auto_update_changed && self.update_ready.is_none() {
            self.schedule_auto_update(Duration::from_secs(3));
        }

        if let Err(e) = self.settings.save() {
            qc_error!("설정을 저장하지 못했습니다: {e}");
            self.notifier.error("설정을 저장하지 못했습니다", &e);
        }
        if hotkeys_changed {
            self.apply_hotkeys();
        }
        if caps_changed {
            self.apply_caps_lock(self.settings.caps_lock_as_ctrl);
        }
        // 떠 있는 편집 창은 다음 캡처까지 기다리지 않고 바로 바꾼다.
        if on_top_changed {
            editor_client::set_on_top(self.settings.editor_on_top);
        }
        self.refresh_tray();
        qc_info!("설정을 적용했습니다");
    }

    /// "다른 이름으로 저장". 대화상자가 없으면 저장 폴더에 바로 넣는다.
    fn save_as(&mut self, image: &CpuImage) {
        let suggested = file_namer::build_capture_path(
            &self.settings.save_dir(),
            &self.settings.filename_template,
            self.settings.format,
            image.width,
            image.height,
        );
        let Ok(suggested) = suggested else {
            self.notifier.error("저장하지 못했습니다", "저장 폴더를 만들지 못했습니다");
            return;
        };

        let path = if dialogs::available() {
            let pattern = format!("*.{}", self.settings.format.extension());
            match dialogs::save_file("다른 이름으로 저장", &suggested, self.settings.format.label(), &pattern) {
                Some(p) => file_namer::normalize_save_path(&p, self.settings.format),
                None => return, // 사용자가 취소
            }
        } else {
            suggested
        };

        let format = file_namer::format_from_path(&path).unwrap_or(self.settings.format);
        self.saves.push(
            image.clone(),
            path,
            format,
            self.settings.jpeg_quality as u8,
            "다른 이름으로 저장",
        );
    }

    // --- 다른 스레드에서 온 것 ---

    /// 트레이에서 올라온 일. 어느 길로 올라왔는지는 `qc_ui` 가 가린다.
    fn drain_tray(&mut self) {
        loop {
            let Some(tray) = &mut self.tray else { return };
            let Some(event) = tray.poll() else { return };
            self.on_tray_event(event);
        }
    }

    /// `WM_HOTKEY` 로 오는 길(Windows). 우분투에서는 언제나 비어 있다 —
    /// 그쪽 단축키는 보통 키 이벤트로 와서 `on_ui_event` 가 받는다.
    fn drain_hotkeys(&mut self) {
        while let Some(id) = self.hotkeys.poll() {
            self.on_hotkey(id);
        }
    }

    /// 단축키 번호 하나를 할 일로 옮긴다. 들어오는 길이 둘이라(OS 마다
    /// 다르다 — `qc_ui::hotkey` 머리말) 받는 자리도 둘인데, **무엇을 할지는
    /// 여기 한 곳에만 적는다.**
    fn on_hotkey(&mut self, id: qc_ui::HotkeyId) {
        if id == menu::HOTKEY_HANGUL {
            qc_debug!("단축키 → 한/영 전환");
            if let Err(e) = self.ime.toggle_hangul() {
                // 알림은 띄우지 않는다. 전환은 글을 쓰는 도중에 누르는
                // 것이라, 안 될 때마다 풍선이 뜨면 그쪽이 더 방해가 된다.
                // 로그에는 남으므로 `--doctor` 가 읽어 준다.
                qc_warn!("한/영 전환 실패: {e}");
            }
            return;
        }
        let Some(mode) = CaptureMode::from_hotkey_id(id) else { return };
        qc_debug!("단축키 → {}", mode.label());
        self.start_capture(mode);
    }

    /// 트레이 클릭과 메뉴 선택을 할 일로 옮긴다.
    ///
    /// 한 번 누르면 영역 선택, 두 번 누르면 활성 창이다. 데스크톱이 메뉴를
    /// 그려 주는 길에서는 한 번 클릭이 오지 않을 수 있다 — 그 정책을
    /// 데스크톱이 쥐고 있기 때문이다(`qc_ui::tray` 머리말).
    fn on_tray_event(&mut self, event: TrayEvent) {
        match event {
            TrayEvent::Activate => self.start_capture(CaptureMode::Region),
            TrayEvent::ActivateTwice => self.start_capture(CaptureMode::Window),
            TrayEvent::Middle => self.show_history(),
            TrayEvent::ContextMenu { at } => self.show_tray_menu(at),
            TrayEvent::MenuItem(id) => {
                if let Some(cmd) = menu::command_for(id, true) {
                    self.on_tray_command(cmd);
                }
            }
            TrayEvent::SessionEnding => {
                qc_info!("세션이 끝나고 있습니다 — 평소 종료 경로로 접습니다");
                self.running = false;
            }
        }
    }

    fn on_tray_command(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::Capture { mode, from_menu } => {
                if from_menu {
                    wait_for_tray_menu_to_close();
                }
                self.start_capture(mode)
            }
            TrayCommand::CaptureDelayed { secs, mode } => {
                self.pending_capture =
                    Some((Instant::now() + Duration::from_secs(secs as u64), mode));
                self.notifier
                    .info("quriCapture", &format!("{secs}초 뒤에 {}", mode.pending_notice()));
            }
            TrayCommand::ToggleClipboard => {
                self.settings.copy_to_clipboard = !self.settings.copy_to_clipboard;
                self.persist_toggle();
            }
            TrayCommand::ToggleSaveFile => {
                self.settings.save_to_file = !self.settings.save_to_file;
                self.persist_toggle();
            }
            TrayCommand::ToggleEditor => {
                self.settings.open_editor = !self.settings.open_editor;
                self.persist_toggle();
            }
            TrayCommand::ToggleFlag => {
                self.settings.pin_capture = !self.settings.pin_capture;
                self.persist_toggle();
            }
            TrayCommand::ShowHistory => self.show_history(),
            TrayCommand::OpenEditor => self.open_editor_window(),
            TrayCommand::CloseAllPins => {
                self.pins.close_all(&mut self.ui);
                self.refresh_tray();
            }
            TrayCommand::ShowSettings => self.show_settings(),
            TrayCommand::OpenSaveFolder => {
                let dir = self.settings.save_dir();
                let _ = paths::ensure_dir(&dir);
                dialogs::open_path(&dir);
            }
            TrayCommand::RestartForUpdate => {
                // 새 실행 파일은 이미 자리에 있다. 자물쇠를 쥔 `main` 이
                // 띄워야 하므로 여기서는 끝내기만 한다 (`wants_restart`).
                qc_info!("받아 둔 업데이트를 적용하려고 다시 시작합니다");
                self.restart_after_update = true;
                self.running = false;
            }
            TrayCommand::Quit => {
                qc_info!("트레이 메뉴에서 종료를 눌렀습니다");
                // 메뉴 바로 아래에 있어 잘못 누르기 쉽고, 끄면 단축키도
                // 워치독도 같이 사라진다. 한 번 묻는다. `--quit` 이나
                // 로그아웃처럼 트레이 메뉴를 거치지 않는 종료는 묻지 않는다.
                if self.confirm_quit() {
                    self.running = false;
                } else {
                    qc_info!("종료를 취소했습니다");
                }
            }
        }
    }

    /// 트레이 메뉴의 「종료」를 정말 할지 묻는다. 「종료」면 `true`.
    ///
    /// 우리가 그리는 대화상자다(`qc_ui::modal`) — 편집 창의 확인 창과
    /// 같은 모양. Esc 나 창 닫기는 「취소」로 친다.
    fn confirm_quit(&mut self) -> bool {
        let fonts = self.fonts.clone();
        qc_ui::modal::confirm(
            &mut self.ui,
            &fonts,
            None,
            "quriCapture 종료",
            "quriCapture 를 종료할까요? 종료하면 캡처 단축키가 동작하지 않습니다.",
            "종료",
            "취소",
        )
    }

    fn persist_toggle(&mut self) {
        if let Err(e) = self.settings.save() {
            qc_warn!("설정을 저장하지 못했습니다: {e}");
        }
        self.refresh_tray();
    }

    /// 히스토리 창을 치운다. 목록에서 빼는 것만으로는 **창이 화면에
    /// 남는다** — 그러면 라우팅에서만 빠져 닫히지도 눌리지도 않는다.
    fn close_history_window(&mut self) {
        if let Some(w) = self.history_window.take() {
            w.destroy(&mut self.ui);
        }
    }

    fn close_settings_window(&mut self) {
        if let Some(w) = self.settings_window.take() {
            w.destroy(&mut self.ui);
        }
    }

    /// 트레이 메뉴의 「편집 창 열기」.
    ///
    /// 편집 창은 **빈 채로 뜨지 못한다.** 탭이 하나도 없으면 스스로 접는다
    /// ("열린 탭이 없어 프로세스를 접습니다"). 그래서 "그냥 띄운다" 는 길이
    /// 없고 둘로 갈린다:
    ///
    /// - 이미 떠 있으면 **앞으로 가져온다**. 띄울 그림을 찾을 것도 없고,
    ///   편집하던 탭을 건드리지도 않는다.
    /// - 아니면 **가장 최근 캡처**를 새 탭으로 띄운다. 「최근 캡처…」에서
    ///   맨 위 것을 골라 「열기」 한 것과 같은 길을 탄다.
    ///
    /// 둘 다 아니면 메뉴에서 흐려져 있어 여기까지 오지 않는다. 그래도
    /// 단축키나 IPC 로 들어올 수 있으니 안내는 남긴다.
    fn open_editor_window(&mut self) {
        if editor_client::is_running() {
            if let Err(e) = editor_client::raise() {
                qc_warn!("편집 창을 앞으로 가져오지 못했습니다: {e}");
            }
            return;
        }

        // 목록은 새것이 앞이다 (`HistoryStore::push` 가 `insert(0, ..)`).
        let Some(entry) = self.history.entries().first() else {
            self.notifier.warn("편집 창을 열 수 없습니다", "최근 캡처가 없습니다");
            return;
        };
        let label = entry.label.clone();
        let Some(image) = entry.load_full() else {
            self.notifier.warn("원본을 찾지 못했습니다", "파일이 지워졌거나 옮겨졌습니다");
            return;
        };
        if let Err(e) = editor_client::open_image(&image, &label, self.settings.stroke_smoothing, self.settings.editor_on_top) {
            self.notifier.warn("편집 창을 열지 못했습니다", &e);
        }
    }

    fn show_history(&mut self) {
        // 이미 떠 있으면 앞으로 가져온다. show 만으로는 **이미 보이는 창에
        // 아무 일도 일어나지 않아서**, 다른 창에 가려 있으면 눌러도 반응이
        // 없는 것처럼 보인다.
        if let Some(mut hw) = self.history_window.take() {
            let id = hw.window();
            hw.rebuild(&self.history);
            self.ui.show(id);
            self.ui.raise(id);
            hw.redraw(&mut self.ui, &self.history, &self.fonts);
            self.history_window = Some(hw);
            return;
        }
        let screen = self.current_screen();
        match HistoryWindow::open(&mut self.ui, &self.history, screen) {
            Ok(mut hw) => {
                let id = hw.window();
                hw.redraw(&mut self.ui, &self.history, &self.fonts);
                self.ui.raise(id);
                self.history_window = Some(hw);
            }
            Err(e) => self.notifier.error("최근 캡처를 열지 못했습니다", &e),
        }
    }

    /// 창을 띄울 모니터. **커서가 있는 쪽**이다.
    ///
    /// `Ui::screen_rect()` 는 모든 모니터를 합친 **가상 화면**이다. 거기
    /// 가운데를 잡으면 모니터가 하나일 때만 맞고, 여럿이면 경계에 걸치거나
    /// 엉뚱한 모니터에 뜬다 — 모니터 셋짜리에서 설정 창이 왼쪽 끝에 떠서
    /// 한참 찾은 적이 있다.
    fn current_screen(&self) -> Rect {
        let (x, y) = self.ui.pointer_position();
        qc_capture::monitor_at(self.capture.monitors(), x, y)
            .map(|m| m.rect)
            .unwrap_or_else(|| self.ui.screen_rect())
    }

    fn show_settings(&mut self) {
        if let Some(sw) = &self.settings_window {
            let id = sw.window();
            self.ui.show(id);
            self.ui.raise(id);
            return;
        }
        let screen = self.current_screen();
        // 상주 프로세스가 쥔 것을 넘긴다. 자동 업데이트가 받고 있는 중이면
        // 창이 그 진행을 그대로 이어서 보여 주고, 「새 버전 확인」은 이미
        // 바쁘므로 아무 일도 하지 않는다.
        match SettingsWindow::open(&mut self.ui, &self.settings, screen, self.updater.clone()) {
            Ok(mut sw) => {
                let id = sw.window();
                sw.redraw(&mut self.ui, &self.fonts);
                self.ui.raise(id);
                self.settings_window = Some(sw);
            }
            Err(e) => self.notifier.error("설정 창을 열지 못했습니다", &e),
        }
    }

    fn drain_ipc(&mut self) {
        let Some(server) = &self.ipc else { return };
        for msg in server.drain() {
            match msg.msg_type() {
                Some(MsgType::Ping) => {}
                Some(MsgType::TriggerCapture) => {
                    let mode = match msg.value() {
                        1 => CaptureMode::Monitor,
                        2 => CaptureMode::Window,
                        3 => CaptureMode::Repeat,
                        4 => CaptureMode::ActiveMonitor,
                        _ => CaptureMode::Region,
                    };
                    self.start_capture(mode);
                }
                Some(MsgType::ShowSettings) => self.show_settings(),
                Some(MsgType::ShowHistory) => self.show_history(),
                Some(MsgType::Quit) => {
                    qc_info!("명령으로 종료 요청을 받았습니다");
                    self.running = false;
                }
                // 편집 창에서 바꾼 값이 돌아왔다.
                //
                // 설정 파일은 **캡처 프로세스만 쓴다.** 둘이 같은 파일을
                // 번갈아 덮어쓰면 나중에 저장한 쪽이 상대의 변경을 지운다.
                Some(MsgType::PrefsUpdate) => {
                    // 글자 자리에 JSON이 실려 온다. 바꾼 것만 들어 있으므로
                    // 나머지는 건드리지 않는다. 비어 있으면(옛 형식) value의
                    // 다듬기 값만 받는다.
                    let text = msg.text();
                    let prefs: qc_core::app::settings::EditorPrefs = if text.trim().is_empty() {
                        qc_core::app::settings::EditorPrefs {
                            stroke_smoothing: Some(msg.value().clamp(0, 100)),
                            ..Default::default()
                        }
                    } else {
                        match serde_json::from_str(&text) {
                            Ok(p) => p,
                            Err(e) => {
                                qc_warn!("편집 창에서 온 설정을 해석하지 못했습니다: {e}");
                                continue;
                            }
                        }
                    };
                    if self.settings.apply_editor_prefs(&prefs) {
                        if let Err(e) = self.settings.save() {
                            qc_warn!("편집 창에서 온 설정을 저장하지 못했습니다: {e}");
                        } else {
                            qc_debug!("편집 창에서 온 설정을 반영했습니다: {text}");
                        }
                    }
                }
                other => qc_warn!("처리하지 않는 전문입니다: {other:?}"),
            }
        }
    }

    fn drain_save_results(&mut self) {
        while let Ok(result) = self.save_results.try_recv() {
            match result.error {
                None => {
                    if self.settings.may_notify_capture() {
                        self.notifier.info(
                            "quriCapture",
                            &format!("{} 저장: {}", result.what, paths::shrink_tilde(&result.path)),
                        );
                    }
                }
                Some(e) => {
                    self.notifier.error(
                        "저장하지 못했습니다",
                        &format!("{}\n{}", paths::shrink_tilde(&result.path), e),
                    );
                }
            }
        }
    }

    // --- 끝내기 ---

    fn shutdown(&mut self) {
        qc_info!("종료합니다");

        // 0. 트레이에서 아이콘을 뺀다. 빼 주지 않으면 패널에 빈 자리가
        //    남거나(X11) 죽은 아이콘이 남는다(Windows).
        if let Some(mut t) = self.tray.take() {
            t.destroy(&mut self.ui);
            self.ui.flush();
        }

        // 1. 워치독에게 "일부러 끝낸 것"이라고 알린다. 이게 없으면 3초 뒤에
        //    다시 띄운다.
        watchdog::signal_intentional_exit();

        // 2. 아직 디스크에 닿지 않은 저장을 끝까지 기다린다. 여기서 접으면
        //    방금 찍은 캡처가 사라진다.
        let pending = self.saves.pending();
        if pending > 0 {
            qc_info!("저장 {pending}건을 마저 씁니다");
        }
        self.saves.flush_and_stop();
        self.drain_save_results();

        // 3. 클립보드를 관리자에게 넘긴다. X11에서는 주인이 사라지면
        //    클립보드도 같이 사라지므로, 이 부탁이 유일한 길이다.
        self.ui.flush_clipboard_on_exit();

        // 4. 창과 캐시를 치운다.
        self.clear_border();
        self.pins.close_all(&mut self.ui);
        self.close_history_window();
        self.close_settings_window();
        self.history.cleanup();

        self.hotkeys.unregister_all();
        self.ui.flush();
    }

}

/// 트레이 메뉴가 화면에서 사라지기를 기다린다.
///
/// 메뉴에서 캡처를 고르면 **메뉴가 그림에 같이 찍힌다.** 데스크톱이
/// 메뉴를 접는 것과 우리가 화면을 얼리는 것이 동시에 일어나기 때문이다.
/// 영역 선택은 얼린 배경 위에서 고르므로 그 한 장에 메뉴가 박히고,
/// 모니터·창 캡처도 마찬가지다.
///
/// **기다리는 것 말고는 길이 없다.** 메뉴를 그리는 쪽은 데스크톱이고
/// (StatusNotifierItem — 우리는 항목 목록만 넘긴다), 그것이 다 접혔다는
/// 신호가 우리에게 오지 않는다. DBusMenu 규약에 닫힘 이벤트가 있지만
/// ksni가 올려 주지 않고, GNOME의 메뉴는 셸이 자기 안에서 그리는 것이라
/// X11로 창을 찾아볼 수도 없다.
///
/// 값은 GNOME 셸의 팝업 접힘 애니메이션(`POPUP_ANIMATION_TIME`, 150ms)에
/// 한 프레임 남짓을 더해 잡았다. 짧으면 메뉴 잔상이 남고, 길면 눌렀는데
/// 반응이 없는 것처럼 느껴진다.
///
/// 단축키로 부를 때는 이 길로 오지 않는다 — 메뉴가 없으니 기다릴 이유도 없다.
fn wait_for_tray_menu_to_close() {
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(250);
    qc_debug!("트레이 메뉴가 접히기를 {}ms 기다립니다", SETTLE.as_millis());
    std::thread::sleep(SETTLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 아무것도 안 쥐고 있으면 바로 바꾼다. 이것이 흔한 경우다 — 트레이에
    /// 떠 있기만 하고 창은 하나도 없는 상태.
    #[test]
    fn 손이_비면_바로_바꾼다() {
        assert!(can_restart_now(InHand::default()));
    }

    /// 하나라도 걸려 있으면 미룬다. **어느 하나라도** 가 중요해서, 한 번에
    /// 하나씩 켜 보며 전부 막는지 본다 — 조건 하나를 빠뜨리면 그 경우에만
    /// 창이 소리 없이 닫힌다.
    #[test]
    fn 쥔_것이_하나라도_있으면_미룬다() {
        let cases: [(&str, InHand); 5] = [
            ("핀", InHand { pins: 1, ..Default::default() }),
            ("설정 창", InHand { settings_open: true, ..Default::default() }),
            ("히스토리 창", InHand { history_open: true, ..Default::default() }),
            ("캡처 대기", InHand { capture_pending: true, ..Default::default() }),
            ("편집 창", InHand { editor_running: true, ..Default::default() }),
        ];
        for (what, h) in cases {
            assert!(!can_restart_now(h), "{what} 이 떠 있는데 바꾸려 든다");
        }
    }
}
