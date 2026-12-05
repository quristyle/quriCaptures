#include "io/ClipboardWriter.h"

#include <vector>

#include "common/Logger.h"
#include "io/ImageEncoder.h"

namespace qc {
namespace {

// 메모리를 HGLOBAL로 옮긴다. 성공하면 소유권은 클립보드로 넘어간다.
HGLOBAL MakeGlobal(const void* data, size_t size) {
  HGLOBAL handle = GlobalAlloc(GMEM_MOVEABLE, size);
  if (handle == nullptr) {
    return nullptr;
  }
  void* target = GlobalLock(handle);
  if (target == nullptr) {
    GlobalFree(handle);
    return nullptr;
  }
  memcpy(target, data, size);
  GlobalUnlock(handle);
  return handle;
}

// DIB는 bottom-up이므로 행 순서를 뒤집어 복사한다.
void CopyRowsBottomUp(const CpuImage& image, uint8_t* destination) {
  const uint32_t row_bytes = image.width * 4;
  for (uint32_t y = 0; y < image.height; ++y) {
    const uint8_t* source = image.pixels.data() +
                            static_cast<size_t>(image.height - 1 - y) * image.stride;
    memcpy(destination + static_cast<size_t>(y) * row_bytes, source, row_bytes);
  }
}

HGLOBAL BuildDibV5(const CpuImage& image) {
  const size_t pixel_bytes = static_cast<size_t>(image.width) * image.height * 4;
  const size_t total = sizeof(BITMAPV5HEADER) + pixel_bytes;

  std::vector<uint8_t> buffer(total);
  auto* header = reinterpret_cast<BITMAPV5HEADER*>(buffer.data());
  header->bV5Size = sizeof(BITMAPV5HEADER);
  header->bV5Width = static_cast<LONG>(image.width);
  header->bV5Height = static_cast<LONG>(image.height);  // 양수 = bottom-up
  header->bV5Planes = 1;
  header->bV5BitCount = 32;
  header->bV5Compression = BI_BITFIELDS;
  header->bV5SizeImage = static_cast<DWORD>(pixel_bytes);
  header->bV5RedMask = 0x00FF0000;
  header->bV5GreenMask = 0x0000FF00;
  header->bV5BlueMask = 0x000000FF;
  header->bV5AlphaMask = 0xFF000000;
  header->bV5CSType = LCS_sRGB;
  header->bV5Intent = LCS_GM_IMAGES;

  CopyRowsBottomUp(image, buffer.data() + sizeof(BITMAPV5HEADER));
  return MakeGlobal(buffer.data(), buffer.size());
}

// CF_DIB(BITMAPINFOHEADER)는 Windows가 CF_DIBV5에서 자동 합성하므로
// 직접 만들지 않는다. CopyImageToClipboard 쪽 주석 참고.

}  // namespace

bool CopyImageToClipboard(const CpuImage& image, HWND owner) {
  if (!image.IsValid()) {
    return false;
  }

  // 클립보드는 다른 프로세스가 쥐고 있을 수 있다. 몇 번 재시도한다.
  bool opened = false;
  for (int attempt = 0; attempt < 10; ++attempt) {
    if (OpenClipboard(owner)) {
      opened = true;
      break;
    }
    Sleep(15);
  }
  if (!opened) {
    QC_WARN(L"클립보드를 열지 못했습니다 (다른 앱이 사용 중)");
    return false;
  }

  EmptyClipboard();
  int registered = 0;

  // PNG — 투명도와 무손실을 모두 유지하는 최우선 포맷
  static const UINT png_format = RegisterClipboardFormatW(L"PNG");
  if (png_format != 0) {
    std::vector<uint8_t> encoded;
    EncodeOptions options;
    options.format = ImageFormat::Png;
    if (EncodeToMemory(image, encoded, options)) {
      HGLOBAL handle = MakeGlobal(encoded.data(), encoded.size());
      if (handle != nullptr) {
        if (SetClipboardData(png_format, handle) != nullptr) {
          ++registered;
        } else {
          GlobalFree(handle);
        }
      }
    }
  }

  if (HGLOBAL v5 = BuildDibV5(image)) {
    if (SetClipboardData(CF_DIBV5, v5) != nullptr) {
      ++registered;
    } else {
      GlobalFree(v5);
    }
  }

  // CF_DIB는 일부러 올리지 않는다.
  //
  // Windows 클립보드는 CF_DIBV5 / CF_DIB / CF_BITMAP 사이를 자동 합성해 주므로
  // (GetClipboardData(CF_DIB)를 호출하면 커널이 V5에서 만들어 준다) 직접 올리면
  // 같은 그림을 한 벌 더 들고 있는 셈이 된다. 5760x1200이면 그것만 27.6MB다.
  // 실측: 3포맷 54MB → 2포맷 28MB (상주 메모리 예산 6.2).
  //
  // 합성은 요구될 때만 일어나므로 받는 쪽 호환성은 그대로다.

  CloseClipboard();

  if (registered == 0) {
    QC_WARN(L"클립보드에 등록된 포맷이 없습니다");
    return false;
  }
  return true;
}

}  // namespace qc
