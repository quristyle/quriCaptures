// ---------------------------------------------------------------------------
// quriCapture M1 검증 도구
//
// 목적: "하드웨어 가속이 걸려 있어도 캡처된다"는 M1 완료 기준을 실증한다.
// 가속 영상을 재생해 놓고 이 도구를 돌려 결과 PNG와 밝기 통계를 확인한다.
// ---------------------------------------------------------------------------
#include <windows.h>

#include <algorithm>
#include <format>
#include <string>
#include <vector>

#include "capture/CaptureService.h"
#include "capture/MonitorEnum.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "common/StringUtil.h"
#include "io/ImageEncoder.h"

using namespace qc;

namespace {

enum class TargetKind { VirtualDesktop, Monitor, Window, Foreground, Region };

struct Args {
  TargetKind target = TargetKind::VirtualDesktop;
  int monitor_index = 0;
  HWND window = nullptr;
  std::wstring window_query;
  Rect region{};
  BackendKind backend = BackendKind::None;
  bool cursor = false;
  bool border = false;
  uint32_t delay_ms = 0;
  uint32_t repeat = 1;
  std::wstring out_path;
  bool save = true;
  bool list_only = false;
  bool verbose = false;
  bool help = false;
};

void PrintUsage() {
  QC_INFO(L"");
  QC_INFO(L"quriCapture M1 캡처 검증 도구");
  QC_INFO(L"");
  QC_INFO(L"사용법: qc_capture_test [옵션]");
  QC_INFO(L"  --all                 가상 데스크톱 전체 (기본값)");
  QC_INFO(L"  --monitor <n>         n번 모니터만 (0 = 주 모니터)");
  QC_INFO(L"  --window <핸들|제목>  창 캡처. 10진/0x 핸들 또는 제목 일부");
  QC_INFO(L"  --foreground          현재 전경 창");
  QC_INFO(L"  --region L,T,R,B      가상 데스크톱 좌표의 영역");
  QC_INFO(L"  --backend <이름>      auto(기본) | wgc | dxgi | gdi");
  QC_INFO(L"  --cursor              마우스 커서 포함");
  QC_INFO(L"  --border              WGC 캡처 테두리 표시");
  QC_INFO(L"  --delay <ms>          캡처 전 대기 (메뉴 펼친 상태 캡처 등)");
  QC_INFO(L"  --repeat <n>          n회 반복 측정 (성능 예산 확인용)");
  QC_INFO(L"  --out <경로>          저장 경로. 확장자로 포맷 결정 (.png/.jpg/.bmp)");
  QC_INFO(L"  --no-save             저장하지 않음 (순수 캡처 성능 측정)");
  QC_INFO(L"  --list                모니터/백엔드 목록만 출력");
  QC_INFO(L"  --verbose             내부 구간 계측 로그 출력");
  QC_INFO(L"  --help                이 도움말");
  QC_INFO(L"");
}

struct WindowSearch {
  std::wstring query_lower;
  HWND found = nullptr;
};

std::wstring ToLower(std::wstring text) {
  std::transform(text.begin(), text.end(), text.begin(),
                 [](wchar_t c) { return static_cast<wchar_t>(towlower(c)); });
  return text;
}

BOOL CALLBACK FindWindowProc(HWND window, LPARAM param) {
  auto* search = reinterpret_cast<WindowSearch*>(param);
  if (!IsWindowVisible(window) || IsIconic(window)) {
    return TRUE;
  }
  wchar_t title[512]{};
  const int length = GetWindowTextW(window, title, static_cast<int>(std::size(title)));
  if (length <= 0) {
    return TRUE;
  }
  if (ToLower(std::wstring(title, static_cast<size_t>(length))).find(search->query_lower) !=
      std::wstring::npos) {
    search->found = window;
    return FALSE;
  }
  return TRUE;
}

HWND FindWindowByTitle(const std::wstring& query) {
  WindowSearch search;
  search.query_lower = ToLower(query);
  EnumWindows(FindWindowProc, reinterpret_cast<LPARAM>(&search));
  return search.found;
}

bool ParseRegion(const std::wstring& text, Rect& out) {
  int values[4]{};
  size_t start = 0;
  for (int i = 0; i < 4; ++i) {
    const size_t comma = text.find(L',', start);
    const std::wstring part =
        text.substr(start, comma == std::wstring::npos ? std::wstring::npos : comma - start);
    if (part.empty()) {
      return false;
    }
    values[i] = _wtoi(part.c_str());
    if (comma == std::wstring::npos) {
      if (i != 3) {
        return false;
      }
      break;
    }
    start = comma + 1;
  }
  out = Rect{values[0], values[1], values[2], values[3]};
  return !out.IsEmpty();
}

bool ParseArgs(int argc, wchar_t** argv, Args& args) {
  for (int i = 1; i < argc; ++i) {
    const std::wstring flag = argv[i];
    auto next = [&](std::wstring& value) {
      if (i + 1 >= argc) {
        return false;
      }
      value = argv[++i];
      return true;
    };

    if (flag == L"--help" || flag == L"-h" || flag == L"/?") {
      args.help = true;
    } else if (flag == L"--list") {
      args.list_only = true;
    } else if (flag == L"--verbose") {
      args.verbose = true;
    } else if (flag == L"--all") {
      args.target = TargetKind::VirtualDesktop;
    } else if (flag == L"--foreground") {
      args.target = TargetKind::Foreground;
    } else if (flag == L"--cursor") {
      args.cursor = true;
    } else if (flag == L"--border") {
      args.border = true;
    } else if (flag == L"--no-save") {
      args.save = false;
    } else if (flag == L"--monitor") {
      std::wstring value;
      if (!next(value)) return false;
      args.target = TargetKind::Monitor;
      args.monitor_index = _wtoi(value.c_str());
    } else if (flag == L"--window") {
      std::wstring value;
      if (!next(value)) return false;
      args.target = TargetKind::Window;
      if (value.size() > 2 && value[0] == L'0' && (value[1] == L'x' || value[1] == L'X')) {
        args.window = reinterpret_cast<HWND>(static_cast<uintptr_t>(wcstoull(value.c_str() + 2, nullptr, 16)));
      } else if (!value.empty() && iswdigit(value[0])) {
        args.window = reinterpret_cast<HWND>(static_cast<uintptr_t>(wcstoull(value.c_str(), nullptr, 10)));
      } else {
        args.window_query = value;
      }
    } else if (flag == L"--region") {
      std::wstring value;
      if (!next(value)) return false;
      if (!ParseRegion(value, args.region)) {
        QC_ERROR(L"--region 형식이 잘못되었습니다. 예: --region 100,100,900,700");
        return false;
      }
      args.target = TargetKind::Region;
    } else if (flag == L"--backend") {
      std::wstring value;
      if (!next(value)) return false;
      value = ToLower(value);
      if (value == L"wgc") {
        args.backend = BackendKind::Wgc;
      } else if (value == L"dxgi") {
        args.backend = BackendKind::DxgiDuplication;
      } else if (value == L"gdi") {
        args.backend = BackendKind::Gdi;
      } else if (value == L"auto") {
        args.backend = BackendKind::None;
      } else {
        QC_ERROR(L"알 수 없는 백엔드: {}", value);
        return false;
      }
    } else if (flag == L"--delay") {
      std::wstring value;
      if (!next(value)) return false;
      args.delay_ms = static_cast<uint32_t>((std::max)(0, _wtoi(value.c_str())));
    } else if (flag == L"--repeat") {
      std::wstring value;
      if (!next(value)) return false;
      args.repeat = static_cast<uint32_t>((std::max)(1, _wtoi(value.c_str())));
    } else if (flag == L"--out") {
      std::wstring value;
      if (!next(value)) return false;
      args.out_path = value;
    } else {
      QC_ERROR(L"알 수 없는 옵션: {}", flag);
      return false;
    }
  }
  return true;
}

// 하드웨어 가속 캡처 실패(검은 사각형)를 자동 감지하기 위한 통계.
struct ImageStats {
  double average_luma = 0.0;
  double black_ratio = 0.0;
  uint32_t distinct_sample = 0;
};

ImageStats AnalyzeImage(const CpuImage& image) {
  ImageStats stats;
  if (!image.IsValid()) {
    return stats;
  }

  uint64_t luma_sum = 0;
  uint64_t black = 0;
  uint64_t count = 0;

  // 전수 검사는 불필요하다. 격자 샘플링으로 충분히 판별된다.
  const uint32_t step_x = (std::max)(1u, image.width / 256u);
  const uint32_t step_y = (std::max)(1u, image.height / 256u);

  std::vector<uint32_t> seen;
  seen.reserve(1024);

  for (uint32_t y = 0; y < image.height; y += step_y) {
    const uint8_t* row = image.pixels.data() + static_cast<size_t>(y) * image.stride;
    for (uint32_t x = 0; x < image.width; x += step_x) {
      const uint8_t b = row[x * 4 + 0];
      const uint8_t g = row[x * 4 + 1];
      const uint8_t r = row[x * 4 + 2];
      const uint32_t luma = (r * 299u + g * 587u + b * 114u) / 1000u;
      luma_sum += luma;
      if (r < 8 && g < 8 && b < 8) {
        ++black;
      }
      if (seen.size() < 1024) {
        const uint32_t key = (static_cast<uint32_t>(r) << 16) | (static_cast<uint32_t>(g) << 8) | b;
        if (std::find(seen.begin(), seen.end(), key) == seen.end()) {
          seen.push_back(key);
        }
      }
      ++count;
    }
  }

  if (count > 0) {
    stats.average_luma = static_cast<double>(luma_sum) / static_cast<double>(count);
    stats.black_ratio = static_cast<double>(black) / static_cast<double>(count);
  }
  stats.distinct_sample = static_cast<uint32_t>(seen.size());
  return stats;
}

void ReportBudget(const wchar_t* label, double measured_ms, double budget_ms) {
  const wchar_t* verdict = measured_ms <= budget_ms ? L"OK" : L"예산 초과";
  QC_INFO(L"  {:<28} {:8.2f} ms  (예산 {:.0f} ms) → {}", label, measured_ms, budget_ms, verdict);
}

}  // namespace

int wmain(int argc, wchar_t** argv) {
  LogInit(/*to_console=*/true, /*file_path=*/L"", LogLevel::Info);
  SetTimingEnabled(false);  // 내부 구간 로그는 과하므로 기본 끔

  Args args;
  if (!ParseArgs(argc, argv, args)) {
    PrintUsage();
    return 1;
  }
  if (args.help) {
    PrintUsage();
    return 0;
  }
  SetTimingEnabled(args.verbose);

  CaptureService service;
  Stopwatch boot;
  if (!service.Initialize()) {
    QC_ERROR(L"캡처 서비스 초기화 실패");
    return 2;
  }
  const double init_ms = boot.ElapsedMs();

  QC_INFO(L"");
  QC_INFO(L"=== 환경 ===");
  QC_INFO(L"어댑터     : {}{}", service.D3D().AdapterDescription(),
          service.D3D().UsingWarp() ? L"  [WARP 소프트웨어 렌더러]" : L"");
  QC_INFO(L"{}", service.DescribeBackends());

  const auto monitors = EnumerateMonitors();
  const Rect desktop = VirtualDesktopRect();
  QC_INFO(L"가상 데스크톱: ({}, {}) ~ ({}, {})  {}x{}", desktop.left, desktop.top, desktop.right,
          desktop.bottom, desktop.Width(), desktop.Height());
  for (size_t i = 0; i < monitors.size(); ++i) {
    const auto& m = monitors[i];
    QC_INFO(L"  [{}] {} {}x{} @({},{})  DPI {} ({}%){}", i, m.device_name, m.rect.Width(),
            m.rect.Height(), m.rect.left, m.rect.top, m.dpi, m.dpi * 100 / 96,
            m.primary ? L"  *주 모니터" : L"");
  }

  if (args.list_only) {
    return 0;
  }

  service.ForceBackend(args.backend);
  if (args.backend != BackendKind::None) {
    QC_INFO(L"백엔드 강제 지정: {}", BackendName(args.backend));
  }

  // 대상 확정
  HWND target_window = args.window;
  if (args.target == TargetKind::Foreground) {
    target_window = GetForegroundWindow();
  } else if (args.target == TargetKind::Window && target_window == nullptr &&
             !args.window_query.empty()) {
    target_window = FindWindowByTitle(args.window_query);
    if (target_window == nullptr) {
      QC_ERROR(L"제목에 '{}' 를 포함하는 창을 찾지 못했습니다.", args.window_query);
      return 3;
    }
  }
  if ((args.target == TargetKind::Window || args.target == TargetKind::Foreground) &&
      target_window != nullptr) {
    wchar_t title[512]{};
    GetWindowTextW(target_window, title, static_cast<int>(std::size(title)));
    QC_INFO(L"대상 창     : 0x{:X}  \"{}\"", reinterpret_cast<uintptr_t>(target_window), title);
  }

  HMONITOR target_monitor = nullptr;
  if (args.target == TargetKind::Monitor) {
    if (args.monitor_index < 0 || static_cast<size_t>(args.monitor_index) >= monitors.size()) {
      QC_ERROR(L"모니터 번호 {} 가 범위를 벗어났습니다 (0 ~ {}).", args.monitor_index,
               monitors.size() - 1);
      return 3;
    }
    target_monitor = monitors[static_cast<size_t>(args.monitor_index)].handle;
  }

  if (args.delay_ms > 0) {
    QC_INFO(L"{} ms 대기 후 캡처합니다...", args.delay_ms);
    Sleep(args.delay_ms);
  }

  CaptureOptions options;
  options.include_cursor = args.cursor;
  options.show_capture_border = args.border;

  // 실사용에서는 트레이 상주 중에 예열이 끝나 있다. 측정도 그 상태를 기준으로 한다.
  Stopwatch prewarm_watch;
  service.WaitForPrewarm();
  const double prewarm_wait_ms = prewarm_watch.ElapsedMs();

  QC_INFO(L"");
  QC_INFO(L"=== 캡처 ===");

  CaptureResult result;
  double best = 1e9;
  double worst = 0.0;
  double total = 0.0;
  bool ok = false;

  for (uint32_t pass = 0; pass < args.repeat; ++pass) {
    Stopwatch watch;
    switch (args.target) {
      case TargetKind::Monitor:
        ok = service.CaptureMonitor(target_monitor, options, result);
        break;
      case TargetKind::Window:
      case TargetKind::Foreground:
        ok = service.CaptureWindow(target_window, options, result);
        break;
      case TargetKind::Region:
        ok = service.CaptureRegion(args.region, options, result);
        break;
      case TargetKind::VirtualDesktop:
      default:
        ok = service.CaptureVirtualDesktop(options, result);
        break;
    }
    const double elapsed = watch.ElapsedMs();
    if (!ok) {
      break;
    }
    best = (std::min)(best, elapsed);
    worst = (std::max)(worst, elapsed);
    total += elapsed;
  }

  for (const auto& line : result.attempts) {
    QC_INFO(L"  시도: {}", line);
  }

  if (!ok) {
    QC_ERROR(L"캡처 실패");
    return 4;
  }

  QC_INFO(L"사용 백엔드 : {}", BackendName(result.backend));
  QC_INFO(L"프레임      : {}x{}  영역 ({}, {}) ~ ({}, {})", result.frame.width,
          result.frame.height, result.frame.desktop_rect.left, result.frame.desktop_rect.top,
          result.frame.desktop_rect.right, result.frame.desktop_rect.bottom);

  if (result.backend == BackendKind::Gdi) {
    QC_WARN(L"GDI 폴백이 사용되었습니다. 하드웨어 가속 콘텐츠가 검게 나올 수 있습니다.");
  }

  // 실사용 경로 대표 측정: 전체가 아니라 "선택 영역만" 내린다. (성능예산 6.3-②)
  double region_readback_ms = -1.0;
  {
    const Rect& full = result.frame.desktop_rect;
    const int32_t sample_w = (std::min)(1280, full.Width());
    const int32_t sample_h = (std::min)(720, full.Height());
    const int32_t sample_x = full.left + (full.Width() - sample_w) / 2;
    const int32_t sample_y = full.top + (full.Height() - sample_h) / 2;
    const Rect sample_rect{sample_x, sample_y, sample_x + sample_w, sample_y + sample_h};

    CpuImage sample;
    Stopwatch watch;
    if (service.ExtractRegion(result, sample_rect, sample)) {
      region_readback_ms = watch.ElapsedMs();
    }
  }

  // 추출할 영역 결정
  Rect extract = args.target == TargetKind::Region ? args.region : result.frame.desktop_rect;

  CpuImage image;
  Stopwatch readback_watch;
  if (!service.ExtractRegion(result, extract, image)) {
    QC_ERROR(L"GPU→CPU 리드백 실패");
    return 5;
  }
  const double readback_ms = readback_watch.ElapsedMs();
  MakeOpaque(image);

  const ImageStats stats = AnalyzeImage(image);

  QC_INFO(L"");
  QC_INFO(L"=== 내용 분석 (가속 화면 캡처 검증) ===");
  QC_INFO(L"평균 밝기   : {:.1f} / 255", stats.average_luma);
  QC_INFO(L"검은 픽셀   : {:.1f} %", stats.black_ratio * 100.0);
  QC_INFO(L"색상 다양성 : 샘플 중 {} 종", stats.distinct_sample);
  if (stats.black_ratio > 0.98) {
    QC_ERROR(L"화면이 거의 전부 검습니다 — 가속 콘텐츠 캡처에 실패했을 가능성이 큽니다.");
  } else if (stats.distinct_sample < 4) {
    QC_WARN(L"색이 거의 단일합니다 — 캡처 대상이 비어 있는지 확인하세요.");
  } else {
    QC_INFO(L"정상적인 화면 내용이 캡처되었습니다.");
  }

  double encode_ms = 0.0;
  std::wstring saved_path;
  if (args.save) {
    saved_path = args.out_path;
    if (saved_path.empty()) {
      saved_path = std::format(L"quriCapture_{}.png", TimestampForFilename());
    }
    EncodeOptions encode;
    encode.format = FormatFromPath(saved_path);

    Stopwatch encode_watch;
    if (!SaveImage(image, saved_path, encode)) {
      QC_ERROR(L"저장 실패: {}", saved_path);
      return 6;
    }
    encode_ms = encode_watch.ElapsedMs();

    wchar_t full[MAX_PATH]{};
    if (GetFullPathNameW(saved_path.c_str(), MAX_PATH, full, nullptr) > 0) {
      saved_path = full;
    }
  }

  QC_INFO(L"");
  QC_INFO(L"=== 성능 (성능 예산 대비) ===");
  ReportBudget(L"사전 예열(초기화, 동기)", init_ms, 300.0);
  QC_INFO(L"  {:<28} {:8.2f} ms  (백그라운드 WGC 아이템 예열 잔여 대기)", L"예열 완료 대기",
          prewarm_wait_ms);
  ReportBudget(L"캡처 평균", total / args.repeat, 40.0);
  if (args.repeat > 1) {
    QC_INFO(L"  {:<28} 최소 {:.2f} ms / 최대 {:.2f} ms / {}회", L"캡처 분포", best, worst,
            args.repeat);
  }
  if (region_readback_ms >= 0.0) {
    ReportBudget(L"리드백(선택영역 1280x720)", region_readback_ms, 15.0);
  }
  QC_INFO(L"  {:<28} {:8.2f} ms  (전체 {}x{} — 저장용, 실사용 경로 아님)", L"리드백(전체 프레임)",
          readback_ms, result.frame.width, result.frame.height);
  if (args.save) {
    ReportBudget(L"PNG 인코딩(백그라운드 대상)", encode_ms, 200.0);
    QC_INFO(L"");
    QC_INFO(L"저장 완료: {}", saved_path);
    QC_INFO(L"이미지    : {}x{}  ({:.1f} MB 원본 픽셀)", image.width, image.height,
            static_cast<double>(image.pixels.size()) / (1024.0 * 1024.0));
  }

  LogShutdown();
  return 0;
}
