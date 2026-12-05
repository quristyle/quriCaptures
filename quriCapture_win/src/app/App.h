#pragma once

#include <windows.h>

#include <mutex>
#include <string>
#include <thread>

#include "app/EditorClient.h"
#include "app/HotkeyManager.h"
#include "app/Settings.h"
#include "app/SettingsWindow.h"
#include "app/TrayIcon.h"
#include "capture/CaptureService.h"
#include "history/HistoryStore.h"
#include "history/HistoryWindow.h"
#include "io/SaveQueue.h"
#include "ipc/PipeServer.h"
#include "overlay/SelectionOverlay.h"
#include "pin/PinWindow.h"

namespace qc {

// 트레이 상주 본체. 보이지 않는 창 하나가 단축키·트레이·타이머 메시지를 받는다.
class App {
 public:
  int Run(HINSTANCE instance);

 private:
  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT HandleMessage(UINT message, WPARAM wparam, LPARAM lparam);

  bool CreateAppWindow(HINSTANCE instance);
  void SetupHotkeys();
  void ShowTrayMenu();
  void OnCommand(int command);

  void CaptureRegion();
  void CaptureMonitorUnderCursor();
  void CaptureAllMonitors();
  void CaptureActiveWindow();
  void RepeatLastRegion();

  // 캡처가 끝나고 한동안 조용하면 GPU 자원을 반납한다 (WM_TIMER에서 호출).
  void ReleaseIdleResources();

  CaptureOptions MakeOptions() const;
  // 캡처 결과를 처리한다. 설정에 따라 편집 창으로 보내거나 바로 내보낸다.
  void Deliver(CpuImage image, const std::wstring& what);
  // 실제 출력(클립보드/파일). 에디터도 이 경로로 돌아온다.
  // 한 장의 캡처를 어디로 보낼지. 불린을 줄줄이 넘기면 호출부에서
  // 무엇이 무엇인지 알 수 없어져서 묶었다.
  struct Outputs {
    bool clipboard = false;
    bool file = false;
    bool pin = false;
    bool history = true;
  };
  // explicit_path가 비어 있지 않으면 사용자가 직접 고른 경로다. 파일 이름을
  // 짓지 않고 그대로 쓰며, 저장 형식도 그 확장자를 따른다.
  void DeliverImage(CpuImage image, const std::wstring& what, const Outputs& outputs,
                    const std::wstring& explicit_path = {});
  void OnHistoryAction(size_t index, HistoryAction action);

  // GPU 초기화는 백그라운드에서 돌린다. 캡처 직전에 이걸 불러 끝났는지
  // 확인하고, 아직이면 여기서 기다린다. 두 번째 호출부터는 그냥 돌아온다.
  bool EnsureGpuReady();
  void Notify(const std::wstring& title, const std::wstring& text, DWORD flags);
  void OpenPath(const std::wstring& path);

  HWND hwnd_ = nullptr;
  HINSTANCE instance_ = nullptr;
  HICON icon_ = nullptr;        // 큰 아이콘 (창 / Alt+Tab)
  HICON icon_small_ = nullptr;  // 작은 아이콘 (트레이)

  std::thread gpu_thread_;
  bool gpu_ok_ = false;
  bool gpu_bound_ = false;

  Settings settings_;

  // 편집 창에서 돌아온 설정 글. 파이프 스레드가 놓고 UI 스레드가 가져간다.
  std::mutex prefs_mutex_;
  std::wstring pending_prefs_;
  CaptureService service_;
  SelectionOverlay overlay_;
  // 편집 창은 따로 떨어진 프로세스다. 여기 있는 것은 그리로 가는 통로뿐이다.
  EditorClient editor_;
  // 편집 프로세스가 바꾼 설정값을 받는다. config.json을 쓰는 쪽은 우리 하나다.
  PipeServer prefs_server_;
  PinBoard pins_;
  HistoryStore history_;
  HistoryWindow history_window_;
  SettingsWindow settings_window_;
  TrayIcon tray_;
  HotkeyManager hotkeys_;
  SaveQueue saves_;

  Rect last_region_{};
  std::wstring pending_summary_;
  bool busy_ = false;
  int release_retries_ = 0;  // 유휴 반납 재시도 횟수 (ReleaseIdleResources)
};

}  // namespace qc
