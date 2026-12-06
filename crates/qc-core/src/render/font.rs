//! 글자 그리기. Windows 판의 DirectWrite 자리.
//!
//! 글꼴 파일을 직접 찾아 읽고 `ab_glyph`로 글리프를 굽는다. fontconfig를
//! 쓰지 않는 이유는 단순하다 — 그쪽은 C 라이브러리라 빌드에 dev 패키지가
//! 필요해지고, 우리에게 필요한 것은 "한글과 영문이 나오는 글꼴 하나"뿐이다.
//!
//! 한글 때문에 폴백이 반드시 있어야 한다. DejaVu Sans에는 한글 글리프가
//! 없어서 그것만 쓰면 전부 두부(□)가 된다. 그래서 글리프가 없으면 다음
//! 글꼴로 넘어가며 찾는다.

use std::path::Path;
use std::sync::Arc;

use ab_glyph::{Font as _, FontRef, Glyph, PxScale, ScaleFont as _};

use crate::{qc_debug, qc_warn};

/// 찾아볼 글꼴 파일. 앞쪽이 우선이다.
///
/// 한글이 들어간 글꼴을 먼저 둔다. 우분투에 기본으로 깔리는 Noto Sans CJK가
/// 라틴 문자까지 잘 그리므로, 대개 첫 번째에서 끝난다.
#[cfg(unix)]
const CANDIDATES: &[(&str, usize)] = &[
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJKkr-Regular.otf", 0),
    ("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/truetype/nanum/NanumGothic.ttf", 0),
    ("/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf", 0),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
    ("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf", 0),
];

#[cfg(unix)]
const BOLD_CANDIDATES: &[(&str, usize)] = &[
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", 0),
    ("/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf", 0),
    ("/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf", 0),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 0),
    ("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf", 0),
];

/// Windows에 늘 있는 글꼴. 맑은 고딕이 한글과 라틴을 함께 그리므로
/// 대개 첫 번째에서 끝난다. 세그오 UI를 뒤에 둬서 기호가 빠졌을 때 받는다.
#[cfg(windows)]
const CANDIDATES: &[(&str, usize)] = &[
    ("C:\\Windows\\Fonts\\malgun.ttf", 0),   // 맑은 고딕
    ("C:\\Windows\\Fonts\\segoeui.ttf", 0),  // Segoe UI
    ("C:\\Windows\\Fonts\\gulim.ttc", 0),    // 굴림 (구형 설치)
    ("C:\\Windows\\Fonts\\arial.ttf", 0),
];

#[cfg(windows)]
const BOLD_CANDIDATES: &[(&str, usize)] = &[
    ("C:\\Windows\\Fonts\\malgunbd.ttf", 0),
    ("C:\\Windows\\Fonts\\segoeuib.ttf", 0),
    ("C:\\Windows\\Fonts\\arialbd.ttf", 0),
];

/// 글꼴 파일을 읽기 전용으로 **메모리에 매핑**한 것.
///
/// `std::fs::read`로 통째로 읽으면 안 된다. 우분투의 Noto Sans CJK는 한 벌이
/// 19MB고 굵은 것까지 두 벌이면 38MB인데, 그게 **프로세스마다** 상주 메모리에
/// 얹힌다(캡처·편집 창 둘이면 76MB). 실제로 재어 보니 캡처 본체의 RSS
/// 67MB 중 대부분이 이것이었다.
///
/// 매핑하면 커널이 **실제로 쓴 쪽만** 올리고, 그 페이지를 여러 프로세스가
/// 공유한다. 한글 글리프를 몇 자 그리자고 19MB를 전부 올릴 이유가 없다.
///
/// 프로세스가 끝날 때까지 두므로 `munmap`하지 않는다 — 글꼴은 시작부터
/// 끝까지 쓰인다.
struct Mapped {
    ptr: *mut u8,
    len: usize,
    #[cfg(windows)]
    mapping: windows::Win32::Foundation::HANDLE,
}

// 읽기 전용 매핑이라 스레드 사이에서 안전하다.
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}

impl Mapped {
    #[cfg(unix)]
    fn open(path: &Path) -> Option<Mapped> {
        use std::ffi::CString;
        let c = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        unsafe {
            let fd = libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
            if fd < 0 {
                return None;
            }
            let mut st: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut st) != 0 || st.st_size <= 0 {
                libc::close(fd);
                return None;
            }
            let len = st.st_size as usize;
            let ptr = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0);
            libc::close(fd);
            if ptr == libc::MAP_FAILED {
                return None;
            }
            Some(Mapped { ptr: ptr as *mut u8, len })
        }
    }

    /// Windows도 같은 뜻의 길이 있다. `CreateFileMapping` + `MapViewOfFile`로
    /// 읽기 전용 매핑을 걸면 커널이 쓴 쪽만 올리고 프로세스끼리 공유한다.
    #[cfg(windows)]
    fn open(path: &Path) -> Option<Mapped> {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, GetFileSizeEx, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ,
            OPEN_EXISTING,
        };
        use windows::Win32::System::Memory::{
            CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
        };

        let wide = HSTRING::from(path.as_os_str().to_string_lossy().as_ref());
        unsafe {
            let file = CreateFileW(
                &wide,
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .ok()?;

            let mut size = 0i64;
            if GetFileSizeEx(file, &mut size).is_err() || size <= 0 {
                let _ = CloseHandle(file);
                return None;
            }
            let mapping = CreateFileMappingW(file, None, PAGE_READONLY, 0, 0, None).ok();
            let _ = CloseHandle(file);
            let mapping = mapping?;

            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            if view.Value.is_null() {
                let _ = CloseHandle(mapping);
                return None;
            }
            Some(Mapped { ptr: view.Value as *mut u8, len: size as usize, mapping })
        }
    }

    /// 프로세스가 끝날 때까지 살아 있으므로 `'static`으로 본다.
    fn slice(&self) -> &'static [u8] {
        unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Memory::{UnmapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS};
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.ptr as *mut _ });
            let _ = CloseHandle(self.mapping);
        }
    }
}

/// 글꼴 여러 벌. 앞에서부터 글리프를 찾는다.
pub struct FontSet {
    fonts: Vec<FontRef<'static>>,
    bold: Vec<FontRef<'static>>,
    /// 위 `FontRef`들이 가리키는 매핑. 먼저 떨어지면 안 되므로 같이 들고 있다.
    _maps: Vec<Mapped>,
}

pub type SharedFonts = Arc<FontSet>;

impl FontSet {
    /// 시스템에서 쓸 만한 글꼴을 찾아 연다. 하나도 못 찾으면 `None`.
    pub fn load() -> Option<SharedFonts> {
        let mut maps = Vec::new();
        let mut fonts = load_list(CANDIDATES, &mut maps);
        if fonts.is_empty() {
            // 후보가 전부 없으면 폰트 디렉터리를 훑는다. 배포판마다 경로가
            // 달라서, 목록에만 기대면 엉뚱한 배포판에서 글자가 통째로 안 나온다.
            fonts = scan_font_dirs(&mut maps);
            if fonts.is_empty() {
                qc_warn!("쓸 수 있는 글꼴을 찾지 못했습니다 — 글자가 그려지지 않습니다");
                return None;
            }
            return Some(Arc::new(FontSet { bold: Vec::new(), fonts, _maps: maps }));
        }
        let bold = load_list(BOLD_CANDIDATES, &mut maps);
        let total: usize = maps.iter().map(|m| m.len).sum();
        qc_debug!(
            "글꼴 {}벌 (굵게 {}벌) — {:.1}MB 매핑 (실제 상주는 쓴 만큼만)",
            fonts.len(), bold.len(), total as f64 / (1024.0 * 1024.0)
        );
        Some(Arc::new(FontSet { fonts, bold, _maps: maps }))
    }

    fn pick(&self, bold: bool) -> &[FontRef<'static>] {
        if bold && !self.bold.is_empty() {
            &self.bold
        } else {
            &self.fonts
        }
    }

    /// 그 글자를 가진 첫 글꼴과 글리프 id.
    fn glyph_for(&self, ch: char, bold: bool) -> Option<(&FontRef<'static>, ab_glyph::GlyphId)> {
        for f in self.pick(bold) {
            let id = f.glyph_id(ch);
            if id.0 != 0 {
                return Some((f, id));
            }
        }
        // 어디에도 없으면 첫 글꼴의 .notdef로 그린다 — 두부라도 보이는 편이
        // 아무것도 안 보이는 것보다 낫다.
        self.pick(bold).first().map(|f| (f, f.glyph_id(ch)))
    }

    /// 그 글자가 **실제로 그려지는 높이**가 `target_px`가 되는 글자 크기.
    ///
    /// 아이콘 자리에 글자를 넣을 때 필요하다. 글자 크기(em)와 눈에 보이는
    /// 높이의 비는 글꼴마다 다르다 — 특히 Noto Sans CJK는 한자를 담느라
    /// em 상자가 커서, 같은 수를 줘도 라틴 글자가 눈에 띄게 작게 나온다.
    /// Windows 판(DirectWrite)과 같은 크기로 맞추려면 em이 아니라 **그려진
    /// 높이**를 기준으로 삼아야 한다.
    ///
    /// 기준 크기에서 한 번 재고 비례로 늘린다 — 글리프 외곽선은 크기에
    /// 선형이라 이 한 번으로 정확하다.
    pub fn size_for_glyph_height(&self, ch: char, target_px: f32, bold: bool) -> f32 {
        const PROBE: f32 = 100.0;
        let Some((font, id)) = self.glyph_for(ch, bold) else {
            return target_px;
        };
        let glyph = id.with_scale_and_position(PROBE, ab_glyph::point(0.0, 0.0));
        let Some(outlined) = font.outline_glyph(glyph) else {
            return target_px;
        };
        let h = outlined.px_bounds().height();
        if h <= 0.1 {
            return target_px;
        }
        (target_px * PROBE / h).clamp(1.0, 400.0)
    }

    /// 그 글자를 실제로 그릴 수 있는지.
    ///
    /// 툴바 아이콘을 글리프로 찍으므로 이걸 꼭 확인해야 한다. 글꼴에 없는
    /// 문자는 두부(□)로 나오는데, 아이콘 자리에 두부가 뜨면 무슨 버튼인지
    /// 알 수 없다. 배포판마다 깔린 글꼴이 달라서 "우분투에서 됐으니 됐다"가
    /// 통하지 않는다.
    pub fn has_glyph(&self, ch: char, bold: bool) -> bool {
        self.pick(bold).iter().any(|f| f.glyph_id(ch).0 != 0)
    }

    /// 후보 중 그릴 수 있는 첫 글자. 전부 없으면 마지막 것을 돌려준다
    /// (보통 ASCII 한 글자를 마지막에 둔다).
    pub fn pick_glyph<'a>(&self, candidates: &[&'a str]) -> &'a str {
        for c in candidates {
            let mut chars = c.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => {
                    if self.has_glyph(ch, false) {
                        return c;
                    }
                }
                // 여러 글자면 글자별로 확인한다.
                _ => {
                    if c.chars().all(|ch| self.has_glyph(ch, false)) {
                        return c;
                    }
                }
            }
        }
        candidates.last().copied().unwrap_or("?")
    }

    /// 줄 상자 높이를 em으로 나눈 비.
    ///
    /// `PxScale`이 받는 수는 em이 **아니라** 이 줄 상자 높이(ascent −
    /// descent)다. 그래서 `size`를 13으로 주면 실제 글자는 `13 / 이 비`
    /// 만큼의 em으로 그려진다. 데스크톱 글꼴 크기(pt→px는 em이다)와
    /// 맞추려면 이 비를 알아야 한다 — `render::scale`이 쓴다.
    ///
    /// 글꼴마다 다르다. DejaVu는 1.17쯤이고, 한자까지 담은 Noto Sans CJK는
    /// em 상자가 커서 더 크다.
    pub fn line_box_per_em(&self) -> f32 {
        self.fonts
            .first()
            .and_then(|f| {
                let upem = f.units_per_em()?;
                (upem > 0.0).then(|| f.height_unscaled() / upem)
            })
            .filter(|r| (0.5..=3.0).contains(r))
            .unwrap_or(1.17)
    }

    /// 글자 높이 관련 값. 줄 간격과 세로 가운데 맞춤에 쓴다.
    pub fn metrics(&self, size: f32, bold: bool) -> TextMetrics {
        let Some(f) = self.pick(bold).first() else {
            return TextMetrics { ascent: size * 0.8, descent: size * 0.2, line_height: size * 1.2 };
        };
        let sf = f.as_scaled(PxScale::from(size));
        TextMetrics {
            ascent: sf.ascent(),
            descent: -sf.descent(),
            line_height: sf.height() + sf.line_gap(),
        }
    }

    /// 그렸을 때 가로로 몇 픽셀을 차지하는지.
    pub fn measure(&self, text: &str, size: f32, bold: bool) -> f32 {
        let mut x = 0.0f32;
        for ch in text.chars() {
            if ch == '\n' {
                continue;
            }
            let Some((f, id)) = self.glyph_for(ch, bold) else { continue };
            x += f.as_scaled(PxScale::from(size)).h_advance(id);
        }
        x
    }

    /// 주어진 너비에 맞게 끝을 `…`로 줄인다.
    pub fn ellipsize(&self, text: &str, size: f32, bold: bool, max_width: f32) -> String {
        if self.measure(text, size, bold) <= max_width {
            return text.to_string();
        }
        let dots = self.measure("…", size, bold);
        let mut out = String::new();
        let mut w = 0.0;
        for ch in text.chars() {
            let Some((f, id)) = self.glyph_for(ch, bold) else { continue };
            let adv = f.as_scaled(PxScale::from(size)).h_advance(id);
            if w + adv + dots > max_width {
                break;
            }
            out.push(ch);
            w += adv;
        }
        out.push('…');
        out
    }

    /// 글자를 픽스맵에 그린다. `(x, y)`는 **기준선 왼쪽 끝**이다.
    ///
    /// 그려진 폭을 돌려준다 — 이어서 다른 색으로 더 쓸 때 쓴다.
    pub fn draw(
        &self,
        target: &mut tiny_skia::Pixmap,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        bold: bool,
        color: tiny_skia::Color,
    ) -> f32 {
        let (tw, th) = (target.width() as i32, target.height() as i32);
        let data = target.pixels_mut();
        let (cr, cg, cb, ca) = (
            color.red() * 255.0,
            color.green() * 255.0,
            color.blue() * 255.0,
            color.alpha(),
        );

        let mut pen = x;
        for ch in text.chars() {
            if ch == '\n' {
                continue;
            }
            let Some((font, id)) = self.glyph_for(ch, bold) else { continue };
            let scaled = font.as_scaled(PxScale::from(size));
            let advance = scaled.h_advance(id);

            let glyph: Glyph = id.with_scale_and_position(size, ab_glyph::point(pen, y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, coverage| {
                    if coverage <= 0.001 {
                        return;
                    }
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px < 0 || py < 0 || px >= tw || py >= th {
                        return;
                    }
                    let a = (coverage * ca).clamp(0.0, 1.0);
                    let idx = (py as usize) * (tw as usize) + (px as usize);
                    let dst = data[idx];
                    // tiny-skia의 픽셀은 알파가 곱해진 값이다. 같은 규칙으로 섞는다.
                    let inv = 1.0 - a;
                    let nr = cr * a + dst.red() as f32 * inv;
                    let ng = cg * a + dst.green() as f32 * inv;
                    let nb = cb * a + dst.blue() as f32 * inv;
                    let na = a * 255.0 + dst.alpha() as f32 * inv;
                    data[idx] = tiny_skia::PremultipliedColorU8::from_rgba(
                        nr.round().clamp(0.0, 255.0) as u8,
                        ng.round().clamp(0.0, 255.0) as u8,
                        nb.round().clamp(0.0, 255.0) as u8,
                        na.round().clamp(0.0, 255.0) as u8,
                    )
                    .unwrap_or(dst);
                });
            }
            pen += advance;
        }
        pen - x
    }

    /// 왼쪽 위 좌표로 그린다. 기준선을 매번 계산하기 번거로운 자리를 위해.
    pub fn draw_top_left(
        &self,
        target: &mut tiny_skia::Pixmap,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        bold: bool,
        color: tiny_skia::Color,
    ) -> f32 {
        let m = self.metrics(size, bold);
        self.draw(target, text, x, y + m.ascent, size, bold, color)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TextMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
}

fn load_list(list: &[(&str, usize)], maps: &mut Vec<Mapped>) -> Vec<FontRef<'static>> {
    let mut out = Vec::new();
    for (path, index) in list {
        let Some(m) = Mapped::open(Path::new(path)) else { continue };
        match FontRef::try_from_slice_and_index(m.slice(), *index as u32) {
            Ok(f) => {
                out.push(f);
                maps.push(m);
            }
            Err(_) => drop(m),
        }
        // 두 벌이면 충분하다. 첫 벌이 한글까지 그리고, 둘째는 그 글꼴에 없는
        // 라틴 기호를 받는 자리다. 더 쌓으면 글리프를 찾는 비용만 는다.
        if out.len() >= 2 {
            break;
        }
    }
    out
}

/// 후보 경로가 전부 빗나갔을 때 쓰는 안전망. 글꼴 디렉터리를 얕게 훑는다.
fn scan_font_dirs(maps: &mut Vec<Mapped>) -> Vec<FontRef<'static>> {
    #[cfg(unix)]
    let dirs = ["/usr/share/fonts", "/usr/local/share/fonts"];
    #[cfg(windows)]
    let dirs = ["C:\\Windows\\Fonts"];
    let mut found: Vec<std::path::PathBuf> = Vec::new();
    for d in dirs {
        collect_fonts(std::path::Path::new(d), 0, &mut found);
    }
    // 한글이 들어 있을 법한 이름을 앞으로 당긴다.
    found.sort_by_key(|p| {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        let korean = name.contains("cjk") || name.contains("nanum") || name.contains("kr");
        (!korean, name)
    });
    let mut out = Vec::new();
    for p in found.into_iter().take(8) {
        let Some(m) = Mapped::open(&p) else { continue };
        if let Ok(f) = FontRef::try_from_slice_and_index(m.slice(), 0) {
            out.push(f);
            maps.push(m);
        }
        if out.len() >= 2 {
            break;
        }
    }
    out
}

fn collect_fonts(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    if depth > 3 || out.len() > 200 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            collect_fonts(&path, depth + 1, out);
        } else if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
            if matches!(ext.to_lowercase().as_str(), "ttf" | "otf" | "ttc") {
                out.push(path);
            }
        }
    }
}
