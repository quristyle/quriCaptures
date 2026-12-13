//! X 서버와의 연결 한 개와, 그 위에 얹힌 것들.
//!
//! 세 바이너리 전부 이걸로 시작한다. 연결을 여는 데 드는 시간(실측 1~2ms)과
//! 아톰을 미리 받아 두는 비용(왕복 한 번)을 프로세스마다 한 번만 치르려고
//! 한곳에 모았다. 아톰을 쓸 때마다 `InternAtom`을 보내면 그 왕복이 전부
//! 캡처 지연으로 쌓인다.

use std::sync::Arc;

use qc_core::image::CpuImage;

use x11rb::connection::Connection;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, Screen, Visualid, Window};
use x11rb::rust_connection::RustConnection;

use qc_core::{qc_debug, qc_warn};

x11rb::atom_manager! {
    /// 쓰는 아톰 전부. 연결을 열 때 한 번에 받아 둔다.
    pub Atoms: AtomsCookie {
        // --- 창 관리자 규약 (EWMH) ---
        _NET_SUPPORTED,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_FRAME_EXTENTS,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_ICON,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_DESKTOP,
        _NET_CURRENT_DESKTOP,
        // 패널·독을 뺀 자리. RandR 은 모니터 크기만 알고 패널은 모른다.
        _NET_WORKAREA,
        _NET_WM_BYPASS_COMPOSITOR,
        // GTK 앱은 창 안쪽에 그림자 여백을 둔다. 눈에 보이는 경계를 구하려면
        // 이 값을 빼야 한다 — Windows의 DWMWA_EXTENDED_FRAME_BOUNDS 자리다.
        _GTK_FRAME_EXTENTS,
        _MOTIF_WM_HINTS,

        // --- 고전 규약 ---
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_STATE,
        // 최소화(아이콘화)를 부탁하는 고전 규약.
        WM_CHANGE_STATE,
        WM_CLASS,
        UTF8_STRING,

        // --- 셀렉션(클립보드) ---
        CLIPBOARD,
        PRIMARY,
        TARGETS,
        MULTIPLE,
        TIMESTAMP,
        INCR,
        SAVE_TARGETS,
        CLIPBOARD_MANAGER,
        ATOM_PAIR,
        image_png: b"image/png",
        image_bmp: b"image/bmp",
        image_jpeg: b"image/jpeg",
        image_webp: b"image/webp",
        text_uri_list: b"text/uri-list",
        text_plain_utf8: b"text/plain;charset=utf-8",
        text_plain: b"text/plain",
        png_upper: b"PNG",

        // --- 우리 것 ---
        QC_SELECTION_TARGET,
    }
}

/// 어떤 확장이 살아 있는지. 없으면 그 길을 빼고 돌아간다.
#[derive(Clone, Copy, Debug, Default)]
pub struct Extensions {
    pub shm: bool,
    pub shm_fd: bool,
    pub xfixes: bool,
    pub randr: bool,
    pub composite: bool,
}

/// 픽셀 한 개가 메모리에 어떻게 놓이는지. GetImage가 준 바이트를 RGBA로
/// 돌릴 때 쓴다.
#[derive(Clone, Copy, Debug)]
pub struct PixelLayout {
    pub bits_per_pixel: u8,
    pub red_shift: u32,
    pub green_shift: u32,
    pub blue_shift: u32,
    pub red_bits: u32,
    pub green_bits: u32,
    pub blue_bits: u32,
}

impl PixelLayout {
    fn from_masks(bits_per_pixel: u8, r: u32, g: u32, b: u32) -> Self {
        let shift = |m: u32| m.trailing_zeros();
        let bits = |m: u32| m.count_ones();
        Self {
            bits_per_pixel,
            red_shift: shift(r),
            green_shift: shift(g),
            blue_shift: shift(b),
            red_bits: bits(r).max(1),
            green_bits: bits(g).max(1),
            blue_bits: bits(b).max(1),
        }
    }

    /// 거의 모든 X 서버가 쓰는 배치. 리틀엔디언 32비트에서 바이트가
    /// B G R X 순으로 놓인다.
    pub fn is_plain_bgrx(&self) -> bool {
        self.bits_per_pixel == 32
            && self.red_shift == 16
            && self.green_shift == 8
            && self.blue_shift == 0
            && self.red_bits == 8
            && self.green_bits == 8
            && self.blue_bits == 8
    }
}

pub struct X11 {
    pub conn: RustConnection,
    pub screen_num: usize,
    pub root: Window,
    pub root_depth: u8,
    pub root_visual: Visualid,
    pub width: u16,
    pub height: u16,
    pub atoms: Atoms,
    pub ext: Extensions,
    pub layout: PixelLayout,
}

pub type SharedX11 = Arc<X11>;

impl X11 {
    /// `$DISPLAY`로 연결한다. Wayland 세션에서도 Xwayland가 떠 있으면 열린다.
    pub fn connect() -> Result<SharedX11, String> {
        let (conn, screen_num) = x11rb::connect(None)
            .map_err(|e| format!("X 서버에 연결하지 못했습니다 ($DISPLAY={}): {e}",
                std::env::var("DISPLAY").unwrap_or_else(|_| "(없음)".into())))?;

        let atoms = Atoms::new(&conn)
            .map_err(|e| format!("아톰을 요청하지 못했습니다: {e}"))?
            .reply()
            .map_err(|e| format!("아톰을 받지 못했습니다: {e}"))?;

        let setup = conn.setup().clone();
        let screen: Screen = setup.roots[screen_num].clone();

        // 확장 확인. 없다고 실패로 보지 않는다 — 전부 폴백 경로가 있다.
        let ext = Extensions {
            shm: conn
                .shm_query_version()
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| {
                    qc_debug!("MIT-SHM {}.{} (pixmaps={})", r.major_version, r.minor_version, r.shared_pixmaps);
                    true
                })
                .unwrap_or(false),
            shm_fd: false,
            xfixes: conn
                .xfixes_query_version(5, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some(),
            randr: conn
                .randr_query_version(1, 5)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some(),
            composite: conn
                .composite_query_version(0, 4)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some(),
        };
        if !ext.shm {
            qc_warn!("MIT-SHM을 쓸 수 없습니다 — 픽셀을 소켓으로 나릅니다 (느림)");
        }

        // 루트 비주얼의 채널 배치를 찾는다.
        let mut masks = (0x00FF0000u32, 0x0000FF00u32, 0x000000FFu32);
        'outer: for depth in &screen.allowed_depths {
            for v in &depth.visuals {
                if v.visual_id == screen.root_visual {
                    masks = (v.red_mask, v.green_mask, v.blue_mask);
                    break 'outer;
                }
            }
        }
        let bpp = setup
            .pixmap_formats
            .iter()
            .find(|f| f.depth == screen.root_depth)
            .map(|f| f.bits_per_pixel)
            .unwrap_or(32);
        let layout = PixelLayout::from_masks(bpp, masks.0, masks.1, masks.2);

        qc_debug!(
            "X11 연결: 화면 {}×{} 깊이 {} bpp {} (SHM={} XFIXES={} RANDR={} COMPOSITE={})",
            screen.width_in_pixels, screen.height_in_pixels, screen.root_depth, bpp,
            ext.shm, ext.xfixes, ext.randr, ext.composite
        );

        Ok(Arc::new(X11 {
            conn,
            screen_num,
            root: screen.root,
            root_depth: screen.root_depth,
            root_visual: screen.root_visual,
            width: screen.width_in_pixels,
            height: screen.height_in_pixels,
            atoms,
            ext,
            layout,
        }))
    }

    pub fn screen(&self) -> &Screen {
        &self.conn.setup().roots[self.screen_num]
    }

    /// 루트 창 전체를 덮는 사각형. 모니터를 여러 대 쓰면 그 전부를 합친 크기다.
    pub fn virtual_rect(&self) -> qc_core::image::Rect {
        qc_core::image::Rect::from_xywh(0, 0, self.width as i32, self.height as i32)
    }

    /// 화면 크기는 모니터를 꽂거나 빼면 바뀐다. 캡처 직전에 다시 읽는다.
    pub fn refresh_screen_size(&self) -> qc_core::image::Rect {
        match self.conn.get_geometry(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(g) => qc_core::image::Rect::from_xywh(0, 0, g.width as i32, g.height as i32),
            None => self.virtual_rect(),
        }
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }

    /// 창 속성 하나를 32비트 값 배열로 읽는다. 없으면 빈 벡터.
    pub fn get_prop32(&self, window: Window, prop: u32, ty: u32) -> Vec<u32> {
        self.conn
            .get_property(false, window, prop, ty, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    /// UTF-8 문자열 속성. `_NET_WM_NAME` 같은 것.
    pub fn get_prop_text(&self, window: Window, prop: u32) -> Option<String> {
        let reply = self
            .conn
            .get_property(false, window, prop, x11rb::protocol::xproto::AtomEnum::ANY, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        if reply.value.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string())
    }
}

/// X 리소스 DB의 `Xft.dpi`.
///
/// 데스크톱이 **글자 크기 배율을 여기에 적어 둔다.** GNOME의 「큰 텍스트」를
/// 켜면 `text-scaling-factor`와 함께 이 값도 `96 × 배율`로 바뀌고, 화면
/// 배율(HiDPI)을 올려도 같이 바뀐다. 그래서 둘 중 하나만 봐야 하고, 더
/// 많은 경우를 덮는 이쪽을 본다(`qc_core::render::scale`).
///
/// 리소스 DB는 루트 창의 `RESOURCE_MANAGER` 속성에 `키:\t값` 줄들로 들어
/// 있다. `xrdb`를 불러도 같은 것을 읽지만, 그 명령이 깔려 있지 않은 환경이
/// 있어 속성을 직접 본다.
pub fn xft_dpi(x11: &X11) -> Option<f32> {
    const RESOURCE_MANAGER: u32 = 23; // 미리 정의된 아톰이라 intern 할 것이 없다
    let text = x11.get_prop_text(x11.root, RESOURCE_MANAGER)?;
    for line in text.lines() {
        // 콜론이 없는 줄(주석·빈 줄)은 건너뛴다. 여기서 `?`로 빠져나가면
        // 그 줄 하나 때문에 나머지를 못 본다.
        let Some((key, value)) = line.split_once(':') else { continue };
        if key.trim() == "Xft.dpi" {
            return value.trim().parse::<f32>().ok().filter(|d| (48.0..=480.0).contains(d));
        }
    }
    None
}

/// 지금 커서가 있는 자리. 캡처 대상 모니터를 고를 때 쓴다.
pub fn pointer_position(x11: &X11) -> (i32, i32) {
    x11.conn
        .query_pointer(x11.root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| (r.root_x as i32, r.root_y as i32))
        .unwrap_or((0, 0))
}

// ---------------------------------------------------------------------------
// 바이트 배치 변환
// ---------------------------------------------------------------------------

/// X 서버가 준 바이트를 RGBA8로 돌린다.
///
/// 거의 모든 경우가 32비트 BGRX라, 그 하나를 따로 빼서 바이트만 맞바꾼다.
/// 일반 경로는 비트 마스크를 그대로 따라가므로 10비트 색이나 16비트 모드도
/// 받아 내지만, 픽셀마다 시프트가 들어가 몇 배 느리다.
pub fn convert(raw: &[u8], width: u32, height: u32, layout: &PixelLayout) -> CpuImage {
    let mut out = CpuImage::new(width, height);
    let bpp = (layout.bits_per_pixel as usize + 7) / 8;
    let src_stride = width as usize * bpp;

    if layout.is_plain_bgrx() {
        for y in 0..height as usize {
            let src = &raw[(y * src_stride).min(raw.len())..];
            let take = src_stride.min(src.len());
            let dst = out.row_mut(y as u32);
            let n = take.min(dst.len());
            dst[..n].copy_from_slice(&src[..n]);
            for px in dst[..n].chunks_exact_mut(4) {
                px.swap(0, 2);
                // 루트 창의 네 번째 바이트는 쓰레기값이다. 0이 들어오면
                // PNG가 통째로 투명해져 "붙여 넣었는데 아무것도 안 보인다"가
                // 된다 — 실제로 그렇게 났다.
                px[3] = 255;
            }
        }
        return out;
    }

    let expand = |value: u32, bits: u32| -> u8 {
        if bits >= 8 {
            (value >> (bits - 8)) as u8
        } else {
            // 4비트·5비트 채널을 8비트로 늘릴 때 그냥 왼쪽으로 밀면 최대값이
            // 255에 못 미쳐 전체가 어두워진다. 상위 비트를 아래로 복제한다.
            let v = value << (8 - bits);
            (v | (v >> bits)) as u8
        }
    };
    let rmask = ((1u64 << layout.red_bits) - 1) as u32;
    let gmask = ((1u64 << layout.green_bits) - 1) as u32;
    let bmask = ((1u64 << layout.blue_bits) - 1) as u32;

    for y in 0..height as usize {
        let src_row = &raw[(y * src_stride).min(raw.len())..];
        let dst = out.row_mut(y as u32);
        for x in 0..width as usize {
            let off = x * bpp;
            if off + bpp > src_row.len() {
                break;
            }
            let mut value = 0u32;
            for (i, b) in src_row[off..off + bpp].iter().enumerate() {
                value |= (*b as u32) << (8 * i); // 리틀엔디언
            }
            let d = x * 4;
            dst[d] = expand((value >> layout.red_shift) & rmask, layout.red_bits);
            dst[d + 1] = expand((value >> layout.green_shift) & gmask, layout.green_bits);
            dst[d + 2] = expand((value >> layout.blue_shift) & bmask, layout.blue_bits);
            dst[d + 3] = 255;
        }
    }
    out
}
