#include <windows.h>

#include <objbase.h>

#include "app/App.h"
#include "app/Watchdog.h"
#include "capture/MonitorEnum.h"

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE, _In_ LPWSTR, _In_ int) {
  // 이미 떠 있으면 두 번째 인스턴스는 조용히 물러난다.
  //
  // 여기서 물러날 때는 정상 종료 신호를 세우지 않는다. 세우면 워치독이
  // "사용자가 끝냈구나" 하고 지키기를 그만둔다 — 실제로는 아무것도 끝나지
  // 않았는데 말이다. 그 신호는 App::Run이 메시지 루프를 빠져나올 때만 선다.
  HANDLE single = CreateMutexW(nullptr, TRUE, qc::CaptureMutexName().c_str());
  if (single != nullptr && GetLastError() == ERROR_ALREADY_EXISTS) {
    HWND existing = FindWindowW(qc::kCaptureWindowClass, nullptr);
    if (existing != nullptr) {
      // 기존 인스턴스의 트레이 메뉴를 띄워 "이미 실행 중"임을 보여 준다.
      PostMessageW(existing, WM_COMMAND, 0, 0);
    }
    CloseHandle(single);
    return 0;
  }

  // 매니페스트가 이미 선언하지만, 보험으로 한 번 더 보장한다.
  qc::EnsurePerMonitorDpiAwareness();

  // 셸 대화상자(IFileDialog — 저장 대화상자, 설정 창의 폴더 선택기)는 COM이
  // 올라와 있어야 열린다. UI 스레드는 STA다. 저장 워커는 자기 스레드에서
  // 따로 초기화하므로 여기에 기대지 않는다.
  const HRESULT com_init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  int result = 0;
  {
    qc::App app;
    result = app.Run(instance);
  }

  if (SUCCEEDED(com_init)) {
    CoUninitialize();
  }

  if (single != nullptr) {
    ReleaseMutex(single);
    CloseHandle(single);
  }
  return result;
}
