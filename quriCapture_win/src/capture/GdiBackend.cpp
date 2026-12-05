#include "capture/GdiBackend.h"

#include <windows.h>

#include <dwmapi.h>

#include <mutex>
#include <vector>

#include "capture/D3DContext.h"
#include "common/Logger.h"
#include "common/StringUtil.h"

#ifndef PW_RENDERFULLCONTENT
#define PW_RENDERFULLCONTENT 0x00000002
#endif

namespace qc {
namespace {

// 32비트 top-down DIB 섹션 + 메모리 DC 묶음.
class DibSurface {
 public:
  ~DibSurface() { Destroy(); }

  bool Create(HDC reference, int width, int height) {
    Destroy();
    if (width <= 0 || height <= 0) {
      return false;
    }

    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;  // 음수 = top-down
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;

    void* raw = nullptr;
    bitmap_ = CreateDIBSection(reference, &info, DIB_RGB_COLORS, &raw, nullptr, 0);
    if (bitmap_ == nullptr || raw == nullptr) {
      Destroy();
      return false;
    }

    dc_ = CreateCompatibleDC(reference);
    if (dc_ == nullptr) {
      Destroy();
      return false;
    }
    previous_ = SelectObject(dc_, bitmap_);
    bits_ = static_cast<uint8_t*>(raw);
    width_ = width;
    height_ = height;
    return true;
  }

  void Destroy() {
    if (dc_ != nullptr) {
      if (previous_ != nullptr) {
        SelectObject(dc_, previous_);
        previous_ = nullptr;
      }
      DeleteDC(dc_);
      dc_ = nullptr;
    }
    if (bitmap_ != nullptr) {
      DeleteObject(bitmap_);
      bitmap_ = nullptr;
    }
    bits_ = nullptr;
    width_ = height_ = 0;
  }

  // GDI는 알파 채널을 건드리지 않아 0으로 남는다. PNG가 전부 투명해지는 것을 막는다.
  void ForceOpaque() {
    if (bits_ == nullptr) {
      return;
    }
    const size_t pixel_count = static_cast<size_t>(width_) * static_cast<size_t>(height_);
    uint8_t* p = bits_ + 3;
    for (size_t i = 0; i < pixel_count; ++i, p += 4) {
      *p = 0xFF;
    }
  }

  HDC Dc() const { return dc_; }
  uint8_t* Bits() const { return bits_; }
  int Width() const { return width_; }
  int Height() const { return height_; }
  uint32_t Stride() const { return static_cast<uint32_t>(width_) * 4u; }

 private:
  HBITMAP bitmap_ = nullptr;
  HDC dc_ = nullptr;
  HGDIOBJ previous_ = nullptr;
  uint8_t* bits_ = nullptr;
  int width_ = 0;
  int height_ = 0;
};

void DrawCursorInto(HDC dc, int32_t origin_x, int32_t origin_y) {
  CURSORINFO cursor{};
  cursor.cbSize = sizeof(cursor);
  if (!GetCursorInfo(&cursor) || (cursor.flags & CURSOR_SHOWING) == 0 ||
      cursor.hCursor == nullptr) {
    return;
  }

  ICONINFO icon{};
  if (!GetIconInfo(cursor.hCursor, &icon)) {
    return;
  }

  DrawIconEx(dc, cursor.ptScreenPos.x - origin_x - static_cast<int>(icon.xHotspot),
             cursor.ptScreenPos.y - origin_y - static_cast<int>(icon.yHotspot), cursor.hCursor,
             0, 0, 0, nullptr, DI_NORMAL);

  if (icon.hbmColor != nullptr) {
    DeleteObject(icon.hbmColor);
  }
  if (icon.hbmMask != nullptr) {
    DeleteObject(icon.hbmMask);
  }
}

Rect ExtendedFrameBounds(HWND window) {
  RECT rect{};
  if (FAILED(DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &rect, sizeof(rect)))) {
    GetWindowRect(window, &rect);
  }
  return Rect::FromRECT(rect);
}

}  // namespace

bool GdiBackend::BlitToFrame(HDC source_dc, const Rect& source_origin, const Rect& desktop_rect,
                             bool draw_cursor, GpuFrame& out) {
  const int width = desktop_rect.Width();
  const int height = desktop_rect.Height();
  if (width <= 0 || height <= 0) {
    return false;
  }

  DibSurface surface;
  if (!surface.Create(source_dc, width, height)) {
    QC_ERROR(L"GDI DIB 생성 실패");
    return false;
  }

  // CAPTUREBLT: 레이어드 윈도우(투명 창)도 포함해 복사한다.
  if (!BitBlt(surface.Dc(), 0, 0, width, height, source_dc, source_origin.left, source_origin.top,
              SRCCOPY | CAPTUREBLT)) {
    QC_ERROR(L"BitBlt 실패 (오류 {})", GetLastError());
    return false;
  }

  if (draw_cursor) {
    DrawCursorInto(surface.Dc(), desktop_rect.left, desktop_rect.top);
  }

  GdiFlush();
  surface.ForceOpaque();

  std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
  auto texture = d3d_.CreateTextureFromMemory(surface.Bits(), static_cast<uint32_t>(width),
                                              static_cast<uint32_t>(height), surface.Stride());
  if (!texture) {
    return false;
  }

  out.texture = texture;
  out.width = static_cast<uint32_t>(width);
  out.height = static_cast<uint32_t>(height);
  out.desktop_rect = desktop_rect;
  out.backend = BackendKind::Gdi;
  return true;
}

bool GdiBackend::CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) {
  if (monitor == nullptr) {
    return false;
  }

  MONITORINFO info{};
  info.cbSize = sizeof(info);
  if (!GetMonitorInfoW(monitor, &info)) {
    return false;
  }
  const Rect desktop_rect = Rect::FromRECT(info.rcMonitor);

  HDC screen_dc = GetDC(nullptr);
  if (screen_dc == nullptr) {
    return false;
  }
  const bool ok = BlitToFrame(screen_dc, desktop_rect, desktop_rect, options.include_cursor, out);
  ReleaseDC(nullptr, screen_dc);
  return ok;
}

bool GdiBackend::PrintWindowToFrame(HWND window, const Rect& desktop_rect, GpuFrame& out) {
  // PrintWindow는 창 원점(GetWindowRect 기준)으로 그리므로,
  // 그림자를 포함한 전체 크기로 받은 뒤 실제 경계만 잘라낸다.
  RECT raw{};
  if (!GetWindowRect(window, &raw)) {
    return false;
  }
  const Rect window_rect = Rect::FromRECT(raw);
  if (window_rect.IsEmpty()) {
    return false;
  }

  HDC screen_dc = GetDC(nullptr);
  if (screen_dc == nullptr) {
    return false;
  }

  DibSurface surface;
  bool created = surface.Create(screen_dc, window_rect.Width(), window_rect.Height());
  ReleaseDC(nullptr, screen_dc);
  if (!created) {
    return false;
  }

  // PW_RENDERFULLCONTENT: DirectComposition/가속 렌더링 콘텐츠도 포함시킨다.
  if (!PrintWindow(window, surface.Dc(), PW_RENDERFULLCONTENT)) {
    QC_WARN(L"PrintWindow 실패 (오류 {})", GetLastError());
    return false;
  }

  GdiFlush();
  surface.ForceOpaque();

  // 그림자 여백을 제외한 영역만 업로드한다.
  const int32_t offset_x = desktop_rect.left - window_rect.left;
  const int32_t offset_y = desktop_rect.top - window_rect.top;
  const int32_t crop_width = (std::min)(desktop_rect.Width(), window_rect.Width() - offset_x);
  const int32_t crop_height = (std::min)(desktop_rect.Height(), window_rect.Height() - offset_y);
  if (offset_x < 0 || offset_y < 0 || crop_width <= 0 || crop_height <= 0) {
    return false;
  }

  const uint8_t* start =
      surface.Bits() + static_cast<size_t>(offset_y) * surface.Stride() +
      static_cast<size_t>(offset_x) * 4u;

  std::lock_guard<std::mutex> lock(d3d_.DeviceMutex());
  auto texture = d3d_.CreateTextureFromMemory(start, static_cast<uint32_t>(crop_width),
                                              static_cast<uint32_t>(crop_height),
                                              surface.Stride());
  if (!texture) {
    return false;
  }

  out.texture = texture;
  out.width = static_cast<uint32_t>(crop_width);
  out.height = static_cast<uint32_t>(crop_height);
  out.desktop_rect = Rect{desktop_rect.left, desktop_rect.top, desktop_rect.left + crop_width,
                          desktop_rect.top + crop_height};
  out.backend = BackendKind::Gdi;
  return true;
}

bool GdiBackend::CaptureWindow(HWND window, const CaptureOptions& options, GpuFrame& out) {
  (void)options;
  if (window == nullptr || !IsWindow(window)) {
    return false;
  }
  return PrintWindowToFrame(window, ExtendedFrameBounds(window), out);
}

}  // namespace qc
