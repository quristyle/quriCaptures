#pragma once

#include "capture/ICaptureBackend.h"

namespace qc {

class D3DContext;

// ---------------------------------------------------------------------------
// GDI 백엔드 — 최후의 안전망.
//
// 주의: 이 경로는 DWM 합성 "이전"의 표면을 읽기 때문에 하드웨어 가속으로
// 그려지는 영상/게임/가속 브라우저가 검은 사각형으로 나올 수 있다.
// 가상머신이나 WGC/DXGI가 모두 막힌 환경에서만 쓰인다.
// ---------------------------------------------------------------------------
class GdiBackend final : public ICaptureBackend {
 public:
  explicit GdiBackend(D3DContext& d3d) : d3d_(d3d) {}

  BackendKind Kind() const override { return BackendKind::Gdi; }
  bool IsSupported() const override { return true; }

  bool CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) override;
  bool CaptureWindow(HWND window, const CaptureOptions& options, GpuFrame& out) override;

 private:
  bool BlitToFrame(HDC source_dc, const Rect& source_origin, const Rect& desktop_rect,
                   bool draw_cursor, GpuFrame& out);
  bool PrintWindowToFrame(HWND window, const Rect& desktop_rect, GpuFrame& out);

  D3DContext& d3d_;
};

}  // namespace qc
