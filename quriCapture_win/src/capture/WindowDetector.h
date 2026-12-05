#pragma once

#include <windows.h>

#include <string>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

struct WindowInfo {
  HWND handle = nullptr;
  Rect rect{};  // DWM 실제 경계 (가상 데스크톱 좌표, 물리 픽셀)
  std::wstring title;
  std::wstring class_name;
};

// ---------------------------------------------------------------------------
// 커서 아래에 어떤 창이 있는지 알아내는 도구.
//
// 오버레이가 뜨는 순간 한 번 목록을 만들고, 그 뒤에는 그 스냅샷만 본다.
// 마우스가 움직일 때마다 EnumWindows를 돌리면 오버레이 프레임 예산(4ms)을
// 지킬 수 없고, 어차피 오버레이가 떠 있는 동안 창 배치는 변하지 않는다.
//
// 경계는 GetWindowRect가 아니라 DWMWA_EXTENDED_FRAME_BOUNDS를 쓴다.
// Windows 10/11의 창은 좌우·아래에 보이지 않는 리사이즈 여백이 있어서
// GetWindowRect로 자르면 그림자 영역까지 딸려 온다.
// ---------------------------------------------------------------------------
class WindowDetector {
 public:
  // 화면에 보이는 최상위 창을 Z순서(앞에 있는 것부터)로 모은다.
  // exclude_process의 창은 건너뛴다 (우리 자신의 오버레이).
  void Refresh(DWORD exclude_process);

  // 해당 지점을 덮고 있는 가장 앞의 창. 없으면 nullptr.
  const WindowInfo* WindowAt(POINT point) const;

  const std::vector<WindowInfo>& Windows() const { return windows_; }
  void Clear() { windows_.clear(); }
  bool IsEmpty() const { return windows_.empty(); }

 private:
  std::vector<WindowInfo> windows_;
};

// 창 하나의 실제 경계. 실패하면 빈 Rect.
Rect WindowFrameRect(HWND window);

}  // namespace qc
