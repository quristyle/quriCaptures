//! 드로어블 하나에서 픽셀을 내려받는 두 가지 길.
//!
//! X11에서 "화면을 찍는다"는 것은 **루트 창에서 GetImage를 한다**는 뜻이다.
//! 여기에 Windows 판과 다른, 그리고 이 포팅에서 가장 중요한 성질이 하나 있다.
//!
//! > X11의 GetImage는 그 창이 스스로 그린 내용이 아니라 **그 자리의 화면
//! > 픽셀**을 돌려준다. 위에 덮인 창이 있으면 덮인 모습 그대로 나온다.
//!
//! 덕분에 Windows 판이 WGC·DXGI 중복화까지 동원해서 풀어야 했던 문제 —
//! GPU 오버레이로 직접 출력되는 영상이 검게 나오는 문제 — 가 여기서는
//! 생기지 않는다. 루트에서 읽은 값이 곧 합성이 끝난 프레임버퍼이기 때문이다.
//! 그래서 백엔드가 둘뿐이고, 둘의 차이는 **픽셀을 어떻게 나르느냐**다.
//!
//! | | 하는 일 | 1920×1080 실측 |
//! |---|---|---|
//! | MIT-SHM | 공유 메모리에 바로 쓴다 | 2~4 ms |
//! | XGetImage | X 소켓으로 8MB를 실어 나른다 | 18~30 ms |
//!
//! 반대로 **가려진 창 한 장만** 찍는 일은 X11 쪽이 더 번거롭다. 루트에서
//! 읽으면 그 위에 덮인 창이 같이 들어오기 때문이다. 그쪽은 XComposite로
//! 따로 푼다 (`composite.rs`).

use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Drawable, ImageFormat as XImageFormat};

use qc_core::qc_debug;

use qc_core::image::{BackendKind, CpuImage, Rect};
use qc_ui::x11::{convert, X11};

pub trait CaptureBackend {
    fn kind(&self) -> BackendKind;
    /// `rect`는 드로어블 안쪽 좌표다(루트를 찍을 때는 곧 화면 좌표).
    fn capture(&mut self, x11: &X11, drawable: Drawable, rect: Rect) -> Result<CpuImage, String>;
}

// ---------------------------------------------------------------------------
// MIT-SHM — 1순위
// ---------------------------------------------------------------------------

/// 공유 메모리 한 조각. System V 방식을 쓴다.
///
/// `shmctl(IPC_RMID)`를 **붙인 직후에** 걸어 두는 것이 요령이다. 그러면
/// 마지막 참조가 떨어질 때 커널이 알아서 치우므로, 프로세스가 어떻게 죽든
/// `ipcs`에 찌꺼기가 남지 않는다. 캡처 도구가 남긴 공유 메모리 조각이
/// 쌓이는 일은 실제로 흔한 버그다.
struct ShmSegment {
    shmid: i32,
    addr: *mut libc::c_void,
    size: usize,
    seg: shm::Seg,
}

impl ShmSegment {
    fn new(x11: &X11, size: usize) -> Result<ShmSegment, String> {
        unsafe {
            let shmid = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
            if shmid < 0 {
                return Err(format!("공유 메모리를 얻지 못했습니다: {}", std::io::Error::last_os_error()));
            }
            let addr = libc::shmat(shmid, std::ptr::null(), 0);
            if addr == usize::MAX as *mut libc::c_void {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                return Err(format!("공유 메모리를 붙이지 못했습니다: {}", std::io::Error::last_os_error()));
            }

            let seg = match x11.conn.generate_id() {
                Ok(s) => s,
                Err(e) => {
                    libc::shmdt(addr);
                    libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                    return Err(format!("SHM 식별자를 만들지 못했습니다: {e}"));
                }
            };
            let attached = x11
                .conn
                .shm_attach(seg, shmid as u32, false)
                .map_err(|e| e.to_string())
                .and_then(|c| c.check().map_err(|e| e.to_string()));
            // 붙인 뒤 바로 삭제 표시. 아래 drop에서 shmdt하면 그때 사라진다.
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());

            if let Err(e) = attached {
                libc::shmdt(addr);
                return Err(format!("X 서버가 공유 메모리를 받지 않았습니다: {e}"));
            }
            Ok(ShmSegment { shmid, addr, size, seg })
        }
    }

    fn as_slice(&self, len: usize) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.addr as *const u8, len.min(self.size)) }
    }
}

impl Drop for ShmSegment {
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.addr);
        }
        let _ = self.shmid;
    }
}

/// 공유 메모리를 재사용한다. 연달아 캡처할 때 매번 `shmget`을 부르면
/// 커널 왕복이 그대로 쌓인다 — 같은 크기면 쓰던 것을 그대로 쓴다.
pub struct ShmBackend {
    segment: Option<ShmSegment>,
}

impl ShmBackend {
    pub fn new() -> Self {
        Self { segment: None }
    }

    fn ensure(&mut self, x11: &X11, size: usize) -> Result<&ShmSegment, String> {
        let need_new = match &self.segment {
            Some(s) => s.size < size,
            None => true,
        };
        if need_new {
            if let Some(old) = self.segment.take() {
                let _ = x11.conn.shm_detach(old.seg);
            }
            // 조금 넉넉히 잡아 둔다. 선택 영역을 조금씩 늘려 가며 찍는 흐름에서
            // 매번 다시 만드는 것을 피하려는 것이다.
            let grown = size + size / 8;
            self.segment = Some(ShmSegment::new(x11, grown)?);
        }
        Ok(self.segment.as_ref().unwrap())
    }
}

impl ShmBackend {
    /// 들고 있던 공유 메모리를 돌려준다. 다음 캡처 때 다시 잡는다.
    pub fn release(&mut self, x11: &X11) -> bool {
        match self.segment.take() {
            Some(seg) => {
                let _ = x11.conn.shm_detach(seg.seg);
                let _ = x11.conn.flush();
                true
            }
            None => false,
        }
    }
}

impl Default for ShmBackend {
    fn default() -> Self { Self::new() }
}

impl CaptureBackend for ShmBackend {
    fn kind(&self) -> BackendKind { BackendKind::Shm }

    fn capture(&mut self, x11: &X11, drawable: Drawable, rect: Rect) -> Result<CpuImage, String> {
        if !x11.ext.shm {
            return Err("MIT-SHM을 쓸 수 없습니다".into());
        }
        if rect.is_empty() {
            return Err("빈 영역은 캡처할 수 없습니다".into());
        }
        let (w, h) = (rect.width() as u32, rect.height() as u32);
        let bytes_per_pixel = (x11.layout.bits_per_pixel as usize + 7) / 8;
        let need = (w as usize) * (h as usize) * bytes_per_pixel;

        let seg = self.ensure(x11, need)?.seg;
        let reply = x11
            .conn
            .shm_get_image(
                drawable,
                rect.left as i16,
                rect.top as i16,
                w as u16,
                h as u16,
                u32::MAX,
                XImageFormat::Z_PIXMAP.into(),
                seg,
                0,
            )
            .map_err(|e| format!("SHM GetImage 요청 실패: {e}"))?
            .reply()
            .map_err(|e| format!("SHM GetImage 실패: {e}"))?;

        let segment = self.segment.as_ref().unwrap();
        let raw = segment.as_slice(reply.size as usize);
        Ok(convert(raw, w, h, &x11.layout))
    }
}

// ---------------------------------------------------------------------------
// XGetImage — 안전망
// ---------------------------------------------------------------------------

pub struct GetImageBackend;

impl CaptureBackend for GetImageBackend {
    fn kind(&self) -> BackendKind { BackendKind::GetImage }

    fn capture(&mut self, x11: &X11, drawable: Drawable, rect: Rect) -> Result<CpuImage, String> {
        if rect.is_empty() {
            return Err("빈 영역은 캡처할 수 없습니다".into());
        }
        // X 프로토콜 한 요청의 길이 상한에 걸리는 크기가 있다. 서버가 BIG-REQUESTS를
        // 지원하면 넉넉하지만, 아니면 가로 줄 단위로 끊어 받아야 한다. 여기서는
        // 높이를 잘라 여러 번 받는다 — 경계를 신경 쓸 필요 없이 이어 붙으면 된다.
        let (w, h) = (rect.width() as u32, rect.height() as u32);
        let max_bytes = (x11.conn.maximum_request_bytes()).saturating_sub(4096);
        let row_bytes = (w as usize) * ((x11.layout.bits_per_pixel as usize + 7) / 8);
        let band = ((max_bytes / row_bytes.max(1)).max(1) as u32).min(h);

        let mut out = CpuImage::new(w, h);
        let mut y = 0u32;
        while y < h {
            let rows = band.min(h - y);
            let reply = x11
                .conn
                .get_image(
                    XImageFormat::Z_PIXMAP,
                    drawable,
                    rect.left as i16,
                    (rect.top + y as i32) as i16,
                    w as u16,
                    rows as u16,
                    u32::MAX,
                )
                .map_err(|e| format!("GetImage 요청 실패: {e}"))?
                .reply()
                .map_err(|e| format!("GetImage 실패: {e}"))?;

            let band_img = convert(&reply.data, w, rows, &x11.layout);
            let dst_off = (y as usize) * (out.stride as usize);
            let len = band_img.pixels.len().min(out.pixels.len() - dst_off);
            out.pixels[dst_off..dst_off + len].copy_from_slice(&band_img.pixels[..len]);
            y += rows;
        }
        if band < h {
            qc_debug!("GetImage를 {}줄씩 {}번에 나눠 받았습니다", band, (h + band - 1) / band);
        }
        Ok(out)
    }
}
