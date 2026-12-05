#pragma once

#include "capture/ICaptureBackend.h"

namespace qc {

class D3DContext;

// ---------------------------------------------------------------------------
// DXGI Output Duplication 백엔드 — 폴백 1순위.
//
// WGC와 마찬가지로 DWM 합성 결과를 받으므로 하드웨어 가속 화면이 정상 캡처된다.
// WGC가 실패하는 환경(구형 드라이버, 일부 원격 세션)에서 쓰인다.
// 모니터 단위만 가능하고 개별 창 캡처는 지원하지 않는다.
// ---------------------------------------------------------------------------
class DxgiDuplBackend final : public ICaptureBackend {
 public:
  explicit DxgiDuplBackend(D3DContext& d3d) : d3d_(d3d) {}

  BackendKind Kind() const override { return BackendKind::DxgiDuplication; }
  bool IsSupported() const override;

  bool CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) override;

  // 개별 창 캡처는 구조적으로 불가능하다.
  bool CaptureWindow(HWND, const CaptureOptions&, GpuFrame&) override { return false; }

 private:
  D3DContext& d3d_;
};

}  // namespace qc
