#include "render/WindowRenderer.h"

#include <d2d1helper.h>

#include "capture/D3DContext.h"
#include "common/Logger.h"
#include "common/StringUtil.h"

namespace qc {

WindowRenderer::~WindowRenderer() { Shutdown(); }

bool WindowRenderer::Initialize(D3DContext& d3d, HWND hwnd, uint32_t width, uint32_t height,
                                const wchar_t* label) {
  if (!d3d.IsValid() || hwnd == nullptr || width == 0 || height == 0) {
    return false;
  }
  Shutdown();

  width_ = width;
  height_ = height;

  D2D1_FACTORY_OPTIONS options{};
#ifdef _DEBUG
  options.debugLevel = D2D1_DEBUG_LEVEL_INFORMATION;
#endif
  HRESULT hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory1),
                                 &options, reinterpret_cast<void**>(d2d_factory_.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"D2D 팩토리 생성 실패: {}", HresultToString(hr));
    return false;
  }

  hr = d2d_factory_->CreateDevice(d3d.DxgiDevice(), d2d_device_.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"D2D 디바이스 생성 실패: {}", HresultToString(hr));
    return false;
  }

  hr = d2d_device_->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                                        context_.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"D2D 디바이스 컨텍스트 생성 실패: {}", HresultToString(hr));
    return false;
  }
  // 좌표를 물리 픽셀과 1:1로 맞춘다.
  context_->SetDpi(96.0f, 96.0f);

  hr = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                           reinterpret_cast<IUnknown**>(dwrite_.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"DirectWrite 팩토리 생성 실패: {}", HresultToString(hr));
    return false;
  }

  ComPtr<IDXGIAdapter> adapter;
  hr = d3d.DxgiDevice()->GetAdapter(adapter.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }
  ComPtr<IDXGIFactory2> dxgi_factory;
  hr = adapter->GetParent(IID_PPV_ARGS(dxgi_factory.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"IDXGIFactory2 획득 실패: {}", HresultToString(hr));
    return false;
  }

  DXGI_SWAP_CHAIN_DESC1 desc{};
  desc.Width = width;
  desc.Height = height;
  desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
  desc.SampleDesc.Count = 1;
  desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
  desc.BufferCount = 2;
  desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
  desc.Scaling = DXGI_SCALING_STRETCH;
  desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;

  hr = dxgi_factory->CreateSwapChainForHwnd(d3d.Device(), hwnd, &desc, nullptr, nullptr,
                                            swapchain_.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"스왑체인 생성 실패 ({}x{}): {}", width, height, HresultToString(hr));
    return false;
  }
  dxgi_factory->MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);

  if (!CreateTargetBitmap()) {
    return false;
  }

  hr = context_->CreateSolidColorBrush(D2D1::ColorF(D2D1::ColorF::White),
                                       brush_.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }

  QC_INFO(L"{} 준비 완료 — {}x{}", label, width, height);
  return true;
}

bool WindowRenderer::CreateTargetBitmap() {
  target_.Reset();
  context_->SetTarget(nullptr);

  ComPtr<IDXGISurface> back_buffer;
  HRESULT hr = swapchain_->GetBuffer(0, IID_PPV_ARGS(back_buffer.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"백버퍼 획득 실패: {}", HresultToString(hr));
    return false;
  }

  const D2D1_BITMAP_PROPERTIES1 properties = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);

  hr = context_->CreateBitmapFromDxgiSurface(back_buffer.Get(), &properties,
                                             target_.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"대상 비트맵 생성 실패: {}", HresultToString(hr));
    return false;
  }
  context_->SetTarget(target_.Get());
  return true;
}

bool WindowRenderer::Resize(uint32_t width, uint32_t height) {
  if (!swapchain_ || width == 0 || height == 0) {
    return false;
  }
  if (width == width_ && height == height_ && target_) {
    return true;
  }

  context_->SetTarget(nullptr);
  target_.Reset();

  HRESULT hr = swapchain_->ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, 0);
  if (FAILED(hr)) {
    QC_ERROR(L"스왑체인 크기 변경 실패: {}", HresultToString(hr));
    return false;
  }
  width_ = width;
  height_ = height;
  return CreateTargetBitmap();
}

bool WindowRenderer::SetBackground(ID3D11Texture2D* texture) {
  background_.Reset();
  if (!context_ || texture == nullptr) {
    return false;
  }

  ComPtr<IDXGISurface> surface;
  HRESULT hr = texture->QueryInterface(IID_PPV_ARGS(surface.GetAddressOf()));
  if (FAILED(hr)) {
    QC_ERROR(L"캡처 텍스처에서 DXGI 표면 획득 실패: {}", HresultToString(hr));
    return false;
  }

  const D2D1_BITMAP_PROPERTIES1 properties = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_NONE,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);

  hr = context_->CreateBitmapFromDxgiSurface(surface.Get(), &properties,
                                             background_.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"배경 비트맵 생성 실패: {}", HresultToString(hr));
    return false;
  }
  return true;
}

ComPtr<ID2D1Bitmap1> WindowRenderer::CreateBitmap(const CpuImage& image) {
  ComPtr<ID2D1Bitmap1> bitmap;
  if (!context_ || !image.IsValid()) {
    return bitmap;
  }

  const D2D1_BITMAP_PROPERTIES1 properties = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_NONE,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);

  HRESULT hr = context_->CreateBitmap(D2D1::SizeU(image.width, image.height), image.pixels.data(),
                                      image.stride, &properties, bitmap.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"이미지 비트맵 생성 실패 ({}x{}): {}", image.width, image.height,
             HresultToString(hr));
    bitmap.Reset();
  }
  return bitmap;
}

ComPtr<ID2D1Bitmap1> WindowRenderer::CreateRenderTarget(uint32_t width, uint32_t height) {
  ComPtr<ID2D1Bitmap1> bitmap;
  if (!context_ || width == 0 || height == 0) {
    return bitmap;
  }

  const D2D1_BITMAP_PROPERTIES1 properties = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_TARGET,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);

  HRESULT hr = context_->CreateBitmap(D2D1::SizeU(width, height), nullptr, 0, &properties,
                                      bitmap.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"오프스크린 타겟 생성 실패 ({}x{}): {}", width, height, HresultToString(hr));
    bitmap.Reset();
  }
  return bitmap;
}

void WindowRenderer::SetTarget(ID2D1Bitmap1* bitmap) {
  if (context_) {
    context_->SetTarget(bitmap);
  }
}

void WindowRenderer::RestoreTarget() {
  if (context_) {
    context_->SetTarget(target_.Get());
  }
}

ID2D1SolidColorBrush* WindowRenderer::Brush(const D2D1_COLOR_F& color, float opacity) {
  if (!brush_) {
    return nullptr;
  }
  brush_->SetColor(color);
  brush_->SetOpacity(opacity);
  return brush_.Get();
}

IDWriteTextFormat* WindowRenderer::TextFormat(float size_px, bool bold) {
  const auto key = std::make_pair(static_cast<int>(size_px * 4.0f), bold);
  auto found = text_formats_.find(key);
  if (found != text_formats_.end()) {
    return found->second.Get();
  }

  ComPtr<IDWriteTextFormat> format;
  HRESULT hr = dwrite_->CreateTextFormat(
      L"Segoe UI", nullptr, bold ? DWRITE_FONT_WEIGHT_SEMI_BOLD : DWRITE_FONT_WEIGHT_NORMAL,
      DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size_px, L"ko-kr",
      format.GetAddressOf());
  if (FAILED(hr)) {
    return nullptr;
  }
  format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
  format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);

  text_formats_[key] = format;
  return format.Get();
}

void WindowRenderer::Begin() {
  if (context_) {
    context_->BeginDraw();
  }
}

bool WindowRenderer::End() {
  if (!context_ || !swapchain_) {
    return false;
  }
  HRESULT hr = context_->EndDraw();
  if (FAILED(hr)) {
    QC_ERROR(L"D2D EndDraw 실패: {}", HresultToString(hr));
    return false;
  }
  hr = swapchain_->Present(1, 0);
  return SUCCEEDED(hr);
}

void WindowRenderer::Shutdown() {
  if (context_) {
    context_->SetTarget(nullptr);
  }
  text_formats_.clear();
  brush_.Reset();
  background_.Reset();
  target_.Reset();
  swapchain_.Reset();
  context_.Reset();
  d2d_device_.Reset();
  d2d_factory_.Reset();
  dwrite_.Reset();
  width_ = height_ = 0;
}

}  // namespace qc
