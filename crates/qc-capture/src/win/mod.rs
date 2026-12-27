//! Windows 캡처 백엔드 — **3단 폴백.**
//!
//! ```text
//!   WGC            가속 화면도 제대로 · 가려진 창도 온전히 · 1803 이상
//!    ↓ 못 쓰면
//!   DXGI 중복화    모니터 단위 · 창 하나는 못 찍는다 · Windows 8 이상
//!    ↓ 못 쓰면
//!   GDI BitBlt     어디서나 돈다 · 가속 화면이 검게 나온다
//! ```
//!
//! X11 쪽에는 이 구조가 없다. 거기서는 루트 창의 `GetImage` 가 이미 합성된
//! 프레임버퍼를 주므로 "가속 화면이 검게 나오는" 문제 자체가 생기지 않는다
//! (`x11/mod.rs` 머리말). 이 폴백은 Windows 에만 있는 문제에 대한 답이다.
//!
//! ## 여러 모니터를 어떻게 잇나
//!
//! WGC 와 DXGI 는 **모니터 하나**가 단위다. 가상 화면 전체나 모니터 경계를
//! 걸친 영역을 찍으려면 모니터마다 한 번씩 받아 이어 붙인다. GDI 는 가상
//! 화면 좌표를 그대로 받으므로 한 번에 끝난다 — 그래서 GDI 로 내려가면
//! 오히려 호출이 줄어든다.

mod cursor;
mod d3d;
mod dxgi;
mod gdi;
pub mod monitor;
mod wgc;
pub mod window_detector;

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTONEAREST};

use qc_core::common::Stopwatch;
use qc_core::image::{BackendKind, CpuImage, Rect};
use qc_core::{qc_debug, qc_info, qc_warn};

use crate::types::{
    CaptureOptions, CaptureResult, CaptureTarget, MonitorInfo, WindowHandle, WindowInfo,
};

/// 실패한 백엔드를 **다시 물어보기까지** 기다리는 시간.
///
/// 전에는 `bool` 한 칸이었다. 한 번 실패하면 프로세스가 끝날 때까지 다시
/// 묻지 않았는데, 트레이에 **며칠씩** 떠 있는 프로그램에서 그것은 곧
/// "한 번 삐끗하면 그날 내내 GDI" 다 — 가속 화면이 검게 나오는 그 GDI.
///
/// 그런데 실패는 대개 **지나간다.** UAC 대화상자와 잠금 화면이 떠 있는
/// 동안, 다른 프로그램이 중복화를 쥐고 있는 동안, 드라이버가 리셋되는
/// 동안, 원격 세션을 다시 붙이는 동안이 그렇다. 그래서 실패한 **시각**을
/// 적어 두고 이만큼 지나면 다시 묻는다.
///
/// 길이는 두 값 사이의 절충이다. 짧으면 정말 안 되는 환경에서 캡처마다
/// 500ms 를 버리고, 길면 지나간 고장을 오래 들고 있는다.
const RETRY_AFTER: Duration = Duration::from_secs(20);

pub struct Imp {
    /// D3D11 장치 한 벌. WGC 와 DXGI 가 함께 쓴다. 못 만들면 `None` —
    /// 그때는 GDI 만 남는다.
    d3d: Option<d3d::D3d>,
    /// WGC 를 쓸 수 있나. 실행할 때 한 번만 묻는다.
    wgc_ok: bool,
    /// 마지막으로 실패한 시각. **깃발이 아니라 시각인 까닭은**
    /// [`RETRY_AFTER`] 에 적어 두었다.
    wgc_failed: Option<Instant>,
    dxgi_failed: Option<Instant>,
    monitors: Vec<MonitorInfo>,
    last_capture: Option<Instant>,
}

/// 그 실패가 아직 "최근" 인가.
fn still_sore(at: Option<Instant>) -> bool {
    at.is_some_and(|t| t.elapsed() < RETRY_AFTER)
}

impl Imp {
    pub fn new(_ui: &qc_ui::Ui) -> Result<Imp, String> {
        // Windows 에는 "같은 연결을 써야 한다" 는 제약이 없다. 그래도
        // `Ui` 를 받는 것은 두 OS 의 모양을 맞추기 위해서다 (`lib.rs` 머리말).
        let d3d = match d3d::D3d::new() {
            Ok(d) => Some(d),
            Err(e) => {
                qc_warn!("{e} — GDI 로만 찍습니다 (가속 화면이 검게 나올 수 있습니다)");
                None
            }
        };
        let wgc_ok = d3d.is_some() && wgc::is_supported();
        if !wgc_ok && d3d.is_some() {
            qc_info!("이 Windows 판에는 WGC 가 없습니다 — DXGI 중복화로 갑니다");
        }

        Ok(Imp {
            d3d,
            wgc_ok,
            wgc_failed: None,
            dxgi_failed: None,
            monitors: monitor::enumerate(),
            last_capture: None,
        })
    }

    pub fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    pub fn refresh_monitors(&mut self) {
        self.monitors = monitor::enumerate();
        // 화면 구성이 바뀌는 순간은 **WGC 와 중복화가 가장 잘 깨지는
        // 자리**다(해상도 변경 · 모니터 뽑기 · 원격 세션 재접속). 그래서
        // 바로 전에 실패했더라도 여기서는 지난 일로 친다 — 지금은 다시
        // 될 가능성이 크다.
        self.wgc_failed = None;
        self.dxgi_failed = None;
    }

    /// X11 쪽은 RandR 에 알림을 신청한다. Windows 는 `WM_DISPLAYCHANGE` 가
    /// 창 층으로 알아서 오므로 여기서 할 일이 없다 — 그 알림을 받은
    /// 부르는 쪽이 [`Self::refresh_monitors`] 를 부른다.
    pub fn watch_monitor_changes(&self) {}

    // -----------------------------------------------------------------------
    // 찍기
    // -----------------------------------------------------------------------

    pub fn capture(
        &mut self,
        target: CaptureTarget,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        let rect = match target {
            CaptureTarget::Virtual => monitor::virtual_screen(),
            CaptureTarget::Monitor(i) => {
                self.monitors.get(i).map(|m| m.rect).ok_or(format!("{i}번 모니터가 없습니다"))?
            }
            CaptureTarget::MonitorAtPointer => {
                let (x, y) = monitor::pointer_position();
                crate::types::monitor_at(&self.monitors, x, y)
                    .map(|m| m.rect)
                    .unwrap_or_else(monitor::virtual_screen)
            }
            CaptureTarget::Region(r) => r,
            CaptureTarget::Window(w) => return self.capture_window(w, opts),
        };
        self.capture_rect(rect, opts)
    }

    fn capture_rect(
        &mut self,
        rect: Rect,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        let mut watch = Stopwatch::new();
        if rect.width() <= 0 || rect.height() <= 0 {
            return Err("빈 영역입니다".into());
        }

        let (mut image, backend) = self.grab(rect, opts.force_backend)?;
        watch.lap("읽기");

        // 세 백엔드를 다 거치고도 검으면 **그림이 없는 것이다.** 조용히
        // 넘기면 사용자가 새까만 파일을 받아 들고 왜 그런지 알 길이 없다.
        let blank = image.is_blank();
        if blank {
            qc_warn!(
                "찍은 그림이 전부 검습니다 ({}) — 보호된 화면(DRM)이거나                  모니터가 꺼져 있거나 잠금 화면일 수 있습니다",
                backend.name()
            );
        }

        if opts.include_cursor {
            cursor::composite_cursor(&mut image, (rect.left, rect.top));
            watch.lap("커서");
        }
        self.last_capture = Some(Instant::now());

        Ok(CaptureResult {
            image,
            rect,
            backend,
            caveat: if blank {
                Some("찍은 그림이 전부 검습니다 — 보호된 화면(DRM)이거나 모니터가 꺼져 있을 수 있습니다".into())
            } else {
                caveat_for(backend)
            },
            elapsed_ms: watch.total_ms(),
            timings: watch.summary(),
        })
    }

    pub fn capture_window(
        &mut self,
        window: WindowHandle,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        let mut watch = Stopwatch::new();
        let hwnd = HWND(window.0 as *mut core::ffi::c_void);
        let info = window_detector::describe(window).ok_or("그 창을 찾지 못했습니다")?;

        // 최소화된 창에는 그릴 것이 없다. 화면 좌표도 (-32000,-32000) 으로
        // 치워져 있어서, 모르고 오려 내면 **검정 네모**가 나온다. 그 그림을
        // 저장해 주는 것보다 왜 안 되는지 말하는 편이 낫다.
        if window_detector::is_minimized(window) {
            return Err("최소화된 창입니다 — 복원한 뒤 다시 찍어 주세요".into());
        }

        // WGC 만 창 하나를 제대로 찍는다 — 가려진 부분까지 온전히 나온다.
        let mut refused = false;
        if self.wgc_usable(opts.force_backend) {
            // `with_d3d` 를 쓰지 않는 것은 실패 까닭이 글자가 아니라
            // [`wgc::WindowFail`] 이기 때문이다. 둘을 갈라야 한다.
            let got = match self.d3d.as_mut() {
                Some(d) => wgc::capture_window(d, hwnd),
                None => Err(wgc::WindowFail::Broken("D3D11 장치가 없습니다".into())),
            };
            match got {
                // 받긴 받았는데 검정 한 장이다. 창이 정말 새까말 수도
                // 있지만, 그 경우 화면에서 오려 낸 것도 똑같이 새까말
                // 뿐이라 손해가 없다. 조용히 검은 그림을 내주는 쪽이 더
                // 나쁘다.
                Ok(image) if opts.force_backend.is_none() && image.is_blank() => {
                    qc_warn!("WGC 가 이 창을 검정 한 장으로 줬습니다 — 화면에서 오려 냅니다");
                    refused = true;
                }
                Ok(mut image) => {
                    watch.lap("WGC");
                    if opts.include_cursor {
                        cursor::composite_cursor(&mut image, (info.rect.left, info.rect.top));
                        watch.lap("커서");
                    }
                    self.last_capture = Some(Instant::now());
                    return Ok(CaptureResult {
                        image,
                        rect: info.rect,
                        backend: BackendKind::Wgc,
                        caveat: None,
                        elapsed_ms: watch.total_ms(),
                        timings: watch.summary(),
                    });
                }
                // **이 창만의 문제다.** WGC 는 그대로 둔다 — 여기서 접으면
                // 그 뒤의 모든 화면 캡처가 DXGI·GDI 로 내려간다.
                Err(wgc::WindowFail::Refused(why)) => {
                    qc_info!("{why} — 화면에서 오려 냅니다");
                    refused = true;
                }
                Err(wgc::WindowFail::Broken(e)) => {
                    qc_warn!("WGC 로 창을 찍지 못했습니다: {e}");
                    self.wgc_failed = Some(Instant::now());
                }
            }
        }

        // 남은 길은 화면에서 그 자리를 오려 내는 것뿐이다. **위에 덮인 창이
        // 같이 들어온다.** 그래서 그대로 넘기지 않고 이유를 적어 돌려준다 —
        // 부르는 쪽이 로그에 남긴다.
        let mut r = self.capture_rect(info.rect, opts)?;
        r.caveat = Some(if refused {
            "이 창은 WGC 가 받지 않아 화면에서 오려 냈습니다 — 위에 덮인 창이 같이 들어갑니다"
                .into()
        } else {
            "WGC 를 쓸 수 없어 화면에서 오려 냈습니다 — 위에 덮인 창이 같이 들어갑니다".into()
        });
        Ok(r)
    }

    /// 3단 폴백. 성공한 백엔드를 함께 돌려준다.
    fn grab(
        &mut self,
        rect: Rect,
        forced: Option<BackendKind>,
    ) -> Result<(CpuImage, BackendKind), String> {
        // 1. WGC — 모니터마다 한 번씩 받아 이어 붙인다.
        if self.wgc_usable(forced) {
            match self.compose(rect, BackendKind::Wgc) {
                // **검정 한 장은 성공이 아니다.** 백엔드가 오류 대신
                // 빈 프레임을 주는 길이 실제로 있었다(`dxgi.rs` 머리말).
                // 화면이 정말 검을 수도 있으므로 백엔드를 접지는 않고,
                // 이번 한 번만 다음 길로 내려가 본다.
                //
                // 백엔드를 못 박았으면(검증 CLI) 그대로 돌려준다 — 거기서는
                // "이 백엔드가 검정을 준다" 가 곧 보고 싶은 결과다.
                Ok(img) if forced.is_none() && img.is_blank() => {
                    qc_warn!("WGC 가 검정 한 장을 줬습니다 — DXGI 중복화로 다시 해 봅니다");
                }
                Ok(img) => return Ok((img, BackendKind::Wgc)),
                Err(e) => {
                    qc_warn!("WGC 가 실패해 DXGI 중복화로 갑니다: {e}");
                    self.wgc_failed = Some(Instant::now());
                }
            }
        }

        // 2. DXGI 중복화
        if self.dxgi_usable(forced) {
            match self.compose(rect, BackendKind::DxgiDupl) {
                Ok(img) if forced.is_none() && img.is_blank() => {
                    qc_warn!("DXGI 중복화가 검정 한 장을 줬습니다 — GDI 로 다시 해 봅니다");
                }
                Ok(img) => return Ok((img, BackendKind::DxgiDupl)),
                Err(e) => {
                    qc_warn!("DXGI 중복화가 실패해 GDI 로 갑니다: {e}");
                    self.dxgi_failed = Some(Instant::now());
                }
            }
        }

        // 3. GDI — 가상 화면 좌표를 그대로 받으므로 한 번이면 된다.
        if forced.is_some() && forced != Some(BackendKind::Gdi) {
            return Err("못 박은 백엔드를 쓸 수 없습니다".into());
        }
        let img = gdi::grab(rect)?;
        Ok((img, BackendKind::Gdi))
    }

    /// 모니터마다 한 번씩 받아 `rect` 크기 한 장으로 이어 붙인다.
    ///
    /// **한 조각이라도 빠지면 통째로 실패로 본다.** 빠진 자리는 검게
    /// 남는데, 그것을 성공으로 돌려주면 "모니터 하나만 새까만 그림" 이
    /// 사용자에게 간다. 다음 백엔드에 맡기는 편이 낫다 — 특히 GDI 는
    /// 가상 화면을 한 번에 읽으므로 모니터별로 깨질 일이 없다.
    fn compose(&mut self, rect: Rect, backend: BackendKind) -> Result<CpuImage, String> {
        let mut out = CpuImage::new(rect.width() as u32, rect.height() as u32);

        // 모니터 목록을 복사해 둔다 — 아래에서 `self` 를 다시 빌려야 한다.
        let areas: Vec<Rect> = self
            .monitors
            .iter()
            .map(|m| m.rect)
            .filter(|r| !r.intersect(&rect).is_empty())
            .collect();

        if areas.is_empty() {
            return Err("겹치는 모니터가 없습니다".into());
        }

        for area in areas {
            let piece = match backend {
                BackendKind::Wgc => {
                    let hmon = monitor_handle(area);
                    self.with_d3d(|d| wgc::capture_monitor(d, hmon))
                }
                BackendKind::DxgiDupl => self.with_d3d(|d| {
                    let dupl = dxgi::Duplication::for_rect(d, area)?;
                    dupl.grab(d)
                }),
                _ => Err("이 백엔드는 이어 붙이지 않는다".into()),
            };

            match piece {
                Ok(img) => blit(&mut out, rect, &img, area),
                Err(e) => {
                    qc_debug!("{} 모니터 {} 를 못 받았습니다: {e}", backend.name(), area);
                    return Err(format!("모니터 {area} 를 못 받았습니다: {e}"));
                }
            }
        }

        Ok(out)
    }

    fn wgc_usable(&self, forced: Option<BackendKind>) -> bool {
        match forced {
            Some(BackendKind::Wgc) => self.wgc_ok,
            Some(_) => false,
            None => self.wgc_ok && !still_sore(self.wgc_failed),
        }
    }

    fn dxgi_usable(&self, forced: Option<BackendKind>) -> bool {
        match forced {
            Some(BackendKind::DxgiDupl) => self.d3d.is_some(),
            Some(_) => false,
            None => self.d3d.is_some() && !still_sore(self.dxgi_failed),
        }
    }

    fn with_d3d<T>(
        &mut self,
        f: impl FnOnce(&mut d3d::D3d) -> Result<T, String>,
    ) -> Result<T, String> {
        let d = self.d3d.as_mut().ok_or("D3D11 장치가 없습니다")?;
        f(d)
    }

    // -----------------------------------------------------------------------
    // 창 알아보기 · 그 밖
    // -----------------------------------------------------------------------

    pub fn window_at(&self, x: i32, y: i32, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        window_detector::window_at(x, y, exclude)
    }

    pub fn visible_windows(&self, exclude: &[WindowHandle]) -> Vec<WindowInfo> {
        window_detector::visible_windows(exclude)
    }

    pub fn active_or_pointer_window(&self, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        window_detector::active_or_pointer_window(exclude)
    }

    pub fn describe_window(&self, window: WindowHandle) -> Option<WindowInfo> {
        window_detector::describe(window)
    }

    pub fn find_by_title(&self, needle: &str) -> Option<WindowInfo> {
        window_detector::find_by_title(needle)
    }

    pub fn composite_cursor(&self, image: &mut CpuImage, origin: (i32, i32)) -> bool {
        cursor::composite_cursor(image, origin)
    }

    /// Windows 에는 세션이 갈릴 일이 없다. 화면은 늘 읽힌다.
    pub fn session_note(&self) -> Option<&'static str> {
        None
    }

    pub fn available_backends(&self) -> Vec<BackendKind> {
        let mut v = Vec::new();
        if self.wgc_ok {
            v.push(BackendKind::Wgc);
        }
        if self.d3d.is_some() {
            v.push(BackendKind::DxgiDupl);
        }
        v.push(BackendKind::Gdi);
        v
    }

    pub fn release_idle_resources(&mut self, idle: std::time::Duration) -> bool {
        let Some(at) = self.last_capture else { return false };
        if at.elapsed() < idle {
            return false;
        }
        self.last_capture = None;
        // 장치는 두고 스테이징 텍스처만 놓는다. 장치를 다시 만드는 데
        // 10ms 넘게 들지만 스테이징은 1ms 도 안 든다 (`d3d.rs` 머리말).
        match self.d3d.as_mut() {
            Some(d) => d.release_staging(),
            None => false,
        }
    }

    pub fn idle_release_at(&self, idle: std::time::Duration) -> Option<Instant> {
        self.last_capture.map(|at| at + idle)
    }
}

/// 그 영역을 품은 모니터의 손잡이. 못 찾으면 가장 가까운 것.
fn monitor_handle(area: Rect) -> HMONITOR {
    let p = POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 };
    unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) }
}

/// 모니터 한 장(`src`, 화면 좌표 `src_area`)에서 `want` 와 겹치는 부분을
/// 결과 그림에 옮긴다.
fn blit(dst: &mut CpuImage, want: Rect, src: &CpuImage, src_area: Rect) {
    let hit = want.intersect(&src_area);
    if hit.is_empty() {
        return;
    }
    for y in hit.top..hit.bottom {
        let sy = (y - src_area.top) as u32;
        let dy = (y - want.top) as u32;
        if sy >= src.height || dy >= dst.height {
            continue;
        }
        let sx0 = (hit.left - src_area.left) as usize;
        let dx0 = (hit.left - want.left) as usize;
        let n = hit.width() as usize;
        if sx0 + n > src.width as usize || dx0 + n > dst.width as usize {
            continue;
        }
        let si = (sy as usize) * (src.stride as usize) + sx0 * 4;
        let di = (dy as usize) * (dst.stride as usize) + dx0 * 4;
        let (head, tail) = dst.pixels.split_at_mut(di);
        let _ = head;
        tail[..n * 4].copy_from_slice(&src.pixels[si..si + n * 4]);
    }
}

fn caveat_for(backend: BackendKind) -> Option<String> {
    (backend == BackendKind::Gdi).then(|| {
        "GDI 로 찍었습니다 — 하드웨어 가속을 쓰는 창(전체화면 게임·동영상)은 \
         검게 나올 수 있습니다"
            .to_string()
    })
}
