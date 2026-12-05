#include "capture/MonitorEnum.h"

#include <shellscalingapi.h>

#include "common/Logger.h"

namespace qc {
namespace {

BOOL CALLBACK EnumProc(HMONITOR monitor, HDC, LPRECT, LPARAM data) {
  auto* list = reinterpret_cast<std::vector<MonitorInfo>*>(data);

  MONITORINFOEXW info{};
  info.cbSize = sizeof(info);
  if (!GetMonitorInfoW(monitor, &info)) {
    return TRUE;
  }

  MonitorInfo entry;
  entry.handle = monitor;
  entry.rect = Rect::FromRECT(info.rcMonitor);
  entry.work_rect = Rect::FromRECT(info.rcWork);
  entry.device_name = info.szDevice;
  entry.primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;

  UINT dpi_x = 96;
  UINT dpi_y = 96;
  if (SUCCEEDED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &dpi_x, &dpi_y))) {
    entry.dpi = dpi_x;
  }

  list->push_back(std::move(entry));
  return TRUE;
}

}  // namespace

std::vector<MonitorInfo> EnumerateMonitors() {
  std::vector<MonitorInfo> monitors;
  EnumDisplayMonitors(nullptr, nullptr, EnumProc, reinterpret_cast<LPARAM>(&monitors));

  // 주 모니터를 앞에 둔다 (--monitor 0 이 주 모니터가 되도록)
  for (size_t i = 0; i < monitors.size(); ++i) {
    if (monitors[i].primary && i != 0) {
      std::swap(monitors[0], monitors[i]);
      break;
    }
  }
  return monitors;
}

Rect VirtualDesktopRect() {
  const int x = GetSystemMetrics(SM_XVIRTUALSCREEN);
  const int y = GetSystemMetrics(SM_YVIRTUALSCREEN);
  const int width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
  const int height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
  return Rect{x, y, x + width, y + height};
}

std::vector<MonitorInfo> MonitorsIntersecting(const Rect& region) {
  std::vector<MonitorInfo> result;
  for (const auto& monitor : EnumerateMonitors()) {
    if (!monitor.rect.Intersect(region).IsEmpty()) {
      result.push_back(monitor);
    }
  }
  return result;
}

const MonitorInfo* FindMonitor(const std::vector<MonitorInfo>& monitors, HMONITOR handle) {
  for (const auto& monitor : monitors) {
    if (monitor.handle == handle) {
      return &monitor;
    }
  }
  return nullptr;
}

void EnsurePerMonitorDpiAwareness() {
  // 이미 매니페스트로 설정돼 있으면 실패하는데, 그건 정상이므로 무시한다.
  SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
}

}  // namespace qc
