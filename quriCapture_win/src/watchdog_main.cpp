#include <windows.h>

#include <shlobj.h>

#include <algorithm>
#include <format>
#include <string>

#include "app/Watchdog.h"
#include "common/Logger.h"
#include "io/FileNamer.h"

// ---------------------------------------------------------------------------
// quriWatchdog.exe — 캡처 본체가 항상 떠 있게 지킨다.
//
// 하는 일은 하나다. quriCapture.exe를 띄우고, 그 프로세스가 끝나기를 기다리고,
// 일부러 끝낸 것이 아니면 잠시 뒤 다시 띄운다. 창도 트레이 아이콘도 없고,
// 기다리는 동안은 커널이 재워 두므로 CPU를 쓰지 않는다(유휴 비용 0 — 6.3-④).
//
// 왜 필요한가. 캡처 쪽은 저수준 키보드 후크와 DXGI/WinRT 캡처처럼 드라이버
// 경계를 직접 건드리는 코드를 들고 있어서, 드물게 통째로 사라지는 일이 있다.
// 트레이에 상주하는 프로그램이 조용히 없어지면 사용자는 단축키를 눌러 보고
// 나서야 알게 된다 — 그전까지는 "캡처가 안 되네" 하고 있을 뿐이다.
//
// 일부러 끝낸 것(트레이 메뉴의 종료, 로그오프)과 비정상 종료를 가르는 방법은
// src/app/Watchdog.h의 IntentionalExitEventName()에 적어 두었다.
// ---------------------------------------------------------------------------

namespace {

// 죽은 것을 보고 이만큼 쉬었다가 다시 띄운다.
//
// 0으로 두면 안 된다. 드라이버 리셋처럼 원인이 아직 가시지 않은 상태에서
// 곧바로 다시 띄우면 같은 자리에서 또 넘어진다. 사용자가 "없어졌다"고
// 느끼기 전에는 돌아와야 하므로 3초로 잡았다.
constexpr DWORD kRestartDelayMs = 3000;

// 뜬 지 이 시간 안에 죽으면 "바로 죽었다"로 센다.
constexpr ULONGLONG kQuickFailMs = 20000;

// 바로 죽는 일이 이만큼 이어지면 간격을 늘린다. 고칠 수 없는 이유로(그래픽
// 장치 초기화 실패 같은) 계속 넘어지는 중인데 3초마다 다시 띄우면, 고쳐지지도
// 않으면서 로그와 CPU만 먹는다.
constexpr int kBackoffAfter = 3;
constexpr DWORD kMaxDelayMs = 60000;

// 캡처가 떠 있다는데(뮤텍스는 있는데) 창을 아직 못 찾을 때 이만큼 기다려 본다.
// 막 시작하는 중이거나 막 끝나는 중이다.
constexpr DWORD kWindowWaitMs = 5000;
constexpr DWORD kPollIntervalMs = 50;

std::wstring LogFilePath() {
  PWSTR raw = nullptr;
  std::wstring path;
  if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &raw)) && raw) {
    path = raw;
    path += L"\\quriCapture";
    qc::EnsureDirectory(path);
    // 세 프로세스가 각자 다른 파일에 쓴다. 한 파일을 같이 열면 줄이 섞이고,
    // 한쪽이 잠그면 다른 쪽 로그가 통째로 사라진다.
    path += L"\\quriWatchdog.log";
  }
  if (raw != nullptr) {
    CoTaskMemFree(raw);
  }
  return path;
}

// 이미 돌고 있는 캡처 프로세스에 붙는다. 워치독을 나중에 켰거나, 사용자가
// quriCapture.exe를 직접 실행한 경우다. 여기서 또 띄우면 두 번째 인스턴스가
// 곧바로 물러나는 헛걸음이 된다.
HANDLE OpenRunningCapture() {
  const ULONGLONG deadline = GetTickCount64() + kWindowWaitMs;
  for (;;) {
    HWND window = FindWindowW(qc::kCaptureWindowClass, nullptr);
    if (window != nullptr) {
      DWORD pid = 0;
      GetWindowThreadProcessId(window, &pid);
      if (pid != 0) {
        HANDLE process =
            OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (process != nullptr) {
          QC_INFO(L"이미 돌고 있는 캡처에 붙었습니다 (PID {})", pid);
          return process;
        }
      }
    }
    if (!qc::IsCaptureRunning() || GetTickCount64() >= deadline) {
      return nullptr;
    }
    Sleep(kPollIntervalMs);
  }
}

}  // namespace

int APIENTRY wWinMain(_In_ HINSTANCE, _In_opt_ HINSTANCE, _In_ LPWSTR, _In_ int) {
  // 워치독이 둘이면 캡처도 둘이 된다. 먼저 잡은 쪽만 산다.
  HANDLE single = CreateMutexW(nullptr, TRUE, qc::WatchdogMutexName().c_str());
  if (single != nullptr && GetLastError() == ERROR_ALREADY_EXISTS) {
    CloseHandle(single);
    return 0;
  }

  qc::LogInit(/*to_console=*/false, LogFilePath(), qc::LogLevel::Info);
  QC_INFO(L"==== quriWatchdog 시작 (PID {}) ====", GetCurrentProcessId());

  // 정상 종료 신호용 이벤트는 워치독이 만든다 — 수동 리셋이라 한 번 서면
  // 우리가 내리기 전까지 서 있다. 캡처는 이걸 열어서 세우기만 한다.
  HANDLE quit_event =
      CreateEventW(nullptr, TRUE, FALSE, qc::IntentionalExitEventName().c_str());
  if (quit_event == nullptr) {
    QC_ERROR(L"종료 신호 이벤트를 만들지 못했습니다 (오류 {})", GetLastError());
    if (single != nullptr) {
      ReleaseMutex(single);
      CloseHandle(single);
    }
    return 1;
  }

  int quick_failures = 0;
  bool first_round = true;
  int exit_code = 0;

  for (;;) {
    if (WaitForSingleObject(quit_event, 0) == WAIT_OBJECT_0) {
      break;
    }

    HANDLE child = nullptr;

    if (qc::IsCaptureRunning()) {
      child = OpenRunningCapture();
      if (child == nullptr) {
        // 뮤텍스는 있는데 창을 못 찾았다. 막 끝나는 중이었을 수 있으니
        // 한 박자 쉬고 처음부터 다시 본다.
        QC_WARN(L"캡처가 떠 있다는데 창을 찾지 못했습니다. 다시 확인합니다");
        if (WaitForSingleObject(quit_event, kRestartDelayMs) == WAIT_OBJECT_0) {
          break;
        }
        continue;
      }
    } else {
      // 비정상 종료 뒤 다시 띄우는 것이면 캡처가 사용자에게 한 줄 알린다.
      // 트레이 아이콘이 잠깐 사라졌다 돌아온 이유를 모르면 불안하다.
      const std::wstring args = first_round ? std::wstring{} : std::wstring(qc::kArgRestarted);
      qc::LaunchResult launched = qc::LaunchSibling(qc::kCaptureExeName, args,
                                                    /*keep_handle=*/true);
      if (!launched.ok) {
        ++quick_failures;
        const DWORD delay = quick_failures >= kBackoffAfter ? kMaxDelayMs : kRestartDelayMs;
        QC_ERROR(L"캡처를 띄우지 못했습니다. {} 초 뒤 다시 시도합니다", delay / 1000);
        if (WaitForSingleObject(quit_event, delay) == WAIT_OBJECT_0) {
          break;
        }
        continue;
      }
      child = launched.process;
    }

    first_round = false;
    const ULONGLONG started = GetTickCount64();

    WaitForSingleObject(child, INFINITE);

    DWORD code = 0;
    GetExitCodeProcess(child, &code);
    CloseHandle(child);
    const ULONGLONG lived_ms = GetTickCount64() - started;

    if (WaitForSingleObject(quit_event, 0) == WAIT_OBJECT_0) {
      QC_INFO(L"정상 종료 신호를 받았습니다 (종료 코드 {}). 다시 띄우지 않습니다", code);
      exit_code = static_cast<int>(code);
      break;
    }

    // 여기부터는 비정상 종료다 — 강제 종료, 크래시, 또는 메시지 루프를
    // 빠져나오지 못하고 사라진 경우.
    if (lived_ms < kQuickFailMs) {
      ++quick_failures;
    } else {
      quick_failures = 0;
    }

    DWORD delay = kRestartDelayMs;
    if (quick_failures >= kBackoffAfter) {
      // 문턱에 닿는 그 회차부터 실제로 늘어나야 한다. 0부터 세면 "간격을
      // 늘렸습니다"라고 적어 놓고 간격은 그대로인 로그가 남는다.
      const int steps = (std::min)(quick_failures - kBackoffAfter + 1, 5);
      delay = (std::min)(kMaxDelayMs, kRestartDelayMs << steps);
    }

    QC_WARN(L"캡처가 비정상 종료했습니다 (코드 0x{:08X}, {:.1f}초 동안 떠 있었음). "
            L"{:.1f}초 뒤 다시 띄웁니다{}",
            code, static_cast<double>(lived_ms) / 1000.0, static_cast<double>(delay) / 1000.0,
            quick_failures >= kBackoffAfter
                ? std::format(L" (연속 {}회 즉시 종료 — 간격을 늘렸습니다)", quick_failures)
                : std::wstring{});

    if (WaitForSingleObject(quit_event, delay) == WAIT_OBJECT_0) {
      break;
    }
  }

  QC_INFO(L"==== quriWatchdog 종료 ====");
  qc::LogShutdown();

  CloseHandle(quit_event);
  if (single != nullptr) {
    ReleaseMutex(single);
    CloseHandle(single);
  }
  return exit_code;
}
