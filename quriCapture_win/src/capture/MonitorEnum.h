#pragma once

#include <windows.h>

#include <string>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

struct MonitorInfo {
  HMONITOR handle = nullptr;
  Rect rect{};       // 가상 데스크톱 좌표 (PerMonitorV2 → 물리 픽셀)
  Rect work_rect{};  // 작업 영역 (작업 표시줄 제외)
  std::wstring device_name;
  uint32_t dpi = 96;
  bool primary = false;
};

// 프로세스가 PerMonitorV2로 선언되어 있으므로 반환 좌표는 모두 물리 픽셀이며
// 모니터 간 배율이 달라도 서로 겹치지 않는다.
std::vector<MonitorInfo> EnumerateMonitors();

// 모든 모니터를 포함하는 최소 사각형.
Rect VirtualDesktopRect();

// 지정 영역과 겹치는 모니터만 추린다.
std::vector<MonitorInfo> MonitorsIntersecting(const Rect& region);

const MonitorInfo* FindMonitor(const std::vector<MonitorInfo>& monitors, HMONITOR handle);

// 프로세스 DPI 인식 수준을 PerMonitorV2로 보장한다.
// 매니페스트가 이미 선언하고 있으나, 테스트 실행 등 매니페스트가 없는 경우를 위한 보험.
void EnsurePerMonitorDpiAwareness();

}  // namespace qc
