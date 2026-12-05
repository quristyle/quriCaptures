#pragma once

#include <memory>
#include <vector>

#include "capture/ICaptureBackend.h"

namespace qc {

class D3DContext;

// WinRT 아파트를 초기화한다. (MTA 우선, 이미 STA면 그대로 사용)
// WGC를 쓰기 전에 한 번 호출해야 한다.
bool InitializeWinRT();

// ---------------------------------------------------------------------------
// Windows.Graphics.Capture 백엔드 — 이 프로젝트의 1순위 캡처 경로.
//
// 고전 GDI BitBlt이 하드웨어 가속 화면에서 검은 사각형을 내놓는 이유는
// DWM이 합성하기 "전"의 GDI 표면만 읽기 때문이다. WGC는 DWM의 합성 결과를
// 그대로 받으므로 GPU 오버레이로 출력되는 영상/게임/가속 브라우저가
// 정상적으로 캡처된다.
//
// 성능예산 6.3-④: 캡처 세션을 상주시키지 않고 호출 시 열어 1프레임만 받고
// 즉시 닫는다. (유휴 CPU 0% 유지 + Win10 노란 테두리 노출 최소화)
// ---------------------------------------------------------------------------
class WgcBackend final : public ICaptureBackend {
 public:
  explicit WgcBackend(D3DContext& d3d);
  ~WgcBackend() override;

  WgcBackend(const WgcBackend&) = delete;
  WgcBackend& operator=(const WgcBackend&) = delete;

  BackendKind Kind() const override { return BackendKind::Wgc; }
  bool IsSupported() const override;

  bool CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) override;
  bool CaptureWindow(HWND window, const CaptureOptions& options, GpuFrame& out) override;

  // GraphicsCaptureItem 생성은 모니터당 200~350ms가 걸린다(실측).
  // 미리 만들어 캐시해 두면 캡처 경로에서 그 비용이 0이 된다. (성능예산 6.3-①)
  void PrewarmMonitors(const std::vector<HMONITOR>& monitors);

  // 디스플레이 구성이 바뀌면 캐시를 버린다.
  void InvalidateCache();

 private:
  struct Impl;
  std::unique_ptr<Impl> impl_;
};

}  // namespace qc
