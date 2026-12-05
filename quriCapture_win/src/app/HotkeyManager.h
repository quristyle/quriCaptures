#pragma once

#include <windows.h>

#include <string>
#include <vector>

namespace qc {

struct HotkeyBinding {
  int id = 0;
  UINT modifiers = 0;
  UINT key = 0;
  std::wstring label;  // 사용자에게 보여줄 이름 ("영역 캡처")
};

// ---------------------------------------------------------------------------
// 단축키 표기 ↔ 값
//
// 설정 파일에는 숫자가 아니라 "Ctrl+Shift+PrintScreen" 처럼 사람이 읽고 고칠
// 수 있는 글자로 적는다. 설정 창을 못 쓰는 상황에서도 손으로 바꿀 수 있어야
// 하고, 숫자만 적혀 있으면 무엇이 잘못됐는지 알아볼 수가 없다.
// ---------------------------------------------------------------------------

// key가 0이면 빈 문자열("사용 안 함")을 돌려준다.
std::wstring FormatHotkey(UINT modifiers, UINT key);

// 빈 문자열이면 key=0으로 두고 true. 해석에 실패하면 false.
bool ParseHotkey(const std::wstring& text, UINT& modifiers, UINT& key);

// 단독으로는 단축키가 될 수 없는 키(보조키 자체)인지.
bool IsModifierVk(UINT key);

// 전역 단축키 등록. 다른 앱이 이미 쓰고 있으면 등록에 실패하는데,
// 그건 정상적인 상황이므로 실패 목록을 모아 사용자에게 알려 준다.
// (Win11의 "Print Screen 키로 캡처 도구 열기" 설정이 대표적이다)
//
// 거절당한 조합을 그래도 써야 할 때가 있다. Win+Shift+S가 그렇다 — 윈도우의
// 캡처 도구가 쥐고 있어서 RegisterHotKey는 영영 거절한다. 그때는 저수준
// 키보드 후크로 내려간다. 후크는 셸의 단축키 처리보다 먼저 키를 보므로 그
// 자리에서 삼켜 버릴 수 있다. 다만 모든 키 입력이 이 후크를 거쳐 가므로
// 기본값은 꺼 둔다(SetGrabReserved).
class HotkeyManager {
 public:
  ~HotkeyManager();

  // RegisterAll보다 먼저 불러야 그 등록부터 반영된다.
  void SetGrabReserved(bool on) { grab_reserved_ = on; }

  void RegisterAll(HWND owner, const std::vector<HotkeyBinding>& bindings);
  void UnregisterAll();

  // 등록도 가로채기도 못 한 것 — 눌러도 아무 일이 없다.
  const std::vector<HotkeyBinding>& Failures() const { return failures_; }
  // 후크로 가로채고 있는 것 — 동작은 하지만 원래 주인에게서 빼앗은 것이다.
  const std::vector<HotkeyBinding>& Grabbed() const { return hooked_; }
  std::wstring DescribeBinding(const HotkeyBinding& binding) const;

 private:
  static LRESULT CALLBACK LowLevelProc(int code, WPARAM wparam, LPARAM lparam);
  // true를 돌려주면 그 키를 삼킨다.
  bool OnLowLevelKey(WPARAM wparam, const KBDLLHOOKSTRUCT& event);
  void InstallHook();
  void RemoveHook();

  HWND owner_ = nullptr;
  std::vector<int> registered_;
  std::vector<HotkeyBinding> failures_;
  std::vector<HotkeyBinding> hooked_;

  HHOOK hook_ = nullptr;
  bool grab_reserved_ = false;
  // 누르고 있는 동안 한 번만 쏘기 위한 상태. 0이면 아무것도 쏘지 않은 것.
  UINT firing_key_ = 0;
};

}  // namespace qc
