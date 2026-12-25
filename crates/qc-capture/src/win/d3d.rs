//! D3D11 장치 한 벌과, GPU 텍스처를 CPU 로 내리는 길.
//!
//! WGC 와 DXGI 중복화가 둘 다 **GPU 텍스처**로 프레임을 준다. 우리는 그림을
//! CPU 에서 그리므로(tiny-skia) 한 번은 내려야 한다.
//!
//! ## C++ 판과 갈리는 자리
//!
//! C++ 판은 그 텍스처를 **GPU 에 둔 채로** 오버레이와 편집기에서 그렸다.
//! Direct2D 로 그리니 그럴 수 있었다. Rust 판은 두 OS 가 같은 렌더러를
//! 쓰고 그 렌더러가 CPU 라서, 여기서 반드시 내려온다.
//!
//! 값은 치른다 — 1920×1080 한 장이 약 8MB 이고 스테이징 복사와 매핑에
//! 2~4ms 쯤 든다. 대신 캡처 뒤의 모든 코드가 두 OS 에서 같아진다.
//! X11 판이 처음부터 그렇게 돌고 있었으므로 새로운 위험은 아니다.
//!
//! ## 장치를 왜 들고 있나
//!
//! `D3D11CreateDevice` 는 한 번에 10ms 넘게 걸린다. 캡처할 때마다 만들면
//! 그게 지연의 절반이 된다. 트레이에 상주하는 프로그램이니 한 번 만들어
//! 두고 쓴다 — 유휴 반납(`release_idle_resources`)이 스테이징 텍스처만
//! 놓고 장치는 그대로 두는 것도 같은 이유다.

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;

use qc_core::image::CpuImage;
use qc_core::qc_warn;

pub struct D3d {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    /// 다시 쓰는 스테이징 텍스처. 크기와 형식이 맞으면 그대로 쓴다.
    staging: Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)>,
}

impl D3d {
    pub fn new() -> Result<D3d, String> {
        // 하드웨어가 안 되면 WARP(소프트웨어 래스터라이저)로 내려간다.
        // 가상 머신과 원격 세션에서 실제로 여기로 온다.
        for (kind, label) in
            [(D3D_DRIVER_TYPE_HARDWARE, "하드웨어"), (D3D_DRIVER_TYPE_WARP, "WARP(소프트웨어)")]
        {
            let mut device = None;
            let mut context = None;
            let hr = unsafe {
                D3D11CreateDevice(
                    None,
                    kind,
                    None,
                    // BGRA_SUPPORT 가 있어야 WGC 가 주는 형식과 맞는다.
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            if hr.is_ok() {
                if let (Some(device), Some(context)) = (device, context) {
                    if label != "하드웨어" {
                        qc_warn!("D3D11 하드웨어 장치를 못 만들어 {label} 로 갑니다");
                    }
                    return Ok(D3d { device, context, staging: None });
                }
            }
        }
        Err("D3D11 장치를 만들지 못했습니다".into())
    }

    pub fn dxgi_device(&self) -> Result<IDXGIDevice, String> {
        self.device.cast::<IDXGIDevice>().map_err(|e| format!("IDXGIDevice 를 얻지 못했습니다: {e}"))
    }

    /// 쓰던 스테이징 텍스처를 놓는다. 큰 화면에서 8MB 넘게 잡고 있다.
    pub fn release_staging(&mut self) -> bool {
        self.staging.take().is_some()
    }

    /// GPU 텍스처를 RGBA `CpuImage` 로 내린다.
    pub fn download(&mut self, src: &ID3D11Texture2D) -> Result<CpuImage, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut desc) };
        let (w, h) = (desc.Width, desc.Height);
        if w == 0 || h == 0 {
            return Err("빈 텍스처입니다".into());
        }

        // **형식을 먼저 가린다.** 아래 복사는 한 점이 4바이트라고 믿고
        // 줄 단위로 옮긴다. HDR 을 켠 모니터의 중복화는 한 점이 8바이트인
        // `R16G16B16A16_FLOAT` 를 주는데, 그대로 옮기면 줄이 반씩 밀려
        // **알아볼 수 없는 그림**이 나온다. 오류가 아니라 쓰레기라서 더
        // 나쁘다 — 폴백도 안 걸린다.
        //
        // 모르는 형식이면 여기서 접는다. 부르는 쪽이 다음 백엔드로
        // 내려가고, GDI 는 어떤 화면이든 8비트로 내려 준다.
        let order = Channels::of(desc.Format)?;

        let staging = self.staging_for(&desc)?;
        unsafe {
            self.context.CopyResource(&staging, src);
        }

        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .map_err(|e| format!("스테이징 텍스처를 매핑하지 못했습니다: {e}"))?;
        }

        let row = (w as usize) * 4;
        if (map.RowPitch as usize) < row {
            unsafe { self.context.Unmap(&staging, 0) };
            return Err(format!("줄 간격이 모자랍니다 ({} < {row})", map.RowPitch));
        }

        let mut image = CpuImage::new(w, h);
        unsafe {
            for y in 0..h as usize {
                let src_row = (map.pData as *const u8).add(y * map.RowPitch as usize);
                let dst = image.row_mut(y as u32);
                std::ptr::copy_nonoverlapping(src_row, dst.as_mut_ptr(), row);
            }
            self.context.Unmap(&staging, 0);
        }

        // 알파 자리는 어느 쪽이든 믿을 수 없어서 255 로 채운다 (WGC 는
        // 쓰지 않는 창 바깥을 0 으로 두는 일이 있다).
        match order {
            Channels::Bgra => image.bgrx_to_rgba_in_place(),
            Channels::Rgba => image.force_opaque(),
        }
        Ok(image)
    }

    /// 그 크기에 맞는 스테이징 텍스처. 크기가 같으면 쓰던 것을 그대로.
    ///
    /// **형식도 같아야 한다.** `CopyResource` 는 크기와 형식이 둘 다 맞아야
    /// 복사하고, 어긋나면 조용히 아무 일도 하지 않는다 — 그러면 전에 받은
    /// 그림이나 0 이 그대로 내려온다.
    fn staging_for(&mut self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D, String> {
        if let Some((tex, w, h, f)) = &self.staging {
            if *w == desc.Width && *h == desc.Height && *f == desc.Format {
                return Ok(tex.clone());
            }
        }

        let sd = D3D11_TEXTURE2D_DESC {
            Width: desc.Width,
            Height: desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };

        let mut tex = None;
        unsafe {
            self.device
                .CreateTexture2D(&sd, None, Some(&mut tex))
                .map_err(|e| format!("스테이징 텍스처를 만들지 못했습니다: {e}"))?;
        }
        let tex = tex.ok_or("스테이징 텍스처가 비었습니다")?;
        self.staging = Some((tex.clone(), desc.Width, desc.Height, desc.Format));
        Ok(tex)
    }
}

/// 한 점 4바이트 안에서 색이 놓인 차례.
#[derive(Clone, Copy)]
enum Channels {
    Bgra,
    Rgba,
}

impl Channels {
    /// 우리가 그대로 내려받을 수 있는 형식인가. 아니면 왜 안 되는지 적어
    /// 돌려준다 — 부르는 쪽은 그것을 보고 다음 백엔드로 간다.
    fn of(format: DXGI_FORMAT) -> Result<Channels, String> {
        match format {
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => Ok(Channels::Bgra),
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => Ok(Channels::Rgba),
            other => Err(format!(
                "이 형식은 그대로 내려받을 수 없습니다 (DXGI 형식 {}) — HDR 화면이면 그렇습니다",
                other.0
            )),
        }
    }
}
