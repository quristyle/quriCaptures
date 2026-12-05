#include "io/ImageEncoder.h"

#include <windows.h>

#include <wincodec.h>

#include <algorithm>
#include <cwctype>

#include "common/ComPtr.h"
#include "common/Logger.h"
#include "common/StringUtil.h"

namespace qc {
namespace {

GUID ContainerFor(ImageFormat format) {
  switch (format) {
    case ImageFormat::Jpeg: return GUID_ContainerFormatJpeg;
    case ImageFormat::Bmp:  return GUID_ContainerFormatBmp;
    case ImageFormat::Png:  break;
  }
  return GUID_ContainerFormatPng;
}

ComPtr<IWICImagingFactory> CreateFactory() {
  ComPtr<IWICImagingFactory> factory;
  HRESULT hr = CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(factory.GetAddressOf()));
  if (hr == CO_E_NOTINITIALIZED) {
    // 호출 스레드가 COM 초기화 전인 경우를 구제한다.
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    hr = CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                          IID_PPV_ARGS(factory.GetAddressOf()));
  }
  if (FAILED(hr)) {
    QC_ERROR(L"WIC 팩토리 생성 실패: {}", HresultToString(hr));
    factory.Reset();
  }
  return factory;
}

bool EncodeTo(IStream* stream, const CpuImage& image, const EncodeOptions& options) {
  if (stream == nullptr || !image.IsValid()) {
    return false;
  }

  auto factory = CreateFactory();
  if (!factory) {
    return false;
  }

  ComPtr<IWICBitmapEncoder> encoder;
  HRESULT hr = factory->CreateEncoder(ContainerFor(options.format), nullptr,
                                      encoder.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"인코더 생성 실패: {}", HresultToString(hr));
    return false;
  }

  hr = encoder->Initialize(stream, WICBitmapEncoderNoCache);
  if (FAILED(hr)) {
    QC_ERROR(L"인코더 초기화 실패: {}", HresultToString(hr));
    return false;
  }

  ComPtr<IWICBitmapFrameEncode> frame;
  ComPtr<IPropertyBag2> properties;
  hr = encoder->CreateNewFrame(frame.GetAddressOf(), properties.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"프레임 생성 실패: {}", HresultToString(hr));
    return false;
  }

  if (options.format == ImageFormat::Jpeg && properties) {
    PROPBAG2 option{};
    option.pstrName = const_cast<LPOLESTR>(L"ImageQuality");
    VARIANT value{};
    VariantInit(&value);
    value.vt = VT_R4;
    value.fltVal = static_cast<float>((std::clamp)(options.jpeg_quality, 1u, 100u)) / 100.0f;
    properties->Write(1, &option, &value);
    VariantClear(&value);
  }

  hr = frame->Initialize(properties.Get());
  if (FAILED(hr)) {
    QC_ERROR(L"프레임 초기화 실패: {}", HresultToString(hr));
    return false;
  }

  hr = frame->SetSize(image.width, image.height);
  if (FAILED(hr)) {
    return false;
  }

  // 소스를 WIC 비트맵으로 감싼 뒤 WriteSource에 맡기면
  // JPEG처럼 알파를 못 받는 포맷으로의 변환을 WIC가 알아서 처리한다.
  ComPtr<IWICBitmap> bitmap;
  hr = factory->CreateBitmapFromMemory(
      image.width, image.height, GUID_WICPixelFormat32bppBGRA, image.stride,
      static_cast<UINT>(image.pixels.size()),
      const_cast<BYTE*>(image.pixels.data()), bitmap.GetAddressOf());
  if (FAILED(hr)) {
    QC_ERROR(L"WIC 비트맵 생성 실패: {}", HresultToString(hr));
    return false;
  }

  WICPixelFormatGUID pixel_format = GUID_WICPixelFormat32bppBGRA;
  hr = frame->SetPixelFormat(&pixel_format);
  if (FAILED(hr)) {
    return false;
  }

  if (pixel_format != GUID_WICPixelFormat32bppBGRA) {
    ComPtr<IWICFormatConverter> converter;
    hr = factory->CreateFormatConverter(converter.GetAddressOf());
    if (FAILED(hr)) {
      return false;
    }
    hr = converter->Initialize(bitmap.Get(), pixel_format, WICBitmapDitherTypeNone, nullptr, 0.0,
                               WICBitmapPaletteTypeCustom);
    if (FAILED(hr)) {
      QC_ERROR(L"픽셀 포맷 변환 실패: {}", HresultToString(hr));
      return false;
    }
    hr = frame->WriteSource(converter.Get(), nullptr);
  } else {
    hr = frame->WriteSource(bitmap.Get(), nullptr);
  }
  if (FAILED(hr)) {
    QC_ERROR(L"픽셀 기록 실패: {}", HresultToString(hr));
    return false;
  }

  hr = frame->Commit();
  if (SUCCEEDED(hr)) {
    hr = encoder->Commit();
  }
  if (FAILED(hr)) {
    QC_ERROR(L"인코딩 커밋 실패: {}", HresultToString(hr));
    return false;
  }
  return true;
}

}  // namespace

ImageFormat FormatFromPath(const std::wstring& path) {
  const size_t dot = path.find_last_of(L'.');
  if (dot == std::wstring::npos) {
    return ImageFormat::Png;
  }
  std::wstring ext = path.substr(dot + 1);
  for (wchar_t& c : ext) {
    c = static_cast<wchar_t>(towlower(c));
  }
  if (ext == L"jpg" || ext == L"jpeg") {
    return ImageFormat::Jpeg;
  }
  if (ext == L"bmp") {
    return ImageFormat::Bmp;
  }
  return ImageFormat::Png;
}

bool SaveImage(const CpuImage& image, const std::wstring& path, const EncodeOptions& options) {
  if (!image.IsValid()) {
    return false;
  }

  auto factory = CreateFactory();
  if (!factory) {
    return false;
  }

  ComPtr<IWICStream> stream;
  HRESULT hr = factory->CreateStream(stream.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }
  hr = stream->InitializeFromFilename(path.c_str(), GENERIC_WRITE);
  if (FAILED(hr)) {
    QC_ERROR(L"파일을 열 수 없습니다 ({}): {}", path, HresultToString(hr));
    return false;
  }

  return EncodeTo(stream.Get(), image, options);
}

bool EncodeToMemory(const CpuImage& image, std::vector<uint8_t>& out,
                    const EncodeOptions& options) {
  out.clear();
  if (!image.IsValid()) {
    return false;
  }

  ComPtr<IStream> stream;
  HRESULT hr = CreateStreamOnHGlobal(nullptr, TRUE, stream.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }

  if (!EncodeTo(stream.Get(), image, options)) {
    return false;
  }

  HGLOBAL handle = nullptr;
  if (FAILED(GetHGlobalFromStream(stream.Get(), &handle)) || handle == nullptr) {
    return false;
  }
  const SIZE_T size = GlobalSize(handle);
  void* data = GlobalLock(handle);
  if (data == nullptr) {
    return false;
  }
  out.assign(static_cast<uint8_t*>(data), static_cast<uint8_t*>(data) + size);
  GlobalUnlock(handle);
  return true;
}

void MakeOpaque(CpuImage& image) {
  if (!image.IsValid()) {
    return;
  }
  for (uint32_t y = 0; y < image.height; ++y) {
    uint8_t* row = image.pixels.data() + static_cast<size_t>(y) * image.stride;
    for (uint32_t x = 0; x < image.width; ++x) {
      row[x * 4 + 3] = 0xFF;
    }
  }
}

bool LoadImageFile(const std::wstring& path, CpuImage& out) {
  auto factory = CreateFactory();
  if (!factory) {
    return false;
  }

  ComPtr<IWICBitmapDecoder> decoder;
  HRESULT hr = factory->CreateDecoderFromFilename(path.c_str(), nullptr, GENERIC_READ,
                                                  WICDecodeMetadataCacheOnDemand,
                                                  decoder.GetAddressOf());
  if (FAILED(hr)) {
    QC_WARN(L"이미지를 열지 못했습니다: {} ({})", path, HresultToString(hr));
    return false;
  }

  ComPtr<IWICBitmapFrameDecode> frame;
  hr = decoder->GetFrame(0, frame.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }

  // 원본이 어떤 포맷이든(팔레트 PNG, JPEG의 YCbCr 등) 우리가 쓰는 32bpp BGRA로
  // 맞춰 받는다. 변환기를 한 겹 끼우면 그 분기를 전부 WIC가 처리해 준다.
  ComPtr<IWICFormatConverter> converter;
  hr = factory->CreateFormatConverter(converter.GetAddressOf());
  if (FAILED(hr)) {
    return false;
  }
  hr = converter->Initialize(frame.Get(), GUID_WICPixelFormat32bppBGRA,
                             WICBitmapDitherTypeNone, nullptr, 0.0,
                             WICBitmapPaletteTypeCustom);
  if (FAILED(hr)) {
    QC_WARN(L"픽셀 포맷 변환 실패: {}", HresultToString(hr));
    return false;
  }

  UINT width = 0, height = 0;
  if (FAILED(converter->GetSize(&width, &height)) || width == 0 || height == 0) {
    return false;
  }

  CpuImage image;
  image.width = width;
  image.height = height;
  image.stride = width * 4;
  image.pixels.resize(static_cast<size_t>(image.stride) * height);

  hr = converter->CopyPixels(nullptr, image.stride,
                             static_cast<UINT>(image.pixels.size()), image.pixels.data());
  if (FAILED(hr)) {
    QC_WARN(L"픽셀 복사 실패: {}", HresultToString(hr));
    return false;
  }

  out = std::move(image);
  return true;
}

}  // namespace qc
