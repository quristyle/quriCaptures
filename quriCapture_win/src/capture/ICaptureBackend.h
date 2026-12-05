#pragma once

#include <windows.h>

#include "capture/CaptureTypes.h"

namespace qc {

struct CaptureOptions {
  // 마우스 커서 포함 여부
  bool include_cursor = false;
  // WGC 캡처 테두리(노란 선) 표시 여부. Win11 22000+ 에서만 끌 수 있다.
  bool show_capture_border = false;
  // WGC가 프레임 1장을 기다리는 최대 시간
  uint32_t timeout_ms = 1000;

  // DXGI 중복화 전용 (짧게 잡는 이유):
  // 중복화는 "화면이 갱신될 때" 프레임을 준다. 첫 AcquireNextFrame은 항상
  // 포인터 전용 프레임(내용 없음)이고, 두 번째부터 실제 데스크톱이 온다.
  // 화면이 완전히 정지해 있으면 두 번째 프레임이 오지 않을 수 있으므로
  // 짧게 끊고 WGC로 넘긴다. (정지 화면 최악: 80ms + WGC 50ms)
  uint32_t duplication_timeout_ms = 80;
};

class ICaptureBackend {
 public:
  virtual ~ICaptureBackend() = default;

  virtual BackendKind Kind() const = 0;

  // 이 시스템에서 사용 가능한지 (OS 버전, 드라이버, 세션 종류에 따라 달라짐)
  virtual bool IsSupported() const = 0;

  // 모니터 1개를 캡처한다. 결과 텍스처는 호출자 소유.
  virtual bool CaptureMonitor(HMONITOR monitor, const CaptureOptions& options, GpuFrame& out) = 0;

  // 창 1개를 캡처한다. 지원하지 않는 백엔드는 false를 돌려준다.
  virtual bool CaptureWindow(HWND window, const CaptureOptions& options, GpuFrame& out) = 0;
};

}  // namespace qc
