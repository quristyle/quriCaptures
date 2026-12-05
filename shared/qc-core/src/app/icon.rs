//! 아이콘을 코드로 그린다.
//!
//! 파일을 들고 다니지 않는 이유는 트레이 때문이다. StatusNotifierItem은
//! 아이콘을 **픽셀 배열 그대로** D-Bus로 넘기는 길이 있는데, 이쪽을 쓰면
//! 아이콘 테마에 등록하지 않아도 되고 설치 경로에 기대지도 않는다. 어차피
//! 픽셀이 필요하니 파일을 읽어 디코딩하느니 그 자리에서 그린다.
//!
//! 창 아이콘(`_NET_WM_ICON`)과 `.desktop`에 쓸 PNG도 같은 그림에서 나온다.

use crate::image::CpuImage;

/// 선택 영역을 뜻하는 네 귀퉁이 꺾쇠와 가운데 점. 크기를 받아 그 자리에서
/// 그리므로 16·22·24·32·48·256 어느 쪽이든 선이 또렷하다.
pub fn render(size: u32) -> CpuImage {
    let mut img = CpuImage::new(size, size);
    let s = size as f32;

    // quriCapture 파랑. 어두운 테마·밝은 테마 양쪽에서 읽히는 채도를 골랐다.
    let fg = [0x2F, 0x6F, 0xED, 0xFF];
    let accent = [0xFF, 0x3B, 0x30, 0xFF];

    let stroke = (s * 0.11).max(1.5);
    let margin = s * 0.14;
    let arm = s * 0.26; // 꺾쇠 한 변의 길이
    let lo = margin;
    let hi = s - margin;

    let mut c = Canvas { img: &mut img, size: s, stroke };

    // 네 귀퉁이 꺾쇠
    c.hline(lo, lo + arm, lo, fg);
    c.vline(lo, lo + arm, lo, fg);
    c.hline(hi - arm, hi, lo, fg);
    c.vline(lo, lo + arm, hi, fg);
    c.hline(lo, lo + arm, hi, fg);
    c.vline(hi - arm, hi, lo, fg);
    c.hline(hi - arm, hi, hi, fg);
    c.vline(hi - arm, hi, hi, fg);

    // 가운데 점 — "지금 찍는다"는 뜻. 작은 크기에서는 생략한다(뭉개진다).
    if size >= 20 {
        c.dot(s / 2.0, s / 2.0, s * 0.13, accent);
    }

    img
}

/// 아이콘을 그리는 동안만 쓰는 아주 작은 캔버스.
///
/// tiny-skia를 쓰지 않는다. 아이콘은 직선 여덟 개와 원 하나뿐이고, 이걸
/// 그리자고 렌더러를 깨우면 트레이가 뜨는 시간에 그대로 얹힌다.
struct Canvas<'a> {
    img: &'a mut CpuImage,
    size: f32,
    stroke: f32,
}

impl<'a> Canvas<'a> {
    fn plot(&mut self, x: f32, y: f32, color: [u8; 4], alpha: f32) {
        if x < 0.0 || y < 0.0 || x >= self.size || y >= self.size || alpha <= 0.0 {
            return;
        }
        let i = (y as usize) * (self.img.stride as usize) + (x as usize) * 4;
        let a = (alpha.clamp(0.0, 1.0) * color[3] as f32) as u32;
        let dst = &mut self.img.pixels[i..i + 4];
        for ch in 0..3 {
            dst[ch] = ((color[ch] as u32 * a + dst[ch] as u32 * (255 - a)) / 255) as u8;
        }
        dst[3] = (dst[3] as u32 + a * (255 - dst[3] as u32) / 255).min(255) as u8;
    }

    fn hline(&mut self, x0: f32, x1: f32, y: f32, color: [u8; 4]) {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let half = self.stroke / 2.0;
        let mut yy = (y - half).floor();
        while yy <= y + half {
            let cover = ((y + half).min(yy + 1.0) - (y - half).max(yy)).clamp(0.0, 1.0);
            let mut xx = x0.floor();
            while xx <= x1 {
                let xc = (x1.min(xx + 1.0) - x0.max(xx)).clamp(0.0, 1.0);
                self.plot(xx, yy, color, cover * xc);
                xx += 1.0;
            }
            yy += 1.0;
        }
    }

    fn vline(&mut self, y0: f32, y1: f32, x: f32, color: [u8; 4]) {
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        let half = self.stroke / 2.0;
        let mut xx = (x - half).floor();
        while xx <= x + half {
            let cover = ((x + half).min(xx + 1.0) - (x - half).max(xx)).clamp(0.0, 1.0);
            let mut yy = y0.floor();
            while yy <= y1 {
                let yc = (y1.min(yy + 1.0) - y0.max(yy)).clamp(0.0, 1.0);
                self.plot(xx, yy, color, cover * yc);
                yy += 1.0;
            }
            xx += 1.0;
        }
    }

    fn dot(&mut self, cx: f32, cy: f32, r: f32, color: [u8; 4]) {
        let r2 = r * r;
        let y0 = (cy - r - 1.0).max(0.0) as u32;
        let y1 = ((cy + r + 1.0).min(self.size)) as u32;
        let x0 = (cx - r - 1.0).max(0.0) as u32;
        let x1 = ((cx + r + 1.0).min(self.size)) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d2 = dx * dx + dy * dy;
                if d2 <= r2 {
                    let edge = (r - d2.sqrt()).clamp(0.0, 1.0);
                    self.plot(x as f32, y as f32, color, edge);
                }
            }
        }
    }
}

/// 트레이가 원하는 ARGB32 배열 (빅엔디언 바이트 순서: A R G B).
///
/// StatusNotifierItem 명세가 그렇게 정해 두었다. 우리 내부 표현은 RGBA라
/// 자리를 한 번 돌려 준다.
pub fn argb32(size: u32) -> (i32, i32, Vec<u8>) {
    let img = render(size);
    let mut out = Vec::with_capacity((size as usize) * (size as usize) * 4);
    for y in 0..img.height {
        for px in img.row(y).chunks_exact(4) {
            out.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
        }
    }
    (size as i32, size as i32, out)
}

/// `_NET_WM_ICON` 속성에 넣을 배열. 창 목록과 Alt+Tab에 뜨는 아이콘이다.
///
/// 모양이 특이하다 — `[너비, 높이, 픽셀…]`을 여러 크기만큼 이어 붙인 32비트
/// 배열이고, 픽셀은 0xAARRGGBB 값이다. 창 관리자가 필요한 크기를 골라 쓴다.
pub fn net_wm_icon(sizes: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for &size in sizes {
        let img = render(size);
        out.push(size);
        out.push(size);
        for y in 0..img.height {
            for px in img.row(y).chunks_exact(4) {
                out.push(
                    ((px[3] as u32) << 24)
                        | ((px[0] as u32) << 16)
                        | ((px[1] as u32) << 8)
                        | (px[2] as u32),
                );
            }
        }
    }
    out
}

/// 설치 스크립트가 아이콘 테마에 넣을 PNG.
pub fn png(size: u32) -> Result<Vec<u8>, String> {
    crate::io::image_encoder::encode(&render(size), crate::io::ImageFormat::Png, 100)
}
