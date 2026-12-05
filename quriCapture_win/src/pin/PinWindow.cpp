#include "pin/PinWindow.h"

#include <algorithm>
#include <cmath>

#include "common/Logger.h"

namespace qc {
namespace {

constexpr wchar_t kPinClass[] = L"quriCapturePin";
constexpr float kZoomMin = 0.1f;
constexpr float kZoomMax = 4.0f;
constexpr int kBorder = 1;

enum PinCommand : int {
  kPinCopy = 1,
  kPinSave,
  kPinActualSize,
  kPinFade,
  kPinClose,
};

bool EnsureClass(HINSTANCE instance) {
  static bool registered = false;
  if (registered) {
    return true;
  }
  WNDCLASSEXW wc{};
  wc.cbSize = sizeof(wc);
  // CS_DBLCLKS가 없으면 더블클릭이 두 번의 클릭으로만 온다.
  wc.style = CS_DBLCLKS | CS_DROPSHADOW;
  wc.lpfnWndProc = &PinWindow::StaticWndProc;
  wc.hInstance = instance;
  wc.hCursor = LoadCursorW(nullptr, IDC_SIZEALL);
  wc.hbrBackground = nullptr;  // 배경은 전부 우리가 칠한다 (깜빡임 방지)
  wc.lpszClassName = kPinClass;
  registered = RegisterClassExW(&wc) != 0;
  if (!registered) {
    QC_WARN(L"핀 창 클래스를 등록하지 못했습니다");
  }
  return registered;
}

RECT WorkAreaAt(POINT point) {
  HMONITOR monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
  MONITORINFO info{};
  info.cbSize = sizeof(info);
  if (GetMonitorInfoW(monitor, &info)) {
    return info.rcWork;
  }
  return RECT{0, 0, 1920, 1080};
}

}  // namespace

// ---------------------------------------------------------------------------
// PinWindow
// ---------------------------------------------------------------------------

PinWindow::~PinWindow() {
  Close();
}

bool PinWindow::Create(HINSTANCE instance, const CpuImage& image, POINT anchor, ActionFn action) {
  if (!image.IsValid() || !EnsureClass(instance)) {
    return false;
  }

  image_ = image;  // 사본 — 복사/저장/다시 그리기에 계속 필요하다
  action_ = std::move(action);

  // 화면보다 큰 캡처를 그대로 띄우면 작업 영역을 다 덮는다. 들어가게 줄인다.
  const RECT work = WorkAreaAt(anchor);
  const float max_w = static_cast<float>(work.right - work.left) * 0.8f;
  const float max_h = static_cast<float>(work.bottom - work.top) * 0.8f;
  zoom_ = (std::min)({1.0f, max_w / static_cast<float>(image_.width),
                      max_h / static_cast<float>(image_.height)});
  zoom_ = (std::max)(zoom_, kZoomMin);

  const int w = (std::max)(1, static_cast<int>(std::lround(image_.width * zoom_))) + kBorder * 2;
  const int h = (std::max)(1, static_cast<int>(std::lround(image_.height * zoom_))) + kBorder * 2;

  int x = anchor.x;
  int y = anchor.y;
  // 화면 밖으로 삐져나가지 않게 당겨 넣는다.
  x = (std::min)(x, static_cast<int>(work.right) - w);
  y = (std::min)(y, static_cast<int>(work.bottom) - h);
  x = (std::max)(x, static_cast<int>(work.left));
  y = (std::max)(y, static_cast<int>(work.top));

  // WS_EX_TOOLWINDOW: Alt+Tab 목록과 작업 표시줄에 끼어들지 않는다.
  hwnd_ = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, kPinClass, L"quriCapture 핀",
                          WS_POPUP, x, y, w, h, nullptr, nullptr, instance, this);
  if (hwnd_ == nullptr) {
    QC_WARN(L"핀 창을 만들지 못했습니다");
    image_ = CpuImage{};
    return false;
  }

  ShowWindow(hwnd_, SW_SHOWNA);  // 포커스는 뺏지 않는다
  UpdateWindow(hwnd_);
  QC_INFO(L"핀 고정 {}×{}", image_.width, image_.height);
  return true;
}

void PinWindow::Close() {
  if (hwnd_ != nullptr) {
    HWND hwnd = hwnd_;
    hwnd_ = nullptr;
    DestroyWindow(hwnd);
  }
  image_ = CpuImage{};
  image_.pixels.shrink_to_fit();  // 닫은 핀이 메모리를 붙들고 있으면 안 된다
}

LRESULT CALLBACK PinWindow::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                          LPARAM lparam) {
  PinWindow* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<PinWindow*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<PinWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->HandleMessage(hwnd, message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT PinWindow::HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_PAINT:
      Paint();
      return 0;

    case WM_ERASEBKGND:
      return 1;  // Paint가 전부 칠한다

    case WM_LBUTTONDOWN:
      // 테두리 없는 창을 끌기. 제목 표시줄인 척하면 Windows가 알아서 끌어 준다.
      ReleaseCapture();
      SendMessageW(hwnd_, WM_NCLBUTTONDOWN, HTCAPTION, 0);
      return 0;

    case WM_LBUTTONDBLCLK:
      Close();
      return 0;

    case WM_RBUTTONUP:
      ShowMenu();
      return 0;

    case WM_MOUSEWHEEL: {
      const int delta = GET_WHEEL_DELTA_WPARAM(wparam);
      if (GetKeyState(VK_CONTROL) & 0x8000) {
        // Ctrl+휠은 투명도. 뒤에 가린 것을 잠깐 보고 싶을 때 쓴다.
        const int step = delta > 0 ? 20 : -20;
        const int next = (std::clamp)(static_cast<int>(alpha_) + step, 40, 255);
        alpha_ = static_cast<BYTE>(next);
        if (alpha_ == 255) {
          SetWindowLongPtrW(hwnd_, GWL_EXSTYLE,
                            GetWindowLongPtrW(hwnd_, GWL_EXSTYLE) & ~WS_EX_LAYERED);
        } else {
          SetWindowLongPtrW(hwnd_, GWL_EXSTYLE,
                            GetWindowLongPtrW(hwnd_, GWL_EXSTYLE) | WS_EX_LAYERED);
          SetLayeredWindowAttributes(hwnd_, 0, alpha_, LWA_ALPHA);
        }
        RedrawWindow(hwnd_, nullptr, nullptr, RDW_INVALIDATE | RDW_UPDATENOW);
        return 0;
      }
      ApplyZoom(zoom_ * (delta > 0 ? 1.1f : 1.0f / 1.1f), true);
      return 0;
    }

    case WM_KEYDOWN: {
      const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
      if (wparam == VK_ESCAPE) {
        Close();
      } else if (ctrl && wparam == 'C') {
        if (action_) action_(image_, true, false);
      } else if (ctrl && wparam == 'S') {
        if (action_) action_(image_, false, true);
      } else if (wparam == '0') {
        ApplyZoom(1.0f, true);
      }
      return 0;
    }

    case WM_COMMAND:
      switch (LOWORD(wparam)) {
        case kPinCopy:
          if (action_) action_(image_, true, false);
          break;
        case kPinSave:
          if (action_) action_(image_, false, true);
          break;
        case kPinActualSize:
          ApplyZoom(1.0f, true);
          break;
        case kPinClose:
          Close();
          break;
        default:
          break;
      }
      return 0;

    case WM_DESTROY:
      hwnd_ = nullptr;
      return 0;

    default:
      break;
  }
  // hwnd_는 창을 닫으면서 비워지므로, 메시지가 온 핸들을 그대로 넘긴다.
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

void PinWindow::Paint() {
  PAINTSTRUCT ps{};
  HDC dc = BeginPaint(hwnd_, &ps);

  RECT client{};
  GetClientRect(hwnd_, &client);

  // 테두리: 핀이 배경과 섞이지 않게 얇은 선 하나.
  HBRUSH border = CreateSolidBrush(RGB(59, 130, 246));
  FrameRect(dc, &client, border);
  DeleteObject(border);

  if (image_.IsValid()) {
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = static_cast<LONG>(image_.width);
    // 음수 높이 = 위에서 아래로 가는 행 순서. 캡처 버퍼가 그렇다.
    info.bmiHeader.biHeight = -static_cast<LONG>(image_.height);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;

    // 축소할 때 HALFTONE이 아니면 계단이 심하게 진다.
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, nullptr);
    StretchDIBits(dc, kBorder, kBorder, client.right - kBorder * 2,
                  client.bottom - kBorder * 2, 0, 0, static_cast<int>(image_.width),
                  static_cast<int>(image_.height), image_.pixels.data(), &info, DIB_RGB_COLORS,
                  SRCCOPY);
  }

  EndPaint(hwnd_, &ps);
}

void PinWindow::ApplyZoom(float zoom, bool keep_center) {
  if (!image_.IsValid()) {
    return;
  }
  const float next = (std::clamp)(zoom, kZoomMin, kZoomMax);
  if (std::fabs(next - zoom_) < 0.001f) {
    return;
  }

  RECT frame{};
  GetWindowRect(hwnd_, &frame);
  const int cx = (frame.left + frame.right) / 2;
  const int cy = (frame.top + frame.bottom) / 2;

  zoom_ = next;
  const int w = (std::max)(1, static_cast<int>(std::lround(image_.width * zoom_))) + kBorder * 2;
  const int h = (std::max)(1, static_cast<int>(std::lround(image_.height * zoom_))) + kBorder * 2;

  const int x = keep_center ? cx - w / 2 : frame.left;
  const int y = keep_center ? cy - h / 2 : frame.top;
  SetWindowPos(hwnd_, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
  RedrawWindow(hwnd_, nullptr, nullptr, RDW_INVALIDATE | RDW_UPDATENOW);
}

void PinWindow::ShowMenu() {
  HMENU menu = CreatePopupMenu();
  if (menu == nullptr) {
    return;
  }
  AppendMenuW(menu, MF_STRING, kPinCopy, L"복사\tCtrl+C");
  AppendMenuW(menu, MF_STRING, kPinSave, L"저장\tCtrl+S");
  AppendMenuW(menu, MF_STRING, kPinActualSize, L"실제 크기\t0");
  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  AppendMenuW(menu, MF_STRING, kPinClose, L"닫기\tEsc");

  POINT cursor{};
  GetCursorPos(&cursor);
  SetForegroundWindow(hwnd_);
  const int command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, cursor.x, cursor.y, 0,
                                     hwnd_, nullptr);
  DestroyMenu(menu);
  if (command > 0) {
    SendMessageW(hwnd_, WM_COMMAND, static_cast<WPARAM>(command), 0);
  }
}

// ---------------------------------------------------------------------------
// PinBoard
// ---------------------------------------------------------------------------

void PinBoard::Attach(HINSTANCE instance, PinWindow::ActionFn action) {
  instance_ = instance;
  action_ = std::move(action);
}

bool PinBoard::Pin(const CpuImage& image) {
  Prune();
  if (instance_ == nullptr || !image.IsValid()) {
    return false;
  }

  POINT cursor{};
  GetCursorPos(&cursor);
  cursor.x += 16 + cascade_ * 24;
  cursor.y += 16 + cascade_ * 24;
  cascade_ = (cascade_ + 1) % 6;

  auto pin = std::make_unique<PinWindow>();
  if (!pin->Create(instance_, image, cursor, action_)) {
    return false;
  }
  pins_.push_back(std::move(pin));
  return true;
}

void PinBoard::CloseAll() {
  for (auto& pin : pins_) {
    pin->Close();
  }
  pins_.clear();
  cascade_ = 0;
}

void PinBoard::Prune() {
  pins_.erase(std::remove_if(pins_.begin(), pins_.end(),
                             [](const std::unique_ptr<PinWindow>& pin) { return pin->Closed(); }),
              pins_.end());
  if (pins_.empty()) {
    cascade_ = 0;
  }
}

size_t PinBoard::ImageBytes() const {
  size_t total = 0;
  for (const auto& pin : pins_) {
    total += pin->ImageBytes();
  }
  return total;
}

}  // namespace qc
