#include "capture/WindowDetector.h"

#include <dwmapi.h>

#include "capture/MonitorEnum.h"
#include "common/Logger.h"

namespace qc {
namespace {

struct EnumContext {
  std::vector<WindowInfo>* out = nullptr;
  DWORD exclude_process = 0;
  Rect desktop{};
};

// 보이지 않거나 잡아도 의미 없는 창을 걸러낸다.
bool IsCapturableWindow(HWND window, DWORD exclude_process) {
  if (!IsWindowVisible(window) || IsIconic(window)) {
    return false;
  }

  DWORD process = 0;
  GetWindowThreadProcessId(window, &process);
  if (process == exclude_process) {
    return false;  // 우리 오버레이 자신
  }

  // UWP 앱은 닫혀도 창이 남아 있고 "cloaked" 표시만 붙는다.
  // 이걸 안 거르면 화면에 없는 창이 목록에 잡힌다.
  BOOL cloaked = FALSE;
  if (SUCCEEDED(DwmGetWindowAttribute(window, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) &&
      cloaked) {
    return false;
  }

  const LONG_PTR style = GetWindowLongPtrW(window, GWL_STYLE);
  if ((style & WS_VISIBLE) == 0) {
    return false;
  }

  // 클릭이 그냥 통과하는 창(WS_EX_TRANSPARENT)은 사용자에게는 없는 것이다.
  // 화면 전체를 덮는 투명 오버레이(화면 보호/필터/입력기 따위)가 보통
  // 이쪽이고, 거르지 않으면 Z순서 맨 앞이라 어디를 눌러도 그것만 잡힌다.
  // 실측: 이 PC에 모니터마다 한 장씩 그런 창이 떠 있었다.
  const LONG_PTR ex_style = GetWindowLongPtrW(window, GWL_EXSTYLE);
  if ((ex_style & WS_EX_TRANSPARENT) != 0) {
    return false;
  }
  return true;
}

BOOL CALLBACK EnumProc(HWND window, LPARAM param) {
  auto* ctx = reinterpret_cast<EnumContext*>(param);
  if (!IsCapturableWindow(window, ctx->exclude_process)) {
    return TRUE;
  }

  const Rect frame = WindowFrameRect(window);
  if (frame.IsEmpty()) {
    return TRUE;
  }
  // 화면 밖으로 완전히 나간 창은 고를 수 없다.
  if (frame.Intersect(ctx->desktop).IsEmpty()) {
    return TRUE;
  }

  WindowInfo info;
  info.handle = window;
  info.rect = frame;

  wchar_t buffer[512]{};
  if (GetWindowTextW(window, buffer, 512) > 0) {
    info.title = buffer;
  }
  if (GetClassNameW(window, buffer, 512) > 0) {
    info.class_name = buffer;
  }

  ctx->out->push_back(info);
  return TRUE;
}

}  // namespace

Rect WindowFrameRect(HWND window) {
  if (window == nullptr) {
    return Rect{};
  }

  RECT bounds{};
  // DWM이 아는 "진짜" 경계. 보이지 않는 리사이즈 여백이 빠진 값이다.
  if (SUCCEEDED(DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &bounds,
                                      sizeof(bounds)))) {
    const Rect r = Rect::FromRECT(bounds);
    if (!r.IsEmpty()) {
      return r;
    }
  }
  if (GetWindowRect(window, &bounds)) {
    return Rect::FromRECT(bounds);
  }
  return Rect{};
}

void WindowDetector::Refresh(DWORD exclude_process) {
  windows_.clear();
  windows_.reserve(64);

  EnumContext ctx;
  ctx.out = &windows_;
  ctx.exclude_process = exclude_process;
  ctx.desktop = VirtualDesktopRect();

  // EnumWindows는 Z순서(앞에 있는 창부터)로 돌려준다. 그대로 유지한다.
  EnumWindows(&EnumProc, reinterpret_cast<LPARAM>(&ctx));
}

const WindowInfo* WindowDetector::WindowAt(POINT point) const {
  for (const auto& info : windows_) {
    if (point.x >= info.rect.left && point.x < info.rect.right && point.y >= info.rect.top &&
        point.y < info.rect.bottom) {
      return &info;  // Z순서상 먼저 맞는 것이 가장 앞
    }
  }
  return nullptr;
}

}  // namespace qc
