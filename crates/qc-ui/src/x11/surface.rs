//! 창 하나와 거기에 그릴 픽셀 버퍼.
//!
//! Windows 판의 WindowRenderer(D3D11 스왑체인 + Direct2D) 자리다. 여기서는
//! **CPU로 그리고 공유 메모리로 밀어 넣는다.**
//!
//! GPU를 쓰지 않는 이유는 세 가지다.
//!
//! 1. 그릴 것이 정지 화면이다. 선택 오버레이도 편집 캔버스도 핀도, 사람이
//!    손을 움직일 때만 바뀐다. 60fps를 꾸준히 뽑을 일이 없다.
//! 2. OpenGL 컨텍스트 하나가 상주 메모리를 20~40MB 끌어올린다. 트레이에
//!    종일 떠 있는 프로그램에서 그 값은 비싸다.
//! 3. 공유 메모리 경로가 충분히 빠르다 — 1920×1080 한 장을 올리는 데
//!    실측 1.5~3ms다.
//!
//! ## 부분만 올린다
//!
//! 전체를 매번 올리면 마우스를 움직일 때마다 8MB가 오간다. `present`는
//! **바뀐 사각형만** 받아서 그만큼만 민다. 선택 오버레이가 커서를 따라갈 때
//! 실제로 바뀌는 자리는 돋보기와 선택 테두리 주변뿐이라, 이 차이가 크다.

use tiny_skia::Pixmap;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Gcontext, ImageFormat, Window};

use qc_core::image::Rect;
use super::conn::SharedX11;
use qc_core::qc_warn;

/// 창에 밀어 넣을 때 쓰는 공유 메모리 한 조각.
struct ShmUpload {
    shmid: i32,
    addr: *mut u8,
    size: usize,
    seg: shm::Seg,
}

impl ShmUpload {
    fn new(x11: &SharedX11, size: usize) -> Option<ShmUpload> {
        unsafe {
            let shmid = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
            if shmid < 0 {
                return None;
            }
            let addr = libc::shmat(shmid, std::ptr::null(), 0);
            if addr == usize::MAX as *mut libc::c_void {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                return None;
            }
            let seg = x11.conn.generate_id().ok()?;
            let ok = x11
                .conn
                .shm_attach(seg, shmid as u32, false)
                .ok()
                .and_then(|c| c.check().ok())
                .is_some();
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            if !ok {
                libc::shmdt(addr);
                return None;
            }
            Some(ShmUpload { shmid, addr: addr as *mut u8, size, seg })
        }
    }

    fn slice_mut(&mut self, len: usize) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.addr, len.min(self.size)) }
    }
}

impl Drop for ShmUpload {
    fn drop(&mut self) {
        unsafe { libc::shmdt(self.addr as *mut libc::c_void) };
        let _ = self.shmid;
    }
}

pub struct Surface {
    x11: SharedX11,
    window: Window,
    gc: Gcontext,
    /// 그리는 자리. RGBA, 알파 곱셈 (tiny-skia 규칙).
    pub pixmap: Pixmap,
    upload: Option<ShmUpload>,
    width: u32,
    height: u32,
}

impl Surface {
    pub fn new(x11: SharedX11, window: Window, width: u32, height: u32) -> Result<Surface, String> {
        let gc = x11.conn.generate_id().map_err(|e| format!("GC 식별자: {e}"))?;
        x11.conn
            .create_gc(gc, window, &x11rb::protocol::xproto::CreateGCAux::new())
            .map_err(|e| format!("GC를 만들지 못했습니다: {e}"))?;

        let pixmap = Pixmap::new(width.max(1), height.max(1))
            .ok_or_else(|| format!("{width}×{height} 버퍼를 잡지 못했습니다"))?;

        let mut s = Surface { x11, window, gc, pixmap, upload: None, width, height };
        s.ensure_upload();
        Ok(s)
    }

    pub fn window(&self) -> Window { self.window }
    pub fn width(&self) -> u32 { self.width }
    pub fn height(&self) -> u32 { self.height }
    pub fn bounds(&self) -> Rect { Rect::from_xywh(0, 0, self.width as i32, self.height as i32) }

    fn ensure_upload(&mut self) {
        if !self.x11.ext.shm {
            return;
        }
        let need = (self.width as usize) * (self.height as usize) * 4;
        let grow = match &self.upload {
            Some(u) => u.size < need,
            None => true,
        };
        if grow {
            if let Some(old) = self.upload.take() {
                let _ = self.x11.conn.shm_detach(old.seg);
            }
            self.upload = ShmUpload::new(&self.x11, need.max(4096));
            if self.upload.is_none() {
                qc_warn!("표시용 공유 메모리를 얻지 못했습니다 — 소켓으로 보냅니다");
            }
        }
    }

    /// 창 크기가 바뀌었을 때. 내용은 날아간다 — 호출한 쪽이 다시 그려야 한다.
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == self.width && height == self.height {
            return false;
        }
        let Some(p) = Pixmap::new(width.max(1), height.max(1)) else {
            return false;
        };
        self.pixmap = p;
        self.width = width;
        self.height = height;
        self.ensure_upload();
        true
    }

    /// 버퍼 전체를 창에 올린다.
    pub fn present_all(&mut self) {
        let r = self.bounds();
        self.present(&[r]);
    }

    /// 바뀐 사각형들만 창에 올린다.
    pub fn present(&mut self, rects: &[Rect]) {
        let bounds = self.bounds();
        for r in rects {
            let r = r.intersect(&bounds);
            if r.is_empty() {
                continue;
            }
            self.present_rect(r);
        }
        let _ = self.x11.conn.flush();
    }

    fn present_rect(&mut self, r: Rect) {
        let (w, h) = (r.width() as u32, r.height() as u32);
        let need = (w as usize) * (h as usize) * 4;

        if self.upload.is_some() {
            // 공유 메모리로. BGRX로 돌리면서 바로 공유 영역에 쓴다 —
            // 중간 버퍼를 두면 8MB를 한 번 더 복사하게 된다.
            let src_w = self.width as usize;
            let src = self.pixmap.pixels();
            let (rl, rt) = (r.left as usize, r.top as usize);
            let upload = self.upload.as_mut().unwrap();
            {
                let dst = upload.slice_mut(need);
                for y in 0..h as usize {
                    let srow = &src[(rt + y) * src_w + rl..(rt + y) * src_w + rl + w as usize];
                    let drow = &mut dst[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
                    for (i, px) in srow.iter().enumerate() {
                        let d = i * 4;
                        drow[d] = px.blue();
                        drow[d + 1] = px.green();
                        drow[d + 2] = px.red();
                        drow[d + 3] = 0xFF;
                    }
                }
            }
            let seg = upload.seg;
            let _ = self.x11.conn.shm_put_image(
                self.window,
                self.gc,
                w as u16,
                h as u16,
                0,
                0,
                w as u16,
                h as u16,
                r.left as i16,
                r.top as i16,
                self.x11.root_depth,
                ImageFormat::Z_PIXMAP.into(),
                false,
                seg,
                0,
            );
            return;
        }

        // 공유 메모리가 없으면 소켓으로. 한 요청 상한에 맞춰 줄 단위로 끊는다.
        let max = self.x11.conn.maximum_request_bytes().saturating_sub(4096);
        let row_bytes = (w as usize) * 4;
        let band = ((max / row_bytes.max(1)).max(1) as u32).min(h);
        let mut buf = vec![0u8; (band as usize) * row_bytes];
        let src_w = self.width as usize;
        let src = self.pixmap.pixels();

        let mut y0 = 0u32;
        while y0 < h {
            let rows = band.min(h - y0);
            for y in 0..rows as usize {
                let sy = r.top as usize + y0 as usize + y;
                let srow = &src[sy * src_w + r.left as usize..sy * src_w + r.left as usize + w as usize];
                let drow = &mut buf[y * row_bytes..(y + 1) * row_bytes];
                for (i, px) in srow.iter().enumerate() {
                    let d = i * 4;
                    drow[d] = px.blue();
                    drow[d + 1] = px.green();
                    drow[d + 2] = px.red();
                    drow[d + 3] = 0xFF;
                }
            }
            let _ = self.x11.conn.put_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                self.gc,
                w as u16,
                rows as u16,
                r.left as i16,
                (r.top + y0 as i32) as i16,
                0,
                self.x11.root_depth,
                &buf[..(rows as usize) * row_bytes],
            );
            y0 += rows;
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(u) = self.upload.take() {
            let _ = self.x11.conn.shm_detach(u.seg);
        }
        let _ = self.x11.conn.free_gc(self.gc);
    }
}
