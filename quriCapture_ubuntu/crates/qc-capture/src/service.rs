//! 캡처 한 번을 끝까지 책임지는 곳. 백엔드를 고르고, 실패하면 다음 것으로
//! 넘어가고, 커서를 얹고, 걸린 시간을 적는다.
//!
//! ## 파이프라인
//!
//! ```text
//! 단축키 입력
//!    ↓
//! [1] 화면 전체를 한 번에 스냅샷 (모든 모니터)
//!    ↓  CpuImage (RGBA8)
//! [2] 그 스냅샷을 배경으로 전체화면 오버레이 — "화면이 얼어붙은" 상태
//!    ↓   · 화면이 움직이지 않으므로 영상 재생 중에도 원하는 프레임을 고른다
//!    ↓   · 돋보기 · 색 추출 · 창 자동 인식이 전부 가능해진다
//! [3] 사용자가 영역/창 선택
//!    ↓
//! [4] 그 영역만 오려 낸다 (이미 CPU에 있으므로 복사뿐)
//!    ↓
//! [5] 편집 / 클립보드 / 파일 저장
//! ```
//!
//! Windows 판과 한 군데가 다르다. 저쪽은 캡처 결과가 GPU 텍스처로 남아
//! 오버레이가 그대로 그리고 영역이 정해진 뒤에야 CPU로 내렸다. 여기서는
//! 처음부터 CPU 메모리로 받는다 — X11에서 "GPU에 둔 채로"에 해당하는 길이
//! GLX/EGL 컨텍스트를 들고 다니는 것인데, 1920×1080 한 장을 공유 메모리로
//! 받는 데 2~4ms밖에 안 드는 것과 견주면 값을 못 한다.

use x11rb::protocol::xproto::Window;

use qc_core::common::Stopwatch;
use qc_core::{qc_debug, qc_info, qc_warn};

use crate::backend::{CaptureBackend, GetImageBackend, ShmBackend};
use qc_core::image::{BackendKind, CaptureTarget, CpuImage, Rect};
use qc_ui::x11::{SharedX11, X11};
use super::{composite, cursor, monitor, window_detector};

#[derive(Clone, Copy, Debug)]
pub struct CaptureOptions {
    pub include_cursor: bool,
    /// 어떤 백엔드를 쓸지 못 박는다. 검증 CLI의 `--backend` 옵션용.
    pub force_backend: Option<BackendKind>,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self { include_cursor: false, force_backend: None }
    }
}

pub struct CaptureResult {
    pub image: CpuImage,
    /// 이 이미지가 화면 어디를 덮는지.
    pub rect: Rect,
    pub backend: BackendKind,
    /// 창 캡처에서 합성 관리자가 없어 화면을 오려 냈을 때처럼, 결과가
    /// 기대와 다를 수 있는 경우에 이유를 적어 둔다.
    pub caveat: Option<String>,
    pub elapsed_ms: f64,
    pub timings: String,
}

pub struct CaptureService {
    x11: SharedX11,
    shm: ShmBackend,
    getimage: GetImageBackend,
    /// SHM이 한 번 실패하면 그 뒤로는 묻지 않는다. 실패하는 환경에서는
    /// 매번 실패하는데, 그때마다 왕복 한 번을 버리는 것은 아깝다.
    shm_broken: bool,
    /// 마지막 캡처 시각. 유휴 자원 반납 판단에 쓴다.
    last_capture: Option<std::time::Instant>,
    monitors: Vec<monitor::MonitorInfo>,
}

impl CaptureService {
    pub fn new(x11: SharedX11) -> Self {
        let monitors = monitor::enumerate(&x11);
        Self {
            x11,
            shm: ShmBackend::new(),
            getimage: GetImageBackend,
            shm_broken: false,
            last_capture: None,
            monitors,
        }
    }

    /// 한동안 캡처가 없었으면 공유 메모리를 돌려준다.
    ///
    /// 1920×1080 한 장 분량(8MB)을 쥐고 있는데, 트레이에 종일 떠 있는
    /// 프로그램에서 그 값은 작지 않다. 다음 캡처 때 다시 잡느라 1ms쯤 더
    /// 들지만, 오랜만에 쓰는 한 번에 1ms는 체감되지 않는다. 의도한 교환이다.
    ///
    /// 돌려줬으면 `true`.
    pub fn release_idle_resources(&mut self, idle: std::time::Duration) -> bool {
        let Some(last) = self.last_capture else { return false };
        if last.elapsed() < idle {
            return false;
        }
        self.last_capture = None;
        if self.shm.release(&self.x11) {
            qc_debug!("유휴 자원 반납 — 캡처용 공유 메모리를 돌려줬습니다");
            return true;
        }
        false
    }

    /// 유휴 반납이 일어날 시각. 반납할 것이 없으면 `None`.
    pub fn idle_release_at(&self, idle: std::time::Duration) -> Option<std::time::Instant> {
        self.last_capture.map(|t| t + idle)
    }

    pub fn x11(&self) -> &X11 { &self.x11 }
    pub fn shared(&self) -> SharedX11 { self.x11.clone() }

    pub fn monitors(&self) -> &[monitor::MonitorInfo] { &self.monitors }

    /// 모니터를 꽂거나 빼면 목록이 달라진다. 캡처 직전에 한 번 부른다.
    pub fn refresh_monitors(&mut self) {
        self.monitors = monitor::enumerate(&self.x11);
    }

    /// 쓸 수 있는 백엔드를 좋은 순서로.
    pub fn available_backends(&self) -> Vec<BackendKind> {
        let mut v = Vec::new();
        if self.x11.ext.shm && !self.shm_broken {
            v.push(BackendKind::Shm);
        }
        v.push(BackendKind::GetImage);
        if self.x11.ext.composite {
            v.push(BackendKind::Composite);
        }
        v
    }

    /// 드로어블에서 사각형 하나를 내려받는다. SHM을 먼저 해 보고, 안 되면
    /// XGetImage로 넘어간다.
    fn grab(&mut self, drawable: u32, rect: Rect, forced: Option<BackendKind>)
        -> Result<(CpuImage, BackendKind), String>
    {
        let want_shm = match forced {
            Some(BackendKind::GetImage) => false,
            Some(BackendKind::Shm) => true,
            _ => self.x11.ext.shm && !self.shm_broken,
        };

        self.last_capture = Some(std::time::Instant::now());

        if want_shm {
            match self.shm.capture(&self.x11, drawable, rect) {
                Ok(img) => return Ok((img, BackendKind::Shm)),
                Err(e) => {
                    if forced == Some(BackendKind::Shm) {
                        return Err(e);
                    }
                    qc_warn!("MIT-SHM 캡처 실패 — XGetImage로 넘어갑니다: {e}");
                    self.shm_broken = true;
                }
            }
        }
        let img = self.getimage.capture(&self.x11, drawable, rect)?;
        Ok((img, BackendKind::GetImage))
    }

    /// 화면 전체. 모니터를 여러 대 쓰면 전부 합친 한 장이다.
    pub fn capture_virtual(&mut self, opts: CaptureOptions) -> Result<CaptureResult, String> {
        let rect = self.x11.refresh_screen_size();
        self.capture_region(rect, opts)
    }

    /// 모니터 하나.
    pub fn capture_monitor(&mut self, index: usize, opts: CaptureOptions)
        -> Result<CaptureResult, String>
    {
        self.refresh_monitors();
        let m = self
            .monitors
            .get(index)
            .ok_or_else(|| format!("모니터 {index}번이 없습니다 (붙어 있는 것: {}대)", self.monitors.len()))?;
        self.capture_region(m.rect, opts)
    }

    /// 커서가 있는 모니터. 단축키로 "전체 화면"을 찍을 때 이쪽이다.
    pub fn capture_monitor_at_pointer(&mut self, opts: CaptureOptions)
        -> Result<CaptureResult, String>
    {
        self.refresh_monitors();
        let (px, py) = qc_ui::x11::pointer_position(&self.x11);
        let rect = monitor::monitor_at(&self.monitors, px, py)
            .map(|m| m.rect)
            .unwrap_or_else(|| self.x11.refresh_screen_size());
        self.capture_region(rect, opts)
    }

    /// 화면 좌표의 영역 하나.
    pub fn capture_region(&mut self, rect: Rect, opts: CaptureOptions)
        -> Result<CaptureResult, String>
    {
        let mut sw = Stopwatch::new();
        let screen = self.x11.refresh_screen_size();
        let clipped = rect.intersect(&screen);
        if clipped.is_empty() {
            return Err(format!("화면 밖의 영역입니다 ({rect}, 화면 {screen})"));
        }
        sw.lap("준비");

        let root = self.x11.root;
        let (mut image, backend) = self.grab(root, clipped, opts.force_backend)?;
        sw.lap("읽기");

        if opts.include_cursor {
            if cursor::composite_cursor(&self.x11, &mut image, (clipped.left, clipped.top)) {
                sw.lap("커서");
            }
        }

        Ok(self.finish(image, clipped, backend, None, sw))
    }

    /// 창 하나.
    ///
    /// 합성 관리자가 돌고 있으면 **가려져 있어도** 그 창만 온전히 나온다.
    /// 없으면 화면에서 그 자리를 오려 내므로 위에 덮인 창이 같이 들어오고,
    /// 그 사실을 `caveat`에 적어 돌려준다.
    pub fn capture_window(&mut self, window: Window, opts: CaptureOptions)
        -> Result<CaptureResult, String>
    {
        let mut sw = Stopwatch::new();
        let info = window_detector::describe(&self.x11, window)
            .ok_or_else(|| format!("창 0x{window:x}을(를) 찾지 못했습니다"))?;
        if info.rect.is_empty() {
            return Err(format!("창 0x{window:x}의 크기가 0입니다"));
        }
        sw.lap("창 찾기");

        // 1순위: 오프스크린 픽스맵
        if opts.force_backend != Some(BackendKind::GetImage)
            && opts.force_backend != Some(BackendKind::Shm)
        {
            // 픽스맵이 X11을 빌려 가므로 Arc를 먼저 복제해 둔다. 그래야
            // 아래에서 self를 가변으로 빌려 grab을 부를 수 있다.
            let x11 = self.x11.clone();
            if let Some(pixmap) = composite::name_window_pixmap(&x11, window) {
                let local = pixmap.to_local(info.rect);
                if !local.is_empty() {
                    let drawable = pixmap.drawable();
                    let origin = pixmap.origin;
                    // 픽스맵을 떨어뜨리기 전에 다 읽어야 한다.
                    let grabbed = self.grab(drawable, local, opts.force_backend);
                    drop(pixmap);
                    match grabbed {
                        Ok((mut image, _)) => {
                            sw.lap("픽스맵 읽기");
                            if opts.include_cursor {
                                let _ = cursor::composite_cursor(
                                    &self.x11,
                                    &mut image,
                                    (origin.0 + local.left, origin.1 + local.top),
                                );
                                sw.lap("커서");
                            }
                            return Ok(self.finish(
                                image,
                                info.rect,
                                BackendKind::Composite,
                                None,
                                sw,
                            ));
                        }
                        Err(e) => {
                            qc_warn!("창 픽스맵을 읽지 못했습니다 — 화면에서 오려 냅니다: {e}");
                        }
                    }
                }
            }
        }

        // 2순위: 화면에서 그 자리를 오려 낸다.
        let caveat = if composite::compositor_running(&self.x11) {
            None
        } else {
            Some(
                "합성 관리자가 없어 화면에서 오려 냈습니다 — 위에 덮인 창이 같이 들어갈 수 있습니다"
                    .to_string(),
            )
        };
        let mut result = self.capture_region(info.rect, opts)?;
        result.caveat = caveat;
        Ok(result)
    }

    /// 요청 하나를 그대로 처리한다. 검증 CLI와 앱이 같은 입구를 쓴다.
    pub fn capture(&mut self, target: CaptureTarget, opts: CaptureOptions)
        -> Result<CaptureResult, String>
    {
        match target {
            CaptureTarget::Virtual => self.capture_virtual(opts),
            CaptureTarget::Monitor(i) => self.capture_monitor(i, opts),
            CaptureTarget::Region(r) => self.capture_region(r, opts),
            CaptureTarget::Window(w) => self.capture_window(w, opts),
        }
    }

    fn finish(
        &self,
        image: CpuImage,
        rect: Rect,
        backend: BackendKind,
        caveat: Option<String>,
        mut sw: Stopwatch,
    ) -> CaptureResult {
        sw.lap("마무리");
        let elapsed_ms = sw.total_ms();
        let timings = sw.summary();
        qc_debug!("캡처 {rect} [{}] {timings}", backend.name());
        if let Some(c) = &caveat {
            qc_info!("캡처 참고: {c}");
        }
        CaptureResult { image, rect, backend, caveat, elapsed_ms, timings }
    }
}
