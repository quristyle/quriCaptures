#include "app/TrayIcon.h"

#include "common/Logger.h"

namespace qc {

TrayIcon::~TrayIcon() { Destroy(); }

UINT TrayIcon::TaskbarCreatedMessage() {
  static const UINT message = RegisterWindowMessageW(L"TaskbarCreated");
  return message;
}

bool TrayIcon::Create(HWND owner, UINT callback_message, UINT icon_id, HICON icon,
                      const std::wstring& tooltip) {
  Destroy();

  tooltip_ = tooltip;

  data_ = {};
  data_.cbSize = sizeof(data_);
  data_.hWnd = owner;
  data_.uID = icon_id;
  data_.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
  data_.uCallbackMessage = callback_message;
  data_.hIcon = icon;
  wcsncpy_s(data_.szTip, tooltip_.c_str(), _TRUNCATE);

  if (!Shell_NotifyIconW(NIM_ADD, &data_)) {
    QC_ERROR(L"트레이 아이콘 등록 실패 (오류 {})", GetLastError());
    return false;
  }

  data_.uVersion = NOTIFYICON_VERSION_4;
  Shell_NotifyIconW(NIM_SETVERSION, &data_);

  created_ = true;
  return true;
}

bool TrayIcon::Recreate() {
  if (data_.hWnd == nullptr) {
    return false;
  }
  created_ = false;
  if (!Shell_NotifyIconW(NIM_ADD, &data_)) {
    return false;
  }
  data_.uVersion = NOTIFYICON_VERSION_4;
  Shell_NotifyIconW(NIM_SETVERSION, &data_);
  created_ = true;
  QC_INFO(L"탐색기 재시작 감지 — 트레이 아이콘을 다시 등록했습니다.");
  return true;
}

void TrayIcon::Destroy() {
  if (created_) {
    Shell_NotifyIconW(NIM_DELETE, &data_);
    created_ = false;
  }
}

void TrayIcon::SetTooltip(const std::wstring& tooltip) {
  if (!created_) {
    return;
  }
  tooltip_ = tooltip;
  data_.uFlags = NIF_TIP | NIF_SHOWTIP;
  wcsncpy_s(data_.szTip, tooltip_.c_str(), _TRUNCATE);
  Shell_NotifyIconW(NIM_MODIFY, &data_);
}

void TrayIcon::ShowBalloon(const std::wstring& title, const std::wstring& text,
                           DWORD info_flags) {
  if (!created_) {
    return;
  }
  NOTIFYICONDATAW balloon = data_;
  balloon.uFlags = NIF_INFO;
  balloon.dwInfoFlags = info_flags | NIIF_NOSOUND;
  wcsncpy_s(balloon.szInfoTitle, title.c_str(), _TRUNCATE);
  wcsncpy_s(balloon.szInfo, text.c_str(), _TRUNCATE);
  Shell_NotifyIconW(NIM_MODIFY, &balloon);
}

}  // namespace qc
