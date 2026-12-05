#pragma once

#include <windows.h>

#include <cstdint>
#include <string>

#include "capture/CaptureService.h"
#include "capture/WindowDetector.h"
#include "render/WindowRenderer.h"

namespace qc {

struct Settings;

// ---------------------------------------------------------------------------
// 영역 선택 오버레이.
//
// 동작 방식은 "먼저 얼리고 나중에 자른다"이다. 캡처는 이 창이 뜨기 전에 이미
// 끝나 있고, 여기서는 그 정지 화면을 배경으로 깔아 둔 채 영역만 고른다.
// 덕분에 영상 재생 중에도 사용자가 본 그 프레임이 정확히 잘린다.
//
// 성능예산 6.3-①에 따라 창과 스왑체인은 트레이 상주 시점에 미리 만들어
// 숨겨 두고, 호출 시에는 ShowWindow만 한다.
// ---------------------------------------------------------------------------
class SelectionOverlay {
 public:
  struct Result {
    bool confirmed = false;
    Rect region{};
  };

  ~SelectionOverlay();

  bool Initialize(D3DContext& d3d);
  void Shutdown();

  // 디스플레이 구성이 바뀌면 창 크기와 스왑체인을 다시 맞춘다.
  bool RebuildForDisplayChange();

  // 스왑체인/D2D 자원만 반납한다. 창과 창 클래스는 그대로 두므로 다음 캡처는
  // EnsureRenderer()로 다시 만들어진다. 유휴 메모리 회수용(성능예산 6.2).
  void ReleaseRenderer();

  Result Run(CaptureService& service, const CaptureResult& frozen, const Settings& settings);

  bool IsActive() const { return active_; }

 private:
  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT HandleMessage(UINT message, WPARAM wparam, LPARAM lparam);

  bool CreateOverlayWindow();
  bool EnsureRenderer();
  void Render();
  void DrawSelection(const Rect& selection, float scale);
  void DrawMagnifier(float scale);
  void DrawHint(float scale);
  void DrawWindowHighlight(float scale);
  // 아직 드래그를 시작하지 않았을 때 커서 아래 창을 집어 준다.
  const WindowInfo* HoveredWindow() const;
  void DrawInfoBox(const std::wstring& text, float x, float y, float scale, bool align_right,
                   bool align_bottom);
  void UpdateCursorSample();
  Rect CurrentSelection() const;
  Rect MonitorRectUnderCursor() const;
  float UiScale() const;
  // why는 로그에만 쓴다. 취소가 왜 일어났는지 뒤에서 가릴 방법이 이것뿐이다.
  void Finish(bool confirmed, const wchar_t* why);

  HWND hwnd_ = nullptr;
  HCURSOR cross_cursor_ = nullptr;
  D3DContext* d3d_ = nullptr;
  CaptureService* service_ = nullptr;
  const CaptureResult* frozen_ = nullptr;
  const Settings* settings_ = nullptr;

  WindowRenderer renderer_;
  Rect desktop_{};
  POINT anchor_{};
  POINT cursor_{};

  WindowDetector windows_;
  bool window_pick_ = true;  // 드래그 전에는 창 집기 모드

  bool dragging_ = false;
  bool has_selection_ = false;
  bool active_ = false;
  bool done_ = false;
  bool had_focus_ = false;
  Result result_{};

  bool sample_valid_ = false;
  uint8_t sample_rgb_[3]{};
};

}  // namespace qc
