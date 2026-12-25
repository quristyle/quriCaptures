//! Windows.Graphics.Capture — **기본 길.**
//!
//! 셋 중 유일하게 **가속 화면이 검게 나오지 않는다.** 전체화면 게임,
//! 하드웨어 가속 동영상, 브라우저의 비디오 영역이 전부 제대로 나온다.
//! 셸이 합성한 결과를 받기 때문이다 — X11 에서 루트 창의 `GetImage` 가
//! 이미 합성된 프레임버퍼를 주는 것과 같은 자리다.
//!
//! **가려진 창도 온전히 잡는다.** 창 하나를 찍을 때 위에 덮인 것이 들어오지
//! 않는다. X11 의 XComposite 자리다.
//!
//! ## WinRT 와 D3D11 을 잇는 다리
//!
//! WGC 는 WinRT API 라 D3D11 장치를 그대로 받지 못한다.
//! `CreateDirect3D11DeviceFromDXGIDevice` 가 `IDXGIDevice` 를 WinRT 쪽
//! `IDirect3DDevice` 로 감싸 준다. 반대로 받은 프레임의 표면에서 D3D11
//! 텍스처를 꺼낼 때는 `IDirect3DDxgiInterfaceAccess` 로 되돌린다.
//! 이 두 줄이 WGC 를 쓰는 데 드는 전부다.
//!
//! ## 프레임이 바로 오지 않는다
//!
//! `StartCapture` 뒤 첫 프레임까지 몇 십 ms 가 걸린다. 한 장만 찍는
//! 우리에게는 그 기다림이 곧 지연이므로, 짧게 자면서 몇 번 묻는다.
//! 끝나면 세션을 **반드시 닫는다** — 안 닫으면 화면 가장자리에 노란 테두리가
//! 남고 캡처가 계속 도는 상태가 된다.

use windows::core::{Interface, IInspectable};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use qc_core::image::CpuImage;
use qc_core::{qc_debug, qc_warn};

use super::d3d::D3d;

/// 이 판에서 WGC 를 쓸 수 있나. 1803 아래면 거짓이다.
pub fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// 모니터 하나를 찍는다.
pub fn capture_monitor(d3d: &mut D3d, hmon: HMONITOR) -> Result<CpuImage, String> {
    let interop = item_interop()?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(hmon) }
        .map_err(|e| format!("모니터를 캡처 대상으로 만들지 못했습니다: {e}"))?;
    capture_item(d3d, &item)
}

/// 창 캡처가 안 된 까닭. **둘을 갈라야 한다.**
///
/// WGC 는 창을 가린다 — 어떤 창은 대상으로 받아 주지 않고 그 자리에서
/// `E_INVALIDARG` 를 돌려준다. 그것을 "WGC 가 이 환경에서 안 된다" 로 읽어
/// WGC 를 접어 버리면, **그 뒤의 화면 캡처가 전부** 다음 백엔드로 내려간다.
/// 창 하나 때문에 모니터 캡처까지 바뀌는 셈이다.
pub enum WindowFail {
    /// 이 창만 거절당했다. 다른 창과 화면은 그대로 WGC 로 찍을 수 있다.
    Refused(String),
    /// WGC 자체가 말을 듣지 않는다. 다음 백엔드로 내려갈 자리.
    Broken(String),
}

/// 창 하나를 찍는다. **가려진 부분까지 온전히 나온다.**
pub fn capture_window(d3d: &mut D3d, hwnd: HWND) -> Result<CpuImage, WindowFail> {
    let interop = item_interop().map_err(WindowFail::Broken)?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }
        .map_err(|e| WindowFail::Refused(format!("WGC 가 이 창을 대상으로 받지 않습니다: {e}")))?;
    capture_item(d3d, &item).map_err(WindowFail::Broken)
}

fn item_interop() -> Result<IGraphicsCaptureItemInterop, String> {
    windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| format!("WGC 팩터리를 얻지 못했습니다: {e}"))
}

fn capture_item(d3d: &mut D3d, item: &GraphicsCaptureItem) -> Result<CpuImage, String> {
    let size = item.Size().map_err(|e| format!("대상 크기를 얻지 못했습니다: {e}"))?;
    if size.Width <= 0 || size.Height <= 0 {
        return Err("대상 크기가 비어 있습니다".into());
    }

    // D3D11 장치를 WinRT 쪽으로 건넨다.
    let dxgi = d3d.dxgi_device()?;
    let inspectable: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .map_err(|e| format!("WinRT 장치를 만들지 못했습니다: {e}"))?;
    let device: windows::Graphics::DirectX::Direct3D11::IDirect3DDevice =
        inspectable.cast().map_err(|e| format!("IDirect3DDevice 로 바꾸지 못했습니다: {e}"))?;

    // 버퍼를 둘만 둔다. 한 장만 찍을 것이라 더 둘 이유가 없다.
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )
    .map_err(|e| format!("프레임 풀을 만들지 못했습니다: {e}"))?;

    let session =
        pool.CreateCaptureSession(item).map_err(|e| format!("캡처 세션을 열지 못했습니다: {e}"))?;

    // 커서는 우리가 따로 얹는다(`cursor.rs`) — 두 OS 가 같은 길로 가게
    // 하려는 것이다. 1903 아래에서는 이 속성이 없어 실패하는데, 그때는
    // 커서가 같이 찍힐 뿐이라 넘어간다.
    let _ = session.SetIsCursorCaptureEnabled(false);
    // Windows 11 에서 캡처 중임을 알리는 노란 테두리. 캡처가 한 장이라
    // 테두리가 그림에 들어갈 수 있어 끈다. 없는 판에서는 그냥 실패한다.
    let _ = session.SetIsBorderRequired(false);

    session.StartCapture().map_err(|e| format!("캡처를 시작하지 못했습니다: {e}"))?;

    let result = wait_for_frame(d3d, &pool);

    // **반드시 닫는다.** 안 닫으면 캡처가 계속 돌고 노란 테두리가 남는다.
    let _ = session.Close();
    let _ = pool.Close();

    result
}

/// 첫 프레임을 기다린다. 짧게 자면서 몇 번 묻는다.
fn wait_for_frame(
    d3d: &mut D3d,
    pool: &Direct3D11CaptureFramePool,
) -> Result<CpuImage, String> {
    // 실측으로 첫 프레임이 20~60ms 사이에 온다. 500ms 를 넘기면 무언가
    // 잘못된 것이라 다음 백엔드로 넘기는 편이 낫다.
    const TRIES: u32 = 50;
    const SLEEP: std::time::Duration = std::time::Duration::from_millis(10);

    for attempt in 0..TRIES {
        if let Ok(frame) = pool.TryGetNextFrame() {
            let got = frame_to_image(d3d, &frame);
            // **어느 길로 나가든 닫는다.** 전에는 성공했을 때만 닫았다 —
            // 중간에 실패하면 프레임을 쥔 채로 빠져나가 풀이 다음 장을
            // 내주지 못한다.
            let _ = frame.Close();
            if got.is_ok() && attempt > 0 {
                qc_debug!("WGC: 첫 프레임까지 약 {}ms", attempt as u64 * SLEEP.as_millis() as u64);
            }
            return got;
        }
        std::thread::sleep(SLEEP);
    }

    qc_warn!("WGC 가 프레임을 주지 않았습니다 — 다음 백엔드로 갑니다");
    Err("WGC 프레임을 받지 못했습니다".into())
}

/// 받은 프레임의 표면에서 D3D11 텍스처를 꺼내 CPU 로 내린다.
fn frame_to_image(
    d3d: &mut D3d,
    frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
) -> Result<CpuImage, String> {
    let surface = frame.Surface().map_err(|e| format!("표면을 얻지 못했습니다: {e}"))?;
    let access: IDirect3DDxgiInterfaceAccess =
        surface.cast().map_err(|e| format!("표면에서 DXGI 를 꺼내지 못했습니다: {e}"))?;
    let texture: ID3D11Texture2D =
        unsafe { access.GetInterface() }.map_err(|e| format!("텍스처를 꺼내지 못했습니다: {e}"))?;
    d3d.download(&texture)
}
