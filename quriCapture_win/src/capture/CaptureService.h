#pragma once

#include <memory>
#include <string>
#include <thread>
#include <vector>

#include "capture/CaptureTypes.h"
#include "capture/D3DContext.h"
#include "capture/DxgiDuplBackend.h"
#include "capture/GdiBackend.h"
#include "capture/ICaptureBackend.h"
#include "capture/MonitorEnum.h"
#include "capture/WgcBackend.h"

namespace qc {

struct CaptureResult {
  GpuFrame frame;
  BackendKind backend = BackendKind::None;
  double elapsed_ms = 0.0;
  // 어떤 백엔드를 시도했고 왜 넘어갔는지 (진단용)
  std::vector<std::wstring> attempts;

  bool IsValid() const { return frame.IsValid(); }
};

// ---------------------------------------------------------------------------
// 캡처 진입점. 백엔드 선택과 폴백, 멀티모니터 합성을 담당한다.
//
// 성능예산 6.3-①: Initialize()를 트레이 상주 시점에 호출해 D3D 디바이스와
// 백엔드를 미리 만들어 둔다. 단축키 경로에서는 생성 비용이 0이 된다.
// ---------------------------------------------------------------------------
class CaptureService {
 public:
  CaptureService();
  ~CaptureService();

  CaptureService(const CaptureService&) = delete;
  CaptureService& operator=(const CaptureService&) = delete;

  bool Initialize();
  void Shutdown();
  bool IsReady() const { return ready_; }

  D3DContext& D3D() { return d3d_; }

  // 특정 백엔드만 쓰도록 강제한다 (None이면 자동 폴백). 진단/테스트용.
  void ForceBackend(BackendKind kind) { forced_ = kind; }
  BackendKind ForcedBackend() const { return forced_; }

  bool CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, CaptureResult& out);
  bool CaptureWindow(HWND window, const CaptureOptions& options, CaptureResult& out);

  // 모든 모니터를 하나의 텍스처로 합성한다. 오버레이의 "얼린 배경"이 이것을 쓴다.
  bool CaptureVirtualDesktop(const CaptureOptions& options, CaptureResult& out);

  // 가상 데스크톱 좌표의 임의 영역. 한 모니터 안에 들어가면 그 모니터만 캡처한다.
  bool CaptureRegion(const Rect& region, const CaptureOptions& options, CaptureResult& out);

  // 캡처 결과에서 가상 데스크톱 좌표 영역을 CPU 이미지로 내린다.
  bool ExtractRegion(const CaptureResult& result, const Rect& region, CpuImage& out);

  std::wstring DescribeBackends() const;

  // 디스플레이 구성이 바뀌었을 때 호출한다 (WM_DISPLAYCHANGE 등).
  void OnDisplayChanged();

  // 예열 작업이 끝날 때까지 기다린다. 테스트에서 안정적인 측정을 위해 사용.
  void WaitForPrewarm();

 private:
  std::vector<ICaptureBackend*> BackendsForMonitor(const CaptureOptions& options);
  std::vector<ICaptureBackend*> BackendsForWindow();
  void StartPrewarm();

  D3DContext d3d_;
  std::unique_ptr<WgcBackend> wgc_;
  std::unique_ptr<DxgiDuplBackend> dxgi_;
  std::unique_ptr<GdiBackend> gdi_;
  std::thread prewarm_thread_;
  BackendKind forced_ = BackendKind::None;
  bool ready_ = false;
};

}  // namespace qc
