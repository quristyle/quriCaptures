#pragma once

#include <d3d11.h>
#include <d3d11_4.h>  // ID3D11Multithread
#include <dxgi1_2.h>
#include <dxgi1_3.h>  // IDXGIDevice3::Trim

#include <mutex>
#include <string>

#include "capture/CaptureTypes.h"
#include "common/ComPtr.h"

namespace qc {

// 프로세스 전역에서 공유하는 D3D11 디바이스.
//
// 성능예산 6.3-①(사전 예열): 트레이 상주 시점에 Initialize()를 호출해 두면
// 단축키 수신 시 디바이스 생성 비용(수십 ms)이 발생하지 않는다.
class D3DContext {
 public:
  D3DContext() = default;
  ~D3DContext();

  D3DContext(const D3DContext&) = delete;
  D3DContext& operator=(const D3DContext&) = delete;

  bool Initialize();
  void Shutdown();

  bool IsValid() const { return device_ != nullptr; }
  ID3D11Device* Device() const { return device_.Get(); }
  ID3D11DeviceContext* Context() const { return context_.Get(); }
  IDXGIDevice* DxgiDevice() const { return dxgi_device_.Get(); }
  IDXGIAdapter1* Adapter() const { return adapter_.Get(); }
  bool UsingWarp() const { return warp_; }
  const std::wstring& AdapterDescription() const { return adapter_desc_; }

  ComPtr<ID3D11Texture2D> CreateTexture(uint32_t width, uint32_t height,
                                        UINT bind_flags = D3D11_BIND_SHADER_RESOURCE,
                                        D3D11_USAGE usage = D3D11_USAGE_DEFAULT,
                                        UINT cpu_access = 0);

  // CPU 메모리(BGRA8)에서 바로 텍스처를 만든다. GDI 폴백 경로에서 사용.
  ComPtr<ID3D11Texture2D> CreateTextureFromMemory(const void* bgra_data, uint32_t width,
                                                  uint32_t height, uint32_t stride);

  // src의 일부(텍스처 로컬 좌표)를 dst의 (dst_x, dst_y)로 GPU 내 복사.
  bool CopyRegion(ID3D11Texture2D* dst, uint32_t dst_x, uint32_t dst_y,
                  ID3D11Texture2D* src, const Rect& src_region);

  // src의 지정 영역만 CPU로 내린다. 스테이징 텍스처는 풀링해 재사용한다.
  bool ReadbackRegion(ID3D11Texture2D* src, const Rect& src_region, CpuImage& out);

  // 합성용 텍스처를 단색으로 지운다. (모니터 배치상 빈 영역이 생길 때)
  bool ClearTexture(ID3D11Texture2D* texture, float r, float g, float b, float a);

  // 리드백 스테이징 풀을 비운다. 큰 화면을 한 번 읽고 나면 수십 MB를 물고 있으므로
  // 캡처 한 사이클이 끝나면 호출한다.
  void ReleaseStagingPool();

  // 해제 예약된 GPU 자원을 실제로 반납시킨다 (D3D11은 파괴를 지연시킨다).
  void ReleaseDeferredResources();

  void Flush();

  std::mutex& DeviceMutex() { return mutex_; }

 private:
  bool EnsureStaging(uint32_t width, uint32_t height);

  ComPtr<ID3D11Device> device_;
  ComPtr<ID3D11DeviceContext> context_;
  ComPtr<IDXGIDevice> dxgi_device_;
  ComPtr<IDXGIAdapter1> adapter_;

  // 리드백 전용 스테이징 풀 (매번 생성하지 않는다)
  ComPtr<ID3D11Texture2D> staging_;
  uint32_t staging_width_ = 0;
  uint32_t staging_height_ = 0;

  bool warp_ = false;
  std::wstring adapter_desc_;
  mutable std::mutex mutex_;
};

}  // namespace qc
