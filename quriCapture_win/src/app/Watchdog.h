#pragma once

#include <windows.h>

#include <string>

namespace qc {

// ---------------------------------------------------------------------------
// 세 프로그램이 서로를 찾는 데 쓰는 이름과, 서로를 띄우는 방법.
//
//   quriWatchdog.exe  — quriCapture.exe가 살아 있는지 지키고, 죽으면 다시 띄운다
//   quriCapture.exe   — 트레이 상주 본체
//   quriEditor.exe    — 편집 창 (캡처가 띄운다)
//
// 이름을 한곳에 모아 둔 이유는 단순하다. 세 exe가 각자 문자열을 들고 있으면
// 한쪽만 고쳤을 때 서로를 못 찾게 되는데, 그 증상이 "가끔 두 개가 뜬다" 같은
// 모습으로 나타나서 원인을 찾기가 어렵다.
// ---------------------------------------------------------------------------

// 캡처 본체의 숨은 메시지 창 클래스. 워치독이 PID를 알아낼 때 쓴다.
inline constexpr wchar_t kCaptureWindowClass[] = L"quriCaptureApp";

inline constexpr wchar_t kCaptureExeName[] = L"quriCapture.exe";
inline constexpr wchar_t kWatchdogExeName[] = L"quriWatchdog.exe";
inline constexpr wchar_t kEditorExeName[] = L"quriEditor.exe";

// 명령줄 스위치.
//   --restarted   : 워치독이 비정상 종료 뒤 다시 띄운 것이다 (사용자에게 알린다)
//   --no-watchdog : 캡처가 워치독을 띄우지 않는다 (디버깅용)
inline constexpr wchar_t kArgRestarted[] = L"--restarted";
inline constexpr wchar_t kArgNoWatchdog[] = L"--no-watchdog";

// Local\ 이름공간이라 로그온 세션마다 따로다. 원격 데스크톱으로 두 사람이
// 들어와 있어도 서로의 캡처를 지키려 들지 않는다.
std::wstring CaptureMutexName();
std::wstring WatchdogMutexName();

// "이 종료는 일부러 한 것"을 알리는 이벤트. 워치독이 만들고, 캡처가 끝날 때
// 세운다. 이게 서 있으면 워치독은 다시 띄우지 않고 자기도 끝난다.
//
// 종료 코드로 가르지 않은 이유: 강제 종료(TerminateProcess)와 예외로 인한
// 종료는 코드가 제각각이고, 반대로 "일부러 끝냈는데 0이 아닌" 경로도 생긴다
// (GPU 초기화 실패 등). 메시지 루프를 정상으로 빠져나온 경우에만 이벤트를
// 세우면 그 구분이 정확해진다 — 강제 종료나 크래시는 거기까지 못 온다.
std::wstring IntentionalExitEventName();

struct LaunchResult {
  bool ok = false;
  DWORD pid = 0;
  // keep_handle이 참일 때만 들어 있다. 닫는 것은 호출자 몫.
  HANDLE process = nullptr;
};

// 자기 exe 옆에 있는 프로그램을 띄운다.
//
// keep_handle이 거짓이면 프로세스 핸들을 바로 닫는다 — 부모-자식 관계를
// 커널에 남기지 않으려는 것이다. 기다려야 하는 쪽(워치독)만 참을 준다.
//
// 어느 쪽이든 핸들을 물려주지 않고(bInheritHandles=FALSE), 작업 개체(Job)에
// 묶여 있으면 빠져나온다. 자세한 이유는 src/app/EditorClient.h에 적어 두었다.
LaunchResult LaunchSibling(const wchar_t* exe_name, const std::wstring& arguments,
                           bool keep_handle);

// 자기 exe 옆의 경로. 파일이 없어도 경로는 돌려준다.
std::wstring SiblingPath(const wchar_t* exe_name);

// 뮤텍스를 열어 본다. 떠 있으면 열린다.
bool IsCaptureRunning();
bool IsWatchdogRunning();

// 워치독이 떠 있지 않으면 띄운다. 이미 떠 있으면 아무것도 하지 않는다.
// 워치독은 뜨자마자 이미 돌고 있는 캡처를 찾아 거기에 붙는다.
bool EnsureWatchdogRunning();

// 워치독에게 "다시 띄우지 말라"고 알린다. 워치독이 없으면 아무 일도 없다.
void SignalIntentionalExit();

// 명령줄에 그 스위치가 있는지.
bool HasCommandLineSwitch(const wchar_t* switch_text);

}  // namespace qc
