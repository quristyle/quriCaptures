#include "editor/Document.h"

#include <algorithm>
#include <cmath>

namespace qc {
namespace {

// 펜 자취에서 점을 새로 받아들이는 최소 이동 거리의 제곱 (1.2픽셀).
//
// 여기서는 완전히 겹치는 점만 걷어낸다. 손떨림을 펴는 일은 그릴 때
// Shape::smoothing으로 하므로(Canvas의 SmoothPoints), 여기서 미리 버리면
// 값을 낮춰도 되살릴 수 없는 손실이 된다. 한 번 버린 점은 끝이다.
constexpr float kStrokeMinStepSq = 1.44f;

float Dist(D2D1_POINT_2F a, D2D1_POINT_2F b) {
  const float dx = a.x - b.x;
  const float dy = a.y - b.y;
  return std::sqrt(dx * dx + dy * dy);
}

// 점과 선분 사이 거리. 선·화살표·펜 히트테스트에 쓴다.
float DistanceToSegment(D2D1_POINT_2F p, D2D1_POINT_2F a, D2D1_POINT_2F b) {
  const float dx = b.x - a.x;
  const float dy = b.y - a.y;
  const float len_sq = dx * dx + dy * dy;
  if (len_sq <= 0.0001f) {
    return Dist(p, a);
  }
  float t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq;
  t = (std::max)(0.0f, (std::min)(1.0f, t));
  const D2D1_POINT_2F proj{a.x + t * dx, a.y + t * dy};
  return Dist(p, proj);
}

Rect NormalizedRect(D2D1_POINT_2F a, D2D1_POINT_2F b, float pad) {
  const float left = (std::min)(a.x, b.x) - pad;
  const float top = (std::min)(a.y, b.y) - pad;
  const float right = (std::max)(a.x, b.x) + pad;
  const float bottom = (std::max)(a.y, b.y) + pad;
  return Rect{static_cast<int32_t>(std::floor(left)), static_cast<int32_t>(std::floor(top)),
              static_cast<int32_t>(std::ceil(right)), static_cast<int32_t>(std::ceil(bottom))};
}

}  // namespace

bool IsMaskKind(ShapeKind kind) {
  return kind == ShapeKind::Mosaic || kind == ShapeKind::Blur;
}

bool IsStrokeKind(ShapeKind kind) {
  return kind == ShapeKind::Pen || kind == ShapeKind::Highlighter;
}

// ---------------------------------------------------------------------------
// Shape
// ---------------------------------------------------------------------------

Rect Shape::Bounds() const {
  const float pad = (std::max)(thickness, 2.0f);

  if (IsStrokeKind(kind)) {
    if (points.empty()) {
      return Rect{};
    }
    float left = points[0].x, top = points[0].y, right = points[0].x, bottom = points[0].y;
    for (const auto& pt : points) {
      left = (std::min)(left, pt.x);
      top = (std::min)(top, pt.y);
      right = (std::max)(right, pt.x);
      bottom = (std::max)(bottom, pt.y);
    }
    return NormalizedRect(D2D1_POINT_2F{left, top}, D2D1_POINT_2F{right, bottom}, pad);
  }

  if (kind == ShapeKind::Number) {
    const float r = font_size;
    return NormalizedRect(D2D1_POINT_2F{p0.x - r, p0.y - r}, D2D1_POINT_2F{p0.x + r, p0.y + r},
                          2.0f);
  }

  return NormalizedRect(p0, p1, kind == ShapeKind::Text ? 2.0f : pad);
}

bool Shape::HitTest(D2D1_POINT_2F point, float tolerance) const {
  const float tol = (std::max)(tolerance, thickness * 0.5f + 2.0f);

  switch (kind) {
    case ShapeKind::Line:
    case ShapeKind::Arrow:
      return DistanceToSegment(point, p0, p1) <= tol;

    case ShapeKind::Pen:
    case ShapeKind::Highlighter: {
      for (size_t i = 1; i < points.size(); ++i) {
        if (DistanceToSegment(point, points[i - 1], points[i]) <= tol) {
          return true;
        }
      }
      return !points.empty() && Dist(point, points.front()) <= tol;
    }

    case ShapeKind::Number:
      return Dist(point, p0) <= font_size + tol;

    case ShapeKind::Ellipse: {
      // 타원 방정식으로 판정한다. 채우기면 내부 전체, 아니면 테두리 근처만.
      const float cx = (p0.x + p1.x) * 0.5f;
      const float cy = (p0.y + p1.y) * 0.5f;
      const float rx = std::fabs(p1.x - p0.x) * 0.5f;
      const float ry = std::fabs(p1.y - p0.y) * 0.5f;
      if (rx < 0.5f || ry < 0.5f) {
        return false;
      }
      const float nx = (point.x - cx) / rx;
      const float ny = (point.y - cy) / ry;
      const float v = nx * nx + ny * ny;
      if (filled) {
        return v <= 1.0f;
      }
      const float band = tol / (std::min)(rx, ry) * 2.0f;
      return v >= 1.0f - band && v <= 1.0f + band;
    }

    case ShapeKind::Rectangle: {
      const Rect outer = NormalizedRect(p0, p1, tol);
      const bool inside_outer = point.x >= outer.left && point.x <= outer.right &&
                                point.y >= outer.top && point.y <= outer.bottom;
      if (!inside_outer) {
        return false;
      }
      if (filled) {
        return true;
      }
      const Rect inner = NormalizedRect(p0, p1, -tol);
      const bool inside_inner = !inner.IsEmpty() && point.x >= inner.left &&
                                point.x <= inner.right && point.y >= inner.top &&
                                point.y <= inner.bottom;
      return !inside_inner;  // 테두리 근처만
    }

    case ShapeKind::Text:
    case ShapeKind::Mosaic:
    case ShapeKind::Blur: {
      const Rect r = NormalizedRect(p0, p1, tol);
      return point.x >= r.left && point.x <= r.right && point.y >= r.top && point.y <= r.bottom;
    }
  }
  return false;
}

void Shape::Move(float dx, float dy) {
  p0.x += dx;
  p0.y += dy;
  p1.x += dx;
  p1.y += dy;
  for (auto& pt : points) {
    pt.x += dx;
    pt.y += dy;
  }
}

void Shape::SetDragEnd(D2D1_POINT_2F point) {
  if (IsStrokeKind(kind)) {
    // 마우스는 제자리에서도 점을 초당 수백 개씩 쏟아 낸다. 같은 자리가
    // 겹겹이 쌓이면 곡선을 만들 때 0으로 나누는 자리가 생기므로 그것만 막는다.
    // 손떨림을 펴는 일은 그릴 때 smoothing이 맡는다.
    if (!points.empty()) {
      const float dx = point.x - points.back().x;
      const float dy = point.y - points.back().y;
      if (dx * dx + dy * dy < kStrokeMinStepSq) {
        return;
      }
    }
    points.push_back(point);
  } else {
    p1 = point;
  }
}

// --- 크기 조절 핸들 ------------------------------------------------------
//
// 핸들 좌표는 전부 이미지 좌표로 돌려준다. 화면에서 일정한 크기로 그리고
// 집는 일은 Canvas가 뷰 좌표로 바꿔서 한다 — 줌을 바꿔도 손맛이 같아야 한다.

namespace {

// 네 모서리 순서: 0=좌상 1=우상 2=좌하 3=우하
D2D1_POINT_2F CornerOf(float l, float t, float r, float b, int index) {
  switch (index) {
    case 0: return D2D1_POINT_2F{l, t};
    case 1: return D2D1_POINT_2F{r, t};
    case 2: return D2D1_POINT_2F{l, b};
    default: return D2D1_POINT_2F{r, b};
  }
}

}  // namespace

int Shape::HandleCount() const {
  if (kind == ShapeKind::Line || kind == ShapeKind::Arrow) {
    return 2;
  }
  if (IsStrokeKind(kind) && points.size() < 2) {
    return 0;  // 점 하나짜리 펜 자국은 늘릴 것이 없다
  }
  return 4;
}

D2D1_POINT_2F Shape::HandlePoint(int index) const {
  if (index < 0 || index >= HandleCount()) {
    return D2D1_POINT_2F{};
  }

  if (kind == ShapeKind::Line || kind == ShapeKind::Arrow) {
    return index == 0 ? p0 : p1;
  }

  if (kind == ShapeKind::Number) {
    const float r = font_size;
    return CornerOf(p0.x - r, p0.y - r, p0.x + r, p0.y + r, index);
  }

  if (IsStrokeKind(kind)) {
    float l = points[0].x, t = points[0].y, r = points[0].x, b = points[0].y;
    for (const auto& pt : points) {
      l = (std::min)(l, pt.x);
      t = (std::min)(t, pt.y);
      r = (std::max)(r, pt.x);
      b = (std::max)(b, pt.y);
    }
    return CornerOf(l, t, r, b, index);
  }

  return CornerOf((std::min)(p0.x, p1.x), (std::min)(p0.y, p1.y), (std::max)(p0.x, p1.x),
                  (std::max)(p0.y, p1.y), index);
}

void Shape::DragHandle(int index, D2D1_POINT_2F point) {
  if (index < 0 || index >= HandleCount()) {
    return;
  }

  if (kind == ShapeKind::Line || kind == ShapeKind::Arrow) {
    (index == 0 ? p0 : p1) = point;
    return;
  }

  if (kind == ShapeKind::Number) {
    // 중심은 그대로 두고 반지름만 바꾼다. 더 먼 축을 따른다.
    const float r = (std::max)(std::fabs(point.x - p0.x), std::fabs(point.y - p0.y));
    font_size = (std::max)(6.0f, r);
    return;
  }

  // 여기부터는 "반대쪽 모서리는 고정, 잡은 모서리만 따라온다".
  const D2D1_POINT_2F anchor = HandlePoint(3 - index);  // 0↔3, 1↔2
  float l = (std::min)(anchor.x, point.x);
  float t = (std::min)(anchor.y, point.y);
  float r = (std::max)(anchor.x, point.x);
  float b = (std::max)(anchor.y, point.y);

  // 0으로 찌그러뜨리면 되돌릴 방법이 없어진다. 최소 크기를 둔다.
  constexpr float kMin = 4.0f;
  if (r - l < kMin) r = l + kMin;
  if (b - t < kMin) b = t + kMin;

  if (IsStrokeKind(kind)) {
    // 자취는 통째로 비례해서 늘린다. 옛 상자에서 새 상자로 보내는 선형 사상.
    const D2D1_POINT_2F old_tl = HandlePoint(0);
    const D2D1_POINT_2F old_br = HandlePoint(3);
    const float ow = old_br.x - old_tl.x;
    const float oh = old_br.y - old_tl.y;
    // 세로선처럼 한 축이 납작한 자취는 그 축을 건드리지 않는다 (0으로 나누지 않기).
    const float sx = ow > 0.01f ? (r - l) / ow : 1.0f;
    const float sy = oh > 0.01f ? (b - t) / oh : 1.0f;
    for (auto& pt : points) {
      pt.x = l + (pt.x - old_tl.x) * sx;
      pt.y = t + (pt.y - old_tl.y) * sy;
    }
    return;
  }

  p0 = D2D1_POINT_2F{l, t};
  p1 = D2D1_POINT_2F{r, b};
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

void Document::Reset(CpuImage image) {
  image_ = std::move(image);
  state_ = DocState{};
  undo_.clear();
  redo_.clear();
  dirty_ = false;
  interactive_ = false;
}

Rect Document::EffectiveCrop() const {
  if (state_.crop.IsEmpty()) {
    return Rect{0, 0, static_cast<int32_t>(image_.width), static_cast<int32_t>(image_.height)};
  }
  return state_.crop;
}

void Document::PushUndo() {
  undo_.push_back(state_);
  if (undo_.size() > kMaxUndo) {
    undo_.erase(undo_.begin());
  }
  redo_.clear();
  dirty_ = true;
}

void Document::AddShape(const Shape& shape) {
  PushUndo();
  state_.shapes.push_back(shape);
}

void Document::ReplaceShape(size_t index, const Shape& shape) {
  if (index >= state_.shapes.size()) {
    return;
  }
  PushUndo();
  state_.shapes[index] = shape;
}

void Document::RemoveShape(size_t index) {
  if (index >= state_.shapes.size()) {
    return;
  }
  PushUndo();
  state_.shapes.erase(state_.shapes.begin() + static_cast<ptrdiff_t>(index));
}

void Document::MoveShape(size_t index, float dx, float dy) {
  if (index >= state_.shapes.size()) {
    return;
  }
  PushUndo();
  state_.shapes[index].Move(dx, dy);
}

void Document::SetCrop(const Rect& crop) {
  PushUndo();
  state_.crop = crop;
}

void Document::Rotate(int delta_degrees) {
  PushUndo();
  state_.rotation = ((state_.rotation + delta_degrees) % 360 + 360) % 360;
}

void Document::ClearAll() {
  if (state_.shapes.empty() && state_.crop.IsEmpty() && state_.rotation == 0) {
    return;
  }
  PushUndo();
  state_.shapes.clear();
  state_.crop = Rect{};
  state_.rotation = 0;
}

void Document::BeginInteractive() {
  if (interactive_) {
    return;
  }
  PushUndo();
  interactive_ = true;
}

void Document::UpdateInteractiveShape(size_t index, const Shape& shape) {
  if (index < state_.shapes.size()) {
    state_.shapes[index] = shape;  // 스냅샷 없이 덮어쓴다
  }
}

void Document::EndInteractive() { interactive_ = false; }

bool Document::Undo() {
  if (undo_.empty()) {
    return false;
  }
  redo_.push_back(state_);
  state_ = undo_.back();
  undo_.pop_back();
  dirty_ = true;
  return true;
}

bool Document::Redo() {
  if (redo_.empty()) {
    return false;
  }
  undo_.push_back(state_);
  state_ = redo_.back();
  redo_.pop_back();
  dirty_ = true;
  return true;
}

int Document::HitTest(D2D1_POINT_2F point, float tolerance) const {
  // 위에 그려진 것이 먼저 잡혀야 하므로 뒤에서부터 본다.
  for (size_t i = state_.shapes.size(); i-- > 0;) {
    if (state_.shapes[i].HitTest(point, tolerance)) {
      return static_cast<int>(i);
    }
  }
  return -1;
}

int Document::NextNumber() const {
  int highest = 0;
  for (const auto& shape : state_.shapes) {
    if (shape.kind == ShapeKind::Number) {
      highest = (std::max)(highest, shape.number);
    }
  }
  return highest + 1;
}

}  // namespace qc
