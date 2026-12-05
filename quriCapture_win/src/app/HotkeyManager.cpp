#include "app/HotkeyManager.h"

#include <algorithm>
#include <cwctype>

#include "common/Logger.h"

namespace qc {
namespace {

struct KeyName {
  UINT vk;
  const wchar_t* name;
};

// 이름이 따로 필요한 키만 적는다. A~Z, 0~9, F1~F24는 아래에서 만들어 쓴다.
// OEM 키는 자판 배열에 따라 글자가 달라지지만, 여기 적힌 이름은 설정 파일에
// 그대로 들어가므로 자판이 바뀌어도 해석은 깨지지 않는다.
constexpr KeyName kNamedKeys[] = {
    {VK_SNAPSHOT, L"PrintScreen"}, {VK_INSERT, L"Insert"},    {VK_DELETE, L"Delete"},
    {VK_HOME, L"Home"},            {VK_END, L"End"},          {VK_PRIOR, L"PageUp"},
    {VK_NEXT, L"PageDown"},        {VK_UP, L"Up"},            {VK_DOWN, L"Down"},
    {VK_LEFT, L"Left"},            {VK_RIGHT, L"Right"},      {VK_SPACE, L"Space"},
    {VK_RETURN, L"Enter"},         {VK_BACK, L"Backspace"},   {VK_TAB, L"Tab"},
    {VK_PAUSE, L"Pause"},          {VK_SCROLL, L"ScrollLock"},{VK_ESCAPE, L"Esc"},
    {VK_OEM_3, L"`"},              {VK_OEM_MINUS, L"-"},      {VK_OEM_PLUS, L"="},
    {VK_OEM_4, L"["},              {VK_OEM_6, L"]"},          {VK_OEM_5, L"\\"},
    {VK_OEM_1, L";"},              {VK_OEM_7, L"'"},          {VK_OEM_COMMA, L","},
    {VK_OEM_PERIOD, L"."},         {VK_OEM_2, L"/"},
};

std::wstring KeyToName(UINT key) {
  for (const auto& entry : kNamedKeys) {
    if (entry.vk == key) {
      return entry.name;
    }
  }
  if (key >= VK_F1 && key <= VK_F24) {
    return L"F" + std::to_wstring(key - VK_F1 + 1);
  }
  if (key >= VK_NUMPAD0 && key <= VK_NUMPAD9) {
    return L"Num" + std::to_wstring(key - VK_NUMPAD0);
  }
  if ((key >= L'A' && key <= L'Z') || (key >= L'0' && key <= L'9')) {
    return std::wstring(1, static_cast<wchar_t>(key));
  }
  return {};
}

UINT NameToKey(const std::wstring& name) {
  for (const auto& entry : kNamedKeys) {
    if (_wcsicmp(entry.name, name.c_str()) == 0) {
      return entry.vk;
    }
  }
  if (name.size() >= 2 && (name[0] == L'F' || name[0] == L'f')) {
    const int number = _wtoi(name.c_str() + 1);
    if (number >= 1 && number <= 24) {
      return static_cast<UINT>(VK_F1 + number - 1);
    }
  }
  if (name.size() == 4 && _wcsnicmp(name.c_str(), L"Num", 3) == 0 && name[3] >= L'0' &&
      name[3] <= L'9') {
    return static_cast<UINT>(VK_NUMPAD0 + (name[3] - L'0'));
  }
  if (name.size() == 1) {
    const wchar_t c = static_cast<wchar_t>(towupper(name[0]));
    if ((c >= L'A' && c <= L'Z') || (c >= L'0' && c <= L'9')) {
      return static_cast<UINT>(c);
    }
  }
  return 0;
}

std::wstring Trim(const std::wstring& text) {
  size_t first = 0;
  while (first < text.size() && iswspace(text[first])) {
    ++first;
  }
  size_t last = text.size();
  while (last > first && iswspace(text[last - 1])) {
    --last;
  }
  return text.substr(first, last - first);
}

}  // namespace

std::wstring FormatHotkey(UINT modifiers, UINT key) {
  if (key == 0) {
    return {};
  }
  const std::wstring name = KeyToName(key);
  if (name.empty()) {
    return {};
  }
  // 순서는 윈도우가 자기 단축키를 적는 방식을 따른다 — "Win+Shift+S", "Ctrl+Alt+Del".
  // Win이 맨 앞이라야 설정 창의 버튼 이름과 칸에 찍히는 글자가 어긋나지 않는다.
  // (ParseHotkey는 순서를 따지지 않으므로 예전 설정 파일도 그대로 읽힌다)
  std::wstring text;
  if (modifiers & MOD_WIN) text += L"Win+";
  if (modifiers & MOD_CONTROL) text += L"Ctrl+";
  if (modifiers & MOD_SHIFT) text += L"Shift+";
  if (modifiers & MOD_ALT) text += L"Alt+";
  text += name;
  return text;
}

bool ParseHotkey(const std::wstring& text, UINT& modifiers, UINT& key) {
  const std::wstring trimmed = Trim(text);
  if (trimmed.empty()) {
    modifiers = 0;
    key = 0;
    return true;  // 빈 값은 "사용 안 함"이지 오류가 아니다
  }

  UINT mods = 0;
  size_t start = 0;
  while (true) {
    const size_t plus = trimmed.find(L'+', start);
    // 마지막 토큰이 키다. '+' 자체를 키로 쓰는 경우는 VK_OEM_PLUS("=")로 적는다.
    if (plus == std::wstring::npos) {
      const UINT vk = NameToKey(Trim(trimmed.substr(start)));
      if (vk == 0) {
        return false;
      }
      modifiers = mods;
      key = vk;
      return true;
    }
    const std::wstring token = Trim(trimmed.substr(start, plus - start));
    if (_wcsicmp(token.c_str(), L"Ctrl") == 0 || _wcsicmp(token.c_str(), L"Control") == 0) {
      mods |= MOD_CONTROL;
    } else if (_wcsicmp(token.c_str(), L"Shift") == 0) {
      mods |= MOD_SHIFT;
    } else if (_wcsicmp(token.c_str(), L"Alt") == 0) {
      mods |= MOD_ALT;
    } else if (_wcsicmp(token.c_str(), L"Win") == 0) {
      mods |= MOD_WIN;
    } else {
      return false;
    }
    start = plus + 1;
  }
}

bool IsModifierVk(UINT key) {
  switch (key) {
    case VK_CONTROL:
    case VK_LCONTROL:
    case VK_RCONTROL:
    case VK_SHIFT:
    case VK_LSHIFT:
    case VK_RSHIFT:
    case VK_MENU:
    case VK_LMENU:
    case VK_RMENU:
    case VK_LWIN:
    case VK_RWIN:
      return true;
    default:
      return false;
  }
}

namespace {

// 저수준 후크 콜백에는 사용자 데이터를 실어 보낼 수가 없다. 앱에 HotkeyManager는
// 하나뿐이므로 지금 후크를 걸어 둔 쪽을 여기에 적어 둔다.
HotkeyManager* g_hook_owner = nullptr;

}  // namespace

HotkeyManager::~HotkeyManager() { UnregisterAll(); }

std::wstring HotkeyManager::DescribeBinding(const HotkeyBinding& binding) const {
  std::wstring text = FormatHotkey(binding.modifiers, binding.key);
  return text.empty() ? L"(없음)" : text;
}

void HotkeyManager::RegisterAll(HWND owner, const std::vector<HotkeyBinding>& bindings) {
  UnregisterAll();
  owner_ = owner;

  for (const auto& binding : bindings) {
    if (binding.key == 0) {
      continue;  // 사용자가 꺼 둔 단축키
    }
    // MOD_NOREPEAT: 키를 누르고 있어도 한 번만 발생한다.
    if (RegisterHotKey(owner, binding.id, binding.modifiers | MOD_NOREPEAT, binding.key)) {
      registered_.push_back(binding.id);
      QC_INFO(L"단축키 등록: {} → {}", DescribeBinding(binding), binding.label);
      continue;
    }

    // 누군가 이미 쥐고 있다. 사용자가 가로채기를 켜 두었으면 후크로 내려간다.
    if (grab_reserved_) {
      hooked_.push_back(binding);
      QC_INFO(L"단축키 가로채기: {} → {} (RegisterHotKey 거절, 키보드 후크로 처리)",
              DescribeBinding(binding), binding.label);
    } else {
      failures_.push_back(binding);
      QC_WARN(L"단축키 등록 실패: {} ({}) — 다른 앱이 사용 중일 수 있습니다.",
              DescribeBinding(binding), binding.label);
    }
  }

  if (hooked_.empty()) {
    return;
  }
  InstallHook();
  if (hook_ == nullptr) {
    // 후크마저 못 걸었으면 그냥 실패다. 동작하지도 않는 것을 "가로채는 중"이라고
    // 보고하면 사용자는 키가 왜 안 먹는지 영영 알 수 없다.
    failures_.insert(failures_.end(), hooked_.begin(), hooked_.end());
    hooked_.clear();
  }
}

void HotkeyManager::UnregisterAll() {
  if (owner_ != nullptr) {
    for (const int id : registered_) {
      UnregisterHotKey(owner_, id);
    }
  }
  registered_.clear();
  failures_.clear();
  RemoveHook();
}

// ---------------------------------------------------------------------------
// 저수준 키보드 후크
//
// 후크 콜백은 모든 키 입력마다 불린다. 여기서 꾸물거리면 (기본 300ms를 넘기면)
// 윈도우가 후크를 통째로 떼어 내 버린다. 그래서 비교하고 메시지 하나 던지는
// 일만 한다 — 로그도, 캡처도, 할당도 여기서는 하지 않는다.
// ---------------------------------------------------------------------------

LRESULT CALLBACK HotkeyManager::LowLevelProc(int code, WPARAM wparam, LPARAM lparam) {
  if (code == HC_ACTION && g_hook_owner != nullptr) {
    const auto* event = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lparam);
    if (event != nullptr && g_hook_owner->OnLowLevelKey(wparam, *event)) {
      return 1;  // 삼킨다 — 윈도우도 다른 앱도 이 키를 보지 못한다
    }
  }
  return CallNextHookEx(nullptr, code, wparam, lparam);
}

bool HotkeyManager::OnLowLevelKey(WPARAM wparam, const KBDLLHOOKSTRUCT& event) {
  // 시작 메뉴를 막으려고 우리가 넣은 키는 우리가 다시 보지 않는다.
  if ((event.flags & LLKHF_INJECTED) != 0) {
    return false;
  }

  const UINT vk = event.vkCode;
  const bool down = wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN;
  const bool up = wparam == WM_KEYUP || wparam == WM_SYSKEYUP;

  if (up) {
    // 누름을 삼켰으면 뗌도 삼킨다. 짝을 맞춰 주지 않으면 키를 받지 못한 앱이
    // "누른 적 없는 키를 뗐다"는 이벤트를 받고 상태가 어긋난다.
    if (firing_key_ != 0 && vk == firing_key_) {
      firing_key_ = 0;
      return true;
    }
    return false;
  }
  if (!down) {
    return false;
  }
  if (firing_key_ != 0 && vk == firing_key_) {
    return true;  // 누르고 있는 동안의 자동 반복. 한 번만 쏜다.
  }

  // GetKeyState는 이 스레드의 메시지 큐 기준이라 저수준 후크에서는 믿을 수 없다.
  UINT modifiers = 0;
  if (GetAsyncKeyState(VK_CONTROL) < 0) modifiers |= MOD_CONTROL;
  if (GetAsyncKeyState(VK_SHIFT) < 0) modifiers |= MOD_SHIFT;
  if (GetAsyncKeyState(VK_MENU) < 0) modifiers |= MOD_ALT;
  if (GetAsyncKeyState(VK_LWIN) < 0 || GetAsyncKeyState(VK_RWIN) < 0) modifiers |= MOD_WIN;

  for (const auto& binding : hooked_) {
    if (binding.key != vk || binding.modifiers != modifiers) {
      continue;
    }
    firing_key_ = vk;
    PostMessageW(owner_, WM_HOTKEY, static_cast<WPARAM>(binding.id),
                 MAKELPARAM(binding.modifiers, vk));

    if ((binding.modifiers & MOD_WIN) != 0) {
      // Win을 누른 채 다른 키를 삼켜 버리면 윈도우는 "Win만 눌렀다 뗐다"로 보고
      // 시작 메뉴를 연다. 아무 데도 쓰이지 않는 키를 하나 넣어 그 판단을 깬다.
      INPUT filler[2]{};
      filler[0].type = INPUT_KEYBOARD;
      filler[0].ki.wVk = VK_CONTROL;
      filler[1].type = INPUT_KEYBOARD;
      filler[1].ki.wVk = VK_CONTROL;
      filler[1].ki.dwFlags = KEYEVENTF_KEYUP;
      SendInput(2, filler, sizeof(INPUT));
    }
    return true;
  }
  return false;
}

void HotkeyManager::InstallHook() {
  if (hook_ != nullptr) {
    return;
  }
  g_hook_owner = this;
  hook_ = SetWindowsHookExW(WH_KEYBOARD_LL, &HotkeyManager::LowLevelProc,
                            GetModuleHandleW(nullptr), 0);
  if (hook_ == nullptr) {
    g_hook_owner = nullptr;
    QC_ERROR(L"키보드 후크를 걸지 못했습니다 (오류 {})", GetLastError());
  }
}

void HotkeyManager::RemoveHook() {
  if (hook_ != nullptr) {
    UnhookWindowsHookEx(hook_);
    hook_ = nullptr;
  }
  if (g_hook_owner == this) {
    g_hook_owner = nullptr;
  }
  hooked_.clear();
  firing_key_ = 0;
}

}  // namespace qc
