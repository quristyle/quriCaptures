#pragma once

#include <string>

#include "io/ImageEncoder.h"

namespace qc {

// 중간 경로까지 포함해 디렉터리를 만든다.
bool EnsureDirectory(const std::wstring& path);

const wchar_t* ExtensionFor(ImageFormat format);

// 템플릿 토큰: {date} {time} {datetime} {seq}
// 같은 이름이 이미 있으면 _2, _3 … 을 붙여 중복을 피한다.
std::wstring BuildCapturePath(const std::wstring& directory, const std::wstring& name_template,
                              ImageFormat format);

}  // namespace qc
