#include "app/Watchdog.h"

#include <vector>

#include "common/Logger.h"

namespace qc {
namespace {

std::wstring ModuleDirectory() {
  std::vector<wchar_t> buffer(MAX_PATH);
  for (;;) {
    const DWORD length = GetModuleFileNameW(nullptr, buffer.data(),
                                            static_cast<DWORD>(buffer.size()));
    if (length == 0) {
      return {};
    }
    if (length < buffer.size() - 1) {
      buffer.resize(length);
      break;
    }
    buffer.resize(buffer.size() * 2);
  }
  std::wstring path(buffer.begin(), buffer.end());
  const size_t slash = path.find_last_of(L"\\/");
  return slash == std::wstring::npos ? std::wstring{} : path.substr(0, slash);
}

bool NamedObjectExists(const std::wstring& name) {
  HANDLE handle = OpenMutexW(SYNCHRONIZE, FALSE, name.c_str());
  if (handle == nullptr) {
    return false;
  }
  CloseHandle(handle);
  return true;
}

}  // namespace

std::wstring CaptureMutexName() { return L"Local\\quriCapture.SingleInstance"; }
std::wstring WatchdogMutexName() { return L"Local\\quriCapture.Watchdog.SingleInstance"; }
std::wstring IntentionalExitEventName() { return L"Local\\quriCapture.IntentionalExit"; }

std::wstring SiblingPath(const wchar_t* exe_name) {
  const std::wstring dir = ModuleDirectory();
  if (dir.empty()) {
    return {};
  }
  return dir + L"\\" + exe_name;
}

LaunchResult LaunchSibling(const wchar_t* exe_name, const std::wstring& arguments,
                           bool keep_handle) {
  LaunchResult result;

  const std::wstring path = SiblingPath(exe_name);
  if (path.empty()) {
    QC_ERROR(L"{} 경로를 알 수 없습니다", exe_name);
    return result;
  }
  if (GetFileAttributesW(path.c_str()) == INVALID_FILE_ATTRIBUTES) {
    QC_ERROR(L"{}을(를) 찾지 못했습니다 — {}", exe_name, path);
    return result;
  }
  const std::wstring dir = ModuleDirectory();

  STARTUPINFOW startup{};
  startup.cb = sizeof(startup);
  PROCESS_INFORMATION process{};

  // CreateProcessW는 lpCommandLine을 고쳐 쓸 수 있으므로 쓰기 가능한 버퍼를 준다.
  std::wstring command = L"\"" + path + L"\"";
  if (!arguments.empty()) {
    command += L" " + arguments;
  }

  const DWORD base_flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT;
  BOOL ok = CreateProcessW(path.c_str(), command.data(), nullptr, nullptr,
                           /*bInheritHandles=*/FALSE, base_flags | CREATE_BREAKAWAY_FROM_JOB,
                           nullptr, dir.empty() ? nullptr : dir.c_str(), &startup, &process);
  if (!ok && GetLastError() == ERROR_ACCESS_DENIED) {
    // 작업 개체가 탈출을 허용하지 않는다. 묶인 채로라도 띄운다 —
    // 분리 자체를 포기하는 것보다 낫다.
    QC_WARN(L"{}: 작업 개체에서 빠져나오지 못했습니다. 묶인 채로 띄웁니다", exe_name);
    ok = CreateProcessW(path.c_str(), command.data(), nullptr, nullptr,
                        /*bInheritHandles=*/FALSE, base_flags, nullptr,
                        dir.empty() ? nullptr : dir.c_str(), &startup, &process);
  }
  if (!ok) {
    QC_ERROR(L"{}을(를) 띄우지 못했습니다 (오류 {})", exe_name, GetLastError());
    return result;
  }

  CloseHandle(process.hThread);
  if (keep_handle) {
    result.process = process.hProcess;
  } else {
    CloseHandle(process.hProcess);
  }
  result.ok = true;
  result.pid = process.dwProcessId;
  QC_INFO(L"{} 기동 (PID {}){}", exe_name, process.dwProcessId,
          arguments.empty() ? L"" : L" " + arguments);
  return result;
}

bool IsCaptureRunning() { return NamedObjectExists(CaptureMutexName()); }
bool IsWatchdogRunning() { return NamedObjectExists(WatchdogMutexName()); }

bool EnsureWatchdogRunning() {
  if (IsWatchdogRunning()) {
    return true;
  }
  // 워치독은 뜨자마자 이미 돌고 있는 우리를 찾아 거기에 붙는다. 우리를 또
  // 띄우지 않는다 — 단일 인스턴스 뮤텍스를 먼저 보기 때문이다.
  return LaunchSibling(kWatchdogExeName, {}, /*keep_handle=*/false).ok;
}

void SignalIntentionalExit() {
  // 이벤트를 만드는 쪽은 워치독이다. 없으면(워치독 없이 혼자 도는 중이면)
  // 알릴 상대가 없다는 뜻이므로 조용히 넘어간다.
  HANDLE event = OpenEventW(EVENT_MODIFY_STATE, FALSE, IntentionalExitEventName().c_str());
  if (event == nullptr) {
    return;
  }
  SetEvent(event);
  CloseHandle(event);
  QC_INFO(L"워치독에 정상 종료를 알렸습니다");
}

bool HasCommandLineSwitch(const wchar_t* switch_text) {
  const wchar_t* line = GetCommandLineW();
  return line != nullptr && wcsstr(line, switch_text) != nullptr;
}

}  // namespace qc
