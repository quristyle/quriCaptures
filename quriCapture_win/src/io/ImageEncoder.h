#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "capture/CaptureTypes.h"

namespace qc {

enum class ImageFormat { Png, Jpeg, Bmp };

struct EncodeOptions {
  ImageFormat format = ImageFormat::Png;
  uint32_t jpeg_quality = 90;  // 1~100
};

// 확장자로 포맷을 판별한다 (.png/.jpg/.jpeg/.bmp).
ImageFormat FormatFromPath(const std::wstring& path);

// 성능예산 6.3-③: 호출자는 이 함수를 워커 스레드에서 호출해야 한다.
bool SaveImage(const CpuImage& image, const std::wstring& path,
               const EncodeOptions& options = {});

bool EncodeToMemory(const CpuImage& image, std::vector<uint8_t>& out,
                    const EncodeOptions& options = {});

// 저장해 둔 파일을 다시 BGRA로 읽어 온다 (히스토리에서 꺼낼 때).
// 이것도 디코딩이므로 워커 스레드에서 부르는 편이 낫다.
bool LoadImageFile(const std::wstring& path, CpuImage& out);

// GDI 경로 등에서 알파가 0으로 남은 경우 완전 불투명으로 만든다.
void MakeOpaque(CpuImage& image);

}  // namespace qc
