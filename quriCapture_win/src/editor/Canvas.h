#pragma once

#include <windows.h>

#include <d2d1_1.h>

#include <cstdint>
#include <map>

#include "capture/CaptureTypes.h"
#include "common/ComPtr.h"
#include "editor/Document.h"
#include "render/WindowRenderer.h"

namespace qc {

// ---------------------------------------------------------------------------
// 문서를 화면에 그리고, 화면 좌표와 이미지 좌표를 오가게 해 주는 층.
//
// 입력 처리와 도구 상태는 EditorWindow가 갖는다. 여기는 "어디에 어떻게
// 그리는가"만 안다.
//
// 좌표계는 둘이다:
//   - 문서(이미지) 좌표 — 주석이 저장되는 기준. 줌·팬·회전과 무관.
//   - 뷰(창) 좌표 — 마우스가 들어오는 기준.
// 둘 사이는 Transform() 행렬 하나로만 오간다. 이걸 두 벌로 나누면
// 반드시 어긋나므로 역행렬로만 되돌린다.
// ---------------------------------------------------------------------------
class Canvas {
 public:
  // 탭을 오갈 때 보던 자리를 그대로 되돌리기 위한 것. scale이 0이면 아직 한 번도
  // 맞춰 본 적이 없다는 뜻이고, 그때는 FitToViewport로 시작한다.
  struct ViewState {
    float scale = 0.0f;
    D2D1_POINT_2F pan{};
  };

  void Attach(WindowRenderer* renderer, Document* document);

  ViewState View() const { return ViewState{scale_, pan_}; }
  void SetView(const ViewState& view) {
    scale_ = view.scale;
    pan_ = view.pan;
  }

  // 캔버스가 쓸 창 안의 영역(툴바를 뺀 나머지).
  void SetViewport(const Rect& viewport);
  const Rect& Viewport() const { return viewport_; }

  // 배경 비트맵을 다시 만든다. 문서를 새로 열 때 한 번.
  bool RebuildBackground();
  void ReleaseResources();

  void FitToViewport();
  void SetZoom(float scale, D2D1_POINT_2F view_anchor);
  float Zoom() const { return scale_; }
  void Pan(float dx, float dy);
  void ResetView() { FitToViewport(); }

  // 좌표 변환
  D2D1::Matrix3x2F Transform() const;
  D2D1_POINT_2F ViewToDoc(D2D1_POINT_2F view) const;
  D2D1_POINT_2F DocToView(D2D1_POINT_2F doc) const;
  // 선택된 주석의 크기 조절 핸들 중 커서 아래 있는 것. 없으면 -1.
  // 뷰 좌표로 판정한다 — 핸들은 줌과 무관하게 같은 크기로 그려지므로.
  int HandleAt(D2D1_POINT_2F view, int selected_index) const;

  // 뷰에서의 1픽셀이 문서에서 몇 픽셀인지 (히트테스트 허용 오차용)
  float ViewToDocScale() const { return scale_ > 0.0f ? 1.0f / scale_ : 1.0f; }

  // 문서를 그린다. preview가 널이 아니면 "지금 그리는 중인" 임시 주석도 함께.
  void Render(const Shape* preview, int selected_index, const Rect* crop_preview);

  // 주석을 구워 넣은 최종 이미지를 만든다 (크롭·회전 반영).
  bool Export(CpuImage& out);

  // 크롭·회전을 반영한 출력 크기. 되돌리기로 이게 바뀌면 뷰를 다시 맞춰야 한다.
  void OutputSize(uint32_t& width, uint32_t& height) const;

 private:
  void DrawShapes(const Shape* preview, bool for_export);
  void DrawShape(const Shape& shape);
  void DrawMask(const Shape& shape);
  void DrawText(const Shape& shape);
  void DrawArrowHead(D2D1_POINT_2F from, D2D1_POINT_2F to, float thickness,
                     const D2D1_COLOR_F& color);
  void DrawSelection(int selected_index);
  void DrawCropOverlay(const Rect& crop);
  D2D1::Matrix3x2F DocToOutput() const;

  ID2D1Bitmap1* MosaicBitmap(const Shape& shape);
  ComPtr<ID2D1Effect> BlurEffect(const Shape& shape);
  // 펜·형광펜용 둥근 끝/둥근 이음새. 한 번 만들어 계속 쓴다.
  ID2D1StrokeStyle* RoundStroke();

  WindowRenderer* renderer_ = nullptr;
  Document* document_ = nullptr;
  ComPtr<ID2D1Bitmap1> background_;

  // 모자이크 블록 평균은 매 프레임 다시 계산하면 아깝다. 도형의 기하가
  // 바뀌지 않는 한 재사용한다.
  std::map<uint64_t, ComPtr<ID2D1Bitmap1>> mosaic_cache_;
  ComPtr<ID2D1StrokeStyle> round_stroke_;

  Rect viewport_{};
  float scale_ = 1.0f;
  D2D1_POINT_2F pan_{};  // 뷰포트 좌상단 기준 오프셋
};

}  // namespace qc
