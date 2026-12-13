//! 이미지에서 글자를 뽑아내는 OCR 층.
//!
//! ## 왜 C/C++ OCR 라이브러리를 링크하지 않나
//!
//! `net`·`dialogs` 와 같은 약속을 지킨다 — **빌드에 시스템 개발 패키지도
//! C++ 컴파일러도 쓰지 않는다.** `tesseract-sys` 같은 FFI 크레이트를
//! 들이면 우분투에서는 `libtesseract-dev` · `libleptonica-dev`, Windows
//! 에서는 vcpkg 가 필요해져 두 OS 단일 빌드 약속이 깨진다.
//!
//! 대신 각 OS 에서 가장 자연스러운 엔진을 런타임에 부른다.
//!
//! | | 쓰는 것 | 비고 |
//! |---|---|---|
//! | Windows | `Windows.Media.Ocr` (WinRT) | OS 내장. 언어 팩이 없으면 `tesseract` 로 폴백 |
//! | 리눅스 | `tesseract` CLI | 설치된 언어(`kor`·`eng`)를 자동 감지 |
//!
//! 리눅스에 `tesseract` 가 없거나 Windows 에 OCR 언어 팩이 없으면 조용히
//! 빈 문자열을 돌려주지 않고, 사용자가 바로 조치할 수 있는 안내 메시지를
//! 오류로 돌려준다.

use crate::image::CpuImage;

#[cfg(windows)]
#[path = "win.rs"]
mod imp;

#[cfg(unix)]
#[path = "unix.rs"]
mod imp;

/// 이미지 안의 글자를 텍스트로 추출한다.
///
/// 블로킹 작업이므로(엔진에 따라 수십~수백 ms) UI 스레드에서 직접 부르지
/// 말고 작업 스레드에서 호출해야 한다.
pub fn recognize(image: &CpuImage) -> Result<String, String> {
    if !image.is_valid() || image.width < 2 || image.height < 2 {
        return Err("추출할 영역이 너무 작습니다".into());
    }
    imp::recognize(image)
}

/// 이 환경에서 OCR 엔진을 바로 쓸 수 있는지.
pub fn available() -> bool {
    imp::available()
}

/// OCR 인식률을 높이기 위한 전처리.
///
/// 1. 알파 채널을 흰 바탕에 합성해 불투명 RGBA 로 만든다.
/// 2. 화면 캡처의 작은 UI 글자(11~14px)는 그대로 넣으면 인식률이 크게
///    떨어진다. 긴 변이 작으면 2배 겹선형 확대하고, 반대로 엔진 상한
///    (`max_dim`)을 넘으면 줄인다.
/// 3. 선택 상자 테두리에 바짝 붙은 글자가 잘려 오인식되지 않도록, 가장자리
///    평균 색으로 얇은 여백(`PAD`)을 두른다.
pub(crate) fn prepare_image(src: &CpuImage, max_dim: u32) -> CpuImage {
    const PAD: u32 = 16;
    let max_dim = max_dim.max(64);
    let inner_limit = max_dim.saturating_sub(PAD * 2).max(32);

    // 1) 불투명하게 평탄화
    let flat = flatten_opaque(src);

    // 2) 작은 영역은 2배 확대, 너무 크면 상한 이내로 축소
    let long = flat.width.max(flat.height);
    let scaled = if long < 1000 && flat.width * 2 <= inner_limit && flat.height * 2 <= inner_limit {
        resize_bilinear(&flat, flat.width * 2, flat.height * 2)
    } else if long > inner_limit {
        let ratio = inner_limit as f64 / long as f64;
        let nw = ((flat.width as f64 * ratio).round() as u32).max(1);
        let nh = ((flat.height as f64 * ratio).round() as u32).max(1);
        resize_bilinear(&flat, nw, nh)
    } else {
        flat
    };

    // 3) 가장자리 평균 색으로 여백을 두른다.
    let pad = PAD
        .min((max_dim.saturating_sub(scaled.width)) / 2)
        .min((max_dim.saturating_sub(scaled.height)) / 2);
    if pad == 0 {
        return scaled;
    }
    let bg = edge_average_color(&scaled);
    let ow = scaled.width + pad * 2;
    let oh = scaled.height + pad * 2;
    let mut out = CpuImage::new(ow, oh);
    for y in 0..oh {
        let row = out.row_mut(y);
        for px in row.chunks_exact_mut(4) {
            px.copy_from_slice(&bg);
        }
    }
    for y in 0..scaled.height {
        let srow = scaled.row(y);
        let drow = out.row_mut(y + pad);
        let off = (pad as usize) * 4;
        let len = (scaled.width as usize) * 4;
        drow[off..off + len].copy_from_slice(&srow[..len]);
    }
    out
}

/// OCR 출력을 화면 표시·복사에 맞게 다듬는다.
///
/// 줄바꿈은 `\n` 으로 통일하고, 각 줄 끝의 불필요한 공백과 앞뒤 빈 줄을
/// 걷어낸다. 문단 안의 빈 줄과 들여쓰기는 그대로 둔다.
pub(crate) fn normalize_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut trimmed: Vec<&str> = normalized.split('\n').map(|l| l.trim_end()).collect();
    while trimmed.first().is_some_and(|l| l.is_empty()) {
        trimmed.remove(0);
    }
    while trimmed.last().is_some_and(|l| l.is_empty()) {
        trimmed.pop();
    }
    trimmed.join("\n")
}

/// 흰 바탕에 합성해 불투명 RGBA 로 만든다.
fn flatten_opaque(src: &CpuImage) -> CpuImage {
    let mut out = CpuImage::new(src.width, src.height);
    for y in 0..src.height {
        let srow = src.row(y);
        let drow = out.row_mut(y);
        for (sp, dp) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
            let a = sp[3] as u32;
            if a == 255 {
                dp.copy_from_slice(sp);
            } else {
                let blend = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                dp[0] = blend(sp[0]);
                dp[1] = blend(sp[1]);
                dp[2] = blend(sp[2]);
                dp[3] = 255;
            }
        }
    }
    out
}

/// 겹선형 보간 크기 변환. 작은 화면 글자를 확대할 때 최근접보다 획이
/// 덜 깨져 OCR 정확도가 높다.
fn resize_bilinear(src: &CpuImage, dw: u32, dh: u32) -> CpuImage {
    let mut out = CpuImage::new(dw, dh);
    let sw = src.width.max(1);
    let sh = src.height.max(1);
    let sx_scale = sw as f32 / dw as f32;
    let sy_scale = sh as f32 / dh as f32;

    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = fy - y0 as f32;

        let row0 = src.row(y0);
        let row1 = src.row(y1);
        let drow = out.row_mut(y);

        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = fx - x0 as f32;

            let i00 = (x0 as usize) * 4;
            let i10 = (x1 as usize) * 4;
            let d = (x as usize) * 4;

            for c in 0..3 {
                let top = row0[i00 + c] as f32 * (1.0 - wx) + row0[i10 + c] as f32 * wx;
                let bot = row1[i00 + c] as f32 * (1.0 - wx) + row1[i10 + c] as f32 * wx;
                let val = top * (1.0 - wy) + bot * wy;
                drow[d + c] = val.round().clamp(0.0, 255.0) as u8;
            }
            drow[d + 3] = 255;
        }
    }
    out
}

/// 이미지 네 변의 픽셀 평균 색. 여백을 바탕색과 비슷하게 채워 경계선이
/// 글자 획으로 오인식되지 않게 한다.
fn edge_average_color(img: &CpuImage) -> [u8; 4] {
    if !img.is_valid() {
        return [255, 255, 255, 255];
    }
    let (w, h) = (img.width, img.height);
    let (mut sr, mut sg, mut sb, mut n) = (0u64, 0u64, 0u64, 0u64);
    let mut add = |px: &[u8]| {
        sr += px[0] as u64;
        sg += px[1] as u64;
        sb += px[2] as u64;
        n += 1;
    };
    for x in 0..w {
        let i = (x as usize) * 4;
        add(&img.row(0)[i..i + 4]);
        if h > 1 {
            add(&img.row(h - 1)[i..i + 4]);
        }
    }
    for y in 1..h.saturating_sub(1) {
        let row = img.row(y);
        add(&row[0..4]);
        if w > 1 {
            let i = ((w - 1) as usize) * 4;
            add(&row[i..i + 4]);
        }
    }
    let n = n.max(1);
    [(sr / n) as u8, (sg / n) as u8, (sb / n) as u8, 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 텍스트_줄바꿈과_앞뒤_빈줄을_정리한다() {
        assert_eq!(normalize_text("\r\n  \r\n안녕   \r\n세상  \n\n"), "안녕\n세상");
        assert_eq!(normalize_text("   \n\t\n  "), "");
        assert_eq!(normalize_text("첫 줄\n\n셋째 줄  "), "첫 줄\n\n셋째 줄");
    }

    #[test]
    fn 작은_영역은_확대하고_여백을_두른다() {
        let mut img = CpuImage::new(40, 20);
        for y in 0..20 {
            for px in img.row_mut(y).chunks_exact_mut(4) {
                px.copy_from_slice(&[240, 240, 240, 255]);
            }
        }
        let out = prepare_image(&img, 4096);
        // 40×20 → 2배(80×40) + 양쪽 여백 16×2 = 112×72
        assert_eq!((out.width, out.height), (112, 72));
        assert_eq!(out.pixel(0, 0), (240, 240, 240));
    }

    #[test]
    fn 너무_큰_이미지는_상한_안으로_줄인다() {
        let img = CpuImage::new(5000, 2500);
        let out = prepare_image(&img, 1024);
        assert!(out.width <= 1024 && out.height <= 1024);
    }
}
