#include "app/App.h"

#include <mutex>

#include <shellapi.h>
#include <shlobj.h>

#include <psapi.h>

#include <algorithm>
#include <format>
#include <malloc.h>  // _heapmin

#include "app/AppIcon.h"
#include "app/AutoStart.h"
#include "app/Resource.h"
#include "app/Watchdog.h"
#include "common/Logger.h"
#include "common/Stopwatch.h"
#include "common/StringUtil.h"
#include "io/ClipboardWriter.h"
#include "io/FileNamer.h"
#include "io/ImageEncoder.h"
#include "ipc/IpcProtocol.h"

namespace qc {
namespace {

// 클래스 이름은 워치독도 알아야 한다(PID를 창으로 찾는다). 한곳에만 둔다.
constexpr const wchar_t* kWindowClass = kCaptureWindowClass;
constexpr UINT kTrayIconId = 1;
constexpr UINT kMsgTray = WM_APP + 1;
constexpr UINT kMsgSaveDone = WM_APP + 2;
constexpr UINT kMsgBindGpu = WM_APP + 3;
// 편집 프로세스가 설정값을 바꿨다 (lparam = 새 stroke_smoothing).
constexpr UINT kMsgPrefsUpdate = WM_APP + 4;
constexpr UINT_PTR kTimerDelayedCapture = 1;
constexpr UINT_PTR kTimerReleaseIdle = 2;

// 캡처가 끝나고 이만큼 지나면 GPU 자원을 반납한다.
//
// 오버레이 스왑체인(가상 데스크톱 2장)과 리드백 스테이징은 합쳐서 수십 MB다.
// 연속으로 캡처할 때마다 다시 만들면 느리고, 들고 있으면 상주 예산(6.2)을
// 넘긴다. 그래서 "잠깐은 들고 있다가 안 쓰면 놓는다"로 간다.
// 이 타이머는 캡처할 때만 걸리고 한 번 울리면 꺼지므로 유휴 CPU는 0이다.
constexpr UINT kIdleReleaseDelayMs = 15000;

// 반납 직후 다시 재어 보고, 아직 예산을 넘으면 몇 초 뒤 한 번 더 시도한다.
// GlobalFree(클립보드)나 저장 스레드의 버퍼 반납이 압축보다 늦게 끝나면
// 첫 번째 압축이 헛돌기 때문이다.
constexpr UINT kIdleRetryDelayMs = 4000;
constexpr int kIdleMaxRetries = 2;

// 유휴 메모리 예산(MB). 고정값이 아니라 데스크톱 크기에 비례한다.
//
// 캡처 한 번이면 데스크톱 한 장(5760x1200 = 26.4MB)이 GPU 텍스처와 리드백
// 버퍼로 오가고, 드라이버가 그중 일부를 자기 풀에 남긴다. 이건 설계 결함이
// 아니라 해상도의 함수이므로, 예산도 해상도를 따라가야 의미가 있다.
// 기준선 40MB는 D3D11 디바이스 + WGC 캡처 아이템의 실측 상주량이다.
//
// 편집 창은 이제 이 프로세스에 없다. 그림 네 벌(원본·D2D 비트맵·스왑체인·
// 내보내기 버퍼)을 들고 있던 몫이 통째로 빠졌으므로 예산에서도 뺐다 —
// 편집 중 메모리는 quriEditor.exe가 자기 몫으로 따로 진다.
double IdleBudgetMB(double pinned_mb) {
  const Rect desktop = VirtualDesktopRect();
  const double frame_mb =
      static_cast<double>(desktop.Width()) * desktop.Height() * 4.0 / (1024.0 * 1024.0);
  // 핀은 GDI로 그리므로 이미지 사본 한 벌이 전부다 — 배수를 두지 않는다.
  return 40.0 + frame_mb * 1.5 + pinned_mb;
}

enum Command : int {
  kCmdRegion = 1000,
  kCmdMonitor,
  kCmdAllMonitors,
  kCmdWindow,
  kCmdRepeat,
  kCmdDelay3,
  kCmdDelay5,
  kCmdDelay10,
  kCmdOpenFolder,
  kCmdOpenConfig,
  kCmdToggleClipboard,
  kCmdToggleSave,
  kCmdToggleMagnifier,
  kCmdExit,
  kCmdToggleEditor,  // 기존 ID를 밀지 않도록 끝에 붙인다
  kCmdToggleAutoStart,
  kCmdTogglePin,
  kCmdClosePins,
  kCmdHistory,
  kCmdSettings,
};

enum HotkeyId : int {
  kHotkeyRegion = 1,
  kHotkeyMonitor,
  kHotkeyWindow,
  kHotkeyRepeat,
};

// 현재 프로세스의 private 커밋(MB). 성능예산 6.2는 "권장"이 아니라 계약이므로
// 빌드마다 사람이 재지 않아도 로그에 남도록 앱이 스스로 찍는다.
double PrivateBytesMB() {
  PROCESS_MEMORY_COUNTERS_EX pmc{};
  pmc.cb = sizeof(pmc);
  if (!GetProcessMemoryInfo(GetCurrentProcess(),
                            reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc), sizeof(pmc))) {
    return 0.0;
  }
  return static_cast<double>(pmc.PrivateUsage) / (1024.0 * 1024.0);
}

// 중첩 호출을 막는다. 오버레이가 떠 있는 동안 단축키가 또 들어올 수 있다.
class BusyGuard {
 public:
  BusyGuard(bool& flag, HWND hwnd, int& retries) : flag_(flag), hwnd_(hwnd), retries_(retries) {
    flag_ = true;
    retries_ = 0;  // 새 캡처가 시작됐으니 반납 재시도 횟수도 새로 센다
  }
  ~BusyGuard() {
    flag_ = false;
    // 취소·실패를 포함해 캡처가 어떻게 끝나든 유휴 반납 타이머를 다시 건다.
    // 같은 ID로 SetTimer를 부르면 기존 타이머가 재설정되므로, 연속 캡처 중에는
    // 계속 미뤄지고 손을 뗀 뒤에야 울린다.
    if (hwnd_ != nullptr) {
      SetTimer(hwnd_, kTimerReleaseIdle, kIdleReleaseDelayMs, nullptr);
    }
  }
  BusyGuard(const BusyGuard&) = delete;
  BusyGuard& operator=(const BusyGuard&) = delete;

 private:
  bool& flag_;
  HWND hwnd_;
  int& retries_;
};

std::wstring LogFilePath() {
  PWSTR raw = nullptr;
  std::wstring path;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
    path = raw;
    path += L"\\quriCapture";
    EnsureDirectory(path);
    path += L"\\quriCapture.log";
  }
  if (raw != nullptr) {
    CoTaskMemFree(raw);
  }
  return path;
}

}  // namespace

// ---------------------------------------------------------------------------

int App::Run(HINSTANCE instance) {
  Stopwatch boot;

  LogInit(/*to_console=*/false, LogFilePath(), LogLevel::Info);
  QC_INFO(L"==== quriCapture 시작 ====");

  // 설정 파일이 아직 없으면 이번이 첫 실행이다. Load()는 그 사실을
  // 돌려주지 않으므로(없으면 기본값을 넣고 true) 먼저 보아 둔다.
  const bool first_run =
      GetFileAttributesW(Settings::ConfigPath().c_str()) == INVALID_FILE_ATTRIBUTES;
  settings_.Load();
  EnsureDirectory(settings_.save_directory);

  // 트레이에는 작은 쪽을 준다. 큰 아이콘을 넘기면 Windows가 줄여 그려서
  // .ico에 들어 있는 16px 전용 그림이 쓰이지 않는다.
  icon_ = AppIconLarge(instance);
  icon_small_ = AppIconSmall(instance);

  if (!CreateAppWindow(instance)) {
    return 1;
  }

  instance_ = instance;

  // D3D11 디바이스 생성이 시작 시간의 70%였다(실측 227/319ms). 성능예산 6.1의
  // 콜드 스타트는 "프로세스 시작 → 트레이 등록"까지이므로, 트레이가 뜨기 전에
  // GPU를 깨울 이유가 없다. 백그라운드로 돌리고 첫 캡처 직전에 기다린다.
  gpu_thread_ = std::thread([this]() { gpu_ok_ = service_.Initialize(); });

  settings_window_.Attach(
      instance, &settings_,
      [this]() {
        // 저장 폴더를 바꿨을 수 있으니 미리 만들어 둔다 — 첫 저장에서 실패하지 않게.
        EnsureDirectory(settings_.save_directory);
      },
      [this](bool visible) {
        // 설정 창에서 단축키를 누르는 동안 전역 단축키가 먼저 가로채면 그 키는
        // 영영 지정할 수 없다 (PrintScreen이 바로 그런 경우다). 창이 떠 있는
        // 동안만 비켜 주고, 닫힐 때 바뀐 설정으로 다시 등록한다.
        if (visible) {
          hotkeys_.UnregisterAll();
        } else {
          SetupHotkeys();
        }
      });

  history_.Initialize(20);
  history_window_.Attach(instance, &history_, [this](size_t index, HistoryAction action) {
    OnHistoryAction(index, action);
  });

  // 핀에서 누른 복사/저장도 앱의 평소 출력 경로를 그대로 탄다.
  pins_.Attach(instance, [this](const CpuImage& image, bool clipboard, bool file) {
    DeliverImage(image, L"핀", Outputs{clipboard, file, false, false});
  });

  // 단축키를 바꿔 놓고 툴팁만 PrintScreen이라고 적혀 있으면 거짓말이 된다.
  const std::wstring region_key =
      FormatHotkey(settings_.hotkey_region.modifiers, settings_.hotkey_region.key);
  tray_.Create(hwnd_, kMsgTray, kTrayIconId, icon_small_,
               region_key.empty() ? L"quriCapture"
                                  : (L"quriCapture — " + region_key + L"으로 영역 캡처").c_str());
  SetupHotkeys();
  saves_.Start(hwnd_, kMsgSaveDone);

  editor_.Attach(instance);
  // 편집 프로세스에서 돌아오는 설정 변경을 받는다. 받지 못해도(이름이 이미
  // 쓰이는 등) 캡처는 그대로 동작한다 — 편집 쪽이 알아서 직접 저장한다.
  prefs_server_.Start(AppPipeName(), [this](IpcMessage& message) {
    if (message.Type() != IpcType::PrefsUpdate) {
      return false;
    }
    // 파이프 스레드다. 설정을 여기서 건드리면 UI 스레드와 부딪친다.
    // 글만 한 칸짜리 상자에 놓고 깨운다.
    {
      std::lock_guard<std::mutex> lock(prefs_mutex_);
      pending_prefs_ = message.Text();
    }
    return PostMessageW(hwnd_, kMsgPrefsUpdate, 0,
                        static_cast<LPARAM>(message.header.value)) != FALSE;
  });

  // 워치독이 없으면 띄운다. 워치독이 우리를 띄웠으면 이미 떠 있으므로 아무
  // 일도 하지 않는다. 사용자가 quriCapture.exe를 직접 실행했을 때도 지켜지게
  // 하려는 것이다 — "항상 상주"가 어떻게 시작했는지에 따라 달라지면 곤란하다.
  // 디버깅하면서 죽여 보는 중이라면 --no-watchdog으로 끈다.
  if (!HasCommandLineSwitch(kArgNoWatchdog)) {
    EnsureWatchdogRunning();
    // 예전 버전이 자동 실행에 캡처 exe를 등록해 두었으면 워치독으로 바꾼다.
    MigrateAutoStartTarget();
    // 첫 실행이면 「Windows 시작 시 실행」을 켠 채로 시작한다. 트레이에
    // 상주하는 프로그램이 다음 로그인에 안 뜨면 단축키도 아이콘도 없는
    // 상태가 되고, 쓰는 사람 눈에는 설치가 안 된 것으로 보인다.
    // 우분투 판과 같은 판단이다(shared/qc-core 의 Settings 기본값).
    //
    // 첫 실행에만 한다. 끈 것을 다음 실행에 되살리면 안 되므로 설정
    // 파일을 여기서 남긴다 — 그러면 이 길로 두 번 오지 않는다.
    if (first_run) {
      if (!IsAutoStartEnabled() && SetAutoStartEnabled(true)) {
        QC_INFO(L"첫 실행 — 자동 실행을 켰습니다");
      }
      settings_.Save();  // 설정 파일을 남겨 이 길을 한 번으로 끝낸다
    }
  } else {
    QC_INFO(L"{} — 워치독을 띄우지 않습니다", kArgNoWatchdog);
  }

  const double startup_ms = boot.ElapsedMs();
  QC_INFO(L"시작 완료 — {:.1f} ms (예산 300 ms) / 상주 {:.1f} MB (기준선 40 MB)", startup_ms,
          PrivateBytesMB());

  // 트레이 아이콘이 잠깐 사라졌다 돌아온 이유를 모르면 불안하다. 워치독이
  // 다시 띄운 것이면 한 줄 알린다. "캡처 후 알림 표시"와는 상관없다 — 캡처
  // 결과가 아니라 프로그램 자체에 생긴 일이다. 다만 "모든 알림 끄기"는
  // 이것까지 덮는다. 그게 "모든"의 뜻이다.
  if (HasCommandLineSwitch(kArgRestarted)) {
    QC_WARN(L"워치독이 비정상 종료 뒤 다시 띄웠습니다");
    Notify(L"quriCapture 다시 시작됨",
           L"프로그램이 예기치 않게 종료되어 자동으로 다시 시작했습니다.", NIIF_WARNING);
  }

  // 메시지 루프가 돌기 시작하면 곧바로 GPU를 묶는다. 사용자를 기다리게 하지
  // 않으면서도 첫 캡처 때는 오버레이가 이미 준비돼 있게 하기 위함이다(6.3-①).
  PostMessageW(hwnd_, kMsgBindGpu, 0, 0);


  MSG message{};
  while (GetMessageW(&message, nullptr, 0, 0) > 0) {
    // 설정 창은 보통 창이라 탭 이동을 스스로 못 한다. 여기서 태워 준다.
    if (settings_window_.PreTranslate(&message)) {
      continue;
    }
    TranslateMessage(&message);
    DispatchMessageW(&message);
  }

  prefs_server_.Stop();
  saves_.Stop();
  if (gpu_thread_.joinable()) {
    gpu_thread_.join();  // 캡처 한 번 없이 끝나도 스레드는 정리한다
  }
  // 캐시 파일은 이번 실행에서만 쓰는 것이므로 나갈 때 치운다.
  history_.Shutdown();
  pins_.CloseAll();
  hotkeys_.UnregisterAll();
  tray_.Destroy();
  // 편집 프로세스는 건드리지 않는다. 우리가 끝난다고 편집하던 그림까지
  // 사라지면 프로세스를 나눈 의미가 없다 — 그쪽은 마지막 탭을 닫을 때 스스로
  // 끝난다.
  overlay_.Shutdown();
  service_.Shutdown();

  // 메시지 루프를 정상으로 빠져나왔다 = 일부러 끝낸 것이다. 강제 종료나
  // 크래시는 여기까지 오지 못하므로, 이 한 줄이 워치독에게는 "다시 띄우지
  // 말라"와 "다시 띄워라"를 가르는 유일한 기준이 된다.
  SignalIntentionalExit();

  QC_INFO(L"==== quriCapture 종료 ====");
  LogShutdown();
  return static_cast<int>(message.wParam);
}

bool App::CreateAppWindow(HINSTANCE instance) {
  WNDCLASSEXW wc{};
  wc.cbSize = sizeof(wc);
  wc.lpfnWndProc = &App::StaticWndProc;
  wc.hInstance = instance;
  wc.lpszClassName = kWindowClass;
  wc.hIcon = icon_;
  wc.hIconSm = icon_small_;
  if (RegisterClassExW(&wc) == 0) {
    QC_ERROR(L"앱 창 클래스 등록 실패 (오류 {})", GetLastError());
    return false;
  }

  // 보이지 않는 일반 창. 트레이·단축키·타이머 메시지를 받기 위한 것이고
  // 메시지 전용 창(HWND_MESSAGE)은 트레이 콜백에 쓸 수 없다.
  hwnd_ = CreateWindowExW(0, kWindowClass, L"quriCapture", WS_OVERLAPPED, 0, 0, 0, 0, nullptr,
                          nullptr, instance, this);
  if (hwnd_ == nullptr) {
    QC_ERROR(L"앱 창 생성 실패 (오류 {})", GetLastError());
    return false;
  }
  return true;
}

void App::SetupHotkeys() {
  // 단축키는 설정에서 온다. 꺼 둔 항목(key == 0)은 RegisterAll이 건너뛴다.
  const std::vector<HotkeyBinding> bindings{
      {kHotkeyRegion, settings_.hotkey_region.modifiers, settings_.hotkey_region.key,
       L"영역 캡처"},
      {kHotkeyMonitor, settings_.hotkey_monitor.modifiers, settings_.hotkey_monitor.key,
       L"전체 화면"},
      {kHotkeyWindow, settings_.hotkey_window.modifiers, settings_.hotkey_window.key,
       L"활성 창"},
      {kHotkeyRepeat, settings_.hotkey_repeat.modifiers, settings_.hotkey_repeat.key,
       L"직전 영역 다시"},
  };
  // 윈도우가 쥐고 있는 조합(Win+Shift+S 등)을 빼앗아 올지는 설정이 정한다.
  hotkeys_.SetGrabReserved(settings_.grab_reserved_hotkeys);
  hotkeys_.RegisterAll(hwnd_, bindings);

  if (!hotkeys_.Grabbed().empty()) {
    std::wstring taken;
    for (const auto& binding : hotkeys_.Grabbed()) {
      if (!taken.empty()) {
        taken += L", ";
      }
      taken += hotkeys_.DescribeBinding(binding);
    }
    Notify(L"단축키를 가로채고 있습니다",
           taken + L"\n원래 쓰던 앱(또는 윈도우 기본 도구) 대신 quriCapture가 받습니다.",
           NIIF_INFO);
  }

  // 등록에 실패하면 반드시 알려 준다. 설정 창에서 키를 바꾼 직후가 특히 중요하다 —
  // 조용히 실패하면 사용자는 자기가 지정한 키가 먹는 줄 알고 계속 누르게 된다.
  // Win+Shift+S처럼 윈도우가 이미 쥐고 있는 조합이 대표적이다.
  if (hotkeys_.Failures().empty()) {
    return;
  }
  std::wstring text;
  for (const auto& failed : hotkeys_.Failures()) {
    if (!text.empty()) {
      text += L", ";
    }
    text += hotkeys_.DescribeBinding(failed);
  }
  Notify(L"단축키를 등록하지 못했습니다",
         text + L"\n이미 다른 앱(또는 윈도우 자체)이 쓰고 있습니다. "
                L"트레이 아이콘으로는 그대로 캡처할 수 있습니다.",
         NIIF_WARNING);
}

LRESULT CALLBACK App::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  App* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<App*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<App*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }

  if (self != nullptr) {
    return self->HandleMessage(message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT App::HandleMessage(UINT message, WPARAM wparam, LPARAM lparam) {
  if (message == TrayIcon::TaskbarCreatedMessage()) {
    tray_.Recreate();
    return 0;
  }

  switch (message) {
    case kMsgTray: {
      const UINT event = LOWORD(lparam);
      if (event == WM_LBUTTONUP || event == NIN_SELECT) {
        CaptureRegion();
      } else if (event == WM_CONTEXTMENU || event == WM_RBUTTONUP) {
        ShowTrayMenu();
      }
      return 0;
    }

    case kMsgBindGpu:
      EnsureGpuReady();
      return 0;

    case kMsgPrefsUpdate: {
      // config.json을 쓰는 쪽은 이 프로세스 하나다. 편집 창은 설정의 복사본만
      // 들고 있으므로 거기서 직접 저장하게 두면 여기 것이 낡아지고, 다음에
      // 설정 창에서 확인을 누르는 순간 방금 맞춘 값이 예전 값으로 덮인다.
      std::wstring text;
      {
        std::lock_guard<std::mutex> lock(prefs_mutex_);
        text.swap(pending_prefs_);
      }
      if (text.empty()) {
        // 옛 형식(값 하나만 실려 온 전문). 다듬기만 받는다.
        const int smoothing = static_cast<int>(lparam);
        if (settings_.stroke_smoothing != smoothing) {
          settings_.stroke_smoothing = smoothing;
          settings_.Save();
        }
        return 0;
      }

      // "키=값" 줄 묶음. 담기지 않은 줄은 바꾸지 않은 것이므로 건드리지 않는다.
      auto split = [](const std::wstring& joined) {
        std::vector<std::wstring> items;
        size_t start = 0;
        while (start <= joined.size()) {
          const size_t comma = joined.find(L',', start);
          const size_t end = comma == std::wstring::npos ? joined.size() : comma;
          if (end > start) {
            items.push_back(joined.substr(start, end - start));
          }
          if (comma == std::wstring::npos) {
            break;
          }
          start = comma + 1;
        }
        return items;
      };

      bool changed = false;
      size_t pos = 0;
      while (pos < text.size()) {
        size_t line_end = text.find(L'\n', pos);
        if (line_end == std::wstring::npos) {
          line_end = text.size();
        }
        const std::wstring line = text.substr(pos, line_end - pos);
        pos = line_end + 1;

        const size_t eq = line.find(L'=');
        if (eq == std::wstring::npos) {
          continue;
        }
        const std::wstring key = line.substr(0, eq);
        const std::wstring value = line.substr(eq + 1);

        if (key == L"stroke_smoothing") {
          settings_.stroke_smoothing = _wtoi(value.c_str());
        } else if (key == L"stroke_thickness") {
          settings_.stroke_thickness = static_cast<float>(_wtof(value.c_str()));
        } else if (key == L"stroke_alpha") {
          settings_.stroke_alpha = _wtoi(value.c_str());
        } else if (key == L"palette") {
          settings_.palette = split(value);
        } else if (key == L"recent_colors") {
          settings_.recent_colors = split(value);
        } else {
          continue;
        }
        changed = true;
      }

      if (changed) {
        settings_.ApplyDefaults();
        settings_.Save();
        QC_INFO(L"편집 창에서 바꾼 설정을 저장했습니다");
      }
      return 0;
    }

    case kMsgSaveDone: {
      auto* result = reinterpret_cast<SaveResult*>(lparam);
      if (result != nullptr) {
        // 히스토리 캐시 쓰기는 사용자가 시킨 저장이 아니므로 알리지 않는다.
        const bool cache_write = history_.IsCachePath(result->path);
        if (result->ok && settings_.notify_on_capture && !cache_write) {
          const size_t slash = result->path.find_last_of(L'\\');
          const std::wstring name =
              slash == std::wstring::npos ? result->path : result->path.substr(slash + 1);
          Notify(L"quriCapture", pending_summary_ + L"\n저장: " + name, NIIF_NONE);
        } else if (!result->ok && !cache_write) {
          Notify(L"저장 실패", result->path, NIIF_ERROR);
        }
        delete result;
      }
      return 0;
    }

    case WM_HOTKEY: {
      switch (static_cast<int>(wparam)) {
        case kHotkeyRegion: CaptureRegion(); break;
        case kHotkeyMonitor: CaptureMonitorUnderCursor(); break;
        case kHotkeyWindow: CaptureActiveWindow(); break;
        case kHotkeyRepeat: RepeatLastRegion(); break;
        default: break;
      }
      return 0;
    }

    case WM_COMMAND:
      OnCommand(LOWORD(wparam));
      return 0;

    case WM_TIMER:
      if (wparam == kTimerDelayedCapture) {
        KillTimer(hwnd_, kTimerDelayedCapture);
        CaptureRegion();
      } else if (wparam == kTimerReleaseIdle) {
        KillTimer(hwnd_, kTimerReleaseIdle);  // 한 번만 울린다 (유휴 CPU 0)
        ReleaseIdleResources();
      }
      return 0;

    case WM_DESTROYCLIPBOARD:
      // 다른 앱이 클립보드를 가져갔다 = 우리가 올려 둔 비트맵이 해제됐다.
      // 전체 화면이면 그것만 28MB다. 힙에 남지 않게 반납 타이머를 짧게 건다.
      // GlobalFree가 끝날 시간을 주고 나서 압축해야 헛돌지 않는다.
      release_retries_ = 0;
      SetTimer(hwnd_, kTimerReleaseIdle, 3000, nullptr);
      return 0;

    case WM_DISPLAYCHANGE:
      QC_INFO(L"디스플레이 구성 변경 감지");
      service_.OnDisplayChanged();
      overlay_.RebuildForDisplayChange();
      return 0;

    // 앱이 조용히 사라지면 사용자는 물론이고 로그만 봐서도 영문을 알 수 없다.
    // 나가는 문마다 누가 밀었는지 적어 둔다.
    case WM_ENDSESSION:
    case WM_CLOSE:
      QC_INFO(L"종료 요청 — {}", message == WM_ENDSESSION ? L"세션 종료" : L"창 닫기");
      PostQuitMessage(0);
      return 0;

    case WM_DESTROY:
      QC_INFO(L"앱 창이 사라져 종료합니다");
      PostQuitMessage(0);
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd_, message, wparam, lparam);
}

void App::ShowTrayMenu() {
  HMENU menu = CreatePopupMenu();
  if (menu == nullptr) {
    return;
  }

  // 단축키 표기는 설정에서 가져온다. 여기에 글자로 박아 두면 사용자가 키를
  // 바꾼 순간 메뉴가 거짓말을 한다. 꺼 둔 항목(key == 0)은 아예 적지 않는다 —
  // 탭 뒤가 비어 있으면 메뉴에 빈 칸만 남는다.
  auto label = [](const wchar_t* text, const Hotkey& hotkey) {
    const std::wstring key = FormatHotkey(hotkey.modifiers, hotkey.key);
    return key.empty() ? std::wstring(text) : std::wstring(text) + L"\t" + key;
  };

  AppendMenuW(menu, MF_STRING, kCmdRegion, label(L"영역 캡처", settings_.hotkey_region).c_str());
  AppendMenuW(menu, MF_STRING, kCmdMonitor,
              label(L"전체 화면 (커서가 있는 모니터)", settings_.hotkey_monitor).c_str());
  AppendMenuW(menu, MF_STRING, kCmdAllMonitors, L"모든 모니터");
  AppendMenuW(menu, MF_STRING, kCmdWindow, label(L"활성 창", settings_.hotkey_window).c_str());
  AppendMenuW(menu, last_region_.IsEmpty() ? (MF_STRING | MF_GRAYED) : MF_STRING, kCmdRepeat,
              label(L"직전 영역 다시", settings_.hotkey_repeat).c_str());

  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);

  HMENU delay_menu = CreatePopupMenu();
  AppendMenuW(delay_menu, MF_STRING, kCmdDelay3, L"3초 후");
  AppendMenuW(delay_menu, MF_STRING, kCmdDelay5, L"5초 후");
  AppendMenuW(delay_menu, MF_STRING, kCmdDelay10, L"10초 후");
  AppendMenuW(menu, MF_POPUP, reinterpret_cast<UINT_PTR>(delay_menu), L"지연 캡처");

  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);

  AppendMenuW(menu, MF_STRING | (settings_.copy_to_clipboard ? MF_CHECKED : 0),
              kCmdToggleClipboard, L"클립보드에 복사");
  AppendMenuW(menu, MF_STRING | (settings_.save_to_file ? MF_CHECKED : 0), kCmdToggleSave,
              L"파일로 저장");
  AppendMenuW(menu, MF_STRING | (settings_.show_magnifier ? MF_CHECKED : 0), kCmdToggleMagnifier,
              L"돋보기 표시");
  AppendMenuW(menu, MF_STRING | (settings_.open_editor ? MF_CHECKED : 0), kCmdToggleEditor,
              L"캡처 후 편집 창 열기");
  AppendMenuW(menu, MF_STRING | (settings_.pin_capture ? MF_CHECKED : 0), kCmdTogglePin,
              L"캡처를 화면에 고정");
  AppendMenuW(menu, pins_.Count() > 0 ? MF_STRING : (MF_STRING | MF_GRAYED), kCmdClosePins,
              L"고정한 핀 모두 닫기");
  AppendMenuW(menu, MF_STRING | (IsAutoStartEnabled() ? MF_CHECKED : 0), kCmdToggleAutoStart,
              L"Windows 시작 시 실행");

  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  AppendMenuW(menu, MF_STRING, kCmdHistory, L"최근 캡처…");
  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  AppendMenuW(menu, MF_STRING, kCmdOpenFolder, L"저장 폴더 열기");
  AppendMenuW(menu, MF_STRING, kCmdSettings, L"설정…");
  AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  AppendMenuW(menu, MF_STRING, kCmdExit, L"종료");

  POINT cursor{};
  GetCursorPos(&cursor);

  // 메뉴 바깥을 눌렀을 때 제대로 닫히게 하는 고전적인 처리
  SetForegroundWindow(hwnd_);
  TrackPopupMenuEx(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, cursor.x, cursor.y, hwnd_, nullptr);
  PostMessageW(hwnd_, WM_NULL, 0, 0);

  DestroyMenu(delay_menu);
  DestroyMenu(menu);
}

void App::OnCommand(int command) {
  switch (command) {
    case kCmdRegion: CaptureRegion(); break;
    case kCmdMonitor: CaptureMonitorUnderCursor(); break;
    case kCmdAllMonitors: CaptureAllMonitors(); break;
    case kCmdWindow: CaptureActiveWindow(); break;
    case kCmdRepeat: RepeatLastRegion(); break;

    case kCmdDelay3:
    case kCmdDelay5:
    case kCmdDelay10: {
      const UINT seconds = command == kCmdDelay3 ? 3u : (command == kCmdDelay5 ? 5u : 10u);
      SetTimer(hwnd_, kTimerDelayedCapture, seconds * 1000, nullptr);
      Notify(L"지연 캡처", std::format(L"{}초 후 영역 선택이 시작됩니다.", seconds), NIIF_NONE);
      break;
    }

    case kCmdToggleClipboard:
      settings_.copy_to_clipboard = !settings_.copy_to_clipboard;
      settings_.Save();
      break;
    case kCmdToggleSave:
      settings_.save_to_file = !settings_.save_to_file;
      settings_.Save();
      break;
    case kCmdToggleMagnifier:
      settings_.show_magnifier = !settings_.show_magnifier;
      settings_.Save();
      break;
    case kCmdToggleEditor:
      settings_.open_editor = !settings_.open_editor;
      settings_.Save();
      break;
    case kCmdTogglePin:
      settings_.pin_capture = !settings_.pin_capture;
      settings_.Save();
      break;
    case kCmdClosePins:
      pins_.CloseAll();
      break;
    case kCmdHistory:
      history_window_.Show();
      break;
    case kCmdSettings:
      settings_window_.Show();
      break;

    case kCmdToggleAutoStart:
      // 레지스트리가 사실상의 저장소다. settings_에 따로 들고 있으면 둘이 어긋난다.
      SetAutoStartEnabled(!IsAutoStartEnabled());
      break;

    case kCmdOpenFolder:
      EnsureDirectory(settings_.save_directory);
      OpenPath(settings_.save_directory);
      break;
    case kCmdOpenConfig:
      settings_.Save();  // 파일이 없으면 먼저 만들어 준다
      OpenPath(Settings::ConfigPath());
      break;

    case kCmdExit:
      QC_INFO(L"트레이 메뉴에서 종료를 골랐습니다");
      PostQuitMessage(0);
      break;

    default:
      break;
  }
}

CaptureOptions App::MakeOptions() const {
  CaptureOptions options;
  options.include_cursor = settings_.include_cursor;
  options.show_capture_border = settings_.show_capture_border;
  return options;
}

// ---------------------------------------------------------------------------
// 유휴 자원 반납
// ---------------------------------------------------------------------------

void App::ReleaseIdleResources() {
  if (busy_ || overlay_.IsActive()) {
    return;  // 아직 쓰는 중이면 다음 기회에 (BusyGuard가 타이머를 다시 건다)
  }

  // ① 오버레이 스왑체인 — 가상 데스크톱 크기 백버퍼 2장이라 제일 크다.
  overlay_.ReleaseRenderer();
  // ② 리드백 스테이징 풀 — 한 번 커지면 스스로 줄지 않는다.
  service_.D3D().ReleaseStagingPool();
  // ③ D3D11은 참조가 끊겨도 파괴를 미룬다. 여기서 실제로 반납시킨다.
  service_.D3D().ReleaseDeferredResources();

  // ④ CRT 힙의 free 리스트를 OS로 돌려준다. 저장 큐가 쓰던 수십 MB짜리
  //    픽셀 버퍼는 free 되어도 힙에 남아 커밋으로 잡힌다.
  _heapmin();
  // 클립보드에 올렸던 비트맵은 GlobalAlloc이라 CRT 힙이 아니라 프로세스 힙에
  // 있다. _heapmin이 닿지 않으므로 이쪽도 따로 정리한다.
  HeapCompact(GetProcessHeap(), 0);

  // ⑤ 작업 집합을 비운다. 트레이에서 대기하는 동안은 어차피 쓰지 않으므로
  //    물리 메모리를 쥐고 있을 이유가 없다. 다음 캡처 때 폴트로 돌아온다.
  SetProcessWorkingSetSize(GetCurrentProcess(), static_cast<SIZE_T>(-1),
                           static_cast<SIZE_T>(-1));

  pins_.Prune();  // 닫힌 핀의 껍데기는 예산 계산 전에 치운다

  const double after_mb = PrivateBytesMB();
  const double budget_mb =
      IdleBudgetMB(static_cast<double>(pins_.ImageBytes()) / (1024.0 * 1024.0));
  if (after_mb > budget_mb && release_retries_ < kIdleMaxRetries) {
    ++release_retries_;
    SetTimer(hwnd_, kTimerReleaseIdle, kIdleRetryDelayMs, nullptr);
    QC_INFO(L"유휴 자원 반납 — {:.1f} MB (예산 {:.0f} MB 초과, {}초 뒤 재시도 {}/{})", after_mb,
            budget_mb, kIdleRetryDelayMs / 1000, release_retries_, kIdleMaxRetries);
    return;
  }
  release_retries_ = 0;
  QC_INFO(L"유휴 자원 반납 완료 — {:.1f} MB (예산 {:.0f} MB){}", after_mb, budget_mb,
          after_mb > budget_mb ? L" ⚠ 예산 초과" : L"");
}

// ---------------------------------------------------------------------------
// 캡처 동작
// ---------------------------------------------------------------------------

void App::CaptureRegion() {
  if (busy_ || overlay_.IsActive() || !EnsureGpuReady()) {
    return;
  }
  BusyGuard guard(busy_, hwnd_, release_retries_);

  Stopwatch watch;
  CaptureResult frozen;
  if (!service_.CaptureVirtualDesktop(MakeOptions(), frozen)) {
    QC_ERROR(L"가상 데스크톱 캡처 실패 — 백엔드가 모두 거절했습니다");
    Notify(L"캡처 실패", L"화면을 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }
  const double capture_ms = watch.ElapsedMs();

  const auto selection = overlay_.Run(service_, frozen, settings_);
  QC_INFO(L"오버레이 호출까지 {:.1f} ms (캡처 {:.1f} ms)", watch.ElapsedMs(), capture_ms);

  if (!selection.confirmed || selection.region.IsEmpty()) {
    // 여기서 말없이 돌아가면 "캡처했는데 아무 일도 안 일어난다"가 되고,
    // 로그만 봐서는 취소인지 실패인지 가릴 수 없다.
    QC_INFO(L"영역 캡처 중단 — 확정 {}, 영역 {}×{}", selection.confirmed,
            selection.region.Width(), selection.region.Height());
    return;
  }

  CpuImage image;
  if (!service_.ExtractRegion(frozen, selection.region, image)) {
    QC_ERROR(L"선택 영역 추출 실패 — ({},{}) {}×{}", selection.region.left, selection.region.top,
             selection.region.Width(), selection.region.Height());
    Notify(L"캡처 실패", L"선택 영역을 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }
  last_region_ = selection.region;
  Deliver(std::move(image), L"영역 캡처");
}

void App::CaptureMonitorUnderCursor() {
  if (busy_ || overlay_.IsActive() || !EnsureGpuReady()) {
    return;
  }
  BusyGuard guard(busy_, hwnd_, release_retries_);

  POINT cursor{};
  GetCursorPos(&cursor);
  HMONITOR monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);

  CaptureResult result;
  if (!service_.CaptureMonitor(monitor, MakeOptions(), result)) {
    Notify(L"캡처 실패", L"모니터를 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }

  CpuImage image;
  if (!service_.ExtractRegion(result, result.frame.desktop_rect, image)) {
    return;
  }
  Deliver(std::move(image), L"전체 화면");
}

void App::CaptureAllMonitors() {
  if (busy_ || overlay_.IsActive() || !EnsureGpuReady()) {
    return;
  }
  BusyGuard guard(busy_, hwnd_, release_retries_);

  CaptureResult result;
  if (!service_.CaptureVirtualDesktop(MakeOptions(), result)) {
    Notify(L"캡처 실패", L"화면을 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }

  CpuImage image;
  if (!service_.ExtractRegion(result, result.frame.desktop_rect, image)) {
    return;
  }
  Deliver(std::move(image), L"모든 모니터");
}

void App::CaptureActiveWindow() {
  if (busy_ || overlay_.IsActive() || !EnsureGpuReady()) {
    return;
  }
  BusyGuard guard(busy_, hwnd_, release_retries_);

  HWND target = GetForegroundWindow();
  if (target == nullptr || target == hwnd_) {
    Notify(L"캡처 실패", L"활성 창을 찾지 못했습니다.", NIIF_WARNING);
    return;
  }

  CaptureResult result;
  if (!service_.CaptureWindow(target, MakeOptions(), result)) {
    Notify(L"캡처 실패", L"창을 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }

  CpuImage image;
  if (!service_.ExtractRegion(result, result.frame.desktop_rect, image)) {
    return;
  }
  Deliver(std::move(image), L"활성 창");
}

void App::RepeatLastRegion() {
  if (busy_ || overlay_.IsActive() || last_region_.IsEmpty() || !EnsureGpuReady()) {
    return;
  }
  BusyGuard guard(busy_, hwnd_, release_retries_);

  CaptureResult result;
  if (!service_.CaptureRegion(last_region_, MakeOptions(), result)) {
    Notify(L"캡처 실패", L"화면을 가져오지 못했습니다.", NIIF_ERROR);
    return;
  }

  CpuImage image;
  if (!service_.ExtractRegion(result, last_region_, image)) {
    return;
  }
  Deliver(std::move(image), L"직전 영역");
}

// ---------------------------------------------------------------------------

void App::Deliver(CpuImage image, const std::wstring& what) {
  if (!image.IsValid()) {
    QC_WARN(L"{}: 이미지가 비어 있어 내보내지 않습니다", what);
    return;
  }
  QC_INFO(L"{} {}×{} — 편집창 {}, 클립보드 {}, 파일 {}", what, image.width, image.height,
          settings_.open_editor, settings_.copy_to_clipboard, settings_.save_to_file);
  MakeOpaque(image);

  // 편집 모드면 편집 프로세스로 넘긴다. 다만 넘겼다고 해서 출력 설정이 꺼지는
  // 것은 아니다 — "캡처를 파일로 저장"이 켜져 있으면 찍은 그대로를 저장
  // 폴더에 보관한다. 편집 창을 띄우는 것과 원본을 남기는 것은 다른 일이고,
  // 켜 둔 설정이 편집 모드에서만 조용히 무시되면 그건 설정이 아니라 함정이다.
  //
  // 클립보드는 넣지 않는다. 파일은 쌓이기만 하지만 클립보드는 들어 있던 것을
  // 밀어낸다 — 편집하려고 띄워 놓은 창을 두고 무심코 붙여 넣으면 주석이 없는
  // 원본이 들어간다. 편집 모드에서 클립보드에 넣는 시점은 편집 창의 Ctrl+C다.
  if (settings_.open_editor) {
    if (editor_.Open(image, what)) {
      const uint32_t width = image.width;
      const uint32_t height = image.height;
      // 핀도 찍은 그대로를 띄운다. 편집 결과는 저쪽 프로세스 안에 있고,
      // 그것을 받아 오려면 수십 MB를 되돌려 받아야 한다.
      DeliverImage(std::move(image), what,
                   Outputs{/*clipboard=*/false, settings_.save_to_file, settings_.pin_capture,
                           /*history=*/true});
      tray_.SetTooltip(std::format(L"quriCapture — {} {}×{} · 편집 중", what, width, height));
      return;
    }
    // 편집 프로세스를 띄우지 못했다. 전송은 저쪽이 다 받은 뒤에야 성공으로
    // 돌아오므로, 여기까지 왔다는 건 이미지가 아직 우리 손에 그대로 있다는
    // 뜻이다. 평소대로 내보낸다 — 캡처를 잃는 것보다 낫다.
    QC_WARN(L"편집 프로세스로 넘기지 못해 바로 내보냅니다");
  }

  DeliverImage(std::move(image), what,
               Outputs{settings_.copy_to_clipboard, settings_.save_to_file,
                       settings_.pin_capture, true});
}

// 캡처 한 장을 실제로 내보낸다. 편집 모드든 아니든 이 길 하나로 모인다.
//
// 편집 모드에서 히스토리에 남는 것은 "편집 결과"가 아니라 "찍은 그대로"다.
// 편집 창이 따로 떨어진 프로세스가 된 뒤로 무엇을 어떻게 고쳤는지 이쪽에서
// 알 길이 없고, 알자고 수십 MB를 되돌려 받을 일도 아니다. 오히려 원본이
// 남는 편이 낫다 — 목록에서 다시 꺼내면 손대기 전 상태에서 시작한다.
//
// outputs.file이 꺼져 있으면 히스토리 캐시에만 PNG 한 벌을 써 둔다
// (프로그램을 끄면 지워진다). 켜져 있으면 저장 폴더의 그 파일을 가리킨다.
void App::DeliverImage(CpuImage image, const std::wstring& what, const Outputs& outputs,
                       const std::wstring& explicit_path) {
  if (!image.IsValid()) {
    return;
  }
  MakeOpaque(image);

  // 핀은 사본을 들고 간다. 아래에서 이미지를 저장 워커로 넘겨 버리므로
  // 여기서 먼저 떠 놓아야 한다.
  if (outputs.pin) {
    pins_.Pin(image);
  }

  bool copied = false;
  if (outputs.clipboard) {
    copied = CopyImageToClipboard(image, hwnd_);
  }

  pending_summary_ = std::format(L"{} {}×{}{}", what, image.width, image.height,
                                 copied ? L" · 클립보드 복사됨" : L"");

  EncodeOptions options;
  options.format = settings_.format;
  options.jpeg_quality = settings_.jpeg_quality;
  std::wstring path;
  if (outputs.file) {
    if (explicit_path.empty()) {
      path = BuildCapturePath(settings_.save_directory, settings_.filename_template,
                              settings_.format);
    } else {
      // 사용자가 대화상자에서 직접 고른 경로다. 형식도 그 확장자를 따른다 —
      // .jpg라고 적어 놓고 PNG가 들어 있으면 나중에 아무도 영문을 모른다.
      path = explicit_path;
      options.format = FormatFromPath(path);
    }
  }

  // 히스토리는 썸네일만 메모리에 두고 원본은 파일을 가리킨다. 파일로
  // 저장하는 중이면 그 파일을, 아니면 캐시에 쓸 경로를 돌려받는다.
  std::wstring cache_path;
  if (outputs.history) {
    cache_path = history_.Add(image, path);
    history_window_.Refresh();
  }

  if (outputs.file) {
    // 인코딩은 워커로 넘긴다 — UI를 막지 않는다 (성능예산 6.3-③)
    saves_.Enqueue(std::move(image), path, options);
  } else {
    if (settings_.notify_on_capture) {
      Notify(L"quriCapture", pending_summary_, NIIF_NONE);
    }
    if (!cache_path.empty()) {
      // 히스토리 캐시는 늘 PNG다 — 되돌릴 수 없는 손실을 남기지 않는다.
      saves_.Enqueue(std::move(image), cache_path, EncodeOptions{});
    }
  }

  tray_.SetTooltip(L"quriCapture — " + pending_summary_);
}

bool App::EnsureGpuReady() {
  if (gpu_bound_) {
    return gpu_ok_;
  }

  Stopwatch wait;
  if (gpu_thread_.joinable()) {
    gpu_thread_.join();  // 아직 끝나지 않았으면 여기서 기다린다
  }
  gpu_bound_ = true;
  const double waited_ms = wait.ElapsedMs();

  if (!gpu_ok_) {
    MessageBoxW(nullptr, L"그래픽 장치를 초기화하지 못했습니다.\nquriCapture를 시작할 수 없습니다.",
                L"quriCapture", MB_ICONERROR | MB_OK);
    PostQuitMessage(2);
    return false;
  }

  if (!overlay_.Initialize(service_.D3D())) {
    QC_ERROR(L"오버레이 초기화 실패");
    gpu_ok_ = false;
    return false;
  }

  // 편집 창은 이제 이 프로세스에 없다. D2D 자원도 스왑체인도 전부
  // quriEditor.exe 쪽 몫이므로 여기서 걸어 줄 것이 없다.

  QC_INFO(L"GPU 준비 완료 (대기 {:.1f} ms)", waited_ms);
  return true;
}

void App::OnHistoryAction(size_t index, HistoryAction action) {
  if (index >= history_.Count()) {
    return;
  }

  if (action == HistoryAction::Delete) {
    history_.Remove(index);
    history_window_.Refresh();
    return;
  }

  if (action == HistoryAction::OpenFolder) {
    const std::wstring& path = history_.Entries()[index].path;
    if (!path.empty()) {
      // 탐색기에서 그 파일을 고른 채로 연다.
      ShellExecuteW(nullptr, L"open", L"explorer.exe", (L"/select,\"" + path + L"\"").c_str(),
                    nullptr, SW_SHOWNORMAL);
    }
    return;
  }

  CpuImage image;
  if (!history_.Load(index, image)) {
    Notify(L"히스토리", L"원본 파일을 읽지 못했습니다. 옮겼거나 지워졌을 수 있습니다.",
           NIIF_WARNING);
    return;
  }

  switch (action) {
    case HistoryAction::Edit:
      if (!editor_.Open(image, L"히스토리")) {
        QC_WARN(L"히스토리 항목을 편집 창에서 열지 못했습니다");
        Notify(L"편집 창", L"편집 프로세스를 띄우지 못했습니다.", NIIF_ERROR);
      }
      break;
    case HistoryAction::Copy:
      // 히스토리에서 꺼낸 것은 다시 히스토리에 넣지 않는다 — 같은 그림이 쌓인다.
      DeliverImage(std::move(image), L"히스토리", Outputs{true, false, false, false});
      break;
    case HistoryAction::Save:
      DeliverImage(std::move(image), L"히스토리", Outputs{false, true, false, false});
      break;
    case HistoryAction::Pin:
      pins_.Pin(image);
      break;
    default:
      break;
  }
}

// 이 프로그램이 띄우는 트레이 풍선은 전부 여기를 지난다. "모든 알림 끄기"를
// 한 군데에서 막을 수 있는 이유다 — 호출부를 스무 곳 넘게 고치고 그중 하나를
// 빠뜨리는 대신, 나가는 문을 하나로 둔다.
//
// 실패 알림까지 함께 막힌다. 끄겠다고 한 사람에게 "이건 중요하니까요" 하며
// 풍선을 띄우면 설정을 켜 둔 의미가 없다. 대신 막은 알림은 로그에 그대로
// 남긴다 — 기본 로그 수준(Info)에 걸리도록 Info로 쓴다. 발표가 끝난 뒤에
// 왜 캡처가 안 됐는지 되짚을 수 있어야 한다.
void App::Notify(const std::wstring& title, const std::wstring& text, DWORD flags) {
  if (settings_.mute_notifications) {
    // 줄바꿈이 섞여 있으면 로그 한 줄이 두 줄이 된다. 공백으로 펴서 적는다.
    std::wstring flat = text;
    std::replace(flat.begin(), flat.end(), L'\n', L' ');
    QC_INFO(L"알림 생략(모든 알림 끄기) — {}: {}", title, flat);
    return;
  }
  tray_.ShowBalloon(title, text, flags);
}

void App::OpenPath(const std::wstring& path) {
  ShellExecuteW(nullptr, L"open", path.c_str(), nullptr, nullptr, SW_SHOWNORMAL);
}

}  // namespace qc
