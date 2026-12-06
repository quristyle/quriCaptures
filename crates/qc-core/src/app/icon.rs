//! 프로그램·트레이 아이콘.
//!
//! 원본은 저장소 루트의 `docs/favicon_quri_capture.ico` **하나**다.
//! 두 판(Rust·C++)이 같은 파일을 가리키므로 디자인을 손보면 양쪽에 같이
//! 반영된다.
//!
//! 파일을 실행 파일에 **박아 넣는다**(`include_bytes!`). 설치 경로나 아이콘
//! 테마에 기대지 않으려는 것이다. 트레이(StatusNotifierItem)는 아이콘을
//! 픽셀 배열 그대로 D-Bus로 넘기고, 창 아이콘(`_NET_WM_ICON`)도 픽셀을
//! 요구한다 — 어차피 픽셀이 필요하니 들고 다니는 편이 낫다. 13KB다.
//!
//! `.ico`는 여러 크기를 한 파일에 담는다. 16·32·48·64·128·256이 들어 있고,
//! **요청한 크기에 가장 잘 맞는 것을 골라** 쓴다. 16픽셀 트레이 아이콘을
//! 256에서 줄이면 뭉개지는데, 16짜리 원본은 그 크기에 맞춰 그려져 있다.
//!
//! 아이콘 테마가 요구하는 22·24는 `.ico`에 없어서 32에서 줄인다. 그때
//! **알파를 가중치로 쓴 상자 평균**을 쓴다. 투명한 자리의 RGB까지 같이
//! 평균 내면 가장자리에 검은 테가 생긴다.
//!
//! 파일을 읽지 못하면 아래 [`draw`]가 코드로 그린 것으로 되돌아간다.
//! 아이콘 하나 때문에 프로그램이 안 뜨는 일은 없어야 한다.

use crate::image::CpuImage;

/// 두 판이 같이 쓰는 아이콘 원본. 경로는 이 소스 파일 기준이다.
const ICO: &[u8] = include_bytes!("../../../../docs/favicon_quri_capture.ico");

/// 그 크기의 아이콘. `.ico`에서 꺼내 오고, 안 되면 코드로 그린다.
pub fn render(size: u32) -> CpuImage {
    let size = size.max(1);
    from_ico(ICO, size).unwrap_or_else(|| draw(size))
}

// ---------------------------------------------------------------------------
// .ico 읽기
// ---------------------------------------------------------------------------

/// `.ico`에서 `size`에 가장 맞는 그림을 꺼낸다.
///
/// 디렉터리 구조가 단순해서(6바이트 머리 + 16바이트 항목) 직접 읽는다.
/// `image` 크레이트의 ico 기능을 켜면 **가장 큰 것**을 집어 오는데, 그러면
/// 16픽셀 트레이 아이콘이 256에서 줄어든 것이 되어 뭉개진다.
fn from_ico(bytes: &[u8], size: u32) -> Option<CpuImage> {
    let entry = pick_entry(bytes, size)?;
    let payload = bytes.get(entry.offset..entry.offset + entry.len)?;
    // 이 파일의 항목은 전부 PNG로 들어 있다. BMP 항목은 헤더가 잘려 있어
    // 그대로는 못 읽으므로 받지 않는다 — 그럴 땐 그려서 쓴다.
    if !payload.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let img = crate::io::image_encoder::decode(payload).ok()?;
    if img.width == size && img.height == size {
        return Some(img);
    }
    Some(resample(&img, size))
}

struct Entry {
    offset: usize,
    len: usize,
}

/// 요청한 크기 **이상**인 것 중 가장 작은 것. 없으면 그중 가장 큰 것.
///
/// 줄이는 것은 괜찮지만 늘리면 흐려진다. 22를 달라고 하면 32에서 줄이지
/// 16을 키우지 않는다.
fn pick_entry(bytes: &[u8], want: u32) -> Option<Entry> {
    if bytes.len() < 6 || u16::from_le_bytes([bytes[2], bytes[3]]) != 1 {
        return None; // 0x00 0x00, type=1(ICO)
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut best: Option<(u32, Entry)> = None;
    for i in 0..count {
        let e = bytes.get(6 + i * 16..6 + i * 16 + 16)?;
        // 0은 256을 뜻한다 — 한 바이트에 256이 안 들어가서 생긴 약속이다.
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let offset = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        if len == 0 || offset + len > bytes.len() {
            continue;
        }
        let cand = Entry { offset, len };
        best = Some(match best {
            None => (w, cand),
            Some((bw, be)) => {
                let better = if bw >= want {
                    w >= want && w < bw // 둘 다 충분하면 작은 쪽
                } else {
                    w > bw // 아직 모자라면 큰 쪽
                };
                if better { (w, cand) } else { (bw, be) }
            }
        });
    }
    best.map(|(_, e)| e)
}

/// 정사각형으로 다시 샘플링한다. **알파를 가중치로 쓴** 상자 평균이다.
///
/// 투명한 자리의 RGB는 대개 0(검정)이라, 알파를 무시하고 평균 내면 그
/// 검정이 섞여 가장자리에 테가 생긴다. 색은 알파로 가중 평균하고 알파는
/// 따로 평균한다.
fn resample(src: &CpuImage, size: u32) -> CpuImage {
    let mut out = CpuImage::new(size, size);
    if src.width == 0 || src.height == 0 {
        return out;
    }
    for dy in 0..size {
        let y0 = (dy as u64 * src.height as u64 / size as u64) as u32;
        let y1 = (((dy + 1) as u64 * src.height as u64 / size as u64) as u32)
            .max(y0 + 1)
            .min(src.height);
        for dx in 0..size {
            let x0 = (dx as u64 * src.width as u64 / size as u64) as u32;
            let x1 = (((dx + 1) as u64 * src.width as u64 / size as u64) as u32)
                .max(x0 + 1)
                .min(src.width);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                let row = src.row(y);
                for x in x0..x1 {
                    let i = (x as usize) * 4;
                    let av = row[i + 3] as u64;
                    r += row[i] as u64 * av;
                    g += row[i + 1] as u64 * av;
                    b += row[i + 2] as u64 * av;
                    a += av;
                    n += 1;
                }
            }
            let n = n.max(1);
            let d = out.row_mut(dy);
            let i = (dx as usize) * 4;
            if a == 0 {
                d[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                d[i] = (r / a) as u8;
                d[i + 1] = (g / a) as u8;
                d[i + 2] = (b / a) as u8;
                d[i + 3] = (a / n) as u8;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 되돌아갈 자리 — 코드로 그린 아이콘
// ---------------------------------------------------------------------------

/// 선택 영역을 뜻하는 네 귀퉁이 꺾쇠와 가운데 점. 크기를 받아 그 자리에서
/// 그리므로 16·22·24·32·48·256 어느 쪽이든 선이 또렷하다.
///
/// `.ico`를 읽지 못할 때만 쓴다.
fn draw(size: u32) -> CpuImage {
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
///
/// 밝기를 손대지 않는다. 이 아이콘은 **거의 검정인 몸통에 흰 꺾쇠**가
/// 들어간 모양이라 어두운 패널에서는 꺾쇠가, 밝은 패널에서는 몸통이
/// 읽힌다 — 양쪽 다 그대로 보인다.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 아이콘 파일이 깨졌거나 경로가 어긋나면 조용히 코드 그림으로
    /// 되돌아간다. 그러면 "아이콘이 왜 다르지?"로만 보여 찾기 어렵다.
    #[test]
    fn ico_에서_읽어_온다() {
        for size in [16u32, 22, 24, 32, 48, 64, 128, 256] {
            let img = from_ico(ICO, size)
                .unwrap_or_else(|| panic!("{size}픽셀을 .ico에서 꺼내지 못했습니다"));
            assert_eq!((img.width, img.height), (size, size));
        }
    }

    /// 있는 크기는 그대로 쓰고, 없는 크기만 더 큰 것에서 줄인다.
    #[test]
    fn 요청보다_작은_것을_키우지_않는다() {
        // 22는 .ico에 없다 — 16을 키우지 말고 32에서 줄여야 한다.
        let e = pick_entry(ICO, 22).expect("항목을 고르지 못했습니다");
        let png = &ICO[e.offset..e.offset + e.len];
        let src = crate::io::image_encoder::decode(png).unwrap();
        assert_eq!(src.width, 32);
    }

    /// 투명한 자리의 검정이 섞여 가장자리에 테가 생기면 안 된다.
    #[test]
    fn 줄일_때_투명한_자리가_색을_끌고_오지_않는다() {
        let mut src = CpuImage::new(2, 2);
        // 왼쪽 위만 불투명한 흰색, 나머지는 완전 투명한 검정.
        src.row_mut(0)[..4].copy_from_slice(&[255, 255, 255, 255]);
        let out = resample(&src, 1);
        let px = out.row(0);
        assert_eq!(&px[..3], &[255, 255, 255], "색이 검정 쪽으로 끌려갔습니다");
        assert_eq!(px[3], 63, "알파는 넷의 평균이어야 합니다");
    }

    /// 이 아이콘을 손대지 않고 쓰는 근거다 — 어두운 패널에서는 흰 꺾쇠가,
    /// 밝은 패널에서는 검은 몸통이 읽힌다. 원본이 한쪽으로 쏠린 것으로
    /// 바뀌면 트레이에서 묻히므로 여기서 걸린다.
    #[test]
    fn 밝은_곳과_어두운_곳_양쪽에_쓸_색이_있다() {
        let img = render(32);
        let (mut dark, mut light) = (0u32, 0u32);
        for y in 0..img.height {
            for px in img.row(y).chunks_exact(4) {
                if px[3] < 128 {
                    continue;
                }
                let lum = (px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000;
                if lum < 64 {
                    dark += 1;
                } else if lum > 176 {
                    light += 1;
                }
            }
        }
        let need = (32 * 32) / 20; // 전체의 5%
        assert!(dark > need, "어두운 화소가 너무 적다 ({dark})");
        assert!(light > need, "밝은 화소가 너무 적어 어두운 패널에서 묻힌다 ({light})");
    }

    #[test]
    fn 빈_바이트열이면_되돌아간다() {
        assert!(from_ico(&[], 32).is_none());
        assert!(from_ico(b"not an ico", 32).is_none());
        // render는 그래도 그림을 돌려준다.
        assert_eq!(render(32).width, 32);
    }
}
