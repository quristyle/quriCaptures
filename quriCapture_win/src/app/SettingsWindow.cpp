#include "app/SettingsWindow.h"

#include <shellapi.h>
#include <shlobj.h>

#include <string>

#include "app/AppIcon.h"
#include "app/AutoStart.h"
#include "app/HotkeyManager.h"
#include "common/ComPtr.h"
#include "common/Logger.h"

namespace qc {
namespace {

constexpr wchar_t kSettingsClass[] = L"quriCaptureSettings";

enum ControlId : int {
  kIdSaveDir = 100,
  kIdBrowse,
  kIdTemplate,
  kIdFormat,
  kIdQuality,
  kIdCopyClipboard,
  kIdSaveFile,
  kIdIncludeCursor,
  kIdMagnifier,
  kIdBorder,
  kIdNotify,
  kIdMuteNotify,
  kIdOpenEditor,
  kIdPin,
  kIdAutoStart,
  kIdOpenConfig,
  kIdOk,
  kIdCancel,

  kIdHotkeyRegion = 200,
  kIdHotkeyMonitor,
  kIdHotkeyWindow,
  kIdHotkeyRepeat,
  kIdUseWinShiftS,
  kIdRecommended,
  kIdGrabReserved,
};

// ---------------------------------------------------------------------------
// 단축키 입력 칸
//
// comctl32의 msctls_hotkey32를 쓰면 공짜로 얻을 수 있지만, 이 앱은 comctl32를
// 전혀 쓰지 않는다. 그것 하나 때문에 공용 컨트롤과 비주얼 스타일을 끌어들이면
// 나머지 컨트롤의 생김새까지 바뀐다. EDIT를 가로채는 편이 싸다.
//
// 가로채기는 SetWindowSubclass(= comctl32) 대신 GWLP_WNDPROC로 한다.
// ---------------------------------------------------------------------------

WNDPROC g_edit_proc = nullptr;

// 대화상자 이동에 꼭 필요한 키는 단축키로 받지 않고 넘긴다.
bool IsNavigationKey(UINT key) {
  return key == VK_TAB || key == VK_ESCAPE || key == VK_RETURN;
}

LRESULT CALLBACK HotkeyEditProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_GETDLGCODE: {
      // Tab/Esc/Enter만 대화상자에 양보하고 나머지 키는 전부 우리가 받는다.
      if (lparam != 0) {
        const MSG* msg = reinterpret_cast<const MSG*>(lparam);
        if ((msg->message == WM_KEYDOWN || msg->message == WM_SYSKEYDOWN) &&
            IsNavigationKey(static_cast<UINT>(msg->wParam))) {
          break;
        }
      }
      return DLGC_WANTALLKEYS;
    }

    case WM_KEYDOWN:
    case WM_SYSKEYDOWN:
    case WM_KEYUP:
    case WM_SYSKEYUP: {
      const UINT key = static_cast<UINT>(wparam);
      const bool released = (message == WM_KEYUP || message == WM_SYSKEYUP);

      // PrintScreen은 WM_KEYDOWN을 보내지 않는다. 뗄 때만 온다.
      if (released != (key == VK_SNAPSHOT)) {
        break;
      }
      if (IsNavigationKey(key)) {
        break;
      }
      if (key == VK_BACK || key == VK_DELETE) {
        SetWindowTextW(hwnd, L"");  // 사용 안 함
        return 0;
      }
      if (IsModifierVk(key)) {
        return 0;  // 보조키만으로는 단축키가 되지 않는다
      }

      UINT modifiers = 0;
      if (GetKeyState(VK_CONTROL) < 0) modifiers |= MOD_CONTROL;
      if (GetKeyState(VK_SHIFT) < 0) modifiers |= MOD_SHIFT;
      if (GetKeyState(VK_MENU) < 0) modifiers |= MOD_ALT;
      if (GetKeyState(VK_LWIN) < 0 || GetKeyState(VK_RWIN) < 0) modifiers |= MOD_WIN;

      const std::wstring text = FormatHotkey(modifiers, key);
      if (!text.empty()) {
        SetWindowTextW(hwnd, text.c_str());
      }
      return 0;
    }

    // 글자가 칸에 찍히거나 붙여넣기로 들어오지 않게 막는다.
    case WM_CHAR:
    case WM_SYSCHAR:
    case WM_PASTE:
      return 0;

    default:
      break;
  }
  return CallWindowProcW(g_edit_proc, hwnd, message, wparam, lparam);
}

void MakeHotkeyEdit(HWND edit) {
  if (edit == nullptr) {
    return;
  }
  WNDPROC previous = reinterpret_cast<WNDPROC>(
      SetWindowLongPtrW(edit, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(&HotkeyEditProc)));
  // 네 칸 모두 같은 EDIT 클래스라 원래 프로시저도 하나뿐이다.
  if (g_edit_proc == nullptr) {
    g_edit_proc = previous;
  }
}

bool IsChecked(HWND hwnd, int id) {
  return SendMessageW(GetDlgItem(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED;
}

void SetChecked(HWND hwnd, int id, bool checked) {
  SendMessageW(GetDlgItem(hwnd, id), BM_SETCHECK, checked ? BST_CHECKED : BST_UNCHECKED, 0);
}

std::wstring GetText(HWND hwnd, int id) {
  HWND control = GetDlgItem(hwnd, id);
  const int length = GetWindowTextLengthW(control);
  if (length <= 0) {
    return std::wstring();
  }
  std::wstring text(static_cast<size_t>(length), L'\0');
  GetWindowTextW(control, text.data(), length + 1);
  return text;
}

}  // namespace

SettingsWindow::~SettingsWindow() {
  if (hwnd_ != nullptr) {
    HWND hwnd = hwnd_;
    hwnd_ = nullptr;
    DestroyWindow(hwnd);
  }
  if (font_ != nullptr) {
    DeleteObject(font_);
    font_ = nullptr;
  }
}

void SettingsWindow::Attach(HINSTANCE instance, Settings* settings, ApplyFn apply,
                            VisibilityFn on_visibility) {
  instance_ = instance;
  settings_ = settings;
  apply_ = std::move(apply);
  on_visibility_ = std::move(on_visibility);
}

int SettingsWindow::S(int value) const {
  return MulDiv(value, dpi_, 96);
}

bool SettingsWindow::PreTranslate(MSG* message) {
  if (hwnd_ == nullptr || !IsWindowVisible(hwnd_) || message == nullptr) {
    return false;
  }
  // 탭 이동, 기본 버튼(Enter), 취소(Esc)를 Windows가 처리해 준다.
  return IsDialogMessageW(hwnd_, message) != FALSE;
}

bool SettingsWindow::EnsureWindow() {
  if (hwnd_ != nullptr) {
    return true;
  }
  if (instance_ == nullptr || settings_ == nullptr) {
    return false;
  }

  static bool registered = false;
  if (!registered) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = &SettingsWindow::StaticWndProc;
    wc.hInstance = instance_;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_BTNFACE + 1);
    wc.lpszClassName = kSettingsClass;
    wc.hIcon = AppIconLarge(instance_);
    wc.hIconSm = AppIconSmall(instance_);
    registered = RegisterClassExW(&wc) != 0;
    if (!registered) {
      QC_WARN(L"설정 창 클래스를 등록하지 못했습니다");
      return false;
    }
  }

  // WS_EX_DLGMODALFRAME + WS_SYSMENU: 크기를 못 바꾸는 대화상자 모양.
  hwnd_ = CreateWindowExW(WS_EX_DLGMODALFRAME, kSettingsClass, L"quriCapture 설정",
                          WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, CW_USEDEFAULT, CW_USEDEFAULT,
                          100, 100, nullptr, nullptr, instance_, this);
  if (hwnd_ == nullptr) {
    QC_WARN(L"설정 창을 만들지 못했습니다");
    return false;
  }
  return true;
}

void SettingsWindow::Show() {
  if (!EnsureWindow()) {
    return;
  }
  LoadFromSettings();
  UpdateEnabledState();
  const bool was_visible = IsWindowVisible(hwnd_) != FALSE;
  ShowWindow(hwnd_, SW_SHOW);
  SetForegroundWindow(hwnd_);
  if (!was_visible && on_visibility_) {
    on_visibility_(true);
  }
}

void SettingsWindow::Close() {
  if (hwnd_ == nullptr) {
    return;
  }
  const bool was_visible = IsWindowVisible(hwnd_) != FALSE;
  ShowWindow(hwnd_, SW_HIDE);
  if (was_visible && on_visibility_) {
    on_visibility_(false);
  }
}

LRESULT CALLBACK SettingsWindow::StaticWndProc(HWND hwnd, UINT message, WPARAM wparam,
                                               LPARAM lparam) {
  SettingsWindow* self = nullptr;
  if (message == WM_NCCREATE) {
    auto* create = reinterpret_cast<CREATESTRUCTW*>(lparam);
    self = static_cast<SettingsWindow*>(create->lpCreateParams);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    self->hwnd_ = hwnd;
  } else {
    self = reinterpret_cast<SettingsWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
  }
  if (self != nullptr) {
    return self->HandleMessage(hwnd, message, wparam, lparam);
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

LRESULT SettingsWindow::HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_CREATE:
      dpi_ = static_cast<int>(GetDpiForWindow(hwnd));
      BuildControls();
      return 0;

    case WM_COMMAND: {
      const int id = LOWORD(wparam);
      const int code = HIWORD(wparam);
      switch (id) {
        case kIdOk:
          if (StoreToSettings()) {
            Close();
            if (apply_) {
              apply_();
            }
          }
          return 0;
        case kIdCancel:
          Close();
          return 0;
        case kIdBrowse:
          BrowseForFolder();
          return 0;
        case kIdUseWinShiftS:
          UseWinShiftS();
          return 0;
        case kIdRecommended:
          UseRecommendedHotkeys();
          return 0;
        case kIdOpenConfig:
          settings_->Save();  // 파일이 없으면 먼저 만든다
          ShellExecuteW(nullptr, L"open", Settings::ConfigPath().c_str(), nullptr, nullptr,
                        SW_SHOWNORMAL);
          return 0;
        case kIdFormat:
          if (code == CBN_SELCHANGE) {
            UpdateEnabledState();
          }
          return 0;
        case kIdMuteNotify:
          // BS_AUTOCHECKBOX가 체크 상태를 먼저 바꾼 뒤에 이 알림이 온다.
          if (code == BN_CLICKED) {
            UpdateEnabledState();
          }
          return 0;
        default:
          break;
      }
      return 0;
    }

    case WM_CLOSE:
      Close();
      return 0;

    case WM_DESTROY:
      hwnd_ = nullptr;
      return 0;

    default:
      break;
  }
  return DefWindowProcW(hwnd, message, wparam, lparam);
}

HWND SettingsWindow::Add(const wchar_t* klass, const wchar_t* text, DWORD style, int x, int y,
                         int w, int h, int id) {
  HWND control = CreateWindowExW(0, klass, text, WS_CHILD | WS_VISIBLE | style, S(x), S(y), S(w),
                                 S(h), hwnd_, reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)),
                                 instance_, nullptr);
  if (control != nullptr) {
    SendMessageW(control, WM_SETFONT, reinterpret_cast<WPARAM>(font_), TRUE);
    controls_.push_back(control);
  }
  return control;
}

void SettingsWindow::BuildControls() {
  // 시스템 UI 글꼴을 DPI에 맞춰 만든다. DEFAULT_GUI_FONT는 고해상도에서
  // 너무 작게 나온다.
  NONCLIENTMETRICSW metrics{};
  metrics.cbSize = sizeof(metrics);
  if (SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, sizeof(metrics), &metrics, 0,
                                 static_cast<UINT>(dpi_))) {
    font_ = CreateFontIndirectW(&metrics.lfMessageFont);
  }
  if (font_ == nullptr) {
    font_ = static_cast<HFONT>(GetStockObject(DEFAULT_GUI_FONT));
  }

  constexpr int kW = 420;      // 클라이언트 너비 (96dpi 기준)
  constexpr int kLeft = 16;
  constexpr int kRowH = 24;
  int y = 14;

  Add(L"STATIC", L"저장 폴더", WS_VISIBLE, kLeft, y, 100, 18, -1);
  y += 20;
  Add(L"EDIT", L"", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, kLeft, y, 300, 22, kIdSaveDir);
  Add(L"BUTTON", L"찾아보기…", WS_TABSTOP | BS_PUSHBUTTON, kLeft + 308, y - 1, 80, 24,
      kIdBrowse);
  y += 32;

  Add(L"STATIC", L"파일 이름 — {date} {time} {n}을 쓸 수 있습니다", WS_VISIBLE, kLeft, y, 320, 18,
      -1);
  y += 20;
  Add(L"EDIT", L"", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, kLeft, y, 388, 22, kIdTemplate);
  y += 34;

  Add(L"STATIC", L"형식", WS_VISIBLE, kLeft, y + 4, 40, 18, -1);
  HWND combo = Add(L"COMBOBOX", L"", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST, kLeft + 44, y,
                   100, 200, kIdFormat);
  if (combo != nullptr) {
    SendMessageW(combo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"PNG"));
    SendMessageW(combo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"JPEG"));
    SendMessageW(combo, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"BMP"));
  }
  Add(L"STATIC", L"JPEG 품질", WS_VISIBLE, kLeft + 160, y + 4, 70, 18, -1);
  Add(L"EDIT", L"", WS_BORDER | WS_TABSTOP | ES_NUMBER, kLeft + 234, y, 50, 22, kIdQuality);
  y += 36;

  Add(L"STATIC", L"단축키 — 칸을 고른 뒤 원하는 키를 누르세요 (Backspace: 사용 안 함)",
      WS_VISIBLE, kLeft, y, 388, 18, -1);
  y += 22;

  struct HotkeyRow {
    int id;
    const wchar_t* label;
    bool offer_win_shift_s;
  };
  const HotkeyRow hotkeys[] = {
      {kIdHotkeyRegion, L"영역 캡처", true},
      {kIdHotkeyMonitor, L"전체 화면", false},
      {kIdHotkeyWindow, L"활성 창", false},
      {kIdHotkeyRepeat, L"직전 영역 다시", false},
  };
  for (const auto& row : hotkeys) {
    Add(L"STATIC", row.label, WS_VISIBLE, kLeft, y + 4, 110, 18, -1);
    MakeHotkeyEdit(Add(L"EDIT", L"", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, kLeft + 114, y,
                       180, 22, row.id));
    if (row.offer_win_shift_s) {
      // Win+Shift+S는 눌러서 넣을 수가 없다. 윈도우의 기본 캡처 도구가 먼저
      // 가로채 이 칸까지 오지 않기 때문이다. 그래서 버튼으로 넣어 준다.
      Add(L"BUTTON", L"Win+Shift+S", WS_TABSTOP | BS_PUSHBUTTON, kLeft + 300, y, 88, 22,
          kIdUseWinShiftS);
    }
    y += 27;
  }

  // 한 번에 네 칸을 채우는 쪽이 하나씩 눌러 넣는 것보다 훨씬 빠르고, 어떤
  // 조합이 "권장"인지도 여기서만 알 수 있다.
  Add(L"BUTTON", L"추천 기본값 (Win+Shift 계열)", WS_TABSTOP | BS_PUSHBUTTON, kLeft + 114, y,
      180, 24, kIdRecommended);
  y += 28;
  y += 12;

  struct Check {
    int id;
    const wchar_t* label;
  };
  const Check checks[] = {
      {kIdCopyClipboard, L"캡처를 클립보드에 복사"},
      {kIdSaveFile, L"캡처를 파일로 저장"},
      {kIdOpenEditor, L"캡처 후 편집 창 열기"},
      {kIdPin, L"캡처를 화면에 고정"},
      {kIdIncludeCursor, L"마우스 커서 포함"},
      {kIdMagnifier, L"영역 선택 중 돋보기 표시"},
      {kIdGrabReserved, L"윈도우가 쓰는 단축키도 가로채기 (Win+Shift+S 등)"},
      {kIdBorder, L"캡처 영역에 테두리 남기기"},
      {kIdNotify, L"캡처 후 알림 표시"},
      // 위의 "캡처 후 알림 표시" 바로 아래 둔다. 켜면 그 줄이 회색이 되므로
      // 어느 쪽이 어느 쪽을 덮는지 눈으로 바로 보인다.
      {kIdMuteNotify, L"모든 알림 끄기 (실패·경고 알림까지)"},
      {kIdAutoStart, L"Windows 시작 시 실행"},
  };
  for (const auto& check : checks) {
    Add(L"BUTTON", check.label, WS_TABSTOP | BS_AUTOCHECKBOX, kLeft, y, 380, 20, check.id);
    y += kRowH;
  }
  y += 10;

  Add(L"BUTTON", L"설정 파일 열기", WS_TABSTOP | BS_PUSHBUTTON, kLeft, y, 110, 26, kIdOpenConfig);
  Add(L"BUTTON", L"확인", WS_TABSTOP | BS_DEFPUSHBUTTON, kW - 16 - 180, y, 85, 26, kIdOk);
  Add(L"BUTTON", L"취소", WS_TABSTOP | BS_PUSHBUTTON, kW - 16 - 88, y, 85, 26, kIdCancel);
  y += 26 + 16;

  // 내용이 다 들어가도록 창을 맞춘다.
  RECT frame{0, 0, S(kW), S(y)};
  AdjustWindowRectExForDpi(&frame, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, FALSE,
                           WS_EX_DLGMODALFRAME, static_cast<UINT>(dpi_));
  SetWindowPos(hwnd_, nullptr, 0, 0, frame.right - frame.left, frame.bottom - frame.top,
               SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
}

void SettingsWindow::LoadFromSettings() {
  if (settings_ == nullptr || hwnd_ == nullptr) {
    return;
  }
  SetWindowTextW(GetDlgItem(hwnd_, kIdSaveDir), settings_->save_directory.c_str());
  SetWindowTextW(GetDlgItem(hwnd_, kIdTemplate), settings_->filename_template.c_str());
  SendMessageW(GetDlgItem(hwnd_, kIdFormat), CB_SETCURSEL,
               static_cast<WPARAM>(settings_->format), 0);
  SetWindowTextW(GetDlgItem(hwnd_, kIdQuality),
                 std::to_wstring(settings_->jpeg_quality).c_str());

  SetChecked(hwnd_, kIdCopyClipboard, settings_->copy_to_clipboard);
  SetChecked(hwnd_, kIdSaveFile, settings_->save_to_file);
  SetChecked(hwnd_, kIdOpenEditor, settings_->open_editor);
  SetChecked(hwnd_, kIdPin, settings_->pin_capture);
  SetChecked(hwnd_, kIdIncludeCursor, settings_->include_cursor);
  SetChecked(hwnd_, kIdMagnifier, settings_->show_magnifier);
  SetChecked(hwnd_, kIdGrabReserved, settings_->grab_reserved_hotkeys);
  SetChecked(hwnd_, kIdBorder, settings_->show_capture_border);
  SetChecked(hwnd_, kIdNotify, settings_->notify_on_capture);
  SetChecked(hwnd_, kIdMuteNotify, settings_->mute_notifications);

  auto show_hotkey = [this](int id, const Hotkey& hotkey) {
    SetWindowTextW(GetDlgItem(hwnd_, id),
                   FormatHotkey(hotkey.modifiers, hotkey.key).c_str());
  };
  show_hotkey(kIdHotkeyRegion, settings_->hotkey_region);
  show_hotkey(kIdHotkeyMonitor, settings_->hotkey_monitor);
  show_hotkey(kIdHotkeyWindow, settings_->hotkey_window);
  show_hotkey(kIdHotkeyRepeat, settings_->hotkey_repeat);

  // 자동 실행만 설정 파일이 아니라 레지스트리가 진짜 상태다.
  SetChecked(hwnd_, kIdAutoStart, IsAutoStartEnabled());
}

bool SettingsWindow::StoreToSettings() {
  if (settings_ == nullptr || hwnd_ == nullptr) {
    return false;
  }

  settings_->save_directory = GetText(hwnd_, kIdSaveDir);
  settings_->filename_template = GetText(hwnd_, kIdTemplate);

  const LRESULT format = SendMessageW(GetDlgItem(hwnd_, kIdFormat), CB_GETCURSEL, 0, 0);
  if (format >= 0) {
    settings_->format = static_cast<ImageFormat>(format);
  }

  const std::wstring quality = GetText(hwnd_, kIdQuality);
  if (!quality.empty()) {
    const int value = _wtoi(quality.c_str());
    settings_->jpeg_quality = static_cast<uint32_t>(value < 1 ? 1 : (value > 100 ? 100 : value));
  }

  settings_->copy_to_clipboard = IsChecked(hwnd_, kIdCopyClipboard);
  settings_->save_to_file = IsChecked(hwnd_, kIdSaveFile);
  settings_->open_editor = IsChecked(hwnd_, kIdOpenEditor);
  settings_->pin_capture = IsChecked(hwnd_, kIdPin);
  settings_->include_cursor = IsChecked(hwnd_, kIdIncludeCursor);
  settings_->show_magnifier = IsChecked(hwnd_, kIdMagnifier);
  settings_->grab_reserved_hotkeys = IsChecked(hwnd_, kIdGrabReserved);
  settings_->show_capture_border = IsChecked(hwnd_, kIdBorder);
  settings_->notify_on_capture = IsChecked(hwnd_, kIdNotify);
  // "캡처 후 알림 표시"가 회색이 되어도 그 값은 그대로 읽어 둔다. 모든 알림
  // 끄기를 다시 풀면 원래 켜 두었던 상태가 그대로 돌아와야 한다.
  settings_->mute_notifications = IsChecked(hwnd_, kIdMuteNotify);

  // 단축키는 네 칸을 모두 읽어 검사한 뒤에야 반영한다. 한 칸씩 바로 써 버리면
  // 뒤쪽 칸에서 막혔을 때 "앞의 둘만 바뀐" 어중간한 상태가 남는다.
  struct HotkeyField {
    int id;
    const wchar_t* label;
    Hotkey value;
  };
  HotkeyField fields[] = {
      {kIdHotkeyRegion, L"영역 캡처", {}},
      {kIdHotkeyMonitor, L"전체 화면", {}},
      {kIdHotkeyWindow, L"활성 창", {}},
      {kIdHotkeyRepeat, L"직전 영역 다시", {}},
  };
  constexpr size_t kHotkeyCount = sizeof(fields) / sizeof(fields[0]);

  for (auto& field : fields) {
    const std::wstring text = GetText(hwnd_, field.id);
    UINT modifiers = 0;
    UINT key = 0;
    if (!ParseHotkey(text, modifiers, key)) {
      MessageBoxW(hwnd_,
                  (L"\"" + text + L"\"를 단축키로 알아볼 수 없습니다.\n" +
                   L"칸을 고른 뒤 원하는 키를 직접 눌러 주세요.")
                      .c_str(),
                  L"quriCapture 설정", MB_OK | MB_ICONWARNING);
      SetFocus(GetDlgItem(hwnd_, field.id));
      return false;
    }
    field.value.modifiers = modifiers;
    field.value.key = key;
  }

  for (size_t i = 0; i < kHotkeyCount; ++i) {
    for (size_t j = i + 1; j < kHotkeyCount; ++j) {
      if (!fields[i].value.Enabled() || !(fields[i].value == fields[j].value)) {
        continue;
      }
      MessageBoxW(hwnd_,
                  (std::wstring(L"같은 단축키를 둘에 줄 수 없습니다.\n\n") + fields[i].label +
                   L" 와 " + fields[j].label + L" 가 모두 " +
                   FormatHotkey(fields[i].value.modifiers, fields[i].value.key) + L" 입니다.")
                      .c_str(),
                  L"quriCapture 설정", MB_OK | MB_ICONWARNING);
      SetFocus(GetDlgItem(hwnd_, fields[j].id));
      return false;
    }
  }

  settings_->hotkey_region = fields[0].value;
  settings_->hotkey_monitor = fields[1].value;
  settings_->hotkey_window = fields[2].value;
  settings_->hotkey_repeat = fields[3].value;

  // 둘 다 끄면 캡처한 그림이 갈 곳이 없다. 조용히 사라지는 것보다 막는 편이 낫다.
  if (!settings_->copy_to_clipboard && !settings_->save_to_file && !settings_->open_editor &&
      !settings_->pin_capture) {
    MessageBoxW(hwnd_,
                L"클립보드·파일·편집 창·화면 고정이 모두 꺼져 있습니다.\n"
                L"캡처한 그림이 갈 곳이 없습니다. 하나 이상 켜 주세요.",
                L"quriCapture 설정", MB_OK | MB_ICONWARNING);
    return false;
  }

  settings_->ApplyDefaults();
  settings_->Save();

  const bool want_autostart = IsChecked(hwnd_, kIdAutoStart);
  if (want_autostart != IsAutoStartEnabled()) {
    SetAutoStartEnabled(want_autostart);
  }
  return true;
}

void SettingsWindow::UpdateEnabledState() {
  if (hwnd_ == nullptr) {
    return;
  }
  const LRESULT format = SendMessageW(GetDlgItem(hwnd_, kIdFormat), CB_GETCURSEL, 0, 0);
  // 품질은 JPEG에만 의미가 있다.
  EnableWindow(GetDlgItem(hwnd_, kIdQuality),
               format == static_cast<LRESULT>(ImageFormat::Jpeg));

  // 모든 알림을 끈 동안에는 "캡처 후 알림 표시"가 아무 일도 하지 않는다.
  // 체크는 그대로 둔 채 회색으로만 바꾼다 — 지워 버리면 끄기를 풀었을 때
  // 사용자가 다시 켜야 한다.
  EnableWindow(GetDlgItem(hwnd_, kIdNotify), !IsChecked(hwnd_, kIdMuteNotify));
}

void SettingsWindow::UseWinShiftS() {
  HWND edit = GetDlgItem(hwnd_, kIdHotkeyRegion);
  if (edit == nullptr) {
    return;
  }
  SetWindowTextW(edit, FormatHotkey(MOD_WIN | MOD_SHIFT, 'S').c_str());
  SetFocus(edit);

  // 글자를 넣는 것과 그 키가 실제로 동작하는 것은 다른 문제다. 윈도우의 캡처
  // 도구가 이 조합을 쥐고 있으면 RegisterHotKey가 거절하고, 우리 창까지 키가
  // 오지 않는다. 확인 버튼을 누른 뒤에야 알게 되면 늦으니 지금 물어본다.
  //
  // 앱의 전역 단축키는 이 창이 떠 있는 동안 전부 풀려 있으므로, 여기서 실패하면
  // 우리 자신과 부딪힌 것이 아니라 바깥의 누군가가 쥐고 있다는 뜻이다.
  constexpr int kProbeId = 0x4B51;  // 다른 등록과 겹치지 않을 임시 번호
  if (RegisterHotKey(nullptr, kProbeId, MOD_WIN | MOD_SHIFT, 'S')) {
    UnregisterHotKey(nullptr, kProbeId);
    return;
  }
  // 이미 켜 두었다면 더 물을 것이 없다.
  if (IsChecked(hwnd_, kIdGrabReserved)) {
    return;
  }

  const int answer =
      MessageBoxW(hwnd_,
                  L"Win+Shift+S는 지금 윈도우의 기본 캡처 도구가 쥐고 있습니다.\n"
                  L"이대로 저장하면 그 키를 눌러도 윈도우 도구만 열립니다.\n\n"
                  L"quriCapture가 이 키를 가져오려면 키보드 입력을 한 단계\n"
                  L"앞에서 받아 윈도우보다 먼저 가로채야 합니다.\n"
                  L"(설정의 \"윈도우가 쓰는 단축키도 가로채기\"와 같은 기능입니다)\n\n"
                  L"그렇게 하면 모든 키 입력이 quriCapture를 한 번 거쳐 가고,\n"
                  L"윈도우 기본 캡처 도구는 이 키로 더는 열리지 않습니다.\n\n"
                  L"지금 켤까요?",
                  L"quriCapture 단축키", MB_YESNO | MB_ICONQUESTION);
  if (answer == IDYES) {
    SetChecked(hwnd_, kIdGrabReserved, true);
  }
}

void SettingsWindow::UseRecommendedHotkeys() {
  if (hwnd_ == nullptr) {
    return;
  }
  // settings_를 직접 고치지 않는다. 취소를 누르면 하나도 바뀌지 않아야 하므로
  // 칸의 글자만 바꿔 두고, 확인을 누를 때 StoreToSettings가 읽어 가게 둔다.
  auto put = [this](int id, const Hotkey& hotkey) {
    SetWindowTextW(GetDlgItem(hwnd_, id), FormatHotkey(hotkey.modifiers, hotkey.key).c_str());
  };
  put(kIdHotkeyRegion, kDefaultHotkeyRegion);
  put(kIdHotkeyMonitor, kDefaultHotkeyMonitor);
  put(kIdHotkeyWindow, kDefaultHotkeyWindow);
  put(kIdHotkeyRepeat, kDefaultHotkeyRepeat);

  // 넷 중 영역 캡처만 윈도우 소유 조합이라 가로채기가 없으면 그 하나가 먹지
  // 않는다. 말없이 켜면 체크가 저절로 바뀐 것처럼 보이므로 아래에서 알려 준다.
  const bool turned_grab_on = !IsChecked(hwnd_, kIdGrabReserved);
  SetChecked(hwnd_, kIdGrabReserved, true);

  std::wstring message =
      L"단축키를 추천 기본값으로 바꿨습니다.\n\n"
      L"    영역 캡처            Win+Shift+S\n"
      L"    전체 화면            Win+Shift+F\n"
      L"    활성 창              Win+Shift+A\n"
      L"    직전 영역 다시       Win+Shift+D\n\n"
      L"PrintScreen을 쓰지 않으므로 70% 배열처럼 그 키가 없는\n"
      L"키보드에서도 전부 누를 수 있습니다.\n\n";
  if (turned_grab_on) {
    message +=
        L"영역 캡처의 Win+Shift+S는 윈도우가 쥐고 있는 조합이라\n"
        L"\"윈도우가 쓰는 단축키도 가로채기\"를 함께 켰습니다.\n\n";
  }
  message += L"확인을 눌러야 실제로 적용됩니다.";
  MessageBoxW(hwnd_, message.c_str(), L"quriCapture 단축키", MB_OK | MB_ICONINFORMATION);
}

void SettingsWindow::BrowseForFolder() {
  // IFileDialog는 Vista 이후의 폴더 선택기다. SHBrowseForFolder의 낡은
  // 트리 UI보다 낫고, 경로를 직접 붙여 넣을 수도 있다.
  ComPtr<IFileOpenDialog> dialog;
  HRESULT hr = CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(dialog.GetAddressOf()));
  if (FAILED(hr)) {
    return;
  }

  DWORD options = 0;
  dialog->GetOptions(&options);
  dialog->SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);

  const std::wstring current = GetText(hwnd_, kIdSaveDir);
  if (!current.empty()) {
    ComPtr<IShellItem> item;
    if (SUCCEEDED(SHCreateItemFromParsingName(current.c_str(), nullptr,
                                              IID_PPV_ARGS(item.GetAddressOf())))) {
      dialog->SetFolder(item.Get());
    }
  }

  if (FAILED(dialog->Show(hwnd_))) {
    return;  // 사용자가 취소
  }

  ComPtr<IShellItem> chosen;
  if (FAILED(dialog->GetResult(chosen.GetAddressOf()))) {
    return;
  }
  wchar_t* path = nullptr;
  if (SUCCEEDED(chosen->GetDisplayName(SIGDN_FILESYSPATH, &path)) && path != nullptr) {
    SetWindowTextW(GetDlgItem(hwnd_, kIdSaveDir), path);
    CoTaskMemFree(path);
  }
}

}  // namespace qc
