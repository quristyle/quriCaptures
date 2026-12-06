//! 캡처 엔진이 주고받는 값들. **OS 를 모른다.**
//!
//! 창을 가리키는 번호만 플랫폼마다 다른데, 그것도 [`WindowHandle`] 안에
//! 묻어 둔다 — X11 에서는 `Window`(32비트), Windows 에서는 `HWND` 다.

use qc_core::image::{BackendKind, CpuImage, Rect};

/// 창 하나를 가리키는 번호. 안에 든 값의 뜻은 백엔드만 안다.
///
/// `qc_ui::WindowId` 와 **다른 것이다.** 저쪽은 우리가 만든 창이고, 이쪽은
/// 화면에 있는 아무 창이나 — 대개 남의 프로그램 것이다. 섞이면 "우리 창을
/// 캡처 대상에서 빼기" 같은 자리가 조용히 틀린다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct WindowHandle(pub u64);

/// 모니터 하나.
#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub rect: Rect,
    pub primary: bool,
    /// 물리 크기(mm). 0이면 모른다는 뜻.
    pub width_mm: u32,
    pub height_mm: u32,
}

impl MonitorInfo {
    /// 대각선 기준 DPI. 물리 크기를 모르면 96을 돌려준다.
    pub fn dpi(&self) -> f64 {
        if self.width_mm == 0 {
            return 96.0;
        }
        (self.rect.width() as f64) / (self.width_mm as f64 / 25.4)
    }

    pub fn label(&self) -> String {
        let tag = if self.primary { " (주)" } else { "" };
        format!("{} {}×{}{}", self.name, self.rect.width(), self.rect.height(), tag)
    }
}

/// 그 점이 들어 있는 모니터. 어디에도 안 들어가면 가장 가까운 것.
pub fn monitor_at(monitors: &[MonitorInfo], x: i32, y: i32) -> Option<&MonitorInfo> {
    monitors.iter().find(|m| m.rect.contains(x, y)).or_else(|| {
        monitors.iter().min_by_key(|m| {
            let cx = (m.rect.left + m.rect.right) / 2;
            let cy = (m.rect.top + m.rect.bottom) / 2;
            let (dx, dy) = ((cx - x) as i64, (cy - y) as i64);
            dx * dx + dy * dy
        })
    })
}

/// 화면에 있는 창 하나에 대해 알아낸 것.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub window: WindowHandle,
    pub title: String,
    pub class: String,
    pub pid: Option<u32>,
    /// 눈에 보이는 경계 (화면 좌표). 그림자 여백은 빠져 있다.
    pub rect: Rect,
    /// 속성 그대로의 경계. 디버깅용.
    pub raw_rect: Rect,
}

impl WindowInfo {
    pub fn label(&self) -> String {
        if self.title.is_empty() {
            format!("0x{:x} {}", self.window.0, self.rect)
        } else {
            format!("{} ({})", self.title, self.rect)
        }
    }
}

/// 캡처 요청 한 건.
///
/// `qc_core::image` 가 아니라 여기 있는 것은 [`WindowHandle`] 때문이다 —
/// 창을 가리키는 번호의 뜻을 아는 것은 캡처 백엔드뿐이다.
#[derive(Clone, Copy, Debug)]
pub enum CaptureTarget {
    /// 모든 모니터를 합친 전체 화면.
    Virtual,
    /// 모니터 하나.
    Monitor(usize),
    /// 가상 화면 좌표의 영역.
    Region(Rect),
    /// 커서가 있는 모니터.
    MonitorAtPointer,
    /// 창 하나.
    Window(WindowHandle),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureOptions {
    pub include_cursor: bool,
    /// 어떤 백엔드를 쓸지 못 박는다. 검증 CLI 의 `--backend` 옵션용.
    pub force_backend: Option<BackendKind>,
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
