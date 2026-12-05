#pragma once

#include <windows.h>

#include <d2d1.h>

#include <vector>

#include "common/Color.h"
#include "common/ComPtr.h"
#include "render/WindowRenderer.h"

namespace qc {

class D3DContext;

// ---------------------------------------------------------------------------
// 색 선택기.
//
// 툴바의 견본 여덟 칸만으로는 모자랄 때 쓴다. 쓰다 보면 "이 캡처 안에 있는
// 그 색"으로 표시하고 싶은 일이 많은데, 고정 팔레트로는 할 수 없다.
//
//   ┌──────────────────────────────┐
//   │  채도·명도 사각형             │   가로 = 채도, 세로 = 명도
//   ├──────────────────────────────┤
//   │  색상 띠                      │   가로 = 색상(0~360°)
//   ├──────────────────────────────┤
//   │  투명도 띠                    │   바탕이 체커보드
//   ├──────┬───────────┬───────────┤
//   │ 미리 │ #RRGGBB   │ 스포이드  │
//   ├──────┴───────────┴───────────┤
//   │  최근 쓴 색                   │
//   ├──────────────────────────────┤
//   │              [취소] [확인]    │
//   └──────────────────────────────┘
//
// **스포이드**가 이 창의 핵심이다. 누르면 선택기를 잠깐 감추고 마우스를
// 잡아, 화면 아무 데나 찍으면 그 자리의 색을 가져온다.
//
// 모달이다. 색을 고르는 일은 길어야 몇 초라 그동안 편집 창을 막아도 된다.
// (에디터 자체가 모달이 아닌 것과는 사정이 다르다 — 그쪽은 몇 분씩 열려 있다)
// ---------------------------------------------------------------------------
class ColorPicker {
 public:
  // 고르면 true와 함께 `out`에 담아 준다. 취소하면 false.
  //
  // `anchor`는 화면 좌표. 그 아래에 띄우되 화면 밖으로 나가면 당겨 준다.
  static bool Show(D3DContext& d3d, HINSTANCE instance, HWND owner,
                   const D2D1_COLOR_F& initial, const std::vector<D2D1_COLOR_F>& recent,
                   POINT anchor, D2D1_COLOR_F& out);

 private:
  enum class Hit {
    None,
    SvSquare,
    HueStrip,
    AlphaStrip,
    HexField,
    Eyedropper,
    Recent,
    Ok,
    Cancel,
  };

  static LRESULT CALLBACK StaticWndProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam);
  LRESULT WndProc(UINT message, WPARAM wparam, LPARAM lparam);

  bool Create(D3DContext& d3d, HINSTANCE instance, HWND owner, POINT anchor);
  void Destroy();
  void Render();
  void Invalidate();
  void Finish(bool accepted);

  Hit HitTest(POINT point, int& recent_index) const;
  void OnPress(Hit hit, POINT point, int recent_index);
  void OnDrag(POINT point);
  void PickFromScreen();

  void SetSv(POINT point);
  void SetHue(POINT point);
  void SetAlpha(POINT point);

  D2D1_COLOR_F Color() const;
  void SetColor(const D2D1_COLOR_F& color);

  // 띠와 사각형은 픽셀마다 색이 달라 D2D 도형으로는 못 그린다. CPU로 한 번
  // 만들어 비트맵으로 올리고, 값이 바뀔 때만 다시 만든다.
  void RebuildSvBitmap();
  void RebuildHueBitmap();
  void RebuildAlphaBitmap();

  void DrawCheckerboard(const D2D1_RECT_F& rect, float cell);

  HWND hwnd_ = nullptr;
  WindowRenderer renderer_;
  float scale_ = 1.0f;

  float hue_ = 0.0f;
  float sat_ = 1.0f;
  float val_ = 1.0f;
  float alpha_ = 1.0f;

  std::vector<D2D1_COLOR_F> recent_;

  ComPtr<ID2D1Bitmap1> sv_bitmap_;
  ComPtr<ID2D1Bitmap1> hue_bitmap_;
  ComPtr<ID2D1Bitmap1> alpha_bitmap_;
  float sv_bitmap_hue_ = -1.0f;
  bool alpha_bitmap_dirty_ = true;

  Hit dragging_ = Hit::None;
  Hit hover_ = Hit::None;
  int hover_recent_ = -1;

  // 16진 칸을 고쳐 쓰는 중이면 그 글자 (앞의 '#'은 빼고).
  bool editing_hex_ = false;
  std::wstring hex_buffer_;

  bool done_ = false;
  bool accepted_ = false;
};

}  // namespace qc
