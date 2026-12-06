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
use qc_core::app::{autostart, desktop_keys, watchdog};
use qc_core::image::{CpuImage, Rect};
use qc_ui::x11::SharedX11;
use qc_ui::{Event, Ui};
use qc_capture::{monitor, window_detector, CaptureOptions, CaptureService};
use qc_core::common::paths;
use qc_ui::x11::clipboard::Clipboard;
use qc_core::io::{dialogs, file_namer, SaveQueue};
use qc_core::ipc::{Endpoint, MsgType, Server};
use qc_core::render::{FontSet, SharedFonts};
use qc_core::{qc_debug, qc_error, qc_info, qc_warn};

use crate::editor_client;
use crate::history::{HistoryAction, HistoryStore, HistoryWindow};
use crate::hotkeys::{CaptureMode, HotkeyManager};
use crate::notify::Notifier;
use crate::overlay::{Overlay, OverlayResult};
use crate::pin::{PinAction, PinBoard};
use crate::settings_window::{SettingsAction, SettingsWindow};
use crate::tray::{QuriTray, TrayCommand, TrayState};
use qc_core::common::Waker;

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
    /// 캡처 엔진이 쓰는 X 연결. **`ui` 가 쓰는 것과 같은 것이다**
    /// (`Ui::x11`). 둘로 두면 화면을 얼리고 그 화면을 읽는 두 일의 순서가
    /// 서버에서 보장되지 않는다.
    x11: SharedX11,
    fonts: SharedFonts,
    settings: Settings,
    capture: CaptureService,
    clipboard: Clipboard,
    saves: SaveQueue,
    save_results: Receiver<qc_core::io::save_queue::SaveResult>,
    notifier: Notifier,
    hotkeys: HotkeyManager,
    waker: Waker,
    ipc: Option<Server>,

    /// 우리가 직접 꽂은 트레이 아이콘. 이게 있으면 왼쪽 클릭 한 번이
    /// 바로 영역 선택이 된다.
    xembed_tray: Option<crate::tray_xembed::XembedTray>,
    /// 위가 안 될 때 쓰는 StatusNotifierItem. 둘 중 하나만 뜬다.
    tray: Option<ksni::blocking::Handle<QuriTray>>,
    tray_rx: Receiver<TrayCommand>,

    history: HistoryStore,
    history_window: Option<HistoryWindow>,
    settings_window: Option<SettingsWindow>,
    pins: PinBoard,

    /// `직전 영역 다시`가 쓸 좌표.
    last_region: Option<Rect>,
    /// 지연 캡처가 발동할 시각.
    pending_capture: Option<(Instant, CaptureMode)>,
    /// 캡처 테두리를 치울 시각과 그 창들.
    border: Option<(Instant, Vec<u32>)>,
    /// 히스토리 더블클릭 판정용.
    last_history_click: Option<Instant>,
    /// 키보드 배열이 바뀌었다 — 이번 루프 끝에 단축키를 다시 잡는다.
    remap_pending: bool,

    running: bool,
}

impl App {
    pub fn new(restarted: bool) -> Result<App, String> {
        let ui = Ui::new()?;
        let x11 = ui.x11();
        let fonts = FontSet::load().ok_or("쓸 수 있는 글꼴을 찾지 못했습니다")?;
        // 창을 만들기 전에 정해 둔다 — 창 크기도 글자 크기도 이 배율에서 나온다.
        ui.init_ui_scale(&fonts);
        let (mut settings, loaded) = Settings::load();
        if !loaded {
            qc_info!("설정 파일이 없어 기본값으로 시작합니다 ({})", Settings::config_path().display());
        }
        settings.apply_defaults();

        let capture = CaptureService::new(x11.clone());
        let clipboard = Clipboard::new(x11.clone())?;

        // 저장 결과는 워커 스레드에서 온다. 채널로 받아 메인 루프에서 알린다.
        let waker = Waker::new().ok_or("깨우기 파이프를 만들지 못했습니다")?;
        let (save_tx, save_results) = channel();
        let save_waker = waker.clone();
        let saves = SaveQueue::new(Some(std::sync::Arc::new(move |r| {
            let _ = save_tx.send(r);
            save_waker.wake();
        })));

        let notifier = Notifier::new(settings.mute_notifications);
        let hotkeys = HotkeyManager::new(x11.clone());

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

        let (tray_tx, tray_rx) = channel();

        let mut app = App {
            ui,
            x11,
            fonts,
            settings,
            capture,
            clipboard,
            saves,
            save_results,
            notifier,
            hotkeys,
            waker,
            ipc,
            xembed_tray: None,
            tray: None,
            tray_rx,
            history: HistoryStore::new(),
            history_window: None,
            settings_window: None,
            pins: PinBoard::default(),
            last_region: None,
            pending_capture: None,
            border: None,
            last_history_click: None,
            remap_pending: false,
            running: true,
        };

        app.start_tray(tray_tx);
        app.apply_hotkeys();
        monitor::select_change_events(&app.x11);
        autostart::refresh_if_stale();
        app.sync_autostart(loaded);
        editor_client::warn_if_missing();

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

    fn start_tray(&mut self, tx: std::sync::mpsc::Sender<TrayCommand>) {
        use ksni::blocking::TrayMethods;

        // 먼저 우리가 직접 꽂아 본다. 그래야 왼쪽 클릭 한 번이 바로
        // 동작한다 — StatusNotifierItem 으로 가면 그 정책을 데스크톱이
        // 쥔다(tray_xembed.rs 머리말).
        if let Some(t) = crate::tray_xembed::XembedTray::try_dock(&mut self.ui) {
            self.xembed_tray = Some(t);
            return;
        }

        let tray = QuriTray::new(tx, self.waker.clone(), self.tray_state());

        // `assume_sni_available(true)`가 핵심이다.
        //
        // 우리는 자동 실행으로 로그인 직후에 뜨는데, 그 시점에 GNOME의
        // AppIndicator 확장이 아직 안 올라와 있는 일이 흔하다. 기본값으로는
        // 그때 `spawn()`이 바로 실패하고 **아이콘이 영영 안 보인다** —
        // 재부팅 뒤 실제로 그 증상이 났다. 이 옵션을 켜면 "아직 없음"을
        // 무른 오류로 보고, 그려 줄 쪽이 나타나면 그때 올린다.
        //
        // 대가는 하나다. 트레이 지원이 정말로 없는 환경에서는 실패 사실을
        // 즉시 알 수 없다. 그래서 `watcher_offline`에서 로그를 남긴다.
        match tray.assume_sni_available(true).spawn() {
            Ok(handle) => self.tray = Some(handle),
            Err(e) => {
                // 여기까지 오는 것은 D-Bus 자체가 없는 경우다. 그래도
                // 단축키와 명령줄은 그대로 동작한다 — 아이콘이 안 보이면
                // 프로그램이 안 떴다고 생각하기 쉬우므로 알려 둔다.
                qc_warn!("트레이에 올리지 못했습니다: {e} — 단축키로는 그대로 쓸 수 있습니다");
                self.notifier.warn(
                    "quriCapture",
                    "트레이 아이콘을 올리지 못했습니다. 단축키로는 그대로 쓸 수 있습니다.",
                );
            }
        }
    }

    fn tray_state(&self) -> TrayState {
        TrayState {
            copy_to_clipboard: self.settings.copy_to_clipboard,
            save_to_file: self.settings.save_to_file,
            open_editor: self.settings.open_editor,
            pin_capture: self.settings.pin_capture,
            history_count: self.history.len(),
            pin_count: self.pins.len(),
            hotkey_region: self.settings.hotkey_region.format(),
            hotkey_monitor: self.settings.hotkey_monitor.format(),
            hotkey_window: self.settings.hotkey_window.format(),
            hotkey_repeat: self.settings.hotkey_repeat.format(),
            save_dir: paths::shrink_tilde(&self.settings.save_dir()),
        }
    }

    fn refresh_tray(&mut self) {
        let state = self.tray_state();
        if let Some(h) = &self.tray {
            h.update(|t| t.state = state);
        }
    }

    // -----------------------------------------------------------------------
    // 단축키
    // -----------------------------------------------------------------------

    fn hotkey_list(&self) -> Vec<(CaptureMode, qc_core::app::Hotkey)> {
        vec![
            (CaptureMode::Region, self.settings.hotkey_region),
            (CaptureMode::Monitor, self.settings.hotkey_monitor),
            (CaptureMode::Window, self.settings.hotkey_window),
            (CaptureMode::Repeat, self.settings.hotkey_repeat),
        ]
    }

    /// 단축키를 등록한다. 데스크톱이 쥐고 있는 조합은 설정에 따라 가져온다.
    fn apply_hotkeys(&mut self) {
        if self.settings.grab_desktop_hotkeys {
            self.take_desktop_hotkeys();
        }

        let list = self.hotkey_list();
        let results = self.hotkeys.register(&list);

        let failed: Vec<String> = results
            .iter()
            .filter(|r| !r.ok)
            .map(|r| match &r.reason {
                Some(why) => format!("{} ({}) — {why}", r.hotkey.format(), r.mode.label()),
                None => format!("{} ({})", r.hotkey.format(), r.mode.label()),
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

    /// 데스크톱(GNOME)이 쥐고 있어 우리가 못 잡는 조합을 가져온다.
    ///
    /// 원래 값을 설정 파일에 적어 두고, 가로채기를 끄거나 프로그램을 지울
    /// 때 그대로 돌려준다. Windows 판의 키보드 후크와 같은 자리지만,
    /// 이쪽은 **되돌릴 수 있는 설정 변경**이라는 점이 다르다.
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
    fn own_windows(&self) -> Vec<u32> {
        let mut v = vec![self.clipboard.window()];
        if let Some(h) = &self.history_window {
            v.push(h.window().0 as u32);
        }
        if let Some(s) = &self.settings_window {
            v.push(s.window().0 as u32);
        }
        v
    }

    pub fn start_capture(&mut self, mode: CaptureMode) {
        // 우리 창이 캡처에 끼어들면 곤란하다. 설정·히스토리 창은 잠깐 숨긴다.
        let hidden = self.hide_own_windows();

        let result = match mode {
            CaptureMode::Region => self.capture_region_interactive(),
            CaptureMode::Monitor => self
                .capture
                .capture_monitor_at_pointer(self.capture_options())
                .map(|r| Some((r.image, r.rect, format!("모니터 전체 {}×{}", r.rect.width(), r.rect.height())))),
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
        let screen = self.x11.refresh_screen_size();
        let frozen = self.capture.capture_region(screen, CaptureOptions {
            include_cursor: false, // 오버레이에는 커서를 넣지 않는다 — 돋보기가 가린다
            force_backend: None,
        })?;

        // [2][3] 그 위에서 고른다.
        let own = self.own_windows();
        let choice = Overlay::run(
            &mut self.ui,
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
                    qc_capture::cursor::composite_cursor(&self.x11, &mut image, (rect.left, rect.top));
                }
                let label = format!("영역 {}×{}", image.width, image.height);
                Ok(Some((image, rect, label)))
            }

            // 창을 집었으면 **다시 찍는다.** 합성 관리자가 있으면 가려진
            // 부분까지 온전히 나오기 때문이다 — 얼린 그림에서 오려 내면
            // 위에 덮인 창이 같이 들어간다.
            OverlayResult::Window(win) => {
                let title = window_detector::window_title(&self.x11, win);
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
                        let rect = window_detector::describe(&self.x11, win)
                            .map(|w| w.rect)
                            .unwrap_or(screen);
                        let image = frozen.image.crop(rect.offset(-screen.left, -screen.top));
                        Ok(Some((image, rect, format!("창 {}×{}", rect.width(), rect.height()))))
                    }
                }
            }
        }
    }

    fn capture_active_window(&mut self) -> Result<Option<(CpuImage, Rect, String)>, String> {
        let own = self.own_windows();
        let Some(info) = window_detector::active_or_pointer_window(&self.x11, &own) else {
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
    /// - **편집 모드에서는 클립보드에 넣지 않는다.** 파일은 쌓이기만 하지만
    ///   클립보드는 들어 있던 것을 밀어낸다 — 편집하려고 띄워 둔 창을 두고
    ///   무심코 붙여 넣으면 주석 없는 원본이 들어간다. 편집 창의 `Ctrl+C`가
    ///   그 시점을 정한다.
    /// - **히스토리에는 찍은 그대로**가 남는다.
    fn deliver(&mut self, image: CpuImage, rect: Rect, label: String) {
        let mut to_editor = false;
        if self.settings.open_editor {
            match editor_client::open_image(&image, &label, self.settings.stroke_smoothing) {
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

        // 클립보드 — 편집 모드가 아닐 때만.
        if self.settings.copy_to_clipboard && !to_editor {
            let uri = saved_path.as_ref().map(|p| format!("file://{}", p.display()));
            if let Err(e) = self.clipboard.set_image(image.clone(), uri, x11rb::CURRENT_TIME) {
                qc_warn!("클립보드에 넣지 못했습니다: {e}");
            }
        }

        // 핀
        if self.settings.pin_capture {
            let at = qc_ui::x11::pointer_position(&self.x11);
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
            let where_to = if to_editor {
                "편집 창으로 보냈습니다"
            } else if self.settings.copy_to_clipboard {
                "클립보드에 넣었습니다"
            } else {
                "캡처했습니다"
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
    fn flash_border(&mut self, rect: Rect) {
        use qc_ui::x11::{window as winmod, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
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
            let Ok(win) = winmod::create(&self.x11, WindowOptions::new(WindowKind::Overlay, side, "quriCapture 테두리")) else {
                continue;
            };
            let _ = x11rb::protocol::xproto::ConnectionExt::change_window_attributes(
                &self.x11.conn,
                win,
                &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().background_pixel(0x4D9AFF),
            );
            winmod::map(&self.x11, win);
            let _ = x11rb::protocol::xproto::ConnectionExt::clear_area(&self.x11.conn, false, win, 0, 0, 0, 0);
            windows.push(win);
        }
        self.x11.flush();
        self.border = Some((Instant::now() + Duration::from_millis(BORDER_FLASH_MS), windows));
    }

    fn clear_border(&mut self) {
        if let Some((_, windows)) = self.border.take() {
            for w in windows {
                qc_ui::x11::window::destroy(&self.x11, w);
            }
        }
    }

    /// 캡처 직전에 우리 창을 숨긴다. 숨긴 것을 돌려준다.
    fn hide_own_windows(&mut self) -> Vec<qc_ui::WindowId> {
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
        if !hidden.is_empty() {
            // 창 관리자가 실제로 치울 때까지 한 박자 기다린다. 바로 찍으면
            // 아직 화면에 남아 있다.
            self.ui.flush();
            std::thread::sleep(Duration::from_millis(60));
        }
        hidden
    }

    fn restore_own_windows(&mut self, hidden: Vec<qc_ui::WindowId>) {
        for w in hidden {
            self.ui.show(w);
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
        self.x11.flush();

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

            // 2. 다른 스레드에서 온 것들
            self.drain_tray();
            self.drain_ipc();
            self.drain_save_results();

            // 3. 시간이 된 일
            if self.remap_pending {
                self.remap_pending = false;
                let list = self.hotkey_list();
                self.hotkeys.remap(&list);
            }
            self.run_timers();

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
            self.xembed_tray.as_ref().and_then(|t| t.pending_at()),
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

        // 두 번째 클릭을 기다리던 시간이 지났으면 한 번 클릭으로 친다.
        if let Some(mut tray) = self.xembed_tray.take() {
            let cmd = tray.tick();
            self.xembed_tray = Some(tray);
            if let Some(cmd) = cmd {
                self.on_tray_command(cmd);
            }
        }
    }

    /// 우리가 그리는 트레이 메뉴. XEmbed 로 꽂았을 때만 쓴다 —
    /// StatusNotifierItem 쪽은 데스크톱이 그려 준다.
    fn show_tray_menu(&mut self) {
        use crate::popup::Item;
        let s = &self.settings;
        let on = |b: bool| if b { "● " } else { "○ " };
        let items = vec![
            Item::new("영역 선택").accel(&s.hotkey_region.format()),
            Item::new("모니터 전체").accel(&s.hotkey_monitor.format()),
            Item::new("활성 창").accel(&s.hotkey_window.format()),
            Item::new("직전 영역 다시").accel(&s.hotkey_repeat.format()).enabled(self.last_region.is_some()),
            Item::sep(),
            Item::new(format!("{}클립보드로 복사", on(s.copy_to_clipboard))),
            Item::new(format!("{}파일로 저장", on(s.save_to_file))),
            Item::new(format!("{}캡처 후 편집 창 열기", on(s.open_editor))),
            Item::new(format!("{}캡처를 화면에 고정", on(s.pin_capture))),
            Item::sep(),
            Item::new(format!("최근 캡처 ({}장)", self.history.len())),
            Item::new(format!("핀 모두 닫기 ({}개)", self.pins.len())).enabled(self.pins.len() > 0),
            Item::new("저장 폴더 열기"),
            Item::new("설정…"),
            Item::sep(),
            Item::new("종료"),
        ];
        let at = self.ui.pointer_position();
        let fonts = self.fonts.clone();
        let picked = crate::popup::run(&mut self.ui, &fonts, &items, at);
        let cmd = match picked {
            Some(0) => TrayCommand::Capture { mode: CaptureMode::Region, from_menu: true },
            Some(1) => TrayCommand::Capture { mode: CaptureMode::Monitor, from_menu: true },
            Some(2) => TrayCommand::Capture { mode: CaptureMode::Window, from_menu: true },
            Some(3) => TrayCommand::Capture { mode: CaptureMode::Repeat, from_menu: true },
            Some(5) => TrayCommand::ToggleClipboard,
            Some(6) => TrayCommand::ToggleSaveFile,
            Some(7) => TrayCommand::ToggleEditor,
            Some(8) => TrayCommand::ToggleFlag,
            Some(10) => TrayCommand::ShowHistory,
            Some(11) => TrayCommand::CloseAllPins,
            Some(12) => TrayCommand::OpenSaveFolder,
            Some(13) => TrayCommand::ShowSettings,
            Some(15) => TrayCommand::Quit,
            _ => return,
        };
        self.on_tray_command(cmd);
    }

    // --- 창 층에서 올라온 일 ---

    fn on_ui_event(&mut self, event: Event) {
        match event {
            // 전역 단축키. 창에 매이지 않은 키는 창 층이 루트 창 이름으로
            // 올려 준다 — 우리 창 중 어느 것도 아니면 그쪽이다.
            Event::KeyDown { window, native, mods, .. } if !self.owns_window(window) => {
                if let Some(mode) = self.hotkeys.match_keysym(native, crate::hotkeys::mods_bits(mods)) {
                    qc_debug!("단축키 → {}", mode.label());
                    self.start_capture(mode);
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

        // 트레이 아이콘 (우리가 직접 꽂았을 때만 있다)
        if let Some(mut tray) = self.xembed_tray.take() {
            let cmd = tray.handle_event(&mut self.ui, &event);
            let ours = tray.window() == window;
            self.xembed_tray = Some(tray);
            if let Some(cmd) = cmd {
                self.on_tray_command(cmd);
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
                    if let Err(e) = self.clipboard.set_image(image, None, x11rb::CURRENT_TIME) {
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
                        match editor_client::open_image(&image, &label, self.settings.stroke_smoothing) {
                            Ok(()) => {}
                            Err(e) => self.notifier.warn("편집 창을 열지 못했습니다", &e),
                        }
                    }
                    HistoryAction::Copy(_) => {
                        if let Err(e) = self.clipboard.set_image(image, None, x11rb::CURRENT_TIME) {
                            self.notifier.warn("복사하지 못했습니다", &e);
                        } else {
                            self.notifier.info("quriCapture", "클립보드에 넣었습니다");
                        }
                    }
                    HistoryAction::SaveAs(_) => self.save_as(&image),
                    HistoryAction::Pin(_) => {
                        let at = qc_ui::x11::pointer_position(&self.x11);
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
            SettingsAction::None => {}
        }
    }

    fn apply_settings(&mut self, new_settings: Settings) {
        let hotkeys_changed = new_settings.hotkey_region != self.settings.hotkey_region
            || new_settings.hotkey_monitor != self.settings.hotkey_monitor
            || new_settings.hotkey_window != self.settings.hotkey_window
            || new_settings.hotkey_repeat != self.settings.hotkey_repeat
            || new_settings.grab_desktop_hotkeys != self.settings.grab_desktop_hotkeys;

        self.settings = new_settings;
        self.notifier.set_muted(self.settings.mute_notifications);

        if let Err(e) = self.settings.save() {
            qc_error!("설정을 저장하지 못했습니다: {e}");
            self.notifier.error("설정을 저장하지 못했습니다", &e);
        }
        if hotkeys_changed {
            self.apply_hotkeys();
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

    fn drain_tray(&mut self) {
        while let Ok(cmd) = self.tray_rx.try_recv() {
            self.on_tray_command(cmd);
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
            TrayCommand::CaptureDelayed(secs) => {
                self.pending_capture =
                    Some((Instant::now() + Duration::from_secs(secs as u64), CaptureMode::Region));
                self.notifier.info("quriCapture", &format!("{secs}초 뒤에 영역 선택을 띄웁니다"));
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
            TrayCommand::ShowTrayMenu => self.show_tray_menu(),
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
            TrayCommand::Quit => {
                qc_info!("트레이 메뉴에서 종료를 눌렀습니다");
                self.running = false;
            }
        }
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
        match HistoryWindow::open(&mut self.ui, &self.history) {
            Ok(mut hw) => {
                let id = hw.window();
                hw.redraw(&mut self.ui, &self.history, &self.fonts);
                self.ui.raise(id);
                self.history_window = Some(hw);
            }
            Err(e) => self.notifier.error("최근 캡처를 열지 못했습니다", &e),
        }
    }

    fn show_settings(&mut self) {
        if let Some(sw) = &self.settings_window {
            let id = sw.window();
            self.ui.show(id);
            self.ui.raise(id);
            return;
        }
        match SettingsWindow::open(&mut self.ui, &self.settings) {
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

        // 0. 트레이에서 아이콘을 뺀다. 우리가 꽂은 것이라 우리가 빼야
        //    패널에 빈 자리가 남지 않는다.
        if let Some(t) = self.xembed_tray.take() {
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
        self.clipboard.save_to_manager();

        // 4. 창과 캐시를 치운다.
        self.clear_border();
        self.pins.close_all(&mut self.ui);
        self.close_history_window();
        self.close_settings_window();
        self.history.cleanup();

        self.hotkeys.unregister_all();
        if let Some(h) = self.tray.take() {
            let _ = h.shutdown();
        }
        self.x11.flush();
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
