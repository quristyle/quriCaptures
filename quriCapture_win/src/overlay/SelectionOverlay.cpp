#include "overlay/SelectionOverlay.h"

#include <d2d1helper.h>
#include <shellscalingapi.h>

#include <algorithm>
#include <format>

#include "app/Settings.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"

namespace qc {
namespace {

constexpr wchar_t kWindowClass[] = L"quriCaptureOverlay";

// windowsx.h의 GET_X_LPARAM과 같은 일을 한다 (음수 좌표 보존).
inline int MouseX(LPARAM lparam) {
  return static_cast<int>(static_cast<short>(LOWORD(lparam)));
}
inline int MouseY(LPARAM lparam) {
  return static_cast<int>(static_cast<short>(HIWORD(lparam)));
}

// 선택 영역 밖을 덮는 어둡기. 너무 어두우면 영역을 고르기 어렵다.
constexpr float kDimAlpha = 0.42f;

const D2D1_COLOR_F kAccent = D2D1::ColorF(0.231f, 0.510f, 0.965f, 1.0f);  // #3B82F6
const D2D1_COLOR_F kPanel = D2D1::ColorF(0.07f, 0.07f, 0.08f, 0.88f);
const D2D1_COLOR_F kText = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f);
const D2D1_COLOR_F kTextDim = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.62f);

// 돋보기: 커서 주변 몇 픽셀을 몇 배로 볼 것인가
constexpr int kMagnifierSourcePixels = 29;  // 홀수여야 중앙 픽셀이 생긴다
constexpr float kMagnifierZoom = 7.0f;

D2D1_RECT_F ToD2D(const Rect& rect, const Rect& origin) {
  return D2D1::RectF(static_cast<float>(rect.left - origin.left),
                     static_cast<float>(rect.top - origin.top),
                     static_cast<float>(rect.right - origin.left),
                     static_cast<float>(rect.bottom - origin.top));
}

Rect Normalize(POINT a, POINT b) {
  return Rect{(std::min)(a.x, b.x), (std::min)(a.y, b.y), (std::max)(a.x, b.x),
              (std::max)(a.y, b.y)};
}

}  // namespace

SelectionOverlay::~SelectionOverlay() { Shutdown(); }

bool SelectionOverlay::Initialize(D3DContext& d3d) {
  d3d_ = &d3d;
  cross_cursor_ = LoadCursorW(nullptr, IDC_CROSS);

  if (!CreateOverlayWindow()) {
    return false;
  }
  desktop_ = VirtualDesktopRect();

  // 스왑체인은 여기서 만들지 않는다.
  // 가상 데스크톱 크기의 백버퍼 2장은 5760x1200 기준 약 55MB이고,
  // 내장 GPU에서는 이게 시스템 메모리다. 상주 메모리 예산(20MB)을 지키려면
  // 실제로 캡처할 때 만들어야 한다. (첫 캡처만 수십 ms 더 든다)
  return true;
}

bool SelectionOverlay::EnsureRenderer() {
  if (d3d_ == nullptr || hwnd_ == nullptr) {
    return false;
  }
  const uint32_t width = static_cast<uint32_t>(desktop_.Width());
  const uint32_t height = static_cast<uint32_t>(desktop_.Height());
  if (width == 0 || height == 0) {
    return false;
  }

  if (renderer_.IsReady()) {
    return renderer_.Resize(width, height);
  }
  if (!renderer_.Initialize(*d3d_, hwnd_, width, height, L"오버레이 렌더러")) {
    QC_ERROR(L"오버레이 렌더러 초기화 실패");
    return false;
  }
  return true;
}

bool SelectionOverlay::CreateOverlayWindow() {
  static bool registered = false;
  HINSTANCE instance = GetModuleHandleW(nullptr);

  if (!registered) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = &SelectionOverlay::StaticWndProc;
    wc.hInstance = instance;
    wc.hCursor = nullptr;  // WM_SETCURSOR에서 직접 지정한다
    wc.hbrBackground = nullptr;
    wc.lpszClassName = kWindowClass;
    if (RegisterClassExW(&wc) == 0) {
      QC_ERROR(L"오버레이 창 클래스 등록 실패 (오류 {})", GetLastError());
      return false;
    }
    registered = true;
  }

  const Rect desktop = VirtualDesktopRect();
  hwnd_ = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, kWindowClass, L"quriCapture",
                          WS_POPUP, desktop.left, desktop.top, desktop.Width(),
                          desktop.Height(), nullptr, nullptr, instance, this);
  if (hwnd_ == nullptr) {
    QC_ERROR(L"오버레이 창 생성 실패 (오류 {})", GetLastError());
    return false;
  }
  return true;
}

bool SelectionOverlay::RebuildForDisplayChange() {
  if (active_ || hwnd_ == nullptr) {
    return false;
  }
  desktop_ = VirtualDesktopRect();
  SetWindowPos(hwnd_, nullptr, desktop_.left, desktop_.top, desktop_.Width(), desktop_.Height(),
               SWP_NOZORDER | SWP_NOACTIVATE);
  if (!renderer_.IsReady()) {
    return true;  // 아직 만들기 전이면 다음 캡처에서 새 크기로 생성된다
  }
  return renderer_.Resize(static_cast<uint32_t>(desktop_.Width()),
                          static_cast<uint32_t>(desktop_.Height()));
}

void SelectionOverlay::ReleaseRenderer() {
  if (active_) {
    return;  // 쓰는 중에 치우면 안 된다
  }
  if (!renderer_.IsReady()) {
    return;
  }
  renderer_.Shutdown();
  QC_INFO(L"오버레이 렌더러 반납 — 스왑체인 메모리 회수");
}

void SelectionOverlay::Shutdown() {
  renderer_.Shutdown();
  if (hwnd_ != nullptr) {
    DestroyWindow(hwnd_);
    hwnd_ = nullptr;
  }
}

LRESULT CALLBACK SelectionOverlay::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                                 LPARAM lparam) {
  SelectionOverlay* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<SelectionOverlay*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<SelectionOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }

  if (self != nullptr) {
    return self->HandleMessage(message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT SelectionOverlay::HandleMessage(UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_SETCURSOR:
      SetCursor(cross_cursor_);
      return TRUE;

    case WM_SETFOCUS:
      had_focus_ = true;
      return 0;

    case WM_KILLFOCUS: {
      // 사용자가 Alt+Tab 등으로 빠져나가면 오버레이가 남지 않도록 취소한다.
      // 누가 가져갔는지 적어 둔다 — 안 그러면 "왜 취소됐는지" 알 길이 없다.
      wchar_t taker[64] = L"(없음)";
      if (wparam != 0) {
        GetClassNameW(reinterpret_cast<HWND>(wparam), taker, 64);
      }
      QC_INFO(L"오버레이 포커스 상실 — 가져간 창 [{}], 끄는 중 {}, 포커스 받았었음 {}", taker,
              active_, had_focus_);
      if (active_ && had_focus_) {
        Finish(false, L"포커스 상실");
      }
      return 0;
    }

    case WM_CAPTURECHANGED:
      // 끄는 도중 캡처를 빼앗기면 WM_LBUTTONUP이 영영 오지 않는다.
      if (dragging_) {
        QC_WARN(L"오버레이 마우스 캡처를 끄는 중에 빼앗겼습니다");
      }
      return 0;

    case WM_LBUTTONDOWN: {
      cursor_ = POINT{MouseX(lparam) + desktop_.left, MouseY(lparam) + desktop_.top};
      anchor_ = cursor_;
      dragging_ = true;
      has_selection_ = true;
      SetCapture(hwnd_);
      Render();
      return 0;
    }

    case WM_MOUSEMOVE: {
      cursor_ = POINT{MouseX(lparam) + desktop_.left, MouseY(lparam) + desktop_.top};
      UpdateCursorSample();
      Render();
      return 0;
    }

    case WM_LBUTTONUP: {
      if (!dragging_) {
        return 0;
      }
      cursor_ = POINT{MouseX(lparam) + desktop_.left, MouseY(lparam) + desktop_.top};
      dragging_ = false;
      ReleaseCapture();

      const Rect selection = CurrentSelection();
      if (selection.Width() >= 3 && selection.Height() >= 3) {
        Finish(true, L"드래그 확정");
        return 0;
      }

      // 끌지 않고 그냥 눌렀다 = 커서 아래 창을 고른 것.
      // HoveredWindow()는 "아직 아무것도 고르지 않은 상태"에서만 답한다.
      // WM_LBUTTONDOWN이 has_selection_을 켜 두었으므로 먼저 되돌려야 한다.
      has_selection_ = false;
      if (const WindowInfo* hovered = HoveredWindow()) {
        // anchor_/cursor_는 "포함되는 픽셀"이고 Rect::right/bottom은 그 바깥이다.
        // 그대로 넣으면 CurrentSelection()이 한 픽셀 더 넓혀 창보다 크게 잡힌다.
        anchor_ = POINT{hovered->rect.left, hovered->rect.top};
        cursor_ = POINT{hovered->rect.right - 1, hovered->rect.bottom - 1};
        has_selection_ = true;
        Finish(true, L"창 선택");
      } else {
        // 빈 곳을 그냥 클릭한 것 — 취소가 아니라 다시 고를 수 있게 둔다.
        Render();
      }
      return 0;
    }

    case WM_RBUTTONDOWN:
      if (has_selection_) {
        // 선택만 취소하고 오버레이는 유지한다.
        dragging_ = false;
        has_selection_ = false;
        ReleaseCapture();
        Render();
      } else {
        Finish(false, L"우클릭 취소");
      }
      return 0;

    case WM_KEYDOWN: {
      switch (wparam) {
        case VK_ESCAPE:
          Finish(false, L"Esc");
          return 0;
        case VK_RETURN: {
          const Rect selection = CurrentSelection();
          if (has_selection_ && selection.Width() >= 3 && selection.Height() >= 3) {
            Finish(true, L"Enter 확정");
          }
          return 0;
        }
        case VK_LEFT:
        case VK_RIGHT:
        case VK_UP:
        case VK_DOWN: {
          const int step = (GetKeyState(VK_SHIFT) & 0x8000) ? 10 : 1;
          POINT moved = cursor_;
          if (wparam == VK_LEFT) moved.x -= step;
          if (wparam == VK_RIGHT) moved.x += step;
          if (wparam == VK_UP) moved.y -= step;
          if (wparam == VK_DOWN) moved.y += step;
          moved.x = (std::clamp)(static_cast<int32_t>(moved.x), desktop_.left,
                                 desktop_.right - 1);
          moved.y = (std::clamp)(static_cast<int32_t>(moved.y), desktop_.top,
                                 desktop_.bottom - 1);
          SetCursorPos(moved.x, moved.y);  // WM_MOUSEMOVE가 뒤따라 온다
          return 0;
        }
        default:
          break;
      }
      return 0;
    }

    case WM_PAINT: {
      PAINTSTRUCT ps{};
      BeginPaint(hwnd_, &ps);
      Render();
      EndPaint(hwnd_, &ps);
      return 0;
    }

    case WM_ERASEBKGND:
      return 1;  // 전체를 직접 그리므로 배경 지우기는 불필요

    case WM_DESTROY:
      hwnd_ = nullptr;
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd_, message, wparam, lparam);
}

Rect SelectionOverlay::CurrentSelection() const {
  if (!has_selection_) {
    return Rect{};
  }
  Rect selection = Normalize(anchor_, cursor_);
  // 커서 픽셀도 포함되도록 한 픽셀 넓힌다.
  selection.right += 1;
  selection.bottom += 1;
  return selection.Intersect(desktop_);
}

Rect SelectionOverlay::MonitorRectUnderCursor() const {
  const POINT point{cursor_.x, cursor_.y};
  HMONITOR monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
  MONITORINFO info{};
  info.cbSize = sizeof(info);
  if (monitor != nullptr && GetMonitorInfoW(monitor, &info)) {
    return Rect::FromRECT(info.rcMonitor);
  }
  return desktop_;
}

float SelectionOverlay::UiScale() const {
  const POINT point{cursor_.x, cursor_.y};
  HMONITOR monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
  UINT dpi_x = 96;
  UINT dpi_y = 96;
  if (monitor != nullptr && SUCCEEDED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &dpi_x, &dpi_y))) {
    return static_cast<float>(dpi_x) / 96.0f;
  }
  return 1.0f;
}

void SelectionOverlay::UpdateCursorSample() {
  sample_valid_ = false;
  if (service_ == nullptr || frozen_ == nullptr) {
    return;
  }
  // 1픽셀만 내린다. 전체 리드백은 수십 MB라 여기서 절대 하지 않는다.
  CpuImage pixel;
  const Rect one{cursor_.x, cursor_.y, cursor_.x + 1, cursor_.y + 1};
  if (service_->ExtractRegion(*frozen_, one, pixel) && pixel.IsValid() &&
      pixel.pixels.size() >= 4) {
    sample_rgb_[0] = pixel.pixels[2];  // R
    sample_rgb_[1] = pixel.pixels[1];  // G
    sample_rgb_[2] = pixel.pixels[0];  // B
    sample_valid_ = true;
  }
}

void SelectionOverlay::Finish(bool confirmed, const wchar_t* why) {
  // 한 번 정해진 결과는 누구도 덮어쓰지 못한다.
  //
  // 이게 없으면 이런 일이 벌어진다. 드래그가 끝나 Finish(true)로 영역이
  // 정해지고 모달 루프가 빠져나간다. 그 다음 줄의 ShowWindow(SW_HIDE)가
  // 포커스를 쥔 창을 숨기므로 Windows가 WM_KILLFOCUS를 보내고, 그 핸들러가
  // Finish(false)를 불러 방금 정한 영역을 0×0 취소로 바꿔 버린다.
  // 사용자에게는 "드래그했는데 아무 일도 안 일어난다"로만 보인다.
  if (done_) {
    return;
  }
  QC_INFO(L"오버레이 종료 — {} ({})", confirmed ? L"확정" : L"취소", why);
  if (dragging_) {
    dragging_ = false;
    ReleaseCapture();
  }
  result_.confirmed = confirmed;
  result_.region = confirmed ? CurrentSelection() : Rect{};
  done_ = true;
}

// ---------------------------------------------------------------------------
// 그리기
// ---------------------------------------------------------------------------

void SelectionOverlay::DrawInfoBox(const std::wstring& text, float x, float y, float scale,
                                   bool align_right, bool align_bottom) {
  auto* ctx = renderer_.Context();
  auto* format = renderer_.TextFormat(12.0f * scale, false);
  if (format == nullptr) {
    return;
  }

  ComPtr<IDWriteTextLayout> layout;
  if (FAILED(renderer_.DWriteFactory()->CreateTextLayout(
          text.c_str(), static_cast<UINT32>(text.size()), format, 4000.0f, 200.0f,
          layout.GetAddressOf()))) {
    return;
  }
  DWRITE_TEXT_METRICS metrics{};
  layout->GetMetrics(&metrics);

  const float pad_x = 8.0f * scale;
  const float pad_y = 5.0f * scale;
  const float box_w = metrics.width + pad_x * 2.0f;
  const float box_h = metrics.height + pad_y * 2.0f;

  const float left = align_right ? x - box_w : x;
  const float top = align_bottom ? y - box_h : y;

  const D2D1_ROUNDED_RECT box =
      D2D1::RoundedRect(D2D1::RectF(left, top, left + box_w, top + box_h), 4.0f * scale,
                        4.0f * scale);
  ctx->FillRoundedRectangle(box, renderer_.Brush(kPanel));
  ctx->DrawTextLayout(D2D1::Point2F(left + pad_x, top + pad_y), layout.Get(),
                      renderer_.Brush(kText), D2D1_DRAW_TEXT_OPTIONS_NONE);
}

void SelectionOverlay::DrawSelection(const Rect& selection, float scale) {
  auto* ctx = renderer_.Context();
  auto* background = renderer_.Background();

  const D2D1_RECT_F local = ToD2D(selection, desktop_);

  // 선택 영역만 디밍을 걷어내고 원본 밝기로 되살린다.
  ctx->DrawBitmap(background, local, 1.0f, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, &local);

  const float stroke = (std::max)(1.0f, 1.5f * scale);
  const D2D1_RECT_F border = D2D1::RectF(local.left - stroke * 0.5f, local.top - stroke * 0.5f,
                                         local.right + stroke * 0.5f, local.bottom + stroke * 0.5f);
  ctx->DrawRectangle(border, renderer_.Brush(kAccent), stroke);

  // 모서리 핸들 (M3에서 크기 조절 손잡이로 쓴다)
  const float handle = 3.0f * scale;
  const float xs[3] = {local.left, (local.left + local.right) * 0.5f, local.right};
  const float ys[3] = {local.top, (local.top + local.bottom) * 0.5f, local.bottom};
  for (int ix = 0; ix < 3; ++ix) {
    for (int iy = 0; iy < 3; ++iy) {
      if (ix == 1 && iy == 1) {
        continue;
      }
      const D2D1_ELLIPSE dot = D2D1::Ellipse(D2D1::Point2F(xs[ix], ys[iy]), handle, handle);
      ctx->FillEllipse(dot, renderer_.Brush(D2D1::ColorF(D2D1::ColorF::White)));
      ctx->DrawEllipse(dot, renderer_.Brush(kAccent), (std::max)(1.0f, scale));
    }
  }

  // 크기 라벨: 선택 영역 위에, 자리가 없으면 아래에
  const std::wstring size_text =
      std::format(L"{} × {}", selection.Width(), selection.Height());
  const float label_gap = 8.0f * scale;
  const bool above = local.top - label_gap - 26.0f * scale > 0.0f;
  DrawInfoBox(size_text, local.left, above ? local.top - label_gap : local.bottom + label_gap,
              scale, false, above);
}

void SelectionOverlay::DrawMagnifier(float scale) {
  auto* ctx = renderer_.Context();
  auto* background = renderer_.Background();
  if (background == nullptr) {
    return;
  }

  const float zoom = kMagnifierZoom;
  const int half = kMagnifierSourcePixels / 2;
  const float view = kMagnifierSourcePixels * zoom;  // 확대 영역 한 변

  // 원본 좌표 (오버레이 로컬)
  const float src_x = static_cast<float>(cursor_.x - desktop_.left - half);
  const float src_y = static_cast<float>(cursor_.y - desktop_.top - half);
  const D2D1_RECT_F source =
      D2D1::RectF(src_x, src_y, src_x + kMagnifierSourcePixels, src_y + kMagnifierSourcePixels);

  // 배치: 커서 오른쪽 아래가 기본, 모니터 가장자리에서는 반대쪽으로 넘긴다.
  const Rect monitor = MonitorRectUnderCursor();
  const float info_h = 42.0f * scale;
  const float panel_w = view;
  const float panel_h = view + info_h;
  const float gap = 22.0f * scale;

  float x = static_cast<float>(cursor_.x - desktop_.left) + gap;
  float y = static_cast<float>(cursor_.y - desktop_.top) + gap;
  if (cursor_.x + gap + panel_w > monitor.right) {
    x = static_cast<float>(cursor_.x - desktop_.left) - gap - panel_w;
  }
  if (cursor_.y + gap + panel_h > monitor.bottom) {
    y = static_cast<float>(cursor_.y - desktop_.top) - gap - panel_h;
  }

  const D2D1_RECT_F panel = D2D1::RectF(x, y, x + panel_w, y + panel_h);
  const D2D1_ROUNDED_RECT panel_round =
      D2D1::RoundedRect(panel, 6.0f * scale, 6.0f * scale);
  ctx->FillRoundedRectangle(panel_round, renderer_.Brush(kPanel));

  // 확대 이미지
  const D2D1_RECT_F view_rect = D2D1::RectF(x, y, x + view, y + view);
  ctx->PushAxisAlignedClip(view_rect, D2D1_ANTIALIAS_MODE_ALIASED);
  ctx->DrawBitmap(background, view_rect, 1.0f, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                  &source);

  // 픽셀 격자
  auto* grid = renderer_.Brush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.12f));
  for (int i = 1; i < kMagnifierSourcePixels; ++i) {
    const float offset = i * zoom;
    ctx->DrawLine(D2D1::Point2F(x + offset, y), D2D1::Point2F(x + offset, y + view), grid, 1.0f);
    ctx->DrawLine(D2D1::Point2F(x, y + offset), D2D1::Point2F(x + view, y + offset), grid, 1.0f);
  }

  // 중앙 픽셀 강조 — 이 한 칸이 커서가 가리키는 바로 그 픽셀이다
  const float center = half * zoom;
  const D2D1_RECT_F center_cell =
      D2D1::RectF(x + center, y + center, x + center + zoom, y + center + zoom);
  ctx->DrawRectangle(center_cell, renderer_.Brush(D2D1::ColorF(D2D1::ColorF::White)),
                     2.0f);
  ctx->DrawRectangle(D2D1::RectF(center_cell.left - 1.0f, center_cell.top - 1.0f,
                                 center_cell.right + 1.0f, center_cell.bottom + 1.0f),
                     renderer_.Brush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.65f)), 1.0f);
  ctx->PopAxisAlignedClip();

  ctx->DrawRoundedRectangle(panel_round, renderer_.Brush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f)),
                            1.0f);

  // 정보: 좌표 / 크기 / 색상
  // (변수명에 small을 쓰면 안 된다 — rpcndr.h가 `#define small char` 로 잡아먹는다)
  auto* info_format = renderer_.TextFormat(11.5f * scale, false);
  if (info_format == nullptr) {
    return;
  }
  const float text_x = x + 9.0f * scale;
  float text_y = y + view + 5.0f * scale;

  const std::wstring line1 =
      has_selection_
          ? std::format(L"{} × {}", CurrentSelection().Width(), CurrentSelection().Height())
          : std::format(L"{}, {}", cursor_.x, cursor_.y);
  ctx->DrawTextW(line1.c_str(), static_cast<UINT32>(line1.size()), info_format,
                 D2D1::RectF(text_x, text_y, x + panel_w, text_y + 20.0f * scale),
                 renderer_.Brush(kText));

  text_y += 17.0f * scale;
  if (sample_valid_) {
    const float swatch = 9.0f * scale;
    const D2D1_RECT_F swatch_rect =
        D2D1::RectF(text_x, text_y + 2.0f * scale, text_x + swatch, text_y + 2.0f * scale + swatch);
    ctx->FillRectangle(swatch_rect,
                       renderer_.Brush(D2D1::ColorF(sample_rgb_[0] / 255.0f,
                                                    sample_rgb_[1] / 255.0f,
                                                    sample_rgb_[2] / 255.0f, 1.0f)));
    ctx->DrawRectangle(swatch_rect, renderer_.Brush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.35f)), 1.0f);

    const std::wstring hex = std::format(L"#{:02X}{:02X}{:02X}", sample_rgb_[0], sample_rgb_[1],
                                         sample_rgb_[2]);
    ctx->DrawTextW(hex.c_str(), static_cast<UINT32>(hex.size()), info_format,
                   D2D1::RectF(text_x + swatch + 6.0f * scale, text_y, x + panel_w,
                               text_y + 20.0f * scale),
                   renderer_.Brush(kTextDim));
  }
}

const WindowInfo* SelectionOverlay::HoveredWindow() const {
  if (!window_pick_ || dragging_ || has_selection_ || windows_.IsEmpty()) {
    return nullptr;
  }
  return windows_.WindowAt(cursor_);
}

void SelectionOverlay::DrawWindowHighlight(float scale) {
  const WindowInfo* window = HoveredWindow();
  if (window == nullptr) {
    return;
  }
  auto* ctx = renderer_.Context();

  // 창 영역만 원래 밝기로 되돌린다 — 선택 사각형과 같은 방식이다.
  const Rect r = window->rect.Intersect(desktop_);
  if (r.IsEmpty()) {
    return;
  }
  const D2D1_RECT_F box =
      D2D1::RectF(static_cast<float>(r.left - desktop_.left),
                  static_cast<float>(r.top - desktop_.top),
                  static_cast<float>(r.right - desktop_.left),
                  static_cast<float>(r.bottom - desktop_.top));

  ctx->DrawBitmap(renderer_.Background(), box, 1.0f, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                  &box);
  // 드래그 선택보다 약하게 — "아직 고른 게 아니라 후보"임이 보여야 한다.
  ctx->FillRectangle(box, renderer_.Brush(D2D1::ColorF(0.231f, 0.510f, 0.965f, 0.16f)));
  ctx->DrawRectangle(box, renderer_.Brush(kAccent), 2.0f * scale);

  // 창 제목과 크기를 알려 준다. 겹친 창 중 무엇을 집었는지 알아야 한다.
  std::wstring label = window->title.empty() ? window->class_name : window->title;
  if (label.size() > 60) {
    label = label.substr(0, 57) + L"...";
  }
  const std::wstring text =
      std::format(L"{}    {} × {}", label, window->rect.Width(), window->rect.Height());
  DrawInfoBox(text, box.left, box.top - 8.0f * scale, scale, false, true);
}

void SelectionOverlay::DrawHint(float scale) {
  auto* ctx = renderer_.Context();
  auto* format = renderer_.TextFormat(14.0f * scale, false);
  if (format == nullptr) {
    return;
  }

  const std::wstring hint =
      L"드래그해서 영역 선택    ·    창 위에서 클릭하면 그 창    ·    Enter 확정    ·    ESC 취소";

  ComPtr<IDWriteTextLayout> layout;
  if (FAILED(renderer_.DWriteFactory()->CreateTextLayout(
          hint.c_str(), static_cast<UINT32>(hint.size()), format, 4000.0f, 200.0f,
          layout.GetAddressOf()))) {
    return;
  }
  DWRITE_TEXT_METRICS metrics{};
  layout->GetMetrics(&metrics);

  const Rect monitor = MonitorRectUnderCursor();
  const float pad_x = 18.0f * scale;
  const float pad_y = 11.0f * scale;
  const float box_w = metrics.width + pad_x * 2.0f;
  const float box_h = metrics.height + pad_y * 2.0f;

  const float cx = static_cast<float>(monitor.left + monitor.Width() / 2 - desktop_.left);
  const float top = static_cast<float>(monitor.top - desktop_.top) + 56.0f * scale;
  const float left = cx - box_w * 0.5f;

  const D2D1_ROUNDED_RECT box = D2D1::RoundedRect(
      D2D1::RectF(left, top, left + box_w, top + box_h), box_h * 0.5f, box_h * 0.5f);
  ctx->FillRoundedRectangle(box, renderer_.Brush(kPanel));
  ctx->DrawRoundedRectangle(box, renderer_.Brush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)), 1.0f);
  ctx->DrawTextLayout(D2D1::Point2F(left + pad_x, top + pad_y), layout.Get(),
                      renderer_.Brush(kText), D2D1_DRAW_TEXT_OPTIONS_NONE);
}

void SelectionOverlay::Render() {
  if (!renderer_.IsReady() || renderer_.Background() == nullptr) {
    return;
  }

  auto* ctx = renderer_.Context();
  const float width = static_cast<float>(desktop_.Width());
  const float height = static_cast<float>(desktop_.Height());
  const float scale = UiScale();

  renderer_.Begin();
  ctx->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));

  const D2D1_RECT_F full = D2D1::RectF(0.0f, 0.0f, width, height);
  ctx->DrawBitmap(renderer_.Background(), full, 1.0f,
                  D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, &full);
  ctx->FillRectangle(full, renderer_.Brush(D2D1::ColorF(0.0f, 0.0f, 0.0f, kDimAlpha)));

  const Rect selection = CurrentSelection();
  if (has_selection_ && !selection.IsEmpty()) {
    DrawSelection(selection, scale);
  } else if (HoveredWindow() != nullptr) {
    DrawWindowHighlight(scale);
  } else {
    DrawHint(scale);
  }

  if (settings_ != nullptr && settings_->show_magnifier) {
    DrawMagnifier(scale);
  }

  renderer_.End();
}

// ---------------------------------------------------------------------------

SelectionOverlay::Result SelectionOverlay::Run(CaptureService& service,
                                               const CaptureResult& frozen,
                                               const Settings& settings) {
  if (active_ || hwnd_ == nullptr || !frozen.IsValid()) {
    return Result{};
  }

  service_ = &service;
  frozen_ = &frozen;
  settings_ = &settings;
  desktop_ = frozen.frame.desktop_rect;

  if (!EnsureRenderer()) {
    return Result{};
  }
  if (!renderer_.SetBackground(frozen.frame.texture.Get())) {
    return Result{};
  }

  dragging_ = false;
  has_selection_ = false;
  done_ = false;
  had_focus_ = false;
  active_ = true;
  result_ = Result{};

  // 창 목록은 오버레이가 뜨는 지금 한 번만 만든다. 마우스가 움직일 때마다
  // 다시 돌리면 프레임 예산(4ms)을 넘기고, 어차피 그동안 배치는 안 변한다.
  windows_.Refresh(GetCurrentProcessId());

  GetCursorPos(&cursor_);
  anchor_ = cursor_;

  SetWindowPos(hwnd_, HWND_TOPMOST, desktop_.left, desktop_.top, desktop_.Width(),
               desktop_.Height(), SWP_SHOWWINDOW);

  // 단축키로 호출된 프로세스는 포그라운드 권한을 갖지만, 실패할 때를 대비해
  // 입력 스레드를 붙여 두 번째 시도를 한다.
  if (!SetForegroundWindow(hwnd_)) {
    const DWORD foreground_thread =
        GetWindowThreadProcessId(GetForegroundWindow(), nullptr);
    const DWORD this_thread = GetCurrentThreadId();
    if (AttachThreadInput(this_thread, foreground_thread, TRUE)) {
      SetForegroundWindow(hwnd_);
      AttachThreadInput(this_thread, foreground_thread, FALSE);
    }
  }
  SetFocus(hwnd_);
  SetCursor(cross_cursor_);

  // 포그라운드를 못 잡으면 클릭은 들어와도 포커스가 금방 돌아가 버린다.
  // 그 경우 WM_KILLFOCUS가 선택을 취소해 "캡처했는데 아무 일도 없는" 꼴이 된다.
  {
    const HWND foreground = GetForegroundWindow();
    wchar_t owner[64] = L"(없음)";
    if (foreground != nullptr) {
      GetClassNameW(foreground, owner, 64);
    }
    QC_INFO(L"오버레이 떴음 — 포그라운드 확보 {}, 현재 포그라운드 [{}]", foreground == hwnd_,
            owner);
  }

  UpdateCursorSample();
  Render();

  // 전용 모달 루프. 오버레이가 떠 있는 동안 단축키는 App 쪽에서 막는다.
  MSG message{};
  while (!done_) {
    const BOOL got = GetMessageW(&message, nullptr, 0, 0);
    if (got == 0) {
      PostQuitMessage(static_cast<int>(message.wParam));  // 바깥 루프도 끝나야 한다
      break;
    }
    if (got == -1) {
      break;
    }
    TranslateMessage(&message);
    DispatchMessageW(&message);
  }

  // 숨기기 전에 내려 둔다. 포커스를 쥔 창을 숨기면 WM_KILLFOCUS가 곧바로
  // 날아오는데, 그건 사용자가 빠져나간 게 아니라 우리가 치우는 중이다.
  active_ = false;
  ShowWindow(hwnd_, SW_HIDE);
  renderer_.ClearBackground();
  service_ = nullptr;
  frozen_ = nullptr;
  settings_ = nullptr;

  return result_;
}

}  // namespace qc
