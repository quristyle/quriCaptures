#pragma once

#include <d3d11.h>

#include <algorithm>
#include <cstdint>
#include <vector>

#include "common/ComPtr.h"

namespace qc {

// 캡처 백엔드 종류. 숫자가 작을수록 우선순위가 높다.
enum class BackendKind {
  None = 0,
  Wgc,              // Windows.Graphics.Capture — 하드웨어 가속 화면 대응 (1순위)
  DxgiDuplication,  // DXGI Output Duplication  — 폴백 1
  Gdi,              // BitBlt / PrintWindow     — 폴백 2
};

const wchar_t* BackendName(BackendKind kind);

// 가상 데스크톱 좌표계의 사각형 (물리 픽셀, PerMonitorV2 기준).
struct Rect {
  int32_t left = 0;
  int32_t top = 0;
  int32_t right = 0;
  int32_t bottom = 0;

  constexpr int32_t Width() const { return right - left; }
  constexpr int32_t Height() const { return bottom - top; }
  constexpr bool IsEmpty() const { return Width() <= 0 || Height() <= 0; }

  static Rect FromRECT(const RECT& r) {
    return Rect{r.left, r.top, r.right, r.bottom};
  }
  RECT ToRECT() const {
    return RECT{static_cast<LONG>(left), static_cast<LONG>(top),
                static_cast<LONG>(right), static_cast<LONG>(bottom)};
  }
  Rect Intersect(const Rect& o) const {
    Rect r{(std::max)(left, o.left), (std::max)(top, o.top),
           (std::min)(right, o.right), (std::min)(bottom, o.bottom)};
    if (r.IsEmpty()) {
      return Rect{};
    }
    return r;
  }
  Rect Offset(int32_t dx, int32_t dy) const {
    return Rect{left + dx, top + dy, right + dx, bottom + dy};
  }
};

// GPU에 올라간 캡처 결과.
// 성능예산 6.3-②에 따라 이 상태로 오버레이에 그대로 그리고,
// 영역이 확정된 뒤에야 필요한 부분만 CPU로 내린다.
struct GpuFrame {
  ComPtr<ID3D11Texture2D> texture;  // DXGI_FORMAT_B8G8R8A8_UNORM
  uint32_t width = 0;
  uint32_t height = 0;
  Rect desktop_rect{};  // 이 텍스처가 덮는 가상 데스크톱 영역
  BackendKind backend = BackendKind::None;

  bool IsValid() const { return texture && width > 0 && height > 0; }
};

// CPU로 내린 BGRA8 top-down 이미지.
struct CpuImage {
  std::vector<uint8_t> pixels;
  uint32_t width = 0;
  uint32_t height = 0;
  uint32_t stride = 0;  // 바이트 단위 행 간격

  bool IsValid() const { return !pixels.empty() && width > 0 && height > 0; }
};

}  // namespace qc
