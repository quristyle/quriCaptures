//! 모니터 열거.
//!
//! Windows 판의 MonitorEnum 자리다. X11에서는 모든 모니터가 **하나의 루트
//! 창 안에** 타일처럼 놓이므로, 모니터 목록은 결국 "루트 창 안의 사각형
//! 목록"이다. Windows의 가상 데스크톱과 좌표계가 같아 캡처 쪽 코드는 거의
//! 그대로 옮겨 온다.
//!
//! DPI는 사정이 다르다. X11에는 모니터별 배율이라는 개념이 없고, 화면 전체에
//! 하나의 DPI만 있다 (`Xft.dpi`). GNOME이 모니터마다 다른 배율을 쓸 때는
//! 내부적으로 확대해 합성하므로, **우리가 읽는 픽셀은 언제나 물리 픽셀**이다.
//! 캡처 입장에서는 이쪽이 오히려 단순하다 — 좌표 변환이 필요 없다.
//! 배율은 UI 요소 크기를 정하는 데만 쓴다.

use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xproto::ConnectionExt as _;

use qc_core::qc_debug;

use qc_core::image::Rect;
use qc_ui::x11::X11;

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

/// 붙어 있는 모니터 전부. 언제나 최소 한 개를 돌려준다 — RandR이 없거나
/// 대답이 비어 있으면 루트 창 전체를 모니터 하나로 본다.
pub fn enumerate(x11: &X11) -> Vec<MonitorInfo> {
    if x11.ext.randr {
        if let Some(list) = enumerate_randr(x11) {
            if !list.is_empty() {
                return list;
            }
        }
    }
    let rect = x11.refresh_screen_size();
    qc_debug!("RandR 정보를 못 얻어 루트 창 하나를 모니터로 봅니다 ({rect})");
    vec![MonitorInfo {
        index: 0,
        name: "화면".into(),
        rect,
        primary: true,
        width_mm: 0,
        height_mm: 0,
    }]
}

fn enumerate_randr(x11: &X11) -> Option<Vec<MonitorInfo>> {
    // RandR 1.5의 GetMonitors가 가장 정확하다. 거울 모드로 겹쳐 놓은 출력을
    // 하나로 묶어 주고, 논리 모니터 단위로 알려 준다.
    let reply = x11.conn.randr_get_monitors(x11.root, true).ok()?.reply().ok()?;
    let mut out = Vec::new();
    for (index, m) in reply.monitors.iter().enumerate() {
        let name = x11
            .conn
            .get_atom_name(m.name)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .unwrap_or_else(|| format!("출력 {index}"));
        out.push(MonitorInfo {
            index,
            name,
            rect: Rect::from_xywh(m.x as i32, m.y as i32, m.width as i32, m.height as i32),
            primary: m.primary,
            width_mm: m.width_in_millimeters,
            height_mm: m.height_in_millimeters,
        });
    }
    if out.is_empty() {
        return enumerate_randr_crtc(x11);
    }
    // 왼쪽 위부터 차례로 번호를 매긴다. `--monitor 0`이 늘 같은 화면을
    // 가리키게 하려는 것이다 — RandR이 주는 순서는 케이블을 바꿔 꽂으면 바뀐다.
    out.sort_by_key(|m| (m.rect.top, m.rect.left));
    for (i, m) in out.iter_mut().enumerate() {
        m.index = i;
    }
    Some(out)
}

/// RandR 1.2~1.4만 있는 서버용 폴백. CRTC를 직접 훑는다.
fn enumerate_randr_crtc(x11: &X11) -> Option<Vec<MonitorInfo>> {
    let res = x11.conn.randr_get_screen_resources_current(x11.root).ok()?.reply().ok()?;
    let primary = x11
        .conn
        .randr_get_output_primary(x11.root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output);

    let mut out = Vec::new();
    for &crtc in &res.crtcs {
        let Some(info) = x11
            .conn
            .randr_get_crtc_info(crtc, res.config_timestamp)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if info.width == 0 || info.height == 0 || info.outputs.is_empty() {
            continue;
        }
        let output = info.outputs[0];
        let oinfo = x11
            .conn
            .randr_get_output_info(output, res.config_timestamp)
            .ok()
            .and_then(|c| c.reply().ok());
        let (name, mm_w, mm_h) = match &oinfo {
            Some(o) => (
                String::from_utf8_lossy(&o.name).into_owned(),
                o.mm_width,
                o.mm_height,
            ),
            None => (format!("CRTC {crtc}"), 0, 0),
        };
        out.push(MonitorInfo {
            index: out.len(),
            name,
            rect: Rect::from_xywh(info.x as i32, info.y as i32, info.width as i32, info.height as i32),
            primary: Some(output) == primary,
            width_mm: mm_w,
            height_mm: mm_h,
        });
    }
    out.sort_by_key(|m| (m.rect.top, m.rect.left));
    for (i, m) in out.iter_mut().enumerate() {
        m.index = i;
    }
    Some(out)
}

/// 그 점이 들어 있는 모니터. 어디에도 안 들어가면 가장 가까운 것.
pub fn monitor_at(monitors: &[MonitorInfo], x: i32, y: i32) -> Option<&MonitorInfo> {
    monitors
        .iter()
        .find(|m| m.rect.contains(x, y))
        .or_else(|| {
            monitors.iter().min_by_key(|m| {
                let cx = (m.rect.left + m.rect.right) / 2;
                let cy = (m.rect.top + m.rect.bottom) / 2;
                let (dx, dy) = ((cx - x) as i64, (cy - y) as i64);
                dx * dx + dy * dy
            })
        })
}

/// 화면 전체의 논리 배율. `Xft.dpi`를 96으로 나눈 값이다.
///
/// GNOME은 100%·200%만 이 값으로 알리고 125%·150% 같은 분수 배율은 글꼴
/// 크기로만 반영하므로, 정확한 배율을 알아내는 길은 사실상 없다. UI 요소가
/// 너무 작아지지 않게 하는 정도로만 쓴다.
pub fn ui_scale(x11: &X11) -> f32 {
    if let Ok(db) = x11rb::resource_manager::new_from_default(&x11.conn) {
        if let Some(dpi) = db.get_value::<f64>("Xft.dpi", "").ok().flatten() {
            if dpi > 0.0 {
                return (dpi / 96.0).clamp(1.0, 4.0) as f32;
            }
        }
    }
    if let Ok(v) = std::env::var("GDK_SCALE") {
        if let Ok(n) = v.parse::<f32>() {
            return n.clamp(1.0, 4.0);
        }
    }
    1.0
}

pub fn randr_version(x11: &X11) -> Option<(u32, u32)> {
    let r = x11.conn.randr_query_version(1, 5).ok()?.reply().ok()?;
    Some((r.major_version, r.minor_version))
}

/// 모니터 구성이 바뀌면 알림을 받도록 신청한다. 캡처 중에 모니터를 꽂으면
/// 좌표가 전부 어긋나므로, 그때 목록을 다시 읽는다.
pub fn select_change_events(x11: &X11) {
    if !x11.ext.randr {
        return;
    }
    let _ = x11.conn.randr_select_input(
        x11.root,
        randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE,
    );
    x11.flush();
}
