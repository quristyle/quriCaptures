#include <windows.h>

#include <objbase.h>

#include "capture/MonitorEnum.h"
#include "editor/EditorHost.h"
#include "ipc/IpcProtocol.h"

// ---------------------------------------------------------------------------
// quriEditor.exe — 편집 창 전용 프로세스.
//
// 사용자가 직접 실행하는 프로그램이 아니다. quriCapture.exe가 캡처를 넘길 때
// 띄운다. 그냥 실행하면 할 일이 없으므로 이미지를 기다리다가 아무도 보내지
// 않으면 그대로 떠 있게 되는데, 그 상태가 쓸모없지는 않다 — 캡처 쪽을
// 재시작해도 이 프로세스는 그대로 받을 준비가 되어 있다.
//
// 왜 프로세스를 나눴는지는 src/app/EditorClient.h에 적어 두었다.
// ---------------------------------------------------------------------------

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE, _In_ LPWSTR, _In_ int) {
  // 편집 창은 하나만 쓴다. 캡처 두 장을 연달아 찍으면 탭이 둘 생기는 것이지
  // 프로세스가 둘 뜨는 것이 아니다. 캡처 쪽도 이 뮤텍스를 보고 "편집 창이
  // 떠 있는가"를 판단하므로, 파이프보다 먼저 잡아야 한다.
  HANDLE single = CreateMutexW(nullptr, TRUE, qc::EditorInstanceMutexName().c_str());
  if (single != nullptr && GetLastError() == ERROR_ALREADY_EXISTS) {
    CloseHandle(single);
    return 0;
  }

  // 매니페스트가 이미 선언하지만, 보험으로 한 번 더 보장한다.
  qc::EnsurePerMonitorDpiAwareness();

  // "다른 이름으로 저장"의 IFileDialog는 COM이 올라와 있어야 열린다.
  // 저장 워커는 자기 스레드에서 따로 초기화하므로 여기에 기대지 않는다.
  const HRESULT com_init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  int result = 0;
  {
    qc::EditorHost host;
    result = host.Run(instance);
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
