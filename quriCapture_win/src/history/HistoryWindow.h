#pragma once

#include <windows.h>

#include <functional>

#include "history/HistoryStore.h"

namespace qc {

// 히스토리에서 고른 항목으로 무엇을 할지.
enum class HistoryAction {
  Edit,
  Copy,
  Save,
  Pin,
  Delete,
  OpenFolder,
};

// ---------------------------------------------------------------------------
// 최근 캡처 목록 창.
//
// 핀과 같은 이유로 GDI로 그린다 — 정지 화면이고, 열려 있는 동안 스왑체인을
// 들고 있을 이유가 없다. 썸네일은 HistoryStore가 이미 들고 있으므로 여기는
// 배치와 입력만 맡는다.
//
// 창은 하나만 쓰고 재사용한다. 닫으면 파괴하지 않고 숨긴다 — 다시 열 때
// 빠르고, 보관함 자체는 App이 들고 있어 창이 없어도 쌓인다.
// ---------------------------------------------------------------------------
class HistoryWindow {
 public:
  using ActionFn = std::function<void(size_t index, HistoryAction action)>;

  ~HistoryWindow();

  void Attach(HINSTANCE instance, HistoryStore* store, ActionFn action);
  void Show();
  void Close();
  bool IsOpen() const;

  // 보관함이 바뀌었으니 다시 그리라고 알려 준다.
  void Refresh();

  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

 private:
  LRESULT HandleMessage(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);

  bool EnsureWindow();
  void Paint();
  void UpdateScroll();
  int CellAt(POINT client) const;
  RECT CellRect(int index) const;
  int Columns() const;
  void Invoke(HistoryAction action);
  void ShowMenu(POINT screen);
  void MoveSelection(int delta);

  HWND hwnd_ = nullptr;
  HINSTANCE instance_ = nullptr;
  HistoryStore* store_ = nullptr;
  ActionFn action_;
  HFONT font_ = nullptr;

  int selected_ = -1;
  int hover_ = -1;
  int scroll_ = 0;  // 픽셀
};

}  // namespace qc
