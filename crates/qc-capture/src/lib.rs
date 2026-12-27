//! 화면 캡처 엔진 — 두 OS 를 한 모양으로 덮는다.
//!
//! | | 화면을 읽는 법 | 가려진 창 한 장 | 가속 화면이 검게 나오는 문제 |
//! |---|---|---|---|
//! | X11 | 루트 창의 `GetImage` (MIT-SHM / XGetImage) | XComposite | **생기지 않는다** |
//! | Windows | WGC → DXGI 중복화 → GDI | WGC | 이것 때문에 3단 폴백이 있다 |
//!
//! 갈리는 축이 서로 다르다. X11 에서는 루트 창의 `GetImage` 가 이미 합성이
//! 끝난 프레임버퍼를 주므로 "무엇을 읽나"로 갈릴 일이 없고, **픽셀을 나르는
//! 속도**(MIT-SHM 이냐 아니냐)로 갈린다. Windows 는 반대로 읽는 방법 자체가
//! 셋이고 그중 둘은 환경에 따라 아예 막힌다.
//!
//! 그래서 공유하는 것은 **엔진 안쪽이 아니라 바깥 모양**이다 — 무엇을 찍고,
//! 무엇을 돌려받고, 창을 어떻게 가리키는지.
//!
//! ## 연결을 왜 `Ui` 에서 받나
//!
//! [`Capture::new`] 가 [`qc_ui::Ui`] 를 받는다. X11 에서 **UI 와 캡처가 같은
//! X 연결을 써야 하기 때문이다** — 연결을 둘로 두면 화면을 얼리고(UI) 그
//! 화면을 읽는(캡처) 두 일의 순서가 서버에서 보장되지 않는다. 영역 선택이
//! "얼린 화면" 위에서 이뤄지는 설계라 그 틈이 있으면 안 된다.
//!
//! Windows 에는 그런 제약이 없지만, 거기서도 D3D 장치를 한 벌만 두는 편이
//! 낫다. 어느 쪽이든 **연결 없는 자유 함수로는 둘 수 없다**는 결론은 같다.

pub mod types;

pub use qc_core::image::BackendKind;
pub use types::{
    monitor_at, CaptureOptions, CaptureResult, CaptureTarget, MonitorInfo, WindowHandle,
    WindowInfo,
};

use qc_core::image::{CpuImage, Rect};

/// 캡처 엔진 하나. `Ui` 가 쥔 연결 위에 올라앉는다.
pub struct Capture {
    inner: imp::Imp,
}

impl Capture {
    pub fn new(ui: &qc_ui::Ui) -> Result<Capture, String> {
        Ok(Capture { inner: imp::Imp::new(ui)? })
    }

    // --- 모니터 ---------------------------------------------------------

    pub fn monitors(&self) -> &[MonitorInfo] {
        self.inner.monitors()
    }

    pub fn refresh_monitors(&mut self) {
        self.inner.refresh_monitors();
    }

    /// 모니터 구성이 바뀌면 알려 달라고 등록한다. 한 번만 부른다.
    pub fn watch_monitor_changes(&self) {
        self.inner.watch_monitor_changes();
    }

    // --- 찍기 -----------------------------------------------------------

    /// 모든 모니터를 아우르는 가상 화면 전체.
    pub fn capture_virtual(&mut self, opts: CaptureOptions) -> Result<CaptureResult, String> {
        self.inner.capture(CaptureTarget::Virtual, opts)
    }

    pub fn capture_monitor(
        &mut self,
        index: usize,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.inner.capture(CaptureTarget::Monitor(index), opts)
    }

    pub fn capture_monitor_at_pointer(
        &mut self,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.inner.capture(CaptureTarget::MonitorAtPointer, opts)
    }

    pub fn capture_region(
        &mut self,
        rect: Rect,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.inner.capture(CaptureTarget::Region(rect), opts)
    }

    pub fn capture_window(
        &mut self,
        window: WindowHandle,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.inner.capture_window(window, opts)
    }

    pub fn capture(
        &mut self,
        target: CaptureTarget,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        self.inner.capture(target, opts)
    }

    // --- 창 알아보기 ----------------------------------------------------

    /// 커서 아래 창. 영역 선택 중에 창을 자동으로 인식하는 데 쓴다.
    pub fn window_at(
        &self,
        x: i32,
        y: i32,
        exclude: &[WindowHandle],
    ) -> Option<WindowInfo> {
        self.inner.window_at(x, y, exclude)
    }

    /// 보이는 창 전부, **아래에서 위 순서로.**
    pub fn visible_windows(&self, exclude: &[WindowHandle]) -> Vec<WindowInfo> {
        self.inner.visible_windows(exclude)
    }

    /// 활성 창. 없으면 커서 아래 창.
    pub fn active_or_pointer_window(&self, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        self.inner.active_or_pointer_window(exclude)
    }

    pub fn describe_window(&self, window: WindowHandle) -> Option<WindowInfo> {
        self.inner.describe_window(window)
    }

    pub fn window_title(&self, window: WindowHandle) -> String {
        self.inner.describe_window(window).map(|w| w.title).unwrap_or_default()
    }

    pub fn find_by_title(&self, needle: &str) -> Option<WindowInfo> {
        self.inner.find_by_title(needle)
    }

    // --- 그 밖 -----------------------------------------------------------

    /// 커서를 그림 위에 얹는다. `origin` 은 그림 왼쪽 위의 화면 좌표.
    ///
    /// 얼린 화면에서 영역을 오려 낸 뒤에 부른다 — 얼릴 때 커서를 넣으면
    /// 돋보기가 가리기 때문에 그때는 빼 두고, 오려 낸 다음에 얹는다.
    pub fn composite_cursor(&self, image: &mut CpuImage, origin: (i32, i32)) -> bool {
        self.inner.composite_cursor(image, origin)
    }

    /// 이 자리에서 사람에게 할 말. 멀쩡하면 `None`.
    ///
    /// 「Wayland 라서 검게 찍힌다」는 말은 이제 **포털이 없을 때만** 맞다.
    /// 세션 종류만 보고 말하면 멀쩡히 돌고 있는 자리에 겁을 준다.
    pub fn session_note(&self) -> Option<&'static str> {
        self.inner.session_note()
    }

    /// 쓸 수 있는 백엔드 목록. 진단 CLI 가 쓴다.
    pub fn available_backends(&self) -> Vec<BackendKind> {
        self.inner.available_backends()
    }

    /// 이만큼 조용했으면 캡처용 버퍼를 돌려준다.
    ///
    /// 트레이에 종일 떠 있는 프로그램이라 쓰지 않는 8MB 를 쥐고 있을 이유가
    /// 없다. 오랜만에 다시 쓰면 그만큼 더 든다 — 의도한 교환이다.
    pub fn release_idle_resources(&mut self, idle: std::time::Duration) -> bool {
        self.inner.release_idle_resources(idle)
    }

    /// 위 반납이 일어날 시각. 메인 루프가 그때 한 번 깨어난다.
    pub fn idle_release_at(&self, idle: std::time::Duration) -> Option<std::time::Instant> {
        self.inner.idle_release_at(idle)
    }
}

#[cfg(unix)]
mod portal;
#[cfg(unix)]
#[path = "unix.rs"]
mod imp;
#[cfg(unix)]
mod x11;

/// X 서버 쪽 자세한 사정. **진단 CLI 만 쓴다.**
///
/// 중립 API 로 덮지 않은 유일한 자리다. 픽셀 배치와 확장 유무는 "무엇이 왜
/// 느린가" 를 알아내는 값이고, 그 답이 OS 마다 전혀 다른 말로 나온다 —
/// 억지로 한 모양으로 맞추면 양쪽 다 쓸모가 없어진다.
#[cfg(unix)]
pub mod x11_diag {
    pub use crate::x11::composite::compositor_running;
    pub use crate::x11::monitor::{randr_version, ui_scale};
}

#[cfg(windows)]
#[path = "win/mod.rs"]
mod imp;
