//! X11 캡처 백엔드.
//!
//! Windows 판은 WGC → DXGI 중복화 → GDI 세 단으로 폴백한다. X11 에서는 그
//! 구조가 필요 없다 — 루트 창의 `GetImage` 가 이미 합성이 끝난 프레임버퍼를
//! 주기 때문이다. 대신 다른 축으로 갈라진다.
//!
//! | 무엇을 가르나 | Windows | X11 |
//! |---|---|---|
//! | 가속 화면이 검게 나오는 문제 | WGC vs GDI | **생기지 않는다** |
//! | 픽셀을 나르는 속도 | (GPU 에 둔다) | MIT-SHM vs XGetImage |
//! | 가려진 창 한 장 | WGC | XComposite |
//!
//! X 연결과 픽셀 배치 변환은 `qc_ui::x11` 에서 가져다 쓴다 — 편집기의 X11
//! 백엔드와 같은 연결 코드를 두 벌 두지 않으려는 것이다.

pub mod backend;
pub mod composite;
pub mod cursor;
pub mod monitor;
pub mod service;
pub mod window_detector;

use qc_core::image::{BackendKind, CpuImage};
use qc_ui::x11::SharedX11;

use crate::types::{CaptureOptions, CaptureResult, CaptureTarget, MonitorInfo, WindowHandle, WindowInfo};

pub struct Imp {
    x11: SharedX11,
    service: service::CaptureService,
}

impl Imp {
    pub fn new(ui: &qc_ui::Ui) -> Result<Imp, String> {
        // **`Ui` 가 쓰는 그 연결이다.** 둘로 두면 화면을 얼리고 그 화면을
        // 읽는 두 일의 순서가 서버에서 보장되지 않는다.
        let x11 = ui.x11();
        let service = service::CaptureService::new(x11.clone());
        Ok(Imp { x11, service })
    }

    /// 쓰고 있는 X 연결. Wayland 판이 커서 자리를 물어보는 데 쓴다.
    pub fn x11(&self) -> &SharedX11 {
        &self.x11
    }

    pub fn monitors(&self) -> &[MonitorInfo] {
        self.service.monitors()
    }

    pub fn refresh_monitors(&mut self) {
        self.service.refresh_monitors();
    }

    pub fn watch_monitor_changes(&self) {
        monitor::select_change_events(&self.x11);
    }

    pub fn capture(
        &mut self,
        target: CaptureTarget,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.service.capture(target, opts)
    }

    pub fn capture_window(
        &mut self,
        window: WindowHandle,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.service.capture_window(window.0 as u32, opts)
    }

    pub fn window_at(&self, x: i32, y: i32, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        window_detector::window_at(&self.x11, x, y, &raw(exclude))
    }

    pub fn visible_windows(&self, exclude: &[WindowHandle]) -> Vec<WindowInfo> {
        window_detector::visible_windows(&self.x11, &raw(exclude))
    }

    pub fn active_or_pointer_window(&self, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        window_detector::active_or_pointer_window(&self.x11, &raw(exclude))
    }

    pub fn describe_window(&self, window: WindowHandle) -> Option<WindowInfo> {
        window_detector::describe(&self.x11, window.0 as u32)
    }

    pub fn find_by_title(&self, needle: &str) -> Option<WindowInfo> {
        window_detector::find_by_title(&self.x11, needle)
    }

    pub fn composite_cursor(&self, image: &mut CpuImage, origin: (i32, i32)) -> bool {
        cursor::composite_cursor(&self.x11, image, origin)
    }

    pub fn available_backends(&self) -> Vec<BackendKind> {
        self.service.available_backends()
    }

    pub fn release_idle_resources(&mut self, idle: std::time::Duration) -> bool {
        self.service.release_idle_resources(idle)
    }

    pub fn idle_release_at(&self, idle: std::time::Duration) -> Option<std::time::Instant> {
        self.service.idle_release_at(idle)
    }
}

/// 중립 핸들을 X11 창 번호로. 안쪽 코드는 `Window`(32비트)로 돈다.
fn raw(list: &[WindowHandle]) -> Vec<u32> {
    list.iter().map(|w| w.0 as u32).collect()
}
