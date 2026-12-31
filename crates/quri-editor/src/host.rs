//! 편집 프로세스의 몸통.
//!
//! 캡처 프로세스가 전문으로 이미지를 넘기면 새 탭으로 연다. **받은 뒤로는
//! 캡처 쪽과 아무 관계도 없다** — 클립보드 복사도 파일 저장도 자기가 한다.
//! 캡처 프로세스가 죽어도 편집하던 그림을 끝까지 저장할 수 있어야 하므로,
//! 저장 경로에 저쪽을 끼워 넣지 않았다.
//!
//! ## 창과 입력은 `qc-ui`에 맡긴다
//!
//! 여기에는 X11도 Win32도 나오지 않는다. 같은 편집기를 두 OS에서 돌리려고
//! 플랫폼에 닿는 자리를 `qc-ui` 한 겹으로 모았고, 이 파일은 그 위에서만 돈다.
//!
//! ## 마우스 이동은 모아서 마지막 것만 쓴다
//!
//! 이벤트를 꺼내는 쪽이 큐를 쥐고 있으므로 여기서 한다. 안 하면 쌓인 만큼
//! 커서보다 늦게 따라온다 — 끌어서 도형을 그릴 때 바로 티가 난다.
//!
//! ## 마지막 탭을 닫으면 스스로 끝난다
//!
//! 빈 창을 띄워 둔 채로 자원과 이미지 버퍼를 들고 있을 이유가 없다. 대신
//! 다음 캡처는 프로세스를 새로 띄워야 하므로 0.1초쯤 더 걸린다 — 상주
//! 메모리 수십 MB와 맞바꾼 것이다.
//!
//! ## 설정 파일은 누가 쓰나
//!
//! 캡처 프로세스가 떠 있으면 **그쪽만 쓴다.** 둘이 같은 파일을 번갈아
//! 덮어쓰면 나중에 저장한 쪽이 상대의 변경을 지운다. 그래서 편집 창에서
//! 바꾼 값은 전문으로 돌려보낸다. 캡처 쪽이 떠 있지 않으면 — 경쟁할 상대가
//! 없으므로 — 편집 창이 직접 쓴다.

use std::time::Duration;

use qc_core::app::settings::{EditorPrefs, Settings};
use qc_core::app::watchdog;
use qc_core::common::{paths, Waker};
use qc_core::io::{file_namer, SaveQueue};
use qc_core::ipc::{client, Endpoint, MsgType, Server};
use qc_core::render::{FontSet, SharedFonts};
use qc_core::{qc_error, qc_info, qc_warn};
use qc_ui::{dialogs, Event, Ui};

use crate::window::{EditorWindow, Request};

struct OcrOutcome {
    id: u64,
    result: Result<String, String>,
}

pub struct Host {
    ui: Ui,
    fonts: SharedFonts,
    settings: Settings,
    window: Option<EditorWindow>,
    saves: SaveQueue,
    save_rx: std::sync::mpsc::Receiver<qc_core::io::save_queue::SaveResult>,
    ocr_tx: std::sync::mpsc::Sender<OcrOutcome>,
    ocr_rx: std::sync::mpsc::Receiver<OcrOutcome>,
    ipc: Server,
    waker: Waker,
    /// 캡처가 「잠깐 비켜 달라」고 해서 숨은 상태인가.
    ///
    /// 되돌려 주는 쪽이 **다른 프로세스**라, 그쪽이 숨긴 채로 죽으면 창이
    /// 영영 안 돌아온다. 편집하던 그림이 든 창이라 그대로 둘 수 없어서,
    /// 숨어 있는 동안 캡처가 살아 있는지 보고 사라졌으면 스스로 나온다.
    hidden_for_capture: bool,
    running: bool,
}

impl Host {
    pub fn new() -> Result<Host, String> {
        let ui = Ui::new()?;
        let fonts = FontSet::load().ok_or("쓸 수 있는 글꼴을 찾지 못했습니다")?;
        ui.init_ui_scale(&fonts);
        let (settings, _) = Settings::load();

        let waker = Waker::new().ok_or("깨우기 신호를 만들지 못했습니다")?;
        let (save_tx, save_rx) = std::sync::mpsc::channel();
        let save_waker = waker.clone();
        let saves = SaveQueue::new(Some(std::sync::Arc::new(move |r| {
            let _ = save_tx.send(r);
            save_waker.wake();
        })));
        let (ocr_tx, ocr_rx) = std::sync::mpsc::channel();

        let ipc_waker = waker.clone();
        let ipc = Server::bind_with_waker(
            Endpoint::Editor,
            Some(std::sync::Arc::new(move || ipc_waker.wake())),
        )?;

        Ok(Host {
            ui,
            fonts,
            settings,
            window: None,
            saves,
            save_rx,
            ocr_tx,
            ocr_rx,
            ipc,
            waker,
            hidden_for_capture: false,
            running: true,
        })
    }

    pub fn run(&mut self) {
        qc_info!("quriEditor {} 시작", qc_core::APP_VERSION);
        self.ui.flush();

        while self.running {
            if crate::terminating() {
                qc_info!("종료 신호를 받았습니다");
                break;
            }

            // 1. 쌓인 입력을 전부 꺼내 마우스 이동만 합친다.
            let mut events: Vec<Event> = Vec::new();
            while let Some(e) = self.ui.poll_event() {
                if e.is_mouse_move() {
                    if let Some(last) = events.last_mut() {
                        if last.is_mouse_move() && last.window() == e.window() {
                            *last = e;
                            continue;
                        }
                    }
                }
                events.push(e);
            }
            for event in events {
                self.on_event(&event);
                if !self.running {
                    break;
                }
            }
            if !self.running {
                break;
            }

            // 바뀐 편집 설정(도구·색·투명도·굵기·다듬기)을 캡처 쪽에
            // 넘긴다. 바꾸는 자리마다 챙기지 않고 **여기서 한 번에** 본다 —
            // 자리가 늘 때마다 빠뜨리는 것을 막으려는 것이다.
            if let Some(p) = self.window.as_mut().and_then(|w| w.pending_prefs()) {
                self.send_prefs(p);
            }

            // 2. 다른 스레드에서 온 것들
            self.drain_ipc();
            self.drain_saves();
            self.drain_ocr();
            if !self.running {
                break;
            }

            // 숨겨 달라고 한 쪽이 사라졌으면 스스로 나온다. 200ms 마다
            // 한 번 보는 것이라 비용이 없고, 캡처가 숨긴 채로 넘어졌을 때
            // 편집하던 창이 영영 안 보이는 일을 막는다.
            if self.hidden_for_capture && !watchdog::is_capture_running() {
                qc_warn!("캡처가 사라져 편집 창을 되돌립니다");
                if let Some(w) = &self.window {
                    let id = w.window();
                    self.ui.show(id);
                    self.ui.raise(id);
                }
                self.hidden_for_capture = false;
            }

            // 3. 기다린다
            self.ui.flush();
            self.ui.wait(&self.waker, Some(Duration::from_millis(200)));
            self.waker.drain();
        }

        self.shutdown();
    }

    fn on_event(&mut self, event: &Event) {
        let Some(win) = self.window.as_mut() else { return };
        // 창을 빌려 준 채로 `self`를 다시 빌릴 수 없어, 요청을 받아 와서
        // 처리는 밖에서 한다.
        let request = {
            let ui = &mut self.ui;
            win.handle_event(ui, event)
        };
        self.apply(request);
    }

    fn apply(&mut self, request: Request) {
        match request {
            Request::None => {}

            Request::Copy(image) => {
                if let Err(e) = self.ui.set_clipboard_image(image, None) {
                    qc_warn!("클립보드에 넣지 못했습니다: {e}");
                    self.alert("복사하지 못했습니다", &e);
                }
            }

            Request::CopyText(text) => {
                if let Err(e) = self.ui.set_clipboard_text(text) {
                    qc_warn!("텍스트를 클립보드에 넣지 못했습니다: {e}");
                    self.alert("복사하지 못했습니다", &e);
                }
            }

            Request::ExtractText { id, image } => {
                let tx = self.ocr_tx.clone();
                let waker = self.waker.clone();
                std::thread::spawn(move || {
                    let result = qc_core::ocr::recognize(&image);
                    let _ = tx.send(OcrOutcome { id, result });
                    waker.wake();
                });
            }

            Request::Save(image) => {
                match file_namer::build_capture_path(
                    &self.settings.save_dir(),
                    &self.settings.filename_template,
                    self.settings.format,
                    image.width,
                    image.height,
                ) {
                    Ok(path) => self.saves.push(
                        image,
                        path,
                        self.settings.format,
                        self.settings.jpeg_quality as u8,
                        "편집 결과",
                    ),
                    Err(e) => self.alert("저장하지 못했습니다", &e),
                }
            }

            Request::SaveAs(image) => {
                let suggested = file_namer::build_capture_path(
                    &self.settings.save_dir(),
                    &self.settings.filename_template,
                    self.settings.format,
                    image.width,
                    image.height,
                );
                let Ok(suggested) = suggested else {
                    self.alert("저장하지 못했습니다", "저장 폴더를 만들지 못했습니다");
                    return;
                };
                let pattern = format!("*.{}", self.settings.format.extension());
                let Some(picked) = dialogs::save_file_or(
                    &suggested,
                    "다른 이름으로 저장",
                    self.settings.format.label(),
                    &pattern,
                ) else {
                    return; // 취소
                };
                let path = file_namer::normalize_save_path(&picked, self.settings.format);
                let format = file_namer::format_from_path(&path).unwrap_or(self.settings.format);
                self.saves.push(
                    image,
                    path,
                    format,
                    self.settings.jpeg_quality as u8,
                    "다른 이름으로 저장",
                );
            }

            Request::PrefsChanged(prefs) => self.send_prefs(prefs),

            Request::Idle => {
                // 마지막 탭을 닫았다. 창을 부수는 흐름 한가운데이므로 여기서
                // 바로 자원을 놓지 않고 루프를 끝내게만 한다.
                qc_info!("열린 탭이 없어 프로세스를 접습니다");
                self.running = false;
            }
        }
    }

    /// 편집 창에서 바꾼 값을 캡처 프로세스에 돌려보낸다.
    fn send_prefs(&mut self, prefs: EditorPrefs) {
        if prefs.is_empty() {
            return;
        }
        self.settings.apply_editor_prefs(&prefs);
        let smoothing = prefs.stroke_smoothing.unwrap_or(self.settings.stroke_smoothing);
        let json = serde_json::to_string(&prefs).unwrap_or_default();

        if watchdog::is_capture_running() {
            match client::send(
                Endpoint::App,
                MsgType::PrefsUpdate,
                &json,
                None,
                smoothing,
                Duration::from_millis(600),
            ) {
                Ok(()) => return,
                Err(e) => qc_warn!("설정을 캡처 쪽에 전하지 못했습니다: {e} — 직접 씁니다"),
            }
        }
        // 캡처가 떠 있지 않으면 경쟁할 상대가 없다. 직접 쓴다.
        if let Err(e) = self.settings.save() {
            qc_warn!("설정을 저장하지 못했습니다: {e}");
        }
    }

    fn drain_ipc(&mut self) {
        for msg in self.ipc.drain() {
            match msg.msg_type() {
                Some(MsgType::Ping) => {}
                Some(MsgType::SetVisible) => {
                    let show = msg.value() != 0;
                    if let Some(w) = &self.window {
                        let id = w.window();
                        if show {
                            // 앞으로 **끌어내지는 않는다.** 캡처가 끝났다고
                            // 편집 창이 튀어나오면 방금 찍은 화면을 덮는다.
                            // 캡처한 것을 편집 창으로 보내는 길에서는 그쪽이
                            // 알아서 올린다.
                            self.ui.show(id);
                        } else {
                            self.ui.hide(id);
                        }
                        self.ui.flush();
                    }
                    self.hidden_for_capture = !show;
                }
                Some(MsgType::SetOnTop) => {
                    let on = msg.value() != 0;
                    // 설정 사본도 맞춰 둔다. 캡처가 없을 때 편집 창이 설정을
                    // 통째로 쓰는 길이 있어, 묵은 값이 남으면 그것이 덮는다.
                    self.settings.editor_on_top = on;
                    if let Some(w) = &self.window {
                        let id = w.window();
                        self.ui.set_topmost(id, on);
                        self.ui.flush();
                    }
                }
                Some(MsgType::Raise) => {
                    if let Some(w) = &self.window {
                        let id = w.window();
                        self.ui.raise(id);
                    }
                }
                Some(MsgType::OpenImage) => {
                    let Some(image) = msg.image() else {
                        qc_warn!("이미지가 없는 OpenImage 전문입니다");
                        continue;
                    };
                    let title = msg.text();
                    let smoothing = msg.value();
                    if smoothing >= 0 {
                        self.settings.stroke_smoothing = smoothing.clamp(0, 100);
                    }
                    if self.window.is_none() {
                        match EditorWindow::new(&mut self.ui, self.fonts.clone(), &self.settings) {
                            Ok(w) => self.window = Some(w),
                            Err(e) => {
                                qc_error!("편집 창을 만들지 못했습니다: {e}");
                                continue;
                            }
                        }
                    }
                    let ui = &mut self.ui;
                    if let Some(w) = &mut self.window {
                        if let Err(e) = w.open_image(ui, image, &title) {
                            qc_warn!("탭을 열지 못했습니다: {e}");
                        }
                        // 두 번째 캡처부터는 창이 이미 있다. 앞으로 끌어내지
                        // 않으면 **다른 창 뒤에서 탭만 늘어난다** — 찍었는데
                        // 아무 일도 안 일어난 것처럼 보인다.
                        let id = w.window();
                        ui.show(id);
                        // 「항상 위에」는 **보인 뒤에** 건다. X11 창 관리자는
                        // 아직 안 보이는 창에 온 `_NET_WM_STATE` 부탁을 버린다.
                        // 같은 값을 다시 걸어도 탈이 없어 매번 건다.
                        if self.settings.editor_on_top {
                            ui.set_topmost(id, true);
                        }
                        ui.raise(id);
                    }
                }
                other => qc_warn!("처리하지 않는 전문입니다: {other:?}"),
            }
        }
    }

    fn drain_saves(&mut self) {
        while let Ok(r) = self.save_rx.try_recv() {
            match r.error {
                None => {
                    qc_info!("편집 결과 저장 {}", r.path.display());
                    let ui = &mut self.ui;
                    if let Some(w) = &mut self.window {
                        w.redraw(ui);
                    }
                }
                // 편집 창에는 트레이 알림이 없다. 여기서 막으면 저장된 줄
                // 알고 창을 닫아 편집 내용을 잃는다. 알림을 꺼 두었어도
                // 이것만은 대화상자로 띄운다.
                Some(e) => self.alert(
                    "저장하지 못했습니다",
                    &format!("{}\n{e}", paths::shrink_tilde(&r.path)),
                ),
            }
        }
    }

    fn drain_ocr(&mut self) {
        while let Ok(outcome) = self.ocr_rx.try_recv() {
            match &outcome.result {
                Ok(t) => qc_info!("텍스트 추출 완료 ({}자)", t.chars().count()),
                Err(e) => qc_warn!("텍스트 추출 실패: {e}"),
            }
            let ui = &mut self.ui;
            if let Some(w) = &mut self.window {
                w.on_ocr_result(ui, outcome.id, outcome.result);
            }
        }
    }

    /// 손쓸 수 없는 일을 알린다. **우리가 그리는 창**이다 — 편집 창과
    /// 같은 모양이어야 한다(`qc_ui::modal`).
    fn alert(&mut self, title: &str, text: &str) {
        qc_error!("{title}: {text}");
        let fonts = self.fonts.clone();
        let over = self.window.as_ref().map(|w| w.window());
        qc_ui::modal::message(&mut self.ui, &fonts, over, title, text, true);
    }

    fn shutdown(&mut self) {
        qc_info!("quriEditor 종료");
        // 마지막으로 쥐고 있던 도구·색을 흘리지 않는다. 창을 끄기 직전에
        // 바꾼 것이 여기까지 남아 있을 수 있다.
        if let Some(p) = self.window.as_mut().and_then(|w| w.final_prefs()) {
            self.send_prefs(p);
        }
        self.saves.flush_and_stop();
        self.drain_saves();
        self.ui.flush_clipboard_on_exit();
        if let Some(w) = self.window.take() {
            self.ui.destroy_window(w.window());
        }
        self.ui.flush();
    }
}
