#include "app/AutoStart.h"

#include <windows.h>

#include <string>

#include "app/Watchdog.h"
#include "common/Logger.h"

namespace qc {
namespace {

constexpr wchar_t kRunKey[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
constexpr wchar_t kValueName[] = L"quriCapture";

std::wstring ExecutablePath() {
  wchar_t buffer[MAX_PATH * 2]{};
  const DWORD length = GetModuleFileNameW(nullptr, buffer, ARRAYSIZE(buffer));
  if (length == 0 || length >= ARRAYSIZE(buffer)) {
    return std::wstring();
  }
  return std::wstring(buffer, length);
}

// 경로에 공백이 있으면 따옴표로 감싸야 한다. Program Files 밑에 두면 바로 문제가 된다.
std::wstring Quoted(const std::wstring& path) {
  return path.empty() ? path : (L"\"" + path + L"\"");
}

// ---------------------------------------------------------------------------
// 등록하는 것은 캡처 본체가 아니라 **워치독**이다.
//
// 캡처를 직접 등록하면, 로그인 직후에는 떠 있지만 한 번 넘어진 뒤로는 그
// 세션 내내 없는 상태가 된다. 워치독을 등록해 두면 워치독이 캡처를 띄우고
// 죽을 때마다 다시 띄우므로 "항상 상주"가 실제로 지켜진다.
//
// 워치독 exe가 없으면(한쪽만 배포된 경우) 지금 실행 파일을 등록한다 —
// 자동 실행 자체를 못 쓰게 되는 것보다 낫다.
// ---------------------------------------------------------------------------
std::wstring PreferredCommand() {
  const std::wstring watchdog = SiblingPath(kWatchdogExeName);
  if (!watchdog.empty() && GetFileAttributesW(watchdog.c_str()) != INVALID_FILE_ATTRIBUTES) {
    return Quoted(watchdog);
  }
  return Quoted(ExecutablePath());
}

// 지금 등록돼 있는 값. 없으면 빈 문자열.
std::wstring RegisteredCommand() {
  HKEY key = nullptr;
  if (RegOpenKeyExW(HKEY_CURRENT_USER, kRunKey, 0, KEY_QUERY_VALUE, &key) != ERROR_SUCCESS) {
    return {};
  }
  wchar_t buffer[MAX_PATH * 2]{};
  DWORD size = sizeof(buffer);
  DWORD type = 0;
  const LSTATUS status = RegQueryValueExW(key, kValueName, nullptr, &type,
                                          reinterpret_cast<LPBYTE>(buffer), &size);
  RegCloseKey(key);
  if (status != ERROR_SUCCESS || type != REG_SZ) {
    return {};
  }
  return std::wstring(buffer);
}

}  // namespace

bool IsAutoStartEnabled() {
  const std::wstring registered = RegisteredCommand();
  if (registered.empty()) {
    return false;
  }
  // 워치독을 쓰기 전 버전이 등록해 둔 값(캡처 exe 자체)도 "켜져 있음"으로
  // 본다. 끈 적이 없는데 설정 창에서 꺼진 것처럼 보이면 안 된다 —
  // 대상 교체는 MigrateAutoStartTarget()이 조용히 해 준다.
  return registered == PreferredCommand() || registered == Quoted(ExecutablePath());
}

void MigrateAutoStartTarget() {
  const std::wstring registered = RegisteredCommand();
  if (registered.empty()) {
    return;  // 자동 실행을 쓰지 않는다 — 건드릴 것이 없다
  }
  const std::wstring preferred = PreferredCommand();
  if (registered == preferred || preferred.empty()) {
    return;
  }
  // 예전 값이 가리키던 것이 우리 자신일 때만 고쳐 쓴다. 사용자가 손으로
  // 다른 것을 넣어 두었다면 남의 설정이므로 그대로 둔다.
  if (registered != Quoted(ExecutablePath())) {
    QC_INFO(L"자동 실행 값이 우리 것이 아닙니다. 그대로 둡니다 — {}", registered);
    return;
  }
  if (SetAutoStartEnabled(true)) {
    QC_INFO(L"자동 실행 대상을 워치독으로 바꿨습니다 — {}", preferred);
  }
}

bool SetAutoStartEnabled(bool enabled) {
  HKEY key = nullptr;
  if (RegCreateKeyExW(HKEY_CURRENT_USER, kRunKey, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key,
                      nullptr) != ERROR_SUCCESS) {
    QC_WARN(L"자동 실행 레지스트리 키를 열지 못했습니다");
    return false;
  }

  LSTATUS status = ERROR_SUCCESS;
  if (enabled) {
    const std::wstring command = PreferredCommand();
    if (command.empty()) {
      RegCloseKey(key);
      return false;
    }
    status = RegSetValueExW(key, kValueName, 0, REG_SZ,
                            reinterpret_cast<const BYTE*>(command.c_str()),
                            static_cast<DWORD>((command.size() + 1) * sizeof(wchar_t)));
  } else {
    status = RegDeleteValueW(key, kValueName);
    if (status == ERROR_FILE_NOT_FOUND) {
      status = ERROR_SUCCESS;  // 원래 없었으면 성공으로 친다
    }
  }
  RegCloseKey(key);

  if (status != ERROR_SUCCESS) {
    QC_WARN(L"자동 실행 설정 실패 (상태 {})", static_cast<int>(status));
    return false;
  }
  QC_INFO(L"자동 실행 {}", enabled ? L"켜짐" : L"꺼짐");
  return true;
}

}  // namespace qc
