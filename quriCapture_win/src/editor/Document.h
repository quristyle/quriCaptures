#pragma once

#include <d2d1.h>

#include <cstdint>
#include <string>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

// 주석 객체의 종류. 저장 전까지 전부 벡터로 들고 있다가(비파괴 편집)
// 내보낼 때 한 번에 구워 넣는다.
enum class ShapeKind {
  Rectangle,
  Ellipse,
  Line,
  Arrow,
  Pen,
  Highlighter,
  Text,
  Number,
  Mosaic,
  Blur,
};

bool IsMaskKind(ShapeKind kind);
bool IsStrokeKind(ShapeKind kind);  // 점 목록으로 이루어진 것

// ---------------------------------------------------------------------------
// 주석 하나.
//
// 종류별로 다른 클래스를 두지 않고 한 구조체로 합쳤다. 이유는 Undo 때문이다.
// 아래 DocState를 통째로 복사해 스냅샷을 쌓는 방식이라 값 타입이어야 하고,
// 주석 수는 많아야 수십 개라 구조체가 조금 뚱뚱한 건 문제가 되지 않는다.
// 다형성을 쓰면 복제 코드를 직접 써야 하고 거기서 버그가 난다.
// ---------------------------------------------------------------------------
struct Shape {
  ShapeKind kind = ShapeKind::Rectangle;

  // 사각형·타원·마스킹·텍스트·번호: p0/p1이 경계 상자.
  // 직선·화살표: p0에서 p1로.
  D2D1_POINT_2F p0{};
  D2D1_POINT_2F p1{};

  // 펜·형광펜의 자취 (이미지 좌표계)
  std::vector<D2D1_POINT_2F> points;

  D2D1_COLOR_F color{1.0f, 0.231f, 0.188f, 1.0f};  // 기본 빨강
  float thickness = 3.0f;
  float font_size = 20.0f;
  bool filled = false;

  std::wstring text;  // Text
  int number = 0;     // Number
  int block = 12;     // Mosaic 블록 크기(이미지 픽셀)

  // 펜·형광펜 자취를 얼마나 다듬어 그릴지. 0이면 마우스가 지나간 그대로,
  // 1이면 손이 떨린 자리를 거의 다 펴서 직선에 가깝게 만든다.
  //
  // 점 목록 자체는 건드리지 않고 그릴 때만 적용한다. 그래야 값을 올렸다
  // 내려도 원래 자취가 그대로 남는다 — 한 번 버린 점은 되돌릴 수 없다.
  // 도형마다 따로 들고 있으므로 툴바의 값을 바꿔도 이미 그린 선은 그대로다.
  float smoothing = 0.35f;

  // 축 정렬 경계 상자(이미지 좌표). 선 굵기를 감안해 약간 넓힌다.
  Rect Bounds() const;
  // 이동/크기 조절 대상 판정용. tolerance는 이미지 좌표 단위.
  bool HitTest(D2D1_POINT_2F point, float tolerance) const;
  void Move(float dx, float dy);
  // 생성 중 드래그로 끝점을 갱신한다.
  void SetDragEnd(D2D1_POINT_2F point);

  // --- 크기 조절 핸들 ---
  // 선·화살표는 양 끝 2개, 나머지는 네 모서리 4개다. 번호 스티커는 모서리를
  // 끌면 글자 크기가 바뀐다 (원이라 가로세로를 따로 줄 수 없다).
  int HandleCount() const;
  D2D1_POINT_2F HandlePoint(int index) const;  // 이미지 좌표
  void DragHandle(int index, D2D1_POINT_2F point);
};

// 한 시점의 문서 상태 전체. Undo는 이걸 통째로 쌓는다.
struct DocState {
  std::vector<Shape> shapes;
  Rect crop{};         // 비어 있으면 자르지 않음 (이미지 좌표)
  int rotation = 0;    // 0 / 90 / 180 / 270 (시계방향)
};

// ---------------------------------------------------------------------------
// 에디터 문서 = 배경 이미지(불변) + 주석 상태(가변) + Undo/Redo 스택.
//
// 배경 이미지는 캡처 결과 그대로 두고 절대 고치지 않는다. 모자이크조차
// 원본에서 샘플링해 그릴 뿐이라, 지웠다가 되돌려도 화질이 상하지 않는다.
// ---------------------------------------------------------------------------
class Document {
 public:
  void Reset(CpuImage image);

  const CpuImage& Image() const { return image_; }
  uint32_t Width() const { return image_.width; }
  uint32_t Height() const { return image_.height; }
  bool IsValid() const { return image_.IsValid(); }

  const DocState& State() const { return state_; }
  const std::vector<Shape>& Shapes() const { return state_.shapes; }
  const Rect& Crop() const { return state_.crop; }
  int Rotation() const { return state_.rotation; }

  // 잘라낸 뒤의 크기(회전 전). 크롭이 없으면 원본 크기.
  Rect EffectiveCrop() const;

  // --- 편집 (전부 Undo 스냅샷을 먼저 남긴다) ---
  void AddShape(const Shape& shape);
  void ReplaceShape(size_t index, const Shape& shape);
  void RemoveShape(size_t index);
  void MoveShape(size_t index, float dx, float dy);
  void SetCrop(const Rect& crop);
  void Rotate(int delta_degrees);
  void ClearAll();

  // 드래그처럼 한 동작이 여러 번 갱신될 때: 시작할 때 한 번만 스냅샷을 남기고
  // 이후 갱신은 스냅샷 없이 덮어쓴다.
  void BeginInteractive();
  void UpdateInteractiveShape(size_t index, const Shape& shape);
  void EndInteractive();

  bool CanUndo() const { return !undo_.empty(); }
  bool CanRedo() const { return !redo_.empty(); }
  bool Undo();
  bool Redo();

  bool Dirty() const { return dirty_; }
  void MarkClean() { dirty_ = false; }

  // 위에 있는 것부터 검사해 맞는 주석의 인덱스를 돌려준다. 없으면 -1.
  int HitTest(D2D1_POINT_2F point, float tolerance) const;

  // 다음 번호 스티커에 쓸 숫자.
  int NextNumber() const;

 private:
  void PushUndo();

  CpuImage image_;
  DocState state_;
  std::vector<DocState> undo_;
  std::vector<DocState> redo_;
  bool dirty_ = false;
  bool interactive_ = false;

  // 스냅샷이 무한정 쌓이지 않게 상한을 둔다. 주석 수십 개짜리 상태라
  // 개당 수 KB 수준이지만 펜 자취가 길면 커질 수 있다.
  static constexpr size_t kMaxUndo = 100;
};

}  // namespace qc
