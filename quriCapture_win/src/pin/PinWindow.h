#pragma once

#include <windows.h>

#include <functional>
#include <memory>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

// ---------------------------------------------------------------------------
// 화면에 고정해 두는 작은 이미지 창(핀).
//
// 렌더링은 D2D가 아니라 GDI(StretchDIBits)로 한다. 핀은 움직이지 않는 정지
// 이미지이고 여러 개가 동시에 떠 있을 수 있는데, 핀마다 스왑체인을 들면
// 개당 몇 MB씩 메모리 예산(6.2)을 깎아 먹는다. GDI 비트블릿은 화면에 한 번
// 올라가면 그 뒤로는 DWM이 알아서 합성하므로 유휴 비용이 사실상 0이다.
//
// 이미지는 핀이 자기 사본을 들고 있는다. 복사·저장을 다시 할 수 있어야 하고,
// 창이 가려졌다 드러나면 다시 그려야 하기 때문이다. DIB 섹션을 따로 만들지
// 않고 CpuImage의 픽셀을 그대로 StretchDIBits에 넘겨 사본은 한 벌만 둔다.
// ---------------------------------------------------------------------------
class PinWindow {
 public:
  // 핀에서 복사/저장을 눌렀을 때 앱의 출력 경로로 돌려보내는 통로.
  using ActionFn = std::function<void(const CpuImage&, bool clipboard, bool file)>;

  ~PinWindow();

  bool Create(HINSTANCE instance, const CpuImage& image, POINT anchor, ActionFn action);

  bool Closed() const { return hwnd_ == nullptr; }
  size_t ImageBytes() const { return image_.pixels.size(); }
  void Close();

  // 창 클래스 등록이 이걸 가리켜야 해서 public이다.
  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

 private:
  LRESULT HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

  void Paint();
  void ApplyZoom(float zoom, bool keep_center);
  void ShowMenu();

  HWND hwnd_ = nullptr;
  CpuImage image_;
  ActionFn action_;
  float zoom_ = 1.0f;
  BYTE alpha_ = 255;
};

// 떠 있는 핀들을 들고 있는 곳. 창을 닫으면 그 자리에서 이미지를 놓고,
// 껍데기만 남은 핀은 다음 Prune()에서 치운다.
class PinBoard {
 public:
  void Attach(HINSTANCE instance, PinWindow::ActionFn action);

  bool Pin(const CpuImage& image);
  void CloseAll();
  void Prune();

  size_t Count() const { return pins_.size(); }
  size_t ImageBytes() const;

 private:
  HINSTANCE instance_ = nullptr;
  PinWindow::ActionFn action_;
  std::vector<std::unique_ptr<PinWindow>> pins_;
  int cascade_ = 0;  // 핀이 정확히 겹쳐 쌓이지 않도록 조금씩 밀어 놓는다
};

}  // namespace qc
