#include "editor/Canvas.h"

#include <d2d1_1helper.h>
#include <d2d1effects.h>
#include <d2d1helper.h>

#include <algorithm>
#include <cmath>
#include <vector>

#include "common/Logger.h"
#include "common/StringUtil.h"

namespace qc {
namespace {

constexpr float kHandleSize = 7.0f;         // 뷰 픽셀 (줌과 무관하게 일정)
constexpr float kHighlighterAlpha = 0.35f;
constexpr float kMinZoom = 0.1f;
constexpr float kMaxZoom = 8.0f;

const D2D1_COLOR_F kCanvasBack{0.16f, 0.16f, 0.18f, 1.0f};
const D2D1_COLOR_F kAccent{0.231f, 0.510f, 0.965f, 1.0f};
const D2D1_COLOR_F kWhite{1.0f, 1.0f, 1.0f, 1.0f};

// ---------------------------------------------------------------------------
// 자유선 다듬기
//
// 손으로 그은 자취를 얼마나 펼지는 사람마다, 그림마다 다르다. 그래서 점
// 목록은 받은 그대로 두고 그릴 때만 다듬는다. 값을 올렸다 내려도 원래
// 자취가 그대로 남는 이유다.
//
// 두 단계로 나눈 데는 이유가 있다. 둘이 서로 다른 것을 지운다.
//
//   1단계 이동 평균 — 잔떨림을 없앤다. 높은 주파수만 깎아 내므로 선의
//        큰 흐름은 그대로 두고 지글거림만 사라진다.
//   2단계 RDP 솎기 — 큰 흐름 자체를 편다. 원래 선에서 eps픽셀보다 멀리
//        벗어나지 않는 점을 통째로 버리므로, eps를 키우면 완만한 곡선이
//        몇 개의 긴 직선으로 줄어든다. "대충 그어도 직선"이 여기서 나온다.
//
// 1단계만 쓰면 아무리 세게 걸어도 구불구불한 흐름이 남고, 2단계만 쓰면
// 떨림의 꼭짓점이 그대로 살아남아 오히려 각져 보인다.
// ---------------------------------------------------------------------------

// 이동 평균. 양 끝점은 건드리지 않는다 — 시작과 끝이 밀리면 사용자가 찍은
// 자리에서 선이 떠 버려서, 다듬은 게 아니라 틀어진 것으로 보인다.
std::vector<D2D1_POINT_2F> AverageSmooth(const std::vector<D2D1_POINT_2F>& pts, int half) {
  const int n = static_cast<int>(pts.size());
  if (half <= 0 || n < 3) {
    return pts;
  }
  std::vector<D2D1_POINT_2F> out(pts.size());
  for (int i = 0; i < n; ++i) {
    // 끝에 가까울수록 창을 좁힌다. 한쪽만 평균 내면 그쪽으로 끌려간다.
    const int w = (std::min)(half, (std::min)(i, n - 1 - i));
    float sx = 0.0f;
    float sy = 0.0f;
    for (int k = i - w; k <= i + w; ++k) {
      sx += pts[static_cast<size_t>(k)].x;
      sy += pts[static_cast<size_t>(k)].y;
    }
    const float count = static_cast<float>(2 * w + 1);
    out[static_cast<size_t>(i)] = D2D1::Point2F(sx / count, sy / count);
  }
  return out;
}

// Ramer-Douglas-Peucker. 원래 선에서 eps보다 가깝게 붙어 있는 점을 버린다.
// 재귀 대신 스택으로 돈다 — 수천 점짜리 자취에서 재귀 깊이를 믿을 수 없다.
std::vector<D2D1_POINT_2F> Simplify(const std::vector<D2D1_POINT_2F>& pts, float eps) {
  const size_t n = pts.size();
  if (eps <= 0.0f || n < 3) {
    return pts;
  }
  std::vector<bool> keep(n, false);
  keep.front() = true;
  keep.back() = true;

  std::vector<std::pair<size_t, size_t>> stack;
  stack.emplace_back(0, n - 1);
  const float eps_sq = eps * eps;

  while (!stack.empty()) {
    const auto [first, last] = stack.back();
    stack.pop_back();
    if (last <= first + 1) {
      continue;
    }
    const D2D1_POINT_2F a = pts[first];
    const D2D1_POINT_2F b = pts[last];
    const float dx = b.x - a.x;
    const float dy = b.y - a.y;
    const float len_sq = dx * dx + dy * dy;

    float worst = -1.0f;
    size_t worst_at = first;
    for (size_t i = first + 1; i < last; ++i) {
      const D2D1_POINT_2F p = pts[i];
      float d_sq = 0.0f;
      if (len_sq <= 0.0001f) {
        // 시작과 끝이 같은 자리다 (동그라미를 그린 경우). 거리로 잰다.
        const float ex = p.x - a.x;
        const float ey = p.y - a.y;
        d_sq = ex * ex + ey * ey;
      } else {
        // 선분까지의 수직거리. t를 자르지 않는 쪽이 맞다 — 선분 바깥으로
        // 삐져나간 점도 "멀다"로 쳐야 꺾인 자리가 살아남는다.
        const float cross = (p.x - a.x) * dy - (p.y - a.y) * dx;
        d_sq = cross * cross / len_sq;
      }
      if (d_sq > worst) {
        worst = d_sq;
        worst_at = i;
      }
    }

    if (worst > eps_sq) {
      keep[worst_at] = true;
      stack.emplace_back(first, worst_at);
      stack.emplace_back(worst_at, last);
    }
  }

  std::vector<D2D1_POINT_2F> out;
  out.reserve(n);
  for (size_t i = 0; i < n; ++i) {
    if (keep[i]) {
      out.push_back(pts[i]);
    }
  }
  return out;
}

// amount는 0~1. 0이면 손이 지나간 그대로, 1이면 거의 직선으로 편다.
std::vector<D2D1_POINT_2F> SmoothPoints(const std::vector<D2D1_POINT_2F>& pts, float amount) {
  const float a = (std::max)(0.0f, (std::min)(1.0f, amount));
  if (a <= 0.01f || pts.size() < 3) {
    return pts;
  }
  // 창 반폭 0~6칸. 이보다 넓히면 급하게 꺾은 자리까지 둥글려 버린다.
  const int half = static_cast<int>(std::lround(a * 6.0f));
  // eps는 제곱으로 키운다. 앞쪽은 미세 조정이고 뒤쪽에서 확 펴지도록 —
  // 선형으로 두면 중간부터 이미 너무 뭉개져 쓸 수 있는 구간이 좁아진다.
  const float eps = 0.4f + a * a * 14.0f;
  return Simplify(AverageSmooth(pts, half), eps);
}

// 손으로 그린 자취를 매끄러운 곡선으로 잇는다.
//
// 마우스가 주는 점을 곧이곧대로 직선으로 이으면 꺾인 자리가 각으로 남아
// 지글거린다. Catmull-Rom 곡선은 주어진 점을 하나도 빠짐없이 지나면서 그
// 사이만 둥글게 메우므로, 사용자가 그린 자취를 바꾸지 않고 모서리만 없앤다.
// 각 구간을 같은 모양의 3차 베지어로 바꿔 D2D에 넘긴다.
ComPtr<ID2D1PathGeometry> BuildStrokeGeometry(ID2D1DeviceContext* ctx,
                                              const std::vector<D2D1_POINT_2F>& pts) {
  ComPtr<ID2D1PathGeometry> geometry;
  if (ctx == nullptr || pts.size() < 2) {
    return geometry;
  }
  ComPtr<ID2D1Factory> factory;
  ctx->GetFactory(factory.GetAddressOf());
  if (factory == nullptr || FAILED(factory->CreatePathGeometry(geometry.GetAddressOf()))) {
    return {};
  }
  ComPtr<ID2D1GeometrySink> sink;
  if (FAILED(geometry->Open(sink.GetAddressOf()))) {
    return {};
  }

  const size_t count = pts.size();
  sink->BeginFigure(pts.front(), D2D1_FIGURE_BEGIN_HOLLOW);
  for (size_t i = 0; i + 1 < count; ++i) {
    // 양 끝에는 바깥 이웃이 없다. 자기 자신을 한 번 더 써서 끝이 튀지 않게 한다.
    const D2D1_POINT_2F& before = pts[i == 0 ? 0 : i - 1];
    const D2D1_POINT_2F& from = pts[i];
    const D2D1_POINT_2F& to = pts[i + 1];
    const D2D1_POINT_2F& after = pts[i + 2 < count ? i + 2 : count - 1];
    // 1/6은 Catmull-Rom을 베지어로 옮길 때 나오는 상수다. 임의의 값이 아니다.
    D2D1_POINT_2F c1 =
        D2D1::Point2F(from.x + (to.x - before.x) / 6.0f, from.y + (to.y - before.y) / 6.0f);
    D2D1_POINT_2F c2 =
        D2D1::Point2F(to.x - (after.x - from.x) / 6.0f, to.y - (after.y - from.y) / 6.0f);

    // 점 간격이 고르면 위 식이 알아서 구간 길이의 1/3을 내놓는다. 그런데
    // 다듬기로 솎아 내고 나면 간격이 들쭉날쭉해져서, 짧은 구간에 긴 손잡이가
    // 붙어 곡선이 되돌아 나가거나 고리를 만든다. 손잡이를 구간 길이의 1/3로
    // 자르면 고른 간격에서는 아무것도 달라지지 않고 그 경우만 막힌다.
    const float seg = std::sqrt((to.x - from.x) * (to.x - from.x) +
                                (to.y - from.y) * (to.y - from.y));
    const float limit = seg / 3.0f;
    auto clamp_handle = [limit](D2D1_POINT_2F anchor, D2D1_POINT_2F handle) {
      const float hx = handle.x - anchor.x;
      const float hy = handle.y - anchor.y;
      const float len = std::sqrt(hx * hx + hy * hy);
      if (len <= limit || len <= 0.0001f) {
        return handle;
      }
      const float k = limit / len;
      return D2D1::Point2F(anchor.x + hx * k, anchor.y + hy * k);
    };
    c1 = clamp_handle(from, c1);
    c2 = clamp_handle(to, c2);

    sink->AddBezier(D2D1::BezierSegment(c1, c2, to));
  }
  sink->EndFigure(D2D1_FIGURE_END_OPEN);
  if (FAILED(sink->Close())) {
    return {};
  }
  return geometry;
}

// 마스킹 도형이 실제로 덮는 사각형. Bounds()는 선 굵기만큼 넓히므로 쓰지 않는다.
Rect MaskRect(const Shape& shape, uint32_t img_w, uint32_t img_h) {
  const int32_t left = static_cast<int32_t>(std::floor((std::min)(shape.p0.x, shape.p1.x)));
  const int32_t top = static_cast<int32_t>(std::floor((std::min)(shape.p0.y, shape.p1.y)));
  const int32_t right = static_cast<int32_t>(std::ceil((std::max)(shape.p0.x, shape.p1.x)));
  const int32_t bottom = static_cast<int32_t>(std::ceil((std::max)(shape.p0.y, shape.p1.y)));
  return Rect{left, top, right, bottom}.Intersect(
      Rect{0, 0, static_cast<int32_t>(img_w), static_cast<int32_t>(img_h)});
}

D2D1_RECT_F ToD2D(const Rect& r) {
  return D2D1::RectF(static_cast<float>(r.left), static_cast<float>(r.top),
                     static_cast<float>(r.right), static_cast<float>(r.bottom));
}

D2D1_RECT_F NormalizedRectF(D2D1_POINT_2F a, D2D1_POINT_2F b) {
  return D2D1::RectF((std::min)(a.x, b.x), (std::min)(a.y, b.y), (std::max)(a.x, b.x),
                     (std::max)(a.y, b.y));
}

uint64_t MosaicKey(const Shape& shape) {
  auto q = [](float v) {
    return static_cast<uint64_t>(static_cast<uint32_t>(std::lround(v)) & 0xFFFFu);
  };
  uint64_t key = (q(shape.p0.x) << 48) | (q(shape.p0.y) << 32) | (q(shape.p1.x) << 16) |
                 q(shape.p1.y);
  // 블록 크기가 달라지면 다른 그림이므로 섞어 준다.
  key ^= static_cast<uint64_t>(shape.block) * 0x9E3779B97F4A7C15ull;
  return key;
}

}  // namespace

void Canvas::Attach(WindowRenderer* renderer, Document* document) {
  renderer_ = renderer;
  document_ = document;
  background_.Reset();
  mosaic_cache_.clear();
}

void Canvas::SetViewport(const Rect& viewport) { viewport_ = viewport; }

void Canvas::ReleaseResources() {
  background_.Reset();
  mosaic_cache_.clear();
}

bool Canvas::RebuildBackground() {
  background_.Reset();
  mosaic_cache_.clear();
  if (renderer_ == nullptr || document_ == nullptr || !document_->IsValid()) {
    return false;
  }
  background_ = renderer_->CreateBitmap(document_->Image());
  return background_ != nullptr;
}

void Canvas::OutputSize(uint32_t& width, uint32_t& height) const {
  const Rect crop = document_->EffectiveCrop();
  const bool swapped = (document_->Rotation() % 180) != 0;
  width = static_cast<uint32_t>((std::max)(1, swapped ? crop.Height() : crop.Width()));
  height = static_cast<uint32_t>((std::max)(1, swapped ? crop.Width() : crop.Height()));
}

D2D1::Matrix3x2F Canvas::DocToOutput() const {
  const Rect crop = document_->EffectiveCrop();
  const float cw = static_cast<float>(crop.Width());
  const float ch = static_cast<float>(crop.Height());
  uint32_t ow = 0, oh = 0;
  OutputSize(ow, oh);

  D2D1::Matrix3x2F m = D2D1::Matrix3x2F::Translation(-static_cast<float>(crop.left),
                                                     -static_cast<float>(crop.top));
  if (document_->Rotation() != 0) {
    m = m * D2D1::Matrix3x2F::Rotation(static_cast<float>(document_->Rotation()),
                                       D2D1::Point2F(cw * 0.5f, ch * 0.5f));
    m = m * D2D1::Matrix3x2F::Translation((static_cast<float>(ow) - cw) * 0.5f,
                                          (static_cast<float>(oh) - ch) * 0.5f);
  }
  return m;
}

D2D1::Matrix3x2F Canvas::Transform() const {
  D2D1::Matrix3x2F m = DocToOutput();
  m = m * D2D1::Matrix3x2F::Scale(scale_, scale_);
  m = m * D2D1::Matrix3x2F::Translation(static_cast<float>(viewport_.left) + pan_.x,
                                        static_cast<float>(viewport_.top) + pan_.y);
  return m;
}

D2D1_POINT_2F Canvas::ViewToDoc(D2D1_POINT_2F view) const {
  D2D1::Matrix3x2F m = Transform();
  if (!m.Invert()) {
    return view;
  }
  return m.TransformPoint(view);
}

D2D1_POINT_2F Canvas::DocToView(D2D1_POINT_2F doc) const {
  return Transform().TransformPoint(doc);
}

void Canvas::FitToViewport() {
  if (document_ == nullptr || !document_->IsValid() || viewport_.IsEmpty()) {
    return;
  }
  uint32_t ow = 0, oh = 0;
  OutputSize(ow, oh);

  const float vw = static_cast<float>(viewport_.Width());
  const float vh = static_cast<float>(viewport_.Height());
  // 원본보다 키우지는 않는다. 작은 캡처를 억지로 확대하면 흐려 보인다.
  const float fit = (std::min)(vw / static_cast<float>(ow), vh / static_cast<float>(oh));
  scale_ = (std::min)(1.0f, (std::max)(kMinZoom, fit));

  pan_.x = (vw - static_cast<float>(ow) * scale_) * 0.5f;
  pan_.y = (vh - static_cast<float>(oh) * scale_) * 0.5f;
}

void Canvas::SetZoom(float scale, D2D1_POINT_2F view_anchor) {
  const float next = (std::max)(kMinZoom, (std::min)(kMaxZoom, scale));
  if (std::fabs(next - scale_) < 0.0001f) {
    return;
  }
  // 앵커 아래의 그림이 제자리에 있도록 팬을 보정한다.
  const float ox = static_cast<float>(viewport_.left);
  const float oy = static_cast<float>(viewport_.top);
  const float ux = (view_anchor.x - ox - pan_.x) / scale_;
  const float uy = (view_anchor.y - oy - pan_.y) / scale_;

  scale_ = next;
  pan_.x = view_anchor.x - ox - ux * scale_;
  pan_.y = view_anchor.y - oy - uy * scale_;
}

void Canvas::Pan(float dx, float dy) {
  pan_.x += dx;
  pan_.y += dy;
}

// ---------------------------------------------------------------------------
// 그리기
// ---------------------------------------------------------------------------

void Canvas::Render(const Shape* preview, int selected_index, const Rect* crop_preview) {
  if (renderer_ == nullptr || document_ == nullptr || !renderer_->IsReady()) {
    return;
  }
  ID2D1DeviceContext* ctx = renderer_->Context();

  ctx->SetTransform(D2D1::Matrix3x2F::Identity());
  ctx->PushAxisAlignedClip(ToD2D(viewport_), D2D1_ANTIALIAS_MODE_ALIASED);
  ctx->Clear(kCanvasBack);

  if (background_) {
    ctx->SetTransform(Transform());
    const Rect crop = document_->EffectiveCrop();
    ctx->PushAxisAlignedClip(ToD2D(crop), D2D1_ANTIALIAS_MODE_ALIASED);

    const D2D1_RECT_F whole =
        D2D1::RectF(0.0f, 0.0f, static_cast<float>(document_->Width()),
                    static_cast<float>(document_->Height()));
    ctx->DrawBitmap(background_.Get(), whole, 1.0f,
                    scale_ >= 1.0f ? D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
                                   : D2D1_INTERPOLATION_MODE_LINEAR);

    DrawShapes(preview, false);
    ctx->PopAxisAlignedClip();
  }

  if (crop_preview != nullptr) {
    DrawCropOverlay(*crop_preview);
  } else {
    DrawSelection(selected_index);
  }

  ctx->SetTransform(D2D1::Matrix3x2F::Identity());
  ctx->PopAxisAlignedClip();
}

void Canvas::DrawShapes(const Shape* preview, bool for_export) {
  for (const auto& shape : document_->Shapes()) {
    DrawShape(shape);
  }
  if (!for_export && preview != nullptr) {
    DrawShape(*preview);
  }
}

void Canvas::DrawShape(const Shape& shape) {
  ID2D1DeviceContext* ctx = renderer_->Context();

  switch (shape.kind) {
    case ShapeKind::Mosaic:
    case ShapeKind::Blur:
      DrawMask(shape);
      return;

    case ShapeKind::Text:
      DrawText(shape);
      return;

    case ShapeKind::Rectangle: {
      const D2D1_RECT_F r = NormalizedRectF(shape.p0, shape.p1);
      if (shape.filled) {
        ctx->FillRectangle(r, renderer_->Brush(shape.color));
      } else {
        ctx->DrawRectangle(r, renderer_->Brush(shape.color), shape.thickness);
      }
      return;
    }

    case ShapeKind::Ellipse: {
      const D2D1_RECT_F r = NormalizedRectF(shape.p0, shape.p1);
      const D2D1_ELLIPSE e = D2D1::Ellipse(
          D2D1::Point2F((r.left + r.right) * 0.5f, (r.top + r.bottom) * 0.5f),
          (r.right - r.left) * 0.5f, (r.bottom - r.top) * 0.5f);
      if (shape.filled) {
        ctx->FillEllipse(e, renderer_->Brush(shape.color));
      } else {
        ctx->DrawEllipse(e, renderer_->Brush(shape.color), shape.thickness);
      }
      return;
    }

    case ShapeKind::Line:
      ctx->DrawLine(shape.p0, shape.p1, renderer_->Brush(shape.color), shape.thickness);
      return;

    case ShapeKind::Arrow:
      ctx->DrawLine(shape.p0, shape.p1, renderer_->Brush(shape.color), shape.thickness);
      DrawArrowHead(shape.p0, shape.p1, shape.thickness, shape.color);
      return;

    case ShapeKind::Pen:
    case ShapeKind::Highlighter: {
      const bool highlighter = shape.kind == ShapeKind::Highlighter;
      ID2D1SolidColorBrush* brush =
          renderer_->Brush(shape.color, highlighter ? kHighlighterAlpha : 1.0f);
      const float width = highlighter ? shape.thickness * 3.0f : shape.thickness;
      if (shape.points.size() == 1) {
        // 점 하나만 찍은 경우도 보이게 한다.
        ctx->FillEllipse(D2D1::Ellipse(shape.points[0], width * 0.5f, width * 0.5f), brush);
        return;
      }
      // 다듬기는 그릴 때만 한다. shape.points는 손이 지나간 그대로 남는다.
      const std::vector<D2D1_POINT_2F> pts = SmoothPoints(shape.points, shape.smoothing);
      ComPtr<ID2D1PathGeometry> path = BuildStrokeGeometry(ctx, pts);
      if (path != nullptr) {
        // 둥근 끝과 둥근 이음새라 중간 지점을 따로 메울 필요가 없다.
        ctx->DrawGeometry(path.Get(), brush, width, RoundStroke());
        return;
      }
      // 곡선을 만들지 못하면 적어도 예전처럼은 그린다 — 안 보이는 것보다 낫다.
      for (size_t i = 1; i < pts.size(); ++i) {
        ctx->DrawLine(pts[i - 1], pts[i], brush, width);
        if (i + 1 < pts.size()) {
          ctx->FillEllipse(D2D1::Ellipse(pts[i], width * 0.5f, width * 0.5f), brush);
        }
      }
      return;
    }

    case ShapeKind::Number: {
      const float r = shape.font_size;
      ctx->FillEllipse(D2D1::Ellipse(shape.p0, r, r), renderer_->Brush(shape.color));
      ctx->DrawEllipse(D2D1::Ellipse(shape.p0, r, r), renderer_->Brush(kWhite), 2.0f);

      IDWriteTextFormat* format = renderer_->TextFormat(shape.font_size * 1.1f, true);
      if (format != nullptr) {
        const std::wstring text = std::to_wstring(shape.number);
        format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        const D2D1_RECT_F box =
            D2D1::RectF(shape.p0.x - r, shape.p0.y - r, shape.p0.x + r, shape.p0.y + r);
        ctx->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), format, box,
                       renderer_->Brush(kWhite));
        format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
      }
      return;
    }
  }
}

void Canvas::DrawArrowHead(D2D1_POINT_2F from, D2D1_POINT_2F to, float thickness,
                           const D2D1_COLOR_F& color) {
  const float dx = to.x - from.x;
  const float dy = to.y - from.y;
  const float len = std::sqrt(dx * dx + dy * dy);
  if (len < 1.0f) {
    return;
  }
  const float ux = dx / len;
  const float uy = dy / len;
  const float head = (std::max)(thickness * 4.0f, 10.0f);
  const float half = head * 0.45f;

  // 꼬리 쪽 기준점에서 좌우로 벌린 삼각형
  const D2D1_POINT_2F base{to.x - ux * head, to.y - uy * head};
  const D2D1_POINT_2F left{base.x - uy * half, base.y + ux * half};
  const D2D1_POINT_2F right{base.x + uy * half, base.y - ux * half};

  ID2D1DeviceContext* ctx = renderer_->Context();
  ComPtr<ID2D1Factory> factory;
  ctx->GetFactory(factory.GetAddressOf());
  ComPtr<ID2D1PathGeometry> geometry;
  if (FAILED(factory->CreatePathGeometry(geometry.GetAddressOf()))) {
    return;
  }
  ComPtr<ID2D1GeometrySink> sink;
  if (FAILED(geometry->Open(sink.GetAddressOf()))) {
    return;
  }
  sink->BeginFigure(to, D2D1_FIGURE_BEGIN_FILLED);
  sink->AddLine(left);
  sink->AddLine(right);
  sink->EndFigure(D2D1_FIGURE_END_CLOSED);
  sink->Close();

  ctx->FillGeometry(geometry.Get(), renderer_->Brush(color));
}

void Canvas::DrawText(const Shape& shape) {
  if (shape.text.empty()) {
    return;
  }
  ID2D1DeviceContext* ctx = renderer_->Context();
  IDWriteTextFormat* format = renderer_->TextFormat(shape.font_size, false);
  if (format == nullptr) {
    return;
  }
  const D2D1_RECT_F box = NormalizedRectF(shape.p0, shape.p1);
  if (shape.filled) {
    // 배경 박스 — 복잡한 화면 위에서도 글자가 읽히게 한다.
    ctx->FillRectangle(D2D1::RectF(box.left - 4.0f, box.top - 2.0f, box.right + 4.0f,
                                   box.bottom + 2.0f),
                       renderer_->Brush(D2D1_COLOR_F{0.0f, 0.0f, 0.0f, 0.55f}));
  }
  ctx->DrawTextW(shape.text.c_str(), static_cast<UINT32>(shape.text.size()), format, box,
                 renderer_->Brush(shape.color), D2D1_DRAW_TEXT_OPTIONS_CLIP);
}

ID2D1StrokeStyle* Canvas::RoundStroke() {
  if (round_stroke_ == nullptr) {
    ID2D1DeviceContext* ctx = renderer_ != nullptr ? renderer_->Context() : nullptr;
    if (ctx == nullptr) {
      return nullptr;
    }
    ComPtr<ID2D1Factory> factory;
    ctx->GetFactory(factory.GetAddressOf());
    if (factory == nullptr) {
      return nullptr;
    }
    const D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
        D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
        D2D1_LINE_JOIN_ROUND, 10.0f, D2D1_DASH_STYLE_SOLID, 0.0f);
    factory->CreateStrokeStyle(props, nullptr, 0, round_stroke_.GetAddressOf());
  }
  return round_stroke_.Get();
}

ID2D1Bitmap1* Canvas::MosaicBitmap(const Shape& shape) {
  const uint64_t key = MosaicKey(shape);
  auto found = mosaic_cache_.find(key);
  if (found != mosaic_cache_.end()) {
    return found->second.Get();
  }

  const CpuImage& image = document_->Image();
  const Rect r = MaskRect(shape, image.width, image.height);
  if (r.IsEmpty()) {
    return nullptr;
  }

  const int block = (std::max)(2, shape.block);
  const int bx = (r.Width() + block - 1) / block;
  const int by = (r.Height() + block - 1) / block;
  if (bx <= 0 || by <= 0) {
    return nullptr;
  }

  // 블록 평균을 담은 작은 이미지를 만든 뒤, 그릴 때 최근접으로 늘린다.
  // 원본을 고치지 않으므로 모자이크를 지우면 화질이 그대로 돌아온다.
  CpuImage blocks;
  blocks.width = static_cast<uint32_t>(bx);
  blocks.height = static_cast<uint32_t>(by);
  blocks.stride = blocks.width * 4;
  blocks.pixels.resize(static_cast<size_t>(blocks.stride) * blocks.height);

  for (int gy = 0; gy < by; ++gy) {
    for (int gx = 0; gx < bx; ++gx) {
      const int x0 = r.left + gx * block;
      const int y0 = r.top + gy * block;
      const int x1 = (std::min)(x0 + block, r.right);
      const int y1 = (std::min)(y0 + block, r.bottom);

      uint32_t sum[4] = {0, 0, 0, 0};
      uint32_t count = 0;
      for (int y = y0; y < y1; ++y) {
        const uint8_t* row = image.pixels.data() + static_cast<size_t>(y) * image.stride;
        for (int x = x0; x < x1; ++x) {
          const uint8_t* px = row + static_cast<size_t>(x) * 4;
          sum[0] += px[0];
          sum[1] += px[1];
          sum[2] += px[2];
          sum[3] += px[3];
          ++count;
        }
      }
      uint8_t* dst = blocks.pixels.data() + static_cast<size_t>(gy) * blocks.stride +
                     static_cast<size_t>(gx) * 4;
      if (count == 0) {
        dst[0] = dst[1] = dst[2] = 0;
        dst[3] = 255;
        continue;
      }
      dst[0] = static_cast<uint8_t>(sum[0] / count);
      dst[1] = static_cast<uint8_t>(sum[1] / count);
      dst[2] = static_cast<uint8_t>(sum[2] / count);
      dst[3] = 255;
    }
  }

  ComPtr<ID2D1Bitmap1> bitmap = renderer_->CreateBitmap(blocks);
  if (!bitmap) {
    return nullptr;
  }
  // 캐시가 무한히 늘지 않게 한다. 되돌리기로 도형이 오가도 수십 개면 충분하다.
  if (mosaic_cache_.size() > 32) {
    mosaic_cache_.clear();
  }
  mosaic_cache_[key] = bitmap;
  return mosaic_cache_[key].Get();
}

ComPtr<ID2D1Effect> Canvas::BlurEffect(const Shape& shape) {
  ComPtr<ID2D1Effect> blur;
  ID2D1DeviceContext* ctx = renderer_->Context();
  if (!background_ || FAILED(ctx->CreateEffect(CLSID_D2D1GaussianBlur, blur.GetAddressOf()))) {
    return blur;
  }

  const CpuImage& image = document_->Image();
  const Rect r = MaskRect(shape, image.width, image.height);

  // 블러는 입력 경계 밖까지 번지므로 먼저 잘라낸 뒤 흐린다.
  ComPtr<ID2D1Effect> crop;
  if (FAILED(ctx->CreateEffect(CLSID_D2D1Crop, crop.GetAddressOf()))) {
    blur.Reset();
    return blur;
  }
  crop->SetInput(0, background_.Get());
  const D2D1_VECTOR_4F crop_rect{static_cast<float>(r.left), static_cast<float>(r.top),
                                 static_cast<float>(r.right), static_cast<float>(r.bottom)};
  crop->SetValue(D2D1_CROP_PROP_RECT, crop_rect);

  blur->SetInputEffect(0, crop.Get());
  blur->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,
                 (std::max)(2.0f, static_cast<float>(shape.block) * 0.8f));
  blur->SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_BORDER_MODE_HARD);
  return blur;
}

void Canvas::DrawMask(const Shape& shape) {
  ID2D1DeviceContext* ctx = renderer_->Context();
  const Rect r = MaskRect(shape, document_->Width(), document_->Height());
  if (r.IsEmpty()) {
    return;
  }
  const D2D1_RECT_F dest = ToD2D(r);

  if (shape.kind == ShapeKind::Mosaic) {
    ID2D1Bitmap1* blocks = MosaicBitmap(shape);
    if (blocks != nullptr) {
      ctx->DrawBitmap(blocks, dest, 1.0f, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
    }
    return;
  }

  ComPtr<ID2D1Effect> blur = BlurEffect(shape);
  if (!blur) {
    return;
  }
  ctx->PushAxisAlignedClip(dest, D2D1_ANTIALIAS_MODE_ALIASED);
  ctx->DrawImage(blur.Get(), D2D1::Point2F(0.0f, 0.0f));
  ctx->PopAxisAlignedClip();
}

void Canvas::DrawSelection(int selected_index) {
  if (selected_index < 0 ||
      static_cast<size_t>(selected_index) >= document_->Shapes().size()) {
    return;
  }
  ID2D1DeviceContext* ctx = renderer_->Context();
  const Shape& shape = document_->Shapes()[static_cast<size_t>(selected_index)];
  const Rect bounds = shape.Bounds();

  // 핸들은 뷰 좌표에서 그린다 — 줌을 바꿔도 크기가 같아야 집기 좋다.
  ctx->SetTransform(D2D1::Matrix3x2F::Identity());
  const D2D1_POINT_2F tl = DocToView(D2D1::Point2F(static_cast<float>(bounds.left),
                                                   static_cast<float>(bounds.top)));
  const D2D1_POINT_2F br = DocToView(D2D1::Point2F(static_cast<float>(bounds.right),
                                                   static_cast<float>(bounds.bottom)));
  const D2D1_RECT_F box = NormalizedRectF(tl, br);

  ctx->DrawRectangle(box, renderer_->Brush(kAccent), 1.5f);

  const int count = shape.HandleCount();
  for (int i = 0; i < count; ++i) {
    const D2D1_POINT_2F c = DocToView(shape.HandlePoint(i));
    ctx->FillEllipse(D2D1::Ellipse(c, kHandleSize * 0.5f, kHandleSize * 0.5f),
                     renderer_->Brush(kWhite));
    ctx->DrawEllipse(D2D1::Ellipse(c, kHandleSize * 0.5f, kHandleSize * 0.5f),
                     renderer_->Brush(kAccent), 1.5f);
  }
}

int Canvas::HandleAt(D2D1_POINT_2F view, int selected_index) const {
  if (document_ == nullptr || selected_index < 0 ||
      static_cast<size_t>(selected_index) >= document_->Shapes().size()) {
    return -1;
  }
  const Shape& shape = document_->Shapes()[static_cast<size_t>(selected_index)];
  const int count = shape.HandleCount();

  // 그려진 동그라미보다 조금 넉넉하게 잡아 준다. 정확히 7픽셀을 맞춰
  // 누르라고 하면 쓸 수 없다.
  const float tol = kHandleSize;
  for (int i = 0; i < count; ++i) {
    const D2D1_POINT_2F c = DocToView(shape.HandlePoint(i));
    if (std::fabs(view.x - c.x) <= tol && std::fabs(view.y - c.y) <= tol) {
      return i;
    }
  }
  return -1;
}

void Canvas::DrawCropOverlay(const Rect& crop) {
  ID2D1DeviceContext* ctx = renderer_->Context();
  ctx->SetTransform(Transform());

  const Rect area = document_->EffectiveCrop();
  const D2D1_RECT_F inner = ToD2D(crop);
  ID2D1SolidColorBrush* dim = renderer_->Brush(D2D1_COLOR_F{0.0f, 0.0f, 0.0f, 1.0f}, 0.5f);

  // 선택 바깥만 어둡게 — 위/아래/왼쪽/오른쪽 네 조각
  if (!crop.IsEmpty()) {
    ctx->FillRectangle(D2D1::RectF(static_cast<float>(area.left), static_cast<float>(area.top),
                                   static_cast<float>(area.right), inner.top),
                       dim);
    ctx->FillRectangle(D2D1::RectF(static_cast<float>(area.left), inner.bottom,
                                   static_cast<float>(area.right),
                                   static_cast<float>(area.bottom)),
                       dim);
    ctx->FillRectangle(
        D2D1::RectF(static_cast<float>(area.left), inner.top, inner.left, inner.bottom), dim);
    ctx->FillRectangle(
        D2D1::RectF(inner.right, inner.top, static_cast<float>(area.right), inner.bottom), dim);

    ctx->SetTransform(D2D1::Matrix3x2F::Identity());
    const D2D1_POINT_2F tl =
        DocToView(D2D1::Point2F(static_cast<float>(crop.left), static_cast<float>(crop.top)));
    const D2D1_POINT_2F br =
        DocToView(D2D1::Point2F(static_cast<float>(crop.right), static_cast<float>(crop.bottom)));
    ctx->DrawRectangle(NormalizedRectF(tl, br), renderer_->Brush(kAccent), 1.5f);
  } else {
    ctx->FillRectangle(ToD2D(area), dim);
  }
}

// ---------------------------------------------------------------------------
// 내보내기
// ---------------------------------------------------------------------------

bool Canvas::Export(CpuImage& out) {
  if (renderer_ == nullptr || document_ == nullptr || !background_) {
    return false;
  }
  uint32_t width = 0, height = 0;
  OutputSize(width, height);
  if (width == 0 || height == 0) {
    return false;
  }

  ID2D1DeviceContext* ctx = renderer_->Context();
  ComPtr<ID2D1Bitmap1> target = renderer_->CreateRenderTarget(width, height);
  if (!target) {
    return false;
  }

  renderer_->SetTarget(target.Get());
  ctx->BeginDraw();
  ctx->Clear(D2D1_COLOR_F{0.0f, 0.0f, 0.0f, 1.0f});
  ctx->SetTransform(DocToOutput());

  const D2D1_RECT_F whole = D2D1::RectF(0.0f, 0.0f, static_cast<float>(document_->Width()),
                                        static_cast<float>(document_->Height()));
  ctx->DrawBitmap(background_.Get(), whole, 1.0f, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
  DrawShapes(nullptr, true);

  ctx->SetTransform(D2D1::Matrix3x2F::Identity());
  HRESULT hr = ctx->EndDraw();
  renderer_->RestoreTarget();
  if (FAILED(hr)) {
    QC_ERROR(L"에디터 내보내기 EndDraw 실패: {}", HresultToString(hr));
    return false;
  }

  // 렌더 타겟은 직접 Map할 수 없다. CPU 읽기용 비트맵으로 한 번 복사한다.
  const D2D1_BITMAP_PROPERTIES1 readback_props = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);

  ComPtr<ID2D1Bitmap1> readback;
  hr = ctx->CreateBitmap(D2D1::SizeU(width, height), nullptr, 0, &readback_props,
                         readback.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"내보내기 리드백 비트맵 생성 실패: {}", HresultToString(hr));
    return false;
  }
  hr = readback->CopyFromBitmap(nullptr, target.Get(), nullptr);
  if (FAILED(hr)) {
    QC_ERROR(L"내보내기 복사 실패: {}", HresultToString(hr));
    return false;
  }

  D2D1_MAPPED_RECT mapped{};
  hr = readback->Map(D2D1_MAP_OPTIONS_READ, &mapped);
  if (FAILED(hr)) {
    QC_ERROR(L"내보내기 Map 실패: {}", HresultToString(hr));
    return false;
  }

  out.width = width;
  out.height = height;
  out.stride = width * 4;
  out.pixels.resize(static_cast<size_t>(out.stride) * height);
  for (uint32_t y = 0; y < height; ++y) {
    memcpy(out.pixels.data() + static_cast<size_t>(y) * out.stride,
           mapped.bits + static_cast<size_t>(y) * mapped.pitch, out.stride);
  }
  readback->Unmap();
  return true;
}

}  // namespace qc
