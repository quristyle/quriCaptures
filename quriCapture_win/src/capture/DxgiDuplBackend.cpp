#include "capture/DxgiDuplBackend.h"

#include <dxgi1_2.h>

#include <mutex>

#include "capture/D3DContext.h"
#include "common/Logger.h"
#include "common/StringUtil.h"

namespace qc {
namespace {

// 우리 D3D 디바이스가 올라간 어댑터에서 해당 HMONITOR를 담당하는 출력을 찾는다.
bool FindOutput(IDXGIAdapter1* adapter, HMONITOR monitor, ComPtr<IDXGIOutput1>& out_output,
                Rect& out_rect, bool& out_rotated) {
  if (adapter == nullptr) {
    return false;
  }
  for (UINT i = 0;; ++i) {
    ComPtr<IDXGIOutput> output;
    if (adapter->EnumOutputs(i, output.GetAddressOf()) == DXGI_ERROR_NOT_FOUND) {
      break;
    }
    if (!output) {
      continue;
    }
    DXGI_OUTPUT_DESC desc{};
    if (FAILED(output->GetDesc(&desc))) {
      continue;
    }
    if (desc.Monitor != monitor) {
      continue;
    }
    ComPtr<IDXGIOutput1> output1;
    if (FAILED(output.As(&output1))) {
      return false;
    }
    out_output = output1;
    out_rect = Rect::FromRECT(desc.DesktopCoordinates);
    out_rotated = desc.Rotation != DXGI_MODE_ROTATION_IDENTITY &&
                  desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED;
    return true;
  }
  return false;
}

}  // namespace

bool DxgiDuplBackend::IsSupported() const { return d3d_.IsValid() && d3d_.Adapter() != nullptr; }

bool DxgiDuplBackend::CaptureMonitor(HMONITOR monitor, const CaptureOptions& options,
                                     GpuFrame& out) {
  if (monitor == nullptr || !d3d_.IsValid()) {
    return false;
  }

  ComPtr<IDXGIOutput1> output;
  Rect desktop_rect{};
  bool rotated = false;
  if (!FindOutput(d3d_.Adapter(), monitor, output, desktop_rect, rotated)) {
    // 멀티 GPU 환경에서 해당 모니터가 다른 어댑터에 붙어 있으면 여기로 온다.
    QC_WARN(L"이 어댑터에서 대상 모니터의 DXGI 출력을 찾지 못했습니다.");
    return false;
  }
  if (rotated) {
    QC_WARN(L"회전된 디스플레이는 DXGI 폴백에서 방향이 보정되지 않습니다.");
  }

  ComPtr<IDXGIOutputDuplication> duplication;
  HRESULT hr = output->DuplicateOutput(d3d_.Device(), duplication.GetAddressOf());
  if (FAILED(hr)) {
    QC_WARN(L"DuplicateOutput 실패: {}", HresultToString(hr));
    return false;
  }

  // 화면이 정지해 있으면 WAIT_TIMEOUT이 반복될 수 있으므로 짧게 끊고 폴백한다.
  const DWORD deadline = GetTickCount() + options.duplication_timeout_ms;
  bool captured = false;

  while (!captured) {
    DXGI_OUTDUPL_FRAME_INFO info{};
    ComPtr<IDXGIResource> resource;
    hr = duplication->AcquireNextFrame(16, &info, resource.GetAddressOf());

    if (hr == DXGI_ERROR_WAIT_TIMEOUT) {
      if (GetTickCount() >= deadline) {
        QC_WARN(L"DXGI 중복화 프레임 대기 시간 초과");
        break;
      }
      continue;
    }
    if (FAILED(hr)) {
      QC_WARN(L"AcquireNextFrame 실패: {}", HresultToString(hr));
      break;
    }

    if (IsTimingEnabled()) {
      QC_INFO(L"  [DXGI] LastPresentTime={} AccumulatedFrames={} RectsSize={}",
              info.LastPresentTime.QuadPart, info.AccumulatedFrames,
              info.TotalMetadataBufferSize);
    }

    // LastPresentTime이 0이면 데스크톱 이미지 갱신 없이 포인터 정보만 온 것이다.
    // 이때 반환되는 표면의 내용은 보장되지 않는다(검은 화면의 원인).
    if (info.LastPresentTime.QuadPart == 0) {
      duplication->ReleaseFrame();
      if (GetTickCount() >= deadline) {
        QC_WARN(L"DXGI: 데스크톱 갱신 없이 포인터 이벤트만 수신 — 유효 프레임 없음");
        break;
      }
      continue;
    }

    ComPtr<ID3D11Texture2D> source;
    if (SUCCEEDED(resource.As(&source)) && source) {
      D3D11_TEXTURE2D_DESC desc{};
      source->GetDesc(&desc);

      std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
      auto destination = d3d_.CreateTexture(desc.Width, desc.Height, D3D11_BIND_SHADER_RESOURCE);
      if (destination &&
          d3d_.CopyRegion(destination.Get(), 0, 0, source.Get(),
                          Rect{0, 0, static_cast<int32_t>(desc.Width),
                               static_cast<int32_t>(desc.Height)})) {
        out.texture = destination;
        out.width = desc.Width;
        out.height = desc.Height;
        out.desktop_rect = desktop_rect;
        out.backend = BackendKind::DxgiDuplication;
        captured = true;
      }
    }

    duplication->ReleaseFrame();
    if (!captured) {
      break;
    }
  }

  return captured;
}

}  // namespace qc
