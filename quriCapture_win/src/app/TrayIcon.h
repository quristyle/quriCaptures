#pragma once

#include <windows.h>

#include <shellapi.h>

#include <string>

namespace qc {

// 시스템 트레이 아이콘. NOTIFYICON_VERSION_4 를 쓰므로
// 콜백의 lParam 하위 워드가 이벤트, wParam이 화면 좌표다.
class TrayIcon {
 public:
  ~TrayIcon();

  bool Create(HWND owner, UINT callback_message, UINT icon_id, HICON icon,
              const std::wstring& tooltip);
  void Destroy();

  // 탐색기가 재시작되면 트레이 아이콘이 사라진다. TaskbarCreated 메시지에서 호출.
  bool Recreate();

  void SetTooltip(const std::wstring& tooltip);
  void ShowBalloon(const std::wstring& title, const std::wstring& text,
                   DWORD info_flags = NIIF_INFO);

  // 탐색기 재시작 알림 메시지 ID
  static UINT TaskbarCreatedMessage();

 private:
  NOTIFYICONDATAW data_{};
  std::wstring tooltip_;
  bool created_ = false;
};

}  // namespace qc
