#include "capture/D3DContext.h"

#include <algorithm>

#include "common/Logger.h"
#include "common/StringUtil.h"

namespace qc {
namespace {

constexpr DXGI_FORMAT kCaptureFormat = DXGI_FORMAT_B8G8R8A8_UNORM;

// 스테이징 풀의 상한(픽셀 수). 이보다 큰 리드백은 임시 텍스처로 처리하고 즉시 버린다.
//
// 풀링은 "같은 크기를 반복해서 읽는" 영역 캡처를 위한 것이다. 전체 데스크톱을
// 한 번 읽고 나면 풀이 그 크기(5760x1200 = 27MB)로 커진 채 영영 줄지 않아
// 상주 메모리 예산(6.2)을 혼자서 다 써 버린다. 1920x1200(9MB)까지만 들고 있는다.
constexpr uint32_t kStagingPoolMaxPixels = 1920u * 1200u;

const D3D_FEATURE_LEVEL kFeatureLevels[] = {
    D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_9_3,  D3D_FEATURE_LEVEL_9_1,
};

HRESULT CreateDevice(D3D_DRIVER_TYPE driver_type, UINT flags,
                     ComPtr<ID3D11Device>& device, ComPtr<ID3D11DeviceContext>& context) {
  return D3D11CreateDevice(nullptr, driver_type, nullptr, flags, kFeatureLevels,
                           ARRAYSIZE(kFeatureLevels), D3D11_SDK_VERSION,
                           device.ReleaseAndGetAddressOf(), nullptr,
                           context.ReleaseAndGetAddressOf());
}

}  // namespace

const wchar_t* BackendName(BackendKind kind) {
  switch (kind) {
    case BackendKind::Wgc: return L"WGC";
    case BackendKind::DxgiDuplication: return L"DXGI-Duplication";
    case BackendKind::Gdi: return L"GDI";
    case BackendKind::None: break;
  }
  return L"None";
}

D3DContext::~D3DContext() { Shutdown(); }

bool D3DContext::Initialize() {
  std::lock_guard<std::mutex> guard(mutex_);
  if (device_) {
    return true;
  }

  // BGRA_SUPPORT는 Direct2D 연동(에디터/오버레이)에 필수다.
  UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;

  HRESULT hr = CreateDevice(D3D_DRIVER_TYPE_HARDWARE, flags, device_, context_);
  if (FAILED(hr)) {
    QC_WARN(L"하드웨어 D3D11 디바이스 생성 실패 {} — WARP로 폴백", HresultToString(hr));
    hr = CreateDevice(D3D_DRIVER_TYPE_WARP, flags, device_, context_);
    warp_ = SUCCEEDED(hr);
  }
  if (FAILED(hr)) {
    QC_ERROR(L"D3D11 디바이스 생성 실패: {}", HresultToString(hr));
    return false;
  }

  // WGC의 FrameArrived는 다른 스레드에서 호출되므로 멀티스레드 보호를 켠다.
  ComPtr<ID3D11Multithread> multithread;
  if (SUCCEEDED(context_.As(&multithread))) {
    multithread->SetMultithreadProtected(TRUE);
  }

  hr = device_.As(&dxgi_device_);
  if (FAILED(hr)) {
    QC_ERROR(L"IDXGIDevice 획득 실패: {}", HresultToString(hr));
    Shutdown();
    return false;
  }

  ComPtr<IDXGIAdapter> adapter;
  if (SUCCEEDED(dxgi_device_->GetAdapter(adapter.GetAddressOf()))) {
    adapter.As(&adapter_);
  }
  if (adapter_) {
    DXGI_ADAPTER_DESC1 desc{};
    if (SUCCEEDED(adapter_->GetDesc1(&desc))) {
      adapter_desc_ = desc.Description;
    }
  }

  QC_INFO(L"D3D11 준비 완료 — 어댑터: {} {}", adapter_desc_.empty() ? L"(알 수 없음)" : adapter_desc_,
          warp_ ? L"[WARP 소프트웨어]" : L"");
  return true;
}

void D3DContext::Shutdown() {
  staging_.Reset();
  staging_width_ = 0;
  staging_height_ = 0;
  adapter_.Reset();
  dxgi_device_.Reset();
  if (context_) {
    context_->ClearState();
    context_->Flush();
  }
  context_.Reset();
  device_.Reset();
}

ComPtr<ID3D11Texture2D> D3DContext::CreateTexture(uint32_t width, uint32_t height,
                                                  UINT bind_flags, D3D11_USAGE usage,
                                                  UINT cpu_access) {
  ComPtr<ID3D11Texture2D> texture;
  if (!device_ || width == 0 || height == 0) {
    return texture;
  }

  D3D11_TEXTURE2D_DESC desc{};
  desc.Width = width;
  desc.Height = height;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = kCaptureFormat;
  desc.SampleDesc.Count = 1;
  desc.Usage = usage;
  desc.BindFlags = bind_flags;
  desc.CPUAccessFlags = cpu_access;

  HRESULT hr = device_->CreateTexture2D(&desc, nullptr, texture.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"텍스처 생성 실패 ({}x{}): {}", width, height, HresultToString(hr));
    texture.Reset();
  }
  return texture;
}

ComPtr<ID3D11Texture2D> D3DContext::CreateTextureFromMemory(const void* bgra_data, uint32_t width,
                                                            uint32_t height, uint32_t stride) {
  ComPtr<ID3D11Texture2D> texture;
  if (!device_ || bgra_data == nullptr || width == 0 || height == 0) {
    return texture;
  }

  D3D11_TEXTURE2D_DESC desc{};
  desc.Width = width;
  desc.Height = height;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = kCaptureFormat;
  desc.SampleDesc.Count = 1;
  desc.Usage = D3D11_USAGE_DEFAULT;
  desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;

  D3D11_SUBRESOURCE_DATA initial{};
  initial.pSysMem = bgra_data;
  initial.SysMemPitch = stride;

  HRESULT hr = device_->CreateTexture2D(&desc, &initial, texture.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"메모리에서 텍스처 생성 실패 ({}x{}): {}", width, height, HresultToString(hr));
    texture.Reset();
  }
  return texture;
}

bool D3DContext::CopyRegion(ID3D11Texture2D* dst, uint32_t dst_x, uint32_t dst_y,
                            ID3D11Texture2D* src, const Rect& src_region) {
  if (!context_ || dst == nullptr || src == nullptr || src_region.IsEmpty()) {
    return false;
  }

  D3D11_TEXTURE2D_DESC src_desc{};
  src->GetDesc(&src_desc);

  // 소스 범위를 텍스처 밖으로 넘기지 않는다 (CopySubresourceRegion은 범위 초과 시 무시됨).
  Rect clipped = src_region.Intersect(
      Rect{0, 0, static_cast<int32_t>(src_desc.Width), static_cast<int32_t>(src_desc.Height)});
  if (clipped.IsEmpty()) {
    return false;
  }

  D3D11_BOX box{};
  box.left = static_cast<UINT>(clipped.left);
  box.top = static_cast<UINT>(clipped.top);
  box.front = 0;
  box.right = static_cast<UINT>(clipped.right);
  box.bottom = static_cast<UINT>(clipped.bottom);
  box.back = 1;

  context_->CopySubresourceRegion(dst, 0, dst_x, dst_y, 0, src, 0, &box);
  return true;
}

bool D3DContext::EnsureStaging(uint32_t width, uint32_t height) {
  if (staging_ && staging_width_ >= width && staging_height_ >= height) {
    return true;
  }
  // 재할당을 줄이기 위해 요청보다 넉넉히 잡는다.
  uint32_t new_w = (std::max)(width, staging_width_);
  uint32_t new_h = (std::max)(height, staging_height_);

  staging_ = CreateTexture(new_w, new_h, 0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ);
  if (!staging_) {
    staging_width_ = staging_height_ = 0;
    return false;
  }
  staging_width_ = new_w;
  staging_height_ = new_h;
  return true;
}

bool D3DContext::ReadbackRegion(ID3D11Texture2D* src, const Rect& src_region, CpuImage& out) {
  if (!context_ || src == nullptr || src_region.IsEmpty()) {
    return false;
  }

  D3D11_TEXTURE2D_DESC src_desc{};
  src->GetDesc(&src_desc);
  Rect clipped = src_region.Intersect(
      Rect{0, 0, static_cast<int32_t>(src_desc.Width), static_cast<int32_t>(src_desc.Height)});
  if (clipped.IsEmpty()) {
    return false;
  }

  const uint32_t width = static_cast<uint32_t>(clipped.Width());
  const uint32_t height = static_cast<uint32_t>(clipped.Height());

  // 큰 영역은 풀에 남기지 않는다 (위 kStagingPoolMaxPixels 주석 참고).
  const bool poolable = (static_cast<uint64_t>(width) * height) <= kStagingPoolMaxPixels;
  ComPtr<ID3D11Texture2D> scratch;
  ID3D11Texture2D* staging = nullptr;

  if (poolable) {
    if (!EnsureStaging(width, height)) {
      return false;
    }
    staging = staging_.Get();
  } else {
    scratch = CreateTexture(width, height, 0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ);
    if (!scratch) {
      return false;
    }
    staging = scratch.Get();
  }

  if (!CopyRegion(staging, 0, 0, src, clipped)) {
    return false;
  }

  D3D11_MAPPED_SUBRESOURCE mapped{};
  HRESULT hr = context_->Map(staging, 0, D3D11_MAP_READ, 0, &mapped);
  if (FAILED(hr)) {
    QC_ERROR(L"스테이징 텍스처 Map 실패: {}", HresultToString(hr));
    return false;
  }

  out.width = width;
  out.height = height;
  out.stride = width * 4;
  out.pixels.resize(static_cast<size_t>(out.stride) * height);

  const uint8_t* srcRow = static_cast<const uint8_t*>(mapped.pData);
  uint8_t* dstRow = out.pixels.data();
  for (uint32_t y = 0; y < height; ++y) {
    memcpy(dstRow, srcRow, out.stride);
    srcRow += mapped.RowPitch;
    dstRow += out.stride;
  }

  context_->Unmap(staging, 0);
  return true;
}

void D3DContext::ReleaseStagingPool() {
  std::lock_guard<std::mutex> guard(mutex_);
  if (!staging_) {
    return;
  }
  staging_.Reset();
  staging_width_ = 0;
  staging_height_ = 0;
}

void D3DContext::ReleaseDeferredResources() {
  std::lock_guard<std::mutex> guard(mutex_);
  if (!context_) {
    return;
  }
  // D3D11은 참조가 끊긴 자원도 컨텍스트에 바인딩이 남아 있거나 GPU가 아직
  // 쓰고 있으면 즉시 반납하지 않는다. ClearState로 바인딩을 끊고 Flush로
  // 큐를 비워야 실제로 메모리가 돌아온다.
  context_->ClearState();
  context_->Flush();

  // 여기까지 해도 드라이버(UMD)가 자기 힙을 들고 있다. Trim은 "지금 당장
  // 쓰지 않는 내부 캐시를 반납하라"고 드라이버에 지시하는 유일한 공개 API다.
  // (UWP 일시 중단용으로 만들어졌지만 데스크톱 앱에서도 동작한다.)
  ComPtr<IDXGIDevice3> dxgi3;
  if (device_ && SUCCEEDED(device_.As(&dxgi3))) {
    dxgi3->Trim();
  }
}

bool D3DContext::ClearTexture(ID3D11Texture2D* texture, float r, float g, float b, float a) {
  if (!device_ || !context_ || texture == nullptr) {
    return false;
  }
  ComPtr<ID3D11RenderTargetView> rtv;
  HRESULT hr = device_->CreateRenderTargetView(texture, nullptr, rtv.GetAddressOf());
  if (FAILED(hr)) {
    QC_WARN(L"렌더타겟 뷰 생성 실패: {}", HresultToString(hr));
    return false;
  }
  const float color[4] = {r, g, b, a};
  context_->ClearRenderTargetView(rtv.Get(), color);
  return true;
}

void D3DContext::Flush() {
  if (context_) {
    context_->Flush();
  }
}

}  // namespace qc
