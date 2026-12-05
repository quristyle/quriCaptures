#include "editor/ColorPicker.h"

#include <windowsx.h>

#include <algorithm>
#include <cwctype>
#include <cmath>
#include <cstdio>
#include <string>

#include "capture/CaptureTypes.h"
#include "common/Color.h"
#include "capture/D3DContext.h"
#include "common/Logger.h"

namespace qc {

namespace {

constexpr wchar_t kWindowClass[] = L"quriCaptureColorPicker";

// 치수(논리 픽셀). DPI 배율을 곱해 쓴다.
constexpr float kPad = 14.0f;
constexpr float kSvW = 240.0f;
constexpr float kSvH = 150.0f;
constexpr float kStripH = 16.0f;
constexpr float kRowH = 30.0f;
constexpr float kSwatch = 18.0f;
constexpr float kGap = 8.0f;

const D2D1_COLOR_F kBack{0.153f, 0.161f, 0.180f, 1.0f};
const D2D1_COLOR_F kEdge{0.314f, 0.333f, 0.361f, 1.0f};
const D2D1_COLOR_F kText{0.878f, 0.886f, 0.918f, 1.0f};
const D2D1_COLOR_F kTextDim{0.451f, 0.459f, 0.490f, 1.0f};
const D2D1_COLOR_F kAccent{0.231f, 0.510f, 0.965f, 1.0f};
const D2D1_COLOR_F kFieldBack{0.086f, 0.090f, 0.098f, 1.0f};
const D2D1_COLOR_F kWhite{1.0f, 1.0f, 1.0f, 1.0f};
const D2D1_COLOR_F kBlack{0.0f, 0.0f, 0.0f, 1.0f};

float Clamp01(float v) { return (std::max)(0.0f, (std::min)(1.0f, v)); }

uint8_t ToByte(float v) {
  return static_cast<uint8_t>((std::max)(0.0f, (std::min)(255.0f, v * 255.0f + 0.5f)));
}

}  // namespace

// ---------------------------------------------------------------------------
// 창
// ---------------------------------------------------------------------------

bool ColorPicker::Show(D3DContext& d3d, HINSTANCE instance, HWND owner,
                       const D2D1_COLOR_F& initial, const std::vector<D2D1_COLOR_F>& recent,
                       POINT anchor, D2D1_COLOR_F& out) {
  ColorPicker picker;
  picker.recent_ = recent;
  picker.SetColor(initial);

  if (!picker.Create(d3d, instance, owner, anchor)) {
    QC_WARN(L"색 선택기를 띄우지 못했습니다");
    return false;
  }

  // 모달. 편집 창은 잠깐 멈춘다 — 색을 고르는 일은 길어야 몇 초다.
  EnableWindow(owner, FALSE);
  MSG msg{};
  while (!picker.done_ && GetMessageW(&msg, nullptr, 0, 0)) {
    TranslateMessage(&msg);
    DispatchMessageW(&msg);
  }
  EnableWindow(owner, TRUE);
  SetForegroundWindow(owner);

  const bool accepted = picker.accepted_;
  if (accepted) {
    out = picker.Color();
  }
  picker.Destroy();
  return accepted;
}

bool ColorPicker::Create(D3DContext& d3d, HINSTANCE instance, HWND owner, POINT anchor) {
  static bool registered = false;
  if (!registered) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = &ColorPicker::StaticWndProc;
    wc.hInstance = instance;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.lpszClassName = kWindowClass;
    if (RegisterClassExW(&wc) == 0) {
      return false;
    }
    registered = true;
  }

  const UINT dpi = owner != nullptr ? GetDpiForWindow(owner) : 96;
  scale_ = static_cast<float>(dpi) / 96.0f;

  const int width = static_cast<int>((kSvW + kPad * 2.0f) * scale_);
  const float rows = recent_.empty() ? 0.0f : kSwatch + 20.0f;
  const int height = static_cast<int>(
      (kPad * 2.0f + kSvH + kGap + kStripH + kGap + kStripH + 10.0f + kRowH + 10.0f + rows +
       kRowH) * scale_);

  // 화면 밖으로 나가지 않게 당긴다.
  RECT work{};
  SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
  int x = anchor.x;
  int y = anchor.y;
  if (x + width > work.right) x = (std::max)(static_cast<long>(work.left), work.right - width - 8);
  if (y + height > work.bottom) y = (std::max)(static_cast<long>(work.top), work.bottom - height - 8);

  hwnd_ = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, kWindowClass, L"색 고르기",
                          WS_POPUP | WS_BORDER, x, y, width, height, owner, nullptr, instance,
                          this);
  if (hwnd_ == nullptr) {
    return false;
  }
  if (!renderer_.Initialize(d3d, hwnd_, static_cast<uint32_t>(width),
                            static_cast<uint32_t>(height), L"색 선택기")) {
    DestroyWindow(hwnd_);
    hwnd_ = nullptr;
    return false;
  }

  ShowWindow(hwnd_, SW_SHOW);
  SetForegroundWindow(hwnd_);
  SetFocus(hwnd_);
  Render();
  return true;
}

void ColorPicker::Destroy() {
  sv_bitmap_.Reset();
  hue_bitmap_.Reset();
  alpha_bitmap_.Reset();
  renderer_.Shutdown();
  if (hwnd_ != nullptr) {
    DestroyWindow(hwnd_);
    hwnd_ = nullptr;
  }
}

// 끝낸다. `PostQuitMessage`를 쓰지 않는 것이 중요하다 — WM_QUIT는 이 스레드의
// 메시지 큐에 남아 호스트(편집 창)의 메시지 루프까지 끝낼 수 있다. 깃발을
// 세우고 빈 메시지로 루프를 한 번 깨우기만 한다.
void ColorPicker::Finish(bool accepted) {
  accepted_ = accepted;
  done_ = true;
  if (hwnd_ != nullptr) {
    PostMessageW(hwnd_, WM_NULL, 0, 0);
  }
}

void ColorPicker::Invalidate() {
  if (hwnd_ != nullptr) {
    InvalidateRect(hwnd_, nullptr, FALSE);
  }
}

D2D1_COLOR_F ColorPicker::Color() const { return HsvToRgb(hue_, sat_, val_, alpha_); }

void ColorPicker::SetColor(const D2D1_COLOR_F& color) {
  RgbToHsv(color, hue_, sat_, val_);
  alpha_ = Clamp01(color.a);
  alpha_bitmap_dirty_ = true;
}

LRESULT CALLBACK ColorPicker::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                            LPARAM lparam) {
  ColorPicker* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<ColorPicker*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<ColorPicker*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->WndProc(message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT ColorPicker::WndProc(UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_PAINT: {
      PAINTSTRUCT ps{};
      BeginPaint(hwnd_, &ps);
      Render();
      EndPaint(hwnd_, &ps);
      return 0;
    }

    case WM_ERASEBKGND:
      return 1;  // D2D가 전부 그린다

    case WM_LBUTTONDOWN: {
      const POINT p{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      int recent_index = -1;
      const Hit hit = HitTest(p, recent_index);
      dragging_ = hit;
      SetCapture(hwnd_);
      OnPress(hit, p, recent_index);
      Invalidate();
      return 0;
    }

    case WM_MOUSEMOVE: {
      const POINT p{GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)};
      if (dragging_ != Hit::None) {
        OnDrag(p);
        Invalidate();
        return 0;
      }
      int recent_index = -1;
      const Hit hit = HitTest(p, recent_index);
      if (hit != hover_ || recent_index != hover_recent_) {
        hover_ = hit;
        hover_recent_ = recent_index;
        Invalidate();
      }
      return 0;
    }

    case WM_LBUTTONUP:
      dragging_ = Hit::None;
      ReleaseCapture();
      return 0;

    // 창 밖을 누르면 지금 색으로 확정한다. 색 선택기는 고르는 동안 계속
    // 보여 주므로, 밖을 누르는 것은 "이걸로 됐다"로 읽는 쪽이 자연스럽다.
    case WM_ACTIVATE:
      if (LOWORD(wparam) == WA_INACTIVE && !done_) {
        Finish(true);
      }
      return 0;

    case WM_CHAR: {
      if (!editing_hex_) {
        return 0;
      }
      const wchar_t c = static_cast<wchar_t>(wparam);
      if (c == VK_BACK) {
        if (!hex_buffer_.empty()) {
          hex_buffer_.pop_back();
        }
      } else if (iswxdigit(c) && hex_buffer_.size() < 8) {
        hex_buffer_.push_back(towupper(c));
      }
      Invalidate();
      return 0;
    }

    case WM_KEYDOWN: {
      switch (wparam) {
        case VK_ESCAPE:
          if (editing_hex_) {
            editing_hex_ = false;
            break;
          }
          Finish(false);
          return 0;

        case VK_RETURN:
          if (editing_hex_) {
            D2D1_COLOR_F parsed{};
            if (ParseHexColor(hex_buffer_, parsed)) {
              SetColor(parsed);
            }
            editing_hex_ = false;
            break;
          }
          Finish(true);
          return 0;

        // 방향키로 미세 조정 — 마우스로는 1도 단위를 맞추기 어렵다.
        case VK_LEFT: hue_ = std::fmod(hue_ - 2.0f + 360.0f, 360.0f); break;
        case VK_RIGHT: hue_ = std::fmod(hue_ + 2.0f, 360.0f); break;
        case VK_UP: val_ = Clamp01(val_ + 0.02f); break;
        case VK_DOWN: val_ = Clamp01(val_ - 0.02f); break;
        // 방향키 넷은 이미 색에 쓰고 있어 투명도는 PageUp/Down에 둔다.
        case VK_PRIOR: alpha_ = Clamp01(alpha_ + 0.05f); alpha_bitmap_dirty_ = true; break;
        case VK_NEXT: alpha_ = Clamp01(alpha_ - 0.05f); alpha_bitmap_dirty_ = true; break;
        default: return 0;
      }
      Invalidate();
      return 0;
    }

    case WM_DESTROY:
      done_ = true;
      return 0;
  }
  return DefWindowProcW(hwnd_, message, wparam, lparam);
}

// ---------------------------------------------------------------------------
// 배치와 히트테스트
//
// 그리는 쪽과 같은 식을 쓴다. 둘을 따로 두면 "보이는 자리와 눌리는 자리가
// 다른" 버그가 나는데, 그게 제일 찾기 어렵다.
// ---------------------------------------------------------------------------

namespace {

struct Layout {
  D2D1_RECT_F sv;
  D2D1_RECT_F hue;
  D2D1_RECT_F alpha;
  D2D1_RECT_F preview;
  D2D1_RECT_F hex;
  D2D1_RECT_F eyedropper;
  float recent_y = 0.0f;
  D2D1_RECT_F ok;
  D2D1_RECT_F cancel;
};

Layout ComputeLayout(float scale, uint32_t height_px) {
  const float pad = kPad * scale;
  const float sv_w = kSvW * scale;
  const float sv_h = kSvH * scale;
  const float strip = kStripH * scale;
  const float row = kRowH * scale;
  const float gap = kGap * scale;
  const float height = static_cast<float>(height_px);

  Layout l;
  l.sv = D2D1::RectF(pad, pad, pad + sv_w, pad + sv_h);
  l.hue = D2D1::RectF(pad, l.sv.bottom + gap, pad + sv_w, l.sv.bottom + gap + strip);
  l.alpha = D2D1::RectF(pad, l.hue.bottom + gap, pad + sv_w, l.hue.bottom + gap + strip);

  const float row_y = l.alpha.bottom + 10.0f * scale;
  l.preview = D2D1::RectF(pad, row_y, pad + row, row_y + row);
  l.eyedropper = D2D1::RectF(pad + sv_w - row, row_y, pad + sv_w, row_y + row);
  l.hex = D2D1::RectF(l.preview.right + gap, row_y, l.eyedropper.left - gap, row_y + row);

  l.recent_y = row_y + row + 10.0f * scale;

  const float button_y = height - row - 8.0f * scale;
  l.ok = D2D1::RectF(pad + sv_w - 70.0f * scale, button_y, pad + sv_w, button_y + row);
  l.cancel = D2D1::RectF(l.ok.left - 66.0f * scale, button_y, l.ok.left - 6.0f * scale,
                         button_y + row);
  return l;
}

bool Inside(const D2D1_RECT_F& r, POINT p) {
  const float x = static_cast<float>(p.x);
  const float y = static_cast<float>(p.y);
  return x >= r.left && x < r.right && y >= r.top && y < r.bottom;
}

}  // namespace

ColorPicker::Hit ColorPicker::HitTest(POINT point, int& recent_index) const {
  recent_index = -1;
  const Layout l = ComputeLayout(scale_, renderer_.Height());

  if (Inside(l.sv, point)) return Hit::SvSquare;
  if (Inside(l.hue, point)) return Hit::HueStrip;
  if (Inside(l.alpha, point)) return Hit::AlphaStrip;
  if (Inside(l.hex, point)) return Hit::HexField;
  if (Inside(l.eyedropper, point)) return Hit::Eyedropper;
  if (Inside(l.ok, point)) return Hit::Ok;
  if (Inside(l.cancel, point)) return Hit::Cancel;

  const float sw = kSwatch * scale_;
  for (size_t i = 0; i < recent_.size(); ++i) {
    const float x = kPad * scale_ + static_cast<float>(i) * (sw + 4.0f * scale_);
    const D2D1_RECT_F r = D2D1::RectF(x, l.recent_y + 16.0f * scale_, x + sw,
                                      l.recent_y + 16.0f * scale_ + sw);
    if (Inside(r, point)) {
      recent_index = static_cast<int>(i);
      return Hit::Recent;
    }
  }
  return Hit::None;
}

void ColorPicker::OnPress(Hit hit, POINT point, int recent_index) {
  switch (hit) {
    case Hit::SvSquare: SetSv(point); break;
    case Hit::HueStrip: SetHue(point); break;
    case Hit::AlphaStrip: SetAlpha(point); break;
    case Hit::HexField:
      editing_hex_ = true;
      hex_buffer_.clear();
      break;
    case Hit::Eyedropper: PickFromScreen(); break;
    case Hit::Recent:
      if (recent_index >= 0 && static_cast<size_t>(recent_index) < recent_.size()) {
        SetColor(recent_[static_cast<size_t>(recent_index)]);
      }
      break;
    case Hit::Ok: Finish(true); break;
    case Hit::Cancel: Finish(false); break;
    default: break;
  }
}

void ColorPicker::OnDrag(POINT point) {
  switch (dragging_) {
    case Hit::SvSquare: SetSv(point); break;
    case Hit::HueStrip: SetHue(point); break;
    case Hit::AlphaStrip: SetAlpha(point); break;
    default: break;
  }
}

void ColorPicker::SetSv(POINT point) {
  const Layout l = ComputeLayout(scale_, renderer_.Height());
  sat_ = Clamp01((static_cast<float>(point.x) - l.sv.left) / (l.sv.right - l.sv.left));
  val_ = 1.0f - Clamp01((static_cast<float>(point.y) - l.sv.top) / (l.sv.bottom - l.sv.top));
  alpha_bitmap_dirty_ = true;
}

void ColorPicker::SetHue(POINT point) {
  const Layout l = ComputeLayout(scale_, renderer_.Height());
  hue_ = Clamp01((static_cast<float>(point.x) - l.hue.left) / (l.hue.right - l.hue.left)) * 360.0f;
  alpha_bitmap_dirty_ = true;
}

void ColorPicker::SetAlpha(POINT point) {
  const Layout l = ComputeLayout(scale_, renderer_.Height());
  alpha_ = Clamp01((static_cast<float>(point.x) - l.alpha.left) / (l.alpha.right - l.alpha.left));
}

// 화면 아무 데서나 색을 집는다.
//
// 선택기를 잠깐 감추는 것이 중요하다 — 안 그러면 선택기 자신의 픽셀을
// 집게 된다.
void ColorPicker::PickFromScreen() {
  ShowWindow(hwnd_, SW_HIDE);
  // 창이 실제로 사라질 때까지 한 박자. 바로 읽으면 아직 남아 있다.
  UpdateWindow(GetDesktopWindow());
  Sleep(80);

  HCURSOR previous = SetCursor(LoadCursorW(nullptr, IDC_CROSS));
  SetCapture(hwnd_);

  bool picked = false;
  POINT where{};
  MSG msg{};
  while (GetMessageW(&msg, nullptr, 0, 0)) {
    if (msg.message == WM_LBUTTONDOWN || msg.message == WM_LBUTTONUP) {
      GetCursorPos(&where);
      picked = msg.message == WM_LBUTTONUP;
      if (picked) {
        break;
      }
      continue;
    }
    if (msg.message == WM_KEYDOWN) {
      break;  // 아무 키나 누르면 취소
    }
    TranslateMessage(&msg);
    DispatchMessageW(&msg);
  }

  ReleaseCapture();
  SetCursor(previous);

  if (picked) {
    HDC screen = GetDC(nullptr);
    if (screen != nullptr) {
      const COLORREF pixel = GetPixel(screen, where.x, where.y);
      ReleaseDC(nullptr, screen);
      if (pixel != CLR_INVALID) {
        const D2D1_COLOR_F c = D2D1::ColorF(static_cast<float>(GetRValue(pixel)) / 255.0f,
                                            static_cast<float>(GetGValue(pixel)) / 255.0f,
                                            static_cast<float>(GetBValue(pixel)) / 255.0f, alpha_);
        SetColor(c);
        QC_DEBUG(L"스포이드: ({}, {}) → {}", where.x, where.y, FormatHexColor(c));
      }
    }
  }

  ShowWindow(hwnd_, SW_SHOW);
  SetForegroundWindow(hwnd_);
  SetFocus(hwnd_);
  Invalidate();
}

// ---------------------------------------------------------------------------
// 그리기
//
// 사각형과 띠는 픽셀마다 색이 달라 D2D 도형으로는 못 그린다. CPU로 한 번
// 만들어 비트맵으로 올리고, 값이 바뀔 때만 다시 만든다 — 마우스를 끌 때마다
// 240×150을 다시 굽는 것은 아깝다.
// ---------------------------------------------------------------------------

void ColorPicker::RebuildSvBitmap() {
  if (sv_bitmap_ && std::fabs(sv_bitmap_hue_ - hue_) < 0.01f) {
    return;
  }
  const uint32_t w = static_cast<uint32_t>(kSvW * scale_);
  const uint32_t h = static_cast<uint32_t>(kSvH * scale_);
  if (w == 0 || h == 0) {
    return;
  }

  CpuImage image;
  image.width = w;
  image.height = h;
  image.stride = w * 4;
  image.pixels.resize(static_cast<size_t>(image.stride) * h);

  for (uint32_t y = 0; y < h; ++y) {
    const float v = 1.0f - static_cast<float>(y) / static_cast<float>((std::max)(1u, h - 1));
    uint8_t* row = image.pixels.data() + static_cast<size_t>(y) * image.stride;
    for (uint32_t x = 0; x < w; ++x) {
      const float s = static_cast<float>(x) / static_cast<float>((std::max)(1u, w - 1));
      const D2D1_COLOR_F c = HsvToRgb(hue_, s, v, 1.0f);
      // CpuImage는 BGRA8이다.
      row[x * 4 + 0] = ToByte(c.b);
      row[x * 4 + 1] = ToByte(c.g);
      row[x * 4 + 2] = ToByte(c.r);
      row[x * 4 + 3] = 255;
    }
  }
  sv_bitmap_ = renderer_.CreateBitmap(image);
  sv_bitmap_hue_ = hue_;
}

void ColorPicker::RebuildHueBitmap() {
  if (hue_bitmap_) {
    return;  // 색상 띠는 바뀌지 않는다
  }
  const uint32_t w = static_cast<uint32_t>(kSvW * scale_);
  const uint32_t h = static_cast<uint32_t>(kStripH * scale_);
  if (w == 0 || h == 0) {
    return;
  }

  CpuImage image;
  image.width = w;
  image.height = h;
  image.stride = w * 4;
  image.pixels.resize(static_cast<size_t>(image.stride) * h);

  for (uint32_t x = 0; x < w; ++x) {
    const D2D1_COLOR_F c =
        HsvToRgb(static_cast<float>(x) / static_cast<float>((std::max)(1u, w - 1)) * 360.0f, 1.0f,
                 1.0f, 1.0f);
    for (uint32_t y = 0; y < h; ++y) {
      uint8_t* px = image.pixels.data() + static_cast<size_t>(y) * image.stride + x * 4;
      px[0] = ToByte(c.b);
      px[1] = ToByte(c.g);
      px[2] = ToByte(c.r);
      px[3] = 255;
    }
  }
  hue_bitmap_ = renderer_.CreateBitmap(image);
}

void ColorPicker::RebuildAlphaBitmap() {
  if (alpha_bitmap_ && !alpha_bitmap_dirty_) {
    return;
  }
  const uint32_t w = static_cast<uint32_t>(kSvW * scale_);
  const uint32_t h = static_cast<uint32_t>(kStripH * scale_);
  if (w == 0 || h == 0) {
    return;
  }

  const D2D1_COLOR_F opaque = HsvToRgb(hue_, sat_, val_, 1.0f);
  const uint32_t cell = (std::max)(2u, static_cast<uint32_t>(5.0f * scale_));

  CpuImage image;
  image.width = w;
  image.height = h;
  image.stride = w * 4;
  image.pixels.resize(static_cast<size_t>(image.stride) * h);

  for (uint32_t y = 0; y < h; ++y) {
    uint8_t* row = image.pixels.data() + static_cast<size_t>(y) * image.stride;
    for (uint32_t x = 0; x < w; ++x) {
      // 체커보드가 없으면 어두운 바탕에서 "검정에 가까운 색"과 "투명"이
      // 구분되지 않는다.
      const bool light = (((x / cell) + (y / cell)) % 2) == 0;
      const float base = light ? 0.60f : 0.40f;
      const float a = static_cast<float>(x) / static_cast<float>((std::max)(1u, w - 1));
      row[x * 4 + 0] = ToByte(opaque.b * a + base * (1.0f - a));
      row[x * 4 + 1] = ToByte(opaque.g * a + base * (1.0f - a));
      row[x * 4 + 2] = ToByte(opaque.r * a + base * (1.0f - a));
      row[x * 4 + 3] = 255;
    }
  }
  alpha_bitmap_ = renderer_.CreateBitmap(image);
  alpha_bitmap_dirty_ = false;
}

void ColorPicker::DrawCheckerboard(const D2D1_RECT_F& rect, float cell) {
  ID2D1DeviceContext* ctx = renderer_.Context();
  ctx->FillRectangle(rect, renderer_.Brush(D2D1::ColorF(0.60f, 0.60f, 0.60f, 1.0f)));
  ID2D1SolidColorBrush* dark = renderer_.Brush(D2D1::ColorF(0.40f, 0.40f, 0.40f, 1.0f));
  int row = 0;
  for (float y = rect.top; y < rect.bottom; y += cell, ++row) {
    for (float x = rect.left + ((row % 2 == 0) ? 0.0f : cell); x < rect.right; x += cell * 2.0f) {
      ctx->FillRectangle(
          D2D1::RectF(x, y, (std::min)(x + cell, rect.right), (std::min)(y + cell, rect.bottom)),
          dark);
    }
  }
}

void ColorPicker::Render() {
  if (!renderer_.IsReady()) {
    return;
  }
  RebuildSvBitmap();
  RebuildHueBitmap();
  RebuildAlphaBitmap();

  ID2D1DeviceContext* ctx = renderer_.Context();
  renderer_.Begin();
  ctx->Clear(kBack);

  const Layout l = ComputeLayout(scale_, renderer_.Height());
  const D2D1_COLOR_F current = Color();
  const float line = 1.0f * scale_;

  // 채도·명도 사각형
  if (sv_bitmap_) {
    ctx->DrawBitmap(sv_bitmap_.Get(), l.sv);
  }
  ctx->DrawRectangle(l.sv, renderer_.Brush(kWhite, 0.20f), line);

  // 손잡이 — 밝은 바탕에서도 보이게 검은 테두리 위에 흰 테두리.
  {
    const float hx = l.sv.left + (l.sv.right - l.sv.left) * sat_;
    const float hy = l.sv.top + (l.sv.bottom - l.sv.top) * (1.0f - val_);
    const float r = 7.0f * scale_;
    ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(hx, hy), r, r), renderer_.Brush(kBlack),
                     3.0f * scale_);
    ctx->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(hx, hy), r, r), renderer_.Brush(kWhite),
                     1.6f * scale_);
  }

  // 색상 띠
  if (hue_bitmap_) {
    ctx->DrawBitmap(hue_bitmap_.Get(), l.hue);
  }
  ctx->DrawRectangle(l.hue, renderer_.Brush(kWhite, 0.20f), line);
  {
    const float hx = l.hue.left + (l.hue.right - l.hue.left) * (hue_ / 360.0f);
    const D2D1_RECT_F knob =
        D2D1::RectF(hx - 3.0f * scale_, l.hue.top - 2.0f * scale_, hx + 3.0f * scale_,
                    l.hue.bottom + 2.0f * scale_);
    ctx->DrawRectangle(knob, renderer_.Brush(kBlack), 3.0f * scale_);
    ctx->DrawRectangle(knob, renderer_.Brush(kWhite), 1.4f * scale_);
  }

  // 투명도 띠
  if (alpha_bitmap_) {
    ctx->DrawBitmap(alpha_bitmap_.Get(), l.alpha);
  }
  ctx->DrawRectangle(l.alpha, renderer_.Brush(kWhite, 0.20f), line);
  {
    const float ax = l.alpha.left + (l.alpha.right - l.alpha.left) * alpha_;
    const D2D1_RECT_F knob =
        D2D1::RectF(ax - 3.0f * scale_, l.alpha.top - 2.0f * scale_, ax + 3.0f * scale_,
                    l.alpha.bottom + 2.0f * scale_);
    ctx->DrawRectangle(knob, renderer_.Brush(kBlack), 3.0f * scale_);
    ctx->DrawRectangle(knob, renderer_.Brush(kWhite), 1.4f * scale_);
  }

  // 미리보기 — 체커보드 위에 지금 색. 반투명이면 바탕이 비친다.
  DrawCheckerboard(l.preview, 5.0f * scale_);
  ctx->FillRectangle(l.preview, renderer_.Brush(current));
  ctx->DrawRectangle(l.preview, renderer_.Brush(kWhite, 0.35f), line);

  // 16진
  ctx->FillRectangle(l.hex, renderer_.Brush(kFieldBack));
  ctx->DrawRectangle(l.hex, renderer_.Brush(editing_hex_ ? kAccent : kEdge),
                     editing_hex_ ? 2.0f : line);
  if (IDWriteTextFormat* format = renderer_.TextFormat(13.0f * scale_, false)) {
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    const std::wstring text = editing_hex_ ? (L"#" + hex_buffer_) : FormatHexColor(current);
    const D2D1_RECT_F where =
        D2D1::RectF(l.hex.left + 8.0f * scale_, l.hex.top, l.hex.right, l.hex.bottom);
    ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format, where,
                   renderer_.Brush(kText));
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
  }

  // 스포이드 — 기울어진 관과 끝의 방울.
  {
    const bool hot = hover_ == Hit::Eyedropper;
    ctx->FillRectangle(l.eyedropper, renderer_.Brush(hot ? kEdge : kFieldBack));
    ctx->DrawRectangle(l.eyedropper, renderer_.Brush(kEdge), line);
    const float inset = 8.0f * scale_;
    const float x0 = l.eyedropper.left + inset;
    const float y0 = l.eyedropper.top + inset;
    const float x1 = l.eyedropper.right - inset;
    const float y1 = l.eyedropper.bottom - inset;
    ID2D1SolidColorBrush* brush = renderer_.Brush(kText);
    ctx->DrawLine(D2D1::Point2F(x0, y1), D2D1::Point2F(x1 - 3.0f * scale_, y0 + 3.0f * scale_),
                  brush, 1.8f * scale_);
    ctx->DrawLine(D2D1::Point2F(x1 - 6.0f * scale_, y0),
                  D2D1::Point2F(x1, y0 + 6.0f * scale_), brush, 2.4f * scale_);
    ctx->FillEllipse(D2D1::Ellipse(D2D1::Point2F(x0, y1), 2.0f * scale_, 2.0f * scale_), brush);
  }

  // 최근 쓴 색
  if (!recent_.empty()) {
    if (IDWriteTextFormat* format = renderer_.TextFormat(11.0f * scale_, false)) {
      const wchar_t* label = L"최근 쓴 색";
      ctx->DrawTextW(label, static_cast<UINT32>(wcslen(label)), format,
                     D2D1::RectF(kPad * scale_, l.recent_y, l.sv.right, l.recent_y + 16.0f * scale_),
                     renderer_.Brush(kTextDim));
    }
    const float sw = kSwatch * scale_;
    for (size_t i = 0; i < recent_.size(); ++i) {
      const float x = kPad * scale_ + static_cast<float>(i) * (sw + 4.0f * scale_);
      const D2D1_RECT_F r = D2D1::RectF(x, l.recent_y + 16.0f * scale_, x + sw,
                                        l.recent_y + 16.0f * scale_ + sw);
      DrawCheckerboard(r, 4.0f * scale_);
      ctx->FillRectangle(r, renderer_.Brush(recent_[i]));
      const bool hot = hover_ == Hit::Recent && hover_recent_ == static_cast<int>(i);
      ctx->DrawRectangle(r, renderer_.Brush(hot ? kText : kWhite, hot ? 1.0f : 0.25f),
                        hot ? 1.6f * scale_ : line);
    }
  }

  // 확인 / 취소
  auto button = [&](const D2D1_RECT_F& rect, const wchar_t* label, bool accent, bool hot) {
    const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(rect, 5.0f * scale_, 5.0f * scale_);
    const D2D1_COLOR_F fill = accent ? kAccent : kFieldBack;
    ctx->FillRoundedRectangle(rr, renderer_.Brush(fill, hot ? 0.85f : 1.0f));
    if (!accent) {
      ctx->DrawRoundedRectangle(rr, renderer_.Brush(kEdge), line);
    }
    if (IDWriteTextFormat* format = renderer_.TextFormat(13.0f * scale_, false)) {
      format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
      format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
      ctx->DrawTextW(label, static_cast<UINT32>(wcslen(label)), format, rect,
                     renderer_.Brush(accent ? kWhite : kText));
      format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
      format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
  };
  button(l.cancel, L"취소", false, hover_ == Hit::Cancel);
  button(l.ok, L"확인", true, hover_ == Hit::Ok);

  renderer_.End();
}

}  // namespace qc
