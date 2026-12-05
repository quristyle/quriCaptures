#include "capture/CaptureService.h"

#include <format>
#include <mutex>

#include "capture/DxgiDuplBackend.h"
#include "capture/GdiBackend.h"
#include "capture/WgcBackend.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"

namespace qc {

CaptureService::CaptureService() = default;

CaptureService::~CaptureService() { Shutdown(); }

bool CaptureService::Initialize() {
  if (ready_) {
    return true;
  }

  QC_TIMER(L"CaptureService::Initialize (사전 예열)");

  EnsurePerMonitorDpiAwareness();
  InitializeWinRT();

  if (!d3d_.Initialize()) {
    QC_ERROR(L"D3D11 초기화 실패 — 캡처를 사용할 수 없습니다.");
    return false;
  }

  wgc_ = std::make_unique<WgcBackend>(d3d_);
  dxgi_ = std::make_unique<DxgiDuplBackend>(d3d_);
  gdi_ = std::make_unique<GdiBackend>(d3d_);

  ready_ = true;
  QC_INFO(L"캡처 서비스 준비 완료 — {}", DescribeBackends());

  StartPrewarm();
  return true;
}

// WGC 캡처 아이템 생성은 모니터당 200~350ms가 걸린다(실측).
// 콜드 스타트 예산(300ms)을 지키기 위해 메인 스레드를 막지 않고
// 백그라운드에서 미리 만들어 둔다. 사용자가 단축키를 누를 때쯤이면 끝나 있다.
void CaptureService::StartPrewarm() {
  if (prewarm_thread_.joinable() || !wgc_) {
    return;
  }
  std::vector<HMONITOR> handles;
  for (const auto& monitor : EnumerateMonitors()) {
    handles.push_back(monitor.handle);
  }
  if (handles.empty()) {
    return;
  }

  WgcBackend* backend = wgc_.get();
  prewarm_thread_ = std::thread([backend, handles]() {
    InitializeWinRT();
    backend->PrewarmMonitors(handles);
  });
}

void CaptureService::WaitForPrewarm() {
  if (prewarm_thread_.joinable()) {
    prewarm_thread_.join();
  }
}

void CaptureService::OnDisplayChanged() {
  WaitForPrewarm();
  if (wgc_) {
    wgc_->InvalidateCache();
  }
  StartPrewarm();
}

void CaptureService::Shutdown() {
  WaitForPrewarm();
  wgc_.reset();
  dxgi_.reset();
  gdi_.reset();
  d3d_.Shutdown();
  ready_ = false;
}

std::wstring CaptureService::DescribeBackends() const {
  std::wstring text = L"백엔드: ";
  auto append = [&text](const wchar_t* name, const ICaptureBackend* backend) {
    if (backend == nullptr) {
      return;
    }
    text.append(name).append(backend->IsSupported() ? L"(사용가능) " : L"(불가) ");
  };
  append(L"WGC", wgc_.get());
  append(L"DXGI", dxgi_.get());
  append(L"GDI", gdi_.get());
  return text;
}

// 모니터 캡처 백엔드 순서.
//
// 실측(Intel 내장 GPU / 1920x1080 / 정지 화면, 8회 평균):
//   DXGI Duplication   2.2 ms
//   GDI               23.5 ms
//   WGC              324.3 ms   ← 세션 생성 + 첫 프레임 대기가 지배적
//
// DXGI와 WGC는 둘 다 DWM 합성 결과를 받으므로 하드웨어 가속 화면 대응력이
// 동일하다. 그렇다면 모니터 캡처에서 WGC를 1순위로 둘 이유가 없다.
// 단, DXGI 중복화는 커서를 이미지에 포함하지 않으므로 커서가 필요하면
// WGC를 앞세운다. 창 캡처는 DXGI가 불가능하므로 WGC가 계속 1순위다.
std::vector<ICaptureBackend*> CaptureService::BackendsForMonitor(const CaptureOptions& options) {
  std::vector<ICaptureBackend*> list;
  auto add = [this, &list](ICaptureBackend* backend) {
    if (backend == nullptr) {
      return;
    }
    if (forced_ != BackendKind::None && backend->Kind() != forced_) {
      return;
    }
    list.push_back(backend);
  };

  if (options.include_cursor) {
    add(wgc_.get());
    add(dxgi_.get());
  } else {
    add(dxgi_.get());
    add(wgc_.get());
  }
  add(gdi_.get());
  return list;
}

std::vector<ICaptureBackend*> CaptureService::BackendsForWindow() {
  std::vector<ICaptureBackend*> list;
  auto add = [this, &list](ICaptureBackend* backend) {
    if (backend == nullptr) {
      return;
    }
    if (forced_ != BackendKind::None && backend->Kind() != forced_) {
      return;
    }
    list.push_back(backend);
  };
  // DXGI 중복화는 창 단위 캡처가 불가능하므로 제외한다.
  add(wgc_.get());
  add(gdi_.get());
  return list;
}

bool CaptureService::CaptureMonitor(HMONITOR monitor, const CaptureOptions& options,
                                    CaptureResult& out) {
  if (!ready_ && !Initialize()) {
    return false;
  }

  out = CaptureResult{};
  Stopwatch watch;

  for (ICaptureBackend* backend : BackendsForMonitor(options)) {
    const wchar_t* name = BackendName(backend->Kind());
    if (!backend->IsSupported()) {
      out.attempts.push_back(std::format(L"{}: 이 시스템에서 사용 불가", name));
      continue;
    }
    GpuFrame frame;
    if (backend->CaptureMonitor(monitor, options, frame)) {
      out.frame = std::move(frame);
      out.backend = out.frame.backend;
      out.elapsed_ms = watch.ElapsedMs();
      out.attempts.push_back(std::format(L"{}: 성공", name));
      return true;
    }
    out.attempts.push_back(std::format(L"{}: 실패 — 다음 백엔드로 폴백", name));
  }

  out.elapsed_ms = watch.ElapsedMs();
  QC_ERROR(L"모니터 캡처 실패 — 모든 백엔드 소진");
  return false;
}

bool CaptureService::CaptureWindow(HWND window, const CaptureOptions& options,
                                   CaptureResult& out) {
  if (!ready_ && !Initialize()) {
    return false;
  }

  out = CaptureResult{};
  Stopwatch watch;

  for (ICaptureBackend* backend : BackendsForWindow()) {
    const wchar_t* name = BackendName(backend->Kind());
    if (!backend->IsSupported()) {
      out.attempts.push_back(std::format(L"{}: 이 시스템에서 사용 불가", name));
      continue;
    }
    GpuFrame frame;
    if (backend->CaptureWindow(window, options, frame)) {
      out.frame = std::move(frame);
      out.backend = out.frame.backend;
      out.elapsed_ms = watch.ElapsedMs();
      out.attempts.push_back(std::format(L"{}: 성공", name));
      return true;
    }
    out.attempts.push_back(std::format(L"{}: 실패 — 다음 백엔드로 폴백", name));
  }

  out.elapsed_ms = watch.ElapsedMs();
  QC_ERROR(L"창 캡처 실패 — 모든 백엔드 소진");
  return false;
}

bool CaptureService::CaptureVirtualDesktop(const CaptureOptions& options, CaptureResult& out) {
  if (!ready_ && !Initialize()) {
    return false;
  }

  const auto monitors = EnumerateMonitors();
  if (monitors.empty()) {
    QC_ERROR(L"모니터를 찾지 못했습니다.");
    return false;
  }

  // 모니터가 하나면 합성 비용(추가 텍스처 + 복사)을 치르지 않는다.
  if (monitors.size() == 1) {
    return CaptureMonitor(monitors[0].handle, options, out);
  }

  out = CaptureResult{};
  Stopwatch watch;

  const Rect desktop = VirtualDesktopRect();
  const uint32_t width = static_cast<uint32_t>(desktop.Width());
  const uint32_t height = static_cast<uint32_t>(desktop.Height());

  ComPtr<ID3D11Texture2D> composite;
  {
    std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
    composite = d3d_.CreateTexture(width, height,
                                   D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET);
    if (!composite) {
      return false;
    }
    // 모니터 배치가 직사각형이 아니면 빈 틈이 생기므로 검게 채운다.
    d3d_.ClearTexture(composite.Get(), 0.0f, 0.0f, 0.0f, 1.0f);
  }

  bool any = false;
  BackendKind worst = BackendKind::None;

  for (const auto& monitor : monitors) {
    CaptureResult single;
    if (!CaptureMonitor(monitor.handle, options, single)) {
      out.attempts.push_back(
          std::format(L"{}: 캡처 실패 (검은 영역으로 남음)", monitor.device_name));
      continue;
    }
    for (const auto& line : single.attempts) {
      out.attempts.push_back(std::format(L"{} / {}", monitor.device_name, line));
    }

    std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
    const uint32_t dst_x = static_cast<uint32_t>(monitor.rect.left - desktop.left);
    const uint32_t dst_y = static_cast<uint32_t>(monitor.rect.top - desktop.top);
    if (d3d_.CopyRegion(composite.Get(), dst_x, dst_y, single.frame.texture.Get(),
                        Rect{0, 0, static_cast<int32_t>(single.frame.width),
                             static_cast<int32_t>(single.frame.height)})) {
      any = true;
      if (static_cast<int>(single.backend) > static_cast<int>(worst)) {
        worst = single.backend;
      }
    }
  }

  if (!any) {
    out.elapsed_ms = watch.ElapsedMs();
    return false;
  }

  out.frame.texture = composite;
  out.frame.width = width;
  out.frame.height = height;
  out.frame.desktop_rect = desktop;
  out.frame.backend = worst;
  out.backend = worst;
  out.elapsed_ms = watch.ElapsedMs();
  return true;
}

bool CaptureService::CaptureRegion(const Rect& region, const CaptureOptions& options,
                                   CaptureResult& out) {
  if (region.IsEmpty()) {
    return false;
  }
  if (!ready_ && !Initialize()) {
    return false;
  }

  // 영역이 한 모니터 안에 완전히 들어가면 그 모니터만 캡처한다. (성능예산 6.3-②)
  const auto touched = MonitorsIntersecting(region);
  if (touched.size() == 1) {
    const Rect& monitor_rect = touched[0].rect;
    if (region.left >= monitor_rect.left && region.top >= monitor_rect.top &&
        region.right <= monitor_rect.right && region.bottom <= monitor_rect.bottom) {
      return CaptureMonitor(touched[0].handle, options, out);
    }
  }
  return CaptureVirtualDesktop(options, out);
}

bool CaptureService::ExtractRegion(const CaptureResult& result, const Rect& region,
                                   CpuImage& out) {
  if (!result.IsValid() || region.IsEmpty()) {
    return false;
  }

  QC_TIMER(L"ExtractRegion (GPU→CPU 리드백)");

  // 가상 데스크톱 좌표 → 텍스처 로컬 좌표
  const Rect local =
      region.Offset(-result.frame.desktop_rect.left, -result.frame.desktop_rect.top);

  std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
  return d3d_.ReadbackRegion(result.frame.texture.Get(), local, out);
}

}  // namespace qc
