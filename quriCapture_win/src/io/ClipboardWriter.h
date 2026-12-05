#pragma once

#include <windows.h>

#include "capture/CaptureTypes.h"

namespace qc {

// 이미지를 클립보드에 넣는다. 두 가지 포맷을 등록한다.
//   PNG        — 투명도를 지원하는 최신 앱 (브라우저, 디자인 도구)
//   CF_DIBV5   — 알파 채널을 이해하는 앱
//   (CF_DIB는 Windows가 CF_DIBV5에서 자동 합성하므로 올리지 않는다 — 구현 주석 참고)
// 받는 쪽이 자기가 이해하는 포맷을 고른다.
bool CopyImageToClipboard(const CpuImage& image, HWND owner);

}  // namespace qc
