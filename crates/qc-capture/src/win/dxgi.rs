//! DXGI 데스크톱 중복화 — **WGC 가 없을 때의 길.**
//!
//! Windows 8 부터 있고 WGC(1803 이상)보다 오래됐다. 쓰는 자리는 하나다 —
//! WGC 를 쓸 수 없는 판이거나 WGC 가 거절했을 때.
//!
//! ## 성질
//!
//! **모니터 하나가 단위다.** 영역을 찍으려면 그 영역을 품은 모니터를 통째로
//! 받아 오려 낸다. 가상 화면 전체는 모니터마다 한 번씩 받아 이어 붙인다.
//!
//! **창 하나는 못 찍는다.** 화면에 보이는 것만 준다. 가려진 창까지 온전히
//! 잡는 일은 WGC 만 한다 — X11 의 XComposite 자리다.
//!
//! ## 첫 프레임이 비어 있다
//!
//! `AcquireNextFrame` 은 **바뀐 것이 있을 때만** 새 그림을 준다. 화면이
//! 멈춰 있으면 `DXGI_ERROR_WAIT_TIMEOUT` 만 돌아오고, 그 상태로 포기하면
//! "가만히 있는 화면은 못 찍는다" 가 된다. 그래서 몇 번 더 묻는다. 데스크톱
//! 중복화를 처음 쓸 때 거의 모두가 걸리는 자리다.
//!
//! ## 성공했다고 그림이 있는 것은 아니다
//!
//! 여기서 한 번 더 걸린다. **포인터만 움직여도** `AcquireNextFrame` 은
//! 성공한다 — 마우스 자리는 바뀌었으니 "새 프레임" 이 맞다. 그런데 그
//! 프레임이 들고 오는 텍스처에는 **데스크톱 그림이 들어 있지 않다.**
//! 그대로 내려받으면 새까만 한 장이 나온다.
//!
//! 가리는 값은 `LastPresentTime` 이다. 0 이면 화면은 그대로이고 포인터만
//! 바뀐 프레임이라는 뜻이라, 돌려주고 다시 묻는다.
//!
//! 실제로 이것 때문에 "창 하나를 찍은 뒤로 화면 전체가 새까맣게 나온다" 는
//! 신고가 있었다. WGC 가 거절한 창 하나가 중복화로 내려보냈고, 중복화는
//! 첫 호출에서 바로 포인터 프레임을 집어 검정 한 장을 돌려줬다.

use windows::core::Interface;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutput1, IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};

use qc_core::image::{CpuImage, Rect};
use qc_core::qc_debug;

use super::d3d::D3d;

/// 모니터 하나를 중복화로 읽는다. `rect` 는 그 모니터의 화면 좌표.
pub struct Duplication {
    dupl: IDXGIOutputDuplication,
    /// 이 중복화가 덮는 모니터의 화면 좌표.
    pub bounds: Rect,
}

impl Duplication {
    /// 그 사각형을 품은 모니터의 중복화를 연다.
    pub fn for_rect(d3d: &D3d, want: Rect) -> Result<Duplication, String> {
        let dxgi = d3d.dxgi_device()?;
        let adapter = unsafe { dxgi.GetAdapter() }
            .map_err(|e| format!("어댑터를 얻지 못했습니다: {e}"))?;

        let mut i = 0u32;
        loop {
            let Ok(output) = (unsafe { adapter.EnumOutputs(i) }) else { break };
            i += 1;

            let desc = match unsafe { output.GetDesc() } {
                Ok(d) => d,
                Err(_) => continue,
            };
            let c = desc.DesktopCoordinates;
            let bounds = Rect::new(c.left, c.top, c.right, c.bottom);
            if bounds.intersect(&want).is_empty() {
                continue;
            }

            let Ok(output1) = output.cast::<IDXGIOutput1>() else { continue };
            match unsafe { output1.DuplicateOutput(&d3d.device) } {
                Ok(dupl) => {
                    qc_debug!("중복화를 열었습니다 ({bounds})");
                    return Ok(Duplication { dupl, bounds });
                }
                Err(e) if e.code() == E_ACCESSDENIED => {
                    // 다른 프로그램이 이미 쥐고 있거나, 보안 데스크톱(UAC
                    // 대화상자·Ctrl+Alt+Del)이 떠 있다. 이 상태는 금방
                    // 풀리므로 실패로 적되 다음 모니터를 계속 본다.
                    qc_debug!("중복화가 거절됐습니다 (다른 프로그램이 쥐고 있거나 보안 화면)");
                    continue;
                }
                Err(e) => {
                    qc_debug!("중복화를 열지 못했습니다: {e}");
                    continue;
                }
            }
        }
        Err("쓸 수 있는 데스크톱 중복화가 없습니다".into())
    }

    /// 한 프레임을 받아 CPU 로 내린다.
    pub fn grab(&self, d3d: &mut D3d) -> Result<CpuImage, String> {
        // 화면이 멈춰 있으면 "바뀐 것 없음" 만 돌아온다. 몇 번 더 묻는다.
        const TRIES: u32 = 8;
        const WAIT_MS: u32 = 60;

        for attempt in 0..TRIES {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            let hr = unsafe { self.dupl.AcquireNextFrame(WAIT_MS, &mut info, &mut resource) };

            match hr {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    // 바뀐 것이 없다. 다시 묻는다.
                    continue;
                }
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    return Err("중복화 연결이 끊겼습니다 (해상도 변경·세션 전환)".into());
                }
                Err(e) => return Err(format!("프레임을 받지 못했습니다: {e}")),
            }

            // 포인터만 바뀐 프레임이면 그림이 없다. **돌려주고** 다시 묻는다
            // — 안 돌려주면 다음 `AcquireNextFrame` 이 영영 실패한다.
            if info.LastPresentTime == 0 {
                unsafe {
                    let _ = self.dupl.ReleaseFrame();
                }
                qc_debug!("중복화: 포인터만 바뀐 프레임이라 건너뜁니다");
                continue;
            }

            let got = resource.and_then(|r| r.cast::<ID3D11Texture2D>().ok());
            let result = match got {
                Some(tex) => d3d.download(&tex),
                None => Err("프레임에 텍스처가 없습니다".into()),
            };

            // **반드시 돌려준다.** 안 돌려주면 다음 `AcquireNextFrame` 이
            // 영영 실패한다.
            unsafe {
                let _ = self.dupl.ReleaseFrame();
            }

            if let Ok(image) = result {
                if attempt > 0 {
                    qc_debug!("중복화: {}번째 시도에서 프레임을 받았습니다", attempt + 1);
                }
                return Ok(image);
            }
            return result;
        }
        Err(format!("화면({})이 바뀌지 않아 그림이 든 프레임을 받지 못했습니다", self.bounds))
    }
}

impl Drop for Duplication {
    fn drop(&mut self) {
        unsafe {
            let _ = self.dupl.ReleaseFrame();
        }
    }
}
