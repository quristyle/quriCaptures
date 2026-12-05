#pragma once

#include <windows.h>

#include <d2d1_1.h>
#include <dwrite.h>
#include <dxgi1_2.h>

#include <map>
#include <string>
#include <utility>

#include "capture/CaptureTypes.h"
#include "common/ComPtr.h"

namespace qc {

class D3DContext;

// ---------------------------------------------------------------------------
// 창 하나에 Direct2D로 그리기 위한 공용 렌더러.
// (M2의 선택 오버레이와 M3의 에디터가 같은 것을 쓴다)
//
// D3D11 스왑체인 위에 D2D 디바이스 컨텍스트를 올린다. 캡처한 텍스처를 CPU로
// 내리지 않고 GPU에 둔 채 D2D 비트맵으로 감쌀 수 있어 복사 비용이 없다.
// (성능예산 6.3-②)
//
// DPI는 96으로 고정한다. 프로세스가 PerMonitorV2라 좌표가 이미 물리 픽셀이므로
// D2D가 또 스케일하면 안 된다. (1 DIP == 1 픽셀)
// ---------------------------------------------------------------------------
class WindowRenderer {
 public:
  ~WindowRenderer();

  bool Initialize(D3DContext& d3d, HWND hwnd, uint32_t width, uint32_t height,
                  const wchar_t* label = L"렌더러");
  void Shutdown();
  bool Resize(uint32_t width, uint32_t height);

  // 캡처 텍스처를 배경 비트맵으로 연결한다 (GPU에 둔 채, 복사 없음).
  bool SetBackground(ID3D11Texture2D* texture);
  void ClearBackground() { background_.Reset(); }

  // CPU 이미지(BGRA8)에서 D2D 비트맵을 만든다. 에디터 배경·모자이크 원본용.
  ComPtr<ID2D1Bitmap1> CreateBitmap(const CpuImage& image);

  // 오프스크린 렌더 타겟. 저장/복사 시 주석을 구워 넣을 때 쓴다.
  ComPtr<ID2D1Bitmap1> CreateRenderTarget(uint32_t width, uint32_t height);

  ID2D1DeviceContext* Context() const { return context_.Get(); }
  ID2D1Bitmap1* Background() const { return background_.Get(); }
  IDWriteFactory* DWriteFactory() const { return dwrite_.Get(); }

  // 그릴 대상을 바꾼다. 오프스크린에 그린 뒤 RestoreTarget()으로 되돌린다.
  void SetTarget(ID2D1Bitmap1* bitmap);
  void RestoreTarget();

  // 색만 바꿔 재사용하는 공용 브러시 (매번 만들면 낭비다)
  ID2D1SolidColorBrush* Brush(const D2D1_COLOR_F& color, float opacity = 1.0f);
  IDWriteTextFormat* TextFormat(float size_px, bool bold = false);

  void Begin();
  bool End();

  bool IsReady() const { return context_ && target_; }
  uint32_t Width() const { return width_; }
  uint32_t Height() const { return height_; }

 private:
  bool CreateTargetBitmap();

  ComPtr<ID2D1Factory1> d2d_factory_;
  ComPtr<ID2D1Device> d2d_device_;
  ComPtr<ID2D1DeviceContext> context_;
  ComPtr<ID2D1Bitmap1> target_;
  ComPtr<ID2D1Bitmap1> background_;
  ComPtr<ID2D1SolidColorBrush> brush_;
  ComPtr<IDXGISwapChain1> swapchain_;
  ComPtr<IDWriteFactory> dwrite_;
  std::map<std::pair<int, bool>, ComPtr<IDWriteTextFormat>> text_formats_;

  uint32_t width_ = 0;
  uint32_t height_ = 0;
};

}  // namespace qc
