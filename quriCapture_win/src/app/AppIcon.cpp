#include "app/AppIcon.h"

#include "app/Resource.h"
#include "common/Logger.h"

namespace qc {
namespace {

HICON Load(HINSTANCE instance, int cx_metric, int cy_metric, const wchar_t* what) {
  const int cx = GetSystemMetrics(cx_metric);
  const int cy = GetSystemMetrics(cy_metric);
  HICON icon = static_cast<HICON>(LoadImageW(instance, MAKEINTRESOURCEW(IDI_QURICAPTURE),
                                             IMAGE_ICON, cx, cy, LR_SHARED));
  if (icon == nullptr) {
    QC_WARN(L"앱 아이콘({} {}x{})을 불러오지 못해 기본 아이콘을 씁니다 (오류 {})", what, cx, cy,
            GetLastError());
    icon = LoadIconW(nullptr, IDI_APPLICATION);
  }
  return icon;
}

}  // namespace

HICON AppIconLarge(HINSTANCE instance) {
  return Load(instance, SM_CXICON, SM_CYICON, L"큰 아이콘");
}

HICON AppIconSmall(HINSTANCE instance) {
  return Load(instance, SM_CXSMICON, SM_CYSMICON, L"작은 아이콘");
}

}  // namespace qc
