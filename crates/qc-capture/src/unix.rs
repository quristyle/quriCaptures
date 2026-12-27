//! 유닉스 캡처 백엔드 — 세션에 따라 **픽셀을 어디서 읽을지만** 갈린다.
//!
//! X11 과 Wayland 는 캡처 엔진을 통째로 둘로 나눌 일이 아니다. 갈리는 것은
//! 딱 하나, **화면의 픽셀을 어떻게 얻나**뿐이다.
//!
//! | | X11 세션 | Wayland 세션 |
//! |---|---|---|
//! | 모니터 목록·배치 | RandR | **RandR 그대로** (Xwayland 가 출력을 비춘다) |
//! | 창 찾기 | X 창 트리 | X 창 트리 (**Xwayland 창만 보인다**) |
//! | 커서 모양 | XFixes | XFixes |
//! | **화면 픽셀** | 루트 창 `GetImage` | **포털** ([`crate::portal`]) |
//!
//! 그래서 Wayland 판은 X11 판을 **감싸고 픽셀만 가로챈다.** 모니터 세 개의
//! 자리를 RandR 이 제대로 알려 주는 것은 이 장비에서 재 보고 확인했다 —
//! 가상 화면 5760×1200 과 포털이 준 그림의 크기가 같았다.
//!
//! ## 고르는 때가 컴파일이 아니라 **실행**이다
//!
//! 같은 `.deb` 하나가 두 세션에서 다 돈다. 로그인 화면에서 「Ubuntu」와
//! 「Ubuntu on Xorg」를 고르는 것은 사람이고, 그때마다 다른 프로그램을 깔
//! 수는 없다.

use qc_core::app::session::{self, Session};
use qc_core::image::{BackendKind, CpuImage, Rect};
use qc_core::{qc_info, qc_warn};

use crate::portal::Portal;
use crate::types::{CaptureOptions, CaptureResult, CaptureTarget, MonitorInfo, WindowHandle, WindowInfo};
use crate::x11;

pub struct Imp {
    x11: x11::Imp,
    /// Wayland 에서만 찬다. 비어 있으면 X11 판 그대로다.
    portal: Option<Portal>,
}

impl Imp {
    pub fn new(ui: &qc_ui::Ui) -> Result<Imp, String> {
        let x11 = x11::Imp::new(ui)?;
        let portal = if session::current() == Session::Wayland {
            match Portal::new() {
                Ok(p) if p.available() => {
                    qc_info!("Wayland 세션 — 화면은 포털에서 받습니다");
                    Some(p)
                }
                Ok(_) => {
                    qc_warn!("Wayland 인데 화면 포털이 없습니다 — 검게 찍힙니다");
                    None
                }
                Err(e) => {
                    qc_warn!("Wayland 인데 포털에 붙지 못했습니다 ({e}) — 검게 찍힙니다");
                    None
                }
            }
        } else {
            None
        };
        Ok(Imp { x11, portal })
    }

    /// 이 자리에서 사람에게 할 말. 멀쩡하면 `None`.
    ///
    /// 세션만 보고는 못 정한다 — Wayland 라도 포털이 있으면 멀쩡하다.
    /// 그 사정을 아는 것은 여기뿐이라, 세션이 들고 있던 문장을 여기서
    /// 가려서 내보낸다.
    pub fn session_note(&self) -> Option<&'static str> {
        if self.portal.is_some() {
            return None;
        }
        session::current().warning()
    }

    pub fn monitors(&self) -> &[MonitorInfo] {
        self.x11.monitors()
    }

    pub fn refresh_monitors(&mut self) {
        self.x11.refresh_monitors();
    }

    pub fn watch_monitor_changes(&self) {
        self.x11.watch_monitor_changes();
    }

    pub fn capture(
        &mut self,
        target: CaptureTarget,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        if self.portal.is_some() {
            return self.capture_via_portal(target, opts);
        }
        self.x11.capture(target, opts)
    }

    pub fn capture_window(
        &mut self,
        window: WindowHandle,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        if self.portal.is_some() {
            return self.capture_via_portal(CaptureTarget::Window(window), opts);
        }
        self.x11.capture_window(window, opts)
    }

    /// 포털에게 화면 한 장을 받아 **거기서 오려 낸다.**
    ///
    /// 포털은 가상 화면 전체만 준다. 모니터 하나든 영역이든 창이든, 받는
    /// 것은 늘 같은 한 장이고 자르는 자리만 다르다.
    fn capture_via_portal(
        &mut self,
        target: CaptureTarget,
        opts: CaptureOptions,
    ) -> Result<CaptureResult, String> {
        let t0 = std::time::Instant::now();
        self.x11.refresh_monitors();

        // **어디를 찍을지 먼저 정한다.** 포털 한 장에 1초가 드는데, 찍을
        // 수 없는 대상이면 찍고 나서 버리는 꼴이 된다.
        let (rect, caveat) = self.target_rect(target)?;

        let full = self.portal.as_ref().expect("부르는 쪽이 본다").shot()?;
        let shot_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // 포털이 준 그림이 X 가 아는 화면보다 클 수 있다 (배율). 두 좌표계를
        // 비율로 맞춘다 — 안 맞추면 엉뚱한 자리가 잘린다.
        let screen = self.virtual_rect();
        let scaled = scale_rect(rect, screen, full.width, full.height);

        let image = if matches!(target, CaptureTarget::Virtual) { full } else { full.crop(scaled) };
        if image.width == 0 || image.height == 0 {
            return Err("오려 낼 자리가 화면 밖입니다".into());
        }

        let mut image = image;
        if opts.include_cursor {
            self.x11.composite_cursor(&mut image, (rect.left, rect.top));
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(CaptureResult {
            image,
            rect,
            backend: BackendKind::Portal,
            caveat,
            elapsed_ms,
            timings: format!("포털 {shot_ms:.1}ms · 전체 {elapsed_ms:.1}ms"),
        })
    }

    /// 무엇을 찍으라 했는지를 **화면 좌표의 네모 하나**로 바꾼다.
    fn target_rect(&self, target: CaptureTarget) -> Result<(Rect, Option<String>), String> {
        let screen = self.virtual_rect();
        Ok(match target {
            CaptureTarget::Virtual => (screen, None),
            CaptureTarget::Monitor(i) => match self.monitors().get(i) {
                Some(m) => (m.rect, None),
                None => (screen, Some(format!("모니터 {i} 이 없어 화면 전체를 찍었습니다"))),
            },
            CaptureTarget::Region(r) => (r, None),
            CaptureTarget::MonitorAtPointer => {
                let (px, py) = qc_ui::x11::pointer_position(self.x11.x11());
                match crate::types::monitor_at(self.monitors(), px, py) {
                    Some(m) => (m.rect, None),
                    None => (screen, None),
                }
            }
            // 창 하나만 따로 받는 길이 포털에 없다. 자리를 아는 창이면
            // 화면에서 오려 낸다 — 그 위에 겹친 것이 함께 찍힌다.
            //
            // 자리를 아는 창은 **Xwayland 창뿐**이다. Wayland 창은 X 가
            // 아예 보지 못하고, 「활성 창」을 물으면 mutter 의 1×1 허수아비
            // (화면 밖 -100,-100)가 돌아온다. 그것을 오려 내면 빈 그림이
            // 나오므로, 거기서 멈추고 왜 안 되는지 말한다.
            CaptureTarget::Window(w) => {
                let info = self.x11.describe_window(w).ok_or(WINDOW_UNAVAILABLE)?;
                if !usable_window(info.rect, screen) {
                    return Err(WINDOW_UNAVAILABLE.into());
                }
                (
                    info.rect,
                    Some("Wayland 에서는 창을 따로 받지 못해 화면에서 오려 냈습니다 (겹친 창도 함께 찍힙니다)".into()),
                )
            }
        })
    }

    fn virtual_rect(&self) -> Rect {
        let ms = self.monitors();
        if ms.is_empty() {
            return Rect::new(0, 0, 0, 0);
        }
        let mut r = ms[0].rect;
        for m in &ms[1..] {
            r.left = r.left.min(m.rect.left);
            r.top = r.top.min(m.rect.top);
            r.right = r.right.max(m.rect.right);
            r.bottom = r.bottom.max(m.rect.bottom);
        }
        r
    }

    pub fn window_at(&self, x: i32, y: i32, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        self.x11.window_at(x, y, exclude)
    }

    pub fn visible_windows(&self, exclude: &[WindowHandle]) -> Vec<WindowInfo> {
        self.x11.visible_windows(exclude)
    }

    pub fn active_or_pointer_window(&self, exclude: &[WindowHandle]) -> Option<WindowInfo> {
        self.x11.active_or_pointer_window(exclude)
    }

    pub fn describe_window(&self, window: WindowHandle) -> Option<WindowInfo> {
        self.x11.describe_window(window)
    }

    pub fn find_by_title(&self, needle: &str) -> Option<WindowInfo> {
        self.x11.find_by_title(needle)
    }

    pub fn composite_cursor(&self, image: &mut CpuImage, origin: (i32, i32)) -> bool {
        self.x11.composite_cursor(image, origin)
    }

    pub fn available_backends(&self) -> Vec<BackendKind> {
        if self.portal.is_some() {
            return vec![BackendKind::Portal];
        }
        self.x11.available_backends()
    }

    pub fn release_idle_resources(&mut self, idle: std::time::Duration) -> bool {
        self.x11.release_idle_resources(idle)
    }

    pub fn idle_release_at(&self, idle: std::time::Duration) -> Option<std::time::Instant> {
        self.x11.idle_release_at(idle)
    }
}

/// 창 하나만 찍을 수 없을 때 하는 말. 고장이 아니라 Wayland 의 규칙이라
/// **대신 할 수 있는 것**까지 적는다.
const WINDOW_UNAVAILABLE: &str =
    "Wayland 에서는 창 하나만 찍을 수 없습니다 (컴포지터가 창을 내주지 않습니다). 영역으로 찍어 주세요.";

/// 이 창 자리를 화면에서 오려 낼 만한가.
///
/// mutter 는 X 쪽에 1×1 짜리 허수아비 창을 화면 밖에 두고 그것을 「활성
/// 창」이라고 답한다. 그 자리를 오려 내면 빈 그림이 나온다.
pub fn usable_window(r: Rect, screen: Rect) -> bool {
    r.width() >= 2 && r.height() >= 2 && !r.intersect(&screen).is_empty()
}

/// 화면 좌표의 네모를, 포털이 준 그림의 픽셀 좌표로 옮긴다.
///
/// 배율이 걸린 자리에서는 그림이 X 가 아는 화면보다 크다. 그대로 자르면
/// 왼쪽 위 귀퉁이만 나온다.
pub fn scale_rect(r: Rect, screen: Rect, img_w: u32, img_h: u32) -> Rect {
    let (sw, sh) = (screen.width(), screen.height());
    if sw <= 0 || sh <= 0 {
        return r;
    }
    if img_w == sw as u32 && img_h == sh as u32 {
        // 같은 크기면 손대지 않는다. 가장 흔한 길에서 반올림이 끼어들지
        // 않게 하려는 것이다.
        return Rect::new(r.left - screen.left, r.top - screen.top, r.right - screen.left, r.bottom - screen.top);
    }
    let fx = img_w as f64 / sw as f64;
    let fy = img_h as f64 / sh as f64;
    let map = |v: i32, origin: i32, f: f64| (((v - origin) as f64) * f).round() as i32;
    Rect::new(
        map(r.left, screen.left, fx),
        map(r.top, screen.top, fy),
        map(r.right, screen.left, fx),
        map(r.bottom, screen.top, fy),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 허수아비_창은_오려_낼_수_없다() {
        let screen = Rect::new(0, 0, 1920, 1080);
        // mutter 가 「활성 창」이라고 내주는 것이 실제로 이것이다.
        assert!(!usable_window(Rect::from_xywh(-100, -100, 1, 1), screen));
        // 화면 밖으로 완전히 나간 창도 마찬가지다.
        assert!(!usable_window(Rect::from_xywh(5000, 0, 800, 600), screen));
        // Xwayland 창은 자리를 알므로 오려 낼 수 있다.
        assert!(usable_window(Rect::from_xywh(100, 50, 800, 600), screen));
        // 가장자리에 걸친 창도 겹치는 만큼은 나온다.
        assert!(usable_window(Rect::from_xywh(-200, 0, 800, 600), screen));
    }

    #[test]
    fn 같은_크기면_원점만_옮긴다() {
        let screen = Rect::new(0, 0, 5760, 1200);
        let r = Rect::new(1920, 0, 3840, 1080);
        assert_eq!(scale_rect(r, screen, 5760, 1200), r);
    }

    /// 화면이 음수 좌표에서 시작하는 배치가 실제로 있다 (왼쪽에 붙인 모니터).
    /// 그때 그림의 (0,0) 은 화면의 (0,0) 이 아니라 **화면의 왼쪽 위**다.
    #[test]
    fn 원점이_음수여도_맞춘다() {
        let screen = Rect::new(-1920, 0, 1920, 1080);
        let r = Rect::new(-1920, 0, 0, 1080);
        assert_eq!(scale_rect(r, screen, 3840, 1080), Rect::new(0, 0, 1920, 1080));
    }

    #[test]
    fn 배율이_걸리면_비율로_옮긴다() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let r = Rect::new(960, 540, 1920, 1080);
        // 2배 배율: 그림은 3840×2160.
        assert_eq!(scale_rect(r, screen, 3840, 2160), Rect::new(1920, 1080, 3840, 2160));
    }

    #[test]
    fn 화면_크기를_모르면_그대로_둔다() {
        let r = Rect::new(0, 0, 10, 10);
        assert_eq!(scale_rect(r, Rect::new(0, 0, 0, 0), 100, 100), r);
    }
}
