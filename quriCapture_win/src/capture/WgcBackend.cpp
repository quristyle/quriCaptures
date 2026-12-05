#include "capture/WgcBackend.h"

// unknwn.h는 C++/WinRT가 고전 COM 인터페이스(as<>)를 지원하도록
// winrt 헤더보다 먼저 들어가야 한다.
#include <unknwn.h>

#include <windows.h>

#include <d3d11.h>
#include <dwmapi.h>
#include <inspectable.h>

#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>

#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>

#include <algorithm>
#include <map>
#include <memory>
#include <mutex>

#include "capture/D3DContext.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "common/StringUtil.h"

namespace qc {
namespace {

namespace wf = winrt::Windows::Foundation;
namespace wgc = winrt::Windows::Graphics::Capture;
namespace wgdx = winrt::Windows::Graphics::DirectX;
namespace wgd3d = winrt::Windows::Graphics::DirectX::Direct3D11;

using winrt::Windows::Foundation::Metadata::ApiInformation;

// 이 인터페이스는 전역이 아니라 ::Windows::Graphics::DirectX::Direct3D11 안에 선언되어 있다.
// (winrt:: 아래의 투영 타입과 이름이 겹치므로 전역 한정자가 필요하다.)
using DxgiInterfaceAccess = ::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess;

constexpr wchar_t kSessionClass[] = L"Windows.Graphics.Capture.GraphicsCaptureSession";

// ApiInformation 조회는 비용이 있으므로 한 번만 묻고 캐시한다. (성능예산 6.3)
bool HasCursorToggle() {
  static const bool present =
      ApiInformation::IsPropertyPresent(kSessionClass, L"IsCursorCaptureEnabled");
  return present;
}

bool HasBorderToggle() {
  static const bool present =
      ApiInformation::IsPropertyPresent(kSessionClass, L"IsBorderRequired");
  return present;
}

// FrameArrived 콜백이 우리 스코프보다 오래 살 수 있으므로
// 대기 상태를 shared_ptr로 들고 람다가 값으로 캡처하게 한다.
struct FrameWaiter {
  std::mutex mutex;
  wgc::Direct3D11CaptureFrame frame{nullptr};
  HANDLE event = nullptr;

  FrameWaiter() { event = CreateEventW(nullptr, TRUE, FALSE, nullptr); }
  ~FrameWaiter() {
    if (event != nullptr) {
      CloseHandle(event);
    }
  }
  FrameWaiter(const FrameWaiter&) = delete;
  FrameWaiter& operator=(const FrameWaiter&) = delete;
};

Rect WindowRectOf(HWND window) {
  RECT rect{};
  // DWM 확장 프레임 경계가 실제로 보이는 영역이다.
  // GetWindowRect는 Win10/11에서 보이지 않는 그림자 여백까지 포함한다.
  if (FAILED(DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &rect, sizeof(rect)))) {
    GetWindowRect(window, &rect);
  }
  return Rect::FromRECT(rect);
}

}  // namespace

bool InitializeWinRT() {
  thread_local bool initialized = false;
  if (initialized) {
    return true;
  }
  try {
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    initialized = true;
  } catch (const winrt::hresult_error& e) {
    if (e.code() == RPC_E_CHANGED_MODE) {
      // 이 스레드는 이미 STA. WGC는 STA에서도 동작한다(FramePool은 free-threaded).
      initialized = true;
    } else {
      QC_ERROR(L"WinRT 초기화 실패: {}", HresultToString(e.code()));
      return false;
    }
  }
  return initialized;
}

// ---------------------------------------------------------------------------

struct WgcBackend::Impl {
  explicit Impl(D3DContext& context) : d3d(context) {}

  D3DContext& d3d;
  wgd3d::IDirect3DDevice winrt_device{nullptr};
  // 활성화 팩토리 조회는 매 캡처마다 할 필요가 없다. (성능예산 6.3-①)
  winrt::com_ptr<::IGraphicsCaptureItemInterop> interop_cache;

  // CreateForMonitor/CreateForWindow가 가장 비싼 구간(실측 200~350ms)이므로
  // 대상별로 아이템을 캐시한다.
  std::mutex item_mutex;
  std::map<HMONITOR, wgc::GraphicsCaptureItem> monitor_items;
  std::map<HWND, wgc::GraphicsCaptureItem> window_items;

  bool EnsureDevice();
  bool CaptureItem(const wgc::GraphicsCaptureItem& item, const CaptureOptions& options,
                   const Rect& desktop_rect, GpuFrame& out);
  bool StoreFrame(const wgc::Direct3D11CaptureFrame& frame, const Rect& desktop_rect,
                  GpuFrame& out);
  winrt::com_ptr<::IGraphicsCaptureItemInterop> ItemInterop();

  wgc::GraphicsCaptureItem MonitorItem(HMONITOR monitor);
  wgc::GraphicsCaptureItem WindowItem(HWND window);
};

wgc::GraphicsCaptureItem WgcBackend::Impl::MonitorItem(HMONITOR monitor) {
  {
    std::lock_guard<std::mutex> lock(item_mutex);
    auto found = monitor_items.find(monitor);
    if (found != monitor_items.end() && found->second != nullptr) {
      return found->second;
    }
  }

  auto interop = ItemInterop();
  if (!interop) {
    return nullptr;
  }

  Stopwatch watch;
  wgc::GraphicsCaptureItem item{nullptr};
  HRESULT hr = interop->CreateForMonitor(monitor, winrt::guid_of<wgc::GraphicsCaptureItem>(),
                                         winrt::put_abi(item));
  if (IsTimingEnabled()) {
    LogTiming(L"WGC: 캡처 아이템 생성(캐시 미스)", watch.ElapsedMs());
  }
  if (FAILED(hr) || item == nullptr) {
    QC_WARN(L"모니터용 캡처 아이템 생성 실패: {}", HresultToString(hr));
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(item_mutex);
  monitor_items.insert_or_assign(monitor, item);
  return item;
}

wgc::GraphicsCaptureItem WgcBackend::Impl::WindowItem(HWND window) {
  {
    std::lock_guard<std::mutex> lock(item_mutex);
    auto found = window_items.find(window);
    if (found != window_items.end()) {
      if (found->second != nullptr && IsWindow(window)) {
        return found->second;
      }
      window_items.erase(found);
    }
  }

  auto interop = ItemInterop();
  if (!interop) {
    return nullptr;
  }

  Stopwatch watch;
  wgc::GraphicsCaptureItem item{nullptr};
  HRESULT hr = interop->CreateForWindow(window, winrt::guid_of<wgc::GraphicsCaptureItem>(),
                                        winrt::put_abi(item));
  if (IsTimingEnabled()) {
    LogTiming(L"WGC: 캡처 아이템 생성(캐시 미스)", watch.ElapsedMs());
  }
  if (FAILED(hr) || item == nullptr) {
    QC_WARN(L"창용 캡처 아이템 생성 실패: {}", HresultToString(hr));
    return nullptr;
  }

  std::lock_guard<std::mutex> lock(item_mutex);
  window_items.insert_or_assign(window, item);
  return item;
}

winrt::com_ptr<::IGraphicsCaptureItemInterop> WgcBackend::Impl::ItemInterop() {
  if (interop_cache) {
    return interop_cache;
  }
  try {
    auto factory = winrt::get_activation_factory<wgc::GraphicsCaptureItem>();
    interop_cache = factory.as<::IGraphicsCaptureItemInterop>();
    return interop_cache;
  } catch (const winrt::hresult_error& e) {
    QC_ERROR(L"GraphicsCaptureItem interop 팩토리 획득 실패: {}", HresultToString(e.code()));
    return nullptr;
  }
}

bool WgcBackend::Impl::EnsureDevice() {
  if (winrt_device != nullptr) {
    return true;
  }
  if (!d3d.IsValid()) {
    QC_ERROR(L"D3D11 컨텍스트가 준비되지 않았습니다.");
    return false;
  }

  winrt::com_ptr<::IInspectable> inspectable;
  HRESULT hr = CreateDirect3D11DeviceFromDXGIDevice(d3d.DxgiDevice(), inspectable.put());
  if (FAILED(hr)) {
    QC_ERROR(L"WinRT D3D 디바이스 래핑 실패: {}", HresultToString(hr));
    return false;
  }

  try {
    winrt_device = inspectable.as<wgd3d::IDirect3DDevice>();
  } catch (const winrt::hresult_error& e) {
    QC_ERROR(L"IDirect3DDevice 캐스팅 실패: {}", HresultToString(e.code()));
    return false;
  }
  return winrt_device != nullptr;
}

bool WgcBackend::Impl::StoreFrame(const wgc::Direct3D11CaptureFrame& frame,
                                  const Rect& desktop_rect, GpuFrame& out) {
  ComPtr<ID3D11Texture2D> source;
  try {
    auto access = frame.Surface().as<DxgiInterfaceAccess>();
    HRESULT hr = access->GetInterface(__uuidof(ID3D11Texture2D),
                                      reinterpret_cast<void**>(source.ReleaseAndGetAddressOf()));
    if (FAILED(hr) || !source) {
      QC_ERROR(L"캡처 표면에서 ID3D11Texture2D 획득 실패: {}", HresultToString(hr));
      return false;
    }
  } catch (const winrt::hresult_error& e) {
    QC_ERROR(L"캡처 표면 접근 실패: {}", HresultToString(e.code()));
    return false;
  }

  D3D11_TEXTURE2D_DESC desc{};
  source->GetDesc(&desc);

  // 프레임 풀 버퍼가 실제 내용보다 클 수 있으므로 ContentSize로 자른다.
  auto content = frame.ContentSize();
  uint32_t width = desc.Width;
  uint32_t height = desc.Height;
  if (content.Width > 0 && content.Height > 0) {
    width = (std::min)(desc.Width, static_cast<uint32_t>(content.Width));
    height = (std::min)(desc.Height, static_cast<uint32_t>(content.Height));
  }
  if (width == 0 || height == 0) {
    return false;
  }

  std::lock_guard<std::mutex> lock(d3d.DeviceMutex());

  // 프레임 풀 텍스처는 재사용되므로 우리 소유 텍스처로 복사해 둔다.
  auto destination = d3d.CreateTexture(width, height, D3D11_BIND_SHADER_RESOURCE);
  if (!destination) {
    return false;
  }
  if (!d3d.CopyRegion(destination.Get(), 0, 0, source.Get(),
                      Rect{0, 0, static_cast<int32_t>(width), static_cast<int32_t>(height)})) {
    return false;
  }

  out.texture = destination;
  out.width = width;
  out.height = height;
  out.desktop_rect = desktop_rect;
  out.backend = BackendKind::Wgc;
  return true;
}

bool WgcBackend::Impl::CaptureItem(const wgc::GraphicsCaptureItem& item,
                                   const CaptureOptions& options, const Rect& desktop_rect,
                                   GpuFrame& out) {
  if (!EnsureDevice()) {
    return false;
  }

  try {
    const auto size = item.Size();
    if (size.Width <= 0 || size.Height <= 0) {
      QC_ERROR(L"캡처 대상 크기가 0입니다 ({}x{})", size.Width, size.Height);
      return false;
    }

    // 버퍼 1장이면 충분하다 — 1프레임만 받고 닫는다.
    Stopwatch setup_watch;
    auto pool = wgc::Direct3D11CaptureFramePool::CreateFreeThreaded(
        winrt_device, wgdx::DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, size);
    auto session = pool.CreateCaptureSession(item);
    const double setup_ms = setup_watch.ElapsedMs();

    if (HasCursorToggle()) {
      try {
        session.IsCursorCaptureEnabled(options.include_cursor);
      } catch (const winrt::hresult_error&) {
        // 일부 환경에서 거부될 수 있다. 캡처 자체는 계속 진행.
      }
    }
    if (HasBorderToggle()) {
      try {
        session.IsBorderRequired(options.show_capture_border);
      } catch (const winrt::hresult_error&) {
        // 패키지 앱이 아니면 거부될 수 있다. 테두리가 보여도 캡처는 정상.
      }
    }

    auto waiter = std::make_shared<FrameWaiter>();
    if (waiter->event == nullptr) {
      return false;
    }

    auto token = pool.FrameArrived(
        [waiter](const wgc::Direct3D11CaptureFramePool& sender, const wf::IInspectable&) {
          auto arrived = sender.TryGetNextFrame();
          if (arrived == nullptr) {
            return;
          }
          std::lock_guard<std::mutex> lock(waiter->mutex);
          if (waiter->frame == nullptr) {
            waiter->frame = arrived;
            SetEvent(waiter->event);
          }
        });

    Stopwatch wait_watch;
    session.StartCapture();
    const DWORD wait_result = WaitForSingleObject(waiter->event, options.timeout_ms);
    const double wait_ms = wait_watch.ElapsedMs();
    pool.FrameArrived(token);  // 핸들러 해제

    if (IsTimingEnabled()) {
      LogTiming(L"WGC: 풀+세션 생성", setup_ms);
      LogTiming(L"WGC: StartCapture→첫 프레임", wait_ms);
    }

    wgc::Direct3D11CaptureFrame frame{nullptr};
    {
      std::lock_guard<std::mutex> lock(waiter->mutex);
      frame = waiter->frame;
    }

    bool ok = false;
    if (wait_result == WAIT_OBJECT_0 && frame != nullptr) {
      Stopwatch copy_watch;
      ok = StoreFrame(frame, desktop_rect, out);
      if (IsTimingEnabled()) {
        LogTiming(L"WGC: 텍스처 복사", copy_watch.ElapsedMs());
      }
      frame.Close();
    } else {
      QC_WARN(L"WGC 프레임 수신 실패 (대기 {}ms 초과)", options.timeout_ms);
    }

    Stopwatch close_watch;
    session.Close();
    pool.Close();
    if (IsTimingEnabled()) {
      LogTiming(L"WGC: 세션/풀 종료", close_watch.ElapsedMs());
    }
    return ok;
  } catch (const winrt::hresult_error& e) {
    QC_ERROR(L"WGC 캡처 중 예외: {}", HresultToString(e.code()));
    return false;
  }
}

// ---------------------------------------------------------------------------

WgcBackend::WgcBackend(D3DContext& d3d) : impl_(std::make_unique<Impl>(d3d)) {}

WgcBackend::~WgcBackend() = default;

bool WgcBackend::IsSupported() const {
  // 캡처마다 다시 묻지 않는다 — 결과는 프로세스 수명 동안 바뀌지 않는다.
  static const bool supported = []() {
    if (!InitializeWinRT()) {
      return false;
    }
    try {
      return wgc::GraphicsCaptureSession::IsSupported();
    } catch (const winrt::hresult_error&) {
      return false;
    }
  }();
  return supported;
}

bool WgcBackend::CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) {
  if (monitor == nullptr || !InitializeWinRT()) {
    return false;
  }

  MONITORINFO info{};
  info.cbSize = sizeof(info);
  if (!GetMonitorInfoW(monitor, &info)) {
    QC_ERROR(L"GetMonitorInfo 실패");
    return false;
  }

  auto item = impl_->MonitorItem(monitor);
  if (item == nullptr) {
    return false;
  }
  return impl_->CaptureItem(item, options, Rect::FromRECT(info.rcMonitor), out);
}

void WgcBackend::PrewarmMonitors(const std::vector<HMONITOR>& monitors) {
  if (!IsSupported()) {
    return;
  }
  Stopwatch watch;
  for (HMONITOR monitor : monitors) {
    impl_->MonitorItem(monitor);
  }
  QC_INFO(L"WGC 캡처 아이템 예열 완료 — 모니터 {}대 / {:.1f} ms", monitors.size(),
          watch.ElapsedMs());
}

void WgcBackend::InvalidateCache() {
  std::lock_guard<std::mutex> lock(impl_->item_mutex);
  impl_->monitor_items.clear();
  impl_->window_items.clear();
}

bool WgcBackend::CaptureWindow(HWND window, const CaptureOptions& options, GpuFrame& out) {
  if (window == nullptr || !IsWindow(window) || !InitializeWinRT()) {
    return false;
  }

  auto item = impl_->WindowItem(window);
  if (item == nullptr) {
    return false;
  }
  return impl_->CaptureItem(item, options, WindowRectOf(window), out);
}

}  // namespace qc
