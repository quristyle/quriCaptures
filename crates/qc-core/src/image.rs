//! 캡처 코어가 주고받는 값들.

use std::fmt;

/// 가상 화면 좌표계의 사각형 (물리 픽셀).
///
/// X11은 모든 모니터를 한 좌표계에 늘어놓으므로 Windows의 "가상 데스크톱"과
/// 구조가 같다. 왼쪽 위가 원점이고, 모니터를 왼쪽에 배치하면 음수 좌표가
/// 나올 수 있다 — RandR은 루트 창을 항상 0,0에서 시작하게 잡으므로 실제로는
/// 음수가 나오지 않지만, 계산 중간에는 나올 수 있어 i32로 둔다.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub const fn from_xywh(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { left: x, top: y, right: x + w, bottom: y + h }
    }

    /// 두 점이 어느 쪽부터 찍혔는지 모를 때. 드래그 선택이 늘 이 경우다.
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self {
            left: x0.min(x1),
            top: y0.min(y1),
            right: x0.max(x1),
            bottom: y0.max(y1),
        }
    }

    pub const fn width(&self) -> i32 { self.right - self.left }
    pub const fn height(&self) -> i32 { self.bottom - self.top }
    pub const fn is_empty(&self) -> bool { self.width() <= 0 || self.height() <= 0 }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let r = Rect {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.is_empty() { Rect::default() } else { r }
    }

    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() { return *other; }
        if other.is_empty() { return *self; }
        Rect {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect { left: self.left + dx, top: self.top + dy, right: self.right + dx, bottom: self.bottom + dy }
    }

    pub fn inflate(&self, d: i32) -> Rect {
        Rect { left: self.left - d, top: self.top - d, right: self.right + d, bottom: self.bottom + d }
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}×{}+{}+{}", self.width(), self.height(), self.left, self.top)
    }
}

/// CPU 메모리의 이미지 한 장. **RGBA8, 알파 비곱셈, 위에서 아래로.**
///
/// X11은 리틀엔디언에서 BGRX 순서로 주고 Windows는 BGRA였지만, 여기서는
/// RGBA로 통일한다. 캡처 직후 한 번만 바꾸면 되는 일이고, 그 뒤로 이 이미지를
/// 만지는 쪽(tiny-skia 렌더러, image 크레이트 인코더, PNG 클립보드)이 전부
/// RGBA를 원하기 때문이다. 캡처는 한 번이고 그리기는 초당 수십 번이다.
#[derive(Clone, Default)]
pub struct CpuImage {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// 바이트 단위 행 간격. `width * 4`보다 클 수 있다 (X11이 4바이트 정렬을
    /// 요구하는 경우, 공유 메모리에서 잘라 올 때).
    pub stride: u32,
}

impl CpuImage {
    pub fn new(width: u32, height: u32) -> Self {
        let stride = width * 4;
        Self { pixels: vec![0; (stride as usize) * (height as usize)], width, height, stride }
    }

    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && !self.pixels.is_empty()
            && self.pixels.len() >= (self.stride as usize) * (self.height as usize)
    }

    pub fn byte_len(&self) -> usize { self.pixels.len() }

    pub fn row(&self, y: u32) -> &[u8] {
        let start = (y as usize) * (self.stride as usize);
        &self.pixels[start..start + (self.width as usize) * 4]
    }

    pub fn row_mut(&mut self, y: u32) -> &mut [u8] {
        let start = (y as usize) * (self.stride as usize);
        let w = (self.width as usize) * 4;
        &mut self.pixels[start..start + w]
    }

    /// 한 점의 색 (r, g, b). 오버레이의 색 추출기가 쓴다.
    pub fn pixel(&self, x: u32, y: u32) -> (u8, u8, u8) {
        if x >= self.width || y >= self.height {
            return (0, 0, 0);
        }
        let i = (y as usize) * (self.stride as usize) + (x as usize) * 4;
        (self.pixels[i], self.pixels[i + 1], self.pixels[i + 2])
    }

    /// 행 간격을 `width*4`로 좁혀 빈틈을 없앤다. 인코더와 IPC가 꽉 찬 버퍼를
    /// 전제하므로 넘기기 전에 한 번 거친다. 이미 꽉 차 있으면 아무 일도 없다.
    pub fn compact(&mut self) {
        let tight = self.width * 4;
        if self.stride == tight && self.pixels.len() == (tight as usize) * (self.height as usize) {
            return;
        }
        let mut out = vec![0u8; (tight as usize) * (self.height as usize)];
        for y in 0..self.height as usize {
            let src = y * self.stride as usize;
            let dst = y * tight as usize;
            out[dst..dst + tight as usize]
                .copy_from_slice(&self.pixels[src..src + tight as usize]);
        }
        self.pixels = out;
        self.stride = tight;
    }

    /// 일부만 잘라 새 이미지로. 바깥을 가리키면 겹치는 부분만 가져온다.
    pub fn crop(&self, rect: Rect) -> CpuImage {
        let bounds = Rect::from_xywh(0, 0, self.width as i32, self.height as i32);
        let r = rect.intersect(&bounds);
        if r.is_empty() {
            return CpuImage::default();
        }
        let mut out = CpuImage::new(r.width() as u32, r.height() as u32);
        for y in 0..out.height {
            let src_y = (r.top + y as i32) as usize;
            let src_off = src_y * self.stride as usize + (r.left as usize) * 4;
            let w = (out.width as usize) * 4;
            out.row_mut(y).copy_from_slice(&self.pixels[src_off..src_off + w]);
        }
        out
    }

    /// X11이 준 BGRX/BGRA 바이트를 제자리에서 RGBA로 돌린다.
    ///
    /// 알파 채널을 255로 밀어 두는 것이 중요하다. 루트 창에서 읽어 온 픽셀의
    /// 네 번째 바이트는 쓰레기값이거나 0인데, 0이면 PNG로 구웠을 때 통째로
    /// 투명해진다 — 붙여 넣으면 아무것도 안 보인다.
    pub fn bgrx_to_rgba_in_place(&mut self) {
        for y in 0..self.height {
            let row = self.row_mut(y);
            for px in row.chunks_exact_mut(4) {
                px.swap(0, 2);
                px[3] = 255;
            }
        }
    }

    /// 그림이 **완전히 검은가.** 캡처가 조용히 실패했는지 가리는 데 쓴다.
    ///
    /// 캡처가 실패하는 모양은 둘이다 — 오류를 돌려주거나, 성공했다며
    /// **검정 한 장**을 주거나. 앞쪽은 폴백이 받아 주지만 뒤쪽은 그대로
    /// 사용자에게 간다. 실제로 그렇게 나갔다(`win/dxgi.rs` 머리말).
    /// 그래서 받은 그림을 한 번 의심해 보는 자리를 둔다.
    ///
    /// 알파는 보지 않는다. 창 캡처에서 모서리가 투명하게 오는 일이 있는데
    /// 그것은 검은 그림이 아니다.
    ///
    /// 먼저 듬성듬성 찍어 본다. 그림 대부분은 첫 몇 점에서 바로 "검지
    /// 않다" 가 나오므로, 8MB 를 전부 훑는 것은 정말 검을 때뿐이다.
    pub fn is_blank(&self) -> bool {
        if !self.is_valid() {
            return true;
        }
        const STEP: usize = 32;
        let mut y = 0usize;
        while y < self.height as usize {
            let row = self.row(y as u32);
            let mut x = 0usize;
            while x < self.width as usize {
                let i = x * 4;
                if row[i] | row[i + 1] | row[i + 2] != 0 {
                    return false;
                }
                x += STEP;
            }
            y += STEP;
        }
        // 표본이 전부 검었다. 이제야 전부 훑는다.
        for y in 0..self.height {
            for px in self.row(y).chunks_exact(4) {
                if px[0] | px[1] | px[2] != 0 {
                    return false;
                }
            }
        }
        true
    }

    /// 알파를 전부 불투명으로. 창 캡처에서 모서리 투명도를 버릴 때 쓴다.
    pub fn force_opaque(&mut self) {
        for y in 0..self.height {
            for px in self.row_mut(y).chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
    }

    /// 평균 밝기 · 완전한 검정 비율 · 서로 다른 색의 개수.
    ///
    /// 검증 CLI가 "가속 화면이 검게 나왔는지"를 사람 눈 없이 판정하는 데
    /// 쓴다. 검정 100%가 나오면 그 백엔드로는 그 화면을 못 잡은 것이다.
    pub fn stats(&self) -> ImageStats {
        let mut sum = 0u64;
        let mut black = 0u64;
        let mut seen = std::collections::HashSet::new();
        let total = (self.width as u64) * (self.height as u64);
        // 색 다양성은 표본으로 충분하다. 4K 전체를 해시에 넣을 이유가 없다.
        let step = ((total / 200_000).max(1)) as usize;
        let mut i = 0usize;
        for y in 0..self.height {
            let row = self.row(y);
            for px in row.chunks_exact(4) {
                let (r, g, b) = (px[0] as u64, px[1] as u64, px[2] as u64);
                sum += (r * 299 + g * 587 + b * 114) / 1000;
                if r == 0 && g == 0 && b == 0 {
                    black += 1;
                }
                if i % step == 0 && seen.len() < 100_000 {
                    seen.insert((px[0], px[1], px[2]));
                }
                i += 1;
            }
        }
        ImageStats {
            mean_luma: if total == 0 { 0.0 } else { sum as f64 / total as f64 },
            black_ratio: if total == 0 { 0.0 } else { black as f64 / total as f64 },
            distinct_colors: seen.len(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ImageStats {
    pub mean_luma: f64,
    pub black_ratio: f64,
    pub distinct_colors: usize,
}

/// 캡처 백엔드 종류.
///
/// 두 OS 의 것을 한 열거형에 둔다. 섞일 일이 없고 — 한 번에 한 OS 에서만
/// 도니까 — 로그와 진단 CLI 가 `backend.name()` 하나로 끝나기 때문이다.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BackendKind {
    #[default]
    None,

    // ── X11 ──
    /// MIT-SHM + XGetImage — 공유 메모리라 X 소켓으로 픽셀이 흐르지 않는다.
    Shm,
    /// 평범한 XGetImage — 소켓으로 픽셀을 전부 실어 나른다. 안전망.
    GetImage,
    /// XComposite 이름 붙인 픽스맵 — 가려진 창도 통째로 잡는다.
    Composite,
    /// `xdg-desktop-portal` — Wayland 에서 컴포지터에게 받는다.
    Portal,

    // ── Windows ──
    /// Windows.Graphics.Capture — 가속 화면도 검게 나오지 않는다. 기본.
    Wgc,
    /// DXGI 데스크톱 중복화 — WGC 가 없는 판(10 이전)의 대안.
    DxgiDupl,
    /// GDI `BitBlt` — 마지막 안전망. 가속 화면이 검게 나올 수 있다.
    Gdi,
}

impl BackendKind {
    pub fn name(self) -> &'static str {
        match self {
            BackendKind::None => "없음",
            BackendKind::Shm => "MIT-SHM",
            BackendKind::GetImage => "XGetImage",
            BackendKind::Composite => "XComposite",
            BackendKind::Portal => "포털(Wayland)",
            BackendKind::Wgc => "WGC",
            BackendKind::DxgiDupl => "DXGI 중복화",
            BackendKind::Gdi => "GDI",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_image_is_blank() {
        assert!(CpuImage::new(1920, 1080).is_blank());
    }

    /// **표본 사이에 찍힌 한 점**도 놓치지 않아야 한다. 32픽셀 간격으로
    /// 훑다가 못 보고 지나치면 멀쩡한 그림을 "캡처 실패" 로 버린다.
    #[test]
    fn one_lit_pixel_between_samples_is_not_blank() {
        let mut img = CpuImage::new(100, 100);
        let i = 7 * (img.stride as usize) + 13 * 4;
        img.pixels[i + 1] = 1; // 초록 1 — 눈에도 안 보일 값
        assert!(!img.is_blank());
    }

    /// 알파만 채워진 그림은 검은 그림이다. 창 캡처가 모서리를 투명하게
    /// 주는 일이 있어 알파는 보지 않는다.
    #[test]
    fn alpha_alone_does_not_count() {
        let mut img = CpuImage::new(8, 8);
        img.force_opaque();
        assert!(img.is_blank());
    }

    #[test]
    fn empty_image_counts_as_blank() {
        assert!(CpuImage::new(0, 0).is_blank());
    }
}
