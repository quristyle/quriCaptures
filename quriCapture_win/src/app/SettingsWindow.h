#pragma once

#include <windows.h>

#include <functional>
#include <vector>

#include "app/Settings.h"

namespace qc {

// ---------------------------------------------------------------------------
// 설정 창.
//
// 리소스 스크립트의 대화상자 템플릿 대신 코드로 컨트롤을 만든다. 항목이
// 늘고 줄 때 .rc의 좌표와 ID를 따로 맞춰 줄 필요가 없고, DPI 배율을 직접
// 곱할 수 있어서다 (대화상자 단위는 Per-Monitor V2에서 그대로 맞지 않는다).
//
// 대신 탭 이동과 기본 버튼은 공짜로 따라오지 않으므로, 앱의 메시지 루프가
// PreTranslate()를 거쳐 IsDialogMessage를 태워 줘야 한다.
// ---------------------------------------------------------------------------
class SettingsWindow {
 public:
  // 설정이 바뀌어 저장된 뒤에 불린다. 앱이 다시 읽어 반영할 기회.
  using ApplyFn = std::function<void()>;
  // 창이 떠 있는 동안에는 전역 단축키를 비켜 줘야 한다. 그러지 않으면
  // 단축키 칸에서 PrintScreen을 눌러도 캡처가 먼저 시작돼 지정할 수 없다.
  using VisibilityFn = std::function<void(bool visible)>;

  ~SettingsWindow();

  void Attach(HINSTANCE instance, Settings* settings, ApplyFn apply,
              VisibilityFn on_visibility = {});
  void Show();
  void Close();

  // 메시지 루프에서 먼저 불러 준다. true면 이 창이 처리했다는 뜻.
  bool PreTranslate(MSG* message);

  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

 private:
  LRESULT HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

  bool EnsureWindow();
  void BuildControls();
  void LoadFromSettings();
  bool StoreToSettings();
  void BrowseForFolder();
  // Win+Shift+S는 눌러서 지정할 수 없어 버튼으로 넣는다. 넣기 전에 윈도우가
  // 그 조합을 이미 쥐고 있는지 물어보고, 쥐고 있으면 그대로 알려 준다.
  void UseWinShiftS();
  // 네 칸을 한 번에 추천 기본값(Win+Shift 계열)으로 채운다.
  void UseRecommendedHotkeys();
  void UpdateEnabledState();

  HWND Add(const wchar_t* klass, const wchar_t* text, DWORD style, int x, int y, int w, int h,
           int id);
  int S(int value) const;  // DPI 배율 적용

  HWND hwnd_ = nullptr;
  HINSTANCE instance_ = nullptr;
  Settings* settings_ = nullptr;
  ApplyFn apply_;
  VisibilityFn on_visibility_;
  HFONT font_ = nullptr;
  int dpi_ = 96;

  std::vector<HWND> controls_;
};

}  // namespace qc
