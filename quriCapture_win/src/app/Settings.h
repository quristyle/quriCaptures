#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "io/ImageEncoder.h"

namespace qc {

// windows.h를 이 헤더까지 끌고 오지 않으려고 값을 직접 적는다.
// MOD_ALT / MOD_CONTROL / MOD_SHIFT / MOD_WIN, VK_SNAPSHOT와 같은 값이며,
// Settings.cpp에서 static_assert로 어긋나지 않는지 확인한다.
inline constexpr uint32_t kModAlt = 0x0001;
inline constexpr uint32_t kModControl = 0x0002;
inline constexpr uint32_t kModShift = 0x0004;
inline constexpr uint32_t kModWin = 0x0008;
inline constexpr uint32_t kVkPrintScreen = 0x2C;

// 전역 단축키 하나. key가 0이면 "사용 안 함"이다.
struct Hotkey {
  uint32_t modifiers = 0;
  uint32_t key = 0;

  bool Enabled() const { return key != 0; }
  bool operator==(const Hotkey& other) const {
    return modifiers == other.modifiers && key == other.key;
  }
};

// ---------------------------------------------------------------------------
// 추천 기본 단축키 — Win+Shift 계열로 통일.
//
// PrintScreen을 쓰지 않는다. 70% 배열처럼 PrintScreen이 아예 없는 키보드가
// 흔하고, 있더라도 손을 옮겨야 한다. 네 개가 한 묶음으로 읽히도록 머리글자를
// 맞췄다: Select / Full / Active / Dasi(다시).
//
// RegisterHotKey로 실측해 비어 있는 조합만 골랐다. Win+Shift+R, T, V, W, M과
// Win+Shift+숫자, Win+Shift+화살표는 윈도우가 이미 쓰고 있다 — 가로채기를 켜면
// 뺏을 수는 있지만 원래 기능(창을 다른 모니터로 보내기 등)을 잃으므로 피했다.
//
// 넷 중 Win+Shift+S만 윈도우 소유라 키보드 후크가 필요하고(아래
// grab_reserved_hotkeys), 나머지 셋은 RegisterHotKey로 그냥 등록된다.
// ---------------------------------------------------------------------------
inline constexpr Hotkey kDefaultHotkeyRegion{kModWin | kModShift, 'S'};
inline constexpr Hotkey kDefaultHotkeyMonitor{kModWin | kModShift, 'F'};
inline constexpr Hotkey kDefaultHotkeyWindow{kModWin | kModShift, 'A'};
inline constexpr Hotkey kDefaultHotkeyRepeat{kModWin | kModShift, 'D'};

// 색 견본 칸 수. 숫자 키 1~8과 짝이라 여덟로 고정이다.
inline constexpr int kPaletteSlots = 8;
// 최근 색을 몇 개까지 들고 있을지.
inline constexpr int kRecentColors = 12;
// 선 굵기 범위(px).
inline constexpr float kMinThickness = 1.0f;
inline constexpr float kMaxThickness = 48.0f;

// 처음 보는 사람에게 내놓는 여덟 색.
//
// 빨강이 기본이다 — 캡처에 표시를 남기는 일이 대부분이라 바탕에서 제일
// 잘 뜨는 색을 첫 칸에 둔다. 나머지는 색상환을 고르게 돈다.
std::vector<std::wstring> DefaultPalette();

// 설정은 플랫 JSON 한 겹으로만 쓴다.
// 중첩이 필요해질 만큼 복잡해지면 그때 파서를 교체한다.
struct Settings {
  std::wstring save_directory;  // 비우면 Pictures\quriCapture
  std::wstring filename_template = L"quriCapture_{date}_{time}";
  ImageFormat format = ImageFormat::Png;
  uint32_t jpeg_quality = 90;

  bool copy_to_clipboard = true;
  bool save_to_file = true;
  bool include_cursor = false;
  bool show_magnifier = true;
  bool show_capture_border = false;
  bool notify_on_capture = true;

  // 트레이 풍선을 아예 띄우지 않는다. 캡처 알림뿐 아니라 실패·경고까지 전부
  // 막는 주 스위치다 — 화면 녹화나 발표 중에 풍선이 끼어드는 것을 막으려고
  // 두었다. 끈 동안에도 로그에는 그대로 남으므로 무슨 일이 있었는지는
  // 로그 파일에서 확인할 수 있다.
  //
  // notify_on_capture와는 층이 다르다. 저쪽은 "성공했다"는 알림 하나를 켜고
  // 끄는 것이고, 이쪽은 그 위에서 전부를 덮는다.
  bool mute_notifications = false;

  bool open_editor = false;  // 캡처 후 편집 창을 띄운다
  bool pin_capture = false;  // 캡처 결과를 화면에 고정한다

  // 편집 창의 자유선(펜·형광펜)을 얼마나 펴서 그릴지. 0이면 마우스가 지나간
  // 그대로, 100이면 손떨림을 거의 다 펴서 직선에 가깝게 만든다. 손떨림은
  // 사람마다 달라 한 번 맞춰 두면 계속 쓰게 되므로 설정에 남긴다.
  int stroke_smoothing = 35;

  // 툴바의 색 견본 여덟 칸. "#RRGGBB"(반투명이면 "#RRGGBBAA")로 적는다.
  //
  // 칸을 오른쪽 클릭해 바꿀 수 있고, 바꾼 값이 여기 남아 다음 실행에도
  // 이어진다. 비어 있거나 모자라면 기본 여덟 색으로 채운다 — 손으로
  // 고치다 한 줄을 지워도 툴바가 비지 않게 하려는 것이다.
  std::vector<std::wstring> palette;

  // 색 선택기에서 최근에 고른 색. 새 것이 앞에 온다.
  std::vector<std::wstring> recent_colors;

  // 지금 쓰는 선 굵기(px). 1~48 사이를 연속으로 쓴다. 전에는 미리 정해 둔
  // 네 값만 오갔는데, 4K 캡처에 3px는 거의 안 보이고 작은 영역에 12px는
  // 그림을 덮는다 — 캡처 크기가 제각각이라 고정값으로는 늘 모자라거나 넘쳤다.
  float stroke_thickness = 4.0f;

  // 주석의 불투명도 0~255. 255면 완전히 불투명.
  //
  // 영역을 강조하면서 그 안의 글자를 가리지 않으려는 쓰임이 있다.
  int stroke_alpha = 255;

  // 다른 앱이나 윈도우 자신이 이미 쥐고 있어 RegisterHotKey가 거절하는 조합을
  // 저수준 키보드 후크로 직접 가로챌지. Win+Shift+S가 바로 그런 조합이다.
  //
  // 기본 단축키가 Win+Shift 계열이고 그중 영역 캡처의 Win+Shift+S는 윈도우가
  // 쥐고 있다. 꺼 둔 채로 내면 설치하자마자 영역 캡처가 조용히 안 먹으므로
  // 켠 상태로 낸다. 끄면 영역 캡처만 못 쓰고 나머지 셋은 그대로 동작한다.
  bool grab_reserved_hotkeys = true;

  // 전역 단축키. 설정 파일에는 "Win+Shift+S" 같은 글자로 적힌다.
  Hotkey hotkey_region = kDefaultHotkeyRegion;
  Hotkey hotkey_monitor = kDefaultHotkeyMonitor;
  Hotkey hotkey_window = kDefaultHotkeyWindow;
  Hotkey hotkey_repeat = kDefaultHotkeyRepeat;

  // 설정 파일 경로. exe 옆에 config.json이 있으면 포터블 모드로 그것을 쓴다.
  static std::wstring ConfigPath();
  static std::wstring DefaultSaveDirectory();

  // 파일이 없으면 기본값을 유지하고 true를 돌려준다.
  bool Load();
  bool Save() const;

  // 비어 있는 항목을 기본값으로 채운다.
  void ApplyDefaults();

  // 네 단축키를 추천값(Win+Shift 계열)으로 되돌린다. 영역 캡처가 윈도우 소유
  // 조합이므로 가로채기도 같이 켠다 — 켜지 않으면 그 하나가 먹지 않는다.
  void ApplyRecommendedHotkeys();
};

}  // namespace qc
