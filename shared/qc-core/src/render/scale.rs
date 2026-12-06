//! OS 글꼴 크기에 UI 전체를 맞추는 배율.
//!
//! 창 안의 모든 것을 CPU에서 직접 그린다(tiny-skia). 그래서 툴킷이 알아서
//! 해 주는 일 — **데스크톱 글꼴 설정을 따라가는 것** — 을 아무도 해 주지
//! 않는다. 치수를 숫자로 박아 두었으니 그 숫자가 그대로 결과다.
//!
//! 두 가지가 겹쳐서 글자가 작게 나왔다.
//!
//! 1. 데스크톱 글꼴 크기를 아예 보지 않았다. GNOME 기본값은 11pt이고
//!    96dpi에서 14.7px인데, 우리는 13을 박아 두었다.
//! 2. **`theme::FONT_SIZE`는 em 크기가 아니다.** ab_glyph의 `PxScale`이
//!    받는 것은 em이 아니라 *줄 상자 높이*(ascent − descent)다. 그 높이가
//!    em의 1.17배쯤 되는 글꼴이라면 13을 줘도 실제로는 11px짜리 글자가
//!    그려진다.
//!
//! 재 보면 분명하다. 같은 `quriCapture`를 창틀(데스크톱이 그린다)은 15px
//! 높이로, 우리는 10px 높이로 그리고 있었다.
//!
//! 고치는 길은 **배율 하나**다. 치수를 하나하나 다시 정하지 않고, 그릴 때
//! 쓰는 모든 길이에 이 수를 곱한다. 글자만 키우면 글자가 상자를 넘치므로
//! 상자·여백·창 크기까지 같이 간다.
//!
//! ## 왜 상수가 아니라 함수인가
//!
//! 값이 실행할 때 정해진다. 데스크톱 설정을 읽어야 알 수 있고, 그 읽기는
//! X 서버와 `gsettings`에 기대므로 컴파일 시점에는 알 수 없다. 한 번 정한
//! 뒤로는 프로세스가 끝날 때까지 바뀌지 않는다 — 글자 크기를 바꾸면 다시
//! 로그인하거나 프로그램을 다시 띄우면 된다. 창마다 다시 재는 길을 만들면
//! 모든 레이아웃이 "언제든 바뀔 수 있는 값"이 되어 품이 몇 배로 는다.

use std::sync::OnceLock;

use super::font::FontSet;
use super::theme;

static SCALE: OnceLock<f32> = OnceLock::new();

/// 데스크톱 글꼴에 맞춘 배율. `init`을 부르기 전에는 1.0이다.
///
/// 그리는 자리에서 길이에 곱해 쓴다. 뜨겁게 불리는 자리(글자 한 자마다)
/// 에서도 쓰이므로 `OnceLock` 읽기 하나로 끝낸다.
#[inline]
pub fn ui_scale() -> f32 {
    *SCALE.get().unwrap_or(&1.0)
}

/// 프로그램이 뜰 때 한 번 부른다. 두 번째부터는 아무 일도 하지 않는다.
///
/// `dpi`는 부르는 쪽이 안다 — X11이면 리소스 DB의 `Xft.dpi`다. 데스크톱은
/// 글자 배율(「큰 텍스트」)을 **거기에 이미 반영해 둔다.** 그래서 `dpi`가
/// 있으면 `text-scaling-factor`는 보지 않는다. 둘 다 곱하면 두 번 센다.
pub fn init(fonts: &FontSet, dpi: Option<f32>) {
    if SCALE.get().is_some() {
        return;
    }
    let v = detect(fonts, dpi);
    let _ = SCALE.set(v);
    crate::qc_info!(
        "UI 배율 {v:.2} (데스크톱 글꼴 {:.0}pt · {:.0}dpi · 글꼴 줄상자/em {:.2})",
        os_font_pt(),
        dpi.unwrap_or_else(|| 96.0 * text_scaling_factor()),
        fonts.line_box_per_em(),
    );
}

/// 손으로 못 박는다. 시험용.
pub fn force(v: f32) {
    let _ = SCALE.set(sane(v));
}

fn detect(fonts: &FontSet, dpi: Option<f32>) -> f32 {
    // 손으로 정한 값이 있으면 그것이 임자다. 데스크톱 설정을 못 읽는
    // 자리(원격 세션·다른 데스크톱)에서 빠져나갈 구멍이 하나는 있어야 한다.
    if let Some(v) = std::env::var("QC_UI_SCALE").ok().and_then(|s| s.trim().parse::<f32>().ok()) {
        return sane(v);
    }

    let pt = os_font_pt();
    let dpi = dpi.unwrap_or_else(|| 96.0 * text_scaling_factor());

    // 데스크톱이 쓰는 em 크기(px)와, 지금 우리가 내고 있는 em 크기(px).
    let want_em = pt * dpi / 72.0;
    let have_em = theme::FONT_SIZE / fonts.line_box_per_em();
    if have_em <= 0.1 {
        return 1.0;
    }
    sane(want_em / have_em)
}

/// 1/4보다 작거나 세 배보다 큰 배율은 설정을 잘못 읽은 것이다. 글자가
/// 안 보이거나 창이 화면을 넘는 것보다는 어긋난 채로 보이는 쪽이 낫다.
fn sane(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.75, 3.0)
    } else {
        1.0
    }
}

/// 데스크톱 기본 글꼴의 포인트 크기.
#[cfg(unix)]
fn os_font_pt() -> f32 {
    // 'Ubuntu Sans 11' · 'Cantarell 11' · 'Noto Sans Bold 10' 꼴이다.
    // 끝에 붙은 수가 포인트 크기다 — 그 앞은 굵기·기울기 같은 수식어라
    // 띄어쓰기로 잘라 **마지막 토막**만 본다.
    gsettings("org.gnome.desktop.interface", "font-name")
        .and_then(|s| {
            let s = s.trim().trim_matches('\'').trim_matches('"').to_string();
            s.rsplit(' ').next()?.parse::<f32>().ok()
        })
        .filter(|pt| (4.0..=72.0).contains(pt))
        .unwrap_or(11.0)
}

#[cfg(unix)]
fn text_scaling_factor() -> f32 {
    gsettings("org.gnome.desktop.interface", "text-scaling-factor")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| (0.5..=4.0).contains(v))
        .unwrap_or(1.0)
}

/// `gsettings get <스키마> <키>`. 없으면 `None`.
///
/// 데스크톱 단축키를 다룰 때와 같은 길이다(`app::desktop_keys`). GNOME이
/// 아니면 명령 자체가 없고, 그때는 기본값으로 간다.
#[cfg(unix)]
fn gsettings(schema: &str, key: &str) -> Option<String> {
    let out = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Windows의 데스크톱 글꼴. 기본은 Segoe UI 9pt다.
///
/// `NONCLIENTMETRICS`의 `lfMessageFont`를 본다 — 대화상자 글자에 쓰는 것이라
/// 우리 창의 라벨과 같은 자리다. `lfHeight`는 **논리 단위의 음수**이고,
/// 포인트로 돌리려면 그 화면의 세로 dpi로 나눈다.
#[cfg(windows)]
fn os_font_pt() -> f32 {
    use windows::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC, LOGPIXELSY};
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    unsafe {
        let mut m = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let ok = SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            m.cbSize,
            Some(&mut m as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok();
        if !ok || m.lfMessageFont.lfHeight == 0 {
            return 9.0;
        }
        let dc = GetDC(None);
        let dpi = if dc.is_invalid() { 96 } else { GetDeviceCaps(dc, LOGPIXELSY) };
        if !dc.is_invalid() {
            ReleaseDC(None, dc);
        }
        let dpi = if dpi <= 0 { 96 } else { dpi };
        let pt = (m.lfMessageFont.lfHeight.abs() as f32) * 72.0 / dpi as f32;
        if (4.0..=72.0).contains(&pt) {
            pt
        } else {
            9.0
        }
    }
}

/// Windows는 글자 배율을 dpi 하나로 말한다. 따로 곱할 것이 없다.
#[cfg(windows)]
fn text_scaling_factor() -> f32 {
    1.0
}
